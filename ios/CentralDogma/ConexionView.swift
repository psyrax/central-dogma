import DogmaKit
import SwiftUI

/// A qué deck se habla y la ficha de control (solo en el Llavero; aquí se ve enmascarada y con
/// su huella, para compararla con la que imprime `dogma-web --ficha-control` en el deck). Es una
/// sección del menú (antes era una hoja); la llave de la cabecera también lleva aquí.
struct ConexionView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var direccion = ""
    @State private var fichaTexto = ""
    @State private var resultado: String?
    @State private var resultadoMalo = false
    @State private var probando = false

    var body: some View {
        @Bindable var m = modelo
        ScrollView {
            VStack(spacing: 12) {
                Panel(titulo: "Deck") {
                    Text("Nombre .local o IP de la LAN (y puerto, de fábrica 8737). El teléfono y el deck deben estar en la misma red.")
                        .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                    TextField("terminal-dogma.local:8737", text: $direccion)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .keyboardType(.URL)
                        .font(Tema.mono(16, .bold))
                        .foregroundStyle(Tema.fosforo)
                        .padding(8)
                        .overlay(Rectangle().stroke(Tema.fosforo.opacity(0.6), lineWidth: 1))
                    HStack {
                        Button(probando ? "Probando…" : "Usar y probar") { Task { await usarYProbar() } }
                            .buttonStyle(BotonMuro(lleno: true))
                            .disabled(probando)
                        Button("De fábrica") { direccion = Conexion.deFabrica.texto }.buttonStyle(BotonMuro(color: Tema.tenue))
                    }
                    if let resultado {
                        Text(resultado).font(Tema.mono(12)).foregroundStyle(resultadoMalo ? Tema.ambar : Tema.fosforo)
                    }
                    if let i = modelo.indice {
                        Dato(rotulo: "API", valor: i.version ?? "—")
                        Dato(rotulo: "Control", valor: i.controlEncendido ? "encendido" : "apagado", color: i.controlEncendido ? Tema.fosforo : Tema.ambar)
                    }
                }
                Panel(titulo: "Ficha de control", color: modelo.hayControl ? Tema.fosforo : Tema.ambar) {
                    if let f = modelo.ficha {
                        Dato(rotulo: "Guardada", valor: f.enmascarada)
                        Text(f.huella).font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        Text("Compárala con «dogma-web --ficha-control» en el deck.").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        Button("Borrar del Llavero") { modelo.borrarFicha() }.buttonStyle(BotonMuro(color: Tema.alarma))
                    } else {
                        Text("Sin ficha la app es de solo lectura (y sin audio). En el deck: dogma-web --renovar-ficha-control; cópiala sin que pase por la pantalla (AirDrop de un archivo, o Copiar en la Mac y Pegar aquí).")
                            .font(Tema.mono(11)).foregroundStyle(Tema.ambar)
                    }
                    SecureField("pega aquí la ficha (64 dígitos hex)", text: $fichaTexto)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(Tema.mono(14))
                        .foregroundStyle(Tema.fosforo)
                        .padding(8)
                        .overlay(Rectangle().stroke(Tema.fosforo.opacity(0.6), lineWidth: 1))
                    Button("Guardar en el Llavero") {
                        if let e = modelo.guardarFicha(fichaTexto) {
                            resultado = e
                            resultadoMalo = true
                        } else {
                            resultado = "ficha guardada en el Llavero"
                            resultadoMalo = false
                            fichaTexto = ""
                        }
                    }
                    .buttonStyle(BotonMuro(lleno: true))
                    .disabled(fichaTexto.isEmpty)
                }
                Panel(titulo: "Audio") {
                    Text("Tasa del audio en vivo. Más baja = menos datos (el radio de voz no pierde nada a 16 kHz).").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                    Picker("Tasa", selection: $m.tasaAudio) {
                        Text("48 kHz").tag(48_000)
                        Text("24 kHz").tag(24_000)
                        Text("16 kHz").tag(16_000)
                    }
                    .pickerStyle(.segmented)
                    HStack {
                        Text("VOLUMEN LOCAL").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        Slider(value: $m.volumenLocal, in: 0...1)
                    }
                    if modelo.escuchando {
                        let r = modelo.escucha
                        Dato(rotulo: "Cola", valor: String(format: "%.0f ms", r.enCola * 1000))
                        Dato(rotulo: "Retardo en el teléfono", valor: String(format: "%.0f ms", r.retardoTelefono * 1000))
                        Dato(rotulo: "Pedazos tirados", valor: String(r.pedazosTirados))
                        Dato(rotulo: "Recibido", valor: String(format: "%.1f MB", Double(r.bytes) / 1e6))
                    }
                }
                Text("Solo recepción: esta app no transmite nada.").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                FinDeSeccion()
            }
            .padding(12)
        }
        .scrollDismissesKeyboard(.interactively)
        .onAppear { direccion = modelo.conexion.texto }
    }

    private func usarYProbar() async {
        guard let c = Conexion(texto: direccion) else {
            resultado = "no entiendo esa dirección: escribe nombre.local o la IP, y si acaso :puerto"
            resultadoMalo = true
            return
        }
        probando = true
        defer { probando = false }
        modelo.cambiar(conexion: c)
        direccion = c.texto
        if let e = await modelo.probar() {
            resultado = e.mensaje
            resultadoMalo = true
        } else {
            resultado = "el deck contesta en \(c.texto)"
            resultadoMalo = false
        }
    }
}
