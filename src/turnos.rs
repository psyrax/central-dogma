//! Turnos de decodificador: `dogma` suelta el SDR, corre un decodificador externo con tope de
//! tiempo, lee su salida y registra quién emitió. Solo metadatos: el contenido no se guarda.

use crate::bandas::{Formato, Turno};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Mensaje {
    /// Quién emitió, tal como lo identifica el protocolo (modelo/id, dirección ICAO, indicativo).
    pub identificador: String,
    pub descripcion: String,
    pub frecuencia_hz: Option<f64>,
    pub potencia_db: Option<f64>,
}

#[derive(Debug, PartialEq)]
pub enum Fin {
    /// Se cumplió el tiempo y `dogma` terminó el decodificador. Es el final normal.
    TiempoCumplido,
    /// El decodificador se cerró solo, con este código.
    Salio(i32),
}

/// Cómo se fue el decodificador (y todo su grupo de procesos) al terminar el turno.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cierre {
    /// Se cerró solo; no hubo que pedirle nada.
    Solo,
    /// Atendió el TERM y todo el grupo terminó dentro del plazo: soltó el SDR por las buenas.
    Limpio,
    /// No terminó a tiempo y hubo que matarlo (KILL): pudo dejar el SDR a medio cerrar.
    Forzado,
    /// Ni con KILL se vació el grupo en el plazo: puede quedar alguien con el SDR tomado.
    Sobrevivientes,
}

#[derive(Debug)]
pub struct Resultado {
    pub mensajes: Vec<Mensaje>,
    pub lineas: usize,
    /// Líneas que no eran un mensaje válido (ruido, tramas rotas, texto informativo).
    pub descartadas: usize,
    pub fin: Fin,
    pub cierre: Cierre,
    /// Últimas líneas de la salida de error del decodificador.
    pub errores: Vec<String>,
    pub segundos: f64,
}

impl Resultado {
    /// Una línea con cómo salió el decodificador: es lo que se anota si después el receptor se cae.
    pub fn como_salio(&self, turno: &str) -> String {
        let fin = match self.fin {
            Fin::TiempoCumplido => "cumplió su tiempo".to_string(),
            Fin::Salio(c) => format!("se cerró solo con código {c}"),
        };
        let cierre = match self.cierre {
            Cierre::Solo => "",
            Cierre::Limpio => ", cerró limpio al pedírselo",
            Cierre::Forzado => ", no cerró a tiempo y hubo que matarlo",
            Cierre::Sobrevivientes => ", y quedaron procesos suyos vivos",
        };
        let ultima = match (&self.fin, self.errores.last()) {
            (Fin::Salio(c), Some(l)) if *c != 0 => format!(" · {l}"),
            _ => String::new(),
        };
        format!("turno {turno}: {fin} a los {:.1} s{cierre}{ultima}", self.segundos)
    }

    /// `None` si el turno corrió bien; si no, qué pasó y qué hacer.
    pub fn problema(&self, turno: &Turno) -> Option<String> {
        match self.fin {
            Fin::TiempoCumplido | Fin::Salio(0) => None,
            Fin::Salio(127) => Some(format!(
                "el decodificador de «{}» no está instalado (comando: {}). Instálalo con apt o desactiva el turno con activo = false",
                turno.nombre, turno.comando
            )),
            Fin::Salio(c) => Some(format!(
                "el decodificador de «{}» se cerró con código {c} a los {:.1} s. Sus últimas líneas:\n        {}",
                turno.nombre,
                self.segundos,
                if self.errores.is_empty() { "(sin salida de error)".to_string() } else { self.errores.join("\n        ") }
            )),
        }
    }
}

// ------------------------------------------------------------- analizadores

pub fn analizar(formato: Formato, linea: &str) -> Option<Mensaje> {
    match formato {
        Formato::Rtl433 => analizar_rtl433(linea),
        Formato::Adsb => analizar_adsb(linea),
        Formato::Aprs => analizar_aprs(linea),
    }
}

