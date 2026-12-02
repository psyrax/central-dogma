import Foundation

// Lo que mandan `GET /api/v1/sistema` y `GET /api/v1/gps` (ampliación 2), y el detalle completo
// de un avión. Igual que en `Modelos.swift`: todo es opcional y cada campo se decodifica por su
// lado, para que un campo nuevo o con otra forma no tumbe la pantalla.

// MARK: - Sistema

public struct EstadoSistema: Decodable, Sendable {
    public var ahora: Int64?
    public var corriendo: Bool?
    public var equipo: EquipoSistema?
    public var escaner: EscanerSistema?
    public var errorEscaner: String?
    enum CodingKeys: String, CodingKey { case ahora, corriendo, equipo, escaner; case errorEscaner = "error_escaner" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        ahora = c.suave(Int64.self, .ahora)
        corriendo = c.suave(Bool.self, .corriendo)
        equipo = c.suave(EquipoSistema.self, .equipo)
        escaner = c.suave(EscanerSistema.self, .escaner)
        errorEscaner = c.suave(String.self, .errorEscaner)
    }
}

/// El equipo, leído por `dogma-web` en la misma máquina. `nil` = «sin dato» (nunca inventado).
public struct EquipoSistema: Decodable, Equatable, Sendable {
    public var temperaturaC: Double?
    public var consumoW: Double?
    public var carga: Double?
    public var cargas: [Double]?
    public var memoriaUsadaMb: Double?
    public var memoriaTotalMb: Double?
    public var discoLibreGb: Double?
    public var discoTotalGb: Double?
    public var encendidoS: Double?
    public var ventiladorRpm: Double?
    public var ventiladorPct: Double?
    public var hayVentilador: Bool?
    public var cpuMhz: Double?
    public var nucleos: Int?

    enum CodingKeys: String, CodingKey {
        case carga, cargas, nucleos
        case temperaturaC = "temperatura_c"
        case consumoW = "consumo_w"
        case memoriaUsadaMb = "memoria_usada_mb"
        case memoriaTotalMb = "memoria_total_mb"
        case discoLibreGb = "disco_libre_gb"
        case discoTotalGb = "disco_total_gb"
        case encendidoS = "encendido_s"
        case ventiladorRpm = "ventilador_rpm"
        case ventiladorPct = "ventilador_pct"
        case hayVentilador = "hay_ventilador"
        case cpuMhz = "cpu_mhz"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        temperaturaC = c.suave(Double.self, .temperaturaC)
        consumoW = c.suave(Double.self, .consumoW)
        carga = c.suave(Double.self, .carga)
        cargas = c.suave([Double].self, .cargas)
        memoriaUsadaMb = c.suave(Double.self, .memoriaUsadaMb)
        memoriaTotalMb = c.suave(Double.self, .memoriaTotalMb)
        discoLibreGb = c.suave(Double.self, .discoLibreGb)
        discoTotalGb = c.suave(Double.self, .discoTotalGb)
        encendidoS = c.suave(Double.self, .encendidoS)
        ventiladorRpm = c.suave(Double.self, .ventiladorRpm)
        ventiladorPct = c.suave(Double.self, .ventiladorPct)
        hayVentilador = c.suave(Bool.self, .hayVentilador)
        cpuMhz = c.suave(Double.self, .cpuMhz)
        nucleos = c.suave(Int.self, .nucleos)
    }

    /// La carga de 1 min: la de `/proc/loadavg` o la primera de las tres.
    public var carga1: Double? { carga ?? cargas?.first }
    /// Fracción de memoria usada (0…1).
    public var memoriaFraccion: Double? {
        guard let u = memoriaUsadaMb, let t = memoriaTotalMb, t > 0 else { return nil }
        return u / t
    }
    /// Fracción de disco ocupado (0…1).
    public var discoFraccion: Double? {
        guard let l = discoLibreGb, let t = discoTotalGb, t > 0 else { return nil }
        return max(0, min(1, (t - l) / t))
    }
    /// 75 °C o más: el muro lo pinta en rojo.
    public var caliente: Bool { (temperaturaC ?? 0) >= 75 }
}

