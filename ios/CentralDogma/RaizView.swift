import Combine
import DogmaKit
import SwiftUI

/// La raíz: cabecera con el menú (☰), la sección elegida y, abajo, una sola barra de audio fija
/// fuera del área desplazable (`safeAreaInset`): las listas terminan arriba de ella y nada queda
/// debajo. Con el teclado arriba la barra se esconde (vuelve al bajarlo).
struct RaizView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var seccion = Seccion.muro
    @State private var menuAbierto = false
    @State private var tecladoArriba = false

    var body: some View {
        ZStack(alignment: .leading) {
            VStack(spacing: 0) {
                Cabecera(seccion: seccion, abrirMenu: abrirMenu) { ir(.conexion) }
                seccion.vista
                    .id(seccion)
                    #if DEBUG
                    // Para capturar el final de cada sección (lo que queda junto a la barra).
                    .defaultScrollAnchor(ProcessInfo.processInfo.environment["DOGMA_FIN"] == "1" ? .bottom : nil)
                    #endif
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if !tecladoArriba { BarraInferior() }
            }
            .fondoMuro()
            .accessibilityHidden(menuAbierto)

            if menuAbierto {
                MenuLateral(seccion: seccion, elegir: ir) { cerrarMenu() }
                    .transition(.identity)
            }
        }
        .environment(\.irASeccion, IrASeccion { ir($0) })
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            tecladoArriba = true
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            tecladoArriba = false
        }
        .onAppear {
            #if DEBUG
            // Para capturar pantallas y para las pruebas de UI: qué sección abrir, si abrir el
            // menú y si arrancar el audio. (DOGMA_PESTANA es el nombre viejo, de cuando eran pestañas.)
            let e = ProcessInfo.processInfo.environment
            if let s = (e["DOGMA_PANTALLA"] ?? e["DOGMA_PESTANA"]).flatMap(Seccion.init(rawValue:)) { seccion = s }
            if e["DOGMA_MENU"] == "1" { menuAbierto = true }
            if e["DOGMA_ESCUCHAR"] == "1" { modelo.iniciarEscucha() }
            if let t = e["DOGMA_AVISO"] { modelo.aviso = .init(texto: t, malo: true) }
            #endif
            // Sin ficha y sin haber llegado nunca: se empieza por Conexión.
            if modelo.ficha == nil, UserDefaults.standard.string(forKey: "conexion") == nil { seccion = .conexion }
        }
    }

    private func ir(_ s: Seccion) {
        seccion = s
        cerrarMenu()
    }

    private func abrirMenu() {
        // El teclado no se queda encima del menú.
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        withAnimation(.easeOut(duration: 0.18)) { menuAbierto = true }
    }

    private func cerrarMenu() {
        withAnimation(.easeOut(duration: 0.15)) { menuAbierto = false }
    }
}

/// Lo de abajo, siempre igual en todas las secciones: el aviso pasajero (si hay) y la barra de
/// audio. El fondo negro baja hasta el borde, debajo del indicador de inicio.
struct BarraInferior: View {
    @Environment(ModeloApp.self) private var modelo

    var body: some View {
        VStack(spacing: 0) {
            if let a = modelo.aviso { AvisoView(aviso: a) }
            BarraEscucha()
        }
        .background(Tema.fondo.ignoresSafeArea(edges: .bottom))
    }
}

/// La franja de arriba: menú, en qué sección estás, a qué deck se habla y cómo va el enlace.
struct Cabecera: View {
    @Environment(ModeloApp.self) private var modelo
    let seccion: Seccion
    let abrirMenu: () -> Void
    let abrirConexion: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Button(action: abrirMenu) {
                Image(systemName: "line.3.horizontal")
                    .font(.system(size: 20, weight: .bold))
                    .foregroundStyle(Tema.fosforo)
                    .frame(width: 44, height: 44)
                    .overlay(Rectangle().stroke(Tema.fosforo, lineWidth: 1))
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Menú")
            .accessibilityIdentifier("menu-abrir")
            VStack(alignment: .leading, spacing: 0) {
                Text(seccion.titulo).font(Tema.mono(19, .heavy)).tracking(2).foregroundStyle(Tema.fosforo)
                    .lineLimit(1).minimumScaleFactor(0.6)
                    .accessibilityIdentifier("titulo-seccion")
                // Si no cabe todo, se queda solo el deck (lo útil), sin cortarlo a la mitad.
                ViewThatFits(in: .horizontal) {
                    Text("CENTRAL DOGMA · \(modelo.conexion.texto)")
                    Text(modelo.conexion.texto).truncationMode(.middle)
                }
                .font(Tema.mono(10)).foregroundStyle(Tema.tenue).lineLimit(1)
            }
            .layoutPriority(1)
            Spacer(minLength: 4)
            IndicadorEnlace(enlace: modelo.enlace, alarma: modelo.estado?.hayAlarma == true)
                .fixedSize()
            Button(action: abrirConexion) {
                Image(systemName: modelo.hayControl ? "key.fill" : "key.slash")
                    .font(.system(size: 15, weight: .bold))
                    .foregroundStyle(modelo.hayControl ? Tema.fosforo : Tema.ambar)
                    .frame(width: 40, height: 44)
                    .overlay(Rectangle().stroke(modelo.hayControl ? Tema.fosforo : Tema.ambar, lineWidth: 1))
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Conexión y ficha")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Tema.fondo)
        .overlay(alignment: .bottom) { Rectangle().fill(Tema.fosforo.opacity(0.6)).frame(height: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cabecera")
    }
}

struct IndicadorEnlace: View {
    let enlace: EstadoEnlace
    var alarma = false

    var body: some View {
        let (texto, color): (String, Color) = {
            if alarma { return ("ALARMA", Tema.alarma) }
            switch enlace {
            case .enVivo: return ("EN VIVO", Tema.fosforo)
            case .conectando: return ("CONECTANDO", Tema.ambar)
            case .reintentando: return ("SE CORTÓ", Tema.ambar)
            case .parado(let e): return (e.esFueraDeRed ? "FUERA DE RED" : "DETENIDO", Tema.ambar)
            case .apagado: return ("APAGADO", Tema.tenue)
            }
        }()
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 7, height: 7)
            Text(texto).font(Tema.mono(11, .bold)).foregroundStyle(color)
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 4)
        .overlay(Rectangle().stroke(color.opacity(0.7), lineWidth: 1))
    }
}

struct AvisoView: View {
    @Environment(ModeloApp.self) private var modelo
    let aviso: ModeloApp.Aviso

