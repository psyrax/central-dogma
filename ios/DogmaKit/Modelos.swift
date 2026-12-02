import Foundation

// Lo que manda el deck, tal como lo manda (`src/control.rs`, `src/web.rs`). Todo es opcional:
// un campo que falte o que el deck agregue después no rompe la app. Los nombres de los campos
// son los del JSON (`snake_case` → `camelCase` con `convertFromSnakeCase` no se usa: se
// declaran las `CodingKeys` donde hace falta, para que se vea qué viene de dónde).
//
// Lo que se captó del aire (indicativos, texto de boletines, RDS) es dato: se pinta como texto y
// nunca se interpreta como orden.

/// El estado del escáner: una línea del flujo SSE, o `escaner` dentro de `GET /api/v1/estado`.
public struct EstadoEscaner: Decodable, Equatable, Sendable {
    public var fase: String?
    public var fuente: String?
    public var vuelta: Int?
    public var plan: String?
    public var frecuenciaMhz: Double?
    public var contactosVistos: Int?
    public var contactosNuevos: Int?
    public var senalFija: SenalFija?
    public var audio: AudioDeck?
    public var gps: Posicion?
    public var radio: Radio?
    public var alerta: Alerta?
    public var aviones: AvionesSesion?
    public var seleccion: Seleccion?
    public var sintonizador: Sintonizador?
    public var avisoAgente: String?
    public var bitacora: [EntradaBitacora]?
    public var mascota: Mascota?
    public var seguir: Seguir?
    public var ultimosContactos: [ContactoReciente]?
    /// El RDS de la estación de FM en la que está el receptor (nombre, tipo, texto). Dato del aire.
    public var rds: Rds?

    enum CodingKeys: String, CodingKey {
        case fase, fuente, vuelta, plan, audio, gps, radio, alerta, aviones, seleccion, sintonizador, bitacora, mascota, seguir, rds
        case frecuenciaMhz = "frecuencia_mhz"
        case contactosVistos = "contactos_vistos"
        case contactosNuevos = "contactos_nuevos"
        case senalFija = "senal_fija"
        case avisoAgente = "aviso_agente"
        case ultimosContactos = "ultimos_contactos"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        // Cada campo por su lado: si uno cambia de forma, los demás siguen.
        fase = c.suave(String.self, .fase)
        fuente = c.suave(String.self, .fuente)
        vuelta = c.suave(Int.self, .vuelta)
        plan = c.suave(String.self, .plan)
        frecuenciaMhz = c.suave(Double.self, .frecuenciaMhz)
        contactosVistos = c.suave(Int.self, .contactosVistos)
        contactosNuevos = c.suave(Int.self, .contactosNuevos)
        senalFija = c.suave(SenalFija.self, .senalFija)
        audio = c.suave(AudioDeck.self, .audio)
        gps = c.suave(Posicion.self, .gps)
        radio = c.suave(Radio.self, .radio)
        alerta = c.suave(Alerta.self, .alerta)
        aviones = c.suave(AvionesSesion.self, .aviones)
        seleccion = c.suave(Seleccion.self, .seleccion)
        sintonizador = c.suave(Sintonizador.self, .sintonizador)
        avisoAgente = c.suave(String.self, .avisoAgente)
        bitacora = c.suave([EntradaBitacora].self, .bitacora)
        mascota = c.suave(Mascota.self, .mascota)
        seguir = c.suave(Seguir.self, .seguir)
        ultimosContactos = c.suave([ContactoReciente].self, .ultimosContactos)
        rds = c.suave(Rds.self, .rds)
    }

    /// La señal que suena: la fija o la del sintonizador. `nil` = barriendo (el audio es silencio).
    public var queSuena: (mhz: Double, nombre: String?)? {
        if let s = sintonizador { return (s.mhz, senalFija?.nombre) }
        if let f = senalFija { return (f.mhz, f.nombre) }
        return nil
    }

    /// Se pidió fijar o sintonizar, pero el receptor sigue en el plan o turno en curso (en la Pi
    /// real llegó a tardar 45 s; un turno de alerta puede durar hasta 120 s). Mientras, el audio
    /// llega como silencio: no está roto.
    public var sintonizando: Bool {
        guard senalFija != nil || sintonizador != nil else { return false }
        return !(fase ?? "").hasPrefix("señal fija")
    }

    /// Hay alarma: un canal de alerta abierto o un encabezado SAME recién oído que no es prueba.
    public var hayAlarma: Bool {
        guard let a = alerta else { return false }
        if a.canalAbiertoMhz != nil { return true }
        return false
    }
}

extension KeyedDecodingContainer {
    /// Decodifica si está y tiene la forma esperada; si no, `nil` (sin tirar el resto).
    func suave<T: Decodable>(_ tipo: T.Type, _ clave: Key) -> T? {
        (try? decodeIfPresent(T.self, forKey: clave)) ?? nil
    }
}

