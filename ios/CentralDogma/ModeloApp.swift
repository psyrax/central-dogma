import DogmaKit
import Foundation
import Observation
import os

/// El estado de la app: a qué deck se habla, la ficha, el estado en vivo y el audio.
@MainActor
@Observable
final class ModeloApp {
    static let registro = Logger(subsystem: "cc.psyrax.centraldogma", category: "app")

    // Conexión
    private(set) var conexion: Conexion
    private(set) var ficha: Ficha?
    private(set) var cliente: ClienteAPI
    private(set) var indice: Indice?

    // Estado en vivo
    private(set) var estado: EstadoEscaner?
    private(set) var enlace: EstadoEnlace = .apagado
    private(set) var ultimaLlegada: Date?
    private var tareaFlujo: Task<Void, Never>?

    // Lo que contestó la última orden (o por qué no)
    var aviso: Aviso?

    // Audio
    private(set) var escucha = ReporteEscucha()
    private(set) var escuchando = false
    var volumenLocal: Float = 1 { didSet { motor?.reproductor.volumen = volumenLocal } }
    var tasaAudio: Int {
        didSet {
            UserDefaults.standard.set(tasaAudio, forKey: "tasaAudio")
            if escuchando { detenerEscucha(); iniciarEscucha() }
        }
    }
    private var motor: MotorEscucha?
    let salida = SalidaDeAudio()

    // Memorias del sintonizador
    private(set) var memorias: [Memoria] = []

    private let llavero = Llavero()

    struct Aviso: Identifiable, Equatable {
        let id = UUID()
        let texto: String
        let malo: Bool
    }

    init() {
        let guardada = UserDefaults.standard.string(forKey: "conexion").flatMap(Conexion.init(texto:)) ?? .deFabrica
        conexion = guardada
        let f = try? Llavero().leer(cuenta: guardada.cuenta)
        ficha = f
        cliente = ClienteAPI(conexion: guardada, ficha: f)
        let t = UserDefaults.standard.integer(forKey: "tasaAudio")
        tasaAudio = [48_000, 24_000, 16_000].contains(t) ? t : 24_000
        salida.modelo = self
        #if DEBUG
        ensayoEnSimulador()
        #endif
    }

    #if DEBUG
    /// Solo en compilaciones de prueba: el deck y la ficha desde el entorno
    /// (`SIMCTL_CHILD_DOGMA_DECK`, `SIMCTL_CHILD_DOGMA_FICHA_ARCHIVO` al lanzar con `simctl`), para
    /// capturar pantallas sin teclear. La ficha se lee de un archivo y va directo al Llavero.
    private func ensayoEnSimulador() {
        let e = ProcessInfo.processInfo.environment
        if let c = e["DOGMA_DECK"].flatMap(Conexion.init(texto:)) {
            conexion = c
            UserDefaults.standard.set(c.texto, forKey: "conexion")
        }
        if let ruta = e["DOGMA_FICHA_ARCHIVO"], let t = try? String(contentsOfFile: ruta, encoding: .utf8), let f = Ficha(t) {
            try? llavero.guardar(f, cuenta: conexion.cuenta)
        }
        ficha = try? llavero.leer(cuenta: conexion.cuenta)
        cliente = ClienteAPI(conexion: conexion, ficha: ficha)
    }
    #endif

    var hayControl: Bool { ficha != nil }

    // MARK: - Conexión

    func arrancar() {
        Task { await probar() }
        abrirFlujo()
    }

    /// Cambia de deck. La ficha es por deck: se lee la que haya guardada para ese.
    func cambiar(conexion nueva: Conexion) {
        guard nueva != conexion else { return }
        conexion = nueva
        UserDefaults.standard.set(nueva.texto, forKey: "conexion")
        ficha = try? llavero.leer(cuenta: nueva.cuenta)
        rehacerCliente()
    }

    /// Guarda la ficha en el Llavero. Devuelve el error para pintarlo, o `nil`.
    func guardarFicha(_ texto: String) -> String? {
        guard let f = Ficha(texto) else { return "la ficha son 64 dígitos hex (la que deja dogma-web --renovar-ficha-control)" }
        do {
            try llavero.guardar(f, cuenta: conexion.cuenta)
        } catch {
            return "no se pudo guardar en el Llavero (\(error))"
        }
        ficha = f
        rehacerCliente()
        return nil
    }

    func borrarFicha() {
        try? llavero.borrar(cuenta: conexion.cuenta)
        ficha = nil
        rehacerCliente()
    }

    private func rehacerCliente() {
        cliente = ClienteAPI(conexion: conexion, ficha: ficha)
        let sonaba = escuchando
        detenerEscucha()
        abrirFlujo()
        Task { await probar() }
        if sonaba, ficha != nil { iniciarEscucha() }
    }

