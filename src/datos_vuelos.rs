//! Datos de vuelos: matrícula, tipo, operador y ruta de un avión, preguntados a un servicio
//! público. Es lo único de `dogma-web` que sale a internet, y solo si se arranca con
//! `--datos-de-vuelos`: de fábrica este módulo ni se construye.
//!
//! El servicio es adsbdb (`api.adsbdb.com`): sin llave, y una sola petición trae el avión y la
//! ruta. Su tope son 512 peticiones por minuto por dirección; aquí se le hacen a lo sumo
//! `POR_MINUTO`.
//!
//! Lo que se cuida:
//! - **A dónde se sale.** A un anfitrión fijo escrito aquí, por HTTPS. La dirección se arma con
//!   la ICAO de seis hex y el indicativo (A–Z, 0–9) ya validados, que salen de la base del
//!   escáner y no del navegador. No se siguen redirecciones.
//! - **Lo que vuelve es de un desconocido.** Tope de tamaño, y cada campo se valida (largo y
//!   juego de caracteres) antes de guardarlo; lo que no cumple se tira. Al leer la caché se
//!   valida otra vez. De las fotos solo se guarda la dirección, y solo si es https a
//!   airport-data.com (`foto_valida`): la página la pone como enlace y la app la carga al abrir
//!   el detalle; el deck no la baja.
//!
//! Lo guardado lo leen también, sin salir a la red y en solo lectura, quienes no tienen la opción
//! (el control de `dogma` para el muro, `dogma-remoto` y `deck`; el MCP): ver `Guardadas`.
//! - **No colgarse ni martillar.** Tope de segundos por consulta, una a la vez, caché con
//!   caducidad (también de los «no existe»), tope por minuto y descanso tras varios fallos.
//!
//! Se sale con `curl` y no con un cliente HTTP compilado aquí: ya está en la Pi, usa los
//! certificados del sistema y recibe sus parches de seguridad con `apt`, sin sumar al binario
//! una pila TLS que habría que recompilar para actualizar. Los argumentos van en lista (no hay
//! intérprete de órdenes de por medio) y si `curl` falta se dice, no se cae nada.

use crate::adsb;
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// El único anfitrión al que se sale.
pub const ANFITRION: &str = "api.adsbdb.com";
/// Cómo se le nombra a quien lo ve en la página.
pub const FUENTE: &str = "adsbdb.com";
/// Quién pregunta: el programa y su repositorio público. Nunca datos de una persona.
pub(crate) const AGENTE: &str = "central-dogma (+https://github.com/psyrax/central-dogma)";

/// Lo más que se lee de una respuesta (una de verdad pesa alrededor de 1 kB).
const MAX_RESPUESTA: usize = 64 << 10;
/// Peticiones al servicio por minuto, entre todos los navegadores.
pub const POR_MINUTO: usize = 20;
/// Fallos seguidos tras los que se deja de preguntar un rato.
pub const FALLOS_PARA_DESCANSO: u32 = 3;
pub const DESCANSO: Duration = Duration::from_secs(300);
const TOPE_CONSULTA: Duration = Duration::from_secs(6);

/// Caducidades de la caché, en segundos.
const VALE_AERONAVE: i64 = 30 * 86_400;
const VALE_RUTA: i64 = 12 * 3_600;
const VALE_NO_EXISTE: i64 = 24 * 3_600;
/// Filas que se conservan de cada tabla: lo demás se borra, lo más viejo primero.
const MAX_GUARDADAS: i64 = 20_000;

/// A dónde se pregunta. Fuera de las pruebas solo existe `publico()`.
#[derive(Clone, Debug)]
pub struct Servicio {
    raiz: String,
    protocolo: &'static str,
    tope: Duration,
}

impl Servicio {
    pub fn publico() -> Servicio {
        Servicio { raiz: format!("https://{ANFITRION}/v0"), protocolo: "https", tope: TOPE_CONSULTA }
    }

    /// Un servicio falso para las pruebas, en este mismo equipo y sin TLS. No acepta otra cosa
    /// que loopback: ni por descuido sirve para apuntar el programa a otro anfitrión.
    pub fn de_prueba(direccion: SocketAddr, tope: Duration) -> Result<Servicio> {
        if !direccion.ip().is_loopback() {
            bail!("el servicio de prueba solo puede estar en este equipo (127.0.0.1), no en {direccion}");
        }
        Ok(Servicio { raiz: format!("http://{direccion}/v0"), protocolo: "http", tope })
    }
}

pub struct Ajustes {
    pub servicio: Servicio,
    /// La caché: un archivo aparte de la base del escáner, que se sigue abriendo en solo lectura.
    pub cache: PathBuf,
    /// El programa con que se sale. Siempre `curl`; las pruebas ponen uno que no existe.
    pub programa: PathBuf,
    pub por_minuto: usize,
    pub fallos_para_descanso: u32,
    pub descanso: Duration,
}

impl Ajustes {
    pub fn de_fabrica(base: &Path) -> Ajustes {
        Ajustes { servicio: Servicio::publico(), cache: ruta_cache(base), programa: PathBuf::from("curl"), por_minuto: POR_MINUTO, fallos_para_descanso: FALLOS_PARA_DESCANSO, descanso: DESCANSO }
    }
}

/// Dónde vive la caché: junto a la base, que es la carpeta de datos del deck (no el repo).
pub fn ruta_cache(base: &Path) -> PathBuf {
    base.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join("aviones-ficha.db")
}

/// ¿Está `curl`? Para avisarlo al arrancar, antes de que alguien abra la página.
pub fn hay_curl(programa: &Path) -> bool {
    Command::new(programa).arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|e| e.success())
}

