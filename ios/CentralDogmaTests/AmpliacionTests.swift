@testable import DogmaKit
import XCTest

/// Ampliación 2: SISTEMA, GPS, detalle de avión, bitácora legible e informe en Markdown. Las
/// muestras son respuestas reales de `dogma-web` + `dogma --sintetico --sondas` en la Mac, con la
/// sonda de GPS de ensayo (`pruebas/gps_ensayo.py`, posición inventada) y aviones de prueba.
final class SistemaGpsTests: XCTestCase {
    let d = JSONDecoder()

    func testSistema() throws {
        let s = try d.decode(EstadoSistema.self, from: muestra("sistema.json"))
        XCTAssertEqual(s.corriendo, true)
        let e = try XCTUnwrap(s.equipo)
        XCTAssertNotNil(e.discoLibreGb)
        XCTAssertNotNil(e.discoTotalGb)
        XCTAssertEqual(e.cargas?.count, 3, "en la Mac sale por getloadavg")
        XCTAssertEqual(e.carga1, e.cargas?.first)
        XCTAssertNil(e.temperaturaC, "en la Mac no hay sensor: sin dato, no un cero")
        XCTAssertEqual(e.hayVentilador, false)
        let esc = try XCTUnwrap(s.escaner)
        XCTAssertEqual(esc.radio?.estado, "no aplica")
        XCTAssertEqual(esc.radio?.aplica, false)
        XCTAssertEqual(esc.sondas?.first?.protocolo, "gps")
        XCTAssertEqual(esc.sondas?.first?.corriendo, true)
        XCTAssertFalse(esc.turnos?.isEmpty ?? true)
        XCTAssertNotNil(esc.grabaciones?.topeMb)
        XCTAssertFalse(esc.avisos?.isEmpty ?? true)
    }

    /// Con dogma apagado, `/api/v1/sistema` sigue dando el equipo y dice por qué falta lo demás.
    func testSistemaSinDogma() throws {
        let json = #"{"ok":true,"corriendo":false,"equipo":{"temperatura_c":61.2,"carga":0.8,"cargas":[0.8,0.5,0.4],"memoria_usada_mb":2048,"memoria_total_mb":8192,"disco_libre_gb":40,"disco_total_gb":58,"ventilador_rpm":3100,"ventilador_pct":40,"hay_ventilador":true,"encendido_s":93784},"escaner":null,"error_escaner":"dogma no está corriendo"}"#
        let s = try d.decode(EstadoSistema.self, from: Data(json.utf8))
        XCTAssertNil(s.escaner)
        XCTAssertEqual(s.errorEscaner, "dogma no está corriendo")
        let e = try XCTUnwrap(s.equipo)
        XCTAssertEqual(e.memoriaFraccion ?? 0, 0.25, accuracy: 1e-9)
        XCTAssertEqual(e.discoFraccion ?? 0, 18.0 / 58.0, accuracy: 1e-9)
        XCTAssertFalse(e.caliente)
        XCTAssertEqual(e.ventiladorRpm, 3100)
    }

    func testRadioCaidoConEscalera() throws {
        let json = #"{"estado":"caido","usb_id":"0bda:2838","en_bus":false,"peldano":2,"sintoma":"sin-muestras","fallos_seguidos":3,"reinicios_usb_hora":1,"tope_reinicios_usb_hora":4,"caidas_sesion":2,"recuperaciones_sesion":1,"ultima_caida_duro_s":12.5,"caidas_en_base":7,"turnos_suspendidos":["adsb"],"instruccion":"desconecta y conecta el SDR"}"#
        let r = try d.decode(RadioDetalle.self, from: Data(json.utf8))
        XCTAssertTrue(r.caido)
        XCTAssertEqual(r.peldano, 2)
        XCTAssertEqual(r.turnosSuspendidos, ["adsb"])
        XCTAssertEqual(r.caidasEnBase, 7)
    }

