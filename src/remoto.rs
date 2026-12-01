//! Lo que el deck ofrece a un cliente remoto (`dogma-remoto`, SPEC-remoto.md): el sonido de la
//! señal fija hacia afuera por un segundo socket Unix, junto al de control, y las dos órdenes de
//! `dogma` que lo vuelcan a su salida estándar (`--ctl-audio`, `--ctl-estado`). No es red: el
//! cliente llega por ssh y habla con esos programas por su entrada y su salida. Solo recepción,
//! y aquí nada se graba: lo que no se lee a tiempo se tira.

use crate::audio::{Diezmador, TASA_AUDIO};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Oyentes remotos a la vez. Al siguiente se le dice que está ocupado.
pub const MAX_OYENTES: usize = 2;
/// Lo más que se le guarda a un oyente que no lee: un segundo de sonido. Lo anterior se tira.
pub const COLA_MUESTRAS: usize = TASA_AUDIO as usize;
/// Tasas a las que se puede pedir el flujo (divisores enteros de la del proyecto). La de fábrica
/// es la misma que suena en el deck; las menores son para enlaces delgados.
pub const TASAS: [u32; 5] = [48_000, 24_000, 16_000, 12_000, 8_000];
/// Cada cuánto se manda silencio si el motor no está produciendo sonido (nada fijado, búsqueda,
/// turno): el flujo no se queda mudo y el cliente distingue «callado» de «se cortó».
const RELLENO: Duration = Duration::from_millis(250);
/// Un oyente que no acepta nada en este tiempo se da por colgado y se le suelta el lugar.
const ESPERA_OYENTE: Duration = Duration::from_secs(5);

/// Lo que espera un oyente: bloques de sonido con tope. Si se llena, se va lo más viejo.
struct Cola {
    bloques: Mutex<(VecDeque<Arc<[i16]>>, usize)>,
    llego: Condvar,
    tiradas: AtomicU64,
}

/// El reparto del sonido a los oyentes remotos. El motor publica y sigue: nunca espera a nadie.
#[derive(Default)]
pub struct Difusion {
    colas: Mutex<Vec<Arc<Cola>>>,
    /// Cuántos oyentes hay, para que el motor lo pregunte en cada bloque sin tomar el candado.
    cuantos: AtomicUsize,
}

fn candado<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Difusion {
    pub fn oyentes(&self) -> usize {
        self.cuantos.load(Ordering::Relaxed)
    }

    /// Un oyente más, si cabe.
    pub fn suscribir(self: &Arc<Self>) -> Result<Oyente, String> {
        let mut colas = candado(&self.colas);
        if colas.len() >= MAX_OYENTES {
            return Err(format!("ocupado: ya hay {MAX_OYENTES} oyentes del audio remoto. Cierra uno (Ctrl-C en su dogma-remoto) y vuelve a intentar"));
        }
        let cola = Arc::new(Cola { bloques: Mutex::new((VecDeque::new(), 0)), llego: Condvar::new(), tiradas: AtomicU64::new(0) });
        colas.push(cola.clone());
        self.cuantos.store(colas.len(), Ordering::Relaxed);
        Ok(Oyente { cola, difusion: self.clone() })
    }

    /// El motor entrega un bloque (48 kHz, mono). A quien tenga la cola llena se le tira lo más viejo.
    pub fn publicar(&self, pcm: &[i16]) {
        if pcm.is_empty() || self.oyentes() == 0 {
            return;
        }
        let bloque: Arc<[i16]> = Arc::from(pcm);
        for cola in candado(&self.colas).iter() {
            let mut b = candado(&cola.bloques);
            b.1 += bloque.len();
            b.0.push_back(bloque.clone());
            while b.1 > COLA_MUESTRAS && b.0.len() > 1 {
                let viejo = b.0.pop_front().expect("hay más de uno");
                b.1 -= viejo.len();
                cola.tiradas.fetch_add(viejo.len() as u64, Ordering::Relaxed);
            }
            cola.llego.notify_one();
        }
    }
}