/// `rtl_433 -F json -M level`: un objeto JSON por línea. Se toman modelo, id, canal, frecuencia y
/// potencia. Las lecturas del sensor (temperatura, códigos, presión) se descartan a propósito.
fn analizar_rtl433(linea: &str) -> Option<Mensaje> {
    let v: serde_json::Value = serde_json::from_str(linea.trim()).ok()?;
    let modelo = v.get("model")?.as_str()?.to_string();
    let texto = |campo: &str| -> Option<String> {
        match v.get(campo)? {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let mut identificador = format!("{}/{}", modelo, texto("id").unwrap_or_else(|| "-".into()));
    if let Some(c) = texto("channel") {
        identificador.push_str(&format!("/c{c}"));
    }
    let mhz = v.get("freq").or_else(|| v.get("freq1")).and_then(|f| f.as_f64());
    Some(Mensaje {
        identificador,
        descripcion: modelo,
        frecuencia_hz: mhz.map(|m| m * 1e6),
        potencia_db: v.get("rssi").and_then(|r| r.as_f64()),
    })
}

/// CRC de 24 bits del Modo S sobre los primeros bytes; debe igualar a los 3 últimos.
pub fn crc_modo_s(trama: &[u8]) -> bool {
    if trama.len() < 4 {
        return false;
    }
    let (datos, paridad) = trama.split_at(trama.len() - 3);
    let mut crc: u32 = 0;
    for b in datos {
        crc ^= (*b as u32) << 16;
        for _ in 0..8 {
            crc = if crc & 0x80_0000 != 0 { (crc << 1) ^ 0xFF_F409 } else { crc << 1 };
            crc &= 0xFF_FFFF;
        }
    }
    crc == ((paridad[0] as u32) << 16 | (paridad[1] as u32) << 8 | paridad[2] as u32)
}

/// `rtl_adsb`: tramas crudas `*8D4840D6202CC371C32CE0576098;`. `rtl_adsb` no las valida, así que
/// aquí solo pasan las de 112 bits DF17/DF18 con CRC correcto; el ruido no produce aviones.
fn analizar_adsb(linea: &str) -> Option<Mensaje> {
    let hex = linea.trim().strip_prefix('*')?.strip_suffix(';')?;
    if hex.len() != 28 || !hex.is_ascii() {
        return None;
    }
    let trama: Vec<u8> = (0..14).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>().ok()?;
    let df = trama[0] >> 3;
    if !(df == 17 || df == 18) || !crc_modo_s(&trama) {
        return None;
    }
    Some(Mensaje {
        identificador: hex[2..8].to_ascii_uppercase(),
        descripcion: format!("Modo S DF{df}"),
        frecuencia_hz: Some(1090e6),
        potencia_db: None,
    })
}

/// `multimon-ng -a AFSK1200`: `AFSK1200: fm XE1ABC-9 to APRS via WIDE1-1 UI pid=F0`.
/// Se toma el indicativo de origen; el cuerpo del paquete no se guarda.
fn analizar_aprs(linea: &str) -> Option<Mensaje> {
    let resto = linea.trim().strip_prefix("AFSK1200: fm ")?;
    let indicativo = resto.split_whitespace().next()?;
    let valido = indicativo.len() >= 3
        && indicativo.len() <= 9
        && indicativo.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    if !valido {
        return None;
    }
    Some(Mensaje { identificador: indicativo.to_string(), descripcion: "APRS AX.25".into(), frecuencia_hz: None, potencia_db: None })
}

// ------------------------------------------------------------------ proceso

/// Lee líneas tolerando bytes que no son UTF-8 (un decodificador puede escupir basura).
pub(crate) fn lineas(lector: impl Read) -> impl Iterator<Item = String> {
    let mut lector = BufReader::new(lector);
    std::iter::from_fn(move || {
        let mut crudo = Vec::new();
        match lector.read_until(b'\n', &mut crudo) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&crudo).trim_end().to_string()),
        }
    })
}

