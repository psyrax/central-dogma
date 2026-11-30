//! Pruebas de la grabación de señales nuevas, las anomalías y el directorio, con IQ sintético.

use dogma::atribuciones::Atribuciones;
use dogma::bandas::{Config, Plan};
use dogma::barrido::{barrer, geometria};
use dogma::captura::{capturar, diezmar, escribir_sigmf, factor, iso, medir, Resultado};
use dogma::detector::{clasificar, detectar};
use dogma::fuente::{Emisor, FuenteIq, Sintetica};
use dogma::registro::Registro;
use dogma::seguimiento::{tras_barrido, Contexto, Informe};
use num_complex::Complex32;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    let mut c = Config::de_texto(include_str!("../bandas.toml")).expect("bandas.toml del repo debe ser válido");
    c.grabacion.segundos = 0.25; // suficiente para medir y mucho más rápido de simular
    c
}

fn atribuciones() -> Atribuciones {
    Atribuciones::de_texto(include_str!("../atribuciones.toml")).expect("atribuciones.toml del repo debe ser válido")
}

fn tono(mhz: f64, db: f64) -> Emisor {
    Emisor { hz: mhz * 1e6, db, desviacion_hz: 0.0 }
}

fn fm(mhz: f64, db: f64, desviacion_hz: f64) -> Emisor {
    Emisor { hz: mhz * 1e6, db, desviacion_hz }
}

fn muestras(emisores: Vec<Emisor>, centro_hz: f64, segundos: f64) -> Vec<Complex32> {
    let mut f = Sintetica::nueva(TASA, emisores, 7);
    f.sintonizar(centro_hz).unwrap();
    let mut buf = vec![Complex32::default(); (segundos * TASA) as usize];
    f.leer(&mut buf).unwrap();
    buf
}

fn grabada(r: Resultado) -> dogma::captura::Captura {
    match r {
        Resultado::Grabada(c) => *c,
        Resultado::Fugaz => panic!("se esperaba una grabación y salió fugaz"),
    }
}

// ------------------------------------------------------------------- medir

#[test]
fn medir_da_centro_y_ancho_reales() {
    // Portadora 300 kHz arriba del centro: angosta, por fuerte que llegue.
    for db in [-10.0, 20.0] {
        let m = medir(&muestras(vec![tono(100.3, db)], 100e6, 0.25), TASA, 300e3, 15e3, 10.0, None, false).unwrap();
        assert!((m.desplazamiento_hz - 300e3).abs() < 500.0, "{m:?}");
        assert!(m.ancho_hz <= 2500.0, "una portadora de {db} dB midió {} Hz", m.ancho_hz);
        assert!(!m.toca_orilla);
    }
    // FM con 5 kHz de desviación y tono de 1 kHz: unos 12 kHz (regla de Carson).
    let m = medir(&muestras(vec![fm(100.0, 0.0, 5000.0)], 100.3e6, 0.25), TASA, -300e3, 15e3, 10.0, None, false).unwrap();
    assert!((8e3..=20e3).contains(&m.ancho_hz), "{m:?}");
    assert!((m.desplazamiento_hz + 300e3).abs() <= 500.0, "{m:?}");
    // Una FM ancha (150 kHz): el centro es el de la banda que ocupa, no se corre hacia donde hay más potencia.
    let m = medir(&muestras(vec![fm(100.0, 10.0, 75_000.0)], 100.3e6, 0.25), TASA, -300e3, 80e3, 10.0, None, false).unwrap();
    assert!((m.desplazamiento_hz + 300e3).abs() <= 1000.0 && (140e3..=180e3).contains(&m.ancho_hz), "{m:?}");
    // Nada donde se busca: ni el ruido ni una señal que está en otro lado cuentan.
    assert!(medir(&muestras(vec![], 100e6, 0.25), TASA, 0.0, 15e3, 10.0, None, false).is_none());
    assert!(medir(&muestras(vec![tono(100.3, 0.0)], 100e6, 0.25), TASA, -300e3, 15e3, 10.0, None, false).is_none());
    assert!(medir(&[], TASA, 0.0, 15e3, 10.0, None, false).is_none());
}

#[test]
fn el_diezmado_se_ajusta_al_ancho() {
    assert_eq!(TASA / factor(TASA, 1_500.0) as f64, 16_000.0, "lo más angosto queda en 16 kS/s");
    assert_eq!(TASA / factor(TASA, 12_500.0) as f64, 32_000.0);
    assert_eq!(TASA / factor(TASA, 200_000.0) as f64, 512_000.0);
    assert_eq!(factor(TASA, 900_000.0), 1, "una señal ancha no se diezma");
    // La tasa elegida siempre deja al menos 2× el ancho.
    for ancho in [500.0, 6_000.0, 25_000.0, 150_000.0, 400_000.0, 1_400_000.0] {
        let salida = TASA / factor(TASA, ancho) as f64;
        assert!(salida >= 2.0 * ancho || salida == TASA, "{ancho} Hz → {salida} S/s");
    }
}

