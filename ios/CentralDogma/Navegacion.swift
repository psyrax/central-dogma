import DogmaKit
import SwiftUI

/// Las secciones de la app. Se eligen en el menú lateral (☰); ya no hay barra de pestañas abajo,
/// así abajo solo queda la barra de audio.
enum Seccion: String, CaseIterable, Hashable, Identifiable {
    case muro, dial, aviones, alertas, agente, sistema, gps, rds, conexion

    var id: String { rawValue }

    var titulo: String {
        switch self {
        case .muro: "MURO"
        case .dial: "DIAL"
        case .aviones: "AVIONES"
        case .alertas: "ALERTAS"
        case .agente: "AGENTE"
        case .sistema: "SISTEMA"
        case .gps: "GPS"
        case .rds: "RDS"
        case .conexion: "CONEXIÓN"
        }
    }

    var icono: String {
        switch self {
        case .muro: "square.grid.3x3"
        case .dial: "dial.medium"
        case .aviones: "airplane"
        case .alertas: "exclamationmark.triangle"
        case .agente: "terminal"
        case .sistema: "cpu"
        case .gps: "location.north.circle"
        case .rds: "dot.radiowaves.left.and.right"
        case .conexion: "key"
        }
    }

    @MainActor @ViewBuilder
    var vista: some View {
        switch self {
        case .muro: MuroView()
        case .dial: DialView()
        case .aviones: AvionesView()
        case .alertas: AlertasView()
        case .agente: AgenteView()
        case .sistema: SistemaView()
        case .gps: GpsView()
        case .rds: RdsView()
        case .conexion: ConexionView()
        }
    }
}

/// Para que una sección mande a otra (MURO → SISTEMA/GPS) sin pila de navegación.
struct IrASeccion {
    let accion: @MainActor (Seccion) -> Void
    @MainActor func callAsFunction(_ s: Seccion) { accion(s) }
}

private struct IrASeccionClave: EnvironmentKey {
    static let defaultValue = IrASeccion { _ in }
}

extension EnvironmentValues {
    var irASeccion: IrASeccion {
        get { self[IrASeccionClave.self] }
        set { self[IrASeccionClave.self] = newValue }
    }
}

/// El panel lateral: todas las secciones con un dato vivo de cada una, la activa marcada.
/// Se cierra con el botón CERRAR, tocando fuera o deslizándolo a la izquierda.
struct MenuLateral: View {
    @Environment(ModeloApp.self) private var modelo
    let seccion: Seccion
    let elegir: (Seccion) -> Void
    let cerrar: () -> Void
    @State private var arrastre: CGFloat = 0
    @State private var visible = false

    var body: some View {
        GeometryReader { g in
            let ancho = min(320, g.size.width * 0.84)
            ZStack(alignment: .leading) {
                Color.black.opacity(visible ? 0.65 : 0)
                    .ignoresSafeArea()
                    .contentShape(Rectangle())
                    .onTapGesture(perform: cerrar)
                    .accessibilityElement()
                    .accessibilityLabel("Cerrar el menú")
                    .accessibilityAddTraits(.isButton)
                    .accessibilityIdentifier("menu-fuera")
                panel
                    .frame(width: ancho)
                    .frame(maxHeight: .infinity)
                    .background(Tema.fondo.ignoresSafeArea())
                    .overlay(alignment: .trailing) { Rectangle().fill(Tema.fosforo).frame(width: 1).ignoresSafeArea() }
                    .offset(x: visible ? min(0, arrastre) : -ancho - 2)
                    // Simultáneo: si el dedo empieza sobre una fila o la lista, el desplazamiento
                    // vertical y el botón no se tragan el deslizar (pasaba en el Pro Max). Solo
                    // cuenta el arrastre más horizontal que vertical.
                    .simultaneousGesture(
                        DragGesture(minimumDistance: 12)
                            .onChanged { v in
                                if abs(v.translation.width) > abs(v.translation.height) { arrastre = v.translation.width }
                            }
                            .onEnded { v in
                                let horizontal = abs(v.translation.width) > abs(v.translation.height)
                                if horizontal, v.translation.width < -70 || v.predictedEndTranslation.width < -160 {
                                    cerrar()
                                } else {
                                    withAnimation(.easeOut(duration: 0.15)) { arrastre = 0 }
                                }
                            }
                    )
            }
        }
        .onAppear { withAnimation(.easeOut(duration: 0.18)) { visible = true } }
    }

