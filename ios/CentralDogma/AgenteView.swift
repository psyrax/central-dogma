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

    struct InformeAbierto: Identifiable { let id: String; let texto: String }

    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                if enCurso?.enCurso == true { panelEnCurso } else { panelLanzar }
                if let error { Text(error).font(Tema.mono(13)).foregroundStyle(Tema.ambar) }
                panelBitacora
                panelInformes
                FinDeSeccion()
            }
            .padding(12)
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
        .sheet(item: $informe) { i in InformeView(id: i.id, texto: i.texto) }
        #if DEBUG
        .task {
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
                Text(verbatim: texto).font(.system(size: 17)).foregroundStyle(Tema.claro).lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true)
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
            }
        case .respuesta(_, let texto, let error):
            marco(color: error ? Tema.alarma : Tema.tenue) { bloqueRespuesta(texto, error: error) }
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
        if abierta {
            if let json = Bitacora.jsonLegible(texto) {
                // JSON con sangría: a lo ancho se desplaza en vez de partirse.
                ScrollView(.horizontal, showsIndicators: true) {
                    Text(verbatim: json).font(Tema.mono(13)).foregroundStyle(color).fixedSize()
                }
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
