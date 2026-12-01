import AVFoundation
import Foundation

/// De bytes PCM S16LE (como llegan del deck, en pedazos de cualquier largo) a muestras `Float`.
///
/// Un byte suelto (media muestra) espera al siguiente pedazo: el deck ya manda muestras enteras,
/// pero la red puede partir un pedazo en cualquier lado.
public struct DecodificadorPCM: Sendable {
    private var suelto: UInt8?

    public init() {}

    public mutating func decodificar(_ datos: Data) -> [Float] {
        var bytes = [UInt8]()
        bytes.reserveCapacity(datos.count + 1)
        if let s = suelto { bytes.append(s); suelto = nil }
        bytes.append(contentsOf: datos)
        if bytes.count % 2 == 1 { suelto = bytes.removeLast() }
        var muestras = [Float](repeating: 0, count: bytes.count / 2)
        for i in 0..<muestras.count {
            let v = Int16(bitPattern: UInt16(bytes[2 * i]) | (UInt16(bytes[2 * i + 1]) << 8))
            muestras[i] = Float(v) / 32768
        }
        return muestras
    }

    /// Nivel RMS en dBFS (−∞ … 0). Silencio exacto da `-120`.
    public static func nivelDB(_ muestras: [Float]) -> Float {
        guard !muestras.isEmpty else { return -120 }
        var suma: Float = 0
        for m in muestras { suma += m * m }
        let rms = (suma / Float(muestras.count)).squareRoot()
        return rms > 0 ? max(-120, 20 * log10(rms)) : -120
    }
}

/// Lo que hace la cola con un pedazo nuevo: encolarlo (quizá con colchón antes) o tirarlo.
///
/// Si llega una ráfaga (la red se atoró y soltó todo junto, o el deck vació lo que juntó al
/// fijar), no basta con no pasar del tope: la cola se quedaría pegada al tope y ese retardo ya
/// no se recupera. Al tocar el tope se recorta hasta el objetivo, con un solo hueco.
public struct PoliticaCola: Sendable, Equatable {
    /// Arriba de esto se empieza a tirar lo que llega.
    public var maxSegundos: Double = 0.50
    /// Hasta dónde se recorta tras tocar el tope.
    public var objetivoSegundos: Double = 0.25
    /// Colchón contra el vaivén de la red, solo cuando la cola se vació (al empezar o tras un hueco).
    public var colchonSegundos: Double = 0.10
    private var recortando = false

    public init(maxSegundos: Double = 0.50, objetivoSegundos: Double = 0.25, colchonSegundos: Double = 0.10) {
        self.maxSegundos = maxSegundos
        self.objetivoSegundos = objetivoSegundos
        self.colchonSegundos = colchonSegundos
    }

    public enum Decision: Equatable, Sendable {
        case encolar(colchon: Double)
        case tirar
    }

    public mutating func decidir(enCola: Double, pedazo: Double) -> Decision {
        if enCola <= 0.001 {
            recortando = false
            return .encolar(colchon: colchonSegundos)
        }
        if recortando, enCola > objetivoSegundos { return .tirar }
        recortando = false
        if enCola + pedazo > maxSegundos {
            recortando = true
            return .tirar
        }
        return .encolar(colchon: 0)
    }
}

/// Toca PCM mono en tiempo real con `AVAudioEngine` + `AVAudioPlayerNode`, con una cola acotada.
///
/// Es seguro llamarlo desde cualquier hilo: lo que cuenta la cola va con candado, y
/// `AVAudioPlayerNode.scheduleBuffer` se puede llamar desde fuera del hilo de audio.
public final class ReproductorPCM: @unchecked Sendable {
    public let tasa: Double
    public var politica = PoliticaCola()

    private let motor = AVAudioEngine()
    private let nodo = AVAudioPlayerNode()
    private let formato: AVAudioFormat
    private let candado = NSLock()
    /// Hasta qué muestra (en el reloj del nodo) llega lo programado. Lo que falta por tocar es
    /// esto menos la muestra que está sonando: se mide con el reloj del motor, no con los avisos de
    /// «ya se consumió», que en el simulador llegan tarde y hacían creer que la cola estaba llena.
    private var finProgramado: Int64 = 0
    private var tirados = 0
    private var encolados = 0
    private var conectado = false

