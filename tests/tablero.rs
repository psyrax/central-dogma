//! El tablero y la rotación de la pantalla, sin abrir ninguna ventana.

use dogma::bandas::Config;
use dogma::barrido::{barrer, geometria};
use dogma::detector::{clasificar, detectar};
use dogma::fuente::{Emisor, Sintetica};
use dogma::sistema::{consumo_pmic, memoria};
use dogma::tablero::{fila_cascada, reducir, Fase, Rotacion, Tablero, COLUMNAS, FILAS_CASCADA, MAX_AVISOS, MAX_VISTOS};
use std::time::{Duration, Instant};

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).expect("bandas.toml del repo debe ser válido")
}

/// Barre un plan con emisores sintéticos y lo publica en el tablero, como hace el motor.
fn publicar(t: &Tablero, c: &Config, plan: usize, emisores: Vec<Emisor>, nuevos_en_base: Option<usize>, ts: i64) -> usize {
    let p = &c.planes[plan];
    let mut f = Sintetica::nueva(TASA, emisores, 7);
    let e = barrer(&mut f, p, &c.deteccion, c.bloques(geometria(p, TASA).n)).unwrap();
    let contactos: Vec<_> = detectar(&e, &c.deteccion).into_iter().map(|x| { let k = clasificar(&p.modulacion, x.ancho_hz); (x, k) }).collect();
    t.barrido(plan, p.paso_hz(), &e, &contactos, 0.1, nuevos_en_base, ts);
    contactos.len()
}

fn tono(mhz: f64) -> Emisor {
    Emisor { hz: mhz * 1e6, db: -10.0, desviacion_hz: 0.0 }
}

#[test]
fn reducir_conserva_una_senal_angosta() {
    let c = cfg();
    let p = c.planes.iter().find(|p| p.nombre == "aerea").unwrap();
    let mut f = Sintetica::nueva(TASA, vec![tono(121.5)], 7);
    let e = barrer(&mut f, p, &c.deteccion, c.bloques(geometria(p, TASA).n)).unwrap();
    assert!(e.db.len() > COLUMNAS, "la prueba necesita un espectro más ancho que la pantalla");
    let t = reducir(&e, COLUMNAS);
    assert_eq!(t.db.len(), COLUMNAS);
    assert_eq!(t.piso_db.len(), COLUMNAS);
    let (columna, pico) = t.db.iter().copied().enumerate().fold((0, f32::MIN), |a, (i, v)| if v > a.1 { (i, v) } else { a });
    let pico_real = e.db.iter().copied().fold(f32::MIN, f32::max);
    assert_eq!(pico, pico_real, "el pico no debe perderse al reducir");
    let hz = t.inicio_hz + (columna as f64 + 0.5) * (t.fin_hz - t.inicio_hz) / COLUMNAS as f64;
    assert!((hz - 121.5e6).abs() < 30e3, "el pico quedó en {hz}");
    // En la cascada el pico satura o casi, y el ruido queda oscuro.
    let fila = fila_cascada(&t);
    assert!(fila[columna] > 110, "pico en la cascada: {}", fila[columna]);
    assert_eq!(fila[columna], *fila.iter().max().unwrap(), "el pico es lo más brillante de la fila");
    let mediana = { let mut v = fila.clone(); v.sort(); v[v.len() / 2] };
    assert!(mediana < 60, "el ruido debe quedar oscuro: {mediana}");
}

#[test]
fn reducir_un_espectro_chico_no_inventa_columnas() {
    let e = dogma::barrido::EspectroBanda { f0_hz: 100e6, bin_hz: 1e3, db: vec![1.0, 5.0, 2.0], piso_db: vec![0.0; 3] };
    let t = reducir(&e, COLUMNAS);
    assert_eq!(t.db, vec![1.0, 5.0, 2.0]);
    assert_eq!(t.fin_hz, 100e6 + 3e3);
}

