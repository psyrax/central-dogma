import Foundation

/// Un JSON cualquiera: para cuerpos de órdenes y para los campos cuya forma cambia (p. ej.
/// `alerta`, `radio`) sin que un campo nuevo del deck rompa la app.
public enum JSONValor: Codable, Equatable, Hashable, Sendable {
    case nulo
    case booleano(Bool)
    case numero(Double)
    case texto(String)
    case lista([JSONValor])
    case objeto([String: JSONValor])

    public init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .nulo }
        else if let b = try? c.decode(Bool.self) { self = .booleano(b) }
        else if let n = try? c.decode(Double.self) { self = .numero(n) }
        else if let t = try? c.decode(String.self) { self = .texto(t) }
        else if let l = try? c.decode([JSONValor].self) { self = .lista(l) }
        else { self = .objeto(try c.decode([String: JSONValor].self)) }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .nulo: try c.encodeNil()
        case .booleano(let b): try c.encode(b)
        case .numero(let n):
            if n == n.rounded(), abs(n) < 1e15 { try c.encode(Int64(n)) } else { try c.encode(n) }
        case .texto(let t): try c.encode(t)
        case .lista(let l): try c.encode(l)
        case .objeto(let o): try c.encode(o)
        }
    }

    public subscript(_ clave: String) -> JSONValor? {
        if case .objeto(let o) = self { return o[clave] } else { return nil }
    }

    public var texto: String? { if case .texto(let t) = self { return t } else { return nil } }
    public var numero: Double? { if case .numero(let n) = self { return n } else { return nil } }
    public var booleano: Bool? { if case .booleano(let b) = self { return b } else { return nil } }
    public var lista: [JSONValor]? { if case .lista(let l) = self { return l } else { return nil } }
    public var objeto: [String: JSONValor]? { if case .objeto(let o) = self { return o } else { return nil } }
    public var esNulo: Bool { self == .nulo }

    /// Para mostrar un valor suelto como texto.
    public var resumen: String {
        switch self {
        case .nulo: return "—"
        case .booleano(let b): return b ? "sí" : "no"
        case .numero(let n): return n == n.rounded() && abs(n) < 1e12 ? String(Int64(n)) : String(format: "%.3g", n)
        case .texto(let t): return t
        case .lista(let l): return l.map(\.resumen).joined(separator: ", ")
        case .objeto(let o): return o.keys.sorted().map { "\($0): \(o[$0]!.resumen)" }.joined(separator: " · ")
        }
    }
}

extension JSONValor: ExpressibleByDictionaryLiteral, ExpressibleByStringLiteral, ExpressibleByFloatLiteral, ExpressibleByIntegerLiteral, ExpressibleByBooleanLiteral, ExpressibleByArrayLiteral {
    public init(dictionaryLiteral elements: (String, JSONValor)...) { self = .objeto(Dictionary(uniqueKeysWithValues: elements)) }
    public init(stringLiteral value: String) { self = .texto(value) }
    public init(floatLiteral value: Double) { self = .numero(value) }
    public init(integerLiteral value: Int) { self = .numero(Double(value)) }
    public init(booleanLiteral value: Bool) { self = .booleano(value) }
    public init(arrayLiteral elements: JSONValor...) { self = .lista(elements) }
}
