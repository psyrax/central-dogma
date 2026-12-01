import DogmaKit
import SwiftUI

/// GPS: lo de la pantalla POSICIÓN del muro. Con fix: tipo, lat/lon/alt y DOP. Sin fix: el
/// diagnóstico en una frase. Siempre: satélites por constelación, el cielo polar, la tabla de
/// satélites, PPS, módulo, firmware, tramas por segundo, errores y las últimas tramas crudas.
struct GpsView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var gps: EstadoGps?
    @State private var error: String?

    var body: some View {
        ScrollViewReader { desplazar in
        ScrollView {
            VStack(spacing: 12) {
                if let error { Text(error).font(Tema.mono(13)).foregroundStyle(Tema.ambar).frame(maxWidth: .infinity, alignment: .leading) }
                if let g = gps {
                    PanelFix(gps: g)
                    if g.haySondas != false {
                        PanelReceptor(gps: g)
                        PanelSatelites(gps: g).id("satelites")
                        PanelTramas(crudas: g.crudas ?? [])
                    }
                } else if error == nil {
                    Panel(titulo: "GPS") { Text("Preguntándole al receptor…").font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
                }
            }
            .padding(12)
        }
        #if DEBUG
        .task {
            // Para capturar pantallas: bajar hasta un panel.
            if ProcessInfo.processInfo.environment["DOGMA_DESPLAZAR"] == "satelites" {
                try? await Task.sleep(nanoseconds: 2_500_000_000)
                desplazar.scrollTo("satelites", anchor: .top)
            }
        }
        #endif
        }
        .fondoMuro()
        .navigationTitle("GPS")
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(Tema.fondo, for: .navigationBar)
        .toolbarBackground(.visible, for: .navigationBar)
        .refreshable { await leer() }
        .task {
            // El receptor habla cada segundo: cada 2 s basta para verlo moverse.
            while !Task.isCancelled {
                await leer()
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
        }
    }

    private func leer() async {
        do {
            gps = try await modelo.cliente.obtener("gps")
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }
}

extension DiagnosticoGps {
    var color: Color {
        switch gravedad {
        case "falla": return Tema.alarma
        case "aviso": return Tema.ambar
        default: return Tema.fosforo
        }
    }
}

struct PanelFix: View {
    let gps: EstadoGps

    var body: some View {
        if let f = gps.fix {
            Panel(titulo: "Posición") {
                HStack(alignment: .firstTextBaseline) {
                    Text(gps.tipoFix ?? "FIX").font(Tema.mono(40, .heavy)).foregroundStyle(Tema.fosforo)
                    Text("\(f.satelites ?? gps.enUso ?? 0) SATÉLITES EN USO").font(Tema.mono(13, .bold)).foregroundStyle(Tema.tenue)
                }
                Text(String(format: "%.5f, %.5f", f.lat, f.lon)).font(Tema.mono(24, .bold)).foregroundStyle(Tema.ambar).textSelection(.enabled)
                HStack(alignment: .top) {
                    Cifra(rotulo: "Altitud", valor: f.altM.map { String(format: "%.0f m", $0) } ?? "—", tamano: 22)
                    Cifra(rotulo: "HDOP", valor: (f.hdop ?? gps.hdop).map { String(format: "%.2f", $0) } ?? "—", tamano: 22)
                }
            }
        } else {
            let d = gps.diagnostico
            Panel(titulo: "Sin posición", color: d?.color ?? Tema.ambar) {
                Text("SIN FIX").font(Tema.mono(40, .heavy)).foregroundStyle(Tema.ambar)
                Text(d?.texto ?? "El GPS no tiene posición.").font(.system(size: 16, weight: .medium)).foregroundStyle(d?.color ?? Tema.ambar)
                    .fixedSize(horizontal: false, vertical: true)
                if let s = gps.sonda, s.corriendo != true, (s.caidas ?? 0) > 0 {
                    Dato(rotulo: "Sonda", valor: "caída (\(s.caidas ?? 0) veces)", color: Tema.alarma)
                }
            }
        }
    }
}

struct PanelReceptor: View {
    let gps: EstadoGps

    var body: some View {
        let g = gps
        Panel(titulo: "Receptor") {
            Dato(rotulo: "Tramas", valor: g.hablando == true ? (g.tramasPorS.map { String(format: "%.1f /s", $0) } ?? "\(g.tramas ?? 0)") : "SIN TRAMAS", color: g.hablando == true ? Tema.fosforo : Tema.alarma)
            Dato(rotulo: "Tipo de fix", valor: g.tipoFix?.uppercased() ?? "—", color: (g.tipoFix == "3D" || g.tipoFix == "2D") ? Tema.fosforo : Tema.ambar)
            Dato(rotulo: "A la vista · en uso", valor: "\(g.aLaVista.map(String.init) ?? "—") · \(g.enUso ?? 0)")
            Dato(rotulo: "PDOP · HDOP · VDOP", valor: [g.pdop, g.hdop, g.vdop].map { $0.map { String(format: "%.1f", $0) } ?? "—" }.joined(separator: " · "))
            Dato(rotulo: "Pulso por segundo", valor: pps, color: g.pps == "pulso" ? Tema.fosforo : Tema.tenue)
            Dato(rotulo: "Hora UTC del GPS", valor: g.horaUtc ?? "—")
            Dato(rotulo: g.fechaCreible == false ? "Fecha · no es de hoy" : "Fecha del GPS", valor: g.fecha ?? "—", color: g.fechaCreible == false ? Tema.ambar : Tema.fosforo)
            Dato(rotulo: "Errores de suma", valor: String(g.erroresDeSuma ?? 0), color: (g.erroresDeSuma ?? 0) > 0 ? Tema.ambar : Tema.fosforo)
            Dato(rotulo: "Última trama", valor: g.ultimaTramaHaceS.map { "hace " + Formato.duracion($0) } ?? "—")
            Dato(rotulo: "Módulo", valor: g.modelo ?? "—")
            Dato(rotulo: "Firmware", valor: g.firmware ?? "—")
            Dato(rotulo: "Puerto", valor: g.puerto ?? "el del guion")
            if let s = g.sonda { Dato(rotulo: "Sonda", valor: "\(s.nombre ?? "gps") · \(s.corriendo == true ? "corriendo" : "parada")", color: s.corriendo == true ? Tema.fosforo : Tema.ambar) }
        }
    }

    private var pps: String {
        switch gps.pps {
        case "pulso": return "HAY PULSO"
        case "sin pulso": return "SIN PULSO"
        case "sin dispositivo": return "SIN /dev/pps0"
        default: return "—"
        }
    }
}

/// Resumen por constelación, el cielo polar y la tabla de satélites.
struct PanelSatelites: View {
    let gps: EstadoGps

    var body: some View {
        let sats = gps.satelites ?? []
        Panel(titulo: "Satélites") {
            if sats.isEmpty {
                Text(gps.aLaVista == 0 ? "El receptor no oye ningún satélite: antena desconectada, sin cielo a la vista o pegada a algo." : "El receptor no ha dicho qué satélites ve (tramas GSV).")
                    .font(Tema.mono(13)).foregroundStyle(Tema.ambar)
            } else {
                let conSenal = sats.filter { $0.senalDb != nil }.count
                Text("A LA VISTA \(gps.aLaVista ?? sats.count) · CON SEÑAL \(conSenal) · EN USO \(gps.enUso ?? 0)")
                    .font(Tema.mono(14, .bold)).foregroundStyle(Tema.fosforo)
                Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 3) {
                    GridRow {
                        ForEach(["SIS", "VISTA", "SEÑAL", "USO"], id: \.self) { Text($0).font(Tema.mono(11, .bold)).foregroundStyle(Tema.tenue) }
                    }
                    ForEach(gps.porConstelacion ?? [], id: \.self) { k in
                        GridRow {
                            Text(k.constelacion).font(Tema.mono(14, .bold)).foregroundStyle(Tema.fosforo)
                            Text("\(k.aLaVista ?? 0)").font(Tema.mono(14))
                            Text("\(k.conSenal ?? 0)").font(Tema.mono(14))
                            Text("\(k.enUso ?? 0)").font(Tema.mono(14)).foregroundStyle((k.enUso ?? 0) > 0 ? Tema.fosforo : Tema.tenue)
                        }
                        .foregroundStyle(Tema.fosforo)
                    }
                }
                CieloPolar(satelites: gps.enElCielo)
                    .frame(maxWidth: 320)
                    .aspectRatio(1, contentMode: .fit)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                HStack(spacing: 14) {
                    leyenda("en uso", Tema.fosforo, lleno: true)
                    leyenda("se oye", Tema.ambar, lleno: true)
                    leyenda("no se oye", Tema.tenue, lleno: false)
                }
                Rectangle().fill(Tema.rejilla).frame(height: 1)
                HStack {
                    Text("SIS  N.   EL   AZIM").font(Tema.mono(12, .bold)).foregroundStyle(Tema.tenue)
                    Spacer()
                    Text("dB-Hz").font(Tema.mono(12, .bold)).foregroundStyle(Tema.tenue)
                }
                ForEach(sats) { s in FilaSatelite(sat: s) }
            }
        }
    }

    private func leyenda(_ t: String, _ c: Color, lleno: Bool) -> some View {
        HStack(spacing: 4) {
            Image(systemName: lleno ? "hexagon.fill" : "hexagon").font(.system(size: 10)).foregroundStyle(c)
            Text(t).font(Tema.mono(11)).foregroundStyle(Tema.tenue)
        }
    }
}

extension SateliteGps {
    var color: Color {
        if enUso == true { return Tema.fosforo }
        if senalDb != nil { return Tema.ambar }
        return Tema.tenue
    }
}

struct FilaSatelite: View {
    let sat: SateliteGps

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: sat.enUso == true ? "hexagon.fill" : "hexagon").font(.system(size: 10)).foregroundStyle(sat.color)
            Text(texto).font(Tema.mono(14)).foregroundStyle(sat.color).fixedSize()
            BarraFraccion(fraccion: sat.senalDb.map { Double($0) / 50 }, color: sat.color, alto: 10)
            Text(sat.senalDb.map { String(format: "%2d", $0) } ?? "--").font(Tema.mono(14, .bold)).foregroundStyle(sat.color).frame(width: 26, alignment: .trailing)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(sat.constelacion) \(sat.numero), elevación \(sat.elevacion ?? 0), azimut \(sat.azimut ?? 0), señal \(sat.senalDb ?? 0)\(sat.enUso == true ? ", en uso" : "")")
    }

    private var texto: String {
        let el = sat.elevacion.map { String(format: "%2d°", $0) } ?? "--°"
        let az = sat.azimut.map { String(format: "%03d°", $0) } ?? "---°"
        return "\(sat.constelacion.padding(toLength: 3, withPad: " ", startingAt: 0)) \(String(format: "%3d", sat.numero))  \(el)  \(az)"
    }
}

