//! Limpieza de la voz de un boletín de alerta antes de guardarla y transcribirla
//! (SPEC-alerta.md, «Que se oiga completo y limpio»).
//!
//! Se aplica al boletín ya cerrado, entero y de una vez: así el perfil del ruido sale de toda la
//! grabación y el costo es de milisegundos por minuto de audio. La cadena, en orden:
//!
//! 1. **Deénfasis** de FM angosta: un polo (530 µs = esquina en 300 Hz). El ruido de la FM crece
//!    con la frecuencia; el transmisor sube los agudos de la voz y aquí se bajan junto con él.
//! 2. **Paso de banda de voz**: Butterworth de cuarto orden en cada orilla (300 y 3400 Hz).
//! 3. **Reducción de ruido** espectral suave: lo que queda al nivel del ruido se baja, como
//!    mucho, `reduccion_db`; nunca se borra del todo, que es lo que suena «bajo el agua».
//! 4. **Volumen**: el pico de la voz se lleva a `pico_dbfs`, sin subir más de `ganancia_max_db`.
//!
//! Nada de esto toca el sonido que reciben el decodificador SAME y el detector de tono.

use crate::bandas::Alerta;
use num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

/// Ventana del análisis espectral (32 ms a 16 kHz) y su avance (75 % de traslape).
const N: usize = 512;
const SALTO: usize = N / 4;
/// Cuántas veces el ruido estimado se le resta a cada banda: con 2, lo que es solo ruido cae
/// parejo al piso (sin gorjeos) y la voz que rebasa al ruido por 10 dB pierde menos de 1 dB.
const SOBRA: f32 = 2.0;
/// El percentil 10 de la potencia de un ruido estable es 0.105 veces su media.
const PERCENTIL_RUIDO: f32 = 10.0;
const PERCENTIL_A_MEDIA: f32 = 0.105;
/// Con menos ventanas que estas no hay de dónde estimar el ruido (unos 2 s).
const MIN_VENTANAS: usize = 60;
/// Factores de calidad de las dos secciones de un Butterworth de cuarto orden.
const Q_BUTTERWORTH: [f64; 2] = [0.541_196_1, 1.306_563];

