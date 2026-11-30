//! RDS: los datos digitales que una estación de FM manda junto con el sonido (subportadora de
//! 57 kHz, 1187.5 bit/s). De ahí salen el código de la estación (PI), su nombre (PS), el tipo de
//! programa (PTY) y el texto que va cambiando (RT). Son datos públicos de radiodifusión.
//!
//! El camino: IQ → canal de la estación → discriminador de FM (la señal compuesta, «MPX») →
//! bajar los 57 kHz a cero → recuperar la portadora y el reloj de bits → bloques de 26 bits con
//! su comprobación → grupos. Se trabaja sobre unos segundos ya capturados, no en vivo.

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

/// Arma los grupos a partir de los bits. Primero busca en qué bit empiezan los grupos (donde más
/// veces cuadran A, B, C y D seguidos) y luego aprovecha cada bloque que llegue bien.
pub fn grupos_de_bits(bits: &[bool]) -> Lectura {
    let mut lectura = Lectura::default();
    if bits.len() < 104 {
        return lectura;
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
        return lectura;
    }

    let mut pis: BTreeMap<u16, usize> = BTreeMap::new();
    let mut ptys: BTreeMap<u8, usize> = BTreeMap::new();
    let mut ps = [None::<[u8; 2]>; 4];
    let mut rt = [None::<u8>; 64];
    let mut rt_bandera = None;
    let mut rt_fin = 64;
    let mut i = fase;
    while i + 78 < tipos.len() {
        let dato = |t: Option<(char, u32)>| t.map(|(_, p)| (p >> 10) as u16);
        let (a, b, c, d) = (dato(es(i, &['A'])), dato(es(i + 26, &['B'])), es(i + 52, &['C', 'c']), dato(es(i + 78, &['D'])));
        lectura.bloques += 4;
        lectura.bloques_buenos += [a.is_some(), b.is_some(), c.is_some(), d.is_some()].iter().filter(|x| **x).count();
        i += 104;
        if let Some(pi) = a {
            *pis.entry(pi).or_default() += 1;
        }
        let Some(b) = b else { continue };
        lectura.grupos += 1;
        let (tipo, version_b) = (b >> 12, b & 0x800 != 0);
        *lectura.tipos.entry(format!("{tipo}{}", if version_b { 'B' } else { 'A' })).or_default() += 1;
        *ptys.entry(((b >> 5) & 0x1F) as u8).or_default() += 1;
        // En la versión B el bloque C repite el PI.
        if let (true, Some(('c', p))) = (version_b, c) {
            *pis.entry((p >> 10) as u16).or_default() += 1;
        }
        let c = dato(c);
        match (tipo, version_b) {
            (0, _) => {
                if let Some(d) = d {
                    ps[(b & 3) as usize] = Some(d.to_be_bytes());
                }
            }
            (2, _) => {
                let bandera = b & 0x10 != 0;
                if rt_bandera != Some(bandera) {
                    // Cambió el texto: lo anterior ya no vale.
                    rt = [None; 64];
                    rt_fin = 64;
                    rt_bandera = Some(bandera);
                }
                let parte = (b & 0xF) as usize;
                let mut poner = |pos: usize, palabra: Option<u16>| {
                    if let Some(p) = palabra {
                        for (k, byte) in p.to_be_bytes().into_iter().enumerate() {
                            if byte == 0x0D {
                                rt_fin = rt_fin.min(pos + k);
                            }
                            rt[pos + k] = Some(byte);
                        }
                    }
                };
                if version_b {
                    poner(parte * 2, d);
                } else {
                    poner(parte * 4, c);
                    poner(parte * 4 + 2, d);
                }
            }
            _ => {}
        }
    }
    let mas_votado = |m: &BTreeMap<u16, usize>| m.iter().max_by_key(|(_, v)| **v).map(|(k, _)| *k);
    lectura.pi = mas_votado(&pis);
    lectura.pty = ptys.iter().max_by_key(|(_, v)| **v).map(|(k, _)| *k);
    if ps.iter().all(|p| p.is_some()) {
        lectura.ps = Some(ps.iter().flatten().flatten().map(|b| caracter(*b)).collect());
    }
    if rt.iter().any(|c| c.is_some()) {
        let texto: String = rt[..rt_fin].iter().map(|c| c.map_or(' ', caracter)).collect();
        let texto = texto.trim_end().to_string();
        if !texto.trim().is_empty() {
            lectura.rt = Some(texto);
        }
    }
    lectura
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
