import AVFoundation
import DogmaKit
import SwiftUI

/// Exploraciones del agente: lanzar (con confirmación: gasta la cuenta de Claude), ver la
/// bitácora en vivo, parar y leer el informe.
struct AgenteView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var minutos = 20.0
    @State private var tema = ""
    @State private var confirmar = false
    @State private var enCurso: EstadoExploracion?
    @State private var pasos: [PasoExploracion] = []
    @State private var lista: [ResumenExploracion] = []
    @State private var informe: InformeAbierto?
    @State private var error: String?
    @State private var masNuevaArriba = true
    @State private var cuantas = 40
    /// Las escuchas citadas que se oyen (una a la vez).
    @State private var oido = ReproductorEscuchas()

    struct InformeAbierto: Identifiable { let id: String; let texto: String }
    struct PaginaAbierta: Identifiable { let id: String }
    @State private var paginaAbierta: PaginaAbierta?

    var body: some View {
        ScrollViewReader { desplazar in
            ScrollView {
                VStack(spacing: 14) {
                    if enCurso?.enCurso == true { panelEnCurso } else { panelLanzar }
                    if let error { Text(error).font(Tema.mono(13)).foregroundStyle(Tema.ambar) }
                    panelBitacora.id("bitacora")
                    panelInformes
                    FinDeSeccion()
                }
                .padding(12)
            }
            #if DEBUG
            .task {
                // Para capturar pantallas: la bitácora de la más vieja a la más nueva, a la vista.
                let a = ProcessInfo.processInfo.environment["DOGMA_DESPLAZAR"]
                if a == "bitacora" || a == "fin-bitacora" {
                    masNuevaArriba = false
                    try? await Task.sleep(nanoseconds: 2_500_000_000)
                    desplazar.scrollTo("bitacora", anchor: a == "bitacora" ? .top : .bottom)
                }
            }
            #endif
        }
        .task {
            // Mientras la pestaña está a la vista: cómo va, cada 3 s.
            while !Task.isCancelled {
                await refrescar()
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
        .confirmationDialog("¿Lanzar una exploración?", isPresented: $confirmar, titleVisibility: .visible) {
            Button("Sí, lanzar \(Int(minutos)) min (gasta tu cuenta de Claude)") { Task { await lanzar() } }
            Button("Cancelar", role: .cancel) {}
        } message: {
            Text("El agente maneja el receptor (solo recepción) durante \(Int(minutos)) minutos y gasta tu cuenta de Claude. Se puede parar cuando quieras.")
        }
        .environment(oido)
        .sheet(item: $informe) { i in InformeView(id: i.id, texto: i.texto).environment(modelo).environment(oido) }
        .sheet(item: $paginaAbierta) { p in ExploracionPaginaView(id: p.id).environment(modelo) }
        .onDisappear { oido.parar(modelo) }
        #if DEBUG
        .task {
            // Para capturar pantallas: abrir la página de una exploración (DOGMA_PAGINA=<id>).
            if let id = ProcessInfo.processInfo.environment["DOGMA_PAGINA"], IdExploracion.valido(id) {
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                paginaAbierta = PaginaAbierta(id: id)
            }
            // Para capturar pantallas: abrir el informe más reciente.
            if ProcessInfo.processInfo.environment["DOGMA_INFORME"] == "1" {
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                if let id = lista.first(where: { $0.informe == true })?.id { await abrirInforme(id) }
            }
        }
        #endif
    }

    private var panelLanzar: some View {
        Panel(titulo: "Lanzar exploración", color: Tema.ambar) {
            HStack {
                Text("MINUTOS").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
                Spacer()
                Button("−") { minutos = max(1, minutos - 5) }.buttonStyle(BotonMuro())
                Text("\(Int(minutos))").font(Tema.mono(24, .bold)).foregroundStyle(Tema.ambar).frame(minWidth: 48)
                Button("+") { minutos = min(enCurso?.topeMinutos ?? 120, minutos + 5) }.buttonStyle(BotonMuro())
            }
            TextField("tema (opcional): aviación, marino…", text: $tema)
                .font(Tema.mono(15))
                .foregroundStyle(Tema.fosforo)
                .padding(10)
                .overlay(Rectangle().stroke(Tema.fosforo.opacity(0.6), lineWidth: 1))
            Text("Gasta tu cuenta de Claude.").font(Tema.mono(12)).foregroundStyle(Tema.ambar)
            Button("Lanzar…") { confirmar = true }
                .buttonStyle(BotonMuro(color: Tema.ambar, lleno: true))
                .disabled(!modelo.hayControl || enCurso?.porApi == false)
            if enCurso?.porApi == false {
                Text("Este dogma-web no lanza exploraciones (le falta --deck-bin).").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
        }
    }

    private var panelEnCurso: some View {
        Panel(titulo: "Exploración en curso", color: Tema.ambar) {
            Text(enCurso?.id ?? "—").font(Tema.mono(18, .bold)).foregroundStyle(Tema.ambar)
            if let s = modelo.estado?.mascota?.exploracionRestanS {
                Dato(rotulo: "Le quedan", valor: String(format: "%.0f min %02.0f s", (s / 60).rounded(.down), s.truncatingRemainder(dividingBy: 60)), color: Tema.ambar)
            }
            if let h = modelo.estado?.mascota?.hallazgos { Dato(rotulo: "Hallazgos", valor: String(h)) }
            Button("Parar (deja informe parcial)") { Task { await parar() } }
                .buttonStyle(BotonMuro(color: Tema.alarma))
                .disabled(!modelo.hayControl)
        }
    }

    /// La bitácora en vivo: los pasos de la exploración (o, si no hay, la corta del estado),
    /// cada orden con su respuesta, la más nueva arriba.
    private var panelBitacora: some View {
        let enVivo = modelo.estado?.bitacora ?? []
        let crudos: [(tipo: String?, texto: String?, error: Bool)] = pasos.isEmpty
            ? enVivo.map { ($0.tipo, $0.texto, false) }
            : pasos.map { ($0.tipo, $0.texto, $0.error == true) }
        let entradas = Bitacora.agrupar(crudos)
        let ordenadas = masNuevaArriba ? Array(entradas.reversed()) : entradas
        let visibles = Array(ordenadas.prefix(cuantas))
        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center) {
                Text("BITÁCORA").font(Tema.mono(13, .bold)).tracking(2).foregroundStyle(Tema.fondo)
                    .padding(.horizontal, 6).padding(.vertical, 2).background(Tema.fosforo)
                Text("\(entradas.count) entradas").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                Spacer()
                Button {
                    masNuevaArriba.toggle()
                } label: {
                    Label(masNuevaArriba ? "Nueva arriba" : "Vieja arriba", systemImage: "arrow.up.arrow.down").font(Tema.mono(12, .bold))
                }
                .buttonStyle(BotonMuro(color: Tema.tenue))
            }
            if entradas.isEmpty {
                Text("Sin actividad del agente.").font(.system(size: 16)).foregroundStyle(Tema.tenue)
            }
            ForEach(visibles) { e in TarjetaAgente(entrada: e) }
            if ordenadas.count > visibles.count {
                Button("Ver \(min(40, ordenadas.count - visibles.count)) más (quedan \(ordenadas.count - visibles.count))") { cuantas += 40 }
                    .buttonStyle(BotonMuro())
            }
        }
    }

    private var panelInformes: some View {
        Panel(titulo: "Informes") {
            if lista.isEmpty { Text("Todavía no hay exploraciones.").font(.system(size: 16)).foregroundStyle(Tema.tenue) }
            ForEach(lista) { e in
                HStack(alignment: .center, spacing: 8) {
                    Button {
                        Task { await abrirInforme(e.id) }
                    } label: {
                        HStack(alignment: .center) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(e.id).font(Tema.mono(16, .bold)).foregroundStyle(Tema.fosforo)
                                Text(verbatim: "\(e.tema ?? "sin tema") · \(e.minutos.map { "\(Int($0)) min" } ?? "—") · \(Formato.hora(e.inicio))")
                                    .font(.system(size: 14)).foregroundStyle(Tema.claro.opacity(0.8))
                            }
                            Spacer()
                            Text(e.enCurso == true ? "EN CURSO" : (e.informe == true ? "LEER ▶" : "SIN INFORME"))
                                .font(Tema.mono(13, .bold))
                                .foregroundStyle(e.enCurso == true ? Tema.ambar : (e.informe == true ? Tema.fosforo : Tema.tenue))
                        }
                        .frame(minHeight: 48)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(e.informe != true)
                    // La página visual: la arma el deck con lo que guardó, también sin informe.
                    Button {
                        paginaAbierta = PaginaAbierta(id: e.id)
                    } label: {
                        Image(systemName: "chart.dots.scatter").font(.system(size: 17, weight: .bold)).frame(width: 44, height: 44)
                    }
                    .buttonStyle(BotonMuro(color: Tema.ambar))
                    .accessibilityLabel("Página de la exploración \(e.id)")
                    .accessibilityIdentifier("pagina-\(e.id)")
                }
                Rectangle().fill(Tema.rejilla).frame(height: 1)
            }
        }
    }

    // MARK: -

    private func refrescar() async {
        do {
            let e: EstadoExploracion = try await modelo.cliente.obtener("exploracion")
            enCurso = e
            let l: ListaExploraciones = try await modelo.cliente.obtener("exploraciones")
            lista = l.filas
            if let id = e.id ?? (e.enCurso == true ? nil : lista.first?.id) {
                let d: DetalleExploracion = try await modelo.cliente.obtener("exploracion/\(id)")
                pasos = d.pasos
            }
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }

    private func lanzar() async {
        var cuerpo: [String: JSONValor] = ["minutos": .numero(minutos)]
        let t = tema.trimmingCharacters(in: .whitespacesAndNewlines)
        if !t.isEmpty { cuerpo["tema"] = .texto(String(t.prefix(120))) }
        if await modelo.ordenar("exploracion", .objeto(cuerpo), exito: "exploración lanzada") != nil {
            tema = ""
        }
        await refrescar()
    }

    private func parar() async {
        do {
            _ = try await modelo.cliente.pedir("DELETE", "exploracion")
            modelo.aviso = .init(texto: "exploración cortada: el informe parcial queda en Informes", malo: false)
        } catch {
            modelo.aviso = .init(texto: (error as? ErrorAPI)?.mensaje ?? "\(error)", malo: true)
        }
        await refrescar()
    }

    private func abrirInforme(_ id: String) async {
        do {
            let datos = try await modelo.cliente.pedir("GET", "exploracion/\(id)/informe")
            informe = InformeAbierto(id: id, texto: String(decoding: datos, as: UTF8.self))
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }
}

/// Una entrada de la bitácora, para leerse: ícono y rótulo por tipo, letra grande y la respuesta
/// plegable (cerrada muestra sus primeras líneas). El texto se puede seleccionar. Todo puede citar
/// lo captado del aire: se pinta tal cual (`verbatim`).
struct TarjetaAgente: View {
    let entrada: EntradaAgente
    @State private var abierta = false

    var body: some View {
        switch entrada {
        case .narracion(_, let texto):
            marco(color: Tema.fosforo) {
                rotulo("AGENTE", "text.bubble.fill", Tema.fosforo)
                // Lo que narra el agente es Markdown: negritas, listas, código; enlaces apagados.
                TextoMarkdown(texto: texto)
                EscuchasCitadas(texto: texto)
            }
        case .orden(_, let orden, let respuesta, let error):
            marco(color: Tema.ambar) {
                rotulo("ORDEN", "terminal.fill", Tema.ambar)
                Text(verbatim: "$ " + orden).font(Tema.mono(15, .semibold)).foregroundStyle(Tema.ambar)
                    .fixedSize(horizontal: false, vertical: true)
                if let respuesta {
                    Rectangle().fill(Tema.rejilla).frame(height: 1).padding(.vertical, 2)
                    bloqueRespuesta(respuesta, error: error)
                } else {
                    Text("esperando respuesta…").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
                }
                EscuchasCitadas(texto: orden + "\n" + (respuesta ?? ""))
            }
        case .respuesta(_, let texto, let error):
            marco(color: error ? Tema.alarma : Tema.tenue) {
                bloqueRespuesta(texto, error: error)
                EscuchasCitadas(texto: texto)
            }
        case .cierre(_, let texto, let error):
            marco(color: error ? Tema.alarma : Tema.fosforo) {
                rotulo("CIERRE", "flag.checkered", error ? Tema.alarma : Tema.fosforo)
                Text(verbatim: texto).font(.system(size: 16, weight: .semibold)).foregroundStyle(Tema.claro)
            }
        }
    }

    @ViewBuilder
    private func bloqueRespuesta(_ texto: String, error: Bool) -> some View {
        let lineas = texto.split(separator: "\n", omittingEmptySubsequences: false).count
        let larga = lineas > 3 || texto.count > 180
        let color = error ? Tema.alarma : Tema.claro
        Button {
            if larga { withAnimation(.easeOut(duration: 0.15)) { abierta.toggle() } }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: error ? "xmark.octagon.fill" : "arrow.turn.down.right").font(.system(size: 12, weight: .bold))
                Text(error ? "RESPUESTA · ERROR" : "RESPUESTA").font(Tema.mono(12, .bold)).tracking(1)
                Spacer()
                if larga {
                    Text(abierta ? "plegar" : "ver todo · \(texto.count) car.").font(Tema.mono(12))
                    Image(systemName: abierta ? "chevron.up" : "chevron.down").font(.system(size: 12, weight: .bold))
                }
            }
            .foregroundStyle(error ? Tema.alarma : Tema.tenue)
            .frame(minHeight: 30)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint(larga ? (abierta ? "Plegar la respuesta" : "Ver la respuesta completa") : "")
        if abierta || (!larga && !error && Markdown.pareceMarkdown(texto)) {
            if let json = Bitacora.jsonLegible(texto) {
                // JSON con sangría: a lo ancho se desplaza en vez de partirse.
                ScrollView(.horizontal, showsIndicators: true) {
                    Text(verbatim: json).font(Tema.mono(13)).foregroundStyle(color).fixedSize()
                }
            } else if !error, Markdown.pareceMarkdown(texto) {
                // Una respuesta en Markdown (p. ej. `deck informe`) se lee renderizada.
                TextoMarkdown(texto: texto, tamano: 15)
            } else {
                Text(verbatim: texto).font(Tema.mono(14)).foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
            }
        } else {
            Text(verbatim: texto).font(Tema.mono(14)).foregroundStyle(color).lineLimit(3)
        }
    }

    private func rotulo(_ t: String, _ icono: String, _ color: Color) -> some View {
        Label(t, systemImage: icono).font(Tema.mono(12, .bold)).tracking(1.5).foregroundStyle(color)
    }

    private func marco<C: View>(color: Color, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 6) { c() }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(color.opacity(0.07))
            .overlay(alignment: .leading) { Rectangle().fill(color).frame(width: 3) }
            .textSelection(.enabled)
    }
}

