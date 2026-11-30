//! De voz a texto con whisper.cpp, fuera del barrido.
//!
//! Una cola en un hilo aparte pasa los WAV de los boletines por `whisper-cli`, de uno en uno, con
//! prioridad baja y tope de tiempo. El receptor nunca espera a esto. Si `dogma` termina, el
//! whisper en curso se mata y su boletín queda «pendiente» para la próxima vez.
//!
//! El texto que sale es una transcripción automática de algo captado del aire: se limpia, se
//! guarda y se muestra; nunca se interpreta.

use crate::bandas::{expandir, Alerta};
use crate::turnos::{lineas, terminar_grupo};
use std::collections::VecDeque;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Lo más que se guarda de una transcripción.
pub const MAX_TEXTO: usize = 8000;

#[derive(Debug, Clone, PartialEq)]
pub struct Trabajo {
    /// Fila del boletín.
    pub id: i64,
    pub wav: PathBuf,
    /// Trae SAME o tono de atención: pasa antes y no se descarta por cola llena.
    pub urgente: bool,
}

/// Cómo acabó una transcripción.
#[derive(Debug, Clone, PartialEq)]
pub struct Hecho {
    /// listo | sin-voz | sin-whisper | tope | error. `None` = se interrumpió porque dogma
    /// termina: el boletín sigue pendiente.
    pub estado: Option<&'static str>,
    pub texto: Option<String>,
    /// Qué pasó y qué hacer.
    pub nota: Option<String>,
    pub segundos: f64,
}

/// Lo que la cola le cuenta a quien la creó.
#[derive(Debug, Clone, PartialEq)]
pub enum Novedad {
    Empieza(i64),
    Termina(i64, Hecho),
    /// Salió de la cola sin transcribirse porque estaba llena.
    Omitido(i64),
    /// Cuántos esperan ahora.
    Cola(usize),
}

/// Deja el texto de whisper en una sola línea, sin caracteres de control y con tope de largo.
pub fn limpiar(texto: &str) -> String {
    let limpio: String = texto.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let junto = limpio.split_whitespace().collect::<Vec<_>>().join(" ");
    junto.chars().take(MAX_TEXTO).collect()
}