/// El RDS de una estación de FM (`rds` en `estado`, `vivo` y `estaciones` en `GET /api/v1/rds`).
/// Lo que termina en `DelAire` lo escribió la estación: se muestra como texto, nunca se obedece.
public struct Rds: Decodable, Equatable, Hashable, Sendable {
    public var mhz: Double?
    public var pi: String?
    public var psDelAire: String?
    public var pty: Int?
    public var ptyNombre: String?
    public var rtDelAire: String?
    /// `false` = el texto todavía va a medias.
    public var rtCompleto: Bool?
    public var ct: String?
    public var afMhz: [Double]?
    public var calidad: Double?
    public var desde: Int?
    public var ultima: Int?
    public var ultimaVez: Int?

    enum CodingKeys: String, CodingKey {
        case mhz, pi, pty, ct, calidad, desde, ultima
        case psDelAire = "ps_del_aire"
        case ptyNombre = "pty_nombre"
        case rtDelAire = "rt_del_aire"
        case rtCompleto = "rt_completo"
        case afMhz = "af_mhz"
        case ultimaVez = "ultima_vez"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        mhz = c.suave(Double.self, .mhz)
        pi = c.suave(String.self, .pi)
        psDelAire = c.suave(String.self, .psDelAire).map(Rds.limpio)
        pty = c.suave(Int.self, .pty)
        ptyNombre = c.suave(String.self, .ptyNombre)
        rtDelAire = c.suave(String.self, .rtDelAire).map(Rds.limpio)
        rtCompleto = c.suave(Bool.self, .rtCompleto)
        ct = c.suave(String.self, .ct)
        afMhz = c.suave([Double].self, .afMhz)
        calidad = c.suave(Double.self, .calidad)
        desde = c.suave(Int.self, .desde)
        ultima = c.suave(Int.self, .ultima)
        ultimaVez = c.suave(Int.self, .ultimaVez)
    }

    /// Sin caracteres de control y con el tope de la norma (64): el deck ya lo manda así, pero
    /// el texto es de un desconocido y se vuelve a comprobar aquí.
    static func limpio(_ t: String) -> String {
        String(String(t.unicodeScalars.map { CharacterSet.controlCharacters.contains($0) ? " " : Character($0) }).prefix(64))
    }

    /// «NOMBRE» · tipo, para una línea.
    public var corto: String {
        var partes: [String] = []
        if let ps = psDelAire, !ps.isEmpty { partes.append("«\(ps)»") }
        if let n = ptyNombre { partes.append(n) }
        return partes.joined(separator: " · ")
    }
}

/// `GET /api/v1/rds`.
public struct ListaRds: Decodable, Sendable {
    public var vivo: Rds?
    public var estaciones: [Rds]
    enum CodingKeys: String, CodingKey { case vivo, estaciones }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        vivo = c.suave(Rds.self, .vivo)
        estaciones = c.suave([Rds].self, .estaciones) ?? []
    }
}

public struct SenalFija: Decodable, Equatable, Sendable {
    public var mhz: Double
    public var nombre: String?
    public var presente: Bool?
    public var sobrePisoDb: Double?
    public var audio: Bool?
    enum CodingKeys: String, CodingKey { case mhz, nombre, presente, audio; case sobrePisoDb = "sobre_piso_db" }
}

public struct AudioDeck: Decodable, Equatable, Sendable {
    public var pedido: Bool?
    public var activo: Bool?
    public var volumen: Int?
    public var aviso: String?
    public var oyentesRemotos: Int?
    public var topeOyentes: Int?
    enum CodingKeys: String, CodingKey { case pedido, activo, volumen, aviso; case oyentesRemotos = "oyentes_remotos"; case topeOyentes = "tope_oyentes" }
}

public struct Posicion: Decodable, Equatable, Sendable {
    public var lat: Double
    public var lon: Double
}

public struct Radio: Decodable, Equatable, Sendable {
    public var estado: String?
    public var nota: String?

    /// El deck dice «bien», «caido» o «no aplica» (fuente sintética o captura).
    public var caido: Bool { estado == "caido" }
}

public struct Alerta: Decodable, Equatable, Sendable {
    public var activo: Bool?
    public var modo: String?
    public var escuchando: Bool?
    public var aviso: String?
    public var canalAbiertoMhz: Double?
    public var boletinesSesion: Int?
    public var ultimoSame: UltimoSame?
    /// Escucha a pedido (`POST /api/v1/alerta`): esperando turno mientras `pedida` y no `escuchando`.
    public var pedida: Bool?
    public var pedidaTs: Int64?
    public var ultimaPedida: PedidaHecha?
    public var cadaMin: Double?
    enum CodingKeys: String, CodingKey {
        case activo, modo, escuchando, aviso, pedida
        case canalAbiertoMhz = "canal_abierto_mhz"
        case boletinesSesion = "boletines_sesion"
        case ultimoSame = "ultimo_same"
        case pedidaTs = "pedida_ts"
        case ultimaPedida = "ultima_pedida"
        case cadaMin = "cada_min"
    }