/// ¿Sirve este indicativo para preguntar una ruta? adsbdb pide de 4 a 8 letras o dígitos y
/// rechaza la petición entera si no; además así no entra en la dirección nada que no sea A–Z, 0–9.
pub fn indicativo_de_ruta(texto: &str) -> bool {
    adsb::indicativo_valido(texto) && (4..=8).contains(&texto.len()) && texto.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

// ------------------------------------------------------------------- validar lo de fuera

#[derive(Clone, Copy)]
enum Regla {
    /// Matrícula: letras mayúsculas, dígitos y guion; hasta 12.
    Matricula,
    /// Código de la OACI o la IATA (tipo de aeronave, aeropuerto): mayúsculas y dígitos, largo exacto entre dos.
    Codigo(usize, usize),
    /// Nombre de persona, empresa, modelo o lugar: letras, dígitos, espacio y poca puntuación; hasta 64.
    Nombre,
    /// La dirección de una foto: https, a un anfitrión de fotos conocido y con una ruta sencilla.
    Foto,
}

/// De dónde puede venir una foto. adsbdb acredita sus fotos a airport-data.com; una dirección a
/// cualquier otro anfitrión se descarta (no se pone en un enlace una dirección arbitraria).
const ANFITRION_FOTOS: &str = "airport-data.com";

/// ¿Sirve como dirección de una foto? `https://`, anfitrión `airport-data.com` o un subdominio
/// suyo, ruta de letras, dígitos, `/ . _ -` sin `..`, terminada en `.jpg`, `.jpeg` o `.png`, y
/// 200 caracteres a lo sumo. Sin consulta, sin fragmento, sin usuario ni puerto.
pub fn foto_valida(texto: &str) -> bool {
    let Some(resto) = texto.strip_prefix("https://") else { return false };
    let Some((anfitrion, ruta)) = resto.split_once('/') else { return false };
    let anfitrion_bien = anfitrion == ANFITRION_FOTOS || anfitrion.strip_suffix(ANFITRION_FOTOS).is_some_and(|s| s.ends_with('.') && s.len() > 1 && s[..s.len() - 1].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    let minusculas = ruta.to_ascii_lowercase();
    texto.len() <= 200
        && anfitrion_bien
        && !ruta.contains("..")
        && ruta.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && [".jpg", ".jpeg", ".png"].iter().any(|e| minusculas.ends_with(e))
}

/// Un campo de texto que cumple su regla, o nada. No se «arregla» lo que trae algo raro (una
/// etiqueta, un carácter de control, una marca de dirección de escritura): se descarta entero.
fn campo(v: &Value, regla: Regla) -> Option<String> {
    let texto = v.as_str()?.trim();
    let largo = texto.chars().count();
    let cumple = match regla {
        Regla::Matricula => (2..=12).contains(&largo) && texto.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-'),
        Regla::Codigo(min, max) => (min..=max).contains(&largo) && texto.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
        Regla::Nombre => (1..=64).contains(&largo) && texto.chars().all(|c| c.is_alphanumeric() || " .,'()-/&+:".contains(c)),
        Regla::Foto => foto_valida(texto),
    };
    cumple.then(|| texto.to_string())
}

/// Arma un objeto con los campos que cumplen: (nuestro nombre, el nombre en el origen, regla).
fn campos(origen: &Value, lista: &[(&str, &str, Regla)]) -> Map<String, Value> {
    lista.iter().filter_map(|(nuestro, suyo, regla)| Some((nuestro.to_string(), json!(campo(&origen[*suyo], *regla)?)))).collect()
}

/// Los nombres de los campos: en la respuesta del servicio y en lo que aquí se guarda.
struct Nombres {
    aeronave: [(&'static str, &'static str, Regla); 8],
    aeropuerto: [(&'static str, &'static str, Regla); 5],
}

const DE_FUERA: Nombres = Nombres {
    aeronave: [
        ("matricula", "registration", Regla::Matricula),
        ("tipo", "type", Regla::Nombre),
        ("tipo_icao", "icao_type", Regla::Codigo(2, 4)),
        ("fabricante", "manufacturer", Regla::Nombre),
        ("operador", "registered_owner", Regla::Nombre),
        ("pais", "registered_owner_country_name", Regla::Nombre),
        ("foto", "url_photo", Regla::Foto),
        ("foto_miniatura", "url_photo_thumbnail", Regla::Foto),
    ],
    aeropuerto: [("icao", "icao_code", Regla::Codigo(4, 4)), ("iata", "iata_code", Regla::Codigo(3, 3)), ("nombre", "name", Regla::Nombre), ("ciudad", "municipality", Regla::Nombre), ("pais", "country_name", Regla::Nombre)],
};

const GUARDADO: Nombres = Nombres {
    aeronave: [
        ("matricula", "matricula", Regla::Matricula),
        ("tipo", "tipo", Regla::Nombre),
        ("tipo_icao", "tipo_icao", Regla::Codigo(2, 4)),
        ("fabricante", "fabricante", Regla::Nombre),
        ("operador", "operador", Regla::Nombre),
        ("pais", "pais", Regla::Nombre),
        ("foto", "foto", Regla::Foto),
        ("foto_miniatura", "foto_miniatura", Regla::Foto),
    ],
    aeropuerto: [("icao", "icao", Regla::Codigo(4, 4)), ("iata", "iata", Regla::Codigo(3, 3)), ("nombre", "nombre", Regla::Nombre), ("ciudad", "ciudad", Regla::Nombre), ("pais", "pais", Regla::Nombre)],
};

/// Los datos de una aeronave, ya validados. `None` si no queda ni un campo que sirva.
fn aeronave(origen: &Value, n: &Nombres) -> Option<Value> {
    let m = campos(origen, &n.aeronave);
    (!m.is_empty()).then_some(Value::Object(m))
}

/// Una ruta, ya validada. Sin un origen y un destino con algún código no es una ruta.
fn ruta(aerolinea: &Value, origen: &Value, destino: &Value, n: &Nombres) -> Option<Value> {
    let aeropuerto = |v: &Value| {
        let m = campos(v, &n.aeropuerto);
        (m.contains_key("icao") || m.contains_key("iata")).then_some(Value::Object(m))
    };
    Some(json!({ "aerolinea": campo(aerolinea, Regla::Nombre), "origen": aeropuerto(origen)?, "destino": aeropuerto(destino)? }))
}

// ------------------------------------------------------------------- salir a la red

/// Lo único que se le pregunta al servicio. La dirección sale de aquí y de ningún otro lado.
enum Pregunta<'a> {
    /// Por dirección ICAO y, de paso, la ruta de su indicativo.
    Aeronave(&'a str, Option<&'a str>),
    Ruta(&'a str),
}

/// Por qué no hubo respuesta.
pub(crate) enum Tropiezo {
    SinCurl,
    Red(String),
}

impl Servicio {
    /// La dirección completa. Vuelve a comprobar los dos valores: aunque quien llama ya los
    /// validó, de aquí no sale una dirección con otra cosa que hex, letras y dígitos.
    fn direccion(&self, p: &Pregunta) -> Option<String> {
        match p {
            Pregunta::Aeronave(icao, indicativo) => {
                if !adsb::icao_valido(icao) || indicativo.is_some_and(|i| !indicativo_de_ruta(i)) {
                    return None;
                }
                Some(match indicativo {
                    Some(i) => format!("{}/aircraft/{icao}?callsign={i}", self.raiz),
                    None => format!("{}/aircraft/{icao}", self.raiz),
                })
            }
            Pregunta::Ruta(indicativo) => indicativo_de_ruta(indicativo).then(|| format!("{}/callsign/{indicativo}", self.raiz)),
        }
    }

    /// Una petición GET. Devuelve el código HTTP y el cuerpo, acotado.
    fn pedir(&self, programa: &Path, p: &Pregunta) -> std::result::Result<(u16, Vec<u8>), Tropiezo> {
        let direccion = self.direccion(p).ok_or_else(|| Tropiezo::Red("la consulta no pasó la validación".into()))?;
        let r = curl(programa, self.protocolo, self.tope, MAX_RESPUESTA, &direccion, &["Accept: application/json"])?;
        Ok((r.codigo, r.cuerpo))
    }
}

/// Lo que contestó el otro lado.
pub(crate) struct Contestado {
    pub codigo: u16,
    /// Las cabeceras, una por línea y con el nombre en minúsculas.
    pub cabeceras: Vec<(String, String)>,
    pub cuerpo: Vec<u8>,
}

impl Contestado {
    pub fn cabecera(&self, nombre: &str) -> Option<&str> {
        self.cabeceras.iter().find(|(n, _)| n == nombre).map(|(_, v)| v.as_str())
    }
}

/// Una petición GET con `curl`: la única puerta de `dogma-web` hacia internet (la usan los
/// datos de vuelos y el mapa). `direccion` la arma quien llama con valores ya validados y un
/// anfitrión fijo; aquí se fija todo lo demás: un solo protocolo, ninguna redirección, tope de
/// tiempo y de tamaño, y quién pregunta.
pub(crate) fn curl(programa: &Path, protocolo: &str, tope: Duration, max_bytes: usize, direccion: &str, cabeceras: &[&str]) -> std::result::Result<Contestado, Tropiezo> {
    let segundos = tope.as_secs_f64();
    let mut orden = Command::new(programa);
    orden
        // `-q` va primero: que ningún archivo de configuración de curl cambie lo que sigue.
        .arg("-q")
        .args(["--silent", "--show-error", "--globoff"])
        // Solo el protocolo esperado, también si hubiera redirección; y no se sigue ninguna
        // (sin `--location` una redirección vuelve como su código 3xx, que aquí es un fallo).
        .args(["--proto", &format!("={protocolo}"), "--proto-redir", &format!("={protocolo}"), "--max-redirs", "0"])
        .args(["--max-time", &format!("{segundos:.1}"), "--connect-timeout", &format!("{:.1}", (segundos * 0.7).max(0.5))])
        .args(["--max-filesize", &max_bytes.to_string()])
        .args(["--user-agent", AGENTE]);
    for c in cabeceras {
        orden.args(["--header", c]);
    }
    let mut hijo = orden
        // Las cabeceras de la respuesta delante del cuerpo y el código HTTP en una línea al final.
        .args(["--include", "--output", "-", "--write-out", "\n%{http_code}"])
        .arg("--")
        .arg(direccion)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Tropiezo::SinCurl } else { Tropiezo::Red(format!("no se pudo lanzar curl ({e})")) })?;
    // Se lee en otro hilo y con tope: si manda de más, se deja de leer y se cierra la tubería.
    const MAX_CABECERAS: usize = 16 << 10;
    let mut salida = hijo.stdout.take().expect("la salida se pidió con tubería");
    let lector = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = (&mut salida).take((max_bytes + MAX_CABECERAS + 16) as u64).read_to_end(&mut b);
        b
    });
    // curl ya trae su tope; este es por si no lo cumple.
    let limite = Instant::now() + tope + Duration::from_secs(3);
    let estado = loop {
        match hijo.try_wait() {
            Ok(Some(e)) => break Some(e),
            Ok(None) if Instant::now() < limite => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                break None;
            }
        }
    };
    let todo = lector.join().unwrap_or_default();
    let grande = || Tropiezo::Red("el servicio mandó una respuesta demasiado grande; se descartó".into());
    let incompleta = || Tropiezo::Red("respuesta incompleta".into());
    match estado.and_then(|e| e.code()) {
        Some(0) => {}
        Some(6) => return Err(Tropiezo::Red("no hay red o no se resolvió el nombre del servicio".into())),
        Some(7) => return Err(Tropiezo::Red("no se pudo conectar con el servicio".into())),
        Some(28) | None => return Err(Tropiezo::Red("el servicio no contestó a tiempo".into())),
        Some(35 | 51 | 58 | 59 | 60 | 77) => return Err(Tropiezo::Red("falló la conexión segura (TLS) con el servicio; revisa la fecha del equipo y sus certificados".into())),
        Some(63) => return Err(grande()),
        // 23: curl no pudo escribir porque aquí se dejó de leer.
        Some(23) if todo.len() > max_bytes => return Err(grande()),
        Some(n) => return Err(Tropiezo::Red(format!("curl terminó con el código {n}"))),
    }
    let fin_cabeceras = todo.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(incompleta)?;
    let resto = &todo[fin_cabeceras + 4..];
    let corte = resto.iter().rposition(|b| *b == b'\n').ok_or_else(incompleta)?;
    if corte > max_bytes {
        return Err(grande());
    }
    let codigo: u16 = std::str::from_utf8(&resto[corte + 1..]).ok().and_then(|t| t.trim().parse().ok()).ok_or_else(incompleta)?;
    let cabeceras = String::from_utf8_lossy(&todo[..fin_cabeceras]).lines().skip(1).filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    Ok(Contestado { codigo, cabeceras, cuerpo: resto[..corte].to_vec() })
}