/// Un oyente suscrito. Al soltarlo deja su lugar.
pub struct Oyente {
    cola: Arc<Cola>,
    difusion: Arc<Difusion>,
}

impl Oyente {
    /// El siguiente bloque, o `None` si en `espera` no llegó nada.
    pub fn recibir(&self, espera: Duration) -> Option<Arc<[i16]>> {
        let mut b = candado(&self.cola.bloques);
        if b.0.is_empty() {
            b = self.cola.llego.wait_timeout(b, espera).unwrap_or_else(|e| e.into_inner()).0;
        }
        let bloque = b.0.pop_front()?;
        b.1 -= bloque.len();
        Some(bloque)
    }

    /// Muestras que se le tiraron por no leer a tiempo.
    pub fn tiradas(&self) -> u64 {
        self.cola.tiradas.load(Ordering::Relaxed)
    }
}

impl Drop for Oyente {
    fn drop(&mut self) {
        let mut colas = candado(&self.difusion.colas);
        colas.retain(|c| !Arc::ptr_eq(c, &self.cola));
        self.difusion.cuantos.store(colas.len(), Ordering::Relaxed);
    }
}

/// Dónde vive el socket del audio: junto al de control, con `-audio` en el nombre
/// (`dogma.sock` → `dogma-audio.sock`). Misma carpeta privada, mismos permisos.
pub fn ruta_audio(control: &Path) -> PathBuf {
    let nombre = control.file_stem().and_then(|n| n.to_str()).unwrap_or("dogma");
    control.with_file_name(format!("{nombre}-audio.sock"))
}

/// El servidor del audio remoto. Al soltarlo deja de atender, despide a los oyentes y quita su socket.
pub struct ServidorAudio {
    ruta: PathBuf,
    parar: Arc<AtomicBool>,
    hilo: Option<std::thread::JoinHandle<()>>,
}

impl ServidorAudio {
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }
}

impl Drop for ServidorAudio {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::SeqCst);
        // Una conexión vacía saca al hilo de su espera.
        let _ = UnixStream::connect(&self.ruta);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.ruta);
    }
}

fn fallo(mensaje: impl Into<String>) -> Value {
    json!({ "ok": false, "error": mensaje.into() })
}

/// Lo que pide un oyente al conectarse: `audio [tasa]`. Lista cerrada de tasas.
fn tasa_pedida(linea: &str) -> Result<u32, String> {
    let mut partes = linea.split_whitespace();
    if partes.next() != Some("audio") {
        return Err("este socket solo da el audio de la señal fija: pide «audio [tasa]»".into());
    }
    let tasa = match partes.next() {
        None => TASA_AUDIO,
        Some(t) => t.parse::<u32>().ok().filter(|t| TASAS.contains(t)).ok_or_else(|| format!("la tasa del audio remoto es una de: {}", TASAS.map(|t| t.to_string()).join(", ")))?,
    };
    match partes.next() {
        Some(_) => Err("audio lleva solo la tasa".into()),
        None => Ok(tasa),
    }
}