    /// En qué va la escucha a pedido, para el botón de ALERTAS.
    public enum EstadoPedida: Equatable, Sendable {
        /// Nada pedido en esta sesión del deck.
        case ninguna
        /// Pedida: corre al terminar el plan en curso.
        case esperandoTurno
        case escuchando
        /// La última terminó (con o sin boletines) o no pudo correr (`error`).
        case terminada(PedidaHecha)
    }

    public var estadoPedida: EstadoPedida {
        if pedida == true { return escuchando == true ? .escuchando : .esperandoTurno }
        if let p = ultimaPedida { return .terminada(p) }
        return .ninguna
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        activo = c.suave(Bool.self, .activo)
        modo = c.suave(String.self, .modo)
        escuchando = c.suave(Bool.self, .escuchando)
        aviso = c.suave(String.self, .aviso)
        canalAbiertoMhz = c.suave(Double.self, .canalAbiertoMhz)
        boletinesSesion = c.suave(Int.self, .boletinesSesion)
        ultimoSame = c.suave(UltimoSame.self, .ultimoSame)
        pedida = c.suave(Bool.self, .pedida)
        pedidaTs = c.suave(Int64.self, .pedidaTs)
        ultimaPedida = c.suave(PedidaHecha.self, .ultimaPedida)
        cadaMin = c.suave(Double.self, .cadaMin)
    }
}

/// Cómo acabó una escucha de alerta pedida. Solo números y texto del programa (nada del aire).
public struct PedidaHecha: Decodable, Equatable, Sendable {
    public var pedidaTs: Int64?
    public var inicioTs: Int64?
    public var finTs: Int64?
    public var segundos: Double?
    public var boletines: Int?
    public var masFuerteMhz: Double?
    public var masFuerteDb: Double?
    /// Por qué no corrió. `nil` = corrió.
    public var error: String?
    enum CodingKeys: String, CodingKey {
        case segundos, boletines, error
        case pedidaTs = "pedida_ts"
        case inicioTs = "inicio_ts"
        case finTs = "fin_ts"
        case masFuerteMhz = "mas_fuerte_mhz"
        case masFuerteDb = "mas_fuerte_db"
    }
    public init(pedidaTs: Int64? = nil, inicioTs: Int64? = nil, finTs: Int64? = nil, segundos: Double? = nil, boletines: Int? = nil, masFuerteMhz: Double? = nil, masFuerteDb: Double? = nil, error: String? = nil) {
        (self.pedidaTs, self.inicioTs, self.finTs, self.segundos, self.boletines, self.masFuerteMhz, self.masFuerteDb, self.error) = (pedidaTs, inicioTs, finTs, segundos, boletines, masFuerteMhz, masFuerteDb, error)
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        pedidaTs = c.suave(Int64.self, .pedidaTs)
        inicioTs = c.suave(Int64.self, .inicioTs)
        finTs = c.suave(Int64.self, .finTs)
        segundos = c.suave(Double.self, .segundos)
        boletines = c.suave(Int.self, .boletines)
        masFuerteMhz = c.suave(Double.self, .masFuerteMhz)
        masFuerteDb = c.suave(Double.self, .masFuerteDb)
        error = c.suave(String.self, .error)
    }

    /// Lo que dice el botón al terminar.
    public var resumen: String {
        if let e = error { return "NO CORRIÓ: \(e)" }
        let n = boletines ?? 0
        return n == 0 ? "TERMINÓ · SIN BOLETÍN (ningún canal trajo portadora)" : "TERMINÓ · \(n) \(n == 1 ? "BOLETÍN NUEVO" : "BOLETINES NUEVOS")"
    }
}

public struct UltimoSame: Decodable, Equatable, Sendable {
    public var ts: Int64?
    public var mhz: Double?
    public var eventoNombre: String?
    public var esPrueba: Bool?
    enum CodingKeys: String, CodingKey { case ts, mhz; case eventoNombre = "evento_nombre"; case esPrueba = "es_prueba" }
}

public struct AvionesSesion: Decodable, Equatable, Sendable {
    public var activo: Bool?
    public var escuchando: Bool?
    public var enSesion: Int?
    public var enBase: Int?
    enum CodingKeys: String, CodingKey { case activo, escuchando; case enSesion = "en_sesion"; case enBase = "en_base" }
}