/// Lo del escáner (la orden `sistema` del control): radio, sondas, turnos, grabaciones y avisos.
public struct EscanerSistema: Decodable, Sendable {
    public var fase: String?
    public var fuente: String?
    public var dogmaEncendidoS: Double?
    public var vuelta: Int?
    public var radio: RadioDetalle?
    public var sondas: [SondaSistema]?
    public var turnos: [TurnoSistema]?
    public var grabaciones: GrabacionesSistema?
    public var posicionesEnBase: Int?
    public var avisos: [AvisoSistema]?

    enum CodingKeys: String, CodingKey {
        case fase, fuente, vuelta, radio, sondas, turnos, grabaciones, avisos
        case dogmaEncendidoS = "dogma_encendido_s"
        case posicionesEnBase = "posiciones_en_base"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        fase = c.suave(String.self, .fase)
        fuente = c.suave(String.self, .fuente)
        dogmaEncendidoS = c.suave(Double.self, .dogmaEncendidoS)
        vuelta = c.suave(Int.self, .vuelta)
        radio = c.suave(RadioDetalle.self, .radio)
        sondas = c.suave([SondaSistema].self, .sondas)
        turnos = c.suave([TurnoSistema].self, .turnos)
        grabaciones = c.suave(GrabacionesSistema.self, .grabaciones)
        posicionesEnBase = c.suave(Int.self, .posicionesEnBase)
        avisos = c.suave([AvisoSistema].self, .avisos)
    }
}

/// El radio y su escala de recuperación (`src/recuperar.rs`).
public struct RadioDetalle: Decodable, Equatable, Sendable {
    public var estado: String?
    public var nota: String?
    public var usbId: String?
    public var enBus: Bool?
    public var peldano: Int?
    public var sintoma: String?
    public var fallosSeguidos: Int?
    public var esperaS: Double?
    public var instruccion: String?
    public var reiniciosUsbHora: Int?
    public var topeReiniciosUsbHora: Int?
    public var caidasSesion: Int?
    public var recuperacionesSesion: Int?
    public var ultimaCaidaDuroS: Double?
    public var caidasEnBase: Int?
    /// Los turnos que se suspendieron por las caídas del radio.
    public var turnosSuspendidos: [String]?

    enum CodingKeys: String, CodingKey {
        case estado, nota, peldano, sintoma, instruccion
        case usbId = "usb_id"
        case enBus = "en_bus"
        case fallosSeguidos = "fallos_seguidos"
        case esperaS = "espera_s"
        case reiniciosUsbHora = "reinicios_usb_hora"
        case topeReiniciosUsbHora = "tope_reinicios_usb_hora"
        case caidasSesion = "caidas_sesion"
        case recuperacionesSesion = "recuperaciones_sesion"
        case ultimaCaidaDuroS = "ultima_caida_duro_s"
        case caidasEnBase = "caidas_en_base"
        case turnosSuspendidos = "turnos_suspendidos"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        estado = c.suave(String.self, .estado)
        nota = c.suave(String.self, .nota)
        usbId = c.suave(String.self, .usbId)
        enBus = c.suave(Bool.self, .enBus)
        peldano = c.suave(Int.self, .peldano)
        sintoma = c.suave(String.self, .sintoma)
        fallosSeguidos = c.suave(Int.self, .fallosSeguidos)
        esperaS = c.suave(Double.self, .esperaS)
        instruccion = c.suave(String.self, .instruccion)
        reiniciosUsbHora = c.suave(Int.self, .reiniciosUsbHora)
        topeReiniciosUsbHora = c.suave(Int.self, .topeReiniciosUsbHora)
        caidasSesion = c.suave(Int.self, .caidasSesion)
        recuperacionesSesion = c.suave(Int.self, .recuperacionesSesion)
        ultimaCaidaDuroS = c.suave(Double.self, .ultimaCaidaDuroS)
        caidasEnBase = c.suave(Int.self, .caidasEnBase)
        turnosSuspendidos = c.suave([String].self, .turnosSuspendidos)
    }

