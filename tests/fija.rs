//! El catálogo de señales conocidas, el cursor del menú y la señal fija, sin ventana ni radio.

use dogma::bandas::Config;
use dogma::audio::{leer_wav, Demodulador, Destino, Modo, TASA_AUDIO};
use dogma::barrido::{barrer, geometria};
use dogma::catalogo::{Catalogo, Cursor, Senal};
use dogma::fija::{medir, recortar, seguir, ventana};
use dogma::fuente::{Emisor, Sintetica};
use dogma::tablero::{Fase, Tablero, FILAS_CASCADA, MAX_HISTORIA};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).unwrap()
}

fn sin_audio() -> Destino {
    Destino::Comando(String::new())
}

fn catalogo() -> Catalogo {
    Catalogo::de_texto(include_str!("../catalogo.toml")).expect("catalogo.toml del repo debe ser válido")
}

#[test]
fn el_catalogo_del_repo_es_valido_y_esta_ordenado() {
    let c = catalogo();
    assert!(c.total() >= 100, "el catálogo trae {} señales", c.total());
    for g in &c.grupos {
        assert!(g.senales.windows(2).all(|w| w[0].mhz <= w[1].mhz), "el grupo {} no quedó ordenado", g.nombre);
    }
    let fm = c.grupos.iter().find(|g| g.nombre == "fm").expect("grupo fm");
    assert!(fm.senales.iter().all(|s| (88.0..=108.0).contains(&s.mhz) && s.modulacion == "wfm" && s.sintonizable()));
}

#[test]
fn el_catalogo_rechaza_entradas_rotas() {
    let malo = |t: &str| Catalogo::de_texto(t).is_err();
    assert!(malo("[[grupo]]\nnombre = \"x\"\n[[grupo.senal]]\nmhz = 0\nnombre = \"a\"\nancho_khz = 10\n"));
    assert!(malo("[[grupo]]\nnombre = \"x\"\n[[grupo.senal]]\nmhz = 100\nnombre = \"\"\nancho_khz = 10\n"));
    assert!(malo("[[grupo]]\nnombre = \"x\"\n[[grupo.senal]]\nmhz = 100\nnombre = \"a\"\nancho_khz = -1\n"));
    assert!(malo("[[grupo]]\nnombre = \"x\"\n[[grupo.senal]]\nmhz = 100\nnombre = \"a\"\nancho_khz = 10\nsorpresa = 1\n"));
    // Vacío no es error: el menú lo dice y dogma corre igual.
    let vacio = Catalogo::de_texto("").unwrap();
    assert!(vacio.vacio());
    let mut cur = Cursor::default();
    cur.mover_grupo(&vacio, 1);
    cur.mover_fila(&vacio, 1);
    assert!(cur.actual(&vacio).is_none());
}

#[test]
fn buscar_nombra_lo_cercano_y_calla_lo_lejano() {
    let c = catalogo();
    assert_eq!(c.buscar(96.1e6).map(|s| s.nombre.as_str()), Some("Radio UNAM"));
    // El barrido redondea a su rejilla: 40 kHz al lado sigue siendo la misma estación.
    assert_eq!(c.buscar(96.14e6).map(|s| s.indicativo.as_str()), Some("XEUN"));
    assert!(c.buscar(300.0e6).is_none());
    // En la banda aérea (25 kHz) el vecino a 50 kHz es otro canal.
    assert_ne!(c.buscar(118.70e6).map(|s| s.mhz), c.buscar(118.75e6).map(|s| s.mhz));
    assert_eq!(c.exacta(127.65).map(|s| s.nombre.as_str()), Some("AICM ATIS"));
    assert!(!Senal::manual(10.0, 10.0).sintonizable());
}

