import AVFoundation
import Foundation

/// Lo que se sabe del audio en vivo, para pintarlo.
public struct ReporteEscucha: Equatable, Sendable {
    public var enlace: EstadoEnlace = .apagado
    /// Nivel del último pedazo, dBFS.
    public var nivelDB: Float = -120
    /// El deck manda silencio (no hay señal fija, o la señal está callada).
    public var callado = true
    /// Audio encolado sin tocar, en segundos.
    public var enCola: Double = 0
    /// Retardo del lado del teléfono: cola + salida de audio. El de la red (LAN) se suma aparte.
    public var retardoTelefono: Double = 0
    public var pedazosTirados = 0
    public var bytes: Int = 0
    public var tasa: Int = 0
    /// Cuándo llegó el último pedazo con sonido (no silencio), reloj del teléfono.
    public var ultimoSonido: Date?

    public init() {}
}

/// El audio en vivo del deck (`GET /api/v1/audio?formato=pcm`), tocado en tiempo real, con
/// reconexión sola. Cambiar de frecuencia en el deck no corta el flujo: sigue sonando lo que
/// quede fijo, sin tener que darle play otra vez.
///
/// No es del hilo principal: la red y el audio no esperan a la interfaz. Lo que hay que pintar
/// sale por `alReportar` (unas 10 veces por segundo como mucho).
public final class MotorEscucha: @unchecked Sendable {
    /// Umbral para decir «callado»: el silencio del deck es cero exacto; el ruido de fondo de un
    /// silenciador abierto pasa de esto.
    public static let umbralCalladoDB: Float = -70

    private let abrir: @Sendable () -> AsyncThrowingStream<FlujoHTTP.Evento, Error>
    private let dormir: @Sendable (TimeInterval) async throws -> Void
    public let reproductor: ReproductorPCM
    private let tasa: Int
    private var tarea: Task<Void, Never>?
    private let candado = NSLock()
    private var reporte = ReporteEscucha()
    private var ultimoAviso = Date.distantPast
    public var reintentos = Reintentos()

    /// Se llama desde un hilo cualquiera con el reporte más reciente.
    public var alReportar: (@Sendable (ReporteEscucha) -> Void)?
    /// Se llama con cada pedazo recibido (hora de llegada y nivel): para medir el retardo.
    public var alPedazo: (@Sendable (Date, Float) -> Void)?

    public init(cliente: ClienteAPI, tasa: Int = 24_000) {
        let peticion = cliente.peticionAudio(tasa: tasa)
        let conexion = cliente.conexion
        abrir = { FlujoHTTP.abrir(peticion, conexion: conexion) }
        dormir = { try await Task.sleep(nanoseconds: UInt64($0 * 1e9)) }
        self.tasa = tasa
        reproductor = ReproductorPCM(tasa: Double(tasa))
        reporte.tasa = tasa
    }

    /// Para las pruebas: el flujo lo da quien llama.
    public init(tasa: Int, abrir: @escaping @Sendable () -> AsyncThrowingStream<FlujoHTTP.Evento, Error>, dormir: @escaping @Sendable (TimeInterval) async throws -> Void) {
        self.abrir = abrir
        self.dormir = dormir
        self.tasa = tasa
        reproductor = ReproductorPCM(tasa: Double(tasa))
        reporte.tasa = tasa
    }

    public var activo: Bool { candado.withLock { tarea != nil } }

    /// Empieza a escuchar. `tocar: false` decodifica y mide sin sonar (pruebas).
    public func iniciar(tocar: Bool = true) {
        candado.withLock {
            guard tarea == nil else { return }
            tarea = Task.detached(priority: .userInitiated) { [self] in await bucle(tocar: tocar) }
        }
    }

    public func detener() {
        let t = candado.withLock { () -> Task<Void, Never>? in
            let t = tarea
            tarea = nil
            return t
        }
        t?.cancel()
        reproductor.parar()
        actualizar(forzar: true) { $0.enlace = .apagado; $0.enCola = 0; $0.nivelDB = -120; $0.callado = true }
    }

    /// Tras una interrupción (llamada, Siri) o un cambio de salida: vuelve a sonar.
    public func reanudarSalida() {
        guard activo else { return }
        try? reproductor.rearrancar()
    }

    private func bucle(tocar: Bool) async {
        var r = reintentos
        var decodificador = DecodificadorPCM()
        while !Task.isCancelled {
            actualizar(forzar: true) { $0.enlace = .conectando }
            if tocar {
                do { try reproductor.arrancar() } catch {
                    actualizar(forzar: true) { $0.enlace = .parado(.respuestaRara("no se pudo abrir la salida de audio: \(error.localizedDescription)")) }
                    return
                }
            }
            var vivo = false
            var falla: ErrorAPI
            do {
                for try await case .datos(let d) in abrir() {
                    let llegada = Date()
                    let muestras = decodificador.decodificar(d)
                    let nivel = DecodificadorPCM.nivelDB(muestras)
                    if !vivo {
                        vivo = true
                        r.exito()
                    }
                    if tocar {
                        // Si el sistema paró el motor (interrupción), se vuelve a arrancar aquí.
                        if !reproductor.corriendo { try? reproductor.arrancar() }
                        reproductor.alimentar(muestras)
                    }
                    alPedazo?(llegada, nivel)
                    let enCola = reproductor.enCola
                    let tirados = reproductor.pedazosTirados
                    actualizar(forzar: reporteActual.enlace != .enVivo) {
                        $0.enlace = .enVivo
                        $0.nivelDB = nivel
                        $0.callado = nivel < MotorEscucha.umbralCalladoDB
                        if nivel >= MotorEscucha.umbralCalladoDB { $0.ultimoSonido = llegada }
                        $0.enCola = enCola
                        $0.retardoTelefono = enCola + (tocar ? ReproductorPCM.retardoSalida : 0)
                        $0.pedazosTirados = tirados
                        $0.bytes += d.count
                    }
                }
                falla = .noDisponible("el deck cerró el audio")
            } catch {
                falla = (error as? ErrorAPI) ?? .respuestaRara("\(error)")
            }
            if Task.isCancelled { break }
            decodificador = DecodificadorPCM()
            switch r.tras(falla) {
            case .parar(let e):
                reproductor.parar()
                actualizar(forzar: true) { $0.enlace = .parado(e) }
                candado.withLock { tarea = nil }
                return
            case .reintentar(let espera):
                actualizar(forzar: true) { $0.enlace = .reintentando(en: espera, motivo: falla.mensaje); $0.callado = true; $0.nivelDB = -120 }
                do { try await dormir(espera) } catch { break }
            }
        }
    }

    public var reporteActual: ReporteEscucha { candado.withLock { reporte } }

    private func actualizar(forzar: Bool, _ cambio: (inout ReporteEscucha) -> Void) {
        let (copia, avisar) = candado.withLock { () -> (ReporteEscucha, Bool) in
            cambio(&reporte)
            let ahora = Date()
            let avisar = forzar || ahora.timeIntervalSince(ultimoAviso) >= 0.1
            if avisar { ultimoAviso = ahora }
            return (reporte, avisar)
        }
        if avisar { alReportar?(copia) }
    }
}
