//! RDS con una estación de FM fabricada aquí: sonido, piloto de 19 kHz y la subportadora de
//! 57 kHz con grupos conocidos. El decodificador debe devolver lo mismo que se metió.

use dogma::fuente::FuenteIq;
use dogma::rds::{comprobacion, descripcion, escuchar, grupos_de_bits, tabla, Lectura, BITS_POR_SEGUNDO};
use num_complex::Complex32;
use std::f64::consts::TAU;

const DESPLAZAMIENTOS: [u32; 5] = [0x0FC, 0x198, 0x168, 0x350, 0x1B4]; // A B C C' D

fn bloque(dato: u16, cual: usize) -> u32 {
    ((dato as u32) << 10) | (comprobacion(dato) ^ DESPLAZAMIENTOS[cual])
}

fn grupo(pi: u16, b: u16, c: u16, d: u16) -> Vec<bool> {
    let c_cual = if b & 0x800 != 0 { 3 } else { 2 };
    [bloque(pi, 0), bloque(b, 1), bloque(c, c_cual), bloque(d, 4)].iter().flat_map(|p| (0..26).rev().map(move |i| p >> i & 1 == 1)).collect()
}

/// Grupos 0A con el nombre y 2A con el texto, repetidos hasta llenar `segundos`.
fn emision(pi: u16, pty: u16, ps: &[u8; 8], rt: &[u8], segundos: f64) -> Vec<bool> {
    let mut texto = rt.to_vec();
    texto.push(0x0D);
    while texto.len() % 4 != 0 {
        texto.push(b' ');
    }
    let mut ciclo = Vec::new();
    for s in 0..4u16 {
        ciclo.extend(grupo(pi, pty << 5 | s, 0xE0E0, u16::from_be_bytes([ps[2 * s as usize], ps[2 * s as usize + 1]])));
    }
    for (s, cuatro) in texto.chunks(4).enumerate() {
        ciclo.extend(grupo(pi, 2 << 12 | pty << 5 | s as u16, u16::from_be_bytes([cuatro[0], cuatro[1]]), u16::from_be_bytes([cuatro[2], cuatro[3]])));
    }
    let total = (segundos * BITS_POR_SEGUNDO) as usize;
    ciclo.iter().copied().cycle().take(total).collect()
}

/// Una estación de FM con ruido. `cnr_db`: portadora sobre el ruido de todo el ancho muestreado.
/// `error_ppm`: cuánto se equivoca el reloj del receptor.
struct Estacion {
    hz: f64,
    tasa: f64,
    /// Signo de cada bit ya con la codificación diferencial (un 1 cambia el signo).
    signos: Vec<f64>,
    amplitud: f64,
    error: f64,
    desfase: f64,
    n: u64,
    fase: f64,
    rng: u64,
}

impl Estacion {
    fn nueva(hz: f64, tasa: f64, bits: &[bool], cnr_db: f64, error_ppm: f64) -> Self {
        let mut signo = 1.0;
        let signos = bits
            .iter()
            .map(|b| {
                if *b {
                    signo = -signo;
                }
                signo
            })
            .collect();
        Estacion { hz, tasa, signos, amplitud: 10f64.powf(cnr_db / 20.0), error: 1.0 + error_ppm * 1e-6, desfase: 0.0, n: 0, fase: 0.0, rng: 0x5EED }
    }