// ------------------------------------------------------------------- caché y ritmo

/// Lee una fila. Lo guardado pasa otra vez por las mismas reglas: el archivo está en disco y no
/// se le cree más que a la red.
fn leer_fila(db: &Connection, tabla: &str, clave: &str) -> Option<Fila> {
    let (ts, texto): (i64, Option<String>) = db.query_row(&format!("SELECT ts, datos FROM {tabla} WHERE {} = ?1", if tabla == "rutas" { "indicativo" } else { "icao" }), [clave], |f| Ok((f.get(0)?, f.get(1)?))).optional().ok()??;
    let datos = match texto {
        None => None,
        Some(t) => {
            let v: Value = serde_json::from_str(&t).ok()?;
            Some(if tabla == "rutas" { ruta(&v["aerolinea"], &v["origen"], &v["destino"], &GUARDADO)? } else { aeronave(&v, &GUARDADO)? })
        }
    };
    Some(Fila { ts, datos })
}

/// Una fila de la caché: cuándo se preguntó y qué se supo (`None` = el servicio no lo conoce).
struct Fila {
    ts: i64,
    datos: Option<Value>,
}

impl Fila {
    fn vigente(&self, ahora: i64, vale: i64) -> bool {
        // Un reloj que retrocede no vuelve eterna una fila: del futuro tampoco vale.
        (0..if self.datos.is_some() { vale } else { VALE_NO_EXISTE }).contains(&(ahora - self.ts))
    }