#[test]
fn el_cursor_da_la_vuelta_y_recuerda_la_fila_de_cada_grupo() {
    let c = catalogo();
    let mut cur = Cursor::default();
    assert_eq!(cur.actual(&c).unwrap().mhz, c.grupos[0].senales[0].mhz);
    cur.mover_fila(&c, -1);
    assert_eq!(cur.fila(), c.grupos[0].senales.len() - 1, "subir desde la primera lleva a la última");
    cur.mover_fila(&c, 1);
    assert_eq!(cur.fila(), 0);
    cur.mover_fila(&c, 3);
    cur.mover_grupo(&c, 1);
    assert_eq!((cur.grupo, cur.fila()), (1, 0));
    cur.mover_grupo(&c, -1);
    assert_eq!((cur.grupo, cur.fila()), (0, 3), "al volver al grupo se conserva su fila");
    cur.mover_grupo(&c, -1);
    assert_eq!(cur.grupo, c.grupos.len() - 1);
    // Un salto de página no da la vuelta: se detiene en la orilla.
    cur.mover_fila(&c, 1000);
    assert_eq!(cur.fila(), c.grupos[cur.grupo].senales.len() - 1);
    cur.mover_fila(&c, -1000);
    assert_eq!(cur.fila(), 0);
}

#[test]
fn la_ventana_es_un_solo_salto_con_la_senal_al_centro_y_lejos_de_la_continua() {
    let c = catalogo();
    for s in c.grupos.iter().flat_map(|g| &g.senales).filter(|s| s.sintonizable()) {
        let v = ventana(s, TASA);
        let g = geometria(&v.plan, TASA);
        assert_eq!(g.centros.len(), 1, "{} MHz: debe caber en un salto", s.mhz);
        let medio = (v.visible.0 + v.visible.1) / 2.0;
        assert!((medio - s.hz()).abs() < g.bin_hz, "{} MHz: la señal debe quedar al centro de lo visible", s.mhz);
        // El receptor queda sintonizado en la orilla de lo visible, no sobre la señal.
        assert!((g.centros[0] - s.hz()).abs() > 300e3, "{} MHz: la continua cae a {} Hz", s.mhz, g.centros[0] - s.hz());
        assert!((g.centros[0] - v.visible.1).abs() < g.bin_hz * 2.0);
    }
}

#[test]
fn medir_ve_un_emisor_y_su_desvio() {
    let c = cfg();
    let s = Senal { mhz: 127.65, nombre: "prueba".into(), indicativo: String::new(), modulacion: "am".into(), ancho_khz: 25.0, nota: String::new(), confirmada: false };
    let v = ventana(&s, TASA);
    let g = geometria(&v.plan, TASA);
    let leer = |emisores: Vec<Emisor>| {
        let mut f = Sintetica::nueva(TASA, emisores, 3);
        let e = barrer(&mut f, &v.plan, &c.deteccion, c.bloques(g.n)).unwrap();
        medir(&recortar(&e, v.visible.0, v.visible.1), s.hz(), s.ancho_hz()).unwrap()
    };
    let con = leer(vec![Emisor { hz: s.hz() + 5e3, db: -10.0, desviacion_hz: 0.0 }]);
    assert!(con.sobre_piso_db > 20.0, "nivel {:?}", con);
    assert!((con.desvio_hz - 5e3).abs() < 2.0 * g.bin_hz as f32, "desvío {} Hz", con.desvio_hz);
    let sin = leer(vec![]);
    assert!(sin.sobre_piso_db < c.deteccion.umbral_db, "solo ruido no debe pasar del umbral: {:?}", sin);
    // Un emisor fuera del ancho de la señal (el canal vecino) no cuenta como suyo.
    let vecino = leer(vec![Emisor { hz: s.hz() + 100e3, db: -10.0, desviacion_hz: 0.0 }]);
    assert!(vecino.sobre_piso_db < c.deteccion.umbral_db, "{:?}", vecino);
}