#[test]
fn barrido_acumula_vistos_y_cuenta_nuevos() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    t.planes(&c.planes, "prueba", true);
    let aerea = c.planes.iter().position(|p| p.nombre == "aerea").unwrap();

    // Primera vez y la base dice que es nuevo.
    assert_eq!(publicar(&t, &c, aerea, vec![tono(121.5)], Some(1), 100), 1);
    t.leer(|e| {
        assert_eq!(e.vistos.len(), 1);
        assert!(e.vistos[0].nuevo);
        assert_eq!(e.vistos[0].canal_hz, 121_500_000);
        assert_eq!(e.nuevos, 1);
        assert!(e.ultimo_nuevo.is_some());
        assert_eq!(e.planes[aerea].barridos, 1);
        assert_eq!(e.planes[aerea].marcas.len(), 1);
        assert_eq!(e.plan_actual, None, "barrido no mueve el plan en curso; eso lo hace sintonia");
    });
    // Se repite: misma fila, una vez más, sin alerta nueva.
    let antes = t.leer(|e| e.ultimo_nuevo);
    publicar(&t, &c, aerea, vec![tono(121.5)], Some(0), 130);
    t.leer(|e| {
        assert_eq!(e.vistos.len(), 1);
        assert_eq!((e.vistos[0].veces, e.vistos[0].primera, e.vistos[0].ultima), (2, 100, 130));
        assert_eq!(e.nuevos, 1);
        assert_eq!(e.ultimo_nuevo, antes);
        assert_eq!(e.planes[aerea].cascada.len(), 2);
    });
    // Otra señal que la base ya conocía: aparece en la tabla pero no es alerta.
    publicar(&t, &c, aerea, vec![tono(121.5), tono(127.0)], Some(0), 160);
    t.leer(|e| {
        assert_eq!(e.vistos.len(), 2);
        assert!(!e.vistos.iter().find(|v| v.canal_hz == 127_000_000).unwrap().nuevo);
        assert_eq!(e.nuevos, 1);
    });
}

#[test]
fn sin_base_nuevo_es_primera_vez_en_la_sesion() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    t.planes(&c.planes, "prueba", false);
    let aerea = c.planes.iter().position(|p| p.nombre == "aerea").unwrap();
    publicar(&t, &c, aerea, vec![tono(121.5)], None, 1);
    publicar(&t, &c, aerea, vec![tono(121.5)], None, 2);
    t.leer(|e| assert_eq!((e.vistos.len(), e.nuevos), (1, 1)));
}

#[test]
fn nada_crece_sin_tope() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    t.planes(&c.planes, "prueba", false);
    let aerea = c.planes.iter().position(|p| p.nombre == "aerea").unwrap();
    let plano = dogma::barrido::EspectroBanda { f0_hz: 118e6, bin_hz: 25e3, db: vec![0.0; 64], piso_db: vec![0.0; 64] };
    for i in 0..FILAS_CASCADA + 40 {
        t.barrido(aerea, 25e3, &plano, &[], 0.1, None, i as i64);
    }
    for i in 0..MAX_AVISOS + 40 {
        t.avisos(i as i64, &[format!("aviso {i}")]);
    }
    // Más señales distintas de las que caben: se quedan las vistas más recientemente.
    let e = dogma::barrido::EspectroBanda { f0_hz: 118e6, bin_hz: 25e3, db: vec![0.0; 8], piso_db: vec![0.0; 8] };
    for i in 0..MAX_VISTOS + 50 {
        let x = dogma::detector::Contacto { centro_hz: 118e6 + 25e3 * i as f64, ancho_hz: 10e3, pico_db: 20.0, snr_db: 20.0 };
        t.barrido(aerea, 25e3, &e, &[(x, "AM")], 0.1, None, 1000 + i as i64);
    }
    t.leer(|e| {
        assert_eq!(e.planes[aerea].cascada.len(), FILAS_CASCADA);
        assert_eq!(e.avisos.len(), MAX_AVISOS);
        assert_eq!(e.avisos[0].1, format!("aviso {}", MAX_AVISOS + 39), "el más reciente va arriba");
        assert_eq!(e.vistos.len(), MAX_VISTOS);
        assert!(e.vistos.iter().all(|v| v.ultima >= 1050), "se quedaron los más recientes");
    });
}

