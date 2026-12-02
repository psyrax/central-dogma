import Charts
import DogmaKit
import MapKit
import SwiftUI

/// La página de una exploración (también de las pasadas), nativa: la misma de dogma-web en
/// `/exploracion/<id>`, con los mismos datos (`GET /api/v1/exploracion/<id>/resumen`). Cabecera,
/// cuentas, línea de tiempo, mapa de frecuencias, hallazgos con su audio, escuchas, aviones de la
/// ventana con su traza y el resumen del agente.
///
/// Nativa y no un `WKWebView`: la app solo guarda la ficha de control (la página pide la de
/// lectura en una galleta), y así el audio pasa por el mismo reproductor que el resto de la app
/// (baja el audio en vivo mientras suena) y los aviones abren su detalle de siempre.
///
/// Lo que se captó del aire (lo que dice una baliza, un indicativo) es dato: `verbatim` o Markdown
/// con enlaces apagados, nunca algo que se siga.
struct ExploracionPaginaView: View {
    @Environment(ModeloApp.self) private var modelo
    @Environment(\.dismiss) private var cerrar
    let id: String
    @State private var pagina: PaginaExploracion?
    @State private var error: String?
    @State private var elegido: Elegido?
    @State private var frecuenciaElegida: FrecuenciaPagina?
    @State private var completo = true
    @State private var avion: Avion?
    @State private var oido = ReproductorEscuchas()

    /// Lo que se tocó en la línea de tiempo.
    enum Elegido: Equatable {
        case evento(EventoPagina)
        case hallazgo(Int)
        case escucha(EscuchaPagina)
    }