#[test]
fn seguir_se_queda_hasta_que_se_suelta_y_no_crece_sin_tope() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    let s = catalogo().exacta(96.1).unwrap().clone();
    let parar = AtomicBool::new(false);
    // Sin objetivo regresa de inmediato.
    let mut f = Sintetica::nueva(TASA, vec![Emisor { hz: 96.1e6, db: 0.0, desviacion_hz: 75e3 }], 5);
    assert_eq!(seguir(&mut f, &c, &t, &parar, &sin_audio()).unwrap(), 0);

    t.fijar(Some(s.clone()));
    let lecturas = std::thread::scope(|h| {
        let hilo = h.spawn(|| seguir(&mut f, &c, &t, &parar, &sin_audio()).unwrap());
        let t0 = Instant::now();
        while t.leer(|e| e.fija.as_ref().map_or(0, |f| f.lecturas)) < 4 {
            assert!(t0.elapsed() < Duration::from_secs(30), "no llegaron lecturas");
            std::thread::sleep(Duration::from_millis(20));
        }
        t.leer(|e| {
            let f = e.fija.as_ref().unwrap();
            assert_eq!(e.fase, Fase::Fija(s.nombre.clone()));
            assert!(f.presente && f.sobre_piso_db > 10.0, "nivel {}", f.sobre_piso_db);
            assert_eq!(f.presentes, f.lecturas);
            assert!(f.vista.traza.is_some());
        });
        t.fijar(None);
        hilo.join().unwrap()
    });
    assert!(lecturas >= 4);
    t.leer(|e| {
        assert!(e.fija.is_none());
        assert_eq!(e.fase, Fase::Barriendo);
    });

    // Topes: mil lecturas no dejan más historia ni más cascada que el máximo.
    let v = ventana(&s, TASA);
    t.fija_inicio(&s, &v);
    let mut f = Sintetica::nueva(TASA, vec![], 5);
    let e = recortar(&barrer(&mut f, &v.plan, &c.deteccion, 1).unwrap(), v.visible.0, v.visible.1);
    let m = medir(&e, s.hz(), s.ancho_hz()).unwrap();
    for _ in 0..1000 {
        t.fija_lectura(&e, m, false);
    }
    t.leer(|e| {
        let f = e.fija.as_ref().unwrap();
        assert_eq!(f.historia.len(), MAX_HISTORIA);
        assert_eq!(f.vista.cascada.len(), FILAS_CASCADA);
        assert_eq!((f.lecturas, f.presentes), (1000, 0));
    });
}

// ------------------------------------------------------------------ sonido

/// Potencia de un tono de `hz` en `pcm` (Goertzel), normalizada a amplitud 0–1.
fn tono_en(pcm: &[i16], hz: f64) -> f64 {
    let w = std::f64::consts::TAU * hz / TASA_AUDIO as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in pcm.iter().enumerate() {
        re += *v as f64 / 32768.0 * (w * i as f64).cos();
        im += *v as f64 / 32768.0 * (w * i as f64).sin();
    }
    2.0 * (re * re + im * im).sqrt() / pcm.len() as f64
}

/// Medio segundo de IQ con un tono de 1 kHz: en FM con esa desviación, o en AM al 50 %.
fn iq_con_tono(desfase_hz: f64, desviacion_hz: Option<f64>) -> Vec<num_complex::Complex32> {
    (0..(TASA / 2.0) as usize)
        .map(|n| {
            let t = n as f64 / TASA;
            let tono = (std::f64::consts::TAU * 1000.0 * t).sin();
            let (amp, fase) = match desviacion_hz {
                Some(d) => (1.0, d / 1000.0 * -(std::f64::consts::TAU * 1000.0 * t).cos()),
                None => (0.5 * (1.0 + 0.5 * tono), 0.0),
            };
            let f = std::f64::consts::TAU * desfase_hz * t + fase;
            num_complex::Complex32::new((amp * f.cos()) as f32, (amp * f.sin()) as f32)
        })
        .collect()
}

