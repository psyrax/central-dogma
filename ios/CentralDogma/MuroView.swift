import DogmaKit
import SwiftUI

/// El estado en vivo del deck y qué bandas se barren.
struct MuroView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var ruta: [DestinoMuro] = []

    var body: some View {
        NavigationStack(path: $ruta) {
            contenido
                .toolbar(.hidden, for: .navigationBar)
                .navigationDestination(for: DestinoMuro.self) { d in
                    switch d {
                    case .sistema: SistemaView()
                    case .gps: GpsView()
                    }
                }
        }
        .onAppear {
            #if DEBUG
            // Para capturar pantallas: abrir SISTEMA o GPS directo.
            switch ProcessInfo.processInfo.environment["DOGMA_PANTALLA"] {
            case "sistema": if ruta.isEmpty { ruta = [.sistema] }
            case "gps": if ruta.isEmpty { ruta = [.gps] }
            default: break
            }
            #endif
        }
    }

    private var contenido: some View {
        ScrollView {
            VStack(spacing: 12) {
                if case .parado(let e) = modelo.enlace {
                    FueraDeRed(error: e)
                }
                if let e = modelo.estado {
                    if e.hayAlarma { PanelAlarma(estado: e) }
                    PanelEscaner(estado: e)
                    if let r = e.rds { PanelRds(rds: r) }
                    if let aviso = e.avisoAgente, !aviso.isEmpty {
                        Panel(titulo: "Aviso del agente", color: Tema.ambar) {
                            Text(aviso).font(Tema.mono(13)).foregroundStyle(Tema.ambar)
                        }
                    }
                    PanelEquipo(estado: e)
                    BandasView(estado: e)
                    PanelContactos(contactos: e.ultimosContactos ?? [])
                } else if modelo.enlace != .enVivo {
                    Panel(titulo: "Esperando al deck") {
                        Text("Buscando \(modelo.conexion.texto)…").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
                    }
                }
            }
            .padding(12)
        }
        .refreshable { modelo.revivir() }
        .fondoMuro()
    }
}

/// El RDS de la estación de FM sintonizada: nombre, tipo, texto, PI, calidad. El nombre y el
/// texto los escribió la estación: van como texto, rotulados como dato del aire.
struct PanelRds: View {
    let rds: Rds

    var body: some View {
        Panel(titulo: "RDS · dato del aire", color: Tema.ambar) {
            HStack(alignment: .firstTextBaseline) {
                Text(rds.psDelAire.map { "«\($0)»" } ?? "SIN NOMBRE")
                    .font(Tema.mono(26, .heavy))
                    .foregroundStyle(Tema.ambar)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                Spacer()
                if let pi = rds.pi { Text("PI \(pi)").font(Tema.mono(13)).foregroundStyle(Tema.tenue) }
            }
            if let n = rds.ptyNombre { Dato(rotulo: "Tipo", valor: "\(n) (PTY \(rds.pty ?? 0))") }
            if let t = rds.rtDelAire, !t.isEmpty {
                Text(t + (rds.rtCompleto == false ? " …" : ""))
                    .font(Tema.mono(14))
                    .foregroundStyle(Tema.fosforo)
                    .textSelection(.enabled)
            }
            if let ct = rds.ct { Dato(rotulo: "Hora", valor: ct) }
            if let af = rds.afMhz, !af.isEmpty { Dato(rotulo: "AF", valor: af.map { String(format: "%.1f", $0) }.joined(separator: " ")) }
            if let c = rds.calidad { Dato(rotulo: "Calidad", valor: String(format: "%.0f %% de bloques", c), color: c < 80 ? Tema.ambar : Tema.fosforo) }
        }
    }
}

/// Las pantallas que se abren desde el MURO.
enum DestinoMuro: Hashable { case sistema, gps }

/// «El deck no está en esta red», en vez de reintentar sin fin.
struct FueraDeRed: View {
    @Environment(ModeloApp.self) private var modelo
    let error: ErrorAPI

    var body: some View {
        Panel(titulo: error.esFueraDeRed ? "El deck no está en esta red" : "Sin conexión", color: Tema.ambar) {
            Text(error.mensaje).font(Tema.mono(13)).foregroundStyle(Tema.ambar)
            Button("Reintentar") { modelo.abrirFlujo() }.buttonStyle(BotonMuro(color: Tema.ambar))
        }
    }
}

struct PanelAlarma: View {
    let estado: EstadoEscaner