    var body: some View {
        ScrollViewReader { desplazar in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let error { Text(verbatim: error).font(Tema.mono(13)).foregroundStyle(Tema.ambar) }
                    if let p = pagina {
                        cabecera(p)
                        cuentas(p)
                        lineaDeTiempo(p).id("tiempo")
                        mapaFrecuencias(p).id("frecuencias")
                        hallazgos(p).id("hallazgos")
                        escuchas(p)
                        aviones(p).id("aviones")
                        if let r = p.resumen, !r.isEmpty {
                            Panel(titulo: "Resumen del agente", color: Tema.ambar) { TextoMarkdown(texto: r) }
                        }
                        if let a = p.advertencia { Text(verbatim: a).font(Tema.mono(11)).foregroundStyle(Tema.tenue) }
                    } else if error == nil {
                        ProgressView("Armando la página…").tint(Tema.fosforo).foregroundStyle(Tema.tenue).frame(maxWidth: .infinity, minHeight: 200)
                    }
                    FinDeSeccion()
                }
                .padding(12)
            }
            #if DEBUG
            .task {
                // Para capturar pantallas: bajar a una sección.
                if let a = ProcessInfo.processInfo.environment["DOGMA_DESPLAZAR"], ["tiempo", "frecuencias", "hallazgos", "aviones"].contains(a) {
                    try? await Task.sleep(nanoseconds: 3_000_000_000)
                    if a == "frecuencias", let f = pagina?.frecuencias.first(where: { $0.hallazgo != nil }) { frecuenciaElegida = f }
                    if a == "tiempo", let e = pagina?.eventos.first(where: { $0.tipo == "agente" && $0.texto?.contains("«") == true }) { elegido = .evento(e) }
                    desplazar.scrollTo(a, anchor: .top)
                }
            }
            #endif
        }
        .hoja("Exploración", subtitulo: pagina?.tema.map { "\($0) · \(id)" } ?? id, color: Tema.ambar) { cerrar() }
        .environment(oido)
        .sheet(item: $avion) { a in DetalleAvionView(avion: a).environment(modelo) }
        .onDisappear { oido.parar(modelo) }
        .task {
            // Mientras corre se vuelve a armar cada 10 s; terminada, una vez.
            while !Task.isCancelled {
                await cargar()
                guard pagina?.enCurso == true else { break }
                try? await Task.sleep(nanoseconds: 10_000_000_000)
            }
        }
    }

    private func cargar() async {
        guard IdExploracion.valido(id) else {
            error = "esa exploración no existe"
            return
        }
        do {
            pagina = try await modelo.cliente.obtener("exploracion/\(id)/resumen")
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }

    // MARK: - Cabecera y cuentas

    private func cabecera(_ p: PaginaExploracion) -> some View {
        Panel(titulo: "Exploración \(p.id)", color: Tema.ambar) {
            Text(verbatim: (p.tema?.isEmpty == false ? p.tema! : "sin tema").uppercased())
                .font(Tema.mono(28, .heavy)).foregroundStyle(Tema.ambar).fixedSize(horizontal: false, vertical: true)
            if let t = p.titular, !t.isEmpty {
                TextoMarkdown(texto: t, tamano: 18)
            } else {
                Text("Sin resumen del agente.").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            }
            Dato(rotulo: "Inicio", valor: Formato.hora(p.inicio))
            Dato(rotulo: "Fin", valor: Formato.hora(p.fin))
            Dato(rotulo: "Duración", valor: Formato.duracion(p.duracionS))
            Dato(rotulo: "Turnos", valor: p.turnos.map { t in p.maxTurnos.map { "\(t) de \($0)" } ?? "\(t)" } ?? "—")
            Dato(rotulo: "Estado", valor: p.estadoTexto ?? "—", color: p.estado == "completo" ? Tema.fosforo : (p.estado == "sin_informe" ? Tema.alarma : Tema.ambar))
            if !p.faltan.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("SE ARMÓ CON LO QUE HABÍA. FALTA:").font(Tema.mono(12, .bold)).foregroundStyle(Tema.ambar)
                    ForEach(p.faltan, id: \.self) { f in
                        Text(verbatim: "• " + f).font(.system(size: 14)).foregroundStyle(Tema.claro.opacity(0.85)).fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(8)
                .overlay(alignment: .leading) { Rectangle().fill(Tema.ambar).frame(width: 3) }
                .accessibilityIdentifier("faltan")
            }
        }
    }

    private func cuentas(_ p: PaginaExploracion) -> some View {
        let s = p.estadisticas
        let celdas: [(String, String, Color)] = [
            ("\(s?.escuchas ?? p.escuchas.count)", "ESCUCHAS" + ((s?.escuchasEnDisco).map { $0 != (s?.escuchas ?? 0) ? " (\($0) EN DISCO)" : "" } ?? ""), Tema.fosforo),
            (FilaEscucha.tiempo(s?.segundosGrabados ?? 0), "GRABADO", Tema.fosforo),
            ("\(s?.bandas.count ?? 0)", "BANDAS" + ((s?.bandas.isEmpty ?? true) ? "" : ": " + s!.bandas.joined(separator: " · ").uppercased()), Tema.fosforo),
            ("\(p.cuantos("identificado"))", "IDENTIFICADOS", ColorClase.de("identificado")),
            ("\(p.cuantos("sin-identificar"))", "SIN IDENTIFICAR", ColorClase.de("sin-identificar")),
            ("\(p.cuantos("interferencia"))", "INTERFERENCIA", ColorClase.de("interferencia")),
            ("\(s?.ordenes ?? 0)", "ÓRDENES" + ((s?.errores ?? 0) > 0 ? " (\(s!.errores!) CON ERROR)" : ""), Tema.fosforo),
            ("\(p.avionesTotal ?? p.aviones.count)", "AVIONES EN LA VENTANA", Tema.fosforo),
        ]
        return Panel(titulo: "Cuentas") {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 110), spacing: 8)], spacing: 8) {
                ForEach(Array(celdas.enumerated()), id: \.offset) { _, c in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: c.0).font(Tema.mono(28, .heavy)).foregroundStyle(c.2).lineLimit(1).minimumScaleFactor(0.6)
                        Text(verbatim: c.1).font(Tema.mono(10, .bold)).foregroundStyle(Tema.tenue).fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, minHeight: 70, alignment: .topLeading)
                    .overlay(alignment: .leading) { Rectangle().fill(c.2).frame(width: 3) }
                    .overlay(Rectangle().stroke(Tema.rejilla, lineWidth: 1))
                }
            }
        }
    }

    // MARK: - Línea de tiempo

    /// Una marca de la línea: carril, hora, color, si es aproximada, qué abre al tocarla.
    struct Marca: Identifiable {
        let id: String
        let carril: String
        let cuando: Date
        let color: Color
        let aprox: Bool
        let que: Elegido
    }

    static let carriles = ["ÓRDENES", "ESCUCHAS", "HALLAZGOS", "NARRACIÓN"]

    static func marcas(_ p: PaginaExploracion) -> [Marca] {
        var m: [Marca] = []
        let fecha = { (t: Int64) in Date(timeIntervalSince1970: TimeInterval(t)) }
        for e in p.eventos {
            guard let t = e.t else { continue }
            if e.tipo == "orden" {
                let color = e.accion == "hallazgo" ? Tema.ambar : (e.accion == "escuchar" ? Tema.claro : Tema.fosforo)
                m.append(Marca(id: "e\(e.n)", carril: "ÓRDENES", cuando: fecha(t), color: color, aprox: e.aprox, que: .evento(e)))
            } else if e.tipo == "agente" {
                m.append(Marca(id: "e\(e.n)", carril: "NARRACIÓN", cuando: fecha(t), color: Tema.ambar, aprox: e.aprox, que: .evento(e)))
            }
        }
        for s in p.escuchas {
            guard let t = s.ts else { continue }
            m.append(Marca(id: "s\(s.archivo)", carril: "ESCUCHAS", cuando: fecha(t), color: s.enDisco ? Tema.fosforo : Tema.tenue, aprox: false, que: .escucha(s)))
        }
        for k in p.hallazgos.indices {
            guard let t = p.hora(deHallazgo: k) else { continue }
            m.append(Marca(id: "h\(k)", carril: "HALLAZGOS", cuando: fecha(t), color: ColorClase.de(p.hallazgos[k].clase), aprox: p.hallazgos[k].ts == nil, que: .hallazgo(k)))
        }
        return m
    }

    private func lineaDeTiempo(_ p: PaginaExploracion) -> some View {
        let marcas = Self.marcas(p)
        let t0 = Date(timeIntervalSince1970: TimeInterval(p.inicio ?? 0))
        let t1 = Date(timeIntervalSince1970: TimeInterval(max(p.fin ?? 0, (p.inicio ?? 0) + 60)))
        return Panel(titulo: "Línea de tiempo") {
            if marcas.isEmpty {
                Text("No quedó nada con hora que poner en la línea.").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            } else {
                Chart(marcas) { m in
                    PointMark(x: .value("Hora", m.cuando), y: .value("Carril", m.carril))
                        .symbol(m.carril == "HALLAZGOS" ? .diamond : (m.carril == "ÓRDENES" ? .square : .circle))
                        .symbolSize(m.carril == "HALLAZGOS" ? 160 : 70)
                        .foregroundStyle(m.color.opacity(m.aprox ? 0.4 : 1))
                }
                .chartXScale(domain: t0...t1)
                .chartYScale(domain: Self.carriles)
                .chartXAxis {
                    AxisMarks(values: .automatic(desiredCount: 5)) { _ in
                        AxisGridLine().foregroundStyle(Tema.rejilla)
                        AxisValueLabel(format: .dateTime.hour().minute()).foregroundStyle(Tema.tenue).font(Tema.mono(10))
                    }
                }
                .chartYAxis {
                    AxisMarks(position: .leading) { _ in
                        AxisGridLine().foregroundStyle(Tema.rejilla)
                        AxisValueLabel().foregroundStyle(Tema.tenue).font(Tema.mono(10))
                    }
                }
                .chartOverlay { proxy in
                    GeometryReader { geo in
                        Rectangle().fill(.clear).contentShape(Rectangle())
                            .onTapGesture { punto in
                                guard let marco = proxy.plotFrame else { return }
                                let origen = geo[marco].origin
                                let x = punto.x - origen.x
                                guard let carril: String = proxy.value(atY: punto.y - origen.y) else { return }
                                // La marca de ese carril más cercana al dedo (en pantalla).
                                let cerca = marcas.filter { $0.carril == carril }.min { a, b in
                                    abs((proxy.position(forX: a.cuando) ?? 0) - x) < abs((proxy.position(forX: b.cuando) ?? 0) - x)
                                }
                                if let cerca { elegido = cerca.que }
                            }
                    }
                }
                .frame(height: 190)
                .accessibilityIdentifier("linea-de-tiempo")
                Text("Las marcas tenues son de hora aproximada (Claude Code no fecha sus pasos: se reparten entre las escuchas y los hallazgos, que sí tienen hora). Toca una marca.")
                    .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                if let elegido { detalle(elegido, p) }
            }
        }
    }

    @ViewBuilder
    private func detalle(_ e: Elegido, _ p: PaginaExploracion) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            switch e {
            case .hallazgo(let k):
                TarjetaHallazgo(hallazgo: p.hallazgos[k], escucha: p.escucha(p.hallazgos[k].archivo))
            case .escucha(let s):
                Dato(rotulo: "Escucha", valor: "\(Formato.mhz(s.mhz)) MHz")
                Dato(rotulo: "Cuándo", valor: Formato.hora(s.ts))
                Dato(rotulo: "Duración", valor: s.segundos.map { String(format: "%.1f s", $0) } ?? "—")
                if s.enDisco { FilaEscucha(nombre: s.archivo) } else { Text(verbatim: "\(s.archivo): ya no está en el disco").font(Tema.mono(12)).foregroundStyle(Tema.tenue) }
            case .evento(let ev):
                Text(verbatim: "\(Formato.hora(ev.t))\(ev.aprox ? " (aprox)" : "") · paso \(ev.n + 1)").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                if ev.tipo == "orden" {
                    Text(verbatim: "$ " + (ev.texto ?? "")).font(Tema.mono(14, .semibold)).foregroundStyle(Tema.ambar).fixedSize(horizontal: false, vertical: true)
                    if let r = p.eventos.first(where: { $0.n == ev.n + 1 && $0.tipo == "respuesta" }) {
                        Text(verbatim: r.texto ?? "(sin salida)").font(Tema.mono(13)).foregroundStyle(r.error == true ? Tema.alarma : Tema.claro).fixedSize(horizontal: false, vertical: true)
                    }
                    if let k = ev.hallazgo, k < p.hallazgos.count { TarjetaHallazgo(hallazgo: p.hallazgos[k], escucha: p.escucha(p.hallazgos[k].archivo)) }
                } else {
                    TextoMarkdown(texto: ev.texto ?? "", tamano: 16)
                    EscuchasCitadas(texto: ev.escuchas.joined(separator: " "))
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tema.ambar.opacity(0.06))
        .overlay(alignment: .leading) { Rectangle().fill(Tema.ambar).frame(width: 3) }
        .textSelection(.enabled)
        .accessibilityIdentifier("detalle-linea")
    }

    // MARK: - Mapa de frecuencias

    private func mapaFrecuencias(_ p: PaginaExploracion) -> some View {
        let fr = p.frecuencias.filter { $0.mhz > 0 }
        let (fmin, fmax) = (fr.map(\.mhz).min() ?? 24, fr.map(\.mhz).max() ?? 1700)
        var dominio = completo ? min(24, fmin)...max(1700, fmax) : (fmin / 1.15)...(fmax * 1.15)
        if dominio.upperBound / dominio.lowerBound < 1.01 { dominio = (dominio.lowerBound * 0.98)...(dominio.upperBound * 1.02) }
        // Tres alturas para que las etiquetas de frecuencias vecinas no se encimen.
        let alturas: [Double] = fr.indices.map { i in Double(i % 3) }
        return Panel(titulo: "Mapa de frecuencias") {
            HStack(spacing: 8) {
                Button("24–1700 MHz") { completo = true }.buttonStyle(BotonMuro(lleno: completo))
                Button("Solo lo tocado") { completo = false }.buttonStyle(BotonMuro(lleno: !completo))
            }
            if fr.isEmpty {
                Text("No hay frecuencias tocadas que dibujar.").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            } else {
                Chart {
                    ForEach(Array(fr.enumerated()), id: \.offset) { i, f in
                        RuleMark(x: .value("MHz", f.mhz), yStart: .value("", 0), yEnd: .value("", alturas[i] + 1))
                            .foregroundStyle(ColorClase.de(f.clase).opacity(0.5))
                        PointMark(x: .value("MHz", f.mhz), y: .value("", alturas[i] + 1))
                            .symbolSize(f.nivelDb.map { 60 + min(max($0, 0), 40) / 40 * 340 } ?? 90)
                            .foregroundStyle(ColorClase.de(f.clase))
                            .annotation(position: .top, spacing: 2) {
                                Text(verbatim: String(format: "%.4f", f.mhz)).font(Tema.mono(10)).foregroundStyle(ColorClase.de(f.clase))
                            }
                    }
                }
                .chartXScale(domain: dominio, type: .log)
                .chartYScale(domain: 0...4.2)
                .chartYAxis(.hidden)
                .chartXAxis {
                    AxisMarks(values: completo ? [24, 50, 100, 200, 500, 1000, 1700].filter { dominio.contains($0) } : Self.marcasMhz(dominio)) { v in
                        AxisGridLine().foregroundStyle(Tema.rejilla)
                        AxisValueLabel { if let d = v.as(Double.self) { Text(verbatim: d >= 100 || d == d.rounded() ? String(format: "%.0f", d) : String(format: "%.1f", d)) } }
                            .foregroundStyle(Tema.tenue).font(Tema.mono(10))
                    }
                }
                .chartOverlay { proxy in
                    GeometryReader { geo in
                        Rectangle().fill(.clear).contentShape(Rectangle())
                            .onTapGesture { punto in
                                guard let marco = proxy.plotFrame else { return }
                                let x = punto.x - geo[marco].origin.x
                                frecuenciaElegida = fr.min { a, b in
                                    abs((proxy.position(forX: a.mhz) ?? 0) - x) < abs((proxy.position(forX: b.mhz) ?? 0) - x)
                                }
                            }
                    }
                }
                .frame(height: 170)
                .accessibilityIdentifier("mapa-frecuencias")
                Leyenda()
                if let f = frecuenciaElegida, let g = fr.first(where: { $0.mhz == f.mhz }) {
                    if let k = g.hallazgo, k < p.hallazgos.count {
                        TarjetaHallazgo(hallazgo: p.hallazgos[k], escucha: p.escucha(p.hallazgos[k].archivo))
                    } else {
                        VStack(alignment: .leading, spacing: 4) {
                            Dato(rotulo: "Frecuencia", valor: "\(Formato.mhz(g.mhz)) MHz", color: ColorClase.de(g.clase))
                            Dato(rotulo: "Banda", valor: g.plan ?? "—")
                            Dato(rotulo: "Nivel", valor: g.nivelDb.map { String(format: "SNR %.1f dB", $0) } ?? "sin dato")
                            Text(verbatim: g.que ?? "").font(.system(size: 15)).foregroundStyle(Tema.claro)
                            ForEach(g.escuchas.filter { a in p.escucha(a)?.enDisco == true }, id: \.self) { FilaEscucha(nombre: $0) }
                        }
                    }
                }
                Text("Escala logarítmica; el tamaño es el mejor SNR que el barrido le conoce a esa frecuencia. Toca un punto para su ficha.")
                    .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
            }
        }
    }

    /// Marcas de un eje logarítmico: 1, 2 y 5 por década; en un rango angosto, cinco parejas.
    static func marcasMhz(_ d: ClosedRange<Double>) -> [Double] {
        var r: [Double] = []
        for e in Int(log10(d.lowerBound).rounded(.down))...Int(log10(d.upperBound).rounded(.up)) {
            for m in [1.0, 2, 5] where d.contains(m * pow(10, Double(e))) { r.append(m * pow(10, Double(e))) }
        }
        return r.count >= 3 ? r : (0...4).map { d.lowerBound + (d.upperBound - d.lowerBound) * Double($0) / 4 }
    }

    // MARK: - Hallazgos, escuchas, aviones

    private func hallazgos(_ p: PaginaExploracion) -> some View {
        Panel(titulo: "Hallazgos") {
            if p.hallazgos.isEmpty { Text("No anotó hallazgos.").font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
            ForEach(Array(p.hallazgos.enumerated()), id: \.offset) { _, h in
                TarjetaHallazgo(hallazgo: h, escucha: p.escucha(h.archivo))
            }
            if p.hallazgosDelInforme == true {
                Text("Salen de las tablas del informe: esta exploración no dejó sus hallazgos anotados.").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
            }
        }
    }

    private func escuchas(_ p: PaginaExploracion) -> some View {
        Panel(titulo: "Escuchas") {
            if p.escuchas.isEmpty { Text("No grabó escuchas.").font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
            ForEach(p.escuchas) { s in
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text(verbatim: "\(Formato.mhz(s.mhz)) MHz").font(Tema.mono(17, .bold)).foregroundStyle(Tema.fosforo)
                        Text(verbatim: s.plan ?? "").font(Tema.mono(12)).foregroundStyle(Tema.ambar)
                        Spacer()
                        Text(verbatim: s.segundos.map { String(format: "%.1f s", $0) } ?? "—").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                    }
                    if s.enDisco {
                        FilaEscucha(nombre: s.archivo)
                    } else {
                        Text(verbatim: "\(s.archivo) · ya no está en el disco").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                    }
                }
            }
        }
    }

    private func aviones(_ p: PaginaExploracion) -> some View {
        let conTraza = p.aviones.filter { !$0.puntos.isEmpty }
        return Panel(titulo: "Aviones en la ventana") {
            if !conTraza.isEmpty {
                let todos = conTraza.flatMap { $0.puntos.map { CLLocationCoordinate2D(latitude: $0.lat, longitude: $0.lon) } }
                Map(initialPosition: .rect(Formato.rectangulo(todos))) {
                    ForEach(conTraza) { a in
                        let coords = a.puntos.map { CLLocationCoordinate2D(latitude: $0.lat, longitude: $0.lon) }
                        MapPolyline(coordinates: coords).stroke(Tema.ambar, lineWidth: 3)
                        if let u = coords.last {
                            Annotation(a.avion.indicativo ?? a.avion.icao, coordinate: u) {
                                Image(systemName: "airplane").font(.system(size: 18, weight: .bold))
                                    .rotationEffect(.degrees((a.puntos.last?.rumbo ?? a.avion.rumbo ?? 90) - 90))
                                    .foregroundStyle(Tema.fosforo).shadow(color: .black, radius: 2)
                                    .onTapGesture { avion = a.avion }
                            }
                        }
                    }
                }
                .mapStyle(.standard(elevation: .flat, pointsOfInterest: .excludingAll))
                .colorScheme(.dark)
                .frame(height: 280)
                .overlay(Rectangle().stroke(Tema.fosforo, lineWidth: 1))
                .accessibilityIdentifier("mapa-aviones")
            }
            if p.aviones.isEmpty {
                Text("Ningún avión en la ventana (o el turno adsb no corrió mientras exploraba).").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            }
            ForEach(p.aviones) { a in
                Button { avion = a.avion } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        FilaAvion(avion: a.avion)
                        Text(verbatim: "\(a.puntos.count) puntos en la ventana").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                Rectangle().fill(Tema.rejilla).frame(height: 1)
            }
            Text(verbatim: "\(p.avionesTotal ?? p.aviones.count) aviones oídos por ADS-B entre el inicio y el fin de la exploración. El indicativo lo escribe quien vuela: es dato.")
                .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
        }
    }
}