    func testHistoriaCortaTieneVentanaYTope() {
        var h = HistoriaSistema(ventana: 60, tope: 5)
        let t0 = Date(timeIntervalSince1970: 1_000_000)
        let json = #"{"temperatura_c":50,"carga":1.0,"memoria_usada_mb":1,"memoria_total_mb":4}"#
        let e = try! JSONDecoder().decode(EquipoSistema.self, from: Data(json.utf8))
        h.agregar(MuestraSistema(cuando: t0, equipo: e))
        h.agregar(MuestraSistema(cuando: t0.addingTimeInterval(0.4), equipo: e))
        XCTAssertEqual(h.muestras.count, 1, "dos en el mismo segundo cuentan como una")
        for i in 1...10 { h.agregar(MuestraSistema(cuando: t0.addingTimeInterval(Double(i * 5)), equipo: e)) }
        XCTAssertEqual(h.muestras.count, 5, "tope")
        h.agregar(MuestraSistema(cuando: t0.addingTimeInterval(500), equipo: e))
        XCTAssertEqual(h.muestras.count, 1, "lo de hace más de la ventana se va")
        XCTAssertEqual(h.muestras.last?.memoriaPct ?? 0, 25, accuracy: 1e-9)
    }

    func testGpsConFix() throws {
        let g = try d.decode(EstadoGps.self, from: muestra("gps.json"))
        XCTAssertTrue(g.conFix)
        XCTAssertEqual(g.tipoFix, "3D")
        XCTAssertEqual(g.fix?.satelites, 11)
        XCTAssertNotNil(g.fix?.altM)
        XCTAssertEqual(g.enUso, 11)
        XCTAssertEqual(g.modelo, "NEO-M8N-0")
        XCTAssertEqual(g.firmware, "SPG 3.01")
        XCTAssertEqual(g.pps, "sin dispositivo")
        XCTAssertGreaterThan(g.erroresDeSuma ?? 0, 0, "la sonda de ensayo manda una trama mala al arrancar")
        let sats = try XCTUnwrap(g.satelites)
        XCTAssertEqual(sats.count, 16)
        XCTAssertEqual(Set(sats.map(\.constelacion)), ["GPS", "GLO", "GAL"])
        XCTAssertEqual(sats.filter { $0.enUso == true }.count, 11)
        XCTAssertEqual(g.enElCielo.count, 16)
        XCTAssertEqual(g.porConstelacion?.first { $0.constelacion == "GPS" }?.aLaVista, 9)
        XCTAssertFalse(g.crudas?.isEmpty ?? true)
        XCTAssertEqual(g.diagnostico?.gravedad, "bien")
    }

    func testGpsSinFixYSinSondas() throws {
        let sinFix = #"{"ok":true,"hay_sondas":true,"fix":null,"hablando":true,"tramas":120,"tipo_fix":"sin fix","a_la_vista":9,"en_uso":0,"satelites":[{"constelacion":"GPS","numero":5,"elevacion":54,"azimut":112,"senal_db":18,"en_uso":false},{"constelacion":"GPS","numero":29,"elevacion":null,"azimut":null,"senal_db":null,"en_uso":false}],"fecha":"1980-01-06","fecha_creible":false,"diagnostico":{"texto":"Oye 1 de 9 satélites: necesita al menos cuatro…","gravedad":"aviso"}}"#
        let g = try d.decode(EstadoGps.self, from: Data(sinFix.utf8))
        XCTAssertFalse(g.conFix)
        XCTAssertEqual(g.fechaCreible, false)
        XCTAssertEqual(g.enElCielo.count, 1, "el que no tiene elevación ni azimut no va en el cielo")
        XCTAssertEqual(g.diagnostico?.gravedad, "aviso")
        let apagado = #"{"ok":true,"hay_sondas":false,"sonda":null,"fix":null,"diagnostico":{"texto":"Las sondas están apagadas","gravedad":"aviso"}}"#
        let a = try d.decode(EstadoGps.self, from: Data(apagado.utf8))
        XCTAssertEqual(a.haySondas, false)
        XCTAssertNil(a.satelites)
    }
}

final class AvionDetalleTests: XCTestCase {
    func testDetalleCompleto() throws {
        let d = try JSONDecoder().decode(DetalleAvion.self, from: muestra("avion_detalle.json"))
        let a = d.avion
        XCTAssertEqual(a.icao, "0D0F77")
        XCTAssertEqual(a.indicativo, "VOI789")
        XCTAssertEqual(a.codigo, "1200")
        XCTAssertEqual(a.verticalFpm, 1800)
        XCTAssertNotNil(a.marcacion)
        XCTAssertNotNil(a.primeraVez)
        XCTAssertNotNil(a.categoriaNombre)
        XCTAssertNil(a.codigoDeEmergencia)
        XCTAssertEqual(d.puntos.count, 25)
        XCTAssertNotNil(d.puntos.last?.rumbo)
    }

