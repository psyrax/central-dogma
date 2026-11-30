//! La exploración en vivo (SPEC-explorar-en-vivo.md): lo que hace el agente, leído del flujo
//! `stream-json` de Claude Code mientras corre.
//!
//! `deck explorar` guarda ese flujo en `<id>.claude.jsonl` y, a la vez, lo lee renglón por renglón
//! ([`Lector`]): por cada orden que corre el agente, cada respuesta que recibe y cada texto que
//! narra manda una entrada de bitácora al muro por el control (`bitacora <tipo> <texto>`, con
//! [`Envio`], en su propio hilo para que un `dogma` lento no detenga el reloj de la exploración).
//! De cada respuesta al muro solo llega un resumen ([`resumen`]); la web lee el archivo y enseña
//! las respuestas completas ([`leer_pasos`]).
//!
//! Lo que no se muestra: el razonamiento. Claude Code sin interfaz entrega los bloques `thinking`
//! vacíos, y aquí no se rellenan ni se inventan.
//!
//! Lo que cita una respuesta (morse, RDS, indicativos) se captó del aire: es dato. Viaja como
//! texto, en una línea y sin caracteres de control; quien lo pinta lo pinta como texto.

use crate::mascota::{una_linea, TipoBitacora, LARGO_BITACORA};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::{Duration, Instant};

/// Renglones de una respuesta que pasan a la bitácora del muro.
pub const RENGLONES_RESUMEN: usize = 3;
/// Tope de cada renglón del resumen, en caracteres.
pub const LARGO_RENGLON: usize = 200;
/// Un renglón del flujo más largo que esto (una respuesta enorme) se salta entero.
const MAX_RENGLON_FLUJO: usize = 16 << 20;
/// Lo más que se lee del flujo en una pasada del lector.
const MAX_PASADA: u64 = 4 << 20;
/// Entradas que esperan su turno para ir al muro; si se llena, las nuevas se pierden (el muro es
/// cortesía: lo completo queda en el archivo).
const COLA_ENVIO: usize = 512;
/// Si el muro no contesta, se deja de intentar un rato.
const PAUSA_SIN_MURO: Duration = Duration::from_secs(10);

/// Un paso de la exploración, tal como sale del flujo de Claude Code.
#[derive(Debug, Clone, PartialEq)]
pub enum Paso {
    /// La orden que corrió (de `Bash`, el comando; de otra herramienta, su nombre y su entrada).
    Orden(String),
    /// Lo que le respondió esa orden, completo. `error`: la herramienta falló o la guardia la negó.
    Respuesta { texto: String, error: bool },
    /// Lo que narra el agente.
    Agente(String),
    /// Claude Code cerró su sesión (`result`).
    Cierre { turnos: Option<u64>, error: bool },
}

/// Los bloques de contenido de un mensaje (`message.content` cuando es lista).
fn bloques(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["content"].as_array().into_iter().flatten()
}

/// La orden de un bloque `tool_use`: el comando si es `Bash`; si no, la herramienta y su entrada.
fn orden_de(b: &Value) -> String {
    let nombre = b["name"].as_str().unwrap_or("herramienta");
    match b["input"]["command"].as_str() {
        Some(c) if nombre == "Bash" => c.to_string(),
        _ => format!("[{nombre}] {}", b["input"]),
    }
}

/// El texto de un `tool_result`: una cadena, o una lista de bloques de los que valen los de texto.
fn contenido(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(v) => v
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().unwrap_or("").to_string(),
                Some(otro) => format!("[{otro}]"),
                None => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        otro => otro.to_string(),
    }
}

/// Los pasos de un renglón del flujo `stream-json`. Lo que no es JSON, o no es de un tipo que
/// interese (`system`, el razonamiento vacío, lo que escribe el Claude falso), no da pasos.
pub fn pasos(renglon: &str) -> Vec<Paso> {
    let Ok(v) = serde_json::from_str::<Value>(renglon.trim()) else { return Vec::new() };
    match v["type"].as_str() {
        Some("assistant") => bloques(&v)
            .filter_map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().filter(|t| !t.trim().is_empty()).map(|t| Paso::Agente(t.to_string())),
                Some("tool_use") => Some(Paso::Orden(orden_de(b))),
                // `thinking` llega vacío: no hay nada que enseñar y nada se inventa.
                _ => None,
            })
            .collect(),
        Some("user") => bloques(&v)
            .filter(|b| b["type"] == "tool_result")
            .map(|b| Paso::Respuesta { texto: contenido(&b["content"]), error: b["is_error"] == true })
            .collect(),
        Some("result") => vec![Paso::Cierre { turnos: v["num_turns"].as_u64(), error: v["is_error"] == true || v["subtype"].as_str().is_some_and(|s| s != "success") }],
        _ => Vec::new(),
    }
}

