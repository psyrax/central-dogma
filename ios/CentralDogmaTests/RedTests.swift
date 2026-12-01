@testable import DogmaKit
import XCTest

final class FichaTests: XCTestCase {
    let ejemplo = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"

    func testValidaYLimpia() {
        XCTAssertNotNil(Ficha(ejemplo + "\n"))
        XCTAssertNil(Ficha("corta"))
        XCTAssertNil(Ficha(String(ejemplo.dropLast()) + "g"))
        XCTAssertNil(Ficha(ejemplo + "0"))
    }

    /// La misma huella que imprime `dogma-web --ficha-control` (`dogma::huella::de_ficha`).
    func testHuellaComoLaDelDeck() {
        XCTAssertEqual(Ficha(ejemplo)!.huella, "64 caracteres, sha256 2a8abfa8cb990629…")
    }

    func testNuncaSeImprimeCompleta() {
        let f = Ficha(ejemplo)!
        XCTAssertEqual(f.enmascarada, "••••eeff")
        XCTAssertFalse("\(f)".contains(ejemplo))
        XCTAssertFalse(String(reflecting: f).contains(ejemplo))
    }
}

final class LlaveroTests: XCTestCase {
    let llavero = Llavero(servicio: "cc.psyrax.central-dogma.pruebas")
    let cuenta = "prueba.local:8737"

    override func tearDown() { try? llavero.borrar(cuenta: cuenta) }

    func testGuardaLeeCambiaYBorra() throws {
        try llavero.borrar(cuenta: cuenta)
        XCTAssertNil(try llavero.leer(cuenta: cuenta))
        let a = Ficha(String(repeating: "a", count: 64))!
        let b = Ficha(String(repeating: "b", count: 64))!
        try llavero.guardar(a, cuenta: cuenta)
        XCTAssertEqual(try llavero.leer(cuenta: cuenta), a)
        try llavero.guardar(b, cuenta: cuenta)
        XCTAssertEqual(try llavero.leer(cuenta: cuenta), b, "guardar otra vez la reemplaza")
        XCTAssertNil(try llavero.leer(cuenta: "otro.local:8737"), "una ficha por deck")
        try llavero.borrar(cuenta: cuenta)
        XCTAssertNil(try llavero.leer(cuenta: cuenta))
        XCTAssertNoThrow(try llavero.borrar(cuenta: cuenta), "borrar lo que no hay no es error")
    }
}

final class ConexionTests: XCTestCase {
    func testLeeLoQueEscribeLaGente() {
        XCTAssertEqual(Conexion(texto: "terminal-dogma.local"), Conexion(anfitrion: "terminal-dogma.local", puerto: 8737))
        XCTAssertEqual(Conexion(texto: " 192.0.2.20:9000 "), Conexion(anfitrion: "192.0.2.20", puerto: 9000))
        XCTAssertEqual(Conexion(texto: "http://Terminal-Dogma.local:8737/"), Conexion(anfitrion: "terminal-dogma.local", puerto: 8737))
        XCTAssertNil(Conexion(texto: ""))
        XCTAssertNil(Conexion(texto: "deck:99999"))
        XCTAssertNil(Conexion(texto: "usuario@deck"))
        XCTAssertNil(Conexion(texto: "deck/ruta"))
        XCTAssertEqual(Conexion.deFabrica.base.absoluteString, "http://terminal-dogma.local:8737/")
    }
}

final class ClienteTests: XCTestCase {
    let ficha = Ficha("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff")!
    let deck = Conexion(anfitrion: "192.0.2.20", puerto: 8737)

    func cliente(ficha: Ficha?) -> ClienteAPI { ClienteAPI(conexion: deck, ficha: ficha, configuracion: DeckFalso.configuracion()) }

