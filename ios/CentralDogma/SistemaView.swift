import Charts
import DogmaKit
import SwiftUI

/// SISTEMA: lo que el muro muestra en su pantalla SISTEMA. El equipo (temperatura, carga, memoria,
/// disco, ventilador, tiempo encendido), el radio y su escala de recuperación, sondas, turnos y los
/// últimos avisos, con la gráfica de los últimos minutos (la junta la app mientras mira).
struct SistemaView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var error: String?

    var body: some View {
        ScrollViewReader { desplazar in
        ScrollView {
            VStack(spacing: 12) {
                if let error { Text(error).font(Tema.mono(13)).foregroundStyle(Tema.ambar).frame(maxWidth: .infinity, alignment: .leading) }
                if let s = modelo.sistema {
                    if let e = s.equipo { PanelEquipoSistema(equipo: e) }
                    PanelHistoria(historia: modelo.historiaSistema)
                    if let esc = s.escaner {
                        PanelRadio(escaner: esc).id("radio")
                        PanelSondasTurnos(escaner: esc)
                        PanelAvisos(avisos: esc.avisos ?? [])
                    } else {
                        Panel(titulo: "Escáner", color: Tema.ambar) {
                            Text(s.errorEscaner ?? "dogma no está corriendo").font(Tema.mono(13)).foregroundStyle(Tema.ambar)
                        }
                    }
                } else if error == nil {
                    Panel(titulo: "Sistema") { Text("Leyendo el equipo…").font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
                }
                FinDeSeccion()
            }
            .padding(12)
        }
        #if DEBUG
        .task {
            // Para capturar pantallas: bajar hasta un panel.
            if ProcessInfo.processInfo.environment["DOGMA_DESPLAZAR"] == "radio" {
                try? await Task.sleep(nanoseconds: 2_500_000_000)
                desplazar.scrollTo("radio", anchor: .top)
            }
        }
        #endif
        }
        .fondoMuro()
        .refreshable { await leer() }
        .task {
            // Mientras la pantalla está a la vista: cada 5 s (el deck guarda la lectura 10 s).
            while !Task.isCancelled {
                await leer()
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    private func leer() async {
        do {
            try await modelo.cargarSistema()
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }
}

struct PanelEquipoSistema: View {
    let equipo: EquipoSistema

    var body: some View {
        let e = equipo
        Panel(titulo: "Equipo") {
            // Separación fija: con letra grande «SIN DATO» y la carga quedaban pegados.
            HStack(alignment: .top, spacing: 14) {
                Cifra(rotulo: "Temperatura CPU", valor: Formato.numero(e.temperaturaC, "%.1f", "°C"), color: e.temperaturaC == nil ? Tema.tenue : (e.caliente ? Tema.alarma : Tema.fosforo), tamano: 34)
                Cifra(rotulo: "Carga 1 min", valor: Formato.numero(e.carga1, "%.2f"), color: e.carga1 == nil ? Tema.tenue : Tema.fosforo, tamano: 34)
            }
            if let c = e.cargas, c.count == 3 {
                Dato(rotulo: "Carga 1 · 5 · 15 min", valor: String(format: "%.2f · %.2f · %.2f", c[0], c[1], c[2]) + (e.nucleos.map { " (\($0) núcleos)" } ?? ""))
            }
            VStack(alignment: .leading, spacing: 4) {
                Dato(rotulo: "Memoria", valor: memoria, color: e.memoriaFraccion == nil ? Tema.tenue : Tema.fosforo)
                if e.memoriaFraccion != nil { BarraFraccion(fraccion: e.memoriaFraccion, color: (e.memoriaFraccion ?? 0) > 0.9 ? Tema.ambar : Tema.fosforo) }
            }
            VStack(alignment: .leading, spacing: 4) {
                Dato(rotulo: "Disco libre", valor: disco, color: e.discoLibreGb == nil ? Tema.tenue : ((e.discoLibreGb ?? 99) < 2 ? Tema.ambar : Tema.fosforo))
                if e.discoFraccion != nil { BarraFraccion(fraccion: e.discoFraccion, color: (e.discoFraccion ?? 0) > 0.9 ? Tema.ambar : Tema.fosforo) }
            }
            Dato(rotulo: "Ventilador", valor: ventilador, color: e.hayVentilador == true ? Tema.fosforo : Tema.tenue)
            Dato(rotulo: "Encendido", valor: Formato.duracion(e.encendidoS))
            Dato(rotulo: "Consumo (PMIC, sin USB)", valor: Formato.numero(e.consumoW, "%.2f", "W"), color: e.consumoW == nil ? Tema.tenue : Tema.ambar)
            if let mhz = e.cpuMhz { Dato(rotulo: "Reloj de la CPU", valor: String(format: "%.0f MHz", mhz)) }
        }
    }

    private var memoria: String {
        guard let u = equipo.memoriaUsadaMb, let t = equipo.memoriaTotalMb else { return "SIN DATO" }
        return String(format: "%.1f de %.1f GB (%.0f %%)", u / 1024, t / 1024, (u / t) * 100)
    }

    private var disco: String {
        guard let l = equipo.discoLibreGb else { return "SIN DATO" }
        if let t = equipo.discoTotalGb { return String(format: "%.0f de %.0f GB", l, t) }
        return String(format: "%.0f GB", l)
    }

    private var ventilador: String {
        guard equipo.hayVentilador == true else { return "no se puede leer" }
        let rpm = equipo.ventiladorRpm.map { String(format: "%.0f rpm", $0) }
        let pct = equipo.ventiladorPct.map { String(format: "%.0f %%", $0) }
        return [rpm, pct].compactMap { $0 }.joined(separator: " · ")
    }
}

/// Las gráficas de los últimos minutos: temperatura, carga y memoria.
struct PanelHistoria: View {
    let historia: HistoriaSistema

    var body: some View {
        let m = historia.muestras
        Panel(titulo: "Últimos minutos") {
            if m.count < 2 {
                Text("Juntando lecturas (una cada 5 s mientras esta pantalla está abierta)…").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            } else {
                let desde = m.first.map { Formato.duracion(Date().timeIntervalSince($0.cuando)) } ?? "—"
                Text("\(m.count) lecturas · desde hace \(desde)").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                if m.contains(where: { $0.temperaturaC != nil }) {
                    grafica("Temperatura °C", m.compactMap { x in x.temperaturaC.map { (x.cuando, $0) } }, Tema.ambar)
                }
                if m.contains(where: { $0.carga != nil }) {
                    grafica("Carga 1 min", m.compactMap { x in x.carga.map { (x.cuando, $0) } }, Tema.fosforo)
                }
                if m.contains(where: { $0.memoriaPct != nil }) {
                    grafica("Memoria %", m.compactMap { x in x.memoriaPct.map { (x.cuando, $0) } }, Tema.fosforo)
                }
            }
        }
    }

    private func grafica(_ titulo: String, _ puntos: [(Date, Double)], _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(titulo.uppercased()).font(Tema.mono(11, .bold)).foregroundStyle(Tema.tenue)
                Spacer()
                if let u = puntos.last { Text(String(format: "%.1f", u.1)).font(Tema.mono(13, .bold)).foregroundStyle(color) }
            }
            Chart {
                ForEach(Array(puntos.enumerated()), id: \.offset) { _, p in
                    LineMark(x: .value("hora", p.0), y: .value(titulo, p.1)).foregroundStyle(color).interpolationMethod(.monotone)
                    AreaMark(x: .value("hora", p.0), y: .value(titulo, p.1)).foregroundStyle(color.opacity(0.12)).interpolationMethod(.monotone)
                }
            }
            .chartXAxis {
                // 3 marcas en 24 h («17:07»): con «5:07 p.m.» y 4 marcas se enciman en un teléfono chico.
                AxisMarks(values: .automatic(desiredCount: 3)) { _ in
                    AxisGridLine().foregroundStyle(Tema.rejilla)
                    AxisValueLabel(format: .dateTime.hour(.twoDigits(amPM: .omitted)).minute()).font(Tema.mono(9)).foregroundStyle(Tema.tenue)
                }
            }
            .chartYAxis {
                AxisMarks(position: .trailing, values: .automatic(desiredCount: 3)) { _ in
                    AxisGridLine().foregroundStyle(Tema.rejilla)
                    AxisValueLabel().font(Tema.mono(9)).foregroundStyle(Tema.tenue)
                }
            }
            .chartYScale(domain: .automatic(includesZero: false))
            .frame(height: 90)
        }
    }
}

/// El radio y su escala de recuperación (caídas, reinicios USB, turnos suspendidos).
struct PanelRadio: View {
    let escaner: EscanerSistema

    var body: some View {
        let r = escaner.radio
        let color = r?.caido == true ? Tema.alarma : Tema.fosforo
        Panel(titulo: "Radio", color: r?.caido == true ? Tema.alarma : Tema.fosforo) {
            HStack(alignment: .top) {
                Cifra(rotulo: "Receptor", valor: (r?.caido == true ? "CAÍDO" : (r?.aplica == false ? "NO APLICA" : "BIEN")), color: r?.aplica == false ? Tema.tenue : color, tamano: 28)
                Cifra(rotulo: "dogma encendido", valor: Formato.duracion(escaner.dogmaEncendidoS), tamano: 28)
            }
            Dato(rotulo: "Fase", valor: escaner.fase ?? "—", color: (escaner.fase ?? "").hasPrefix("fallo") ? Tema.ambar : Tema.fosforo)
            Dato(rotulo: "Fuente", valor: escaner.fuente ?? "—")
            if let v = escaner.vuelta { Dato(rotulo: "Vuelta", valor: String(v)) }
            if let r, r.aplica {
                if let s = r.sintoma { Dato(rotulo: "Síntoma", valor: s, color: Tema.alarma) }
                if let p = r.peldano { Dato(rotulo: "Peldaño de recuperación", valor: String(p), color: Tema.ambar) }
                Dato(rotulo: "Caídas en la sesión", valor: "\(r.caidasSesion ?? 0) · recuperadas \(r.recuperacionesSesion ?? 0)", color: (r.caidasSesion ?? 0) > 0 ? Tema.ambar : Tema.fosforo)
                if let b = r.caidasEnBase { Dato(rotulo: "Caídas en la base", valor: String(b)) }
                Dato(rotulo: "Reinicios USB (hora)", valor: "\(r.reiniciosUsbHora ?? 0) de \(r.topeReiniciosUsbHora ?? 0)")
                if let d = r.ultimaCaidaDuroS { Dato(rotulo: "La última caída duró", valor: Formato.duracion(d)) }
                if let u = r.usbId { Dato(rotulo: "USB", valor: u + (r.enBus == false ? " (no está en el bus)" : "")) }
                if let t = r.turnosSuspendidos, !t.isEmpty { Dato(rotulo: "Turnos suspendidos", valor: t.joined(separator: ", "), color: Tema.ambar) }
                if let i = r.instruccion { Text(i).font(Tema.mono(13)).foregroundStyle(Tema.ambar) }
            }
            if let n = r?.nota { Text(n).font(Tema.mono(12)).foregroundStyle(Tema.tenue) }
            if let g = escaner.grabaciones {
                Dato(rotulo: "Grabado", valor: String(format: "%d segmentos · %.0f de %.0f MB", g.segmentos ?? 0, (g.bytes ?? 0) / 1e6, g.topeMb ?? 0))
            }
        }
    }
}

struct PanelSondasTurnos: View {
    let escaner: EscanerSistema

    var body: some View {
        Panel(titulo: "Sondas y turnos") {
            let sondas = escaner.sondas ?? []
            if sondas.isEmpty {
                Text("Sondas apagadas (fuente sin radio o --sin-sondas).").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            ForEach(sondas, id: \.self) { s in
                let (estado, color): (String, Color) = s.corriendo == true
                    ? (s.protocolo == "gps" ? "corriendo" : "\(s.emisores ?? 0) emisores (\(s.nuevos ?? 0) nuevos)", Tema.fosforo)
                    : ((s.caidas ?? 0) > 0 ? ("caída (\(s.caidas ?? 0) veces)", Tema.alarma) : ("arrancando", Tema.ambar))
                filaEstado(nombre: (s.nombre ?? "—").uppercased(), detalle: s.titulo, estado: estado, color: color)
            }
            let activos = (escaner.turnos ?? []).filter { $0.activo == true }
            if !activos.isEmpty {
                Text("TURNOS DE DECODIFICADOR").font(Tema.mono(11, .bold)).foregroundStyle(Tema.tenue).padding(.top, 6)
                ForEach(activos, id: \.self) { t in
                    let (estado, color): (String, Color) = {
                        if let p = t.problema { return (p, Tema.alarma) }
                        if let u = t.ultima { return ("\(t.mensajes ?? 0) msj · \(Formato.hace(u)) · \(t.corridas ?? 0) corridas", Tema.fosforo) }
                        return ("sin correr", Tema.tenue)
                    }()
                    filaEstado(nombre: t.nombre ?? "—", detalle: t.titulo, estado: estado, color: color)
                }
            }
        }
    }

    private func filaEstado(nombre: String, detalle: String?, estado: String, color: Color) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "hexagon.fill").font(.system(size: 11)).foregroundStyle(color).padding(.top, 3)
            VStack(alignment: .leading, spacing: 1) {
                Text(nombre).font(Tema.mono(15, .bold)).foregroundStyle(Tema.fosforo)
                if let detalle { Text(detalle).font(Tema.mono(11)).foregroundStyle(Tema.tenue).lineLimit(1) }
                Text(estado).font(Tema.mono(13)).foregroundStyle(color)
            }
        }
    }
}

/// Los últimos avisos del muro, el más nuevo arriba. Alguno puede citar lo captado: es dato.
struct PanelAvisos: View {
    let avisos: [AvisoSistema]

    var body: some View {
        Panel(titulo: "Avisos") {
            if avisos.isEmpty { Text("Sin avisos.").font(Tema.mono(12)).foregroundStyle(Tema.tenue) }
            ForEach(Array(avisos.enumerated()), id: \.offset) { _, a in
                VStack(alignment: .leading, spacing: 1) {
                    Text(Formato.hora(a.ts)).font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                    Text(verbatim: a.texto ?? "").font(Tema.mono(13)).foregroundStyle((a.texto ?? "").hasPrefix("ALERTA") ? Tema.alarma : Tema.fosforo)
                        .textSelection(.enabled)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}
