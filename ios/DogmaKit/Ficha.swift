import CryptoKit
import Foundation

/// La ficha de control del deck (`~/.config/central-dogma/ficha-control` allá): 64 dígitos hex.
///
/// Nunca se muestra completa ni se escribe en un log. Para compararla con la del deck se usa su
/// huella, en el mismo formato que imprime `dogma-web --ficha-control`.
public struct Ficha: Equatable, Sendable {
    /// El texto tal cual, solo para la cabecera `Authorization`.
    let valor: String

    /// `nil` si no son 64 dígitos hex (después de quitar espacios y saltos de línea).
    public init?(_ texto: String) {
        let limpio = texto.trimmingCharacters(in: .whitespacesAndNewlines)
        guard Ficha.esValida(limpio) else { return nil }
        valor = limpio
    }

    public static func esValida(_ texto: String) -> Bool {
        texto.utf8.count == 64 && texto.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) || (65...70).contains($0) }
    }

    /// `64 caracteres, sha256 0123456789abcdef…`, igual que `dogma::huella::de_ficha`.
    public var huella: String {
        let hex = SHA256.hash(data: Data(valor.utf8)).map { String(format: "%02x", $0) }.joined()
        return "\(valor.count) caracteres, sha256 \(hex.prefix(16))…"
    }

    /// Lo único que se pinta de la ficha: sus últimos cuatro caracteres.
    public var enmascarada: String { "••••" + valor.suffix(4) }

    /// La cabecera `Authorization` completa.
    var cabecera: String { "Bearer \(valor)" }
}

extension Ficha: CustomStringConvertible, CustomDebugStringConvertible {
    // Que un `print(ficha)` o un volcado del depurador nunca la escriba.
    public var description: String { "Ficha(\(enmascarada))" }
    public var debugDescription: String { description }
}
