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

/// Ampliación 2026-12-02 (SPEC-adsb): unidades métricas junto a las de aviación y la ficha del
/// vuelo de un tercero. `avion_ficha.json` y `aviones_ficha.json` son respuestas reales de
/// `dogma-web` contra un adsbdb falso local, con datos inventados (las deja
/// `DOGMA_MUESTRAS=… cargo test --test web la_api_v1_trae_la_ficha`).
final class UnidadesYFichaTests: XCTestCase {
    /// Los mismos valores que las pruebas de `src/unidades.rs`.
    func testUnidadesConLosValoresDelDeck() {
        XCTAssertEqual(Unidades.texto(.altitud, 7500), "7 500 ft · 2.3 km")
        XCTAssertEqual(Unidades.texto(.altitud, 31000), "31 000 ft · 9.4 km")
        XCTAssertEqual(Unidades.texto(.altitud, 35000), "35 000 ft · 10.7 km")
        XCTAssertEqual(Unidades.texto(.altitud, 900), "900 ft · 274 m")
        XCTAssertEqual(Unidades.texto(.altitud, 3280), "3 280 ft · 1.0 km")
        XCTAssertEqual(Unidades.texto(.altitud, 3275), "3 275 ft · 998 m")
        XCTAssertEqual(Unidades.texto(.altitud, -1000), "-1 000 ft · -305 m")
        XCTAssertEqual(Unidades.texto(.altitud, 4921), "4 921 ft · 1.5 km")
        XCTAssertEqual(Unidades.texto(.velocidad, 452.5), "453 kt · 838 km/h")
        XCTAssertEqual(Unidades.texto(.velocidad, 280), "280 kt · 519 km/h")
        XCTAssertEqual(Unidades.texto(.vertical, 1280), "+1 280 ft/min · +6.5 m/s")
        XCTAssertEqual(Unidades.texto(.vertical, -640), "-640 ft/min · -3.3 m/s")
        XCTAssertEqual(Unidades.texto(.vertical, 0), "0 ft/min · 0.0 m/s")
        XCTAssertEqual(Unidades.texto(.vertical, -5), "-5 ft/min · 0.0 m/s")
        XCTAssertEqual(Unidades.texto(.distancia, 51.2), "51.2 km · 27.6 NM")
        XCTAssertEqual(Unidades.texto(.distancia, 1.852), "1.9 km · 1.0 NM")
        XCTAssertNil(Unidades.texto(.altitud, nil))
        XCTAssertNil(Unidades.texto(.altitud, .nan))
    }

    /// La conversión de la app da lo mismo que la del deck sobre un JSON real: cada `unidades`
    /// que manda el deck es igual a lo que calcula `Unidades` con las cifras crudas.
    func testLaAppConvierteIgualQueElDeck() throws {
        let datos = try muestra("avion_ficha.json")
        let crudo = try XCTUnwrap(JSONSerialization.jsonObject(with: datos) as? [String: Any])
        let avion = try XCTUnwrap(crudo["avion"] as? [String: Any])
        let u = try XCTUnwrap(avion["unidades"] as? [String: String])
        let d = try JSONDecoder().decode(DetalleAvion.self, from: datos)
        XCTAssertEqual(d.avion.altitudTexto, u["altitud"])
        XCTAssertEqual(d.avion.velocidadTexto, u["velocidad"])
        XCTAssertEqual(d.avion.verticalTexto, u["vertical"])
        XCTAssertEqual(d.avion.distanciaTexto, u["distancia"])
        XCTAssertEqual(Unidades.texto(.altitud, d.avion.altitudMinFt), u["altitud_min"])
        XCTAssertEqual(Unidades.texto(.distancia, d.avion.distanciaMaxKm), u["distancia_max"])
        for (i, p) in ((crudo["puntos"] as? [[String: Any]]) ?? []).enumerated() {
            let pu = p["unidades"] as? [String: String]
            XCTAssertEqual(Unidades.texto(.altitud, d.puntos[i].altitudFt), pu?["altitud"], "punto \(i)")
            XCTAssertEqual(Unidades.texto(.velocidad, d.puntos[i].velocidadKt), pu?["velocidad"], "punto \(i)")
        }
    }

