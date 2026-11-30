//! Ganancia por plan (SPEC-ganancia.md), sin radio: una fuente falsa cuyo piso y recorte dependen
//! de la ganancia como en la tabla medida en la Pi con las antenas afuera el 2026-11-29.

use anyhow::Result;
use dogma::bandas::{Config, Ganancia, Plan};
use dogma::barrido::{barrer_midiendo, geometria};
use dogma::detector::Contacto;
use dogma::dsp::percentil;
use dogma::fuente::{FuenteIq, Sintetica};
use dogma::ganancia::{escalones, Cambio, Control, Medida, Modo, Motivo, Recorte, R820T_DB};
use dogma::registro::Registro;
use num_complex::Complex32;

const TASA: f64 = 2_048_000.0;

/// Ganancias a las que se midió la tabla.
const G_TABLA: [f64; 4] = [0.0, 8.7, 19.7, 32.8];

/// Piso de ruido medido por plan (dB respecto al tope) a 0, 8.7, 19.7 y 32.8 dB de ganancia.
/// «433» va antes que «70cm» porque cae dentro de él.
const TABLA: [(&str, f64, f64, [f64; 4]); 10] = [
    ("433", 433.05, 434.79, [-45.3, -44.9, -42.5, -34.9]),
    ("fm", 88.0, 108.0, [-44.4, -36.4, -26.9, -16.6]),
    ("aerea", 118.0, 137.0, [-44.5, -35.4, -25.7, -16.7]),
    ("2m", 144.0, 148.0, [-40.9, -26.9, -18.0, -7.0]),
    ("marino", 156.0, 162.05, [-41.5, -27.9, -19.3, -7.9]),
    ("alerta", 162.3875, 162.5625, [-41.9, -29.0, -19.8, -9.9]),
    ("frs", 462.5, 467.75, [-45.6, -45.5, -45.4, -43.2]),
    ("70cm", 430.0, 450.0, [-45.6, -45.2, -43.0, -35.3]),
    ("915", 902.0, 928.0, [-45.2, -45.1, -44.8, -43.4]),
    ("adsb", 1089.0, 1091.0, [-45.2, -45.1, -44.8, -44.2]),
];

/// El piso de la tabla en una frecuencia y una ganancia: interpolado entre lo medido y, por
/// encima de 32.8 dB, siguiendo la pendiente del último tramo. Fuera de todo plan, el del receptor.
fn piso_tabla(hz: f64, g: f64) -> f64 {
    let mhz = hz / 1e6;
    let Some((_, _, _, p)) = TABLA.iter().find(|(_, a, b, _)| mhz >= *a - 0.8 && mhz <= *b + 0.8) else { return -45.0 };
    let k = (1..G_TABLA.len() - 1).find(|k| g < G_TABLA[*k]).unwrap_or(G_TABLA.len() - 1);
    p[k - 1] + (p[k] - p[k - 1]) * (g - G_TABLA[k - 1]) / (G_TABLA[k] - G_TABLA[k - 1])
}

/// El aire de la tabla visto por un receptor de ganancia ajustable: ruido con el piso que toca
/// a la frecuencia y la ganancia, portadoras fuertes que crecen dB por dB con la ganancia, y un
/// convertidor que recorta en ±1.
struct Aire {
    centro: f64,
    ganancia: Option<f64>,
    con_lista: bool,
    /// (Hz, dB respecto al tope con ganancia 0).
    fuertes: Vec<(f64, f64)>,
    /// Ruido de antena adicional: dB respecto al tope con ganancia 0. `None` = solo la tabla.
    ruido_extra: Option<f64>,
    /// Cada llamada a `fijar_ganancia`.
    puestas: Vec<Option<f64>>,
    sintonias: usize,
    rng: u64,
    t: u64,
}

impl Aire {
    fn nuevo() -> Self {
        Aire { centro: 0.0, ganancia: Some(19.7), con_lista: true, fuertes: Vec::new(), ruido_extra: None, puestas: Vec::new(), sintonias: 0, rng: 0xC0FFEE, t: 0 }
    }

    /// Las estaciones de FM: una cada 800 kHz, cada una a −36 dB del tope con ganancia 0. Dos o
    /// tres caben en lo que ve el receptor: a 32.8 dB recortan y a 19.7 ya no, como se midió.
    fn con_fm(mut self) -> Self {
        self.fuertes = (0..25).map(|k| (88.1e6 + 0.8e6 * k as f64, -36.0)).collect();
        self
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
        "aire de la tabla".into()
    }
    fn tasa(&self) -> f64 {
        TASA
    }
    fn sintonizar(&mut self, hz: f64) -> Result<()> {
        self.centro = hz;
        self.sintonias += 1;
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
        use std::f64::consts::TAU;
        // Con el control del chip la ganancia no se conoce: aquí, una alta.
        let g = self.ganancia.unwrap_or(40.0);
        let mut potencia = 10f64.powf(piso_tabla(self.centro, g) / 10.0);
        if let Some(extra) = self.ruido_extra {
            potencia += 10f64.powf((extra + g) / 10.0);
        }
        let sigma = potencia.sqrt();
        let tonos: Vec<(f64, f64)> = self.fuertes.iter().filter(|(hz, _)| (hz - self.centro).abs() < TASA / 2.0).map(|(hz, db)| (hz - self.centro, 10f64.powf((db + g) / 20.0))).collect();
        for m in buf.iter_mut() {
            let r = sigma * (-self.uniforme().ln()).sqrt();
            let a = TAU * self.uniforme();
            let (mut re, mut im) = (r * a.cos(), r * a.sin());
            let seg = self.t as f64 / TASA;
            for (desfase, amplitud) in &tonos {
                let fase = TAU * desfase * seg;
                re += amplitud * fase.cos();
                im += amplitud * fase.sin();
            }
            *m = Complex32::new(re.clamp(-1.0, 1.0) as f32, im.clamp(-1.0, 1.0) as f32);
            self.t += 1;
        }
        Ok(())
    }
    fn ganancias(&self) -> Vec<f64> {
        if self.con_lista {
            R820T_DB.to_vec()
        } else {
            Vec::new()
        }
    }
    fn fijar_ganancia(&mut self, db: Option<f64>) -> Result<()> {
        self.ganancia = db;
        self.puestas.push(db);
        Ok(())
    }
}

