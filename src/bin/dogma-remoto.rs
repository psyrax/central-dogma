//! `dogma-remoto`: control y escucha de un deck sin pantalla desde otra computadora (SPEC-remoto.md).
//!
//! Todo viaja por ssh: el cliente lanza `ssh <deck> dogma --ctl …`, `--ctl-audio` o `--ctl-estado`
//! y habla con esos programas por su entrada y su salida. No abre puertos ni guarda nada del deck
//! salvo su nombre. Solo recepción, y el sonido que llega no se graba: se reproduce o se mide.
//!
//! - `dogma-remoto <host> <orden…>`: pasa la orden al control y muestra la respuesta. `sistema`,
//!   `gps`, `rds`, `aviones` y `avion <ICAO>` se muestran en texto; `ctl <orden…>` da el JSON tal cual.
//! - `dogma-remoto <host> escuchar [MHz]`: fija (si se da) y reproduce aquí hasta Ctrl-C.
//! - `dogma-remoto <host> oir <archivo>`: reproduce aquí una escucha grabada del deck
//!   (`dogma --ctl-escucha`). Lo que el análisis marca privado no se entrega: solo metadatos.
//! - `dogma-remoto <host> exploracion [id]`: la página de una exploración del agente en texto (la
//!   más reciente sin id), con su enlace en dogma-web (`dogma --ctl-exploracion`).
//! - `dogma-remoto <host>`: consola en la terminal con el estado en vivo y las teclas del muro.

use anyhow::{bail, Result};
use clap::Parser;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor},
    terminal::{self, ClearType},
    ExecutableCommand, QueueableCommand,
};
use dogma::remoto::{self, Medida, Medidor, Reproductor};
use serde_json::Value;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Control y escucha de un deck central-dogma sin pantalla, por ssh. Solo recepción.
#[derive(Parser, Debug, Clone)]
#[command(name = "dogma-remoto", version, after_help = "Ejemplos:\n  dogma-remoto terminal-dogma estado\n  dogma-remoto terminal-dogma fijar 96.1\n  dogma-remoto terminal-dogma escuchar 96.1\n  dogma-remoto terminal-dogma                  (consola)\n  dogma-remoto --ssh \"mi-ssh ssh\" terminal-dogma estado\n\nÓrdenes del deck: estado | fijar <MHz> | barrer | audio si|no | solo … | sintonizar [MHz] | dial … | memoria … | volumen … | seguir … (ver «dogma-remoto <host> ayuda»). «exploracion [id]» da la página de una exploración del agente en texto. «ctl <orden…>» pasa la orden tal cual (p. ej. la escucha grabada del deck: ctl escuchar 96.1 30).")]
struct Args {
    /// Con qué se llega al deck. Se le agregan el host y la línea a correr allá.
    #[arg(long, default_value = "ssh", value_name = "COMANDO")]
    ssh: String,

    /// Ruta de `dogma` en el deck (`~` se expande allá).
    #[arg(long, default_value = "~/Code/central-dogma/target/release/dogma", value_name = "RUTA")]
    deck_bin: String,

    /// Tasa del audio remoto: 48000, 24000, 16000, 12000 u 8000 Hz. Menos es menos red.
    #[arg(long, default_value_t = 48_000)]
    tasa: u32,

    /// Con escuchar: al salir deja la señal fija en el deck (sin esto, si la fijó este cliente, manda «barrer»).
    #[arg(long)]
    dejar: bool,

    /// Termina tras estos segundos (escuchar y consola). Sin esto: hasta Ctrl-C o Q.
    #[arg(long)]
    segundos: Option<f64>,

    /// No reproduce: solo mide nivel y tono de lo que llega (sirve para probar sin bocinas).
    #[arg(long)]
    sin_sonido: bool,

    /// Reproductor propio que lea PCM S16LE mono de su entrada; `{tasa}` se cambia por la tasa.
    #[arg(long, value_name = "COMANDO")]
    reproductor: Option<String>,

    /// Volumen de aquí, de 0 a 10 (el del deck no se toca).
    #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u8).range(0..=10))]
    volumen: u8,

    /// El deck: un nombre de ~/.ssh/config o usuario@máquina.
    host: String,

    /// La orden. Sin orden: la consola.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    orden: Vec<String>,
}

/// Salidas: 0 bien; 1 el deck dijo que no; 3 no se llegó al deck o no hay con qué (ssh, dogma apagado…).
const NO_ACEPTADA: i32 = 1;
const SIN_DECK: i32 = 3;

fn main() {
    let args = Args::parse();
    let codigo = match correr(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("dogma-remoto: {e:#}");
            SIN_DECK
        }
    };
    std::process::exit(codigo);
}

fn correr(args: &Args) -> Result<i32> {
    if !remoto::TASAS.contains(&args.tasa) {
        bail!("--tasa {}: es una de {}", args.tasa, remoto::TASAS.map(|t| t.to_string()).join(", "));
    }
    let lanzador = remoto::partir_lanzador(&args.ssh).map_err(anyhow::Error::msg)?;
    let deck = Deck { lanzador, host: args.host.clone(), bin: args.deck_bin.clone() };
    let palabras: Vec<&str> = args.orden.iter().map(String::as_str).collect();
    match palabras.as_slice() {
        [] | ["consola"] => consola(args, &deck),
        ["escuchar"] => escuchar(args, &deck, None),
        ["escuchar", mhz] => match mhz.replace(',', ".").trim_end_matches("mhz").trim_end_matches("MHz").parse::<f64>() {
            Ok(m) => escuchar(args, &deck, Some(m)),
            Err(_) => bail!("escuchar lleva una frecuencia en MHz o nada (oye lo que ya esté fijo), p. ej.: escuchar 96.1"),
        },
        ["escuchar", ..] => bail!("escuchar lleva solo la frecuencia en MHz. La escucha grabada del deck es otra orden: ctl escuchar <MHz> [segundos] [ancha]"),
        ["oir" | "oír", archivo] => oir(args, &deck, archivo),
        ["oir" | "oír", ..] => bail!("oir lleva el nombre de una escucha grabada, p. ej.: oir 20261129T051500Z-96p1000.sigmf-data (los nombres: ctl escuchas)"),
        ["exploracion" | "exploración"] => exploracion(&deck, ""),
        ["exploracion" | "exploración", id] => exploracion(&deck, id),
        ["ctl", resto @ ..] if !resto.is_empty() => orden_suelta(&deck, resto),
        ["sistema"] | ["gps"] | ["rds"] | ["avion" | "avión", _] => en_texto(&deck, &palabras),
        ["aviones"] => en_texto(&deck, &["estado"]),
        ["alerta"] | ["alerta", "ahora"] => en_texto(&deck, &palabras),
        orden => orden_suelta(&deck, orden),
    }
}

// ------------------------------------------------------------------ hablar con el deck

/// Cómo llegar al deck.
#[derive(Clone)]
struct Deck {
    lanzador: Vec<String>,
    host: String,
    bin: String,
}

impl Deck {
    fn comando(&self, argumentos: &[String]) -> Command {
        let mut c = Command::new(&self.lanzador[0]);
        c.args(&self.lanzador[1..]).arg(&self.host).arg(remoto::linea_remota(&self.bin, argumentos));
        c
    }

    /// Una orden al control. `Ok(respuesta)` si el deck contestó (aunque sea `ok:false`).
    fn pedir(&self, orden: &[&str]) -> Result<Value, String> {
        let mut argumentos = vec!["--ctl".to_string()];
        argumentos.extend(orden.iter().map(|s| s.to_string()));
        let salida = self.comando(&argumentos).stdin(Stdio::null()).output().map_err(|e| format!("no pude lanzar «{}» ({e}). Revisa --ssh", self.lanzador.join(" ")))?;
        let error = String::from_utf8_lossy(&salida.stderr);
        if !salida.status.success() {
            return Err(remoto::explicar_fallo(&self.host, &self.bin, salida.status.code(), &error));
        }
        let texto = String::from_utf8_lossy(&salida.stdout);
        serde_json::from_str(texto.trim()).map_err(|_| format!("el deck contestó algo que no es JSON: «{}»", remoto::limpio(texto.trim()).chars().take(200).collect::<String>()))
    }

    /// Lanza `dogma <argumentos>` en el deck con las tres salidas en tubería.
    fn lanzar(&self, argumentos: &[&str]) -> Result<Child, String> {
        let argumentos: Vec<String> = argumentos.iter().map(|s| s.to_string()).collect();
        self.comando(&argumentos).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("no pude lanzar «{}» ({e}). Revisa --ssh", self.lanzador.join(" ")))
    }
}

/// Órdenes que este cliente conoce y un dogma anterior no.
const NUEVAS: [&str; 8] = ["dial", "memoria", "volumen", "sistema", "gps", "rds", "avion", "alerta"];

/// `sistema`, `gps`, `rds`, `aviones`, `avion <ICAO>`, `alerta` y `alerta ahora` en texto, como
/// los muestra la consola.
/// `aviones` sale de `estado` (los recientes de la sesión).
fn en_texto(deck: &Deck, orden: &[&str]) -> Result<i32> {
    let r = deck.pedir(orden).map_err(anyhow::Error::msg)?;
    if r["ok"] != true {
        let error = r["error"].as_str().unwrap_or("el deck no aceptó la orden");
        if error.starts_with("no conozco la orden") {
            eprintln!("dogma-remoto: el dogma de {} no conoce «{}»: es una versión anterior al cliente remoto. Actualízalo allá (git pull y cargo build --release …)", deck.host, orden[0]);
        } else {
            eprintln!("dogma-remoto: el deck dijo que no: {}", remoto::limpio(error));
        }
        return Ok(NO_ACEPTADA);
    }
    let lineas = match orden[0] {
        "sistema" => lineas_sistema(&r),
        "gps" => lineas_gps(&r),
        "rds" => lineas_rds_todas(&r),
        "estado" => lineas_aviones(&r["aviones"], 20),
        "alerta" if orden.len() > 1 => vec![format!("{}{}", if r["ya_va"] == true { "" } else { "pedida: " }, texto(&r["nota"]))],
        "alerta" => lineas_alerta(&r["alerta"]),
        _ => lineas_avion(&r),
    };
    for l in lineas {
        println!("{l}");
    }
    Ok(0)
}

