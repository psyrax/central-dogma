import MapKit
import SwiftUI

/// La estética del muro: fondo negro, verde fósforo, ámbar para avisos y lo propio, rojo solo para
/// alarma. Tipografía monoespaciada y condensada.
enum Tema {
    static let fondo = Color.black
    static let fosforo = Color(red: 0.22, green: 1.0, blue: 0.42)
    static let tenue = Color(red: 0.22, green: 1.0, blue: 0.42).opacity(0.55)
    static let rejilla = Color(red: 0.22, green: 1.0, blue: 0.42).opacity(0.18)
    static let ambar = Color(red: 1.0, green: 0.69, blue: 0.0)
    static let alarma = Color(red: 1.0, green: 0.16, blue: 0.12)
    /// Para leer texto largo (narración del agente, informes): verde casi blanco, máximo contraste
    /// sobre el negro sin salirse de la estética del muro.
    static let claro = Color(red: 0.86, green: 1.0, blue: 0.89)

    static func mono(_ tamano: CGFloat, _ peso: Font.Weight = .regular) -> Font {
        .system(size: escalado(tamano), weight: peso, design: .monospaced).width(.condensed)
    }

    /// Sigue el tamaño de texto del sistema (Dynamic Type), con tope: el texto chico crece hasta
    /// 1.35× y las cifras grandes (≥ 24 pt, ya legibles) solo hasta 1.1×, para que el dial y las
    /// frecuencias quepan. Nunca encoge por debajo de 0.9×.
    static func escalado(_ tamano: CGFloat) -> CGFloat {
        let f = factorDeTexto
        return tamano >= 24 ? tamano * min(f, 1.1) : (tamano * f).rounded()
    }

    static var factorDeTexto: CGFloat {
        let rasgos = UITraitCollection(preferredContentSizeCategory: UIApplication.shared.preferredContentSizeCategory)
        let f = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17, compatibleWith: rasgos) / 17
        return min(max(f, 0.9), 1.35)
    }
}

/// Un panel con borde de fósforo y rótulo arriba, como los del muro.
struct Panel<Contenido: View>: View {
    let titulo: String
    var color: Color = Tema.fosforo
    @ViewBuilder var contenido: Contenido

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(titulo.uppercased())
                .font(Tema.mono(11, .bold))
                .tracking(2)
                .foregroundStyle(Tema.fondo)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(color)
            contenido
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(Rectangle().stroke(color.opacity(0.7), lineWidth: 1))
    }
}

/// Una fila «RÓTULO ........ valor».
struct Dato: View {
    let rotulo: String
    let valor: String
    var color: Color = Tema.fosforo

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            Text(rotulo.uppercased()).font(Tema.mono(12)).foregroundStyle(Tema.tenue)
            Spacer(minLength: 8)
            Text(valor).font(Tema.mono(14, .semibold)).foregroundStyle(color).multilineTextAlignment(.trailing)
        }
    }
}

/// Botón del muro: recuadro con texto en mayúsculas.
struct BotonMuro: ButtonStyle {
    var color: Color = Tema.fosforo
    var lleno = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(Tema.mono(14, .bold))
            .tracking(1)
            .textCase(.uppercase)
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .frame(minHeight: 40)
            .foregroundStyle(lleno ? Tema.fondo : color)
            .background(lleno ? color : (configuration.isPressed ? color.opacity(0.25) : Color.clear))
            .overlay(Rectangle().stroke(color, lineWidth: 1))
            .contentShape(Rectangle())
    }
}

/// La cabecera de toda hoja: título a la izquierda y un botón CERRAR visible a la derecha (además
/// del gesto de bajarla). Grande para el pulgar: 44 pt de alto.
struct CabeceraHoja: View {
    let titulo: String
    var subtitulo: String?
    var color: Color = Tema.fosforo
    let cerrar: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(titulo.uppercased()).font(Tema.mono(18, .heavy)).tracking(2).foregroundStyle(color).lineLimit(1).minimumScaleFactor(0.6)
                if let subtitulo { Text(subtitulo).font(Tema.mono(12)).foregroundStyle(Tema.tenue).lineLimit(1) }
            }
            Spacer(minLength: 8)
            Button(action: cerrar) {
                HStack(spacing: 6) {
                    Image(systemName: "xmark").font(.system(size: 15, weight: .heavy))
                    Text("CERRAR").font(Tema.mono(13, .bold))
                }
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
            }
            .buttonStyle(BotonMuro(color: color))
            .accessibilityLabel("Cerrar")
        }
        .padding(.horizontal, 12)
        .padding(.top, 14)
        .padding(.bottom, 8)
        .background(Tema.fondo)
        .overlay(alignment: .bottom) { Rectangle().fill(color.opacity(0.6)).frame(height: 1) }
    }
}

