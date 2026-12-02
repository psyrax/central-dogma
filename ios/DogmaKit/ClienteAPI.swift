import Foundation

/// A qué deck se habla: anfitrión (nombre `.local` o IP) y puerto. Solo HTTP en la LAN.
public struct Conexion: Codable, Equatable, Hashable, Sendable {
    public var anfitrion: String
    public var puerto: Int

    public static let deFabrica = Conexion(anfitrion: "terminal-dogma.local", puerto: 8737)

    public init(anfitrion: String, puerto: Int) {
        self.anfitrion = anfitrion.trimmingCharacters(in: .whitespacesAndNewlines)
        self.puerto = puerto
    }

    /// Lee «terminal-dogma.local», «192.0.2.20:8737» o «http://…:8737/». `nil` si no se entiende.
    public init?(texto: String) {
        var t = texto.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        for prefijo in ["http://", "https://"] where t.hasPrefix(prefijo) { t.removeFirst(prefijo.count) }
        while t.hasSuffix("/") { t.removeLast() }
        guard !t.isEmpty, !t.contains("/"), !t.contains("@"), !t.contains(" ") else { return nil }
        var nombre = t
        var puerto = Conexion.deFabrica.puerto
        if let i = t.lastIndex(of: ":"), !t.hasPrefix("[") {
            guard let p = Int(t[t.index(after: i)...]), (1...65535).contains(p) else { return nil }
            nombre = String(t[..<i])
            puerto = p
        }
        guard !nombre.isEmpty, nombre.allSatisfy({ $0.isLetter || $0.isNumber || ".-[]:".contains($0) }) else { return nil }
        self.init(anfitrion: nombre, puerto: puerto)
    }

    /// La cuenta en el Llavero.
    public var cuenta: String { "\(anfitrion):\(puerto)" }

    public var base: URL {
        var c = URLComponents()
        c.scheme = "http"
        c.host = anfitrion
        c.port = puerto
        c.path = "/"
        return c.url!
    }

    public var texto: String { "\(anfitrion):\(puerto)" }
}

/// Lo que puede salir mal al hablar con el deck, con un mensaje que dice qué hacer.
public enum ErrorAPI: Error, Equatable, Sendable {
    /// No se llega al deck (otra red, apagado, nombre que no resuelve). No se reintenta sin fin.
    case fueraDeRed(String)
    /// 401: falta la ficha de control o no es.
    case sinFicha(String)
    /// 403: `Host` ajeno o navegador.
    case prohibido(String)
    case noExiste(String)
    /// 409: ya hay una exploración, o no hay ninguna que parar.
    case conflicto(String)
    /// 503: `dogma` apagado, control apagado, o tope de oyentes/flujos.
    case noDisponible(String)
    /// 400: la orden no es válida (el error del control).
    case invalida(String)
    case otro(Int, String)
    /// Llegó algo que no se entiende.
    case respuestaRara(String)

    public var mensaje: String {
        switch self {
        case .fueraDeRed(let m), .sinFicha(let m), .prohibido(let m), .noExiste(let m), .conflicto(let m), .noDisponible(let m), .invalida(let m), .respuestaRara(let m):
            return m
        case .otro(let c, let m):
            return "\(c): \(m)"
        }
    }

