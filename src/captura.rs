//! Grabación de un segmento de una señal: se captura a la tasa completa del receptor, se mide el
//! ancho real, y se guarda solo esa banda (centrada, filtrada y diezmada) en SigMF.
//!
//! Es IQ crudo y corto para medir y reconocer la señal. Aquí no se demodula ni se decodifica nada.

use crate::bandas::Grabacion;
use crate::barrido::FRACCION_UTIL;
use crate::dsp::{a_db, percentil, Espectrometro};
use crate::fuente::FuenteIq;
use anyhow::{Context, Result};
use num_complex::{Complex32, Complex64};
use std::io::Write;
use std::path::{Path, PathBuf};

/// FFT con la que se mide el ancho: 500 Hz por bin a 2.048 MS/s.
pub const N_FFT: usize = 4096;
/// El ancho de una señal es hasta donde cae esto por debajo de su pico (o hasta el ruido).
const CAIDA_DB: f32 = 26.0;
/// Bins bajo el corte que se toleran dentro de una señal (líneas espectrales separadas).
const HUECO: usize = 3;
/// Tasa mínima de una grabación: por debajo no se gana espacio que importe.
const DIEZMADO_MAX: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct Medida {
    /// Centro de la señal respecto a la frecuencia sintonizada.
    pub desplazamiento_hz: f64,
    pub ancho_hz: f64,
    pub snr_db: f32,
    pub piso_db: f32,
    /// La señal llega a la orilla de lo que el receptor deja ver: puede ser más ancha.
    pub toca_orilla: bool,
}

/// Busca la señal cerca de `esperado_hz` (respecto al centro) y mide su centro y su ancho.
/// `None` si ahí no hay nada que supere el piso por `umbral_db`.
/// `piso_ref_db`: el piso que vio el barrido; evita que una señal que llena la vista pase por ruido.
pub fn medir(
    muestras: &[Complex32],
    tasa: f64,
    esperado_hz: f64,
    busqueda_hz: f64,
    umbral_db: f32,
    piso_ref_db: Option<f32>,
    tapar_dc: bool,
) -> Option<Medida> {
    if muestras.len() < N_FFT {
        return None;
    }
    let mut pot = Espectrometro::nuevo(N_FFT).potencia(muestras);
    let c = N_FFT / 2;
    let bin = tasa / N_FFT as f64;
    if tapar_dc {
        let relleno = (pot[c - 6] + pot[c + 6]) / 2.0;
        pot[c - 4..=c + 4].iter_mut().for_each(|p| *p = relleno);
    }
    let db: Vec<f32> = pot.iter().map(|p| a_db(*p)).collect();
    let medio = (N_FFT as f64 * FRACCION_UTIL / 2.0) as usize;
    let (lo_util, hi_util) = (c - medio, c + medio - 1);
    let mut piso = percentil(&db[lo_util..=hi_util], 25.0);
    if let Some(r) = piso_ref_db {
        piso = piso.min(r + 1.0);
    }

    let a_bin = |hz: f64| ((hz / bin).round() as i64 + c as i64).clamp(lo_util as i64, hi_util as i64) as usize;
    let (b0, b1) = (a_bin(esperado_hz - busqueda_hz), a_bin(esperado_hz + busqueda_hz));
    let pico = (b0..=b1).max_by(|a, b| db[*a].total_cmp(&db[*b]))?;
    if db[pico] < piso + umbral_db {
        return None;
    }
    let corte = (piso + umbral_db - 4.0).max(db[pico] - CAIDA_DB);
    let mut lo = pico;
    while let Some(j) = (1..=HUECO + 1).filter(|s| lo >= lo_util + s).map(|s| lo - s).find(|j| db[*j] >= corte) {
        lo = j;
    }
    let mut hi = pico;
    while let Some(j) = (1..=HUECO + 1).map(|s| hi + s).filter(|j| *j <= hi_util).find(|j| db[*j] >= corte) {
        hi = j;
    }

    let piso_lin = 10f64.powf(piso as f64 / 10.0);
    let (mut suma, mut momento) = (0.0f64, 0.0f64);
    for k in lo..=hi {
        let sobre = (pot[k] as f64 - piso_lin).max(0.0);
        suma += sobre;
        momento += sobre * k as f64;
    }
    // Una señal angosta se ubica mejor por su centroide (precisión menor que un bin). Una ancha, por
    // el punto medio de la banda que ocupa: su potencia rara vez está repartida parejo (medido con
    // una FM sintética: el centroide se corría 8 % del ancho).
    let centro = if suma > 0.0 && hi - lo < 6 { momento / suma } else { (lo + hi) as f64 / 2.0 };
    Some(Medida {
        desplazamiento_hz: (centro - c as f64) * bin,
        ancho_hz: (hi - lo + 1) as f64 * bin,
        snr_db: db[pico] - piso,
        piso_db: piso,
        toca_orilla: lo <= lo_util + 2 || hi + 2 >= hi_util,
    })
}