/// El informe en Markdown renderizado: títulos, párrafos, listas, tablas, código y citas. Sin
/// enlaces activos: puede citar lo captado del aire.
struct InformeView: View {
    @Environment(\.dismiss) private var cerrar
    let id: String
    let texto: String

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ForEach(Array(Markdown.bloques(texto).enumerated()), id: \.offset) { _, b in BloqueVista(bloque: b) }
                // Las escuchas que cita el informe (su lista «Escuchas grabadas» y los archivos de
                // los hallazgos), cada una con su botón; las privadas, con candado.
                let escuchas = Escuchas.citadas(texto)
                if !escuchas.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: "OÍR LAS ESCUCHAS").font(Tema.mono(19, .bold)).foregroundStyle(Tema.ambar)
                        Rectangle().fill(Tema.ambar.opacity(0.5)).frame(height: 1)
                    }
                    .padding(.top, 6)
                    ForEach(escuchas, id: \.self) { FilaEscucha(nombre: $0) }
                }
            }
            .padding(14)
            .textSelection(.enabled)
        }
        .hoja("Informe", subtitulo: id, color: Tema.ambar) { cerrar() }
    }
}

struct BloqueVista: View {
    let bloque: BloqueMarkdown

    var body: some View {
        switch bloque {
        case .titulo(let nivel, let t):
            VStack(alignment: .leading, spacing: 4) {
                Text(MarkdownEnLinea.atribuido(t))
                    .font(nivel == 1 ? Tema.mono(24, .heavy) : (nivel == 2 ? Tema.mono(19, .bold) : Tema.mono(16, .bold)))
                    .foregroundStyle(nivel <= 2 ? Tema.ambar : Tema.fosforo)
                if nivel <= 2 { Rectangle().fill(Tema.ambar.opacity(0.5)).frame(height: 1) }
            }
            .padding(.top, nivel <= 2 ? 6 : 2)
        case .parrafo(let t):
            Text(MarkdownEnLinea.atribuido(t)).font(.system(size: 17)).foregroundStyle(Tema.claro).lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
        case .lista(let ordenada, let elementos):
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(elementos.enumerated()), id: \.offset) { i, e in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(ordenada ? "\(i + 1)." : "•").font(Tema.mono(16, .bold)).foregroundStyle(Tema.fosforo)
                        Text(MarkdownEnLinea.atribuido(e)).font(.system(size: 17)).foregroundStyle(Tema.claro)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        case .tabla(let cabecera, let filas):
            TablaMarkdown(cabecera: cabecera, filas: filas)
        case .codigo(let t):
            ScrollView(.horizontal, showsIndicators: false) {
                Text(verbatim: t).font(Tema.mono(13)).foregroundStyle(Tema.fosforo).padding(10)
            }
            .background(Tema.rejilla.opacity(0.4))
        case .cita(let t):
            Text(MarkdownEnLinea.atribuido(t)).font(.system(size: 16).italic()).foregroundStyle(Tema.claro.opacity(0.85))
                .padding(.leading, 10)
                .overlay(alignment: .leading) { Rectangle().fill(Tema.tenue).frame(width: 3) }
        case .separador:
            Rectangle().fill(Tema.rejilla).frame(height: 1)
        }
    }
}