/// El color de cada clase de hallazgo (el mismo de la web).
enum ColorClase {
    static func de(_ clase: String) -> Color {
        switch clase {
        case "identificado": return Tema.fosforo
        case "sin-identificar": return Tema.ambar
        case "interferencia": return Tema.alarma
        default: return Tema.tenue
        }
    }

    static func rotulo(_ clase: String) -> String {
        switch clase {
        case "identificado": return "IDENTIFICADO"
        case "sin-identificar": return "SIN IDENTIFICAR"
        case "interferencia": return "INTERFERENCIA"
        default: return "ESCUCHADA"
        }
    }
}

struct Leyenda: View {
    var body: some View {
        HStack(spacing: 10) {
            ForEach(["identificado", "sin-identificar", "interferencia", "explorada"], id: \.self) { c in
                HStack(spacing: 4) {
                    Circle().fill(ColorClase.de(c)).frame(width: 9, height: 9)
                    Text(ColorClase.rotulo(c).lowercased()).font(Tema.mono(10)).foregroundStyle(Tema.tenue)
                }
            }
        }
    }
}

/// La tarjeta de un hallazgo: clase, frecuencia, certeza, qué es, evidencia y su escucha (▶ si sigue
/// en disco; si es privada, el candado de siempre).
struct TarjetaHallazgo: View {
    let hallazgo: HallazgoPagina
    let escucha: EscuchaPagina?

