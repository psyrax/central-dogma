import Foundation

/// La bitácora del agente, lista para leerse en el teléfono: cada orden junto con la respuesta que
/// recibió, la narración aparte y el cierre al final. Sirve igual para los pasos de una
/// exploración (`GET /api/v1/exploracion/<id>`) que para la bitácora corta del estado en vivo.
///
/// Todo el texto puede citar lo captado del aire: es dato, se pinta tal cual.
public enum EntradaAgente: Equatable, Sendable, Identifiable {
    /// Lo que el agente dice que está haciendo.
    case narracion(id: Int, texto: String)
    /// Una orden y, si llegó, su respuesta.
    case orden(id: Int, orden: String, respuesta: String?, error: Bool)
    /// Una respuesta suelta (su orden quedó fuera de la ventana).
    case respuesta(id: Int, texto: String, error: Bool)
    case cierre(id: Int, texto: String, error: Bool)

    public var id: Int {
        switch self {
        case .narracion(let i, _), .orden(let i, _, _, _), .respuesta(let i, _, _), .cierre(let i, _, _): return i
        }
    }
}

public enum Bitacora {
    /// (tipo, texto, error) en orden de tiempo → entradas agrupadas, también en orden de tiempo.
    /// El `id` es la posición del primer paso de cada entrada: estable mientras la lista solo crece.
    public static func agrupar(_ pasos: [(tipo: String?, texto: String?, error: Bool)]) -> [EntradaAgente] {
        var l: [EntradaAgente] = []
        for (i, p) in pasos.enumerated() {
            let texto = p.texto ?? ""
            switch p.tipo {
            case "orden":
                l.append(.orden(id: i, orden: texto, respuesta: nil, error: false))
            case "respuesta":
                if case .orden(let id, let orden, nil, _)? = l.last {
                    l[l.count - 1] = .orden(id: id, orden: orden, respuesta: texto, error: p.error || pareceNegado(texto))
                } else {
                    l.append(.respuesta(id: i, texto: texto, error: p.error || pareceNegado(texto)))
                }
            case "cierre":
                l.append(.cierre(id: i, texto: texto.isEmpty ? "la exploración cerró" : texto, error: p.error))
            default:
                if !texto.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    l.append(.narracion(id: i, texto: texto))
                }
            }
        }
        return l
    }

    /// La guardia del agente contesta «NEGADO»: se marca como error para que se vea.
    static func pareceNegado(_ t: String) -> Bool {
        t.hasPrefix("deck guardia: NEGADO")
    }

    /// Si la respuesta es JSON, la misma con sangría (para leerla en el teléfono); si no, `nil`.
    /// Con tope: una respuesta enorme se deja como vino.
    public static func jsonLegible(_ t: String) -> String? {
        let s = t.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.count < 40_000, let c = s.first, c == "{" || c == "[" else { return nil }
        guard let objeto = try? JSONSerialization.jsonObject(with: Data(s.utf8), options: [.fragmentsAllowed]),
              let datos = try? JSONSerialization.data(withJSONObject: objeto, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else { return nil }
        return String(decoding: datos, as: UTF8.self)
    }
}