/// `exploracion [id]`: la página de una exploración en texto, armada en el deck con lo que guardó
/// (`dogma --ctl-exploracion`). Lo que cita del aire llega como texto y así se muestra.
fn exploracion(deck: &Deck, id: &str) -> Result<i32> {
    if !id.is_empty() && !dogma::explorar::id_valido(id) {
        bail!("«{}» no es el nombre de una exploración (una fecha: AAAAMMDD-HHMMSS, como las lista «ctl estado» o la web)", remoto::limpio(id));
    }
    let mut argumentos = vec!["--ctl-exploracion".to_string()];
    if !id.is_empty() {
        argumentos.push(id.to_string());
    }
    let salida = deck.comando(&argumentos).stdin(Stdio::null()).output().map_err(|e| anyhow::anyhow!("no pude lanzar «{}» ({e}). Revisa --ssh", deck.lanzador.join(" ")))?;
    let error = String::from_utf8_lossy(&salida.stderr);
    let texto_salida = String::from_utf8_lossy(&salida.stdout);
    let v: Value = match serde_json::from_str(texto_salida.trim()) {
        Ok(v) if salida.status.success() => v,
        _ => {
            eprintln!("dogma-remoto: {}", remoto::explicar_fallo(&deck.host, &deck.bin, salida.status.code(), &error));
            return Ok(SIN_DECK);
        }
    };
    if v["ok"] != true {
        eprintln!("dogma-remoto: el deck dijo que no: {}", remoto::limpio(v["error"].as_str().unwrap_or("sin motivo")));
        return Ok(NO_ACEPTADA);
    }
    for l in v["texto"].as_str().unwrap_or("").lines() {
        println!("{}", remoto::limpio(l));
    }
    Ok(0)
}

fn orden_suelta(deck: &Deck, orden: &[&str]) -> Result<i32> {
    let respuesta = deck.pedir(orden).map_err(anyhow::Error::msg)?;
    println!("{}", serde_json::to_string_pretty(&respuesta)?);
    if respuesta["ok"] == true {
        return Ok(0);
    }
    let error = respuesta["error"].as_str().unwrap_or("el deck no aceptó la orden");
    if error.starts_with("no conozco la orden") && NUEVAS.contains(&orden[0]) {
        eprintln!("dogma-remoto: el dogma de {} no conoce «{}»: es una versión anterior al cliente remoto. Actualízalo allá (git pull y cargo build --release …)", deck.host, orden[0]);
    } else {
        eprintln!("dogma-remoto: el deck dijo que no: {}", remoto::limpio(error));
    }
    Ok(NO_ACEPTADA)
}

// ------------------------------------------------------------------ escuchar

/// Lo que pasa mientras se escucha, para quien lo muestra.
enum Aviso {
    Conectado { tasa: u32, oyentes: u64, tope: u64 },
    Nivel(Medida),
    Corte { motivo: String, reintento: Duration },
}

/// Cómo terminó un intento de escucha.
enum Fin {
    /// Se pidió parar.
    Parado,
    /// Se cortó el flujo después de haber llegado algo, o falló sin remedio (`definitivo`).
    Corte { motivo: String, hubo_sonido: bool, definitivo: bool },
}

/// A dónde va el sonido: un reproductor de aquí, o a ningún lado (solo se mide).
struct Bocina {
    hijo: Option<Child>,
    entrada: Option<ChildStdin>,
    error: Arc<Mutex<String>>,
}

impl Bocina {
    fn abrir(r: Option<&Reproductor>) -> Result<Bocina, String> {
        let Some(r) = r else { return Ok(Bocina { hijo: None, entrada: None, error: Default::default() }) };
        let mut hijo = Command::new(&r.programa)
            .args(&r.argumentos)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("no pude abrir el reproductor «{}» ({e}). {}", r.programa, remoto::SIN_REPRODUCTOR))?;
        let error: Arc<Mutex<String>> = Default::default();
        if let Some(e) = hijo.stderr.take() {
            let error = error.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(e).lines().map_while(Result::ok) {
                    let l = l.trim().to_string();
                    if !l.is_empty() {
                        *error.lock().unwrap_or_else(|e| e.into_inner()) = l;
                    }
                }
            });
        }
        let entrada = hijo.stdin.take();
        Ok(Bocina { hijo: Some(hijo), entrada, error })
    }

    fn escribir(&mut self, crudo: &[u8]) -> Result<(), String> {
        match &mut self.entrada {
            None => Ok(()),
            Some(e) => e.write_all(crudo).map_err(|_| {
                let dijo = self.error.lock().unwrap_or_else(|e| e.into_inner()).clone();
                format!("el reproductor se cerró{}", if dijo.is_empty() { String::new() } else { format!(": {}", remoto::limpio(&dijo)) })
            }),
        }
    }
}

impl Drop for Bocina {
    fn drop(&mut self) {
        self.entrada.take();
        if let Some(mut h) = self.hijo.take() {
            let _ = h.kill();
            let _ = h.wait();
        }
    }
}

fn reproductor(args: &Args) -> Result<Option<Reproductor>> {
    if args.sin_sonido {
        return Ok(None);
    }
    match &args.reproductor {
        Some(texto) => Ok(Some(remoto::reproductor_propio(texto, args.tasa).map_err(anyhow::Error::msg)?)),
        None => match remoto::elegir_reproductor(args.tasa, remoto::en_path) {
            Some(r) => Ok(Some(r)),
            None => bail!("{}", remoto::SIN_REPRODUCTOR),
        },
    }
}