    func testSquawkDeEmergenciaYPuntoRaro() throws {
        let json = #"{"avion":{"icao":"ABC123","codigo":"7700"},"puntos":[{"ts":1,"lat":19.4,"lon":-99.1},{"ts":2,"lat":null,"lon":-99.2}],"puntos_total":2}"#
        let d = try JSONDecoder().decode(DetalleAvion.self, from: Data(json.utf8))
        XCTAssertEqual(d.avion.codigoDeEmergencia, "7700 · emergencia")
        XCTAssertEqual(d.puntos.count, 1, "el punto sin latitud se descarta y no tira la traza")
    }

    /// Los mismos enlaces que la web, y nada de lo que no pase la comprobación llega a una URL.
    func testEnlacesDeRastreo() {
        let l = Rastreo.enlaces(icao: "0D0F77", indicativo: "VOI789")
        XCTAssertEqual(l.map(\.url.absoluteString), [
            "https://globe.adsbexchange.com/?icao=0d0f77",
            "https://globe.airplanes.live/?icao=0d0f77",
            "https://adsb.lol/?icao=0d0f77",
            "https://www.flightaware.com/live/modes/0d0f77/redirect",
            "https://www.flightaware.com/live/flight/VOI789",
            "https://www.flightradar24.com/VOI789",
        ])
        XCTAssertEqual(Rastreo.enlaces(icao: "0D0F77", indicativo: "VOI 789").count, 4, "con espacio no entra el indicativo")
        XCTAssertEqual(Rastreo.enlaces(icao: "0D0F77", indicativo: "../x?y").count, 4)
        XCTAssertTrue(Rastreo.enlaces(icao: "0D0F7Z", indicativo: nil).isEmpty)
        XCTAssertTrue(Rastreo.enlaces(icao: "0D0F77/../", indicativo: nil).isEmpty)
        XCTAssertNil(Rastreo.indicativoLimpio("ÁBC12"))
    }
}

final class AgenteLegibleTests: XCTestCase {
    /// Cada orden con su respuesta, la narración aparte, la guardia como error.
    func testAgrupaOrdenYRespuesta() throws {
        let p = try JSONDecoder().decode(DetalleExploracion.self, from: muestra("exploracion_pasos.json"))
        let e = Bitacora.agrupar(p.pasos.map { ($0.tipo, $0.texto, $0.error == true) })
        let ordenes = p.pasos.filter { $0.tipo == "orden" }.count
        XCTAssertEqual(e.filter { if case .orden = $0 { return true } else { return false } }.count, ordenes)
        XCTAssertFalse(e.contains { if case .respuesta = $0 { return true } else { return false } }, "cada respuesta quedó con su orden")
        XCTAssertEqual(Set(e.map(\.id)).count, e.count, "ids únicos")
        let pasos: [(tipo: String?, texto: String?, error: Bool)] = [
            ("respuesta", "suelta", false),
            ("agente", "Voy a escuchar.", false),
            ("orden", "cat /etc/passwd", false),
            ("respuesta", "deck guardia: NEGADO. solo se puede correr deck", false),
            ("orden", "deck reloj", false),
            ("agente", "  ", false),
            ("cierre", nil, true),
        ]
        let g = Bitacora.agrupar(pasos)
        XCTAssertEqual(g, [
            .respuesta(id: 0, texto: "suelta", error: false),
            .narracion(id: 1, texto: "Voy a escuchar."),
            .orden(id: 2, orden: "cat /etc/passwd", respuesta: "deck guardia: NEGADO. solo se puede correr deck", error: true),
            .orden(id: 4, orden: "deck reloj", respuesta: nil, error: false),
            .cierre(id: 6, texto: "la exploración cerró", error: true),
        ])
    }

