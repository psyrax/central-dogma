import XCTest

/// Pruebas de UI de la ampliación 3: el menú lateral abre y cierra (botón, tocando fuera,
/// deslizando), marca la sección activa, y en cada sección la raya final («fin-seccion»), ya
/// desplazada hasta abajo, queda arriba de la barra de audio y abajo de la cabecera: nada encimado.
///
/// Sin deck, las secciones muestran sus avisos de «esperando». Con un deck de prueba
/// (`TEST_RUNNER_DOGMA_DECK` y `TEST_RUNNER_DOGMA_FICHA_ARCHIVO`, como las de integración), las
/// secciones se llenan con datos de verdad y la prueba vale más.
final class NavegacionUITests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        let e = ProcessInfo.processInfo.environment
        if let deck = e["DOGMA_DECK"] { app.launchEnvironment["DOGMA_DECK"] = deck }
        if let ficha = e["DOGMA_FICHA_ARCHIVO"] { app.launchEnvironment["DOGMA_FICHA_ARCHIVO"] = ficha }
        app.launchEnvironment["DOGMA_PANTALLA"] = "muro"
        app.launch()
    }

    private func elemento(_ id: String) -> XCUIElement {
        app.descendants(matching: .any)[id]
    }

    private var panel: XCUIElement { elemento("menu-panel") }

    private func abrirMenu() {
        let boton = app.buttons["menu-abrir"]
        XCTAssertTrue(boton.waitForExistence(timeout: 5), "no está el botón de menú")
        boton.tap()
        XCTAssertTrue(panel.waitForExistence(timeout: 3), "el menú no abrió")
    }

    private func esperarCerrado(_ por: String) {
        let cerrado = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: panel)
        wait(for: [cerrado], timeout: 3)
        XCTAssertTrue(app.buttons["menu-abrir"].isHittable, "tras cerrar (\(por)) no se puede tocar el menú")
    }

    func testMenuAbreYCierra() {
        // Con el botón CERRAR.
        abrirMenu()
        let muro = app.buttons["menu-muro"]
        XCTAssertTrue(muro.exists)
        XCTAssertTrue(muro.isSelected, "la sección activa no está marcada")
        XCTAssertFalse(app.buttons["menu-dial"].isSelected)
        for s in ["muro", "dial", "aviones", "alertas", "agente", "sistema", "gps", "conexion"] {
            XCTAssertTrue(app.buttons["menu-\(s)"].exists, "falta \(s) en el menú")
        }
        XCTAssertFalse(app.tabBars.firstMatch.exists, "sigue la barra de pestañas")
        app.buttons["menu-cerrar"].tap()
        esperarCerrado("botón")

        // Tocando fuera del panel.
        abrirMenu()
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.96, dy: 0.5)).tap()
        esperarCerrado("fuera")

        // Deslizándolo a la izquierda.
        abrirMenu()
        let desde = app.coordinate(withNormalizedOffset: CGVector(dx: 0.6, dy: 0.55))
        desde.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.55)))
        esperarCerrado("deslizar")

        // Elegir una sección la abre, la marca y cierra el menú.
        abrirMenu()
        app.buttons["menu-gps"].tap()
        esperarCerrado("elegir")
        XCTAssertEqual(elemento("titulo-seccion").label, "GPS")
        abrirMenu()
        XCTAssertTrue(app.buttons["menu-gps"].isSelected)
        app.buttons["menu-cerrar"].tap()
        esperarCerrado("botón")
    }

    func testNadaQuedaDebajoDeLaBarraDeAudio() {
        var secciones = ["muro", "dial", "aviones", "alertas", "agente", "sistema", "gps", "conexion"]
        abrirMenu()
        if app.buttons["menu-rds"].exists { secciones.append("rds") }
        app.buttons["menu-cerrar"].tap()
        esperarCerrado("botón")

        for s in secciones {
            abrirMenu()
            app.buttons["menu-\(s)"].tap()
            esperarCerrado(s)
            comprobarFinal(de: s)
        }
    }

    /// Desplaza hasta el final y comprueba que la última raya queda entre la cabecera y la barra.
    private func comprobarFinal(de s: String) {
        let barra = elemento("barra-escucha")
        let cabecera = elemento("cabecera")
        let fin = elemento("fin-seccion")
        XCTAssertTrue(barra.waitForExistence(timeout: 3), "\(s): no está la barra de audio")
        XCTAssertTrue(fin.waitForExistence(timeout: 8), "\(s): no está el final de la sección")
        // Deja que lleguen los datos (pueden alargar la página) antes de bajar.
        sleep(2)
        var anterior = CGRect.null
        for _ in 0..<30 {
            let f = fin.frame
            if f == anterior { break }
            anterior = f
            // Arrastre por el borde izquierdo: lejos de la regla del dial y de los deslizadores.
            let a = app.coordinate(withNormalizedOffset: CGVector(dx: 0.04, dy: 0.72))
            a.press(forDuration: 0.02, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.04, dy: 0.22)))
        }
        sleep(1)
        let f = fin.frame, b = barra.frame, c = cabecera.frame
        let adjunto = XCTAttachment(screenshot: app.screenshot())
        adjunto.name = "final-\(s)"
        adjunto.lifetime = .keepAlways
        add(adjunto)
        XCTAssertLessThanOrEqual(f.maxY, b.minY + 0.5, "\(s): el final (\(f)) queda debajo de la barra de audio (\(b))")
        XCTAssertGreaterThanOrEqual(f.minY, c.maxY - 0.5, "\(s): el final (\(f)) queda debajo de la cabecera (\(c))")
        XCTAssertLessThanOrEqual(b.maxY, app.frame.maxY + 0.5, "\(s): la barra se sale de la pantalla")
    }

    func testTecladoNoQuedaEncimaDeLaBarra() {
        abrirMenu()
        app.buttons["menu-conexion"].tap()
        esperarCerrado("elegir")
        let campo = app.textFields.firstMatch
        XCTAssertTrue(campo.waitForExistence(timeout: 3))
        campo.tap()
        if app.keyboards.firstMatch.waitForExistence(timeout: 3) {
            // Con el teclado arriba la barra se esconde (no se queda flotando encima de él).
            let oculta = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: elemento("barra-escucha"))
            wait(for: [oculta], timeout: 3)
            // Abrir el menú baja el teclado y la barra regresa.
            app.buttons["menu-abrir"].tap()
            app.buttons["menu-cerrar"].tap()
            XCTAssertTrue(elemento("barra-escucha").waitForExistence(timeout: 3))
        } else {
            // Teclado físico del simulador conectado: no sale el de pantalla; la barra sigue.
            XCTAssertTrue(elemento("barra-escucha").exists)
        }
    }
}