/// Una tabla del informe. Con pocas columnas, cada fila es una tarjeta (rótulo: valor), que en el
/// teléfono se lee mejor que una tabla apretada; con muchas, la tabla se desplaza a lo ancho.
struct TablaMarkdown: View {
    let cabecera: [String]
    let filas: [[String]]

    var body: some View {
        if filas.isEmpty {
            EmptyView()
        } else if cabecera.count <= 6 {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(filas.enumerated()), id: \.offset) { _, f in
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(cabecera.enumerated()), id: \.offset) { i, c in
                            let v = i < f.count ? f[i] : ""
                            if i == 0 {
                                Text(MarkdownEnLinea.atribuido(v.isEmpty ? "—" : v)).font(Tema.mono(17, .bold)).foregroundStyle(Tema.ambar)
                            } else if !v.isEmpty {
                                HStack(alignment: .firstTextBaseline, spacing: 8) {
                                    Text(c.uppercased()).font(Tema.mono(11, .bold)).foregroundStyle(Tema.tenue).frame(width: 92, alignment: .leading)
                                    Text(MarkdownEnLinea.atribuido(v)).font(.system(size: 16)).foregroundStyle(Tema.claro)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(Rectangle().stroke(Tema.rejilla, lineWidth: 1))
                }
            }
        } else {
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 6) {
                    GridRow { ForEach(Array(cabecera.enumerated()), id: \.offset) { _, c in Text(c.uppercased()).font(Tema.mono(12, .bold)).foregroundStyle(Tema.ambar) } }
                    ForEach(Array(filas.enumerated()), id: \.offset) { _, f in
                        GridRow { ForEach(Array(f.enumerated()), id: \.offset) { _, v in Text(MarkdownEnLinea.atribuido(v)).font(.system(size: 15)).foregroundStyle(Tema.claro) } }
                    }
                }
                .padding(8)
            }
            .overlay(Rectangle().stroke(Tema.rejilla, lineWidth: 1))
        }
    }
}

