//! La API `/api/v1/` de `dogma-web` y el servidor MCP (SPEC-api-mcp.md), de punta a punta contra
//! un `dogma --sintetico --sin-pantalla` de verdad: el control detrás de su ficha, el flujo de
//! estado por SSE, el audio en vivo con el tono del emisor sintético, las exploraciones con el
//! Claude falso y `dogma-mcp` por stdio y a través de un «ssh» falso. Nada sale de la máquina.

use dogma::web::{self, api, Opciones, Servidor};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const FICHA: &str = "c0ffee00112233445566778899aabbccddeeff00112233445566778899aabbcc";
const OTRA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn carpeta(nombre: &str) -> PathBuf {
    // Corta: la ruta de un socket Unix tiene tope (~100 bytes en macOS).
    let d = std::env::temp_dir().join(format!("da-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("deck")).unwrap();
    d
}

fn escribir_ficha(ruta: &Path, ficha: &str, modo: u32) {
    std::fs::write(ruta, format!("{ficha}\n")).unwrap();
    std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(modo)).unwrap();
}

/// Un dogma sintético sin pantalla (un emisor FM en 96.1 MHz con tono de 1 kHz). Se mata al soltarlo.
struct Deck(Child);

impl Deck {
    fn abrir(dir: &Path) -> Deck {
        let hijo = Command::new(env!("CARGO_BIN_EXE_dogma"))
            .args(["--sintetico", "96.1:40:30000", "--sin-registro", "--sin-pantalla", "--sin-sondas", "--sin-turnos", "--plan", "fm", "--vueltas", "0"])
            .arg("--ajustes")
            .arg(dir.join("ajustes.toml"))
            .arg("--memorias")
            .arg(dir.join("memorias.toml"))
            .env("DOGMA_SOCKET", dir.join("d.sock"))
            // Las escuchas a pedido, en la carpeta de la prueba (nunca en la de la casa).
            .env("DOGMA_ESCUCHAS", dir.join("escucha"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deck = Deck(hijo);
        esperar(Duration::from_secs(20), "dogma abre su control", || dogma::control::pedir(&dir.join("d.sock"), "estado").is_ok());
        deck
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn esperar(tope: Duration, que: &str, mut listo: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !listo() {
        assert!(t0.elapsed() < tope, "no pasó a tiempo: {que}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn opciones(dir: &Path) -> Opciones {
    Opciones {
        base: dir.join("no-hay.db"),
        capturas: dir.join("capturas"),
        escuchas: dir.join("escucha"),
        deck: dir.join("deck"),
        escucha: "127.0.0.1:0".parse().unwrap(),
        ficha: None,
        abierta: false,
        config: None,
        catalogo: dogma::catalogo::Catalogo::de_texto("[[grupo]]\nnombre = \"prueba\"\n[[grupo.senal]]\nmhz = 96.1\nnombre = \"Estación de ejemplo\"\nmodulacion = \"wfm\"\nancho_khz = 200\n").unwrap(),
        socket: dir.join("d.sock"),
        max_conexiones: 16,
        datos_de_vuelos: None,
        mapa: None,
        ficha_control: Some(dir.join("ficha-control")),
        lanzador: None,
    }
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

fn crudo(a: SocketAddr, peticion: &[u8]) -> Resp {
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
    let _ = c.write_all(peticion);
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| panic!("respuesta sin cabeceras: {:?}", String::from_utf8_lossy(&todo)));
    let cabeceras = String::from_utf8_lossy(&todo[..corte]).into_owned();
    let codigo = cabeceras.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap();
    Resp { codigo, cabeceras, cuerpo: todo[corte + 4..].to_vec() }
}

/// Una petición con cuerpo JSON y, si se da, la ficha en `Authorization: Bearer`.
fn pedir(a: SocketAddr, metodo: &str, ruta: &str, ficha: Option<&str>, cuerpo: &str) -> Resp {
    let mut p = format!("{metodo} {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", a.port(), cuerpo.len());
    if let Some(f) = ficha {
        p.push_str(&format!("Authorization: Bearer {f}\r\n"));
    }
    p.push_str("\r\n");
    p.push_str(cuerpo);
    crudo(a, p.as_bytes())
}

fn post(a: SocketAddr, ruta: &str, cuerpo: &str) -> Resp {
    pedir(a, "POST", ruta, Some(FICHA), cuerpo)
}

fn servidor(dir: &Path) -> Servidor {
    web::servir(opciones(dir)).unwrap()
}

// ------------------------------------------------------------------- traducción

#[test]
fn cada_ruta_de_control_arma_la_orden_de_siempre() {
    let casos = [
        ("fijar", json!({ "mhz": 98.5 }), "fijar 98.5"),
        ("barrer", json!({}), "barrer"),
        ("sintonizar", json!({}), "sintonizar"),
        ("sintonizar", json!({ "mhz": 96.1 }), "sintonizar 96.1"),
        ("dial", json!({ "accion": "mover", "valor": -10 }), "dial mover -10"),
        ("dial", json!({ "accion": "paso", "valor": "mas" }), "dial paso mas"),
        ("dial", json!({ "accion": "modo", "valor": "NFM" }), "dial modo nfm"),
        ("dial", json!({ "accion": "silenciador", "valor": 12 }), "dial silenciador 12"),
        ("memoria", json!({ "accion": "guardar" }), "memoria guardar"),
        ("solo", json!({ "seleccion": ["aviones", "fm"] }), "solo aviones fm"),
        ("solo", json!({ "seleccion": "restaurar" }), "solo restaurar"),
        ("seguir", json!({ "valor": true }), "seguir si"),
        ("seguir", json!({ "valor": "restaurar" }), "seguir restaurar"),
        ("audio", json!({ "activo": false }), "audio no"),
        ("volumen", json!({ "valor": 7 }), "volumen 7"),
        ("escuchar", json!({ "mhz": 446.1, "segundos": 20, "ancha": true }), "escuchar 446.1 20 ancha"),
        ("alerta", json!({}), "alerta ahora"),
    ];
    for (ruta, cuerpo, orden) in casos {
        assert_eq!(api::orden_de(ruta, &cuerpo).unwrap(), orden, "{ruta} {cuerpo}");
    }
    // Lo que no es del tipo o trae de más no llega al control: ni espacios ni saltos de línea.
    for (ruta, cuerpo) in [
        ("fijar", json!({ "mhz": "98.5; barrer" })),
        ("fijar", json!({})),
        ("fijar", json!({ "mhz": 98.5, "otra": 1 })),
        ("barrer", json!({ "x": 1 })),
        ("dial", json!({ "accion": "mover", "valor": "1\nbarrer" })),
        ("dial", json!({ "accion": "reiniciar", "valor": 1 })),
        ("solo", json!({ "seleccion": ["fm aire"] })),
        ("solo", json!({ "seleccion": [] })),
        ("audio", json!({ "activo": "si" })),
        ("seguir", json!({ "valor": "si no" })),
        ("escuchar", json!({ "mhz": 446.1, "ancha": "si" })),
        ("alerta", json!({ "mhz": 162.4 })),
        ("fijar", json!([98.5])),
    ] {
        assert!(api::orden_de(ruta, &cuerpo).is_err(), "{ruta} {cuerpo} debió rechazarse");
    }
    assert_eq!(api::orden_de("reiniciar", &json!({})), Err(String::new()), "una ruta que no existe no es una orden");
}

// ------------------------------------------------------------------- la puerta del control

#[test]
fn la_puerta_del_control_sin_ficha_ficha_mala_apagado_host_y_cuerpo() {
    let dir = carpeta("puerta");
    let _deck = Deck::abrir(&dir);
    let s = servidor(&dir);
    let a = s.direccion();
    let fijada = || dogma::control::pedir(&dir.join("d.sock"), "estado").map(|t| serde_json::from_str::<Value>(&t).unwrap()["senal_fija"].clone()).unwrap();

    // Sin archivo de ficha: control apagado, diga lo que diga la petición. Nada se movió.
    let r = post(a, "/api/v1/fijar", r#"{"mhz": 98.5}"#);
    assert_eq!(r.codigo, 503, "{}", String::from_utf8_lossy(&r.cuerpo));
    assert!(r.json()["error"].as_str().unwrap().contains("dogma-web --renovar-ficha-control"));
    // Con la ficha legible por otros: también apagado, diciendo por qué.
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o644);
    let r = post(a, "/api/v1/fijar", r#"{"mhz": 98.5}"#);
    assert_eq!(r.codigo, 503);
    assert!(r.json()["error"].as_str().unwrap().contains("chmod 600"));
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);

    // Cada ruta de control: sin ficha y con una ficha mala, 401 y nada se toca.
    let rutas = ["fijar", "barrer", "sintonizar", "dial", "memoria", "solo", "seguir", "audio", "volumen", "escuchar", "alerta", "exploracion", "exploracion/parar"];
    for ruta in rutas {
        for ficha in [None, Some(OTRA), Some("corta")] {
            let r = pedir(a, "POST", &format!("/api/v1/{ruta}"), ficha, r#"{"mhz": 98.5}"#);
            assert_eq!(r.codigo, 401, "{ruta} {ficha:?}");
            assert!(r.cabecera("www-authenticate").unwrap().starts_with("Bearer"));
        }
    }
    assert_eq!(pedir(a, "DELETE", "/api/v1/exploracion", None, "").codigo, 401);
    // La galleta de la página no abre el control.
    let r = crudo(a, format!("POST /api/v1/fijar HTTP/1.1\r\nHost: 127.0.0.1\r\nCookie: dogma_ficha={FICHA}\r\nContent-Length: 13\r\n\r\n{{\"mhz\": 98.5}}").as_bytes());
    assert_eq!(r.codigo, 401);
    assert!(fijada().is_null(), "nada de lo anterior fijó el receptor");

    // Host ajeno (DNS rebinding) y petición de navegador: 403 aunque traiga la ficha buena.
    let ajeno = format!("POST /api/v1/fijar HTTP/1.1\r\nHost: sitio.example\r\nAuthorization: Bearer {FICHA}\r\nContent-Length: 13\r\n\r\n{{\"mhz\": 98.5}}");
    assert_eq!(crudo(a, ajeno.as_bytes()).codigo, 403);
    let navegador = format!("POST /api/v1/fijar HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1\r\nAuthorization: Bearer {FICHA}\r\nContent-Length: 13\r\n\r\n{{\"mhz\": 98.5}}");
    assert_eq!(crudo(a, navegador.as_bytes()).codigo, 403);
    // Cuerpo enorme: 413 sin leerlo; por pedazos: 411.
    let enorme = format!("POST /api/v1/fijar HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {FICHA}\r\nContent-Length: 10000000\r\n\r\n{{");
    assert_eq!(crudo(a, enorme.as_bytes()).codigo, 413);
    let pedazos = format!("POST /api/v1/fijar HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {FICHA}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhola\r\n0\r\n\r\n");
    assert_eq!(crudo(a, pedazos.as_bytes()).codigo, 411);
    assert!(fijada().is_null());

    // Con la ficha: la orden llega y dogma la cumple.
    let r = post(a, "/api/v1/fijar", r#"{"mhz": 96.1}"#);
    assert_eq!(r.codigo, 200, "{}", String::from_utf8_lossy(&r.cuerpo));
    assert_eq!(r.json()["fijada_mhz"], 96.1);
    assert_eq!(fijada()["mhz"], 96.1);
    // Orden inválida: 400 con el error del control (fuera de rango) o de tipo (antes de llegar).
    let r = post(a, "/api/v1/fijar", r#"{"mhz": 5000}"#);
    assert_eq!(r.codigo, 400);
    assert!(r.json()["error"].as_str().unwrap().contains("fuera de lo que sintoniza"), "{}", r.json());
    assert_eq!(post(a, "/api/v1/fijar", r#"{"mhz": "noventa"}"#).codigo, 400);
    assert_eq!(post(a, "/api/v1/fijar", "no es json").codigo, 400);
    let r = post(a, "/api/v1/dial", r#"{"accion": "mover", "valor": 3}"#);
    assert_eq!(r.codigo, 400, "el dial sin sintonizador abierto lo rechaza dogma");
    assert!(r.json()["error"].as_str().unwrap().contains("sintonizar"));
    assert_eq!(post(a, "/api/v1/reiniciar", "{}").codigo, 404);
    // El resto de las órdenes, por su ruta.
    assert_eq!(post(a, "/api/v1/sintonizar", r#"{"mhz": 96.1}"#).codigo, 200);
    let r = post(a, "/api/v1/dial", r#"{"accion": "paso", "valor": "mas"}"#);
    assert_eq!(r.codigo, 200, "{}", r.json());
    assert_eq!(post(a, "/api/v1/volumen", r#"{"valor": 4}"#).json()["volumen"], 4);
    assert_eq!(post(a, "/api/v1/seguir", r#"{"valor": false}"#).json()["seguir"], false);
    assert_eq!(post(a, "/api/v1/solo", r#"{"seleccion": ["fm"]}"#).codigo, 200);
    assert_eq!(post(a, "/api/v1/solo", r#"{"seleccion": ["no-existe"]}"#).codigo, 400);
    assert_eq!(post(a, "/api/v1/barrer", "").json()["barriendo"], true);
    assert!(fijada().is_null(), "barrer soltó la señal");
    // La lectura sigue abierta (en loopback), y la ficha de control también vale para leer.
    assert_eq!(pedir(a, "GET", "/api/v1/estado", None, "").json()["corriendo"], true);
    assert_eq!(pedir(a, "GET", "/api/v1/estado", Some(FICHA), "").codigo, 200);
    // Renovar la ficha vale al instante: la vieja deja de servir sin reiniciar.
    escribir_ficha(&dir.join("ficha-control"), OTRA.replace('0', "1").as_str(), 0o600);
    assert_eq!(post(a, "/api/v1/barrer", "").codigo, 401);
}

#[test]
fn con_dogma_apagado_el_control_da_503_y_la_lectura_sigue() {
    let dir = carpeta("apagado");
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
    let s = servidor(&dir);
    let a = s.direccion();
    let r = post(a, "/api/v1/fijar", r#"{"mhz": 98.5}"#);
    assert_eq!(r.codigo, 503);
    let error = r.json()["error"].as_str().unwrap().to_string();
    assert!(error.contains("dogma no está corriendo") && error.contains("Ábrelo"), "{error}");
    assert_eq!(r.cabecera("retry-after").as_deref(), Some("2"));
    assert_eq!(pedir(a, "GET", "/api/v1/estado/flujo", None, "").codigo, 503);
    assert_eq!(pedir(a, "GET", "/api/v1/audio", Some(FICHA), "").codigo, 503);
    let e = pedir(a, "GET", "/api/v1/estado", None, "").json();
    assert_eq!(e["corriendo"], false);
    let i = pedir(a, "GET", "/api/v1/", None, "").json();
    assert_eq!(i["control"], "encendido");
    assert!(i["rutas"].as_array().unwrap().iter().any(|r| r["ruta"] == "/api/v1/fijar" && r["metodo"] == "POST" && r["ficha"] == "control"));
    assert_eq!(pedir(a, "GET", "/api/v1/fuentes", None, "").json()["grupos"][0]["senales"][0]["mhz"], 96.1);
    // Las rutas viejas siguen siendo de solo lectura.
    assert_eq!(post(a, "/api/estado", "{}").codigo, 405);
    // Exploración sin lanzador: 503 (después de la ficha).
    assert_eq!(post(a, "/api/v1/exploracion", r#"{"minutos": 5}"#).codigo, 503);
}

// ------------------------------------------------------------------- flujos

#[test]
fn el_flujo_sse_recibe_los_cambios() {
    let dir = carpeta("sse");
    let _deck = Deck::abrir(&dir);
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
    let s = servidor(&dir);
    let a = s.direccion();
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(c, "GET /api/v1/estado/flujo HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut lector = BufReader::new(c);
    let mut linea = String::new();
    lector.read_line(&mut linea).unwrap();
    assert!(linea.starts_with("HTTP/1.1 200"), "{linea}");
    let mut tipo = String::new();
    loop {
        linea.clear();
        lector.read_line(&mut linea).unwrap();
        if linea == "\r\n" {
            break;
        }
        if linea.to_lowercase().starts_with("content-type:") {
            tipo = linea.clone();
        }
    }
    assert!(tipo.contains("text/event-stream"), "{tipo}");
    let mut siguiente = || -> Value {
        loop {
            linea.clear();
            assert!(lector.read_line(&mut linea).unwrap() > 0, "se cortó el flujo");
            if let Some(d) = linea.trim_end().strip_prefix("data: ") {
                return serde_json::from_str(d).unwrap();
            }
        }
    };
    let primero = siguiente();
    assert_eq!(primero["ok"], true);
    assert!(primero["senal_fija"].is_null());
    // Un tercero no cabe (tope de 2 por la API).
    let otro = std::thread::spawn(move || {
        let mut c2 = TcpStream::connect(a).unwrap();
        write!(c2, "GET /api/v1/estado/flujo HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        c2
    });
    let _c2 = otro.join().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pedir(a, "GET", "/api/v1/estado/flujo", None, "").codigo, 503, "el tercero da ocupado");
    // Un cambio por la API llega por el flujo.
    assert_eq!(post(a, "/api/v1/fijar", r#"{"mhz": 96.1}"#).codigo, 200);
    let t0 = Instant::now();
    loop {
        let v = siguiente();
        if v["senal_fija"]["mhz"] == 96.1 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "el cambio no llegó por el flujo");
    }
}

/// Un flujo de audio abierto: lee las cabeceras y después los pedazos chunked, uno a uno.
struct Escucha {
    lector: BufReader<TcpStream>,
    cabeceras: String,
}

impl Escucha {
    fn abrir(a: SocketAddr, consulta: &str) -> (Escucha, Instant) {
        let mut c = TcpStream::connect(a).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let t0 = Instant::now();
        write!(c, "GET /api/v1/audio?{consulta} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {FICHA}\r\n\r\n").unwrap();
        let mut lector = BufReader::new(c);
        let mut cabeceras = String::new();
        loop {
            let mut l = String::new();
            assert!(lector.read_line(&mut l).unwrap() > 0, "se cortó en las cabeceras: {cabeceras}");
            if l == "\r\n" {
                break;
            }
            cabeceras.push_str(&l);
        }
        (Escucha { lector, cabeceras }, t0)
    }

    /// El siguiente pedazo (vacío = el último).
    fn pedazo(&mut self) -> Vec<u8> {
        let mut l = String::new();
        self.lector.read_line(&mut l).unwrap();
        let n = usize::from_str_radix(l.trim(), 16).unwrap_or_else(|_| panic!("no es un largo chunked: {l:?}"));
        let mut d = vec![0u8; n + 2];
        self.lector.read_exact(&mut d).unwrap();
        assert_eq!(&d[n..], b"\r\n");
        d.truncate(n);
        d
    }
}

// ------------------------------------------------------------------- sistema y GPS

/// Un dogma sintético con una sonda de GPS de mentira: imprime una vez unas tramas NMEA (con su
/// suma bien armada, más una con la suma mal) y se queda leyendo la entrada estándar, para
/// terminar cuando dogma la cierre, como una sonda de verdad.
fn deck_con_gps(dir: &Path) -> Deck {
    use dogma::sondas::trama_nmea;
    let tramas = [
        trama_nmea("GNTXT,01,01,02,MOD=NEO-M8N-0"),
        trama_nmea("GNTXT,01,01,02,FWVER=SPG 3.01"),
        "$GPGSV,1,1,01,02,71,041,4*00".to_string(),
        trama_nmea("GPGSV,2,1,05,02,71,041,47,05,54,112,44,12,33,203,41,13,12,288,30"),
        trama_nmea("GPGSV,2,2,05,29,03,012,"),
        trama_nmea("GLGSV,1,1,01,65,58,300,40"),
        trama_nmea("GNGSA,A,3,02,05,12,,,,,,,,,,1.62,0.94,1.32,1"),
        trama_nmea("GNGSA,A,3,65,,,,,,,,,,,,1.62,0.94,1.32,2"),
        trama_nmea("GNGGA,173754.00,1925.9558,N,09907.9912,W,1,04,0.94,2241.3,M,-7.2,M,,"),
        trama_nmea("GNRMC,173754.00,A,1925.9558,N,09907.9912,W,0.02,,011226,,,A,V"),
    ];
    std::fs::write(dir.join("gps.nmea"), tramas.join("\n") + "\n").unwrap();
    let base = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("bandas.toml")).unwrap();
    let corte = base.find("[[sonda]]").unwrap_or(base.len());
    let sonda = format!(
        "[[sonda]]\nnombre = \"gps\"\ntitulo = \"GPS de prueba\"\nprotocolo = \"gps\"\nformato = \"nmea\"\ncomando = \"cat '{}'; exec cat > /dev/null\"\n",
        dir.join("gps.nmea").display()
    );
    std::fs::write(dir.join("bandas.toml"), format!("{}{sonda}", &base[..corte])).unwrap();
    let hijo = Command::new(env!("CARGO_BIN_EXE_dogma"))
        .args(["--sintetico", "96.1:40:30000", "--sin-registro", "--sin-pantalla", "--sondas", "--sin-turnos", "--plan", "fm", "--vueltas", "0"])
        .arg("--bandas")
        .arg(dir.join("bandas.toml"))
        .arg("--ajustes")
        .arg(dir.join("ajustes.toml"))
        .arg("--memorias")
        .arg(dir.join("memorias.toml"))
        .env("DOGMA_SOCKET", dir.join("d.sock"))
        .env("DOGMA_ESCUCHAS", dir.join("escucha"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deck = Deck(hijo);
    esperar(Duration::from_secs(20), "dogma abre su control", || dogma::control::pedir(&dir.join("d.sock"), "estado").is_ok());
    deck
}

#[test]
fn el_sistema_y_el_gps_por_la_api() {
    let dir = carpeta("gps");
    // Sin dogma: el sistema da el equipo igual (lo lee esta web) y dice por qué falta lo demás;
    // el GPS es un 503 con qué hacer.
    {
        let s = servidor(&dir);
        let a = s.direccion();
        let v = pedir(a, "GET", "/api/v1/sistema", None, "").json();
        assert_eq!(v["corriendo"], false, "{v}");
        assert!(v["escaner"].is_null());
        assert!(v["error_escaner"].as_str().unwrap().contains("dogma no está corriendo"), "{v}");
        assert!(v["equipo"].get("disco_libre_gb").is_some() && v["equipo"].get("hay_ventilador").is_some(), "{v}");
        let r = pedir(a, "GET", "/api/v1/gps", None, "");
        assert_eq!(r.codigo, 503);
        assert!(r.json()["error"].as_str().unwrap().contains("dogma no está corriendo"));
        // Son de lectura: un POST no existe como orden.
        escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
        assert_eq!(post(a, "/api/v1/gps", "{}").codigo, 404);
        assert_eq!(post(a, "/api/v1/sistema", "{}").codigo, 404);
        let i = pedir(a, "GET", "/api/v1/", None, "").json();
        for ruta in ["/api/v1/sistema", "/api/v1/gps"] {
            assert!(i["rutas"].as_array().unwrap().iter().any(|r| r["ruta"] == ruta && r["metodo"] == "GET"), "{ruta} en el índice");
        }
    }

    let _deck = deck_con_gps(&dir);
    // Con la puerta de lectura cerrada (ficha de lectura), sin ficha no se ve nada.
    let mut op = opciones(&dir);
    op.ficha = Some(OTRA.replace('0', "2"));
    let s = web::servir(op).unwrap();
    let a = s.direccion();
    assert_eq!(pedir(a, "GET", "/api/v1/gps", None, "").codigo, 401);
    assert_eq!(pedir(a, "GET", "/api/v1/sistema", None, "").codigo, 401);
    // La de control también abre la lectura.
    let leer = |ruta: &str| {
        let r = pedir(a, "GET", ruta, Some(FICHA), "");
        assert_eq!(r.codigo, 200, "{ruta}: {}", String::from_utf8_lossy(&r.cuerpo));
        r.json()
    };
    let mut g = Value::Null;
    esperar(Duration::from_secs(10), "el GPS de prueba da su fix", || {
        g = leer("/api/v1/gps");
        !g["fix"].is_null() && g["satelites"].as_array().is_some_and(|l| l.len() == 6)
    });
    assert_eq!(g["hay_sondas"], true);
    assert_eq!(g["sonda"]["nombre"], "gps");
    assert!((g["fix"]["lat"].as_f64().unwrap() - 19.432597).abs() < 1e-4, "{g}");
    assert_eq!(g["fix"]["alt_m"], 2241.3);
    assert_eq!(g["fix"]["satelites"], 4);
    assert_eq!(g["tipo_fix"], "3D");
    assert_eq!(g["en_uso"], 4);
    assert_eq!(g["a_la_vista"], 6);
    assert_eq!(g["modelo"], "NEO-M8N-0");
    assert_eq!(g["firmware"], "SPG 3.01");
    assert_eq!(g["errores_de_suma"], 1, "la trama con la suma mal se cuenta y no cambia nada");
    assert_eq!(g["pps"], "sin dispositivo");
    assert_eq!(g["fecha"], "2026-12-01");
    assert_eq!(g["hora_utc"], "17:37:54");
    let sats = g["satelites"].as_array().unwrap();
    let s02 = sats.iter().find(|s| s["constelacion"] == "GPS" && s["numero"] == 2).unwrap();
    assert_eq!((s02["elevacion"].clone(), s02["azimut"].clone(), s02["senal_db"].clone(), s02["en_uso"].clone()), (json!(71), json!(41), json!(47), json!(true)));
    let s29 = sats.iter().find(|s| s["numero"] == 29).unwrap();
    assert!(s29["senal_db"].is_null() && s29["en_uso"] == false);
    let glo = g["por_constelacion"].as_array().unwrap().iter().find(|k| k["constelacion"] == "GLO").unwrap().clone();
    assert_eq!((glo["a_la_vista"].clone(), glo["en_uso"].clone()), (json!(1), json!(1)));
    let crudas = g["crudas"].as_array().unwrap();
    assert!(crudas.iter().any(|c| c["bien"] == false), "la consola guarda la trama mala");
    assert!(crudas.iter().all(|c| c["linea"].as_str().unwrap().len() <= 96));
    assert!(g["diagnostico"]["texto"].as_str().is_some());

    let v = leer("/api/v1/sistema");
    assert_eq!(v["corriendo"], true);
    let e = &v["escaner"];
    assert_eq!(e["radio"]["estado"], "no aplica");
    assert_eq!(e["sondas"][0]["protocolo"], "gps");
    assert!(e["dogma_encendido_s"].as_u64().is_some());
    assert!(e["turnos"].is_array() && e["avisos"].is_array());
    assert!(e["avisos"].as_array().unwrap().len() <= dogma::control::AVISOS_EN_SISTEMA);
    // El equipo: lo que no se puede leer va como null (nunca un cero inventado).
    let q = &v["equipo"];
    for campo in ["temperatura_c", "carga", "cargas", "memoria_usada_mb", "disco_libre_gb", "encendido_s", "ventilador_rpm", "nucleos"] {
        assert!(q.get(campo).is_some(), "falta {campo}: {q}");
    }
    if let Some(c) = q["cargas"].as_array() {
        assert_eq!(c.len(), 3);
    }
}

#[test]
fn sistema_lee_cargas_encendido_y_ventilador() {
    use dogma::sistema::{cargas, encendido_s, ventilador_en};
    assert_eq!(cargas("0.52 0.58 0.59 1/389 12345\n"), Some([0.52, 0.58, 0.59]));
    assert_eq!(cargas("0.52 x 0.59"), None);
    assert_eq!(cargas(""), None);
    assert_eq!(encendido_s("93784.12 350000.00\n"), Some(93784.12));
    assert_eq!(encendido_s("-1 0"), None);
    // Un /sys/class/hwmon de mentira: el primero sin ventilador, el segundo con.
    let d = carpeta("hwmon");
    std::fs::create_dir_all(d.join("hwmon0")).unwrap();
    std::fs::write(d.join("hwmon0/temp1_input"), "51000\n").unwrap();
    std::fs::create_dir_all(d.join("hwmon1")).unwrap();
    std::fs::write(d.join("hwmon1/fan1_input"), "3120\n").unwrap();
    std::fs::write(d.join("hwmon1/pwm1"), "102\n").unwrap();
    let v = ventilador_en(&d).unwrap();
    assert_eq!(v.rpm, Some(3120.0));
    assert_eq!(v.pwm_pct, Some(40.0));
    assert!(ventilador_en(&d.join("hwmon0")).is_none(), "sin fan1_input ni pwm1 no hay ventilador");
    assert!(ventilador_en(&d.join("no-existe")).is_none());
}

#[test]
fn el_audio_en_vivo_trae_el_tono_del_emisor() {
    let dir = carpeta("audio");
    let _deck = Deck::abrir(&dir);
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
    let s = servidor(&dir);
    let a = s.direccion();
    // Pide la ficha de control: lo que suena puede ser privado.
    assert_eq!(pedir(a, "GET", "/api/v1/audio", None, "").codigo, 401);
    assert_eq!(pedir(a, "GET", "/api/v1/audio?tasa=11025", Some(FICHA), "").codigo, 400);
    assert_eq!(pedir(a, "GET", "/api/v1/audio?formato=mp3", Some(FICHA), "").codigo, 400);

    // Sin nada fijo: el primer audio (silencio) llega rápido y el flujo nunca se queda mudo.
    let (mut e, t0) = Escucha::abrir(a, "tasa=16000&formato=pcm");
    assert!(e.cabeceras.starts_with("HTTP/1.1 200"), "{}", e.cabeceras);
    assert!(e.cabeceras.to_lowercase().contains("transfer-encoding: chunked"), "{}", e.cabeceras);
    assert!(!e.cabeceras.to_lowercase().contains("content-length"), "es un flujo");
    let primero = e.pedazo();
    let retardo = t0.elapsed();
    eprintln!("primer audio en {retardo:?} ({} bytes)", primero.len());
    assert!(retardo < Duration::from_millis(500), "el primer audio tardó {retardo:?}");
    assert!(!primero.is_empty() && primero.len() % 2 == 0 && primero.len() <= 16_000 / 25 * 2, "pedazos chicos de muestras enteras: {}", primero.len());
    let mut total = 0;
    let t1 = Instant::now();
    while t1.elapsed() < Duration::from_secs(3) {
        let p = e.pedazo();
        assert!(p.iter().all(|b| *b == 0), "sin señal fija, silencio");
        total += p.len();
    }
    // El silencio llega al ritmo del reloj (antes llegaba a 3/4: el reproductor se quedaba sin muestras).
    let segundos = total as f64 / (16_000.0 * 2.0) / t1.elapsed().as_secs_f64();
    eprintln!("silencio: {segundos:.2} s de audio por segundo");
    assert!(segundos > 0.9, "el silencio llega más lento que el reloj: {segundos:.2} s por segundo");

    // Fijar por la API: el tono de 1 kHz llega por la MISMA conexión, sin cerrarla.
    assert_eq!(post(a, "/api/v1/fijar", r#"{"mhz": 96.1}"#).codigo, 200);
    let mut m = dogma::remoto::Medidor::nuevo(16_000);
    let mut tono = None;
    let t2 = Instant::now();
    while tono.is_none() && t2.elapsed() < Duration::from_secs(40) {
        tono = m.meter(&e.pedazo()).into_iter().find_map(|x| x.tono_hz.filter(|_| x.nivel_dbfs > -40.0));
    }
    let tono = tono.expect("no llegó el tono en 40 s");
    assert!((tono - 1000.0).abs() < 10.0, "tono {tono} Hz");
    // Cambiar de frecuencia (a una sin emisor) tampoco corta: siguen llegando pedazos.
    assert_eq!(post(a, "/api/v1/fijar", r#"{"mhz": 99.9}"#).codigo, 200);
    let t3 = Instant::now();
    let mut despues = 0;
    while t3.elapsed() < Duration::from_secs(2) {
        despues += e.pedazo().len();
    }
    assert!(despues > 16_000, "el flujo siguió al cambiar de frecuencia: {despues} bytes");
    drop(e);

    // WAV de largo indefinido, con `segundos`: cabecera y exactamente esos segundos, y fin limpio.
    let (mut w, _) = Escucha::abrir(a, "tasa=8000&formato=wav&segundos=1");
    assert!(w.cabeceras.contains("audio/wav"), "{}", w.cabeceras);
    let cab = w.pedazo();
    assert_eq!((&cab[..4], u32::from_le_bytes(cab[24..28].try_into().unwrap())), (&b"RIFF"[..], 8000));
    let mut n = 0;
    loop {
        let p = w.pedazo();
        if p.is_empty() {
            break;
        }
        n += p.len();
    }
    assert_eq!(n, 16_000, "un segundo a 8 kHz");
    // audio/L16: big-endian, con la tasa en el tipo.
    let (l16, _) = Escucha::abrir(a, "tasa=16000&formato=l16&segundos=0.1");
    assert!(l16.cabeceras.contains("audio/L16; rate=16000; channels=1"), "{}", l16.cabeceras);
}

// ------------------------------------------------------------------- exploración (proceso dogma-web)

struct Web(Child, SocketAddr);

impl Web {
    /// `dogma-web` de verdad, con la exploración en ensayo (el Claude falso en `modo`).
    fn abrir(dir: &Path, modo: &str, reloj_s: &str) -> Web {
        let falso = Path::new(env!("CARGO_MANIFEST_DIR")).join("servicio/agente/claude-falso.sh");
        let mut hijo = Command::new(env!("CARGO_BIN_EXE_dogma-web"))
            .args(["--escucha", "127.0.0.1:0", "--explorar-ensayo", "--explorar-reloj-s", reloj_s])
            .arg("--base")
            .arg(dir.join("no-hay.db"))
            .arg("--deck")
            .arg(dir.join("deck"))
            .arg("--deck-bin")
            .arg(env!("CARGO_BIN_EXE_deck"))
            .arg("--ficha-control-archivo")
            .arg(dir.join("ficha-control"))
            .env("DOGMA_SOCKET", dir.join("d.sock"))
            .env("DECK_CLAUDE", &falso)
            .env("FALSO_MODO", modo)
            .env("FALSO_MHZ", "96.1")
            .env("DOGMA_ESCUCHAS", dir.join("escucha"))
            .env("DOGMA_BANDAS", dir.join("no-hay-bandas.toml"))
            .env_remove("DECK_EXPLORACION")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut error = BufReader::new(hijo.stderr.take().unwrap());
        let mut linea = String::new();
        let direccion = loop {
            linea.clear();
            assert!(error.read_line(&mut linea).unwrap() > 0, "dogma-web no arrancó");
            if let Some(resto) = linea.split("escuchando en http://").nth(1) {
                break resto.split_whitespace().next().unwrap().parse().unwrap();
            }
        };
        // Lo demás que diga, que no se trabe por tubo lleno.
        std::thread::spawn(move || std::io::copy(&mut error, &mut std::io::sink()));
        Web(hijo, direccion)
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn la_exploracion_se_lanza_con_ficha_una_a_la_vez_y_se_corta() {
    let dir = carpeta("explora");
    let _deck = Deck::abrir(&dir);
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
    // Colgado: el agente no cierra; la corta el reloj (largo) o un DELETE.
    let web = Web::abrir(&dir, "colgado", "120");
    let a = web.1;
    assert_eq!(pedir(a, "POST", "/api/v1/exploracion", None, r#"{"minutos": 1}"#).codigo, 401, "sin ficha no se gasta nada");
    assert_eq!(post(a, "/api/v1/exploracion", r#"{"minutos": 500}"#).codigo, 400, "tope de minutos");
    assert_eq!(post(a, "/api/v1/exploracion", r#"{"minutos": 0.5}"#).codigo, 400);
    assert_eq!(post(a, "/api/v1/exploracion", r#"{"minutos": 1, "tema": "a\nb"}"#).codigo, 400);
    assert_eq!(pedir(a, "DELETE", "/api/v1/exploracion", Some(FICHA), "").codigo, 409, "no hay nada que parar");
    assert!(dogma::explorar::ids_de_exploraciones(&dir.join("deck")).is_empty(), "nada se lanzó");

    let r = post(a, "/api/v1/exploracion", r#"{"minutos": 1, "tema": "prueba api"}"#);
    assert_eq!(r.codigo, 202, "{}", String::from_utf8_lossy(&r.cuerpo));
    let id = r.json()["id"].as_str().expect("trae el id").to_string();
    let e = pedir(a, "GET", "/api/v1/exploracion", None, "").json();
    assert_eq!(e["en_curso"], true, "{e}");
    assert_eq!(e["id"], json!(id));
    // Otra mientras corre: 409.
    let r = post(a, "/api/v1/exploracion", r#"{"minutos": 1}"#);
    assert_eq!(r.codigo, 409, "{}", String::from_utf8_lossy(&r.cuerpo));
    // Cortarla: el receptor vuelve a barrer y queda informe parcial.
    let r = pedir(a, "DELETE", "/api/v1/exploracion", Some(FICHA), "");
    assert_eq!(r.codigo, 200, "{}", String::from_utf8_lossy(&r.cuerpo));
    let v = r.json();
    assert_eq!(v["parada"], true, "{v}");
    assert_eq!(v["informe"], true, "{v}");
    let e = pedir(a, "GET", "/api/v1/exploracion", None, "").json();
    assert_eq!(e["en_curso"], false, "{e}");
    esperar(Duration::from_secs(5), "deck explorar sale con 3 (parcial)", || pedir(a, "GET", "/api/v1/exploracion", None, "").json()["lanzada_por_api"]["codigo_salida"] == 3);
    let estado: Value = serde_json::from_str(&dogma::control::pedir(&dir.join("d.sock"), "estado").unwrap()).unwrap();
    assert!(estado["senal_fija"].is_null(), "quedó barriendo: {}", estado["senal_fija"]);
    let informe = pedir(a, "GET", &format!("/api/v1/exploracion/{id}/informe"), None, "");
    assert_eq!(informe.codigo, 200);
    assert!(String::from_utf8_lossy(&informe.cuerpo).contains("prueba api"));
    // Y se puede lanzar otra (un ensayo rápido que termina solo).
    drop(web);
    let web = Web::abrir(&dir, "rapido", "60");
    let r = post(web.1, "/api/v1/exploracion", r#"{"minutos": 1}"#);
    assert!(r.codigo == 202 || r.codigo == 200, "{}", String::from_utf8_lossy(&r.cuerpo));
    esperar(Duration::from_secs(60), "el ensayo rápido termina con su informe", || pedir(web.1, "GET", "/api/v1/exploracion", None, "").json()["lanzada_por_api"]["codigo_salida"] == 0);
}

#[test]
fn si_otra_exploracion_tiene_el_candado_la_api_da_409() {
    let dir = carpeta("candado");
    let _deck = Deck::abrir(&dir);
    escribir_ficha(&dir.join("ficha-control"), FICHA, 0o600);
    let web = Web::abrir(&dir, "rapido", "60");
    // Una exploración lanzada desde la terminal del deck (aquí: alguien con el candado tomado).
    let candado = dogma::explorar::tomar_candado(&dir.join("deck")).unwrap();
    assert_eq!(dogma::explorar::en_curso(&dir.join("deck")), Some(Some(std::process::id() as i32)));
    assert_eq!(post(web.1, "/api/v1/exploracion", r#"{"minutos": 1}"#).codigo, 409);
    drop(candado);
    assert_eq!(dogma::explorar::en_curso(&dir.join("deck")), None);
}

// ------------------------------------------------------------------- MCP

/// Un cliente MCP mínimo sobre la entrada y la salida de un proceso.
struct Cliente {
    hijo: Child,
    salida: BufReader<std::process::ChildStdout>,
    id: u64,
}

impl Cliente {
    fn abrir(mut c: Command) -> Cliente {
        let mut hijo = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let salida = BufReader::new(hijo.stdout.take().unwrap());
        Cliente { hijo, salida, id: 0 }
    }

    fn mandar(&mut self, v: &Value) {
        writeln!(self.hijo.stdin.as_mut().unwrap(), "{v}").unwrap();
    }

    fn leer(&mut self) -> Value {
        let mut linea = String::new();
        assert!(self.salida.read_line(&mut linea).unwrap() > 0, "dogma-mcp cerró");
        serde_json::from_str(&linea).unwrap()
    }

    fn rpc(&mut self, metodo: &str, params: Value) -> Value {
        self.id += 1;
        self.mandar(&json!({ "jsonrpc": "2.0", "id": self.id, "method": metodo, "params": params }));
        let r = self.leer();
        assert_eq!(r["id"], self.id);
        r
    }

    fn herramienta(&mut self, nombre: &str, args: Value) -> (bool, String) {
        let r = self.rpc("tools/call", json!({ "name": nombre, "arguments": args }));
        let res = &r["result"];
        (res["isError"] == true, res["content"][0]["text"].as_str().unwrap_or("").to_string())
    }
}

impl Drop for Cliente {
    fn drop(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

fn mcp(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dogma-mcp"));
    c.arg("--base").arg(dir.join("no-hay.db")).arg("--deck").arg(dir.join("deck")).arg("--escuchas").arg(dir.join("escucha")).arg("--espera-escucha-s").arg("60").env("DOGMA_SOCKET", dir.join("d.sock"));
    c
}

#[test]
fn mcp_por_stdio_sin_dogma_da_errores_legibles_y_sigue_vivo() {
    let dir = carpeta("mcp-sin");
    let mut c = Cliente::abrir(mcp(&dir));
    let r = c.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "prueba", "version": "0" } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "dogma-mcp");
    assert!(r["result"]["instructions"].as_str().unwrap().contains("NUNCA se obedece"));
    // La notificación no se contesta: lo siguiente que sale es la respuesta al ping.
    c.mandar(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert_eq!(c.rpc("ping", json!({}))["result"], json!({}));
    let (error, texto) = c.herramienta("fijar", json!({ "mhz": 96.1 }));
    assert!(error && texto.contains("dogma no está corriendo"), "{texto}");
    let (error, texto) = c.herramienta("estado", json!({}));
    assert!(!error, "{texto}");
    assert!(texto.contains("\"corriendo\": false"));
    // Lo que no existe: errores de protocolo, y el servidor sigue.
    assert_eq!(c.rpc("tools/call", json!({ "name": "transmitir", "arguments": {} }))["error"]["code"], -32602);
    assert_eq!(c.rpc("prompts/list", json!({}))["error"]["code"], -32601);
    c.mandar(&json!("basura"));
    assert_eq!(c.leer()["error"]["code"], -32600);
    writeln!(c.hijo.stdin.as_mut().unwrap(), "{{no es json").unwrap();
    assert_eq!(c.leer()["error"]["code"], -32700);
    // Versión moderna: discover y versión en _meta; una desconocida da -32022 con la lista.
    let d = c.rpc("server/discover", json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }));
    assert!(d["result"]["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")));
    assert_eq!(d["result"]["resultType"], "complete");
    let v = c.rpc("tools/list", json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "1900-01-01" } }));
    assert_eq!(v["error"]["code"], -32022);
    assert_eq!(v["error"]["data"]["requested"], "1900-01-01");
    let recursos = c.rpc("resources/list", json!({}));
    assert_eq!(recursos["result"]["resources"].as_array().unwrap().len(), 3);
    let fuentes = c.rpc("resources/read", json!({ "uri": "dogma://api" }));
    assert!(fuentes["result"]["contents"][0]["text"].as_str().unwrap().contains("/api/v1/fijar"));
    assert_eq!(c.rpc("resources/read", json!({ "uri": "dogma://exploracion/ultimo-informe" }))["error"]["code"], -32002);
}

#[test]
fn mcp_contra_dogma_estado_fijar_barrer_y_escuchar() {
    let dir = carpeta("mcp");
    let _deck = Deck::abrir(&dir);
    let mut c = Cliente::abrir(mcp(&dir));
    let r = c.rpc("initialize", json!({ "protocolVersion": "2099-01-01", "capabilities": {}, "clientInfo": { "name": "prueba", "version": "0" } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "a una versión que no conoce le ofrece la suya");
    let lista = c.rpc("tools/list", json!({}));
    let nombres: Vec<&str> = lista["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in ["estado", "contactos", "aviones", "boletines", "fijar", "barrer", "sintonizar", "dial", "memorias", "solo_bandas", "escuchar", "analizar", "exploracion_iniciar", "exploracion_estado", "exploracion_parar"] {
        assert!(nombres.contains(&n), "falta {n}");
    }
    assert!(lista["result"]["tools"].as_array().unwrap().iter().all(|t| t["inputSchema"]["type"] == "object"));
    let (error, texto) = c.herramienta("estado", json!({}));
    assert!(!error && texto.contains("\"corriendo\": true"), "{texto}");
    let (error, texto) = c.herramienta("fijar", json!({ "mhz": 96.1 }));
    assert!(!error && texto.contains("\"fijada_mhz\": 96.1"), "{texto}");
    let (error, texto) = c.herramienta("fijar", json!({ "mhz": 5000 }));
    assert!(error && texto.contains("fuera de lo que sintoniza"), "{texto}");
    let (error, texto) = c.herramienta("barrer", json!({}));
    assert!(!error && texto.contains("\"barriendo\": true"), "{texto}");
    let (error, texto) = c.herramienta("memorias", json!({}));
    assert!(!error, "{texto}");
    // Escuchar: graba en el deck sintético y devuelve el análisis de la escucha.
    let (error, texto) = c.herramienta("escuchar", json!({ "mhz": 96.1, "segundos": 2 }));
    assert!(!error, "{texto}");
    let v: Value = serde_json::from_str(&texto).unwrap();
    assert_eq!(v["escucha"]["estado"], "lista", "{v}");
    assert!(v["analisis"]["modulacion"].is_string() || v["analisis"]["ok"] == false, "{v}");
    assert_eq!(v["analisis"]["origen"], "escucha", "{v}");
}

#[test]
fn mcp_a_traves_de_un_ssh_falso() {
    let dir = carpeta("mcp-ssh");
    let _deck = Deck::abrir(&dir);
    // El «ssh» junta los argumentos en una línea y la corre con sh, como el del deck.
    let ssh = dir.join("ssh-falso");
    std::fs::write(&ssh, "#!/bin/sh\n# ssh de prueba: el primer argumento es el host\nshift\nexec /bin/sh -c \"$*\"\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = Command::new(&ssh);
    c.arg("terminal-dogma").arg(format!("DOGMA_SOCKET={} {} --base {} --deck {}", dir.join("d.sock").display(), env!("CARGO_BIN_EXE_dogma-mcp"), dir.join("no-hay.db").display(), dir.join("deck").display()));
    let mut c = Cliente::abrir(c);
    let r = c.rpc("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "ssh", "version": "0" } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    c.mandar(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let (error, texto) = c.herramienta("fijar", json!({ "mhz": 96.1 }));
    assert!(!error, "{texto}");
    let (error, texto) = c.herramienta("estado", json!({}));
    assert!(!error && texto.contains("\"mhz\": 96.1"), "{texto}");
    let (error, _) = c.herramienta("barrer", json!({}));
    assert!(!error);
    // Al cerrar la entrada (se fue el cliente), dogma-mcp termina solo.
    drop(c.hijo.stdin.take());
    let t0 = Instant::now();
    while c.hijo.try_wait().unwrap().is_none() {
        assert!(t0.elapsed() < Duration::from_secs(5), "dogma-mcp no terminó al cerrarse la entrada");
        std::thread::sleep(Duration::from_millis(50));
    }
}