/// El `bandas.toml` del repo, con la ganancia global que se pida.
fn cfg_con(global: &str) -> Config {
    let texto = include_str!("../bandas.toml");
    let linea = texto.lines().find(|l| l.starts_with("ganancia_db")).expect("bandas.toml trae ganancia_db en [radio]");
    Config::de_texto(&texto.replacen(linea, &format!("ganancia_db = {global}"), 1)).expect("bandas.toml válido")
}

/// Igual, con barridos cortos (menos espectros por salto) para las pruebas de muchos barridos.
fn cfg_rapida(global: &str) -> Config {
    let mut c = cfg_con(global);
    c.deteccion.integracion_ms = 1.0;
    c.deteccion.promedios = 4;
    c
}

fn plan(c: &Config, nombre: &str) -> Plan {
    c.planes.iter().find(|p| p.nombre == nombre).unwrap().clone()
}

fn nombres(c: &Config) -> Vec<String> {
    c.planes.iter().filter(|p| !p.fondo).map(|p| p.nombre.clone()).collect()
}

fn control(c: &Config, aire: &Aire) -> Control {
    let mut k = Control::nuevo(c);
    k.reabierto(aire);
    k
}

/// Un barrido completo como lo hace el motor: poner la ganancia del plan, barrer midiendo el
/// recorte y pasarle lo medido a la vigilancia.
fn barrido(k: &mut Control, aire: &mut Aire, c: &Config, p: &Plan) -> (Medida, Option<Cambio>) {
    k.aplicar(aire, &p.nombre).unwrap();
    let g = geometria(p, TASA);
    let antes = (aire.puestas.len(), aire.ganancia);
    let (espectro, recorte) = barrer_midiendo(aire, p, &c.deteccion, c.bloques(g.n), &mut |_| {}).unwrap();
    assert_eq!((aire.puestas.len(), aire.ganancia), antes, "la ganancia no cambia dentro de un barrido");
    let m = Medida { piso_db: percentil(&espectro.piso_db, 50.0) as f64, recorte };
    let cambio = k.tras_barrido(&p.nombre, &m);
    assert_eq!((aire.puestas.len(), aire.ganancia), antes, "lo que decide la vigilancia no se aplica hasta el siguiente barrido");
    (m, cambio)
}

// ------------------------------------------------------------------ configuración

#[test]
fn las_claves_de_ganancia_se_leen() {
    let base = "[radio]\nganancia_db = \"auto\"\n[[plan]]\nnombre = \"a\"\ninicio_mhz = 100\nfin_mhz = 101\npaso_khz = 25\nresolucion_khz = 6.25\n";
    let c = Config::de_texto(&format!("{base}ganancia_db = 8.7\n[[plan]]\nnombre = \"b\"\ninicio_mhz = 200\nfin_mhz = 201\npaso_khz = 25\nresolucion_khz = 6.25\n")).unwrap();
    assert_eq!(c.radio.ganancia_db, Some(Ganancia::Auto));
    assert_eq!(c.radio.ganancia_al_abrir(), Some(dogma::ganancia::ARRANQUE_DB));
    assert_eq!(c.planes[0].ganancia_db, Some(Ganancia::Fija(8.7)));
    assert_eq!(c.planes[1].ganancia_db, None, "sin la clave vale la global");
    let k = Control::nuevo(&c);
    assert_eq!(k.plan("a").unwrap().modo, Modo::Fija(8.7));
    assert_eq!(k.plan("b").unwrap().modo, Modo::Auto);
    assert_eq!(k.plan("alerta").unwrap().modo, Modo::Auto, "el plan de alerta que dogma agrega solo también hereda la global");

    // Un entero también es un número; un texto que no es «auto» es un error que dice qué poner.
    let c = Config::de_texto(&base.replace("\"auto\"", "20")).unwrap();
    assert_eq!(c.radio.ganancia_db, Some(Ganancia::Fija(20.0)));
    let e = format!("{:#}", Config::de_texto(&base.replace("auto", "mucha")).unwrap_err());
    assert!(e.contains("auto"), "{e}");
    assert!(Config::de_texto(&format!("{base}ganancia_db = 500\n")).is_err());

    // Sin la clave global vale la de fábrica, como siempre.
    let c = Config::de_texto(&base.replace("ganancia_db = \"auto\"\n", "")).unwrap();
    assert_eq!(c.radio.ganancia_db, Some(Ganancia::Fija(32.8)));
    // La sección [ganancia] es opcional y sus valores de fábrica son los del SPEC.
    assert_eq!((c.ganancia.objetivo_db, c.ganancia.histeresis_db, c.ganancia.barridos, c.ganancia.recorte_max), (10.0, 3.0, 3, 0.001));
    assert!(Config::de_texto(&format!("[ganancia]\nobjetivo_db = 12\nbarridos = 0\n{base}")).is_err());
    assert_eq!(Config::de_texto(&format!("[ganancia]\nobjetivo_db = 12\n{base}")).unwrap().ganancia.objetivo_db, 12.0);
}

#[test]
fn el_bandas_toml_viejo_se_comporta_como_siempre() {
    // Como el de la Pi: una sola ganancia fija y ninguna clave nueva.
    let c = cfg_rapida("19.7");
    assert!(c.planes.iter().all(|p| p.ganancia_db.is_none()));
    assert_eq!(c.radio.ganancia_al_abrir(), Some(19.7), "el receptor se abre con la misma ganancia de siempre");
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    assert!(!k.pide_algo() && !k.activo());
    assert!(k.pendientes(&nombres(&c)).is_empty(), "no hay nada que calibrar");
    // Varias vueltas, con la FM recortando si hiciera falta: jamás se toca la ganancia.
    for _ in 0..4 {
        for nombre in ["fm", "2m", "frs"] {
            let (_, cambio) = barrido(&mut k, &mut aire, &c, &plan(&c, nombre));
            assert_eq!(cambio, None);
            assert_eq!(k.db_de(nombre), Some(19.7));
        }
    }
    assert!(aire.puestas.is_empty(), "con una sola ganancia fija no se llama nunca a fijar_ganancia: {:?}", aire.puestas);
    assert_eq!(aire.ganancia, Some(19.7));
}

