//! Tabla de canales de televisión digital (ATSC 1.0, 8VSB). El receptor no alcanza a decodificar
//! un canal (6 MHz contra ~2 MHz que ve), pero sí a saber si llega: cada canal lleva una portadora
//! piloto fija a 309.44 kHz de su borde inferior y llena sus 6 MHz de energía pareja.

use crate::catalogo::Catalogo;
use crate::dsp::{a_db, percentil, Espectrometro};
use crate::fuente::FuenteIq;
use anyhow::Result;
use num_complex::Complex32;

pub const ANCHO_CANAL_HZ: f64 = 6e6;
/// Distancia del piloto al borde inferior del canal.
pub const PILOTO_HZ: f64 = 309_440.559;
/// Cuánto puede estar corrido el piloto por el error del cristal del receptor.
const BUSQUEDA_HZ: f64 = 30e3;
/// El piloto de un canal real sobresale ~20 dB de los datos que lo rodean.
pub const PILOTO_MINIMO_DB: f32 = 8.0;
/// Un canal ocupado sube al menos esto sobre el canal más callado de su banda.
pub const CANAL_MINIMO_DB: f32 = 3.0;
/// El canal 37 (608–614 MHz) está reservado a radioastronomía: nadie transmite, sirve de piso.
const REFERENCIA_UHF_HZ: f64 = 608e6;
/// Fracción central de cada salto que se aprovecha.
const FRACCION_UTIL: f64 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Canal {
    /// Número de canal de radiofrecuencia (no el virtual que muestra la tele).
    pub rf: u32,
    pub inicio_hz: f64,
}

impl Canal {
    pub fn piloto_hz(&self) -> f64 {
        self.inicio_hz + PILOTO_HZ
    }
    pub fn es_vhf(&self) -> bool {
        self.rf < 14
    }
}

/// Los canales en uso en México tras el reordenamiento de 600 MHz: VHF alto (7–13) y UHF (14–36).
pub fn canales() -> Vec<Canal> {
    (7..=13)
        .map(|rf| Canal { rf, inicio_hz: 174e6 + 6e6 * (rf - 7) as f64 })
        .chain((14..=36).map(|rf| Canal { rf, inicio_hz: 470e6 + 6e6 * (rf - 14) as f64 }))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Veredicto {
    /// Piloto y energía en el canal.
    Llega,
    /// Solo el piloto: señal al límite.
    Debil,
    /// Energía sin piloto: no es un canal ATSC (interferencia u otro servicio).
    SinPiloto,
    NoLlega,
}

impl Veredicto {
    pub fn texto(self) -> &'static str {
        match self {
            Veredicto::Llega => "llega",
            Veredicto::Debil => "débil (solo el piloto)",
            Veredicto::SinPiloto => "energía sin piloto",
            Veredicto::NoLlega => "no llega",
        }
    }
}

/// Lo medido en un canal, antes de compararlo con los demás.
#[derive(Debug, Clone, Copy)]
pub struct Medida {
    /// Potencia típica (mediana) por bin en los 6 MHz, en dB de la escala del receptor. Mediana y
    /// no promedio: una espuria fina dentro del canal no debe hacerlo pasar por ocupado.
    pub canal_db: f32,
    /// Cuánto sobresale el pico más fuerte cerca del piloto de lo que tiene al lado.
    pub piloto_db: f32,
    /// Dónde apareció ese pico respecto al piloto nominal.
    pub piloto_desvio_hz: f32,
}

#[derive(Debug, Clone)]
pub struct Lectura {
    pub canal: Canal,
    pub medida: Medida,
    /// Nivel del canal sobre el más callado de su banda.
    pub sobre_piso_db: f32,
    pub veredicto: Veredicto,
}

impl Lectura {
    /// Error del cristal del receptor que implica el piloto, en partes por millón.
    pub fn ppm(&self) -> f64 {
        self.medida.piloto_desvio_hz as f64 / self.canal.piloto_hz() * 1e6
    }
}

/// Recorre los 6 MHz de un canal en saltos y devuelve su nivel y el de su piloto.
pub fn medir(fuente: &mut dyn FuenteIq, canal: &Canal, bloques: usize) -> Result<Medida> {
    let tasa = fuente.tasa();
    // Bins de ~1 kHz: el piloto es una línea fina y así sobresale bien de los datos.
    let n = ((tasa / 1000.0).ceil() as usize).next_power_of_two().clamp(256, 16384);
    let bin_hz = tasa / n as f64;
    let saltos = (ANCHO_CANAL_HZ / (FRACCION_UTIL * tasa)).ceil() as usize;
    let ancho_salto = ANCHO_CANAL_HZ / saltos as f64;
    let mut esp = Espectrometro::nuevo(n);
    let mut muestras = vec![Complex32::default(); n * bloques.max(1)];
    let piloto = canal.piloto_hz();
    let mut todos: Vec<f32> = Vec::new();
    let mut cerca: Vec<(f64, f32)> = Vec::new();
    let mut lado: Vec<f32> = Vec::new();
    for k in 0..saltos {
        let centro = canal.inicio_hz + ancho_salto * (k as f64 + 0.5);
        fuente.sintonizar(centro)?;
        fuente.leer(&mut muestras)?;
        let pot = esp.potencia(&muestras);
        for (i, p) in pot.iter().enumerate() {
            let desfase = (i as f64 - (n / 2) as f64) * bin_hz;
            // Fuera de su tramo, o encima del pico de continua del receptor: no cuenta.
            if desfase.abs() > ancho_salto / 2.0 || desfase.abs() < 2.5 * bin_hz {
                continue;
            }
            let hz = centro + desfase;
            todos.push(*p);
            if (hz - piloto).abs() <= BUSQUEDA_HZ {
                cerca.push((hz, *p));
            } else if hz > piloto + 2.0 * BUSQUEDA_HZ && hz < piloto + 400e3 {
                lado.push(*p);
            }
        }
    }
    let canal_db = a_db(percentil(&todos, 50.0));
    let (pico_hz, pico) = cerca.iter().copied().fold((piloto, 0.0f32), |m, x| if x.1 > m.1 { x } else { m });
    let piloto_db = if cerca.is_empty() || lado.is_empty() { 0.0 } else { a_db(pico) - a_db(percentil(&lado, 50.0)) };
    Ok(Medida { canal_db, piloto_db, piloto_desvio_hz: (pico_hz - piloto) as f32 })
}

