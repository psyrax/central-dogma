//! Escucha de los canales de alerta temprana, 162.400–162.550 MHz (SPEC-alerta.md).
//!
//! Los siete canales caben en una sola sintonía del receptor: se miden todos a la vez y se
//! demodula (FM angosta) el que trae portadora. Del sonido salen tres cosas: el encabezado SAME
//! (decodificador propio y, si está, `multimon-ng`), el tono de atención (Goertzel) y un WAV de
//! 16 kHz que una cola aparte pasa a texto con whisper.cpp. Sin portadora no se demodula ni se
//! guarda nada.
//!
//! Si al vencer el turno la portadora sigue, la escucha se alarga hasta que calle o hasta
//! `max_boletin_s`. La voz que se guarda pasa antes por los filtros de `voz.rs`; el SAME y el
//! tono se leen del sonido sin filtrar.
//!
//! Solo recepción. Lo que se guarda es una emisión pública para la población; aun así, el texto
//! y los campos SAME son datos del aire: se registran y se muestran, nunca se obedecen.

use crate::audio::{wav_a, Demodulador, Diezmador, Modo, TASA_AUDIO, VOLUMEN_MAX};
use crate::bandas::{Alerta, CANALES_ALERTA_MHZ};
use crate::dsp::{goertzel, potencia_media, Espectrometro};
use crate::fuente::FuenteIq;
use crate::registro::{ahora, Boletin, Cierre, Registro};
use crate::same::{self, Same, Trama};
use crate::tablero::{BoletinVisto, Tablero};
use crate::transcribir::{Cola, Novedad, Trabajo};
use crate::turnos::{lineas, terminar_grupo};
use anyhow::{bail, Context, Result};
use num_complex::Complex32;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Tasa del sonido que se guarda y se transcribe (la que pide whisper).
pub const TASA_VOZ: u32 = 16_000;
/// Tasa del sonido que se le pasa a `multimon-ng -t raw`.
const TASA_MULTIMON: f64 = 22_050.0;
/// Medio ancho en el que se suma la potencia de un canal, y distancia mínima de un canal para
/// que un bin cuente como piso.
const MEDIO_CANAL_HZ: f64 = 6_000.0;
const GUARDA_HZ: f64 = 9_000.0;
/// Si la portadora baja del umbral por menos que esto, sigue contando (para no cortar a ras).
const HISTERESIS_DB: f32 = 2.0;
/// Segundos sin portadora para dar el boletín por terminado.
const COLA_SIN_PORTADORA_S: f64 = 1.0;
/// Potencia media del sonido por debajo de la cual la portadora se da por muda.
const POTENCIA_MUDA: f64 = 1e-4;
/// Carpeta de los WAV dentro de la de capturas.
pub const CARPETA: &str = "alerta";
/// Borrados por vez al hacer sitio: nunca se vacía la carpeta de un golpe.
const MAX_BORRADOS: i64 = 200;

/// Dónde se centra el receptor: a un lado del primer canal, para que el pico de continua no
/// caiga sobre ninguno. Los siete quedan entre +37.5 y +187.5 kHz.
pub fn centro_hz() -> f64 {
    CANALES_ALERTA_MHZ[0] * 1e6 - 37_500.0
}

fn candado<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------ medidor

/// Mide los siete canales a la vez, en dB sobre el piso (potencia del canal contra la de los
/// huecos entre canales).
pub struct Medidor {
    esp: Espectrometro,
    canales: Vec<Vec<usize>>,
    huecos: Vec<usize>,
}

impl Medidor {
    pub fn nuevo(tasa: f64) -> Result<Medidor> {
        let ultimo = CANALES_ALERTA_MHZ[6] * 1e6 - centro_hz() + 25_000.0;
        if tasa / 2.0 < ultimo {
            bail!("la tasa del receptor ({:.0} kHz) no cubre los siete canales de alerta a la vez: hacen falta {:.0} kHz o más en [radio] tasa_hz", tasa / 1e3, 2.0 * ultimo / 1e3);
        }
        let n = ((tasa / 1000.0).round() as usize).next_power_of_two().max(256);
        let bin = tasa / n as f64;
        let indice = |desfase: f64| (n as f64 / 2.0 + desfase / bin).round() as usize;
        let desfases: Vec<f64> = CANALES_ALERTA_MHZ.iter().map(|m| m * 1e6 - centro_hz()).collect();
        let canales = desfases.iter().map(|d| (indice(d - MEDIO_CANAL_HZ)..=indice(d + MEDIO_CANAL_HZ)).collect()).collect();
        let huecos = (indice(desfases[0] - 25_000.0)..=indice(desfases[6] + 25_000.0).min(n - 1))
            .filter(|i| {
                let hz = (*i as f64 - n as f64 / 2.0) * bin;
                desfases.iter().all(|d| (hz - d).abs() >= GUARDA_HZ)
            })
            .collect();
        Ok(Medidor { esp: Espectrometro::nuevo(n), canales, huecos })
    }

