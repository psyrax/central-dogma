//! Oír las escuchas grabadas (SPEC-explorar-en-vivo.md, ampliación del 2026-12-02): el WAV por
//! `/api/v1/escucha/<archivo>/audio` (ficha de control) y por la página, `dogma --ctl-escucha` y
//! `dogma-remoto oir` con un «ssh» falso. Y la regla que no se negocia: lo que el análisis marca
//! privado (radio de dos vías) no sale como audio, solo metadatos. Las escuchas son sintéticas.

use dogma::escucha::sintetico;
use dogma::web::{self, api, Opciones, Servidor};
use num_complex::Complex32;
use serde_json::Value;
use std::f64::consts::TAU;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const FICHA: &str = "c0ffee00112233445566778899aabbccddeeff00112233445566778899aabbcc";
const PUBLICA: &str = "20270115T080000Z-442p6375";
const PRIVADA: &str = "20270115T081500Z-462p5625";

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("do-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("deck")).unwrap();
    d
}

/// Una escucha como las deja `deck escuchar`: SigMF `ci16_le` con sus metadatos.
fn escucha_en(dir: &Path, nombre: &str, muestras: &[Complex32], tasa: f64, hz: f64, plan: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let maximo = muestras.iter().map(|m| m.re.abs().max(m.im.abs())).fold(0f32, f32::max).max(1e-9);
    let escala = 32767.0 / maximo;
    let mut crudo = Vec::with_capacity(muestras.len() * 4);
    for m in muestras {
        crudo.extend_from_slice(&((m.re * escala).round() as i16).to_le_bytes());
        crudo.extend_from_slice(&((m.im * escala).round() as i16).to_le_bytes());
    }
    std::fs::write(dir.join(format!("{nombre}.sigmf-data")), crudo).unwrap();
    let meta = serde_json::json!({
        "global": { "core:datatype": "ci16_le", "core:sample_rate": tasa, "core:version": "1.0.0", "dogma:objetivo_hz": hz, "dogma:plan": plan, "dogma:transcribible": false, "dogma:ancha": false },
        "captures": [{ "core:sample_start": 0, "core:frequency": hz, "core:datetime": "2027-01-15T08:00:00Z" }],
        "annotations": [],
    });
    std::fs::write(dir.join(format!("{nombre}.sigmf-meta")), serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
    format!("{nombre}.sigmf-data")
}

/// No privada: una baliza en 70 cm (FM angosta, subtono y morse «PRUEBA DOGMA», sin voz).
fn baliza_70cm(dir: &Path) -> String {
    let (x, _) = sintetico::morse_fm(64e3, 180.0, 22.0, "PRUEBA DOGMA", 0.065, 800.0, 233.6, 7);
    escucha_en(dir, PUBLICA, &x, 64e3, 442.6375e6, "70cm")
}

/// Privada: voz en FM angosta con subtono de 100 Hz en FRS (radio de dos vías).
fn voz_frs(dir: &Path) -> String {
    let (tasa, semilla) = (64e3, 31);
    let mut x = sintetico::ruido(tasa, 6.0, semilla);
    let v = sintetico::voz(tasa, 4.0, semilla + 3);
    sintetico::sumar(&mut x, tasa, -800.0, 20.0, 1.0, 4.0, &mut |t| (1.0, 2800.0 * v[((t * tasa) as usize).min(v.len() - 1)] + 550.0 * (TAU * 100.0 * t).cos()));
    escucha_en(dir, PRIVADA, &x, tasa, 462.5625e6, "frs")
}

fn opciones(dir: &Path, config: Option<dogma::bandas::Config>) -> Opciones {
    Opciones {
        base: dir.join("no-hay.db"),
        capturas: dir.join("capturas"),
        escuchas: dir.join("escucha"),
        deck: dir.join("deck"),
        escucha: "127.0.0.1:0".parse().unwrap(),
        ficha: None,
        abierta: false,
        config,
        catalogo: Default::default(),
        socket: dir.join("d.sock"),
        max_conexiones: 16,
        datos_de_vuelos: None,
        mapa: None,
        ficha_control: Some(dir.join("ficha-control")),
        lanzador: None,
    }
}

fn servidor(dir: &Path, config: Option<dogma::bandas::Config>) -> Servidor {
    let f = dir.join("ficha-control");
    std::fs::write(&f, format!("{FICHA}\n")).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
    web::servir(opciones(dir, config)).unwrap()
}

struct Resp {
    codigo: u16,
    cabeceras: String,
    cuerpo: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.cuerpo).unwrap_or_else(|e| panic!("no es JSON ({e}): {}", String::from_utf8_lossy(&self.cuerpo)))
    }
    fn cabecera(&self, nombre: &str) -> Option<String> {
        self.cabeceras.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(nombre)).map(|(_, v)| v.trim().to_string())
    }
}