/// Empieza a dar el audio en `ruta`: PCM crudo S16LE mono tras una línea JSON de cabecera.
pub fn servir_audio(difusion: Arc<Difusion>, ruta: PathBuf) -> Result<ServidorAudio> {
    let escucha = crate::control::abrir_socket(&ruta, "el audio remoto")?;
    let parar = Arc::new(AtomicBool::new(false));
    let hilo = {
        let parar = parar.clone();
        std::thread::spawn(move || {
            for conexion in escucha.incoming() {
                if parar.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut c) = conexion else { continue };
                // Solo el mismo usuario, como en el control.
                if crate::control::uid_del_otro(&c) != Some(crate::control::mi_uid()) {
                    continue;
                }
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = c.set_write_timeout(Some(ESPERA_OYENTE));
                let mut linea = String::new();
                if BufReader::new(Read::take(&c, 64)).read_line(&mut linea).is_err() {
                    continue;
                }
                let pedido = tasa_pedida(linea.trim()).and_then(|tasa| Ok((tasa, difusion.suscribir()?)));
                let (tasa, oyente) = match pedido {
                    Ok(x) => x,
                    Err(e) => {
                        let _ = writeln!(c, "{}", fallo(e));
                        continue;
                    }
                };
                let cabecera = json!({ "ok": true, "formato": "s16le", "canales": 1, "tasa_hz": tasa, "oyentes": difusion.oyentes(), "tope_oyentes": MAX_OYENTES });
                if writeln!(c, "{cabecera}").is_err() {
                    continue;
                }
                let parar = parar.clone();
                std::thread::spawn(move || despachar(c, oyente, tasa, &parar));
            }
        })
    };
    Ok(ServidorAudio { ruta, parar, hilo: Some(hilo) })
}

/// Le manda a un oyente lo que el motor publique, a su tasa; si no hay nada, silencio. Termina
/// cuando el oyente se va, se cuelga (no acepta nada en `ESPERA_OYENTE`) o `dogma` cierra.
fn despachar(mut c: UnixStream, oyente: Oyente, tasa: u32, parar: &AtomicBool) {
    let factor = (TASA_AUDIO / tasa).max(1) as usize;
    let mut diezmador = (factor > 1).then(|| Diezmador::<f32>::nuevo(0.45 * tasa as f64, TASA_AUDIO as f64, factor));
    // El silencio cubre el tiempo que de verdad pasó desde lo último enviado (de RELLENO a un
    // segundo), no un RELLENO fijo: la espera dura algo más que RELLENO y, con un trozo fijo, el
    // silencio llegaba más lento que el reloj (medido: 3 s de silencio en 4 s). Un cliente en
    // tiempo real (la app del teléfono) se quedaba sin muestras justo cuando no hay señal.
    let silencio = vec![0u8; tasa as usize * 2];
    let mut ultimo = std::time::Instant::now();
    let (mut flotantes, mut reducido, mut crudo) = (Vec::new(), Vec::new(), Vec::new());
    while !parar.load(Ordering::SeqCst) {
        let recibido = oyente.recibir(RELLENO);
        let ahora = std::time::Instant::now();
        let paso = ahora.duration_since(ultimo).clamp(RELLENO, Duration::from_secs(1));
        ultimo = ahora;
        let escrito = match recibido {
            None => c.write_all(&silencio[..(tasa as f64 * paso.as_secs_f64()) as usize * 2]),
            Some(pcm) => {
                crudo.clear();
                match &mut diezmador {
                    None => crudo.extend(pcm.iter().flat_map(|v| v.to_le_bytes())),
                    Some(d) => {
                        flotantes.clear();
                        flotantes.extend(pcm.iter().map(|v| *v as f32));
                        reducido.clear();
                        d.procesar(&flotantes, &mut reducido);
                        crudo.extend(reducido.iter().flat_map(|v| (v.clamp(-32768.0, 32767.0) as i16).to_le_bytes()));
                    }
                }
                c.write_all(&crudo)
            }
        };
        if escrito.is_err() {
            break;
        }
    }
}