/// Corre whisper sobre un WAV y espera a que acabe, a que se cumpla el tope o a que se encienda
/// `parar`. `pid` queda con el del proceso mientras corre (0 = ninguno).
pub fn transcribir(cfg: &Alerta, wav: &Path, parar: &AtomicBool, pid: &AtomicU32) -> Hecho {
    let t0 = Instant::now();
    let fin = |estado: &'static str, texto: Option<String>, nota: Option<String>| Hecho { estado: Some(estado), texto, nota, segundos: t0.elapsed().as_secs_f64() };
    let programa = expandir(&cfg.whisper);
    let modelo = expandir(&cfg.modelo);
    let falta_programa = || {
        format!(
            "whisper.cpp no está en {}: el boletín queda con su audio y sin texto. Instálalo (github.com/ggml-org/whisper.cpp, cmake -B build && cmake --build build) o pon su ruta en [alerta] whisper de bandas.toml",
            programa.display()
        )
    };
    // Un nombre sin carpeta se busca en el PATH; una ruta se comprueba aquí para decirlo claro.
    if programa.components().count() > 1 && !programa.is_file() {
        return fin("sin-whisper", None, Some(falta_programa()));
    }
    if !modelo.is_file() {
        return fin(
            "sin-whisper",
            None,
            Some(format!("falta el modelo de whisper {}. Bájalo (models/download-ggml-model.sh small, dentro de whisper.cpp) o pon su ruta en [alerta] modelo de bandas.toml", modelo.display())),
        );
    }
    let lanzado = Command::new(&programa)
        .arg("-m")
        .arg(&modelo)
        .args(["-l", &cfg.idioma, "-t", &cfg.hilos.to_string(), "-nt", "-np", "-f"])
        .arg(wav)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut hijo = match lanzado {
        Ok(h) => h,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return fin("sin-whisper", None, Some(falta_programa())),
        Err(e) => return fin("error", None, Some(format!("no se pudo lanzar {}: {e}. Revisa sus permisos (chmod +x)", programa.display()))),
    };
    let id = hijo.id();
    pid.store(id, Ordering::SeqCst);
    // Prioridad baja: el procesador es primero del escáner.
    // SAFETY: setpriority no toca memoria; si falla, whisper corre con prioridad normal.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, id as libc::id_t, 10) };

    let salida = hijo.stdout.take().expect("stdout con tubería");
    let lector = std::thread::spawn(move || {
        let mut crudo = Vec::new();
        // Con tope: un programa que escupe sin parar no llena la memoria.
        let _ = salida.take(4 * MAX_TEXTO as u64).read_to_end(&mut crudo);
        String::from_utf8_lossy(&crudo).into_owned()
    });
    let error = hijo.stderr.take().expect("stderr con tubería");
    let lector_err = std::thread::spawn(move || lineas(error).filter(|l| !l.trim().is_empty()).last().unwrap_or_default());

    let tope = Duration::from_secs_f64(cfg.tope_s);
    let (mut estado, mut cortado) = (None, None);
    while estado.is_none() {
        match hijo.try_wait() {
            Ok(Some(e)) => estado = Some(e),
            Ok(None) if parar.load(Ordering::SeqCst) => cortado = Some(false),
            Ok(None) if t0.elapsed() >= tope => cortado = Some(true),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => cortado = Some(true),
        }
        if cortado.is_some() {
            terminar_grupo(&mut hijo, id, Duration::from_secs(2));
            break;
        }
    }
    let _ = hijo.wait();
    pid.store(0, Ordering::SeqCst);
    let texto = lector.join().unwrap_or_default();
    let ultima = lector_err.join().unwrap_or_default();
    let ultima: String = limpiar(&ultima).chars().take(300).collect();
    match (cortado, estado) {
        (Some(false), _) => Hecho { estado: None, texto: None, nota: None, segundos: t0.elapsed().as_secs_f64() },
        (Some(true), _) => fin(
            "tope",
            None,
            Some(format!("whisper llevaba {:.0} s y se cortó (tope de {:.0} s). Sube [alerta] tope_s o usa un modelo más chico (ggml-base.bin)", t0.elapsed().as_secs_f64(), cfg.tope_s)),
        ),
        (None, Some(e)) if !e.success() => fin("error", None, Some(format!("whisper salió con error ({e}){}", if ultima.is_empty() { String::new() } else { format!(": {ultima}") }))),
        _ => {
            let texto = limpiar(&texto);
            if texto.is_empty() {
                fin("sin-voz", None, Some("whisper no devolvió texto: el audio no trae voz que se entienda".into()))
            } else {
                fin("listo", Some(texto), None)
            }
        }
    }
}

struct Compartido {
    cola: Mutex<VecDeque<Trabajo>>,
    aviso: Condvar,
    parar: AtomicBool,
    pid: AtomicU32,
    en_curso: AtomicI64,
}

type Oyente = Box<dyn Fn(Novedad) + Send + Sync>;

/// La cola de transcripción. Al soltarla se mata el whisper en curso y se espera al hilo.
pub struct Cola {
    compartido: Arc<Compartido>,
    sobre: Arc<Oyente>,
    max: usize,
    hilo: Option<std::thread::JoinHandle<()>>,
}