    /// Muestras por medición: una décima de segundo, en bloques enteros de la FFT.
    pub fn bloque(&self, tasa: f64) -> usize {
        ((tasa / 10.0) as usize).div_ceil(self.esp.n()).max(4) * self.esp.n()
    }

    pub fn medir(&mut self, muestras: &[Complex32]) -> [f32; 7] {
        let p = self.esp.potencia(muestras);
        let huecos: Vec<f32> = self.huecos.iter().map(|i| p[*i]).collect();
        let piso = crate::dsp::percentil(&huecos, 50.0).max(1e-20);
        let mut niveles = [0.0f32; 7];
        for (nivel, bins) in niveles.iter_mut().zip(&self.canales) {
            let media = bins.iter().map(|i| p[*i]).sum::<f32>() / bins.len() as f32;
            *nivel = 10.0 * (media / piso).max(1e-10).log10();
        }
        niveles
    }
}

// --------------------------------------------------------------------- tono

/// Detecta el tono de atención en el sonido: 1050 Hz (radio meteorológica) o 853 + 960 Hz a la
/// vez (EAS de radiodifusión). Cuenta solo si domina el sonido durante un segundo seguido.
pub struct DetectorTono {
    tasa: f64,
    ventana: usize,
    pendiente: Vec<f32>,
    racha: [f64; 2],
    /// Lo más que duró cada tono: [1050, 853+960].
    pub maximo_s: [f64; 2],
}

impl DetectorTono {
    pub fn nuevo(tasa: f64) -> Self {
        // Ventanas de 50 ms: 20 Hz de resolución, suficiente para separar 853 de 960.
        DetectorTono { tasa, ventana: (tasa / 20.0) as usize, pendiente: Vec::new(), racha: [0.0; 2], maximo_s: [0.0; 2] }
    }

    pub fn procesar(&mut self, muestras: &[f32]) {
        self.pendiente.extend_from_slice(muestras);
        let mut i = 0;
        while i + self.ventana <= self.pendiente.len() {
            let v = &self.pendiente[i..i + self.ventana];
            i += self.ventana;
            let total = potencia_media(v);
            let parte = |hz: f64| if total > 1e-6 { goertzel(v, hz, self.tasa) / total } else { 0.0 };
            let (a, b) = (parte(853.0), parte(960.0));
            let hay = [parte(1050.0) > 0.5, a + b > 0.6 && a > 0.1 && b > 0.1];
            for k in 0..2 {
                self.racha[k] = if hay[k] { self.racha[k] + self.ventana as f64 / self.tasa } else { 0.0 };
                self.maximo_s[k] = self.maximo_s[k].max(self.racha[k]);
            }
        }
        self.pendiente.drain(..i);
    }

    /// El tono que sonó al menos un segundo seguido, y cuánto.
    pub fn tono(&self) -> Option<(&'static str, f64)> {
        if self.maximo_s[0] >= 1.0 {
            Some(("1050", self.maximo_s[0]))
        } else if self.maximo_s[1] >= 1.0 {
            Some(("853+960", self.maximo_s[1]))
        } else {
            None
        }
    }
}

// ----------------------------------------------------------------- multimon

/// `multimon-ng` como segundo decodificador: recibe el sonido por su entrada y se le leen las
/// líneas `EAS:`. Un hilo le escribe, para que un programa que no lee no frene al receptor.
struct Multimon {
    hijo: std::process::Child,
    pid: u32,
    envio: Option<mpsc::Sender<Vec<u8>>>,
    lineas: Arc<Mutex<Vec<String>>>,
    hilos: Vec<std::thread::JoinHandle<()>>,
    pos: f64,
    ultima: f32,
}

impl Multimon {
    fn abrir(comando: &str) -> Result<Multimon> {
        let mut hijo = Command::new("sh")
            .arg("-c")
            .arg(comando)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .with_context(|| format!("no se pudo lanzar «{comando}»"))?;
        let pid = hijo.id();
        let mut entrada = hijo.stdin.take().expect("stdin con tubería");
        let (envio, recibo) = mpsc::channel::<Vec<u8>>();
        let escritor = std::thread::spawn(move || {
            for trozo in recibo {
                if entrada.write_all(&trozo).is_err() {
                    break;
                }
            }
        });
        let salida = hijo.stdout.take().expect("stdout con tubería");
        let guardadas = Arc::new(Mutex::new(Vec::new()));
        let lector = {
            let guardadas = guardadas.clone();
            std::thread::spawn(move || {
                for l in lineas(salida) {
                    let mut g = candado(&guardadas);
                    if g.len() < 64 {
                        g.push(l);
                    }
                }
            })
        };
        Ok(Multimon { hijo, pid, envio: Some(envio), lineas: guardadas, hilos: vec![escritor, lector], pos: 0.0, ultima: 0.0 })
    }

    /// Manda sonido de `TASA_VOZ`, llevado a la tasa que espera multimon interpolando.
    fn escribir(&mut self, voz: &[f32]) {
        let avance = TASA_VOZ as f64 / TASA_MULTIMON;
        let mut crudo = Vec::with_capacity(voz.len() * 3);
        for &actual in voz {
            while self.pos < 1.0 {
                let v = self.ultima + (actual - self.ultima) * self.pos as f32;
                crudo.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
                self.pos += avance;
            }
            self.pos -= 1.0;
            self.ultima = actual;
        }
        if let Some(envio) = &self.envio {
            let _ = envio.send(crudo);
        }
    }

