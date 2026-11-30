//! Pruebas del motor con IQ sintético: la verificación de la fase 1 del SPEC.

use dogma::bandas::{Config, Plan};
use dogma::barrido::{barrer, geometria};
use dogma::detector::{clasificar, detectar, Contacto};
use dogma::fuente::{ArchivoIq, Emisor, FuenteIq, Sintetica};
use dogma::registro::Registro;

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).expect("bandas.toml del repo debe ser válido")
}

fn plan(c: &Config, nombre: &str) -> Plan {
    c.planes.iter().find(|p| p.nombre == nombre).unwrap().clone()
}

fn correr(c: &Config, p: &Plan, emisores: Vec<Emisor>) -> Vec<Contacto> {
    let mut f = Sintetica::nueva(TASA, emisores, 42);
    let e = barrer(&mut f, p, &c.deteccion, c.bloques(geometria(p, TASA).n)).unwrap();
    detectar(&e, &c.deteccion)
}

#[test]
fn ruido_puro_da_cero_contactos() {
    let c = cfg();
    for nombre in ["fm", "aerea", "2m", "433", "915"] {
        let contactos = correr(&c, &plan(&c, nombre), vec![]);
        assert!(contactos.is_empty(), "plan {nombre}: ruido puro dio {contactos:?}");
    }
}

#[test]
fn un_tono_da_un_contacto_en_su_frecuencia() {
    let c = cfg();
    let p = plan(&c, "aerea");
    let g = geometria(&p, TASA);
    let hz = 121.5e6;
    let db = -10.0; // 10 dB por debajo de la potencia total del ruido
    let contactos = correr(&c, &p, vec![Emisor { hz, db, desviacion_hz: 0.0 }]);
    assert_eq!(contactos.len(), 1, "{contactos:?}");
    let k = &contactos[0];
    assert!((k.centro_hz - hz).abs() <= g.bin_hz, "centro {} Hz, esperado {hz} ± {} Hz", k.centro_hz, g.bin_hz);
    // En su bin el tono gana 10·log10(N/1.5) sobre el ruido (ventana de Hann); el tono no cae
    // exacto en el centro de un bin, así que se admite la pérdida por desalineación (hasta ~1.4 dB).
    let esperado = db + 10.0 * (g.n as f64 / 1.5).log10();
    assert!(
        (k.snr_db as f64 - esperado).abs() < 3.0,
        "snr {} dB, esperado ~{esperado:.1} dB",
        k.snr_db
    );
    assert_eq!(clasificar(&p.modulacion, k.ancho_hz), "AM");
}

#[test]
fn un_tono_bajo_el_umbral_no_se_reporta() {
    let c = cfg();
    let p = plan(&c, "aerea");
    // −35 dB + 23.4 dB de ganancia de FFT (N=512) queda bajo el ruido: no debe abrir contacto.
    let contactos = correr(&c, &p, vec![Emisor { hz: 121.5e6, db: -35.0, desviacion_hz: 0.0 }]);
    assert!(contactos.is_empty(), "{contactos:?}");
}

#[test]
fn varios_tonos_en_saltos_distintos_salen_ordenados() {
    let c = cfg();
    let p = plan(&c, "fm");
    let frecs = [88.7e6, 95.3e6, 101.1e6, 107.9e6];
    let emisores = frecs.iter().map(|hz| Emisor { hz: *hz, db: -5.0, desviacion_hz: 0.0 }).collect();
    let contactos = correr(&c, &p, emisores);
    assert_eq!(contactos.len(), frecs.len(), "{contactos:?}");
    let g = geometria(&p, TASA);
    for (k, hz) in contactos.iter().zip(frecs) {
        assert!((k.centro_hz - hz).abs() <= g.bin_hz, "{} vs {hz}", k.centro_hz);
    }
}

#[test]
fn un_tono_en_la_costura_entre_saltos_es_un_solo_contacto() {
    let c = cfg();
    let p = plan(&c, "fm");
    let g = geometria(&p, TASA);
    // Justo en la frontera entre el primer salto y el segundo.
    let hz = p.inicio_hz() + g.utiles as f64 * g.bin_hz - g.bin_hz / 2.0;
    let contactos = correr(&c, &p, vec![Emisor { hz, db: -5.0, desviacion_hz: 0.0 }]);
    assert_eq!(contactos.len(), 1, "{contactos:?}");
    assert!((contactos[0].centro_hz - hz).abs() <= g.bin_hz);
}