    fn json(&self) -> Value {
        let mut v = self.datos.clone().unwrap_or(Value::Null);
        if v.is_object() {
            v["consultado"] = json!(self.ts);
        }
        v
    }
}

/// Cuánto se ha salido: para el tope por minuto y el descanso tras fallos seguidos.
#[derive(Default)]
pub(crate) struct Ritmo {
    salidas: VecDeque<Instant>,
    fallos: u32,
    descanso_hasta: Option<Instant>,
}

impl Ritmo {
    /// ¿Se puede salir ahora? Si sí, la salida queda contada. Si no: (estado, explicación).
    pub(crate) fn permiso(&mut self, por_minuto: usize) -> std::result::Result<(), (&'static str, String)> {
        let ahora = Instant::now();
        if let Some(hasta) = self.descanso_hasta {
            if ahora < hasta {
                return Err(("descanso", format!("el servicio falló varias veces seguidas; se le vuelve a preguntar en {} s", (hasta - ahora).as_secs() + 1)));
            }
            self.descanso_hasta = None;
            self.fallos = 0;
        }
        while self.salidas.front().is_some_and(|t| ahora.duration_since(*t) >= Duration::from_secs(60)) {
            self.salidas.pop_front();
        }
        if self.salidas.len() >= por_minuto {
            return Err(("tope", format!("ya se hicieron {por_minuto} consultas en el último minuto; las demás esperan")));
        }
        self.salidas.push_back(ahora);
        Ok(())
    }

    /// Anota cómo salió. `descansar_ya`: el servicio pidió ir más despacio.
    pub(crate) fn anotar(&mut self, bien: bool, descansar_ya: bool, fallos_para_descanso: u32, descanso: Duration) {
        if bien {
            self.fallos = 0;
            return;
        }
        self.fallos += 1;
        if descansar_ya || self.fallos >= fallos_para_descanso {
            self.descanso_hasta = Some(Instant::now() + descanso);
        }
    }
}

pub struct DatosDeVuelos {
    aj: Ajustes,
    db: Mutex<Connection>,
    /// Una sola consulta a la vez, entre todos los navegadores.
    turno: Mutex<()>,
    ritmo: Mutex<Ritmo>,
}