    /// Tramas que ha dado hasta ahora (se quitan de la lista).
    fn tramas(&self) -> Vec<Trama> {
        candado(&self.lineas).drain(..).filter_map(|l| same::de_multimon(&l)).collect()
    }

    /// Cierra su entrada, le da un momento para acabar y devuelve lo que faltaba y su código de
    /// salida (`None` = hubo que terminarlo).
    fn cerrar(mut self) -> (Vec<Trama>, Option<i32>) {
        drop(self.envio.take());
        let limite = std::time::Instant::now() + Duration::from_secs(2);
        let mut codigo = None;
        while std::time::Instant::now() < limite {
            if let Ok(Some(e)) = self.hijo.try_wait() {
                codigo = Some(e.code().unwrap_or(-1));
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Pase lo que pase no queda nadie del grupo; con eso el hilo que le escribía se suelta.
        terminar_grupo(&mut self.hijo, self.pid, Duration::from_secs(1));
        let _ = self.hijo.wait();
        for h in self.hilos.drain(..) {
            let _ = h.join();
        }
        (self.tramas(), codigo)
    }
}

// ------------------------------------------------------------------ boletín

/// Un boletín ya cerrado.
#[derive(Debug, Clone, PartialEq)]
pub struct Cerrado {
    /// Fila en la base. `None` = se corre sin registro.
    pub id: Option<i64>,
    pub mhz: f64,
    pub segundos: f64,
    pub nivel_db: f32,
    pub same: Option<Same>,
    /// Encabezado tal como se leyó (puede no cumplir el formato).
    pub same_crudo: Option<String>,
    pub fin_same: bool,
    pub tono: Option<String>,
    pub estado: String,
    pub nota: Option<String>,
    /// Ruta relativa a la carpeta de capturas.
    pub wav: Option<String>,
    /// ¿Se oyó el mensaje SAME entero? `si` | `sin-final` | `sin-inicio` | `no-aplica`.
    pub completo: &'static str,
    /// Por qué se dejó de grabar: `fin-portadora` | `tope` | `interrumpido`.
    pub cierre: &'static str,
    /// El audio guardado pasó por los filtros de voz.
    pub limpio: bool,
}

impl Cerrado {
    pub fn linea(&self) -> String {
        let mut partes = vec![format!("boletín en {:.3} MHz · {:.1} s · +{:.1} dB", self.mhz, self.segundos, self.nivel_db)];
        match (&self.same, &self.same_crudo) {
            (Some(s), _) => partes.push(s.linea()),
            (None, Some(c)) => partes.push(format!("SAME ilegible: {c}")),
            _ => {}
        }
        if let Some(t) = &self.tono {
            partes.push(format!("tono de atención {t} Hz"));
        }
        match self.completo {
            "si" => partes.push("mensaje completo (ZCZC…NNNN)".into()),
            "sin-final" => partes.push("mensaje SIN FINAL (no se oyó el NNNN)".into()),
            "sin-inicio" => partes.push("mensaje SIN INICIO (solo se oyó el NNNN)".into()),
            _ => {}
        }
        match self.cierre {
            "tope" => partes.push("cortado en el tope con la portadora aún presente".into()),
            "interrumpido" => partes.push("escucha interrumpida".into()),
            _ => {}
        }
        partes.push(match self.estado.as_str() {
            "pendiente" => "voz en cola para transcribir".to_string(),
            otro => format!("sin transcribir ({otro})"),
        });
        partes.join(" · ")
    }
}

/// Lo que se va oyendo de la portadora en curso.
struct Abierto {
    canal: usize,
    ts: i64,
    demod: Demodulador,
    diezmador: Diezmador<f32>,
    pcm: Vec<i16>,
    /// Tramos de `pcm` (de dónde a dónde) que tocan una orilla de la portadora: el bloque en que
    /// aparece y el bloque en que se va. Ahí la FM suelta un golpe de ruido a todo volumen.
    orillas: Vec<(usize, usize)>,
    bloque_previo: (usize, usize),
    presente_antes: bool,
    decodificador: same::Decodificador,
    copias: Vec<String>,
    de_propio: bool,
    de_multimon: bool,
    /// Qué partes del mensaje SAME oyó cada decodificador: [propio, multimon].
    mensaje: [Mensaje; 2],
    fin_same: bool,
    anunciado: Option<String>,
    tono: DetectorTono,
    multimon: Option<Multimon>,
    nivel_max: f32,
    /// Segundos escuchados, segundos seguidos sin portadora, y cuándo pasó lo último interesante.
    segundos: f64,
    sin_portadora: f64,
    ultimo_evento: f64,
}

/// Lo que un decodificador ha oído del mensaje SAME, en orden: el encabezado `ZCZC` lo abre y el
/// `NNNN` lo cierra. Cada decodificador lleva el suyo porque sus lecturas llegan a destiempo.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mensaje {
    /// Hay un encabezado al que todavía no le llega su cierre.
    abierto: bool,
    /// Se oyó un encabezado y, después, su cierre.
    entero: bool,
    /// Se oyó un cierre sin encabezado antes (el mensaje había empezado antes de la escucha).
    huerfano: bool,
}

impl Mensaje {
    pub fn anotar(&mut self, trama: &Trama) {
        match trama {
            Trama::Encabezado(_) => self.abierto = true,
            Trama::Fin if self.abierto => (self.abierto, self.entero) = (false, true),
            // Las repeticiones del cierre de un mensaje ya entero no son otro mensaje.
            Trama::Fin if !self.entero => self.huerfano = true,
            Trama::Fin => {}
        }
    }