    func testFichaDelVueloConRutaTipoMatriculaYFoto() throws {
        let d = try JSONDecoder().decode(DetalleAvion.self, from: muestra("avion_ficha.json"))
        let f = try XCTUnwrap(d.ficha)
        XCTAssertEqual(f.estado, "ok")
        XCTAssertEqual(f.fuente, "adsbdb.com")
        XCTAssertTrue(f.advertencia?.contains("tercero") ?? false)
        XCTAssertEqual(f.rutaCorta, "EJA → EJB")
        XCTAssertEqual(f.ruta?.aerolinea, "Aerolínea de Ejemplo")
        XCTAssertEqual(f.ruta?.origen?.descripcion, "Aeropuerto de Ejemplo, Ciudad Ejemplo, México (EJA / EJAA)")
        XCTAssertEqual(f.aeronave?.matricula, "XA-PRB")
        XCTAssertEqual(f.aeronave?.tipoCompleto, "Fábrica de Ejemplo Modelo 100 (EJ10)")
        XCTAssertEqual(f.aeronave?.operador, "Aerolínea de Ejemplo S.A.")
        XCTAssertEqual(f.aeronave?.foto?.host, "airport-data.com")
        // Los enlaces que manda el deck son los mismos que arma la app.
        XCTAssertEqual(d.enlaces.map(\.url), Rastreo.enlaces(icao: d.avion.icao, indicativo: d.avion.indicativo).map(\.url.absoluteString))
    }

    func testLaListaTraeLaRutaCorta() throws {
        let l = try JSONDecoder().decode(ListaAviones.self, from: muestra("aviones_ficha.json"))
        XCTAssertEqual(l.filas.first { $0.icao == "0D0123" }?.rutaCorta, "EJA → EJB")
        XCTAssertNil(l.filas.first { $0.icao == "A00123" }?.rutaCorta, "sin ficha guardada no se inventa ruta")
    }

    func testFichaApagadaYFotoAjena() throws {
        let apagada = #"{"avion":{"icao":"0D0123"},"puntos":[],"ficha":{"estado":"apagada","mensaje":"la ficha de vuelos está apagada: se enciende con dogma-web --datos-de-vuelos","fuente":"adsbdb.com","aeronave":null,"ruta":null}}"#
        let d = try JSONDecoder().decode(DetalleAvion.self, from: Data(apagada.utf8))
        XCTAssertEqual(d.ficha?.apagada, true)
        XCTAssertNil(d.ficha?.aeronave)
        XCTAssertNil(d.avion.rutaCorta)
        for mala in ["http://airport-data.com/a.jpg", "https://otro.example/a.jpg", "https://airport-data.com.otro.example/a.jpg", "https://airport-data.com/a.jpg?x=1", "https://airport-data.com/../a.jpg", "https://airport-data.com:8443/a.jpg", "https://evilairport-data.com/a.jpg"] {
            XCTAssertNil(AeronaveFicha.fotoValida(mala), mala)
        }
        XCTAssertNotNil(AeronaveFicha.fotoValida("https://image.airport-data.com/aircraft/1.jpg"))
        let conControl = #"{"matricula":"XA\u0007PRB","foto":"https://otro.example/1.jpg"}"#
        let a = try JSONDecoder().decode(AeronaveFicha.self, from: Data(conControl.utf8))
        XCTAssertEqual(a.matricula, "XA PRB", "sin caracteres de control")
        XCTAssertNil(a.foto)
    }
}

/// Ampliación del 2026-12-02 (SPEC-explorar-en-vivo): Markdown en la bitácora y oír las escuchas.
final class AgenteMarkdownYEscuchasTests: XCTestCase {
    let ficha = Ficha("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff")!
    let deck = Conexion(anfitrion: "192.0.2.20", puerto: 8737)

    /// La narración del agente en bloques: negritas, listas, tabla, código; y lo del aire es texto.
    func testNarracionEnMarkdown() {
        let md = """
        Oí una **baliza** en `442.6375`:
        - subtono 233.6 Hz
        - morse «PRUEBA»

        | MHz | Qué |
        |---|---|
        | 442.6375 | baliza <script>alert(1)</script> |

        ```
        deck analizar a.sigmf-data
        ```
        """
        let b = Markdown.bloques(md)
        XCTAssertEqual(b, [
            .parrafo("Oí una **baliza** en `442.6375`:"),
            .lista(ordenada: false, elementos: ["subtono 233.6 Hz", "morse «PRUEBA»"]),
            .tabla(cabecera: ["MHz", "Qué"], filas: [["442.6375", "baliza <script>alert(1)</script>"]]),
            .codigo("deck analizar a.sigmf-data"),
        ])
        // El «<script>» se queda como texto (en SwiftUI no hay HTML que interpretar).
        let celda = MarkdownEnLinea.atribuido("baliza <script>alert(1)</script>")
        XCTAssertEqual(String(celda.characters), "baliza <script>alert(1)</script>")
        let parrafo = MarkdownEnLinea.atribuido("Oí una **baliza** en `442.6375`")
        XCTAssertEqual(String(parrafo.characters), "Oí una baliza en 442.6375")
        XCTAssertTrue(parrafo.runs.contains { $0.inlinePresentationIntent?.contains(.code) == true })
    }