pub(crate) fn candado<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl DatosDeVuelos {
    pub fn abrir(aj: Ajustes) -> Result<DatosDeVuelos> {
        let db = Connection::open(&aj.cache).with_context(|| format!("no se pudo abrir la caché de datos de vuelos {}. Revisa los permisos de esa carpeta o arranca sin --datos-de-vuelos", aj.cache.display()))?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS aeronaves (icao TEXT PRIMARY KEY, ts INTEGER NOT NULL, datos TEXT);
             CREATE TABLE IF NOT EXISTS rutas (indicativo TEXT PRIMARY KEY, ts INTEGER NOT NULL, datos TEXT);",
        )
        .with_context(|| format!("la caché {} no se pudo preparar. Si está dañada, bórrala: se vuelve a llenar sola", aj.cache.display()))?;
        Ok(DatosDeVuelos { aj, db: Mutex::new(db), turno: Mutex::new(()), ritmo: Mutex::new(Ritmo::default()) })
    }

    fn leer(&self, tabla: &str, clave: &str) -> Option<Fila> {
        leer_fila(&candado(&self.db), tabla, clave)
    }

    /// Guarda una fila y, de paso, tira lo caducado: la caché no es un archivo histórico.
    fn guardar(&self, tabla: &str, clave: &str, datos: Option<&Value>) {
        let ahora = crate::registro::ahora();
        let (columna, vale) = if tabla == "rutas" { ("indicativo", VALE_RUTA) } else { ("icao", VALE_AERONAVE) };
        let db = candado(&self.db);
        let hecho = db
            .execute(&format!("INSERT OR REPLACE INTO {tabla} ({columna}, ts, datos) VALUES (?1, ?2, ?3)"), params![clave, ahora, datos.map(Value::to_string)])
            .and_then(|_| db.execute(&format!("DELETE FROM {tabla} WHERE (datos IS NULL AND ts < ?1) OR ts < ?2 OR ts > ?3"), params![ahora - VALE_NO_EXISTE, ahora - vale, ahora + 60]))
            .and_then(|_| db.execute(&format!("DELETE FROM {tabla} WHERE {columna} NOT IN (SELECT {columna} FROM {tabla} ORDER BY ts DESC LIMIT ?1)"), [MAX_GUARDADAS]));
        if let Err(e) = hecho {
            eprintln!("dogma-web: no se pudo escribir en la caché de datos de vuelos ({e}). ¿Disco lleno o sin permisos en {}?", self.aj.cache.display());
        }
    }

    fn permiso(&self) -> std::result::Result<(), (&'static str, String)> {
        candado(&self.ritmo).permiso(self.aj.por_minuto)
    }

    fn anotar(&self, bien: bool, descansar_ya: bool) {
        candado(&self.ritmo).anotar(bien, descansar_ya, self.aj.fallos_para_descanso, self.aj.descanso);
    }

    /// Sale una vez y entiende la respuesta. `Ok(None)` = el servicio dice que no lo conoce.
    fn preguntar(&self, p: &Pregunta) -> std::result::Result<Option<Value>, (&'static str, String)> {
        self.permiso()?;
        // Así dice el servicio que no lo conoce (con un 404). Otro 404 es un fallo, no un «no existe».
        let desconocido = match p {
            Pregunta::Aeronave(..) => "unknown aircraft",
            Pregunta::Ruta(_) => "unknown callsign",
        };
        let resultado = match self.aj.servicio.pedir(&self.aj.programa, p) {
            Err(Tropiezo::SinCurl) => {
                // No es culpa del servicio ni se arregla esperando: no cuenta para el descanso.
                return Err(("sin_curl", "falta el programa curl en el deck. Instálalo: sudo apt install curl".into()));
            }
            Err(Tropiezo::Red(m)) => Err((false, m)),
            Ok((codigo, cuerpo)) => {
                let v: Option<Value> = serde_json::from_slice(&cuerpo).ok();
                match (codigo, v) {
                    (200, Some(v)) if v["response"].is_object() => Ok(Some(v["response"].clone())),
                    (404, Some(v)) if v["response"] == json!(desconocido) => Ok(None),
                    (429, _) => Err((true, "el servicio pidió ir más despacio (429)".into())),
                    (200, _) => Err((false, "el servicio contestó algo que no se entiende; se descartó".into())),
                    (c, _) => Err((false, format!("el servicio contestó {c}"))),
                }
            }
        };
        match resultado {
            Ok(v) => {
                self.anotar(true, false);
                Ok(v)
            }
            Err((ya, m)) => {
                self.anotar(false, ya);
                eprintln!("dogma-web: datos de vuelos: {m}");
                Err(("fallo", m))
            }
        }
    }

    /// Toma de una respuesta la ruta del indicativo que se preguntó y la guarda (o guarda que no hay).
    fn guardar_ruta(&self, indicativo: &str, respuesta: Option<&Value>) {
        let r = respuesta.map(|r| &r["flightroute"]).filter(|f| f["callsign"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(indicativo)));
        self.guardar("rutas", indicativo, r.and_then(|f| ruta(&f["airline"]["name"], &f["origin"], &f["destination"], &DE_FUERA)).as_ref());
    }

    /// Va por lo que falte. Devuelve por qué no se pudo, si no se pudo.
    fn traer(&self, icao: &str, indicativo: Option<&str>, falta_aeronave: bool) -> std::result::Result<(), (&'static str, String)> {
        if !falta_aeronave {
            // Solo falta la ruta (cambió de indicativo o caducó).
            let Some(ind) = indicativo else { return Ok(()) };
            let r = self.preguntar(&Pregunta::Ruta(ind))?;
            self.guardar_ruta(ind, r.as_ref());
            return Ok(());
        }
        match self.preguntar(&Pregunta::Aeronave(icao, indicativo))? {
            Some(r) => {
                let a = &r["aircraft"];
                // Que conteste por el avión que se preguntó, no por otro.
                if !a["mode_s"].as_str().is_some_and(|m| m.eq_ignore_ascii_case(icao)) {
                    self.anotar(false, false);
                    return Err(("fallo", "el servicio contestó por otro avión; se descartó".into()));
                }
                self.guardar("aeronaves", icao, aeronave(a, &DE_FUERA).as_ref());
                if let Some(ind) = indicativo {
                    self.guardar_ruta(ind, Some(&r));
                }
            }
            None => {
                self.guardar("aeronaves", icao, None);
                // Sin el avión, la respuesta combinada no trae la ruta: se pregunta aparte.
                if let Some(ind) = indicativo {
                    let r = self.preguntar(&Pregunta::Ruta(ind))?;
                    self.guardar_ruta(ind, r.as_ref());
                }
            }
        }
        Ok(())
    }

    /// La ficha de un avión. `icao` e `indicativo` deben venir de la base del escáner. Con
    /// `puede_salir` en falso solo se mira la caché (para la lista): nunca toca la red.
    ///
    /// `estado`: `ok` (todo vigente), `pendiente` (falta preguntar y no se pidió salir),
    /// `ocupado`, `tope`, `descanso`, `fallo`, `sin_curl` (con `mensaje`). En cualquier caso van
    /// los datos que haya guardados, aunque estén caducados.
    pub fn ficha(&self, icao: &str, indicativo: Option<&str>, puede_salir: bool) -> Value {
        let indicativo = indicativo.filter(|i| indicativo_de_ruta(i));
        if !adsb::icao_valido(icao) {
            return json!({ "estado": "fallo", "mensaje": "esa no es una dirección ICAO", "fuente": FUENTE });
        }
        let mirar = || {
            let ahora = crate::registro::ahora();
            let (a, r) = (self.leer("aeronaves", icao), indicativo.and_then(|i| self.leer("rutas", i)));
            let falta_a = !a.as_ref().is_some_and(|f| f.vigente(ahora, VALE_AERONAVE));
            let falta_r = indicativo.is_some() && !r.as_ref().is_some_and(|f| f.vigente(ahora, VALE_RUTA));
            (a, r, falta_a, falta_r)
        };
        let (mut a, mut r, mut falta_a, mut falta_r) = mirar();
        let mut problema: Option<(&'static str, String)> = None;
        if falta_a || falta_r {
            if !puede_salir {
                problema = Some(("pendiente", "todavía no se le pregunta al servicio".into()));
            } else if let Ok(_turno) = self.turno.try_lock() {
                // Otro navegador pudo haberlo traído mientras tanto.
                (a, r, falta_a, falta_r) = mirar();
                if falta_a || falta_r {
                    problema = self.traer(icao, indicativo.filter(|_| falta_r), falta_a).err();
                    (a, r, ..) = mirar();
                }
            } else {
                problema = Some(("ocupado", "hay otra consulta en curso; esta espera su turno".into()));
            }
        }
        armar(problema.as_ref().map_or("ok", |p| p.0), problema.as_ref().map(|p| p.1.as_str()), "dogma-web", a, r)
    }
}

