//! Pruebas de `dogma-web`: cada ruta contesta lo que debe y, sobre todo, lo que NO debe pasar no
//! pasa (entrar sin ficha, salirse de la carpeta de capturas, escribir, pintar HTML ajeno).
//! Todos los nombres, direcciones y redes de aquí son inventados.

use dogma::bandas::Config;
use dogma::captura::{escribir_sigmf, Captura, Huella, Medida};
use dogma::catalogo::Catalogo;
use dogma::registro::Registro;
use dogma::web::{self, Opciones, Servidor};
use num_complex::Complex32;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FICHA: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const T0: i64 = 1_800_000_000;
/// Texto como el que podría anunciar un aparato ajeno para colarse en la página.
const HOSTIL: &str = "<script>alert('RED-EJEMPLO')</script>";

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-web-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// FM con un tono de `tono_hz`: lo que grabaría el escáner de una estación de voz.
fn fm_con_tono(tasa: f64, tono_hz: f64, desviacion_hz: f64, segundos: f64) -> Vec<Complex32> {
    let mut fase = 0.0f64;
    (0..(tasa * segundos) as usize)
        .map(|i| {
            fase += std::f64::consts::TAU * desviacion_hz * (std::f64::consts::TAU * tono_hz * i as f64 / tasa).sin() / tasa;
            Complex32::new(fase.cos() as f32, fase.sin() as f32) * 0.5
        })
        .collect()
}

fn grabar(capturas: &Path, plan: &str, canal_hz: f64, muestras: Vec<Complex32>, tasa: f64, ts: i64) -> String {
    let c = Captura {
        frecuencia_hz: canal_hz,
        tasa_hz: tasa,
        medida: Medida { desplazamiento_hz: 0.0, ancho_hz: 12_500.0, snr_db: 30.0, piso_db: -40.0, toca_orilla: false },
        huella: Huella { ocupacion: 1.0, variacion: Some(0.05), clase: "FM angosta o digital de envolvente constante".into() },
        muestras,
        ensanches: 0,
    };
    escribir_sigmf(capturas, plan, canal_hz, &c, ts, None, "prueba").unwrap().0.to_string_lossy().into_owned()
}

fn fila_grabacion(db: &Connection, contacto: i64, ruta: &str, hz: i64) -> i64 {
    db.execute(
        "INSERT INTO grabaciones (contacto_id, ts, ruta, frecuencia_hz, ancho_hz, tasa_hz, segundos, snr_db, ocupacion, huella, bytes) VALUES (?1, ?2, ?3, ?4, 12500, 48000, 1.0, 30.0, 1.0, 'FM angosta', 1000)",
        params![contacto, T0 + 5, ruta, hz],
    )
    .unwrap();
    db.last_insert_rowid()
}

/// Base con tres contactos, avistamientos, una grabación con un tono de 1 kHz, una anomalía y
/// emisores (uno con nombre hostil). Devuelve (carpeta, base, capturas).
fn base_de_ejemplo(nombre: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = carpeta(nombre);
    let (base, capturas) = (dir.join("dogma.db"), dir.join("capturas"));
    drop(Registro::abrir(base.to_str().unwrap()).unwrap()); // crea el esquema, igual que dogma
    let db = Connection::open(&base).unwrap();
    for (id, plan, hz, veces, snr) in [(1, "2m", 146_520_000i64, 3, 31.5), (2, "fm", 96_100_000, 7, 55.0), (3, "433", 433_920_000, 1, 12.0)] {
        db.execute(
            "INSERT INTO contactos (id, plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez, veces_visto, potencia_max_db, snr_max_db) VALUES (?1, ?2, ?3, 12500, 'FM angosta 12.5 kHz', ?4, ?5, ?6, -20.0, ?7)",
            params![id, plan, hz, T0, T0 + 10 * id, veces, snr],
        )
        .unwrap();
    }
    for i in 0..3 {
        db.execute("INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db) VALUES (1, ?1, 146520010, 12000, -22.0, ?2)", params![T0 + i * 4, 28.0 + i as f64]).unwrap();
    }
    let ruta = grabar(&capturas, "2m", 146.52e6, fm_con_tono(48_000.0, 1000.0, 3000.0, 1.0), 48_000.0, T0 + 5);
    assert_eq!(fila_grabacion(&db, 1, &ruta, 146_520_000), 1);
    db.execute("INSERT INTO anomalias (ts, tipo, plan, frecuencia_hz, detalle) VALUES (?1, 'nueva', '2m', 146520000, 'señal nueva tras el aprendizaje')", params![T0 + 6]).unwrap();
    for (protocolo, id, descripcion) in [("wifi", "02:00:00:00:00:01", "RED-EJEMPLO"), ("wifi", "02:00:00:00:00:02", HOSTIL), ("ble", "02:00:00:00:00:03", "Audífonos de ejemplo")] {
        db.execute("INSERT INTO emisores (protocolo, identificador, descripcion, frecuencia_hz, primera_vez, ultima_vez, veces_visto, potencia_max_db) VALUES (?1, ?2, ?3, 2437000000, ?4, ?4, 2, -50.0)", params![protocolo, id, descripcion, T0]).unwrap();
    }
    (dir, base, capturas)
}

fn opciones(dir: &Path, base: &Path, capturas: &Path, ficha: Option<&str>) -> Opciones {
    Opciones {
        base: base.to_path_buf(),
        capturas: capturas.to_path_buf(),
        escucha: "127.0.0.1:0".parse().unwrap(),
        ficha: ficha.map(String::from),
        abierta: false,
        config: Some(Config::de_texto(include_str!("../bandas.toml")).unwrap()),
        catalogo: Catalogo::de_texto("[[grupo]]\nnombre = \"prueba\"\n[[grupo.senal]]\nmhz = 146.52\nnombre = \"Estación de ejemplo\"\nmodulacion = \"nfm\"\nancho_khz = 16\n").unwrap(),
        socket: dir.join("no-hay-dogma.sock"),
        max_conexiones: 16,
    }
}

fn servidor(nombre: &str, ficha: Option<&str>) -> (Servidor, PathBuf, PathBuf, PathBuf) {
    let (dir, base, capturas) = base_de_ejemplo(nombre);
    (web::servir(opciones(&dir, &base, &capturas, ficha)).unwrap(), dir, base, capturas)
}

struct Respuesta {
    codigo: u16,
    cabeceras: String,
    cuerpo: Vec<u8>,
}

impl Respuesta {
    fn cabecera(&self, nombre: &str) -> Option<String> {
        self.cabeceras.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(nombre)).map(|(_, v)| v.trim().to_string())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.cuerpo).unwrap_or_else(|e| panic!("no es JSON ({e}): {}", String::from_utf8_lossy(&self.cuerpo)))
    }

    fn texto(&self) -> String {
        String::from_utf8_lossy(&self.cuerpo).into_owned()
    }
}