    func testRespuestaQueEsMarkdown() {
        XCTAssertTrue(Markdown.pareceMarkdown("## Resumen\nalgo"))
        XCTAssertTrue(Markdown.pareceMarkdown("| a | b |\n|---|---|\n| 1 | 2 |"))
        XCTAssertTrue(Markdown.pareceMarkdown("- uno\n- dos"))
        XCTAssertTrue(Markdown.pareceMarkdown("esto es **importante**"))
        XCTAssertFalse(Markdown.pareceMarkdown(#"{"ok": true, "lista": ["- a", "- b"]}"#))
        XCTAssertFalse(Markdown.pareceMarkdown("EXPLORACIÓN: quedan 2 min\nlisto"))
        XCTAssertFalse(Markdown.pareceMarkdown("- uno solo"))
    }

    /// Las escuchas citadas: las del informe y las de una respuesta, sin repetir; nada raro pasa.
    func testEscuchasCitadas() throws {
        // Como lo escribe `informe_md`: la tabla de hallazgos y la lista «Escuchas grabadas».
        let informe = String(decoding: try muestra("informe.md"), as: UTF8.self)
            + "\n| 442.6375 | baliza | morse | alta | 20270115T080000Z-442p6375.sigmf-data |\n\n## Escuchas grabadas\n\n- 20270115T080000Z-442p6375.sigmf-data (1.5 MB)\n- 20270115T081500Z-462p5625.sigmf-data (0.8 MB)\n"
        XCTAssertEqual(Escuchas.citadas(informe), ["20270115T080000Z-442p6375.sigmf-data", "20270115T081500Z-462p5625.sigmf-data"])
        let texto = "grabé 20270115T080000Z-442p6375.sigmf-data (2 MB); otra vez 20270115T080000Z-442p6375.sigmf-data y ../../etc/x.sigmf-data y .oculta.sigmf-data"
        XCTAssertEqual(Escuchas.citadas(texto), ["20270115T080000Z-442p6375.sigmf-data", "x.sigmf-data", "oculta.sigmf-data"])
        for malo in ["../a.sigmf-data", ".a.sigmf-data", "a b.sigmf-data", "a.sigmf-meta", "ñ.sigmf-data", String(repeating: "a", count: 90) + ".sigmf-data"] {
            XCTAssertFalse(Escuchas.nombreValido(malo), malo)
        }
    }

    func cliente() -> ClienteAPI { ClienteAPI(conexion: deck, ficha: ficha, configuracion: DeckFalso.configuracion()) }

    /// El WAV llega por la ruta de la API, con la ficha de control.
    func testAudioDeUnaEscuchaPublica() async throws {
        let wav = Data("RIFF....WAVE".utf8)
        DeckFalso.reiniciar { _ in .init(cabeceras: ["Content-Type": "audio/wav"], pedazos: [wav]) }
        let d = try await cliente().audioEscucha("20270115T080000Z-442p6375.sigmf-data")
        XCTAssertEqual(d, wav)
        let p = try XCTUnwrap(DeckFalso.pedidas.first)
        XCTAssertEqual(p.url?.path, "/api/v1/escucha/20270115T080000Z-442p6375.sigmf-data/audio")
        XCTAssertEqual(p.value(forHTTPHeaderField: "Authorization"), ficha.cabecera)
        XCTAssertGreaterThanOrEqual(p.timeoutInterval, 60)
    }

    /// Lo privado: 403 del deck → `prohibido` con el porqué (la app pinta el candado).
    func testAudioDeUnaEscuchaPrivadaEsProhibido() async throws {
        let motivo = "comunicación privada: solo metadatos (el análisis dice: radio de dos vías: voz en FM con subtono (comunicación privada))"
        DeckFalso.reiniciar { _ in .init(codigo: 403, pedazos: [try! JSONEncoder().encode(["ok": JSONValor.booleano(false), "error": .texto(motivo)])]) }
        do {
            _ = try await cliente().audioEscucha("20270115T081500Z-462p5625.sigmf-data")
            XCTFail("debió negarse")
        } catch let e as ErrorAPI {
            XCTAssertEqual(e, .prohibido(motivo))
            XCTAssertTrue(e.mensaje.hasPrefix(Escuchas.privada))
        }
        // Un nombre que no es de escucha ni sale a la red.
        DeckFalso.reiniciar { _ in .init() }
        do {
            _ = try await cliente().audioEscucha("../../etc/passwd")
            XCTFail("debió negarse")
        } catch let e as ErrorAPI {
            if case .noExiste = e {} else { XCTFail("\(e)") }
        }
        XCTAssertTrue(DeckFalso.pedidas.isEmpty)
    }
}