    /// Del código HTTP y el cuerpo `{"ok": false, "error": "…"}` del deck.
    public static func de(codigo: Int, cuerpo: Data) -> ErrorAPI {
        let texto: String = {
            if let v = try? JSONDecoder().decode(JSONValor.self, from: cuerpo), let e = v["error"]?.texto { return e }
            let crudo = String(decoding: cuerpo.prefix(300), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            return crudo.isEmpty ? HTTPURLResponse.localizedString(forStatusCode: codigo) : crudo
        }()
        switch codigo {
        case 400: return .invalida(texto)
        case 401: return .sinFicha(texto.isEmpty ? "hace falta la ficha de control" : texto)
        case 403: return .prohibido(texto)
        case 404: return .noExiste(texto)
        case 409: return .conflicto(texto)
        case 503: return .noDisponible(texto)
        default: return .otro(codigo, texto)
        }
    }

    /// De un error de red de `URLSession`.
    public static func de(_ error: Error, conexion: Conexion) -> ErrorAPI {
        if let e = error as? ErrorAPI { return e }
        guard let u = error as? URLError else { return .respuestaRara(error.localizedDescription) }
        switch u.code {
        case .cannotFindHost, .dnsLookupFailed:
            return .fueraDeRed("el deck no está en esta red: \(conexion.anfitrion) no aparece. Conéctate al wifi de casa, o escribe su IP en Conexión")
        case .cannotConnectToHost:
            return .fueraDeRed("el deck no contesta en \(conexion.texto): ¿está encendido dogma-web (con --escucha 0.0.0.0:8737)?")
        case .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff:
            return .fueraDeRed("el teléfono no tiene red: el deck no está en esta red")
        case .timedOut:
            return .fueraDeRed("el deck no contestó a tiempo (\(conexion.texto)): ¿estás en la misma red?")
        case .networkConnectionLost:
            return .fueraDeRed("se cortó la conexión con el deck")
        case .appTransportSecurityRequiresSecureConnection:
            return .prohibido("iOS no deja usar HTTP con esa dirección: usa la IP de la LAN o el nombre .local")
        default:
            return .fueraDeRed("no se llega al deck (\(u.code.rawValue)): \(u.localizedDescription)")
        }
    }

    public var esFueraDeRed: Bool { if case .fueraDeRed = self { return true } else { return false } }
}

/// Cliente de la API `/api/v1/` de `dogma-web`.
///
/// - Lectura (`GET`) y control (`POST`/`DELETE`) con `Authorization: Bearer <ficha de control>`
///   (la de control también abre la lectura).
/// - Sin galletas, sin caché y sin `Origin` (el deck rechaza las peticiones de navegador).
public final class ClienteAPI: @unchecked Sendable {
    public let conexion: Conexion
    let ficha: Ficha?
    let sesion: URLSession
    let sesionLarga: URLSession

    public var tieneFicha: Bool { ficha != nil }

    /// Configuración para peticiones cortas: sin galletas ni caché, 8 s de espera.
    public static func configuracion() -> URLSessionConfiguration {
        let c = URLSessionConfiguration.ephemeral
        c.httpCookieStorage = nil
        c.httpShouldSetCookies = false
        c.urlCache = nil
        c.requestCachePolicy = .reloadIgnoringLocalCacheData
        c.timeoutIntervalForRequest = 8
        c.timeoutIntervalForResource = 30
        c.waitsForConnectivity = false
        return c
    }

    public init(conexion: Conexion, ficha: Ficha?, configuracion: URLSessionConfiguration = ClienteAPI.configuracion()) {
        self.conexion = conexion
        self.ficha = ficha
        self.sesion = URLSession(configuration: configuracion)
        // Para lo que tarda (demodular una escucha): la misma configuración con más tiempo.
        let larga = configuracion.copy() as! URLSessionConfiguration
        larga.timeoutIntervalForRequest = 90
        larga.timeoutIntervalForResource = 120
        self.sesionLarga = URLSession(configuration: larga)
    }

    deinit {
        sesion.finishTasksAndInvalidate()
        sesionLarga.finishTasksAndInvalidate()
    }