    public var caido: Bool { estado == "caido" }
    public var aplica: Bool { estado != "no aplica" }
}

public struct SondaSistema: Decodable, Equatable, Hashable, Sendable {
    public var nombre: String?
    public var titulo: String?
    public var protocolo: String?
    public var corriendo: Bool?
    public var caidas: Int?
    public var emisores: Int?
    public var nuevos: Int?
}

public struct TurnoSistema: Decodable, Equatable, Hashable, Sendable {
    public var nombre: String?
    public var titulo: String?
    public var protocolo: String?
    public var activo: Bool?
    public var corridas: Int?
    public var ultima: Int64?
    public var mensajes: Int?
    public var problema: String?
}

public struct GrabacionesSistema: Decodable, Equatable, Sendable {
    public var grabar: Bool?
    public var segmentos: Int?
    public var bytes: Double?
    public var topeMb: Double?
    enum CodingKeys: String, CodingKey { case grabar, segmentos, bytes; case topeMb = "tope_mb" }
}

/// Un aviso del muro. Lo escribe el programa, pero puede citar lo captado (una alerta SAME): dato.
public struct AvisoSistema: Decodable, Equatable, Hashable, Sendable {
    public var ts: Int64?
    public var texto: String?
}

/// Una muestra para la gráfica corta de SISTEMA (la junta la app mientras mira).
public struct MuestraSistema: Equatable, Sendable {
    public var cuando: Date
    public var temperaturaC: Double?
    public var carga: Double?
    public var memoriaPct: Double?
    public init(cuando: Date, equipo: EquipoSistema) {
        self.cuando = cuando
        temperaturaC = equipo.temperaturaC
        carga = equipo.carga1
        memoriaPct = equipo.memoriaFraccion.map { $0 * 100 }
    }
}

/// La historia corta: las muestras de los últimos `ventana` segundos, como mucho `tope`.
public struct HistoriaSistema: Sendable {
    public private(set) var muestras: [MuestraSistema] = []
    public let ventana: TimeInterval
    public let tope: Int
    public init(ventana: TimeInterval = 15 * 60, tope: Int = 400) {
        self.ventana = ventana
        self.tope = tope
    }
    public mutating func agregar(_ m: MuestraSistema) {
        // Dos lecturas en el mismo segundo no aportan nada (el deck guarda el equipo 10 s).
        if let u = muestras.last, m.cuando.timeIntervalSince(u.cuando) < 1 { return }
        muestras.append(m)
        let corte = m.cuando.addingTimeInterval(-ventana)
        muestras.removeAll { $0.cuando < corte }
        if muestras.count > tope { muestras.removeFirst(muestras.count - tope) }
    }
}

// MARK: - GPS

public struct EstadoGps: Decodable, Sendable {
    public var haySondas: Bool?
    public var sonda: SondaGps?
    public var fix: FixGps?
    public var hablando: Bool?
    public var tramas: Int?
    public var erroresDeSuma: Int?
    public var tramasPorS: Double?
    public var ultimaTramaHaceS: Double?
    public var tipoFix: String?
    public var aLaVista: Int?
    public var enUso: Int?
    public var porConstelacion: [ConstelacionGps]?
    public var satelites: [SateliteGps]?
    public var pdop: Double?
    public var hdop: Double?
    public var vdop: Double?
    public var horaUtc: String?
    public var fecha: String?
    public var fechaCreible: Bool?
    public var modelo: String?
    public var firmware: String?
    public var puerto: String?
    public var pps: String?
    public var diagnostico: DiagnosticoGps?
    public var crudas: [TramaCruda]?