// MARK: - Markdown de la bitácora y escuchas que se oyen

/// Texto del agente en Markdown, con los mismos bloques que el informe. Un párrafo solo se pinta
/// como texto corrido (negritas, cursivas y código en línea; enlaces apagados).
struct TextoMarkdown: View {
    let texto: String
    var tamano: CGFloat = 17

    var body: some View {
        let bloques = Markdown.bloques(texto)
        if bloques.count == 1, case .parrafo(let t) = bloques[0] {
            Text(MarkdownEnLinea.atribuido(t)).font(.system(size: tamano)).foregroundStyle(Tema.claro).lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(bloques.enumerated()), id: \.offset) { _, b in BloqueVista(bloque: b) }
            }
        }
    }
}

/// Un reproductor por cada escucha que cite el texto (o nada).
struct EscuchasCitadas: View {
    let texto: String

    var body: some View {
        let nombres = Escuchas.citadas(texto)
        if !nombres.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(nombres, id: \.self) { FilaEscucha(nombre: $0) }
            }
            .padding(.top, 2)
        }
    }
}

/// Una escucha grabada: ▶ para oírla (el deck la demodula), barra de avance que se puede
/// arrastrar, y si el deck dice que es privada, el candado con el porqué en vez del botón.
struct FilaEscucha: View {
    @Environment(ModeloApp.self) private var modelo
    @Environment(ReproductorEscuchas.self) private var oido
    let nombre: String