    private var panel: some View {
        VStack(spacing: 0) {
            HStack {
                Text("SECCIONES").font(Tema.mono(13, .bold)).tracking(3).foregroundStyle(Tema.tenue)
                Spacer(minLength: 8)
                Button(action: cerrar) {
                    HStack(spacing: 6) {
                        Image(systemName: "xmark").font(.system(size: 15, weight: .heavy))
                        Text("CERRAR").font(Tema.mono(13, .bold))
                    }
                    .padding(.horizontal, 10)
                    .frame(minHeight: 44)
                }
                .buttonStyle(BotonMuro())
                .accessibilityLabel("Cerrar el menú")
                .accessibilityIdentifier("menu-cerrar")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .overlay(alignment: .bottom) { Rectangle().fill(Tema.fosforo.opacity(0.6)).frame(height: 1) }
            ScrollView {
                VStack(spacing: 6) {
                    ForEach(secciones) { s in
                        FilaMenu(seccion: s, detalle: detalle(s), activa: s == seccion) { elegir(s) }
                    }
                    Text("Solo recepción: esta app no transmite nada.")
                        .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 8)
                }
                .padding(12)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("menu-panel")
    }

    /// RDS solo aparece si la estación sintonizada lo manda (o si es la sección abierta).
    private var secciones: [Seccion] {
        Seccion.allCases.filter { $0 != .rds || modelo.estado?.rds != nil || seccion == .rds }
    }

    private func detalle(_ s: Seccion) -> (String, Color) {
        let e = modelo.estado
        switch s {
        case .muro:
            if e?.hayAlarma == true { return ("ALARMA", Tema.alarma) }
            return (e?.fase.map { $0.uppercased() } ?? "esperando al deck", Tema.tenue)
        case .dial:
            if e?.sintonizando == true { return ("SINTONIZANDO…", Tema.ambar) }
            if let d = e?.sintonizador { return ("\(Formato.mhz(d.mhz)) MHz", Tema.tenue) }
            return ("cerrado", Tema.tenue)
        case .aviones: return ("\(e?.aviones?.enSesion ?? 0) en sesión", Tema.tenue)
        case .alertas:
            switch e?.alerta?.estadoPedida ?? .ninguna {
            case .esperandoTurno: return ("esperando turno", Tema.ambar)
            case .escuchando: return ("escuchando", Tema.ambar)
            default: return ("boletines · escuchar ahora", Tema.tenue)
            }
        case .agente: return (e?.avisoAgente?.isEmpty == false ? "hay aviso" : "exploración e informes", e?.avisoAgente?.isEmpty == false ? Tema.ambar : Tema.tenue)
        case .sistema: return e?.radio?.caido == true ? ("RADIO CAÍDO", Tema.alarma) : ("equipo · radio · sondas", Tema.tenue)
        case .gps: return (e?.gps != nil ? "con posición" : "sin posición", Tema.tenue)
        case .rds: return (e?.rds?.psDelAire.map { "«\($0)»" } ?? "sin RDS", Tema.ambar)
        case .conexion: return (modelo.hayControl ? modelo.conexion.texto : "sin ficha · solo lectura", modelo.hayControl ? Tema.tenue : Tema.ambar)
        }
    }
}

private struct FilaMenu: View {
    let seccion: Seccion
    let detalle: (String, Color)
    let activa: Bool
    let tocar: () -> Void

    var body: some View {
        Button(action: tocar) {
            HStack(spacing: 10) {
                Image(systemName: seccion.icono)
                    .font(.system(size: 17, weight: .bold))
                    .frame(width: 26)
                VStack(alignment: .leading, spacing: 1) {
                    Text(seccion.titulo).font(Tema.mono(17, .heavy)).tracking(1)
                    Text(detalle.0).font(Tema.mono(11)).lineLimit(1)
                        .foregroundStyle(activa ? Tema.fondo.opacity(0.75) : detalle.1)
                }
                Spacer(minLength: 4)
                if activa { Image(systemName: "chevron.left").font(.system(size: 13, weight: .heavy)) }
            }
            .foregroundStyle(activa ? Tema.fondo : Tema.fosforo)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
            .background(activa ? Tema.fosforo : Color.clear)
            .overlay(Rectangle().stroke(Tema.fosforo.opacity(activa ? 1 : 0.5), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("menu-\(seccion.rawValue)")
        .accessibilityAddTraits(activa ? .isSelected : [])
    }
}

/// RDS: el de la estación sintonizada, solo, en grande.
struct RdsView: View {
    @Environment(ModeloApp.self) private var modelo

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                if let r = modelo.estado?.rds {
                    PanelRds(rds: r)
                    Text("El nombre y el texto los escribe la estación: es dato del aire y se muestra como texto.")
                        .font(Tema.mono(11)).foregroundStyle(Tema.tenue)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    Panel(titulo: "Sin RDS", color: Tema.tenue) {
                        Text("La señal que suena no manda RDS (solo las estaciones de FM comercial lo mandan).")
                            .font(Tema.mono(13)).foregroundStyle(Tema.tenue)
                    }
                }
                FinDeSeccion()
            }
            .padding(12)
        }
    }
}

/// La raya que cierra cada sección. Sirve a la vista (aquí termina) y a la prueba de UI, que
/// comprueba que, desplazada hasta el final, queda arriba de la barra de audio.
struct FinDeSeccion: View {
    var body: some View {
        Rectangle()
            .fill(Tema.rejilla)
            .frame(height: 1)
            .padding(.top, 4)
            .accessibilityElement()
            .accessibilityLabel("Fin de la sección")
            .accessibilityIdentifier("fin-seccion")
    }
}
