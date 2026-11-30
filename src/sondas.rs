//! Sondas: los radios del deck que no son el SDR (GPS, Bluetooth, wifi). Cada una es un comando
//! externo que imprime líneas mientras `dogma` corre; aquí se leen, se resumen y se registran.
//! Solo recepción y solo metadatos: de un anuncio BLE o una baliza wifi se guarda quién, no qué.
//!
//! Una sonda termina cuando se le cierra la entrada estándar. Así, aunque `dogma` muera de golpe,
//! el guion se da cuenta y deja su radio como lo encontró.

use crate::bandas::{FormatoSonda, Sonda};
use crate::registro::{ahora, Registro};
use crate::turnos::{lineas, senal_al_grupo, Mensaje};
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn candado<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Un hilo que entró en pánico no debe dejar a los demás sin registro.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ----------------------------------------------------------------- posición

#[derive(Debug, Clone, PartialEq)]
pub struct Fix {
    pub lat: f64,
    pub lon: f64,
    pub alt_m: Option<f64>,
    pub satelites: u32,
    pub hdop: Option<f64>,
}

#[derive(Default)]
struct EstadoGps {
    fix: Option<(Fix, Instant)>,
    satelites: u32,
    /// Última vez que el GPS dijo algo, con o sin fix.
    oido: Option<Instant>,
}

/// La posición vigente del deck, compartida entre la sonda de GPS y quien registra.
/// Una posición con más de `CADUCA` de antigüedad no existe: se prefiere «sin posición» a una vieja.
#[derive(Clone, Default)]
pub struct Posicion(Arc<Mutex<EstadoGps>>);

impl Posicion {
    pub const CADUCA: Duration = Duration::from_secs(5);

    pub fn fijar(&self, fix: Fix, cuando: Instant) {
        let mut e = candado(&self.0);
        e.satelites = fix.satelites;
        e.oido = Some(cuando);
        e.fix = Some((fix, cuando));
    }

    /// El GPS habló y dijo que no tiene fix: la posición anterior se descarta en el acto.
    pub fn sin_fix(&self, satelites: u32, cuando: Instant) {
        let mut e = candado(&self.0);
        e.satelites = satelites;
        e.oido = Some(cuando);
        e.fix = None;
    }

    pub fn vigente_en(&self, instante: Instant) -> Option<Fix> {
        let e = candado(&self.0);
        e.fix.as_ref().filter(|(_, t)| instante.saturating_duration_since(*t) < Self::CADUCA).map(|(f, _)| f.clone())
    }

    /// (lat, lon) vigentes ahora, o `None`.
    pub fn vigente(&self) -> Option<(f64, f64)> {
        self.vigente_en(Instant::now()).map(|f| (f.lat, f.lon))
    }

    pub fn texto_en(&self, instante: Instant) -> String {
        if let Some(f) = self.vigente_en(instante) {
            return format!("{:.5}, {:.5} ({} satélites)", f.lat, f.lon, f.satelites);
        }
        let e = candado(&self.0);
        match e.oido {
            Some(t) if instante.saturating_duration_since(t) < Self::CADUCA => format!("sin posición ({} satélites)", e.satelites),
            _ => "sin posición (el GPS no responde)".into(),
        }
    }
}

// ------------------------------------------------------------- analizadores

#[derive(Debug, Clone, PartialEq)]
pub enum Evento {
    Emisor(Mensaje),
    Fix(Fix),
    SinFix { satelites: u32 },
}

/// Cómo termina la descripción de un emisor BLE según su dirección.
pub const DIR_ROTA: &str = "dirección aleatoria (rota)";
pub const DIR_FIJA: &str = "dirección aleatoria fija";
pub const DIR_ALEATORIA: &str = "dirección aleatoria";
/// Las que cambian solas cada tanto: su fila es un seudónimo que no vuelve, y se depura.
pub const DIRECCIONES_QUE_ROTAN: [&str; 2] = [DIR_ROTA, DIR_ALEATORIA];

#[derive(Default)]
struct Anuncio {
    en_informe: bool,
    direccion: Option<String>,
    /// Lo que `btmon` pone entre paréntesis tras la dirección: fabricante del OUI o clase de aleatoria.
    nota: String,
    publica: bool,
    fabricante: Option<String>,
    nombre: Option<String>,
    rssi: Option<f64>,
}

