//! Sintonizador manual: el dial, la búsqueda de la siguiente señal y las memorias (propias y del
//! barrido). (SPEC-seguir.md, «Sintonizador manual».) Todo con fuente sintética y datos inventados.

use dogma::audio::Destino;
use dogma::bandas::{Config, Ignorada};
use dogma::catalogo::{Catalogo, RANGO_RECEPTOR_MHZ};
use dogma::control::atender;
use dogma::fija::estancias;
use dogma::fuente::{Emisor, Sintetica};
use dogma::seleccion::Oferta;
use dogma::sintonizador::{automaticas, buscar, catalogo_con_memorias, Dial, Escucha, Fuentes, Lista, Memoria, Memorias, Orden, MAX_AUTOMATICAS, PASOS_KHZ};
use dogma::tablero::Tablero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const TASA: f64 = 2_048_000.0;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).unwrap()
}

fn carpeta(nombre: &str) -> PathBuf {
    let c = std::env::temp_dir().join(format!("dogma-sintonizador-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&c);
    std::fs::create_dir_all(&c).unwrap();
    c
}

fn tres_emisores() -> Sintetica {
    let emisor = |mhz: f64| Emisor { hz: mhz * 1e6, db: -5.0, desviacion_hz: 0.0 };
    Sintetica::nueva(TASA, vec![emisor(92.9), emisor(96.1), emisor(99.3)], 7)
}

#[test]
fn el_dial_da_pasos_cambia_de_paso_y_se_detiene_en_los_topes() {
    let mut d = Dial::nuevo(98.0);
    assert_eq!((d.mhz, d.paso_khz(), d.modo, d.activo), (98.0, 25.0, Escucha::Auto, false));
    d.mover(1);
    assert_eq!(d.mhz, 98.025);
    d.mover(-10);
    assert_eq!(d.mhz, 97.775);
    // El paso: 1, 5, 6.25, 12.5, 25, 100 kHz y 1 MHz, sin salirse de la lista.
    assert_eq!(PASOS_KHZ, [1.0, 5.0, 6.25, 12.5, 25.0, 100.0, 1000.0]);
    d.cambiar_paso(1);
    assert_eq!(d.paso_khz(), 100.0);
    d.mover(3);
    assert_eq!(d.mhz, 98.075);
    for _ in 0..9 {
        d.cambiar_paso(1);
    }
    assert_eq!(d.paso_khz(), 1000.0);
    for _ in 0..9 {
        d.cambiar_paso(-1);
    }
    assert_eq!(d.paso_khz(), 1.0);
    d.cambiar_paso(2);
    assert_eq!(d.paso_khz(), 6.25);
    d.mover(1);
    assert_eq!(d.mhz, 98.08125, "los pasos de 6.25 kHz no acumulan error");
    // Topes: no pasa del rango del receptor y lo dice.
    d.cambiar_paso(9);
    d.ir(RANGO_RECEPTOR_MHZ.1 - 0.5).unwrap();
    d.mover(1);
    assert_eq!(d.mhz, RANGO_RECEPTOR_MHZ.1);
    assert!(d.aviso.as_deref().is_some_and(|a| a.contains("TOPE")), "{:?}", d.aviso);
    d.mover(-1);
    assert!(d.aviso.is_none() && d.mhz == RANGO_RECEPTOR_MHZ.1 - 1.0);
    d.ir(RANGO_RECEPTOR_MHZ.0).unwrap();
    d.mover(-10);
    assert_eq!(d.mhz, RANGO_RECEPTOR_MHZ.0);
    assert!(d.aviso.is_some());
}

#[test]
fn teclear_una_frecuencia_la_sintoniza_y_lo_mal_tecleado_se_ignora_con_aviso() {
    let mut d = Dial::nuevo(98.0);
    for c in "96,1".chars() {
        d.teclear(c);
    }
    assert_eq!(d.tecleo, "96.1", "la coma vale como punto");
    d.teclear('.');
    d.teclear('x');
    d.teclear('-');
    assert_eq!(d.tecleo, "96.1", "ni un segundo punto ni letras");
    d.teclear('7');
    d.borrar();
    assert!(d.confirmar());
    assert_eq!((d.mhz, d.tecleo.as_str()), (96.1, ""));
    assert!(!d.confirmar(), "Enter sin nada tecleado no hace nada");
    // Fuera del receptor: se ignora, se avisa y el dial conserva su lugar.
    for c in "5000".chars() {
        d.teclear(c);
    }
    assert!(!d.confirmar());
    assert!(d.mhz == 96.1 && d.tecleo.is_empty() && d.aviso.as_deref().unwrap().contains("fuera"), "{d:?}");
    d.teclear('.');
    assert!(d.aviso.is_none(), "al volver a teclear se borra el aviso");
    assert!(!d.confirmar());
    assert!(d.mhz == 96.1 && d.aviso.as_deref().unwrap().contains("no es una frecuencia"), "{d:?}");
    // No se puede teclear sin fin.
    for _ in 0..40 {
        d.teclear('1');
    }
    assert_eq!(d.tecleo.len(), 10);
    // Girar el dial descarta lo tecleado a medias.
    d.mover(1);
    assert!(d.tecleo.is_empty());
}

#[test]
fn el_modo_de_escucha_decide_la_senal_y_auto_es_el_del_plan() {
    let oferta = Oferta::de(&cfg());
    let mut d = Dial::nuevo(96.1);
    let s = d.senal(&oferta);
    assert_eq!((s.mhz, s.modulacion.as_str(), s.ancho_khz), (96.1, "wfm", 200.0), "auto en el plan fm");
    assert_eq!(dogma::audio::Modo::de(&s), Some(dogma::audio::Modo::Wfm));
    d.ir(121.5).unwrap();
    assert_eq!(d.senal(&oferta).modulacion, "am", "auto en la banda aérea");
    d.ir(146.52).unwrap();
    assert_eq!((d.senal(&oferta).modulacion.as_str(), d.senal(&oferta).ancho_khz), ("nfm", 12.5));
    // Un plan digital no tiene sonido en auto; el modo a mano manda.
    d.ir(433.92).unwrap();
    assert_eq!(dogma::audio::Modo::de(&d.senal(&oferta)), None);
    let mut vistos = Vec::new();
    for _ in 0..4 {
        d.rotar_modo();
        vistos.push((d.modo, d.senal(&oferta).modulacion, d.senal(&oferta).ancho_khz));
    }
    assert_eq!(vistos[0], (Escucha::Am, "am".to_string(), 10.0));
    assert_eq!(vistos[1], (Escucha::Nfm, "nfm".to_string(), 12.5));
    assert_eq!(vistos[2], (Escucha::Wfm, "wfm".to_string(), 200.0));
    assert_eq!(vistos[3].0, Escucha::Auto, "da la vuelta");
    // Fuera de todo plan: se deduce al oír (voz angosta salvo la banda aérea).
    d.ir(300.0).unwrap();
    assert!(oferta.plan_de(300.0).is_none());
    assert_eq!(dogma::audio::Modo::de(&d.senal(&oferta)), Some(dogma::audio::Modo::Nfm));
    // La ventana se ajusta al modo: la de FM ancha resuelve más grueso que la de voz.
    let ancha = dogma::fija::ventana(&Dial { modo: Escucha::Wfm, ..d.clone() }.senal(&oferta), TASA);
    let angosta = dogma::fija::ventana(&Dial { modo: Escucha::Nfm, ..d.clone() }.senal(&oferta), TASA);
    assert!(ancha.plan.resolucion_khz > 4.0 * angosta.plan.resolucion_khz);
    // El silenciador: de 2 en 2 dB, entre abierto y 40.
    assert!(!d.calla(-3.0), "abierto: suena siempre");
    d.silenciador(6);
    assert_eq!(d.silenciador_db, 12.0);
    assert!(d.calla(11.9) && !d.calla(12.0) && d.calla(f32::NAN), "por debajo del nivel (o sin lectura) no suena");
    d.silenciador(100);
    assert_eq!(d.silenciador_db, 40.0);
    d.silenciador(-100);
    assert_eq!(d.silenciador_db, 0.0);
}

#[test]
fn la_busqueda_encuentra_la_siguiente_senal_dentro_del_plan() {
    let c = cfg();
    let mut f = tres_emisores();
    let cerca = |r: Result<f64, String>, mhz: f64| r.is_ok_and(|hz| (hz - mhz * 1e6).abs() < 1.0);
    assert!(cerca(buscar(&mut f, &c, 96.1e6, 1).unwrap(), 99.3), "hacia arriba desde 96.1");
    assert!(cerca(buscar(&mut f, &c, 96.1e6, -1).unwrap(), 92.9), "hacia abajo desde 96.1");
    assert!(cerca(buscar(&mut f, &c, 88.0e6, 1).unwrap(), 92.9), "la más cercana, no la más fuerte");
    assert!(cerca(buscar(&mut f, &c, 107.9e6, -1).unwrap(), 99.3));
    // Desde un punto sin señal a media banda, la que sigue; estando encima de una, no se queda en ella.
    assert!(cerca(buscar(&mut f, &c, 94.0e6, 1).unwrap(), 96.1));
    assert!(cerca(buscar(&mut f, &c, 96.15e6, 1).unwrap(), 99.3), "a medio paso de 96.1 no la vuelve a dar");
    // Sin nada más en esa dirección, en la orilla y fuera de todo plan: el porqué.
    let e = buscar(&mut f, &c, 99.3e6, 1).unwrap().unwrap_err();
    assert!(e.contains("no hay otra señal") && e.contains("arriba") && e.contains("fm"), "{e}");
    assert!(buscar(&mut f, &c, 108.0e6, 1).unwrap().unwrap_err().contains("orilla"));
    assert!(buscar(&mut f, &c, 300.0e6, 1).unwrap().unwrap_err().contains("ningún plan"));
    // Lo ignorado en bandas.toml no cuenta.
    let mut c2 = cfg();
    c2.ignoradas.push(Ignorada { mhz: 99.3, tolerancia_khz: 50.0, nota: String::new() });
    assert!(buscar(&mut f, &c2, 96.1e6, 1).unwrap().is_err());
}

#[test]
fn el_tablero_lleva_el_dial_al_motor_y_el_motor_hace_la_busqueda() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    assert!(!t.dial().activo && t.dial().silenciador_db == 10.0, "el silenciador arranca en el umbral de detección");
    // Fuera del sintonizador el sonido se calla como siempre: la voz sin señal sí, la radiodifusión no.
    assert!(t.silenciado(false, false) && !t.silenciado(true, false) && !t.silenciado(false, true));
    assert!(t.sintonizar(Some(5000.0)).unwrap_err().contains("fuera") && !t.dial().activo && t.objetivo().is_none());
    assert_eq!(t.sintonizar(Some(96.1)), Ok(96.1));
    let s = t.objetivo().expect("el dial deja la señal pedida");
    assert_eq!((s.mhz, s.modulacion.as_str()), (96.1, "wfm"));
    assert!(t.dial().activo && !t.audio_pedido().0, "el sonido arranca apagado");
    // Girar el dial cambia la señal y conserva el sonido pedido.
    t.audio_pedir(true);
    t.dial_con(|d| d.mover(4));
    assert_eq!(t.objetivo().unwrap().mhz, 96.2);
    assert!(t.audio_pedido().0);
    t.dial_con(|d| d.rotar_modo());
    assert_eq!(t.objetivo().unwrap().modulacion, "am", "cambiar de modo también vuelve a fijar");
    t.dial_con(|d| d.cambiar_paso(1));
    assert_eq!(t.objetivo().unwrap().mhz, 96.2, "cambiar el paso no mueve nada");
    // En el sintonizador decide el silenciador: sin lectura todavía, callado; abierto, suena.
    assert!(t.silenciado(true, true));
    t.dial_con(|d| d.silenciador(-100));
    assert!(!t.silenciado(false, false));
    // Soltar (B) o fijar otra cosa por el menú saca del sintonizador.
    t.fijar(None);
    assert!(!t.dial().activo && t.objetivo().is_none() && !t.audio_pedido().0);
    t.dial_con(|d| d.mover(1));
    assert!(t.objetivo().is_none(), "con el sintonizador cerrado el dial no fija nada");
    // Entrar sin frecuencia desde una señal fija arranca en ella.
    t.fijar(Some(dogma::catalogo::Senal::manual(146.52, 12.5)));
    assert_eq!(t.sintonizar(None), Ok(146.52));
    assert_eq!(t.objetivo().unwrap().nombre, "Sintonizador");
    t.fijar(Some(dogma::catalogo::Senal::manual(98.5, 200.0)));
    assert!(!t.dial().activo);

    // La búsqueda de punta a punta: el motor (señal fija) la toma, barre y el dial salta.
    t.sintonizar(Some(96.1)).unwrap();
    t.dial_con(|d| d.rotar_modo());
    t.dial_con(|d| d.modo = Escucha::Auto);
    t.dial_con(|d| d.busqueda = Some(1));
    assert!(t.busqueda_pendiente());
    let parar = AtomicBool::new(false);
    std::thread::scope(|s| {
        let motor = s.spawn(|| estancias(&mut tres_emisores(), &c, &t, &parar, &Destino::Comando(String::new())));
        let t0 = Instant::now();
        while (t.dial().mhz != 99.3 || t.leer(|e| e.fija.as_ref().is_none_or(|f| f.senal.mhz != 99.3 || f.lecturas < 2))) && t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(t.dial().mhz, 99.3, "el dial debió saltar a la siguiente señal: {:?}", t.dial());
        assert!(!t.busqueda_pendiente() && !t.dial().buscando && t.dial().aviso.is_none());
        assert!(t.leer(|e| e.fija.as_ref().is_some_and(|f| f.presente && f.sobre_piso_db > 10.0)), "y el receptor quedó ahí, con señal");
        // Con lectura, el silenciador compara contra el nivel medido.
        t.dial_con(|d| d.silenciador_db = 10.0);
        assert!(!t.silenciado(true, false));
        t.dial_con(|d| d.silenciador_db = 40.0);
        let nivel = t.leer(|e| e.fija.as_ref().unwrap().sobre_piso_db);
        assert_eq!(t.silenciado(true, true), nivel < 40.0);
        // Otra hacia arriba: no hay; el dial se queda y dice por qué.
        t.dial_con(|d| d.busqueda = Some(1));
        let t0 = Instant::now();
        while t.dial().aviso.is_none() && t0.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(t.dial().mhz == 99.3 && t.dial().aviso.as_deref().unwrap().contains("no hay otra señal"), "{:?}", t.dial());
        t.fijar(None);
        parar.store(true, Ordering::SeqCst);
        motor.join().unwrap().unwrap();
    });
    assert!(t.leer(|e| e.fija.is_none()));
}

#[test]
fn el_control_sintoniza_y_lo_cuenta_en_estado() {
    let t = Tablero::nuevo(&cfg());
    let cat = Catalogo::default();
    assert!(atender(&t, &cat, "estado")["sintonizador"].is_null());
    let r = atender(&t, &cat, "sintonizar 96,1 MHz");
    assert_eq!((r["ok"].clone(), r["sintonizador"]["mhz"].clone(), r["sintonizador"]["modo"].clone()), (true.into(), 96.1.into(), "auto".into()), "{r}");
    assert_eq!(t.objetivo().unwrap().mhz, 96.1);
    let e = atender(&t, &cat, "estado");
    assert_eq!((e["sintonizador"]["mhz"].clone(), e["sintonizador"]["paso_khz"].clone(), e["senal_fija"]["mhz"].clone()), (96.1.into(), 25.0.into(), 96.1.into()), "{e}");
    for (mala, dice) in [("sintonizar 5000", "fuera"), ("sintonizar noventa", "MHz"), ("sintonizar 96.1; ls", "MHz")] {
        let r = atender(&t, &cat, mala);
        assert!(r["ok"] == false && r["error"].as_str().unwrap().contains(dice), "{mala}: {r}");
    }
    assert_eq!(t.dial().mhz, 96.1, "una orden rechazada no mueve el dial");
    assert_eq!(atender(&t, &cat, "sintonizar")["sintonizador"]["mhz"], 96.1);
    assert_eq!(atender(&t, &cat, "barrer")["ok"], true);
    assert!(atender(&t, &cat, "estado")["sintonizador"].is_null() && t.objetivo().is_none());
    assert!(atender(&t, &cat, "ayuda")["ayuda"].as_str().unwrap().contains("sintonizar"));
}

// ------------------------------------------------------------------ memorias propias

#[test]
fn las_memorias_propias_se_guardan_se_releen_y_se_borran() {
    let ruta = carpeta("propias").join("sub").join("memorias.toml");
    let mut m = Memorias::leer(&ruta);
    assert!(m.lista.is_empty() && m.ilegible.is_none(), "sin archivo no hay memorias");
    assert!(m.grupo().is_none());
    m.guardar(Memoria { mhz: 121.5, modo: Escucha::Am, nombre: String::new() }).unwrap();
    m.guardar(Memoria { mhz: 96.1, modo: Escucha::Wfm, nombre: "Estación de prueba".into() }).unwrap();
    assert!(ruta.exists(), "crea la carpeta si falta");
    let leidas = Memorias::leer(&ruta);
    assert_eq!(leidas, m);
    assert_eq!(leidas.lista.iter().map(|x| x.mhz).collect::<Vec<_>>(), [96.1, 121.5], "ordenadas por frecuencia");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    assert!(texto.contains("[[memoria]]") && texto.contains("mhz = 96.1") && texto.contains("modo = \"wfm\"") && texto.contains("nombre = \"Estación de prueba\""), "{texto}");
    assert_eq!(texto.matches("nombre").count(), 2, "el nombre vacío no se escribe (una mención es del comentario):\n{texto}");
    // Guardar otra vez la misma frecuencia la reemplaza; fuera del receptor no entra.
    m.guardar(Memoria { mhz: 96.1004, modo: Escucha::Nfm, nombre: "Otra".into() }).unwrap();
    assert_eq!((m.lista.len(), m.lista[0].modo, m.lista[0].nombre.as_str()), (2, Escucha::Nfm, "Otra"));
    assert!(m.guardar(Memoria { mhz: 5000.0, modo: Escucha::Auto, nombre: String::new() }).is_err());
    // El grupo del menú de señales.
    let g = m.grupo().unwrap();
    assert_eq!((g.nombre.as_str(), g.senales.len()), ("memorias", 2));
    assert_eq!((g.senales[0].nombre.as_str(), g.senales[0].modulacion.as_str()), ("Otra", "nfm"));
    assert_eq!((g.senales[1].nombre.as_str(), g.senales[1].modulacion.as_str()), ("Memoria 121.5000", "am"));
    let mut cat = Catalogo::de_texto(include_str!("../catalogo.toml")).unwrap();
    let antes = cat.grupos.len();
    catalogo_con_memorias(&mut cat, &m);
    catalogo_con_memorias(&mut cat, &m);
    assert_eq!(cat.grupos.len(), antes + 1, "un solo grupo MEMORIAS aunque se actualice dos veces");
    assert_eq!(cat.exacta(121.5).map(|s| s.mhz), Some(121.5));
    // Borrar.
    assert!(m.borrar(96.1).unwrap() && !m.borrar(96.1).unwrap());
    assert_eq!(Memorias::leer(&ruta).lista.len(), 1);
    m.borrar(121.5).unwrap();
    catalogo_con_memorias(&mut cat, &m);
    assert_eq!(cat.grupos.len(), antes, "sin memorias no hay grupo");
    // Un archivo escrito a mano con lo mínimo también vale.
    std::fs::write(&ruta, "[[memoria]]\nmhz = 146.52\n").unwrap();
    assert_eq!(Memorias::leer(&ruta).lista, [Memoria { mhz: 146.52, modo: Escucha::Auto, nombre: String::new() }]);
}

#[test]
fn un_archivo_de_memorias_danado_se_avisa_y_no_se_pisa() {
    let ruta = carpeta("danado").join("memorias.toml");
    for roto in ["[[memoria]]\nmhz = \"noventa\"\n", "esto no es toml [", "[[memoria]]\nmhz = 96.1\nclave_rara = 1\n", "[[memoria]]\nmhz = 9999\n"] {
        std::fs::write(&ruta, roto).unwrap();
        let mut m = Memorias::leer(&ruta);
        assert!(m.lista.is_empty() && m.ilegible.is_some(), "{roto:?}");
        let e = format!("{:#}", m.guardar(Memoria { mhz: 96.1, modo: Escucha::Wfm, nombre: String::new() }).unwrap_err());
        assert!(e.contains("No se escribe encima"), "{e}");
        assert!(m.borrar(96.1).is_err());
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), roto, "el archivo dañado queda intacto");
    }
    // Si no se puede escribir (la ruta es una carpeta), la lista queda como estaba.
    let carpeta_en_vez_de_archivo = carpeta("solo-lectura").join("memorias.toml");
    std::fs::create_dir_all(carpeta_en_vez_de_archivo.join("x")).unwrap();
    let mut m = Memorias { ruta: carpeta_en_vez_de_archivo, lista: Vec::new(), ilegible: None };
    assert!(m.guardar(Memoria { mhz: 96.1, modo: Escucha::Wfm, nombre: String::new() }).is_err());
    assert!(m.lista.is_empty());
}