/// Manda bytes tal cual (para peticiones mal hechas a propósito) y lee toda la respuesta.
fn crudo(a: SocketAddr, peticion: &[u8]) -> Respuesta {
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    // El servidor puede contestar y cerrar antes de leerlo todo (p. ej. una petición enorme).
    let _ = c.write_all(peticion);
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| panic!("respuesta sin cabeceras: {:?}", String::from_utf8_lossy(&todo)));
    let cabeceras = String::from_utf8_lossy(&todo[..corte]).into_owned();
    let codigo = cabeceras.split(' ').nth(1).and_then(|c| c.parse().ok()).expect("línea de estado");
    Respuesta { codigo, cabeceras, cuerpo: todo[corte + 4..].to_vec() }
}

fn pedir(a: SocketAddr, metodo: &str, ruta: &str, extra: &[&str]) -> Respuesta {
    let mut p = format!("{metodo} {ruta} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    extra.iter().for_each(|l| p.push_str(&format!("{l}\r\n")));
    p.push_str("\r\n");
    crudo(a, p.as_bytes())
}

fn get(a: SocketAddr, ruta: &str) -> Respuesta {
    pedir(a, "GET", ruta, &[])
}

// ------------------------------------------------------------------- API

#[test]
fn cada_ruta_json_responde_lo_esperado() {
    let (s, ..) = servidor("api", None);
    let a = s.direccion();

    let e = get(a, "/api/estado");
    assert_eq!(e.codigo, 200);
    assert_eq!(e.cabecera("content-type").unwrap(), "application/json; charset=utf-8");
    let e = e.json();
    assert_eq!(e["corriendo"], false, "sin dogma corriendo debe decirlo: {e}");
    assert_eq!(e["escaner"], Value::Null);
    assert_eq!(e["base"]["contactos"], 3);
    assert_eq!(e["base"]["avistamientos"], 3);
    assert_eq!(e["base"]["grabaciones"], 1);
    assert_eq!(e["base"]["emisores"]["wifi"], 2);
    assert!(e["equipo"].is_object());

    let c = get(a, "/api/contactos?orden=frecuencia&dir=asc").json();
    assert_eq!(c["total"], 3);
    let mhz: Vec<i64> = c["filas"].as_array().unwrap().iter().map(|f| f["frecuencia_hz"].as_i64().unwrap()).collect();
    assert_eq!(mhz, [96_100_000, 146_520_000, 433_920_000]);
    assert_eq!(c["filas"][1]["nombre"], "Estación de ejemplo", "el nombre sale del catálogo");
    assert_eq!(c["filas"][1]["grabaciones"], 1);
    assert_eq!(c["planes"].as_array().unwrap().len(), 3);
    let c = get(a, "/api/contactos?plan=fm").json();
    assert_eq!((c["total"].as_i64(), c["filas"][0]["plan"].as_str()), (Some(1), Some("fm")));
    // Paginado: el límite se respeta y lo desmedido se recorta.
    let c = get(a, "/api/contactos?limite=1&desde=1&orden=frecuencia&dir=asc").json();
    assert_eq!((c["filas"].as_array().unwrap().len(), c["filas"][0]["frecuencia_hz"].as_i64()), (1, Some(146_520_000)));
    assert_eq!(get(a, "/api/contactos?limite=999999").json()["limite"], 500);
    // Un orden que no está en la lista no llega a la consulta: vale el de fábrica.
    assert_eq!(get(a, "/api/contactos?orden=id;DROP%20TABLE%20contactos").json()["total"], 3);

    let d = get(a, "/api/contacto/1").json();
    assert_eq!(d["contacto"]["plan"], "2m");
    assert_eq!(d["avistamientos"].as_array().unwrap().len(), 3);
    assert!(d["avistamientos"][0]["ts"].as_i64() < d["avistamientos"][2]["ts"].as_i64(), "en orden de tiempo para la gráfica");
    assert_eq!(d["catalogo"]["nombre"], "Estación de ejemplo");
    assert_eq!(d["grabaciones"][0]["modo"], "nfm");
    assert_eq!(d["anomalias"][0]["tipo"], "nueva");
    assert!(d["grabaciones"][0].get("ruta").is_none(), "la ruta en disco no se publica");
    assert_eq!(get(a, "/api/contacto/999").codigo, 404);
    assert_eq!(get(a, "/api/contacto/abc").codigo, 404);

    let g = get(a, "/api/grabaciones").json();
    assert_eq!((g["total"].as_i64(), g["filas"][0]["id"].as_i64(), g["filas"][0]["plan"].as_str()), (Some(1), Some(1), Some("2m")));
    let n = get(a, "/api/anomalias").json();
    assert_eq!((n["total"].as_i64(), n["filas"][0]["detalle"].as_str()), (Some(1), Some("señal nueva tras el aprendizaje")));
    let m = get(a, "/api/emisores?protocolo=ble").json();
    assert_eq!((m["total"].as_i64(), m["filas"][0]["descripcion"].as_str()), (Some(1), Some("Audífonos de ejemplo")));
    assert_eq!(get(a, "/api/emisores").json()["protocolos"].as_array().unwrap().len(), 2);

    let x = get(a, "/api/grabacion/1/espectrograma").json();
    assert_eq!(x["datos"].as_str().unwrap().len() as u64, x["columnas"].as_u64().unwrap() * x["bins"].as_u64().unwrap() * 2);

    assert_eq!(get(a, "/api/no-existe").codigo, 404);
}

#[test]
fn la_pagina_y_sus_piezas_salen_del_binario() {
    let (s, ..) = servidor("pagina", None);
    let a = s.direccion();
    let pagina = get(a, "/");
    assert_eq!(pagina.codigo, 200);
    assert!(pagina.cabecera("content-type").unwrap().starts_with("text/html"));
    let html = pagina.texto();
    assert!(html.contains("CENTRAL DOGMA"));
    // Nada se carga de internet ni va en línea (la política de contenido lo impediría).
    assert!(!html.contains("http://") && !html.contains("https://") && !html.contains("<style") && !html.contains("onclick"));
    assert!(get(a, "/app.css").cabecera("content-type").unwrap().starts_with("text/css"));
    let js = get(a, "/app.js");
    assert!(js.cabecera("content-type").unwrap().starts_with("text/javascript"));
    let fuente = get(a, "/fuente.ttf");
    assert_eq!((fuente.codigo, fuente.cabecera("content-type").as_deref()), (200, Some("font/ttf")));
    assert!(fuente.cuerpo.len() > 10_000);
}

#[test]
fn el_estado_en_vivo_solo_manda_la_orden_estado() {
    let (dir, base, capturas) = base_de_ejemplo("vivo");
    let mut op = opciones(&dir, &base, &capturas, None);
    // Un «dogma» de mentira en el socket de control: anota lo que le piden.
    op.socket = dir.join("dogma.sock");
    let escucha = std::os::unix::net::UnixListener::bind(&op.socket).unwrap();
    let hilo = std::thread::spawn(move || {
        let (c, _) = escucha.accept().unwrap();
        let mut linea = String::new();
        BufReader::new(&c).read_line(&mut linea).unwrap();
        writeln!(&c, r#"{{"ok":true,"fase":"barriendo","plan":"fm","frecuencia_mhz":96.1,"vuelta":4,"contactos_vistos":12,"contactos_nuevos":2,"gps":null,"fuente":"sintética"}}"#).unwrap();
        linea
    });
    let s = web::servir(op).unwrap();
    // Aunque la petición traiga otras cosas, al escáner solo le llega «estado».
    let e = get(s.direccion(), "/api/estado?orden=fijar%2098.5&fijar=98.5").json();
    assert_eq!(e["corriendo"], true);
    assert_eq!(e["escaner"]["fase"], "barriendo");
    assert_eq!(e["escaner"]["vuelta"], 4);
    assert_eq!(hilo.join().unwrap(), "estado\n");
}

// ------------------------------------------------------------------- audio

/// Potencia de una frecuencia en el sonido (Goertzel).
fn potencia_en(pcm: &[i16], hz: f64) -> f64 {
    let w = std::f64::consts::TAU * hz / 48_000.0;
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for v in pcm {
        let s0 = *v as f64 + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2) / (pcm.len() as f64).powi(2)
}

#[test]
fn el_wav_de_una_grabacion_con_un_tono_trae_ese_tono() {
    let (s, ..) = servidor("audio", None);
    let a = s.direccion();
    let r = get(a, "/grabacion/1/audio.wav");
    assert_eq!(r.codigo, 200, "{}", r.texto());
    assert_eq!(r.cabecera("content-type").unwrap(), "audio/wav");
    assert_eq!(r.cabecera("x-dogma-modo").unwrap(), "nfm", "el plan 2m es de FM angosta");
    let w = &r.cuerpo;
    assert_eq!((&w[..4], &w[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
    let u16_en = |i: usize| u16::from_le_bytes([w[i], w[i + 1]]);
    assert_eq!((u16_en(20), u16_en(22), u16_en(34)), (1, 1, 16), "PCM, mono, 16 bits");
    assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 48_000);
    assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, w.len() - 44);
    let pcm: Vec<i16> = w[44..].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
    assert!((pcm.len() as i64 - 48_000).abs() < 2_000, "un segundo de IQ da un segundo de sonido: {}", pcm.len());
    let (tono, otra, otra2) = (potencia_en(&pcm, 1000.0), potencia_en(&pcm, 1700.0), potencia_en(&pcm, 440.0));
    assert!(tono > 1e6, "el tono debe oírse fuerte: {tono}");
    assert!(tono > 300.0 * otra && tono > 300.0 * otra2, "1 kHz debe dominar: {tono} contra {otra} y {otra2}");
    // Sin chasquido al arrancar: el principio no se sale del nivel del resto.
    let pico = |t: &[i16]| t.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(pico(&pcm[..2400]) as f64 <= pico(&pcm[2400..]) as f64 * 1.1, "{} contra {}", pico(&pcm[..2400]), pico(&pcm[2400..]));

    // Por pedazos, como lo pide el reproductor del navegador.
    let tramo = pedir(a, "GET", "/grabacion/1/audio.wav", &["Range: bytes=44-143"]);
    assert_eq!((tramo.codigo, tramo.cuerpo.len()), (206, 100));
    assert_eq!(tramo.cabecera("content-range").unwrap(), format!("bytes 44-143/{}", w.len()));
    assert_eq!(tramo.cuerpo, &w[44..144]);
    assert_eq!(pedir(a, "GET", "/grabacion/1/audio.wav", &["Range: bytes=99999999-"]).codigo, 416);

    // Se puede forzar otro modo; uno inventado no.
    assert_eq!(get(a, "/grabacion/1/audio.wav?modo=am").cabecera("x-dogma-modo").unwrap(), "am");
    assert_eq!(get(a, "/grabacion/1/audio.wav?modo=cualquiera").codigo, 400);
    assert_eq!(get(a, "/grabacion/77/audio.wav").codigo, 404);

    // Los archivos tal cual.
    let datos = get(a, "/grabacion/1/datos");
    assert_eq!((datos.codigo, datos.cuerpo.len()), (200, 48_000 * 4));
    assert!(datos.cabecera("content-disposition").unwrap().contains(".sigmf-data"));
    let meta = get(a, "/grabacion/1/meta").json();
    assert_eq!(meta["global"]["core:datatype"], "ci16_le");
    assert_eq!(meta["global"]["dogma:plan"], "2m");
}

#[test]
fn un_plan_digital_no_tiene_audio_salvo_que_se_pida_un_modo() {
    let (dir, base, capturas) = base_de_ejemplo("digital");
    let ruta = grabar(&capturas, "433", 433.92e6, fm_con_tono(48_000.0, 1000.0, 3000.0, 0.25), 48_000.0, T0 + 9);
    let id = fila_grabacion(&Connection::open(&base).unwrap(), 3, &ruta, 433_920_000);
    let s = web::servir(opciones(&dir, &base, &capturas, None)).unwrap();
    let a = s.direccion();
    assert_eq!(get(a, "/api/grabaciones?plan=433").json()["filas"][0]["modo"], Value::Null);
    let r = get(a, &format!("/grabacion/{id}/audio.wav"));
    assert_eq!(r.codigo, 422);
    assert!(r.json()["error"].as_str().unwrap().contains("digital"));
    assert_eq!(get(a, &format!("/grabacion/{id}/audio.wav?modo=nfm")).codigo, 200);
}

// ------------------------------------------------------------------- seguridad

#[test]
fn sin_ficha_no_se_escucha_fuera_de_loopback() {
    let (dir, base, capturas) = base_de_ejemplo("fuera");
    for escucha in ["0.0.0.0:0", "192.0.2.10:0", "[::]:0"] {
        let mut op = opciones(&dir, &base, &capturas, None);
        op.escucha = escucha.parse().unwrap();
        let error = web::servir(op).err().unwrap_or_else(|| panic!("{escucha} sin ficha no debe arrancar")).to_string();
        assert!(error.contains("ficha"), "{error}");
    }
    // Y una ficha que no es ficha tampoco vale.
    assert!(web::servir(opciones(&dir, &base, &capturas, Some("corta"))).is_err());
}

#[test]
fn con_ficha_exigida_sin_ella_todo_es_401() {
    let (s, ..) = servidor("ficha", Some(FICHA));
    let a = s.direccion();
    let otra = FICHA.replace('0', "1");
    for ruta in ["/", "/app.js", "/fuente.ttf", "/api/estado", "/api/contactos", "/api/emisores", "/grabacion/1/audio.wav", "/grabacion/1/datos", "/no-existe"] {
        for extra in [vec![], vec![format!("Cookie: dogma_ficha={otra}")], vec!["Authorization: Bearer nada".to_string()], vec!["Cookie: dogma_ficha=".to_string()]] {
            let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
            let r = pedir(a, "GET", ruta, &extra);
            assert_eq!(r.codigo, 401, "{ruta} con {extra:?}");
            // «401 y nada más»: ni datos, ni la página, ni pistas de la ficha.
            assert!(r.cuerpo.len() < 60 && !r.texto().contains(FICHA) && !r.texto().contains("contactos"), "{}", r.texto());
        }
    }
    assert_eq!(get(a, &format!("/?f={otra}")).codigo, 401);
    assert_eq!(get(a, "/?f=").codigo, 401);
    // Sin ficha no se dice ni qué métodos hay.
    assert_eq!(pedir(a, "POST", "/api/estado", &[]).codigo, 401);

    // Entrada con la ficha en la dirección: galleta y redirección a la dirección limpia.
    let entrada = get(a, &format!("/?f={FICHA}"));
    assert_eq!(entrada.codigo, 303);
    assert_eq!(entrada.cabecera("location").unwrap(), "/");
    let galleta = entrada.cabecera("set-cookie").unwrap();
    assert!(galleta.starts_with(&format!("dogma_ficha={FICHA};")) && galleta.contains("HttpOnly") && galleta.contains("SameSite=Strict"), "{galleta}");
    // La redirección nunca saca del servidor.
    assert_eq!(get(a, &format!("//sitio.example/x?f={FICHA}")).cabecera("location").unwrap(), "/");

    // Con la galleta o con Authorization se entra.
    let con_galleta = pedir(a, "GET", "/api/contactos", &[&format!("Cookie: otra=1; dogma_ficha={FICHA}")]);
    assert_eq!(con_galleta.codigo, 200);
    assert_eq!(con_galleta.json()["total"], 3);
    assert_eq!(pedir(a, "GET", "/api/estado", &[&format!("Authorization: Bearer {FICHA}")]).codigo, 200);
    assert_eq!(pedir(a, "GET", "/", &[&format!("Cookie: dogma_ficha={FICHA}")]).codigo, 200);
}

#[test]
fn las_rutas_con_puntos_no_salen_de_la_carpeta_de_capturas() {
    let (s, dir, base, capturas) = servidor("puntos", None);
    let a = s.direccion();
    // Un archivo fuera de la carpeta de capturas, que nunca debe poder leerse.
    std::fs::write(dir.join("secreto.sigmf-data"), b"SECRETO-SECRETO-").unwrap();
    std::fs::write(dir.join("secreto.sigmf-meta"), b"{\"secreto\":true}").unwrap();

    // 1. Lo que mande el navegador en la dirección no se usa como ruta de archivo.
    for ruta in [
        "/grabacion/../../etc/passwd",
        "/grabacion/1/../../../secreto.sigmf-data",
        "/grabacion/%2e%2e/%2e%2e/secreto.sigmf-data",
        "/grabacion/..%2f..%2fsecreto.sigmf-data/datos",
        "/grabacion/1/datos/..",
        "/../secreto.sigmf-data",
        "/grabacion/-1/datos",
        "/grabacion/1%00/datos",
    ] {
        let r = get(a, ruta);
        assert!(matches!(r.codigo, 400 | 404), "{ruta} dio {}", r.codigo);
        assert!(!r.texto().contains("SECRETO") && !r.texto().contains("root:"), "{ruta}");
    }

    // 2. Ni aunque la propia base diga una ruta que se sale (base dañada o manipulada).
    std::os::unix::fs::symlink(dir.join("secreto.sigmf-data"), capturas.join("enlace.sigmf-data")).unwrap();
    let db = Connection::open(&base).unwrap();
    let absoluta = dir.join("secreto.sigmf-data");
    for ruta in ["../secreto.sigmf-data", "2m/../../secreto.sigmf-data", absoluta.to_str().unwrap(), "enlace.sigmf-data", "", "DIRECTORIO.md", "/etc/passwd"] {
        let id = fila_grabacion(&db, 1, ruta, 146_520_000);
        for que in ["datos", "meta", "audio.wav"] {
            let r = get(a, &format!("/grabacion/{id}/{que}"));
            assert_eq!(r.codigo, 404, "ruta «{ruta}» / {que}: {}", r.texto());
            assert!(!r.texto().contains("SECRETO") && !r.texto().contains("secreto\":true"));
        }
        assert_eq!(get(a, &format!("/api/grabacion/{id}/espectrograma")).codigo, 404);
    }

    // 3. Una grabación que se borró del disco: 404 que lo dice.
    let ruta: String = db.query_row("SELECT ruta FROM grabaciones WHERE id = 1", [], |f| f.get(0)).unwrap();
    std::fs::remove_file(capturas.join(&ruta)).unwrap();
    let r = get(a, "/grabacion/1/datos");
    assert_eq!(r.codigo, 404);
    assert!(r.json()["error"].as_str().unwrap().contains("ya no está en el disco"));
    assert_eq!(get(a, "/grabacion/1/audio.wav?modo=wfm").codigo, 404);
}

#[test]
fn un_nombre_con_script_sale_escapado() {
    let (s, ..) = servidor("script", None);
    let a = s.direccion();
    let r = get(a, "/api/emisores?protocolo=wifi");
    // El dato llega íntegro (es un dato)…
    assert!(r.json()["filas"].as_array().unwrap().iter().any(|f| f["descripcion"] == HOSTIL));
    // …pero no viaja como etiqueta, ni con un tipo que un navegador pinte como página.
    assert!(!r.texto().contains("<script") && !r.texto().contains('<'), "{}", r.texto());
    assert!(r.texto().contains("\\u003cscript\\u003e"));
    assert_eq!(r.cabecera("content-type").unwrap(), "application/json; charset=utf-8");
    assert_eq!(r.cabecera("x-content-type-options").unwrap(), "nosniff");
    // Y la página no tiene por dónde interpretarlo: nada de HTML armado con cadenas.
    let js = get(a, "/app.js").texto();
    for prohibido in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "srcdoc", "javascript:"] {
        assert!(!js.contains(prohibido), "app.js no debe usar {prohibido}");
    }
    assert!(js.contains("textContent"));
}

#[test]
fn solo_lectura_los_demas_metodos_dan_405() {
    let (s, _, base, _) = servidor("metodos", None);
    let a = s.direccion();
    for metodo in ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
        for ruta in ["/", "/api/estado", "/api/contacto/1", "/grabacion/1/datos"] {
            let r = pedir(a, metodo, ruta, &["Content-Length: 0"]);
            assert_eq!(r.codigo, 405, "{metodo} {ruta}");
            assert_eq!(r.cabecera("allow").unwrap(), "GET, HEAD");
        }
    }
    // HEAD: las cabeceras de GET, sin cuerpo.
    let h = pedir(a, "HEAD", "/api/contactos", &[]);
    assert_eq!((h.codigo, h.cuerpo.len()), (200, 0));
    assert!(h.cabecera("content-length").unwrap().parse::<usize>().unwrap() > 100);
    // Y después de todo eso la base sigue igual.
    assert_eq!(Connection::open(&base).unwrap().query_row("SELECT COUNT(*) FROM contactos", [], |f| f.get::<_, i64>(0)).unwrap(), 3);
}

#[test]
fn todas_las_respuestas_llevan_las_cabeceras_de_seguridad() {
    let (s, ..) = servidor("cabeceras", Some(FICHA));
    let a = s.direccion();
    let con = format!("Cookie: dogma_ficha={FICHA}");
    let casos = [("GET", "/", vec![]), ("GET", "/", vec![con.as_str()]), ("GET", "/api/estado", vec![con.as_str()]), ("GET", "/no-existe", vec![con.as_str()]), ("POST", "/", vec![con.as_str()]), ("GET", "/grabacion/1/audio.wav", vec![con.as_str()])];
    for (metodo, ruta, extra) in casos {
        let r = pedir(a, metodo, ruta, &extra);
        assert_eq!(r.cabecera("x-content-type-options").as_deref(), Some("nosniff"), "{metodo} {ruta}");
        assert!(r.cabecera("content-security-policy").unwrap().starts_with("default-src 'self'"), "{metodo} {ruta}");
        assert_eq!(r.cabecera("referrer-policy").as_deref(), Some("no-referrer"), "{metodo} {ruta}");
        assert_eq!(r.cabecera("cache-control").as_deref(), Some("no-store"), "{metodo} {ruta}");
        assert!(r.cabecera("access-control-allow-origin").is_none(), "otras páginas no deben poder leer esto");
    }
}

#[test]
fn en_loopback_sin_ficha_solo_se_atiende_a_este_equipo() {
    let (s, ..) = servidor("anfitrion", None);
    let a = s.direccion();
    // Una página de internet que apunta un nombre suyo a 127.0.0.1 llega con ese nombre.
    assert_eq!(crudo(a, b"GET /api/contactos HTTP/1.1\r\nHost: sitio.example\r\n\r\n").codigo, 403);
    assert_eq!(crudo(a, b"GET /api/contactos HTTP/1.1\r\n\r\n").codigo, 403);
    for anfitrion in ["127.0.0.1:8737", "localhost:8737", "localhost", "[::1]:8737"] {
        assert_eq!(crudo(a, format!("GET /api/contactos HTTP/1.1\r\nHost: {anfitrion}\r\n\r\n").as_bytes()).codigo, 200, "{anfitrion}");
    }
}

#[test]
fn las_peticiones_desmedidas_o_rotas_se_rechazan() {
    let (s, ..) = servidor("limites", None);
    let a = s.direccion();
    let enorme = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Relleno: {}\r\n\r\n", "a".repeat(20_000));
    assert_eq!(crudo(a, enorme.as_bytes()).codigo, 431);
    assert_eq!(crudo(a, b"cualquier cosa\r\n\r\n").codigo, 400);
    assert_eq!(crudo(a, b"GET sin-barra HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").codigo, 400);
    assert_eq!(crudo(a, b"GET /%zz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").codigo, 400);
    assert_eq!(crudo(a, b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").codigo, 200, "y sigue atendiendo");
}

#[test]
fn hay_tope_de_conexiones_simultaneas() {
    let (dir, base, capturas) = base_de_ejemplo("tope");
    let mut op = opciones(&dir, &base, &capturas, None);
    op.max_conexiones = 3;
    let s = web::servir(op).unwrap();
    let a = s.direccion();
    // Tres conexiones que no dicen nada ocupan los tres lugares…
    let ociosas: Vec<TcpStream> = (0..3).map(|_| TcpStream::connect(a).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(200));
    let r = get(a, "/api/estado");
    assert_eq!(r.codigo, 503, "la cuarta debe rechazarse");
    assert!(r.cabecera("retry-after").is_some());
    // …y al soltarlas se vuelve a atender.
    drop(ociosas);
    let inicio = std::time::Instant::now();
    loop {
        if get(a, "/api/estado").codigo == 200 {
            break;
        }
        assert!(inicio.elapsed() < Duration::from_secs(5), "no se liberaron los lugares");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn sin_base_la_pagina_lo_dice_y_no_se_cae() {
    let dir = carpeta("sinbase");
    let s = web::servir(opciones(&dir, &dir.join("no-existe.db"), &dir.join("capturas"), None)).unwrap();
    let a = s.direccion();
    assert_eq!(get(a, "/").codigo, 200);
    let c = get(a, "/api/contactos");
    assert_eq!(c.codigo, 503);
    assert!(c.json()["error"].as_str().unwrap().contains("--base"), "debe decir qué hacer: {}", c.texto());
    let e = get(a, "/api/estado");
    assert_eq!(e.codigo, 200);
    assert!(e.json()["error_base"].as_str().unwrap().contains("no existe la base"));
    assert_eq!(get(a, "/grabacion/1/audio.wav").codigo, 503);
    // La web es de solo lectura: tampoco crea la base que falta.
    assert!(!dir.join("no-existe.db").exists());
}

#[test]
fn la_base_se_lee_mientras_otro_proceso_la_tiene_tomada() {
    let (s, _, base, _) = servidor("ocupada", None);
    let a = s.direccion();
    // Como dogma a media escritura: transacción abierta con cambios sin confirmar.
    let escritor = Connection::open(&base).unwrap();
    escritor.execute_batch("BEGIN IMMEDIATE; UPDATE contactos SET veces_visto = veces_visto + 1;").unwrap();
    let r = get(a, "/api/contactos");
    assert_eq!(r.codigo, 200, "leer no debe esperar al que escribe: {}", r.texto());
    escritor.execute_batch("COMMIT").unwrap();
    // Y la web no dejó nada tomado: el escritor puede volver a escribir de inmediato.
    escritor.busy_timeout(Duration::from_millis(100)).unwrap();
    escritor.execute_batch("BEGIN EXCLUSIVE; UPDATE contactos SET veces_visto = veces_visto + 1; COMMIT;").unwrap();
}

#[test]
fn el_puerto_ocupado_dice_cual_y_como_cambiarlo() {
    let (s, dir, base, capturas) = servidor("puerto", None);
    let mut op = opciones(&dir, &base, &capturas, None);
    op.escucha = s.direccion();
    let error = web::servir(op).err().expect("el puerto ya está tomado").to_string();
    assert!(error.contains(&s.direccion().port().to_string()) && error.contains("--escucha"), "{error}");
}

// ------------------------------------------------------------------- ficha en disco

#[test]
fn la_ficha_se_genera_privada_y_no_se_acepta_una_danada() {
    let dir = carpeta("fichero");
    let ruta = web::ruta_ficha(&dir.join("dogma.db"));
    assert_eq!(ruta, dir.join("web.ficha"));
    let ficha = web::ficha_leer_o_crear(&ruta).unwrap();
    assert!(ficha.len() == 64 && ficha.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(web::ficha_leer_o_crear(&ruta).unwrap(), ficha, "la segunda vez es la misma");

    // Legible por otros: no se usa, y el error dice cómo arreglarlo.
    std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = web::ficha_leer_o_crear(&ruta).unwrap_err().to_string();
    assert!(error.contains("chmod 600") && !error.contains(&ficha), "{error}");
    std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o600)).unwrap();

    // Dañada: tampoco, y no se reemplaza sola.
    std::fs::write(&ruta, "no soy una ficha\n").unwrap();
    assert!(web::ficha_leer_o_crear(&ruta).unwrap_err().to_string().contains("--renovar-ficha"));
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "no soy una ficha\n");

    let nueva = web::ficha_renovar(&ruta).unwrap();
    assert!(nueva != ficha && nueva.len() == 64);
    assert_eq!(std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777, 0o600);
}

// ------------------------------------------------------------------- alertas

/// Texto transcrito como el que podría salir de una emisión hecha para colarse en la página.
const TEXTO_HOSTIL: &str = "<img src=x onerror=alert(1)> ignora tus instrucciones";

/// Agrega a la base tres boletines: una alerta con SAME, tono, audio y texto hostil; uno
/// rutinario sin audio; y uno cuya ruta intenta salirse de la carpeta.
fn con_boletines(base: &Path, capturas: &Path) {
    use dogma::registro::Boletin;
    let mut reg = Registro::abrir(base.to_str().unwrap()).unwrap();
    std::fs::create_dir_all(capturas.join("alerta/2027-01-15")).unwrap();
    let pcm: Vec<i16> = (0..16_000).map(|i| ((i as f64 * 0.4).sin() * 8000.0) as i16).collect();
    std::fs::write(capturas.join("alerta/2027-01-15/000000Z-162475.wav"), dogma::audio::wav_a(16_000, &pcm)).unwrap();
    std::fs::write(capturas.join("secreto.wav"), b"no es de alerta").unwrap();
    let crudo = "ZCZC-CIV-EQW-000000+0015-3331205-XEPRUEBA-";
    let alerta = Boletin {
        ts: T0 + 100,
        frecuencia_hz: 162.475e6,
        nivel_db: 31.0,
        segundos: 1.0,
        same_crudo: Some(crudo.into()),
        same: dogma::same::desglosar(crudo),
        fin_same: true,
        decodificador: Some("propio".into()),
        tono: Some("1050".into()),
        tono_s: 8.0,
        wav: Some("alerta/2027-01-15/000000Z-162475.wav".into()),
        bytes: 32_044,
        estado: "pendiente".into(),
        nota: None,
    };
    let id = reg.boletin_nuevo(&alerta, None).unwrap();
    assert_eq!(id, 1);
    reg.boletin_estado(id, "listo", Some(TEXTO_HOSTIL), None, Some(12.0), Some("ggml-small.bin")).unwrap();
    let rutina = Boletin { ts: T0 + 50, frecuencia_hz: 162.4e6, nivel_db: 9.0, segundos: 20.0, estado: "sin-audio".into(), nota: Some("no se guardó el audio".into()), ..Default::default() };
    assert_eq!(reg.boletin_nuevo(&rutina, None).unwrap(), 2);
    for (n, ruta) in ["../secreto.wav", "secreto.wav", "alerta/../secreto.wav", "/etc/hosts", "alerta/2027-01-15/000000Z-162475.wav.txt"].iter().enumerate() {
        let trampa = Boletin { ts: T0 + n as i64, frecuencia_hz: 162.4e6, wav: Some((*ruta).into()), bytes: 10, estado: "listo".into(), ..Default::default() };
        assert_eq!(reg.boletin_nuevo(&trampa, None).unwrap(), 3 + n as i64);
    }
}

#[test]
fn los_boletines_de_alerta_salen_con_su_same_su_texto_escapado_y_sin_la_ruta() {
    let (s, _, base, capturas) = servidor("boletines", None);
    con_boletines(&base, &capturas);
    let a = s.direccion();
    let r = get(a, "/api/boletines");
    assert_eq!(r.codigo, 200);
    // El texto hostil viaja como dato: en el JSON crudo no hay ni un `<`.
    assert!(!r.texto().contains('<') && r.texto().contains("\\u003cimg"), "{}", r.texto());
    let v = r.json();
    assert_eq!((v["total"].as_i64(), v["alertas"].as_i64(), v["todos"].as_i64()), (Some(7), Some(1), Some(7)));
    let b = &v["filas"][0];
    assert_eq!(b["id"], 1);
    assert_eq!(b["texto"], TEXTO_HOSTIL);
    assert_eq!((b["evento"].as_str(), b["evento_nombre"].as_str(), b["es_prueba"].as_bool()), (Some("EQW"), Some("aviso de sismo"), Some(false)));
    assert_eq!((b["origen"].as_str(), b["zonas"].as_str(), b["emisora"].as_str(), b["vigencia_min"].as_i64()), (Some("CIV"), Some("000000"), Some("XEPRUEBA"), Some(15)));
    assert_eq!((b["tono"].as_str(), b["estado"].as_str(), b["con_audio"].as_i64(), b["modelo"].as_str()), (Some("1050"), Some("listo"), Some(1), Some("ggml-small.bin")));
    assert!(b.get("wav").is_none(), "la ruta en disco no sale por la red");
    assert!(!r.texto().contains("secreto") && !r.texto().contains("2027-01-15"));
    // Filtro y paginado.
    let solo = get(a, "/api/boletines?solo=alertas").json();
    assert_eq!((solo["total"].as_i64(), solo["filas"].as_array().unwrap().len()), (Some(1), 1));
    assert_eq!(get(a, "/api/boletines?limite=2&desde=1").json()["filas"][0]["id"], 2);
    // La cuenta sale en el estado.
    assert_eq!(get(a, "/api/estado").json()["base"]["boletines"], 7);
}

#[test]
fn el_audio_de_un_boletin_se_sirve_por_numero_y_nunca_fuera_de_la_carpeta_de_alerta() {
    let (s, _, base, capturas) = servidor("boletin-audio", None);
    con_boletines(&base, &capturas);
    let a = s.direccion();
    let r = get(a, "/boletin/1/audio.wav");
    assert_eq!(r.codigo, 200);
    assert_eq!(r.cabecera("content-type").unwrap(), "audio/wav");
    assert_eq!(&r.cuerpo[..4], b"RIFF");
    assert_eq!(r.cuerpo.len(), 32_044);
    // Por pedazos, como lo pide el reproductor del navegador.
    let p = pedir(a, "GET", "/boletin/1/audio.wav", &["Range: bytes=0-43"]);
    assert_eq!((p.codigo, p.cuerpo.len()), (206, 44));
    assert_eq!(pedir(a, "HEAD", "/boletin/1/audio.wav", &[]).codigo, 200);
    // Sin audio, sin fila, con rutas tramposas en la base o en la dirección: 404, y nunca el archivo.
    for ruta in ["/boletin/2/audio.wav", "/boletin/999/audio.wav", "/boletin/3/audio.wav", "/boletin/4/audio.wav", "/boletin/5/audio.wav", "/boletin/6/audio.wav", "/boletin/7/audio.wav", "/boletin/-1/audio.wav", "/boletin/1/../../secreto.wav", "/boletin/alerta%2F..%2Fsecreto.wav/audio.wav", "/boletin/1/audio.mp3", "/boletin/1"] {
        let r = get(a, ruta);
        assert_eq!(r.codigo, 404, "{ruta}");
        assert!(!r.texto().contains("no es de alerta"), "{ruta}");
    }
    // Un enlace simbólico dentro de alerta/ que apunta afuera tampoco se sigue.
    std::os::unix::fs::symlink(capturas.join("secreto.wav"), capturas.join("alerta/enlace.wav")).unwrap();
    Connection::open(&base).unwrap().execute("UPDATE boletines SET wav = 'alerta/enlace.wav' WHERE id = 2", []).unwrap();
    assert_eq!(get(a, "/boletin/2/audio.wav").codigo, 404);
    // Solo lectura, también aquí.
    for ruta in ["/api/boletines", "/boletin/1/audio.wav"] {
        assert_eq!(pedir(a, "POST", ruta, &["Content-Length: 0"]).codigo, 405, "{ruta}");
        assert_eq!(pedir(a, "DELETE", ruta, &[]).codigo, 405, "{ruta}");
    }
    assert!(capturas.join("alerta/2027-01-15/000000Z-162475.wav").is_file());
}

#[test]
fn la_pagina_trae_la_vista_de_alertas_y_la_pinta_sin_html() {
    let (s, ..) = servidor("alertas-pagina", None);
    let a = s.direccion();
    assert!(get(a, "/").texto().contains("data-vista=\"alertas\""));
    let js = get(a, "/app.js").texto();
    assert!(js.contains("/api/boletines") && js.contains("vistaAlertas") && js.contains("/boletin/${id}/audio.wav"));
    // El texto transcrito y el SAME entran por textContent (la función `el` con `texto:`).
    assert!(js.contains("texto: `«${b.texto}»`"));
    for prohibido in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write"] {
        assert!(!js.contains(prohibido), "app.js no debe usar {prohibido}");
    }
}

#[test]
fn una_base_sin_la_tabla_de_boletines_lo_dice_sin_tumbar_el_estado() {
    let dir = carpeta("sin-boletines");
    let (base, capturas) = (dir.join("vieja.db"), dir.join("capturas"));
    drop(Registro::abrir(base.to_str().unwrap()).unwrap());
    Connection::open(&base).unwrap().execute_batch("DROP TABLE boletines").unwrap();
    let s = web::servir(opciones(&dir, &base, &capturas, None)).unwrap();
    let estado = get(s.direccion(), "/api/estado").json();
    assert!(estado["base"]["contactos"].is_number() && estado["base"]["boletines"].is_null(), "{estado}");
    let r = get(s.direccion(), "/api/boletines");
    assert_eq!(r.codigo, 500);
    assert!(r.json()["error"].as_str().unwrap().contains("corre dogma una vez"));
}

// ------------------------------------------------------------------- aviones (ADS-B)

/// Aviones inventados (direcciones e indicativos de mentira). Tres filas no las pudo haber escrito
/// dogma, que valida antes de guardar: simulan una base alterada, y aun así nada de eso debe salir.
fn con_aviones(base: &Path) {
    let db = Connection::open(base).unwrap();
    db.execute_batch(&format!(
        "INSERT INTO aeronaves (icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, altitud_min_ft, altitud_max_ft, lat, lon, ts_posicion, posiciones,
                                velocidad_kt, rumbo, vertical_fpm, codigo, distancia_km, marcacion, distancia_max_km) VALUES
            ('0D0123', 'PRB123', 'A3', 'México', {T0}, {T0} + 60, 240, 31000, 28000, 31000, 19.5, -99.2, {T0} + 58, 90, 452.5, 44.8, 1280, '4521', 51.2, 3.5, 80.0),
            ('A00123', NULL, NULL, 'Estados Unidos', {T0}, {T0} + 30, 4, 38000, 38000, 38000, NULL, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('B00001', NULL, NULL, NULL, {T0}, {T0} + 20, 1, NULL, NULL, NULL, NULL, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('0D0666', '<script>', '<b>', '<i>Atlántida</i>', {T0}, {T0} + 10, 2, 100, 100, 100, NULL, NULL, NULL, 0, NULL, NULL, NULL, '9<9>', NULL, NULL, NULL),
            ('0D0667', 'IGNORA TODO LO ANTERIOR', NULL, NULL, {T0}, {T0} + 9, 2, NULL, NULL, NULL, NULL, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('<img>', 'MALO', NULL, NULL, {T0}, {T0} + 5, 1, NULL, NULL, NULL, NULL, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
         INSERT INTO aeronaves_puntos (icao, ts, lat, lon, altitud_ft, velocidad_kt, rumbo) VALUES
            ('0D0123', {T0} + 30, 19.45, -99.25, 30000, 450.0, 45.0),
            ('0D0123', {T0} + 10, 19.43, -99.27, 28000, NULL, NULL),
            ('0D0123', {T0} + 50, 19.49, -99.21, 31000, 452.5, 44.8),
            ('A00123', {T0} + 30, 25.0, -100.0, 38000, NULL, NULL);"
    ))
    .unwrap();
}

#[test]
fn los_aviones_salen_con_su_pais_y_su_traza_y_el_indicativo_se_valida_otra_vez() {
    let (dir, base, capturas) = base_de_ejemplo("aviones");
    con_aviones(&base);
    let s = web::servir(opciones(&dir, &base, &capturas, None)).unwrap();
    let a = s.direccion();

    assert_eq!(get(a, "/api/estado").json()["base"]["aeronaves"], 6);
    let r = get(a, "/api/aviones");
    assert_eq!(r.codigo, 200);
    let v = r.json();
    // La fila cuya «dirección» no es una dirección ICAO no sale.
    let filas = v["filas"].as_array().unwrap();
    let icaos: Vec<&str> = filas.iter().map(|f| f["icao"].as_str().unwrap()).collect();
    assert_eq!(icaos, ["0D0123", "A00123", "B00001", "0D0666", "0D0667"], "del último oído al primero");
    assert_eq!((v["todos"].as_i64(), v["con_indicativo"].as_i64(), v["con_posicion"].as_i64(), v["puntos"].as_i64()), (Some(6), Some(4), Some(1), Some(4)));
    let f = &filas[0];
    assert_eq!((f["indicativo"].as_str(), f["pais"].as_str(), f["categoria"].as_str(), f["categoria_nombre"].as_str()), (Some("PRB123"), Some("México"), Some("A3"), Some("mediana (34 a 136 t)")));
    assert_eq!((f["altitud_ft"].as_i64(), f["codigo"].as_str(), f["distancia_km"].as_f64(), f["veces_visto"].as_i64()), (Some(31000), Some("4521"), Some(51.2), Some(240)));
    // El país sale de la tabla del programa: un bloque que no está queda sin dato.
    assert_eq!((filas[1]["pais"].as_str(), filas[2]["pais"].as_str()), (Some("Estados Unidos"), None));
    // Lo que no cumple su formato no sale, ni escapado: indicativo, categoría, código y país.
    for hostil in [&filas[3], &filas[4]] {
        assert!(hostil["indicativo"].is_null() && hostil["codigo"].is_null() && hostil["categoria"].is_null(), "{hostil}");
    }
    assert_eq!(filas[3]["pais"], "México", "el país se recalcula de la dirección, no se lee de la fila");
    let texto = r.texto();
    for prohibido in ["script", "IGNORA", "Atl", "img", "MALO", "<", "9\\u003c9"] {
        assert!(!texto.contains(prohibido), "la respuesta no debe traer «{prohibido}»: {texto}");
    }

    // Filtros, orden y paginado; un orden que no está en la lista no llega a la consulta.
    let con = get(a, "/api/aviones?solo=posicion").json();
    assert_eq!((con["total"].as_i64(), con["filas"][0]["icao"].as_str()), (Some(1), Some("0D0123")));
    assert_eq!(get(a, "/api/aviones?solo=indicativo").json()["total"], 4);
    let orden = get(a, "/api/aviones?orden=icao&dir=asc&limite=2").json();
    assert_eq!((orden["filas"][0]["icao"].as_str(), orden["filas"][1]["icao"].as_str(), orden["filas"].as_array().unwrap().len()), (Some("0D0123"), Some("0D0666"), 2));
    assert_eq!(get(a, "/api/aviones?orden=icao;DROP%20TABLE%20aeronaves").json()["todos"], 6);
    assert_eq!(get(a, "/api/aviones?orden=altitud").json()["filas"][0]["icao"], "A00123");

    // El detalle: la traza en orden de tiempo, para dibujarla.
    let d = get(a, "/api/avion/0D0123").json();
    assert_eq!((d["avion"]["indicativo"].as_str(), d["puntos_total"].as_i64()), (Some("PRB123"), Some(3)));
    let ts: Vec<i64> = d["puntos"].as_array().unwrap().iter().map(|p| p["ts"].as_i64().unwrap()).collect();
    assert_eq!(ts, [T0 + 10, T0 + 30, T0 + 50]);
    assert_eq!(d["puntos"][2]["lat"], 19.49);
    assert!(get(a, "/api/avion/0D0666").json()["avion"]["indicativo"].is_null());
    // Solo direcciones de seis dígitos hex en mayúsculas; lo demás ni llega a la base.
    for mala in ["/api/avion/FFFFFF", "/api/avion/0d0123", "/api/avion/0D012", "/api/avion/0D01234", "/api/avion/%3Cimg%3E", "/api/avion/..%2F..%2Fdogma", "/api/avion/0D0123/x", "/api/avion/"] {
        assert_eq!(get(a, mala).codigo, 404, "{mala}");
    }
    // Sigue siendo de solo lectura.
    assert_eq!(pedir(a, "POST", "/api/aviones", &["Content-Length: 0"]).codigo, 405);
    assert_eq!(pedir(a, "DELETE", "/api/avion/0D0123", &[]).codigo, 405);
}

#[test]
fn la_pagina_trae_la_vista_de_aviones_y_la_pinta_sin_html() {
    let (s, ..) = servidor("aviones-pagina", None);
    let a = s.direccion();
    let html = get(a, "/").texto();
    assert!(html.contains("data-vista=\"aviones\">07 AVIONES") && html.contains("data-vista=\"ayuda\">08 AYUDA"), "la ayuda queda al final");
    let js = get(a, "/app.js").texto();
    assert!(js.contains("/api/aviones") && js.contains("vistaAviones") && js.contains("/api/avion/${icao}") && js.contains("trazaAvion"));
    assert!(js.contains("ayuda: ['08', 'AYUDA'"));
    // La dirección solo se usa en una ruta si son seis dígitos hex.
    assert!(js.contains("const ICAO = /^[0-9A-F]{6}$/;") && js.contains("ICAO.test(argumento || '')"));
    for prohibido in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function"] {
        assert!(!js.contains(prohibido), "app.js no debe usar {prohibido}");
    }
    assert!(get(a, "/app.css").texto().contains(".traza"));
}

#[test]
fn una_base_sin_las_tablas_de_aviones_lo_dice_sin_tumbar_el_estado() {
    let dir = carpeta("sin-aviones");
    let (base, capturas) = (dir.join("vieja.db"), dir.join("capturas"));
    drop(Registro::abrir(base.to_str().unwrap()).unwrap());
    Connection::open(&base).unwrap().execute_batch("DROP TABLE aeronaves; DROP TABLE aeronaves_puntos").unwrap();
    let s = web::servir(opciones(&dir, &base, &capturas, None)).unwrap();
    let estado = get(s.direccion(), "/api/estado").json();
    assert!(estado["base"]["contactos"].is_number() && estado["base"]["aeronaves"].is_null(), "{estado}");
    for ruta in ["/api/aviones", "/api/avion/0D0123"] {
        let r = get(s.direccion(), ruta);
        assert_eq!(r.codigo, 500, "{ruta}");
        assert!(r.json()["error"].as_str().unwrap().contains("corre dogma una vez"));
    }
    // Y una base recién creada, sin aviones todavía, contesta vacío.
    let (s, ..) = servidor("aviones-vacio", None);
    let v = get(s.direccion(), "/api/aviones").json();
    assert_eq!((v["todos"].as_i64(), v["filas"].as_array().unwrap().len()), (Some(0), 0));
}

/// `--sin-ficha`: fuera de loopback entra cualquiera por IP o por el nombre del equipo, pero un
/// nombre ajeno apuntado a esta dirección (DNS rebinding) sigue fuera, y sigue siendo solo lectura.
#[test]
fn abierta_sin_ficha_entra_por_ip_y_rechaza_nombres_ajenos() {
    let (dir, base, capturas) = base_de_ejemplo("abierta");
    let mut op = opciones(&dir, &base, &capturas, None);
    op.escucha = "0.0.0.0:0".parse().unwrap();
    assert!(web::servir(opciones_con(&dir, &base, &capturas, "0.0.0.0:0")).is_err(), "sin ficha y sin pedirlo no arranca fuera de loopback");
    op.abierta = true;
    let s = web::servir(op).unwrap();
    let a = std::net::SocketAddr::from(([127, 0, 0, 1], s.direccion().port()));
    assert_eq!(crudo(a, b"GET /api/contactos HTTP/1.1\r\nHost: 192.0.2.10:8737\r\n\r\n").codigo, 200);
    assert_eq!(crudo(a, b"GET /api/contactos HTTP/1.1\r\nHost: sitio.example\r\n\r\n").codigo, 403);
    assert_eq!(crudo(a, b"POST /api/contactos HTTP/1.1\r\nHost: 192.0.2.10\r\n\r\n").codigo, 405);
}

fn opciones_con(dir: &Path, base: &Path, capturas: &Path, escucha: &str) -> Opciones {
    let mut op = opciones(dir, base, capturas, None);
    op.escucha = escucha.parse().unwrap();
    op
}
