import DogmaKit
import SwiftUI

/// El sintonizador manual: dial con la frecuencia grande, girar arrastrando o con botones de paso,
/// teclear frecuencia, modo, silenciador, buscar y memorias. Todo va por `POST /api/v1/dial`,
/// `sintonizar`, `fijar` y `memoria`; el audio sigue sonando al cambiar de frecuencia.
struct DialView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var tecleo = ""
    @State private var arrastre: CGFloat = 0
    @State private var pasosPendientes = 0
    @State private var envio: Task<Void, Never>?
    @FocusState private var tecleando: Bool

    /// Cuántos puntos de arrastre son un paso del dial.
    private let puntosPorPaso: CGFloat = 14

    var body: some View {
        let dial = modelo.estado?.sintonizador
        ScrollView {
            VStack(spacing: 12) {
                Panel(titulo: dial == nil ? "Sintonizador cerrado" : "Sintonizador", color: dial == nil ? Tema.tenue : Tema.fosforo) {
                    frecuenciaGrande(dial)
                    if let d = dial {
                        HStack {
                            Dato(rotulo: "Paso", valor: d.pasoKhz.map { String(format: "%g kHz", $0) } ?? "—")
                            Spacer(minLength: 16)
                            Dato(rotulo: "Sil.", valor: d.silenciadorDb.map { $0 == 0 ? "abierto" : String(format: "%.0f dB", $0) } ?? "—")
                        }
                        if modelo.estado?.sintonizando == true {
                            Text("SINTONIZANDO… el receptor llega al terminar lo que está barriendo (hasta 2 min)").font(Tema.mono(12, .bold)).foregroundStyle(Tema.ambar)
                        }
                        if d.buscando == true { Text("BUSCANDO…").font(Tema.mono(13, .bold)).foregroundStyle(Tema.ambar) }
                        if let a = d.aviso, !a.isEmpty { Text(a).font(Tema.mono(12)).foregroundStyle(Tema.ambar) }
                        regla
                        botonesDePaso
                    } else {
                        Text("Ábrelo para mover el dial. El receptor llega al terminar el plan en curso.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                        Button("Abrir sintonizador") { Task { await modelo.ordenar("sintonizar") } }.buttonStyle(BotonMuro(lleno: true))
                    }
                }
                if let r = modelo.estado?.rds { PanelRds(rds: r) }
                teclado
                if let d = dial {
                    modos(d)
                    silenciadorYBusqueda
                }
                memorias(abierto: dial != nil)
                FinDeSeccion()
            }
            .padding(12)
            .disabled(!modelo.hayControl)
            .opacity(modelo.hayControl ? 1 : 0.6)
        }
        .scrollDismissesKeyboard(.interactively)
        .task { await modelo.cargarMemorias() }
    }

    // MARK: - Partes

    private func frecuenciaGrande(_ d: Sintonizador?) -> some View {
        let mhz = d?.mhz ?? modelo.estado?.senalFija?.mhz ?? modelo.estado?.frecuenciaMhz
        let paso = d?.pasoKhz ?? 25
        let vista = (mhz ?? 0) + Double(pasosEnArrastre) * paso / 1000
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(mhz == nil ? "———.————" : Formato.mhz(vista))
                    .font(Tema.mono(54, .heavy))
                    .foregroundStyle(pasosEnArrastre != 0 ? Tema.ambar : Tema.fosforo)
                    .minimumScaleFactor(0.5)
                    .lineLimit(1)
                Text("MHz").font(Tema.mono(16)).foregroundStyle(Tema.tenue)
            }
            HStack {
                Text(d?.modo?.uppercased() ?? "—").font(Tema.mono(13, .bold)).foregroundStyle(Tema.ambar)
                Text(modelo.estado?.senalFija?.nombre ?? "").font(Tema.mono(13)).foregroundStyle(Tema.fosforo)
                Spacer()
                if let db = modelo.estado?.senalFija?.sobrePisoDb { Text(String(format: "%+.1f dB", db)).font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
            }
        }
    }

    private var pasosEnArrastre: Int { Int((arrastre / puntosPorPaso).rounded(.towardZero)) + pasosPendientes }

    /// La regla del dial: se arrastra a los lados para girar. Cada `puntosPorPaso` es un paso.
    private var regla: some View {
        Canvas { ctx, tam in
            let desfase = arrastre.truncatingRemainder(dividingBy: puntosPorPaso * 5)
            var p = Path()
            var x = -puntosPorPaso * 5 + desfase
            var i = 0
            while x < tam.width + puntosPorPaso * 5 {
                let alto: CGFloat = i % 5 == 0 ? tam.height * 0.7 : tam.height * 0.35
                p.move(to: CGPoint(x: x, y: tam.height))
                p.addLine(to: CGPoint(x: x, y: tam.height - alto))
                x += puntosPorPaso
                i += 1
            }
            ctx.stroke(p, with: .color(Tema.fosforo), lineWidth: 1)
            var centro = Path()
            centro.move(to: CGPoint(x: tam.width / 2, y: 0))
            centro.addLine(to: CGPoint(x: tam.width / 2, y: tam.height))
            ctx.stroke(centro, with: .color(Tema.ambar), lineWidth: 2)
        }
        .frame(height: 54)
        .overlay(Rectangle().stroke(Tema.rejilla, lineWidth: 1))
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 2)
                .onChanged { g in arrastre = -g.translation.width }
                .onEnded { _ in
                    let pasos = Int((arrastre / puntosPorPaso).rounded(.towardZero))
                    arrastre = 0
                    mover(pasos)
                }
        )
        .accessibilityLabel("Dial: arrastra a los lados para girar")
        .accessibilityAdjustableAction { dir in mover(dir == .increment ? 1 : -1) }
    }

    private var botonesDePaso: some View {
        HStack(spacing: 6) {
            Button("◀◀") { mover(-10) }.buttonStyle(BotonMuro())
            Button("◀") { mover(-1) }.buttonStyle(BotonMuro())
            Button("Paso −") { dial("paso", "menos") }.buttonStyle(BotonMuro(color: Tema.tenue))
            Button("Paso +") { dial("paso", "mas") }.buttonStyle(BotonMuro(color: Tema.tenue))
            Button("▶") { mover(1) }.buttonStyle(BotonMuro())
            Button("▶▶") { mover(10) }.buttonStyle(BotonMuro())
        }
        .frame(maxWidth: .infinity)
    }

    private var teclado: some View {
        Panel(titulo: "Teclear frecuencia") {
            HStack {
                TextField("96.1", text: $tecleo)
                    .keyboardType(.decimalPad)
                    .focused($tecleando)
                    .font(Tema.mono(22, .bold))
                    .foregroundStyle(Tema.ambar)
                    .padding(8)
                    .overlay(Rectangle().stroke(Tema.fosforo.opacity(0.6), lineWidth: 1))
                Text("MHz").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            }
            HStack {
                Button("Sintonizar") { enviarTecleo("sintonizar") }.buttonStyle(BotonMuro(lleno: true))
                Button("Fijar") { enviarTecleo("fijar") }.buttonStyle(BotonMuro())
            }
            .disabled(mhzTecleado == nil)
        }
    }

    private func modos(_ d: Sintonizador) -> some View {
        Panel(titulo: "Modo") {
            HStack(spacing: 6) {
                ForEach([("auto", "AUTO"), ("am", "AM"), ("nfm", "FM ang."), ("wfm", "FM ancha")], id: \.0) { clave, rotulo in
                    Button(rotulo) { dial("modo", clave) }
                        .buttonStyle(BotonMuro(lleno: (d.modo ?? "").lowercased() == clave || (clave == "nfm" && d.modo == "fm angosta") || (clave == "wfm" && d.modo == "fm ancha")))
                }
            }
        }
    }

    private var silenciadorYBusqueda: some View {
        Panel(titulo: "Silenciador y búsqueda") {
            HStack(spacing: 6) {
                Button("Sil. −") { dial("silenciador", "menos") }.buttonStyle(BotonMuro())
                Button("Sil. +") { dial("silenciador", "mas") }.buttonStyle(BotonMuro())
                Button("Abierto") { dial("silenciador", "abierto") }.buttonStyle(BotonMuro(color: Tema.ambar))
            }
            HStack(spacing: 6) {
                Button("Buscar ▼") { dial("buscar", "abajo") }.buttonStyle(BotonMuro())
                Button("Buscar ▲") { dial("buscar", "arriba") }.buttonStyle(BotonMuro())
            }
        }
    }

    private func memorias(abierto: Bool) -> some View {
        Panel(titulo: "Memorias") {
            if abierto {
                HStack(spacing: 6) {
                    Button("◀ Anterior") { memoria("anterior") }.buttonStyle(BotonMuro())
                    Button("Siguiente ▶") { memoria("siguiente") }.buttonStyle(BotonMuro())
                    Button("Guardar") { memoria("guardar") }.buttonStyle(BotonMuro(color: Tema.ambar))
                }
            }
            if modelo.memorias.isEmpty {
                Text("Sin memorias (o dogma no está corriendo).").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            ForEach(modelo.memorias) { m in
                Button {
                    Task { await modelo.ordenar("sintonizar", ["mhz": .numero(m.mhz)]) }
                } label: {
                    HStack {
                        Text(Formato.mhz(m.mhz)).font(Tema.mono(15, .bold)).foregroundStyle(m.propia == true ? Tema.ambar : Tema.fosforo)
                        Text(m.nombre ?? "").font(Tema.mono(13)).foregroundStyle(Tema.fosforo).lineLimit(1)
                        Spacer()
                        Text(m.modo ?? "").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        Text(m.propia == true ? "PROPIA" : m.plan ?? "").font(Tema.mono(11)).foregroundStyle(m.propia == true ? Tema.ambar : Tema.tenue)
                    }
                    .padding(.vertical, 5)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                Rectangle().fill(Tema.rejilla).frame(height: 1)
            }
        }
    }

    // MARK: - Órdenes

    private var mhzTecleado: Double? {
        guard let v = Double(tecleo.replacingOccurrences(of: ",", with: ".")), v > 0, v < 6000 else { return nil }
        return v
    }

    private func enviarTecleo(_ ruta: String) {
        guard let mhz = mhzTecleado else { return }
        tecleando = false
        Task {
            if await modelo.ordenar(ruta, ["mhz": .numero(mhz)]) != nil { tecleo = "" }
        }
    }

    /// Junta los pasos que se piden seguidos y los manda en una sola orden (`dial mover N`).
    private func mover(_ pasos: Int) {
        guard pasos != 0 else { return }
        pasosPendientes += pasos
        envio?.cancel()
        envio = Task {
            try? await Task.sleep(nanoseconds: 180_000_000)
            guard !Task.isCancelled else { return }
            let n = max(-1000, min(1000, pasosPendientes))
            pasosPendientes = 0
            if n != 0 { await modelo.ordenar("dial", ["accion": "mover", "valor": .numero(Double(n))]) }
        }
    }

    private func dial(_ accion: String, _ valor: String) {
        Task { await modelo.ordenar("dial", ["accion": .texto(accion), "valor": .texto(valor)]) }
    }

    private func memoria(_ accion: String) {
        Task {
            await modelo.ordenar("memoria", ["accion": .texto(accion)])
            if accion == "guardar" { await modelo.cargarMemorias() }
        }
    }
}