    var body: some View {
        let estado = oido.estado(nombre)
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                switch estado {
                case .negado:
                    Image(systemName: "lock.fill").font(.system(size: 18, weight: .bold)).foregroundStyle(Tema.alarma)
                        .frame(width: 44, height: 44)
                        .accessibilityLabel("Candado: comunicación privada")
                default:
                    Button {
                        Task { await oido.alternar(nombre, cliente: modelo.cliente, modelo: modelo) }
                    } label: {
                        Group {
                            if estado == .bajando { ProgressView().tint(Tema.ambar) } else {
                                Image(systemName: oido.sonando(nombre) ? "pause.fill" : "play.fill").font(.system(size: 18, weight: .bold))
                            }
                        }
                        .frame(width: 44, height: 44)
                        .foregroundStyle(Tema.fondo)
                        .background(Tema.ambar)
                    }
                    .buttonStyle(.plain)
                    .disabled(estado == .bajando || !modelo.hayControl)
                    .accessibilityLabel(oido.sonando(nombre) ? "Pausar la escucha" : "Oír la escucha")
                    .accessibilityIdentifier("oir-\(nombre)")
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: "ESCUCHA").font(Tema.mono(11, .bold)).tracking(1).foregroundStyle(estado.esNegado ? Tema.alarma : Tema.ambar)
                    Text(verbatim: nombre).font(Tema.mono(13)).foregroundStyle(Tema.claro).lineLimit(1).truncationMode(.middle)
                }
            }
            switch estado {
            case .negado(let motivo):
                VStack(alignment: .leading, spacing: 3) {
                    Text("SIN AUDIO").font(Tema.mono(12, .bold)).foregroundStyle(Tema.alarma)
                    Text(verbatim: motivo).font(.system(size: 14)).foregroundStyle(Tema.claro.opacity(0.85)).fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityIdentifier("candado-\(nombre)")
            case .error(let m):
                Text(verbatim: m).font(Tema.mono(12)).foregroundStyle(Tema.ambar).fixedSize(horizontal: false, vertical: true)
            case .bajando:
                Text("el deck la está demodulando…").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            case .listo(let duracion):
                if oido.actual == nombre {
                    let avance = oido.avance
                    HStack(spacing: 8) {
                        Text(Self.tiempo(avance)).font(Tema.mono(12)).foregroundStyle(Tema.claro)
                        Slider(value: Binding(get: { min(avance, duracion) }, set: { oido.ir(a: $0) }), in: 0...max(duracion, 0.1))
                            .tint(Tema.ambar)
                            .accessibilityIdentifier("avance-\(nombre)")
                        Text(Self.tiempo(duracion)).font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                    }
                }
            case .nada:
                if !modelo.hayControl {
                    Text("Para oírla falta la ficha de control (Conexión).").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                }
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(Rectangle().stroke(estado.esNegado ? Tema.alarma.opacity(0.8) : Tema.rejilla, lineWidth: 1))
        #if DEBUG
        .task {
            // Para capturar pantallas: pedir cada escucha citada al abrir.
            if ProcessInfo.processInfo.environment["DOGMA_OIR"] == "1", oido.estado(nombre) == .nada {
                await oido.alternar(nombre, cliente: modelo.cliente, modelo: modelo)
            }
        }
        #endif
    }

    static func tiempo(_ s: Double) -> String {
        let t = Int(s.rounded(.down))
        return String(format: "%d:%02d", t / 60, t % 60)
    }
}

