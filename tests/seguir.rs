//! Seguir sola (etapa 3 de SPEC-seguir.md): el vigía, la elección de contactos, el tablero y la
//! estancia de punta a punta con fuente sintética. Sin radio ni ventana.

use dogma::audio::Destino;
use dogma::bandas::{Config, Plan, Seguir};
use dogma::catalogo::{Catalogo, Senal};
use dogma::detector::Contacto;
use dogma::fija::estancias;
use dogma::fuente::{Emisor, Sintetica};
use dogma::registro::Registro;
use dogma::seguir::{candidatos, senal_de, Motivo, Seguidor, Vigia};
use dogma::tablero::{Tablero, MAX_EXCLUIDAS};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).unwrap()
}

fn encendido() -> Config {
    let mut c = cfg();
    c.seguir.activo = true;
    c
}

fn plan(c: &Config, nombre: &str) -> Plan {
    c.planes.iter().find(|p| p.nombre == nombre).unwrap().clone()
}

fn catalogo() -> Catalogo {
    Catalogo::de_texto(include_str!("../catalogo.toml")).unwrap()
}

fn contacto(mhz: f64, snr: f32) -> (Contacto, &'static str) {
    (Contacto { centro_hz: mhz * 1e6, ancho_hz: 8e3, pico_db: -40.0 + snr, snr_db: snr }, "NFM")
}

