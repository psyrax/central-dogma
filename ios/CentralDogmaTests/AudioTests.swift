import AVFoundation
@testable import DogmaKit
import XCTest

final class AudioTests: XCTestCase {
    func testDecodificaS16LEAunqueSeParta() {
        var d = DecodificadorPCM()
        // 0x4000 = 0.5, 0xC000 = -0.5, 0x7FFF ≈ 1; partido a media muestra.
        let a = d.decodificar(Data([0x00, 0x40, 0x00]))
        let b = d.decodificar(Data([0xC0, 0xFF, 0x7F]))
        XCTAssertEqual(a, [0.5])
        XCTAssertEqual(b.count, 2)
        XCTAssertEqual(b[0], -0.5)
        XCTAssertEqual(b[1], 32767 / 32768, accuracy: 1e-6)
    }

    func testNivel() {
        XCTAssertEqual(DecodificadorPCM.nivelDB([0, 0, 0]), -120)
        XCTAssertEqual(DecodificadorPCM.nivelDB([1, -1, 1, -1]), 0, accuracy: 0.01)
        var d = DecodificadorPCM()
        let tono = d.decodificar(tonoPCM(hz: 1000, segundos: 0.04, tasa: 24_000, amplitud: 0.5))
        // Senoide de amplitud 0.5: RMS = 0.354 → −9 dBFS.
        XCTAssertEqual(DecodificadorPCM.nivelDB(tono), -9.03, accuracy: 0.1)
    }

    func testPoliticaDeCola() {
        var p = PoliticaCola(maxSegundos: 0.3, objetivoSegundos: 0.12, colchonSegundos: 0.08)
        XCTAssertEqual(p.decidir(enCola: 0, pedazo: 0.04), .encolar(colchon: 0.08), "tras un hueco, colchón contra el vaivén")
        XCTAssertEqual(p.decidir(enCola: 0.2, pedazo: 0.04), .encolar(colchon: 0))
        XCTAssertEqual(p.decidir(enCola: 0.28, pedazo: 0.04), .tirar, "arriba del tope se tira: el retardo no crece")
        XCTAssertEqual(p.decidir(enCola: 0.24, pedazo: 0.04), .tirar, "y se sigue tirando hasta el objetivo")
        XCTAssertEqual(p.decidir(enCola: 0.16, pedazo: 0.04), .tirar)
        XCTAssertEqual(p.decidir(enCola: 0.11, pedazo: 0.04), .encolar(colchon: 0), "en el objetivo vuelve a encolar")
        XCTAssertEqual(p.decidir(enCola: 0.15, pedazo: 0.04), .encolar(colchon: 0))
    }

    /// El reproductor de verdad (AVAudioEngine en el simulador), alimentado con PCM a ritmo real:
    /// la cola nunca pasa del tope y se vacía al tocarse.
    func testReproductorTocaYLaColaQuedaAcotada() throws {
        try AVAudioSession.sharedInstance().setCategory(.playback)
        try AVAudioSession.sharedInstance().setActive(true)
        let r = ReproductorPCM(tasa: 24_000)
        try r.arrancar()
        defer { r.parar() }
        var dec = DecodificadorPCM()
        let pedazo = dec.decodificar(tonoPCM(hz: 1000, segundos: 0.04, tasa: 24_000))
        // Una ráfaga de 2 s de golpe (como cuando la red se atora y suelta todo).
        for _ in 0..<50 { r.alimentar(pedazo) }
        XCTAssertLessThanOrEqual(r.enCola, r.politica.maxSegundos + r.politica.colchonSegundos + 0.001)
        XCTAssertGreaterThan(r.enCola, 0)
        XCTAssertGreaterThan(r.pedazosTirados, 30, "lo que pasa del tope se tira")
        XCTAssertTrue(r.corriendo)
        // Se toca: la cola baja sola.
        let antes = r.enCola
        let espera = expectation(description: "la cola baja")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.6) { espera.fulfill() }
        wait(for: [espera], timeout: 2)
        XCTAssertLessThan(r.enCola, antes, "el motor consume lo encolado")
    }

    /// El motor completo con un flujo armado: reporta en vivo, nivel, callado, y se reconecta.
    func testMotorReportaYSeReconecta() async throws {
        let tono = tonoPCM(hz: 1000, segundos: 0.2, tasa: 16_000)
        let silencio = Data(count: 16_000 / 25 * 2)
        let intentos = Contador()
        let reportes = Lista<ReporteEscucha>()
        let m = MotorEscucha(tasa: 16_000, abrir: {
            switch intentos.sumar() {
            case 1: return flujoDe([tono], terminaCon: ErrorAPI.fueraDeRed("se cortó la conexión con el deck"))
            case 2: return flujoDe([silencio, silencio])
            default: return flujoDe([], terminaCon: ErrorAPI.sinFicha("esa no es la ficha de control"))
            }
        }, dormir: { _ in })
        m.alReportar = { reportes.agregar($0) }
        m.iniciar(tocar: false)
        for _ in 0..<100 where m.activo { try await Task.sleep(nanoseconds: 20_000_000) }
        XCTAssertFalse(m.activo, "con la ficha mala se para solo")
        let l = reportes.valores
        XCTAssertTrue(l.contains { $0.enlace == .enVivo && !$0.callado && $0.nivelDB > -12 }, "el tono se oye")
        XCTAssertTrue(l.contains { if case .reintentando = $0.enlace { return true } else { return false } }, "se cortó y reintentó")
        XCTAssertTrue(l.contains { $0.enlace == .enVivo && $0.callado }, "el silencio del deck es «callado», no «cortado»")
        XCTAssertEqual(l.last?.enlace, .parado(.sinFicha("esa no es la ficha de control")))
        XCTAssertEqual(intentos.valor, 3)
        XCTAssertEqual(m.reporteActual.bytes, tono.count + 2 * silencio.count)
    }
}

/// Experimento (solo con DOGMA_DERIVA=1): alimentar a ritmo exacto de reloj y ver si la cola crece.
final class DerivaTests: XCTestCase {
    func testDerivaDelReloj() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["DOGMA_DERIVA"] == "1")
        try AVAudioSession.sharedInstance().setCategory(.playback)
        try AVAudioSession.sharedInstance().setActive(true)
        let r = ReproductorPCM(tasa: 16_000)
        r.politica = PoliticaCola(maxSegundos: 10, objetivoSegundos: 5, colchonSegundos: 0.1)
        try r.arrancar()
        var dec = DecodificadorPCM()
        let pedazo = dec.decodificar(tonoPCM(hz: 1000, segundos: 0.04, tasa: 16_000))
        let t0 = Date()
        for i in 0..<150 {
            r.alimentar(pedazo)
            Thread.sleep(until: t0.addingTimeInterval(Double(i + 1) * 0.04))
            if i % 25 == 0 { print("DERIVA t=\(String(format: "%.2f", Date().timeIntervalSince(t0))) cola_ms=\(Int(r.enCola * 1000)) tasa_salida=\(AVAudioSession.sharedInstance().sampleRate)") }
        }
        r.parar()
    }
}