/// Lee la salida de una sonda línea por línea. Tiene memoria porque `btmon` reparte un anuncio
/// en varias líneas y porque el fix del GPS se decide con dos tramas (RMC y GGA).
pub struct Analizador {
    formato: FormatoSonda,
    rmc_valido: Option<bool>,
    anuncio: Anuncio,
}

impl Analizador {
    pub fn nuevo(formato: FormatoSonda) -> Self {
        Analizador { formato, rmc_valido: None, anuncio: Anuncio::default() }
    }

    pub fn linea(&mut self, linea: &str) -> Option<Evento> {
        match self.formato {
            FormatoSonda::Nmea => self.nmea(linea),
            FormatoSonda::Btmon => self.btmon(linea),
            FormatoSonda::Tcpdump => analizar_baliza(linea).map(Evento::Emisor),
        }
    }

    /// `$GNRMC` dice si el receptor da el fix por válido; `$GNGGA` trae posición, calidad,
    /// satélites, HDOP y altitud. Hay posición solo si las dos lo afirman y la suma cuadra.
    fn nmea(&mut self, linea: &str) -> Option<Evento> {
        let cuerpo = linea.trim().strip_prefix('$')?;
        let (datos, suma) = cuerpo.rsplit_once('*')?;
        if u8::from_str_radix(suma.get(..2)?, 16).ok()? != datos.bytes().fold(0, |a, b| a ^ b) {
            return None;
        }
        let c: Vec<&str> = datos.split(',').collect();
        match c[0].get(2..)? {
            "RMC" => {
                self.rmc_valido = Some(c.get(2) == Some(&"A"));
                None
            }
            "GGA" => {
                let satelites = c.get(7).and_then(|s| s.parse().ok()).unwrap_or(0);
                let calidad: u8 = c.get(6).and_then(|s| s.parse().ok()).unwrap_or(0);
                let posicion = (|| Some((grados(c.get(2)?, c.get(3)?)?, grados(c.get(4)?, c.get(5)?)?)))();
                match posicion {
                    Some((lat, lon)) if calidad >= 1 && self.rmc_valido != Some(false) && lat.abs() <= 90.0 && lon.abs() <= 180.0 => {
                        Some(Evento::Fix(Fix {
                            lat,
                            lon,
                            alt_m: c.get(9).and_then(|s| s.parse().ok()),
                            satelites,
                            hdop: c.get(8).and_then(|s| s.parse().ok()),
                        }))
                    }
                    _ => Some(Evento::SinFix { satelites }),
                }
            }
            _ => None,
        }
    }

    /// Informes de anuncio de `btmon`. De cada uno se toma dirección, tipo, fabricante, nombre
    /// anunciado y RSSI; los datos del anuncio se ignoran. El informe se da por cerrado cuando
    /// empieza el siguiente, porque en los informes extendidos el RSSI llega antes que el nombre.
    fn btmon(&mut self, linea: &str) -> Option<Evento> {
        if linea.starts_with(['>', '<', '@', '=']) {
            let previo = self.cerrar();
            self.anuncio.en_informe = false;
            return previo;
        }
        let t = linea.trim();
        if t.contains("Advertising Report") {
            self.anuncio.en_informe = true;
            return None;
        }
        if !self.anuncio.en_informe {
            return None;
        }
        if t.starts_with("Event type:") {
            return self.cerrar();
        }
        let a = &mut self.anuncio;
        if let Some(x) = t.strip_prefix("Address type: ") {
            a.publica = x.starts_with("Public");
        } else if let Some(x) = t.strip_prefix("Address: ") {
            let (dir, nota) = x.split_once(' ').unwrap_or((x, ""));
            let valida = dir.len() == 17 && dir.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_hexdigit() });
            if valida {
                a.direccion = Some(dir.to_ascii_uppercase());
                a.nota = nota.trim_matches(['(', ')']).to_string();
            }
        } else if let Some(x) = t.strip_prefix("Company: ") {
            a.fabricante = Some(x.rsplit_once(" (").map_or(x, |p| p.0).to_string());
        } else if t.starts_with("Name (") {
            a.nombre = t.split_once("): ").map(|p| p.1.trim().to_string()).filter(|n| !n.is_empty());
        } else if let Some(x) = t.strip_prefix("RSSI: ") {
            a.rssi = x.split_whitespace().next().and_then(|n| n.parse().ok());
        }
        None
    }

    fn cerrar(&mut self) -> Option<Evento> {
        let a = std::mem::take(&mut self.anuncio);
        self.anuncio.en_informe = a.en_informe;
        let direccion = a.direccion?;
        let rssi = a.rssi?;
        let mut partes = Vec::new();
        if let Some(n) = a.nombre {
            partes.push(n);
        }
        // Con dirección pública, la nota es el fabricante del OUI; con aleatoria, su clase.
        match (a.fabricante, a.publica) {
            (Some(f), _) => partes.push(f),
            (None, true) if !a.nota.is_empty() && !a.nota.starts_with("OUI") => partes.push(a.nota.clone()),
            _ => {}
        }
        partes.push(if a.publica {
            "dirección pública".to_string()
        } else {
            match a.nota.as_str() {
                "Resolvable" => DIR_ROTA.to_string(),
                "Static" => DIR_FIJA.to_string(),
                _ => DIR_ALEATORIA.to_string(),
            }
        });
        Some(Evento::Emisor(Mensaje {
            identificador: direccion,
            descripcion: partes.join(" · "),
            frecuencia_hz: None,
            potencia_db: Some(rssi),
        }))
    }
}