/// La advertencia que acompaña a toda ficha, en todas las interfaces.
pub const ADVERTENCIA: &str = "dato de un tercero (adsbdb.com), no lo dijo el avión: puede estar mal o desactualizado; la ruta es la habitual de ese indicativo, no necesariamente la de hoy";

/// La ficha en su forma de siempre. `consulta`: quién la armó (`dogma-web`, que sí pregunta al
/// servicio, o `cache`, que solo lee lo que dogma-web guardó).
fn armar(estado: &str, mensaje: Option<&str>, consulta: &str, a: Option<Fila>, r: Option<Fila>) -> Value {
    let ruta = r.as_ref().map_or(Value::Null, Fila::json);
    json!({
        "estado": estado,
        "mensaje": mensaje,
        "fuente": FUENTE,
        "advertencia": ADVERTENCIA,
        "consulta": consulta,
        // `*_consultada`: ya se le preguntó al servicio; si el dato es nulo, es que no lo conoce.
        "aeronave_consultada": a.is_some(),
        "aeronave": a.map_or(Value::Null, |f| f.json()),
        "ruta_consultada": r.is_some(),
        "ruta_corta": ruta_corta(&ruta),
        "ruta": ruta,
    })
}

/// La ficha cuando la opción está apagada en quien pregunta y no hay nada guardado.
pub fn apagada() -> Value {
    json!({
        "estado": "apagada",
        "mensaje": "la ficha de vuelos está apagada: se enciende con dogma-web --datos-de-vuelos (sale a adsbdb.com; ver AYUDA de la web)",
        "fuente": FUENTE,
        "advertencia": ADVERTENCIA,
        "consulta": Value::Null,
        "aeronave_consultada": false,
        "aeronave": Value::Null,
        "ruta_consultada": false,
        "ruta_corta": Value::Null,
        "ruta": Value::Null,
    })
}

/// «MEX → CUN»: los códigos IATA de origen y destino (o los de la OACI si falta alguno).
pub fn ruta_corta(ruta: &Value) -> Option<String> {
    let codigo = |x: &Value| x["iata"].as_str().or_else(|| x["icao"].as_str()).map(String::from);
    Some(format!("{} → {}", codigo(&ruta["origen"])?, codigo(&ruta["destino"])?))
}

/// Lo que `dogma-web --datos-de-vuelos` dejó en su caché, leído en solo lectura y sin salir a la
/// red: para quien no tiene la opción (el control de `dogma`, el MCP, dogma-web sin ella). Si el
/// archivo no existe, la ficha está apagada (o nunca se encendió).
pub struct Guardadas {
    db: Option<Connection>,
}