fn potencia(y: &[Complex32]) -> f64 {
    y.iter().map(|m| m.norm_sqr() as f64).sum::<f64>() / y.len() as f64
}

#[test]
fn diezmar_conserva_la_senal_y_quita_lo_de_afuera() {
    let n = (0.1 * TASA) as usize;
    let tono_en = |hz: f64| -> Vec<Complex32> {
        (0..n).map(|i| Complex32::from_polar(1.0, (std::f64::consts::TAU * hz * i as f64 / TASA) as f32)).collect()
    };
    // La señal buscada (en +300 kHz) sale entera y queda en el centro.
    let y = diezmar(tono_en(300e3), TASA, 300e3, 64);
    assert_eq!(y.len(), (n - (16 * 64 + 1)) / 64 + 1);
    assert!((potencia(&y) - 1.0).abs() < 0.02, "potencia {}", potencia(&y));
    let giro = y.windows(2).map(|w| (w[1] * w[0].conj()).arg().abs() as f64).sum::<f64>() / y.len() as f64;
    assert!(giro < 0.01, "debería quedar en 0 Hz; gira {giro} rad por muestra");
    // Un vecino a 100 kHz (fuera de los 32 kS/s que se guardan) casi no pasa.
    let vecino = diezmar(tono_en(400e3), TASA, 300e3, 64);
    assert!(potencia(&vecino) < 1e-4, "se coló el vecino: {}", potencia(&vecino));
    // Sin diezmar solo se centra.
    assert_eq!(diezmar(tono_en(300e3), TASA, 300e3, 1).len(), n);
}

// ---------------------------------------------------------------- capturar

#[test]
fn una_portadora_se_guarda_angosta() {
    let c = cfg();
    let mut f = Sintetica::nueva(TASA, vec![tono(121.5, -10.0)], 3);
    let cap = grabada(capturar(&mut f, 121.5e6, 12e3, &c.grabacion, 10.0, None).unwrap());
    assert_eq!(cap.tasa_hz, 16_000.0);
    assert!((cap.frecuencia_hz - 121.5e6).abs() < 500.0, "{}", cap.frecuencia_hz);
    assert_eq!(cap.huella.clase, "portadora fija");
    assert!(cap.huella.ocupacion > 0.95);
    assert_eq!(cap.ensanches, 0);
    assert!((cap.segundos() - 0.25).abs() < 0.07, "{}", cap.segundos());
}

#[test]
fn fm_angosta_y_fm_ancha_se_distinguen_y_cada_una_toma_su_ancho() {
    let c = cfg();
    let mut f = Sintetica::nueva(TASA, vec![fm(145.5, 0.0, 5000.0)], 3);
    let cap = grabada(capturar(&mut f, 145.5e6, 14e3, &c.grabacion, 10.0, None).unwrap());
    assert_eq!(cap.tasa_hz, 32_000.0);
    assert_eq!(cap.huella.clase, "FM angosta o digital de envolvente constante");

    let mut f = Sintetica::nueva(TASA, vec![fm(98.5, 10.0, 75_000.0)], 3);
    let cap = grabada(capturar(&mut f, 98.5e6, 150e3, &c.grabacion, 10.0, None).unwrap());
    assert!((120e3..=220e3).contains(&cap.medida.ancho_hz), "{:?}", cap.medida);
    assert!(cap.tasa_hz >= 2.0 * cap.medida.ancho_hz && cap.tasa_hz <= 1_024_000.0, "{}", cap.tasa_hz);
    assert_eq!(cap.huella.clase, "FM ancha");
}

#[test]
fn si_la_senal_no_cabe_se_ensancha_la_vista() {
    let c = cfg();
    // 800 kHz de ancho, pero el barrido la estimó en 300: a un lado del centro no cabe.
    let mut f = Sintetica::nueva(TASA, vec![fm(600.0, 45.0, 400_000.0)], 3);
    let cap = grabada(capturar(&mut f, 600e6, 300e3, &c.grabacion, 10.0, Some(0.0)).unwrap());
    assert_eq!(cap.ensanches, 1, "debió recentrar para darle todo el ancho");
    assert!(!cap.medida.toca_orilla, "{:?}", cap.medida);
    assert!((700e3..=900e3).contains(&cap.medida.ancho_hz), "{:?}", cap.medida);
    assert_eq!(cap.tasa_hz, TASA, "tan ancha no se diezma");

    // 1.8 MHz: ni centrada cabe en lo que deja ver el receptor.
    let mut f = Sintetica::nueva(TASA, vec![fm(600.0, 48.0, 900_000.0)], 3);
    let cap = grabada(capturar(&mut f, 600e6, 300e3, &c.grabacion, 10.0, Some(0.0)).unwrap());
    assert!(cap.medida.toca_orilla);
    assert_eq!(cap.huella.clase, "más ancha que el receptor");
    assert_eq!(cap.tasa_hz, TASA);
}

