//! RDS: los datos digitales que una estación de FM manda junto con el sonido (subportadora de
//! 57 kHz, 1187.5 bit/s). De ahí salen el código de la estación (PI), su nombre (PS), el tipo de
//! programa (PTY) y el texto que va cambiando (RT). Son datos públicos de radiodifusión.
//!
//! El camino: IQ → canal de la estación → discriminador de FM (la señal compuesta, «MPX») →
//! bajar los 57 kHz a cero → recuperar la portadora y el reloj de bits → bloques de 26 bits con
//! su comprobación → grupos. Sirve sobre unos segundos ya capturados (`escuchar`, `--rds`) y en
//! vivo sobre el mismo flujo que ya se demodula de la señal fija (`Vivo`): ahí no hay otra
//! captura ni otro uso del receptor.

use crate::fuente::FuenteIq;
use anyhow::Result;
use num_complex::{Complex32, Complex64};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

pub const BITS_POR_SEGUNDO: f64 = 1187.5;
pub const SUBPORTADORA_HZ: f64 = 57_000.0;
/// Tasa aproximada de la señal compuesta tras el discriminador.
const TASA_MPX_HZ: f64 = 256_000.0;
/// Tasa aproximada de la subportadora ya en banda base.
const TASA_BASE_HZ: f64 = 16_000.0;
/// Polinomio generador de la comprobación de cada bloque: x^10+x^8+x^7+x^5+x^4+x^3+1.
const POLINOMIO: u32 = 0x5B9;
/// Palabras de desplazamiento de los bloques A, B, C, C' y D.
const DESPLAZAMIENTOS: [(char, u32); 5] = [('A', 0x0FC), ('B', 0x198), ('C', 0x168), ('c', 0x350), ('D', 0x1B4)];

// ------------------------------------------------------------------ filtros

/// Pasabajos de seno cardinal con ventana de Hamming, ganancia 1 en continua.
fn pasabajos(corte_hz: f64, tasa_hz: f64, coeficientes: usize) -> Vec<f32> {
    let m = (coeficientes - 1) as f64;
    let fc = corte_hz / tasa_hz;
    let mut h: Vec<f64> = (0..coeficientes)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let seno = if x == 0.0 { 2.0 * fc } else { (TAU * fc * x).sin() / (std::f64::consts::PI * x) };
            seno * (0.54 - 0.46 * (TAU * i as f64 / m).cos())
        })
        .collect();
    let suma: f64 = h.iter().sum();
    h.iter_mut().for_each(|c| *c /= suma);
    h.into_iter().map(|c| c as f32).collect()
}

/// Mezcla hacia abajo, filtra y diezma, bloque por bloque, guardando la cola entre llamadas.
struct Diezmador {
    filtro: Vec<f32>,
    factor: usize,
    /// Giro por muestra (radianes) para llevar la señal a cero.
    giro: f64,
    fase: f64,
    cola: Vec<Complex32>,
    /// Muestras de entrada que faltan para la siguiente salida.
    falta: usize,
}

impl Diezmador {
    fn nuevo(tasa_hz: f64, desfase_hz: f64, corte_hz: f64, coeficientes: usize, factor: usize) -> Self {
        Diezmador { filtro: pasabajos(corte_hz, tasa_hz, coeficientes), factor, giro: -TAU * desfase_hz / tasa_hz, fase: 0.0, cola: Vec::new(), falta: 0 }
    }

    fn procesar(&mut self, entrada: impl Iterator<Item = Complex32>, salida: &mut Vec<Complex32>) {
        let n = self.filtro.len();
        for x in entrada {
            let (s, c) = self.fase.sin_cos();
            self.fase = (self.fase + self.giro) % TAU;
            self.cola.push(x * Complex32::new(c as f32, s as f32));
            if self.cola.len() < n {
                continue;
            }
            if self.falta == 0 {
                let ventana = &self.cola[self.cola.len() - n..];
                let mut y = Complex32::default();
                for (m, h) in ventana.iter().zip(&self.filtro) {
                    y += *m * *h;
                }
                salida.push(y);
                self.falta = self.factor;
            }
            self.falta -= 1;
            if self.cola.len() >= 8 * n {
                self.cola.drain(..self.cola.len() - n + 1);
            }
        }
    }
}

// ------------------------------------------------------------- de IQ a MPX

/// Saca la señal compuesta de una estación de FM a partir del IQ del receptor.
pub struct Frente {
    canal: Diezmador,
    previa: Complex32,
    tasa_mpx: f64,
    /// Potencia total que entró y la que quedó dentro del canal, para saber si hay estación.
    potencia_total: f64,
    potencia_canal: f64,
    entraron: u64,
    salieron: u64,
    ancho_canal_hz: f64,
    tasa_hz: f64,
}