/// Se conecta al audio del `dogma` que esté corriendo y se suscribe como oyente a `tasa`.
/// Devuelve la cabecera (una línea JSON con `ok`, formato y tasa) y el lector, ya pasado de
/// la cabecera: lo que sigue es PCM S16LE mono. La usan `--ctl-audio` y la API de `dogma-web`.
pub fn abrir_audio(control: &Path, tasa: u32) -> Result<(Value, BufReader<UnixStream>)> {
    let ruta = ruta_audio(control);
    let c = match UnixStream::connect(&ruta) {
        Ok(c) => c,
        // Hay control pero no audio: es un dogma anterior al cliente remoto (o no pudo abrir el socket).
        Err(_) if UnixStream::connect(control).is_ok() => {
            bail!("el dogma que corre no ofrece audio remoto (no hay {}): es una versión anterior. Actualízalo y vuelve a abrirlo", ruta.display())
        }
        Err(e) => return Err(e).with_context(|| format!("dogma no está corriendo (no hay audio en {}). Ábrelo primero: cd ~/Code/central-dogma && ./target/release/dogma --sin-pantalla --vueltas 0 --base ~/dogma/dogma.db", ruta.display())),
    };
    if crate::control::uid_del_otro(&c) != Some(crate::control::mi_uid()) {
        bail!("el audio en {} lo atiende otro usuario: no le pido nada. Revisa quién lo creó (ls -l) o usa DOGMA_SOCKET", ruta.display());
    }
    c.set_read_timeout(Some(ESPERA_OYENTE))?;
    c.set_write_timeout(Some(Duration::from_secs(3)))?;
    writeln!(&c, "audio {tasa}")?;
    let mut lector = BufReader::new(c);
    let mut cabecera = String::new();
    lector.read_line(&mut cabecera).context("dogma no contestó a tiempo al pedirle el audio")?;
    let v: Value = serde_json::from_str(cabecera.trim()).context("dogma contestó algo que no es la cabecera del audio")?;
    if v["ok"] != true {
        bail!("{}", v["error"].as_str().unwrap_or("dogma rechazó al oyente sin decir por qué"));
    }
    Ok((v, lector))
}

/// `dogma --ctl-audio [tasa]`: se conecta al audio del `dogma` que esté corriendo y lo copia a
/// `salida` hasta que alguno de los dos cierre. La cabecera (una línea JSON) va a `avisos`.
pub fn volcar_audio(control: &Path, tasa: u32, salida: &mut dyn Write, avisos: &mut dyn Write) -> Result<()> {
    let (cabecera, mut lector) = abrir_audio(control, tasa)?;
    let _ = writeln!(avisos, "{cabecera}");
    let mut bloque = [0u8; 4096];
    loop {
        let n = match lector.read(&mut bloque) {
            Ok(0) => bail!("dogma cerró el flujo de audio (¿se cerró dogma?)"),
            Ok(n) => n,
            Err(e) => bail!("dogma dejó de mandar audio ({e})"),
        };
        // Quien lee se fue (se cerró ssh): no es un error que haya que contar.
        if salida.write_all(&bloque[..n]).and_then(|_| salida.flush()).is_err() {
            return Ok(());
        }
    }
}

/// `dogma --ctl-estado`: una línea JSON de estado cada vez que cambia (o cada segundo), y además
/// atiende las órdenes que lleguen por `entrada`, una por línea: su respuesta sale envuelta en
/// `{"respuesta": …}` para que quien lee la distinga del estado. Así un cliente remoto usa una
/// sola conexión para mirar y mandar. Termina cuando `dogma` cierra o nadie lee la salida.
pub fn sesion_estado(control: &Path, entrada: impl BufRead + Send + 'static, salida: Arc<Mutex<dyn Write + Send>>) -> Result<()> {
    let flujo = crate::control::abrir_flujo_estado(control)?;
    {
        let (control, salida) = (control.to_path_buf(), salida.clone());
        std::thread::spawn(move || {
            for linea in entrada.lines() {
                let Ok(linea) = linea else { break };
                if linea.trim().is_empty() {
                    continue;
                }
                let respuesta = match crate::control::pedir(&control, &linea) {
                    Ok(r) => serde_json::from_str::<Value>(&r).unwrap_or_else(|_| fallo("dogma contestó algo que no es JSON")),
                    Err(e) => fallo(format!("{e:#}")),
                };
                let mut s = candado(&salida);
                if writeln!(s, "{}", json!({ "respuesta": respuesta })).and_then(|_| s.flush()).is_err() {
                    break;
                }
            }
        });
    }
    for linea in BufReader::new(flujo).lines() {
        let linea = linea.map_err(|e| anyhow::anyhow!("dogma dejó de mandar su estado ({e})"))?;
        let mut s = candado(&salida);
        if writeln!(s, "{linea}").and_then(|_| s.flush()).is_err() {
            return Ok(());
        }
    }
    bail!("dogma cerró el flujo de estado (¿se cerró dogma?)")
}