#[test]
fn rafagas_y_senal_que_ya_no_esta() {
    let c = cfg();
    let mut f = Sintetica::nueva(TASA, vec![tono(433.92, -5.0)], 3).con_pulsos(0.05, 0.3);
    let cap = grabada(capturar(&mut f, 433.92e6, 12e3, &c.grabacion, 10.0, None).unwrap());
    assert!(cap.huella.clase.starts_with("ráfagas"), "{:?}", cap.huella);
    assert!((0.15..=0.5).contains(&cap.huella.ocupacion), "{:?}", cap.huella);

    let mut f = Sintetica::nueva(TASA, vec![], 3);
    assert!(matches!(capturar(&mut f, 433.92e6, 12e3, &c.grabacion, 10.0, None).unwrap(), Resultado::Fugaz));
}

fn temporal(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-grabacion-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_file(&d);
    d
}

#[test]
fn el_sigmf_queda_completo_y_legible() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z");

    let c = cfg();
    let dir = temporal("sigmf");
    let mut f = Sintetica::nueva(TASA, vec![fm(145.5, 0.0, 5000.0)], 3);
    let cap = grabada(capturar(&mut f, 145.5e6, 14e3, &c.grabacion, 10.0, None).unwrap());
    let (ruta, bytes) = escribir_sigmf(&dir, "2m", 145.5e6, &cap, 1_700_000_000, Some((19.4, -99.1)), "prueba").unwrap();
    assert_eq!(ruta, Path::new("2m/145.5000/20231114T221320Z.sigmf-data"));
    let datos = std::fs::read(dir.join(&ruta)).unwrap();
    assert_eq!(datos.len(), cap.muestras.len() * 4, "ci16_le: 4 bytes por muestra");
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(ruta.with_extension("sigmf-meta"))).unwrap()).unwrap();
    assert_eq!(bytes as usize, datos.len() + std::fs::metadata(dir.join(ruta.with_extension("sigmf-meta"))).unwrap().len() as usize);
    assert_eq!(meta["global"]["core:datatype"], "ci16_le");
    assert_eq!(meta["global"]["core:sample_rate"], 32_000.0);
    assert_eq!(meta["global"]["core:geolocation"]["coordinates"][0], -99.1, "GeoJSON: primero la longitud");
    assert_eq!(meta["captures"][0]["core:datetime"], "2023-11-14T22:13:20Z");
    assert!((meta["captures"][0]["core:frequency"].as_f64().unwrap() - 145.5e6).abs() < 2000.0);
    assert_eq!(meta["annotations"][0]["core:sample_count"], cap.muestras.len());
    // El pico usa toda la escala de 16 bits y nada se recorta.
    let pico = datos.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap();
    assert_eq!(pico, 32767);
    // Sin posición no se inventa una.
    let (ruta2, _) = escribir_sigmf(&dir, "2m", 145.5e6, &cap, 1_700_000_001, None, "prueba").unwrap();
    let meta2: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(ruta2.with_extension("sigmf-meta"))).unwrap()).unwrap();
    assert!(meta2["global"].get("core:geolocation").is_none());
    assert_eq!(ruta2.parent(), ruta.parent(), "las grabaciones de un canal quedan en la misma carpeta");
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------- seguimiento

struct Banco {
    cfg: Config,
    atr: Atribuciones,
    reg: Mutex<Registro>,
    dir: PathBuf,
    plan: Plan,
    ts: i64,
    parar: std::sync::atomic::AtomicBool,
}

impl Banco {
    fn nuevo(nombre: &str, plan: &str) -> Self {
        let cfg = cfg();
        let plan = cfg.planes.iter().find(|p| p.nombre == plan).unwrap().clone();
        Banco { cfg, atr: atribuciones(), reg: Mutex::new(Registro::en_memoria().unwrap()), dir: temporal(nombre), plan, ts: 1_700_000_000, parar: std::sync::atomic::AtomicBool::new(false) }
    }

    /// Un barrido del plan con estos emisores; `captura` es lo que habrá en el aire al resintonizar para grabar.
    fn barrido_con(&mut self, sintetica: Sintetica, captura: Option<Sintetica>, cupo: &mut usize) -> Informe {
        self.ts += 10;
        let mut f = sintetica;
        let g = geometria(&self.plan, TASA);
        let espectro = barrer(&mut f, &self.plan, &self.cfg.deteccion, self.cfg.bloques(g.n)).unwrap();
        let contactos: Vec<_> = detectar(&espectro, &self.cfg.deteccion)
            .into_iter()
            .map(|c| {
                let clase = clasificar(&self.plan.modulacion, c.ancho_hz);
                (c, clase)
            })
            .collect();
        let ctx = Contexto { cfg: &self.cfg, atribuciones: &self.atr, capturas: &self.dir, equipo: "prueba", ganancia_db: None };
        let mut otra = captura;
        let grabadora: Option<&mut dyn FuenteIq> = match otra.as_mut() {
            Some(o) => Some(o),
            None => Some(&mut f),
        };
        tras_barrido(&self.reg, grabadora, &self.plan, &g, &espectro, &contactos, &ctx, None, cupo, self.ts, &self.parar).unwrap()
    }