/// Un intento: abre `dogma --ctl-audio` en el deck y pasa lo que llegue a la bocina hasta que
/// se pida parar o se corte.
fn un_intento(deck: &Deck, tasa: u32, bocina: &mut Bocina, volumen: &AtomicU8, parar: &AtomicBool, avisar: &mut dyn FnMut(Aviso)) -> Fin {
    let tasa_texto = tasa.to_string();
    let mut hijo = match deck.lanzar(&["--ctl-audio", &tasa_texto]) {
        Ok(h) => h,
        Err(e) => return Fin::Corte { motivo: e, hubo_sonido: false, definitivo: true },
    };
    drop(hijo.stdin.take());
    // La cabecera (y los errores) del deck llegan por stderr.
    let (tx_cab, rx_cab) = mpsc::channel::<Value>();
    let error: Arc<Mutex<String>> = Default::default();
    if let Some(e) = hijo.stderr.take() {
        let error = error.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(e).lines().map_while(Result::ok) {
                match serde_json::from_str::<Value>(l.trim()) {
                    Ok(v) if v.get("formato").is_some() => {
                        let _ = tx_cab.send(v);
                    }
                    _ => {
                        let mut e = error.lock().unwrap_or_else(|e| e.into_inner());
                        e.push_str(&l);
                        e.push('\n');
                    }
                }
            }
        });
    }
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
    if let Some(mut s) = hijo.stdout.take() {
        std::thread::spawn(move || {
            let mut b = vec![0u8; 4096];
            while let Ok(n) = s.read(&mut b) {
                if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    let mut medidor = Medidor::nuevo(tasa);
    let (mut hubo_sonido, mut ultimo) = (false, Instant::now());
    let mut cuartos = Vec::new();
    let mut impar: Option<u8> = None;
    let fin = loop {
        if let Ok(c) = rx_cab.try_recv() {
            avisar(Aviso::Conectado { tasa: c["tasa_hz"].as_u64().unwrap_or(tasa as u64) as u32, oyentes: c["oyentes"].as_u64().unwrap_or(1), tope: c["tope_oyentes"].as_u64().unwrap_or(2) });
        }
        if parar.load(Ordering::SeqCst) {
            break Fin::Parado;
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(mut crudo) => {
                hubo_sonido = true;
                ultimo = Instant::now();
                for m in medidor.meter(&crudo) {
                    cuartos.push(m);
                }
                // Cuatro cuartos de segundo: una medida por segundo (la del último cuarto, con el nivel medio).
                if cuartos.len() >= 4 {
                    let nivel = 10.0 * (cuartos.iter().map(|m| 10f32.powf(m.nivel_dbfs / 10.0)).sum::<f32>() / cuartos.len() as f32).log10();
                    let tono = cuartos.last().and_then(|m| m.tono_hz);
                    avisar(Aviso::Nivel(Medida { nivel_dbfs: nivel, tono_hz: tono }));
                    cuartos.clear();
                }
                // Que la bocina reciba muestras enteras aunque ssh las parta.
                if let Some(b) = impar.take() {
                    crudo.insert(0, b);
                }
                if crudo.len() % 2 == 1 {
                    impar = crudo.pop();
                }
                remoto::aplicar_volumen(&mut crudo, volumen.load(Ordering::Relaxed));
                if let Err(e) = bocina.escribir(&crudo) {
                    break Fin::Corte { motivo: e, hubo_sonido, definitivo: true };
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // El deck manda silencio cuando no hay nada: si no llega ni eso, el enlace se colgó.
                if hubo_sonido && ultimo.elapsed() > Duration::from_secs(6) {
                    break Fin::Corte { motivo: "no llega nada del deck desde hace 6 s".into(), hubo_sonido, definitivo: false };
                }
                if !hubo_sonido && ultimo.elapsed() > Duration::from_secs(30) {
                    break Fin::Corte { motivo: "el deck no mandó audio en 30 s".into(), hubo_sonido, definitivo: false };
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let codigo = hijo.wait().ok().and_then(|s| s.code());
                // Lo último de stderr puede llegar un poco después que el cierre de stdout.
                std::thread::sleep(Duration::from_millis(100));
                let dijo = error.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let motivo = remoto::explicar_fallo(&deck.host, &deck.bin, codigo, &dijo);
                break Fin::Corte { motivo, hubo_sonido, definitivo: !hubo_sonido };
            }
        }
    };
    let _ = hijo.kill();
    let _ = hijo.wait();
    fin
}

/// Escucha con reintentos: si el flujo se corta después de haber sonado, vuelve a abrirlo con
/// espera creciente (1, 2, 4… hasta 30 s). Un fallo de entrada (ssh, dogma apagado, ocupado,
/// versión) no se reintenta. Devuelve `Err` con el motivo si terminó sin poder escuchar.
fn escuchar_con_reintentos(deck: &Deck, tasa: u32, bocina: &mut Bocina, volumen: &AtomicU8, parar: &AtomicBool, avisar: &mut dyn FnMut(Aviso)) -> Result<(), String> {
    let mut espera = Duration::from_secs(1);
    let mut alguna_vez = false;
    loop {
        match un_intento(deck, tasa, bocina, volumen, parar, avisar) {
            Fin::Parado => return Ok(()),
            Fin::Corte { motivo, hubo_sonido, definitivo } => {
                alguna_vez |= hubo_sonido;
                if hubo_sonido {
                    espera = Duration::from_secs(1);
                }
                if definitivo && !alguna_vez || motivo.starts_with("el reproductor") || motivo.starts_with("no pude") {
                    return Err(motivo);
                }
                avisar(Aviso::Corte { motivo: motivo.clone(), reintento: espera });
                let hasta = Instant::now() + espera;
                while Instant::now() < hasta {
                    if parar.load(Ordering::SeqCst) {
                        return Err(format!("se cortó el audio y no volvió: {motivo}"));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                espera = (espera * 2).min(Duration::from_secs(30));
            }
        }
    }
}

fn texto_medida(m: &Medida) -> String {
    let nivel = if m.nivel_dbfs.is_finite() { format!("{:6.1} dBFS", m.nivel_dbfs) } else { "silencio".into() };
    match m.tono_hz {
        Some(t) => format!("nivel {nivel}  tono {t:.0} Hz"),
        None => format!("nivel {nivel}"),
    }
}

/// Ctrl-C (o el fin de `--segundos`) enciende `parar`.
fn bandera_de_parada(args: &Args) -> Result<Arc<AtomicBool>> {
    let parar = Arc::new(AtomicBool::new(false));
    {
        let parar = parar.clone();
        ctrlc::set_handler(move || {
            if parar.swap(true, Ordering::SeqCst) {
                std::process::exit(130);
            }
        })?;
    }
    if let Some(s) = args.segundos {
        let parar = parar.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
            parar.store(true, Ordering::SeqCst);
        });
    }
    Ok(parar)
}

/// `oir <archivo>`: una escucha grabada, demodulada en el deck y reproducida aquí a 48 kHz.
/// El deck decide si se puede (la regla de `dogma::oir`); su «no» se muestra tal cual.
fn oir(args: &Args, deck: &Deck, archivo: &str) -> Result<i32> {
    if !dogma::oir::nombre_valido(archivo) {
        bail!("«{}» no es el nombre de una escucha (letras, dígitos, punto y guiones, terminado en .sigmf-data)", remoto::limpio(archivo));
    }
    let tasa = dogma::audio::TASA_AUDIO;
    let r = reproductor(&Args { tasa, ..args.clone() })?;
    let mut bocina = Bocina::abrir(r.as_ref()).map_err(anyhow::Error::msg)?;
    let parar = bandera_de_parada(args)?;
    let mut hijo = deck.lanzar(&["--ctl-escucha", archivo]).map_err(anyhow::Error::msg)?;
    drop(hijo.stdin.take());
    let error: Arc<Mutex<String>> = Default::default();
    let lector_error = hijo.stderr.take().map(|e| {
        let error = error.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(e).lines().map_while(Result::ok) {
                match serde_json::from_str::<Value>(l.trim()) {
                    Ok(v) if v.get("formato").is_some() => eprintln!("dogma-remoto: oyendo {} · {} · {:.1} s · Ctrl-C para salir", "la escucha", v["modo"].as_str().unwrap_or("?"), v["segundos"].as_f64().unwrap_or(0.0)),
                    _ => {
                        let mut e = error.lock().unwrap_or_else(|e| e.into_inner());
                        e.push_str(&l);
                        e.push('\n');
                    }
                }
            }
        })
    });
    let mut medidor = Medidor::nuevo(tasa);
    let (mut bytes, mut impar) = (0u64, None::<u8>);
    if let Some(mut salida) = hijo.stdout.take() {
        let mut b = vec![0u8; 9600];
        while !parar.load(Ordering::SeqCst) {
            let n = match salida.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let mut crudo = b[..n].to_vec();
            if let Some(x) = impar.take() {
                crudo.insert(0, x);
            }
            if crudo.len() % 2 == 1 {
                impar = crudo.pop();
            }
            bytes += crudo.len() as u64;
            let _ = medidor.meter(&crudo);
            remoto::aplicar_volumen(&mut crudo, args.volumen);
            if let Err(e) = bocina.escribir(&crudo) {
                eprintln!("dogma-remoto: {e}");
                return Ok(SIN_DECK);
            }
        }
    }
    let _ = hijo.kill();
    let codigo = hijo.wait().ok().and_then(|s| s.code());
    if let Some(h) = lector_error {
        let _ = h.join();
    }
    if bytes == 0 && !parar.load(Ordering::SeqCst) {
        let dijo = error.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let limpio = remoto::limpio(dijo.trim().trim_start_matches("dogma: "));
        if limpio.contains(dogma::oir::PRIVADA) || limpio.starts_with("esa escucha") || limpio.starts_with("el plan") || limpio.starts_with("pesa") || limpio.starts_with("no es SigMF") {
            eprintln!("dogma-remoto: el deck dijo que no: {limpio}");
            return Ok(NO_ACEPTADA);
        }
        eprintln!("dogma-remoto: {}", remoto::explicar_fallo(&deck.host, &deck.bin, codigo, &dijo));
        return Ok(SIN_DECK);
    }
    eprintln!("dogma-remoto: fin de la escucha ({:.1} s)", bytes as f64 / 2.0 / tasa as f64);
    Ok(0)
}

fn escuchar(args: &Args, deck: &Deck, mhz: Option<f64>) -> Result<i32> {
    // Antes de tocar el deck: que haya con qué sonar aquí.
    let r = reproductor(args)?;
    let mut bocina = Bocina::abrir(r.as_ref()).map_err(anyhow::Error::msg)?;
    let fijada = match mhz {
        None => None,
        Some(m) => {
            let respuesta = deck.pedir(&["fijar", &m.to_string()]).map_err(anyhow::Error::msg)?;
            if respuesta["ok"] != true {
                eprintln!("dogma-remoto: el deck no fijó {m} MHz: {}", remoto::limpio(respuesta["error"].as_str().unwrap_or("sin motivo")));
                return Ok(NO_ACEPTADA);
            }
            eprintln!("dogma-remoto: fijé {m} MHz en {} (el receptor llega al terminar el plan en curso)", deck.host);
            Some(m)
        }
    };
    let parar = bandera_de_parada(args)?;
    let volumen = AtomicU8::new(args.volumen);
    let en_terminal = std::io::stderr().is_terminal();
    let como = match &r {
        Some(r) => format!("por {}", r.programa),
        None => "sin sonar (--sin-sonido: solo se mide)".into(),
    };
    let mut avisar = |a: Aviso| match a {
        Aviso::Conectado { tasa, oyentes, tope } => eprintln!("dogma-remoto: oyendo a {} a {tasa} Hz {como} · oyentes {oyentes}/{tope} · Ctrl-C para salir", deck.host),
        Aviso::Nivel(m) if en_terminal => eprint!("\r{:<60}", texto_medida(&m)),
        Aviso::Nivel(m) => eprintln!("{}", texto_medida(&m)),
        Aviso::Corte { motivo, reintento } => eprintln!("{}dogma-remoto: SE CORTÓ EL AUDIO: {}. Reintento en {} s", if en_terminal { "\n" } else { "" }, remoto::limpio(&motivo), reintento.as_secs()),
    };
    let resultado = escuchar_con_reintentos(deck, args.tasa, &mut bocina, &volumen, &parar, &mut avisar);
    drop(bocina);
    if en_terminal {
        eprintln!();
    }
    // Si este cliente fijó, lo suelta al salir (salvo --dejar), pero solo si sigue en esa señal.
    if let (Some(m), false) = (fijada, args.dejar) {
        match deck.pedir(&["estado"]) {
            Ok(e) if e["senal_fija"]["mhz"].as_f64().is_some_and(|f| (f - m).abs() < 1e-6) => match deck.pedir(&["barrer"]) {
                Ok(_) => eprintln!("dogma-remoto: solté {m} MHz: el deck vuelve a barrer (--dejar la habría dejado fija)"),
                Err(e) => eprintln!("dogma-remoto: NO PUDE SOLTAR {m} MHz: {e}. Suéltala con: dogma-remoto {} barrer", deck.host),
            },
            Ok(_) => eprintln!("dogma-remoto: el deck ya no está en {m} MHz (lo cambió alguien más): no lo toco"),
            Err(e) => eprintln!("dogma-remoto: NO PUDE REVISAR si sigue fija {m} MHz: {e}. Si hace falta: dogma-remoto {} barrer", deck.host),
        }
    }
    match resultado {
        Ok(()) => Ok(0),
        Err(motivo) => {
            eprintln!("dogma-remoto: {}", remoto::limpio(&motivo));
            Ok(SIN_DECK)
        }
    }
}

// ------------------------------------------------------------------ la consola

/// Lo que llega por la conexión de estado.
enum DelDeck {
    Estado(Value),
    Respuesta(Value),
    Fin(String),
}

/// La conexión de estado (`dogma --ctl-estado`): lee estado y respuestas, manda órdenes.
struct Enlace {
    hijo: Child,
    entrada: ChildStdin,
    rx: Receiver<DelDeck>,
}

impl Enlace {
    fn abrir(deck: &Deck) -> Result<Enlace, String> {
        let mut hijo = deck.lanzar(&["--ctl-estado"])?;
        let entrada = hijo.stdin.take().expect("stdin en tubería");
        let salida = hijo.stdout.take().expect("stdout en tubería");
        let error = hijo.stderr.take().expect("stderr en tubería");
        let (tx, rx) = mpsc::channel();
        let dijo: Arc<Mutex<String>> = Default::default();
        {
            let dijo = dijo.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(error).lines().map_while(Result::ok) {
                    let mut d = dijo.lock().unwrap_or_else(|e| e.into_inner());
                    d.push_str(&l);
                    d.push('\n');
                }
            });
        }
        let (host, bin) = (deck.host.clone(), deck.bin.clone());
        std::thread::spawn(move || {
            for l in BufReader::new(salida).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                let ev = match v.get("respuesta") {
                    Some(r) => DelDeck::Respuesta(r.clone()),
                    None => DelDeck::Estado(v),
                };
                if tx.send(ev).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(150));
            let d = dijo.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let motivo = if d.trim().is_empty() { "el deck cerró el flujo de estado".to_string() } else { remoto::explicar_fallo(&host, &bin, if d.contains("ssh:") { Some(255) } else { None }, &d) };
            let _ = tx.send(DelDeck::Fin(motivo));
        });
        Ok(Enlace { hijo, entrada, rx })
    }

    fn mandar(&mut self, orden: &str) -> bool {
        writeln!(self.entrada, "{orden}").and_then(|_| self.entrada.flush()).is_ok()
    }
}