#[test]
fn una_fuente_sin_ganancia_deja_todo_inerte() {
    // Sintética o captura: «auto» equivale a no tocar nada.
    let c = cfg_con("\"auto\"");
    let mut f = Sintetica::nueva(TASA, vec![], 7);
    let mut k = Control::nuevo(&c);
    k.reabierto(&f);
    assert!(k.inerte() && k.pide_algo() && !k.activo());
    assert!(k.pendientes(&nombres(&c)).is_empty());
    assert_eq!(k.aplicar(&mut f, "fm").unwrap(), None);
    assert_eq!(k.db_de("fm"), None, "sin ganancia conocida las potencias se guardan en crudo");
    let m = Medida { piso_db: 0.0, recorte: Recorte::default() };
    assert_eq!(k.tras_barrido("fm", &m), None);
    assert!(k.buscar(&mut f, "fm").is_err());
}

#[test]
fn los_escalones_salen_del_rango() {
    assert_eq!(escalones(0.0, 49.6), R820T_DB.to_vec(), "el rango del R820T trae su tabla");
    let otros = escalones(0.0, 40.0);
    assert_eq!((otros.len(), otros[0], otros[40]), (41, 0.0, 40.0), "otro sintonizador: pasos de 1 dB");
    assert!(escalones(-10.0, 200.0).len() <= 65);
    assert!(escalones(0.0, 0.0).is_empty() && escalones(f64::NAN, 10.0).is_empty(), "sin rango no hay lista: se usa la fija");
    assert!(R820T_DB.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn el_recorte_cuenta_las_muestras_en_el_tope() {
    let mut r = Recorte::default();
    let mut muestras = vec![Complex32::new(0.01, -0.02); 1000];
    muestras[0] = Complex32::new(0.996, 0.0); // tope de un RTL de 8 bits
    muestras[1] = Complex32::new(0.0, -1.0);
    muestras[2] = Complex32::new(0.75, 0.1); // a 2.5 dB del tope
    muestras[3] = Complex32::new(0.45, 0.0); // a 6.9 dB
    r.contar(&muestras);
    assert_eq!((r.muestras, r.en_tope), (1000, 2));
    assert!((r.fraccion() - 0.002).abs() < 1e-12);
    assert!((r.fraccion_a_menos_de(3.0) - 0.003).abs() < 1e-12);
    assert!((r.fraccion_a_menos_de(7.0) - 0.004).abs() < 1e-12);
    assert!(r.pico_db().abs() < 0.01);
    let mut limpio = Recorte::default();
    limpio.contar(&vec![Complex32::new(0.01, -0.02); 1000]);
    assert_eq!((limpio.en_tope, limpio.fraccion_a_menos_de(8.0)), (0, 0.0));
    assert!((limpio.pico_db() - 20.0 * 0.02f64.log10()).abs() < 0.01);
}

// ------------------------------------------------------------------ calibración

#[test]
fn la_calibracion_elige_por_plan_como_pide_la_tabla() {
    let c = cfg_con("\"auto\"");
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    let todos = nombres(&c);
    assert_eq!(k.pendientes(&todos), todos, "todos los planes heredan «auto» y están por calibrar");

    let propio = k.medir_piso_propio(&mut aire, &todos).unwrap();
    assert!((propio - -45.6).abs() < 1.5, "piso propio {propio}: el más bajo de la tabla con ganancia 0 es −45.6");
    let objetivo = k.objetivo_db();
    assert!((objetivo - (propio + 10.0)).abs() < 1e-9);

    let mut elegidas = Vec::new();
    for nombre in &todos {
        let antes = aire.sintonias;
        let cambio = k.calibrar(&mut aire, nombre).unwrap();
        let saltos = aire.sintonias - antes;
        println!("{nombre:8} {:>5.1} dB  piso {:>6.1}  recorte {:.3} %  {} medidas, {saltos} saltos", cambio.db, cambio.piso_db, cambio.recorte * 100.0, cambio.medidas);
        assert!(cambio.medidas <= 6, "{nombre}: la bisección no pasa de seis mediciones ({})", cambio.medidas);
        assert!(saltos <= 6 * 8, "{nombre}: {saltos} saltos; a ~65 ms cada uno debe quedar en unos segundos");
        assert_eq!(cambio.motivo, Motivo::Calibracion);
        assert_eq!(cambio.aviso, None, "{nombre}");
        assert!(cambio.recorte <= c.ganancia.recorte_max, "{nombre}: la elegida no recorta");
        assert!(cambio.piso_db <= objetivo + 0.01, "{nombre}: piso {} sobre el objetivo {objetivo}", cambio.piso_db);
        assert_eq!(k.db_de(nombre), Some(cambio.db));
        elegidas.push((nombre.as_str(), cambio.db));
    }
    let de = |n: &str| elegidas.iter().find(|e| e.0 == n).unwrap().1;
    // Donde manda el ruido de antena (88–162 MHz) queda una ganancia baja: FM y banda aérea en
    // ~8 dB; 2 m, marino y alerta todavía más abajo, porque ahí el ruido sube más que la ganancia.
    for (nombre, admitidas) in [("fm", &[7.7, 8.7][..]), ("aerea", &[7.7, 8.7]), ("2m", &[2.7, 3.7]), ("marino", &[2.7, 3.7]), ("alerta", &[2.7, 3.7])] {
        assert!(admitidas.contains(&de(nombre)), "{nombre}: eligió {} dB y se esperaba una de {admitidas:?}", de(nombre));
    }
    // Donde el piso es el del receptor (UHF) queda la máxima, o la más alta antes de que el ruido asome.
    for nombre in ["frs", "915", "adsb"] {
        assert_eq!(de(nombre), 49.6, "{nombre}: falta ganancia, va la máxima");
    }
    for nombre in ["433", "70cm"] {
        assert!([29.7, 32.8].contains(&de(nombre)), "{nombre}: eligió {}", de(nombre));
    }
    // Y con cada plan en su ganancia, ninguno recorta ni pide cambio en el primer barrido.
    for nombre in &todos {
        let (m, cambio) = barrido(&mut k, &mut aire, &c, &plan(&c, nombre));
        assert_eq!(aire.ganancia, Some(de(nombre)), "{nombre} se barre con su ganancia");
        assert_eq!(m.recorte.en_tope, 0, "{nombre}: sin recorte");
        assert_eq!(cambio, None, "{nombre}");
    }
}

#[test]
fn la_fm_no_se_calibra_donde_recorta() {
    // Solo el criterio de recorte: con el objetivo de ruido muy holgado, lo que limita a la FM
    // son sus estaciones. A 32.8 dB recortaba y a 19.7 ya no (tabla).
    let texto = include_str!("../bandas.toml").replacen("[deteccion]", "[ganancia]\nobjetivo_db = 40\npiso_propio_db = -45\n\n[deteccion]", 1);
    let c = Config::de_texto(&texto).unwrap();
    assert_eq!(c.radio.ganancia_db, Some(Ganancia::Auto), "el bandas.toml del repo va en «auto»");
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    let cambio = k.calibrar(&mut aire, "fm").unwrap();
    assert!(cambio.db >= 19.7 && cambio.db < 32.8, "la FM quedó en {} dB", cambio.db);
    let (m, _) = barrido(&mut k, &mut aire, &c, &plan(&c, "fm"));
    assert_eq!(m.recorte.en_tope, 0);
    assert!(m.recorte.pico_db() <= -3.0 + 0.5, "pico a {:.1} dB del tope", m.recorte.pico_db());
}

#[test]
fn si_todas_recortan_queda_la_minima_con_aviso() {
    let c = cfg_con("\"auto\"");
    let mut aire = Aire::nuevo();
    // Una portadora que ya llena el convertidor con ganancia 0.
    aire.fuertes = vec![(1090.2e6, 3.0)];
    let mut k = control(&c, &aire);
    let cambio = k.calibrar(&mut aire, "adsb").unwrap();
    assert_eq!(cambio.db, 0.0);
    assert!(cambio.aviso.as_deref().is_some_and(|a| a.contains("filtro")), "{:?}", cambio.aviso);
    assert!(cambio.linea().contains("filtro"));
    // La vigilancia tampoco puede bajar más: deja el aviso y no inventa un cambio.
    let (m, cambio) = barrido(&mut k, &mut aire, &c, &plan(&c, "adsb"));
    assert!(m.recorte.fraccion() > 0.01);
    assert_eq!(cambio, None);
    assert!(k.plan("adsb").unwrap().aviso.as_deref().is_some_and(|a| a.contains("filtro")));
}

#[test]
fn una_ganancia_fija_por_plan_no_se_calibra_ni_se_vigila() {
    let texto = include_str!("../bandas.toml").replacen("nombre = \"fm\"", "nombre = \"fm\"\nganancia_db = 32.8", 1);
    let c = Config::de_texto(&texto).unwrap();
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    assert!(!k.pendientes(&nombres(&c)).contains(&"fm".to_string()));
    let fm = plan(&c, "fm");
    // Recorta (32.8 dB con la FM de la tabla), y aun así se respeta el número de bandas.toml.
    for _ in 0..5 {
        let (m, cambio) = barrido(&mut k, &mut aire, &c, &fm);
        assert!(m.recorte.fraccion() > c.ganancia.recorte_max, "a 32.8 dB la FM recorta: {}", m.recorte.fraccion());
        assert_eq!(cambio, None);
    }
    assert_eq!(aire.puestas, vec![Some(32.8)], "se pone una vez y no se repite");
    assert!(k.plan("fm").unwrap().recorte.unwrap() > 0.0, "el recorte queda a la vista aunque no se actúe");
}

// ------------------------------------------------------------------ vigilancia

/// Las ganancias por las que pasó un plan no se repiten: bajar y volver a subir a lo mismo (o
/// al revés) es justo la oscilación que la histéresis y la veda deben impedir.
fn sin_vaivenes(historia: &[f64]) {
    for (i, g) in historia.iter().enumerate() {
        assert!(!historia[..i].contains(g), "la ganancia volvió a {g} dB: {historia:?}");
    }
}

#[test]
fn baja_al_recortar_un_escalon_por_barrido_y_no_oscila() {
    let c = cfg_rapida("\"auto\"");
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    let frs = plan(&c, "frs");
    k.medir_piso_propio(&mut aire, &nombres(&c)).unwrap();
    assert_eq!(k.calibrar(&mut aire, "frs").unwrap().db, 49.6);

    // Aparece un repetidor cercano: a 49.6 dB llena el convertidor; deja de recortar bajo 40 dB.
    aire.fuertes = vec![(465.0e6, -40.0)];
    let mut historia = vec![49.6];
    for n in 0..120usize {
        let (m, cambio) = barrido(&mut k, &mut aire, &c, &frs);
        if let Some(cambio) = cambio {
            assert_eq!(cambio.motivo, Motivo::Recorte);
            assert_eq!(cambio.anterior_db, historia.last().copied());
            let e = R820T_DB.iter().position(|g| *g == cambio.anterior_db.unwrap()).unwrap();
            assert_eq!(cambio.db, R820T_DB[e - 1], "baja un solo escalón");
            assert!(m.recorte.fraccion() > c.ganancia.recorte_max);
            assert_eq!(n + 1, historia.len(), "un escalón por barrido, sin esperar");
            historia.push(cambio.db);
        }
    }
    // 120 barridos con la señal presente (cuatro veces la veda): se asentó y ahí se quedó.
    assert_eq!(historia.last(), Some(&38.6), "{historia:?}");
    assert_eq!(historia.len(), 8, "{historia:?}");
    sin_vaivenes(&historia);

    // La señal se va: sube de regreso, un escalón cada tres barridos como poco, hasta la máxima.
    aire.fuertes.clear();
    let mut ultimo_cambio = 0u32;
    let mut subida = vec![38.6];
    for n in 1..=120u32 {
        if let (_, Some(cambio)) = barrido(&mut k, &mut aire, &c, &frs) {
            assert_eq!(cambio.motivo, Motivo::PisoBajo);
            assert!(cambio.db > cambio.anterior_db.unwrap());
            assert!(ultimo_cambio == 0 || n - ultimo_cambio >= c.ganancia.barridos, "mínimo de barridos entre cambios");
            ultimo_cambio = n;
            subida.push(cambio.db);
        }
    }
    assert_eq!(subida.last(), Some(&49.6), "{subida:?}");
    sin_vaivenes(&subida);
}

#[test]
fn el_ruido_mueve_la_ganancia_despacio_y_sin_vaivenes() {
    let c = cfg_rapida("\"auto\"");
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    let p = plan(&c, "433");
    k.medir_piso_propio(&mut aire, &nombres(&c)).unwrap();
    let inicial = k.calibrar(&mut aire, "433").unwrap().db;

    // En el sitio de la tabla, cuarenta barridos seguidos no cambian nada.
    for _ in 0..40 {
        assert_eq!(barrido(&mut k, &mut aire, &c, &p).1, None);
    }

    // El deck se mueve a un sitio con mucho más ruido en la banda: el piso queda 12 dB sobre el
    // objetivo. Baja por «piso alto», nunca antes de tres barridos, y se detiene dentro de la
    // banda muerta.
    aire.ruido_extra = Some(k.objetivo_db() + 12.0 - inicial);
    let mut historia = vec![inicial];
    let mut ultimo_cambio = 0u32;
    for n in 1..=100u32 {
        if let (_, Some(cambio)) = barrido(&mut k, &mut aire, &c, &p) {
            assert_eq!(cambio.motivo, Motivo::PisoAlto);
            assert!(n - ultimo_cambio >= c.ganancia.barridos);
            ultimo_cambio = n;
            historia.push(cambio.db);
        }
    }
    assert!(historia.len() >= 3, "bajó varios escalones: {historia:?}");
    assert!(ultimo_cambio <= 40, "y luego 60 barridos sin moverse: último cambio en el {ultimo_cambio}");
    let piso = k.plan("433").unwrap().piso_db.unwrap();
    assert!(piso <= k.objetivo_db() + c.ganancia.histeresis_db, "piso {piso} dentro de la banda muerta");
    sin_vaivenes(&historia);

    // El ruido se va: vuelve a subir, sin repetir un solo vaivén.
    aire.ruido_extra = None;
    let asentada = *historia.last().unwrap();
    let mut subida = vec![asentada];
    for _ in 0..120 {
        if let (_, Some(cambio)) = barrido(&mut k, &mut aire, &c, &p) {
            assert_eq!(cambio.motivo, Motivo::PisoBajo);
            subida.push(cambio.db);
        }
    }
    assert!(subida.last().unwrap() > &asentada, "{subida:?}");
    assert!(subida.last().unwrap() <= &inicial, "no pasa de donde la dejó la calibración: {subida:?}");
    sin_vaivenes(&subida);
}

#[test]
fn con_vigilar_apagado_solo_se_calibra() {
    let texto = include_str!("../bandas.toml").replacen("[deteccion]", "[ganancia]\nvigilar = false\n\n[deteccion]", 1);
    let c = Config::de_texto(&texto).unwrap();
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    assert_eq!(k.calibrar(&mut aire, "frs").unwrap().db, 49.6);
    aire.fuertes = vec![(465.0e6, -40.0)];
    for _ in 0..5 {
        assert_eq!(barrido(&mut k, &mut aire, &c, &plan(&c, "frs")).1, None);
    }
}

// ------------------------------------------------------------------ poner y reponer

#[test]
fn cada_plan_se_barre_con_la_suya_y_al_reabrir_se_repone() {
    let c = cfg_con("\"auto\"");
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    k.medir_piso_propio(&mut aire, &nombres(&c)).unwrap();
    let fm = k.calibrar(&mut aire, "fm").unwrap().db;
    let frs = k.calibrar(&mut aire, "frs").unwrap().db;
    assert!(fm < frs);
    aire.puestas.clear();

    assert_eq!(k.aplicar(&mut aire, "fm").unwrap(), Some(fm));
    assert_eq!(k.aplicar(&mut aire, "fm").unwrap(), Some(fm));
    assert_eq!(k.aplicar(&mut aire, "frs").unwrap(), Some(frs));
    assert_eq!(aire.puestas, vec![Some(fm), Some(frs)], "solo se toca el receptor cuando cambia de plan");

    // Tras un turno de decodificador o una caída, el receptor vuelve con la ganancia de
    // arranque: se repone la del plan sin calibrar otra vez.
    let mut reabierto = Aire::nuevo().con_fm();
    k.reabierto(&reabierto);
    assert!(k.pendientes(&nombres(&c)).iter().all(|n| n != "fm" && n != "frs"), "lo calibrado se conserva");
    assert_eq!(k.aplicar(&mut reabierto, "frs").unwrap(), Some(frs));
    assert_eq!((reabierto.puestas.clone(), reabierto.sintonias), (vec![Some(frs)], 0), "se repone sin medir nada");
}

#[test]
fn una_frecuencia_suelta_usa_la_ganancia_del_plan_que_la_cubre() {
    let c = cfg_con("\"auto\"");
    let k = Control::nuevo(&c);
    // Alerta temprana, una FM con RDS, un sensor de 433.92 (dentro de 70 cm: gana el más angosto).
    assert_eq!(k.plan_para(162.475e6).as_deref(), Some("alerta"));
    assert_eq!(k.plan_para(98.5e6).as_deref(), Some("fm"));
    assert_eq!(k.plan_para(433.92e6).as_deref(), Some("433"));
    assert_eq!(k.plan_para(446.0e6).as_deref(), Some("70cm"));
    // Fuera de todo plan (TV de UHF): el plan vecino, nunca el de fondo «todo».
    assert_eq!(k.plan_para(539e6).as_deref(), Some("frs"));
    assert_eq!(k.plan_para(50e6).as_deref(), Some("fm"));
}

#[test]
fn una_ganancia_guardada_evita_la_busqueda() {
    let c = cfg_con("\"auto\"");
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    assert!(k.recordar("2m", 8.5), "se ajusta al escalón más cercano");
    assert_eq!(k.db_de("2m"), Some(8.7));
    assert!(!k.pendientes(&nombres(&c)).contains(&"2m".to_string()));
    assert!(!k.recordar("2m", 20.0), "ya tiene: no se pisa");
    assert_eq!(k.aplicar(&mut aire, "2m").unwrap(), Some(8.7));
    assert_eq!(aire.sintonias, 0, "sin una sola medición");
    assert!(!k.recordar("no-existe", 8.7));
}

// ------------------------------------------------------------------ base

fn contacto(hz: f64, pico_db: f32, snr_db: f32) -> Contacto {
    Contacto { centro_hz: hz, ancho_hz: 12_500.0, pico_db, snr_db }
}

fn cambio(plan: &str, anterior: Option<f64>, db: f64, motivo: Motivo) -> Cambio {
    Cambio { plan: plan.into(), anterior_db: anterior, db, motivo, piso_db: -30.0, recorte: 0.0, aviso: None, medidas: 0 }
}

#[test]
fn un_cambio_de_ganancia_no_produce_anomalia_de_piso() {
    let mut r = Registro::en_memoria().unwrap();
    let (aprendizaje, salto_db) = (5, 6.0);
    let alimentar = |r: &mut Registro, plan: &str, db: f64, veces: usize| -> Vec<Option<f64>> { (0..veces).map(|_| r.piso(plan, 145.0e6, db, aprendizaje, salto_db).unwrap()).collect() };

    // Sin reiniciar: subir 11 dB la ganancia hace saltar el piso y sale una anomalía falsa.
    alimentar(&mut r, "testigo", -27.0, 10);
    assert!(alimentar(&mut r, "testigo", -16.0, 1)[0].is_some(), "el testigo confirma que el salto dispararía la anomalía");

    // Con el cambio anotado: la historia del plan empieza de nuevo y no hay anomalía, ni en el
    // primer barrido con la ganancia nueva ni en los siguientes.
    alimentar(&mut r, "2m", -27.0, 10);
    assert!(r.ganancia_asentar(100, &cambio("2m", None, 8.7, Motivo::Calibracion), true).unwrap(), "sin ganancia previa en la base, calibrar reinicia");
    alimentar(&mut r, "2m", -27.0, 10);
    assert!(r.ganancia_asentar(200, &cambio("2m", Some(8.7), 19.7, Motivo::PisoBajo), true).unwrap());
    assert!(alimentar(&mut r, "2m", -16.0, 12).iter().all(|a| a.is_none()), "el piso nuevo se aprende sin avisar");
    // Y una subida real del piso con la ganancia quieta sigue saliendo.
    assert!(alimentar(&mut r, "2m", -6.0, 1)[0].is_some());

    // Calibrar y caer en la misma ganancia que ya tenía no borra nada.
    assert!(!r.ganancia_asentar(300, &cambio("2m", Some(19.7), 19.7, Motivo::Calibracion), true).unwrap());
    // Un número fijo de bandas.toml sin historia en la base no reinicia (es el de siempre)…
    alimentar(&mut r, "fm", -27.0, 10);
    assert!(!r.ganancia_asentar(400, &cambio("fm", None, 19.7, Motivo::Configuracion), false).unwrap());
    // …pero si el número cambia, sí.
    assert!(r.ganancia_asentar(500, &cambio("fm", Some(19.7), 8.7, Motivo::Configuracion), false).unwrap());
    // Lo de los otros planes no se toca.
    assert!(alimentar(&mut r, "testigo", -27.0, 1)[0].is_none());

    assert_eq!(r.ganancia_guardada("2m").unwrap(), Some((300, 19.7)));
    assert_eq!(r.ganancia_guardada("nunca").unwrap(), None);
    let filas = r.ganancias(10).unwrap();
    assert_eq!(filas.len(), 5);
    assert_eq!((filas[0].plan.as_str(), filas[0].db, filas[0].anterior_db, filas[0].motivo.as_str()), ("fm", 8.7, Some(19.7), "configuración"));
    assert_eq!(filas[3].motivo, "piso bajo");
}

#[test]
fn las_potencias_se_comparan_referidas_a_la_ganancia() {
    let mut r = Registro::en_memoria().unwrap();
    let hz = 146.525e6;
    let guardar = |r: &mut Registro, pico: f32, g: Option<f64>| r.guardar_con_ganancia("2m", 12_500.0, 1, &[(contacto(hz, pico, 20.0), "nfm")], None, g).unwrap().1[0].clone();

    // Siete avistamientos a −20 dB con 8.7 dB de ganancia.
    for _ in 0..7 {
        guardar(&mut r, -20.0, Some(8.7));
    }
    // La ganancia sube a 32.8 dB y la misma señal llega 24.1 dB más arriba: su máximo anterior,
    // llevado a la ganancia de ahora, es justo eso. No es una señal más fuerte.
    let alta = guardar(&mut r, 4.1, Some(32.8));
    assert!((alta.pico_previo_db.unwrap() - 4.1).abs() < 1e-6, "{:?}", alta.pico_previo_db);
    // Y si de verdad llega 12 dB más fuerte, se nota aunque la ganancia haya bajado.
    let alta = guardar(&mut r, -8.0, Some(8.7));
    assert!((alta.pico_previo_db.unwrap() - -20.0).abs() < 1e-4);
    assert!(-8.0 >= alta.pico_previo_db.unwrap() + 10.0);

    // Con la ganancia quieta (el bandas.toml de siempre), referir no cambia nada: el máximo
    // anterior sale igual que sin conocer la ganancia, también para contactos anteriores al cambio.
    let mut a = Registro::en_memoria().unwrap();
    let mut b = Registro::en_memoria().unwrap();
    for reg in [&mut a, &mut b] {
        for pico in [-30.0, -22.0, -25.0] {
            reg.guardar_detallado("2m", 12_500.0, 1, &[(contacto(hz, pico, 20.0), "nfm")], None).unwrap();
        }
    }
    for pico in [-21.0f32, -28.0, -15.0, -18.0] {
        let cruda = a.guardar_detallado("2m", 12_500.0, 2, &[(contacto(hz, pico, 20.0), "nfm")], None).unwrap().1[0].pico_previo_db.unwrap();
        let referida = b.guardar_con_ganancia("2m", 12_500.0, 2, &[(contacto(hz, pico, 20.0), "nfm")], None, Some(19.7)).unwrap().1[0].pico_previo_db.unwrap();
        assert!((cruda - referida).abs() < 1e-6, "pico {pico}: {cruda} contra {referida}");
    }
}

#[test]
fn una_base_anterior_abre_sin_perder_nada() {
    let ruta = std::env::temp_dir().join(format!("dogma-ganancia-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&ruta);
    {
        // Las tablas como eran antes de este cambio, con datos.
        let db = rusqlite::Connection::open(&ruta).unwrap();
        db.execute_batch(
            "CREATE TABLE contactos (id INTEGER PRIMARY KEY, plan TEXT NOT NULL, frecuencia_hz INTEGER NOT NULL, ancho_hz INTEGER NOT NULL, clase TEXT NOT NULL,
                 primera_vez INTEGER NOT NULL, ultima_vez INTEGER NOT NULL, veces_visto INTEGER NOT NULL, potencia_max_db REAL NOT NULL, snr_max_db REAL NOT NULL,
                 primera_vuelta INTEGER, ultima_vuelta INTEGER, ausente INTEGER NOT NULL DEFAULT 0, intentos INTEGER NOT NULL DEFAULT 0, huella TEXT, ancho_medido_hz INTEGER,
                 UNIQUE (plan, frecuencia_hz));
             CREATE TABLE avistamientos (id INTEGER PRIMARY KEY, contacto_id INTEGER NOT NULL REFERENCES contactos(id), ts INTEGER NOT NULL, frecuencia_hz INTEGER NOT NULL,
                 ancho_hz INTEGER NOT NULL, potencia_db REAL NOT NULL, snr_db REAL NOT NULL, lat REAL, lon REAL);
             CREATE TABLE pisos (plan TEXT NOT NULL, centro_hz INTEGER NOT NULL, n INTEGER NOT NULL, media_db REAL NOT NULL, m2 REAL NOT NULL, alerta INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (plan, centro_hz));
             INSERT INTO contactos (id, plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez, veces_visto, potencia_max_db, snr_max_db, primera_vuelta, ultima_vuelta)
                 VALUES (1, '2m', 146525000, 12500, 'nfm', 10, 20, 9, -12.5, 21.0, 1, 9);
             INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db) VALUES (1, 20, 146525100, 12500, -12.5, 21.0);
             INSERT INTO pisos (plan, centro_hz, n, media_db, m2) VALUES ('2m', 145000000, 40, -18.0, 3.5);",
        )
        .unwrap();
    }
    for _ in 0..2 {
        // Dos veces: preparar la base es idempotente.
        let mut r = Registro::abrir(&ruta.to_string_lossy()).unwrap();
        assert_eq!(r.total_contactos().unwrap(), 1);
        assert_eq!(r.veces_visto("2m", 146_525_000).unwrap(), 9);
        assert_eq!(r.ganancias(10).unwrap(), vec![], "la tabla nueva existe y está vacía");
        // El piso aprendido sigue ahí: un barrido normal no avisa y uno 10 dB arriba sí.
        assert_eq!(r.piso("2m", 145.0e6, -18.2, 5, 6.0).unwrap(), None);
        assert!(r.piso("2m", 145.0e6, -8.0, 5, 6.0).unwrap().is_some());
        assert_eq!(r.piso("2m", 145.0e6, -18.0, 5, 6.0).unwrap(), None);
    }
    let db = rusqlite::Connection::open(&ruta).unwrap();
    let (potencia, referida, ganancia): (f64, Option<f64>, Option<f64>) = db
        .query_row("SELECT c.potencia_max_db, c.potencia_ref_max_db, a.ganancia_db FROM contactos c JOIN avistamientos a ON a.contacto_id = c.id", [], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))
        .unwrap();
    assert_eq!((potencia, referida, ganancia), (-12.5, None, None), "las filas viejas quedan como estaban; lo nuevo va en NULL");
    drop(db);
    // Y se sigue pudiendo guardar, ya con la ganancia al lado.
    let mut r = Registro::abrir(&ruta.to_string_lossy()).unwrap();
    let alta = r.guardar_con_ganancia("2m", 12_500.0, 30, &[(contacto(146.525e6, -14.0, 19.0), "nfm")], None, Some(19.7)).unwrap().1[0].clone();
    assert_eq!((alta.nuevo, alta.veces), (false, 10));
    assert!((alta.pico_previo_db.unwrap() - -12.5).abs() < 1e-9);
    drop(r);
    let db = rusqlite::Connection::open(&ruta).unwrap();
    let (n, con_ganancia): (i64, i64) = db.query_row("SELECT COUNT(*), COUNT(ganancia_db) FROM avistamientos", [], |f| Ok((f.get(0)?, f.get(1)?))).unwrap();
    assert_eq!((n, con_ganancia), (2, 1));
    let referida: f64 = db.query_row("SELECT potencia_ref_max_db FROM contactos WHERE id = 1", [], |f| f.get(0)).unwrap();
    assert!((referida - (-12.5 - 19.7)).abs() < 1e-9);
    drop(db);
    let _ = std::fs::remove_file(&ruta);
}

// ------------------------------------------------------------------ a la vista

#[test]
fn la_ganancia_sale_en_el_tablero_y_en_el_estado_del_control() {
    let c = cfg_con("\"auto\"");
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    let tablero = dogma::tablero::Tablero::nuevo(&c);
    assert!(!tablero.ganancia().activo && tablero.ganancia().planes.is_empty(), "antes de que el motor publique no hay nada");

    k.medir_piso_propio(&mut aire, &nombres(&c)).unwrap();
    k.calibrar(&mut aire, "frs").unwrap();
    aire.fuertes = vec![(465.0e6, -40.0)];
    let (_, cambio) = barrido(&mut k, &mut aire, &c, &plan(&c, "frs"));
    let cambio = cambio.expect("recorta: baja un escalón");
    tablero.publicar_ganancia(&k, Some((&cambio.plan, 1234)));

    let g = tablero.ganancia();
    assert!(g.activo);
    assert!(g.piso_propio_db.is_some() && g.objetivo_db.is_some());
    let frs = g.de("frs").unwrap();
    assert_eq!((frs.modo.as_str(), frs.db), ("auto", Some(48.0)));
    assert!(frs.recorte.unwrap() > 0.001 && frs.piso_db.is_some() && frs.pico_db.unwrap() > -0.1);
    assert_eq!(frs.cambio, Some((1234, "recorte".to_string(), Some(49.6))));
    assert_eq!(g.de("fm").unwrap().db, None, "en «auto» y sin calibrar todavía");
    // Publicar otra vez sin cambio conserva cuándo fue el último.
    tablero.publicar_ganancia(&k, None);
    assert_eq!(tablero.ganancia().de("frs").unwrap().cambio.as_ref().map(|c| c.0), Some(1234));

    let estado = dogma::control::atender(&tablero, &dogma::catalogo::Catalogo::default(), "estado");
    let gan = &estado["ganancia"];
    assert_eq!(gan["por_plan"], true);
    let fila = gan["planes"].as_array().unwrap().iter().find(|p| p["plan"] == "frs").unwrap();
    assert_eq!(fila["modo"], "auto");
    assert_eq!(fila["db"], 48.0);
    assert_eq!(fila["cambio"]["motivo"], "recorte");
    assert_eq!(fila["cambio"]["anterior_db"], 49.6);
    assert!(fila["recorte_pct"].as_f64().unwrap() > 0.1);

    // Con una sola ganancia fija el estado lo dice y trae la misma para todos.
    let viejo = cfg_con("19.7");
    let aire = Aire::nuevo();
    let t = dogma::tablero::Tablero::nuevo(&viejo);
    t.publicar_ganancia(&control(&viejo, &aire), None);
    let estado = dogma::control::atender(&t, &dogma::catalogo::Catalogo::default(), "estado");
    assert_eq!(estado["ganancia"]["por_plan"], false);
    assert!(estado["ganancia"]["planes"].as_array().unwrap().iter().all(|p| p["modo"] == "fija" && p["db"] == 19.7));
}

// ------------------------------------------------------------------ el arranque completo

#[test]
fn al_arrancar_se_calibra_una_vez_y_despues_se_usa_lo_guardado() {
    use std::sync::Mutex;
    let c = cfg_rapida("\"auto\"");
    let registro = Mutex::new(Registro::en_memoria().unwrap());
    let tablero = dogma::tablero::Tablero::nuevo(&c);
    let barridos = vec!["fm".to_string(), "2m".to_string(), "frs".to_string()];
    // Una historia de piso anterior, aprendida con quién sabe qué ganancia.
    for _ in 0..10 {
        registro.lock().unwrap().piso("2m", 145.0e6, -7.0, 5, 6.0).unwrap();
    }

    // Primer arranque: mide el piso propio, calibra los tres y lo deja en la base y en el tablero.
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &barridos, Some(&registro), &tablero).unwrap();
    assert!(k.pendientes(&barridos).is_empty());
    assert!(k.piso_propio_db().is_some());
    let elegidas: Vec<f64> = barridos.iter().map(|n| k.db_de(n).unwrap()).collect();
    assert!(elegidas[0] < 15.0 && elegidas[1] < 15.0 && elegidas[2] == 49.6, "{elegidas:?}");
    let filas = registro.lock().unwrap().ganancias(10).unwrap();
    assert_eq!(filas.len(), 3);
    assert!(filas.iter().all(|f| f.motivo == "calibración" && f.anterior_db.is_none()));
    assert_eq!(tablero.ganancia().de("2m").unwrap().db, Some(elegidas[1]));
    assert_eq!(tablero.ganancia().de("aerea").unwrap().db, None, "lo que no se barre no se calibra");
    // El piso viejo de 2m se olvidó: con la ganancia nueva no sale anomalía.
    assert_eq!(registro.lock().unwrap().piso("2m", 145.0e6, -37.0, 5, 6.0).unwrap(), None);
    assert_eq!(registro.lock().unwrap().piso("2m", 145.0e6, -20.0, 5, 6.0).unwrap(), None, "está aprendiendo de cero");

    // Segundo arranque (otro proceso, misma base): no mide nada de los planes ya guardados.
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &barridos, Some(&registro), &tablero).unwrap();
    assert_eq!(barridos.iter().map(|n| k.db_de(n).unwrap()).collect::<Vec<_>>(), elegidas);
    assert_eq!(registro.lock().unwrap().ganancias(10).unwrap().len(), 3, "sin filas nuevas");
    let saltos_del_piso_propio = barridos.len();
    assert_eq!(aire.sintonias, saltos_del_piso_propio, "solo el piso propio: un salto por plan");
    // Y una vigilancia que baja por recorte queda anotada y avisada en el muro.
    aire.fuertes = vec![(465.0e6, -40.0)];
    let (_, cambio) = barrido(&mut k, &mut aire, &c, &plan(&c, "frs"));
    dogma::ganancia::anotar(&cambio.unwrap(), &k, Some(&registro), &tablero);
    let filas = registro.lock().unwrap().ganancias(10).unwrap();
    assert_eq!((filas[0].plan.as_str(), filas[0].motivo.as_str(), filas[0].db, filas[0].anterior_db), ("frs", "recorte", 48.0, Some(49.6)));
    assert!(tablero.leer(|e| e.avisos.iter().any(|(_, a)| a.contains("GANANCIA [frs] 48.0 dB") && a.contains("recorte"))));

    // Con caduca_h = 0 lo guardado no vale: se busca otra vez.
    let mut sin_memoria = c.clone();
    sin_memoria.ganancia.caduca_h = 0.0;
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&sin_memoria, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &barridos[..1], Some(&registro), &tablero).unwrap();
    assert!(aire.sintonias > 10, "calibró de nuevo: {} saltos", aire.sintonias);

    // Sin base también funciona: calibra y no guarda.
    let mut aire = Aire::nuevo();
    let mut k = control(&c, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &barridos[2..], None, &tablero).unwrap();
    assert_eq!(k.db_de("frs"), Some(49.6));
}