impl Frente {
    /// `desfase_hz`: dónde queda la estación respecto al centro sintonizado.
    pub fn nuevo(tasa_hz: f64, desfase_hz: f64) -> Self {
        let factor = (tasa_hz / TASA_MPX_HZ).round().max(1.0) as usize;
        let corte = 100e3;
        // Transición de ~60 kHz: suficiente para que no se doble el vecino al diezmar.
        let coeficientes = ((3.3 * tasa_hz / 60e3) as usize) | 1;
        Frente {
            canal: Diezmador::nuevo(tasa_hz, desfase_hz, corte, coeficientes, factor),
            previa: Complex32::new(1.0, 0.0),
            tasa_mpx: tasa_hz / factor as f64,
            potencia_total: 0.0,
            potencia_canal: 0.0,
            entraron: 0,
            salieron: 0,
            ancho_canal_hz: 2.0 * corte,
            tasa_hz,
        }
    }

    pub fn tasa_mpx(&self) -> f64 {
        self.tasa_mpx
    }

    pub fn procesar(&mut self, iq: &[Complex32], mpx: &mut Vec<f32>) {
        self.potencia_total += iq.iter().map(|m| m.norm_sqr() as f64).sum::<f64>();
        self.entraron += iq.len() as u64;
        let mut canal = Vec::with_capacity(iq.len() / self.canal.factor + 1);
        self.canal.procesar(iq.iter().copied(), &mut canal);
        for y in canal {
            self.potencia_canal += y.norm_sqr() as f64;
            self.salieron += 1;
            mpx.push((y * self.previa.conj()).arg());
            self.previa = y;
        }
    }

    /// Cuánto más densa es la potencia dentro del canal que en todo lo que ve el receptor (dB).
    /// Solo ruido da 0; una estación que domina da hasta ~10 dB con 2 MHz de ancho.
    pub fn senal_db(&self) -> f64 {
        if self.entraron == 0 || self.salieron == 0 || self.potencia_total <= 0.0 {
            return 0.0;
        }
        let canal = self.potencia_canal / self.salieron as f64 / self.ancho_canal_hz;
        let total = self.potencia_total / self.entraron as f64 / self.tasa_hz;
        10.0 * (canal / total).max(1e-12).log10()
    }
}

// ------------------------------------------------------------- de MPX a bits

/// Recupera los bits de RDS (ya con la decodificación diferencial) de la señal compuesta.
pub fn bits_de_mpx(mpx: &[f32], tasa_mpx: f64) -> Vec<bool> {
    // 1. La subportadora de 57 kHz a cero, ±2.4 kHz, a unos 16 kHz.
    let factor = (tasa_mpx / TASA_BASE_HZ).round().max(1.0) as usize;
    let tasa = tasa_mpx / factor as f64;
    // Transición de 1.6 kHz: a 4 kHz de los 57 ya está el sonido estéreo (hasta 53 kHz).
    let coeficientes = ((3.3 * tasa_mpx / 1600.0) as usize) | 1;
    let mut bajador = Diezmador::nuevo(tasa_mpx, SUBPORTADORA_HZ, 2400.0, coeficientes, factor);
    let mut z = Vec::with_capacity(mpx.len() / factor + 1);
    bajador.procesar(mpx.iter().map(|m| Complex32::new(*m, 0.0)), &mut z);
    let por_bit = tasa / BITS_POR_SEGUNDO;
    if z.len() < (por_bit * 64.0) as usize {
        return Vec::new();
    }

    // 2. Portadora: es BPSK, así que al cuadrado queda una línea fija con el doble de la fase.
    //    Se promedia en ventanas de ~20 ms y se sigue la fase sin dejarla saltar media vuelta.
    let ventana = ((tasa * 0.02) as usize).max(8);
    let mut acumulado = Vec::with_capacity(z.len() + 1);
    acumulado.push(Complex64::default());
    for m in &z {
        let c = Complex64::new(m.re as f64, m.im as f64);
        acumulado.push(acumulado.last().unwrap() + c * c);
    }
    let mut d = Vec::with_capacity(z.len());
    let mut fase_previa = 0.0f64;
    for (i, m) in z.iter().enumerate() {
        let a = i.saturating_sub(ventana / 2);
        let b = (i + ventana / 2).min(z.len());
        let mut fase = (acumulado[b] - acumulado[a]).arg() / 2.0;
        while fase - fase_previa > std::f64::consts::FRAC_PI_2 {
            fase -= std::f64::consts::PI;
        }
        while fase - fase_previa < -std::f64::consts::FRAC_PI_2 {
            fase += std::f64::consts::PI;
        }
        fase_previa = fase;
        let (s, c) = fase.sin_cos();
        d.push(m.re as f64 * c + m.im as f64 * s);
    }

    // 3. Reloj de bits. Cada bit son dos mitades de signo contrario: el filtro adaptado resta la
    //    segunda mitad de la primera. Con suma acumulada se evalúa en cualquier instante.
    let mut suma = Vec::with_capacity(d.len() + 1);
    suma.push(0.0f64);
    for x in &d {
        suma.push(suma.last().unwrap() + x);
    }
    let tope = (d.len() - 1) as f64;
    let integral = |t: f64| -> f64 {
        let t = t.clamp(0.0, tope);
        let i = t.floor() as usize;
        suma[i] + (suma[i + 1] - suma[i]) * (t - i as f64)
    };
    let adaptado = |t: f64| -> f64 { 2.0 * integral(t + por_bit / 2.0) - integral(t) - integral(t + por_bit) };

    let bits_prueba = ((d.len() as f64 / por_bit) as usize).min(1500).saturating_sub(2);
    let mut inicio = 0.0;
    let mut mejor = -1.0;
    let mut tau = 0.0;
    while tau < por_bit {
        let energia: f64 = (0..bits_prueba).map(|k| adaptado(tau + k as f64 * por_bit).abs()).sum();
        if energia > mejor {
            mejor = energia;
            inicio = tau;
        }
        tau += 0.25;
    }

    let delta = por_bit / 8.0;
    let mut t = inicio;
    let mut signos = Vec::with_capacity((d.len() as f64 / por_bit) as usize + 1);
    while t + por_bit + delta < tope {
        signos.push(adaptado(t) > 0.0);
        // Adelantado contra atrasado: empuja el reloj hacia donde el filtro responde más.
        let (antes, despues) = (adaptado((t - delta).max(0.0)).abs(), adaptado(t + delta).abs());
        t += por_bit + 0.1 * (despues - antes) / (despues + antes + 1e-12);
    }
    // 4. Diferencial: un 1 es un cambio de signo. Así no importa si la portadora quedó invertida.
    signos.windows(2).map(|p| p[0] != p[1]).collect()
}