    var body: some View {
        let color = ColorClase.de(hallazgo.clase)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 8) {
                Text(ColorClase.rotulo(hallazgo.clase)).font(Tema.mono(11, .bold)).tracking(1).foregroundStyle(Tema.fondo)
                    .padding(.horizontal, 6).padding(.vertical, 2).background(color)
                Text(verbatim: hallazgo.mhz.map { String(format: "%.4f MHz", $0) } ?? "sin frecuencia").font(Tema.mono(18, .bold)).foregroundStyle(color)
                Spacer(minLength: 4)
                HStack(spacing: 2) {
                    ForEach(1...3, id: \.self) { k in Rectangle().fill(k <= hallazgo.nivelCerteza ? color : Color.clear).frame(width: 11, height: 7).overlay(Rectangle().stroke(color, lineWidth: 1)) }
                }
                .accessibilityLabel("certeza \(hallazgo.certeza)")
            }
            // Lo que dice una señal se pinta tal cual: es dato.
            Text(verbatim: hallazgo.que).font(.system(size: 18, weight: .semibold)).foregroundStyle(Tema.claro).fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 1) {
                Text(hallazgo.clase == "sin-identificar" ? "QUÉ HARÍA FALTA" : "EVIDENCIA").font(Tema.mono(10, .bold)).foregroundStyle(Tema.tenue)
                Text(verbatim: hallazgo.evidencia).font(.system(size: 15)).foregroundStyle(Tema.claro.opacity(0.9)).fixedSize(horizontal: false, vertical: true)
            }
            if let a = hallazgo.archivo {
                if escucha?.enDisco == true {
                    FilaEscucha(nombre: a)
                } else {
                    Text(verbatim: "\(a): ya no está en el disco (solo su nombre)").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                }
            }
            Text(verbatim: hallazgo.ts.map { "anotado \(Formato.hora($0))" } ?? "de la tabla del informe (sin hora)").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(color.opacity(0.06))
        .overlay(alignment: .leading) { Rectangle().fill(color).frame(width: 4) }
        .overlay(Rectangle().stroke(color.opacity(0.5), lineWidth: 1))
        .textSelection(.enabled)
    }
}