impl Guardadas {
    pub fn abrir(cache: &Path) -> Guardadas {
        use rusqlite::OpenFlags;
        let db = cache.exists().then(|| Connection::open_with_flags(cache, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()).flatten();
        if let Some(db) = &db {
            let _ = db.busy_timeout(Duration::from_millis(500));
        }
        Guardadas { db }
    }

    /// ¿Hay caché que leer?
    pub fn hay(&self) -> bool {
        self.db.is_some()
    }

    /// La ficha de un avión con lo vigente de la caché. Lo caducado no se enseña: dogma-web lo
    /// borra en cuanto escribe, y la ruta de adsbdb no se debe conservar más de lo acordado.
    pub fn ficha(&self, icao: &str, indicativo: Option<&str>) -> Value {
        let Some(db) = &self.db else { return apagada() };
        if !adsb::icao_valido(icao) {
            return json!({ "estado": "fallo", "mensaje": "esa no es una dirección ICAO", "fuente": FUENTE, "advertencia": ADVERTENCIA });
        }
        let ahora = crate::registro::ahora();
        let indicativo = indicativo.filter(|i| indicativo_de_ruta(i));
        let a = leer_fila(db, "aeronaves", icao).filter(|f| f.vigente(ahora, VALE_AERONAVE));
        let r = indicativo.and_then(|i| leer_fila(db, "rutas", i)).filter(|f| f.vigente(ahora, VALE_RUTA));
        let falta = a.is_none() || (indicativo.is_some() && r.is_none());
        let (estado, mensaje) = if falta { ("pendiente", Some("todavía no está en lo que consultó dogma-web --datos-de-vuelos (se consulta al abrir el avión en la web o en la app)")) } else { ("ok", None) };
        armar(estado, mensaje, "cache", a, r)
    }

    /// Solo la ruta corta de un indicativo, si está vigente (para el muro).
    pub fn ruta_corta(&self, indicativo: &str) -> Option<String> {
        let db = self.db.as_ref()?;
        let indicativo = indicativo.trim();
        if !indicativo_de_ruta(indicativo) {
            return None;
        }
        let r = leer_fila(db, "rutas", indicativo).filter(|f| f.vigente(crate::registro::ahora(), VALE_RUTA))?;
        ruta_corta(&r.datos?)
    }
}

/// Los sitios de rastreo en vivo de un avión (los mismos que la web y la app): direcciones https
/// fijas armadas solo con la ICAO de seis hex y el indicativo de letras y dígitos. Nadie sale a
/// ellos desde el deck: son enlaces para que los abra quien mira.
pub fn enlaces(icao: &str, indicativo: Option<&str>) -> Value {
    let mut l = Vec::new();
    if adsb::icao_valido(icao) {
        let hex = icao.to_ascii_lowercase();
        l.push(json!({ "sitio": "ADS-B Exchange", "url": format!("https://globe.adsbexchange.com/?icao={hex}") }));
        l.push(json!({ "sitio": "airplanes.live", "url": format!("https://globe.airplanes.live/?icao={hex}") }));
        l.push(json!({ "sitio": "adsb.lol", "url": format!("https://adsb.lol/?icao={hex}") }));
        l.push(json!({ "sitio": "FlightAware", "url": format!("https://www.flightaware.com/live/modes/{hex}/redirect") }));
    }
    if let Some(v) = indicativo.map(str::trim).filter(|i| (2..=8).contains(&i.len()) && i.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())) {
        l.push(json!({ "sitio": "FlightAware · vuelo", "url": format!("https://www.flightaware.com/live/flight/{v}") }));
        l.push(json!({ "sitio": "Flightradar24 · vuelo", "url": format!("https://www.flightradar24.com/{v}") }));
    }
    Value::Array(l)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_campos_de_fuera_se_validan_uno_por_uno() {
        let v = json!({ "registration": "XA-PRB", "type": "737-8 <b>MAX</b>", "icao_type": "B38M", "manufacturer": "Fábrica de Ejemplo S.A.", "registered_owner": "Línea\u{0007}Aérea", "registered_owner_country_name": "x".repeat(65) });
        let a = aeronave(&v, &DE_FUERA).unwrap();
        assert_eq!(a, json!({ "matricula": "XA-PRB", "tipo_icao": "B38M", "fabricante": "Fábrica de Ejemplo S.A." }));
        // Lo guardado se vuelve a pasar por las mismas reglas con nuestros nombres.
        assert_eq!(aeronave(&a, &GUARDADO).unwrap(), a);
        assert!(aeronave(&json!({ "registration": "<img>", "type": 7 }), &DE_FUERA).is_none());
        for malo in ["xa-prb", "XA PRB", "A", "ABCDEFGHIJKLM", "XA\u{202e}PRB"] {
            assert!(campo(&json!(malo), Regla::Matricula).is_none(), "{malo:?}");
        }
        assert!(campo(&json!("Ciudad\nde Ejemplo"), Regla::Nombre).is_none());
        assert!(campo(&json!("a\u{200f}b"), Regla::Nombre).is_none(), "marcas de dirección de escritura");
    }

    #[test]
    fn la_foto_solo_si_es_https_a_airport_data() {
        for buena in ["https://airport-data.com/images/aircraft/001/493/001493582.jpg", "https://image.airport-data.com/aircraft/thumbnails/001493582.JPG", "https://www.airport-data.com/a/b-c_d.png"] {
            assert!(foto_valida(buena), "{buena}");
        }
        for mala in [
            "http://airport-data.com/images/a.jpg",
            "https://airport-data.com.ejemplo.net/a.jpg",
            "https://otro.example/a.jpg",
            "https://evilairport-data.com/a.jpg",
            "https://.airport-data.com/a.jpg",
            "https://airport-data.com/a.jpg?x=1",
            "https://airport-data.com/../a.jpg",
            "https://user@airport-data.com/a.jpg",
            "https://airport-data.com:8443/a.jpg",
            "https://airport-data.com/a.svg",
            "https://airport-data.com",
            "javascript:alert(1)//a.jpg",
        ] {
            assert!(!foto_valida(mala), "{mala}");
        }
        let v = json!({ "registration": "XA-PRB", "url_photo": "https://airport-data.com/images/aircraft/1.jpg", "url_photo_thumbnail": "https://otro.example/1.jpg" });
        let a = aeronave(&v, &DE_FUERA).unwrap();
        assert_eq!(a, json!({ "matricula": "XA-PRB", "foto": "https://airport-data.com/images/aircraft/1.jpg" }));
        assert_eq!(aeronave(&a, &GUARDADO).unwrap(), a);
    }