// ------------------------------------------------------------ bits a grupos

/// Los 10 bits de comprobación de una palabra de 16 (sin desplazamiento).
pub fn comprobacion(dato: u16) -> u32 {
    let mut reg = (dato as u32) << 10;
    for bit in (10..26).rev() {
        if reg & (1 << bit) != 0 {
            reg ^= POLINOMIO << (bit - 10);
        }
    }
    reg & 0x3FF
}

/// Qué bloque es (A, B, C, c = C', D) una palabra de 26 bits, si su comprobación cuadra.
fn tipo_de_bloque(palabra: u32) -> Option<char> {
    let resto = comprobacion((palabra >> 10) as u16) ^ (palabra & 0x3FF);
    DESPLAZAMIENTOS.iter().find(|(_, d)| *d == resto).map(|(t, _)| *t)
}

/// Un carácter del juego básico de RDS. Lo que no se conoce sale como «·».
fn caracter(b: u8) -> char {
    const ALTOS_80: [char; 32] = [
        'á', 'à', 'é', 'è', 'í', 'ì', 'ó', 'ò', 'ú', 'ù', 'Ñ', 'Ç', 'Ş', 'ß', '¡', 'Ĳ', 'â', 'ä', 'ê', 'ë', 'î', 'ï', 'ô', 'ö', 'û', 'ü', 'ñ', 'ç',
        'ş', 'ğ', 'ı', 'ĳ',
    ];
    const ALTOS_C0: [char; 10] = ['Á', 'À', 'É', 'È', 'Í', 'Ì', 'Ó', 'Ò', 'Ú', 'Ù'];
    match b {
        0x20..=0x7E => b as char,
        0x80..=0x9F => ALTOS_80[(b - 0x80) as usize],
        0xB9 => '¿',
        0xC0..=0xC9 => ALTOS_C0[(b - 0xC0) as usize],
        _ => '·',
    }
}

/// Nombre del tipo de programa según la tabla de América del Norte (RBDS), que es la que se usa
/// en México. Los números sin nombre quedan como número.
pub fn nombre_pty(pty: u8) -> &'static str {
    match pty {
        0 => "sin tipo",
        1 => "noticias",
        2 => "información",
        3 => "deportes",
        4 => "hablada",
        5 => "rock",
        6 => "rock clásico",
        7 => "éxitos adultos",
        8 => "rock suave",
        9 => "top 40",
        10 => "country",
        11 => "viejitas",
        12 => "suave",
        13 => "nostalgia",
        14 => "jazz",
        15 => "clásica",
        16 => "rhythm and blues",
        17 => "rhythm and blues suave",
        18 => "idioma extranjero",
        19 => "música religiosa",
        20 => "religiosa hablada",
        21 => "personalidad",
        22 => "pública",
        23 => "universitaria",
        24 => "hablada en español",
        25 => "música en español",
        26 => "hip hop",
        29 => "clima",
        30 => "prueba de emergencia",
        31 => "emergencia",
        _ => "sin nombre",
    }
}

