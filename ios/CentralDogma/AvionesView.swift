import DogmaKit
import MapKit
import SwiftUI

/// Aviones oídos por ADS-B: lista y mapa; el detalle trae la traza.
struct AvionesView: View {
    @Environment(ModeloApp.self) private var modelo
    @State private var aviones: [Avion] = []
    @State private var error: String?
    @State private var verMapa = false
    @State private var elegido: Avion?

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("\(aviones.count) AVIONES · \(modelo.estado?.aviones?.enSesion ?? 0) EN SESIÓN").font(Tema.mono(12, .bold)).foregroundStyle(Tema.fosforo)
                Spacer()
                Button(verMapa ? "Lista" : "Mapa") { verMapa.toggle() }.buttonStyle(BotonMuro())
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            if let error { Text(error).font(Tema.mono(12)).foregroundStyle(Tema.ambar).padding(.horizontal, 12) }
            if verMapa {
                MapaAviones(aviones: aviones, elegido: $elegido)
            } else {
                lista
            }
        }
        .task { await cargar() }
        .refreshable { await cargar() }
        .sheet(item: $elegido) { a in DetalleAvionView(avion: a).environment(modelo) }
    }

    private var lista: some View {
        List {
            if aviones.isEmpty {
                Text("Todavía no se oye ningún avión.").font(Tema.mono(13)).foregroundStyle(Tema.tenue).listRowBackground(Color.clear)
            }
            ForEach(aviones) { a in
                Button { elegido = a } label: { FilaAvion(avion: a) }
                    .listRowBackground(Color.clear)
                    .listRowSeparatorTint(Tema.rejilla)
            }
            FinDeSeccion()
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
    }

    private func cargar() async {
        do {
            let l: ListaAviones = try await modelo.cliente.obtener("aviones", consulta: [URLQueryItem(name: "limite", value: "200")])
            aviones = l.filas
            error = nil
            #if DEBUG
            // Para capturar pantallas: abrir el detalle de un avión.
            if elegido == nil, let icao = ProcessInfo.processInfo.environment["DOGMA_AVION"] { elegido = aviones.first { $0.icao == icao } }
            #endif
        } catch {
            self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)"
        }
    }
}

struct FilaAvion: View {
    let avion: Avion

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                // El indicativo se captó del aire: se pinta como texto.
                Text(avion.indicativo ?? avion.icao).font(Tema.mono(17, .bold)).foregroundStyle(Tema.fosforo)
                Text(avion.icao).font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                Spacer()
                Text(Formato.hace(avion.ultimaVez)).font(Tema.mono(11)).foregroundStyle(Tema.tenue)
            }
            // Cada cifra con su valor métrico (`Unidades`): «31 000 ft · 9.4 km».
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    Text(avion.altitudTexto ?? "— ft")
                    Text(avion.velocidadTexto ?? "— kt")
                    Spacer(minLength: 0)
                }
                VStack(alignment: .leading, spacing: 1) {
                    Text(avion.altitudTexto ?? "— ft")
                    Text(avion.velocidadTexto ?? "— kt")
                }
            }
            .font(Tema.mono(13))
            .foregroundStyle(Tema.ambar)
            HStack(spacing: 12) {
                Text(avion.distanciaTexto ?? "— km")
                // La ruta de la ficha (un tercero, adsbdb.com), si el deck la guardó.
                if let r = avion.rutaCorta { Text(verbatim: r).foregroundStyle(Tema.fosforo).accessibilityLabel("ruta \(r)") }
                Spacer(minLength: 0)
                Text(avion.pais ?? "").foregroundStyle(Tema.tenue).lineLimit(1)
            }
            .font(Tema.mono(13))
            .foregroundStyle(Tema.ambar)
        }
        .padding(.vertical, 2)
    }
}

struct MapaAviones: View {
    let aviones: [Avion]
    @Binding var elegido: Avion?

