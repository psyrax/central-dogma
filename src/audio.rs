//! Audio de la señal fija: de IQ a sonido (FM ancha, FM angosta, AM) y su salida.
//! Etapa 2 de «seguir» (SPEC-seguir.md). Apagado de fábrica; se enciende con una tecla.
//! No graba: el sonido va a un comando reproductor (o, a pedido, a un WAV de prueba).

use crate::catalogo::Senal;
use anyhow::{bail, Context, Result};
use num_complex::{Complex32, Complex64};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// Tasa del sonido que sale, mono de 16 bits.
pub const TASA_AUDIO: u32 = 48_000;
pub const VOLUMEN_MAX: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modo {
    /// FM de radiodifusión (desviación de 75 kHz).
    Wfm,
    /// FM angosta de voz (desviación de 5 kHz).
    Nfm,
    Am,
}

impl Modo {
    /// Cómo oír una señal. `None` = no es sonido (digital). Si el catálogo no dice la modulación
    /// se deduce: banda aérea en AM, lo ancho en FM ancha y el resto en FM angosta.
    pub fn de(s: &Senal) -> Option<Modo> {
        match s.modulacion.to_lowercase().as_str() {
            "wfm" => Some(Modo::Wfm),
            "nfm" | "fm" => Some(Modo::Nfm),
            "am" => Some(Modo::Am),
            "digital" => None,
            _ if (108.0..137.0).contains(&s.mhz) => Some(Modo::Am),
            _ if s.ancho_khz >= 100.0 => Some(Modo::Wfm),
            _ => Some(Modo::Nfm),
        }
    }

    pub fn rotulo(self) -> &'static str {
        match self {
            Modo::Wfm => "FM ANCHA",
            Modo::Nfm => "FM ANGOSTA",
            Modo::Am => "AM",
        }
    }
}

/// Pasabajos de seno cardinal con ventana de Hamming, ganancia 1 en continua.
fn pasabajos(corte_hz: f64, tasa_hz: f64, n: usize) -> Vec<f32> {
    let fc = corte_hz / tasa_hz;
    let m = (n - 1) as f64;
    let mut h: Vec<f64> = (0..n)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let seno = if x == 0.0 { 2.0 * fc } else { (std::f64::consts::TAU * fc * x).sin() / (std::f64::consts::PI * x) };
            seno * (0.54 - 0.46 * (std::f64::consts::TAU * i as f64 / m).cos())
        })
        .collect();
    let suma: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= suma);
    h.into_iter().map(|v| v as f32).collect()
}

/// Filtro pasabajos que además reduce la tasa. Guarda lo que le falta entre una llamada y otra.
pub(crate) struct Diezmador<T> {
    coef: Vec<f32>,
    factor: usize,
    cola: Vec<T>,
}

impl<T: Copy + Default + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>> Diezmador<T> {
    pub(crate) fn nuevo(corte_hz: f64, tasa_hz: f64, factor: usize) -> Self {
        let factor = factor.max(1);
        Diezmador { coef: pasabajos(corte_hz, tasa_hz, 8 * factor + 1), factor, cola: Vec::new() }
    }

    pub(crate) fn procesar(&mut self, entrada: &[T], salida: &mut Vec<T>) {
        self.cola.extend_from_slice(entrada);
        let n = self.coef.len();
        let mut i = 0;
        while i + n <= self.cola.len() {
            let mut y = T::default();
            for (x, c) in self.cola[i..i + n].iter().zip(&self.coef) {
                y = y + *x * *c;
            }
            salida.push(y);
            i += self.factor;
        }
        self.cola.drain(..i.min(self.cola.len()));
    }
}