fn candado<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Cola {
    /// `sobre` se llama desde el hilo de la cola (y `Omitido`, desde quien encola).
    pub fn nueva(cfg: &Alerta, sobre: impl Fn(Novedad) + Send + Sync + 'static) -> Cola {
        let compartido = Arc::new(Compartido { cola: Mutex::new(VecDeque::new()), aviso: Condvar::new(), parar: AtomicBool::new(false), pid: AtomicU32::new(0), en_curso: AtomicI64::new(0) });
        let sobre: Arc<Oyente> = Arc::new(Box::new(sobre));
        let hilo = {
            let (c, sobre, cfg) = (compartido.clone(), sobre.clone(), cfg.clone());
            std::thread::Builder::new().name("dogma-whisper".into()).spawn(move || loop {
                let (trabajo, quedan) = {
                    let mut cola = candado(&c.cola);
                    loop {
                        if c.parar.load(Ordering::SeqCst) {
                            return;
                        }
                        if let Some(t) = cola.pop_front() {
                            // Se marca con el candado puesto: así nunca se ve «cola vacía y nadie
                            // trabajando» a medio relevo.
                            c.en_curso.store(t.id, Ordering::SeqCst);
                            break (t, cola.len());
                        }
                        cola = c.aviso.wait(cola).unwrap_or_else(|e| e.into_inner());
                    }
                };
                sobre(Novedad::Cola(quedan));
                sobre(Novedad::Empieza(trabajo.id));
                let hecho = transcribir(&cfg, &trabajo.wav, &c.parar, &c.pid);
                sobre(Novedad::Termina(trabajo.id, hecho));
                {
                    let _cola = candado(&c.cola);
                    c.en_curso.store(0, Ordering::SeqCst);
                }
                c.aviso.notify_all();
            })
        };
        Cola { compartido, sobre, max: cfg.cola_max.max(1), hilo: hilo.ok() }
    }

    /// Deja un WAV en la cola y regresa de inmediato. Lo urgente (SAME o tono) pasa antes de lo
    /// rutinario. Si la cola se llena sale lo rutinario más viejo; lo urgente solo si hay
    /// cuatro veces el tope.
    pub fn encolar(&self, trabajo: Trabajo) {
        let mut fuera = Vec::new();
        let quedan = {
            let mut cola = candado(&self.compartido.cola);
            let lugar = if trabajo.urgente { cola.iter().position(|t| !t.urgente).unwrap_or(cola.len()) } else { cola.len() };
            cola.insert(lugar, trabajo);
            while cola.len() > self.max {
                match cola.iter().position(|t| !t.urgente) {
                    Some(i) => fuera.extend(cola.remove(i)),
                    None if cola.len() > 4 * self.max => fuera.extend(cola.pop_front()),
                    None => break,
                }
            }
            cola.len()
        };
        self.compartido.aviso.notify_all();
        (self.sobre)(Novedad::Cola(quedan));
        for t in fuera {
            (self.sobre)(Novedad::Omitido(t.id));
        }
    }

    /// Cuántos esperan (sin contar el que se está transcribiendo).
    pub fn pendientes(&self) -> usize {
        candado(&self.compartido.cola).len()
    }

    pub fn en_curso(&self) -> Option<i64> {
        Some(self.compartido.en_curso.load(Ordering::SeqCst)).filter(|id| *id != 0)
    }

    /// Proceso de whisper que corre ahora (para las pruebas).
    pub fn pid(&self) -> Option<u32> {
        Some(self.compartido.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
    }

    /// Espera a que no quede nada por transcribir. `false` = se acabó el plazo o se pidió parar.
    pub fn esperar_vacia(&self, plazo: Duration, parar: &AtomicBool) -> bool {
        let limite = Instant::now() + plazo;
        let mut cola = candado(&self.compartido.cola);
        loop {
            if cola.is_empty() && self.en_curso().is_none() {
                return true;
            }
            if Instant::now() >= limite || parar.load(Ordering::SeqCst) {
                return false;
            }
            cola = self.compartido.aviso.wait_timeout(cola, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Drop for Cola {
    fn drop(&mut self) {
        self.compartido.parar.store(true, Ordering::SeqCst);
        self.compartido.aviso.notify_all();
        // El hilo ve `parar`, mata a whisper (TERM, plazo, KILL) y termina.
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
    }
}