/// Lo que se alcanzó a leer de una estación.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lectura {
    /// Código de identificación de la estación.
    pub pi: Option<u16>,
    /// Nombre de 8 caracteres, solo si llegaron sus cuatro partes.
    pub ps: Option<String>,
    pub pty: Option<u8>,
    /// Texto, hasta donde llegó (las partes que faltan quedan en blanco).
    pub rt: Option<String>,
    /// El último texto que llegó entero (todas sus partes hasta el fin de texto), si alguno.
    pub rt_completo: Option<String>,
    /// La bandera A/B del texto en curso: cambia cuando la estación manda un texto nuevo.
    pub rt_ab: Option<char>,
    /// La hora que manda la estación (grupo 4A), ya legible, si llegó.
    pub ct: Option<String>,
    /// Frecuencias alternativas de la misma estación (grupo 0A), en MHz.
    pub af_mhz: Vec<f64>,
    /// Grupos en los que al menos el bloque B llegó bien.
    pub grupos: usize,
    pub bloques_buenos: usize,
    pub bloques: usize,
    /// Cuántos grupos de cada tipo (0A, 2A, …).
    pub tipos: BTreeMap<String, usize>,
}

impl Lectura {
    /// Porcentaje de bloques que pasaron su comprobación.
    pub fn calidad(&self) -> f64 {
        if self.bloques == 0 {
            0.0
        } else {
            100.0 * self.bloques_buenos as f64 / self.bloques as f64
        }
    }

    pub fn hay_algo(&self) -> bool {
        self.pi.is_some() || self.grupos > 0
    }
}

/// Los cuatro bloques de un grupo ya alineado. `None` = ese bloque no pasó su comprobación.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bloques {
    pub a: Option<u16>,
    pub b: Option<u16>,
    pub c: Option<u16>,
    /// El bloque C llegó con el desplazamiento de C' (grupos versión B: repite el PI).
    pub c_prima: bool,
    pub d: Option<u16>,
}

/// Parte los bits en grupos. Primero busca en qué bit empiezan los grupos (donde más veces
/// cuadran A, B, C y D seguidos) y luego entrega cada grupo con los bloques que llegaron bien.
/// Sin un solo grupo completo no entrega nada: con ruido puro no se inventa.
pub fn alinear(bits: &[bool]) -> Vec<Bloques> {
    if bits.len() < 104 {
        return Vec::new();
    }
    // Tipo de bloque en cada posición, con una ventana deslizante de 26 bits.
    let mut tipos = vec![None; bits.len() - 25];
    let mut palabra = 0u32;
    for (i, b) in bits.iter().enumerate() {
        palabra = ((palabra << 1) | *b as u32) & 0x3FF_FFFF;
        if i >= 25 {
            tipos[i - 25] = tipo_de_bloque(palabra).map(|t| (t, palabra));
        }
    }
    let es = |i: usize, cuales: &[char]| tipos.get(i).copied().flatten().filter(|(t, _)| cuales.contains(t));
    let mut votos = [0usize; 104];
    for i in 0..tipos.len().saturating_sub(78) {
        if es(i, &['A']).is_some() && es(i + 26, &['B']).is_some() && es(i + 52, &['C', 'c']).is_some() && es(i + 78, &['D']).is_some() {
            votos[i % 104] += 1;
        }
    }
    let (fase, completos) = votos.iter().enumerate().max_by_key(|(_, v)| **v).map(|(f, v)| (f, *v)).unwrap_or((0, 0));
    if completos == 0 {
        return Vec::new();
    }
    let dato = |t: Option<(char, u32)>| t.map(|(_, p)| (p >> 10) as u16);
    let mut grupos = Vec::with_capacity(tipos.len() / 104 + 1);
    let mut i = fase;
    while i + 78 < tipos.len() {
        let c = es(i + 52, &['C', 'c']);
        grupos.push(Bloques { a: dato(es(i, &['A'])), b: dato(es(i + 26, &['B'])), c: dato(c), c_prima: c.is_some_and(|(t, _)| t == 'c'), d: dato(es(i + 78, &['D'])) });
        i += 104;
    }
    grupos
}