impl Drop for Enlace {
    fn drop(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

/// El sonido remoto que se enciende y apaga con A en la consola.
struct Oido {
    parar: Arc<AtomicBool>,
    hilo: Option<std::thread::JoinHandle<()>>,
    nota: Arc<Mutex<String>>,
}

impl Oido {
    fn abrir(deck: &Deck, args: &Args, volumen: Arc<AtomicU8>) -> Result<Oido, String> {
        let r = reproductor(args).map_err(|e| format!("{e:#}"))?;
        let parar = Arc::new(AtomicBool::new(false));
        let nota: Arc<Mutex<String>> = Arc::new(Mutex::new("conectando el audio…".into()));
        let hilo = {
            let (deck, parar, nota, tasa) = (deck.clone(), parar.clone(), nota.clone(), args.tasa);
            std::thread::spawn(move || {
                let poner = |t: String| *nota.lock().unwrap_or_else(|e| e.into_inner()) = t;
                let mut bocina = match Bocina::abrir(r.as_ref()) {
                    Ok(b) => b,
                    Err(e) => return poner(format!("SIN AUDIO: {e}")),
                };
                let como = r.as_ref().map_or("midiendo".to_string(), |r| r.programa.clone());
                let mut avisar = |a: Aviso| match a {
                    Aviso::Conectado { tasa, oyentes, tope } => poner(format!("{} kHz por {como} · oyentes {oyentes}/{tope}", tasa / 1000)),
                    Aviso::Nivel(m) => {
                        let mut n = nota.lock().unwrap_or_else(|e| e.into_inner());
                        let base = n.split(" · nivel").next().unwrap_or("").to_string();
                        *n = format!("{base} · {}", texto_medida(&m));
                    }
                    Aviso::Corte { motivo, reintento } => poner(format!("SE CORTÓ: {motivo}. Reintento en {} s", reintento.as_secs())),
                };
                if let Err(e) = escuchar_con_reintentos(&deck, tasa, &mut bocina, &volumen, &parar, &mut avisar) {
                    poner(format!("SIN AUDIO: {e}"));
                }
            })
        };
        Ok(Oido { parar, hilo: Some(hilo), nota })
    }

    fn nota(&self) -> String {
        self.nota.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn vivo(&self) -> bool {
        self.hilo.as_ref().is_some_and(|h| !h.is_finished())
    }
}

impl Drop for Oido {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::SeqCst);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
    }
}

/// Los modos rápidos de C (bandas a barrer), en el orden en que se recorren.
const MODOS_RAPIDOS: [&str; 4] = ["solo todo", "solo aviones", "solo alertas", "solo restaurar"];

/// Lo que hace una tecla de la consola: una orden al deck o algo de aquí.
#[derive(Debug, PartialEq)]
enum Accion {
    Orden(String),
    Salir,
    Audio,
    Volumen(i8),
    Bandas,
    Ayuda,
    Panel,
    Teclear(char),
    Borrar,
    Confirmar,
    Nada,
}

fn accion(codigo: KeyCode, modificadores: KeyModifiers) -> Accion {
    use Accion::*;
    let orden = |s: &str| Orden(s.to_string());
    if modificadores.contains(KeyModifiers::CONTROL) {
        return if codigo == KeyCode::Char('c') { Salir } else { Nada };
    }
    match codigo {
        KeyCode::Char('q' | 'Q') => Salir,
        KeyCode::Char('s' | 'S') => orden("sintonizar"),
        KeyCode::Char('b' | 'B') => orden("barrer"),
        KeyCode::Char('a' | 'A') => Audio,
        KeyCode::Char('+' | '=') => Volumen(1),
        KeyCode::Char('-') => Volumen(-1),
        KeyCode::Char('c' | 'C') => Bandas,
        KeyCode::Char('u' | 'U') => orden("dial buscar arriba"),
        KeyCode::Char('d' | 'D') => orden("dial buscar abajo"),
        KeyCode::Char('n' | 'N') => orden("memoria siguiente"),
        KeyCode::Char('p' | 'P') => orden("memoria anterior"),
        KeyCode::Char('g' | 'G') => orden("memoria guardar"),
        KeyCode::Char('x' | 'X') => orden("memoria borrar"),
        KeyCode::Char('o' | 'O') => orden("dial modo siguiente"),
        KeyCode::Char('k' | 'K') => orden("dial silenciador mas"),
        KeyCode::Char('j' | 'J') => orden("dial silenciador menos"),
        KeyCode::Char('h' | 'H' | '?') => Ayuda,
        KeyCode::Char('i' | 'I') => Panel,
        KeyCode::Char('w' | 'W') => orden("alerta ahora"),
        KeyCode::Char(c @ ('0'..='9' | '.' | ',')) => Teclear(c),
        KeyCode::Right => orden("dial mover 1"),
        KeyCode::Left => orden("dial mover -1"),
        KeyCode::PageUp => orden("dial mover 10"),
        KeyCode::PageDown => orden("dial mover -10"),
        KeyCode::Up => orden("dial paso mas"),
        KeyCode::Down => orden("dial paso menos"),
        KeyCode::Backspace => Borrar,
        KeyCode::Enter => Confirmar,
        KeyCode::Esc => Borrar,
        _ => Nada,
    }
}

const AYUDA_TECLAS: &str = "I panel (sistema · GPS · aviones) · S sintonizador · ←/→ dial · RePág/AvPág ±10 · ↑/↓ paso · dígitos+Enter MHz · O modo · K/J silenciador · U/D buscar · N/P memorias · G guardar · X borrar · B barrer · W alerta ahora · A audio aquí · +/− volumen aquí · C bandas · Q salir";

/// Estado de la consola.
struct Consola {
    host: String,
    estado: Option<Value>,
    aviso: Option<(String, bool)>,
    tecleado: String,
    modo_rapido: usize,
    volumen: Arc<AtomicU8>,
    oido: Option<Oido>,
    enlace_nota: Option<String>,
    ayuda: bool,
    /// El panel de abajo (tecla I): ninguno, sistema, GPS o aviones.
    panel: Panel,
    /// La última respuesta de `sistema` y de `gps` (se piden cada pocos segundos con el panel abierto).
    sistema: Option<Value>,
    gps: Option<Value>,
    /// Qué respuestas del deck son de este panel y no de una tecla (llegan en orden).
    pedidas: std::collections::VecDeque<Option<&'static str>>,
}

/// El panel de la consola que se alterna con I.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Panel {
    Ninguno,
    Sistema,
    Gps,
    Aviones,
}

impl Panel {
    fn siguiente(self) -> Panel {
        match self {
            Panel::Ninguno => Panel::Sistema,
            Panel::Sistema => Panel::Gps,
            Panel::Gps => Panel::Aviones,
            Panel::Aviones => Panel::Ninguno,
        }
    }

    /// La orden que lo llena (aviones viene en `estado`).
    fn orden(self) -> Option<&'static str> {
        match self {
            Panel::Sistema => Some("sistema"),
            Panel::Gps => Some("gps"),
            _ => None,
        }
    }
}

/// Cada cuánto se vuelve a pedir lo del panel.
const PANEL_CADA: Duration = Duration::from_secs(3);

