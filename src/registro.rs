//! Registro en SQLite: un renglón por contacto (canal) y uno por avistamiento.

use crate::detector::Contacto;
use anyhow::{Context, Result};
use rusqlite::{params, Connection};

pub struct Registro {
    db: Connection,
}

const ESQUEMA: &str = "
CREATE TABLE IF NOT EXISTS contactos (
    id              INTEGER PRIMARY KEY,
    plan            TEXT    NOT NULL,
    frecuencia_hz   INTEGER NOT NULL,   -- redondeada a la rejilla (paso) del plan
    ancho_hz        INTEGER NOT NULL,   -- el mayor ancho medido
    clase           TEXT    NOT NULL,
    primera_vez     INTEGER NOT NULL,   -- segundos Unix
    ultima_vez      INTEGER NOT NULL,
    veces_visto     INTEGER NOT NULL,
    potencia_max_db REAL    NOT NULL,
    snr_max_db      REAL    NOT NULL,
    UNIQUE (plan, frecuencia_hz)
);
CREATE TABLE IF NOT EXISTS avistamientos (
    id            INTEGER PRIMARY KEY,
    contacto_id   INTEGER NOT NULL REFERENCES contactos(id),
    ts            INTEGER NOT NULL,
    frecuencia_hz INTEGER NOT NULL,     -- la medida, sin redondear
    ancho_hz      INTEGER NOT NULL,
    potencia_db   REAL    NOT NULL,
    snr_db        REAL    NOT NULL,
    lat           REAL,                 -- NULL = sin posición (fase 4); nunca una posición vieja
    lon           REAL
);
CREATE INDEX IF NOT EXISTS avistamientos_contacto ON avistamientos(contacto_id, ts);
-- Emisores identificados por un decodificador. Solo metadatos: nunca el contenido del mensaje.
CREATE TABLE IF NOT EXISTS emisores (
    id              INTEGER PRIMARY KEY,
    protocolo       TEXT    NOT NULL,
    identificador   TEXT    NOT NULL,
    descripcion     TEXT    NOT NULL,
    frecuencia_hz   INTEGER,
    primera_vez     INTEGER NOT NULL,
    ultima_vez      INTEGER NOT NULL,
    veces_visto     INTEGER NOT NULL,
    potencia_max_db REAL,
    UNIQUE (protocolo, identificador)
);
-- Recorrido del deck: una fila cada tanto, solo cuando el GPS tiene fix.
CREATE TABLE IF NOT EXISTS posiciones (
    ts        INTEGER PRIMARY KEY,
    lat       REAL NOT NULL,
    lon       REAL NOT NULL,
    alt_m     REAL,
    satelites INTEGER NOT NULL,
    hdop      REAL
);
-- Cuántas veces se ha barrido cada plan: la medida del tiempo para presencias y ausencias.
CREATE TABLE IF NOT EXISTS barridos (
    plan    TEXT PRIMARY KEY,
    vueltas INTEGER NOT NULL
);
-- Historia del piso de ruido de cada salto de cada plan.
CREATE TABLE IF NOT EXISTS pisos (
    plan      TEXT    NOT NULL,
    centro_hz INTEGER NOT NULL,
    n         INTEGER NOT NULL,
    media_db  REAL    NOT NULL,
    m2        REAL    NOT NULL,        -- suma de cuadrados de las diferencias (para la desviación)
    alerta    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (plan, centro_hz)
);
CREATE TABLE IF NOT EXISTS grabaciones (
    id            INTEGER PRIMARY KEY,
    contacto_id   INTEGER NOT NULL REFERENCES contactos(id),
    ts            INTEGER NOT NULL,
    ruta          TEXT    NOT NULL,     -- relativa a la carpeta de capturas
    frecuencia_hz INTEGER NOT NULL,
    ancho_hz      INTEGER NOT NULL,
    tasa_hz       INTEGER NOT NULL,
    segundos      REAL    NOT NULL,
    snr_db        REAL    NOT NULL,
    ocupacion     REAL    NOT NULL,
    huella        TEXT    NOT NULL,
    bytes         INTEGER NOT NULL
);
-- Estancias de «seguir»: cuándo y cuánto estuvo activa una señal en la que el escáner se detuvo.
-- Solo metadatos: nunca audio ni contenido.
CREATE TABLE IF NOT EXISTS escuchas (
    id            INTEGER PRIMARY KEY,
    ts            INTEGER NOT NULL,     -- inicio de la estancia
    plan          TEXT    NOT NULL,
    frecuencia_hz INTEGER NOT NULL,
    nombre        TEXT    NOT NULL,
    segundos      REAL    NOT NULL,
    presente_s    REAL    NOT NULL,     -- segundos con la señal sobre el umbral
    maximo_db     REAL,                 -- nivel máximo sobre el piso
    salida        TEXT    NOT NULL,     -- fugaz | calló | tope | constante | saltada | excluida | interrumpida
    lat           REAL,
    lon           REAL
);
-- Cuántos emisores de dirección que rota se borraron, por el día en que se les vio por última vez.
CREATE TABLE IF NOT EXISTS depurados (
    dia           TEXT    NOT NULL,     -- fecha local, AAAA-MM-DD
    protocolo     TEXT    NOT NULL,
    filas         INTEGER NOT NULL,
    PRIMARY KEY (dia, protocolo)
);
-- Caídas del receptor: una fila por caída, abierta al caer y cerrada al volver.
CREATE TABLE IF NOT EXISTS caidas_radio (
    id          INTEGER PRIMARY KEY,
    ts          INTEGER NOT NULL,       -- cuándo cayó
    sintoma     TEXT    NOT NULL,       -- no-abre | sin-muestras | sordo | error-de-lectura
    detalle     TEXT    NOT NULL,       -- el error, tal cual
    antes       TEXT    NOT NULL,       -- qué hacía dogma justo antes
    intentado   TEXT    NOT NULL,       -- qué se intentó para recuperarlo
    peldano     INTEGER NOT NULL,       -- el más alto al que se llegó (1 reabrir, 2 reinicio USB, 3 fuera del bus)
    en_bus      INTEGER,                -- 1/0 según la última vez que se miró; NULL = no se pudo mirar
    volvio      INTEGER NOT NULL DEFAULT 0,
    segundos    REAL                    -- cuánto tardó en volver; NULL mientras no vuelve
);
-- Boletines de los canales de alerta temprana (162.400–162.550 MHz). Es una emisión pública para
-- la población: aquí sí se guarda el contenido (encabezado SAME, texto transcrito y ruta del audio).
-- Todo lo de texto viene del aire: se muestra escapado y nunca se interpreta.
CREATE TABLE IF NOT EXISTS boletines (
    id            INTEGER PRIMARY KEY,
    ts            INTEGER NOT NULL,     -- cuándo empezó la portadora
    frecuencia_hz INTEGER NOT NULL,
    nivel_db      REAL    NOT NULL,     -- máximo del canal sobre el piso
    segundos      REAL    NOT NULL,     -- cuánto se escuchó
    same          TEXT,                 -- encabezado crudo; NULL = no se oyó ninguno
    origen        TEXT,                 -- desglose del encabezado; NULL si no cumplía el formato
    evento        TEXT,
    zonas         TEXT,                 -- códigos de seis dígitos separados por espacio, tal cual
    vigencia_min  INTEGER,
    emision       TEXT,                 -- JJJHHMM, UTC
    emisora       TEXT,
    fin_same      INTEGER NOT NULL DEFAULT 0,   -- se oyó el NNNN de cierre
    decodificador TEXT,                 -- propio | multimon | ambos
    tono          TEXT,                 -- 1050 | 853+960; NULL = sin tono de atención
    tono_s        REAL,
    wav           TEXT,                 -- relativa a la carpeta de capturas; NULL = sin audio
    bytes         INTEGER NOT NULL DEFAULT 0,
    estado        TEXT    NOT NULL,     -- pendiente | transcribiendo | listo | sin-voz | sin-whisper | tope | error | silencio | corto | sin-audio | omitido
    texto         TEXT,                 -- transcripción automática: puede equivocarse
    nota          TEXT,                 -- por qué no hay texto o audio, y qué hacer
    transcrito_s  REAL,                 -- cuánto tardó whisper
    modelo        TEXT,
    lat           REAL,
    lon           REAL,
    completo      TEXT,                 -- si | sin-final | sin-inicio | no-aplica (¿se oyeron ZCZC y NNNN del mensaje?); NULL = fila anterior a la columna
    cierre        TEXT,                 -- fin-portadora | tope | interrumpido: por qué se dejó de grabar
    limpio        INTEGER               -- 1 = el WAV pasó por los filtros de voz; 0 = crudo; NULL = sin audio o fila anterior
);
CREATE INDEX IF NOT EXISTS boletines_ts ON boletines(ts);
-- Aviones oídos por ADS-B (1090 MHz). Son balizas públicas: se guarda lo que el avión difunde.
-- Una fila por dirección ICAO, con lo último que dijo. El indicativo viene del aire, ya validado
-- (A–Z, 0–9 y espacio); el país sale de la tabla de bloques de la OACI, no del aire.
CREATE TABLE IF NOT EXISTS aeronaves (
    icao             TEXT    PRIMARY KEY,  -- seis dígitos hex en mayúsculas
    indicativo       TEXT,                 -- el último que difundió
    categoria        TEXT,                 -- código de emisor (A1…C7); NULL = no la declara
    pais             TEXT,                 -- NULL = el bloque no está en la tabla
    primera_vez      INTEGER NOT NULL,
    ultima_vez       INTEGER NOT NULL,
    veces_visto      INTEGER NOT NULL,     -- tramas válidas
    altitud_ft       INTEGER,              -- la última
    altitud_min_ft   INTEGER,
    altitud_max_ft   INTEGER,
    lat              REAL,                 -- última posición confirmada
    lon              REAL,
    ts_posicion      INTEGER,
    posiciones       INTEGER NOT NULL DEFAULT 0,
    velocidad_kt     REAL,
    rumbo            REAL,                 -- hacia dónde va, grados desde el norte
    vertical_fpm     INTEGER,              -- ascenso (+) o descenso (−), pies por minuto
    codigo           TEXT,                 -- transpondedor, cuatro dígitos del 0 al 7
    distancia_km     REAL,                 -- del deck a esa última posición; NULL = no había GPS
    marcacion        REAL,                 -- hacia dónde quedaba visto desde el deck
    distancia_max_km REAL                  -- lo más lejos que se le ha oído con posición
);
CREATE INDEX IF NOT EXISTS aeronaves_ultima ON aeronaves(ultima_vez);
-- Traza de cada avión: un punto cada tanto, con tope por avión, de antigüedad y total.
CREATE TABLE IF NOT EXISTS aeronaves_puntos (
    id           INTEGER PRIMARY KEY,
    icao         TEXT    NOT NULL,
    ts           INTEGER NOT NULL,
    lat          REAL    NOT NULL,
    lon          REAL    NOT NULL,
    altitud_ft   INTEGER,
    velocidad_kt REAL,
    rumbo        REAL
);
CREATE INDEX IF NOT EXISTS aeronaves_puntos_icao ON aeronaves_puntos(icao, ts);
CREATE INDEX IF NOT EXISTS aeronaves_puntos_ts ON aeronaves_puntos(ts);
-- El último RDS conocido de cada estación de FM (de `dogma --rds` o de tenerla fija): para
-- mostrar su nombre y su texto sin sintonizarla. Todo lo de texto lo escribió la estación.
CREATE TABLE IF NOT EXISTS rds (
    frecuencia_hz INTEGER PRIMARY KEY,  -- redondeada a 100 kHz
    pi            TEXT,                 -- cuatro dígitos hex
    ps            TEXT,                 -- nombre, 8 caracteres
    pty           INTEGER,
    rt            TEXT,                 -- el último texto (completo si llegó entero)
    ct            TEXT,                 -- la hora que mandó la estación, ya legible
    calidad       REAL,                 -- % de bloques buenos de la última lectura
    primera_vez   INTEGER NOT NULL,
    ultima_vez    INTEGER NOT NULL,
    veces         INTEGER NOT NULL DEFAULT 1,
    origen        TEXT    NOT NULL      -- tabla (dogma --rds) | vivo (señal fija)
);
CREATE TABLE IF NOT EXISTS anomalias (
    id            INTEGER PRIMARY KEY,
    ts            INTEGER NOT NULL,
    tipo          TEXT    NOT NULL,     -- nueva | potencia | ausencia | piso | perfil | ancha
    plan          TEXT    NOT NULL,
    frecuencia_hz INTEGER NOT NULL,
    detalle       TEXT    NOT NULL,
    lat           REAL,
    lon           REAL
);
";