    var body: some View {
        Map {
            ForEach(aviones.filter { $0.lat != nil && $0.lon != nil }) { a in
                Annotation(a.indicativo ?? a.icao, coordinate: CLLocationCoordinate2D(latitude: a.lat!, longitude: a.lon!)) {
                    Image(systemName: "airplane")
                        .rotationEffect(.degrees((a.rumbo ?? 90) - 90))
                        .foregroundStyle(Tema.ambar)
                        .onTapGesture { elegido = a }
                }
            }
        }
        .mapStyle(.standard(elevation: .flat, pointsOfInterest: .excludingAll))
        .colorScheme(.dark)
    }
}

/// El detalle de un avión: todo lo que difundió, su traza en el mapa y los enlaces a sitios de
/// rastreo (los mismos que la web). Con botón de cerrar visible.
struct DetalleAvionView: View {
    @Environment(ModeloApp.self) private var modelo
    @Environment(\.dismiss) private var cerrar
    let avion: Avion
    @State private var detalle: DetalleAvion?
    @State private var error: String?

    var body: some View {
        let a = detalle?.avion ?? avion
        ScrollViewReader { desplazar in
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                encabezado(a)
                if let error { Text(error).font(Tema.mono(13)).foregroundStyle(Tema.ambar) }
                mapa(a)
                // La ficha (ruta, aerolínea, tipo…) va arriba: es lo primero que se busca.
                fichaVuelo(detalle?.ficha ?? avion.ficha).id("ficha")
                Panel(titulo: "Vuelo") {
                    Dato(rotulo: "Altitud", valor: a.altitudTexto ?? "—")
                    if a.altitudMinFt != nil || a.altitudMaxFt != nil {
                        Dato(rotulo: "Mínima oída", valor: Unidades.texto(.altitud, a.altitudMinFt) ?? "—")
                        Dato(rotulo: "Máxima oída", valor: Unidades.texto(.altitud, a.altitudMaxFt) ?? "—")
                    }
                    Dato(rotulo: "Velocidad", valor: a.velocidadTexto ?? "—")
                    Dato(rotulo: "Rumbo", valor: a.rumbo.map { String(format: "%03.0f° %@", $0, Formato.puntoCardinal($0)) } ?? "—")
                    Dato(rotulo: "Vertical", valor: vertical(a), color: (a.verticalFpm ?? 0) == 0 ? Tema.fosforo : Tema.ambar)
                    Dato(rotulo: "Distancia", valor: a.distanciaTexto.map { $0 + (a.marcacion.map { String(format: " al %03.0f° (%@)", $0, Formato.puntoCardinal($0)) } ?? "") } ?? "— (sin GPS o sin posición)")
                    if let m = Unidades.texto(.distancia, a.distanciaMaxKm) { Dato(rotulo: "Lo más lejos oído", valor: m) }
                    if let lat = a.lat, let lon = a.lon {
                        Dato(rotulo: "Última posición", valor: String(format: "%.4f, %.4f", lat, lon))
                        if let t = a.tsPosicion { Dato(rotulo: "Posición de", valor: Formato.hace(t)) }
                    }
                }
                Panel(titulo: "Identidad") {
                    Dato(rotulo: "ICAO", valor: a.icao)
                    Dato(rotulo: "Indicativo", valor: a.indicativo ?? "—")
                    Dato(rotulo: "País (bloque ICAO)", valor: a.pais ?? "—")
                    Dato(rotulo: "Categoría", valor: [a.categoria, a.categoriaNombre].compactMap { $0 }.joined(separator: " · ").ifEmpty("—"))
                    Dato(rotulo: "Squawk", valor: a.codigo ?? "—", color: a.codigoDeEmergencia != nil ? Tema.alarma : Tema.fosforo)
                    if let e = a.codigoDeEmergencia { Text(e.uppercased()).font(Tema.mono(14, .heavy)).foregroundStyle(Tema.alarma) }
                }
                Panel(titulo: "Escucha") {
                    Dato(rotulo: "Primera vez", valor: Formato.hora(a.primeraVez))
                    Dato(rotulo: "Última vez", valor: "\(Formato.hora(a.ultimaVez)) (\(Formato.hace(a.ultimaVez)))")
                    Dato(rotulo: "Tramas válidas", valor: a.vecesVisto.map(String.init) ?? "—")
                    Dato(rotulo: "Posiciones", valor: a.posiciones.map(String.init) ?? "—")
                    if let d = detalle { Dato(rotulo: "Puntos de la traza", valor: "\(d.puntos.count) de \(d.puntosTotal ?? d.puntos.count)") }
                }
                enlaces(a)
            }
            .padding(12)
        }
        #if DEBUG
        .task {
            // Para capturar pantallas: bajar hasta la ficha del vuelo.
            if ProcessInfo.processInfo.environment["DOGMA_DESPLAZAR"] == "ficha" {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                desplazar.scrollTo("ficha", anchor: .top)
            }
        }
        #endif
        }
        .hoja("Avión \(avion.icao)", subtitulo: avion.indicativo.map { "indicativo \($0)" }, color: a.codigoDeEmergencia != nil ? Tema.alarma : Tema.fosforo) { cerrar() }
        .presentationDetents([.large])
        .task {
            do { detalle = try await modelo.cliente.obtener("avion/\(avion.icao)") } catch { self.error = (error as? ErrorAPI)?.mensaje ?? "\(error)" }
        }
    }

    private func encabezado(_ a: Avion) -> some View {
        HStack(alignment: .firstTextBaseline) {
            // El indicativo lo difundió quien vuela: se pinta como texto.
            Text(verbatim: a.indicativo ?? "SIN INDICATIVO").font(Tema.mono(34, .heavy)).foregroundStyle(a.indicativo == nil ? Tema.tenue : Tema.fosforo).lineLimit(1).minimumScaleFactor(0.5)
            Spacer()
            if let r = a.rumbo {
                Image(systemName: "airplane").font(.system(size: 26, weight: .bold)).rotationEffect(.degrees(r - 90)).foregroundStyle(Tema.ambar)
                    .accessibilityLabel(String(format: "rumbo %.0f grados", r))
            }
        }
    }

    @ViewBuilder
    private func mapa(_ a: Avion) -> some View {
        let puntos = detalle?.puntos ?? []
        if puntos.isEmpty {
            Panel(titulo: "Traza") {
                Text(detalle == nil ? "Cargando la traza…" : "Sin traza: el avión no ha difundido su posición.").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            }
        } else {
            let coords = puntos.map { CLLocationCoordinate2D(latitude: $0.lat, longitude: $0.lon) }
            Map(initialPosition: .rect(Formato.rectangulo(coords))) {
                MapPolyline(coordinates: coords).stroke(Tema.ambar, lineWidth: 3)
                if let p = coords.first {
                    Annotation("", coordinate: p) { Circle().fill(Tema.ambar).frame(width: 8, height: 8) }
                }
                if let u = coords.last {
                    Annotation(a.indicativo ?? a.icao, coordinate: u) {
                        Image(systemName: "airplane").font(.system(size: 20, weight: .bold)).rotationEffect(.degrees((a.rumbo ?? puntos.last?.rumbo ?? 90) - 90)).foregroundStyle(Tema.fosforo)
                            .shadow(color: .black, radius: 2)
                    }
                }
            }
            .mapStyle(.standard(elevation: .flat, pointsOfInterest: .excludingAll))
            .colorScheme(.dark)
            .frame(height: 280)
            .overlay(Rectangle().stroke(Tema.fosforo, lineWidth: 1))
        }
    }

    @ViewBuilder
    private func enlaces(_ a: Avion) -> some View {
        let l = Rastreo.enlaces(icao: a.icao, indicativo: a.indicativo)
        if !l.isEmpty {
            Panel(titulo: "Sitios de rastreo") {
                Text("Se abren en Safari. El deck no les pide nada, pero el sitio ve la IP de tu teléfono y qué avión buscas.")
                    .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 8)], spacing: 8) {
                    ForEach(l) { e in
                        Link(destination: e.url) {
                            HStack {
                                Text(e.sitio).lineLimit(1).minimumScaleFactor(0.7)
                                Spacer(minLength: 2)
                                Image(systemName: "arrow.up.right")
                            }
                            .font(Tema.mono(13, .bold))
                            .foregroundStyle(Tema.fosforo)
                            .padding(.horizontal, 10)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .overlay(Rectangle().stroke(Tema.fosforo, lineWidth: 1))
                        }
                    }
                }
            }
        }
    }

    private func vertical(_ a: Avion) -> String {
        guard let v = a.verticalFpm, let t = a.verticalTexto else { return "—" }
        if v == 0 { return "nivelado · \(t)" }
        return "\(v > 0 ? "▲ sube" : "▼ baja") \(t)"
    }

    /// La ficha de un tercero (adsbdb.com) que trae el deck. Si está apagada o no hay datos, se
    /// dice; nada se inventa. La foto (si la fuente la da) se carga de su sitio solo aquí.
    @ViewBuilder
    private func fichaVuelo(_ f: FichaVuelo?) -> some View {
        Panel(titulo: "Ficha del vuelo · \(f?.fuente ?? "adsbdb.com")") {
            if detalle == nil && f == nil {
                Text("Cargando…").font(Tema.mono(13)).foregroundStyle(Tema.tenue)
            } else if let f, !f.apagada {
                if f.estado != "ok" {
                    Text(verbatim: "Sin datos externos\(f.aeronave != nil || f.ruta != nil ? " nuevos" : ""): \(f.mensaje ?? "el servicio no contestó").")
                        .font(Tema.mono(12)).foregroundStyle(Tema.ambar)
                }
                if let r = f.ruta {
                    Dato(rotulo: "Ruta", valor: f.rutaCorta ?? "—", color: Tema.ambar)
                    if let al = r.aerolinea { Dato(rotulo: "Aerolínea", valor: al) }
                    if let o = r.origen { Dato(rotulo: "Origen", valor: o.descripcion) }
                    if let d = r.destino { Dato(rotulo: "Destino", valor: d.descripcion) }
                } else if f.rutaConsultada == true {
                    Dato(rotulo: "Ruta", valor: "la fuente no conoce ese indicativo", color: Tema.tenue)
                }
                if let a = f.aeronave {
                    Dato(rotulo: "Tipo", valor: a.tipoCompleto ?? "—")
                    Dato(rotulo: "Matrícula", valor: a.matricula ?? "—")
                    Dato(rotulo: "Operador", valor: a.operador ?? "—")
                    if let p = a.pais { Dato(rotulo: "País del registro", valor: p) }
                    if let foto = a.foto { FotoAvion(url: foto) }
                } else if f.aeronaveConsultada == true {
                    Dato(rotulo: "Aeronave", valor: "la fuente no conoce esta dirección", color: Tema.tenue)
                }
                if let adv = f.advertencia {
                    Text(verbatim: "Es \(adv).").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                }
            } else {
                Text(verbatim: f?.mensaje ?? "El deck no trae ficha de este avión.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            }
        }
    }
}

/// La foto que da la fuente de la ficha (airport-data.com). La app la carga de ahí, y solo al
/// abrir el detalle; si no llega, lo dice.
struct FotoAvion: View {
    let url: URL

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            AsyncImage(url: url) { fase in
                switch fase {
                case let .success(imagen): imagen.resizable().scaledToFit().frame(maxWidth: .infinity, maxHeight: 220)
                case .failure: Text("La foto no llegó.").font(Tema.mono(12)).foregroundStyle(Tema.tenue)
                default: ProgressView().tint(Tema.fosforo).frame(maxWidth: .infinity, minHeight: 60)
                }
            }
            Text(verbatim: "Foto: \(url.host ?? "") (la carga el teléfono)").font(Tema.mono(11)).foregroundStyle(Tema.tenue)
        }
    }
}

extension String {
    func ifEmpty(_ otro: String) -> String { isEmpty ? otro : self }
}