    /// `si` solo si algún decodificador oyó el encabezado y después el cierre dentro del mismo
    /// boletín. El tono de atención no cuenta: dice «atención», no marca principio ni fin.
    pub fn completo(decodificadores: &[Mensaje]) -> &'static str {
        if decodificadores.iter().any(|m| m.entero) {
            "si"
        } else if decodificadores.iter().any(|m| m.abierto) {
            "sin-final"
        } else if decodificadores.iter().any(|m| m.huerfano) {
            "sin-inicio"
        } else {
            "no-aplica"
        }
    }
}

/// Una medición, para quien quiera irla mostrando.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lectura {
    /// Segundos de señal escuchados en esta llamada.
    pub segundos: f64,
    pub niveles: [f32; 7],
    /// Canal que se está demodulando.
    pub abierto: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resumen {
    pub segundos: f64,
    /// Lo más alto que llegó cada canal, en dB sobre el piso.
    pub maximos: [f32; 7],
    pub boletines: Vec<Cerrado>,
    /// Segundos que la escucha se alargó más allá de lo pedido para no cortar una emisión.
    pub alargada_s: f64,
}

impl Resumen {
    pub fn mas_fuerte(&self) -> (f64, f32) {
        let (i, db) = self.maximos.iter().copied().enumerate().fold((0, f32::MIN), |a, (i, v)| if v > a.1 { (i, v) } else { a });
        (CANALES_ALERTA_MHZ[i], db)
    }

    /// Los siete niveles en una línea.
    pub fn niveles(niveles: &[f32; 7]) -> String {
        CANALES_ALERTA_MHZ.iter().zip(niveles).map(|(m, db)| format!("{m:.3} {db:>+5.1}")).collect::<Vec<_>>().join(" | ")
    }
}

/// La escucha: mide, demodula, registra y encola. Vive mientras corre `dogma`; al soltarla se
/// detiene la cola de transcripción (y el whisper que esté corriendo).
pub struct Oyente {
    cfg: Alerta,
    capturas: PathBuf,
    registro: Option<Arc<Mutex<Registro>>>,
    tablero: Tablero,
    cola: Cola,
    /// multimon-ng no está o falló: ya se avisó y no se vuelve a intentar en esta sesión.
    sin_multimon: bool,
    sin_sitio_avisado: bool,
}