    fn barrido(&mut self, emisores: Vec<Emisor>) -> Informe {
        self.barrido_con(Sintetica::nueva(TASA, emisores, self.ts as u64), None, &mut 3)
    }

    fn archivos(&self) -> usize {
        fn contar(d: &Path) -> usize {
            std::fs::read_dir(d).map_or(0, |e| {
                e.flatten().map(|x| if x.path().is_dir() { contar(&x.path()) } else { usize::from(x.path().extension().is_some_and(|e| e == "sigmf-data")) }).sum()
            })
        }
        contar(&self.dir)
    }

    fn tipos(&self) -> Vec<String> {
        let mut t: Vec<String> = self.reg.lock().unwrap().anomalias(None, 100).unwrap().into_iter().map(|a| a.tipo).collect();
        t.reverse();
        t
    }
}

impl Drop for Banco {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn un_canal_nuevo_se_graba_una_sola_vez() {
    let mut b = Banco::nuevo("una-vez", "aerea");
    let i = b.barrido(vec![tono(121.5, -10.0)]);
    assert_eq!((i.resumen.nuevos, i.grabadas), (1, 1), "{:?}", i.avisos);
    assert!(i.avisos[0].starts_with("grabada") && i.avisos[0].contains("portadora fija") && i.avisos[0].contains("aerea/121.5000/"), "{:?}", i.avisos);
    assert!(i.novedades);
    assert_eq!(b.archivos(), 1);
    // La siguiente vuelta la vuelve a ver, pero ya la tiene.
    let i = b.barrido(vec![tono(121.5, -10.0)]);
    assert_eq!((i.resumen.repetidos, i.grabadas), (1, 0));
    assert!(i.avisos.is_empty() && !i.novedades, "{:?}", i.avisos);
    assert_eq!(b.archivos(), 1);
    assert_eq!(b.reg.lock().unwrap().total_grabaciones().unwrap(), 1);
    let f = b.reg.lock().unwrap().frecuencias("aerea").unwrap();
    assert_eq!((f.len(), f[0].hz, f[0].grabaciones, f[0].huella.as_deref()), (1, 121_500_000, 1, Some("portadora fija")));
    assert!(f[0].ancho_medido_hz.unwrap() <= 2500, "el ancho del directorio es el medido, no el del barrido");
}

#[test]
fn el_cupo_por_vuelta_se_respeta_y_lo_pendiente_se_graba_despues() {
    let mut b = Banco::nuevo("cupo", "aerea");
    let tres = || vec![tono(120.0, -10.0), tono(125.0, -4.0), tono(130.0, -8.0)];
    let mut cupo = 1;
    let i = b.barrido_con(Sintetica::nueva(TASA, tres(), 1), None, &mut cupo);
    assert_eq!((i.resumen.nuevos, i.grabadas, cupo), (3, 1, 0));
    assert!(i.avisos[0].contains("125.0"), "la más fuerte va primero: {:?}", i.avisos);
    let mut cupo = 5;
    let i = b.barrido_con(Sintetica::nueva(TASA, tres(), 2), None, &mut cupo);
    assert_eq!((i.grabadas, cupo), (2, 3), "las otras dos se graban cuando hay cupo: {:?}", i.avisos);
    assert_eq!(b.archivos(), 3);
}

#[test]
fn una_senal_fugaz_se_reintenta_pocas_veces_y_no_deja_archivo() {
    let mut b = Banco::nuevo("fugaz", "aerea");
    for intento in 1..=5 {
        // El barrido la ve, pero al resintonizar para grabar ya no hay nada.
        let i = b.barrido_con(Sintetica::nueva(TASA, vec![tono(121.5, -10.0)], intento), Some(Sintetica::nueva(TASA, vec![], 99)), &mut 3);
        assert_eq!(i.grabadas, 0);
        if intento <= 3 {
            assert!(i.avisos[0].starts_with("fugaz") && i.avisos[0].contains(&format!("intento {intento} de 3")), "{:?}", i.avisos);
        } else {
            assert!(i.avisos.is_empty(), "tras 3 intentos ya no insiste: {:?}", i.avisos);
        }
    }
    assert_eq!(b.archivos(), 0);
}

#[test]
fn cuando_no_se_debe_o_no_se_puede_grabar() {
    // Plan con grabar = false.
    let mut b = Banco::nuevo("no-grabar", "aerea");
    b.plan.grabar = false;
    assert_eq!(b.barrido(vec![tono(121.5, -10.0)]).grabadas, 0);
    assert_eq!(b.archivos(), 0);

    // Grabación apagada en la configuración.
    let mut b = Banco::nuevo("apagada", "aerea");
    b.cfg.grabacion.activo = false;
    assert_eq!(b.barrido(vec![tono(121.5, -10.0)]).grabadas, 0);

    // Tope de espacio alcanzado: avisa qué hacer y no graba.
    let mut b = Banco::nuevo("tope", "aerea");
    b.cfg.grabacion.max_mb = 0.0;
    let i = b.barrido(vec![tono(121.5, -10.0)]);
    assert!(i.grabadas == 0 && i.avisos[0].starts_with("SIN GRABACIÓN") && i.avisos[0].contains("max_mb"), "{:?}", i.avisos);

    // La carpeta de capturas no se puede crear (hay un archivo con ese nombre): avisa y el barrido sigue.
    let mut b = Banco::nuevo("estorbo", "aerea");
    std::fs::write(&b.dir, b"no soy una carpeta").unwrap();
    let i = b.barrido(vec![tono(121.5, -10.0)]);
    assert!(i.grabadas == 0 && i.avisos[0].starts_with("SIN GRABACIÓN") && i.avisos[0].contains("no se pudo crear"), "{:?}", i.avisos);
    assert_eq!(i.resumen.nuevos, 1, "el contacto sí quedó registrado");
    // Y como no quedó grabada, se intenta otra vez cuando se pueda.
    std::fs::remove_file(&b.dir).unwrap();
    assert_eq!(b.barrido(vec![tono(121.5, -10.0)]).grabadas, 1);

    // Sin fuente que se pueda resintonizar (una captura reproducida) no se graba, pero sí se registra.
    let b = Banco::nuevo("sin-fuente", "aerea");
    let mut f = Sintetica::nueva(TASA, vec![tono(121.5, -10.0)], 1);
    let g = geometria(&b.plan, TASA);
    let espectro = barrer(&mut f, &b.plan, &b.cfg.deteccion, b.cfg.bloques(g.n)).unwrap();
    let contactos: Vec<_> = detectar(&espectro, &b.cfg.deteccion).into_iter().map(|c| (c, "AM")).collect();
    let ctx = Contexto { cfg: &b.cfg, atribuciones: &b.atr, capturas: &b.dir, equipo: "prueba", ganancia_db: None };
    let i = tras_barrido(&b.reg, None, &b.plan, &g, &espectro, &contactos, &ctx, None, &mut 3, 1, &b.parar).unwrap();
    assert_eq!((i.resumen.nuevos, i.grabadas), (1, 0));
}

#[test]
fn una_senal_ancha_que_se_corre_sigue_siendo_la_misma() {
    // Como la de ~600 kHz en 997 MHz vista con el NESDR: cada barrido cae en otro canal de 100 kHz.
    let mut b = Banco::nuevo("corrida", "915");
    let i = b.barrido(vec![fm(910.0, 30.0, 150_000.0)]);
    assert_eq!((i.resumen.nuevos, i.grabadas), (1, 1), "{:?}", i.avisos);
    for corrida in [0.15, -0.1, 0.08] {
        let i = b.barrido(vec![fm(910.0 + corrida, 30.0, 150_000.0)]);
        assert_eq!((i.resumen.nuevos, i.resumen.repetidos, i.grabadas), (0, 1, 0), "corrida {corrida} MHz: {:?}", i.avisos);
    }
    assert_eq!(b.archivos(), 1);
    assert_eq!(b.reg.lock().unwrap().frecuencias("915").unwrap().len(), 1);
    // Pero dos portadoras angostas en canales vecinos siguen siendo dos.
    let mut b = Banco::nuevo("vecinas", "915");
    let i = b.barrido(vec![tono(910.0, -5.0), tono(910.1, -5.0)]);
    assert_eq!((i.resumen.nuevos, i.grabadas), (2, 2), "{:?}", i.avisos);
}

#[test]
fn una_portadora_en_un_multiplo_del_cristal_se_anota_como_espuria() {
    let c = cfg();
    assert_eq!(c.radio.multiplo_del_cristal(230.4e6), Some(8.0));
    assert_eq!(c.radio.multiplo_del_cristal(129.6e6 + 3000.0), Some(4.5), "dentro de la tolerancia del cristal");
    assert_eq!(c.radio.multiplo_del_cristal(121.5e6), None);
    assert_eq!(c.radio.multiplo_del_cristal(14.4e6), None, "el propio medio cristal no cuenta");
    let mut b = Banco::nuevo("cristal", "2m");
    let i = b.barrido(vec![tono(144.0005, -5.0), tono(146.52, -5.0)]);
    assert_eq!(i.grabadas, 2, "{:?}", i.avisos);
    let f = b.reg.lock().unwrap().frecuencias("2m").unwrap();
    assert_eq!(f[0].huella.as_deref(), Some("portadora fija (5 × 28.8 MHz: espuria del cristal del receptor)"));
    assert_eq!(f[1].huella.as_deref(), Some("portadora fija"));
}

#[test]
fn con_ctrl_c_no_se_empiezan_grabaciones_y_lo_debil_no_es_anomalia() {
    let mut b = Banco::nuevo("parar", "aerea");
    b.parar.store(true, std::sync::atomic::Ordering::Relaxed);
    let i = b.barrido(vec![tono(121.5, -10.0)]);
    assert_eq!((i.resumen.nuevos, i.grabadas), (1, 0), "se registra pero no se graba: {:?}", i.avisos);
    // Al seguir en otra corrida, se graba: quedó pendiente.
    b.parar.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(b.barrido(vec![tono(121.5, -10.0)]).grabadas, 1);

    // Una señal nueva a ras del umbral (como los parpadeos del ruido con ganancia alta en la Pi)
    // se registra, pero no se anuncia.
    for _ in 0..6 {
        b.barrido(vec![tono(121.5, -10.0)]);
    }
    b.cfg.anomalias.margen_db = 30.0;
    let i = b.barrido(vec![tono(121.5, -10.0), tono(127.0, -8.0)]);
    assert_eq!((i.resumen.nuevos, i.anomalias), (1, 0), "{:?}", i.avisos);
}

// --------------------------------------------------------------- anomalías

#[test]
fn senal_nueva_y_salto_de_potencia_tras_el_aprendizaje() {
    let mut b = Banco::nuevo("nueva", "aerea");
    // Durante el aprendizaje (5 barridos) todo lo que aparece es «lo normal».
    for _ in 0..6 {
        let i = b.barrido(vec![tono(121.5, -10.0)]);
        assert_eq!(i.anomalias, 0, "{:?}", i.avisos);
    }
    // Aparece algo donde nunca hubo nada.
    let i = b.barrido(vec![tono(121.5, -10.0), tono(127.0, -8.0)]);
    assert_eq!(i.anomalias, 1, "{:?}", i.avisos);
    assert!(i.avisos.iter().any(|a| a.starts_with("ANOMALÍA [nueva] 127.0000 MHz") && a.contains("6 barridos")), "{:?}", i.avisos);
    assert_eq!(i.grabadas, 1, "y además se graba");
    // La conocida llega 15 dB más fuerte.
    let i = b.barrido(vec![tono(121.5, 5.0), tono(127.0, -8.0)]);
    assert!(i.avisos.iter().any(|a| a.starts_with("ANOMALÍA [potencia] 121.5000 MHz") && a.contains("15 dB")), "{:?}", i.avisos);
    // Si sigue igual de fuerte ya no es novedad.
    assert_eq!(b.barrido(vec![tono(121.5, 5.0), tono(127.0, -8.0)]).anomalias, 0);
    assert_eq!(b.tipos(), ["nueva", "potencia"]);
}

#[test]
fn una_senal_habitual_que_desaparece_avisa_una_vez() {
    let mut b = Banco::nuevo("ausencia", "aerea");
    for _ in 0..6 {
        b.barrido(vec![tono(121.5, -10.0), tono(130.0, -10.0)]);
    }
    // 130.0 sigue; 121.5 deja de estar. A los 5 barridos sin ella se avisa, no antes ni después.
    for sin_ella in 1..=7 {
        let i = b.barrido(vec![tono(130.0, -10.0)]);
        let esperadas = usize::from(sin_ella == 5);
        assert_eq!(i.anomalias, esperadas, "barrido {sin_ella} sin la señal: {:?}", i.avisos);
        if sin_ella == 5 {
            assert!(i.avisos[0].starts_with("ANOMALÍA [ausencia] 121.5000 MHz") && i.avisos[0].contains("100 %"), "{:?}", i.avisos);
        }
    }
    assert!(b.reg.lock().unwrap().frecuencias("aerea").unwrap()[0].ausente);
    // Vuelve: deja de estar marcada y, si se va otra vez, se vuelve a avisar.
    b.barrido(vec![tono(121.5, -10.0), tono(130.0, -10.0)]);
    assert!(!b.reg.lock().unwrap().frecuencias("aerea").unwrap()[0].ausente);
    assert_eq!(b.tipos(), ["ausencia"]);

    // Una señal que solo se vio de vez en cuando no es «habitual»: su ausencia no es noticia.
    let mut b = Banco::nuevo("esporadica", "aerea");
    for k in 0..12 {
        b.barrido(if k % 3 == 0 { vec![tono(121.5, -10.0)] } else { vec![] });
    }
    for _ in 0..8 {
        assert_eq!(b.barrido(vec![]).anomalias, 0);
    }
}

#[test]
fn el_piso_de_ruido_que_sube_avisa_una_vez_por_episodio() {
    let mut b = Banco::nuevo("piso", "2m");
    let ruido = |b: &mut Banco, db: f64| {
        let f = Sintetica::nueva(TASA, vec![], b.ts as u64).con_ruido_db(db);
        b.barrido_con(f, None, &mut 3)
    };
    for _ in 0..6 {
        assert_eq!(ruido(&mut b, 0.0).anomalias, 0);
    }
    assert_eq!(ruido(&mut b, 2.0).anomalias, 0, "2 dB de variación no es anomalía");
    // Sube 10 dB en toda la banda: un solo aviso, con el tramo completo.
    let i = ruido(&mut b, 10.0);
    assert_eq!(i.anomalias, 1, "{:?}", i.avisos);
    assert!(i.avisos[0].starts_with("ANOMALÍA [piso]") && i.avisos[0].contains("3 de 3 tramos") && i.avisos[0].contains("144.000"), "{:?}", i.avisos);
    // Mientras dure no se repite, y la media no se contamina: al bajar y volver a subir, avisa de nuevo.
    assert_eq!(ruido(&mut b, 10.0).anomalias, 0);
    assert_eq!(ruido(&mut b, 10.0).anomalias, 0);
    assert_eq!(ruido(&mut b, 0.0).anomalias, 0);
    assert_eq!(ruido(&mut b, 10.0).anomalias, 1);
    assert_eq!(b.tipos(), ["piso", "piso"]);
}

#[test]
fn una_senal_fuera_del_perfil_de_su_segmento() {
    // Una FM de ~150 kHz en la banda aérea, donde se esperan canales de hasta 25 kHz.
    let mut b = Banco::nuevo("perfil", "aerea");
    let i = b.barrido(vec![fm(121.5, 10.0, 75_000.0)]);
    // Con la resolución fina de esta banda el barrido la ve partida en varios contactos; es una
    // sola señal: se graba una vez y los demás canales quedan anotados como parte de ella.
    assert!(i.resumen.nuevos >= 2, "{:?}", i.resumen);
    assert_eq!((i.grabadas, i.anomalias), (1, 1), "{:?}", i.avisos);
    assert!(i.avisos.iter().any(|a| a.starts_with("ANOMALÍA [perfil] 121.500") && a.contains("Móvil aeronáutico") && a.contains("hasta 25 kHz")), "{:?}", i.avisos);
    let f = b.reg.lock().unwrap().frecuencias("aerea").unwrap();
    assert_eq!(f.iter().filter(|x| x.grabaciones == 1).count(), 1);
    assert!(f.iter().filter(|x| x.grabaciones == 0).all(|x| x.huella.as_deref().is_some_and(|h| h.starts_with("parte de la señal de 121.500") && h.ends_with("(FM ancha)"))), "{f:?}");
    // En la vuelta siguiente no se vuelve a grabar desde ningún canal.
    let i = b.barrido(vec![fm(121.5, 10.0, 75_000.0)]);
    assert_eq!((i.grabadas, b.archivos()), (0, 1), "{:?}", i.avisos);
    // La misma señal en la banda de FM es lo normal.
    let mut b = Banco::nuevo("perfil-fm", "fm");
    let i = b.barrido(vec![fm(98.5, 10.0, 75_000.0)]);
    assert_eq!((i.grabadas, i.anomalias), (1, 0), "{:?}", i.avisos);
    // Y con las anomalías apagadas no se reporta nada, pero se sigue grabando.
    let mut b = Banco::nuevo("perfil-apagado", "aerea");
    b.cfg.anomalias.activo = false;
    let i = b.barrido(vec![fm(121.5, 10.0, 75_000.0)]);
    assert_eq!((i.grabadas, i.anomalias), (1, 0));
}

// -------------------------------------------------- directorio y referencia

#[test]
fn el_directorio_lista_bandas_frecuencias_grabaciones_y_anomalias() {
    let mut b = Banco::nuevo("directorio", "aerea");
    let vacio = dogma::directorio::generar(&b.reg.lock().unwrap(), &b.cfg, &b.atr, 1_700_000_000).unwrap();
    assert!(vacio.contains("Todavía no hay barridos"));
    for _ in 0..6 {
        b.barrido(vec![tono(121.5, -10.0)]);
    }
    b.barrido(vec![tono(127.0, -8.0)]);
    let texto = dogma::directorio::generar(&b.reg.lock().unwrap(), &b.cfg, &b.atr, 1_700_000_100).unwrap();
    assert!(texto.contains("| aerea | 118.000–137.000 MHz | 7 |"), "{texto}");
    assert!(texto.contains("## aerea — Banda aérea (AM)") && texto.contains("Atribución: Móvil aeronáutico (voz AM)."), "{texto}");
    let fila = texto.lines().find(|l| l.starts_with("| 121.5000 |")).expect("fila de 121.5");
    assert!(fila.contains("Móvil aeronáutico (voz AM)") && fila.contains("portadora fija") && fila.contains("| 6 | 86 % |"), "{fila}");
    assert!(fila.contains("`aerea/121.5000/") && fila.contains("1.5 kHz"), "{fila}");
    let nueva = texto.lines().find(|l| l.starts_with("| 127.0000 |")).expect("fila de 127.0");
    assert!(nueva.contains("| 1 | 100 % |"), "{nueva}");
    assert!(texto.contains("| nueva | aerea | 127.0000 | Móvil aeronáutico (voz AM) |"), "{texto}");
    // Se escribe entero y se puede regenerar encima.
    let ruta = dogma::directorio::escribir(&b.dir, &texto).unwrap();
    dogma::directorio::escribir(&b.dir, &texto).unwrap();
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), texto);
    assert!(!b.dir.join(".DIRECTORIO.md.tmp").exists());
}