/// Por cuánto se puede diezmar para que la grabación quede en ~2× el ancho de la señal.
pub fn factor(tasa: f64, ancho_hz: f64) -> usize {
    let objetivo = (ancho_hz * 2.0).max(12_000.0);
    let mut d = 1;
    while d < DIEZMADO_MAX && tasa / (2 * d) as f64 >= objetivo {
        d *= 2;
    }
    d
}

/// Lleva la señal al centro (mezcla), la filtra y se queda con una de cada `d` muestras.
pub fn diezmar(mut x: Vec<Complex32>, tasa: f64, desplazamiento_hz: f64, d: usize) -> Vec<Complex32> {
    let paso = Complex64::from_polar(1.0, -std::f64::consts::TAU * desplazamiento_hz / tasa);
    let mut fasor = Complex64::new(1.0, 0.0);
    for (i, m) in x.iter_mut().enumerate() {
        *m *= Complex32::new(fasor.re as f32, fasor.im as f32);
        fasor *= paso;
        if i % 4096 == 0 {
            fasor /= fasor.norm(); // que el error de redondeo no cambie la amplitud
        }
    }
    if d <= 1 {
        return x;
    }
    // Pasabajos de seno cardinal con ventana de Hamming; corte en 0.45 de la tasa de salida.
    let largo = 16 * d + 1;
    let mitad = (largo / 2) as f64;
    let fc = 0.45 / d as f64;
    let mut h: Vec<f32> = (0..largo)
        .map(|j| {
            let t = j as f64 - mitad;
            let sinc = if t == 0.0 { 2.0 * fc } else { (std::f64::consts::TAU * fc * t).sin() / (std::f64::consts::PI * t) };
            let ventana = 0.54 - 0.46 * (std::f64::consts::TAU * j as f64 / (largo - 1) as f64).cos();
            (sinc * ventana) as f32
        })
        .collect();
    let suma: f32 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= suma);
    let salidas = if x.len() >= largo { (x.len() - largo) / d + 1 } else { 0 };
    (0..salidas)
        .map(|k| {
            let tramo = &x[k * d..k * d + largo];
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (m, c) in tramo.iter().zip(&h) {
                re += m.re * c;
                im += m.im * c;
            }
            Complex32::new(re, im)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Huella {
    /// Fracción del tiempo con señal presente (tramos de 5 ms).
    pub ocupacion: f64,
    /// Variación de la envolvente (desviación / media) mientras hay señal. `None` si es muy débil.
    pub variacion: Option<f64>,
    pub clase: String,
}

/// Describe la señal ya centrada y diezmada. Es una heurística para ordenar el directorio, no una
/// identificación: dice cómo se comporta (fija, a ráfagas, envolvente constante o variable).
pub fn huella(y: &[Complex32], tasa: f64, ancho_hz: f64, ruido_en_banda: f64, toca_orilla: bool) -> Huella {
    let tramo = ((tasa * 0.005) as usize).max(8);
    let umbral = 4.0 * ruido_en_banda; // 6 dB sobre el ruido que quedó en la banda grabada
    let (mut activos, mut total) = (0usize, 0usize);
    let (mut n, mut s1, mut s2, mut pot) = (0f64, 0f64, 0f64, 0f64);
    for t in y.chunks_exact(tramo) {
        total += 1;
        let p: f64 = t.iter().map(|m| m.norm_sqr() as f64).sum::<f64>() / tramo as f64;
        if p > umbral {
            activos += 1;
            for m in t {
                let a = m.norm() as f64;
                n += 1.0;
                s1 += a;
                s2 += a * a;
            }
            pot += p;
        }
    }
    let ocupacion = if total > 0 { activos as f64 / total as f64 } else { 0.0 };
    let snr_banda = if activos > 0 && ruido_en_banda > 0.0 { pot / activos as f64 / ruido_en_banda } else { 0.0 };
    let variacion = (n > 0.0 && snr_banda >= 10.0).then(|| {
        let media = s1 / n;
        ((s2 / n - media * media).max(0.0)).sqrt() / media
    });
    // El propio ruido mueve la envolvente de una señal constante: se descuenta lo que le toca.
    let constante = variacion.map(|v| v < 1.5 * (1.0 / (2.0 * snr_banda)).sqrt() + 0.08);
    let clase = if toca_orilla {
        "más ancha que el receptor".to_string()
    } else if ocupacion < 0.02 {
        // Estuvo en el espectro promediado pero casi nunca sobre el ruido: no hay de dónde describirla.
        "sin huella clara (señal débil)".to_string()
    } else if ocupacion < 0.85 {
        format!("ráfagas ({:.0} % del tiempo)", ocupacion * 100.0)
    } else if ancho_hz <= 2500.0 {
        "portadora fija".to_string()
    } else {
        match constante {
            None => "sin huella clara (señal débil)".to_string(),
            Some(true) if ancho_hz <= 30e3 => "FM angosta o digital de envolvente constante".to_string(),
            Some(true) if (80e3..=300e3).contains(&ancho_hz) => "FM ancha".to_string(),
            Some(true) => "envolvente constante".to_string(),
            Some(false) if ancho_hz > 500e3 => "banda ancha tipo ruido (TV digital, datos)".to_string(),
            Some(false) => "envolvente variable (AM o digital)".to_string(),
        }
    };
    Huella { ocupacion, variacion, clase }
}

#[derive(Debug, Clone)]
pub struct Captura {
    /// Frecuencia central de lo grabado (el centro medido de la señal).
    pub frecuencia_hz: f64,
    pub tasa_hz: f64,
    pub medida: Medida,
    pub huella: Huella,
    pub muestras: Vec<Complex32>,
    /// Veces que hubo que ensanchar la vista porque la señal no cabía.
    pub ensanches: u32,
}

impl Captura {
    pub fn segundos(&self) -> f64 {
        self.muestras.len() as f64 / self.tasa_hz
    }
}

#[derive(Debug)]
pub enum Resultado {
    Grabada(Box<Captura>),
    /// Al resintonizar ya no estaba.
    Fugaz,
}

/// Resintoniza a `hz`, captura `g.segundos` y devuelve la señal recortada a su ancho real.
/// Los errores que devuelve son del radio; quien llama decide si sigue.
pub fn capturar(
    fuente: &mut dyn FuenteIq,
    hz: f64,
    ancho_estimado_hz: f64,
    g: &Grabacion,
    umbral_db: f32,
    piso_ref_db: Option<f32>,
) -> Result<Resultado> {
    let tasa = fuente.tasa();
    let n = ((g.segundos * tasa) as usize).max(N_FFT * 8);
    let mut buf = vec![Complex32::default(); n];
    // Una señal angosta se sintoniza a un cuarto de banda del centro, lejos del pico de continua
    // del receptor. Una ancha necesita toda la vista y va centrada.
    let mut desp = if ancho_estimado_hz < tasa * 0.25 { tasa / 4.0 } else { 0.0 };
    let mut ensanches = 0;
    loop {
        fuente.sintonizar(hz + desp)?;
        fuente.leer(&mut buf)?;
        let busqueda = (ancho_estimado_hz / 2.0 + 10e3).max(15e3);
        let Some(m) = medir(&buf, tasa, -desp, busqueda, umbral_db, piso_ref_db, desp == 0.0) else {
            return Ok(Resultado::Fugaz);
        };
        if m.toca_orilla && desp != 0.0 {
            // No cabe a un lado del centro: se le da todo el ancho del receptor y se mide otra vez.
            desp = 0.0;
            ensanches += 1;
            continue;
        }
        let d = if m.toca_orilla { 1 } else { factor(tasa, m.ancho_hz) };
        let muestras = diezmar(buf, tasa, m.desplazamiento_hz, d);
        let tasa_salida = tasa / d as f64;
        let piso_lin = 10f64.powf(m.piso_db as f64 / 10.0);
        let ruido = if d > 1 { piso_lin * 0.9 / d as f64 } else { piso_lin };
        let huella = huella(&muestras, tasa_salida, m.ancho_hz, ruido, m.toca_orilla);
        return Ok(Resultado::Grabada(Box::new(Captura {
            frecuencia_hz: hz + desp + m.desplazamiento_hz,
            tasa_hz: tasa_salida,
            medida: m,
            huella,
            muestras,
            ensanches,
        })));
    }
}

/// Segundos Unix → `2026-11-28T16:00:11Z`.
pub fn iso(ts: i64) -> String {
    let (dias, resto) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    // Días desde 1970 → fecha civil (algoritmo de Howard Hinnant).
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let a = yoe + era * 400 + i64::from(m <= 2);
    format!("{a:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", resto / 3600, resto % 3600 / 60, resto % 60)
}

/// Escribe la captura como SigMF en `<dir>/<plan>/<MHz del canal>/<fecha>.sigmf-{data,meta}`.
/// La carpeta lleva la frecuencia del canal (la rejilla del plan) para que todas las grabaciones
/// de un canal queden juntas; la frecuencia medida va en los metadatos.
/// Devuelve la ruta del `.sigmf-data` relativa a `dir` y los bytes escritos.
pub fn escribir_sigmf(
    dir: &Path,
    plan: &str,
    canal_hz: f64,
    c: &Captura,
    ts: i64,
    posicion: Option<(f64, f64)>,
    equipo: &str,
) -> Result<(PathBuf, u64)> {
    let relativa = PathBuf::from(plan).join(format!("{:.4}", canal_hz / 1e6));
    let carpeta = dir.join(&relativa);
    std::fs::create_dir_all(&carpeta)
        .with_context(|| format!("no se pudo crear {}. Revisa permisos y espacio, o cambia grabacion.directorio", carpeta.display()))?;
    let nombre = iso(ts).replace(['-', ':'], "");
    let datos = carpeta.join(format!("{nombre}.sigmf-data"));

    // Se escala al máximo de 16 bits y se anota el factor: el diezmado ganó resolución sobre los 8 bits del receptor.
    let maximo = c.muestras.iter().map(|m| m.re.abs().max(m.im.abs())).fold(0f32, f32::max).max(1e-9);
    let escala = 32767.0 / maximo;
    let mut crudo = Vec::with_capacity(c.muestras.len() * 4);
    for m in &c.muestras {
        crudo.extend_from_slice(&((m.re * escala).round() as i16).to_le_bytes());
        crudo.extend_from_slice(&((m.im * escala).round() as i16).to_le_bytes());
    }
    let escribir = |ruta: &Path, bytes: &[u8]| -> Result<()> {
        let mut f = std::fs::File::create(ruta)?;
        f.write_all(bytes)?;
        Ok(())
    };
    escribir(&datos, &crudo).with_context(|| format!("no se pudo escribir {}. ¿Disco lleno?", datos.display()))?;

    let mut global = serde_json::json!({
        "core:datatype": "ci16_le",
        "core:sample_rate": c.tasa_hz,
        "core:version": "1.0.0",
        "core:hw": equipo,
        "core:recorder": concat!("dogma ", env!("CARGO_PKG_VERSION")),
        "core:description": format!("{} · plan {plan} · solo recepción", c.huella.clase),
        "dogma:plan": plan,
        "dogma:canal_hz": canal_hz,
        "dogma:escala": escala,
        "dogma:ancho_hz": c.medida.ancho_hz,
        "dogma:snr_db": c.medida.snr_db,
        "dogma:ocupacion": c.huella.ocupacion,
        "dogma:variacion_envolvente": c.huella.variacion,
        "dogma:huella": c.huella.clase,
        "dogma:ensanches": c.ensanches,
    });
    if let Some((lat, lon)) = posicion {
        global["core:geolocation"] = serde_json::json!({ "type": "Point", "coordinates": [lon, lat] });
    }
    let meta = serde_json::json!({
        "global": global,
        "captures": [{ "core:sample_start": 0, "core:frequency": c.frecuencia_hz, "core:datetime": iso(ts) }],
        "annotations": [{
            "core:sample_start": 0,
            "core:sample_count": c.muestras.len(),
            "core:freq_lower_edge": c.frecuencia_hz - c.medida.ancho_hz / 2.0,
            "core:freq_upper_edge": c.frecuencia_hz + c.medida.ancho_hz / 2.0,
            "core:label": c.huella.clase,
        }],
    });
    let ruta_meta = carpeta.join(format!("{nombre}.sigmf-meta"));
    let texto = serde_json::to_vec_pretty(&meta)?;
    if let Err(e) = escribir(&ruta_meta, &texto) {
        // Datos sin metadatos no sirven: no se deja un archivo huérfano.
        let _ = std::fs::remove_file(&datos);
        return Err(e).with_context(|| format!("no se pudo escribir {}. ¿Disco lleno?", ruta_meta.display()));
    }
    Ok((relativa.join(format!("{nombre}.sigmf-data")), (crudo.len() + texto.len()) as u64))
}
