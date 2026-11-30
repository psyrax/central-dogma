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
const COLUMNAS_NUEVAS: [(&str, &str, &str); 9] = [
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
];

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

impl Registro {
    pub fn abrir(ruta: &str) -> Result<Self> {
        let db = Connection::open(ruta)
            .with_context(|| format!("no se pudo abrir la base {ruta}. Revisa permisos y espacio en disco"))?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        Self::preparar(db)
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
        Ok(Registro { db })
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

    /// Guarda los contactos de un barrido en una sola transacción y cuenta el barrido del plan.
    /// `posicion` es la vigente del GPS (lat, lon) o `None`: sin fix se guarda NULL, nunca una vieja.
    /// Devuelve además cómo quedó cada contacto frente a su historia y el número de barrido del plan.
    pub fn guardar_detallado(
        &mut self,
        plan: &str,
        paso_hz: f64,
        ts: i64,
        contactos: &[(Contacto, &str)],
        posicion: Option<(f64, f64)>,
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
            let previo: Option<(i64, i64, f64, bool, i64, i64)> = tx
                .query_row(
                    "SELECT id, veces_visto, potencia_max_db, huella IS NULL, intentos, frecuencia_hz FROM contactos
                     WHERE plan = ?1
                       AND (frecuencia_hz = ?2
                            OR (?3 > ?4 AND ABS(frecuencia_hz - ?2) * 2 <= MAX(ancho_hz, COALESCE(ancho_medido_hz, 0), ?3)))
                     ORDER BY ABS(frecuencia_hz - ?2) LIMIT 1",
                    params![plan, canal, ancho, paso_hz.round() as i64],
                    |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?, f.get(4)?, f.get(5)?)),
                )
                .ok();
            let alta = match previo {
                Some((id, veces, pico_previo, sin_grabar, intentos, canal)) => {
                    tx.execute(
                        "UPDATE contactos SET ultima_vez = ?2, veces_visto = veces_visto + 1,
                             ancho_hz = MAX(ancho_hz, ?3), potencia_max_db = MAX(potencia_max_db, ?4),
                             snr_max_db = MAX(snr_max_db, ?5), clase = ?6,
                             primera_vuelta = COALESCE(primera_vuelta, ?7), ultima_vuelta = ?7, ausente = 0
                         WHERE id = ?1",
                        params![id, ts, ancho, c.pico_db as f64, c.snr_db as f64, clase, vuelta],
                    )?;
                    r.repetidos += 1;
                    Alta { indice, id, canal_hz: canal, nuevo: false, veces: veces + 1, pico_previo_db: Some(pico_previo), sin_grabar, intentos }
                }
                None => {
                    tx.execute(
                        "INSERT INTO contactos (plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez,
                                                veces_visto, potencia_max_db, snr_max_db, primera_vuelta, ultima_vuelta)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 1, ?6, ?7, ?8, ?8)",
                        params![plan, canal, ancho, clase, ts, c.pico_db as f64, c.snr_db as f64, vuelta],
                    )?;
                    r.nuevos += 1;
                    Alta { indice, id: tx.last_insert_rowid(), canal_hz: canal, nuevo: true, veces: 1, pico_previo_db: None, sin_grabar: true, intentos: 0 }
                }
            };
            tx.execute(
                "INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db, lat, lon)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![alta.id, ts, c.centro_hz.round() as i64, ancho, c.pico_db as f64, c.snr_db as f64, lat, lon],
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