public struct Seleccion: Decodable, Equatable, Sendable {
    public var enAjustes: String?
    public var planes: [String]?
    public var turnos: [String]?
    public var todo: Bool?
    public var porControl: Bool?
    public var resumen: String?
    public var planesQueHay: Int?
    public var turnosQueHay: Int?
    enum CodingKeys: String, CodingKey {
        case planes, turnos, todo, resumen
        case enAjustes = "en_ajustes"
        case porControl = "por_control"
        case planesQueHay = "planes_que_hay"
        case turnosQueHay = "turnos_que_hay"
    }
}

public struct Sintonizador: Decodable, Equatable, Sendable {
    public var mhz: Double
    public var pasoKhz: Double?
    public var modo: String?
    public var silenciadorDb: Double?
    public var buscando: Bool?
    public var aviso: String?
    enum CodingKeys: String, CodingKey { case mhz, modo, buscando, aviso; case pasoKhz = "paso_khz"; case silenciadorDb = "silenciador_db" }
}

public struct EntradaBitacora: Decodable, Equatable, Hashable, Sendable {
    public var ts: Int64?
    public var tipo: String?
    public var texto: String?
}

public struct Mascota: Decodable, Equatable, Sendable {
    public var gesto: String?
    public var exploracionRestanS: Double?
    public var hallazgos: Int?
    enum CodingKeys: String, CodingKey { case gesto, hallazgos; case exploracionRestanS = "exploracion_restan_s" }
}

public struct Seguir: Decodable, Equatable, Sendable {
    public var activo: Bool?
}

public struct ContactoReciente: Decodable, Equatable, Hashable, Sendable {
    public var mhz: Double
    public var plan: String?
    public var clase: String?
    public var snrDb: Double?
    public var veces: Int?
    public var nuevo: Bool?
    public var ultima: Int64?
    enum CodingKeys: String, CodingKey { case mhz, plan, clase, veces, nuevo, ultima; case snrDb = "snr_db" }
}

// MARK: - GET /api/v1/estado

public struct EstadoCompleto: Decodable, Sendable {
    public var ahora: Int64?
    public var corriendo: Bool?
    public var escaner: EstadoEscaner?
    public var errorBase: String?
    enum CodingKeys: String, CodingKey { case ahora, corriendo, escaner; case errorBase = "error_base" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        ahora = c.suave(Int64.self, .ahora)
        corriendo = c.suave(Bool.self, .corriendo)
        escaner = c.suave(EstadoEscaner.self, .escaner)
        errorBase = c.suave(String.self, .errorBase)
    }
}

// MARK: - GET /api/v1/ (índice)

public struct Indice: Decodable, Sendable {
    public var ok: Bool?
    public var version: String?
    public var control: String?
    public var exploracionPorApi: Bool?
    enum CodingKeys: String, CodingKey { case ok, version, control; case exploracionPorApi = "exploracion_por_api" }

    public var controlEncendido: Bool { control == "encendido" }
}

// MARK: - Memorias

public struct ListaMemorias: Decodable, Sendable {
    public var memorias: [Memoria]
    public var propias: Int?
    public var aviso: String?
}

public struct Memoria: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var mhz: Double
    public var modo: String?
    public var nombre: String?
    public var plan: String?
    public var propia: Bool?
    public var veces: Int?
    public var id: String { String(format: "%.4f-%@", mhz, nombre ?? "") }
}

// MARK: - Aviones

public struct ListaAviones: Decodable, Sendable {
    public var filas: [Avion]
    public var total: Int?
}