// ------------------------------------------------------------------ memorias del barrido

/// Una base de ejemplo con contactos inventados. `ahora` es el reloj de la prueba.
fn base_de_ejemplo(dir: &Path, ahora: i64, extra: usize) -> PathBuf {
    let ruta = dir.join("dogma.db");
    drop(dogma::registro::Registro::abrir(ruta.to_str().unwrap()).unwrap());
    let db = rusqlite::Connection::open(&ruta).unwrap();
    let mut filas = vec![
        // (plan, Hz, clase, última vez hace, veces, snr)
        ("fm", 96_100_000i64, "radiodifusión", 30, 500, 40.0),
        ("fm", 99_300_000, "radiodifusión", 10, 500, 35.0),
        ("fm", 104_900_000, "radiodifusión", 9000, 20, 18.0),
        ("aerea", 121_500_000, "AM", 400, 7, 15.0),
        ("2m", 146_520_000, "voz angosta", 50, 90, 22.0),
        // Múltiplo del cristal del receptor (5 × 28.8 MHz): una espuria propia.
        ("2m", 144_000_000, "portadora", 5, 9000, 30.0),
        // Lo que la prueba pone en [[ignorada]] y lo que «seguir» excluyó en la sesión.
        ("2m", 145_000_000, "portadora", 5, 8000, 30.0),
        ("433", 433_920_000, "ráfaga", 5, 7000, 12.0),
    ];
    let mas: Vec<(i64, i64)> = (0..extra as i64).map(|i| (462_000_000 + 12_500 * i, 1 + i)).collect();
    for (hz, veces) in &mas {
        filas.push(("frs", *hz, "voz angosta", 100_000, *veces, 9.0));
    }
    for (plan, hz, clase, hace, veces, snr) in filas {
        db.execute(
            "INSERT INTO contactos (plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez, veces_visto, potencia_max_db, snr_max_db) VALUES (?1, ?2, 12500, ?3, ?4, ?5, ?6, -40.0, ?7)",
            rusqlite::params![plan, hz, clase, ahora - 1_000_000, ahora - hace, veces, snr],
        )
        .unwrap();
    }
    ruta
}