pub(crate) fn senal_al_grupo(senal: &str, pid: u32) {
    // El decodificador corre en su propio grupo de procesos: la señal alcanza también a sus hijos
    // (p. ej. los dos lados de `rtl_fm | multimon-ng`). Se manda con la llamada del sistema y no
    // con el programa `kill`: si ese programa falta, nadie recibía la señal y el turno no acababa.
    let numero = if senal == "-KILL" { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill no toca memoria; un grupo que ya no existe solo devuelve ESRCH.
    unsafe { libc::kill(-(pid as libc::pid_t), numero) };
}

/// ¿Queda algún proceso en el grupo? Cuenta también a los que ya murieron y nadie ha recogido.
fn grupo_vivo(pid: u32) -> bool {
    // SAFETY: kill con señal 0 no manda nada; solo pregunta si el grupo existe.
    let r = unsafe { libc::kill(-(pid as libc::pid_t), 0) };
    // EPERM = existe pero no es nuestro; solo ESRCH significa que ya no hay nadie.
    r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Espera a que no quede nadie del grupo, recogiendo al hijo directo. `true` = se vació a tiempo.
fn esperar_grupo(hijo: &mut std::process::Child, pid: u32, plazo: Duration) -> bool {
    let limite = Instant::now() + plazo;
    loop {
        // Recoger al `sh` es lo que lo saca del grupo; a los demás los recoge init.
        let _ = hijo.try_wait();
        if !grupo_vivo(pid) {
            return true;
        }
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Plazo para que el decodificador cierre el SDR por las buenas tras el TERM.
const GRACIA: Duration = Duration::from_secs(3);
/// Plazo para que el grupo desaparezca tras el KILL.
const REMATE: Duration = Duration::from_secs(2);

/// Corre el decodificador del turno hasta que se cumpla su tiempo o se cierre solo.
/// Quien llama debe haber soltado el SDR antes.
pub fn correr(turno: &Turno) -> Result<Resultado> {
    correr_hasta(turno, &AtomicBool::new(false))
}

/// Igual que `correr`, pero corta el turno en cuanto `parar` se enciende (Ctrl-C): el
/// decodificador no debe quedarse vivo con el SDR tomado.
pub fn correr_hasta(turno: &Turno, parar: &AtomicBool) -> Result<Resultado> {
    let t0 = Instant::now();
    let mut hijo = Command::new("sh")
        .arg("-c")
        .arg(&turno.comando)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("no se pudo lanzar el turno «{}»", turno.nombre))?;
    let pid = hijo.id();

    let (tx, rx) = mpsc::channel::<String>();
    let salida = hijo.stdout.take().expect("stdout con tubería");
    let lector = std::thread::spawn(move || {
        for l in lineas(salida) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let error = hijo.stderr.take().expect("stderr con tubería");
    let lector_err = std::thread::spawn(move || {
        let mut cola = VecDeque::new();
        for l in lineas(error) {
            if cola.len() == 5 {
                cola.pop_front();
            }
            cola.push_back(l);
        }
        cola.into_iter().collect::<Vec<_>>()
    });

    let mut r = Resultado { mensajes: vec![], lineas: 0, descartadas: 0, fin: Fin::TiempoCumplido, cierre: Cierre::Solo, errores: vec![], segundos: 0.0 };
    let anotar = |r: &mut Resultado, linea: String| {
        r.lineas += 1;
        match analizar(turno.formato, &linea) {
            Some(m) => r.mensajes.push(m),
            None => r.descartadas += 1,
        }
    };

    let limite = t0 + Duration::from_secs_f64(turno.segundos);
    let mut salio = None;
    loop {
        let resta = limite.saturating_duration_since(Instant::now());
        if resta.is_zero() || parar.load(Ordering::Relaxed) {
            break;
        }
        match rx.recv_timeout(resta.min(Duration::from_millis(100))) {
            Ok(l) => anotar(&mut r, l),
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(estado) = hijo.try_wait()? {
                    salio = Some(estado);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    // El plazo de gracia vigila al GRUPO entero, no al `sh` que lo envuelve: en una tubería el
    // `sh` muere al instante con el TERM mientras `rtl_fm` todavía está cancelando sus lecturas y
    // cerrando el aparato. Matarlo ahí (KILL) deja el SDR a medio cerrar.
    match salio {
        Some(estado) => r.fin = Fin::Salio(estado.code().unwrap_or(-1)),
        None => {
            senal_al_grupo("-TERM", pid);
            r.cierre = if esperar_grupo(&mut hijo, pid, GRACIA) { Cierre::Limpio } else { Cierre::Forzado };
        }
    }
    // Pase lo que pase, que no quede nadie del grupo con el SDR tomado; y no se vuelve hasta
    // comprobar que murieron de verdad, porque quien llama reabre el receptor enseguida.
    if grupo_vivo(pid) {
        senal_al_grupo("-KILL", pid);
        if !esperar_grupo(&mut hijo, pid, REMATE) {
            r.cierre = Cierre::Sobrevivientes;
        }
    }
    let _ = hijo.wait();

    let _ = lector.join();
    while let Ok(l) = rx.try_recv() {
        anotar(&mut r, l);
    }
    r.errores = lector_err.join().unwrap_or_default();
    r.segundos = t0.elapsed().as_secs_f64();
    Ok(r)
}