public struct Avion: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var icao: String
    /// Lo difundió quien vuela: dato del aire, se pinta como texto.
    public var indicativo: String?
    public var pais: String?
    public var categoria: String?
    public var categoriaNombre: String?
    public var primeraVez: Int64?
    public var ultimaVez: Int64?
    public var altitudFt: Double?
    public var altitudMinFt: Double?
    public var altitudMaxFt: Double?
    public var velocidadKt: Double?
    public var rumbo: Double?
    public var verticalFpm: Double?
    /// Código de transpondedor (squawk): cuatro dígitos del 0 al 7.
    public var codigo: String?
    public var lat: Double?
    public var lon: Double?
    public var tsPosicion: Int64?
    public var posiciones: Int?
    public var distanciaKm: Double?
    public var marcacion: Double?
    public var distanciaMaxKm: Double?
    public var vecesVisto: Int?
    /// La ficha de un tercero (adsbdb.com) que guardó el deck, si hay. Nunca la pide la app.
    public var ficha: FichaVuelo?
    public var id: String { icao }
    enum CodingKeys: String, CodingKey {
        case icao, indicativo, pais, categoria, rumbo, lat, lon, codigo, marcacion, posiciones
        case categoriaNombre = "categoria_nombre"
        case primeraVez = "primera_vez"
        case ultimaVez = "ultima_vez"
        case altitudFt = "altitud_ft"
        case altitudMinFt = "altitud_min_ft"
        case altitudMaxFt = "altitud_max_ft"
        case velocidadKt = "velocidad_kt"
        case verticalFpm = "vertical_fpm"
        case tsPosicion = "ts_posicion"
        case distanciaKm = "distancia_km"
        case distanciaMaxKm = "distancia_max_km"
        case vecesVisto = "veces_visto"
        case ficha
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        icao = try c.decode(String.self, forKey: .icao)
        indicativo = c.suave(String.self, .indicativo)
        pais = c.suave(String.self, .pais)
        categoria = c.suave(String.self, .categoria)
        categoriaNombre = c.suave(String.self, .categoriaNombre)
        primeraVez = c.suave(Int64.self, .primeraVez)
        ultimaVez = c.suave(Int64.self, .ultimaVez)
        altitudFt = c.suave(Double.self, .altitudFt)
        altitudMinFt = c.suave(Double.self, .altitudMinFt)
        altitudMaxFt = c.suave(Double.self, .altitudMaxFt)
        velocidadKt = c.suave(Double.self, .velocidadKt)
        rumbo = c.suave(Double.self, .rumbo)
        verticalFpm = c.suave(Double.self, .verticalFpm)
        codigo = c.suave(String.self, .codigo)
        lat = c.suave(Double.self, .lat)
        lon = c.suave(Double.self, .lon)
        tsPosicion = c.suave(Int64.self, .tsPosicion)
        posiciones = c.suave(Int.self, .posiciones)
        distanciaKm = c.suave(Double.self, .distanciaKm)
        marcacion = c.suave(Double.self, .marcacion)
        distanciaMaxKm = c.suave(Double.self, .distanciaMaxKm)
        vecesVisto = c.suave(Int.self, .vecesVisto)
        ficha = c.suave(FichaVuelo.self, .ficha)
    }

    /// «31 000 ft · 9.4 km» y compañía: `Unidades`, la única conversión de la app.
    public var altitudTexto: String? { Unidades.texto(.altitud, altitudFt) }
    public var velocidadTexto: String? { Unidades.texto(.velocidad, velocidadKt) }
    public var verticalTexto: String? { Unidades.texto(.vertical, verticalFpm) }
    public var distanciaTexto: String? { Unidades.texto(.distancia, distanciaKm) }
    /// La ruta corta («MEX → CUN») de la ficha, si el deck la tiene.
    public var rutaCorta: String? { ficha?.rutaCorta }

    /// 7500 (interferencia ilícita), 7600 (sin radio) o 7700 (emergencia).
    public var codigoDeEmergencia: String? {
        switch codigo {
        case "7500": return "7500 · interferencia ilícita"
        case "7600": return "7600 · falla de radio"
        case "7700": return "7700 · emergencia"
        default: return nil
        }
    }
}

public struct DetalleAvion: Decodable, Sendable {
    public var avion: Avion
    public var puntos: [PuntoTraza]
    public var puntosTotal: Int?
    /// La ficha de un tercero (adsbdb.com): la trae el deck; si está apagada, lo dice.
    public var ficha: FichaVuelo?
    /// Los sitios de rastreo como los arma el deck (la app usa `Rastreo`, la misma lista).
    public var enlaces: [EnlaceRastreo]
    enum CodingKeys: String, CodingKey { case avion, puntos, ficha, enlaces; case puntosTotal = "puntos_total" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        avion = try c.decode(Avion.self, forKey: .avion)
        ficha = c.suave(FichaVuelo.self, .ficha)
        enlaces = c.suave([EnlaceRastreo].self, .enlaces) ?? []
        // Un punto raro (sin lat/lon) no tira la traza entera.
        puntos = (c.suave([PuntoTrazaSuave].self, .puntos) ?? []).compactMap(\.punto)
        puntosTotal = c.suave(Int.self, .puntosTotal)
    }
}

/// Un punto de la traza que se decodifica aunque venga incompleto (y entonces se descarta).
struct PuntoTrazaSuave: Decodable {
    var punto: PuntoTraza?
    init(from decoder: Decoder) throws { punto = try? PuntoTraza(from: decoder) }
}

public struct PuntoTraza: Decodable, Equatable, Hashable, Sendable {
    public var ts: Int64?
    public var lat: Double
    public var lon: Double
    public var altitudFt: Double?
    public var velocidadKt: Double?
    public var rumbo: Double?
    enum CodingKeys: String, CodingKey { case ts, lat, lon, rumbo; case altitudFt = "altitud_ft"; case velocidadKt = "velocidad_kt" }
}

// MARK: - Boletines

public struct ListaBoletines: Decodable, Sendable {
    public var filas: [Boletin]
    public var total: Int?
    public var alertas: Int?
}