/// Compara cada canal con el más callado de su banda y decide.
pub fn juzgar(medidas: Vec<(Canal, Medida)>, referencia_uhf_db: Option<f32>) -> Vec<Lectura> {
    let piso = |vhf: bool| {
        medidas
            .iter()
            .filter(|(c, _)| c.es_vhf() == vhf)
            .map(|(_, m)| m.canal_db)
            .chain(referencia_uhf_db.filter(|_| !vhf))
            .fold(f32::INFINITY, f32::min)
    };
    let (piso_vhf, piso_uhf) = (piso(true), piso(false));
    medidas
        .into_iter()
        .map(|(canal, medida)| {
            let sobre_piso_db = medida.canal_db - if canal.es_vhf() { piso_vhf } else { piso_uhf };
            let veredicto = match (medida.piloto_db >= PILOTO_MINIMO_DB, sobre_piso_db >= CANAL_MINIMO_DB) {
                (true, true) => Veredicto::Llega,
                (true, false) => Veredicto::Debil,
                (false, true) => Veredicto::SinPiloto,
                (false, false) => Veredicto::NoLlega,
            };
            Lectura { canal, medida, sobre_piso_db, veredicto }
        })
        .collect()
}

/// Mide todos los canales (y el 37 como piso de UHF). `al_canal` avisa antes de cada uno;
/// `seguir` permite cortar a medias.
pub fn recorrer(fuente: &mut dyn FuenteIq, bloques: usize, al_canal: &mut dyn FnMut(&Canal), seguir: &dyn Fn() -> bool) -> Result<Vec<Lectura>> {
    let mut medidas = Vec::new();
    for canal in canales() {
        if !seguir() {
            break;
        }
        al_canal(&canal);
        medidas.push((canal, medir(fuente, &canal, bloques)?));
    }
    let referencia = if seguir() { Some(medir(fuente, &Canal { rf: 37, inicio_hz: REFERENCIA_UHF_HZ }, bloques)?.canal_db) } else { None };
    Ok(juzgar(medidas, referencia))
}

/// Nombre del canal según el catálogo (se busca por la frecuencia de su piloto).
pub fn nombre(catalogo: &Catalogo, canal: &Canal) -> Option<String> {
    catalogo.buscar(canal.piloto_hz()).map(|s| s.nombre.clone())
}

/// Con qué texto se registra un canal que llega.
pub fn descripcion(l: &Lectura, nombre: Option<&str>) -> String {
    format!(
        "{} · {} · piloto +{:.0} dB · canal +{:.0} dB",
        nombre.unwrap_or("sin nombre en el catálogo"),
        l.veredicto.texto(),
        l.medida.piloto_db,
        l.sobre_piso_db
    )
}

/// La tabla en Markdown, con el error del cristal que sale de los pilotos encontrados.
pub fn tabla(lecturas: &[Lectura], catalogo: &Catalogo, cuando: &str) -> String {
    let mut t = format!(
        "# Canales de televisión digital\n\nMedidos el {cuando}. El receptor no decodifica la imagen: busca el piloto de cada canal ATSC y mide \
         su energía. «Canal» es el nivel sobre el canal más callado de su banda (VHF o UHF); «Piloto», cuánto sobresale de lo que tiene al lado.\n\n\
         | RF | MHz | Canal (catálogo) | Resultado | Canal dB | Piloto dB | Desvío del piloto |\n|---|---|---|---|---|---|---|\n"
    );
    for l in lecturas {
        let hay_piloto = l.medida.piloto_db >= PILOTO_MINIMO_DB;
        t.push_str(&format!(
            "| {} | {:.0}–{:.0} | {} | {} | {:+.1} | {:+.1} | {} |\n",
            l.canal.rf,
            l.canal.inicio_hz / 1e6,
            (l.canal.inicio_hz + ANCHO_CANAL_HZ) / 1e6,
            nombre(catalogo, &l.canal).unwrap_or_else(|| "—".into()).replace('|', "/"),
            l.veredicto.texto(),
            l.sobre_piso_db,
            l.medida.piloto_db,
            if hay_piloto { format!("{:+.1} kHz", l.medida.piloto_desvio_hz / 1e3) } else { "—".into() },
        ));
    }
    let llegan = lecturas.iter().filter(|l| l.veredicto == Veredicto::Llega).count();
    let debiles = lecturas.iter().filter(|l| l.veredicto == Veredicto::Debil).count();
    t.push_str(&format!("\n{llegan} llegan, {debiles} débiles, de {} canales.\n", lecturas.len()));
    let mut ppm: Vec<f32> = lecturas.iter().filter(|l| l.medida.piloto_db >= PILOTO_MINIMO_DB).map(|l| l.ppm() as f32).collect();
    if ppm.len() >= 2 {
        ppm.sort_by(|a, b| a.total_cmp(b));
        t.push_str(&format!(
            "Error del cristal del receptor según {} pilotos: {:+.1} ppm (mediana). Los pilotos son una referencia de frecuencia muy exacta.\n",
            ppm.len(),
            ppm[ppm.len() / 2]
        ));
    }
    t
}