    /// `GET /api/v1/`: ¿llega el deck y tiene el control encendido?
    @discardableResult
    func probar() async -> ErrorAPI? {
        do {
            indice = try await cliente.obtener("")
            return nil
        } catch {
            indice = nil
            return error as? ErrorAPI ?? .respuestaRara("\(error)")
        }
    }

    func abrirFlujo() {
        tareaFlujo?.cancel()
        let flujo = FlujoEstado(cliente: cliente)
        tareaFlujo = Task { [weak self] in
            for await suceso in flujo.sucesos() {
                guard let self else { return }
                switch suceso {
                case .enlace(let e):
                    self.enlace = e
                case .estado(let e):
                    self.estado = e
                    self.ultimaLlegada = Date()
                    self.salida.actualizarPantallaDeBloqueo()
                }
            }
        }
    }

    /// Al volver a primer plano o cambiar de red: si el flujo se había parado, se reabre.
    func revivir() {
        switch enlace {
        case .parado, .apagado: abrirFlujo()
        default: break
        }
        if escuchando, case .parado = escucha.enlace { detenerEscucha(); iniciarEscucha() }
    }

    // MARK: - Órdenes

    /// Manda una orden de control y pinta lo que contestó el deck.
    @discardableResult
    func ordenar(_ ruta: String, _ cuerpo: JSONValor = .objeto([:]), exito: String? = nil) async -> JSONValor? {
        do {
            let r = try await cliente.ordenar(ruta, cuerpo)
            let nota = r["nota"]?.texto ?? r["aviso"]?.texto
            if let t = exito ?? nota { aviso = Aviso(texto: t, malo: false) }
            return r
        } catch {
            let e = error as? ErrorAPI ?? .respuestaRara("\(error)")
            aviso = Aviso(texto: e.mensaje, malo: true)
            return nil
        }
    }

    // MARK: - Sistema (con su historia corta)

    private(set) var sistema: EstadoSistema?
    private(set) var historiaSistema = HistoriaSistema()

    /// `GET /api/v1/sistema`. Cada lectura buena suma una muestra a la gráfica de los últimos
    /// minutos (se junta mientras la pantalla SISTEMA está a la vista: no gasta nada si no).
    func cargarSistema() async throws {
        let s: EstadoSistema = try await cliente.obtener("sistema")
        sistema = s
        if let e = s.equipo { historiaSistema.agregar(MuestraSistema(cuando: Date(), equipo: e)) }
    }

    func cargarMemorias() async {
        do {
            let l: ListaMemorias = try await cliente.obtener("memorias")
            memorias = l.memorias
        } catch {
            // Sin dogma corriendo no hay memorias: la lista se queda como estaba.
        }
    }

    // MARK: - Audio

    func alternarEscucha() {
        escuchando ? detenerEscucha() : iniciarEscucha()
    }

    func iniciarEscucha() {
        guard ficha != nil else {
            aviso = Aviso(texto: "el audio pide la ficha de control: ponla en Conexión", malo: true)
            return
        }
        guard !escuchando else { return }
        do {
            try salida.activarSesion()
        } catch {
            aviso = Aviso(texto: "no se pudo abrir el audio del teléfono: \(error.localizedDescription)", malo: true)
            return
        }
        let m = MotorEscucha(cliente: cliente, tasa: tasaAudio)
        m.reproductor.volumen = volumenLocal
        m.alReportar = { [weak self] r in
            Task { @MainActor in self?.recibir(r) }
        }
        motor = m
        escuchando = true
        m.iniciar()
        salida.actualizarPantallaDeBloqueo()
        Self.registro.info("escucha: iniciada a \(self.tasaAudio) Hz en \(self.conexion.texto, privacy: .public)")
    }

    func detenerEscucha() {
        motor?.detener()
        motor = nil
        escuchando = false
        escucha = ReporteEscucha()
        salida.desactivarSesion()
        salida.actualizarPantallaDeBloqueo()
    }

    /// Tras una interrupción o un cambio de salida.
    func reanudarSalida() { motor?.reanudarSalida() }

    private func recibir(_ r: ReporteEscucha) {
        guard escuchando else { return }
        let antes = escucha.enlace
        escucha = r
        if case .parado(let e) = r.enlace, antes != r.enlace {
            aviso = Aviso(texto: "el audio se detuvo: \(e.mensaje)", malo: true)
            escuchando = false
            motor = nil
            salida.desactivarSesion()
        }
        if antes != r.enlace { salida.actualizarPantallaDeBloqueo() }
    }
}
