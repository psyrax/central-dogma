//! Ventana + FFT + promedio de potencia.

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Convierte bloques IQ en un espectro de potencia promediado.
///
/// Normalización: ruido blanco de potencia 1 por muestra da 0 dB en cada bin; un tono de
/// potencia P cae en su bin con `P · N / 1.5` (1.5 es el ancho de ruido de la ventana de Hann).
pub struct Espectrometro {
    n: usize,
    fft: Arc<dyn Fft<f32>>,
    ventana: Vec<f32>,
    norma: f64,
    buf: Vec<Complex32>,
    acum: Vec<f64>,
}

impl Espectrometro {
    pub fn nuevo(n: usize) -> Self {
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        let ventana: Vec<f32> =
            (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
        let norma = ventana.iter().map(|w| (*w as f64) * (*w as f64)).sum();
        Espectrometro { n, fft, ventana, norma, buf: vec![Complex32::default(); n], acum: vec![0.0; n] }
    }

    pub fn n(&self) -> usize {
        self.n
    }

    /// Potencia lineal por bin, ordenada de −tasa/2 a +tasa/2 (el centro queda en `n/2`).
    /// Usa los bloques completos de `n` muestras que quepan; lo que sobre se ignora.
    pub fn potencia(&mut self, muestras: &[Complex32]) -> Vec<f32> {
        let n = self.n;
        self.acum.iter_mut().for_each(|a| *a = 0.0);
        let bloques = muestras.len() / n;
        for b in 0..bloques {
            let trozo = &muestras[b * n..(b + 1) * n];
            for i in 0..n {
                self.buf[i] = trozo[i] * self.ventana[i];
            }
            self.fft.process(&mut self.buf);
            for i in 0..n {
                self.acum[i] += self.buf[i].norm_sqr() as f64;
            }
        }
        let div = self.norma * bloques.max(1) as f64;
        (0..n).map(|k| (self.acum[(k + n / 2) % n] / div) as f32).collect()
    }
}

pub fn a_db(p: f32) -> f32 {
    10.0 * p.max(1e-20).log10()
}

/// Percentil (0–100) de una lista; no la modifica.
pub fn percentil(valores: &[f32], pct: f32) -> f32 {
    if valores.is_empty() {
        return f32::NAN;
    }
    let mut v = valores.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let idx = ((pct / 100.0) * (v.len() - 1) as f32).round() as usize;
    v[idx.min(v.len() - 1)]
}

/// Cuánta de la potencia media de `muestras` está en `hz` (algoritmo de Goertzel): un seno puro
/// de amplitud A en esa frecuencia da A²/2, lo mismo que su potencia media.
pub fn goertzel(muestras: &[f32], hz: f64, tasa: f64) -> f32 {
    if muestras.is_empty() {
        return 0.0;
    }
    let w = std::f64::consts::TAU * hz / tasa;
    let k = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in muestras {
        let s0 = x as f64 + k * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let n = muestras.len() as f64;
    ((s1 * s1 + s2 * s2 - k * s1 * s2) * 2.0 / (n * n)) as f32
}

/// Potencia media de un tramo de sonido.
pub fn potencia_media(muestras: &[f32]) -> f32 {
    if muestras.is_empty() {
        return 0.0;
    }
    muestras.iter().map(|x| x * x).sum::<f32>() / muestras.len() as f32
}
