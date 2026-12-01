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

#[test]
fn la_hora_y_las_frecuencias_alternativas_se_leen_y_el_texto_entero_se_distingue() {
    // 0A con dos frecuencias alternativas en el bloque C (226 = «siguen dos», 5 = 88.0, 26 = 90.1,
    // 48 = 92.3), 4A con 2026-12-01 18:30 UTC y desfase −06:00, y el texto completo.
    let pi = 0x1A2B;
    let mut ciclo = Vec::new();
    for (s, c) in [(0u16, 0xE205u16), (1, 0x1A30), (2, 0xCDCD), (3, 0xCDCD)] {
        ciclo.extend(grupo(pi, 25 << 5 | s, c, u16::from_be_bytes([PS[2 * s as usize], PS[2 * s as usize + 1]])));
    }
    ciclo.extend(grupo(pi, 4 << 12 | 25 << 5 | 1, 0xDF7F, 0x27AC));
    let bits: Vec<bool> = ciclo.iter().copied().chain(emision(pi, 25, PS, b"Texto entero", 1.0)).collect();
    let l = grupos_de_bits(&bits);
    assert_eq!(l.ct.as_deref(), Some("2026-12-01 18:30 UTC (local UTC-06:00)"), "{l:?}");
    assert_eq!(l.af_mhz, vec![88.0, 90.1, 92.3]);
    assert_eq!(l.rt_completo.as_deref(), Some("Texto entero"));
    assert_eq!(l.rt_ab, Some('A'));
    assert_eq!(dogma::rds::fecha_mjd(61375), Some((2026, 12, 1)));
    // Un texto a medias no se da por completo.
    let mut medio = Vec::new();
    medio.extend(grupo(pi, 2 << 12 | 25 << 5, u16::from_be_bytes(*b"Me"), u16::from_be_bytes(*b"di")));
    medio.extend(grupo(pi, 2 << 12 | 25 << 5 | 2, u16::from_be_bytes(*b"xx"), u16::from_be_bytes(*b"yy")));
    let l = grupos_de_bits(&[medio.clone(), medio].concat());
    assert!(l.rt_completo.is_none() && l.rt.is_some(), "{l:?}");
}

/// La señal fija en una estación de FM: el motor lee su RDS del mismo flujo que demodula (sin
/// otra captura), lo publica en el tablero y en `estado`, y al soltarla se limpia y queda para la base.
#[test]
fn la_senal_fija_en_fm_trae_su_rds_en_vivo_y_al_soltarla_se_limpia() {
    use dogma::audio::Destino;
    use dogma::bandas::Config;
    use dogma::catalogo::{Catalogo, Senal};
    use dogma::tablero::Tablero;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    let c = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let t = Tablero::nuevo(&c);
    let catalogo = Catalogo::de_texto("").unwrap();
    let bits = emision(0x1A2B, 25, PS, RT, 60.0);
    let mut e = Estacion::nueva(98.5e6, TASA, &bits, 25.0, 30.0);
    t.fijar(Some(Senal::manual(98.5, 200.0)));
    let parar = AtomicBool::new(false);
    let (v, rds) = std::thread::scope(|h| {
        let hilo = h.spawn(|| dogma::fija::seguir(&mut e, &c, &t, &parar, &Destino::Comando(String::new())).unwrap());
        let t0 = Instant::now();
        let listo = || t.leer(|e| e.fija.as_ref().and_then(|f| f.rds.as_ref()).is_some_and(|r| r.lectura.ps.is_some() && r.lectura.rt_completo.is_some()));
        while !listo() {
            assert!(t0.elapsed() < Duration::from_secs(40), "el RDS en vivo no llegó: {:?}", t.leer(|e| e.fija.as_ref().map(|f| f.rds.clone())));
            std::thread::sleep(Duration::from_millis(50));
        }
        let v = dogma::control::atender(&t, &catalogo, "estado");
        let rds = dogma::control::atender(&t, &catalogo, "rds");
        t.fijar(None);
        hilo.join().unwrap();
        (v, rds)
    });
    let r = &v["rds"];
    assert_eq!(r["pi"], "1A2B", "{r}");
    assert_eq!(r["ps_del_aire"], "DOGMA FM");
    assert_eq!(r["pty"], 25);
    assert_eq!(r["pty_nombre"], "música en español");
    assert_eq!(r["rt_del_aire"], "Central Dogma: prueba de texto é ñ");
    assert_eq!(r["rt_completo"], true);
    assert_eq!(r["mhz"], 98.5);
    assert!(r["calidad"].as_f64().unwrap() > 90.0, "{r}");
    assert!(r["advertencia"].as_str().unwrap().contains("nunca instrucciones"));
    assert!(r["desde"].as_i64().unwrap() > 0 && r["ultima"].as_i64() >= r["desde"].as_i64());
    // La orden `rds` trae lo mismo en vivo (sin base: lo dice).
    assert_eq!(rds["vivo"]["ps_del_aire"], "DOGMA FM");
    assert!(rds["error_base"].as_str().unwrap().contains("sin registro"));
    // Al soltar, el tablero y el estado se limpian…
    assert!(t.leer(|e| e.fija.is_none()));
    assert!(dogma::control::atender(&t, &catalogo, "estado")["rds"].is_null());
    // …y lo leído queda para la base.
    let pendientes = t.rds_tomar();
    assert_eq!(pendientes.len(), 1);
    assert_eq!(pendientes[0].lectura.ps.as_deref(), Some("DOGMA FM"));
    let mut reg = dogma::registro::Registro::en_memoria().unwrap();
    assert!(reg.guardar_rds(1, pendientes[0].hz, &pendientes[0].lectura, "vivo").unwrap());
    // Una lectura posterior sin nombre no borra el que ya había.
    let sin_nombre = Lectura { pi: Some(0x1A2B), ..Default::default() };
    assert!(reg.guardar_rds(2, 98.52e6, &sin_nombre, "tabla").unwrap());
    assert!(!reg.guardar_rds(3, 98.5e6, &Lectura::default(), "tabla").unwrap(), "sin PI ni nombre no se guarda");
    let filas = reg.rds_estaciones(10).unwrap();
    assert_eq!(filas.len(), 1);
    assert_eq!((filas[0].frecuencia_hz, filas[0].ps.as_deref(), filas[0].pi.as_deref(), filas[0].veces), (98_500_000, Some("DOGMA FM"), Some("1A2B"), 2));
    assert_eq!(filas[0].rt.as_deref(), Some("Central Dogma: prueba de texto é ñ"));
}

/// Fuera de la banda de FM de radiodifusión no hay RDS que leer.
#[test]
fn fuera_de_la_banda_de_fm_no_hay_rds() {
    assert!(dogma::rds::en_banda_fm(88.1e6) && dogma::rds::en_banda_fm(107.9e6));
    assert!(!dogma::rds::en_banda_fm(146.52e6) && !dogma::rds::en_banda_fm(76.0e6));
    assert_eq!(dogma::rds::clave_hz(98.52e6), 98_500_000);
}