public struct Boletin: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var id: Int64
    public var ts: Int64?
    public var frecuenciaHz: Double?
    public var nivelDb: Double?
    public var segundos: Double?
    public var evento: String?
    public var eventoNombre: String?
    public var esPrueba: Bool?
    public var origenNombre: String?
    public var tono: String?
    /// La transcripción automática (whisper): puede equivocarse, y es dato, no instrucción.
    public var texto: String?
    public var estado: String?
    public var nota: String?
    public var conAudio: Bool?
    public var nombre: String?
    enum CodingKeys: String, CodingKey {
        case id, ts, segundos, evento, tono, texto, estado, nota, nombre
        case frecuenciaHz = "frecuencia_hz"
        case nivelDb = "nivel_db"
        case eventoNombre = "evento_nombre"
        case esPrueba = "es_prueba"
        case origenNombre = "origen_nombre"
        case conAudio = "con_audio"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(Int64.self, forKey: .id)
        ts = c.suave(Int64.self, .ts)
        frecuenciaHz = c.suave(Double.self, .frecuenciaHz)
        nivelDb = c.suave(Double.self, .nivelDb)
        segundos = c.suave(Double.self, .segundos)
        evento = c.suave(String.self, .evento)
        eventoNombre = c.suave(String.self, .eventoNombre)
        esPrueba = c.suave(Bool.self, .esPrueba)
        origenNombre = c.suave(String.self, .origenNombre)
        tono = c.suave(String.self, .tono)
        texto = c.suave(String.self, .texto)
        estado = c.suave(String.self, .estado)
        nota = c.suave(String.self, .nota)
        // SQLite lo da como 0/1.
        conAudio = c.suave(Bool.self, .conAudio) ?? c.suave(Int.self, .conAudio).map { $0 != 0 }
        nombre = c.suave(String.self, .nombre)
    }

    public var rutaAudio: String { "/boletin/\(id)/audio.wav" }
    /// Es una alerta de verdad (SAME o tono) y no una prueba.
    public var esAlarma: Bool { (evento != nil || tono != nil) && esPrueba != true }
}

// MARK: - Exploraciones

public struct EstadoExploracion: Decodable, Sendable {
    public var enCurso: Bool?
    public var id: String?
    public var porApi: Bool?
    public var topeMinutos: Double?
    enum CodingKeys: String, CodingKey { case id; case enCurso = "en_curso"; case porApi = "por_api"; case topeMinutos = "tope_minutos" }
}

public struct ListaExploraciones: Decodable, Sendable {
    public var filas: [ResumenExploracion]
}

public struct ResumenExploracion: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String
    public var inicio: Int64?
    public var fin: Int64?
    public var tema: String?
    public var minutos: Double?
    public var enCurso: Bool?
    public var informe: Bool?
    /// La página visual en dogma-web (`/exploracion/<id>`); la app la arma nativa con `/resumen`.
    public var pagina: String?
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        id = try c.decode(String.self, forKey: Claves("id"))
        pagina = c.suave(String.self, Claves("pagina"))
        inicio = c.suave(Int64.self, Claves("inicio"))
        fin = c.suave(Int64.self, Claves("fin"))
        tema = c.suave(String.self, Claves("tema"))
        minutos = c.suave(Double.self, Claves("minutos"))
        enCurso = c.suave(Bool.self, Claves("en_curso"))
        informe = c.suave(Bool.self, Claves("informe"))
    }
}

/// `GET /api/v1/exploracion/<id>`: los pasos (órdenes, respuestas, narración del agente).
public struct DetalleExploracion: Decodable, Sendable {
    public var id: String
    public var enCurso: Bool?
    public var informe: Bool?
    public var pasos: [PasoExploracion]
    public var pasosTotal: Int?
    enum CodingKeys: String, CodingKey { case id, informe, pasos; case enCurso = "en_curso"; case pasosTotal = "pasos_total" }
}

public struct PasoExploracion: Decodable, Equatable, Hashable, Sendable {
    /// agente | orden | respuesta | cierre
    public var tipo: String?
    public var texto: String?
    public var error: Bool?
}

// MARK: - La página de una exploración