impl Oyente {
    /// `capturas` es la carpeta de datos (los WAV van en `capturas/alerta/`). Sin registro no se
    /// guarda audio ni se transcribe: solo se informa en vivo.
    pub fn nuevo(cfg: &Alerta, capturas: &Path, registro: Option<Arc<Mutex<Registro>>>, tablero: Tablero) -> Oyente {
        let cola = {
            let (registro, tablero) = (registro.clone(), tablero.clone());
            let modelo = Path::new(&cfg.modelo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Cola::nueva(cfg, move |novedad| {
                let anotar = |id: i64, estado: &str, texto: Option<&str>, nota: Option<&str>, segundos: Option<f64>| {
                    if let Some(reg) = &registro {
                        if let Err(e) = candado(reg).boletin_estado(id, estado, texto, nota, segundos, segundos.map(|_| modelo.as_str())) {
                            eprintln!("dogma: no se pudo anotar la transcripción del boletín {id}: {e:#}");
                        }
                    }
                    tablero.alerta_transcripcion(id, estado, texto, nota);
                };
                match novedad {
                    Novedad::Cola(n) => tablero.alerta_cola(n),
                    Novedad::Empieza(id) => anotar(id, "transcribiendo", None, None, None),
                    Novedad::Omitido(id) => anotar(id, "omitido", None, Some("la cola de transcripción estaba llena y este boletín no traía SAME ni tono; su audio se conserva"), None),
                    // Interrumpido porque dogma termina: se retoma al volver a arrancar.
                    Novedad::Termina(id, h) if h.estado.is_none() => anotar(id, "pendiente", None, None, None),
                    Novedad::Termina(id, h) => {
                        let estado = h.estado.unwrap_or("error");
                        anotar(id, estado, h.texto.as_deref(), h.nota.as_deref(), Some(h.segundos));
                        match (&h.texto, &h.nota) {
                            (Some(t), _) => println!("alerta: boletín {id} transcrito en {:.0} s: «{t}»", h.segundos),
                            (None, Some(n)) => eprintln!("dogma: boletín {id} sin texto ({estado}): {n}"),
                            _ => {}
                        }
                        if estado == "sin-whisper" {
                            tablero.alerta_aviso(h.nota.clone());
                        }
                    }
                }
            })
        };
        let oyente = Oyente { cfg: cfg.clone(), capturas: capturas.to_path_buf(), registro, tablero, cola, sin_multimon: cfg.multimon.trim().is_empty(), sin_sitio_avisado: false };
        oyente.retomar_pendientes();
        oyente
    }

    pub fn cola(&self) -> &Cola {
        &self.cola
    }

    /// Lo que quedó esperando transcripción de una corrida anterior vuelve a la cola.
    fn retomar_pendientes(&self) {
        let Some(reg) = &self.registro else { return };
        let pendientes = candado(reg).boletines_pendientes().unwrap_or_default();
        for (id, relativa, urgente) in pendientes {
            match self.ruta_segura(&relativa) {
                Some(wav) if wav.is_file() => self.cola.encolar(Trabajo { id, wav, urgente }),
                _ => {
                    let _ = candado(reg).boletin_estado(id, "sin-audio", None, Some("su audio ya no está en el disco"), None, None);
                }
            }
        }
    }

    /// La ruta en disco de un WAV de la base. Ni a la base se le cree: tiene que ser relativa,
    /// sin `..`, estar en la carpeta de alerta y terminar en `.wav`.
    fn ruta_segura(&self, relativa: &str) -> Option<PathBuf> {
        ruta_wav(&self.capturas, relativa)
    }

    /// Se queda en los canales de alerta `limite` segundos de señal (`None` = hasta que se
    /// encienda `parar`). `informe` recibe cada medición (diez por segundo).
    ///
    /// Si al vencer `limite` hay una portadora abierta, la escucha se alarga hasta que calle o
    /// hasta que ese boletín llegue a `max_boletin_s`: ahí se corta sin más (el receptor es uno
    /// solo y el barrido espera). En la prórroga no se abre ningún boletín nuevo.
    pub fn escuchar(
        &mut self,
        fuente: &mut dyn FuenteIq,
        limite: Option<f64>,
        continuo: bool,
        parar: &AtomicBool,
        posicion: &dyn Fn() -> Option<(f64, f64)>,
        informe: &mut dyn FnMut(&Lectura),
    ) -> Result<Resumen> {
        let tasa = fuente.tasa();
        let mut medidor = Medidor::nuevo(tasa)?;
        let mut muestras = vec![Complex32::default(); medidor.bloque(tasa)];
        let dt = muestras.len() as f64 / tasa;
        fuente.sintonizar(centro_hz())?;
        self.tablero.alerta_escucha(true, continuo, ahora());
        let fijo = self.cfg.canal_mhz.and_then(|m| CANALES_ALERTA_MHZ.iter().position(|c| (c - m).abs() < 0.001));
        let mut resumen = Resumen { segundos: 0.0, maximos: [f32::MIN; 7], boletines: Vec::new(), alargada_s: 0.0 };
        let mut abierto: Option<Abierto> = None;
        let resultado = (|| -> Result<()> {
            while !parar.load(Ordering::SeqCst) {
                let vencido = limite.is_some_and(|l| resumen.segundos >= l);
                if vencido && abierto.is_none() {
                    break;
                }
                fuente.leer(&mut muestras)?;
                resumen.segundos += dt;
                if vencido {
                    resumen.alargada_s += dt;
                }
                let niveles = medidor.medir(&muestras);
                for (m, n) in resumen.maximos.iter_mut().zip(&niveles) {
                    *m = m.max(*n);
                }
                if abierto.is_none() {
                    // El canal pedido, o el más fuerte de los siete; solo si trae portadora.
                    let canal = fijo.unwrap_or_else(|| (0..7).max_by(|a, b| niveles[*a].total_cmp(&niveles[*b])).unwrap_or(0));
                    if niveles[canal] >= self.cfg.umbral_db {
                        abierto = Some(self.abrir(canal, tasa));
                    }
                }
                if let Some(a) = abierto.as_mut() {
                    let presente = niveles[a.canal] >= self.cfg.umbral_db - HISTERESIS_DB;
                    self.oir(a, &muestras, niveles[a.canal], presente, dt);
                    // Una emisora continua se parte en tramos; nunca a media ráfaga SAME o tono,
                    // salvo en la prórroga de un turno, donde el tope es duro.
                    let tope = a.segundos >= self.cfg.max_boletin_s;
                    let largo = tope && (vencido || a.segundos - a.ultimo_evento > 5.0 || a.segundos >= 2.0 * self.cfg.max_boletin_s);
                    if a.sin_portadora >= COLA_SIN_PORTADORA_S || largo {
                        let cierre = if a.sin_portadora >= COLA_SIN_PORTADORA_S { "fin-portadora" } else { "tope" };
                        let cerrado = self.cerrar(abierto.take().expect("recién visto"), posicion(), cierre);
                        resumen.boletines.extend(cerrado);
                    }
                }
                let lectura = Lectura { segundos: resumen.segundos, niveles, abierto: abierto.as_ref().map(|a| a.canal) };
                self.tablero.alerta_niveles(ahora(), &niveles, lectura.abierto.map(|c| CANALES_ALERTA_MHZ[c]));
                informe(&lectura);
            }
            Ok(())
        })();
        // Lo que se alcanzó a oír se registra aunque el receptor haya fallado a media escucha
        // (o se pidió parar): la portadora seguía ahí, así que el boletín quedó trunco.
        if let Some(a) = abierto.take() {
            resumen.boletines.extend(self.cerrar(a, posicion(), "interrumpido"));
        }
        self.tablero.alerta_escucha(false, continuo, ahora());
        resultado.map(|()| resumen)
    }

    fn abrir(&mut self, canal: usize, tasa: f64) -> Abierto {
        let multimon = if self.sin_multimon {
            None
        } else {
            match Multimon::abrir(&self.cfg.multimon) {
                Ok(m) => Some(m),
                Err(e) => {
                    self.sin_multimon(format!("{e:#}"));
                    None
                }
            }
        };
        Abierto {
            canal,
            ts: ahora(),
            demod: Demodulador::nuevo(Modo::Nfm, tasa, CANALES_ALERTA_MHZ[canal] * 1e6 - centro_hz()),
            diezmador: Diezmador::nuevo(7_000.0, TASA_AUDIO as f64, (TASA_AUDIO / TASA_VOZ) as usize),
            pcm: Vec::new(),
            orillas: Vec::new(),
            bloque_previo: (0, 0),
            presente_antes: false,
            decodificador: same::Decodificador::nuevo(TASA_VOZ as f64),
            copias: Vec::new(),
            de_propio: false,
            de_multimon: false,
            mensaje: [Mensaje::default(); 2],
            fin_same: false,
            anunciado: None,
            tono: DetectorTono::nuevo(TASA_VOZ as f64),
            multimon,
            nivel_max: f32::MIN,
            segundos: 0.0,
            sin_portadora: 0.0,
            ultimo_evento: 0.0,
        }
    }

    fn sin_multimon(&mut self, motivo: String) {
        if !self.sin_multimon {
            self.sin_multimon = true;
            let aviso = format!("multimon-ng no corre ({motivo}): sigo solo con el decodificador SAME propio. Instálalo (sudo apt install multimon-ng) o deja vacío [alerta] multimon");
            eprintln!("dogma: {aviso}");
            self.tablero.alerta_aviso(Some(aviso));
        }
    }

    /// Un bloque de la portadora en curso: demodula y reparte el sonido.
    fn oir(&mut self, a: &mut Abierto, muestras: &[Complex32], nivel: f32, presente: bool, dt: f64) {
        a.segundos += dt;
        a.sin_portadora = if presente { 0.0 } else { a.sin_portadora + dt };
        a.nivel_max = a.nivel_max.max(nivel);
        // Sin portadora la FM solo da ruido fuerte: esos tramos van en silencio.
        let pcm = a.demod.procesar(muestras, VOLUMEN_MAX, !presente);
        let sonido: Vec<f32> = pcm.iter().map(|v| *v as f32 / 32768.0).collect();
        let mut voz = Vec::with_capacity(sonido.len() / 3 + 1);
        a.diezmador.procesar(&sonido, &mut voz);
        let bloque = (a.pcm.len(), a.pcm.len() + voz.len());
        a.pcm.extend(voz.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16));
        if presente != a.presente_antes {
            a.orillas.push(if presente { bloque } else { a.bloque_previo });
        }
        (a.bloque_previo, a.presente_antes) = (bloque, presente);
        a.tono.procesar(&voz);
        let mut tramas: Vec<(Trama, bool)> = a.decodificador.procesar(&voz).into_iter().map(|t| (t, true)).collect();
        if let Some(m) = a.multimon.as_mut() {
            m.escribir(&voz);
            tramas.extend(m.tramas().into_iter().map(|t| (t, false)));
        }
        self.anotar_tramas(a, tramas);
        if a.tono.racha.iter().any(|r| *r > 0.0) {
            a.ultimo_evento = a.segundos;
        }
    }