/// La fecha de un día juliano modificado (el que manda el grupo 4A), según el anexo G de la norma.
pub fn fecha_mjd(mjd: u32) -> Option<(i32, u32, u32)> {
    let mjd = mjd as f64;
    let y1 = ((mjd - 15078.2) / 365.25).floor();
    let m1 = ((mjd - 14956.1 - (y1 * 365.25).floor()) / 30.6001).floor();
    let dia = mjd - 14956.0 - (y1 * 365.25).floor() - (m1 * 30.6001).floor();
    let k = if m1 == 14.0 || m1 == 15.0 { 1.0 } else { 0.0 };
    let (anio, mes) = (y1 + k + 1900.0, m1 - 1.0 - k * 12.0);
    ((2000.0..2100.0).contains(&anio) && (1.0..=12.0).contains(&mes) && (1.0..=31.0).contains(&dia)).then_some((anio as i32, mes as u32, dia as u32))
}

/// Frecuencias alternativas que se guardan como mucho (la norma permite 25).
pub const MAX_AF: usize = 25;

/// Junta lo que va llegando de una estación, grupo por grupo. Sirve igual para unos segundos ya
/// grabados (`grupos_de_bits`) que para el flujo en vivo de la señal fija (`Vivo`).
#[derive(Debug, Clone)]
pub struct Acumulador {
    pis: BTreeMap<u16, usize>,
    ptys: BTreeMap<u8, usize>,
    ps: [Option<[u8; 2]>; 4],
    rt: [Option<u8>; 64],
    rt_bandera: Option<bool>,
    rt_fin: usize,
    /// El texto en curso es de versión B (32 caracteres como mucho).
    rt_corto: bool,
    rt_completo: Option<String>,
    ct: Option<String>,
    /// En centenas de kHz (875 = 87.5 MHz).
    af: std::collections::BTreeSet<u16>,
    grupos: usize,
    bloques_buenos: usize,
    bloques: usize,
    tipos: BTreeMap<String, usize>,
}

impl Default for Acumulador {
    fn default() -> Self {
        Acumulador {
            pis: BTreeMap::new(),
            ptys: BTreeMap::new(),
            ps: [None; 4],
            rt: [None; 64],
            rt_bandera: None,
            rt_fin: 64,
            rt_corto: false,
            rt_completo: None,
            ct: None,
            af: Default::default(),
            grupos: 0,
            bloques_buenos: 0,
            bloques: 0,
            tipos: BTreeMap::new(),
        }
    }
}

impl Acumulador {
    pub fn grupo(&mut self, g: &Bloques) {
        self.bloques += 4;
        self.bloques_buenos += [g.a.is_some(), g.b.is_some(), g.c.is_some(), g.d.is_some()].iter().filter(|x| **x).count();
        if let Some(pi) = g.a {
            *self.pis.entry(pi).or_default() += 1;
        }
        let Some(b) = g.b else { return };
        self.grupos += 1;
        let (tipo, version_b) = (b >> 12, b & 0x800 != 0);
        *self.tipos.entry(format!("{tipo}{}", if version_b { 'B' } else { 'A' })).or_default() += 1;
        *self.ptys.entry(((b >> 5) & 0x1F) as u8).or_default() += 1;
        // En la versión B el bloque C repite el PI.
        if let (true, true, Some(p)) = (version_b, g.c_prima, g.c) {
            *self.pis.entry(p).or_default() += 1;
        }
        let c = if g.c_prima { None } else { g.c };
        match (tipo, version_b) {
            (0, _) => {
                if let Some(d) = g.d {
                    self.ps[(b & 3) as usize] = Some(d.to_be_bytes());
                }
                // Versión A: el bloque C trae dos frecuencias alternativas (códigos 1 a 204).
                if let (false, Some(c)) = (version_b, c) {
                    for codigo in c.to_be_bytes() {
                        if (1..=204).contains(&codigo) && self.af.len() < MAX_AF {
                            self.af.insert(875 + codigo as u16);
                        }
                    }
                }
            }
            (2, _) => self.texto(b, version_b, c, g.d),
            (4, false) => {
                if let (Some(c), Some(d)) = (c, g.d) {
                    self.hora(b, c, d);
                }
            }
            _ => {}
        }
    }