#[test]
fn las_atribuciones_cubren_todo_el_alcance_sin_huecos() {
    let a = atribuciones();
    let mut s: Vec<_> = a.segmentos.iter().collect();
    s.sort_by(|x, y| x.inicio_mhz.total_cmp(&y.inicio_mhz));
    assert!(s[0].inicio_mhz <= 24.0 && s.last().unwrap().fin_mhz >= 1750.0);
    for par in s.windows(2) {
        assert!((par[0].fin_mhz - par[1].inicio_mhz).abs() < 1e-9, "hueco o traslape entre «{}» y «{}»", par[0].servicio, par[1].servicio);
    }
    assert_eq!(a.de(98.5e6).unwrap().servicio, "Radiodifusión FM");
    assert!(a.de(1090e6).unwrap().nota.contains("ADS-B"));
    assert!(a.de(406.05e6).unwrap().servicio.contains("emergencia"));
    assert!(a.de(10e6).is_none() && a.de(1780e6).is_none());
    // Cada plan de bandas.toml cae en algún segmento.
    for p in &cfg().planes {
        assert!(a.de(p.inicio_hz() + 1.0).is_some(), "el plan {} no tiene atribución", p.nombre);
    }
    assert!(a.fuera_de_perfil(98.5e6, 180e3).is_none());
    assert!(a.fuera_de_perfil(98.5e6, 1.5e3).unwrap().contains("al menos 100 kHz"));
    assert!(a.fuera_de_perfil(121.5e6, 30e3).is_none(), "dentro de la tolerancia de ×1.5");
    assert!(a.fuera_de_perfil(500e6, 5e3).is_none(), "sin ancho esperado no hay perfil que romper");
    assert!(Atribuciones::de_texto("[[segmento]]\ninicio_mhz=2\nfin_mhz=1\nservicio='x'").is_err());
}