// ------------------------------------------------------------------ lo del cliente (`dogma-remoto`)
//
// Piezas sin terminal ni procesos, para que se puedan probar solas.

/// Pone una palabra entre comillas simples para el shell del otro lado de ssh, que junta todo en
/// una sola línea: así una orden con espacios o comillas llega entera y no se interpreta.
pub fn citar(palabra: &str) -> String {
    if !palabra.is_empty() && palabra.chars().all(|c| c.is_ascii_alphanumeric() || "-_.,:/+=@".contains(c)) {
        return palabra.to_string();
    }
    format!("'{}'", palabra.replace('\'', r"'\''"))
}

/// La línea que corre ssh en el deck: el programa (tal cual, para que `~` se expanda allá) y sus
/// argumentos citados.
pub fn linea_remota(programa: &str, argumentos: &[String]) -> String {
    std::iter::once(programa.to_string()).chain(argumentos.iter().map(|a| citar(a))).collect::<Vec<_>>().join(" ")
}

/// Parte el lanzador de `--ssh` («mi-ssh ssh», «ssh -p 2222», «'/ruta con espacio/ssh'»)
/// en programa y argumentos. Comillas simples o dobles agrupan; no hay shell de por medio.
pub fn partir_lanzador(texto: &str) -> Result<Vec<String>, String> {
    let (mut partes, mut actual, mut hay, mut comilla) = (Vec::new(), String::new(), false, None::<char>);
    for c in texto.chars() {
        match (comilla, c) {
            (Some(q), c) if c == q => comilla = None,
            (Some(_), c) => actual.push(c),
            (None, '\'' | '"') => {
                comilla = Some(c);
                hay = true;
            }
            (None, c) if c.is_whitespace() => {
                if hay {
                    partes.push(std::mem::take(&mut actual));
                    hay = false;
                }
            }
            (None, c) => {
                actual.push(c);
                hay = true;
            }
        }
    }
    if comilla.is_some() {
        return Err(format!("--ssh «{texto}»: comilla sin cerrar"));
    }
    if hay {
        partes.push(actual);
    }
    if partes.is_empty() {
        return Err("--ssh está vacío: pon el lanzador, p. ej. --ssh ssh o --ssh \"mi-ssh ssh\"".into());
    }
    Ok(partes)
}

/// Un reproductor que lee PCM crudo S16LE mono de su entrada estándar.
#[derive(Debug, Clone, PartialEq)]
pub struct Reproductor {
    pub programa: String,
    pub argumentos: Vec<String>,
}

/// Los reproductores que se prueban, en orden: ffplay (macOS y Linux), play de sox, pw-play
/// (PipeWire), aplay (ALSA) y paplay (PulseAudio). `hay` dice si un programa está instalado.
pub fn elegir_reproductor(tasa: u32, hay: impl Fn(&str) -> bool) -> Option<Reproductor> {
    let t = tasa.to_string();
    let candidatos: [(&str, Vec<String>); 5] = [
        ("ffplay", ["-nodisp", "-autoexit", "-hide_banner", "-loglevel", "error", "-fflags", "nobuffer", "-flags", "low_delay", "-probesize", "32", "-analyzeduration", "0", "-f", "s16le", "-ar", &t, "-ch_layout", "mono", "-i", "-"].map(String::from).to_vec()),
        ("play", ["-q", "-t", "raw", "-r", &t, "-e", "signed", "-b", "16", "-c", "1", "-"].map(String::from).to_vec()),
        ("pw-play", ["--rate", &t, "--channels", "1", "--format", "s16", "-"].map(String::from).to_vec()),
        ("aplay", ["-q", "-t", "raw", "-f", "S16_LE", "-r", &t, "-c", "1"].map(String::from).to_vec()),
        ("paplay", ["--raw", &format!("--rate={t}"), "--channels=1", "--format=s16le"].map(String::from).to_vec()),
    ];
    candidatos.into_iter().find(|(p, _)| hay(p)).map(|(p, a)| Reproductor { programa: p.into(), argumentos: a })
}