/// `GET /api/v1/exploracion/<id>/resumen`: lo que encontró una exploración (también las pasadas),
/// armado por el deck con lo que guardó (no lo escribe el agente). Lo que falte se dice en
/// `faltan`. Todo es opcional: una exploración vieja trae menos.
public struct PaginaExploracion: Decodable, Sendable {
    public var id: String
    public var pagina: String?
    public var tema: String?
    /// completo | parcial | en_curso | sin_informe
    public var estado: String?
    public var estadoTexto: String?
    public var enCurso: Bool?
    public var inicio: Int64?
    public var fin: Int64?
    public var duracionS: Double?
    public var turnos: Int?
    public var maxTurnos: Int?
    public var titular: String?
    public var resumen: String?
    public var faltan: [String]
    public var hallazgosDelInforme: Bool?
    public var eventos: [EventoPagina]
    public var pasosTotal: Int?
    public var hallazgos: [HallazgoPagina]
    public var frecuencias: [FrecuenciaPagina]
    public var escuchas: [EscuchaPagina]
    public var aviones: [AvionVentana]
    public var avionesTotal: Int?
    public var contactosVistos: Int?
    public var contactosNuevos: Int?
    public var estadisticas: EstadisticasPagina?
    /// El resumen en texto (el mismo del MCP y `dogma-remoto`).
    public var texto: String?
    public var advertencia: String?

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        id = try c.decode(String.self, forKey: Claves("id"))
        pagina = c.suave(String.self, Claves("pagina"))
        tema = c.suave(String.self, Claves("tema"))
        estado = c.suave(String.self, Claves("estado"))
        estadoTexto = c.suave(String.self, Claves("estado_texto"))
        enCurso = c.suave(Bool.self, Claves("en_curso"))
        inicio = c.suave(Int64.self, Claves("inicio"))
        fin = c.suave(Int64.self, Claves("fin"))
        duracionS = c.suave(Double.self, Claves("duracion_s"))
        turnos = c.suave(Int.self, Claves("turnos"))
        maxTurnos = c.suave(Int.self, Claves("max_turnos"))
        titular = c.suave(String.self, Claves("titular"))
        resumen = c.suave(String.self, Claves("resumen"))
        faltan = c.suave([String].self, Claves("faltan")) ?? []
        hallazgosDelInforme = c.suave(Bool.self, Claves("hallazgos_del_informe"))
        eventos = c.suave([EventoPagina].self, Claves("eventos")) ?? []
        pasosTotal = c.suave(Int.self, Claves("pasos_total"))
        hallazgos = c.suave([HallazgoPagina].self, Claves("hallazgos")) ?? []
        frecuencias = c.suave([FrecuenciaPagina].self, Claves("frecuencias")) ?? []
        escuchas = c.suave([EscuchaPagina].self, Claves("escuchas")) ?? []
        estadisticas = c.suave(EstadisticasPagina.self, Claves("estadisticas"))
        texto = c.suave(String.self, Claves("texto"))
        advertencia = c.suave(String.self, Claves("advertencia"))
        if let av = try? c.nestedContainer(keyedBy: Claves.self, forKey: Claves("aviones")) {
            avionesTotal = av.suave(Int.self, Claves("total"))
            // Un avión raro no tira la lista.
            aviones = (av.suave([AvionVentanaSuave].self, Claves("filas")) ?? []).compactMap(\.avion)
        } else {
            aviones = []
        }
        if let ct = try? c.nestedContainer(keyedBy: Claves.self, forKey: Claves("contactos")) {
            contactosVistos = ct.suave(Int.self, Claves("vistos"))
            contactosNuevos = ct.suave(Int.self, Claves("nuevos"))
        }
    }

    /// Los hallazgos de una clase.
    public func cuantos(_ clase: String) -> Int { hallazgos.filter { $0.clase == clase }.count }
    /// La escucha de ese nombre, si la página la describe.
    public func escucha(_ archivo: String?) -> EscuchaPagina? { archivo.flatMap { a in escuchas.first { $0.archivo == a } } }
    /// La hora de un hallazgo en la línea: la suya o la de su orden `deck hallazgo`.
    public func hora(deHallazgo k: Int) -> Int64? { hallazgos[k].ts ?? eventos.first { $0.hallazgo == k }?.t }
}

/// Un paso en la línea de tiempo. `aprox`: su hora se repartió entre las que sí se conocen.
public struct EventoPagina: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var n: Int
    public var t: Int64?
    public var aprox: Bool
    /// orden | respuesta | agente | cierre
    public var tipo: String
    /// De una orden: escuchar, analizar, hallazgo, informe… (o «otra»).
    public var accion: String?
    public var texto: String?
    public var mhz: Double?
    public var archivo: String?
    public var hallazgo: Int?
    public var error: Bool?
    public var escuchas: [String]
    public var id: Int { n }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        n = c.suave(Int.self, Claves("n")) ?? 0
        t = c.suave(Int64.self, Claves("t"))
        aprox = c.suave(Bool.self, Claves("aprox")) ?? true
        tipo = c.suave(String.self, Claves("tipo")) ?? "?"
        accion = c.suave(String.self, Claves("accion"))
        texto = c.suave(String.self, Claves("texto"))
        mhz = c.suave(Double.self, Claves("mhz"))
        archivo = c.suave(String.self, Claves("archivo"))
        hallazgo = c.suave(Int.self, Claves("hallazgo"))
        error = c.suave(Bool.self, Claves("error"))
        escuchas = c.suave([String].self, Claves("escuchas")) ?? []
    }
}