/// Las escuchas de la exploración que se oyen: baja el WAV del deck (`GET /api/v1/escucha/<archivo>/audio`),
/// lo toca con `AVAudioPlayer` y lleva el avance. Una a la vez. Mientras suena, el audio en vivo
/// (la barra de abajo) se baja a cero y vuelve a su volumen al pausar o terminar: no se corta.
@MainActor
@Observable
final class ReproductorEscuchas {
    enum Estado: Equatable {
        case nada
        case bajando
        case listo(duracion: Double)
        /// El deck dijo 403: comunicación privada, solo metadatos (con su porqué).
        case negado(String)
        case error(String)

        var esNegado: Bool { if case .negado = self { return true } else { return false } }
    }

    private(set) var estados: [String: Estado] = [:]
    private(set) var actual: String?
    private(set) var avance: Double = 0
    private var reproductor: AVAudioPlayer?
    private var reloj: Task<Void, Never>?
    private var volumenEnVivo: Float?
    /// Los últimos WAV bajados (pesan: 48 kHz × 2 B × segundos).
    private var bajados: [(String, Data)] = []

    func estado(_ n: String) -> Estado { estados[n] ?? .nada }
    func sonando(_ n: String) -> Bool { actual == n && reproductor?.isPlaying == true }

    func alternar(_ nombre: String, cliente: ClienteAPI, modelo: ModeloApp) async {
        if actual == nombre, let r = reproductor {
            if r.isPlaying { r.pause(); devolverVolumen(modelo) } else { bajarVolumen(modelo); r.play() }
            avance = r.currentTime
            return
        }
        let datos: Data
        if let d = bajados.first(where: { $0.0 == nombre })?.1 {
            datos = d
        } else {
            estados[nombre] = .bajando
            do {
                datos = try await cliente.audioEscucha(nombre)
            } catch let e as ErrorAPI {
                if case .prohibido(let m) = e { estados[nombre] = .negado(m) } else { estados[nombre] = .error(e.mensaje) }
                return
            } catch {
                estados[nombre] = .error("\(error.localizedDescription)")
                return
            }
            bajados.append((nombre, datos))
            if bajados.count > 3 { bajados.removeFirst() }
        }
        do {
            parar(modelo)
            try AVAudioSession.sharedInstance().setCategory(.playback)
            try AVAudioSession.sharedInstance().setActive(true)
            let r = try AVAudioPlayer(data: datos)
            r.prepareToPlay()
            reproductor = r
            actual = nombre
            avance = 0
            estados[nombre] = .listo(duracion: r.duration)
            bajarVolumen(modelo)
            guard r.play() else {
                devolverVolumen(modelo)
                estados[nombre] = .error("el teléfono no pudo empezar a tocarla (¿otra app tiene el audio?)")
                return
            }
            seguir(modelo)
        } catch {
            estados[nombre] = .error("no se pudo tocar el WAV: \(error.localizedDescription)")
        }
    }