    enum CodingKeys: String, CodingKey {
        case sonda, fix, hablando, tramas, satelites, pdop, hdop, vdop, fecha, modelo, firmware, puerto, pps, diagnostico, crudas
        case haySondas = "hay_sondas"
        case erroresDeSuma = "errores_de_suma"
        case tramasPorS = "tramas_por_s"
        case ultimaTramaHaceS = "ultima_trama_hace_s"
        case tipoFix = "tipo_fix"
        case aLaVista = "a_la_vista"
        case enUso = "en_uso"
        case porConstelacion = "por_constelacion"
        case horaUtc = "hora_utc"
        case fechaCreible = "fecha_creible"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        haySondas = c.suave(Bool.self, .haySondas)
        sonda = c.suave(SondaGps.self, .sonda)
        fix = c.suave(FixGps.self, .fix)
        hablando = c.suave(Bool.self, .hablando)
        tramas = c.suave(Int.self, .tramas)
        erroresDeSuma = c.suave(Int.self, .erroresDeSuma)
        tramasPorS = c.suave(Double.self, .tramasPorS)
        ultimaTramaHaceS = c.suave(Double.self, .ultimaTramaHaceS)
        tipoFix = c.suave(String.self, .tipoFix)
        aLaVista = c.suave(Int.self, .aLaVista)
        enUso = c.suave(Int.self, .enUso)
        porConstelacion = c.suave([ConstelacionGps].self, .porConstelacion)
        satelites = c.suave([SateliteGps].self, .satelites)
        pdop = c.suave(Double.self, .pdop)
        hdop = c.suave(Double.self, .hdop)
        vdop = c.suave(Double.self, .vdop)
        horaUtc = c.suave(String.self, .horaUtc)
        fecha = c.suave(String.self, .fecha)
        fechaCreible = c.suave(Bool.self, .fechaCreible)
        modelo = c.suave(String.self, .modelo)
        firmware = c.suave(String.self, .firmware)
        puerto = c.suave(String.self, .puerto)
        pps = c.suave(String.self, .pps)
        diagnostico = c.suave(DiagnosticoGps.self, .diagnostico)
        crudas = c.suave([TramaCruda].self, .crudas)
    }

    /// Hay posición vigente.
    public var conFix: Bool { fix != nil }
    /// Los satélites con posición en el cielo (para el dibujo polar).
    public var enElCielo: [SateliteGps] { (satelites ?? []).filter { $0.elevacion != nil && $0.azimut != nil } }
}

public struct SondaGps: Decodable, Equatable, Sendable {
    public var nombre: String?
    public var titulo: String?
    public var corriendo: Bool?
    public var caidas: Int?
}

public struct FixGps: Decodable, Equatable, Sendable {
    public var lat: Double
    public var lon: Double
    public var altM: Double?
    public var satelites: Int?
    public var hdop: Double?
    enum CodingKeys: String, CodingKey { case lat, lon, satelites, hdop; case altM = "alt_m" }
}

public struct ConstelacionGps: Decodable, Equatable, Hashable, Sendable {
    public var constelacion: String
    public var aLaVista: Int?
    public var conSenal: Int?
    public var enUso: Int?
    enum CodingKeys: String, CodingKey { case constelacion; case aLaVista = "a_la_vista"; case conSenal = "con_senal"; case enUso = "en_uso" }
}

public struct SateliteGps: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var constelacion: String
    public var numero: Int
    public var elevacion: Int?
    public var azimut: Int?
    public var senalDb: Int?
    public var enUso: Bool?
    public var id: String { "\(constelacion)-\(numero)" }
    enum CodingKeys: String, CodingKey { case constelacion, numero, elevacion, azimut; case senalDb = "senal_db"; case enUso = "en_uso" }
}

public struct DiagnosticoGps: Decodable, Equatable, Sendable {
    public var texto: String?
    /// bien | aviso | falla
    public var gravedad: String?
}

