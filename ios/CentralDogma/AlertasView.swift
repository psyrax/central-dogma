import AVFoundation
import DogmaKit
import SwiftUI

/// Boletines de alerta: su texto (transcripción automática) y su WAV.
struct AlertasView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var boletines: [Boletin] = []
    @State private var error: String?
    @State private var soloAlertas = false

    var body: some View {
        ScrollView {
            VStack(spacing: 10) {
                EscuchaAPedido()
                HStack {
                    Text("\(boletines.count) BOLETINES").font(Tema.mono(12, .bold)).foregroundStyle(Tema.fosforo)
                    Spacer()
                    Button(soloAlertas ? "Solo alertas" : "Todos") { soloAlertas.toggle() }.buttonStyle(BotonMuro(color: soloAlertas ? Tema.ambar : Tema.fosforo))
                }
                if let error { Text(error).font(Tema.mono(12)).foregroundStyle(Tema.ambar) }
                if boletines.isEmpty {
                    Panel(titulo: "Sin boletines") {
                        Text("El deck no ha grabado ningún boletín de alerta.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                    }
                }
                ForEach(boletines) { b in TarjetaBoletin(boletin: b) }
                FinDeSeccion()
            }
            .padding(12)
        }
        .task(id: soloAlertas) { await cargar() }
        // Al terminar una escucha pedida, la lista se vuelve a pedir: ahí sale el boletín nuevo.
        .task(id: modelo.estado?.alerta?.ultimaPedida?.finTs) { await cargar() }
        .refreshable { await cargar() }
    }

    private func cargar() async {
        do {
            var consulta = [URLQueryItem(name: "limite", value: "100")]
            if soloAlertas { consulta.append(URLQueryItem(name: "solo", value: "alertas")) }
            let l: ListaBoletines = try await modelo.cliente.obtener("boletines", consulta: consulta)
            boletines = l.filas
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }
}

/// El botón «ESCUCHAR ALERTA AHORA» (`POST /api/v1/alerta`) y en qué va: esperando turno (corre al
/// terminar el plan en curso), escuchando, o cómo acabó. El estado llega por el flujo de siempre.
struct EscuchaAPedido: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var mandando = false

    var body: some View {
        let alerta = modelo.estado?.alerta
        let estado = alerta?.estadoPedida ?? .ninguna
        let ocupada = estado == .esperandoTurno || estado == .escuchando
        let color = ocupada ? Tema.ambar : Tema.fosforo
        Panel(titulo: "Escucha a pedido", color: color) {
            Button {
                Task {
                    mandando = true
                    await modelo.ordenar("alerta")
                    mandando = false
                }
            } label: {
                Text(mandando ? "PIDIENDO…" : "ESCUCHAR ALERTA AHORA").frame(maxWidth: .infinity)
            }
            .buttonStyle(BotonMuro(color: color, lleno: !ocupada))
            .disabled(!modelo.hayControl || ocupada || mandando || alerta?.activo == false)
            .opacity(modelo.hayControl ? 1 : 0.6)
            .accessibilityIdentifier("escucharAlertaAhora")
            switch estado {
            case .esperandoTurno:
                Text("ESPERANDO TURNO… corre al terminar el plan en curso").font(Tema.mono(13, .bold)).foregroundStyle(Tema.ambar)
            case .escuchando:
                Text("ESCUCHANDO… los siete canales de 162.400–162.550 MHz").font(Tema.mono(13, .bold)).foregroundStyle(Tema.ambar)
            case let .terminada(p):
                Text(p.resumen).font(Tema.mono(13, .bold)).foregroundStyle(p.error == nil ? Tema.fosforo : Tema.ambar)
                if let fin = p.finTs { Dato(rotulo: "Terminó", valor: Formato.hora(fin)) }
                if p.error == nil, let mhz = p.masFuerteMhz, let db = p.masFuerteDb {
                    Dato(rotulo: "Más fuerte", valor: String(format: "%.3f MHz %+.1f dB", mhz, db))
                }
            case .ninguna:
                Text("El turno de alerta corre \(alerta?.cadaMin.map { String(format: "cada %.0f min", $0) } ?? "cada tantas vueltas"); con esto escucha ya, sin esperar.")
                    .font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            if !modelo.hayControl {
                Text("Para pedirla falta la ficha de control: ponla en Conexión.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            } else if alerta?.activo == false {
                Text("La escucha de alerta está apagada en el deck ([alerta] activo = false).").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
        }
    }
}

struct TarjetaBoletin: View {
    @Environment(ModeloApp.self) private var modelo
    let boletin: Boletin
    @State private var reproductor: AVAudioPlayer?
    @State private var cargando = false
    @State private var error: String?

    var body: some View {
        let color = boletin.esAlarma ? Tema.alarma : Tema.fosforo
        Panel(titulo: boletin.eventoNombre ?? (boletin.tono != nil ? "Tono de atención" : "Boletín"), color: color) {
            HStack {
                Text(Formato.mhz(boletin.frecuenciaHz.map { $0 / 1e6 })).font(Tema.mono(16, .bold)).foregroundStyle(color)
                Text(boletin.nombre ?? "").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                Spacer()
                Text(Formato.hora(boletin.ts)).font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            if boletin.esPrueba == true { Text("PRUEBA").font(Tema.mono(11, .bold)).foregroundStyle(Tema.ambar) }
            if let o = boletin.origenNombre { Dato(rotulo: "Origen", valor: o) }
            Dato(rotulo: "Duración", valor: boletin.segundos.map { String(format: "%.0f s", $0) } ?? "—")
            if let t = boletin.texto, !t.isEmpty {
                Text("TRANSCRIPCIÓN AUTOMÁTICA (PUEDE EQUIVOCARSE)").font(Tema.mono(10)).foregroundStyle(Tema.tenue)
                // Texto captado del aire: se pinta tal cual, sin enlaces ni formato.
                Text(verbatim: t).font(Tema.mono(14)).foregroundStyle(Tema.fosforo).textSelection(.enabled)
            } else {
                Text(boletin.nota ?? "sin texto (\(boletin.estado ?? "—"))").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
            if boletin.conAudio == true {
                Button(reproductor?.isPlaying == true ? "■ Parar" : (cargando ? "Bajando…" : "▶ Oír el WAV")) { Task { await alternar() } }
                    .buttonStyle(BotonMuro(color: color))
                    .disabled(cargando)
            }
            if let error { Text(error).font(Tema.mono(12)).foregroundStyle(Tema.ambar) }
        }
    }

    private func alternar() async {
        if let r = reproductor, r.isPlaying {
            r.stop()
            reproductor = nil
            return
        }
        cargando = true
        defer { cargando = false }
        do {
            let datos = try await modelo.cliente.descargar(boletin.rutaAudio)
            try AVAudioSession.sharedInstance().setCategory(.playback)
            try AVAudioSession.sharedInstance().setActive(true)
            let r = try AVAudioPlayer(data: datos)
            r.play()
            reproductor = r
            error = nil
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "no se pudo tocar: \(error.localizedDescription)"
        }
    }
}
