//! Pruebas de los turnos de decodificador, sin radio: analizadores con salidas de ejemplo y el
//! manejo del proceso con comandos falsos.

use dogma::bandas::{Config, Formato, Turno};
use dogma::registro::Registro;
use dogma::turnos::{analizar, correr, crc_modo_s, Cierre, Fin};
use std::time::Instant;

fn turno(formato: Formato, comando: &str, segundos: f64) -> Turno {
    Turno {
        nombre: "prueba".into(),
        titulo: String::new(),
        protocolo: "prueba".into(),
        formato,
        comando: comando.into(),
        segundos,
        cada: 1,
        frecuencia_mhz: Some(433.92),
        activo: true,
    }
}

const RTL433: &str = r#"{"time" : "2026-11-28 16:00:01", "model" : "Acurite-Tower", "id" : 1234, "channel" : "A", "battery_ok" : 1, "temperature_C" : 21.4, "humidity" : 48, "mic" : "CHECKSUM", "mod" : "ASK", "freq" : 433.938, "rssi" : -3.7, "snr" : 22.1, "noise" : -25.8}"#;
// Trama de ejemplo muy usada en la documentación de Modo S: dirección ICAO 4840D6.
const ADSB: &str = "*8D4840D6202CC371C32CE0576098;";

#[test]
fn rtl433_guarda_quien_y_no_la_lectura() {
    let m = analizar(Formato::Rtl433, RTL433).unwrap();
    assert_eq!(m.identificador, "Acurite-Tower/1234/cA");
    assert_eq!(m.descripcion, "Acurite-Tower");
    assert!((m.frecuencia_hz.unwrap() - 433.938e6).abs() < 1.0);
    assert_eq!(m.potencia_db, Some(-3.7));
    // La lectura del sensor no viaja en ningún campo.
    let todo = format!("{m:?}");
    assert!(!todo.contains("21.4") && !todo.contains("48"), "{todo}");
    assert!(analizar(Formato::Rtl433, "rtl_433 version 22.11").is_none());
    assert!(analizar(Formato::Rtl433, r#"{"time":"x"}"#).is_none(), "sin modelo no es un emisor");
    assert!(analizar(Formato::Rtl433, "").is_none());
}

#[test]
fn adsb_exige_crc_correcto() {
    let m = analizar(Formato::Adsb, ADSB).unwrap();
    assert_eq!(m.identificador, "4840D6");
    assert_eq!(m.frecuencia_hz, Some(1090e6));
    // La misma trama con un bit cambiado es ruido: no produce un avión.
    assert!(analizar(Formato::Adsb, "*8D4840D6202CC371C32CE0576099;").is_none());
    assert!(analizar(Formato::Adsb, "*8D4840D7202CC371C32CE0576098;").is_none());
    // Tramas cortas, otro DF, basura.
    assert!(analizar(Formato::Adsb, "*5D4840D6A1B2C3;").is_none());
    assert!(analizar(Formato::Adsb, "*00000000000000000000000000ZZ;").is_none());
    assert!(analizar(Formato::Adsb, "*000000000000000000000000000ñ;").is_none());
    assert!(analizar(Formato::Adsb, "8D4840D6202CC371C32CE0576098").is_none());
    assert!(crc_modo_s(&[0x8D, 0x48, 0x40, 0xD6, 0x20, 0x2C, 0xC3, 0x71, 0xC3, 0x2C, 0xE0, 0x57, 0x60, 0x98]));
    assert!(!crc_modo_s(&[]));
}

#[test]
fn ruido_aleatorio_casi_nunca_pasa_por_avion() {
    // 20 000 tramas pseudoaleatorias con DF17 forzado: el CRC de 24 bits deja pasar ~1 en 16 millones.
    let mut x: u64 = 0x1234_5678_9ABC_DEF1;
    let mut pasaron = 0;
    for _ in 0..20_000 {
        let mut hex = String::from("8D");
        for _ in 0..13 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            hex.push_str(&format!("{:02X}", (x & 0xFF) as u8));
        }
        if analizar(Formato::Adsb, &format!("*{hex};")).is_some() {
            pasaron += 1;
        }
    }
    assert_eq!(pasaron, 0);
}

#[test]
fn aprs_toma_el_indicativo_y_no_el_mensaje() {
    let m = analizar(Formato::Aprs, "AFSK1200: fm XE1ABC-9 to APRS-0 via WIDE1-1,WIDE2-1 UI  pid=F0").unwrap();
    assert_eq!(m.identificador, "XE1ABC-9");
    assert!(analizar(Formato::Aprs, "!1925.00N/09910.00W>mensaje privado").is_none());
    assert!(analizar(Formato::Aprs, "AFSK1200: fm ?? to").is_none());
}

#[test]
fn un_turno_lee_la_salida_y_termina_solo() {
    let cmd = format!("printf '%s\\n' '{RTL433}' 'ruido' '{RTL433}'");
    let r = correr(&turno(Formato::Rtl433, &cmd, 5.0)).unwrap();
    assert_eq!(r.fin, Fin::Salio(0));
    assert_eq!((r.lineas, r.mensajes.len(), r.descartadas), (3, 2, 1));
    assert!(r.segundos < 3.0, "no debe esperar el tiempo completo si el comando ya terminó");
    assert!(r.problema(&turno(Formato::Rtl433, &cmd, 5.0)).is_none());
}

#[test]
fn un_decodificador_que_no_termina_se_corta_y_no_deja_procesos() {
    // Una tubería que nunca acaba, como `rtl_fm | multimon-ng`. La marca permite buscar sobrevivientes.
    let marca = format!("dogma-prueba-{}", std::process::id());
    let cmd = format!("sh -c 'while :; do echo \"*8D4840D6202CC371C32CE0576098;\"; sleep 0.1; done # {marca}' | cat");
    let t0 = Instant::now();
    let r = correr(&turno(Formato::Adsb, &cmd, 1.0)).unwrap();
    let tardo = t0.elapsed().as_secs_f64();
    assert_eq!(r.fin, Fin::TiempoCumplido);
    assert!(tardo >= 1.0 && tardo < 4.0, "tardó {tardo} s");
    assert!(r.mensajes.len() >= 2, "{} mensajes", r.mensajes.len());
    std::thread::sleep(std::time::Duration::from_millis(200));
    let vivos = std::process::Command::new("pgrep").args(["-f", &marca]).output().unwrap();
    assert!(vivos.stdout.is_empty(), "quedaron procesos: {}", String::from_utf8_lossy(&vivos.stdout));
}

#[test]
fn un_decodificador_sordo_al_term_se_mata() {
    let cmd = "trap '' TERM; while :; do sleep 0.2; done";
    let t0 = Instant::now();
    let r = correr(&turno(Formato::Adsb, cmd, 0.5)).unwrap();
    assert_eq!(r.fin, Fin::TiempoCumplido);
    assert!(t0.elapsed().as_secs_f64() < 5.0);
}

#[test]
fn comando_inexistente_y_comando_que_falla_dan_mensaje_util() {
    let t = turno(Formato::Rtl433, "decodificador-que-no-existe -f 433M", 3.0);
    let r = correr(&t).unwrap();
    assert_eq!(r.fin, Fin::Salio(127));
    assert!(r.problema(&t).unwrap().contains("no está instalado"));

    let t = turno(Formato::Rtl433, "echo 'usb_claim_interface error -6' >&2; exit 1", 3.0);
    let r = correr(&t).unwrap();
    assert_eq!(r.fin, Fin::Salio(1));
    let p = r.problema(&t).unwrap();
    assert!(p.contains("código 1") && p.contains("usb_claim_interface"), "{p}");
}

#[test]
fn bytes_que_no_son_texto_no_tumban_el_turno() {
    let cmd = format!("printf '\\377\\376\\n'; printf '%s\\n' '{ADSB}'");
    let r = correr(&turno(Formato::Adsb, &cmd, 3.0)).unwrap();
    assert_eq!((r.lineas, r.mensajes.len()), (2, 1));
}

#[test]
fn los_emisores_se_registran_sin_duplicar() {
    let mut reg = Registro::en_memoria().unwrap();
    let m = analizar(Formato::Rtl433, RTL433).unwrap();
    let debil = dogma::turnos::Mensaje { potencia_db: Some(-12.0), ..m.clone() };
    let r = reg.guardar_emisores("ism433", 100, &[m.clone(), debil], None, None).unwrap();
    assert_eq!((r.nuevos, r.repetidos), (1, 1));
    let avion = analizar(Formato::Adsb, ADSB).unwrap();
    reg.guardar_emisores("adsb", 101, &[avion], Some(1090e6), None).unwrap();
    assert_eq!(reg.emisor("ism433", "Acurite-Tower/1234/cA").unwrap(), (2, Some(-3.7)));
    assert_eq!(reg.emisor("adsb", "4840D6").unwrap(), (1, None));
}

#[test]
fn la_configuracion_del_repo_trae_turnos_validos_y_su_calendario() {
    let c = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let nombres = |v: u64| c.turnos_de(v).iter().map(|t| t.nombre.clone()).collect::<Vec<_>>();
    assert!(nombres(1).is_empty());
    assert_eq!(nombres(2), ["sensores-433"]);
    assert_eq!(nombres(12), ["sensores-433", "sensores-915", "adsb"]);
    let malo = format!("{}\n[[turno]]\nnombre='x'\nprotocolo='x'\nformato='rtl433'\ncomando=' '\nsegundos=5\n", include_str!("../bandas.toml"));
    assert!(Config::de_texto(&malo).is_err());
    let formato_malo = malo.replace("comando=' '", "comando='x'").replace("'rtl433'", "'morse'");
    assert!(Config::de_texto(&formato_malo).is_err());
}

#[test]
fn una_tuberia_alcanza_a_cerrar_limpio_antes_de_que_la_maten() {
    // Como `rtl_fm | multimon-ng`: el lado izquierdo atiende TERM y tarda un momento en «soltar el
    // aparato» (aquí, escribir una marca). Antes el plazo de gracia vigilaba solo al `sh` que
    // envuelve la tubería, que muere al instante, y el KILL llegaba a media limpieza.
    let marca = std::env::temp_dir().join(format!("dogma-cierre-{}", std::process::id()));
    let _ = std::fs::remove_file(&marca);
    let cmd = format!(
        "sh -c 'trap \"sleep 0.4; echo limpio > {}; exit 0\" TERM; while :; do sleep 0.05; done' | cat",
        marca.display()
    );
    let r = correr(&turno(Formato::Adsb, &cmd, 0.5)).unwrap();
    assert_eq!(r.fin, Fin::TiempoCumplido);
    assert_eq!(r.cierre, Cierre::Limpio, "{}", r.como_salio("prueba"));
    assert!(marca.exists(), "al decodificador lo mataron antes de que terminara de cerrar");
    let _ = std::fs::remove_file(&marca);
}

#[test]
fn el_resultado_dice_como_salio_el_decodificador() {
    // Sordo al TERM: hubo que matarlo, y queda dicho.
    let r = correr(&turno(Formato::Adsb, "trap '' TERM; while :; do sleep 0.2; done", 0.3)).unwrap();
    assert_eq!(r.cierre, Cierre::Forzado);
    assert!(r.como_salio("sordo").contains("hubo que matarlo"), "{}", r.como_salio("sordo"));
    // Se cerró solo antes de tiempo, con error: código, duración y su última línea.
    let r = correr(&turno(Formato::Rtl433, "echo 'Async read stalled, exiting!' >&2; exit 3", 5.0)).unwrap();
    assert_eq!((&r.fin, &r.cierre), (&Fin::Salio(3), &Cierre::Solo));
    let como = r.como_salio("sensores");
    assert!(como.contains("código 3") && como.contains("Async read stalled") && como.contains("turno sensores"), "{como}");
}
