import Foundation

/// Un evento de Server-Sent Events.
public struct EventoSSE: Equatable, Sendable {
    public var evento: String?
    public var datos: String
}

/// Parte un flujo SSE en eventos, pedazo a pedazo (un evento puede llegar partido en dos pedazos).
public struct LectorSSE: Sendable {
    private var pendiente = Data()
    private var evento: String?
    private var datos: [String] = []

    public init() {}

    /// Agrega bytes y devuelve los eventos completos (los que ya tuvieron su línea en blanco).
    public mutating func agregar(_ bytes: Data) -> [EventoSSE] {
        pendiente.append(bytes)
        var salida: [EventoSSE] = []
        while let i = pendiente.firstIndex(of: 0x0A) {
            var linea = pendiente[pendiente.startIndex..<i]
            pendiente = Data(pendiente[pendiente.index(after: i)...])
            if linea.last == 0x0D { linea = linea.dropLast() }
            let texto = String(decoding: linea, as: UTF8.self)
            if texto.isEmpty {
                if !datos.isEmpty || evento != nil {
                    salida.append(EventoSSE(evento: evento, datos: datos.joined(separator: "\n")))
                }
                evento = nil
                datos = []
            } else if texto.hasPrefix(":") {
                continue
            } else {
                let (campo, valor) = LectorSSE.campo(texto)
                switch campo {
                case "data": datos.append(valor)
                case "event": evento = valor
                default: break
                }
            }
        }
        // Una línea sin fin de más de 1 MB no es SSE: se tira para no crecer sin tope.
        if pendiente.count > 1 << 20 { pendiente.removeAll() }
        return salida
    }

    private static func campo(_ linea: String) -> (String, String) {
        guard let i = linea.firstIndex(of: ":") else { return (linea, "") }
        var valor = linea[linea.index(after: i)...]
        if valor.hasPrefix(" ") { valor = valor.dropFirst() }
        return (String(linea[..<i]), String(valor))
    }
}

/// Cuándo volver a intentar una conexión que se cayó, con espera creciente.
///
/// Fuera de la LAN no se reintenta sin fin: tras `maxFueraDeRed` fallas seguidas de «no se
/// llega», se para y se dice. Una ficha mala o un `Host` ajeno tampoco se arreglan reintentando.
public struct Reintentos: Sendable {
    public var esperas: [TimeInterval] = [0.5, 1, 2, 4, 8, 15]
    public var maxFueraDeRed = 3
    private(set) var intentos = 0
    private(set) var fueraDeRedSeguidos = 0

    public enum Decision: Equatable, Sendable {
        case reintentar(TimeInterval)
        case parar(ErrorAPI)
    }

    public init() {}

    /// Llegó algo: se olvidan las fallas.
    public mutating func exito() {
        intentos = 0
        fueraDeRedSeguidos = 0
    }

    public mutating func tras(_ error: ErrorAPI) -> Decision {
        switch error {
        case .sinFicha, .prohibido, .noExiste, .invalida:
            return .parar(error)
        case .fueraDeRed:
            fueraDeRedSeguidos += 1
            if fueraDeRedSeguidos >= maxFueraDeRed { return .parar(error) }
        default:
            fueraDeRedSeguidos = 0
        }
        let espera = esperas[min(intentos, esperas.count - 1)]
        intentos += 1
        return .reintentar(espera)
    }
}

/// Cómo va una conexión que se mantiene viva (el flujo de estado o el audio).
public enum EstadoEnlace: Equatable, Sendable {
    case apagado
    case conectando
    case enVivo
    /// Se cayó y se vuelve a intentar en `en` segundos.
    case reintentando(en: TimeInterval, motivo: String)
    /// Se dejó de intentar (fuera de la red, ficha mala…): hace falta que alguien haga algo.
    case parado(ErrorAPI)

    public var enVivo: Bool { self == .enVivo }
}

/// El estado del deck en vivo (`GET /api/v1/estado/flujo`), con reconexión sola.
public final class FlujoEstado: @unchecked Sendable {
    public enum Suceso: Sendable {
        case enlace(EstadoEnlace)
        case estado(EstadoEscaner)
    }

    private let abrir: @Sendable () -> AsyncThrowingStream<FlujoHTTP.Evento, Error>
    private let dormir: @Sendable (TimeInterval) async throws -> Void
    public var reintentos = Reintentos()

    public init(cliente: ClienteAPI) {
        let peticion = cliente.peticionFlujoEstado()
        let conexion = cliente.conexion
        abrir = { FlujoHTTP.abrir(peticion, conexion: conexion) }
        dormir = { try await Task.sleep(nanoseconds: UInt64($0 * 1e9)) }
    }

    /// Para las pruebas: otro modo de abrir y de esperar.
    public init(abrir: @escaping @Sendable () -> AsyncThrowingStream<FlujoHTTP.Evento, Error>, dormir: @escaping @Sendable (TimeInterval) async throws -> Void) {
        self.abrir = abrir
        self.dormir = dormir
    }

    /// Los sucesos hasta que se cancele la tarea que los lee o se pare (`.parado`).
    public func sucesos() -> AsyncStream<Suceso> {
        AsyncStream { continuacion in
            let tarea = Task { [self] in
                var r = reintentos
                let decodificador = JSONDecoder()
                while !Task.isCancelled {
                    continuacion.yield(.enlace(.conectando))
                    var lector = LectorSSE()
                    var vivo = false
                    var falla: ErrorAPI
                    do {
                        for try await case .datos(let d) in abrir() {
                            for ev in lector.agregar(d) {
                                if ev.evento == "fin" {
                                    // dogma cerró su flujo (se apagó o reinició).
                                    continue
                                }
                                guard let estado = try? decodificador.decode(EstadoEscaner.self, from: Data(ev.datos.utf8)) else { continue }
                                if !vivo {
                                    vivo = true
                                    r.exito()
                                    continuacion.yield(.enlace(.enVivo))
                                }
                                continuacion.yield(.estado(estado))
                            }
                        }
                        falla = .noDisponible("el deck cerró el flujo de estado (¿se reinició dogma?)")
                    } catch {
                        falla = (error as? ErrorAPI) ?? .respuestaRara("\(error)")
                    }
                    if Task.isCancelled { break }
                    switch r.tras(falla) {
                    case .parar(let e):
                        continuacion.yield(.enlace(.parado(e)))
                        continuacion.finish()
                        return
                    case .reintentar(let espera):
                        continuacion.yield(.enlace(.reintentando(en: espera, motivo: falla.mensaje)))
                        do { try await dormir(espera) } catch { break }
                    }
                }
                continuacion.yield(.enlace(.apagado))
                continuacion.finish()
            }
            continuacion.onTermination = { _ in tarea.cancel() }
        }
    }
}