    public init(tasa: Double) {
        self.tasa = tasa
        formato = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: tasa, channels: 1, interleaved: false)!
    }

    /// Volumen local (0…1), no toca el del deck.
    public var volumen: Float {
        get { nodo.volume }
        set { nodo.volume = max(0, min(1, newValue)) }
    }

    public var corriendo: Bool { motor.isRunning && nodo.isPlaying }

    /// Cuánto audio hay encolado y sin tocar, en segundos.
    public var enCola: Double {
        let sonando = muestraSonando()
        return candado.withLock { Double(max(0, finProgramado - sonando)) / tasa }
    }

    /// La muestra que está sonando, en el reloj del nodo (a la tasa del deck). 0 si no corre.
    private func muestraSonando() -> Int64 {
        // Sin motor (no se ha arrancado) el nodo no tiene reloj, y preguntarle revienta.
        guard conectado, motor.isRunning, nodo.isPlaying, let t = nodo.lastRenderTime, let p = nodo.playerTime(forNodeTime: t) else { return 0 }
        return p.sampleTime
    }

    /// Pedazos tirados por llegar con la cola llena (desde que se creó).
    public var pedazosTirados: Int { candado.withLock { tirados } }
    public var pedazosEncolados: Int { candado.withLock { encolados } }

    /// Lo que tarda en salir por la bocina lo que se suelta al motor (búfer de E/S + salida).
    public static var retardoSalida: Double {
        #if os(iOS)
        let s = AVAudioSession.sharedInstance()
        return s.outputLatency + s.ioBufferDuration
        #else
        return 0
        #endif
    }

    public func arrancar() throws {
        if !conectado {
            motor.attach(nodo)
            // El mezclador convierte de la tasa del deck a la de la salida.
            motor.connect(nodo, to: motor.mainMixerNode, format: formato)
            conectado = true
        }
        if !motor.isRunning {
            motor.prepare()
            try motor.start()
        }
        if !nodo.isPlaying { nodo.play() }
    }

    /// Para todo y vacía la cola.
    public func parar() {
        nodo.stop()
        motor.stop()
        candado.withLock { finProgramado = 0 }
    }

    /// Vuelve a arrancar tras un cambio de salida (audífonos) o una interrupción.
    public func rearrancar() throws {
        nodo.stop()
        candado.withLock { finProgramado = 0 }
        try arrancar()
    }

    /// Encola un pedazo. Devuelve `false` si se tiró por cola llena.
    @discardableResult
    public func alimentar(_ muestras: [Float]) -> Bool {
        guard !muestras.isEmpty else { return true }
        let enColaAhora = enCola
        let decision = candado.withLock { politica.decidir(enCola: enColaAhora, pedazo: Double(muestras.count) / tasa) }
        switch decision {
        case .tirar:
            candado.withLock { tirados += 1 }
            return false
        case .encolar(let colchon):
            if colchon > 0 { encolar(silencio: Int(colchon * tasa)) }
            encolar(muestras)
            candado.withLock { encolados += 1 }
            return true
        }
    }

    private func encolar(silencio frames: Int) {
        guard frames > 0, let b = AVAudioPCMBuffer(pcmFormat: formato, frameCapacity: AVAudioFrameCount(frames)) else { return }
        b.frameLength = AVAudioFrameCount(frames)
        // Ya viene en ceros.
        programar(b)
    }

    private func encolar(_ muestras: [Float]) {
        guard let b = AVAudioPCMBuffer(pcmFormat: formato, frameCapacity: AVAudioFrameCount(muestras.count)) else { return }
        b.frameLength = AVAudioFrameCount(muestras.count)
        muestras.withUnsafeBufferPointer { origen in
            b.floatChannelData![0].update(from: origen.baseAddress!, count: muestras.count)
        }
        programar(b)
    }

    private func programar(_ b: AVAudioPCMBuffer) {
        let n = Int64(b.frameLength)
        let sonando = muestraSonando()
        // Tras un hueco, el nodo toca lo nuevo en cuanto llega: empieza en la muestra de ahora.
        candado.withLock { finProgramado = max(finProgramado, sonando) + n }
        nodo.scheduleBuffer(b, completionHandler: nil)
    }
}