fn consola(args: &Args, deck: &Deck) -> Result<i32> {
    let mut enlace = Enlace::abrir(deck).map_err(anyhow::Error::msg)?;
    // El primer estado antes de tocar la terminal: si ssh pide contraseña o falla, se ve normal.
    let primero = match enlace.rx.recv_timeout(Duration::from_secs(20)) {
        Ok(DelDeck::Estado(v)) => v,
        Ok(DelDeck::Fin(motivo)) => bail!("{}", remoto::limpio(&motivo)),
        Ok(DelDeck::Respuesta(_)) => bail!("el deck contestó una orden que nadie mandó"),
        Err(_) => bail!("el deck no mandó su estado en 20 s. Prueba «dogma-remoto {} estado» para ver qué pasa", deck.host),
    };
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if !tty {
        return consola_en_lineas(args, deck, enlace, primero);
    }
    let mut c = Consola {
        host: deck.host.clone(),
        estado: Some(primero),
        aviso: None,
        tecleado: String::new(),
        modo_rapido: 0,
        volumen: Arc::new(AtomicU8::new(args.volumen)),
        oido: None,
        enlace_nota: None,
        ayuda: false,
        panel: Panel::Ninguno,
        sistema: None,
        gps: None,
        pedidas: Default::default(),
    };
    let _terminal = Terminal::tomar()?;
    let mut panel_pedido = Instant::now() - PANEL_CADA;
    let fin = args.segundos.map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
    let mut reconectar: Option<(Instant, Duration)> = None;
    let mut dibujado = Instant::now() - Duration::from_secs(1);
    let mut sucio = true;
    loop {
        if fin.is_some_and(|f| Instant::now() >= f) {
            break;
        }
        // Lo que llegó del deck.
        loop {
            match enlace.rx.try_recv() {
                Ok(DelDeck::Estado(v)) => {
                    c.estado = Some(v);
                    c.enlace_nota = None;
                    sucio = true;
                }
                Ok(DelDeck::Respuesta(r)) => {
                    match c.pedidas.pop_front().flatten() {
                        Some("sistema") => c.sistema = Some(r),
                        Some(_) => c.gps = Some(r),
                        None => c.aviso = Some(resumen_respuesta(&r)),
                    }
                    sucio = true;
                }
                Ok(DelDeck::Fin(motivo)) => {
                    let espera = reconectar.map_or(Duration::from_secs(1), |(_, e)| (e * 2).min(Duration::from_secs(30)));
                    reconectar = Some((Instant::now() + espera, espera));
                    c.enlace_nota = Some(format!("SE CORTÓ EL ENLACE: {motivo}. Reintento en {} s", espera.as_secs()));
                    sucio = true;
                    break;
                }
                Err(_) => break,
            }
        }
        if let Some((cuando, espera)) = reconectar {
            if Instant::now() >= cuando {
                match Enlace::abrir(deck) {
                    Ok(e) => {
                        enlace = e;
                        c.pedidas.clear();
                        reconectar = None;
                        c.enlace_nota = Some("reconectando…".into());
                    }
                    Err(m) => {
                        let e = (espera * 2).min(Duration::from_secs(30));
                        reconectar = Some((Instant::now() + e, e));
                        c.enlace_nota = Some(format!("SE CORTÓ EL ENLACE: {m}. Reintento en {} s", e.as_secs()));
                    }
                }
                sucio = true;
            }
        }
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(k) = event::read()? {
                if k.kind != KeyEventKind::Release {
                    sucio = true;
                    match accion(k.code, k.modifiers) {
                        Accion::Salir => break,
                        Accion::Orden(o) => {
                            if reconectar.is_some() || !enlace.mandar(&o) {
                                c.aviso = Some(("sin enlace con el deck: la orden no salió".into(), false));
                            } else {
                                c.pedidas.push_back(None);
                            }
                        }
                        Accion::Panel => {
                            c.panel = c.panel.siguiente();
                            panel_pedido = Instant::now() - PANEL_CADA;
                        }
                        Accion::Audio => match c.oido.take() {
                            Some(o) => {
                                drop(o);
                                c.aviso = Some(("audio aquí: apagado".into(), true));
                            }
                            None => match Oido::abrir(deck, args, c.volumen.clone()) {
                                Ok(o) => c.oido = Some(o),
                                Err(e) => c.aviso = Some((e, false)),
                            },
                        },
                        Accion::Volumen(p) => {
                            let v = (c.volumen.load(Ordering::Relaxed) as i8 + p).clamp(0, 10) as u8;
                            c.volumen.store(v, Ordering::Relaxed);
                        }
                        Accion::Bandas => {
                            let o = MODOS_RAPIDOS[c.modo_rapido % MODOS_RAPIDOS.len()];
                            c.modo_rapido += 1;
                            if !enlace.mandar(o) {
                                c.aviso = Some(("sin enlace con el deck: la orden no salió".into(), false));
                            } else {
                                c.pedidas.push_back(None);
                            }
                        }
                        Accion::Ayuda => c.ayuda = !c.ayuda,
                        Accion::Teclear(ch) => {
                            if c.tecleado.len() < 10 {
                                c.tecleado.push(if ch == ',' { '.' } else { ch });
                            }
                        }
                        Accion::Borrar => {
                            c.tecleado.pop();
                        }
                        Accion::Confirmar => {
                            if !c.tecleado.is_empty() {
                                let o = format!("sintonizar {}", std::mem::take(&mut c.tecleado));
                                if !enlace.mandar(&o) {
                                    c.aviso = Some(("sin enlace con el deck: la orden no salió".into(), false));
                                } else {
                                    c.pedidas.push_back(None);
                                }
                            }
                        }
                        Accion::Nada => sucio = false,
                    }
                }
            }
        }
        // Lo del panel se vuelve a pedir cada pocos segundos mientras está a la vista.
        if let Some(o) = c.panel.orden().filter(|_| reconectar.is_none() && panel_pedido.elapsed() >= PANEL_CADA) {
            if enlace.mandar(o) {
                c.pedidas.push_back(Some(o));
            }
            panel_pedido = Instant::now();
        }
        if c.oido.as_ref().is_some_and(|o| !o.vivo()) {
            let o = c.oido.take().expect("hay oído");
            c.aviso = Some((o.nota(), false));
            sucio = true;
        }
        // El nivel del audio cambia solo: se vuelve a dibujar dos veces por segundo.
        if sucio || dibujado.elapsed() > Duration::from_millis(500) {
            dibujar(&c)?;
            dibujado = Instant::now();
            sucio = false;
        }
    }
    drop(c.oido.take());
    Ok(0)
}

/// Sin terminal (salida a un archivo o entrada que no es teclado): una línea de resumen por
/// estado (como mucho una por segundo) y las órdenes se leen de la entrada, una por línea. Se
/// termina al acabarse la entrada, con `--segundos` o si se corta el enlace.
fn consola_en_lineas(args: &Args, _deck: &Deck, mut enlace: Enlace, primero: Value) -> Result<i32> {
    println!("{}", resumen_linea(&primero));
    for l in lineas_aviones(&primero["aviones"], 8) {
        println!("{l}");
    }
    // Lo que la consola con terminal enseña en su panel (I): el sistema y el GPS, una vez, en texto.
    // Las respuestas llegan en orden: las primeras son estas.
    let mut propias = std::collections::VecDeque::new();
    for o in ["sistema", "gps"] {
        if enlace.mandar(o) {
            propias.push_back(o);
        }
    }
    let mut pendientes_propias = propias.len();
    let (tx, rx_entrada) = mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(Some(l)).is_err() {
                return;
            }
        }
        let _ = tx.send(None);
    });
    let fin = args.segundos.map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
    let mut impreso = Instant::now();
    let mut pendientes = 0usize;
    let mut entrada_abierta = true;
    loop {
        if fin.is_some_and(|f| Instant::now() >= f) {
            return Ok(0);
        }
        while let Ok(l) = rx_entrada.try_recv() {
            match l {
                Some(o) if !o.trim().is_empty() => {
                    if !enlace.mandar(o.trim()) {
                        bail!("se cortó el enlace con el deck al mandar «{}»", o.trim());
                    }
                    pendientes += 1;
                }
                Some(_) => {}
                None => entrada_abierta = false,
            }
        }
        // Se acabó la entrada y no falta ninguna respuesta: listo.
        if !entrada_abierta && pendientes == 0 && pendientes_propias == 0 {
            return Ok(0);
        }
        match enlace.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(DelDeck::Estado(v)) => {
                if impreso.elapsed() >= Duration::from_secs(1) {
                    println!("{}", resumen_linea(&v));
                    impreso = Instant::now();
                }
            }
            Ok(DelDeck::Respuesta(r)) => match propias.pop_front() {
                Some(o) => {
                    pendientes_propias = pendientes_propias.saturating_sub(1);
                    let lineas = match (r["ok"] == true, o) {
                        (false, _) => vec![format!("{} — el deck no lo dio: {}", o.to_uppercase(), remoto::limpio(r["error"].as_str().unwrap_or("sin detalle")))],
                        (true, "sistema") => lineas_sistema(&r),
                        _ => lineas_gps(&r),
                    };
                    for l in lineas {
                        println!("{l}");
                    }
                }
                None => {
                    pendientes = pendientes.saturating_sub(1);
                    println!("{}", serde_json::to_string(&r)?);
                }
            },
            Ok(DelDeck::Fin(motivo)) => {
                eprintln!("dogma-remoto: SE CORTÓ EL ENLACE: {}", remoto::limpio(&motivo));
                return Ok(SIN_DECK);
            }
            Err(_) => {}
        }
        std::io::stdout().flush()?;
    }
}

fn resumen_respuesta(r: &Value) -> (String, bool) {
    if r["ok"] == true {
        let nota = r["nota"].as_str().map(String::from).or_else(|| r["sintonizador"]["aviso"].as_str().map(String::from));
        (remoto::limpio(&nota.unwrap_or_else(|| "hecho".into())), true)
    } else {
        (remoto::limpio(r["error"].as_str().unwrap_or("el deck dijo que no")), false)
    }
}

fn mhz(v: &Value) -> String {
    v.as_f64().map_or("—".into(), |m| format!("{m:.4} MHz"))
}

fn texto(v: &Value) -> String {
    remoto::limpio(v.as_str().unwrap_or(""))
}