    #[test]
    fn la_ruta_corta_usa_iata_y_si_no_icao() {
        assert_eq!(ruta_corta(&json!({ "origen": { "iata": "EJA", "icao": "EJAA" }, "destino": { "icao": "EJBB" } })).as_deref(), Some("EJA → EJBB"));
        assert_eq!(ruta_corta(&json!({ "origen": { "iata": "EJA" } })), None);
        assert_eq!(ruta_corta(&Value::Null), None);
    }

    #[test]
    fn lo_guardado_se_lee_sin_red_y_sin_caducados() {
        let dir = std::env::temp_dir().join(format!("dv-guardadas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("aviones-ficha.db");
        assert_eq!(Guardadas::abrir(&cache).ficha("0D0123", Some("PRB123"))["estado"], "apagada", "sin archivo, apagada");
        assert!(!cache.exists(), "leer no crea la caché");
        let aj = Ajustes { servicio: Servicio::de_prueba("127.0.0.1:9".parse().unwrap(), Duration::from_millis(100)).unwrap(), cache: cache.clone(), programa: PathBuf::from("/no/existe/curl"), por_minuto: 0, fallos_para_descanso: 3, descanso: DESCANSO };
        let dv = DatosDeVuelos::abrir(aj).unwrap();
        dv.guardar("aeronaves", "0D0123", Some(&json!({ "matricula": "XA-PRB", "tipo_icao": "B38M" })));
        let r = ruta(&json!("Aerolínea de Ejemplo"), &json!({ "icao_code": "EJAA", "iata_code": "EJA" }), &json!({ "icao_code": "EJBB", "iata_code": "EJB" }), &DE_FUERA).unwrap();
        dv.guardar("rutas", "PRB123", Some(&r));
        // Una ruta caducada (de hace 13 h) no se enseña.
        candado(&dv.db).execute("INSERT INTO rutas (indicativo, ts, datos) VALUES ('PRB999', ?1, ?2)", params![crate::registro::ahora() - 13 * 3600, r.to_string()]).unwrap();
        let g = Guardadas::abrir(&cache);
        let f = g.ficha("0D0123", Some("PRB123"));
        assert_eq!(f["estado"], "ok", "{f}");
        assert_eq!(f["consulta"], "cache");
        assert_eq!(f["aeronave"]["matricula"], "XA-PRB");
        assert_eq!(f["ruta_corta"], "EJA → EJB");
        assert!(f["advertencia"].as_str().unwrap().contains("tercero"));
        assert_eq!(g.ruta_corta("PRB123").as_deref(), Some("EJA → EJB"));
        assert_eq!(g.ruta_corta("PRB999"), None, "caducada");
        assert_eq!(g.ficha("0D0123", Some("PRB999"))["estado"], "pendiente");
        assert_eq!(g.ficha("0D0456", None)["estado"], "pendiente");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn los_enlaces_solo_con_valores_limpios() {
        let l = enlaces("0D0ABC", Some("PRB123"));
        assert_eq!(l.as_array().unwrap().len(), 6);
        assert_eq!(l[0]["url"], "https://globe.adsbexchange.com/?icao=0d0abc");
        assert_eq!(enlaces("0D0ABC", Some("PRB 12")).as_array().unwrap().len(), 4);
        assert_eq!(enlaces("xyz", None).as_array().unwrap().len(), 0);
    }

    #[test]
    fn una_ruta_necesita_origen_y_destino_con_codigo() {
        let aeropuerto = |icao: &str| json!({ "icao_code": icao, "iata_code": "EJ1", "name": "Aeropuerto de Ejemplo", "municipality": "Ejemplo", "country_name": "Atlántida" });
        let r = ruta(&json!("Aerolínea de Ejemplo"), &aeropuerto("EJAA"), &aeropuerto("EJBB"), &DE_FUERA).unwrap();
        assert_eq!(r["origen"]["icao"], "EJAA");
        assert_eq!(ruta(&r["aerolinea"], &r["origen"], &r["destino"], &GUARDADO).unwrap(), r);
        assert!(ruta(&Value::Null, &aeropuerto("EJAA"), &json!({ "name": "sin código" }), &DE_FUERA).is_none());
        assert!(ruta(&Value::Null, &aeropuerto("<a>"), &json!({ "icao_code": "ejbb", "iata_code": "<b>" }), &DE_FUERA).is_none());
    }

    #[test]
    fn la_direccion_solo_se_arma_con_valores_validos_y_al_anfitrion_fijo() {
        let s = Servicio::publico();
        assert_eq!(s.direccion(&Pregunta::Aeronave("0D0123", Some("PRB123"))).unwrap(), "https://api.adsbdb.com/v0/aircraft/0D0123?callsign=PRB123");
        assert_eq!(s.direccion(&Pregunta::Aeronave("0D0123", None)).unwrap(), "https://api.adsbdb.com/v0/aircraft/0D0123");
        assert_eq!(s.direccion(&Pregunta::Ruta("PRB123")).unwrap(), "https://api.adsbdb.com/v0/callsign/PRB123");
        for icao in ["0d0123", "0D012", "0D0123/..", "0D0123?x=1", "@otro.example", ""] {
            assert!(s.direccion(&Pregunta::Aeronave(icao, None)).is_none(), "{icao:?}");
        }
        for indicativo in ["PRB 12", "AB", "PRB123&x=1", "PRB/../x", "prb123", "PRB123456"] {
            assert!(s.direccion(&Pregunta::Aeronave("0D0123", Some(indicativo))).is_none(), "{indicativo:?}");
            assert!(s.direccion(&Pregunta::Ruta(indicativo)).is_none(), "{indicativo:?}");
        }
        assert!(Servicio::de_prueba("192.0.2.10:80".parse().unwrap(), TOPE_CONSULTA).is_err(), "el de prueba solo vale en loopback");
    }
}