    func testJsonLegible() {
        XCTAssertEqual(Bitacora.jsonLegible(#"{"b":1,"a":[1,2]}"#), "{\n  \"a\" : [\n    1,\n    2\n  ],\n  \"b\" : 1\n}")
        XCTAssertNil(Bitacora.jsonLegible("EXPLORACIÓN: quedan 2 min"))
        XCTAssertNil(Bitacora.jsonLegible("{no es json"))
    }

    func testInformeEnBloques() throws {
        let texto = String(decoding: try muestra("informe.md"), as: UTF8.self)
        let b = Markdown.bloques(texto)
        XCTAssertEqual(b.first, .titulo(nivel: 1, texto: "Exploración: ensayo"), "\(b.prefix(2))")
        XCTAssertTrue(b.contains { if case .tabla = $0 { return true } else { return false } })
        XCTAssertTrue(b.contains { if case .lista = $0 { return true } else { return false } })
    }

    func testMarkdownCasos() {
        let md = """
        # Título
        Un párrafo
        partido en dos.

        ## Hallazgos
        | MHz | Qué es | Certeza |
        |---|:--|--:|
        | 446.1 | ensayo \\| sintético | media |
        | 121.5 |
        - uno
          sigue uno
        - dos
        1. primero
        2) segundo

        > cita del aire
        ---
        ```
        código | sin tabla
        ```
        #sin espacio no es título
        """
        XCTAssertEqual(Markdown.bloques(md), [
            .titulo(nivel: 1, texto: "Título"),
            .parrafo("Un párrafo partido en dos."),
            .titulo(nivel: 2, texto: "Hallazgos"),
            .tabla(cabecera: ["MHz", "Qué es", "Certeza"], filas: [["446.1", "ensayo | sintético", "media"], ["121.5", "", ""]]),
            .lista(ordenada: false, elementos: ["uno sigue uno", "dos"]),
            .lista(ordenada: true, elementos: ["primero", "segundo"]),
            .cita("cita del aire"),
            .separador,
            .codigo("código | sin tabla"),
            .parrafo("#sin espacio no es título"),
        ])
    }

    /// Un enlace del informe (podría venir del aire) se pinta como texto: no queda tocable.
    func testEnlacesApagados() {
        let a = MarkdownEnLinea.atribuido("ver [aquí](https://ejemplo.invalid) y **esto**")
        XCTAssertEqual(String(a.characters), "ver aquí y esto")
        XCTAssertTrue(a.runs.allSatisfy { $0.link == nil })
        XCTAssertTrue(a.runs.contains { $0.inlinePresentationIntent?.contains(.stronglyEmphasized) == true })
    }
}

/// Escucha de alerta a pedido (SPEC-alerta, ampliación 2026-12-01). Las muestras son respuestas
/// reales de `dogma-web` + `dogma --sintetico 162.4:30:3000` en la Mac: pedida esperando turno y
/// después de terminar.
final class AlertaPedidaTests: XCTestCase {
    let d = JSONDecoder()

    func testPedidaEsperandoTurno() throws {
        let a = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado_alerta_pedida.json")).escaner?.alerta)
        XCTAssertEqual(a.pedida, true)
        XCTAssertNotNil(a.pedidaTs)
        XCTAssertEqual(a.estadoPedida, a.escuchando == true ? .escuchando : .esperandoTurno)
    }

    func testPedidaTerminada() throws {
        let a = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado_alerta_hecha.json")).escaner?.alerta)
        XCTAssertEqual(a.pedida, false)
        let p = try XCTUnwrap(a.ultimaPedida)
        XCTAssertNil(p.error)
        XCTAssertEqual(p.masFuerteMhz ?? 0, 162.4, accuracy: 1e-6)
        XCTAssertGreaterThanOrEqual(p.segundos ?? 0, 1.5)
        XCTAssertEqual(a.estadoPedida, .terminada(p))
        XCTAssertTrue(p.resumen.hasPrefix("TERMINÓ"), p.resumen)
        XCTAssertEqual(a.cadaMin, 1440)
    }

    func testEstadosYResumen() throws {
        let json = #"{"activo":true,"escuchando":true,"pedida":true,"pedida_ts":1000,"ultima_pedida":null}"#
        XCTAssertEqual(try d.decode(Alerta.self, from: Data(json.utf8)).estadoPedida, .escuchando)
        XCTAssertEqual(try d.decode(Alerta.self, from: Data(#"{"activo":true}"#.utf8)).estadoPedida, .ninguna, "un deck de antes no trae los campos: no se rompe")
        XCTAssertEqual(PedidaHecha(finTs: 10, boletines: 1).resumen, "TERMINÓ · 1 BOLETÍN NUEVO")
        XCTAssertEqual(PedidaHecha(finTs: 10, boletines: 3).resumen, "TERMINÓ · 3 BOLETINES NUEVOS")
        XCTAssertTrue(PedidaHecha(finTs: 10, boletines: 0).resumen.contains("SIN BOLETÍN"))
        XCTAssertTrue(PedidaHecha(finTs: 10, error: "dogma corre con --sin-turnos").resumen.hasPrefix("NO CORRIÓ"))
    }
}