/// Una línea para el modo sin terminal.
fn resumen_linea(e: &Value) -> String {
    let fija = if e["senal_fija"].is_null() { "sin señal fija".to_string() } else { format!("fija {} {}", mhz(&e["senal_fija"]["mhz"]), texto(&e["senal_fija"]["nombre"])) };
    let dial = if e["sintonizador"].is_null() { String::new() } else { format!(" | dial {} {}", mhz(&e["sintonizador"]["mhz"]), texto(&e["sintonizador"]["modo"])) };
    let rds = if e["rds"].is_null() { String::new() } else { format!(" | {}", resumen_rds(&e["rds"])) };
    format!(
        "fase {} | plan {} | {fija}{dial}{rds} | audio deck {} · oyentes {}/{} | contactos {} | radio {} | gps {} | aviones {} | alerta {}{}",
        texto(&e["fase"]),
        texto(&e["plan"]),
        if e["audio"]["activo"] == true { "sí" } else { "no" },
        e["audio"]["oyentes_remotos"],
        e["audio"]["tope_oyentes"],
        e["contactos_vistos"],
        texto(&e["radio"]["estado"]),
        resumen_gps(e),
        e["aviones"]["en_sesion"],
        resumen_alerta(&e["alerta"]),
        resumen_exploracion(e).map(|x| format!(" | {x}")).unwrap_or_default()
    )
}

/// La alerta temprana en pocas palabras: si vigila y cómo va la escucha a pedido (W).
fn resumen_alerta(a: &Value) -> String {
    if a["activo"] != true {
        return "apagada".into();
    }
    let pedida = match (a["pedida"] == true, a["escuchando"] == true) {
        (true, false) => " · a pedido: ESPERANDO TURNO".to_string(),
        (true, true) => " · a pedido: ESCUCHANDO".to_string(),
        _ => match &a["ultima_pedida"] {
            p if p.is_null() => String::new(),
            p if !p["error"].is_null() => format!(" · a pedido: no corrió ({})", texto(&p["error"])),
            p => format!(" · a pedido: terminó, {} boletines", p["boletines"]),
        },
    };
    format!("vigila{pedida}")
}

/// `alerta`: los canales de alerta temprana en texto.
fn lineas_alerta(a: &Value) -> Vec<String> {
    let mut l = vec![format!("alerta    {}", resumen_alerta(a))];
    l.push(format!(
        "turno     {} s cada {} · umbral +{} dB · escuchando {}",
        a["segundos"],
        a["cada_min"].as_f64().map(|m| format!("{m:.0} min")).unwrap_or_else(|| format!("{} vueltas", a["cada_vueltas"])),
        a["umbral_db"],
        if a["escuchando"] == true { "sí" } else { "no" }
    ));
    for c in a["canales"].as_array().into_iter().flatten() {
        let nivel = c["sobre_piso_db"].as_f64().map(|d| format!("{d:+.1} dB")).unwrap_or_else(|| "sin medir".into());
        l.push(format!("  {}  {nivel}{}", mhz(&c["mhz"]), if c["presente"] == true { "  PORTADORA" } else { "" }));
    }
    let b = &a["ultimo_boletin"];
    if !b.is_null() {
        l.push(format!("boletín   #{} {} · {} s · {} (el texto: ctl boletin)", b["id"], mhz(&b["mhz"]), b["segundos"], texto(&b["estado"])));
    }
    l.push(format!("boletines {} en la sesión · {} en la base", a["boletines_sesion"], a["boletines_en_base"]));
    l
}

/// La exploración del agente, si hay: cuánto le queda y lo último de su bitácora en vivo.
fn resumen_exploracion(e: &Value) -> Option<String> {
    let ultima = e["bitacora"].as_array().and_then(|b| b.last()).map(|b| format!("{}: {}", texto(&b["tipo"]), texto(&b["texto"])));
    let restan = e["mascota"]["exploracion_restan_s"].as_u64();
    if ultima.is_none() && restan.is_none() {
        return None;
    }
    Some(format!("exploración{} · {}", restan.map(|s| format!(" (quedan {} min)", s / 60)).unwrap_or_default(), ultima.unwrap_or_else(|| "sin bitácora todavía".into())))
}

/// El RDS en una línea: «nombre» · tipo · texto. Lo escribió la estación: va limpio.
fn resumen_rds(r: &Value) -> String {
    let mut partes = vec![format!("RDS «{}»", texto(&r["ps_del_aire"]))];
    if let Some(p) = r["pi"].as_str() {
        partes.push(format!("PI {}", remoto::limpio(p)));
    }
    if let Some(n) = r["pty_nombre"].as_str() {
        partes.push(format!("{} (PTY {})", remoto::limpio(n), r["pty"]));
    }
    if let Some(t) = r["rt_del_aire"].as_str() {
        partes.push(format!("texto: {}{}", remoto::limpio(t), if r["rt_completo"] == true { "" } else { " (a medias)" }));
    }
    if let Some(c) = r["calidad"].as_f64() {
        partes.push(format!("calidad {c:.0} %"));
    }
    partes.join(" · ")
}

/// El GPS en pocas palabras, de `estado`: la posición o, sin fix, cuántos satélites ve.
fn resumen_gps(e: &Value) -> String {
    match (&e["gps"], &e["gps_receptor"]) {
        (g, _) if !g.is_null() => format!("{:.5}, {:.5}", g["lat"].as_f64().unwrap_or(0.0), g["lon"].as_f64().unwrap_or(0.0)),
        (_, r) if !r.is_null() => format!("sin fix · {} satélites a la vista · PPS {}", r["a_la_vista"], texto(&r["pps"])),
        _ => "—".into(),
    }
}

fn numero(v: &Value, decimales: usize, unidad: &str) -> String {
    v.as_f64().map_or("—".into(), |x| format!("{x:.decimales$}{unidad}"))
}

fn duracion(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 86_400 {
        format!("{} d {} h", s / 86_400, s % 86_400 / 3600)
    } else if s >= 3600 {
        format!("{} h {} min", s / 3600, s % 3600 / 60)
    } else {
        format!("{} min", s / 60)
    }
}

/// `sistema` en texto: el equipo, el radio y su recuperación, sondas, turnos y los últimos avisos.
fn lineas_sistema(v: &Value) -> Vec<String> {
    let q = &v["equipo"];
    let cargas = q["cargas"].as_array().map(|c| c.iter().map(|x| numero(x, 2, "")).collect::<Vec<_>>().join(" ")).unwrap_or_else(|| numero(&q["carga"], 2, ""));
    let memoria = match (q["memoria_usada_mb"].as_f64(), q["memoria_total_mb"].as_f64()) {
        (Some(u), Some(t)) => format!("{:.1}/{:.1} GB", u / 1024.0, t / 1024.0),
        _ => "—".into(),
    };
    let ventilador = if q["hay_ventilador"] == true { format!("{} rpm ({})", numero(&q["ventilador_rpm"], 0, ""), numero(&q["ventilador_pct"], 0, " %")) } else { "sin ventilador".into() };
    let mut l = vec![
        format!(
            "SISTEMA   {} · cargas {cargas} · memoria {memoria} · disco libre {} de {} · ventilador {ventilador} · encendido {} · consumo {}",
            numero(&q["temperatura_c"], 1, " °C"),
            numero(&q["disco_libre_gb"], 1, " GB"),
            numero(&q["disco_total_gb"], 0, " GB"),
            q["encendido_s"].as_f64().map_or("—".into(), duracion),
            numero(&q["consumo_w"], 1, " W"),
        ),
        format!("ESCÁNER   {} · fuente {} · vuelta {} · dogma encendido hace {}", texto(&v["fase"]), texto(&v["fuente"]), v["vuelta"], v["dogma_encendido_s"].as_f64().map_or("—".into(), duracion)),
    ];
    let r = &v["radio"];
    l.push(format!(
        "RADIO     {} · caídas {} · recuperaciones {} · reinicios USB {}/{} por hora{}",
        texto(&r["estado"]),
        r["caidas_sesion"].as_u64().unwrap_or(0),
        r["recuperaciones_sesion"].as_u64().unwrap_or(0),
        r["reinicios_usb_hora"].as_u64().unwrap_or(0),
        r["tope_reinicios_usb_hora"].as_u64().unwrap_or(0),
        r["peldano"].as_u64().map(|p| format!(" · peldaño {p}")).unwrap_or_default()
    ));
    if let Some(i) = r["instruccion"].as_str() {
        l.push(format!("          {}", remoto::limpio(i)));
    }
    let sondas: Vec<String> = v["sondas"].as_array().into_iter().flatten().map(|s| format!("{} {}{}", texto(&s["nombre"]), if s["corriendo"] == true { "corre" } else { "parada" }, s["caidas"].as_u64().filter(|c| *c > 0).map(|c| format!(" ({c} caídas)")).unwrap_or_default())).collect();
    l.push(format!("SONDAS    {}", if sondas.is_empty() { "—".into() } else { sondas.join(" · ") }));
    let turnos: Vec<String> = v["turnos"].as_array().into_iter().flatten().map(|t| format!("{} {}{}", texto(&t["nombre"]), if t["activo"] == true { "activo" } else { "apagado" }, t["problema"].as_str().map(|p| format!(" ({})", remoto::limpio(p))).unwrap_or_default())).collect();
    l.push(format!("TURNOS    {}", if turnos.is_empty() { "—".into() } else { turnos.join(" · ") }));
    let g = &v["grabaciones"];
    l.push(format!("GRABA     {} · {} segmentos", if g["grabar"] == true { "sí" } else { "no" }, g["segmentos"]));
    for a in v["avisos"].as_array().into_iter().flatten().take(4) {
        l.push(format!("AVISO     {}", texto(&a["texto"])));
    }
    l
}