    fn texto(&mut self, b: u16, version_b: bool, c: Option<u16>, d: Option<u16>) {
        let bandera = b & 0x10 != 0;
        if self.rt_bandera != Some(bandera) || self.rt_corto != version_b {
            // Cambió el texto: lo anterior ya no vale.
            self.rt = [None; 64];
            self.rt_fin = 64;
            self.rt_bandera = Some(bandera);
            self.rt_corto = version_b;
        }
        let parte = (b & 0xF) as usize;
        let mut poner = |pos: usize, palabra: Option<u16>| {
            if let Some(p) = palabra {
                for (k, byte) in p.to_be_bytes().into_iter().enumerate() {
                    if byte == 0x0D {
                        self.rt_fin = self.rt_fin.min(pos + k);
                    }
                    self.rt[pos + k] = Some(byte);
                }
            }
        };
        if version_b {
            poner(parte * 2, d);
        } else {
            poner(parte * 4, c);
            poner(parte * 4 + 2, d);
        }
        // ¿Ya llegó entero? Todas sus partes hasta el fin de texto (o hasta el tope).
        let fin = self.rt_fin.min(if self.rt_corto { 32 } else { 64 });
        if fin > 0 && self.rt[..fin].iter().all(|c| c.is_some()) {
            let texto: String = self.rt[..fin].iter().map(|c| c.map_or(' ', caracter)).collect();
            let texto = texto.trim().to_string();
            if !texto.is_empty() {
                self.rt_completo = Some(texto);
            }
        }
    }

    /// Grupo 4A: día juliano modificado, hora y minuto en UTC y el desfase local en medias horas.
    fn hora(&mut self, b: u16, c: u16, d: u16) {
        let mjd = ((b as u32 & 3) << 15) | (c as u32 >> 1);
        let hora = ((c & 1) << 4) | (d >> 12);
        let minuto = (d >> 6) & 0x3F;
        let medias = (d & 0x1F) as i32;
        let signo = if d & 0x20 != 0 { '-' } else { '+' };
        if hora > 23 || minuto > 59 || medias > 28 {
            return;
        }
        if let Some((anio, mes, dia)) = fecha_mjd(mjd) {
            self.ct = Some(format!("{anio:04}-{mes:02}-{dia:02} {hora:02}:{minuto:02} UTC (local UTC{signo}{:02}:{:02})", medias / 2, (medias % 2) * 30));
        }
    }

    pub fn lectura(&self) -> Lectura {
        let mas_votado = |m: &BTreeMap<u16, usize>| m.iter().max_by_key(|(_, v)| **v).map(|(k, _)| *k);
        let ps = self.ps.iter().all(|p| p.is_some()).then(|| self.ps.iter().flatten().flatten().map(|b| caracter(*b)).collect());
        let rt = if self.rt.iter().any(|c| c.is_some()) {
            let texto: String = self.rt[..self.rt_fin].iter().map(|c| c.map_or(' ', caracter)).collect();
            let texto = texto.trim_end().to_string();
            (!texto.trim().is_empty()).then_some(texto)
        } else {
            None
        };
        Lectura {
            pi: mas_votado(&self.pis),
            ps,
            pty: self.ptys.iter().max_by_key(|(_, v)| **v).map(|(k, _)| *k),
            rt,
            rt_completo: self.rt_completo.clone(),
            rt_ab: self.rt_bandera.map(|b| if b { 'B' } else { 'A' }),
            ct: self.ct.clone(),
            af_mhz: self.af.iter().map(|f| *f as f64 / 10.0).collect(),
            grupos: self.grupos,
            bloques_buenos: self.bloques_buenos,
            bloques: self.bloques,
            tipos: self.tipos.clone(),
        }
    }
}

/// Arma la lectura de una estación a partir de sus bits (unos segundos ya capturados).
pub fn grupos_de_bits(bits: &[bool]) -> Lectura {
    let mut a = Acumulador::default();
    for g in alinear(bits) {
        a.grupo(&g);
    }
    a.lectura()
}

// ------------------------------------------------------------------ en vivo

/// Cada cuánto se decodifica lo que llegó de la señal compuesta en vivo. Con dos segundos caben
/// unos 22 grupos: alcanza para el nombre y para avanzar el texto.
pub const TRAMO_S: f64 = 2.0;
/// Tramos con los que se calcula la calidad en vivo (~10 s).
const TRAMOS_CALIDAD: usize = 5;

/// El RDS de la estación en la que el receptor está quieto, decodificado del mismo flujo que ya
/// se demodula para el sonido: se le va dando la señal compuesta y cada `TRAMO_S` segundos
/// decodifica lo juntado y lo suma a lo que ya sabía de la estación.
pub struct Vivo {
    tasa_mpx: f64,
    pendiente: Vec<f32>,
    acumulador: Acumulador,
    calidades: std::collections::VecDeque<(usize, usize)>,
    pub tramos: u64,
}

impl Vivo {
    pub fn nuevo(tasa_mpx: f64) -> Vivo {
        Vivo { tasa_mpx, pendiente: Vec::new(), acumulador: Acumulador::default(), calidades: Default::default(), tramos: 0 }
    }