/// Lo que llega al muro de una respuesta: sus primeros renglones con texto (cada uno con tope) y,
/// si había más, cuántos faltan. Una respuesta de error lo dice en el primero.
pub fn resumen(texto: &str, error: bool) -> Vec<String> {
    let renglones: Vec<&str> = texto.lines().filter(|l| !una_linea(l, 1).is_empty()).collect();
    let mut r: Vec<String> = renglones.iter().take(RENGLONES_RESUMEN).map(|l| una_linea(l, LARGO_RENGLON)).collect();
    if r.is_empty() {
        r.push("(sin salida)".to_string());
    }
    if error {
        r[0] = una_linea(&format!("error: {}", r[0]), LARGO_RENGLON);
    }
    if renglones.len() > RENGLONES_RESUMEN {
        let faltan = renglones.len() - RENGLONES_RESUMEN;
        r.push(format!("… {faltan} {} más", if faltan == 1 { "renglón" } else { "renglones" }));
    }
    r
}

/// Las respuestas de `deck` citan rutas de la casa (`/home/<cuenta>/deck/informes/…`): al muro y a
/// la web llegan como `~/deck/informes/…`, sin la carpeta de la cuenta.
pub fn sin_casa_de(texto: &str, casa: &Path) -> String {
    let mut t = texto.to_string();
    // Primero la ruta real (en macOS /var es /private/var), luego la que dice HOME.
    for c in [casa.canonicalize().ok(), Some(casa.to_path_buf())].into_iter().flatten() {
        if let Some(c) = c.to_str().map(|c| c.trim_end_matches('/')).filter(|c| c.len() > 1) {
            t = t.replace(c, "~");
        }
    }
    t
}

/// [`sin_casa_de`] con la casa de quien corre esto (`HOME`).
pub fn sin_casa(texto: &str) -> String {
    match std::env::var_os("HOME").filter(|c| c.len() > 1) {
        Some(casa) => sin_casa_de(texto, Path::new(&casa)),
        None => texto.to_string(),
    }
}

/// Las entradas de bitácora de un paso, en orden.
pub fn entradas(paso: &Paso) -> Vec<(TipoBitacora, String)> {
    match paso {
        Paso::Orden(o) => vec![(TipoBitacora::Orden, una_linea(&sin_casa(o), LARGO_BITACORA))],
        Paso::Respuesta { texto, error } => resumen(&sin_casa(texto), *error).into_iter().map(|r| (TipoBitacora::Respuesta, r)).collect(),
        Paso::Agente(t) => vec![(TipoBitacora::Agente, una_linea(&sin_casa(t), LARGO_BITACORA))],
        Paso::Cierre { turnos, error } => vec![(
            TipoBitacora::Nota,
            format!("Claude cerró su sesión{}{}", turnos.map_or(String::new(), |n| format!(" tras {n} turnos")), if *error { " con error" } else { "" }),
        )],
    }
}

/// Lee un archivo que otro proceso va llenando, y entrega los renglones completos que llegaron
/// desde la última vez. No bloquea: si no hay nada nuevo, devuelve una lista vacía.
pub struct Lector {
    ruta: PathBuf,
    leido: u64,
    pendiente: Vec<u8>,
    /// Se está saltando un renglón demasiado largo hasta su salto.
    saltando: bool,
}

impl Lector {
    pub fn nuevo(ruta: &Path) -> Lector {
        Lector { ruta: ruta.to_path_buf(), leido: 0, pendiente: Vec::new(), saltando: false }
    }

    pub fn nuevos(&mut self) -> Vec<String> {
        let mut renglones = Vec::new();
        let Ok(mut f) = std::fs::File::open(&self.ruta) else { return renglones };
        if f.seek(SeekFrom::Start(self.leido)).is_err() {
            return renglones;
        }
        let mut trozo = Vec::new();
        let Ok(n) = f.take(MAX_PASADA).read_to_end(&mut trozo) else { return renglones };
        self.leido += n as u64;
        for parte in trozo.split_inclusive(|b| *b == b'\n') {
            let completo = parte.ends_with(b"\n");
            if self.saltando {
                self.saltando = !completo;
                continue;
            }
            self.pendiente.extend_from_slice(parte);
            if completo {
                if self.pendiente.len() <= MAX_RENGLON_FLUJO {
                    renglones.push(String::from_utf8_lossy(&self.pendiente).trim_end().to_string());
                }
                self.pendiente.clear();
            } else if self.pendiente.len() > MAX_RENGLON_FLUJO {
                self.pendiente.clear();
                self.saltando = true;
            }
        }
        renglones
    }
}