    fn uniforme(&mut self) -> f64 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        ((self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

impl FuenteIq for Estacion {
    fn nombre(&self) -> String {
        "estación de prueba".into()
    }
    fn tasa(&self) -> f64 {
        self.tasa
    }
    fn sintonizar(&mut self, hz: f64) -> anyhow::Result<()> {
        self.desfase = self.hz - hz;
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> anyhow::Result<()> {
        let hay = self.desfase.abs() < self.tasa / 2.0;
        for m in buf.iter_mut() {
            // El tiempo del transmisor, visto con el reloj (algo errado) del receptor.
            let t = self.n as f64 / self.tasa * self.error;
            let medio = (t * BITS_POR_SEGUNDO * 2.0) as usize;
            let mut mpx = 0.35 * (TAU * 1000.0 * t).sin() + 0.09 * (TAU * 19_000.0 * t).sin();
            if let Some(signo) = self.signos.get(medio / 2) {
                // Cada bit va en dos mitades de signo contrario.
                mpx += 0.04 * signo * if medio % 2 == 0 { 1.0 } else { -1.0 } * (TAU * 57_000.0 * t).sin();
            }
            self.fase = (self.fase + TAU * (self.desfase + 75_000.0 * mpx) / self.tasa) % TAU;
            let r = (-self.uniforme().ln()).sqrt();
            let a = TAU * self.uniforme();
            let (mut re, mut im) = (r * a.cos(), r * a.sin());
            if hay {
                re += self.amplitud * self.fase.cos();
                im += self.amplitud * self.fase.sin();
            }
            *m = Complex32::new(re as f32, im as f32);
            self.n += 1;
        }
        Ok(())
    }
}

const TASA: f64 = 2_048_000.0;
const PS: &[u8; 8] = b"DOGMA FM";
const RT: &[u8] = b"Central Dogma: prueba de texto \x82 \x9A";

fn escucha(cnr_db: f64, error_ppm: f64, segundos: f64) -> (f64, Option<Lectura>) {
    let bits = emision(0x1A2B, 25, PS, RT, segundos + 1.0);
    let mut e = Estacion::nueva(98.5e6, TASA, &bits, cnr_db, error_ppm);
    let r = escuchar(&mut e, 98.5e6, segundos, &|| true).unwrap();
    (r.senal_db, r.lectura)
}

#[test]
fn los_bits_sin_radio_dan_nombre_y_texto() {
    // Solo la parte de bloques y grupos, con basura antes para que tenga que encontrar el inicio.
    let mut bits = vec![true, false, false, true, true, true, false];
    bits.extend(emision(0x1A2B, 25, PS, RT, 3.0));
    let l = grupos_de_bits(&bits);
    assert_eq!(l.pi, Some(0x1A2B));
    assert_eq!(l.ps.as_deref(), Some("DOGMA FM"));
    assert_eq!(l.pty, Some(25));
    assert_eq!(l.rt.as_deref(), Some("Central Dogma: prueba de texto é ñ"), "con acentos del juego de RDS y cortado en el fin de texto");
    assert!(l.calidad() > 99.0 && l.tipos["0A"] > 3 && l.tipos["2A"] > 3, "{l:?}");
    // Un bit volteado tira ese bloque, no el resto.
    let mut rotos = bits.clone();
    rotos[7 + 104 * 2 + 30] ^= true;
    let r = grupos_de_bits(&rotos);
    assert_eq!((r.pi, r.ps.as_deref()), (Some(0x1A2B), Some("DOGMA FM")));
    assert_eq!(r.bloques_buenos, l.bloques_buenos - 1);
    // Ruido puro: nada, y sin inventar.
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let ruido: Vec<bool> = (0..20_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x & 1 == 1
        })
        .collect();
    assert_eq!(grupos_de_bits(&ruido), Lectura::default());
    assert_eq!(grupos_de_bits(&[]), Lectura::default());
}

#[test]
fn una_estacion_fuerte_entrega_su_rds() {
    // Reloj del receptor 40 ppm fuera: el de bits y la subportadora llegan corridos.
    let (senal, l) = escucha(25.0, 40.0, 4.0);
    let l = l.expect("hay estación");
    assert!(senal > 5.0, "señal {senal:.1}");
    assert_eq!(l.pi, Some(0x1A2B), "{l:?}");
    assert_eq!(l.ps.as_deref(), Some("DOGMA FM"), "{l:?}");
    assert_eq!(l.rt.as_deref(), Some("Central Dogma: prueba de texto é ñ"), "{l:?}");
    assert!(l.calidad() > 95.0, "calidad {:.0} %", l.calidad());
    let d = descripcion(&l, 98.5);
    assert_eq!(d, "«DOGMA FM» · 98.5 MHz · música en español (PTY 25) · texto: Central Dogma: prueba de texto é ñ");
}

#[test]
fn una_estacion_debil_no_inventa() {
    // Apenas sobre el ruido: puede leer poco o nada, pero lo que lea debe ser cierto.
    let (_, l) = escucha(3.0, -30.0, 3.0);
    if let Some(l) = l {
        assert!(l.pi.is_none() || l.pi == Some(0x1A2B), "{l:?}");
        assert!(l.ps.is_none() || l.ps.as_deref() == Some("DOGMA FM"), "{l:?}");
    }
}

#[test]
fn sin_estacion_no_gasta_la_escucha() {
    let bits = emision(0x1A2B, 25, PS, RT, 1.0);
    let mut e = Estacion::nueva(98.5e6, TASA, &bits, 25.0, 0.0);
    let t0 = std::time::Instant::now();
    // 101.7: ahí la fuente solo da ruido.
    let r = escuchar(&mut e, 101.7e6, 30.0, &|| true).unwrap();
    assert!(r.lectura.is_none() && r.senal_db < 2.0, "{r:?}");
    assert!(e.n < (0.5 * TASA) as u64, "leyó {} muestras", e.n);
    let _ = t0;
    let texto = tabla(&[(r, "Vacía".into())], 30.0, "hoy");
    assert!(texto.contains("| 101.7 | Vacía |") && texto.contains("sin señal") && texto.contains("0 de 1"), "{texto}");
}
