import DogmaKit
import Network
import SwiftUI

@main
struct CentralDogmaApp: App {
    @State private var modelo = ModeloApp()
    @Environment(\.scenePhase) private var fase
    @State private var red = VigiaDeRed()

    var body: some Scene {
        WindowGroup {
            RaizView()
                .environment(modelo)
                .preferredColorScheme(.dark)
                .tint(Tema.fosforo)
                .task {
                    modelo.arrancar()
                    red.alCambiar = { modelo.revivir() }
                    red.empezar()
                }
                .onChange(of: fase) { _, nueva in
                    if nueva == .active { modelo.revivir() }
                }
        }
    }
}

/// Cuando cambia la red (entra al wifi de casa), se vuelve a intentar lo que se había parado.
@MainActor
final class VigiaDeRed {
    private let monitor = NWPathMonitor()
    var alCambiar: (() -> Void)?
    private var anterior: NWPath.Status?

    func empezar() {
        monitor.pathUpdateHandler = { [weak self] camino in
            Task { @MainActor in
                guard let self else { return }
                if self.anterior != nil, camino.status == .satisfied, self.anterior != camino.status || camino.usesInterfaceType(.wifi) {
                    self.alCambiar?()
                }
                self.anterior = camino.status
            }
        }
        monitor.start(queue: DispatchQueue(label: "cc.psyrax.centraldogma.red"))
    }
}
