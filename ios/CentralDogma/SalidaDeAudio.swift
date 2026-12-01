import AVFoundation
import DogmaKit
import MediaPlayer
import UIKit

/// La sesión de audio del teléfono y la pantalla de bloqueo.
///
/// - Categoría `.playback`: suena con el interruptor de silencio puesto, en segundo plano y con
///   la pantalla bloqueada (`UIBackgroundModes: audio` en el Info.plist).
/// - Interrupciones (llamada, Siri) y cambios de salida (audífonos): se vuelve a sonar solo.
/// - Pantalla de bloqueo: título = frecuencia y nombre; play/pausa; adelante/atrás = memoria
///   siguiente/anterior cuando el sintonizador está abierto.
@MainActor
final class SalidaDeAudio {
    weak var modelo: ModeloApp?
    private var observadores: [NSObjectProtocol] = []
    private var comandosListos = false

    func activarSesion() throws {
        let s = AVAudioSession.sharedInstance()
        try s.setCategory(.playback, mode: .default, options: [])
        // Búfer de E/S corto: menos retardo de salida (el sistema da lo más cercano que pueda).
        try? s.setPreferredIOBufferDuration(0.01)
        try s.setActive(true)
        observar()
        prepararComandos()
    }

    func desactivarSesion() {
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func observar() {
        guard observadores.isEmpty else { return }
        let c = NotificationCenter.default
        observadores.append(c.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] n in
            let tipo = (n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init(rawValue:))
            MainActor.assumeIsolated {
                if tipo == .ended {
                    try? AVAudioSession.sharedInstance().setActive(true)
                    self?.modelo?.reanudarSalida()
                }
            }
        })
        observadores.append(c.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] n in
            let razon = (n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init(rawValue:))
            MainActor.assumeIsolated {
                // Se desconectaron los audífonos: se calla (lo de siempre en iOS), no sale por la bocina.
                if razon == .oldDeviceUnavailable {
                    self?.modelo?.detenerEscucha()
                } else {
                    self?.modelo?.reanudarSalida()
                }
            }
        })
        observadores.append(c.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let m = self?.modelo, m.escuchando else { return }
                m.detenerEscucha()
                m.iniciarEscucha()
            }
        })
        observadores.append(c.addObserver(forName: .AVAudioEngineConfigurationChange, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.modelo?.reanudarSalida() }
        })
    }

    private func prepararComandos() {
        guard !comandosListos else { return }
        comandosListos = true
        let cc = MPRemoteCommandCenter.shared()
        cc.playCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.modelo?.iniciarEscucha() }
            return .success
        }
        cc.pauseCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.modelo?.detenerEscucha() }
            return .success
        }
        cc.togglePlayPauseCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.modelo?.alternarEscucha() }
            return .success
        }
        cc.nextTrackCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.memoria("siguiente") ?? .commandFailed }
        }
        cc.previousTrackCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.memoria("anterior") ?? .commandFailed }
        }
        cc.stopCommand.addTarget { [weak self] _ in
            MainActor.assumeIsolated { self?.modelo?.detenerEscucha() }
            return .success
        }
    }

    private func memoria(_ accion: String) -> MPRemoteCommandHandlerStatus {
        guard let m = modelo, m.estado?.sintonizador != nil, m.hayControl else { return .commandFailed }
        Task { await m.ordenar("memoria", ["accion": .texto(accion)]) }
        return .success
    }

    /// Título = frecuencia y nombre de lo que suena; se llama cuando cambia el estado.
    func actualizarPantallaDeBloqueo() {
        guard let m = modelo else { return }
        let centro = MPNowPlayingInfoCenter.default()
        guard m.escuchando else {
            centro.nowPlayingInfo = nil
            centro.playbackState = .stopped
            return
        }
        let titulo: String
        let detalle: String
        if let s = m.estado?.queSuena {
            titulo = "\(Formato.mhz(s.mhz)) MHz"
            detalle = s.nombre ?? (m.estado?.sintonizador != nil ? "Sintonizador" : "Señal fija")
        } else {
            titulo = "Sin señal fija"
            detalle = m.estado?.fase.map { "deck: \($0)" } ?? "central-dogma"
        }
        let estadoAudio: String = {
            switch m.escucha.enlace {
            case .enVivo:
                if m.estado?.sintonizando == true { return "sintonizando…" }
                return m.escucha.callado ? "callado" : "en vivo"
            case .reintentando: return "se cortó, reconectando"
            case .conectando: return "conectando"
            case .parado: return "detenido"
            case .apagado: return "apagado"
            }
        }()
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: titulo,
            MPMediaItemPropertyArtist: detalle,
            MPMediaItemPropertyAlbumTitle: "central-dogma · \(estadoAudio)",
            MPNowPlayingInfoPropertyIsLiveStream: true,
            MPNowPlayingInfoPropertyPlaybackRate: 1.0,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
        ]
        info[MPMediaItemPropertyArtwork] = SalidaDeAudio.portada
        centro.nowPlayingInfo = info
        centro.playbackState = .playing
        let cc = MPRemoteCommandCenter.shared()
        let conDial = m.estado?.sintonizador != nil
        cc.nextTrackCommand.isEnabled = conDial
        cc.previousTrackCommand.isEnabled = conDial
    }

    /// Portada de la pantalla de bloqueo: el rombo del muro en fósforo sobre negro.
    static let portada: MPMediaItemArtwork = {
        let lado: CGFloat = 300
        let imagen = UIGraphicsImageRenderer(size: CGSize(width: lado, height: lado)).image { ctx in
            UIColor.black.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: lado, height: lado))
            let verde = UIColor(red: 0.22, green: 1.0, blue: 0.42, alpha: 1)
            verde.setStroke()
            let p = UIBezierPath()
            p.move(to: CGPoint(x: lado / 2, y: 40))
            p.addLine(to: CGPoint(x: lado - 40, y: lado / 2))
            p.addLine(to: CGPoint(x: lado / 2, y: lado - 40))
            p.addLine(to: CGPoint(x: 40, y: lado / 2))
            p.close()
            p.lineWidth = 6
            p.stroke()
            let texto = "DOGMA" as NSString
            let atributos: [NSAttributedString.Key: Any] = [.font: UIFont.monospacedSystemFont(ofSize: 40, weight: .bold), .foregroundColor: verde]
            let t = texto.size(withAttributes: atributos)
            texto.draw(at: CGPoint(x: (lado - t.width) / 2, y: (lado - t.height) / 2), withAttributes: atributos)
        }
        return MPMediaItemArtwork(boundsSize: imagen.size) { _ in imagen }
    }()
}
