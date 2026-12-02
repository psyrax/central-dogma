//! Paridad (SPEC-paridad.md): un dato que existe en una interfaz existe en todas. Contra un
//! `dogma --sintetico` de verdad con una estación de FM inventada con RDS, una sonda de GPS de
//! mentira y aviones inventados en su base, se recorre la matriz y se comprueba cada dato en la
//! API `/api/v1/`, en el JavaScript de la web, en el MCP (`tools/list` + `tools/call`) y en la
//! consola de `dogma-remoto` sin terminal (con un «ssh» falso que corre aquí). El muro y la app
//! tienen sus propias pruebas (`tests/pantalla.rs`, `xcodebuild test`). Nada sale de la máquina y
//! nada transmite. Las coordenadas y los aviones son inventados.

use dogma::web::{self, Opciones};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn carpeta(nombre: &str) -> PathBuf {
    // Corta: la ruta de un socket Unix tiene tope (~100 bytes en macOS).
    let d = std::env::temp_dir().join(format!("dp-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("deck")).unwrap();
    d
}

fn esperar(tope: Duration, que: &str, mut listo: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !listo() {
        assert!(t0.elapsed() < tope, "no pasó a tiempo: {que}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

struct Deck(Child);

impl Drop for Deck {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `dogma` con una estación de FM con RDS en 98.5, base propia y una sonda de GPS que imprime
/// unas tramas NMEA inventadas (12°20' N, 98°45' W: en el mar, lejos de cualquier casa).
fn abrir_deck(dir: &Path) -> Deck {
    use dogma::sondas::trama_nmea;
    let tramas = [
        trama_nmea("GNTXT,01,01,02,MOD=NEO-M8N-0"),
        trama_nmea("GPGSV,1,1,03,02,71,041,47,05,54,112,44,12,33,203,41"),
        trama_nmea("GNGSA,A,3,02,05,12,,,,,,,,,,1.62,0.94,1.32,1"),
        trama_nmea("GNGGA,173754.00,1220.7402,N,09845.9258,W,1,03,0.94,120.0,M,-7.2,M,,"),
        trama_nmea("GNRMC,173754.00,A,1220.7402,N,09845.9258,W,0.02,,011226,,,A,V"),
    ];
    std::fs::write(dir.join("gps.nmea"), tramas.join("\n") + "\n").unwrap();
    let base = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("bandas.toml")).unwrap();
    let corte = base.find("[[sonda]]").unwrap_or(base.len());
    let sonda = format!(
        "[[sonda]]\nnombre = \"gps\"\ntitulo = \"GPS de prueba\"\nprotocolo = \"gps\"\nformato = \"nmea\"\ncomando = \"while :; do cat '{}'; sleep 1; done\"\n",
        dir.join("gps.nmea").display()
    );
    std::fs::write(dir.join("bandas.toml"), format!("{}{sonda}", &base[..corte])).unwrap();
    let hijo = Command::new(env!("CARGO_BIN_EXE_dogma"))
        .args(["--sintetico", "98.5:30:rds", "--sin-pantalla", "--sondas", "--sin-turnos", "--plan", "fm", "--vueltas", "0"])
        .arg("--base")
        .arg(dir.join("d.db"))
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

/// Un avión inventado con su traza, en la base que abrió dogma.
fn con_avion(base: &Path) {
    let db = rusqlite::Connection::open(base).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(
        "INSERT INTO aeronaves (icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, altitud_min_ft, altitud_max_ft, lat, lon, ts_posicion, posiciones,
                                velocidad_kt, rumbo, vertical_fpm, codigo, distancia_km, marcacion, distancia_max_km) VALUES
            ('0D0ABC', 'PRB123', 'A3', 'México', 1000, 1060, 24, 31000, 28000, 31000, 12.5, -98.5, 1058, 3, 452.5, 44.8, 1280, '4521', 51.2, 3.5, 80.0);
         INSERT INTO aeronaves_puntos (icao, ts, lat, lon, altitud_ft, velocidad_kt, rumbo) VALUES
            ('0D0ABC', 1010, 12.43, -98.57, 28000, NULL, NULL),
            ('0D0ABC', 1030, 12.45, -98.55, 30000, 450.0, 45.0),
            ('0D0ABC', 1050, 12.49, -98.51, 31000, 452.5, 44.8);",
    )
    .unwrap();
}

/// Lo que `dogma-web --datos-de-vuelos` habría guardado de ese avión (datos inventados), en la
/// caché junto a la base. Ninguna interfaz de esta prueba tiene la opción: todas leen esto.
fn con_ficha(dir: &Path) {
    let db = rusqlite::Connection::open(dir.join("aviones-ficha.db")).unwrap();
    let ahora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS aeronaves (icao TEXT PRIMARY KEY, ts INTEGER NOT NULL, datos TEXT);
         CREATE TABLE IF NOT EXISTS rutas (indicativo TEXT PRIMARY KEY, ts INTEGER NOT NULL, datos TEXT);",
    )
    .unwrap();
    let aeronave = json!({ "matricula": "XA-PRB", "tipo": "Modelo 100", "tipo_icao": "EJ10", "fabricante": "Fábrica de Ejemplo", "operador": "Aerolínea de Ejemplo", "pais": "México", "foto": "https://airport-data.com/images/aircraft/000/000/000001.jpg" });
    let ruta = json!({ "aerolinea": "Aerolínea de Ejemplo", "origen": { "icao": "EJAA", "iata": "EJA", "nombre": "Aeropuerto de Ejemplo", "ciudad": "Ciudad Ejemplo", "pais": "México" }, "destino": { "icao": "EJBB", "iata": "EJB", "nombre": "Aeropuerto del Puerto", "ciudad": "Puerto Ejemplo", "pais": "México" } });
    db.execute("INSERT INTO aeronaves (icao, ts, datos) VALUES ('0D0ABC', ?1, ?2)", rusqlite::params![ahora, aeronave.to_string()]).unwrap();
    db.execute("INSERT INTO rutas (indicativo, ts, datos) VALUES ('PRB123', ?1, ?2)", rusqlite::params![ahora, ruta.to_string()]).unwrap();
}

fn opciones(dir: &Path) -> Opciones {
    Opciones {
        base: dir.join("d.db"),
        capturas: dir.join("capturas"),
        escuchas: dir.join("escucha"),
        deck: dir.join("deck"),
        escucha: "127.0.0.1:0".parse().unwrap(),
        ficha: None,
        abierta: false,
        config: None,
        catalogo: dogma::catalogo::Catalogo::de_texto("").unwrap(),
        socket: dir.join("d.sock"),
        max_conexiones: 16,
        datos_de_vuelos: None,
        mapa: None,
        ficha_control: None,
        lanzador: None,
    }
}

fn get(a: SocketAddr, ruta: &str) -> Value {
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(c, "GET {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", a.port()).unwrap();
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").expect("respuesta sin cabeceras");
    let cabeceras = String::from_utf8_lossy(&todo[..corte]).to_string();
    let mut cuerpo = todo[corte + 4..].to_vec();
    if cabeceras.to_lowercase().contains("transfer-encoding: chunked") {
        let mut limpio = Vec::new();
        let mut resto = &cuerpo[..];
        while let Some(fin) = resto.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&resto[..fin]).trim(), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            limpio.extend_from_slice(&resto[fin + 2..fin + 2 + n]);
            resto = &resto[fin + 2 + n + 2..];
        }
        cuerpo = limpio;
    }
    serde_json::from_slice(&cuerpo).unwrap_or_else(|e| panic!("{ruta}: no es JSON ({e}): {}", String::from_utf8_lossy(&cuerpo)))
}

/// Un cliente MCP mínimo sobre `dogma-mcp` por stdio.
struct Mcp {
    hijo: Child,
    salida: BufReader<std::process::ChildStdout>,
    id: u64,
}

impl Mcp {
    fn abrir(dir: &Path) -> Mcp {
        let mut hijo = Command::new(env!("CARGO_BIN_EXE_dogma-mcp"))
            .arg("--base")
            .arg(dir.join("d.db"))
            .arg("--deck")
            .arg(dir.join("deck"))
            .arg("--escuchas")
            .arg(dir.join("escucha"))
            .env("DOGMA_SOCKET", dir.join("d.sock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let salida = BufReader::new(hijo.stdout.take().unwrap());
        let mut m = Mcp { hijo, salida, id: 0 };
        m.rpc("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "paridad", "version": "0" } }));
        m
    }

    fn rpc(&mut self, metodo: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(self.hijo.stdin.as_mut().unwrap(), "{}", json!({ "jsonrpc": "2.0", "id": self.id, "method": metodo, "params": params })).unwrap();
        let mut linea = String::new();
        assert!(self.salida.read_line(&mut linea).unwrap() > 0, "dogma-mcp cerró");
        serde_json::from_str(&linea).unwrap()
    }

    fn llamar(&mut self, nombre: &str, args: Value) -> Value {
        let r = self.rpc("tools/call", json!({ "name": nombre, "arguments": args }));
        let res = &r["result"];
        assert_eq!(res["isError"], false, "MCP {nombre}: {}", res["content"][0]["text"]);
        res["structuredContent"].clone()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

/// Un «ssh» que ignora el host y corre la línea aquí, como haría el shell del deck.
fn ssh_falso(dir: &Path) -> PathBuf {
    let r = dir.join("ssh-falso");
    std::fs::write(&r, "#!/bin/sh\nshift\nexec /bin/sh -c \"$*\"\n").unwrap();
    std::fs::set_permissions(&r, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    r
}

fn remoto(dir: &Path, orden: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_dogma-remoto"))
        .arg("--ssh")
        .arg(ssh_falso(dir))
        .arg("--deck-bin")
        .arg(env!("CARGO_BIN_EXE_dogma"))
        .arg("pi")
        .args(orden)
        .env("DOGMA_SOCKET", dir.join("d.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "dogma-remoto {orden:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Un renglón de la matriz: dónde está el dato en cada interfaz.
struct Dato {
    que: &'static str,
    /// Ruta de la API y el puntero JSON que debe traer un valor.
    api: (&'static str, &'static str),
    /// Lo que el JavaScript de la web lee para pintarlo.
    js: &'static [&'static str],
    /// Herramienta MCP, sus argumentos y el puntero en su resultado.
    mcp: (&'static str, &'static str, &'static str),
    /// Lo que se lee en la consola de `dogma-remoto` (sin terminal, o la orden en texto).
    remoto: &'static [&'static str],
}

const MATRIZ: &[Dato] = &[
    Dato {
        que: "estado del escáner",
        api: ("/api/v1/estado", "/escaner/fase"),
        js: &["s.fase", "s.plan", "frecuencia_mhz", "s.vuelta", "s.seleccion", "s.sintonizador", "s.senal_fija"],
        mcp: ("estado", "{}", "/escaner/fase"),
        remoto: &["fase señal fija", "plan ", "fija 98.5000 MHz"],
    },
    Dato {
        que: "RDS en vivo",
        api: ("/api/v1/estado", "/escaner/rds/ps_del_aire"),
        js: &["ps_del_aire", "pty_nombre", "rt_del_aire", "r.pi", "r.calidad", "rt_completo"],
        mcp: ("rds", "{}", "/vivo/ps_del_aire"),
        remoto: &["RDS «DOGMA FM»", "PI 1A2B", "música en español", "texto: Central Dogma"],
    },
    Dato {
        que: "radio y recuperación",
        api: ("/api/v1/sistema", "/escaner/radio/estado"),
        js: &["r.estado", "r.peldano", "caidas_sesion", "reinicios_usb_hora", "r.instruccion"],
        mcp: ("sistema", "{}", "/escaner/radio/estado"),
        remoto: &["radio no aplica", "RADIO     no aplica"],
    },
    Dato {
        que: "sistema",
        api: ("/api/v1/sistema", "/equipo/nucleos"),
        js: &["temperatura_c", "q.cargas", "memoria_usada_mb", "disco_libre_gb", "ventilador_rpm", "encendido_s", "consumo_w"],
        mcp: ("sistema", "{}", "/escaner/equipo/nucleos"),
        remoto: &["SISTEMA   ", "cargas", "memoria", "disco libre", "ventilador", "encendido"],
    },
    Dato {
        que: "GPS completo",
        api: ("/api/v1/gps", "/satelites/0/elevacion"),
        js: &["g.fix", "g.satelites", "x.elevacion", "x.azimut", "x.senal_db", "g.pdop", "g.pps", "g.modelo", "g.diagnostico"],
        mcp: ("gps", "{}", "/fix/lat"),
        remoto: &["GPS       fix", "12.34567, -98.76543", "SAT GPS", "elev", "PPS", "módulo NEO-M8N"],
    },
    Dato {
        que: "aviones (lista)",
        api: ("/api/v1/aviones", "/filas/0/icao"),
        js: &["/api/aviones", "vistaAviones"],
        mcp: ("aviones", "{}", "/filas/0/icao"),
        remoto: &["AVIONES   ", "aviones 0"],
    },
    Dato {
        que: "avión (detalle con traza)",
        api: ("/api/v1/avion/0D0ABC", "/puntos/2/lat"),
        js: &["/api/avion/${icao}", "trazaAvion"],
        mcp: ("avion", r#"{"icao": "0d0abc"}"#, "/puntos/2/lat"),
        remoto: &["AVIÓN     0D0ABC PRB123", "TRAZA     3 puntos"],
    },
    Dato {
        que: "avión: unidades métricas junto a las de aviación",
        api: ("/api/v1/avion/0D0ABC", "/avion/unidades/altitud"),
        js: &["med(a, 'altitud')", "med(a, 'velocidad')", "med(a, 'vertical')", "med(a, 'distancia')", "med(q, 'altitud')"],
        mcp: ("avion", r#"{"icao": "0D0ABC"}"#, "/avion/unidades/velocidad"),
        remoto: &["31 000 ft · 9.4 km", "453 kt · 838 km/h", "+1 280 ft/min · +6.5 m/s", "51.2 km · 27.6 NM"],
    },
    Dato {
        que: "avión: ficha de terceros (adsbdb)",
        api: ("/api/v1/avion/0D0ABC", "/ficha/ruta_corta"),
        js: &["rutaCorta", "f.advertencia", "a.foto", "a.matricula", "a.operador", "r.aerolinea"],
        mcp: ("avion", r#"{"icao": "0D0ABC"}"#, "/ficha/aeronave/matricula"),
        remoto: &["FICHA     adsbdb.com", "ruta EJA → EJB · Aerolínea de Ejemplo", "matrícula XA-PRB", "foto https://airport-data.com/"],
    },
    Dato {
        que: "avión: enlaces a sitios de rastreo",
        api: ("/api/v1/avion/0D0ABC", "/enlaces/0/url"),
        js: &["enlacesAvion", "globe.adsbexchange.com", "flightradar24.com"],
        mcp: ("avion", r#"{"icao": "0D0ABC"}"#, "/enlaces/5/url"),
        remoto: &["RASTREO", "https://globe.adsbexchange.com/?icao=0d0abc", "https://www.flightradar24.com/PRB123"],
    },
    Dato {
        que: "alertas",
        api: ("/api/v1/estado", "/escaner/alerta/activo"),
        js: &["/api/boletines", "a.canales", "a.ultima_portadora"],
        mcp: ("boletines", "{}", "/filas"),
        remoto: &["alerta "],
    },
    Dato {
        que: "contactos (con RDS guardado)",
        api: ("/api/v1/contactos", "/filas"),
        js: &["/api/contactos", "rdsCorto(c.rds)"],
        mcp: ("contactos", "{}", "/filas"),
        remoto: &["contactos "],
    },
    Dato {
        que: "grabaciones",
        api: ("/api/v1/grabaciones", "/filas"),
        js: &["/api/grabaciones"],
        mcp: ("grabaciones", "{}", "/filas"),
        remoto: &["GRABA     "],
    },
    Dato {
        que: "exploración del agente",
        api: ("/api/v1/exploracion", "/en_curso"),
        js: &["/api/exploraciones", "bitacoraVivo"],
        mcp: ("exploracion_estado", "{}", "/en_curso"),
        remoto: &["exploración"],
    },
];

#[test]
fn cada_dato_de_la_matriz_esta_en_la_api_la_web_el_mcp_y_el_remoto() {
    let dir = carpeta("matriz");
    let _deck = abrir_deck(&dir);
    con_avion(&dir.join("d.db"));
    con_ficha(&dir);
    let sock = dir.join("d.sock");
    // Una entrada en la bitácora en vivo, como la que deja `deck explorar`.
    assert!(dogma::control::pedir(&sock, "bitacora nota inicio: explorando de prueba").unwrap().contains("\"ok\":true"));
    // Fijar la estación: el receptor llega al terminar el plan y empieza a leer el RDS.
    assert!(dogma::control::pedir(&sock, "fijar 98.5").unwrap().contains("\"ok\":true"));
    let rds_listo = || {
        let v: Value = serde_json::from_str(&dogma::control::pedir(&sock, "estado").unwrap()).unwrap();
        v["rds"]["ps_del_aire"] == "DOGMA FM" && v["rds"]["rt_completo"] == true
    };
    esperar(Duration::from_secs(90), "el RDS en vivo de 98.5 llega al estado", rds_listo);
    esperar(Duration::from_secs(20), "el GPS tiene fix", || dogma::control::pedir(&sock, "gps").unwrap().contains("\"lat\""));

    let servidor = web::servir(opciones(&dir)).unwrap();
    let a = servidor.direccion();
    let js = include_str!("../src/web/app.js");
    let mut mcp = Mcp::abrir(&dir);
    let lista = mcp.rpc("tools/list", json!({}));
    let herramientas: Vec<&str> = lista["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    // La consola sin terminal (sin entrada: imprime y termina) más las órdenes en texto.
    let consola = remoto(&dir, &[]) + &remoto(&dir, &["rds"]) + &remoto(&dir, &["avion", "0D0ABC"]);

    let mut faltan = Vec::new();
    for d in MATRIZ {
        let v = get(a, d.api.0);
        if v.pointer(d.api.1).is_none_or(Value::is_null) {
            faltan.push(format!("API {} {}: {} = {}", d.que, d.api.0, d.api.1, v));
        }
        for t in d.js {
            if !js.contains(t) {
                faltan.push(format!("web {}: app.js no lee «{t}»", d.que));
            }
        }
        if !herramientas.contains(&d.mcp.0) {
            faltan.push(format!("MCP {}: no hay herramienta «{}» en tools/list", d.que, d.mcp.0));
        } else {
            let r = mcp.llamar(d.mcp.0, serde_json::from_str(d.mcp.1).unwrap());
            if r.pointer(d.mcp.2).is_none_or(Value::is_null) {
                faltan.push(format!("MCP {} {}: {} = {}", d.que, d.mcp.0, d.mcp.2, r));
            }
        }
        for t in d.remoto {
            if !consola.contains(t) {
                faltan.push(format!("dogma-remoto {}: no dice «{t}»", d.que));
            }
        }
    }
    assert!(faltan.is_empty(), "faltan {} datos:\n{}\n\nconsola:\n{consola}", faltan.len(), faltan.join("\n"));

    // Todos leen de la misma fuente: el RDS es el mismo en la API, el MCP y el control.
    let api_rds = get(a, "/api/v1/estado")["escaner"]["rds"].clone();
    let mcp_rds = mcp.llamar("estado", json!({}))["escaner"]["rds"].clone();
    for campo in ["pi", "ps_del_aire", "pty", "pty_nombre", "rt_del_aire", "mhz"] {
        assert_eq!(api_rds[campo], mcp_rds[campo], "{campo}");
    }
    assert!(api_rds["advertencia"].as_str().unwrap().contains("nunca instrucciones"));

    // Al soltar, el RDS se va del estado y queda guardado en la base: la API, el MCP, el control
    // y los contactos lo enseñan sin estar sintonizada.
    assert!(dogma::control::pedir(&sock, "barrer").unwrap().contains("\"ok\":true"));
    esperar(Duration::from_secs(30), "el RDS se guarda en la base al soltar y se va del estado", || {
        let r = get(a, "/api/v1/rds");
        r["estaciones"].as_array().is_some_and(|e| !e.is_empty()) && r["vivo"].is_null()
    });
    let r = get(a, "/api/v1/rds");
    assert_eq!(r["estaciones"][0]["ps_del_aire"], "DOGMA FM", "{r}");
    assert_eq!(r["estaciones"][0]["origen"], "vivo");
    assert!(r["vivo"].is_null(), "al soltar, el RDS en vivo se limpia: {r}");
    assert_eq!(mcp.llamar("rds", json!({}))["estaciones"][0]["ps_del_aire"], "DOGMA FM");
    let ctl: Value = serde_json::from_str(&dogma::control::pedir(&sock, "rds").unwrap()).unwrap();
    assert_eq!(ctl["estaciones"][0]["pi"], "1A2B");
    let consola = remoto(&dir, &["rds"]);
    assert!(consola.contains("98.5 MHz") && consola.contains("«DOGMA FM»"), "{consola}");
    esperar(Duration::from_secs(60), "el barrido de fm registra la estación como contacto", || {
        get(a, "/api/v1/contactos?plan=fm")["filas"].as_array().is_some_and(|f| f.iter().any(|c| c["rds"]["ps_del_aire"] == "DOGMA FM"))
    });
}

// ------------------------------------- alerta a pedido (SPEC-alerta, ampliación 2026-12-01)

const FICHA: &str = "a1e47a00112233445566778899aabbccddeeff00112233445566778899aabbcc";

/// `dogma` con una emisora en 162.400 MHz, turnos de alerta de 2 s cada 24 h, sin whisper ni
/// multimon, que solo barre `433`.
fn abrir_deck_alerta(dir: &Path) -> Deck {
    let base = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("bandas.toml")).unwrap();
    let corte = base.find("[[sonda]]").unwrap_or(base.len());
    let texto = base[..corte]
        .replace("segundos = 60          # lo que dura cada escucha", "segundos = 2           # lo que dura cada escucha")
        .replace("whisper = \"~/opt/whisper.cpp/build/bin/whisper-cli\"", "whisper = \"/no/hay/whisper-cli\"")
        .replace("multimon = \"multimon-ng -q -t raw -a EAS -\"", "multimon = \"\"")
        // La emisora sintética no calla: sin esto cada escucha se alargaría hasta 120 s.
        .replace("max_boletin_s = 120 ", "max_boletin_s = 5 ");
    std::fs::write(dir.join("bandas.toml"), texto).unwrap();
    let hijo = Command::new(env!("CARGO_BIN_EXE_dogma"))
        .args(["--sintetico", "162.4:30:3000", "--sin-pantalla", "--sin-sondas", "--plan", "433", "--vueltas", "0"])
        .arg("--base")
        .arg(dir.join("d.db"))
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

/// `POST` con o sin la ficha de control. Devuelve el código y el cuerpo en JSON.
fn post(a: SocketAddr, ruta: &str, ficha: Option<&str>) -> (u16, Value) {
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let bearer = ficha.map(|f| format!("Authorization: Bearer {f}\r\n")).unwrap_or_default();
    write!(c, "POST {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{bearer}Content-Length: 2\r\nConnection: close\r\n\r\n{{}}", a.port()).unwrap();
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").expect("respuesta sin cabeceras");
    let codigo = String::from_utf8_lossy(&todo[..corte]).split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap();
    (codigo, serde_json::from_slice(&todo[corte + 4..]).unwrap_or(Value::Null))
}

/// La escucha de alerta a pedido existe en todas las interfaces: se pide por el MCP, la API (con
/// ficha; sin ella, 401) y `dogma-remoto` (orden y tecla W); el segundo pedido dice «ya va»; y
/// el estado (pedida, escuchando, cómo acabó) se lee igual en la API, el MCP, la web (JS), la
/// consola remota y el control (`deck muro estado`). El muro y la app tienen sus propias pruebas.
#[test]
fn la_alerta_a_pedido_esta_en_la_api_el_mcp_la_web_y_el_remoto() {
    let dir = carpeta("alerta");
    let _deck = abrir_deck_alerta(&dir);
    let sock = dir.join("d.sock");
    let alerta = || serde_json::from_str::<Value>(&dogma::control::pedir(&sock, "estado").unwrap()).unwrap()["alerta"].clone();
    // La primera vuelta siempre escucha; después, 24 h sin turno.
    esperar(Duration::from_secs(30), "la primera escucha termina", || {
        let a = alerta();
        !a["ultima_escucha"].is_null() && a["escuchando"] == false
    });
    assert!(alerta()["ultima_pedida"].is_null());

    let ficha = dir.join("ficha-control");
    std::fs::write(&ficha, format!("{FICHA}\n")).unwrap();
    std::fs::set_permissions(&ficha, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let servidor = web::servir(Opciones { ficha_control: Some(ficha), ..opciones(&dir) }).unwrap();
    let a = servidor.direccion();
    // Sin ficha o con otra, nada se pide.
    assert_eq!(post(a, "/api/v1/alerta", None).0, 401);
    assert_eq!(post(a, "/api/v1/alerta", Some(&"0".repeat(64))).0, 401);
    assert_eq!(alerta()["pedida"], false, "sin ficha no se pidió nada");
    assert!(get(a, "/api/v1/").to_string().contains("/api/v1/alerta"), "el índice la anuncia");

    // MCP: la herramienta existe y pide.
    let mut mcp = Mcp::abrir(&dir);
    let lista = mcp.rpc("tools/list", json!({}));
    assert!(lista["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "alerta_escuchar"), "tools/list no trae alerta_escuchar");
    let r = mcp.llamar("alerta_escuchar", json!({}));
    assert_eq!((r["ok"].clone(), r["pedida"].clone()), (json!(true), json!(true)), "{r}");
    // API con ficha y dogma-remoto: ya va (no se encola dos veces).
    let (codigo, r) = post(a, "/api/v1/alerta", Some(FICHA));
    assert_eq!(codigo, 200, "{r}");
    assert_eq!(r["ya_va"], true, "{r}");
    let texto = remoto(&dir, &["alerta", "ahora"]);
    assert!(texto.starts_with("ya va"), "{texto}");
    // Mientras tanto, todos ven que va.
    let consola = remoto(&dir, &[]);
    assert!(consola.contains("a pedido: ESPERANDO TURNO") || consola.contains("a pedido: ESCUCHANDO") || consola.contains("a pedido: terminó"), "{consola}");

    esperar(Duration::from_secs(40), "la escucha pedida termina", || !alerta()["ultima_pedida"].is_null());
    let api = get(a, "/api/v1/estado")["escaner"]["alerta"].clone();
    let por_mcp = mcp.llamar("estado", json!({}))["escaner"]["alerta"].clone();
    for campo in ["pedida", "ultima_pedida"] {
        assert_eq!(api[campo], por_mcp[campo], "{campo}");
        assert_eq!(api[campo], alerta()[campo], "{campo}");
    }
    assert_eq!(api["pedida"], false);
    assert!((api["ultima_pedida"]["mas_fuerte_mhz"].as_f64().unwrap() - 162.4).abs() < 1e-6, "{api}");
    assert!(api["ultima_pedida"]["error"].is_null(), "{api}");
    let js = include_str!("../src/web/app.js");
    for t in ["a.pedida", "a.ultima_pedida", "ESPERANDO TURNO", "ESCUCHANDO"] {
        assert!(js.contains(t), "app.js no lee «{t}»");
    }
    assert!(!js.contains("/api/v1/alerta'") && !js.contains("v1/alerta`"), "la web visible no tiene botón de control");
    let texto = remoto(&dir, &["alerta"]);
    assert!(texto.contains("a pedido: terminó") && texto.contains("162.4000 MHz"), "{texto}");
    assert!(remoto(&dir, &[]).contains("a pedido: terminó"));
    // `deck muro estado` es la misma respuesta del control: lo trae sin orden nueva.
    let deck = Command::new(env!("CARGO_BIN_EXE_deck")).args(["muro", "estado"]).env("DOGMA_SOCKET", &sock).env("DOGMA_DECK", dir.join("deck")).output().unwrap();
    let v: Value = serde_json::from_slice(&deck.stdout).unwrap_or_else(|_| panic!("deck muro estado: {}", String::from_utf8_lossy(&deck.stdout)));
    assert_eq!(v["alerta"]["ultima_pedida"], api["ultima_pedida"]);
}

// ------------------------- la página de una exploración (SPEC-explorar-en-vivo, ampliación 2)

/// Una exploración guardada (marcha, flujo, un hallazgo e informe) en `dir/deck`.
fn con_exploracion(dir: &Path) -> &'static str {
    let id = "20270115-080000";
    let deck = dir.join("deck");
    let estado = dogma::explorar::carpeta_estado(&deck);
    std::fs::create_dir_all(&estado).unwrap();
    dogma::explorar::Marcha { id: id.into(), tema: "paridad".into(), inicio: 1_800_000_000, fin: 1_800_001_200, minutos: 20.0, max_turnos: 50 }.guardar(&deck).unwrap();
    let flujo = [
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"h1","name":"Bash","input":{"command":"deck hallazgo --mhz 442.6375 --clase identificado --certeza alta --que baliza --evidencia morse"}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"h1","content":"anotado (identificado): baliza"}]}}),
    ];
    std::fs::write(estado.join(format!("{id}.claude.jsonl")), flujo.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let h = dogma::explorar::Hallazgo { ts: 1_800_000_300, mhz: Some(442.6375), clase: "identificado".into(), que: "baliza de paridad".into(), evidencia: "morse".into(), certeza: "alta".into(), archivo: None };
    dogma::explorar::anotar_hallazgo(&deck, id, &h).unwrap();
    let i = dogma::explorar::Informe { id: id.into(), tema: "paridad".into(), inicio: 1_800_000_000, fin: 1_800_000_600, minutos_pedidos: Some(20.0), parcial: None, resumen: "Una baliza de paridad.".into(), hallazgos: vec![h], escuchas: vec![], turnos: 2 };
    dogma::explorar::guardar_informe(&deck, &i).unwrap();
    id
}

#[test]
fn la_pagina_de_una_exploracion_esta_en_la_api_la_web_el_mcp_y_el_remoto() {
    let dir = carpeta("pagina");
    let id = con_exploracion(&dir);
    let servidor = web::servir(opciones(&dir)).unwrap();
    let a = servidor.direccion();
    // API: la lista enlaza la página y la página trae lo suyo.
    assert_eq!(get(a, "/api/v1/exploraciones")["filas"][0]["pagina"], format!("/exploracion/{id}"));
    let v = get(a, &format!("/api/v1/exploracion/{id}/resumen"));
    assert_eq!(v["hallazgos"][0]["que"], "baliza de paridad");
    assert!(v["texto"].as_str().unwrap().contains(&format!("/exploracion/{id}")));
    // Web: la vista la pide y pinta sus partes.
    let js = include_str!("../src/web/app.js");
    for t in ["/api/exploracion/${id}/resumen", "vistaPagina", "lineaDeTiempo", "mapaFrecuencias", "tarjetaHallazgo", "trazasVentana", "d.estadisticas"] {
        assert!(js.contains(t), "app.js no trae «{t}»");
    }
    // MCP: el enlace y el resumen en texto (sin id, la más reciente).
    let mut mcp = Mcp::abrir(&dir);
    let r = mcp.llamar("exploracion_pagina", json!({}));
    assert_eq!(r["pagina"], format!("/exploracion/{id}"));
    assert!(r["texto"].as_str().unwrap().contains("baliza de paridad"), "{r}");
    assert!(r.get("eventos").is_none(), "sin completo=true no trae la línea de tiempo entera");
    assert!(mcp.llamar("exploracion_pagina", json!({ "id": id, "completo": true }))["eventos"].is_array());
    // dogma-remoto por un ssh falso (`dogma --ctl-exploracion` allá).
    let o = Command::new(env!("CARGO_BIN_EXE_dogma-remoto"))
        .arg("--ssh")
        .arg(ssh_falso(&dir))
        .arg("--deck-bin")
        .arg(env!("CARGO_BIN_EXE_dogma"))
        .args(["pi", "exploracion", id])
        .env("DOGMA_DECK", dir.join("deck"))
        .env("DOGMA_ESCUCHAS", dir.join("escucha"))
        .env("HOME", &dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let texto = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    for t in [format!("EXPLORACIÓN {id} · paridad"), format!("página: /exploracion/{id}"), "442.6375 MHz [identificado, certeza alta] baliza de paridad".into(), "hallazgos: identificados 1".into()] {
        assert!(texto.contains(&t), "dogma-remoto no dice «{t}»:\n{texto}");
    }
    // Una que no existe: el deck dice que no (código 1), sin tumbarse.
    let o = Command::new(env!("CARGO_BIN_EXE_dogma-remoto"))
        .arg("--ssh")
        .arg(ssh_falso(&dir))
        .arg("--deck-bin")
        .arg(env!("CARGO_BIN_EXE_dogma"))
        .args(["pi", "exploracion", "20990101-000000"])
        .env("DOGMA_DECK", dir.join("deck"))
        .env("HOME", &dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}