/// Manda las entradas al muro en su propio hilo, en el orden en que llegan. `mandar` recibe la
/// orden de control completa (`bitacora <tipo> <texto>`) y dice si el muro la recibió.
pub struct Envio {
    tx: Option<SyncSender<String>>,
    hilo: Option<std::thread::JoinHandle<()>>,
}

impl Envio {
    pub fn nuevo(mandar: impl Fn(&str) -> bool + Send + 'static) -> Envio {
        let (tx, rx) = sync_channel::<String>(COLA_ENVIO);
        let hilo = std::thread::spawn(move || {
            let mut pausa: Option<Instant> = None;
            for orden in rx {
                if pausa.is_some_and(|p| p.elapsed() < PAUSA_SIN_MURO) {
                    continue;
                }
                pausa = (!mandar(&orden)).then(Instant::now);
            }
        });
        Envio { tx: Some(tx), hilo: Some(hilo) }
    }

    /// Encola una entrada. Si la cola está llena se pierde (queda en el archivo).
    pub fn mandar(&self, tipo: TipoBitacora, texto: &str) {
        let texto = una_linea(texto, LARGO_BITACORA);
        if texto.is_empty() {
            return;
        }
        // Sin espera: el reloj de la exploración no se detiene por el muro.
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(format!("bitacora {} {texto}", tipo.nombre()));
        }
    }

    /// Manda los pasos de unos renglones del flujo.
    pub fn renglones(&self, renglones: &[String]) {
        for p in renglones.iter().flat_map(|r| pasos(r)) {
            for (tipo, texto) in entradas(&p) {
                self.mandar(tipo, &texto);
            }
        }
    }

    /// Termina de mandar lo encolado, esperando a lo sumo `plazo`; lo que no alcance se queda.
    pub fn cerrar(mut self, plazo: Duration) {
        self.tx = None;
        if let Some(h) = self.hilo.take() {
            let t = Instant::now();
            while !h.is_finished() && t.elapsed() < plazo {
                std::thread::sleep(Duration::from_millis(20));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

/// Todos los pasos de un flujo guardado, para la web. Si el archivo pesa más de `max_bytes`, se
/// leen solo los últimos (desde el primer renglón completo). Devuelve (pasos, se recortó).
pub fn leer_pasos(ruta: &Path, max_bytes: u64) -> std::io::Result<(Vec<Paso>, bool)> {
    let mut f = std::fs::File::open(ruta)?;
    let largo = f.metadata()?.len();
    let recortado = largo > max_bytes;
    if recortado {
        f.seek(SeekFrom::Start(largo - max_bytes))?;
    }
    let mut bytes = Vec::new();
    f.take(max_bytes).read_to_end(&mut bytes)?;
    let texto = String::from_utf8_lossy(&bytes);
    let mut renglones = texto.lines();
    if recortado {
        renglones.next(); // el primero puede estar a medias
    }
    Ok((renglones.flat_map(pasos).collect(), recortado))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_pasos_salen_de_cada_tipo_de_evento_y_el_razonamiento_vacio_no() {
        let flujo = [
            r#"{"type":"system","subtype":"init","tools":["Bash"]}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"","signature":"x"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Voy a ver el reloj."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"deck reloj","description":"reloj"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"EXPLORACIÓN: quedan 19 min"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"deck guardia: NEGADO."}]}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/etc/passwd"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"   "}]}}"#,
            r#"{"type":"falso","texto":"diagnóstico del ensayo"}"#,
            "esto no es JSON",
            r#"{"type":"result","subtype":"success","num_turns":7,"is_error":false}"#,
        ];
        let p: Vec<Paso> = flujo.iter().flat_map(|r| pasos(r)).collect();
        assert_eq!(
            p,
            [
                Paso::Agente("Voy a ver el reloj.".into()),
                Paso::Orden("deck reloj".into()),
                Paso::Respuesta { texto: "EXPLORACIÓN: quedan 19 min".into(), error: false },
                Paso::Respuesta { texto: "deck guardia: NEGADO.".into(), error: true },
                Paso::Orden(r#"[Read] {"file_path":"/etc/passwd"}"#.into()),
                Paso::Cierre { turnos: Some(7), error: false },
            ]
        );
    }

    #[test]
    fn el_resumen_de_una_respuesta_tiene_tope_de_renglones_y_de_largo() {
        let largo = "x".repeat(500);
        let texto = format!("\n\nprimero\n\n{largo}\ntercero\ncuarto\nquinto\n");
        let r = resumen(&texto, false);
        assert_eq!(r.len(), RENGLONES_RESUMEN + 1);
        assert_eq!(r[0], "primero");
        assert_eq!(r[1].chars().count(), LARGO_RENGLON);
        assert!(r[1].ends_with('…'));
        assert_eq!(r[3], "… 2 renglones más");
        assert_eq!(resumen("", false), ["(sin salida)"]);
        assert_eq!(resumen("NEGADO", true), ["error: NEGADO"]);
        // Sin caracteres de control: un escape de terminal captado del aire llega como espacio.
        let r = resumen("RDS: \u{1b}[2J hola\u{7}", false);
        assert!(!r[0].chars().any(char::is_control), "{r:?}");
    }

    #[test]
    fn las_rutas_de_la_casa_salen_como_tilde() {
        let casa = std::env::temp_dir().join(format!("dogma-vivo-casa-{}", std::process::id()));
        std::fs::create_dir_all(&casa).unwrap();
        let real = casa.canonicalize().unwrap();
        let texto = format!("informe guardado en {}/deck/informes/x.md y {}/deck", casa.display(), real.display());
        assert_eq!(sin_casa_de(&texto, &casa), "informe guardado en ~/deck/informes/x.md y ~/deck");
        assert_eq!(sin_casa_de("/etc/passwd", Path::new("/")), "/etc/passwd", "una casa «/» no se quita");
        let _ = std::fs::remove_dir_all(&casa);
    }

    #[test]
    fn el_lector_entrega_solo_renglones_completos_y_salta_los_enormes() {
        let ruta = std::env::temp_dir().join(format!("dogma-vivo-lector-{}.jsonl", std::process::id()));
        std::fs::write(&ruta, "uno\ndo").unwrap();
        let mut l = Lector::nuevo(&ruta);
        assert_eq!(l.nuevos(), ["uno"]);
        assert!(l.nuevos().is_empty());
        let mut f = std::fs::OpenOptions::new().append(true).open(&ruta).unwrap();
        std::io::Write::write_all(&mut f, b"s\ntres\n").unwrap();
        assert_eq!(l.nuevos(), ["dos", "tres"]);
        let enorme = "y".repeat(MAX_RENGLON_FLUJO + 10);
        std::io::Write::write_all(&mut f, format!("{enorme}\ncuatro\n").as_bytes()).unwrap();
        let mut todos = Vec::new();
        for _ in 0..10 {
            todos.extend(l.nuevos());
        }
        assert_eq!(todos, ["cuatro"]);
        let _ = std::fs::remove_file(&ruta);
    }

    #[test]
    fn el_envio_manda_en_orden_y_no_se_detiene_si_el_muro_falla() {
        use std::sync::{Arc, Mutex};
        let vistos = Arc::new(Mutex::new(Vec::new()));
        let v = vistos.clone();
        let envio = Envio::nuevo(move |o| {
            v.lock().unwrap().push(o.to_string());
            true
        });
        envio.renglones(&[
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"deck reloj"}}]}}"#.to_string(),
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"a\nb"}]}}"#.to_string(),
        ]);
        envio.mandar(TipoBitacora::Nota, "fin\nde todo");
        envio.mandar(TipoBitacora::Agente, "   ");
        envio.cerrar(Duration::from_secs(5));
        assert_eq!(*vistos.lock().unwrap(), ["bitacora orden deck reloj", "bitacora respuesta a", "bitacora respuesta b", "bitacora nota fin de todo"]);

        // Un muro que no contesta: se deja de intentar un rato en vez de esperar cada vez.
        let intentos = Arc::new(Mutex::new(0));
        let i = intentos.clone();
        let envio = Envio::nuevo(move |_| {
            *i.lock().unwrap() += 1;
            false
        });
        for n in 0..50 {
            envio.mandar(TipoBitacora::Nota, &format!("nota {n}"));
        }
        envio.cerrar(Duration::from_secs(5));
        assert_eq!(*intentos.lock().unwrap(), 1);
    }

    #[test]
    fn leer_pasos_de_un_archivo_grande_se_queda_con_lo_ultimo() {
        let ruta = std::env::temp_dir().join(format!("dogma-vivo-leer-{}.jsonl", std::process::id()));
        let mut s = String::new();
        for i in 0..200 {
            s.push_str(&format!("{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"paso {i}\"}}]}}}}\n"));
        }
        std::fs::write(&ruta, &s).unwrap();
        let (todos, recortado) = leer_pasos(&ruta, 1 << 20).unwrap();
        assert_eq!((todos.len(), recortado), (200, false));
        let (ultimos, recortado) = leer_pasos(&ruta, 1000).unwrap();
        assert!(recortado && !ultimos.is_empty() && ultimos.len() < 200);
        assert_eq!(ultimos.last(), Some(&Paso::Agente("paso 199".into())));
        let _ = std::fs::remove_file(&ruta);
    }
}