/// Un reproductor que dio quien usa el cliente (`--reproductor "…"`); `{tasa}` se cambia por la tasa.
pub fn reproductor_propio(texto: &str, tasa: u32) -> Result<Reproductor, String> {
    let mut partes = partir_lanzador(&texto.replace("{tasa}", &tasa.to_string()))?;
    let programa = partes.remove(0);
    Ok(Reproductor { programa, argumentos: partes })
}

/// Qué instalar si no hay con qué sonar.
pub const SIN_REPRODUCTOR: &str = "no hay con qué reproducir el audio aquí (busqué ffplay, play, pw-play, aplay y paplay). Instala uno: en macOS «brew install ffmpeg»; en Debian o Raspberry Pi OS «sudo apt install ffmpeg» (o alsa-utils, o sox). También puedes dar el tuyo con --reproductor \"<comando> … {tasa} …\", o medir sin sonar con --sin-sonido";

/// ¿Está `programa` en el PATH?
pub fn en_path(programa: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| {
        let r = d.join(programa);
        r.metadata().is_ok_and(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
    }))
}

/// Aplica el volumen del cliente (0 a 10) a PCM S16LE crudo, en su lugar.
pub fn aplicar_volumen(crudo: &mut [u8], volumen: u8) {
    let v = volumen.min(crate::audio::VOLUMEN_MAX) as i32;
    if v == crate::audio::VOLUMEN_MAX as i32 {
        return;
    }
    for par in crudo.chunks_exact_mut(2) {
        let m = i16::from_le_bytes([par[0], par[1]]) as i32 * v / crate::audio::VOLUMEN_MAX as i32;
        par.copy_from_slice(&(m as i16).to_le_bytes());
    }
}

/// Lo que mide el cliente de lo que oye: nivel y, si hay uno que destaque, el tono dominante.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Medida {
    /// Nivel eficaz en dB respecto a la escala completa (−∞ si es silencio puro).
    pub nivel_dbfs: f32,
    /// Frecuencia del pico del espectro, si sobresale claramente del resto.
    pub tono_hz: Option<f32>,
}

/// Junta muestras y da una medida por cada ventana de `tasa / 4` muestras (un cuarto de segundo).
pub struct Medidor {
    tasa: u32,
    muestras: Vec<f32>,
    resto: Option<u8>,
}

impl Medidor {
    pub fn nuevo(tasa: u32) -> Self {
        Medidor { tasa, muestras: Vec::new(), resto: None }
    }

    /// Mete bytes S16LE (pueden venir partidos a media muestra) y devuelve las medidas completas.
    pub fn meter(&mut self, crudo: &[u8]) -> Vec<Medida> {
        let mut bytes = crudo;
        if let Some(b) = self.resto.take() {
            if let Some((&otro, resto)) = bytes.split_first() {
                self.muestras.push(i16::from_le_bytes([b, otro]) as f32);
                bytes = resto;
            } else {
                self.resto = Some(b);
            }
        }
        let pares = bytes.chunks_exact(2);
        self.resto = pares.remainder().first().copied();
        self.muestras.extend(pares.map(|p| i16::from_le_bytes([p[0], p[1]]) as f32));
        let n = (self.tasa / 4).max(64) as usize;
        let mut medidas = Vec::new();
        while self.muestras.len() >= n {
            let ventana: Vec<f32> = self.muestras.drain(..n).collect();
            medidas.push(medir(&ventana, self.tasa));
        }
        medidas
    }
}