    /// Agrega señal compuesta (radianes por muestra, a `tasa_mpx`). Devuelve `true` si se cerró
    /// un tramo y hay lectura nueva.
    pub fn alimentar(&mut self, mpx: &[f32]) -> bool {
        self.pendiente.extend_from_slice(mpx);
        if (self.pendiente.len() as f64) < TRAMO_S * self.tasa_mpx {
            return false;
        }
        let (buenos, total) = (self.acumulador.bloques_buenos, self.acumulador.bloques);
        for g in alinear(&bits_de_mpx(&self.pendiente, self.tasa_mpx)) {
            self.acumulador.grupo(&g);
        }
        self.pendiente.clear();
        // Un tramo sin un solo grupo alineado cuenta como todo perdido: la calidad cae.
        let esperados = 4 * (TRAMO_S * BITS_POR_SEGUNDO / 104.0) as usize;
        let total = (self.acumulador.bloques - total).max(esperados);
        self.calidades.push_back((self.acumulador.bloques_buenos - buenos, total));
        while self.calidades.len() > TRAMOS_CALIDAD {
            self.calidades.pop_front();
        }
        self.tramos += 1;
        true
    }

    /// Lo que se sabe de la estación. Los bloques (y con ellos `calidad()`) son los de los
    /// últimos tramos, no los de toda la estancia.
    pub fn lectura(&self) -> Lectura {
        let mut l = self.acumulador.lectura();
        let (buenos, total) = self.calidades.iter().fold((0, 0), |(b, t), (x, y)| (b + x, t + y));
        l.bloques_buenos = buenos;
        l.bloques = total;
        l
    }
}

// ------------------------------------------------------------- para probar

/// Un ciclo de grupos de una estación inventada: cuatro 0A con el nombre y los 2A del texto.
/// Lo usa la fuente sintética (`dogma --sintetico 98.5:30:rds`) para probar sin radio; no se
/// transmite nada.
pub fn ciclo_de_prueba(pi: u16, pty: u16, ps: &[u8; 8], rt: &[u8]) -> Vec<bool> {
    let bloque = |dato: u16, desplazamiento: u32| ((dato as u32) << 10) | (comprobacion(dato) ^ desplazamiento);
    let grupo = |b: u16, c: u16, d: u16| -> Vec<bool> {
        [bloque(pi, 0x0FC), bloque(b, 0x198), bloque(c, 0x168), bloque(d, 0x1B4)].iter().flat_map(|p| (0..26).rev().map(move |i| p >> i & 1 == 1)).collect()
    };
    let mut texto = rt.iter().copied().take(63).collect::<Vec<_>>();
    texto.push(0x0D);
    while texto.len() % 4 != 0 {
        texto.push(b' ');
    }
    let mut ciclo = Vec::new();
    for s in 0..4u16 {
        ciclo.extend(grupo(pty << 5 | s, 0xE0E0, u16::from_be_bytes([ps[2 * s as usize], ps[2 * s as usize + 1]])));
    }
    for (s, cuatro) in texto.chunks(4).enumerate() {
        ciclo.extend(grupo(2 << 12 | pty << 5 | s as u16, u16::from_be_bytes([cuatro[0], cuatro[1]]), u16::from_be_bytes([cuatro[2], cuatro[3]])));
    }
    ciclo
}

/// La banda de FM de radiodifusión, donde hay RDS (MHz).
pub const BANDA_FM_MHZ: (f64, f64) = (87.5, 108.0);

/// ¿Puede haber RDS en esta frecuencia?
pub fn en_banda_fm(hz: f64) -> bool {
    (BANDA_FM_MHZ.0 * 1e6 - 50e3..=BANDA_FM_MHZ.1 * 1e6 + 50e3).contains(&hz)
}

/// La clave con la que se guarda una estación: su frecuencia redondeada a 100 kHz, en Hz.
pub fn clave_hz(hz: f64) -> i64 {
    ((hz / 1e5).round() * 1e5) as i64
}

/// El RDS en vivo de la señal fija, como se publica en el tablero.
#[derive(Debug, Clone, PartialEq)]
pub struct EnVivo {
    /// La frecuencia de la señal fija.
    pub hz: f64,
    pub lectura: Lectura,
    /// Desde cuándo (hora Unix) se lee algo de esta estación.
    pub desde: i64,
    /// Cuándo llegó el último grupo bueno.
    pub ultima: i64,
}

impl EnVivo {
    /// Hay algo que mostrar: el código de la estación o su nombre.
    pub fn hay_algo(&self) -> bool {
        self.lectura.pi.is_some() || self.lectura.ps.is_some()
    }
}

/// Topes de largo del texto RDS que viaja a las interfaces (el de la norma; nada más largo es RDS).
pub const MAX_PS: usize = 8;
pub const MAX_RT: usize = 64;

/// Un texto del aire listo para mostrar: sin caracteres de control y con su tope.
pub fn del_aire(texto: &str, tope: usize) -> String {
    texto.chars().map(|c| if c.is_control() { ' ' } else { c }).take(tope).collect::<String>().trim().to_string()
}

