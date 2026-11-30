//! Barrido de un plan: saltos de frecuencia cosidos en un solo espectro de la banda.

use crate::bandas::{Deteccion, Plan};
use crate::dsp::{a_db, percentil, Espectrometro};
use crate::fuente::FuenteIq;
use anyhow::Result;
use num_complex::Complex32;

/// Fracción central del ancho muestreado que se usa; las orillas caen en el filtro del receptor.
pub const FRACCION_UTIL: f64 = 0.75;

#[derive(Debug, Clone)]
pub struct Geometria {
    /// Tamaño de la FFT.
    pub n: usize,
    pub bin_hz: f64,
    /// Bins que se aprovechan de cada salto (centrados).
    pub utiles: usize,
    /// Frecuencia central de cada salto.
    pub centros: Vec<f64>,
}

pub fn geometria(plan: &Plan, tasa: f64) -> Geometria {
    let n = ((tasa / plan.resolucion_hz()).ceil() as usize).next_power_of_two().clamp(64, 16384);
    let bin_hz = tasa / n as f64;
    let utiles = ((n as f64 * FRACCION_UTIL) as usize) & !1;
    let salto_hz = utiles as f64 * bin_hz;
    let saltos = (((plan.fin_hz() - plan.inicio_hz()) / salto_hz).ceil() as usize).max(1);
    let centros = (0..saltos).map(|k| plan.inicio_hz() + salto_hz * (k as f64 + 0.5)).collect();
    Geometria { n, bin_hz, utiles, centros }
}

/// Espectro de toda la banda. El bin `i` está centrado en `f0_hz + i · bin_hz`.
#[derive(Debug, Clone)]
pub struct EspectroBanda {
    pub f0_hz: f64,
    pub bin_hz: f64,
    pub db: Vec<f32>,
    /// Piso de ruido que le toca a cada bin (el de su salto).
    pub piso_db: Vec<f32>,
}

impl EspectroBanda {
    pub fn hz(&self, bin: f64) -> f64 {
        self.f0_hz + bin * self.bin_hz
    }
}

/// Espectro (dB) de la parte útil de un salto ya leído, y su piso de ruido.
pub fn espectro_salto(esp: &mut Espectrometro, muestras: &[Complex32], g: &Geometria, det: &Deteccion) -> (Vec<f32>, f32) {
    let mut pot = esp.potencia(muestras);
    if det.anular_dc {
        // El pico de continua ocupa el bin central y sus vecinos: se tapa con el promedio de afuera.
        let c = g.n / 2;
        let relleno = (pot[c - 2] + pot[c + 2]) / 2.0;
        pot[c - 1..=c + 1].iter_mut().for_each(|p| *p = relleno);
    }
    let desde = g.n / 2 - g.utiles / 2;
    let tramo: Vec<f32> = pot[desde..desde + g.utiles].iter().map(|p| a_db(*p)).collect();
    let piso = percentil(&tramo, det.percentil_piso);
    (tramo, piso)
}

/// `bloques`: espectros promediados por salto (ver `Config::bloques`).
pub fn barrer(fuente: &mut dyn FuenteIq, plan: &Plan, det: &Deteccion, bloques: usize) -> Result<EspectroBanda> {
    barrer_con(fuente, plan, det, bloques, &mut |_| {})
}

/// Igual que `barrer`, avisando de cada salto (su frecuencia central) antes de sintonizarlo.
pub fn barrer_con(
    fuente: &mut dyn FuenteIq,
    plan: &Plan,
    det: &Deteccion,
    bloques: usize,
    al_saltar: &mut dyn FnMut(f64),
) -> Result<EspectroBanda> {
    Ok(barrer_midiendo(fuente, plan, det, bloques, al_saltar)?.0)
}

/// Igual que `barrer_con`, y además cuenta cuánto se acercaron las muestras al tope del
/// convertidor en todo el barrido: con eso se vigila la ganancia del plan.
pub fn barrer_midiendo(
    fuente: &mut dyn FuenteIq,
    plan: &Plan,
    det: &Deteccion,
    bloques: usize,
    al_saltar: &mut dyn FnMut(f64),
) -> Result<(EspectroBanda, crate::ganancia::Recorte)> {
    let mut recorte = crate::ganancia::Recorte::default();
    let g = geometria(plan, fuente.tasa());
    let mut esp = Espectrometro::nuevo(g.n);
    let mut muestras = vec![Complex32::default(); g.n * bloques.max(1)];
    let mut db = Vec::with_capacity(g.utiles * g.centros.len());
    let mut piso_db = Vec::with_capacity(db.capacity());

    for centro in &g.centros {
        al_saltar(*centro);
        fuente.sintonizar(*centro)?;
        fuente.leer(&mut muestras)?;
        recorte.contar(&muestras);
        let (tramo, piso) = espectro_salto(&mut esp, &muestras, &g, det);
        piso_db.extend(std::iter::repeat(piso).take(tramo.len()));
        db.extend(tramo);
    }
    Ok((EspectroBanda { f0_hz: plan.inicio_hz(), bin_hz: g.bin_hz, db, piso_db }, recorte))
}