/// Nivel y tono dominante de un trozo de sonido (muestras en la escala de i16).
pub fn medir(muestras: &[f32], tasa: u32) -> Medida {
    if muestras.is_empty() {
        return Medida { nivel_dbfs: f32::NEG_INFINITY, tono_hz: None };
    }
    let eficaz = (muestras.iter().map(|m| (*m as f64).powi(2)).sum::<f64>() / muestras.len() as f64).sqrt();
    let nivel_dbfs = (20.0 * (eficaz / 32768.0).log10()) as f32;
    let mut buf: Vec<num_complex::Complex32> = muestras.iter().map(|m| num_complex::Complex32::new(*m, 0.0)).collect();
    rustfft::FftPlanner::new().plan_fft_forward(buf.len()).process(&mut buf);
    let mitad = &buf[1..buf.len() / 2];
    let potencias: Vec<f32> = mitad.iter().map(|c| c.norm_sqr()).collect();
    let media = potencias.iter().sum::<f32>() / potencias.len().max(1) as f32;
    let tono_hz = potencias
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .filter(|(_, p)| media > 0.0 && **p > 20.0 * media)
        .map(|(i, _)| (i + 1) as f32 * tasa as f32 / muestras.len() as f32);
    Medida { nivel_dbfs, tono_hz }
}

/// Quita del texto que llega del deck lo que una terminal tomaría como orden (escapes, retornos,
/// caracteres de control): lo captado del aire es dato, nunca algo que mueva la pantalla.
pub fn limpio(texto: &str) -> String {
    texto.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Por qué falló una conexión al deck, dicho con lo que hay que hacer. `codigo` es la salida de
/// ssh (255 = ssh mismo no conectó) y `error` lo que dijo por stderr.
pub fn explicar_fallo(host: &str, deck_bin: &str, codigo: Option<i32>, error: &str) -> String {
    let error = error.trim();
    let ultimo = error.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if error.contains("unexpected argument '--ctl-") || error.contains("unexpected argument '--ctl") {
        return format!("el dogma de {host} es una versión anterior al cliente remoto (no conoce --ctl-audio ni --ctl-estado). Actualízalo allá: cd ~/Code/central-dogma && git pull && cargo build --release --features soapy,pantalla, y vuelve a abrir dogma");
    }
    if error.contains("no está corriendo") {
        return format!("dogma no está corriendo en {host} (no hay socket de control). Arráncalo allá, p. ej.: ssh {host} 'cd ~/Code/central-dogma && nohup ./target/release/dogma --sin-pantalla --vueltas 0 --base ~/dogma/dogma.db >~/dogma/dogma.log 2>&1 &'");
    }
    if error.contains("versión anterior") || error.starts_with("ocupado") || error.contains("dogma: ocupado") {
        return ultimo.trim_start_matches("dogma: ").to_string();
    }
    if codigo == Some(127) || error.contains("No such file or directory") || error.contains("command not found") || error.contains("not found") {
        return format!("no encontré dogma en {host} en «{deck_bin}» ({ultimo}). Pasa la ruta con --deck-bin, p. ej. --deck-bin ~/Code/central-dogma/target/release/dogma");
    }
    if codigo == Some(255) {
        return format!("ssh no pudo conectar con {host} ({ultimo}). Revisa que el nombre esté en ~/.ssh/config, que el deck esté encendido y en la red, y que tu llave entre: prueba «ssh {host} true». Si usas otro lanzador, pásalo con --ssh");
    }
    if ultimo.is_empty() {
        format!("la conexión con {host} terminó sin decir por qué (código {})", codigo.map_or("?".into(), |c| c.to_string()))
    } else {
        ultimo.trim_start_matches("dogma: ").to_string()
    }
}