/// Columnas que se agregaron a `emisores` después de la primera versión: dónde se le oyó más
/// fuerte y cuándo. Es un dato con fecha, no «dónde está ahora».
const COLUMNAS_NUEVAS: [(&str, &str, &str); 12] = [
    ("emisores", "lat", "REAL"),
    ("emisores", "lon", "REAL"),
    ("emisores", "ts_posicion", "INTEGER"),
    // Vuelta del plan en que se vio por primera y por última vez; NULL en filas anteriores al cambio.
    ("contactos", "primera_vuelta", "INTEGER"),
    ("contactos", "ultima_vuelta", "INTEGER"),
    ("contactos", "ausente", "INTEGER NOT NULL DEFAULT 0"),
    ("contactos", "intentos", "INTEGER NOT NULL DEFAULT 0"),
    // Lo que midió su grabación. NULL = todavía no se ha grabado.
    ("contactos", "huella", "TEXT"),
    ("contactos", "ancho_medido_hz", "INTEGER"),
    // Boletines de alerta: si se oyó el mensaje entero, por qué se cerró y si el audio va limpio.
    // NULL en las filas anteriores al cambio.
    ("boletines", "completo", "TEXT"),
    ("boletines", "cierre", "TEXT"),
    ("boletines", "limpio", "INTEGER"),
];

/// Puntos de traza que se guardan de un avión; al pasar se borran los más viejos.
pub const MAX_PUNTOS_POR_AVION: i64 = 400;
/// Días que vive un punto de traza.
pub const MAX_DIAS_PUNTOS: i64 = 7;
/// Tope de toda la tabla de puntos, pase lo que pase con los otros dos.
pub const MAX_PUNTOS: i64 = 200_000;

/// Un avión como quedó en la base.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Aeronave {
    pub icao: String,
    pub indicativo: Option<String>,
    pub categoria: Option<String>,
    pub pais: Option<String>,
    pub primera_vez: i64,
    pub ultima_vez: i64,
    pub veces: i64,
    pub altitud_ft: Option<i64>,
    pub altitud_min_ft: Option<i64>,
    pub altitud_max_ft: Option<i64>,
    pub posicion: Option<(f64, f64)>,
    pub ts_posicion: Option<i64>,
    pub posiciones: i64,
    pub velocidad_kt: Option<f64>,
    pub rumbo: Option<f64>,
    pub vertical_fpm: Option<i64>,
    pub codigo: Option<String>,
    pub distancia_km: Option<f64>,
    pub marcacion: Option<f64>,
    pub distancia_max_km: Option<f64>,
}

/// Qué dejó un volcado de aviones en la base.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResumenAviones {
    pub nuevos: usize,
    pub repetidos: usize,
    pub puntos: usize,
}

/// El RDS guardado de una estación.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RdsGuardado {
    pub frecuencia_hz: i64,
    pub pi: Option<String>,
    pub ps: Option<String>,
    pub pty: Option<i64>,
    pub rt: Option<String>,
    pub ct: Option<String>,
    pub calidad: Option<f64>,
    pub primera_vez: i64,
    pub ultima_vez: i64,
    pub veces: i64,
    pub origen: String,
}

pub fn ahora() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Debug, PartialEq)]
pub struct Resumen {
    pub nuevos: usize,
    pub repetidos: usize,
}

/// Cómo quedó un contacto del barrido frente a su historia.
#[derive(Debug, Clone, PartialEq)]
pub struct Alta {
    /// Posición del contacto en la lista que se guardó.
    pub indice: usize,
    pub id: i64,
    pub canal_hz: i64,
    pub nuevo: bool,
    /// Veces visto, contando esta.
    pub veces: i64,
    /// Su potencia máxima antes de este barrido.
    pub pico_previo_db: Option<f64>,
    /// Todavía no tiene grabación.
    pub sin_grabar: bool,
    pub intentos: i64,
}