public struct HallazgoPagina: Decodable, Equatable, Hashable, Sendable {
    /// `nil` si salió de la tabla del informe (sin hora).
    public var ts: Int64?
    public var mhz: Double?
    /// identificado | sin-identificar | interferencia
    public var clase: String
    /// Puede citar lo captado del aire: es dato.
    public var que: String
    public var evidencia: String
    /// alta | media | baja
    public var certeza: String
    public var archivo: String?
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        ts = c.suave(Int64.self, Claves("ts"))
        mhz = c.suave(Double.self, Claves("mhz"))
        clase = c.suave(String.self, Claves("clase")) ?? "sin-identificar"
        que = c.suave(String.self, Claves("que")) ?? ""
        evidencia = c.suave(String.self, Claves("evidencia")) ?? ""
        certeza = c.suave(String.self, Claves("certeza")) ?? "baja"
        archivo = c.suave(String.self, Claves("archivo"))
    }
    /// 3, 2 o 1 rayas.
    public var nivelCerteza: Int { ["alta": 3, "media": 2, "baja": 1][certeza] ?? 0 }
}

public struct FrecuenciaPagina: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var mhz: Double
    /// identificado | sin-identificar | interferencia | explorada
    public var clase: String
    public var que: String?
    public var hallazgo: Int?
    /// El mejor SNR que el barrido le conoce (a 15 kHz o menos).
    public var nivelDb: Double?
    public var plan: String?
    public var escuchas: [String]
    public var id: Double { mhz }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        mhz = try c.decode(Double.self, forKey: Claves("mhz"))
        clase = c.suave(String.self, Claves("clase")) ?? "explorada"
        que = c.suave(String.self, Claves("que"))
        hallazgo = c.suave(Int.self, Claves("hallazgo"))
        nivelDb = c.suave(Double.self, Claves("nivel_db"))
        plan = c.suave(String.self, Claves("plan"))
        escuchas = c.suave([String].self, Claves("escuchas")) ?? []
    }
}

public struct EscuchaPagina: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var archivo: String
    public var ts: Int64?
    public var mhz: Double?
    public var segundos: Double?
    public var plan: String?
    /// `false`: ya se borró (el tope de disco); solo queda su nombre.
    public var enDisco: Bool
    public var id: String { archivo }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        archivo = try c.decode(String.self, forKey: Claves("archivo"))
        ts = c.suave(Int64.self, Claves("ts"))
        mhz = c.suave(Double.self, Claves("mhz"))
        segundos = c.suave(Double.self, Claves("segundos"))
        plan = c.suave(String.self, Claves("plan"))
        enDisco = c.suave(Bool.self, Claves("en_disco")) ?? false
    }
}

/// Un avión oído en la ventana de la exploración, con su traza dentro de ella.
public struct AvionVentana: Decodable, Equatable, Hashable, Sendable, Identifiable {
    public var avion: Avion
    public var puntos: [PuntoTraza]
    public var id: String { avion.icao }
    public init(from decoder: Decoder) throws {
        avion = try Avion(from: decoder)
        let c = try decoder.container(keyedBy: Claves.self)
        puntos = (c.suave([PuntoTrazaSuave].self, Claves("puntos_ventana")) ?? []).compactMap(\.punto)
    }
}

struct AvionVentanaSuave: Decodable {
    var avion: AvionVentana?
    init(from decoder: Decoder) throws { avion = try? AvionVentana(from: decoder) }
}

public struct EstadisticasPagina: Decodable, Equatable, Sendable {
    public var escuchas: Int?
    public var escuchasEnDisco: Int?
    public var segundosGrabados: Double?
    public var bandas: [String]
    public var ordenes: Int?
    public var errores: Int?
    public var aviones: Int?
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Claves.self)
        escuchas = c.suave(Int.self, Claves("escuchas"))
        escuchasEnDisco = c.suave(Int.self, Claves("escuchas_en_disco"))
        segundosGrabados = c.suave(Double.self, Claves("segundos_grabados"))
        bandas = c.suave([String].self, Claves("bandas")) ?? []
        ordenes = c.suave(Int.self, Claves("ordenes"))
        errores = c.suave(Int.self, Claves("errores"))
        aviones = c.suave(Int.self, Claves("aviones"))
    }
}

/// Un `<id>` de exploración: una fecha, solo dígitos y guiones (lo único que va a una ruta).
public enum IdExploracion {
    public static func valido(_ id: String) -> Bool {
        !id.isEmpty && id.count <= 24 && id.unicodeScalars.allSatisfy { ("0"..."9").contains($0) || $0 == "-" }
    }
}

/// Claves dinámicas, para JSON cuya forma exacta puede variar.
struct Claves: CodingKey {
    var stringValue: String
    var intValue: Int? { nil }
    init(_ s: String) { stringValue = s }
    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { nil }
}

/// Lo que contesta `POST /api/v1/exploracion`.
public struct ExploracionLanzada: Decodable, Sendable {
    public var ok: Bool?
    public var enCurso: Bool?
    public var id: String?
    public var nota: String?
    enum CodingKeys: String, CodingKey { case ok, id, nota; case enCurso = "en_curso" }
}
