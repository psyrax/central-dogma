import Foundation
import Security

/// La ficha vive solo en el Llavero (Keychain), una por deck (cuenta = `anfitrión:puerto`).
///
/// Accesible después del primer desbloqueo y solo en este equipo: así la reconexión del audio
/// funciona con la pantalla bloqueada, y la ficha no viaja en respaldos a otro teléfono.
public struct Llavero: Sendable {
    public let servicio: String

    public init(servicio: String = "cc.psyrax.central-dogma.ficha-control") {
        self.servicio = servicio
    }

    public enum Fallo: Error, Equatable {
        case llavero(OSStatus)
    }

    private func consulta(_ cuenta: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: servicio, kSecAttrAccount as String: cuenta]
    }

    public func guardar(_ ficha: Ficha, cuenta: String) throws {
        let datos = Data(ficha.valor.utf8)
        let actualizar: [String: Any] = [kSecValueData as String: datos, kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        let estado = SecItemUpdate(consulta(cuenta) as CFDictionary, actualizar as CFDictionary)
        if estado == errSecItemNotFound {
            var nuevo = consulta(cuenta)
            nuevo.merge(actualizar) { _, b in b }
            let alta = SecItemAdd(nuevo as CFDictionary, nil)
            guard alta == errSecSuccess else { throw Fallo.llavero(alta) }
        } else if estado != errSecSuccess {
            throw Fallo.llavero(estado)
        }
    }

    public func leer(cuenta: String) throws -> Ficha? {
        var q = consulta(cuenta)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var resultado: CFTypeRef?
        let estado = SecItemCopyMatching(q as CFDictionary, &resultado)
        if estado == errSecItemNotFound { return nil }
        guard estado == errSecSuccess, let datos = resultado as? Data, let texto = String(data: datos, encoding: .utf8) else {
            throw Fallo.llavero(estado)
        }
        return Ficha(texto)
    }

    public func borrar(cuenta: String) throws {
        let estado = SecItemDelete(consulta(cuenta) as CFDictionary)
        guard estado == errSecSuccess || estado == errSecItemNotFound else { throw Fallo.llavero(estado) }
    }
}
