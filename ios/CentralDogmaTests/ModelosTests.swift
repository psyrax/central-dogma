@testable import DogmaKit
import XCTest

/// Decodificación de JSON reales capturados de `dogma-web` + `dogma --sintetico` en la Mac.
final class ModelosTests: XCTestCase {
    let d = JSONDecoder()

    func testEstadoBarriendo() throws {
        let e = try d.decode(EstadoCompleto.self, from: muestra("estado.json"))
        XCTAssertEqual(e.corriendo, true)
        let s = try XCTUnwrap(e.escaner)
        XCTAssertEqual(s.fase, "barriendo")
        XCTAssertNotNil(s.frecuenciaMhz)
        XCTAssertNil(s.senalFija)
        XCTAssertNil(s.queSuena, "barriendo no suena nada")
        XCTAssertEqual(s.radio?.estado, "no aplica")
        XCTAssertEqual(s.radio?.caido, false)
        XCTAssertEqual(s.seleccion?.todo, true)
        XCTAssertEqual(s.seleccion?.planes?.count, 10)
        XCTAssertEqual(s.audio?.topeOyentes, 2)
        XCTAssertFalse(s.ultimosContactos?.isEmpty ?? true)
        XCTAssertFalse(s.hayAlarma)
    }

    /// RDS en vivo: `estado` real de `dogma --sintetico 98.5:30:rds` con 98.5 fija.
    func testEstadoConRds() throws {
        let s = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado_rds.json")).escaner)
        let r = try XCTUnwrap(s.rds)
        XCTAssertEqual(r.psDelAire, "DOGMA FM")
        XCTAssertEqual(r.pi, "1A2B")
        XCTAssertEqual(r.pty, 25)
        XCTAssertEqual(r.ptyNombre, "música en español")
        XCTAssertEqual(r.rtCompleto, true)
        XCTAssertTrue(r.rtDelAire?.hasPrefix("Central Dogma") ?? false)
        XCTAssertGreaterThan(r.calidad ?? 0, 90)
        XCTAssertEqual(r.corto, "«DOGMA FM» · música en español")
        XCTAssertEqual(s.senalFija?.mhz, 98.5)
        // Sin RDS (barriendo) no hay nada.
        XCTAssertNil(try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado.json")).escaner).rds)
    }

    /// `GET /api/v1/rds` real tras soltar la estación: el vivo se limpió y quedó guardada.
    func testListaRds() throws {
        let l = try d.decode(ListaRds.self, from: muestra("rds.json"))
        XCTAssertNil(l.vivo)
        XCTAssertEqual(l.estaciones.first?.psDelAire, "DOGMA FM")
        XCTAssertEqual(l.estaciones.first?.mhz, 98.5)
    }

    /// El texto del aire se vuelve a limpiar en la app: sin caracteres de control y con tope.
    func testRdsLimpiaElTextoDelAire() throws {
        let json = #"{"ps_del_aire": "MAL\u0007O", "rt_del_aire": "\#(String(repeating: "x", count: 100))\n", "calidad": "no es número"}"#
        let r = try d.decode(Rds.self, from: Data(json.utf8))
        XCTAssertEqual(r.psDelAire, "MAL O")
        XCTAssertEqual(r.rtDelAire?.count, 64)
        XCTAssertNil(r.calidad, "un campo con otra forma no tira el resto")
    }

    func testEstadoConSintonizador() throws {
        let s = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado_sintonizador.json")).escaner)
        XCTAssertEqual(s.sintonizador?.mhz, 96.1)
        XCTAssertEqual(s.sintonizador?.pasoKhz, 25)
        XCTAssertEqual(s.sintonizador?.modo, "auto")
        XCTAssertEqual(s.senalFija?.presente, true)
        XCTAssertEqual(s.queSuena?.mhz, 96.1)
    }

    /// Cada línea del flujo SSE capturado es un estado completo.
    func testCadaLineaDelFlujoEsUnEstado() throws {
        var lector = LectorSSE()
        let datos = try muestra("flujo.sse")
        // Partido en pedazos de 97 bytes: un evento puede llegar en dos pedazos.
        var eventos: [EventoSSE] = []
        var i = 0
        while i < datos.count {
            eventos += lector.agregar(datos.subdata(in: i..<min(i + 97, datos.count)))
            i += 97
        }
        XCTAssertGreaterThanOrEqual(eventos.count, 2)
        for ev in eventos {
            let e = try d.decode(EstadoEscaner.self, from: Data(ev.datos.utf8))
            XCTAssertNotNil(e.fase)
        }
    }

    func testIndiceYMemorias() throws {
        let i = try d.decode(Indice.self, from: muestra("indice.json"))
        XCTAssertEqual(i.version, "v1")
        XCTAssertTrue(i.controlEncendido)
        let m = try d.decode(ListaMemorias.self, from: muestra("memorias.json"))
        XCTAssertEqual(m.memorias.first?.mhz, 96.1)
        XCTAssertEqual(m.memorias.first?.nombre, "Radio UNAM")
        XCTAssertEqual(m.memorias.first?.propia, false)
    }

    func testAvionesYTraza() throws {
        let l = try d.decode(ListaAviones.self, from: muestra("aviones.json"))
        XCTAssertFalse(l.filas.isEmpty)
        let a = try XCTUnwrap(l.filas.first { $0.indicativo != nil })
        XCTAssertEqual(a.icao.count, 6)
        XCTAssertNotNil(a.altitudFt)
        let detalle = try d.decode(DetalleAvion.self, from: muestra("avion.json"))
        XCTAssertGreaterThan(detalle.puntos.count, 1)
    }

    func testBoletines() throws {
        let l = try d.decode(ListaBoletines.self, from: muestra("boletines.json"))
        XCTAssertFalse(l.filas.isEmpty)
        let b = l.filas[0]
        XCTAssertNotNil(b.texto)
        XCTAssertEqual(b.conAudio, true)
        XCTAssertEqual(b.rutaAudio, "/boletin/\(b.id)/audio.wav")
    }

    func testExploraciones() throws {
        let l = try d.decode(ListaExploraciones.self, from: muestra("exploraciones.json"))
        XCTAssertEqual(l.filas.first?.informe, true)
        XCTAssertEqual(l.filas.first?.tema, "aviación")
        let p = try d.decode(DetalleExploracion.self, from: muestra("exploracion_pasos.json"))
        XCTAssertFalse(p.pasos.isEmpty)
        XCTAssertTrue(Set(p.pasos.compactMap(\.tipo)).isSubset(of: ["agente", "orden", "respuesta", "cierre"]))
        let e = try d.decode(EstadoExploracion.self, from: muestra("exploracion.json"))
        XCTAssertEqual(e.porApi, true)
        XCTAssertEqual(e.topeMinutos, 120)
    }

    /// Fijada pero el receptor sigue en un turno (como se vio en la Mac: fase «decodificador:
    /// alerta», `presente: null`): es «sintonizando», no audio roto.
    func testSintonizandoMientrasTerminaElTurno() throws {
        let llegando = #"{"fase":"decodificador: alerta","senal_fija":{"audio":false,"mhz":96.1,"nombre":"Radio UNAM","presente":null,"sobre_piso_db":null}}"#
        let e = try d.decode(EstadoEscaner.self, from: Data(llegando.utf8))
        XCTAssertTrue(e.sintonizando)
        XCTAssertEqual(e.queSuena?.mhz, 96.1)
        let llego = #"{"fase":"señal fija: Radio UNAM","senal_fija":{"mhz":96.1,"presente":true}}"#
        XCTAssertFalse(try d.decode(EstadoEscaner.self, from: Data(llego.utf8)).sintonizando)
        let barriendo = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado.json")).escaner)
        XCTAssertFalse(barriendo.sintonizando)
        let dial = try XCTUnwrap(d.decode(EstadoCompleto.self, from: muestra("estado_sintonizador.json")).escaner)
        XCTAssertFalse(dial.sintonizando, "fase «señal fija: Sintonizador»: ya llegó")
    }

    /// Un campo que cambia de forma no tumba el estado completo.
    func testUnCampoRaroNoRompeElResto() throws {
        let json = #"{"fase":"barriendo","vuelta":"no es número","radio":42,"frecuencia_mhz":96.1,"campo_nuevo":{"x":1}}"#
        let e = try d.decode(EstadoEscaner.self, from: Data(json.utf8))
        XCTAssertEqual(e.fase, "barriendo")
        XCTAssertNil(e.vuelta)
        XCTAssertNil(e.radio)
        XCTAssertEqual(e.frecuenciaMhz, 96.1)
    }
}

final class SSETests: XCTestCase {
    func testPartesYComentarios() {
        var l = LectorSSE()
        XCTAssertEqual(l.agregar(Data(": comentario\ndata: {\"a\":".utf8)), [])
        XCTAssertEqual(l.agregar(Data("1}\r\n\r\nevent: fin\ndata: x\n\n".utf8)), [EventoSSE(evento: nil, datos: "{\"a\":1}"), EventoSSE(evento: "fin", datos: "x")])
        XCTAssertEqual(l.agregar(Data("data: a\ndata: b\n\n".utf8)), [EventoSSE(evento: nil, datos: "a\nb")])
    }

