import Foundation

/// Una respuesta HTTP que llega por pedazos (SSE, audio chunked), entregada en cuanto llega.
///
/// Se usa el delegado de `URLSession` y no `bytes(for:)`: así cada pedazo del deck (~40 ms de
/// audio) llega entero y sin iterar byte por byte.
public final class FlujoHTTP: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    public enum Evento: Sendable {
        case datos(Data)
    }

    private let continuacion: AsyncThrowingStream<Evento, Error>.Continuation
    private let conexion: Conexion
    private var sesion: URLSession!
    private var tarea: URLSessionDataTask?
    private let candado = NSLock()
    private var codigo = 0
    private var cuerpoDeError = Data()

    /// Abre la petición. El flujo termina con `ErrorAPI` si el deck dice que no (4xx/5xx) o si se
    /// corta la red, y sin error si el deck cerró limpio. Cancelar la tarea que lo consume cierra
    /// la conexión.
    public static func abrir(_ peticion: URLRequest, conexion: Conexion, configuracion: URLSessionConfiguration? = nil) -> AsyncThrowingStream<Evento, Error> {
        AsyncThrowingStream(bufferingPolicy: .unbounded) { continuacion in
            let f = FlujoHTTP(continuacion: continuacion, conexion: conexion)
            let c = configuracion ?? ClienteAPI.configuracion()
            c.timeoutIntervalForRequest = peticion.timeoutInterval
            c.timeoutIntervalForResource = 7 * 24 * 3600
            let cola = OperationQueue()
            cola.maxConcurrentOperationCount = 1
            cola.qualityOfService = .userInitiated
            f.sesion = URLSession(configuration: c, delegate: f, delegateQueue: cola)
            let t = f.sesion.dataTask(with: peticion)
            f.tarea = t
            continuacion.onTermination = { _ in
                t.cancel()
                f.sesion.invalidateAndCancel()
            }
            t.resume()
        }
    }

    private init(continuacion: AsyncThrowingStream<Evento, Error>.Continuation, conexion: Conexion) {
        self.continuacion = continuacion
        self.conexion = conexion
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let c = (response as? HTTPURLResponse)?.statusCode ?? 0
        candado.withLock { codigo = c }
        completionHandler(.allow)
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let c = candado.withLock { codigo }
        if (200..<300).contains(c) {
            continuacion.yield(.datos(data))
        } else {
            candado.withLock { if cuerpoDeError.count < 4096 { cuerpoDeError.append(data) } }
        }
    }

    public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let (c, cuerpo) = candado.withLock { (codigo, cuerpoDeError) }
        if let error {
            if (error as? URLError)?.code == .cancelled {
                continuacion.finish()
            } else {
                continuacion.finish(throwing: ErrorAPI.de(error, conexion: conexion))
            }
        } else if !(200..<300).contains(c) {
            continuacion.finish(throwing: ErrorAPI.de(codigo: c, cuerpo: cuerpo))
        } else {
            continuacion.finish()
        }
        session.finishTasksAndInvalidate()
    }
}