fn cfg_con_ignorada() -> Config {
    let mut c = cfg();
    c.ignoradas.push(Ignorada { mhz: 145.0, tolerancia_khz: 10.0, nota: String::new() });
    c
}

#[test]
fn las_memorias_del_barrido_salen_de_la_base_con_orden_filtro_y_exclusiones() {
    let ahora = 1_800_000_000;
    let base = base_de_ejemplo(&carpeta("autos"), ahora, 0);
    let c = cfg_con_ignorada();
    let cat = Catalogo::de_texto("[[grupo]]\nnombre = \"fm\"\n[[grupo.senal]]\nmhz = 96.1\nnombre = \"Estación inventada\"\nmodulacion = \"wfm\"\nancho_khz = 200\n").unwrap();
    let excluida = |hz: f64| (hz - 433.92e6).abs() < 1e3;
    let lista = |plan: Option<&str>, orden| automaticas(Some(&base), &c, &cat, &excluida, plan, orden, ahora).unwrap();
    let mhz = |v: &[dogma::sintonizador::Automatica]| v.iter().map(|a| a.mhz).collect::<Vec<_>>();

    // Las más vistas primero; a igual número de veces, la más reciente. Sin la espuria del
    // cristal (144.0), sin lo ignorado (145.0) y sin lo excluido en la sesión (433.92).
    let utiles = lista(None, Orden::MasVistas);
    assert_eq!(mhz(&utiles), [99.3, 96.1, 146.52, 104.9, 121.5]);
    assert_eq!(mhz(&lista(None, Orden::Frecuencia)), [96.1, 99.3, 104.9, 121.5, 146.52]);
    assert_eq!(mhz(&lista(None, Orden::Recientes)), [99.3, 96.1, 146.52, 121.5, 104.9]);
    assert_eq!(Orden::MasVistas.siguiente().siguiente().siguiente(), Orden::MasVistas);
    // Cada una con el modo de su plan y, si el catálogo la conoce, su nombre.
    let de = |m: f64| utiles.iter().find(|a| a.mhz == m).unwrap();
    assert_eq!((de(96.1).modo, de(96.1).nombre.as_str(), de(96.1).plan.as_str(), de(96.1).veces), (Escucha::Wfm, "Estación inventada", "fm", 500));
    assert_eq!((de(121.5).modo, de(121.5).nombre.as_str(), de(121.5).clase.as_str()), (Escucha::Am, "", "AM"));
    assert_eq!(de(146.52).modo, Escucha::Nfm);
    // Filtro por plan.
    assert_eq!(mhz(&lista(Some("fm"), Orden::Frecuencia)), [96.1, 99.3, 104.9]);
    assert_eq!(mhz(&lista(Some("2m"), Orden::MasVistas)), [146.52]);
    assert!(lista(Some("marino"), Orden::MasVistas).is_empty());
    // Sin exclusiones de sesión, 433.92 sí sale (su plan es digital: modo auto).
    let todas = automaticas(Some(&base), &c, &cat, &|_| false, None, Orden::MasVistas, ahora).unwrap();
    assert_eq!(todas[0].mhz, 433.92);
    assert_eq!(todas[0].modo, Escucha::Auto);

    // Sin base (--sin-registro) o sin que exista todavía: lista vacía y se dice por qué.
    let e = automaticas(None, &c, &cat, &excluida, None, Orden::MasVistas, ahora).unwrap_err();
    assert!(e.contains("--sin-registro"), "{e}");
    let e = automaticas(Some(Path::new("no-existe/dogma.db")), &c, &cat, &excluida, None, Orden::MasVistas, ahora).unwrap_err();
    assert!(e.contains("todavía no existe"), "{e}");
    assert!(!Path::new("no-existe").exists(), "consultar no crea nada");
}