    /// La petición armada: URL bajo `/api/v1/`, cabeceras, cuerpo JSON.
    public func peticion(_ metodo: String, _ ruta: String, cuerpo: JSONValor? = nil, consulta: [URLQueryItem] = []) -> URLRequest {
        var c = URLComponents(url: conexion.base, resolvingAgainstBaseURL: false)!
        c.path = ruta.hasPrefix("/") ? ruta : "/api/v1/" + ruta
        if !consulta.isEmpty { c.queryItems = consulta }
        var r = URLRequest(url: c.url!)
        r.httpMethod = metodo
        r.httpShouldHandleCookies = false
        r.setValue("application/json", forHTTPHeaderField: "Accept")
        if let ficha { r.setValue(ficha.cabecera, forHTTPHeaderField: "Authorization") }
        if let cuerpo {
            r.httpBody = try? JSONEncoder().encode(cuerpo)
            r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        } else if metodo == "POST" {
            r.httpBody = Data("{}".utf8)
            r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return r
    }

    /// Hace la petición y devuelve el cuerpo si fue 2xx; si no, el error del deck.
    public func pedir(_ metodo: String, _ ruta: String, cuerpo: JSONValor? = nil, consulta: [URLQueryItem] = []) async throws -> Data {
        let r = peticion(metodo, ruta, cuerpo: cuerpo, consulta: consulta)
        let datos: Data
        let respuesta: URLResponse
        do {
            (datos, respuesta) = try await sesion.data(for: r)
        } catch {
            throw ErrorAPI.de(error, conexion: conexion)
        }
        guard let http = respuesta as? HTTPURLResponse else { throw ErrorAPI.respuestaRara("el deck contestó algo que no es HTTP") }
        guard (200..<300).contains(http.statusCode) else { throw ErrorAPI.de(codigo: http.statusCode, cuerpo: datos) }
        return datos
    }

    public func obtener<T: Decodable>(_ ruta: String, como: T.Type = T.self, consulta: [URLQueryItem] = []) async throws -> T {
        let datos = try await pedir("GET", ruta, consulta: consulta)
        do {
            return try JSONDecoder().decode(T.self, from: datos)
        } catch {
            throw ErrorAPI.respuestaRara("no entendí lo que contestó \(ruta): \(error)")
        }
    }

    /// Una orden de control (`POST /api/v1/<ruta>`). Devuelve la respuesta del deck.
    @discardableResult
    public func ordenar(_ ruta: String, _ cuerpo: JSONValor = .objeto([:])) async throws -> JSONValor {
        guard ficha != nil else { throw ErrorAPI.sinFicha("sin ficha de control la app es de solo lectura: ponla en Conexión") }
        let datos = try await pedir("POST", ruta, cuerpo: cuerpo)
        return (try? JSONDecoder().decode(JSONValor.self, from: datos)) ?? .nulo
    }

    /// Descarga un archivo del deck (p. ej. el WAV de un boletín).
    public func descargar(_ rutaAbsoluta: String) async throws -> Data {
        try await pedir("GET", rutaAbsoluta)
    }

    /// El WAV de una escucha grabada (`GET /api/v1/escucha/<archivo>/audio`). El deck lo
    /// demodula (y antes la analiza): se le da hasta 90 s. Si el análisis la marca privada, el
    /// deck contesta 403 «comunicación privada: solo metadatos» → `ErrorAPI.prohibido`.
    public func audioEscucha(_ archivo: String) async throws -> Data {
        guard Escuchas.nombreValido(archivo) else { throw ErrorAPI.noExiste("«\(archivo)» no es el nombre de una escucha") }
        var r = peticion("GET", "escucha/\(archivo)/audio")
        r.setValue("audio/wav", forHTTPHeaderField: "Accept")
        r.timeoutInterval = 90
        let datos: Data
        let respuesta: URLResponse
        do {
            (datos, respuesta) = try await sesionLarga.data(for: r)
        } catch {
            throw ErrorAPI.de(error, conexion: conexion)
        }
        guard let http = respuesta as? HTTPURLResponse else { throw ErrorAPI.respuestaRara("el deck contestó algo que no es HTTP") }
        guard (200..<300).contains(http.statusCode) else { throw ErrorAPI.de(codigo: http.statusCode, cuerpo: datos) }
        return datos
    }

    /// La petición del flujo de estado (SSE).
    public func peticionFlujoEstado() -> URLRequest {
        var r = peticion("GET", "estado/flujo")
        r.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        r.timeoutInterval = 10
        return r
    }

    /// La petición del audio en vivo: PCM S16LE crudo, mono.
    public func peticionAudio(tasa: Int) -> URLRequest {
        var r = peticion("GET", "audio", consulta: [URLQueryItem(name: "tasa", value: String(tasa)), URLQueryItem(name: "formato", value: "pcm")])
        r.setValue("application/octet-stream", forHTTPHeaderField: "Accept")
        // El deck manda algo cada ≤ 250 ms (silencio si no hay señal): 5 s sin nada es que se cortó.
        r.timeoutInterval = 5
        return r
    }
}