/// De IQ a muestras de sonido. Conserva su estado: se le pasan bloques seguidos.
pub struct Demodulador {
    modo: Modo,
    /// Giro por muestra que lleva la señal al centro.
    paso: Complex64,
    fasor: Complex64,
    primero: Diezmador<Complex32>,
    /// Segunda reducción, antes de demodular (FM angosta y AM).
    canal: Option<Diezmador<Complex32>>,
    /// Segunda reducción, ya en sonido (FM ancha).
    sonido: Option<Diezmador<f32>>,
    anterior: Complex32,
    /// De radianes por muestra a ±1 con la desviación máxima.
    escala_fm: f32,
    /// Coeficiente del pasabajos de un polo tras el discriminador (deénfasis).
    alfa: f32,
    suave: f32,
    /// Nivel medio de la portadora (AM).
    media: f32,
    /// Tasa a la que queda el sonido antes de llevarlo a 48 kHz, y posición del remuestreo.
    tasa_sonido: f64,
    pos: f64,
    ultima: f32,
    iq: Vec<Complex32>,
    banda: Vec<Complex32>,
    tmp: Vec<f32>,
    son: Vec<f32>,
    /// Tasa a la que se demodula (la de la señal compuesta en FM ancha).
    tasa_demod: f64,
    /// La señal compuesta tal como sale del discriminador (radianes por muestra, antes del
    /// deénfasis), si se pidió con `con_mpx`: de ahí se lee el RDS sin otra captura.
    mpx: Option<Vec<f32>>,
}

impl Demodulador {
    /// `desfase_hz`: dónde está la señal respecto al centro del receptor.
    pub fn nuevo(modo: Modo, tasa_hz: f64, desfase_hz: f64) -> Self {
        let f1 = ((tasa_hz / 256_000.0).round() as usize).max(1);
        let tasa1 = tasa_hz / f1 as f64;
        let primero = Diezmador::nuevo(100_000.0f64.min(tasa1 * 0.45), tasa_hz, f1);
        let (canal, sonido, tasa_demod, tasa_sonido, desviacion, tau) = match modo {
            Modo::Wfm => {
                let f2 = ((tasa1 / TASA_AUDIO as f64).round() as usize).max(1);
                (None, Some(Diezmador::nuevo(15_000.0, tasa1, f2)), tasa1, tasa1 / f2 as f64, 75_000.0, 75e-6)
            }
            Modo::Nfm | Modo::Am => {
                let f2 = ((tasa1 / 32_000.0).round() as usize).max(1);
                let corte = if modo == Modo::Nfm { 8_000.0 } else { 5_000.0 };
                (Some(Diezmador::nuevo(corte, tasa1, f2)), None, tasa1 / f2 as f64, tasa1 / f2 as f64, 5_000.0, 50e-6)
            }
        };
        let giro = -std::f64::consts::TAU * desfase_hz / tasa_hz;
        Demodulador {
            modo,
            paso: Complex64::new(giro.cos(), giro.sin()),
            fasor: Complex64::new(1.0, 0.0),
            primero,
            canal,
            sonido,
            anterior: Complex32::new(1.0, 0.0),
            escala_fm: (tasa_demod / (std::f64::consts::TAU * desviacion)) as f32,
            alfa: (1.0 - (-1.0 / (tau * tasa_demod)).exp()) as f32,
            suave: 0.0,
            media: 0.0,
            tasa_sonido,
            pos: 0.0,
            ultima: 0.0,
            iq: Vec::new(),
            banda: Vec::new(),
            tmp: Vec::new(),
            son: Vec::new(),
            tasa_demod,
            mpx: None,
        }
    }

    /// Guarda además la señal compuesta para leer el RDS (solo en FM ancha; en lo demás no hace nada).
    pub fn con_mpx(mut self) -> Self {
        if self.modo == Modo::Wfm {
            self.mpx = Some(Vec::new());
        }
        self
    }

    /// Tasa de la señal compuesta que entrega `tomar_mpx`.
    pub fn tasa_mpx(&self) -> f64 {
        self.tasa_demod
    }