/// Una fila del directorio: todo lo que se sabe de una frecuencia de un plan.
#[derive(Debug, Clone)]
pub struct Frecuencia {
    pub hz: i64,
    pub ancho_hz: i64,
    pub ancho_medido_hz: Option<i64>,
    pub clase: String,
    pub huella: Option<String>,
    pub veces: i64,
    pub primera_vuelta: Option<i64>,
    pub ultima_vuelta: Option<i64>,
    pub primera_vez: i64,
    pub ultima_vez: i64,
    pub pico_db: f64,
    pub snr_db: f64,
    pub ausente: bool,
    /// Veces que se intentó grabar.
    pub intentos: i64,
    pub grabaciones: i64,
    pub ultima_grabacion: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Anomalia {
    pub ts: i64,
    pub tipo: String,
    pub plan: String,
    pub hz: i64,
    pub detalle: String,
}

/// Una caída del receptor, como quedó en la base.
#[derive(Debug, Clone, PartialEq)]
pub struct Caida {
    pub id: i64,
    pub ts: i64,
    pub sintoma: String,
    pub detalle: String,
    pub antes: String,
    pub intentado: String,
    pub peldano: i64,
    pub en_bus: Option<bool>,
    pub volvio: bool,
    pub segundos: Option<f64>,
}

/// Un boletín de alerta al momento de registrarlo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Boletin {
    pub ts: i64,
    pub frecuencia_hz: f64,
    pub nivel_db: f64,
    pub segundos: f64,
    /// El encabezado tal como se leyó; puede no cumplir el formato.
    pub same_crudo: Option<String>,
    pub same: Option<crate::same::Same>,
    pub fin_same: bool,
    pub decodificador: Option<String>,
    pub tono: Option<String>,
    pub tono_s: f64,
    pub wav: Option<String>,
    pub bytes: i64,
    pub estado: String,
    pub nota: Option<String>,
}

/// Cómo acabó la grabación de un boletín. Va aparte de `Boletin` porque llegó después; en las
/// filas anteriores a estas columnas todo es `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cierre {
    /// ¿Se oyó el mensaje SAME entero? `si` | `sin-final` | `sin-inicio` | `no-aplica`.
    pub completo: Option<String>,
    /// Por qué se dejó de grabar: `fin-portadora` | `tope` | `interrumpido`.
    pub cierre: Option<String>,
    /// El WAV pasó por los filtros de voz. `None` = sin audio.
    pub limpio: Option<bool>,
}

/// Un boletín como quedó en la base.
#[derive(Debug, Clone, PartialEq)]
pub struct BoletinGuardado {
    pub id: i64,
    pub boletin: Boletin,
    pub texto: Option<String>,
    pub cierre: Cierre,
}

impl Registro {
    pub fn boletin_nuevo(&mut self, b: &Boletin, posicion: Option<(f64, f64)>) -> Result<i64> {
        self.boletin_cerrado(b, &Cierre::default(), posicion)
    }

    /// Registra un boletín junto con cómo acabó su grabación.
    pub fn boletin_cerrado(&mut self, b: &Boletin, c: &Cierre, posicion: Option<(f64, f64)>) -> Result<i64> {
        let s = b.same.as_ref();
        self.db.execute(
            "INSERT INTO boletines (ts, frecuencia_hz, nivel_db, segundos, same, origen, evento, zonas, vigencia_min, emision, emisora, fin_same,
                                    decodificador, tono, tono_s, wav, bytes, estado, nota, lat, lon, completo, cierre, limpio)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
            params![
                b.ts,
                b.frecuencia_hz.round() as i64,
                b.nivel_db,
                b.segundos,
                b.same_crudo,
                s.map(|s| s.origen.clone()),
                s.map(|s| s.evento.clone()),
                s.map(|s| s.zonas.join(" ")),
                s.map(|s| s.vigencia_min),
                s.map(|s| s.emision()),
                s.map(|s| s.emisora.clone()),
                b.fin_same,
                b.decodificador,
                b.tono,
                b.tono.as_ref().map(|_| b.tono_s),
                b.wav,
                b.bytes,
                b.estado,
                b.nota,
                posicion.map(|p| p.0),
                posicion.map(|p| p.1),
                c.completo,
                c.cierre,
                c.limpio,
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Cómo va (o cómo acabó) la transcripción de un boletín.
    pub fn boletin_estado(&mut self, id: i64, estado: &str, texto: Option<&str>, nota: Option<&str>, segundos: Option<f64>, modelo: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE boletines SET estado = ?2, texto = COALESCE(?3, texto), nota = ?4, transcrito_s = COALESCE(?5, transcrito_s), modelo = COALESCE(?6, modelo) WHERE id = ?1",
            params![id, estado, texto, nota, segundos, modelo],
        )?;
        Ok(())
    }

    /// El audio de un boletín ya no está (se borró por el tope): la fila se queda, sin ruta.
    pub fn boletin_sin_audio(&mut self, id: i64) -> Result<()> {
        self.db.execute("UPDATE boletines SET wav = NULL, bytes = 0 WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn bytes_boletines(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COALESCE(SUM(bytes), 0) FROM boletines WHERE wav IS NOT NULL", [], |f| f.get(0))?)
    }

    pub fn total_boletines(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM boletines", [], |f| f.get(0))?)
    }