#[test]
fn una_base_anterior_se_migra_y_sus_canales_cuentan_como_sin_grabar() {
    let ruta = temporal("vieja.db");
    rusqlite::Connection::open(&ruta)
        .unwrap()
        .execute_batch(
            "CREATE TABLE contactos (id INTEGER PRIMARY KEY, plan TEXT NOT NULL, frecuencia_hz INTEGER NOT NULL,
               ancho_hz INTEGER NOT NULL, clase TEXT NOT NULL, primera_vez INTEGER NOT NULL, ultima_vez INTEGER NOT NULL,
               veces_visto INTEGER NOT NULL, potencia_max_db REAL NOT NULL, snr_max_db REAL NOT NULL, UNIQUE (plan, frecuencia_hz));
             INSERT INTO contactos VALUES (1, 'aerea', 121500000, 12000, 'AM', 1, 2, 40, -20.0, 15.0);",
        )
        .unwrap();
    for _ in 0..2 {
        let mut reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
        let f = reg.frecuencias("aerea").unwrap();
        assert_eq!((f[0].veces, f[0].huella.clone(), f[0].primera_vuelta), (40, None, None));
        // Una señal vieja no se reporta como ausente: no se sabe en qué barrido se vio.
        assert!(reg.ausentes("aerea", 100, 5, 0.8, 5).unwrap().is_empty());
    }
    let _ = std::fs::remove_file(&ruta);
}

#[test]
fn bandas_toml_trae_grabacion_y_anomalias() {
    let c = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    assert!(c.grabacion.activo && c.grabacion.segundos == 2.0 && c.grabacion.max_por_vuelta == 3 && c.grabacion.max_mb == 500.0);
    assert!(c.anomalias.activo && c.anomalias.aprendizaje == 5);
    assert!(c.planes.iter().all(|p| p.grabar));
    let base = "[[plan]]\nnombre='a'\ninicio_mhz=1\nfin_mhz=2\npaso_khz=1\nresolucion_khz=1\n";
    assert!(!Config::de_texto(&format!("{base}grabar=false\n")).unwrap().planes[0].grabar);
    assert!(Config::de_texto(&format!("[grabacion]\nsegundos=0\n{base}")).is_err());
    assert!(Config::de_texto(&format!("[grabacion]\nsegundos=600\n{base}")).is_err());
    assert!(Config::de_texto(&format!("[anomalias]\naprendizaje=0\n{base}")).is_err());
}