/// `ddmm.mmmm` (o `dddmm.mmmm`) y hemisferio → grados decimales con signo.
fn grados(valor: &str, hemisferio: &str) -> Option<f64> {
    let v: f64 = valor.parse().ok()?;
    let enteros = (v / 100.0).trunc();
    let minutos = v - enteros * 100.0;
    if !(0.0..60.0).contains(&minutos) {
        return None;
    }
    let x = enteros + minutos / 60.0;
    match hemisferio {
        "N" | "E" => Some(x),
        "S" | "W" => Some(-x),
        _ => None,
    }
}

/// Una baliza tal como la imprime `tcpdump -e` en modo monitor:
/// `… 2437 MHz 11b -30dBm signal … BSSID:aa:bb:cc:dd:ee:ff … Beacon (red) [… Mbit] ESS CH: 6, PRIVACY`.
/// Se toma BSSID, nombre de red, canal, frecuencia, señal y si va cifrada.
fn analizar_baliza(linea: &str) -> Option<Mensaje> {
    let (antes, despues) = linea.split_once(" Beacon (")?;
    let bssid = antes.split_once("BSSID:")?.1.split_whitespace().next()?;
    let valido = bssid.len() == 17 && bssid.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_hexdigit() });
    if !valido {
        return None;
    }
    // El nombre puede traer paréntesis y corchetes: termina donde empieza la lista de velocidades,
    // que es el último «) [» de la línea.
    let (ssid, resto) = despues.rsplit_once(") [").or_else(|| despues.rsplit_once(')'))?;
    let mhz: Option<f64> = antes.split_once(" MHz").and_then(|p| p.0.rsplit(' ').next()).and_then(|n| n.parse().ok());
    let senal: Option<f64> = antes.split_once("dBm signal").and_then(|p| p.0.rsplit(' ').next()).and_then(|n| n.parse().ok());
    // El canal que anuncia la propia red manda: en 2.4 GHz una baliza se oye también desde los
    // canales vecinos. En 5 GHz casi nunca lo anuncia y se deduce de la frecuencia de recepción.
    let anunciado: Option<u32> =
        resto.split_once("CH: ").and_then(|p| p.1.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok());
    let canal = anunciado.or_else(|| mhz.and_then(canal_de));
    let mhz = canal.and_then(mhz_de).or(mhz);
    let mut partes = vec![if ssid.is_empty() { "(red oculta)".to_string() } else { ssid.to_string() }];
    if let Some(c) = canal {
        partes.push(format!("canal {c}"));
    }
    partes.push(if resto.contains("PRIVACY") { "cifrada" } else { "abierta" }.to_string());
    Some(Mensaje {
        identificador: bssid.to_ascii_lowercase(),
        descripcion: partes.join(" · "),
        frecuencia_hz: mhz.map(|m| m * 1e6),
        potencia_db: senal,
    })
}

/// Canal wifi de una frecuencia central en MHz (2.4 y 5 GHz).
fn canal_de(mhz: f64) -> Option<u32> {
    let f = mhz.round() as u32;
    match f {
        2484 => Some(14),
        2412..=2472 if (f - 2407) % 5 == 0 => Some((f - 2407) / 5),
        5160..=5885 if f % 5 == 0 => Some((f - 5000) / 5),
        _ => None,
    }
}