    /// Audios que se pueden borrar para hacer sitio, del más viejo al más nuevo: los que no traen
    /// SAME ni tono de atención y ya no esperan transcripción. (id, ruta, bytes)
    pub fn boletines_descartables(&self, limite: i64) -> Result<Vec<(i64, String, i64)>> {
        let mut q = self.db.prepare(
            "SELECT id, wav, bytes FROM boletines WHERE wav IS NOT NULL AND same IS NULL AND tono IS NULL AND estado NOT IN ('pendiente', 'transcribiendo') ORDER BY ts, id LIMIT ?1",
        )?;
        let filas = q.query_map([limite], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(filas)
    }

    /// Boletines que se quedaron esperando transcripción (dogma se cerró antes). (id, ruta, con SAME o tono)
    pub fn boletines_pendientes(&self) -> Result<Vec<(i64, String, bool)>> {
        let mut q = self.db.prepare("SELECT id, wav, same IS NOT NULL OR tono IS NOT NULL FROM boletines WHERE wav IS NOT NULL AND estado IN ('pendiente', 'transcribiendo') ORDER BY ts, id")?;
        let filas = q.query_map([], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(filas)
    }

    /// Los boletines más recientes, primero el último.
    pub fn boletines(&self, limite: i64) -> Result<Vec<BoletinGuardado>> {
        let mut q = self.db.prepare(
            "SELECT id, ts, frecuencia_hz, nivel_db, segundos, same, fin_same, decodificador, tono, tono_s, wav, bytes, estado, nota, texto, completo, cierre, limpio FROM boletines ORDER BY ts DESC, id DESC LIMIT ?1",
        )?;
        let filas = q
            .query_map([limite], |f| {
                let crudo: Option<String> = f.get(5)?;
                Ok(BoletinGuardado {
                    id: f.get(0)?,
                    boletin: Boletin {
                        ts: f.get(1)?,
                        frecuencia_hz: f.get::<_, i64>(2)? as f64,
                        nivel_db: f.get(3)?,
                        segundos: f.get(4)?,
                        same: crudo.as_deref().and_then(crate::same::desglosar),
                        same_crudo: crudo,
                        fin_same: f.get(6)?,
                        decodificador: f.get(7)?,
                        tono: f.get(8)?,
                        tono_s: f.get::<_, Option<f64>>(9)?.unwrap_or(0.0),
                        wav: f.get(10)?,
                        bytes: f.get(11)?,
                        estado: f.get(12)?,
                        nota: f.get(13)?,
                    },
                    texto: f.get(14)?,
                    cierre: Cierre { completo: f.get(15)?, cierre: f.get(16)?, limpio: f.get(17)? },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(filas)
    }

    pub fn abrir(ruta: &str) -> Result<Self> {
        let db = Connection::open(ruta)
            .with_context(|| format!("no se pudo abrir la base {ruta}. Revisa permisos y espacio en disco"))?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        Self::preparar(db)
    }

    /// La base en solo lectura y sin preparar el esquema: para quien solo consulta (el control,
    /// al pedirle la traza de un avión o el RDS guardado) sin estorbarle a quien escribe.
    pub fn abrir_lectura(ruta: &std::path::Path) -> Result<Self> {
        let db = Connection::open_with_flags(ruta, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .with_context(|| format!("no se pudo abrir la base {} para leer", ruta.display()))?;
        db.busy_timeout(std::time::Duration::from_secs(2))?;
        Ok(Registro { db })
    }

    pub fn en_memoria() -> Result<Self> {
        Self::preparar(Connection::open_in_memory()?)
    }

    fn preparar(db: Connection) -> Result<Self> {
        db.execute_batch(ESQUEMA)?;
        for (tabla, columna, tipo) in COLUMNAS_NUEVAS {
            let existe: bool = db.query_row(
                "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                params![tabla, columna],
                |f| Ok(f.get::<_, i64>(0)? > 0),
            )?;
            if !existe {
                db.execute_batch(&format!("ALTER TABLE {tabla} ADD COLUMN {columna} {tipo}"))?;
            }
        }
        Self::sembrar_aeronaves(&db)?;
        preparar_ganancia(&db)?;
        Ok(Registro { db })
    }

    /// Una base anterior a la tabla `aeronaves` ya conoce aviones: los que el turno `adsb` dejó en
    /// `emisores` (solo la dirección). Se copian una vez, con su país, para que no empiece vacía.
    /// De `emisores` no se borra ni se cambia nada.
    fn sembrar_aeronaves(db: &Connection) -> Result<()> {
        if db.query_row("SELECT COUNT(*) FROM aeronaves", [], |f| f.get::<_, i64>(0))? > 0 {
            return Ok(());
        }
        let viejos: Vec<(String, i64, i64, i64)> = {
            let mut q = db.prepare("SELECT identificador, primera_vez, ultima_vez, veces_visto FROM emisores WHERE protocolo = 'adsb'")?;
            let filas = q.query_map([], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)))?;
            filas.collect::<rusqlite::Result<_>>()?
        };
        for (icao, primera, ultima, veces) in viejos.iter().filter(|v| crate::adsb::icao_valido(&v.0)) {
            db.execute(
                "INSERT OR IGNORE INTO aeronaves (icao, pais, primera_vez, ultima_vez, veces_visto) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![icao, crate::adsb::pais_de_texto(icao), primera, ultima, veces],
            )?;
        }
        Ok(())
    }

    // ------------------------------------------------------------- RDS

    /// Guarda lo que se leyó del RDS de una estación. Lo que no llegó esta vez se queda como
    /// estaba (un nombre que no alcanzó a llegar no borra el que ya se tenía). Sin PI ni nombre
    /// no se guarda nada: no hay de quién.
    pub fn guardar_rds(&mut self, ts: i64, hz: f64, l: &crate::rds::Lectura, origen: &str) -> Result<bool> {
        if l.pi.is_none() && l.ps.is_none() {
            return Ok(false);
        }
        use crate::rds::{del_aire, MAX_PS, MAX_RT};
        let rt = l.rt_completo.as_deref().or(l.rt.as_deref()).map(|t| del_aire(t, MAX_RT)).filter(|t| !t.is_empty());
        self.db.execute(
            "INSERT INTO rds (frecuencia_hz, pi, ps, pty, rt, ct, calidad, primera_vez, ultima_vez, veces, origen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 1, ?9)
             ON CONFLICT(frecuencia_hz) DO UPDATE SET pi = COALESCE(excluded.pi, pi), ps = COALESCE(excluded.ps, ps), pty = COALESCE(excluded.pty, pty),
             rt = COALESCE(excluded.rt, rt), ct = COALESCE(excluded.ct, ct), calidad = excluded.calidad, ultima_vez = excluded.ultima_vez, veces = veces + 1, origen = excluded.origen",
            params![
                crate::rds::clave_hz(hz),
                l.pi.map(|p| format!("{p:04X}")),
                l.ps.as_deref().map(|p| del_aire(p, MAX_PS)).filter(|p| !p.is_empty()),
                l.pty.map(|p| p as i64),
                rt,
                l.ct.as_deref().map(|c| del_aire(c, 60)),
                (l.calidad() * 10.0).round() / 10.0,
                ts,
                origen,
            ],
        )?;
        Ok(true)
    }

    /// Las estaciones con RDS guardado, la oída más recientemente primero.
    pub fn rds_estaciones(&self, limite: i64) -> Result<Vec<RdsGuardado>> {
        let mut q = self.db.prepare("SELECT frecuencia_hz, pi, ps, pty, rt, ct, calidad, primera_vez, ultima_vez, veces, origen FROM rds ORDER BY ultima_vez DESC, frecuencia_hz LIMIT ?1")?;
        let filas = q.query_map(params![limite], |f| {
            Ok(RdsGuardado {
                frecuencia_hz: f.get(0)?,
                pi: f.get(1)?,
                ps: f.get(2)?,
                pty: f.get(3)?,
                rt: f.get(4)?,
                ct: f.get(5)?,
                calidad: f.get(6)?,
                primera_vez: f.get(7)?,
                ultima_vez: f.get(8)?,
                veces: f.get(9)?,
                origen: f.get(10)?,
            })
        })?;
        Ok(filas.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ------------------------------------------------------------- aviones (ADS-B)

    /// Guarda lo que el rastreador juntó desde el último volcado, en una sola transacción, y
    /// recorta la traza: por avión, por antigüedad y en total. `ts` es la hora actual.
    pub fn guardar_aeronaves(&mut self, ts: i64, lote: &[crate::adsb::Cambio]) -> Result<ResumenAviones> {
        let mut r = ResumenAviones::default();
        if lote.is_empty() {
            return Ok(r);
        }
        let tx = self.db.transaction()?;
        for c in lote {
            let icao = format!("{:06X}", c.icao & 0xFF_FFFF);
            let existia: bool = tx.query_row("SELECT COUNT(*) FROM aeronaves WHERE icao = ?1", [&icao], |f| Ok(f.get::<_, i64>(0)? > 0))?;
            let (lat, lon, ts_pos) = (c.posicion.map(|p| p.0), c.posicion.map(|p| p.1), c.posicion.map(|p| p.2));
            // Lo que no vino en este volcado no borra lo que ya se sabía. La distancia al deck sí
            // se reemplaza junto con la posición: es de esa posición, no de la anterior.
            tx.execute(
                "INSERT INTO aeronaves (icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, altitud_min_ft, altitud_max_ft,
                                        lat, lon, ts_posicion, posiciones, velocidad_kt, rumbo, vertical_fpm, codigo, distancia_km, marcacion, distancia_max_km)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                 ON CONFLICT(icao) DO UPDATE SET
                     indicativo = COALESCE(excluded.indicativo, indicativo),
                     categoria = COALESCE(excluded.categoria, categoria),
                     pais = COALESCE(excluded.pais, pais),
                     primera_vez = MIN(primera_vez, excluded.primera_vez),
                     ultima_vez = MAX(ultima_vez, excluded.ultima_vez),
                     veces_visto = veces_visto + excluded.veces_visto,
                     altitud_ft = COALESCE(excluded.altitud_ft, altitud_ft),
                     altitud_min_ft = MIN(COALESCE(altitud_min_ft, excluded.altitud_min_ft), COALESCE(excluded.altitud_min_ft, altitud_min_ft)),
                     altitud_max_ft = MAX(COALESCE(altitud_max_ft, excluded.altitud_max_ft), COALESCE(excluded.altitud_max_ft, altitud_max_ft)),
                     distancia_km = CASE WHEN excluded.lat IS NULL THEN distancia_km ELSE excluded.distancia_km END,
                     marcacion = CASE WHEN excluded.lat IS NULL THEN marcacion ELSE excluded.marcacion END,
                     lat = COALESCE(excluded.lat, lat),
                     lon = COALESCE(excluded.lon, lon),
                     ts_posicion = COALESCE(excluded.ts_posicion, ts_posicion),
                     posiciones = posiciones + excluded.posiciones,
                     velocidad_kt = COALESCE(excluded.velocidad_kt, velocidad_kt),
                     rumbo = COALESCE(excluded.rumbo, rumbo),
                     vertical_fpm = COALESCE(excluded.vertical_fpm, vertical_fpm),
                     codigo = COALESCE(excluded.codigo, codigo),
                     distancia_max_km = MAX(COALESCE(distancia_max_km, excluded.distancia_max_km), COALESCE(excluded.distancia_max_km, distancia_max_km))",
                params![
                    icao,
                    c.indicativo.as_deref().filter(|i| crate::adsb::indicativo_valido(i)),
                    c.categoria,
                    crate::adsb::pais(c.icao),
                    c.primera,
                    c.ultima,
                    c.mensajes as i64,
                    c.altitud_ft,
                    c.altitud_min_ft,
                    c.altitud_max_ft,
                    lat,
                    lon,
                    ts_pos,
                    c.posiciones,
                    c.velocidad_kt,
                    c.rumbo,
                    c.vertical_fpm,
                    c.codigo.as_deref().filter(|k| crate::adsb::codigo_valido(k)),
                    c.distancia_km,
                    c.marcacion,
                    c.distancia_max_km,
                ],
            )?;
            if existia {
                r.repetidos += 1;
            } else {
                r.nuevos += 1;
            }
            for p in &c.puntos {
                tx.execute(
                    "INSERT INTO aeronaves_puntos (icao, ts, lat, lon, altitud_ft, velocidad_kt, rumbo) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![icao, p.ts, p.lat, p.lon, p.altitud_ft, p.velocidad_kt, p.rumbo],
                )?;
                r.puntos += 1;
            }
            if !c.puntos.is_empty() {
                tx.execute(
                    "DELETE FROM aeronaves_puntos WHERE icao = ?1 AND id NOT IN (SELECT id FROM aeronaves_puntos WHERE icao = ?1 ORDER BY ts DESC, id DESC LIMIT ?2)",
                    params![icao, MAX_PUNTOS_POR_AVION],
                )?;
            }
        }
        if r.puntos > 0 {
            tx.execute("DELETE FROM aeronaves_puntos WHERE ts < ?1", [ts - MAX_DIAS_PUNTOS * 86_400])?;
            tx.execute("DELETE FROM aeronaves_puntos WHERE id <= (SELECT id FROM aeronaves_puntos ORDER BY id DESC LIMIT 1 OFFSET ?1)", [MAX_PUNTOS])?;
        }
        tx.commit()?;
        Ok(r)
    }

    /// (aviones en la base, cuántos con alguna posición).
    pub fn total_aeronaves(&self) -> Result<(i64, i64)> {
        Ok(self.db.query_row("SELECT COUNT(*), COUNT(lat) FROM aeronaves", [], |f| Ok((f.get(0)?, f.get(1)?)))?)
    }

    pub fn total_puntos(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM aeronaves_puntos", [], |f| f.get(0))?)
    }

    /// Un avión por su dirección ICAO (seis dígitos hex en mayúsculas).
    pub fn aeronave(&self, icao: &str) -> Result<Option<Aeronave>> {
        let fila = self.db.query_row(
            "SELECT icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, altitud_min_ft, altitud_max_ft, lat, lon, ts_posicion,
                    posiciones, velocidad_kt, rumbo, vertical_fpm, codigo, distancia_km, marcacion, distancia_max_km FROM aeronaves WHERE icao = ?1",
            [icao],
            |f| {
                let (lat, lon): (Option<f64>, Option<f64>) = (f.get(10)?, f.get(11)?);
                Ok(Aeronave {
                    icao: f.get(0)?,
                    indicativo: f.get(1)?,
                    categoria: f.get(2)?,
                    pais: f.get(3)?,
                    primera_vez: f.get(4)?,
                    ultima_vez: f.get(5)?,
                    veces: f.get(6)?,
                    altitud_ft: f.get(7)?,
                    altitud_min_ft: f.get(8)?,
                    altitud_max_ft: f.get(9)?,
                    posicion: lat.zip(lon),
                    ts_posicion: f.get(12)?,
                    posiciones: f.get(13)?,
                    velocidad_kt: f.get(14)?,
                    rumbo: f.get(15)?,
                    vertical_fpm: f.get(16)?,
                    codigo: f.get(17)?,
                    distancia_km: f.get(18)?,
                    marcacion: f.get(19)?,
                    distancia_max_km: f.get(20)?,
                })
            },
        );
        match fila {
            Ok(a) => Ok(Some(a)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// La traza de un avión, del punto más viejo al más nuevo.
    pub fn puntos_de(&self, icao: &str) -> Result<Vec<crate::adsb::Punto>> {
        let mut q = self.db.prepare("SELECT ts, lat, lon, altitud_ft, velocidad_kt, rumbo FROM aeronaves_puntos WHERE icao = ?1 ORDER BY ts, id")?;
        let filas = q.query_map([icao], |f| Ok(crate::adsb::Punto { ts: f.get(0)?, lat: f.get(1)?, lon: f.get(2)?, altitud_ft: f.get(3)?, velocidad_kt: f.get(4)?, rumbo: f.get(5)? }))?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Abre una caída del receptor y devuelve su fila.
    pub fn caida_abrir(&mut self, ts: i64, r: &crate::recuperar::EstadoRadio) -> Result<i64> {
        self.db.execute(
            "INSERT INTO caidas_radio (ts, sintoma, detalle, antes, intentado, peldano, en_bus) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ts, r.sintoma.map_or("", |s| s.clave()), r.detalle, r.antes, r.intentado(), r.peldano.map_or(1, |p| p.numero()), r.en_bus],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Pone al día una caída abierta: lo intentado y el peldaño más alto. Con `volvio`, la cierra.
    pub fn caida_actualizar(&mut self, id: i64, r: &crate::recuperar::EstadoRadio, volvio: Option<f64>) -> Result<()> {
        self.db.execute(
            "UPDATE caidas_radio SET intentado = ?2, peldano = MAX(peldano, ?3), en_bus = COALESCE(?4, en_bus),
                    sintoma = CASE WHEN ?5 = '' THEN sintoma ELSE ?5 END, volvio = ?6, segundos = ?7 WHERE id = ?1",
            params![id, r.intentado(), r.peldano.map_or(1, |p| p.numero()), r.en_bus, r.sintoma.map_or("", |s| s.clave()), volvio.is_some(), volvio],
        )?;
        Ok(())
    }

    pub fn total_caidas(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM caidas_radio", [], |f| f.get(0))?)
    }

    /// Las caídas más recientes primero.
    pub fn caidas(&self, limite: i64) -> Result<Vec<Caida>> {
        let mut s = self.db.prepare(
            "SELECT id, ts, sintoma, detalle, antes, intentado, peldano, en_bus, volvio, segundos FROM caidas_radio ORDER BY id DESC LIMIT ?1",
        )?;
        let filas = s.query_map([limite], |f| {
            Ok(Caida {
                id: f.get(0)?,
                ts: f.get(1)?,
                sintoma: f.get(2)?,
                detalle: f.get(3)?,
                antes: f.get(4)?,
                intentado: f.get(5)?,
                peldano: f.get(6)?,
                en_bus: f.get(7)?,
                volvio: f.get(8)?,
                segundos: f.get(9)?,
            })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Guarda los contactos de un barrido. Ver `guardar_detallado`.
    pub fn guardar(
        &mut self,
        plan: &str,
        paso_hz: f64,
        ts: i64,
        contactos: &[(Contacto, &str)],
        posicion: Option<(f64, f64)>,
    ) -> Result<Resumen> {
        Ok(self.guardar_detallado(plan, paso_hz, ts, contactos, posicion)?.0)
    }

    /// Guarda los contactos de un barrido sin saber con qué ganancia se midieron. Ver
    /// `guardar_con_ganancia`.
    pub fn guardar_detallado(
        &mut self,
        plan: &str,
        paso_hz: f64,
        ts: i64,
        contactos: &[(Contacto, &str)],
        posicion: Option<(f64, f64)>,
    ) -> Result<(Resumen, Vec<Alta>, i64)> {
        self.guardar_con_ganancia(plan, paso_hz, ts, contactos, posicion, None)
    }

    /// Guarda los contactos de un barrido en una sola transacción y cuenta el barrido del plan.
    /// `posicion` es la vigente del GPS (lat, lon) o `None`: sin fix se guarda NULL, nunca una vieja.
    /// Devuelve además cómo quedó cada contacto frente a su historia y el número de barrido del plan.
    ///
    /// `ganancia_db`: con qué ganancia se barrió, si se sabe. La potencia depende de ella, así
    /// que cada avistamiento la lleva al lado y el máximo de cada contacto se guarda además
    /// referido a la ganancia (dB menos ganancia). Con eso `Alta::pico_previo_db` sale ya
    /// llevado a la ganancia de ahora: cambiar la ganancia de un plan no produce una anomalía
    /// de potencia. Sin ganancia conocida (`None`) todo se compara en crudo, como siempre.
    pub fn guardar_con_ganancia(
        &mut self,
        plan: &str,
        paso_hz: f64,
        ts: i64,
        contactos: &[(Contacto, &str)],
        posicion: Option<(f64, f64)>,
        ganancia_db: Option<f64>,
    ) -> Result<(Resumen, Vec<Alta>, i64)> {
        let (lat, lon) = (posicion.map(|p| p.0), posicion.map(|p| p.1));
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO barridos (plan, vueltas) VALUES (?1, 1) ON CONFLICT(plan) DO UPDATE SET vueltas = vueltas + 1",
            params![plan],
        )?;
        let vuelta: i64 = tx.query_row("SELECT vueltas FROM barridos WHERE plan = ?1", params![plan], |f| f.get(0))?;
        let mut r = Resumen { nuevos: 0, repetidos: 0 };
        let mut altas = Vec::with_capacity(contactos.len());
        for (indice, (c, clase)) in contactos.iter().enumerate() {
            let canal = ((c.centro_hz / paso_hz).round() * paso_hz) as i64;
            let ancho = c.ancho_hz.round() as i64;
            // Una señal más ancha que un canal no cae siempre en el mismo: se corre o el barrido la
            // centra distinto. Si su centro queda dentro del ancho de un contacto que ya existe, es
            // ese contacto (visto con el NESDR el 2026-11-28: una señal de ~600 kHz en 997 MHz
            // cambiaba de canal en cada barrido y se registraba como nueva).
            let previo: Option<(i64, i64, f64, bool, i64, i64, Option<f64>)> = tx
                .query_row(
                    "SELECT id, veces_visto, potencia_max_db, huella IS NULL, intentos, frecuencia_hz, potencia_ref_max_db FROM contactos
                     WHERE plan = ?1
                       AND (frecuencia_hz = ?2
                            OR (?3 > ?4 AND ABS(frecuencia_hz - ?2) * 2 <= MAX(ancho_hz, COALESCE(ancho_medido_hz, 0), ?3)))
                     ORDER BY ABS(frecuencia_hz - ?2) LIMIT 1",
                    params![plan, canal, ancho, paso_hz.round() as i64],
                    |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?, f.get(4)?, f.get(5)?, f.get(6)?)),
                )
                .ok();
            let alta = match previo {
                Some((id, veces, pico_crudo, sin_grabar, intentos, canal, pico_ref)) => {
                    // El máximo anterior, llevado a la ganancia de ahora. Un contacto anterior a
                    // este cambio no tiene máximo referido: se supone medido con la ganancia de
                    // ahora, que es lo que pasa mientras la ganancia no cambie.
                    let (pico_previo, referido) = match ganancia_db {
                        Some(g) => {
                            let previo = pico_ref.unwrap_or(pico_crudo - g);
                            (previo + g, Some(previo.max(c.pico_db as f64 - g)))
                        }
                        None => (pico_crudo, pico_ref),
                    };
                    tx.execute(
                        "UPDATE contactos SET ultima_vez = ?2, veces_visto = veces_visto + 1,
                             ancho_hz = MAX(ancho_hz, ?3), potencia_max_db = MAX(potencia_max_db, ?4),
                             snr_max_db = MAX(snr_max_db, ?5), clase = ?6,
                             primera_vuelta = COALESCE(primera_vuelta, ?7), ultima_vuelta = ?7, ausente = 0,
                             potencia_ref_max_db = ?8
                         WHERE id = ?1",
                        params![id, ts, ancho, c.pico_db as f64, c.snr_db as f64, clase, vuelta, referido],
                    )?;
                    r.repetidos += 1;
                    Alta { indice, id, canal_hz: canal, nuevo: false, veces: veces + 1, pico_previo_db: Some(pico_previo), sin_grabar, intentos }
                }
                None => {
                    tx.execute(
                        "INSERT INTO contactos (plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez,
                                                veces_visto, potencia_max_db, snr_max_db, primera_vuelta, ultima_vuelta, potencia_ref_max_db)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 1, ?6, ?7, ?8, ?8, ?9)",
                        params![plan, canal, ancho, clase, ts, c.pico_db as f64, c.snr_db as f64, vuelta, ganancia_db.map(|g| c.pico_db as f64 - g)],
                    )?;
                    r.nuevos += 1;
                    Alta { indice, id: tx.last_insert_rowid(), canal_hz: canal, nuevo: true, veces: 1, pico_previo_db: None, sin_grabar: true, intentos: 0 }
                }
            };
            tx.execute(
                "INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db, lat, lon, ganancia_db)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![alta.id, ts, c.centro_hz.round() as i64, ancho, c.pico_db as f64, c.snr_db as f64, lat, lon, ganancia_db],
            )?;
            altas.push(alta);
        }
        tx.commit()?;
        Ok((r, altas, vuelta))
    }

    /// Actualiza la historia del piso de un salto. Devuelve cuánto subió sobre su media si es una
    /// subida anómala que empieza ahora; mientras dure, la media no se contamina con ella.
    pub fn piso(&mut self, plan: &str, centro_hz: f64, db: f64, aprendizaje: i64, salto_db: f64) -> Result<Option<f64>> {
        let centro = centro_hz.round() as i64;
        let previo: Option<(i64, f64, f64, bool)> = self
            .db
            .query_row("SELECT n, media_db, m2, alerta FROM pisos WHERE plan = ?1 AND centro_hz = ?2", params![plan, centro], |f| {
                Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?))
            })
            .ok();
        let Some((n, media, m2, alerta)) = previo else {
            self.db.execute("INSERT INTO pisos (plan, centro_hz, n, media_db, m2) VALUES (?1, ?2, 1, ?3, 0)", params![plan, centro, db])?;
            return Ok(None);
        };
        let desviacion = if n > 1 { (m2 / (n - 1) as f64).sqrt() } else { 0.0 };
        if n >= aprendizaje && db > media + salto_db.max(3.0 * desviacion) {
            self.db.execute("UPDATE pisos SET alerta = 1 WHERE plan = ?1 AND centro_hz = ?2", params![plan, centro])?;
            return Ok((!alerta).then_some(db - media));
        }
        let n1 = n + 1;
        let media1 = media + (db - media) / n1 as f64;
        self.db.execute(
            "UPDATE pisos SET n = ?3, media_db = ?4, m2 = ?5, alerta = 0 WHERE plan = ?1 AND centro_hz = ?2",
            params![plan, centro, n1, media1, m2 + (db - media) * (db - media1)],
        )?;
        Ok(None)
    }

    /// Señales habituales del plan que llevan `ausencia` barridos sin verse. Cada una se devuelve
    /// una sola vez: queda marcada hasta que reaparezca. (frecuencia, veces vista, presencia 0–1)
    pub fn ausentes(&mut self, plan: &str, vuelta: i64, aprendizaje: i64, presencia: f64, ausencia: i64) -> Result<Vec<(i64, i64, f64)>> {
        let tx = self.db.transaction()?;
        let filas: Vec<(i64, i64, i64, f64)> = {
            let mut q = tx.prepare(
                "SELECT id, frecuencia_hz, veces_visto, veces_visto * 1.0 / (ultima_vuelta - primera_vuelta + 1)
                 FROM contactos
                 WHERE plan = ?1 AND ausente = 0 AND primera_vuelta IS NOT NULL
                   AND veces_visto >= ?2
                   AND veces_visto * 1.0 / (ultima_vuelta - primera_vuelta + 1) >= ?3
                   AND ?4 - ultima_vuelta >= ?5
                 ORDER BY frecuencia_hz",
            )?;
            let filas = q.query_map(params![plan, aprendizaje, presencia, vuelta, ausencia], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)))?;
            filas.collect::<rusqlite::Result<_>>()?
        };
        for (id, ..) in &filas {
            tx.execute("UPDATE contactos SET ausente = 1 WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(filas.into_iter().map(|(_, hz, veces, pres)| (hz, veces, pres)).collect())
    }

    pub fn anomalia(&mut self, ts: i64, tipo: &str, plan: &str, hz: f64, detalle: &str, posicion: Option<(f64, f64)>) -> Result<()> {
        self.db.execute(
            "INSERT INTO anomalias (ts, tipo, plan, frecuencia_hz, detalle, lat, lon) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ts, tipo, plan, hz.round() as i64, detalle, posicion.map(|p| p.0), posicion.map(|p| p.1)],
        )?;
        Ok(())
    }

    /// La señal ya no estaba al resintonizar: cuenta el intento para no insistir sin fin.
    pub fn escucha(&mut self, plan: &str, e: &crate::seguir::Estancia, posicion: Option<(f64, f64)>) -> Result<()> {
        self.db.execute(
            "INSERT INTO escuchas (ts, plan, frecuencia_hz, nombre, segundos, presente_s, maximo_db, salida, lat, lon)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                e.ts,
                plan,
                e.senal.hz().round() as i64,
                e.senal.nombre,
                e.segundos,
                e.presente_s,
                e.maximo_db.map(|d| d as f64),
                e.salida.rotulo(),
                posicion.map(|p| p.0),
                posicion.map(|p| p.1)
            ],
        )?;
        Ok(())
    }

    pub fn total_escuchas(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM escuchas", [], |f| f.get(0))?)
    }

    pub fn anotar_intento(&mut self, contacto_id: i64) -> Result<()> {
        self.db.execute("UPDATE contactos SET intentos = intentos + 1 WHERE id = ?1", params![contacto_id])?;
        Ok(())
    }

    pub fn anotar_grabacion(&mut self, contacto_id: i64, ts: i64, ruta: &str, c: &crate::captura::Captura, bytes: u64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO grabaciones (contacto_id, ts, ruta, frecuencia_hz, ancho_hz, tasa_hz, segundos, snr_db, ocupacion, huella, bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                contacto_id,
                ts,
                ruta,
                c.frecuencia_hz.round() as i64,
                c.medida.ancho_hz.round() as i64,
                c.tasa_hz.round() as i64,
                c.segundos(),
                c.medida.snr_db as f64,
                c.huella.ocupacion,
                c.huella.clase,
                bytes as i64
            ],
        )?;
        tx.execute(
            "UPDATE contactos SET huella = ?2, ancho_medido_hz = ?3, intentos = intentos + 1 WHERE id = ?1",
            params![contacto_id, c.huella.clase, c.medida.ancho_hz.round() as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// El canal resultó ser parte de una señal más ancha que ya se grabó: se anota qué es para
    /// no grabarla otra vez desde este canal.
    pub fn anotar_parte(&mut self, contacto_id: i64, huella: &str, ancho_hz: f64) -> Result<()> {
        self.db.execute(
            "UPDATE contactos SET huella = ?2, ancho_medido_hz = ?3 WHERE id = ?1",
            params![contacto_id, huella, ancho_hz.round() as i64],
        )?;
        Ok(())
    }

    pub fn bytes_grabados(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COALESCE(SUM(bytes), 0) FROM grabaciones", [], |f| f.get(0))?)
    }

    pub fn total_grabaciones(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM grabaciones", [], |f| f.get(0))?)
    }

    // ------------------------------------------------------------- lecturas para el directorio

    /// (plan, barridos, piso medio en dB).
    pub fn planes_barridos(&self) -> Result<Vec<(String, i64, Option<f64>)>> {
        let mut q = self.db.prepare(
            "SELECT b.plan, b.vueltas, (SELECT AVG(media_db) FROM pisos p WHERE p.plan = b.plan) FROM barridos b ORDER BY b.plan",
        )?;
        let filas = q.query_map([], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    pub fn frecuencias(&self, plan: &str) -> Result<Vec<Frecuencia>> {
        let mut q = self.db.prepare(
            "SELECT c.frecuencia_hz, c.ancho_hz, c.ancho_medido_hz, c.clase, c.huella, c.veces_visto,
                    c.primera_vuelta, c.ultima_vuelta, c.primera_vez, c.ultima_vez, c.potencia_max_db, c.snr_max_db, c.ausente,
                    c.intentos,
                    (SELECT COUNT(*) FROM grabaciones g WHERE g.contacto_id = c.id),
                    (SELECT ruta FROM grabaciones g WHERE g.contacto_id = c.id ORDER BY g.id DESC LIMIT 1)
             FROM contactos c WHERE c.plan = ?1 ORDER BY c.frecuencia_hz",
        )?;
        let filas = q.query_map(params![plan], |f| {
            Ok(Frecuencia {
                hz: f.get(0)?,
                ancho_hz: f.get(1)?,
                ancho_medido_hz: f.get(2)?,
                clase: f.get(3)?,
                huella: f.get(4)?,
                veces: f.get(5)?,
                primera_vuelta: f.get(6)?,
                ultima_vuelta: f.get(7)?,
                primera_vez: f.get(8)?,
                ultima_vez: f.get(9)?,
                pico_db: f.get(10)?,
                snr_db: f.get(11)?,
                ausente: f.get(12)?,
                intentos: f.get(13)?,
                grabaciones: f.get(14)?,
                ultima_grabacion: f.get(15)?,
            })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Las últimas anomalías, la más reciente primero. Con `plan`, solo las de ese plan.
    pub fn anomalias(&self, plan: Option<&str>, limite: i64) -> Result<Vec<Anomalia>> {
        let mut q = self.db.prepare(
            "SELECT ts, tipo, plan, frecuencia_hz, detalle FROM anomalias WHERE ?1 IS NULL OR plan = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let filas = q.query_map(params![plan, limite], |f| {
            Ok(Anomalia { ts: f.get(0)?, tipo: f.get(1)?, plan: f.get(2)?, hz: f.get(3)?, detalle: f.get(4)? })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    pub fn total_anomalias(&self, plan: &str) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM anomalias WHERE plan = ?1", params![plan], |f| f.get(0))?)
    }

    /// Guarda los emisores que identificó un turno o una sonda. `frecuencia_defecto` se usa cuando
    /// el decodificador no reporta la suya. Con `posicion` (la vigente del GPS) se anota dónde se
    /// oyó al emisor más fuerte; sin ella, la que ya tuviera no se toca.
    pub fn guardar_emisores(
        &mut self,
        protocolo: &str,
        ts: i64,
        mensajes: &[crate::turnos::Mensaje],
        frecuencia_defecto: Option<f64>,
        posicion: Option<(f64, f64)>,
    ) -> Result<Resumen> {
        let tx = self.db.transaction()?;
        let mut r = Resumen { nuevos: 0, repetidos: 0 };
        for m in mensajes {
            let hz = m.frecuencia_hz.or(frecuencia_defecto).map(|f| f.round() as i64);
            let cambiados = tx.execute(
                "UPDATE emisores SET ultima_vez = ?3, veces_visto = veces_visto + 1, descripcion = ?5,
                     potencia_max_db = CASE WHEN ?4 IS NULL THEN potencia_max_db
                                            WHEN potencia_max_db IS NULL THEN ?4
                                            ELSE MAX(potencia_max_db, ?4) END
                 WHERE protocolo = ?1 AND identificador = ?2",
                params![protocolo, m.identificador, ts, m.potencia_db, m.descripcion],
            )?;
            if cambiados == 0 {
                tx.execute(
                    "INSERT INTO emisores (protocolo, identificador, descripcion, frecuencia_hz, primera_vez,
                                           ultima_vez, veces_visto, potencia_max_db)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5, 1, ?6)",
                    params![protocolo, m.identificador, m.descripcion, hz, ts, m.potencia_db],
                )?;
                r.nuevos += 1;
            } else {
                r.repetidos += 1;
            }
            if let Some((lat, lon)) = posicion {
                // La potencia máxima ya incluye este mensaje: si la iguala, aquí se oyó más fuerte.
                tx.execute(
                    "UPDATE emisores SET lat = ?3, lon = ?4, ts_posicion = ?5
                     WHERE protocolo = ?1 AND identificador = ?2
                       AND (lat IS NULL OR ?6 IS NULL OR potencia_max_db IS NULL OR ?6 >= potencia_max_db)",
                    params![protocolo, m.identificador, lat, lon, ts, m.potencia_db],
                )?;
            }
        }
        tx.commit()?;
        Ok(r)
    }

    /// Borra los emisores de `protocolo` cuya descripción termina en alguno de `sufijos` y que no
    /// se ven desde antes de `antes_de`. Son seudónimos que ya no van a volver (direcciones BLE
    /// que rotan); de ellos queda solo la cuenta por día en `depurados`. Devuelve cuántos borró.
    pub fn depurar_emisores(&mut self, protocolo: &str, sufijos: &[&str], antes_de: i64) -> Result<usize> {
        let tx = self.db.transaction()?;
        let mut borrados = 0;
        for sufijo in sufijos {
            tx.execute(
                "INSERT INTO depurados (dia, protocolo, filas)
                 SELECT date(ultima_vez, 'unixepoch', 'localtime'), protocolo, COUNT(*) FROM emisores
                 WHERE protocolo = ?1 AND ultima_vez < ?2 AND substr(descripcion, -length(?3)) = ?3
                 GROUP BY 1
                 ON CONFLICT (dia, protocolo) DO UPDATE SET filas = filas + excluded.filas",
                params![protocolo, antes_de, sufijo],
            )?;
            borrados += tx.execute(
                "DELETE FROM emisores WHERE protocolo = ?1 AND ultima_vez < ?2 AND substr(descripcion, -length(?3)) = ?3",
                params![protocolo, antes_de, sufijo],
            )?;
        }
        tx.commit()?;
        Ok(borrados)
    }

    /// (día, filas borradas) de un protocolo, del día más viejo al más nuevo.
    pub fn depurados(&self, protocolo: &str) -> Result<Vec<(String, i64)>> {
        let mut q = self.db.prepare("SELECT dia, filas FROM depurados WHERE protocolo = ?1 ORDER BY dia")?;
        let filas = q.query_map([protocolo], |f| Ok((f.get(0)?, f.get(1)?)))?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Una fila del recorrido. Quien llama solo la manda cuando hay fix.
    pub fn guardar_posicion(&mut self, ts: i64, fix: &crate::sondas::Fix) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO posiciones (ts, lat, lon, alt_m, satelites, hdop) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![ts, fix.lat, fix.lon, fix.alt_m, fix.satelites, fix.hdop],
        )?;
        Ok(())
    }

    pub fn total_posiciones(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM posiciones", [], |f| f.get(0))?)
    }

    /// (descripción, lat, lon) de un emisor.
    pub fn donde(&self, protocolo: &str, identificador: &str) -> Result<(String, Option<f64>, Option<f64>)> {
        Ok(self.db.query_row(
            "SELECT descripcion, lat, lon FROM emisores WHERE protocolo = ?1 AND identificador = ?2",
            params![protocolo, identificador],
            |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)),
        )?)
    }

    /// Posición guardada con el último avistamiento de barrido.
    pub fn ultima_posicion_de_avistamiento(&self) -> Result<Option<(f64, f64)>> {
        Ok(self.db.query_row("SELECT lat, lon FROM avistamientos ORDER BY id DESC LIMIT 1", [], |f| {
            let (lat, lon): (Option<f64>, Option<f64>) = (f.get(0)?, f.get(1)?);
            Ok(lat.zip(lon))
        })?)
    }

    pub fn emisor(&self, protocolo: &str, identificador: &str) -> Result<(i64, Option<f64>)> {
        Ok(self.db.query_row(
            "SELECT veces_visto, potencia_max_db FROM emisores WHERE protocolo = ?1 AND identificador = ?2",
            params![protocolo, identificador],
            |f| Ok((f.get(0)?, f.get(1)?)),
        )?)
    }

    // ------------------------------------------------------------- lecturas para la pantalla

    /// Los emisores vistos más recientemente, de todos los protocolos.
    pub fn emisores_recientes(&self, limite: i64) -> Result<Vec<crate::tablero::Emisor>> {
        let mut q = self.db.prepare(
            "SELECT protocolo, identificador, descripcion, frecuencia_hz, ultima_vez, veces_visto, potencia_max_db
             FROM emisores ORDER BY ultima_vez DESC, id DESC LIMIT ?1",
        )?;
        let filas = q.query_map([limite], |f| {
            Ok(crate::tablero::Emisor {
                protocolo: f.get(0)?,
                identificador: f.get(1)?,
                descripcion: f.get(2)?,
                frecuencia_hz: f.get(3)?,
                ultima_vez: f.get(4)?,
                veces: f.get(5)?,
                potencia_db: f.get(6)?,
            })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// (protocolo, emisores en la base).
    pub fn conteo_emisores(&self) -> Result<Vec<(String, i64)>> {
        let mut q = self.db.prepare("SELECT protocolo, COUNT(*) FROM emisores GROUP BY protocolo ORDER BY protocolo")?;
        let filas = q.query_map([], |f| Ok((f.get(0)?, f.get(1)?)))?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Las últimas posiciones guardadas (lat, lon), de la más vieja a la más nueva.
    pub fn recorrido(&self, limite: i64) -> Result<Vec<(f64, f64)>> {
        let mut q = self.db.prepare("SELECT lat, lon FROM (SELECT ts, lat, lon FROM posiciones ORDER BY ts DESC LIMIT ?1) ORDER BY ts")?;
        let filas = q.query_map([limite], |f| Ok((f.get(0)?, f.get(1)?)))?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    pub fn total_contactos(&self) -> Result<i64> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM contactos", [], |f| f.get(0))?)
    }

    pub fn veces_visto(&self, plan: &str, canal_hz: i64) -> Result<i64> {
        Ok(self.db.query_row(
            "SELECT veces_visto FROM contactos WHERE plan = ?1 AND frecuencia_hz = ?2",
            params![plan, canal_hz],
            |f| f.get(0),
        )?)
    }
}

// ------------------------------------------------------------------ ganancia por plan

/// Lo que la ganancia por plan agrega a la base (SPEC-ganancia.md). Va aparte del esquema
/// principal; como todo lo demás, solo crea lo que falta: una base anterior abre sin perder nada.
const ESQUEMA_GANANCIA: &str = "
-- Ganancia de cada plan en «auto»: una fila por calibración y por cada cambio de la vigilancia.
-- La más reciente de un plan es la que está en uso.
CREATE TABLE IF NOT EXISTS ganancias (
    id          INTEGER PRIMARY KEY,
    ts          INTEGER NOT NULL,
    plan        TEXT    NOT NULL,
    ganancia_db REAL    NOT NULL,
    anterior_db REAL,                   -- NULL = no tenía (primera calibración)
    motivo      TEXT    NOT NULL,       -- calibración | recorte | piso bajo | piso alto
    piso_db     REAL,                   -- piso del plan que llevó a la decisión
    recorte     REAL                    -- fracción de muestras en el tope del convertidor
);
CREATE INDEX IF NOT EXISTS ganancias_plan ON ganancias(plan, ts);
";

/// La potencia depende de la ganancia: cada avistamiento lleva la suya al lado, y el máximo de
/// un contacto se guarda también referido a ella (dB menos ganancia). NULL = no se sabía.
const COLUMNAS_GANANCIA: [(&str, &str, &str); 2] = [("avistamientos", "ganancia_db", "REAL"), ("contactos", "potencia_ref_max_db", "REAL")];

fn preparar_ganancia(db: &Connection) -> Result<()> {
    db.execute_batch(ESQUEMA_GANANCIA)?;
    for (tabla, columna, tipo) in COLUMNAS_GANANCIA {
        let existe: bool = db.query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", params![tabla, columna], |f| Ok(f.get::<_, i64>(0)? > 0))?;
        if !existe {
            db.execute_batch(&format!("ALTER TABLE {tabla} ADD COLUMN {columna} {tipo}"))?;
        }
    }
    Ok(())
}

/// Una fila de la tabla `ganancias`.
#[derive(Debug, Clone, PartialEq)]
pub struct GananciaGuardada {
    pub ts: i64,
    pub plan: String,
    pub db: f64,
    pub anterior_db: Option<f64>,
    pub motivo: String,
    pub piso_db: Option<f64>,
    pub recorte: Option<f64>,
}

impl Registro {
    /// Anota la ganancia en que quedó un plan y por qué.
    pub fn ganancia_anotar(&mut self, ts: i64, c: &crate::ganancia::Cambio) -> Result<()> {
        self.db.execute(
            "INSERT INTO ganancias (ts, plan, ganancia_db, anterior_db, motivo, piso_db, recorte) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ts, c.plan, c.db, c.anterior_db, c.motivo.clave(), c.piso_db, c.recorte],
        )?;
        Ok(())
    }

    /// Anota la ganancia en que quedó un plan y, si no es la que la base tenía para él, reinicia
    /// su historia de piso (devuelve si la reinició). `sin_previa_reinicia`: qué hacer cuando la
    /// base no tiene ninguna ganancia anotada del plan y por lo tanto no se sabe con cuál se
    /// aprendió su piso: una ganancia calibrada reinicia; un número fijo de `bandas.toml` no,
    /// porque lo normal es que sea el de siempre.
    pub fn ganancia_asentar(&mut self, ts: i64, c: &crate::ganancia::Cambio, sin_previa_reinicia: bool) -> Result<bool> {
        let previa = self.ganancia_guardada(&c.plan)?;
        let reiniciar = match previa {
            Some((_, db)) => (db - c.db).abs() > 0.05,
            None => sin_previa_reinicia,
        };
        self.ganancia_anotar(ts, c)?;
        if reiniciar {
            self.pisos_reiniciar(&c.plan)?;
        }
        Ok(reiniciar)
    }

    /// La última ganancia anotada de un plan: (cuándo, dB).
    pub fn ganancia_guardada(&self, plan: &str) -> Result<Option<(i64, f64)>> {
        use rusqlite::OptionalExtension;
        Ok(self.db.query_row("SELECT ts, ganancia_db FROM ganancias WHERE plan = ?1 ORDER BY ts DESC, id DESC LIMIT 1", params![plan], |f| Ok((f.get(0)?, f.get(1)?))).optional()?)
    }

    /// Los cambios de ganancia más recientes primero.
    pub fn ganancias(&self, limite: i64) -> Result<Vec<GananciaGuardada>> {
        let mut q = self.db.prepare("SELECT ts, plan, ganancia_db, anterior_db, motivo, piso_db, recorte FROM ganancias ORDER BY ts DESC, id DESC LIMIT ?1")?;
        let filas = q.query_map([limite], |f| {
            Ok(GananciaGuardada { ts: f.get(0)?, plan: f.get(1)?, db: f.get(2)?, anterior_db: f.get(3)?, motivo: f.get(4)?, piso_db: f.get(5)?, recorte: f.get(6)? })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Borra la historia del piso de un plan. Se llama al cambiar su ganancia: el piso salta con
    /// ella, y comparado contra la media anterior saldría como anomalía (o la ensuciaría). El
    /// plan vuelve a aprender su piso desde cero con la ganancia nueva. Devuelve los tramos borrados.
    pub fn pisos_reiniciar(&mut self, plan: &str) -> Result<usize> {
        Ok(self.db.execute("DELETE FROM pisos WHERE plan = ?1", params![plan])?)
    }
}