    fn anotar_tramas(&mut self, a: &mut Abierto, tramas: Vec<(Trama, bool)>) {
        if tramas.is_empty() {
            return;
        }
        a.ultimo_evento = a.segundos;
        for (trama, propio) in tramas {
            if propio {
                a.de_propio = true;
            } else {
                a.de_multimon = true;
            }
            a.mensaje[usize::from(!propio)].anotar(&trama);
            match trama {
                Trama::Fin => a.fin_same = true,
                // Venga de donde venga, a las copias solo entra ASCII imprimible.
                Trama::Encabezado(e) if a.copias.len() < 12 => a.copias.push(same::saneado(&e)),
                Trama::Encabezado(_) => {}
            }
        }
        // Se anuncia en cuanto hay una lectura que se sostiene, sin esperar al cierre.
        if let Some(s) = same::mejor(&a.copias).filter(|s| a.anunciado.as_deref() != Some(s.crudo.as_str())) {
            let mhz = CANALES_ALERTA_MHZ[a.canal];
            println!("alerta: {mhz:.3} MHz · {}", s.linea());
            self.tablero.alerta_same(ahora(), mhz, &s);
            a.anunciado = Some(s.crudo);
        }
    }

    /// Cierra el boletín: guarda el WAV si cabe, lo registra y lo manda a transcribir.
    /// `None` = fue un parpadeo sin nada dentro y no se registra.
    fn cerrar(&mut self, mut a: Abierto, posicion: Option<(f64, f64)>, cierre: &'static str) -> Option<Cerrado> {
        if let Some(m) = a.multimon.take() {
            let (tramas, codigo) = m.cerrar();
            self.anotar_tramas(&mut a, tramas.into_iter().map(|t| (t, false)).collect());
            // 127 = el intérprete no encontró el programa; otro código con el sonido completo
            // recién entregado tampoco es normal para un filtro.
            match codigo {
                Some(127) => self.sin_multimon("no está instalado".into()),
                Some(c) if c != 0 => self.sin_multimon(format!("salió con código {c}")),
                _ => {}
            }
        }
        let mhz = CANALES_ALERTA_MHZ[a.canal];
        // El tramo final sin portadora (la espera para darla por terminada) no es parte del boletín.
        let sobra = (a.sin_portadora * TASA_VOZ as f64) as usize;
        a.pcm.truncate(a.pcm.len().saturating_sub(sobra));
        let segundos = a.pcm.len() as f64 / TASA_VOZ as f64;
        let same = same::mejor(&a.copias);
        let same_crudo = same.as_ref().map(|s| s.crudo.clone()).or_else(|| a.copias.first().cloned());
        let tono = a.tono.tono();
        if segundos < 1.0 && same_crudo.is_none() && tono.is_none() {
            return None;
        }
        let urgente = same_crudo.is_some() || tono.is_some();
        // Las orillas de la portadora no cuentan como sonido: su golpe de ruido haría pasar por
        // voz a una portadora muda. En el audio limpio, además, van en silencio.
        let mut sin_orillas = a.pcm.clone();
        for (desde, hasta) in &a.orillas {
            let n = sin_orillas.len();
            sin_orillas[(*desde).min(n)..(*hasta).min(n)].fill(0);
        }
        let potencia = if a.pcm.is_empty() { 0.0 } else { sin_orillas.iter().map(|v| (*v as f64 / 32768.0).powi(2)).sum::<f64>() / a.pcm.len() as f64 };
        let mut c = Cerrado {
            id: None,
            mhz,
            segundos,
            nivel_db: a.nivel_max,
            same,
            same_crudo,
            fin_same: a.fin_same,
            tono: tono.map(|t| t.0.to_string()),
            estado: "sin-audio".into(),
            nota: None,
            wav: None,
            completo: Mensaje::completo(&a.mensaje),
            cierre,
            limpio: false,
        };
        let Some(reg) = self.registro.clone() else {
            c.nota = Some("se corre sin registro: no se guarda audio ni se transcribe".into());
            self.publicar(&c, a.ts, None);
            return Some(c);
        };
        // Lo que se guarda y se transcribe va limpio; una portadora muda no tiene voz que limpiar
        // (y normalizarla solo subiría el soplido).
        let limpiar = self.cfg.limpiar && potencia >= POTENCIA_MUDA;
        let crudo = if limpiar { wav_a(TASA_VOZ, &crate::voz::limpiar(&sin_orillas, TASA_VOZ as f64, &self.cfg)) } else { wav_a(TASA_VOZ, &a.pcm) };
        let relativa = format!("{CARPETA}/{}", nombre_wav(a.ts, mhz));
        match self.guardar(&reg, &relativa, &crudo) {
            Ok(()) => {
                c.wav = Some(relativa.clone());
                c.limpio = limpiar;
                // Qué se hace con la voz: lo muy corto o sin modulación no vale una transcripción.
                (c.estado, c.nota) = if segundos < self.cfg.min_voz_s {
                    ("corto".into(), Some(format!("duró menos de {:.0} s: no se transcribe", self.cfg.min_voz_s)))
                } else if potencia < POTENCIA_MUDA {
                    ("silencio".into(), Some("portadora sin sonido: no hay voz que transcribir".into()))
                } else {
                    ("pendiente".into(), None)
                };
            }
            Err(motivo) => c.nota = Some(motivo),
        }
        let fila = Boletin {
            ts: a.ts,
            frecuencia_hz: mhz * 1e6,
            nivel_db: a.nivel_max as f64,
            segundos,
            same_crudo: c.same_crudo.clone(),
            same: c.same.clone(),
            fin_same: c.fin_same,
            decodificador: match (a.de_propio, a.de_multimon) {
                (true, true) => Some("ambos".into()),
                (true, false) => Some("propio".into()),
                (false, true) => Some("multimon".into()),
                _ => None,
            },
            tono: c.tono.clone(),
            tono_s: tono.map_or(0.0, |t| t.1),
            wav: c.wav.clone(),
            bytes: if c.wav.is_some() { crudo.len() as i64 } else { 0 },
            estado: c.estado.clone(),
            nota: c.nota.clone(),
        };
        let como_acabo = Cierre { completo: Some(c.completo.into()), cierre: Some(c.cierre.into()), limpio: c.wav.as_ref().map(|_| c.limpio) };
        let (alta, total) = {
            let mut reg = candado(&reg);
            (reg.boletin_cerrado(&fila, &como_acabo, posicion), reg.total_boletines().ok())
        };
        match alta {
            Ok(id) => {
                c.id = Some(id);
                self.publicar(&c, a.ts, total);
                if c.estado == "pendiente" {
                    self.cola.encolar(Trabajo { id, wav: self.capturas.join(&relativa), urgente });
                }
            }
            Err(e) => {
                eprintln!("dogma: SIN REGISTRO del boletín de {mhz:.3} MHz: {e:#}. Libera espacio o revisa la base");
                // Sin fila nadie sabría de ese archivo: no se deja suelto.
                if c.wav.take().is_some() {
                    let _ = std::fs::remove_file(self.capturas.join(&relativa));
                }
                c.estado = "sin-audio".into();
                self.publicar(&c, a.ts, None);
            }
        }
        Some(c)
    }