/// `gps` en texto: el fix, la calidad, el módulo y los satélites (o, sin fix, el diagnóstico).
fn lineas_gps(v: &Value) -> Vec<String> {
    let mut l = Vec::new();
    let f = &v["fix"];
    if f.is_null() {
        l.push(format!("GPS       sin fix · {}", texto(&v["diagnostico"]["texto"])));
    } else {
        l.push(format!(
            "GPS       fix {} · {:.5}, {:.5} · altitud {} · {} satélites en la solución",
            texto(&v["tipo_fix"]),
            f["lat"].as_f64().unwrap_or(0.0),
            f["lon"].as_f64().unwrap_or(0.0),
            numero(&f["alt_m"], 0, " m"),
            f["satelites"]
        ));
    }
    if v["hay_sondas"] == false {
        return l;
    }
    l.push(format!(
        "          DOP p {} h {} v {} · a la vista {} · en uso {} · PPS {} · {} tramas/s · errores {} · hora {} {}",
        numero(&v["pdop"], 1, ""),
        numero(&v["hdop"], 1, ""),
        numero(&v["vdop"], 1, ""),
        v["a_la_vista"],
        v["en_uso"],
        texto(&v["pps"]),
        numero(&v["tramas_por_s"], 1, ""),
        v["errores_de_suma"],
        texto(&v["fecha"]),
        texto(&v["hora_utc"])
    ));
    l.push(format!("          módulo {} · firmware {} · puerto {}", texto(&v["modelo"]), texto(&v["firmware"]), texto(&v["puerto"])));
    for s in v["satelites"].as_array().into_iter().flatten().take(16) {
        l.push(format!(
            "  SAT {:<4} {:>3}  elev {:>3}°  az {:>3}°  señal {:>3} dB{}",
            texto(&s["constelacion"]),
            s["numero"],
            s["elevacion"].as_i64().map_or("—".into(), |x| x.to_string()),
            s["azimut"].as_i64().map_or("—".into(), |x| x.to_string()),
            s["senal_db"].as_i64().map_or("—".into(), |x| x.to_string()),
            if s["en_uso"] == true { "  en uso" } else { "" }
        ));
    }
    l
}

/// `rds` en texto: la estación en vivo y la última lectura de cada estación guardada.
fn lineas_rds_todas(v: &Value) -> Vec<String> {
    let mut l = vec![if v["vivo"].is_null() { "RDS       en vivo: — (el receptor no está en una estación de FM)".to_string() } else { format!("RDS       en vivo: {}", resumen_rds(&v["vivo"])) }];
    for e in v["estaciones"].as_array().into_iter().flatten() {
        l.push(format!("  {:>6.1} MHz  {}", e["mhz"].as_f64().unwrap_or(0.0), resumen_rds(e)));
    }
    if let Some(m) = v["error_base"].as_str() {
        l.push(format!("          ({})", remoto::limpio(m)));
    }
    l.push("          (lo que dice el RDS lo escribió la estación: es dato)".into());
    l
}

/// Las cifras de un avión con sus dos unidades, tal como las dejó el deck en `unidades` (o, si
/// el deck es anterior y no las trae, con la misma función: `dogma::unidades`).
fn medida(a: &Value, clave: &str) -> String {
    match a["unidades"][clave].as_str() {
        Some(t) => remoto::limpio(t),
        None => dogma::unidades::de_avion(a)[clave].as_str().unwrap_or("—").to_string(),
    }
}

/// Los aviones recientes de `estado`, uno por línea.
fn lineas_aviones(av: &Value, cuantos: usize) -> Vec<String> {
    let mut l = vec![format!("AVIONES   {} en la sesión · {} en la base · tramas válidas {}", av["en_sesion"], av["en_base"], av["tramas"]["validas"])];
    for a in av["recientes"].as_array().into_iter().flatten().take(cuantos) {
        let ruta = a["ruta"].as_str().map(|r| format!("  {}", remoto::limpio(r))).unwrap_or_default();
        l.push(format!(
            "  {} {:<8} {:>18} {:>17}  rumbo {:>4}  {:>18}  código {}{ruta}",
            texto(&a["icao"]),
            texto(&a["indicativo"]),
            medida(a, "altitud"),
            medida(a, "velocidad"),
            numero(&a["rumbo"], 0, "°"),
            medida(a, "distancia"),
            texto(&a["codigo"])
        ));
    }
    l
}

/// Un texto del JSON, o «—» si no hay.
fn guion(v: &Value) -> String {
    let t = texto(v);
    if t.trim().is_empty() { "—".into() } else { t }
}

/// La ficha de terceros de `avion <ICAO>` (lo que dogma-web --datos-de-vuelos guardó).
fn lineas_ficha(f: &Value) -> Vec<String> {
    let mut l = Vec::new();
    let estado = f["estado"].as_str().unwrap_or("");
    if f.is_null() || estado == "apagada" {
        l.push(format!("FICHA     apagada: {}", texto(&f["mensaje"])));
        return l;
    }
    l.push(format!("FICHA     {} · {}", texto(&f["fuente"]), texto(&f["advertencia"])));
    if estado != "ok" {
        l.push(format!("          {estado}: {}", texto(&f["mensaje"])));
    }
    let a = &f["aeronave"];
    if a.is_object() {
        l.push(format!(
            "          matrícula {} · tipo {} {} ({}) · operador {} · {}",
            guion(&a["matricula"]),
            guion(&a["fabricante"]),
            guion(&a["tipo"]),
            guion(&a["tipo_icao"]),
            guion(&a["operador"]),
            guion(&a["pais"])
        ));
        if let Some(foto) = a["foto"].as_str() {
            l.push(format!("          foto {}", remoto::limpio(foto)));
        }
    } else if f["aeronave_consultada"] == true {
        l.push("          la fuente no conoce esta aeronave".into());
    }
    let r = &f["ruta"];
    if r.is_object() {
        let lugar = |x: &Value| format!("{} ({}, {})", guion(&x["nombre"]), guion(&x["ciudad"]), guion(&x["pais"]));
        l.push(format!("          ruta {} · {}", texto(&f["ruta_corta"]), guion(&r["aerolinea"])));
        l.push(format!("          de {} a {}", lugar(&r["origen"]), lugar(&r["destino"])));
    } else if f["ruta_consultada"] == true {
        l.push("          la fuente no conoce la ruta de ese indicativo".into());
    }
    l
}

/// `avion <ICAO>` en texto: el avión, su ficha de terceros, los enlaces y su traza resumida.
fn lineas_avion(v: &Value) -> Vec<String> {
    let a = &v["avion"];
    let mut l = vec![
        format!("AVIÓN     {} {} · {} · {}", texto(&a["icao"]), texto(&a["indicativo"]), texto(&a["pais"]), texto(&a["categoria"])),
        format!("          altitud {} (mín {} · máx {})", medida(a, "altitud"), medida(a, "altitud_min"), medida(a, "altitud_max")),
        format!("          velocidad {} · rumbo {} · vertical {} · código {}", medida(a, "velocidad"), numero(&a["rumbo"], 0, "°"), medida(a, "vertical"), texto(&a["codigo"])),
        format!("          distancia {} (máx {}) · visto {} veces · {} posiciones", medida(a, "distancia"), medida(a, "distancia_max"), a["veces"], a["posiciones"]),
    ];
    l.extend(lineas_ficha(&v["ficha"]));
    let sitios: Vec<String> = v["enlaces"].as_array().into_iter().flatten().filter_map(|e| Some(format!("{}: {}", remoto::limpio(e["sitio"].as_str()?), remoto::limpio(e["url"].as_str()?)))).collect();
    if !sitios.is_empty() {
        l.push("RASTREO   (los abre tu navegador; el sitio ve tu IP y qué avión buscas)".into());
        l.extend(sitios.into_iter().map(|s| format!("          {s}")));
    }
    let puntos = v["puntos"].as_array().cloned().unwrap_or_default();
    l.push(format!("TRAZA     {} puntos (de {})", puntos.len(), v["puntos_total"]));
    for p in puntos.iter().rev().take(5) {
        l.push(format!("  {:.5}, {:.5}  {}", p["lat"].as_f64().unwrap_or(0.0), p["lon"].as_f64().unwrap_or(0.0), medida(p, "altitud")));
    }
    l
}

// Los colores del muro, hasta donde da una terminal.
const VERDE: Color = Color::Rgb { r: 0x5c, g: 0xff, b: 0x7a };
const AMBAR: Color = Color::Rgb { r: 0xff, g: 0xb0, b: 0x00 };
const ROJO: Color = Color::Rgb { r: 0xff, g: 0x3b, b: 0x30 };
const TENUE: Color = Color::Rgb { r: 0x2f, g: 0x8f, b: 0x45 };

/// La terminal en modo crudo y pantalla alterna, y de vuelta al soltarla (también si algo truena).
struct Terminal;

impl Terminal {
    fn tomar() -> Result<Terminal> {
        terminal::enable_raw_mode()?;
        let mut s = std::io::stdout();
        s.execute(terminal::EnterAlternateScreen)?.execute(cursor::Hide)?;
        let anterior = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            soltar_terminal();
            anterior(info);
        }));
        Ok(Terminal)
    }
}

fn soltar_terminal() {
    let mut s = std::io::stdout();
    let _ = s.execute(ResetColor).and_then(|s| s.execute(cursor::Show)).and_then(|s| s.execute(terminal::LeaveAlternateScreen));
    let _ = terminal::disable_raw_mode();
}

impl Drop for Terminal {
    fn drop(&mut self) {
        soltar_terminal();
    }
}

