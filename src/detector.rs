//! Detección: umbral sobre el piso con histéresis y agrupación de bins vecinos en contactos.

use crate::bandas::Deteccion as Param;
use crate::barrido::EspectroBanda;

#[derive(Debug, Clone, PartialEq)]
pub struct Contacto {
    pub centro_hz: f64,
    pub ancho_hz: f64,
    /// Potencia del bin más fuerte, en dB relativos (no calibrados).
    pub pico_db: f32,
    /// Pico sobre el piso de ruido de su salto.
    pub snr_db: f32,
}

pub fn detectar(e: &EspectroBanda, p: &Param) -> Vec<Contacto> {
    let n = e.db.len();
    let alto = |i: usize| e.db[i] >= e.piso_db[i] + p.umbral_db;
    let bajo = |i: usize| e.db[i] >= e.piso_db[i] + p.umbral_db - p.histeresis_db;

    let mut contactos = Vec::new();
    let mut libre = 0usize; // primer bin que no pertenece a un contacto anterior
    let mut i = 0usize;
    while i < n {
        if !alto(i) {
            i += 1;
            continue;
        }
        // Extiende hacia atrás y hacia adelante mientras siga sobre el umbral bajo.
        let mut ini = i;
        while ini > libre && bajo(ini - 1) {
            ini -= 1;
        }
        let mut fin = i;
        loop {
            let mut sig = None;
            for salto in 1..=p.hueco_bins + 1 {
                let j = fin + salto;
                if j < n && bajo(j) {
                    sig = Some(j);
                    break;
                }
            }
            match sig {
                Some(j) => fin = j,
                None => break,
            }
        }

        // Centro: centroide de la potencia que sobresale del piso. Pico: el bin más fuerte.
        let (mut suma, mut momento) = (0.0f64, 0.0f64);
        let (mut pico, mut snr) = (f32::MIN, f32::MIN);
        for k in ini..=fin {
            let sobre = (10f64.powf(e.db[k] as f64 / 10.0) - 10f64.powf(e.piso_db[k] as f64 / 10.0)).max(0.0);
            suma += sobre;
            momento += sobre * k as f64;
            pico = pico.max(e.db[k]);
            snr = snr.max(e.db[k] - e.piso_db[k]);
        }
        let centro_bin = if suma > 0.0 { momento / suma } else { (ini + fin) as f64 / 2.0 };
        contactos.push(Contacto {
            centro_hz: e.hz(centro_bin),
            ancho_hz: (fin - ini + 1) as f64 * e.bin_hz,
            pico_db: pico,
            snr_db: snr,
        });
        libre = fin + 1;
        i = fin + 1;
    }
    contactos
}

/// Clasificación gruesa por la modulación esperada del plan y el ancho medido.
/// No demodula nada: es una etiqueta para ordenar la tabla, no una identificación.
pub fn clasificar(modulacion: &str, ancho_hz: f64) -> &'static str {
    match modulacion {
        "wfm" if ancho_hz >= 100e3 => "FM ancha",
        "wfm" => "portadora en banda FM",
        "am" => "AM",
        "nfm" if ancho_hz <= 12.5e3 => "FM angosta 12.5 kHz",
        "nfm" if ancho_hz <= 30e3 => "FM angosta 25 kHz",
        "nfm" => "señal ancha en banda angosta",
        "digital" => "ráfaga digital",
        _ if ancho_hz >= 100e3 => "señal ancha",
        _ => "sin clasificar",
    }
}