    var body: some View {
        HStack(alignment: .top) {
            Text(aviso.texto).font(Tema.mono(12)).foregroundStyle(aviso.malo ? Tema.ambar : Tema.fosforo).frame(maxWidth: .infinity, alignment: .leading)
            Button { modelo.aviso = nil } label: { Image(systemName: "xmark").foregroundStyle(Tema.tenue) }
        }
        .padding(8)
        .background(Tema.fondo)
        .overlay(Rectangle().stroke(aviso.malo ? Tema.ambar : Tema.fosforo, lineWidth: 1))
        .padding(.horizontal, 10)
        .padding(.bottom, 4)
        .task(id: aviso.id) {
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            if modelo.aviso?.id == aviso.id { modelo.aviso = nil }
        }
    }
}

/// La barra de audio de abajo, en todas las secciones: play/stop, qué suena, nivel y estado.
struct BarraEscucha: View {
    @Environment(ModeloApp.self) private var modelo

    var body: some View {
        let r = modelo.escucha
        HStack(spacing: 10) {
            Button { modelo.alternarEscucha() } label: {
                Image(systemName: modelo.escuchando ? "stop.fill" : "play.fill")
                    .font(.system(size: 18, weight: .bold))
                    .frame(width: 44, height: 40)
            }
            .buttonStyle(BotonMuro(color: modelo.hayControl ? Tema.fosforo : Tema.tenue, lleno: modelo.escuchando))
            .accessibilityLabel(modelo.escuchando ? "Dejar de escuchar" : "Escuchar en vivo")
            VStack(alignment: .leading, spacing: 3) {
                // En una línea si cabe; si no (nombre largo, letra grande, teléfono chico), el estado
                // baja a su propia línea en vez de comerse el nombre. Nada se encima.
                ViewThatFits(in: .horizontal) {
                    HStack {
                        tituloTexto.fixedSize()
                        Spacer(minLength: 6)
                        estadoVista
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        tituloTexto
                        estadoVista
                    }
                }
                Medidor(nivelDB: modelo.escuchando ? r.nivelDB : -120)
                    .frame(height: 6)
                if modelo.escuchando, modelo.estado?.sintonizando == true {
                    Text("el receptor llega al terminar lo que está barriendo (hasta 2 min); mientras, silencio")
                        .font(Tema.mono(10)).foregroundStyle(Tema.ambar).lineLimit(2)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Tema.fondo)
        .overlay(alignment: .top) { Rectangle().fill(Tema.fosforo.opacity(0.6)).frame(height: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("barra-escucha")
    }

    private var tituloTexto: some View {
        Text(titulo).font(Tema.mono(14, .bold)).foregroundStyle(Tema.fosforo).lineLimit(1)
    }

    private var estadoVista: some View {
        Text(estadoTexto).font(Tema.mono(11, .bold)).foregroundStyle(estadoColor).lineLimit(1).fixedSize()
    }

    private var titulo: String {
        if let s = modelo.estado?.queSuena {
            return "\(Formato.mhz(s.mhz)) \(s.nombre ?? "")"
        }
        return "SIN SEÑAL FIJA"
    }

    private var estadoTexto: String {
        guard modelo.escuchando else { return modelo.hayControl ? "AUDIO APAGADO" : "SIN FICHA" }
        switch modelo.escucha.enlace {
        case .enVivo:
            if modelo.estado?.sintonizando == true { return "SINTONIZANDO…" }
            if modelo.estado?.queSuena == nil { return "SIN SEÑAL" }
            return modelo.escucha.callado ? "CALLADO" : String(format: "EN VIVO %.0f ms", modelo.escucha.retardoTelefono * 1000)
        case .conectando: return "CONECTANDO"
        case .reintentando: return "SE CORTÓ"
        case .parado: return "DETENIDO"
        case .apagado: return "—"
        }
    }

    private var estadoColor: Color {
        switch modelo.escucha.enlace {
        case .enVivo:
            if modelo.estado?.sintonizando == true { return Tema.ambar }
            return modelo.escucha.callado ? Tema.tenue : Tema.fosforo
        case .apagado: return Tema.tenue
        default: return Tema.ambar
        }
    }
}

/// Barra de nivel en dBFS (−60 … 0), segmentada como en el muro.
struct Medidor: View {
    let nivelDB: Float

    var body: some View {
        GeometryReader { g in
            let segmentos = 30
            let lleno = Int(((max(-60, min(0, nivelDB)) + 60) / 60) * Float(segmentos))
            HStack(spacing: 2) {
                ForEach(0..<segmentos, id: \.self) { i in
                    Rectangle()
                        .fill(i < lleno ? (i > segmentos - 4 ? Tema.ambar : Tema.fosforo) : Tema.rejilla)
                        .frame(width: max(1, (g.size.width - CGFloat(segmentos - 1) * 2) / CGFloat(segmentos)))
                }
            }
        }
        .accessibilityLabel("Nivel \(Int(nivelDB)) dB")
    }
}