/// Una línea tal cual llegó del puerto del receptor propio (ya limpia y acotada en el deck).
public struct TramaCruda: Decodable, Equatable, Hashable, Sendable {
    public var linea: String
    public var bien: Bool?
}

// MARK: - Sitios de rastreo

/// Los mismos enlaces que la web (`ENLACES` en `src/web/app.js`): direcciones https fijas a las que
/// solo se les pega la ICAO o el indicativo después de comprobarlos. Los abre Safari; el deck no
/// les pide nada, pero el sitio ve la IP del teléfono y qué avión se busca.
public enum Rastreo {
    public struct Enlace: Equatable, Hashable, Sendable, Identifiable {
        public var sitio: String
        public var url: URL
        public var id: String { sitio }
    }

    public static func enlaces(icao: String, indicativo: String?) -> [Enlace] {
        let hex = icaoLimpia(icao)?.lowercased()
        let vuelo = indicativo.flatMap(indicativoLimpio)
        var l: [Enlace] = []
        func agregar(_ sitio: String, _ texto: String) {
            if let u = URL(string: texto) { l.append(Enlace(sitio: sitio, url: u)) }
        }
        if let hex {
            agregar("ADS-B Exchange", "https://globe.adsbexchange.com/?icao=\(hex)")
            agregar("airplanes.live", "https://globe.airplanes.live/?icao=\(hex)")
            agregar("adsb.lol", "https://adsb.lol/?icao=\(hex)")
            agregar("FlightAware", "https://www.flightaware.com/live/modes/\(hex)/redirect")
        }
        if let vuelo {
            agregar("FlightAware · vuelo", "https://www.flightaware.com/live/flight/\(vuelo)")
            agregar("Flightradar24 · vuelo", "https://www.flightradar24.com/\(vuelo)")
        }
        return l
    }

    /// Seis dígitos hex (como `ICAO` en la web).
    public static func icaoLimpia(_ t: String) -> String? {
        let u = t.uppercased()
        return u.count == 6 && u.allSatisfy({ $0.isHexDigit && $0.isASCII }) ? u : nil
    }

    /// Letras y dígitos, de 2 a 8, sin espacios (como `INDICATIVO_LIMPIO` en la web).
    public static func indicativoLimpio(_ t: String) -> String? {
        let x = t.trimmingCharacters(in: .whitespaces)
        guard (2...8).contains(x.count), x.allSatisfy({ ($0.isUppercase || $0.isNumber) && $0.isASCII }) else { return nil }
        return x
    }
}

// MARK: - Unidades

/// Las cifras de aviación con su valor métrico al lado. Es la única función de la app que
/// convierte, y sigue el mismo criterio que `src/unidades.rs` del deck (una prueba compara las dos
/// salidas con un JSON real del deck): «7 500 ft · 2.3 km» (bajo 1 km en metros: «900 ft · 274 m»),
/// «453 kt · 838 km/h», «+1 280 ft/min · +6.5 m/s», «51.2 km · 27.6 NM». Miles con espacio;
/// redondeo al más cercano, las mitades lejos de cero.
public enum Unidades {
    public enum Magnitud: Sendable { case altitud, velocidad, vertical, distancia }

    public static func texto(_ m: Magnitud, _ valor: Double?) -> String? {
        guard let x = valor, x.isFinite else { return nil }
        switch m {
        case .altitud: return "\(miles(x.rounded())) ft · \(metrosOKm(x * 0.3048))"
        case .velocidad: return "\(miles(x.rounded())) kt · \(miles((x * 1.852).rounded())) km/h"
        case .vertical:
            let p = x.rounded()
            return "\(p > 0 ? "+" : "")\(miles(p)) ft/min · \(conSigno(x * 0.3048 / 60)) m/s"
        case .distancia: return "\(decima(x)) km · \(decima(x / 1.852)) NM"
        }
    }