extension View {
    /// Una hoja con su cabecera y su botón de cerrar visible. Todas las hojas de la app van así.
    func hoja(_ titulo: String, subtitulo: String? = nil, color: Color = Tema.fosforo, cerrar: @escaping () -> Void) -> some View {
        VStack(spacing: 0) {
            CabeceraHoja(titulo: titulo, subtitulo: subtitulo, color: color, cerrar: cerrar)
            self.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
        .fondoMuro()
        .presentationDragIndicator(.visible)
    }
}

/// Barra horizontal de 0 a 1 (memoria, disco, señal de un satélite).
struct BarraFraccion: View {
    let fraccion: Double?
    var color: Color = Tema.fosforo
    var alto: CGFloat = 8

    var body: some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Rectangle().fill(Tema.rejilla)
                Rectangle().fill(color).frame(width: g.size.width * CGFloat(max(0, min(1, fraccion ?? 0))))
            }
        }
        .frame(height: alto)
    }
}

/// Una cifra grande con su rótulo arriba, como los datos del muro.
struct Cifra: View {
    let rotulo: String
    let valor: String
    var color: Color = Tema.fosforo
    var tamano: CGFloat = 26

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(rotulo.uppercased()).font(Tema.mono(11, .bold)).foregroundStyle(Tema.tenue).lineLimit(1)
            Text(valor).font(Tema.mono(tamano, .heavy)).foregroundStyle(color).lineLimit(1).minimumScaleFactor(0.5)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension View {
    /// Fondo negro de punta a punta, con la rejilla tenue del muro.
    func fondoMuro() -> some View {
        background(
            ZStack {
                Tema.fondo
                Canvas { ctx, tam in
                    var p = Path()
                    stride(from: 0, through: tam.width, by: 24).forEach { x in p.move(to: CGPoint(x: x, y: 0)); p.addLine(to: CGPoint(x: x, y: tam.height)) }
                    stride(from: 0, through: tam.height, by: 24).forEach { y in p.move(to: CGPoint(x: 0, y: y)); p.addLine(to: CGPoint(x: tam.width, y: y)) }
                    ctx.stroke(p, with: .color(Tema.rejilla.opacity(0.35)), lineWidth: 0.5)
                }
            }
            .ignoresSafeArea()
        )
    }
}

enum Formato {
    static func mhz(_ v: Double?) -> String {
        guard let v else { return "—" }
        return String(format: "%.4f", v)
    }

    static func hora(_ ts: Int64?) -> String {
        guard let ts else { return "—" }
        let f = DateFormatter()
        f.locale = Locale(identifier: "es_MX")
        f.dateFormat = Calendar.current.isDateInToday(Date(timeIntervalSince1970: TimeInterval(ts))) ? "HH:mm:ss" : "d MMM HH:mm"
        return f.string(from: Date(timeIntervalSince1970: TimeInterval(ts)))
    }

    /// «3 d 4 h», «2 h 05 min», «12 min», «40 s».
    static func duracion(_ s: Double?) -> String {
        guard let s, s.isFinite, s >= 0 else { return "—" }
        let n = Int(s)
        if n >= 86_400 { return "\(n / 86_400) d \((n % 86_400) / 3600) h" }
        if n >= 3600 { return String(format: "%d h %02d min", n / 3600, (n % 3600) / 60) }
        if n >= 60 { return "\(n / 60) min" }
        return "\(n) s"
    }

    /// N, NE, E, SE, S, SO, O, NO.
    static func puntoCardinal(_ grados: Double) -> String {
        let nombres = ["N", "NE", "E", "SE", "S", "SO", "O", "NO"]
        let i = Int(((grados.truncatingRemainder(dividingBy: 360) + 360).truncatingRemainder(dividingBy: 360) + 22.5) / 45) % 8
        return nombres[i]
    }

    /// El rectángulo del mapa que abarca estos puntos, con un margen.
    static func rectangulo(_ puntos: [CLLocationCoordinate2D]) -> MKMapRect {
        var r = MKMapRect.null
        for p in puntos {
            let m = MKMapPoint(p)
            r = r.union(MKMapRect(x: m.x, y: m.y, width: 0, height: 0))
        }
        let margen = max(r.width, r.height) * 0.25 + 2000
        return r.insetBy(dx: -margen, dy: -margen)
    }

    static func numero(_ v: Double?, _ formato: String, _ unidad: String = "") -> String {
        guard let v, v.isFinite else { return "SIN DATO" }
        return String(format: formato, v) + (unidad.isEmpty ? "" : " " + unidad)
    }

    static func hace(_ ts: Int64?) -> String {
        guard let ts else { return "—" }
        let s = Int(Date().timeIntervalSince1970) - Int(ts)
        if s < 60 { return "hace \(max(0, s)) s" }
        if s < 3600 { return "hace \(s / 60) min" }
        if s < 86400 { return "hace \(s / 3600) h" }
        return "hace \(s / 86400) d"
    }
}