// ---------------------------------------------------------------- con radio

/// Lo que dio escuchar una estación.
#[derive(Debug, Clone)]
pub struct Escucha {
    pub hz: f64,
    /// Ver `Frente::senal_db`.
    pub senal_db: f64,
    /// `None` = no se intentó porque no había estación.
    pub lectura: Option<Lectura>,
}

/// Menos que esto dentro del canal y se da por vacío sin gastar los segundos de escucha.
pub const SENAL_MINIMA_DB: f64 = 2.0;

/// Sintoniza una estación de FM, la escucha `segundos` y decodifica su RDS. Antes prueba un
/// instante: si en el canal no hay más que ruido, no sigue.
pub fn escuchar(fuente: &mut dyn FuenteIq, hz: f64, segundos: f64, seguir: &dyn Fn() -> bool) -> Result<Escucha> {
    let tasa = fuente.tasa();
    // La estación queda a un octavo de la tasa del centro: lejos del pico de continua del receptor.
    let desfase = tasa / 8.0;
    fuente.sintonizar(hz - desfase)?;
    let mut bloque = vec![Complex32::default(); 1 << 16];
    let mut frente = Frente::nuevo(tasa, desfase);
    let mut mpx = Vec::with_capacity((segundos * TASA_MPX_HZ) as usize + 1024);
    let total = (segundos * tasa) as usize;
    let prueba = (0.15 * tasa) as usize;
    let mut leidas = 0;
    while leidas < total && seguir() {
        fuente.leer(&mut bloque)?;
        frente.procesar(&bloque, &mut mpx);
        leidas += bloque.len();
        if leidas >= prueba && leidas - bloque.len() < prueba && frente.senal_db() < SENAL_MINIMA_DB {
            return Ok(Escucha { hz, senal_db: frente.senal_db(), lectura: None });
        }
    }
    let lectura = grupos_de_bits(&bits_de_mpx(&mpx, frente.tasa_mpx()));
    Ok(Escucha { hz, senal_db: frente.senal_db(), lectura: Some(lectura) })
}

/// La línea de descripción con la que se registra una estación.
pub fn descripcion(l: &Lectura, mhz: f64) -> String {
    let mut partes = Vec::new();
    if let Some(ps) = &l.ps {
        partes.push(format!("«{}»", ps.trim()));
    }
    partes.push(format!("{mhz:.1} MHz"));
    if let Some(p) = l.pty.filter(|p| *p != 0) {
        partes.push(format!("{} (PTY {p})", nombre_pty(p)));
    }
    if let Some(rt) = &l.rt {
        partes.push(format!("texto: {}", rt.trim()));
    }
    partes.join(" · ")
}

/// Una fila por estación, en Markdown.
pub fn tabla(filas: &[(Escucha, String)], segundos: f64, cuando: &str) -> String {
    let mut t = format!(
        "# Estaciones de FM: datos digitales (RDS)\n\nEscuchadas el {cuando}, {segundos:.0} s cada una. «Señal» es cuánto destaca el canal sobre el resto de lo que ve \
         el receptor (0 = solo ruido). «Bloques» es el porcentaje que llegó sin errores.\n\n\
         | MHz | Estación (catálogo) | Señal dB | PI | Nombre (PS) | Tipo | Bloques | Texto |\n|---|---|---|---|---|---|---|---|\n"
    );
    for (e, nombre) in filas {
        let mhz = e.hz / 1e6;
        let fila = match &e.lectura {
            None => format!("| {mhz:.1} | {nombre} | {:.1} | — | — | — | — | sin señal |\n", e.senal_db),
            Some(l) if !l.hay_algo() => format!("| {mhz:.1} | {nombre} | {:.1} | — | — | — | 0 % | hay estación, sin RDS legible |\n", e.senal_db),
            Some(l) => format!(
                "| {mhz:.1} | {nombre} | {:.1} | {} | {} | {} | {:.0} % | {} |\n",
                e.senal_db,
                l.pi.map_or("—".into(), |p| format!("{p:04X}")),
                l.ps.as_deref().map_or("—".into(), |p| p.trim().replace('|', "/")),
                l.pty.filter(|p| *p != 0).map_or("—".into(), |p| format!("{} ({p})", nombre_pty(p))),
                l.calidad(),
                l.rt.as_deref().map_or("—".into(), |r| r.trim().replace('|', "/")),
            ),
        };
        t.push_str(&fila);
    }
    let con = filas.iter().filter(|(e, _)| e.lectura.as_ref().is_some_and(|l| l.hay_algo())).count();
    t.push_str(&format!("\n{con} de {} con RDS leído.\n", filas.len()));
    t
}