#[test]
fn el_tablero_avisa_a_la_pantalla_y_guarda_el_fallo() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    let avisos = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let a = avisos.clone();
    t.al_cambiar(move |_| { a.fetch_add(1, std::sync::atomic::Ordering::SeqCst); });
    t.planes(&c.planes[..2], "prueba", false);
    t.sintonia(1, 121.5e6);
    t.fase(Fase::Fallo("SIN RADIO: no hay receptor".into()));
    assert_eq!(avisos.load(std::sync::atomic::Ordering::SeqCst), 3);
    t.leer(|e| {
        assert_eq!(e.plan_actual, Some(1));
        assert_eq!(e.frecuencia_hz, Some(121.5e6));
        assert_eq!(e.fase, Fase::Fallo("SIN RADIO: no hay receptor".into()));
    });
    // Al reintentar con los mismos planes se conserva lo ya dibujado.
    publicar(&t, &c, 1, vec![], None, 1);
    t.planes(&c.planes[..2], "prueba", false);
    t.leer(|e| {
        assert_eq!(e.fase, Fase::Barriendo);
        assert_eq!(e.planes[1].barridos, 1);
    });
}

#[test]
fn rotacion_avanza_se_detiene_con_alerta_y_vuelve() {
    let t0 = Instant::now();
    let s = Duration::from_secs;
    let mut r = Rotacion::nueva(6, s(20), t0);
    assert!(!r.avanzar(t0 + s(19)));
    assert!(r.avanzar(t0 + s(20)));
    assert_eq!(r.actual, 1);
    assert_eq!(r.falta(t0 + s(25)), Some(s(15)));

    // Contacto nuevo a los 25 s: salta a CONTACTOS (1) y se queda 30 s aunque toque rotar.
    r.mover(3, t0 + s(22));
    assert_eq!(r.actual, 4);
    r.alerta(1, s(30), t0 + s(25));
    assert_eq!(r.actual, 1);
    assert!(r.en_alerta(t0 + s(54)));
    assert!(!r.avanzar(t0 + s(54)));
    assert_eq!(r.falta(t0 + s(45)), Some(s(10)));
    // Termina la alerta (55 s): la pantalla se queda un periodo completo más y luego sigue.
    assert!(!r.en_alerta(t0 + s(55)));
    assert!(!r.avanzar(t0 + s(60)));
    assert!(r.avanzar(t0 + s(75)));
    assert_eq!(r.actual, 2);

    // Da la vuelta.
    r.ir(5, t0 + s(80));
    assert!(r.avanzar(t0 + s(100)));
    assert_eq!(r.actual, 0);
    r.mover(-1, t0 + s(101));
    assert_eq!(r.actual, 5);
}

#[test]
fn rotacion_en_pausa_o_fija_no_avanza() {
    let t0 = Instant::now();
    let mut r = Rotacion::nueva(6, Duration::from_secs(20), t0);
    r.pausada = true;
    assert!(!r.avanzar(t0 + Duration::from_secs(500)));
    assert_eq!(r.falta(t0), None);
    let mut fija = Rotacion::nueva(6, Duration::ZERO, t0);
    assert!(!fija.avanzar(t0 + Duration::from_secs(500)));
    // Una alerta sí la mueve aunque esté fija.
    fija.alerta(1, Duration::from_secs(30), t0);
    assert_eq!(fija.actual, 1);
}

#[test]
fn consumo_del_pmic_suma_volts_por_amperes() {
    let texto = " 3V3_SYS_A current(1)=0.50000000A\n  VDD_CORE_A current(7)=2.00000000A\n   3V3_SYS_V volt(9)=3.30000000V\n  VDD_CORE_V volt(15)=0.75000000V\n     EXT5V_V volt(24)=5.11880000V\n";
    let w = consumo_pmic(texto).unwrap();
    assert!((w - (0.5 * 3.3 + 2.0 * 0.75)).abs() < 1e-9, "{w}");
    // Sin datos no se inventa un cero.
    assert_eq!(consumo_pmic("VCHI initialization failed"), None);
    assert_eq!(consumo_pmic(""), None);
}

#[test]
fn memoria_usa_la_disponible() {
    let m = memoria("MemTotal:       16000000 kB\nMemFree:          100000 kB\nMemAvailable:   12000000 kB\n").unwrap();
    assert!((m.0 - 4_000_000.0 / 1024.0).abs() < 1e-6 && (m.1 - 16_000_000.0 / 1024.0).abs() < 1e-6);
    assert_eq!(memoria("basura"), None);
}