    var body: some View {
        Panel(titulo: "Alerta", color: Tema.alarma) {
            if let mhz = estado.alerta?.canalAbiertoMhz {
                Text("CANAL ABIERTO \(Formato.mhz(mhz)) MHz").font(Tema.mono(18, .heavy)).foregroundStyle(Tema.alarma)
            }
            if let s = estado.alerta?.ultimoSame {
                Text("\(s.eventoNombre ?? "SAME")\(s.esPrueba == true ? " (prueba)" : "")").font(Tema.mono(14)).foregroundStyle(Tema.alarma)
            }
        }
    }
}

struct PanelEscaner: View {
    @Environment(ModeloApp.self) private var modelo
    let estado: EstadoEscaner

    var body: some View {
        Panel(titulo: "Escáner") {
            Text(estado.fase?.uppercased() ?? "—")
                .font(Tema.mono(15, .bold))
                .foregroundStyle(estado.fase?.hasPrefix("fallo") == true ? Tema.ambar : Tema.fosforo)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(Formato.mhz(estado.queSuena?.mhz ?? estado.frecuenciaMhz))
                    .font(Tema.mono(44, .heavy))
                    .foregroundStyle(estado.senalFija != nil || estado.sintonizador != nil ? Tema.ambar : Tema.fosforo)
                    .minimumScaleFactor(0.6)
                    .lineLimit(1)
                Text("MHz").font(Tema.mono(14)).foregroundStyle(Tema.tenue)
            }
            if estado.sintonizando {
                Text("SINTONIZANDO… el receptor llega al terminar lo que está barriendo (\(estado.fase ?? "—")). Puede tardar hasta 2 min; mientras, el audio es silencio.")
                    .font(Tema.mono(12, .bold)).foregroundStyle(Tema.ambar)
            }
            if let f = estado.senalFija {
                Dato(rotulo: "Fija", valor: "\(f.nombre ?? "—") · \(f.presente == true ? "presente" : f.presente == false ? "sin portadora" : "llegando")", color: Tema.ambar)
                if let db = f.sobrePisoDb { Dato(rotulo: "Sobre el piso", valor: String(format: "%.1f dB", db)) }
            }
            Dato(rotulo: "Plan", valor: estado.plan ?? "—")
            Dato(rotulo: "Vuelta", valor: estado.vuelta.map(String.init) ?? "—")
            Dato(rotulo: "Contactos", valor: "\(estado.contactosVistos ?? 0) vistos · \(estado.contactosNuevos ?? 0) nuevos")
            HStack {
                if estado.senalFija != nil || estado.sintonizador != nil {
                    Button("Barrer") { Task { await modelo.ordenar("barrer") } }.buttonStyle(BotonMuro())
                }
                Button(estado.seguir?.activo == true ? "Seguir: sí" : "Seguir: no") {
                    Task { await modelo.ordenar("seguir", ["valor": .booleano(!(estado.seguir?.activo ?? false))]) }
                }
                .buttonStyle(BotonMuro(color: estado.seguir?.activo == true ? Tema.ambar : Tema.fosforo))
            }
            .disabled(!modelo.hayControl)
        }
    }
}

struct PanelEquipo: View {
    let estado: EstadoEscaner

    var body: some View {
        Panel(titulo: "Equipo") {
            HStack(spacing: 8) {
                NavigationLink(value: DestinoMuro.sistema) {
                    EtiquetaIr(titulo: "Sistema", detalle: estado.radio?.caido == true ? "RADIO CAÍDO" : "equipo · radio", alarma: estado.radio?.caido == true)
                }
                NavigationLink(value: DestinoMuro.gps) {
                    EtiquetaIr(titulo: "GPS", detalle: estado.gps != nil ? "con posición" : "sin posición", alarma: false)
                }
            }
            .buttonStyle(.plain)
            Dato(rotulo: "Radio", valor: estado.radio?.estado ?? "—", color: estado.radio?.caido == true ? Tema.alarma : Tema.fosforo)
            if estado.radio?.caido == true, let n = estado.radio?.nota { Text(n).font(Tema.mono(12)).foregroundStyle(Tema.ambar) }
            Dato(rotulo: "Fuente", valor: estado.fuente ?? "—")
            Dato(rotulo: "GPS", valor: estado.gps.map { String(format: "%.4f, %.4f", $0.lat, $0.lon) } ?? "sin posición", color: estado.gps == nil ? Tema.tenue : Tema.fosforo)
            Dato(rotulo: "Alerta", valor: estado.alerta.map { a in a.activo == true ? (a.escuchando == true ? "escuchando" : a.modo ?? "activa") : "apagada" } ?? "—")
            Dato(rotulo: "Aviones en sesión", valor: estado.aviones?.enSesion.map(String.init) ?? "—")
            if let a = estado.audio {
                Dato(rotulo: "Audio del deck", valor: "\(a.activo == true ? "sonando" : "mudo") · vol \(a.volumen ?? 0) · oyentes \(a.oyentesRemotos ?? 0)/\(a.topeOyentes ?? 2)")
            }
        }
    }
}