#[test]
fn el_demodulador_recupera_el_tono_en_fm_ancha_fm_angosta_y_am() {
    for (modo, desviacion, minimo) in [(Modo::Wfm, Some(75e3), 0.5), (Modo::Nfm, Some(3e3), 0.3), (Modo::Am, None, 0.25)] {
        let iq = iq_con_tono(-384e3, desviacion);
        let mut d = Demodulador::nuevo(modo, TASA, -384e3);
        // En bloques, como llega del radio: el estado debe empalmar sin chasquidos.
        let pcm: Vec<i16> = iq.chunks(40960).flat_map(|b| d.procesar(b, 10, false)).collect();
        let esperadas = TASA_AUDIO as usize / 2;
        assert!(pcm.len().abs_diff(esperadas) < esperadas / 50, "{modo:?}: {} muestras, se esperaban ~{esperadas}", pcm.len());
        let util = &pcm[pcm.len() / 4..]; // sin el arranque de los filtros
        let (a1k, a3k) = (tono_en(util, 1000.0), tono_en(util, 3300.0));
        assert!(a1k > minimo, "{modo:?}: el tono de 1 kHz sale con amplitud {a1k:.3}");
        assert!(a1k > 20.0 * a3k, "{modo:?}: 1 kHz {a1k:.3} contra 3.3 kHz {a3k:.4}");
        // Con silencio o volumen cero no sale nada, pero sí el mismo número de muestras.
        let mut d = Demodulador::nuevo(modo, TASA, -384e3);
        let mudo = d.procesar(&iq, 10, true);
        assert!(mudo.iter().all(|v| *v == 0) && mudo.len().abs_diff(esperadas) < esperadas / 50);
    }
}

#[test]
fn el_modo_de_audio_sale_del_catalogo_o_se_deduce() {
    let c = catalogo();
    assert_eq!(Modo::de(c.exacta(96.1).unwrap()), Some(Modo::Wfm));
    assert_eq!(Modo::de(c.exacta(127.65).unwrap()), Some(Modo::Am));
    assert_eq!(Modo::de(c.exacta(146.52).unwrap()), Some(Modo::Nfm));
    assert_eq!(Modo::de(c.exacta(1090.0).unwrap()), None, "ADS-B es digital: no hay sonido");
    assert_eq!(Modo::de(&Senal::manual(121.5, 25.0)), Some(Modo::Am));
    assert_eq!(Modo::de(&Senal::manual(99.3, 200.0)), Some(Modo::Wfm));
    assert_eq!(Modo::de(&Senal::manual(462.5, 12.5)), Some(Modo::Nfm));
}

/// Corre `seguir` en un hilo hasta que `listo` se cumpla, y suelta.
fn seguir_hasta(t: &Tablero, c: &Config, f: &mut Sintetica, destino: &Destino, mut listo: impl FnMut(&Tablero) -> bool) {
    let parar = AtomicBool::new(false);
    std::thread::scope(|h| {
        let hilo = h.spawn(|| seguir(f, c, t, &parar, destino).unwrap());
        let t0 = Instant::now();
        while !listo(t) {
            assert!(t0.elapsed() < Duration::from_secs(60), "no se cumplió la condición");
            std::thread::sleep(Duration::from_millis(10));
        }
        t.fijar(None);
        hilo.join().unwrap();
    });
}

#[test]
fn seguir_con_audio_deja_el_tono_en_el_wav_y_apaga_al_soltar() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    let s = catalogo().exacta(96.1).unwrap().clone();
    let ruta = std::env::temp_dir().join(format!("dogma-audio-{}.wav", std::process::id()));
    // La fuente sintética modula en FM con un tono de 1 kHz.
    let mut f = Sintetica::nueva(TASA, vec![Emisor { hz: 96.1e6, db: 10.0, desviacion_hz: 75e3 }], 5);
    t.fijar(Some(s));
    t.audio_pedir(true);
    // La fuente sintética va más lenta que el tiempo real y depende de la carga de la máquina: se
    // espera a que haya medio segundo de sonido escrito, no a un número de lecturas.
    let medio_segundo = 44 + TASA_AUDIO as u64;
    seguir_hasta(&t, &c, &mut f, &Destino::Wav(ruta.clone()), |t| {
        t.leer(|e| e.audio.activo && e.fija.as_ref().is_some_and(|f| f.lecturas >= 5)) && std::fs::metadata(&ruta).is_ok_and(|m| m.len() >= medio_segundo)
    });
    t.leer(|e| {
        assert!(!e.audio.pedido && !e.audio.activo && e.audio.aviso.is_none(), "{:?}", e.audio);
        assert!(e.fija.is_none());
    });
    let pcm = leer_wav(&ruta).unwrap();
    let _ = std::fs::remove_file(&ruta);
    assert!(pcm.len() >= TASA_AUDIO as usize / 2, "el WAV trae {} muestras", pcm.len());
    let util = &pcm[pcm.len() / 4..];
    assert!(tono_en(util, 1000.0) > 0.2, "tono de 1 kHz: {:.3}", tono_en(util, 1000.0));
    assert!(tono_en(util, 1000.0) > 10.0 * tono_en(util, 3300.0));
}