#[test]
fn con_el_bandas_toml_viejo_el_arranque_no_mide_ni_toca_nada() {
    use std::sync::Mutex;
    let c = cfg_rapida("19.7");
    let registro = Mutex::new(Registro::en_memoria().unwrap());
    let tablero = dogma::tablero::Tablero::nuevo(&c);
    let todos = nombres(&c);
    for _ in 0..10 {
        registro.lock().unwrap().piso("2m", 145.0e6, -18.0, 5, 6.0).unwrap();
    }
    let mut aire = Aire::nuevo().con_fm();
    let mut k = control(&c, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &todos, Some(&registro), &tablero).unwrap();
    assert_eq!((aire.sintonias, aire.puestas.len()), (0, 0), "ni una sintonía ni un cambio de ganancia");
    assert_eq!(k.piso_propio_db(), None);
    // El piso aprendido sigue valiendo: una subida real sale como anomalía, como siempre.
    assert!(registro.lock().unwrap().piso("2m", 145.0e6, -8.0, 5, 6.0).unwrap().is_some());
    // La ganancia fija queda anotada una vez (para notar si un día cambia en bandas.toml)…
    assert_eq!(registro.lock().unwrap().ganancias(50).unwrap().len(), todos.len());
    dogma::ganancia::preparar(&mut k, &mut aire, &todos, Some(&registro), &tablero).unwrap();
    assert_eq!(registro.lock().unwrap().ganancias(50).unwrap().len(), todos.len(), "…y no se repite");
    // …y si cambia, la historia de piso de cada plan empieza de nuevo.
    let c2 = cfg_rapida("8.7");
    let mut k = control(&c2, &aire);
    dogma::ganancia::preparar(&mut k, &mut aire, &todos, Some(&registro), &tablero).unwrap();
    assert_eq!(registro.lock().unwrap().piso("2m", 145.0e6, -8.0, 5, 6.0).unwrap(), None);
    assert_eq!((aire.sintonias, aire.puestas.len()), (0, 0));
}
