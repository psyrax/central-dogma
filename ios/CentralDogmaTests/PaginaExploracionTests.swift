@testable import CentralDogma
@testable import DogmaKit
import XCTest

/// La página de una exploración (Ampliación 2 de SPEC-explorar-en-vivo): la muestra es la respuesta
/// real de `dogma-web` a `GET /api/v1/exploracion/20270115-080000/resumen` con la exploración de
/// ensayo (`cargo run --example exploracion_de_ensayo`: todo inventado, aviones en el mar).
final class PaginaExploracionTests: XCTestCase {
    let ficha = Ficha("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff")!
    let deck = Conexion(anfitrion: "192.0.2.20", puerto: 8737)

    func testLaPaginaDeLaMuestraTraeTodo() throws {
        let p = try JSONDecoder().decode(PaginaExploracion.self, from: muestra("exploracion_pagina.json"))
        XCTAssertEqual(p.id, "20270115-080000")
        XCTAssertEqual(p.pagina, "/exploracion/20270115-080000")
        XCTAssertEqual(p.tema, "balizas de ensayo")
        XCTAssertEqual(p.estado, "completo")
        XCTAssertTrue(p.faltan.isEmpty)
        XCTAssertEqual(p.hallazgos.count, 3)
        XCTAssertEqual(p.cuantos("identificado"), 1)
        XCTAssertEqual(p.cuantos("interferencia"), 1)
        XCTAssertEqual(p.hallazgos[0].nivelCerteza, 3)
        XCTAssertEqual(p.escucha(p.hallazgos[0].archivo)?.enDisco, true)
        XCTAssertEqual(p.frecuencias.map(\.mhz), [144.0, 442.6375, 462.5625])
        XCTAssertEqual(p.frecuencias[1].nivelDb, 24)
        XCTAssertEqual(p.aviones.count, 3)
        XCTAssertEqual(p.aviones[0].puntos.count, 30)
        XCTAssertNotNil(p.aviones[0].avion.altitudTexto)
        XCTAssertEqual(p.estadisticas?.bandas.contains("70cm"), true)
        // La orden de escuchar, anclada a la hora de su escucha; la narración, aproximada.
        let escuchar = try XCTUnwrap(p.eventos.first { $0.accion == "escuchar" })
        XCTAssertFalse(escuchar.aprox)
        XCTAssertEqual(escuchar.t, p.escucha(escuchar.archivo)?.ts)
        XCTAssertTrue(p.eventos.filter { $0.tipo == "agente" }.allSatisfy(\.aprox))
        XCTAssertTrue(p.texto?.contains("/exploracion/20270115-080000") == true)
        // Las marcas de la línea: una por orden, narración, escucha y hallazgo con hora.
        let marcas = ExploracionPaginaView.marcas(p)
        XCTAssertEqual(marcas.filter { $0.carril == "HALLAZGOS" }.count, 3)
        XCTAssertEqual(marcas.filter { $0.carril == "ESCUCHAS" }.count, 2)
        XCTAssertEqual(Set(marcas.map(\.carril)), Set(ExploracionPaginaView.carriles))
    }

    /// Una exploración vieja trae menos: sin marcha, hallazgos de la tabla sin hora, escucha borrada.
    func testUnaViejaSeLeeConLoQueTrae() throws {
        let json = #"{"id":"20270110-120000","tema":"clima","estado":"parcial","estado_texto":"parcial (el reloj la cortó)","faltan":["su marcha","la escucha ya no está"],"hallazgos_del_informe":true,"eventos":[{"n":0,"t":1799582400,"aprox":true,"tipo":"orden","accion":"escuchar","texto":"deck escuchar 162.55"},{"tipo":"raro"}],"hallazgos":[{"ts":null,"mhz":162.55,"clase":"identificado","que":"radio «<script>»","evidencia":"voz","certeza":"alta","archivo":"20270110T120300Z-162p5500.sigmf-data"}],"frecuencias":[{"mhz":162.55,"clase":"identificado"},{"clase":"sin mhz"}],"escuchas":[{"archivo":"20270110T120300Z-162p5500.sigmf-data","en_disco":false}],"aviones":{"total":0,"filas":[{"icao":"no-es-icao"}]},"estadisticas":{"escuchas":1}}"#
        let p = try JSONDecoder().decode(PaginaExploracion.self, from: Data(json.utf8))
        XCTAssertEqual(p.faltan.count, 2)
        XCTAssertEqual(p.hallazgosDelInforme, true)
        XCTAssertNil(p.hallazgos[0].ts)
        XCTAssertEqual(p.hallazgos[0].que, "radio «<script>»", "lo del aire llega tal cual, como texto")
        XCTAssertEqual(p.escucha(p.hallazgos[0].archivo)?.enDisco, false)
        XCTAssertEqual(p.eventos.count, 2, "un evento raro no tira la lista")
        XCTAssertEqual(p.frecuencias.count, 0, "una frecuencia sin MHz tira solo la lista de frecuencias, no la página")
        XCTAssertEqual(p.aviones.count, 1)
        // Sin hora propia, el hallazgo no va a la línea; la orden sí.
        let marcas = ExploracionPaginaView.marcas(p)
        XCTAssertEqual(marcas.filter { $0.carril == "HALLAZGOS" }.count, 0)
        XCTAssertEqual(marcas.filter { $0.carril == "ÓRDENES" }.count, 1)
    }

    func cliente() -> ClienteAPI { ClienteAPI(conexion: deck, ficha: ficha, configuracion: DeckFalso.configuracion()) }

    /// La app pide `/api/v1/exploracion/<id>/resumen`; un id que no es una fecha no sale a la red.
    func testLaRutaYElIdValidado() async throws {
        let datos = try muestra("exploracion_pagina.json")
        DeckFalso.reiniciar { _ in .init(pedazos: [datos]) }
        let p: PaginaExploracion = try await cliente().obtener("exploracion/20270115-080000/resumen")
        XCTAssertEqual(p.id, "20270115-080000")
        XCTAssertEqual(DeckFalso.pedidas.first?.url?.path, "/api/v1/exploracion/20270115-080000/resumen")
        for malo in ["", "..", "../etc", "2027 01", "20270115-080000/../x", String(repeating: "1", count: 25)] {
            XCTAssertFalse(IdExploracion.valido(malo), malo)
        }
        XCTAssertTrue(IdExploracion.valido("20270115-080000"))
        // La lista trae el enlace de cada una.
        let l = try JSONDecoder().decode(ListaExploraciones.self, from: Data(#"{"filas":[{"id":"20270115-080000","pagina":"/exploracion/20270115-080000"}]}"#.utf8))
        XCTAssertEqual(l.filas.first?.pagina, "/exploracion/20270115-080000")
    }
}