#[test]
fn si_el_audio_no_se_puede_la_senal_sigue_fija_y_se_dice_por_que() {
    let c = cfg();
    // Un reproductor que muere al arrancar: el sonido se apaga con aviso, la señal sigue fija.
    let t = Tablero::nuevo(&c);
    let mut f = Sintetica::nueva(TASA, vec![], 5);
    t.fijar(Some(catalogo().exacta(96.1).unwrap().clone()));
    t.audio_pedir(true);
    seguir_hasta(&t, &c, &mut f, &Destino::Comando("false".into()), |t| {
        t.leer(|e| e.audio.aviso.is_some() && !e.audio.pedido && e.fija.as_ref().is_some_and(|f| f.lecturas >= 3))
    });
    // Sin comando configurado.
    let t = Tablero::nuevo(&c);
    t.fijar(Some(catalogo().exacta(96.1).unwrap().clone()));
    t.audio_pedir(true);
    seguir_hasta(&t, &c, &mut f, &sin_audio(), |t| t.leer(|e| e.audio.aviso.as_deref().is_some_and(|a| a.contains("[audio]")) && !e.audio.pedido));
    // Una señal digital no tiene sonido.
    let t = Tablero::nuevo(&c);
    t.fijar(Some(catalogo().exacta(1090.0).unwrap().clone()));
    t.audio_pedir(true);
    seguir_hasta(&t, &c, &mut f, &sin_audio(), |t| t.leer(|e| e.audio.aviso.as_deref().is_some_and(|a| a.contains("digital"))));
    // El volumen no se sale de 0 a 10.
    t.audio_volumen(50);
    assert_eq!(t.audio_pedido().1, 10);
    t.audio_volumen(-50);
    assert_eq!(t.audio_pedido().1, 0);
}

#[test]
fn cambiar_de_salida_con_el_sonido_encendido_lo_reabre_y_el_umbral_aplica_al_momento() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    let mut f = Sintetica::nueva(TASA, vec![Emisor { hz: 96.1e6, db: 10.0, desviacion_hz: 75e3 }], 5);
    t.fijar(Some(catalogo().exacta(96.1).unwrap().clone()));
    t.audio_pedir(true);
    let mut v = dogma::ajustes::Vigentes::de(&c, 20.0);
    let paso = std::sync::atomic::AtomicUsize::new(0);
    use std::sync::atomic::Ordering::SeqCst;
    // Suena por un reproductor que acepta todo; luego se elige una salida que no se sabe reproducir.
    seguir_hasta(&t, &c, &mut f, &Destino::Comando("cat > /dev/null".into()), |t| match paso.load(SeqCst) {
        0 => {
            if t.leer(|e| e.audio.activo && e.fija.as_ref().is_some_and(|f| f.presente)) {
                // Con el umbral por encima de la señal deja de darse por presente, sin soltarla.
                v.umbral_db = 30.0;
                t.ajustar(&v);
                paso.store(1, SeqCst);
            }
            false
        }
        1 => {
            if t.leer(|e| e.audio.activo && e.fija.as_ref().is_some_and(|f| !f.presente)) {
                v.salida = "otra:cosa".into();
                t.ajustar(&v);
                paso.store(2, SeqCst);
            }
            false
        }
        _ => t.leer(|e| e.audio.aviso.as_deref().is_some_and(|a| a.contains("otra:cosa")) && !e.audio.activo && !e.audio.pedido && e.fija.is_some()),
    });
}
