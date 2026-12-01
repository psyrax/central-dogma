import DogmaKit
import Foundation
import XCTest

/// Lee una muestra capturada de la API real (`CentralDogmaTests/Muestras`).
func muestra(_ nombre: String) throws -> Data {
    let bundle = Bundle(for: SoloParaElBundle.self)
    guard let url = bundle.url(forResource: nombre, withExtension: nil, subdirectory: "Muestras") ?? bundle.url(forResource: nombre, withExtension: nil) else {
        throw XCTSkip("falta la muestra \(nombre)")
    }
    return try Data(contentsOf: url)
}

final class SoloParaElBundle {}

/// Un deck falso para `URLSession`: cada prueba dice qué contesta y ve lo que se pidió.
final class DeckFalso: URLProtocol {
    struct Respuesta {
        var codigo = 200
        var cabeceras: [String: String] = ["Content-Type": "application/json"]
        var pedazos: [Data] = []
        /// Al final, en vez de cerrar limpio, falla con este error.
        var error: Error?
    }

    nonisolated(unsafe) static var responder: (URLRequest) -> Respuesta = { _ in Respuesta() }
    nonisolated(unsafe) static var pedidas: [URLRequest] = []
    static let candado = NSLock()

    static func configuracion() -> URLSessionConfiguration {
        let c = ClienteAPI.configuracion()
        c.protocolClasses = [DeckFalso.self]
        return c
    }

    static func reiniciar(_ r: @escaping (URLRequest) -> Respuesta) {
        candado.withLock {
            responder = r
            pedidas = []
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var pedida = request
        // URLSession pasa el cuerpo como flujo: se lee para que la prueba lo vea.
        if pedida.httpBody == nil, let s = pedida.httpBodyStream {
            s.open()
            var datos = Data()
            var b = [UInt8](repeating: 0, count: 4096)
            while s.hasBytesAvailable { let n = s.read(&b, maxLength: b.count); if n <= 0 { break }; datos.append(b, count: n) }
            s.close()
            pedida.httpBody = datos
        }
        let r = DeckFalso.candado.withLock { () -> Respuesta in
            DeckFalso.pedidas.append(pedida)
            return DeckFalso.responder(pedida)
        }
        let http = HTTPURLResponse(url: request.url!, statusCode: r.codigo, httpVersion: "HTTP/1.1", headerFields: r.cabeceras)!
        client?.urlProtocol(self, didReceive: http, cacheStoragePolicy: .notAllowed)
        for p in r.pedazos { client?.urlProtocol(self, didLoad: p) }
        if let e = r.error {
            client?.urlProtocol(self, didFailWithError: e)
        } else {
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    override func stopLoading() {}
}

/// Un flujo de eventos armado a mano, para `FlujoEstado` y `MotorEscucha`.
func flujoDe(_ pedazos: [Data], terminaCon error: Error? = nil) -> AsyncThrowingStream<FlujoHTTP.Evento, Error> {
    AsyncThrowingStream { c in
        for p in pedazos { c.yield(.datos(p)) }
        c.finish(throwing: error)
    }
}

/// PCM S16LE de un tono, para alimentar al reproductor.
func tonoPCM(hz: Double, segundos: Double, tasa: Double, amplitud: Double = 0.5) -> Data {
    let n = Int(segundos * tasa)
    var d = Data(capacity: n * 2)
    for i in 0..<n {
        let v = Int16(amplitud * 32767 * sin(2 * .pi * hz * Double(i) / tasa))
        withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) }
    }
    return d
}