    func ir(a segundos: Double) {
        guard let r = reproductor else { return }
        r.currentTime = max(0, min(segundos, r.duration))
        avance = r.currentTime
    }

    func parar(_ modelo: ModeloApp) {
        reloj?.cancel()
        reloj = nil
        reproductor?.stop()
        reproductor = nil
        actual = nil
        avance = 0
        devolverVolumen(modelo)
    }

    /// Lleva el avance cada 0.2 s; al terminar, vuelve el volumen del audio en vivo.
    private func seguir(_ modelo: ModeloApp) {
        reloj?.cancel()
        reloj = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 200_000_000)
                guard let self, let r = self.reproductor else { return }
                self.avance = r.currentTime
                if !r.isPlaying, r.currentTime == 0 || r.currentTime >= r.duration - 0.05 {
                    // Terminó: se queda al final con su barra, y el en vivo vuelve.
                    if self.volumenEnVivo != nil { self.avance = r.duration }
                    self.devolverVolumen(modelo)
                }
            }
        }
    }

    private func bajarVolumen(_ modelo: ModeloApp) {
        guard volumenEnVivo == nil else { return }
        volumenEnVivo = modelo.volumenLocal
        modelo.volumenLocal = 0
    }

    private func devolverVolumen(_ modelo: ModeloApp) {
        guard let v = volumenEnVivo else { return }
        modelo.volumenLocal = v
        volumenEnVivo = nil
    }
}
