//! Tabla de canales de TV con un «aire» fabricado: ruido de fondo, canales ATSC (energía pareja
//! más su piloto) y espurias sueltas.

use dogma::catalogo::Catalogo;
use dogma::fuente::FuenteIq;
use dogma::tv::{canales, juzgar, medir, nombre, recorrer, tabla, Canal, Veredicto, ANCHO_CANAL_HZ, PILOTO_HZ};
use num_complex::Complex32;
use std::f64::consts::TAU;

struct Emision {
    rf: u32,
    /// Energía del canal sobre el ruido de fondo, por bin.
    datos_db: f64,
    /// Potencia del piloto sobre el ruido de fondo de todo el ancho muestreado.
    piloto_db: f64,
}

struct Aire {
    tasa: f64,
    emisiones: Vec<Emision>,
    /// Portadoras sueltas: (Hz, dB).
    espurias: Vec<(f64, f64)>,
    /// Error del cristal del receptor.
    ppm: f64,
    centro: f64,
    n: u64,
    rng: u64,
    sintonias: usize,
}

impl Aire {
    fn nuevo(emisiones: Vec<Emision>, espurias: Vec<(f64, f64)>, ppm: f64) -> Self {
        Aire { tasa: 2_048_000.0, emisiones, espurias, ppm, centro: 0.0, n: 0, rng: 0xA17E, sintonias: 0 }
    }
    fn uniforme(&mut self) -> f64 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        ((self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

impl FuenteIq for Aire {
    fn nombre(&self) -> String {
        "aire de prueba".into()
    }
    fn tasa(&self) -> f64 {
        self.tasa
    }
    fn sintonizar(&mut self, hz: f64) -> anyhow::Result<()> {
        self.centro = hz;
        self.sintonias += 1;
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> anyhow::Result<()> {
        let todos = canales();
        // Los saltos caen dentro de un canal: si está ocupado, el ruido de ese salto sube parejo.
        let mut ruido = 1.0f64;
        let mut tonos: Vec<(f64, f64)> = Vec::new();
        for e in &self.emisiones {
            let c = todos.iter().find(|c| c.rf == e.rf).unwrap();
            if self.centro > c.inicio_hz && self.centro < c.inicio_hz + ANCHO_CANAL_HZ {
                ruido = 10f64.powf(e.datos_db / 20.0);
            }
            tonos.push((c.piloto_hz(), e.piloto_db));
        }
        tonos.extend(self.espurias.iter().copied());
        // Con el cristal errado, lo que está en `hz` aparece corrido `ppm` de su frecuencia.
        let visibles: Vec<(f64, f64)> = tonos
            .iter()
            .map(|(hz, db)| (hz * (1.0 + self.ppm * 1e-6) - self.centro, 10f64.powf(db / 20.0)))
            .filter(|(d, _)| d.abs() < self.tasa / 2.0)
            .collect();
        for m in buf.iter_mut() {
            let t = self.n as f64 / self.tasa;
            let r = (-self.uniforme().ln()).sqrt() * ruido;
            let a = TAU * self.uniforme();
            let (mut re, mut im) = (r * a.cos(), r * a.sin());
            for (d, amp) in &visibles {
                re += amp * (TAU * d * t).cos();
                im += amp * (TAU * d * t).sin();
            }
            *m = Complex32::new(re as f32, im as f32);
            self.n += 1;
        }
        Ok(())
    }
}

fn de(lecturas: &[dogma::tv::Lectura], rf: u32) -> &dogma::tv::Lectura {
    lecturas.iter().find(|l| l.canal.rf == rf).unwrap()
}

#[test]
fn los_canales_son_los_de_mexico() {
    let c = canales();
    assert_eq!(c.len(), 30);
    assert_eq!((c[0].rf, c[0].inicio_hz), (7, 174e6));
    assert_eq!((c[6].rf, c[6].inicio_hz), (13, 210e6));
    assert_eq!((c[7].rf, c[7].inicio_hz), (14, 470e6));
    assert_eq!((c[29].rf, c[29].inicio_hz), (36, 602e6));
    assert!((c[7].piloto_hz() - 470_309_440.559).abs() < 1.0 && (PILOTO_HZ - 309_440.559).abs() < 1e-6);
    // El catálogo del repo nombra los canales por la frecuencia de su piloto.
    let cat = Catalogo::leer(std::path::Path::new("catalogo.toml")).unwrap();
    let con_nombre: Vec<u32> = c.iter().filter(|x| nombre(&cat, x).is_some()).map(|x| x.rf).collect();
    assert!(con_nombre.len() >= 15, "solo {con_nombre:?} tienen nombre");
    assert!(nombre(&cat, &c.iter().copied().find(|x| x.rf == 25).unwrap()).unwrap().contains("Azteca Uno"));
    assert!(nombre(&cat, &Canal { rf: 37, inicio_hz: 608e6 }).is_none());
}

#[test]
fn distingue_el_canal_que_llega_del_debil_y_de_la_espuria() {
    let mut aire = Aire::nuevo(
        vec![
            // Canal sano: energía 10 dB sobre el piso y piloto fuerte.
            Emision { rf: 25, datos_db: 10.0, piloto_db: 6.0 },
            Emision { rf: 11, datos_db: 6.0, piloto_db: 2.0 },
            // Al límite: del canal solo asoma el piloto.
            Emision { rf: 30, datos_db: 0.0, piloto_db: -8.0 },
        ],
        // Una espuria gruesa a media banda del canal 22 y otra a 100 kHz del piloto del 18.
        vec![(521e6, 20.0), (494e6 + PILOTO_HZ + 100e3, 20.0)],
        20.0,
    );
    let mut vistos = 0;
    let lecturas = recorrer(&mut aire, 32, &mut |_| vistos += 1, &|| true).unwrap();
    assert_eq!((lecturas.len(), vistos), (30, 30));
    assert_eq!(aire.sintonias, 31 * 4, "cuatro saltos por canal, más el canal 37 de referencia");

    let c25 = de(&lecturas, 25);
    assert_eq!(c25.veredicto, Veredicto::Llega, "{c25:?}");
    assert!((c25.sobre_piso_db - 10.0).abs() < 1.0, "{c25:?}");
    // 20 ppm a 536.3 MHz son 10.7 kHz; los bins son de 1 kHz.
    assert!((c25.medida.piloto_desvio_hz - 10_726.0).abs() < 1_100.0, "{c25:?}");
    assert!((c25.ppm() - 20.0).abs() < 2.5, "{}", c25.ppm());
    assert_eq!(de(&lecturas, 11).veredicto, Veredicto::Llega, "en VHF se compara contra VHF");
    assert_eq!(de(&lecturas, 30).veredicto, Veredicto::Debil, "{:?}", de(&lecturas, 30));
    for rf in [22, 18] {
        assert_eq!(de(&lecturas, rf).veredicto, Veredicto::NoLlega, "una espuria no es un canal: {:?}", de(&lecturas, rf));
    }
    let otros = lecturas.iter().filter(|l| l.veredicto != Veredicto::NoLlega).count();
    assert_eq!(otros, 3, "{:?}", lecturas.iter().filter(|l| l.veredicto != Veredicto::NoLlega).map(|l| l.canal.rf).collect::<Vec<_>>());

    let cat = Catalogo::leer(std::path::Path::new("catalogo.toml")).unwrap();
    let texto = tabla(&lecturas, &cat, "2026-11-29");
    assert!(texto.contains("| 25 | 536–542 | 1.1 Azteca Uno (RF 25) | llega |"), "{texto}");
    assert!(texto.contains("2 llegan, 1 débiles, de 30 canales"), "{texto}");
    assert!(texto.contains("según 3 pilotos: +19.") || texto.contains("según 3 pilotos: +20."), "{texto}");
}

#[test]
fn sin_nada_en_el_aire_nada_llega() {
    let mut aire = Aire::nuevo(vec![], vec![], 0.0);
    let lecturas = recorrer(&mut aire, 32, &mut |_| {}, &|| true).unwrap();
    assert!(lecturas.iter().all(|l| l.veredicto == Veredicto::NoLlega), "{lecturas:?}");
    let texto = tabla(&lecturas, &Catalogo::default(), "hoy");
    assert!(texto.contains("0 llegan, 0 débiles") && !texto.contains("Error del cristal"), "{texto}");
    // Cortar a medias no revienta ni inventa.
    let cortado = recorrer(&mut aire, 32, &mut |_| {}, &|| false).unwrap();
    assert!(cortado.is_empty());
}

#[test]
fn energia_ancha_sin_piloto_no_se_llama_canal() {
    let mut aire = Aire::nuevo(vec![Emision { rf: 20, datos_db: 8.0, piloto_db: -60.0 }], vec![], 0.0);
    let ocupado = canales().into_iter().find(|c| c.rf == 20).unwrap();
    let vacio = canales().into_iter().find(|c| c.rf == 21).unwrap();
    let medidas = vec![(ocupado, medir(&mut aire, &ocupado, 32).unwrap()), (vacio, medir(&mut aire, &vacio, 32).unwrap())];
    let l = juzgar(medidas, None);
    assert_eq!((l[0].veredicto, l[1].veredicto), (Veredicto::SinPiloto, Veredicto::NoLlega), "{l:?}");
}