/// Sección de segundo orden (forma directa II traspuesta).
struct Bicuad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Bicuad {
    fn nuevo(hz: f64, tasa: f64, q: f64, altos: bool) -> Bicuad {
        let w = TAU * hz / tasa;
        let (alfa, c) = (w.sin() / (2.0 * q), w.cos());
        let a0 = 1.0 + alfa;
        let b = if altos { [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0] } else { [(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0] };
        Bicuad { b: b.map(|v| v / a0), a: [-2.0 * c / a0, (1.0 - alfa) / a0], z: [0.0; 2] }
    }

    fn paso(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Deénfasis: pasabajos de un polo con constante de tiempo `tau_us`, con ganancia 1 en 1 kHz
/// para que el volumen de la voz no dependa de la constante elegida.
pub fn deenfasis(x: &mut [f32], tau_us: f64, tasa: f64) {
    if tau_us <= 0.0 {
        return;
    }
    let tau = tau_us * 1e-6;
    let alfa = 1.0 - (-1.0 / (tau * tasa)).exp();
    let en_1k = (1.0 + (TAU * 1000.0 * tau).powi(2)).sqrt();
    let mut y = 0.0f64;
    for v in x.iter_mut() {
        y += alfa * (*v as f64 - y);
        *v = (y * en_1k) as f32;
    }
}

/// El inverso exacto de `deenfasis`: lo que hace el transmisor. Sirve para fabricar señales de
/// prueba como las del aire; no transmite nada.
pub fn preenfasis(x: &mut [f32], tau_us: f64, tasa: f64) {
    if tau_us <= 0.0 {
        return;
    }
    let tau = tau_us * 1e-6;
    let a = (-1.0 / (tau * tasa)).exp();
    let en_1k = (1.0 + (TAU * 1000.0 * tau).powi(2)).sqrt();
    let mut antes = 0.0f64;
    for v in x.iter_mut() {
        let actual = *v as f64;
        *v = ((actual - a * antes) / ((1.0 - a) * en_1k)) as f32;
        antes = actual;
    }
}

/// Paso de banda de voz. `min_hz = 0` quita el pasaaltos; `max_hz` en la mitad de la tasa o
/// más, el pasabajos.
pub fn pasabanda(x: &mut [f32], min_hz: f64, max_hz: f64, tasa: f64) {
    let mut secciones = Vec::new();
    if min_hz > 0.0 {
        secciones.extend(Q_BUTTERWORTH.map(|q| Bicuad::nuevo(min_hz, tasa, q, true)));
    }
    if max_hz < tasa / 2.0 {
        secciones.extend(Q_BUTTERWORTH.map(|q| Bicuad::nuevo(max_hz, tasa, q, false)));
    }
    for v in x.iter_mut() {
        *v = secciones.iter_mut().fold(*v as f64, |s, f| f.paso(s)) as f32;
    }
}

/// Reducción de ruido espectral suave. El ruido de cada banda se estima con el percentil bajo
/// de su potencia a lo largo de todo el boletín (los huecos entre palabras lo dejan ver aunque
/// la emisora no calle nunca); después cada banda de cada ventana se baja según cuánto rebasa a
/// ese ruido, con un piso de `reduccion_db`. Con muy poco audio no se hace nada.
pub fn reducir_ruido(x: &[f32], reduccion_db: f32) -> Vec<f32> {
    if reduccion_db <= 0.0 || x.len() < N * MIN_VENTANAS {
        return x.to_vec();
    }
    let mut planes = FftPlanner::<f32>::new();
    let (ida, vuelta) = (planes.plan_fft_forward(N), planes.plan_fft_inverse(N));
    let ventana: Vec<f32> = (0..N).map(|i| ((0.5 - 0.5 * (TAU * i as f64 / N as f64).cos()).sqrt()) as f32).collect();
    let bandas = N / 2 + 1;
    let mut buf = vec![Complex32::default(); N];

    // 1. Perfil del ruido, con ventanas sin traslape. Los tramos en cero (sin portadora) no cuentan.
    let mut potencias: Vec<Vec<f32>> = vec![Vec::with_capacity(x.len() / N); bandas];
    for trozo in x.chunks_exact(N) {
        if trozo.iter().map(|v| v * v).sum::<f32>() < 1e-9 * N as f32 {
            continue;
        }
        for (b, (v, w)) in buf.iter_mut().zip(trozo.iter().zip(&ventana)) {
            *b = Complex32::new(v * w, 0.0);
        }
        ida.process(&mut buf);
        for (lista, b) in potencias.iter_mut().zip(&buf) {
            lista.push(b.norm_sqr());
        }
    }
    if potencias[0].len() < MIN_VENTANAS {
        return x.to_vec();
    }
    let crudo: Vec<f32> = potencias.iter().map(|p| crate::dsp::percentil(p, PERCENTIL_RUIDO) / PERCENTIL_A_MEDIA).collect();
    // Promedio de cinco bandas vecinas: el ruido cambia despacio con la frecuencia.
    let ruido: Vec<f32> = (0..bandas)
        .map(|k| {
            let vecinas = &crudo[k.saturating_sub(2)..(k + 3).min(bandas)];
            (vecinas.iter().sum::<f32>() / vecinas.len() as f32).max(1e-12)
        })
        .collect();

    // 2. Ganancia por banda y ventana, y de vuelta al sonido sumando las ventanas traslapadas.
    let piso = 10f32.powf(-reduccion_db / 20.0);
    let mut salida = vec![0.0f32; x.len() + 2 * N];
    let mut entrada = vec![0.0f32; x.len() + 2 * N];
    entrada[N..N + x.len()].copy_from_slice(x);
    let (mut lenta, mut previa) = (ruido.clone(), vec![piso; bandas]);
    let mut potencia = vec![0.0f32; bandas];
    let mut pos = 0;
    while pos + N <= entrada.len() {
        for (b, (v, w)) in buf.iter_mut().zip(entrada[pos..pos + N].iter().zip(&ventana)) {
            *b = Complex32::new(v * w, 0.0);
        }
        ida.process(&mut buf);
        for (p, b) in potencia.iter_mut().zip(&buf) {
            *p = b.norm_sqr();
        }
        for k in 0..bandas {
            // Potencia suavizada entre bandas vecinas y con la ventana anterior: una ráfaga
            // suelta de ruido no abre la compuerta, que es lo que produce los gorjeos.
            let (abajo, arriba) = (potencia[k.saturating_sub(1)], potencia[(k + 1).min(bandas - 1)]);
            lenta[k] = 0.5 * lenta[k] + 0.5 * (abajo + 2.0 * potencia[k] + arriba) / 4.0;
            let g = (1.0 - SOBRA * ruido[k] / lenta[k].max(1e-20)).max(piso);
            // Abre de inmediato y cierra despacio, para no comerse el final de las sílabas.
            previa[k] = g.max(0.85 * previa[k]);
            buf[k] *= previa[k];
            if k > 0 && k < N / 2 {
                buf[N - k] *= previa[k];
            }
        }
        vuelta.process(&mut buf);
        // 1/N de la transformada y 1/2 de la suma de ventanas (Hann con avance de un cuarto).
        for (s, (b, w)) in salida[pos..pos + N].iter_mut().zip(buf.iter().zip(&ventana)) {
            *s += b.re * w / (2 * N) as f32;
        }
        pos += SALTO;
    }
    salida[N..N + x.len()].to_vec()
}

/// Lleva el pico de la voz (percentil 99.9 del valor absoluto: un chasquido suelto no cuenta) a
/// `pico_dbfs`, sin subir más de `ganancia_max_db`. Devuelve la ganancia aplicada, en dB.
pub fn normalizar(x: &mut [f32], pico_dbfs: f32, ganancia_max_db: f32) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    let mut absolutos: Vec<f32> = x.iter().map(|v| v.abs()).collect();
    let k = ((absolutos.len() - 1) as f64 * 0.999) as usize;
    let pico = *absolutos.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
    let tope = 10f32.powf(ganancia_max_db / 20.0);
    let ganancia = if pico > 1e-9 { (10f32.powf(pico_dbfs / 20.0) / pico).min(tope) } else { 1.0 };
    for v in x.iter_mut() {
        *v = (*v * ganancia).clamp(-1.0, 1.0);
    }
    20.0 * ganancia.log10()
}

/// La cadena completa sobre un boletín (mono, 16 bits), con los parámetros de `[alerta]`.
pub fn limpiar(pcm: &[i16], tasa: f64, cfg: &Alerta) -> Vec<i16> {
    let mut x: Vec<f32> = pcm.iter().map(|v| *v as f32 / 32768.0).collect();
    deenfasis(&mut x, cfg.deenfasis_us, tasa);
    pasabanda(&mut x, cfg.voz_min_hz, cfg.voz_max_hz, tasa);
    let mut x = reducir_ruido(&x, cfg.reduccion_db);
    normalizar(&mut x, cfg.pico_dbfs, cfg.ganancia_max_db);
    x.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}