    /// 31000 → «31 000»; -1500 → «-1 500».
    public static func miles(_ x: Double) -> String {
        let n = Int64(x)
        let digitos = String(n.magnitude)
        var s = n < 0 ? "-" : ""
        for (i, c) in digitos.enumerated() {
            if i > 0 && (digitos.count - i) % 3 == 0 { s.append(" ") }
            s.append(c)
        }
        return s
    }

    static func redondeaDecima(_ x: Double) -> Double { (x * 10).rounded() / 10 }

    static func decima(_ x: Double) -> String { String(format: "%.1f", redondeaDecima(x)) }

    static func conSigno(_ x: Double) -> String {
        let d = redondeaDecima(x)
        if d == 0 { return "0.0" }
        return (d > 0 ? "+" : "-") + String(format: "%.1f", abs(d))
    }

    static func metrosOKm(_ metros: Double) -> String {
        let m = metros.rounded()
        if abs(m) < 1000 { return "\(Int64(m)) m" }
        return "\(decima(metros / 1000)) km"
    }
}

// MARK: - Ficha del vuelo (tercero)

/// Sin caracteres de control y con tope: lo de la ficha lo escribió un tercero.
func ajeno(_ t: String, _ tope: Int = 64) -> String {
    String(String(t.unicodeScalars.map { CharacterSet.controlCharacters.contains($0) ? " " : Character($0) }).prefix(tope))
}

/// Lo que adsbdb.com (un tercero) sabe de un avión, tal como lo guardó `dogma-web
/// --datos-de-vuelos`. La app no le pregunta a nadie: lo trae el deck en `ficha`. Todo es dato
/// ajeno: se pinta como texto y se vuelve a limpiar aquí.
public struct FichaVuelo: Decodable, Equatable, Hashable, Sendable {
    /// `ok`, `pendiente`, `apagada`, `ocupado`, `tope`, `descanso`, `fallo`, `sin_curl`.
    public var estado: String?
    public var mensaje: String?
    public var fuente: String?
    public var advertencia: String?
    public var aeronave: AeronaveFicha?
    public var aeronaveConsultada: Bool?
    public var ruta: RutaFicha?
    public var rutaConsultada: Bool?
    public var rutaCorta: String?
    enum CodingKeys: String, CodingKey {
        case estado, mensaje, fuente, advertencia, aeronave, ruta
        case aeronaveConsultada = "aeronave_consultada"
        case rutaConsultada = "ruta_consultada"
        case rutaCorta = "ruta_corta"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        estado = c.suave(String.self, .estado).map { ajeno($0, 16) }
        mensaje = c.suave(String.self, .mensaje).map { ajeno($0, 300) }
        fuente = c.suave(String.self, .fuente).map { ajeno($0) }
        advertencia = c.suave(String.self, .advertencia).map { ajeno($0, 300) }
        aeronave = c.suave(AeronaveFicha.self, .aeronave)
        aeronaveConsultada = c.suave(Bool.self, .aeronaveConsultada)
        ruta = c.suave(RutaFicha.self, .ruta)
        rutaConsultada = c.suave(Bool.self, .rutaConsultada)
        rutaCorta = c.suave(String.self, .rutaCorta).map { ajeno($0, 24) }
    }

    public var apagada: Bool { estado == "apagada" }
}