fn get(a: SocketAddr, ruta: &str, ficha: Option<&str>) -> Resp {
    let mut p = format!("GET {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n", a.port());
    if let Some(f) = ficha {
        p.push_str(&format!("Authorization: Bearer {f}\r\n"));
    }
    p.push_str("\r\n");
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    c.write_all(p.as_bytes()).unwrap();
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").expect("respuesta sin cabeceras");
    let cabeceras = String::from_utf8_lossy(&todo[..corte]).into_owned();
    let codigo = cabeceras.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap();
    Resp { codigo, cabeceras, cuerpo: todo[corte + 4..].to_vec() }
}

/// Un WAV de verdad: RIFF/WAVE, mono, 48 kHz, 16 bits, con algo de sonido.
fn es_wav_con_sonido(cuerpo: &[u8], segundos_min: f64) {
    assert!(cuerpo.len() > 44 && &cuerpo[..4] == b"RIFF" && &cuerpo[8..12] == b"WAVE", "no es WAV");
    let canales = u16::from_le_bytes([cuerpo[22], cuerpo[23]]);
    let tasa = u32::from_le_bytes([cuerpo[24], cuerpo[25], cuerpo[26], cuerpo[27]]);
    assert_eq!((canales, tasa), (1, 48_000));
    let pcm: Vec<i16> = cuerpo[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    assert!(pcm.len() as f64 / 48_000.0 >= segundos_min, "dura {} s", pcm.len() as f64 / 48_000.0);
    let rms = (pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
    assert!(rms > 300.0, "casi mudo: rms {rms}");
}

#[test]
fn la_publica_y_la_privada_se_oyen_por_la_api() {
    let dir = carpeta("api");
    let escuchas = dir.join("escucha");
    let publica = baliza_70cm(&escuchas);
    let privada = voz_frs(&escuchas);
    let s = servidor(&dir, None);
    let a = s.direccion();

    // El listado dice qué ruta pedir y si el plan está en la lista (de fábrica, todos).
    let l = get(a, "/api/v1/escuchas", Some(FICHA)).json();
    let filas = l["filas"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{l}");
    assert!(filas.iter().all(|f| f["plan_audible"] == true && f["audio"].as_str().unwrap().ends_with("/audio")), "{l}");

    // No privada (baliza en 70 cm): WAV de 48 kHz, con su modo.
    let r = get(a, &format!("/api/v1/escucha/{publica}/audio"), Some(FICHA));
    assert_eq!(r.codigo, 200, "{}", String::from_utf8_lossy(&r.cuerpo));
    assert_eq!(r.cabecera("content-type").as_deref(), Some("audio/wav"));
    assert_eq!(r.cabecera("x-dogma-modo").as_deref(), Some("nfm"));
    es_wav_con_sonido(&r.cuerpo, 10.0);
    // Y su análisis lo dice.
    let an = get(a, &format!("/api/v1/analisis/escucha/{publica}"), Some(FICHA)).json();
    assert_eq!((an["audio"]["permitido"].as_bool(), an["analisis"]["privada"].as_bool()), (Some(true), Some(false)), "{an}");

    // Privada (voz FM con subtono en FRS): de fábrica se oye (decisión del usuario, 2026-12-02, `[explorar]
    // oir_privadas = true`), y el análisis la marca como privada para que la app y la web pongan la etiqueta.
    let r = get(a, &format!("/api/v1/escucha/{privada}/audio"), Some(FICHA));
    assert_eq!(r.codigo, 200, "{}", String::from_utf8_lossy(&r.cuerpo));
    es_wav_con_sonido(&r.cuerpo, 2.0);
    let an = get(a, &format!("/api/v1/analisis/escucha/{privada}"), Some(FICHA)).json();
    assert_eq!((an["audio"]["permitido"].as_bool(), an["audio"]["privada"].as_bool(), an["analisis"]["privada"].as_bool()), (Some(true), Some(true), Some(true)), "{an}");

    // La página (su propia puerta de lectura) aplica la misma regla.
    let r = get(a, &format!("/escucha/{publica}/audio.wav"), None);
    assert_eq!(r.codigo, 200);
    es_wav_con_sonido(&r.cuerpo, 10.0);
    assert_eq!(get(a, &format!("/escucha/{privada}/audio.wav"), None).codigo, 200);

    // Sin ficha de control, o con otra: 401.
    assert_eq!(get(a, &format!("/api/v1/escucha/{publica}/audio"), None).codigo, 401);
    assert_eq!(get(a, &format!("/api/v1/escucha/{publica}/audio"), Some(&"0".repeat(64))).codigo, 401);

    // Nombres que no son del listado: 404, sin tocar el disco de afuera.
    std::fs::write(dir.join("secreto.sigmf-data"), b"SECRETO-SECRETO-").unwrap();
    std::fs::write(dir.join("secreto.sigmf-meta"), b"{}").unwrap();
    std::os::unix::fs::symlink(dir.join("secreto.sigmf-data"), escuchas.join("enlace.sigmf-data")).unwrap();
    for malo in ["no-existe.sigmf-data", "..", "..%2fsecreto.sigmf-data", "%2e%2e", "enlace.sigmf-data", ".oculta.sigmf-data", "x.sigmf-meta"] {
        for ruta in [format!("/api/v1/escucha/{malo}/audio"), format!("/escucha/{malo}/audio.wav")] {
            let r = get(a, &ruta, Some(FICHA));
            assert_eq!(r.codigo, 404, "{ruta}: {}", String::from_utf8_lossy(&r.cuerpo));
        }
    }
    assert_eq!(get(a, "/api/v1/escucha/../../secreto.sigmf-data/audio", Some(FICHA)).codigo, 404);

    // El índice la anuncia.
    assert!(get(a, "/api/v1/", Some(FICHA)).json().to_string().contains("/api/v1/escucha/<archivo>/audio"));
}

#[test]
fn con_oir_privadas_apagado_la_privada_da_403() {
    let dir = carpeta("sin-privadas");
    let privada = voz_frs(&dir.join("escucha"));
    let mut cfg = dogma::bandas::Config::leer(Path::new(env!("CARGO_MANIFEST_DIR")).join("bandas.toml").as_path()).unwrap();
    assert!(cfg.explorar.oir_privadas, "de fábrica sí (decisión del usuario)");
    cfg.explorar.oir_privadas = false;
    let s = servidor(&dir, Some(cfg));
    let a = s.direccion();
    let r = get(a, &format!("/api/v1/escucha/{privada}/audio"), Some(FICHA));
    assert_eq!(r.codigo, 403);
    let error = r.json()["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("comunicación privada: solo metadatos") && error.contains("dos vías") && error.contains("oir_privadas"), "{error}");
    assert!(!String::from_utf8_lossy(&r.cuerpo).contains("RIFF"));
    assert_eq!(get(a, &format!("/escucha/{privada}/audio.wav"), None).codigo, 403);
}

#[test]
fn con_la_lista_acotada_el_plan_fuera_da_403() {
    let dir = carpeta("lista");
    let publica = baliza_70cm(&dir.join("escucha"));
    let mut cfg = dogma::bandas::Config::leer(Path::new(env!("CARGO_MANIFEST_DIR")).join("bandas.toml").as_path()).unwrap();
    assert_eq!(cfg.explorar.escuchar, vec!["*".to_string()], "de fábrica, todas las bandas");
    cfg.explorar.escuchar = vec!["fm".into(), "aerea".into()];
    let s = servidor(&dir, Some(cfg));
    let a = s.direccion();
    let r = get(a, &format!("/api/v1/escucha/{publica}/audio"), Some(FICHA));
    assert_eq!(r.codigo, 403);
    let error = r.json()["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("comunicación privada: solo metadatos") && error.contains("«70cm» no está en [explorar] escuchar"), "{error}");
    assert_eq!(get(a, "/api/v1/escuchas", Some(FICHA)).json()["filas"][0]["plan_audible"], false);
}

#[test]
fn el_mcp_no_entrega_audio() {
    let dir = carpeta("mcp");
    let publica = baliza_70cm(&dir.join("escucha"));
    let local = api::Local::nueva(opciones(&dir, None)).unwrap();
    let (codigo, v) = local.pedir("GET", &format!("/api/v1/escucha/{publica}/audio"), None);
    // `Local` ya corta toda ruta de audio antes de despacharla (400); la ruta misma, además,
    // niega a quien llega por `Local` (403). Lo que importa: ni un byte de WAV.
    assert!(codigo == 400 || codigo == 403, "{codigo}: {v}");
    assert_eq!(v["ok"], false, "{v}");
    assert!(!v.to_string().contains("RIFF"));
    // Y ninguna herramienta del MCP habla de audio de escuchas.
    let fuente = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp.rs")).unwrap();
    assert!(!fuente.contains("/audio"), "el MCP no debe tener una ruta de audio");
}

/// Un «ssh» que ignora el host y corre la línea aquí.
fn ssh_falso(dir: &Path) -> PathBuf {
    let r = dir.join("ssh-falso");
    std::fs::write(&r, "#!/bin/sh\nshift\nexec /bin/sh -c \"$*\"\n").unwrap();
    std::fs::set_permissions(&r, std::fs::Permissions::from_mode(0o755)).unwrap();
    r
}

#[test]
fn dogma_ctl_escucha_y_dogma_remoto_oir() {
    let dir = carpeta("remoto");
    let escuchas = dir.join("escucha");
    let publica = baliza_70cm(&escuchas);
    let privada = voz_frs(&escuchas);
    let ctl = |nombre: &str| Command::new(env!("CARGO_BIN_EXE_dogma")).arg("--ctl-escucha").arg(nombre).env("DOGMA_ESCUCHAS", &escuchas).output().unwrap();

    // `dogma --ctl-escucha`: PCM S16LE de 48 kHz por stdout y la cabecera por stderr.
    let o = ctl(&publica);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let cabecera: Value = serde_json::from_str(String::from_utf8_lossy(&o.stderr).lines().next().unwrap()).unwrap();
    assert_eq!((cabecera["tasa"].as_u64(), cabecera["formato"].as_str()), (Some(48_000), Some("pcm")));
    assert!(o.stdout.len() as f64 / 2.0 / 48_000.0 > 10.0);
    // La privada también se oye (de fábrica, `oir_privadas = true`).
    let o = ctl(&privada);
    assert!(o.status.success() && !o.stdout.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
    // Un nombre fuera del listado.
    let o = ctl("../x.sigmf-data");
    assert!(!o.status.success() && o.stdout.is_empty());

    // `dogma-remoto oir` por el «ssh» falso, midiendo en vez de sonar.
    let remoto = |nombre: &str| {
        Command::new(env!("CARGO_BIN_EXE_dogma-remoto"))
            .arg("--ssh")
            .arg(ssh_falso(&dir))
            .arg("--deck-bin")
            .arg(env!("CARGO_BIN_EXE_dogma"))
            .arg("--sin-sonido")
            .args(["deck-de-prueba", "oir", nombre])
            .env("DOGMA_ESCUCHAS", &escuchas)
            .output()
            .unwrap()
    };
    let o = remoto(&publica);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.contains("fin de la escucha") && err.contains("FM ANGOSTA"), "{err}");
    let o = remoto(&privada);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "{err}");
    let o = remoto("../../etc/passwd");
    assert!(!o.status.success());
}