    /// Lo que el deck exige del control: Bearer, sin Origin, sin galletas, Host = la IP.
    func testLaOrdenLlevaLaFichaYNoPareceNavegador() async throws {
        DeckFalso.reiniciar { _ in .init(pedazos: [Data(#"{"ok":true,"fijada_mhz":96.1,"nota":"llega al terminar el plan"}"#.utf8)]) }
        let r = try await cliente(ficha: ficha).ordenar("fijar", ["mhz": 96.1])
        XCTAssertEqual(r["fijada_mhz"]?.numero, 96.1)
        let p = try XCTUnwrap(DeckFalso.pedidas.first)
        XCTAssertEqual(p.httpMethod, "POST")
        XCTAssertEqual(p.url?.absoluteString, "http://192.0.2.20:8737/api/v1/fijar")
        XCTAssertEqual(p.value(forHTTPHeaderField: "Authorization"), "Bearer \(ficha.valor)")
        XCTAssertNil(p.value(forHTTPHeaderField: "Origin"))
        XCTAssertNil(p.value(forHTTPHeaderField: "Cookie"))
        XCTAssertEqual(try JSONDecoder().decode(JSONValor.self, from: p.httpBody ?? Data()), ["mhz": 96.1])
        XCTAssertLessThanOrEqual(p.httpBody?.count ?? 0, 4096, "el deck pone tope de 4096 bytes al cuerpo")
    }

    func testSinFichaNoSeMandaNada() async {
        DeckFalso.reiniciar { _ in .init() }
        do {
            try await cliente(ficha: nil).ordenar("barrer")
            XCTFail("sin ficha no debe mandarse la orden")
        } catch {
            XCTAssertEqual((error as? ErrorAPI).map { if case .sinFicha = $0 { return true } else { return false } }, true)
        }
        XCTAssertTrue(DeckFalso.pedidas.isEmpty)
    }

    func testLosErroresDelDeckDicenQueHacer() async {
        let casos: [(Int, String)] = [
            (401, "esa no es la ficha de control"),
            (403, "el control no se usa desde un navegador: usa curl, un script o dogma-mcp"),
            (409, "ya hay una exploración en curso"),
            (503, "control apagado: no hay ficha de control. Créala en el deck con: dogma-web --renovar-ficha-control (vale sin reiniciar)"),
            (400, "el dial es del sintonizador y no está abierto: primero «sintonizar [MHz]»"),
        ]
        for (codigo, texto) in casos {
            DeckFalso.reiniciar { _ in .init(codigo: codigo, pedazos: [try! JSONEncoder().encode(["ok": JSONValor.booleano(false), "error": .texto(texto)])]) }
            do {
                try await cliente(ficha: ficha).ordenar("dial", ["accion": "mover", "valor": 1])
                XCTFail("\(codigo) debió fallar")
            } catch let e as ErrorAPI {
                XCTAssertEqual(e.mensaje, texto)
                XCTAssertFalse(e.esFueraDeRed)
            } catch {
                XCTFail("\(error)")
            }
        }
    }

    func testFueraDeLaRedSeDiceClaro() async {
        DeckFalso.reiniciar { _ in .init(error: URLError(.cannotFindHost)) }
        do {
            _ = try await cliente(ficha: ficha).obtener("estado", como: EstadoCompleto.self)
            XCTFail()
        } catch let e as ErrorAPI {
            XCTAssertTrue(e.esFueraDeRed)
            XCTAssertTrue(e.mensaje.contains("no está en esta red"), e.mensaje)
        } catch { XCTFail("\(error)") }
    }

    func testLaPeticionDelAudioPidePCMCrudo() {
        let r = ClienteAPI(conexion: deck, ficha: ficha).peticionAudio(tasa: 24_000)
        XCTAssertEqual(r.url?.absoluteString, "http://192.0.2.20:8737/api/v1/audio?tasa=24000&formato=pcm")
        XCTAssertEqual(r.value(forHTTPHeaderField: "Authorization"), "Bearer \(ficha.valor)")
        XCTAssertEqual(r.httpMethod, "GET")
    }

    /// El flujo por pedazos (lo que usa el audio y el SSE) entrega cada pedazo y el error del deck.
    func testFlujoHTTPEntregaPedazosYErrores() async throws {
        DeckFalso.reiniciar { _ in .init(cabeceras: ["Content-Type": "application/octet-stream"], pedazos: [Data([1, 2]), Data([3, 4, 5])]) }
        var recibido = Data()
        for try await case .datos(let d) in FlujoHTTP.abrir(cliente(ficha: ficha).peticionAudio(tasa: 16_000), conexion: deck, configuracion: DeckFalso.configuracion()) {
            recibido.append(d)
        }
        XCTAssertEqual(recibido, Data([1, 2, 3, 4, 5]))

        DeckFalso.reiniciar { _ in .init(codigo: 503, pedazos: [Data(#"{"ok":false,"error":"ocupado: ya hay 2 oyentes"}"#.utf8)]) }
        do {
            for try await _ in FlujoHTTP.abrir(cliente(ficha: ficha).peticionAudio(tasa: 16_000), conexion: deck, configuracion: DeckFalso.configuracion()) {}
            XCTFail("503 debió terminar con error")
        } catch let e as ErrorAPI {
            XCTAssertEqual(e, .noDisponible("ocupado: ya hay 2 oyentes"))
        }
    }
}