fn mhz_de(canal: u32) -> Option<f64> {
    match canal {
        1..=13 => Some(2407.0 + 5.0 * canal as f64),
        14 => Some(2484.0),
        32..=177 => Some(5000.0 + 5.0 * canal as f64),
        _ => None,
    }
}

// ------------------------------------------------------------------ proceso

/// Cada cuánto pasa cada cosa. Las pruebas lo acortan.
#[derive(Debug, Clone)]
pub struct Ritmo {
    /// Cada cuánto se vuelca a la base lo visto.
    pub volcado: Duration,
    /// Espera antes de volver a lanzar una sonda que se cayó.
    pub reintento: Duration,
    /// Separación entre filas del recorrido (`posiciones`).
    pub recorrido: Duration,
    /// Cada cuánto se depuran los emisores de dirección que rota.
    pub depuracion: Duration,
}

impl Default for Ritmo {
    fn default() -> Self {
        Ritmo { volcado: Duration::from_secs(5), reintento: Duration::from_secs(30), recorrido: Duration::from_secs(10), depuracion: Duration::from_secs(3600) }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cuenta {
    pub lineas: u64,
    /// Emisores distintos vistos desde que arrancó `dogma`.
    pub distintos: usize,
    /// De esos, los que no estaban en la base.
    pub nuevos: usize,
    /// Ya entregó alguna línea, o lleva unos segundos viva, desde su último arranque.
    pub corriendo: bool,
    pub caidas: u32,
}

pub struct Sondas {
    parar: Arc<AtomicBool>,
    hilos: Vec<JoinHandle<()>>,
    cuentas: Vec<(Sonda, Arc<Mutex<Cuenta>>)>,
    pub posicion: Posicion,
}

/// Lanza un hilo por cada sonda activa. Sin `registro` corren igual, pero no guardan.
pub fn lanzar(sondas: &[Sonda], registro: Option<Arc<Mutex<Registro>>>, ritmo: Ritmo) -> Sondas {
    let parar = Arc::new(AtomicBool::new(false));
    let posicion = Posicion::default();
    let mut hilos = Vec::new();
    let mut cuentas = Vec::new();
    for s in sondas.iter().filter(|s| s.activo) {
        let cuenta = Arc::new(Mutex::new(Cuenta::default()));
        cuentas.push((s.clone(), cuenta.clone()));
        let (s, registro, posicion, parar, ritmo) = (s.clone(), registro.clone(), posicion.clone(), parar.clone(), ritmo.clone());
        hilos.push(std::thread::spawn(move || atender(s, registro, posicion, cuenta, parar, ritmo)));
    }
    Sondas { parar, hilos, cuentas, posicion }
}

impl Sondas {
    pub fn hay(&self) -> bool {
        !self.cuentas.is_empty()
    }

    pub fn cuenta(&self, nombre: &str) -> Option<Cuenta> {
        self.cuentas.iter().find(|(s, _)| s.nombre == nombre).map(|(_, c)| candado(c).clone())
    }

    /// Una línea con el estado de todas, para imprimir al final de cada vuelta.
    pub fn resumen(&self) -> String {
        self.cuentas
            .iter()
            .map(|(s, c)| {
                let c = candado(c);
                if !c.corriendo {
                    format!("{}: {}", s.nombre, if c.caidas == 0 { "arrancando" } else { "caída" })
                } else if s.formato == FormatoSonda::Nmea {
                    format!("{}: {}", s.nombre, self.posicion.texto_en(Instant::now()))
                } else {
                    format!("{}: {} emisores ({} nuevos)", s.nombre, c.distintos, c.nuevos)
                }
            })
            .collect::<Vec<_>>()
            .join("  ·  ")
    }

    /// Cierra todas las sondas, espera a que suelten sus radios y devuelve el resumen final, ya
    /// con lo último que alcanzaron a guardar.
    pub fn detener(mut self) -> String {
        self.parar.store(true, Ordering::Relaxed);
        for h in self.hilos.drain(..) {
            let _ = h.join();
        }
        self.resumen()
    }
}

fn atender(s: Sonda, mut registro: Option<Arc<Mutex<Registro>>>, posicion: Posicion, cuenta: Arc<Mutex<Cuenta>>, parar: Arc<AtomicBool>, ritmo: Ritmo) {
    let mut vistos = HashSet::new();
    let mut ultimo_problema = String::new();
    while !parar.load(Ordering::Relaxed) {
        let problema = match una_corrida(&s, &mut registro, &posicion, &cuenta, &mut vistos, &parar, &ritmo) {
            Ok(None) => break,
            Ok(Some(p)) => p,
            Err(e) => format!("no se pudo lanzar la sonda «{}»: {e:#}", s.nombre),
        };
        {
            let mut c = candado(&cuenta);
            c.corriendo = false;
            c.caidas += 1;
        }
        // El mismo fallo cada 30 s no se repite en pantalla.
        if problema != ultimo_problema {
            eprintln!("dogma: SONDA CAÍDA: {problema}\n  La reintento cada {:.0} s; el barrido sigue.", ritmo.reintento.as_secs_f64());
            ultimo_problema = problema;
        }
        let hasta = Instant::now() + ritmo.reintento;
        while Instant::now() < hasta && !parar.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn espera_salida(hijo: &mut Child, tope: Duration) -> bool {
    let hasta = Instant::now() + tope;
    loop {
        if matches!(hijo.try_wait(), Ok(Some(_)) | Err(_)) {
            return true;
        }
        if Instant::now() >= hasta {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Corre la sonda hasta que `parar` se encienda (devuelve `None`) o hasta que se cierre sola
/// (devuelve qué pasó y qué revisar).
fn una_corrida(
    s: &Sonda,
    registro: &mut Option<Arc<Mutex<Registro>>>,
    posicion: &Posicion,
    cuenta: &Mutex<Cuenta>,
    vistos: &mut HashSet<String>,
    parar: &AtomicBool,
    ritmo: &Ritmo,
) -> std::io::Result<Option<String>> {
    let mut hijo = Command::new("sh")
        .arg("-c")
        .arg(&s.comando)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let pid = hijo.id();
    // Mientras esta tubería siga abierta, la sonda sigue. Se cierra al soltarla o al morir `dogma`.
    let entrada = hijo.stdin.take();

    let (tx, rx) = mpsc::channel::<String>();
    let salida = hijo.stdout.take().expect("stdout con tubería");
    // Los lectores no se esperan: un nieto del guion puede quedarse con la tubería un momento más.
    std::thread::spawn(move || {
        for l in lineas(salida) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let errores = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let error = hijo.stderr.take().expect("stderr con tubería");
    let cola = errores.clone();
    std::thread::spawn(move || {
        for l in lineas(error) {
            let mut c = candado(&cola);
            if c.len() == 5 {
                c.pop_front();
            }
            c.push_back(l);
        }
    });

    let mut analizador = Analizador::nuevo(s.formato);
    let mut pendientes: HashMap<String, Mensaje> = HashMap::new();
    let mut ultimo_volcado = Instant::now();
    let mut ultima_fila: Option<Instant> = None;
    let mut ultima_depuracion: Option<Instant> = None;
    // Una sonda que truena al arrancar no cuenta como viva: lo está cuando habla o aguanta un rato.
    let arranque = Instant::now();
    let mut viva = false;

    let mut atender_linea = |l: String, pendientes: &mut HashMap<String, Mensaje>, registro: &mut Option<Arc<Mutex<Registro>>>| {
        candado(cuenta).lineas += 1;
        match analizador.linea(&l) {
            Some(Evento::Emisor(m)) => {
                if vistos.insert(m.identificador.clone()) {
                    candado(cuenta).distintos = vistos.len();
                }
                // Dentro de un volcado, de cada emisor queda su mensaje más fuerte.
                match pendientes.get_mut(&m.identificador) {
                    Some(previo) if previo.potencia_db >= m.potencia_db => {}
                    Some(previo) => *previo = m,
                    None => {
                        pendientes.insert(m.identificador.clone(), m);
                    }
                }
            }
            Some(Evento::Fix(f)) => {
                let t = Instant::now();
                posicion.fijar(f.clone(), t);
                if ultima_fila.map_or(true, |u| t.duration_since(u) >= ritmo.recorrido) {
                    ultima_fila = Some(t);
                    guardar_o_soltar(registro, &s.nombre, |r| r.guardar_posicion(ahora(), &f));
                }
            }
            Some(Evento::SinFix { satelites }) => posicion.sin_fix(satelites, Instant::now()),
            None => {}
        }
    };

    let salio = loop {
        if parar.load(Ordering::Relaxed) {
            break None;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => {
                atender_linea(l, &mut pendientes, registro);
                if !viva {
                    viva = true;
                    candado(cuenta).corriendo = true;
                }
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(estado) = hijo.try_wait()? {
                    break Some(estado);
                }
                if !viva && arranque.elapsed() >= Duration::from_secs(2) {
                    viva = true;
                    candado(cuenta).corriendo = true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if ultimo_volcado.elapsed() >= ritmo.volcado {
            volcar(s, registro, &mut pendientes, posicion, cuenta);
            ultimo_volcado = Instant::now();
        }
        if ultima_depuracion.map_or(true, |u| u.elapsed() >= ritmo.depuracion) {
            depurar(s, registro);
            ultima_depuracion = Some(Instant::now());
        }
    };

    // Cerrar la entrada es la señal de apagado: el guion limpia su radio y sale.
    drop(entrada);
    if salio.is_none() && !espera_salida(&mut hijo, Duration::from_secs(4)) {
        senal_al_grupo("-TERM", pid);
        espera_salida(&mut hijo, Duration::from_secs(2));
    }
    senal_al_grupo("-KILL", pid);
    let _ = hijo.wait();

    std::thread::sleep(Duration::from_millis(50));
    while let Ok(l) = rx.try_recv() {
        atender_linea(l, &mut pendientes, registro);
    }
    volcar(s, registro, &mut pendientes, posicion, cuenta);

    Ok(salio.map(|estado| {
        let ultimas = candado(&errores).iter().cloned().collect::<Vec<_>>();
        let detalle = if ultimas.is_empty() { "(sin salida de error)".to_string() } else { ultimas.join("\n        ") };
        // sudo devuelve 1, no 127, cuando no encuentra el guion.
        let no_encontrado = estado.code() == Some(127) || ultimas.iter().any(|l| l.contains("not found"));
        match estado.code() {
            _ if no_encontrado => format!(
                "la sonda «{}» no encontró su programa (comando: {}). Las rutas de las sondas son relativas a la carpeta desde donde corres dogma: córrelo desde la del repo, revisa que el guion exista y sea ejecutable, o desactívala con activo = false.\n        {detalle}",
                s.nombre, s.comando
            ),
            c => format!(
                "la sonda «{}» se cerró{}. Sus últimas líneas:\n        {detalle}",
                s.nombre,
                c.map_or(" por una señal".to_string(), |c| format!(" con código {c}"))
            ),
        }
    }))
}

/// Corre una escritura en la base; si falla, lo dice y esta sonda deja de guardar.
fn guardar_o_soltar<T>(
    registro: &mut Option<Arc<Mutex<Registro>>>,
    nombre: &str,
    f: impl FnOnce(&mut Registro) -> anyhow::Result<T>,
) -> Option<T> {
    let resultado = f(&mut candado(registro.as_ref()?));
    match resultado {
        Ok(x) => Some(x),
        Err(e) => {
            eprintln!("dogma: SIN REGISTRO en la sonda «{nombre}»: {e:#}. Libera espacio o revisa la base; la sonda sigue sin guardar.");
            *registro = None;
            None
        }
    }
}

/// Saca de la base los emisores de dirección que rota que esta sonda no ve hace más de lo que
/// dice su `caduca_rotativas_h`. Sin esa clave no hace nada.
fn depurar(s: &Sonda, registro: &mut Option<Arc<Mutex<Registro>>>) {
    let Some(horas) = s.caduca_rotativas_h.filter(|h| *h > 0.0) else {
        return;
    };
    let antes_de = ahora() - (horas * 3600.0) as i64;
    match guardar_o_soltar(registro, &s.nombre, |r| r.depurar_emisores(&s.protocolo, &DIRECCIONES_QUE_ROTAN, antes_de)) {
        Some(n) if n > 0 => eprintln!(
            "dogma: {}: {n} direcciones que rotan llevaban más de {horas} h sin verse y salieron de la base (quedan contadas por día en «depurados»).",
            s.nombre
        ),
        _ => {}
    }
}

fn volcar(s: &Sonda, registro: &mut Option<Arc<Mutex<Registro>>>, pendientes: &mut HashMap<String, Mensaje>, posicion: &Posicion, cuenta: &Mutex<Cuenta>) {
    if pendientes.is_empty() {
        return;
    }
    let mensajes: Vec<Mensaje> = pendientes.drain().map(|(_, m)| m).collect();
    let donde = posicion.vigente();
    if let Some(r) = guardar_o_soltar(registro, &s.nombre, |r| r.guardar_emisores(&s.protocolo, ahora(), &mensajes, None, donde)) {
        candado(cuenta).nuevos += r.nuevos;
    }
}