    fn publicar(&self, c: &Cerrado, ts: i64, en_base: Option<i64>) {
        println!("alerta: {}", c.linea());
        self.tablero.alerta_boletin(
            BoletinVisto {
                id: c.id,
                ts,
                mhz: c.mhz,
                segundos: c.segundos,
                nivel_db: c.nivel_db as f64,
                same: c.same_crudo.clone(),
                tono: c.tono.clone(),
                estado: c.estado.clone(),
                texto: None,
                nota: c.nota.clone(),
                con_audio: c.wav.is_some(),
                completo: Some(c.completo.into()),
            },
            en_base,
        );
        if c.tono.is_some() || c.same_crudo.is_some() {
            self.tablero.avisos(ts, &[format!("ALERTA: {}", c.linea())]);
        }
    }

    /// Escribe el WAV respetando el tope. `Err` trae el motivo, listo para la nota del boletín.
    fn guardar(&mut self, reg: &Arc<Mutex<Registro>>, relativa: &str, crudo: &[u8]) -> std::result::Result<(), String> {
        let tope = (self.cfg.max_mb * 1e6) as i64;
        let lleno = |extra: &str| format!("no se guardó el audio: los WAV de alerta llegaron al tope de {:.0} MB{extra}. Sube [alerta] max_mb o borra audios viejos de la carpeta {CARPETA}", self.cfg.max_mb);
        let mut usados = candado(reg).bytes_boletines().map_err(|e| format!("no se pudo leer cuánto ocupan los audios: {e:#}"))?;
        if usados + crudo.len() as i64 > tope {
            // Se hace sitio con lo rutinario más viejo; lo que trae SAME o tono no se toca.
            let viejos = candado(reg).boletines_descartables(MAX_BORRADOS).unwrap_or_default();
            for (id, ruta, bytes) in viejos {
                if usados + crudo.len() as i64 <= tope {
                    break;
                }
                let Some(archivo) = self.ruta_segura(&ruta) else { continue };
                match std::fs::remove_file(&archivo) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => continue,
                }
                if candado(reg).boletin_sin_audio(id).is_ok() {
                    usados -= bytes;
                }
            }
        }
        if usados + crudo.len() as i64 > tope {
            let motivo = lleno(" y lo que queda trae SAME o tono de atención");
            if !self.sin_sitio_avisado {
                self.sin_sitio_avisado = true;
                eprintln!("dogma: {motivo}");
                self.tablero.alerta_aviso(Some(motivo.clone()));
            }
            return Err(motivo);
        }
        let ruta = self.capturas.join(relativa);
        let escrito = ruta.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&ruta, crudo));
        escrito.map_err(|e| {
            let _ = std::fs::remove_file(&ruta);
            format!("no se pudo escribir el audio en {} ({e}). Revisa permisos y espacio en disco", ruta.display())
        })
    }
}

/// `2026-11-29/213045Z-162400.wav`
fn nombre_wav(ts: i64, mhz: f64) -> String {
    let iso = crate::captura::iso(ts);
    format!("{}/{}Z-{:.0}.wav", &iso[..10], iso[11..19].replace(':', ""), mhz * 1e3)
}

/// La ruta en disco de un WAV de alerta a partir de la que guarda la base: relativa, sin `..`,
/// dentro de `alerta/` y terminada en `.wav`. `None` si no cumple.
pub fn ruta_wav(capturas: &Path, relativa: &str) -> Option<PathBuf> {
    let rel = Path::new(relativa);
    let normal = rel.components().all(|c| matches!(c, Component::Normal(_)));
    (normal && rel.starts_with(CARPETA) && relativa.ends_with(".wav")).then(|| capturas.join(rel))
}