fn seg(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

/// Pasa lecturas cada 200 ms según `presente(t)` hasta que el vigía suelte. Devuelve (motivo, segundos).
fn correr_vigia(reglas: &Seguir, presente: impl Fn(f64) -> bool) -> (Motivo, f64) {
    let t0 = Instant::now();
    let mut v = Vigia::nuevo(reglas, t0);
    let mut t = 0.0;
    loop {
        t += 0.2;
        assert!(t < 10_000.0, "el vigía nunca soltó");
        if let Some(m) = v.lectura(presente(t), if presente(t) { 20.0 } else { 2.0 }, t0 + seg(t)) {
            return (m, t);
        }
    }
}

#[test]
fn de_fabrica_esta_apagado_y_solo_los_planes_de_voz_se_siguen() {
    let c = cfg();
    assert!(!c.seguir.activo, "seguir debe venir apagado: no cambia lo que ya corre");
    let seguidos: Vec<&str> = c.planes.iter().filter(|p| p.seguir).map(|p| p.nombre.as_str()).collect();
    assert_eq!(seguidos, ["aerea", "2m", "marino", "70cm", "frs"]);
    // Reglas imposibles no pasan.
    let malo = |extra: &str| Config::de_texto(&format!("{}\n{extra}", include_str!("../bandas.toml").replace("[seguir]", "[seguir_x]"))).is_err();
    assert!(malo("[seguir]\nmax_s = 1\nconfirmar_s = 2\n"));
    assert!(malo("[seguir]\nespera_s = 0\n"));
}

#[test]
fn el_vigia_suelta_por_fugaz_callo_tope_y_constante() {
    let r = Seguir::default();
    // Nunca apareció: fugaz al cumplirse la confirmación.
    let (m, t) = correr_vigia(&r, |_| false);
    assert_eq!(m, Motivo::Fugaz);
    assert!((t - r.confirmar_s).abs() <= 0.21, "fugaz a los {t} s");
    // Habló 10 s y calló: se suelta tras la espera, no antes.
    let (m, t) = correr_vigia(&r, |t| t <= 10.0);
    assert_eq!(m, Motivo::Callo);
    assert!((t - (10.0 + r.espera_s)).abs() <= 0.21, "calló a los {t} s");
    // Una pausa más corta que la espera no la suelta: termina por el silencio final.
    let (m, t) = correr_vigia(&r, |t| t <= 5.0 || (7.0..=12.0).contains(&t));
    assert_eq!(m, Motivo::Callo);
    assert!(t > 12.0 + r.espera_s - 0.21, "soltó en la pausa: {t} s");
    // Apareció tarde pero dentro de la confirmación: no es fugaz.
    let (m, _) = correr_vigia(&r, |t| (1.0..=4.0).contains(&t));
    assert_eq!(m, Motivo::Callo);
    // Nunca calla: constante al llegar al tope.
    let (m, t) = correr_vigia(&r, |_| true);
    assert_eq!(m, Motivo::Constante);
    assert!((t - r.max_s).abs() <= 0.21);
    // Va y viene sin llegar a la espera: tope, sin excluirla.
    let (m, t) = correr_vigia(&r, |t| (t % 4.0) < 2.0);
    assert_eq!(m, Motivo::Tope);
    assert!((t - r.max_s).abs() <= 0.21);
    assert!(Motivo::Tope.con_reposo() && Motivo::Fugaz.con_reposo() && Motivo::Saltada.con_reposo());
    assert!(!Motivo::Callo.con_reposo(), "si vuelve a hablar, el siguiente barrido debe retomarla");
}

#[test]
fn el_vigia_cuenta_el_tiempo_con_senal_y_el_nivel_maximo() {
    let r = Seguir::default();
    let t0 = Instant::now();
    let mut v = Vigia::nuevo(&r, t0);
    for i in 1..=10 {
        assert!(v.lectura(true, 10.0 + i as f32, t0 + seg(0.2 * i as f64)).is_none());
    }
    assert!(v.lectura(false, f32::NAN, t0 + seg(2.2)).is_none());
    let s = Senal::manual(146.52, 12.5);
    let e = v.estancia(&s, 1000, Motivo::Saltada, t0 + seg(2.4));
    assert!((e.presente_s - 2.0).abs() < 1e-6 && (e.segundos - 2.4).abs() < 1e-6, "{e:?}");
    assert_eq!(e.maximo_db, Some(20.0));
    assert!(e.linea().contains("146.5200 MHz") && e.linea().contains("saltada"), "{}", e.linea());
}

#[test]
fn los_candidatos_van_del_mas_fuerte_al_mas_debil_y_respetan_exclusiones() {
    let c = encendido();
    let cat = catalogo();
    let p = plan(&c, "2m");
    let nadie = |_: f64| false;
    let vacio = Seguidor::default();
    let ahora = Instant::now();
    let vistos = [contacto(145.2104, 14.0), contacto(146.5195, 30.0), contacto(147.3, 22.0), contacto(144.0, 40.0)];

    // Apagado, o en un plan sin `seguir`, no hay candidatos.
    assert!(candidatos(&p, &vistos, &cfg(), &cat, &nadie, &vacio, ahora).is_empty());
    assert!(candidatos(&plan(&c, "fm"), &[contacto(96.1, 30.0)], &c, &cat, &nadie, &vacio, ahora).is_empty());

    // 144.0 MHz es 5 × 28.8: espuria del cristal del receptor, aunque sea la más fuerte.
    let r = candidatos(&p, &vistos, &c, &cat, &nadie, &vacio, ahora);
    assert_eq!(r.len(), c.seguir.max_por_plan);
    assert_eq!(r[0].mhz, 146.52, "primero la más fuerte, en su canal");
    assert_eq!(r[0].nombre, cat.exacta(146.52).unwrap().nombre, "con la ficha del catálogo");
    assert_eq!(r[1].mhz, 147.3);
    assert_eq!((r[1].modulacion.as_str(), r[1].ancho_khz), ("nfm", 12.5), "sin ficha: la modulación y el paso del plan");

    // Excluida por la sesión: entra la siguiente.
    let sin_simplex = |hz: f64| (hz - 146.52e6).abs() < 6e3;
    let r = candidatos(&p, &vistos, &c, &cat, &sin_simplex, &vacio, ahora);
    assert_eq!(r.iter().map(|s| s.mhz).collect::<Vec<_>>(), [147.3, 145.2125]);

    // En reposo tras un tope; al vencer vuelve a contar. Tras «calló» no hay reposo.
    let mut seguidor = Seguidor::default();
    let estancia = |mhz: f64, salida| Vigia::nuevo(&c.seguir, ahora).estancia(&senal_de(&p, &contacto(mhz, 20.0).0, &cat), 0, salida, ahora);
    seguidor.anotar(&estancia(146.52, Motivo::Tope), &c.seguir, ahora);
    seguidor.anotar(&estancia(147.3, Motivo::Callo), &c.seguir, ahora);
    assert_eq!(seguidor.en_reposo_total(), 1);
    assert_eq!(candidatos(&p, &vistos, &c, &cat, &nadie, &seguidor, ahora)[0].mhz, 147.3);
    let despues = ahora + seg(c.seguir.reposo_s + 1.0);
    assert_eq!(candidatos(&p, &vistos, &c, &cat, &nadie, &seguidor, despues)[0].mhz, 146.52);

    // A ras del umbral no se detiene: el ruido también parpadea ahí (visto en la Pi sin antena).
    let debil = [contacto(147.3, c.deteccion.umbral_db + c.seguir.margen_db - 0.5)];
    assert!(candidatos(&p, &debil, &c, &cat, &nadie, &vacio, ahora).is_empty());

    // Dos contactos en el mismo canal son una sola parada.
    let dobles = [contacto(147.3, 22.0), contacto(147.3021, 20.0)];
    assert_eq!(candidatos(&p, &dobles, &c, &cat, &nadie, &vacio, ahora).len(), 1);
}

#[test]
fn el_tablero_distingue_lo_seguido_de_lo_fijado_a_mano() {
    let c = encendido();
    let t = Tablero::nuevo(&c);
    assert!(t.seguir_activo());
    let (a, b) = (Senal::manual(146.52, 12.5), Senal::manual(121.5, 25.0));

    // Lo manual manda: el escáner no pisa una señal ya pedida.
    t.fijar(Some(a.clone()));
    assert!(!t.seguir_contacto(b.clone()));
    assert!(!t.es_seguida(&a) && !t.excluir(), "X no excluye una señal fijada a mano");
    t.fijar(None);

    // Seguida: el sonido encendido se conserva al soltarla sola y al saltarla con B.
    assert!(t.seguir_contacto(a.clone()) && t.es_seguida(&a));
    t.audio_pedir(true);
    t.soltar_seguida(&a);
    assert!(t.objetivo().is_none() && t.audio_pedido().0);
    assert!(t.seguir_contacto(b.clone()));
    t.fijar(None); // B
    assert!(t.objetivo().is_none() && t.audio_pedido().0, "saltar conserva el sonido para la siguiente");
    // Fijar a mano desde el barrido arranca con el sonido apagado.
    t.fijar(Some(a.clone()));
    assert!(!t.audio_pedido().0 && !t.es_seguida(&a));
    t.fijar(None);

    // Fijar a mano durante una seguida la reemplaza y deja de ser seguida.
    assert!(t.seguir_contacto(a.clone()));
    t.fijar(Some(b.clone()));
    assert!(!t.es_seguida(&b) && t.objetivo() == Some(b.clone()));
    t.soltar_seguida(&b);
    assert_eq!(t.objetivo(), Some(b), "el motor no suelta lo que fijó el usuario");
    t.fijar(None);

    // X excluye la seguida y la suelta. La lista tiene tope.
    assert!(t.seguir_contacto(a.clone()) && t.excluir());
    assert!(t.objetivo().is_none() && t.excluida(146.52e6) && t.excluida(146.525e6) && !t.excluida(146.54e6));
    for i in 0..(MAX_EXCLUIDAS + 50) {
        t.excluir_hz(400e6 + i as f64 * 1e5, 6e3);
    }
    assert_eq!(t.leer(|e| e.excluidas.len()), MAX_EXCLUIDAS);

    // Apagarlo en AJUSTES llega a la configuración que usa el motor.
    let mut v = dogma::ajustes::Vigentes::de(&c, 20.0);
    v.seguir = false;
    t.ajustar(&v);
    assert!(!t.vigente(&c).seguir.activo);
}

/// Reglas cortas para no esperar un minuto en la prueba.
fn rapido() -> Config {
    let mut c = encendido();
    c.seguir.confirmar_s = 0.5;
    c.seguir.espera_s = 0.6;
    c.seguir.max_s = 1.5;
    c
}

fn sin_audio() -> Destino {
    Destino::Comando(String::new())
}

#[test]
fn una_portadora_constante_llega_al_tope_se_excluye_y_el_motor_queda_libre() {
    let c = rapido();
    let t = Tablero::nuevo(&c);
    let s = Senal { mhz: 147.3, nombre: "prueba".into(), indicativo: String::new(), modulacion: "nfm".into(), ancho_khz: 12.5, nota: String::new(), confirmada: false };
    let mut f = Sintetica::nueva(TASA, vec![Emisor { hz: 147.3e6, db: -5.0, desviacion_hz: 0.0 }], 7);
    assert!(t.seguir_contacto(s.clone()));
    let t0 = Instant::now();
    let (lecturas, hechas) = estancias(&mut f, &c, &t, &AtomicBool::new(false), &sin_audio()).unwrap();
    assert!(lecturas >= 3 && t0.elapsed() < Duration::from_secs(30));
    assert_eq!(hechas.len(), 1);
    let e = &hechas[0];
    assert_eq!(e.salida, Motivo::Constante, "{e:?}");
    assert!(e.segundos >= c.seguir.max_s && e.presente_s > 0.5 * e.segundos && e.maximo_db.unwrap() > 10.0, "{e:?}");
    assert!(t.objetivo().is_none() && t.excluida(s.hz()), "debe quedar suelta y excluida");
    t.leer(|x| assert!(x.fija.is_none() && !x.seguida));

    // La estancia queda en la base, solo con metadatos.
    let mut reg = Registro::en_memoria().unwrap();
    reg.escucha("2m", e, Some((19.4, -99.1))).unwrap();
    reg.escucha("2m", e, None).unwrap();
    assert_eq!(reg.total_escuchas().unwrap(), 2);
}

#[test]
fn sin_senal_es_fugaz_y_lo_fijado_a_mano_no_deja_estancia_ni_se_suelta_solo() {
    let c = rapido();
    let t = Tablero::nuevo(&c);
    let s = Senal::manual(147.3, 12.5);
    let mut f = Sintetica::nueva(TASA, vec![], 7);
    assert!(t.seguir_contacto(s.clone()));
    let (_, hechas) = estancias(&mut f, &c, &t, &AtomicBool::new(false), &sin_audio()).unwrap();
    assert_eq!(hechas.iter().map(|e| e.salida).collect::<Vec<_>>(), [Motivo::Fugaz]);
    assert!(hechas[0].segundos < c.seguir.max_s && hechas[0].presente_s == 0.0);
    assert!(!t.excluida(s.hz()), "una fugaz descansa, no se excluye");

    // A mano y sin señal: sigue fija pasado el tope hasta que el usuario la suelta.
    t.fijar(Some(s.clone()));
    let parar = AtomicBool::new(false);
    let hechas = std::thread::scope(|h| {
        let hilo = h.spawn(|| estancias(&mut f, &c, &t, &parar, &sin_audio()).unwrap().1);
        std::thread::sleep(seg(c.seguir.max_s + 1.0));
        assert_eq!(t.objetivo(), Some(s.clone()));
        t.fijar(None);
        hilo.join().unwrap()
    });
    assert!(hechas.is_empty());
}

#[test]
fn saltar_excluir_y_fijar_otra_a_mano_quedan_anotados_con_su_motivo() {
    let mut c = rapido();
    c.seguir.max_s = 600.0;
    let s = Senal::manual(147.3, 12.5);
    let otra = Senal::manual(146.52, 12.5);
    let emisor = || Sintetica::nueva(TASA, vec![Emisor { hz: 147.3e6, db: -5.0, desviacion_hz: 0.0 }], 7);
    let correr = |accion: &dyn Fn(&Tablero)| {
        let t = Tablero::nuevo(&c);
        let mut f = emisor();
        assert!(t.seguir_contacto(s.clone()));
        let parar = AtomicBool::new(false);
        std::thread::scope(|h| {
            let hilo = h.spawn(|| estancias(&mut f, &c, &t, &parar, &sin_audio()).unwrap().1);
            let t0 = Instant::now();
            while t.leer(|e| e.fija.as_ref().map_or(0, |f| f.lecturas)) < 2 {
                assert!(t0.elapsed() < Duration::from_secs(30), "no llegaron lecturas");
                std::thread::sleep(Duration::from_millis(20));
            }
            t.leer(|e| assert_eq!(e.fija.as_ref().unwrap().seguida, Some(600.0), "la pantalla debe saber que es seguida y su tope"));
            accion(&t);
            // Si quedó otra señal fijada a mano, se suelta para que el hilo termine.
            std::thread::sleep(Duration::from_millis(500));
            t.fijar(None);
            hilo.join().unwrap()
        })
    };
    let motivos = |accion: &dyn Fn(&Tablero)| correr(accion).iter().map(|e| e.salida).collect::<Vec<_>>();
    assert_eq!(motivos(&|t| t.fijar(None)), [Motivo::Saltada]);
    assert_eq!(motivos(&|t| assert!(t.excluir())), [Motivo::Excluida]);
    assert_eq!(motivos(&|t| t.fijar(Some(otra.clone()))), [Motivo::Interrumpida], "la manual que la reemplaza no deja estancia");
}