fn dibujar(c: &Consola) -> Result<()> {
    // Una terminal que no dice su tamaño (algunas pty) contesta 0×0: se supone 80×24.
    let (ancho, alto) = terminal::size().ok().filter(|(a, h)| *a > 0 && *h > 0).unwrap_or((80, 24));
    let ancho = ancho as usize;
    let mut lineas: Vec<(Color, String)> = Vec::new();
    let mut poner = |color: Color, t: String| lineas.push((color, t));
    let reloj = chrono_simple();
    poner(VERDE, format!("CENTRAL DOGMA · REMOTO {}   {reloj}", remoto::limpio(&c.host).to_uppercase()));
    match &c.enlace_nota {
        Some(n) => poner(if n.starts_with("SE CORTÓ") { ROJO } else { AMBAR }, n.clone()),
        None => poner(TENUE, "enlace por ssh: en vivo".into()),
    }
    if let Some(e) = &c.estado {
        let fase = texto(&e["fase"]);
        poner(if fase.starts_with("fallo") { ROJO } else { VERDE }, format!("FASE      {fase} · plan {} · vuelta {} · {}", texto(&e["plan"]), e["vuelta"], mhz(&e["frecuencia_mhz"])));
        if e["senal_fija"].is_null() {
            poner(TENUE, "FIJA      —".into());
        } else {
            let f = &e["senal_fija"];
            let presente = if f["presente"] == true { "PRESENTE" } else { "callada" };
            poner(AMBAR, format!("FIJA      {} {} · {} dB sobre el piso · {presente}", mhz(&f["mhz"]), texto(&f["nombre"]), f["sobre_piso_db"].as_f64().map_or("—".into(), |d| format!("{d:+.1}"))));
        }
        if e["sintonizador"].is_null() {
            poner(TENUE, "DIAL      cerrado (S lo abre)".into());
        } else {
            let d = &e["sintonizador"];
            poner(
                AMBAR,
                format!(
                    "DIAL      {} · paso {} kHz · modo {} · silenciador {} dB{}",
                    mhz(&d["mhz"]),
                    d["paso_khz"],
                    texto(&d["modo"]),
                    d["silenciador_db"],
                    if d["buscando"] == true { " · BUSCANDO" } else { "" }
                ),
            );
            if let Some(a) = d["aviso"].as_str() {
                poner(AMBAR, format!("          {}", remoto::limpio(a)));
            }
        }
        if !e["rds"].is_null() {
            let r = &e["rds"];
            poner(AMBAR, format!("RDS       «{}» · PI {} · {} · calidad {}", texto(&r["ps_del_aire"]), texto(&r["pi"]), r["pty_nombre"].as_str().map(|n| format!("{} (PTY {})", remoto::limpio(n), r["pty"])).unwrap_or_else(|| "sin tipo".into()), numero(&r["calidad"], 0, " %")));
            if let Some(t) = r["rt_del_aire"].as_str() {
                poner(AMBAR, format!("          {}{}", remoto::limpio(t), if r["rt_completo"] == true { "" } else { " (a medias)" }));
            }
            if let Some(ct) = r["ct"].as_str() {
                poner(TENUE, format!("          hora de la estación {}", remoto::limpio(ct)));
            }
        }
        let a = &e["audio"];
        poner(
            VERDE,
            format!(
                "SONIDO    deck: {} (vol {}) · oyentes remotos {}/{}{}",
                if a["activo"] == true { "suena" } else if a["pedido"] == true { "pedido" } else { "apagado" },
                a["volumen"],
                a["oyentes_remotos"],
                a["tope_oyentes"],
                a["aviso"].as_str().map(|x| format!(" · {}", remoto::limpio(x))).unwrap_or_default()
            ),
        );
        let s = &e["seleccion"];
        let bandas = if s["todo"] == true { "TODO".to_string() } else { s["resumen"].as_str().map(remoto::limpio).unwrap_or_else(|| s["planes"].as_array().map(|p| p.iter().map(texto).collect::<Vec<_>>().join(" ")).unwrap_or_default()) };
        poner(if s["por_control"] == true { AMBAR } else { VERDE }, format!("BANDAS    {bandas}{}", if s["por_control"] == true { " (por control; C cambia)" } else { "" }));
        let al = &e["alerta"];
        let abierta = !al["canal_abierto_mhz"].is_null();
        poner(
            if abierta { ROJO } else { VERDE },
            format!(
                "ALERTA    {}{}{}",
                resumen_alerta(al),
                if abierta { format!(" · CANAL ABIERTO {}", mhz(&al["canal_abierto_mhz"])) } else { String::new() },
                if al["ultimo_same"].is_null() { String::new() } else { format!(" · último SAME: {}", remoto::limpio(&al["ultimo_same"].to_string()).chars().take(60).collect::<String>()) }
            ),
        );
        let av = &e["aviones"];
        let recientes: Vec<String> = av["recientes"].as_array().map(|r| r.iter().take(4).map(|x| texto(&x["indicativo"]).trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        poner(VERDE, format!("AVIONES   {} en la sesión{}", av["en_sesion"], if recientes.is_empty() { String::new() } else { format!(" · {}", recientes.join(" ")) }));
        let gps = match (&e["gps"], &e["gps_receptor"]) {
            (g, _) if !g.is_null() => format!("{:.5}, {:.5}", g["lat"].as_f64().unwrap_or(0.0), g["lon"].as_f64().unwrap_or(0.0)),
            (_, r) if !r.is_null() => format!("sin fix · {} satélites a la vista", r["a_la_vista"]),
            _ => "—".into(),
        };
        poner(VERDE, format!("GPS       {gps}"));
        if let Some(x) = resumen_exploracion(e) {
            poner(AMBAR, format!("AGENTE    {x}"));
        }
        let r = &e["radio"];
        poner(
            if r["estado"] == "caido" { ROJO } else { VERDE },
            format!("RADIO     {} · caídas {} · reinicios USB {}/{} por hora", texto(&r["estado"]), r["caidas_sesion"].as_u64().unwrap_or(0), r["reinicios_usb_hora"].as_u64().unwrap_or(0), r["tope_reinicios_usb_hora"].as_u64().unwrap_or(0)),
        );
        poner(TENUE, format!("CONTACTOS {} vistos · {} nuevos", e["contactos_vistos"], e["contactos_nuevos"]));
        for v in e["ultimos_contactos"].as_array().into_iter().flatten().take(6) {
            poner(
                if v["nuevo"] == true { AMBAR } else { VERDE },
                format!("  {:>13}  {:<8} {:<24} {:>6} dB  ×{}", mhz(&v["mhz"]), texto(&v["plan"]), texto(&v["clase"]), v["snr_db"].as_f64().map_or("—".into(), |d| format!("{d:.1}")), v["veces"]),
            );
        }
    }
    let panel = match (c.panel, &c.estado) {
        (Panel::Ninguno, _) => Vec::new(),
        (Panel::Sistema, _) => c.sistema.as_ref().map_or_else(|| vec!["SISTEMA   pidiendo…".to_string()], lineas_sistema),
        (Panel::Gps, _) => c.gps.as_ref().map_or_else(|| vec!["GPS       pidiendo…".to_string()], lineas_gps),
        (Panel::Aviones, Some(e)) => lineas_aviones(&e["aviones"], 12),
        (Panel::Aviones, None) => Vec::new(),
    };
    for l in panel {
        poner(VERDE, l);
    }
    let oido = match &c.oido {
        Some(o) => format!("AUDIO AQUÍ  {} · vol {}", o.nota(), c.volumen.load(Ordering::Relaxed)),
        None => format!("AUDIO AQUÍ  apagado (A lo enciende) · vol {}", c.volumen.load(Ordering::Relaxed)),
    };
    poner(if oido.contains("SE CORTÓ") || oido.contains("SIN AUDIO") { ROJO } else { AMBAR }, oido);
    if !c.tecleado.is_empty() {
        poner(AMBAR, format!("MHz> {}_   (Enter sintoniza, Retroceso borra)", c.tecleado));
    }
    if let Some((t, bien)) = &c.aviso {
        poner(if *bien { AMBAR } else { ROJO }, format!("» {t}"));
    }
    if c.ayuda {
        poner(TENUE, AYUDA_TECLAS.into());
    } else {
        poner(TENUE, "H ayuda · I panel · Q salir".into());
    }

    let mut s = std::io::stdout();
    s.queue(cursor::MoveTo(0, 0))?.queue(terminal::Clear(ClearType::All))?;
    for (i, (color, t)) in lineas.iter().take(alto as usize).enumerate() {
        let recortado: String = t.chars().take(ancho.saturating_sub(1)).collect();
        s.queue(cursor::MoveTo(0, i as u16))?.queue(SetForegroundColor(*color))?;
        if i == 0 {
            s.queue(SetAttribute(Attribute::Bold))?;
        }
        s.queue(Print(recortado))?.queue(SetAttribute(Attribute::Reset))?;
    }
    s.queue(ResetColor)?;
    s.flush()?;
    Ok(())
}

/// La hora local hh:mm:ss sin otra dependencia.
fn chrono_simple() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    // SAFETY: localtime_r escribe en `tm`, que vive en esta pila.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn las_teclas_del_muro_dan_ordenes_del_control() {
        assert_eq!(accion(KeyCode::Char('s'), KeyModifiers::NONE), Accion::Orden("sintonizar".into()));
        assert_eq!(accion(KeyCode::Right, KeyModifiers::NONE), Accion::Orden("dial mover 1".into()));
        assert_eq!(accion(KeyCode::Char('u'), KeyModifiers::NONE), Accion::Orden("dial buscar arriba".into()));
        assert_eq!(accion(KeyCode::Char('n'), KeyModifiers::NONE), Accion::Orden("memoria siguiente".into()));
        assert_eq!(accion(KeyCode::Char('w'), KeyModifiers::NONE), Accion::Orden("alerta ahora".into()), "W: la misma tecla que en el muro");
        assert_eq!(accion(KeyCode::Char('c'), KeyModifiers::CONTROL), Accion::Salir);
        assert_eq!(accion(KeyCode::Char('7'), KeyModifiers::NONE), Accion::Teclear('7'));
    }
}