struct PanelContactos: View {
    let contactos: [ContactoReciente]

    var body: some View {
        Panel(titulo: "Últimos contactos") {
            if contactos.isEmpty {
                Text("Nada todavía en esta sesión.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            ForEach(contactos, id: \.self) { c in
                HStack {
                    Text(Formato.mhz(c.mhz)).font(Tema.mono(14, .bold)).foregroundStyle(c.nuevo == true ? Tema.ambar : Tema.fosforo)
                    Text(c.plan ?? "").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                    Spacer()
                    Text(c.clase ?? "").font(Tema.mono(12)).foregroundStyle(Tema.fosforo).lineLimit(1)
                    Text(c.snrDb.map { String(format: "%+.0f dB", $0) } ?? "").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                }
            }
        }
    }
}

/// Qué se barre: TODO / SOLO AVIONES / SOLO ALERTAS, o planes y turnos sueltos.
struct BandasView: View {
    @Environment(ModeloApp.self) private var modelo
    let estado: EstadoEscaner
    @State private var elegidos: Set<String> = []
    /// Todos los planes y turnos que se han visto: el deck solo manda los vigentes, y con TODO son todos.
    @State private var oferta: [String] = []

    var body: some View {
        let s = estado.seleccion
        Panel(titulo: "Bandas a barrer") {
            Text(s?.resumen ?? (s?.todo == true ? "TODO" : (s?.planes ?? []).joined(separator: " · ")))
                .font(Tema.mono(13, .bold))
                .foregroundStyle(s?.porControl == true ? Tema.ambar : Tema.fosforo)
            HStack {
                Button("Todo") { solo(["todo"]) }.buttonStyle(BotonMuro(lleno: s?.todo == true))
                Button("Aviones") { solo(["aviones"]) }.buttonStyle(BotonMuro())
                Button("Alertas") { solo(["alertas"]) }.buttonStyle(BotonMuro())
            }
            if s?.porControl == true {
                Button("Restaurar lo de ajustes (\(s?.enAjustes ?? "—"))") { solo(["restaurar"]) }.buttonStyle(BotonMuro(color: Tema.ambar))
            }
            Text("PLANES Y TURNOS").font(Tema.mono(11)).foregroundStyle(Tema.tenue).padding(.top, 4)
            let vigentes = Set((s?.planes ?? []) + (s?.turnos ?? []))
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 6)], spacing: 6) {
                ForEach(oferta, id: \.self) { p in
                    Button((vigentes.contains(p) ? "■ " : "□ ") + p) {
                        if elegidos.contains(p) { elegidos.remove(p) } else { elegidos.insert(p) }
                    }
                    .buttonStyle(BotonMuro(color: elegidos.contains(p) ? Tema.ambar : (vigentes.contains(p) ? Tema.fosforo : Tema.tenue), lleno: elegidos.contains(p)))
                }
            }
            .onAppear { juntar(s) }
            .onChange(of: s) { _, nueva in juntar(nueva) }
            if !elegidos.isEmpty {
                Button("Barrer solo \(elegidos.count)") { solo(Array(elegidos).sorted()); elegidos = [] }
                    .buttonStyle(BotonMuro(color: Tema.ambar, lleno: true))
            }
        }
        .disabled(!modelo.hayControl)
    }

    private func juntar(_ s: Seleccion?) {
        for p in (s?.planes ?? []) + (s?.turnos ?? []) where !oferta.contains(p) { oferta.append(p) }
    }

    private func solo(_ palabras: [String]) {
        Task { await modelo.ordenar("solo", ["seleccion": .lista(palabras.map { .texto($0) })], exito: "se barre desde la siguiente vuelta") }
    }
}

/// Un botón grande que lleva a otra pantalla (SISTEMA, GPS).
struct EtiquetaIr: View {
    let titulo: String
    let detalle: String
    var alarma = false

    var body: some View {
        let color = alarma ? Tema.alarma : Tema.fosforo
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(titulo.uppercased()).font(Tema.mono(16, .heavy)).foregroundStyle(color)
                Text(detalle).font(Tema.mono(11)).foregroundStyle(alarma ? Tema.alarma : Tema.tenue).lineLimit(1)
            }
            Spacer(minLength: 4)
            Image(systemName: "chevron.right").font(.system(size: 14, weight: .bold)).foregroundStyle(color)
        }
        .padding(10)
        .frame(maxWidth: .infinity, minHeight: 52)
        .overlay(Rectangle().stroke(color, lineWidth: 1))
        .contentShape(Rectangle())
    }
}
