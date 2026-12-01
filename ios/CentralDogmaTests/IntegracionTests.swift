import AVFoundation
@testable import DogmaKit
import XCTest

/// Contra un `dogma-web` de verdad (en la Mac: `dogma --sintetico 96.1:30:5000 …` + `dogma-web`).
/// Se salta si no se da `DOGMA_DECK` y `DOGMA_FICHA_ARCHIVO` (con `TEST_RUNNER_` delante al
/// correr `xcodebuild test`). La ficha se lee de un archivo: no pasa por la línea de órdenes.
final class IntegracionTests: XCTestCase {
    var cliente: ClienteAPI!

    override func setUpWithError() throws {
        let entorno = ProcessInfo.processInfo.environment
        guard let deck = entorno["DOGMA_DECK"].flatMap(Conexion.init(texto:)),
              let archivo = entorno["DOGMA_FICHA_ARCHIVO"],
              let texto = try? String(contentsOfFile: archivo, encoding: .utf8),
              let ficha = Ficha(texto)
        else { throw XCTSkip("sin deck de prueba (DOGMA_DECK, DOGMA_FICHA_ARCHIVO)") }
        cliente = ClienteAPI(conexion: deck, ficha: ficha)
    }

    func testIndiceYEstado() async throws {
        let i: Indice = try await cliente.obtener("")
        XCTAssertTrue(i.controlEncendido)
        let e: EstadoCompleto = try await cliente.obtener("estado")
        XCTAssertEqual(e.corriendo, true)
    }

    func testFlujoDeEstadoDeVerdad() async throws {
        var estados = 0
        let t = Task {
            for await s in FlujoEstado(cliente: cliente).sucesos() {
                if case .estado = s { estados += 1; if estados >= 2 { break } }
            }
        }
        _ = await t.value
        XCTAssertGreaterThanOrEqual(estados, 2)
    }

    /// Mide el retardo: suelta la señal (silencio), fija 96.1 (tono de 1 kHz del sintético) y anota
    /// cuándo llega el primer pedazo con sonido. Imprime las marcas de tiempo (reloj de la Mac, el
    /// mismo del simulador) para compararlas con un lector de referencia en loopback.
    func testAudioEnVivoYRetardo() async throws {
        try await cliente.ordenar("barrer")
        try await Task.sleep(nanoseconds: 1_500_000_000)
        let primerSonido = Lista<Date>()
        let m = MotorEscucha(cliente: cliente, tasa: 16_000)
        m.alPedazo = { llegada, nivel in if nivel > MotorEscucha.umbralCalladoDB { primerSonido.agregar(llegada) } }
        try AVAudioSession.sharedInstance().setCategory(.playback)
        try AVAudioSession.sharedInstance().setActive(true)
        m.iniciar(tocar: true)
        defer { m.detener() }
        for _ in 0..<50 where m.reporteActual.enlace != .enVivo { try await Task.sleep(nanoseconds: 100_000_000) }
        XCTAssertEqual(m.reporteActual.enlace, .enVivo)
        let orden = Date()
        try await cliente.ordenar("fijar", ["mhz": 96.1])
        print("RETARDO orden_fijar=\(String(format: "%.3f", orden.timeIntervalSince1970))")
        for _ in 0..<300 where primerSonido.valores.isEmpty { try await Task.sleep(nanoseconds: 20_000_000) }
        let primero = try XCTUnwrap(primerSonido.valores.first, "no llegó sonido en 6 s")
        print("RETARDO primer_sonido_app=\(String(format: "%.3f", primero.timeIntervalSince1970)) desde_la_orden_ms=\(Int(primero.timeIntervalSince(orden) * 1000))")
        // Ya sonando: cuánto se queda en el teléfono (cola + salida), muestreado 3 s.
        try await Task.sleep(nanoseconds: 1_000_000_000)
        let tiradosAlEmpezar = m.reporteActual.pedazosTirados
        var colas: [Double] = []
        for _ in 0..<80 { try await Task.sleep(nanoseconds: 100_000_000); colas.append(m.reporteActual.retardoTelefono) }
        let r = m.reporteActual
        print("RETARDO telefono_ms_min=\(Int(colas.min()! * 1000)) max=\(Int(colas.max()! * 1000)) medio=\(Int(colas.reduce(0, +) / Double(colas.count) * 1000)) salida_ms=\(Int(ReproductorPCM.retardoSalida * 1000)) tirados_al_empezar=\(tiradosAlEmpezar) tirados_en_8s_estables=\(r.pedazosTirados - tiradosAlEmpezar) bytes=\(r.bytes) nivel=\(r.nivelDB)")
        XCTAssertFalse(r.callado)
        XCTAssertLessThan(colas.max()!, 1.0, "el retardo del lado del teléfono queda bajo 1 s")
        // Cambiar de frecuencia no corta el audio.
        let bytesAntes = r.bytes
        try await cliente.ordenar("fijar", ["mhz": 446.1])
        try await Task.sleep(nanoseconds: 1_500_000_000)
        XCTAssertEqual(m.reporteActual.enlace, .enVivo)
        XCTAssertGreaterThan(m.reporteActual.bytes, bytesAntes)
    }
}