    func testReintentosCrecenYParanFueraDeRed() {
        var r = Reintentos()
        XCTAssertEqual(r.tras(.noDisponible("dogma apagado")), .reintentar(0.5))
        XCTAssertEqual(r.tras(.noDisponible("dogma apagado")), .reintentar(1))
        XCTAssertEqual(r.tras(.otro(500, "x")), .reintentar(2))
        r.exito()
        XCTAssertEqual(r.tras(.fueraDeRed("a")), .reintentar(0.5))
        XCTAssertEqual(r.tras(.fueraDeRed("a")), .reintentar(1))
        XCTAssertEqual(r.tras(.fueraDeRed("a")), .parar(.fueraDeRed("a")), "fuera de la LAN no se reintenta sin fin")
        var s = Reintentos()
        XCTAssertEqual(s.tras(.sinFicha("mala")), .parar(.sinFicha("mala")), "una ficha mala no se arregla reintentando")
        for _ in 0..<20 { _ = s.tras(.noDisponible("x")) }
        XCTAssertEqual(s.tras(.noDisponible("x")), .reintentar(15), "la espera tiene tope")
    }

    /// Se cae el flujo, espera y vuelve solo; al tercer «no se llega» seguido, para y lo dice.
    func testFlujoDeEstadoSeReconecta() async throws {
        let linea = Data("data: {\"fase\":\"barriendo\",\"vuelta\":1}\n\n".utf8)
        let intentos = Contador()
        let esperas = Lista<TimeInterval>()
        let flujo = FlujoEstado(abrir: {
            switch intentos.sumar() {
            case 1: return flujoDe([linea], terminaCon: ErrorAPI.fueraDeRed("se cortó la conexión con el deck"))
            case 2: return flujoDe([linea, linea])
            default: return flujoDe([], terminaCon: ErrorAPI.fueraDeRed("el deck no está en esta red"))
            }
        }, dormir: { esperas.agregar($0) })
        var sucesos: [String] = []
        for await s in flujo.sucesos() {
            switch s {
            case .enlace(let e): sucesos.append("\(e)")
            case .estado(let e): sucesos.append("estado \(e.vuelta ?? -1)")
            }
        }
        XCTAssertEqual(intentos.valor, 5, "1 se corta, 2 cierra limpio, 3-5 no llegan y para")
        XCTAssertEqual(sucesos.filter { $0.hasPrefix("estado") }.count, 3)
        XCTAssertTrue(sucesos.last?.hasPrefix("parado") ?? false, "\(sucesos)")
        XCTAssertEqual(esperas.valores, [0.5, 0.5, 1, 2], "tras llegar algo, la espera vuelve a empezar")
    }

    func testFichaMalaParaElFlujoDeUna() async {
        let intentos = Contador()
        let flujo = FlujoEstado(abrir: { _ = intentos.sumar(); return flujoDe([], terminaCon: ErrorAPI.sinFicha("esa no es la ficha de control")) }, dormir: { _ in })
        var ultimo: FlujoEstado.Suceso?
        for await s in flujo.sucesos() { ultimo = s }
        XCTAssertEqual(intentos.valor, 1)
        if case .enlace(.parado(.sinFicha)) = ultimo {} else { XCTFail("\(String(describing: ultimo))") }
    }
}

final class Contador: @unchecked Sendable {
    private let c = NSLock()
    private var n = 0
    func sumar() -> Int { c.withLock { n += 1; return n } }
    var valor: Int { c.withLock { n } }
}

final class Lista<T>: @unchecked Sendable {
    private let c = NSLock()
    private var l: [T] = []
    func agregar(_ v: T) { c.withLock { l.append(v) } }
    var valores: [T] { c.withLock { l } }
}