#[test]
fn las_memorias_del_barrido_tienen_tope_y_se_quedan_las_mas_utiles() {
    let ahora = 1_800_000_000;
    let base = base_de_ejemplo(&carpeta("tope"), ahora, 100);
    let lista = automaticas(Some(&base), &cfg_con_ignorada(), &Catalogo::default(), &|_| false, None, Orden::Frecuencia, ahora).unwrap();
    assert_eq!(lista.len(), MAX_AUTOMATICAS);
    assert!(lista.windows(2).all(|p| p[0].mhz < p[1].mhz), "en el orden pedido");
    assert!(lista.iter().any(|a| a.mhz == 96.1) && lista.iter().any(|a| a.mhz == 433.92), "las más vistas no se quedan fuera");
    assert!(!lista.iter().any(|a| a.plan == "frs" && a.veces < 10), "se quedan fuera las menos vistas");
}

#[test]
fn la_lista_junta_propias_y_del_barrido_y_deja_fijar_borrar_y_recorrer() {
    let dir = carpeta("lista");
    let ahora = 1_800_000_000;
    let fuentes = Fuentes { propias: dir.join("memorias.toml"), base: Some(base_de_ejemplo(&dir, ahora, 0)), cfg: cfg_con_ignorada() };
    let cat = Catalogo::default();
    let no = |_: f64| false;
    let mut l = Lista::nueva(fuentes.clone());
    assert!(l.renglones().is_empty() && l.recorrer(1).is_none(), "hasta abrir el sintonizador no se consulta nada");
    l.refrescar(&cat, &no, ahora);
    assert_eq!(l.renglones().len(), 6);
    assert!(l.renglones().iter().all(|r| !r.propia) && l.aviso.is_none());

    // Guardar a mano una frecuencia que no está en la base: propia, y va primero.
    let dicho = l.guardar(162.55, Escucha::Nfm, Some("Canal de prueba")).unwrap();
    assert!(dicho.contains("GUARDADA") && dicho.contains("162.5500"), "{dicho}");
    let r = l.renglones();
    assert_eq!((r.len(), r[0].mhz, r[0].propia, r[0].nombre.as_str()), (7, 162.55, true, "Canal de prueba"));
    // Fijar una del barrido: pasa a propias con el modo de su plan y deja de salir como automática.
    let dicho = l.guardar(96.1, Escucha::Auto, None).unwrap();
    assert!(dicho.contains("FIJADA") && dicho.contains("FM ANCHA"), "{dicho}");
    let r = l.renglones();
    assert_eq!(r.len(), 7, "no se duplica");
    assert_eq!(r.iter().filter(|x| x.propia).map(|x| (x.mhz, x.modo)).collect::<Vec<_>>(), [(96.1, Escucha::Wfm), (162.55, Escucha::Nfm)]);
    assert!(r[..2].iter().all(|x| x.propia) && r[2..].iter().all(|x| !x.propia), "las propias van primero");
    assert_eq!(l.cursor, Some(0), "el cursor queda en la que se acaba de guardar");
    // Guardarla otra vez la actualiza (y conserva el nombre que ya tuviera).
    assert!(l.guardar(162.55, Escucha::Am, None).unwrap().contains("ACTUALIZADA"));
    assert_eq!(l.propias.lista[1], Memoria { mhz: 162.55, modo: Escucha::Am, nombre: "Canal de prueba".into() });
    // Ya no dependen de la base: otra sesión sin base las sigue teniendo.
    let mut sin_base = Lista::nueva(Fuentes { base: None, ..fuentes.clone() });
    sin_base.refrescar(&cat, &no, ahora);
    assert_eq!(sin_base.renglones().len(), 2);
    assert!(sin_base.aviso.as_deref().unwrap().contains("--sin-registro"));

    // Recorrer: con vuelta, hacia los dos lados; el cursor sigue al dial.
    l.cursor = Some(0);
    let primera = l.recorrer(1).unwrap();
    assert_eq!((primera.mhz, l.cursor), (162.55, Some(1)));
    l.cursor = None;
    assert_eq!(l.recorrer(-1).unwrap().mhz, l.renglones().last().unwrap().mhz);
    assert_eq!(l.recorrer(1).unwrap().mhz, 96.1, "da la vuelta");
    l.seguir_dial(121.5);
    assert_eq!(l.cursor.map(|i| l.renglones()[i].mhz), Some(121.5));
    l.seguir_dial(300.0);
    assert_eq!(l.cursor, None);

    // Orden y filtro por plan (solo afectan a las del barrido).
    l.rotar_orden(&cat, &no, ahora);
    assert_eq!(l.orden, Orden::Frecuencia);
    assert_eq!(l.renglones()[2..].iter().map(|x| x.mhz).collect::<Vec<_>>(), [99.3, 104.9, 121.5, 146.52, 433.92]);
    let mut planes = Vec::new();
    for _ in 0..11 {
        l.rotar_plan(&cat, &no, ahora);
        planes.push((l.plan.clone(), l.renglones().len() - 2));
    }
    assert!(planes.contains(&(Some("fm".into()), 2)) && planes.contains(&(Some("aerea".into()), 1)) && planes.contains(&(Some("marino".into()), 0)), "{planes:?}");
    assert_eq!(planes.last().unwrap(), &(None, 5), "tras el último plan vuelve a todos");

    // Borrar una propia: si venía del barrido, vuelve a salir como automática.
    assert!(l.borrar(96.1).unwrap().contains("BORRADA"));
    assert_eq!(l.renglones().iter().filter(|x| x.propia).count(), 1);
    assert!(l.renglones().iter().any(|x| x.mhz == 96.1 && !x.propia));
    assert!(l.borrar(121.5).unwrap().contains("solo borra las propias"));
    assert_eq!(Memorias::leer(&fuentes.propias).lista.len(), 1);
}