#[test]
fn una_emisora_fm_se_mide_ancha() {
    let c = cfg();
    let p = plan(&c, "fm");
    let hz = 98.5e6;
    let contactos = correr(&c, &p, vec![Emisor { hz, db: 10.0, desviacion_hz: 75_000.0 }]);
    assert_eq!(contactos.len(), 1, "{contactos:?}");
    let k = &contactos[0];
    assert!((k.centro_hz - hz).abs() < 20e3, "centro {}", k.centro_hz);
    assert!(k.ancho_hz > 120e3 && k.ancho_hz < 260e3, "ancho {}", k.ancho_hz);
    assert_eq!(clasificar(&p.modulacion, k.ancho_hz), "FM ancha");
}

#[test]
fn el_registro_cuenta_avistamientos_sin_duplicar_contactos() {
    let c = cfg();
    let p = plan(&c, "aerea");
    let mut reg = Registro::en_memoria().unwrap();
    for vuelta in 0..3 {
        let contactos = correr(&c, &p, vec![Emisor { hz: 121.5e6, db: -10.0, desviacion_hz: 0.0 }]);
        let con_clase: Vec<_> = contactos.into_iter().map(|k| (k, "AM")).collect();
        let r = reg.guardar(&p.nombre, p.paso_hz(), 1000 + vuelta, &con_clase, None).unwrap();
        assert_eq!((r.nuevos, r.repetidos), if vuelta == 0 { (1, 0) } else { (0, 1) });
    }
    assert_eq!(reg.total_contactos().unwrap(), 1);
    assert_eq!(reg.veces_visto("aerea", 121_500_000).unwrap(), 3);
}

#[test]
fn las_ignoradas_se_reconocen() {
    let texto = format!("{}\n[[ignorada]]\nmhz = 121.5\ntolerancia_khz = 10\n", include_str!("../bandas.toml"));
    // [[ignorada]] al final queda después de los [[plan]]: TOML lo admite como tabla de primer nivel.
    let c = Config::de_texto(&texto).unwrap();
    assert!(c.esta_ignorada(121.505e6));
    assert!(!c.esta_ignorada(121.6e6));
}

#[test]
fn configuraciones_malas_se_rechazan_con_mensaje() {
    assert!(Config::de_texto("").is_err(), "sin planes");
    let invertido = "[[plan]]\nnombre='x'\ninicio_mhz=100\nfin_mhz=90\npaso_khz=25\nresolucion_khz=5\n";
    let e = Config::de_texto(invertido).unwrap_err().to_string();
    assert!(e.contains("fin_mhz"), "{e}");
    let typo = "[[plan]]\nnombre='x'\ninicio_mhz=90\nfin_mhz=100\npaso_khz=25\nresolucion_khz=5\nprioridadd=1\n";
    assert!(Config::de_texto(typo).is_err(), "un campo mal escrito no debe pasar en silencio");
}

#[test]
fn una_captura_no_se_puede_resintonizar_y_avisa_si_se_acaba() {
    let dir = std::env::temp_dir().join(format!("dogma-prueba-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("corta.iq");
    std::fs::write(&ruta, vec![127u8; 1000]).unwrap();
    let mut f = ArchivoIq::abrir(ruta.to_str().unwrap(), TASA, 100e6).unwrap();
    assert!(f.sintonizar(100e6).is_ok());
    assert!(f.sintonizar(101e6).is_err());
    let mut buf = vec![Default::default(); 4096];
    let e = format!("{:#}", f.leer(&mut buf).unwrap_err());
    assert!(e.contains("se acabó"), "{e}");
    let vacia = dir.join("vacia.iq");
    std::fs::write(&vacia, b"").unwrap();
    assert!(ArchivoIq::abrir(vacia.to_str().unwrap(), TASA, 100e6).is_err());
    std::fs::remove_dir_all(&dir).ok();
}
