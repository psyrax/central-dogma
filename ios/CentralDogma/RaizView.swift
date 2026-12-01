import DogmaKit
import SwiftUI

struct RaizView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var pestana = Pestana.muro
    @State private var conexionAbierta = false

    enum Pestana: Hashable { case muro, dial, aviones, alertas, agente }

    init() {
        let a = UITabBarAppearance()
        a.configureWithOpaqueBackground()
        a.backgroundColor = .black
        let verde = UIColor(red: 0.22, green: 1.0, blue: 0.42, alpha: 1)
        let fuente = UIFont.monospacedSystemFont(ofSize: 10, weight: .bold)
        for e in [a.stackedLayoutAppearance, a.inlineLayoutAppearance, a.compactInlineLayoutAppearance] {
            e.normal.iconColor = verde.withAlphaComponent(0.45)
            e.normal.titleTextAttributes = [.foregroundColor: verde.withAlphaComponent(0.45), .font: fuente]
            e.selected.iconColor = verde
            e.selected.titleTextAttributes = [.foregroundColor: verde, .font: fuente]
        }
        UITabBar.appearance().standardAppearance = a
        UITabBar.appearance().scrollEdgeAppearance = a
    }

    var body: some View {
        TabView(selection: $pestana) {
            pantalla(MuroView()).tabItem { Label("MURO", systemImage: "square.grid.3x3") }.tag(Pestana.muro)
            pantalla(DialView()).tabItem { Label("DIAL", systemImage: "dial.medium") }.tag(Pestana.dial)
            pantalla(AvionesView()).tabItem { Label("AVIONES", systemImage: "airplane") }.tag(Pestana.aviones)
            pantalla(AlertasView()).tabItem { Label("ALERTAS", systemImage: "exclamationmark.triangle") }.tag(Pestana.alertas)
            pantalla(AgenteView()).tabItem { Label("AGENTE", systemImage: "terminal") }.tag(Pestana.agente)
        }
        .sheet(isPresented: $conexionAbierta) { ConexionView() }
        .onAppear {
            #if DEBUG
            // Para capturar pantallas: qué pestaña abrir y si arrancar el audio.
            let e = ProcessInfo.processInfo.environment
            switch e["DOGMA_PESTANA"] {
            case "dial": pestana = .dial
            case "aviones": pestana = .aviones
            case "alertas": pestana = .alertas
            case "agente": pestana = .agente
            case "conexion": conexionAbierta = true
            default: break
            }
            if e["DOGMA_ESCUCHAR"] == "1" { modelo.iniciarEscucha() }
            #endif
            // Sin ficha y sin haber llegado nunca: se abre Conexión para empezar por ahí.
            if modelo.ficha == nil, UserDefaults.standard.string(forKey: "conexion") == nil { conexionAbierta = true }
        }
    }

    private func pantalla<V: View>(_ v: V) -> some View {
        VStack(spacing: 0) {
            Cabecera(conexionAbierta: $conexionAbierta)
            v.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                if let a = modelo.aviso { AvisoView(aviso: a) }
                BarraEscucha()
            }
        }
        .fondoMuro()
        .toolbarBackground(.visible, for: .tabBar)
    }
}

/// La franja de arriba: nombre, a qué deck se habla y cómo va el enlace.
struct Cabecera: View {
    @Environment(ModeloApp.self) private var modelo
    @Binding var conexionAbierta: Bool

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 0) {
                Text("CENTRAL DOGMA").font(Tema.mono(17, .heavy)).tracking(3).foregroundStyle(Tema.fosforo)
                Text(modelo.conexion.texto).font(Tema.mono(10)).foregroundStyle(Tema.tenue)
            }
            Spacer()
            IndicadorEnlace(enlace: modelo.enlace, alarma: modelo.estado?.hayAlarma == true)
            Button { conexionAbierta = true } label: {
                Image(systemName: modelo.hayControl ? "key.fill" : "key.slash")
                    .font(.system(size: 15, weight: .bold))
                    .foregroundStyle(modelo.hayControl ? Tema.fosforo : Tema.ambar)
                    .frame(width: 38, height: 34)
                    .overlay(Rectangle().stroke(modelo.hayControl ? Tema.fosforo : Tema.ambar, lineWidth: 1))
            }
            .accessibilityLabel("Conexión y ficha")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Tema.fondo)
        .overlay(alignment: .bottom) { Rectangle().fill(Tema.fosforo.opacity(0.6)).frame(height: 1) }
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

/// La barra de audio de abajo, en todas las pestañas: play/stop, qué suena, nivel y estado.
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
                HStack {
                    Text(titulo).font(Tema.mono(14, .bold)).foregroundStyle(Tema.fosforo).lineLimit(1)
                    Spacer()
                    Text(estadoTexto).font(Tema.mono(11, .bold)).foregroundStyle(estadoColor)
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