public struct AeronaveFicha: Decodable, Equatable, Hashable, Sendable {
    public var matricula: String?
    public var tipo: String?
    public var tipoIcao: String?
    public var fabricante: String?
    public var operador: String?
    public var pais: String?
    /// Solo si es https a airport-data.com (lo valida el deck y otra vez `fotoValida`).
    public var foto: URL?
    public var fotoMiniatura: URL?
    public var consultado: Int64?
    enum CodingKeys: String, CodingKey {
        case matricula, tipo, fabricante, operador, pais, foto, consultado
        case tipoIcao = "tipo_icao"
        case fotoMiniatura = "foto_miniatura"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        matricula = c.suave(String.self, .matricula).map { ajeno($0) }
        tipo = c.suave(String.self, .tipo).map { ajeno($0) }
        tipoIcao = c.suave(String.self, .tipoIcao).map { ajeno($0) }
        fabricante = c.suave(String.self, .fabricante).map { ajeno($0) }
        operador = c.suave(String.self, .operador).map { ajeno($0) }
        pais = c.suave(String.self, .pais).map { ajeno($0) }
        foto = c.suave(String.self, .foto).flatMap(AeronaveFicha.fotoValida)
        fotoMiniatura = c.suave(String.self, .fotoMiniatura).flatMap(AeronaveFicha.fotoValida)
        consultado = c.suave(Int64.self, .consultado)
    }

    /// Como `foto_valida` del deck: https, anfitrión airport-data.com (o un subdominio), ruta
    /// sencilla terminada en .jpg/.jpeg/.png, sin consulta ni `..`.
    public static func fotoValida(_ t: String) -> URL? {
        guard t.count <= 200, !t.contains(".."), let u = URLComponents(string: t), u.scheme == "https", let h = u.host?.lowercased(),
              h == "airport-data.com" || h.hasSuffix(".airport-data.com"), u.port == nil, u.user == nil, u.query == nil, u.fragment == nil,
              u.path.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "/._-".contains($0)) }),
              [".jpg", ".jpeg", ".png"].contains(where: { u.path.lowercased().hasSuffix($0) }) else { return nil }
        return u.url
    }

    /// «Fabricante 737-8 MAX (B38M)».
    public var tipoCompleto: String? {
        let t = [fabricante, tipo].compactMap { $0 }.joined(separator: " ")
        switch (t.isEmpty ? nil : t, tipoIcao) {
        case let (b?, i?): return "\(b) (\(i))"
        case let (b?, nil): return b
        case let (nil, i?): return i
        default: return nil
        }
    }
}

public struct RutaFicha: Decodable, Equatable, Hashable, Sendable {
    public var aerolinea: String?
    public var origen: AeropuertoFicha?
    public var destino: AeropuertoFicha?
    public var consultado: Int64?
    enum CodingKeys: String, CodingKey { case aerolinea, origen, destino, consultado }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        aerolinea = c.suave(String.self, .aerolinea).map { ajeno($0) }
        origen = c.suave(AeropuertoFicha.self, .origen)
        destino = c.suave(AeropuertoFicha.self, .destino)
        consultado = c.suave(Int64.self, .consultado)
    }
}

public struct AeropuertoFicha: Decodable, Equatable, Hashable, Sendable {
    public var icao: String?
    public var iata: String?
    public var nombre: String?
    public var ciudad: String?
    public var pais: String?
    enum CodingKeys: String, CodingKey { case icao, iata, nombre, ciudad, pais }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        icao = c.suave(String.self, .icao).map { ajeno($0) }
        iata = c.suave(String.self, .iata).map { ajeno($0) }
        nombre = c.suave(String.self, .nombre).map { ajeno($0) }
        ciudad = c.suave(String.self, .ciudad).map { ajeno($0) }
        pais = c.suave(String.self, .pais).map { ajeno($0) }
    }

    /// «Aeropuerto de Ejemplo, Ejemplo, País (EJA / EJAA)».
    public var descripcion: String {
        let lugar = [nombre, ciudad != nombre ? ciudad : nil, pais].compactMap { $0 }.joined(separator: ", ")
        let codigos = [iata, icao].compactMap { $0 }.joined(separator: " / ")
        return codigos.isEmpty ? lugar : "\(lugar) (\(codigos))"
    }
}

/// Un enlace a un sitio de rastreo como lo da el deck (`enlaces` de `avion`).
public struct EnlaceRastreo: Decodable, Equatable, Hashable, Sendable {
    public var sitio: String
    public var url: String
}