/// El cielo visto desde el deck: el borde es el horizonte, el centro el cenit y el norte va arriba.
/// GPS en hexágono, las demás constelaciones en rombo; relleno si se oye.
struct CieloPolar: View {
    let satelites: [SateliteGps]

    var body: some View {
        Canvas { ctx, tam in
            let lado = min(tam.width, tam.height)
            let margen: CGFloat = 18
            let radio = lado / 2 - margen
            let c = CGPoint(x: tam.width / 2, y: tam.height / 2)
            for (i, f) in [1.0, 2.0 / 3.0, 1.0 / 3.0].enumerated() {
                let r = radio * f
                ctx.stroke(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r)), with: .color(i == 0 ? Tema.tenue : Tema.rejilla), lineWidth: i == 0 ? 1.5 : 1)
            }
            var cruz = Path()
            cruz.move(to: CGPoint(x: c.x - radio, y: c.y)); cruz.addLine(to: CGPoint(x: c.x + radio, y: c.y))
            cruz.move(to: CGPoint(x: c.x, y: c.y - radio)); cruz.addLine(to: CGPoint(x: c.x, y: c.y + radio))
            ctx.stroke(cruz, with: .color(Tema.rejilla), lineWidth: 1)
            for (t, p) in [("N", CGPoint(x: c.x, y: c.y - radio - 9)), ("S", CGPoint(x: c.x, y: c.y + radio + 9)), ("E", CGPoint(x: c.x + radio + 9, y: c.y)), ("O", CGPoint(x: c.x - radio - 9, y: c.y))] {
                ctx.draw(Text(t).font(Tema.mono(11, .bold)).foregroundColor(Tema.tenue), at: p)
            }
            ctx.draw(Text("30°").font(Tema.mono(8)).foregroundColor(Tema.tenue), at: CGPoint(x: c.x + 12, y: c.y - radio * 2 / 3 + 6))
            ctx.draw(Text("60°").font(Tema.mono(8)).foregroundColor(Tema.tenue), at: CGPoint(x: c.x + 12, y: c.y - radio / 3 + 6))
            for s in satelites {
                guard let el = s.elevacion, let az = s.azimut else { continue }
                let d = radio * CGFloat(90 - el) / 90
                let a = CGFloat(az) * .pi / 180
                let p = CGPoint(x: c.x + sin(a) * d, y: c.y - cos(a) * d)
                let forma = s.constelacion == "GPS" ? hexagono(p, 8) : rombo(p, 8)
                if s.senalDb != nil { ctx.fill(forma, with: .color(s.color)) } else { ctx.fill(forma, with: .color(Tema.fondo)) }
                ctx.stroke(forma, with: .color(s.color), lineWidth: 1.5)
                ctx.draw(Text("\(s.numero)").font(Tema.mono(9, .bold)).foregroundColor(s.color), at: CGPoint(x: p.x, y: p.y + 15))
            }
        }
        .accessibilityLabel("Cielo con \(satelites.count) satélites")
    }

    private func hexagono(_ c: CGPoint, _ r: CGFloat) -> Path {
        var p = Path()
        for i in 0..<6 {
            let a = CGFloat(i) * .pi / 3
            let q = CGPoint(x: c.x + r * cos(a), y: c.y + r * sin(a))
            i == 0 ? p.move(to: q) : p.addLine(to: q)
        }
        p.closeSubpath()
        return p
    }

    private func rombo(_ c: CGPoint, _ r: CGFloat) -> Path {
        var p = Path()
        p.move(to: CGPoint(x: c.x, y: c.y - r)); p.addLine(to: CGPoint(x: c.x + r, y: c.y))
        p.addLine(to: CGPoint(x: c.x, y: c.y + r)); p.addLine(to: CGPoint(x: c.x - r, y: c.y))
        p.closeSubpath()
        return p
    }
}

/// Las últimas líneas del puerto del receptor, tal cual (en rojo las que no traían bien la suma).
struct PanelTramas: View {
    let crudas: [TramaCruda]

    var body: some View {
        Panel(titulo: "Tramas del receptor (NMEA)") {
            if crudas.isEmpty { Text("(nada todavía)").font(Tema.mono(12)).foregroundStyle(Tema.tenue) }
            ScrollView(.horizontal, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(Array(crudas.suffix(16).enumerated()), id: \.offset) { _, t in
                        Text(verbatim: t.linea).font(Tema.mono(11)).foregroundStyle(color(t)).lineLimit(1).fixedSize()
                    }
                }
            }
            .textSelection(.enabled)
        }
    }

    private func color(_ t: TramaCruda) -> Color {
        if t.bien == false { return Tema.alarma }
        if t.linea.hasPrefix("$P") || t.linea.contains("TXT") { return Tema.ambar }
        if t.linea.dropFirst(3).hasPrefix("GSV") { return Tema.fosforo }
        return Tema.tenue
    }
}