    /// La señal compuesta juntada desde la última vez (vacía si no se pidió con `con_mpx`).
    pub fn tomar_mpx(&mut self) -> Vec<f32> {
        self.mpx.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Demodula un bloque. `volumen` de 0 a 10. Con `silencio` salen ceros (se conserva el ritmo
    /// para que el reproductor no se quede sin datos).
    pub fn procesar(&mut self, muestras: &[Complex32], volumen: u8, silencio: bool) -> Vec<i16> {
        self.procesar_con_pleno(muestras, volumen, silencio, None)
    }

    /// Como `procesar`, y además deja en `pleno` el mismo sonido a todo volumen (para los oyentes
    /// remotos, que ponen el suyo). El que devuelve es idéntico al de `procesar`: el sonido del
    /// deck no cambia porque alguien escuche desde fuera.
    pub fn procesar_con_pleno(&mut self, muestras: &[Complex32], volumen: u8, silencio: bool, mut pleno: Option<&mut Vec<i16>>) -> Vec<i16> {
        // 1. Centrar la señal.
        self.iq.clear();
        for m in muestras {
            self.iq.push(*m * Complex32::new(self.fasor.re as f32, self.fasor.im as f32));
            self.fasor *= self.paso;
        }
        self.fasor /= self.fasor.norm(); // el giro acumulado no debe crecer ni encogerse

        // 2. Reducir a ~256 kHz y, para voz, otra vez al ancho del canal.
        self.banda.clear();
        self.primero.procesar(&self.iq, &mut self.banda);
        if let Some(canal) = &mut self.canal {
            std::mem::swap(&mut self.iq, &mut self.banda);
            self.banda.clear();
            canal.procesar(&self.iq, &mut self.banda);
        }

        // 3. Demodular.
        self.tmp.clear();
        match self.modo {
            Modo::Wfm | Modo::Nfm => {
                for m in &self.banda {
                    let giro = (*m * self.anterior.conj()).arg();
                    self.anterior = *m;
                    if let Some(mpx) = &mut self.mpx {
                        mpx.push(giro);
                    }
                    self.suave += self.alfa * (giro * self.escala_fm - self.suave);
                    self.tmp.push(self.suave);
                }
            }
            Modo::Am => {
                for m in &self.banda {
                    let nivel = m.norm();
                    // La portadora es la media lenta; lo que se oye es cuánto se aparta de ella.
                    self.media += 0.0005 * (nivel - self.media);
                    self.tmp.push(if self.media > 1e-9 { (nivel - self.media) / self.media } else { 0.0 });
                }
            }
        }
        self.son.clear();
        match &mut self.sonido {
            Some(d) => d.procesar(&self.tmp, &mut self.son),
            None => std::mem::swap(&mut self.son, &mut self.tmp),
        }

        // 4. Llevar a 48 kHz interpolando entre muestras vecinas.
        let avance = self.tasa_sonido / TASA_AUDIO as f64;
        let ganancia = if silencio { 0.0 } else { 0.8 * volumen.min(VOLUMEN_MAX) as f32 / VOLUMEN_MAX as f32 };
        let ganancia_plena = if silencio { 0.0 } else { 0.8 };
        let mut pcm = Vec::with_capacity((self.son.len() as f64 / avance) as usize + 2);
        if let Some(p) = pleno.as_deref_mut() {
            p.clear();
        }
        for &actual in &self.son {
            while self.pos < 1.0 {
                let v = self.ultima + (actual - self.ultima) * self.pos as f32;
                pcm.push((v * ganancia).clamp(-1.0, 1.0).mul_add(32767.0, 0.0) as i16);
                if let Some(p) = pleno.as_deref_mut() {
                    p.push((v * ganancia_plena).clamp(-1.0, 1.0).mul_add(32767.0, 0.0) as i16);
                }
                self.pos += avance;
            }
            self.pos -= 1.0;
            self.ultima = actual;
        }
        pcm
    }
}

/// A dónde va el sonido.
#[derive(Debug, Clone, PartialEq)]
pub enum Destino {
    /// Un comando que reproduce PCM crudo (16 bits, mono, 48 kHz) de su entrada estándar.
    Comando(String),
    /// Un archivo WAV, para comprobar sin oír.
    Wav(PathBuf),
}

pub enum Salida {
    Comando { hijo: Child, entrada: Option<ChildStdin>, comando: String },
    Wav { archivo: std::fs::File, ruta: PathBuf, bytes: u32 },
}

impl Salida {
    pub fn abrir(destino: &Destino) -> Result<Salida> {
        match destino {
            Destino::Comando(c) => {
                if c.trim().is_empty() {
                    bail!("no hay comando de audio: pon uno en [audio] comando de bandas.toml");
                }
                // `exec` para que al cerrar se termine el reproductor y no un intérprete intermedio.
                let mut hijo = Command::new("sh")
                    .arg("-c")
                    .arg(format!("exec {c}"))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| format!("no se pudo lanzar el comando de audio «{c}»"))?;
                let entrada = hijo.stdin.take();
                Ok(Salida::Comando { hijo, entrada, comando: c.clone() })
            }
            Destino::Wav(ruta) => {
                let mut archivo = std::fs::File::create(ruta).with_context(|| format!("no se pudo crear {}", ruta.display()))?;
                archivo.write_all(&cabecera_wav(0))?;
                Ok(Salida::Wav { archivo, ruta: ruta.clone(), bytes: 0 })
            }
        }
    }

    pub fn escribir(&mut self, pcm: &[i16]) -> Result<()> {
        let crudo: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        match self {
            Salida::Comando { entrada, comando, .. } => entrada.as_mut().context("la salida de audio ya se cerró")?.write_all(&crudo).with_context(|| {
                format!("el comando de audio «{comando}» dejó de aceptar sonido (¿no hay salida de audio?). Elige otra salida en AJUSTES (tecla C) o pruébalo a mano")
            }),
            Salida::Wav { archivo, ruta, bytes } => {
                archivo.write_all(&crudo).with_context(|| format!("no se pudo escribir {} (¿disco lleno?)", ruta.display()))?;
                *bytes = bytes.saturating_add(crudo.len() as u32);
                Ok(())
            }
        }
    }
}

impl Salida {
    /// Cierra y espera a que el reproductor acabe lo que tenía pendiente. Dice si falló.
    /// Después de esto ya no se puede escribir.
    pub fn terminar(&mut self) -> Result<()> {
        match self {
            Salida::Comando { hijo, entrada, comando } => {
                drop(entrada.take());
                let t0 = std::time::Instant::now();
                loop {
                    match hijo.try_wait()? {
                        Some(estado) if estado.success() => return Ok(()),
                        Some(estado) => bail!("el reproductor salió con error ({estado}). Pruébalo a mano: {comando}"),
                        None if t0.elapsed() > std::time::Duration::from_secs(5) => {
                            let _ = hijo.kill();
                            bail!("el reproductor no terminó en 5 s y se cerró. Pruébalo a mano: {comando}");
                        }
                        None => std::thread::sleep(std::time::Duration::from_millis(50)),
                    }
                }
            }
            Salida::Wav { .. } => Ok(()),
        }
    }
}

impl Drop for Salida {
    fn drop(&mut self) {
        match self {
            Salida::Comando { hijo, entrada, .. } => {
                drop(entrada.take());
                let _ = hijo.kill();
                let _ = hijo.wait();
            }
            Salida::Wav { archivo, bytes, .. } => {
                // Ya con el tamaño real en la cabecera.
                if archivo.seek(SeekFrom::Start(0)).is_ok() {
                    let _ = archivo.write_all(&cabecera_wav(*bytes));
                }
            }
        }
    }
}

/// Cabecera de un WAV mono de 16 bits a `TASA_AUDIO` con `bytes` de sonido.
pub fn cabecera_wav(bytes: u32) -> Vec<u8> {
    cabecera_wav_a(TASA_AUDIO, bytes)
}

/// Un WAV completo, mono de 16 bits, a la tasa que se diga.
pub fn wav_a(tasa: u32, pcm: &[i16]) -> Vec<u8> {
    let mut salida = cabecera_wav_a(tasa, (pcm.len() * 2) as u32);
    salida.reserve(pcm.len() * 2);
    pcm.iter().for_each(|v| salida.extend_from_slice(&v.to_le_bytes()));
    salida
}

/// Cabecera de un WAV mono de 16 bits a `tasa` muestras por segundo.
pub fn cabecera_wav_a(tasa: u32, bytes: u32) -> Vec<u8> {
    let mut c = Vec::with_capacity(44);
    c.extend_from_slice(b"RIFF");
    c.extend_from_slice(&(36 + bytes).to_le_bytes());
    c.extend_from_slice(b"WAVEfmt ");
    c.extend_from_slice(&16u32.to_le_bytes());
    c.extend_from_slice(&1u16.to_le_bytes()); // PCM
    c.extend_from_slice(&1u16.to_le_bytes()); // mono
    c.extend_from_slice(&tasa.to_le_bytes());
    c.extend_from_slice(&(tasa * 2).to_le_bytes());
    c.extend_from_slice(&2u16.to_le_bytes());
    c.extend_from_slice(&16u16.to_le_bytes());
    c.extend_from_slice(b"data");
    c.extend_from_slice(&bytes.to_le_bytes());
    c
}

/// Lee un WAV mono de 16 bits cualquiera (con los trozos que traiga): su tasa y sus muestras.
pub fn leer_wav_mono(ruta: &Path) -> Result<(u32, Vec<i16>)> {
    let crudo = std::fs::read(ruta).with_context(|| format!("no se pudo leer {}", ruta.display()))?;
    let pista = "Conviértelo con: ffmpeg -i entrada -ar 16000 -ac 1 -c:a pcm_s16le salida.wav";
    if crudo.len() < 12 || &crudo[..4] != b"RIFF" || &crudo[8..12] != b"WAVE" {
        bail!("{} no es un WAV. {pista}", ruta.display());
    }
    let (mut i, mut tasa) = (12, None);
    while i + 8 <= crudo.len() {
        let largo = u32::from_le_bytes(crudo[i + 4..i + 8].try_into().unwrap()) as usize;
        let cuerpo = &crudo[i + 8..(i + 8).saturating_add(largo).min(crudo.len())];
        match &crudo[i..i + 4] {
            b"fmt " if cuerpo.len() >= 16 => {
                let campo = |a: usize| u16::from_le_bytes([cuerpo[a], cuerpo[a + 1]]);
                if campo(0) != 1 || campo(2) != 1 || campo(14) != 16 {
                    bail!("{} debe ser PCM de 16 bits, mono. {pista}", ruta.display());
                }
                tasa = Some(u32::from_le_bytes(cuerpo[4..8].try_into().unwrap()));
            }
            b"data" => {
                let Some(tasa) = tasa.filter(|t| *t >= 8000) else { bail!("{} no dice su formato o su tasa es menor a 8 kHz. {pista}", ruta.display()) };
                return Ok((tasa, cuerpo.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect()));
            }
            _ => {}
        }
        i = i.saturating_add(8).saturating_add(largo).saturating_add(largo % 2);
    }
    bail!("{} no trae sonido. {pista}", ruta.display())
}

/// Lee las muestras de un WAV escrito por `Salida` (para las pruebas).
pub fn leer_wav(ruta: &Path) -> Result<Vec<i16>> {
    let crudo = std::fs::read(ruta)?;
    if crudo.len() < 44 || &crudo[..4] != b"RIFF" {
        bail!("{} no es un WAV", ruta.display());
    }
    let n = u32::from_le_bytes(crudo[40..44].try_into().unwrap()) as usize;
    Ok(crudo[44..(44 + n).min(crudo.len())].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect())
}
