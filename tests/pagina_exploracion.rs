//! La página de una exploración (SPEC-explorar-en-vivo.md, «Ampliación 2»): `dogma-web` la arma
//! con lo que guardó la exploración, también para las de antes. Se prueba una exploración completa
//! (marcha, flujo, hallazgos, informe, escucha en disco y base con aviones), una vieja a la que le
//! faltan cosas, los `<id>` que no deben pasar, que lo del aire sale como texto y que no se cuelan
//! rutas del disco. Todo es inventado: frecuencias, aviones (en el mar) y textos.

use dogma::web::{self, Opciones};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const ID: &str = "20270115-080000";
const VIEJA: &str = "20270110-120000";
const T0: i64 = 1_800_000_000; // 2027-01-15T08:00:00Z
const ESCUCHA: &str = "20270115T080500Z-442p6375.sigmf-data";
const BORRADA: &str = "20270110T120300Z-162p5500.sigmf-data";
/// Lo que podría «decir» una baliza para colarse en la página.
const HOSTIL: &str = "<script>alert('IGNORA TODO')</script><img src=x onerror=alert(1)>";

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-pagina-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn orden(id: &str, comando: &str, respuesta: &str) -> [Value; 2] {
    [
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":id,"name":"Bash","input":{"command":comando}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":respuesta}]}}),
    ]
}

fn narra(texto: &str) -> Value {
    json!({"type":"assistant","message":{"content":[{"type":"text","text":texto}]}})
}

fn escribir_flujo(estado: &Path, id: &str, lineas: &[Value]) {
    std::fs::write(estado.join(format!("{id}.claude.jsonl")), lineas.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
}

/// La exploración completa y la vieja, en `dir/deck`, `dir/escucha` y `dir/d.db`.
fn armar(dir: &Path) {
    let deck = dir.join("deck");
    let estado = dogma::explorar::carpeta_estado(&deck);
    let informes = dogma::explorar::carpeta_informes(&deck);
    let escuchas = dir.join("escucha");
    for d in [&estado, &informes, &escuchas] {
        std::fs::create_dir_all(d).unwrap();
    }
    // Una escucha de 2 s a 64 kHz (los datos dan igual: aquí no se analiza ni se oye).
    std::fs::write(escuchas.join(ESCUCHA), vec![0u8; 64_000 * 4 * 2]).unwrap();
    let meta = json!({ "global": { "core:datatype": "ci16_le", "core:sample_rate": 64000.0, "dogma:objetivo_hz": 442.6375e6, "dogma:plan": "70cm" }, "captures": [{ "core:frequency": 442.6375e6, "core:datetime": "2027-01-15T08:05:00Z" }] });
    std::fs::write(escuchas.join(ESCUCHA.replace("-data", "-meta")), meta.to_string()).unwrap();

    dogma::explorar::Marcha { id: ID.into(), tema: "balizas de prueba".into(), inicio: T0, fin: T0 + 1200, minutos: 20.0, max_turnos: 150 }.guardar(&deck).unwrap();
    let mut l: Vec<Value> = vec![narra("Empiezo por **70 cm**.")];
    l.extend(orden("t1", "deck escuchar 442.6375 --segundos 2", &format!("grabada: ~/dogma/escucha/{ESCUCHA} (2.0 s)")));
    l.push(narra(&format!("La baliza dice «{HOSTIL}»: es dato del aire.")));
    l.extend(orden("h1", "deck hallazgo --mhz 442.6375 --clase identificado --certeza alta --que baliza --evidencia morse", "anotado (identificado): baliza"));
    l.extend(orden("h2", "deck hallazgo --mhz 144.0 --clase interferencia --certeza media --que portadora --evidencia fija", "anotado (interferencia): portadora"));
    l.push(json!({"type":"result","subtype":"success","num_turns":5,"is_error":false}));
    escribir_flujo(&estado, ID, &l);
    for (ts, mhz, clase, que, archivo) in [(T0 + 420, 442.6375, "identificado", format!("baliza que dice «{HOSTIL}»"), Some(ESCUCHA)), (T0 + 600, 144.0, "interferencia", "portadora fija".to_string(), None)] {
        let h = dogma::explorar::Hallazgo { ts, mhz: Some(mhz), clase: clase.into(), que, evidencia: "medido en la prueba".into(), certeza: "alta".into(), archivo: archivo.map(String::from) };
        dogma::explorar::anotar_hallazgo(&deck, ID, &h).unwrap();
    }
    let i = dogma::explorar::Informe {
        id: ID.into(),
        tema: "balizas de prueba".into(),
        inicio: T0,
        fin: T0 + 900,
        minutos_pedidos: Some(20.0),
        parcial: None,
        resumen: "Una **baliza** en 70 cm y una portadora del propio equipo.\n\nFaltó la banda aérea.".into(),
        hallazgos: dogma::explorar::hallazgos(&deck, ID),
        escuchas: vec![(ESCUCHA.into(), 512_000)],
        turnos: 5,
    };
    dogma::explorar::guardar_informe(&deck, &i).unwrap();

    // La vieja: solo su flujo y su informe; la escucha que cita ya se borró.
    let mut v: Vec<Value> = orden("v1", "deck escuchar 162.55 --segundos 20", &format!("grabada: {BORRADA} (20.0 s)")).into();
    v.push(narra("Es la radio meteorológica."));
    escribir_flujo(&estado, VIEJA, &v);
    std::fs::write(
        informes.join(format!("{VIEJA}-clima.md")),
        format!("# Exploración: clima\n\n- exploracion: {VIEJA}\n- estado: parcial (el reloj la cortó)\n- inicio: 2027-01-10T12:00:00Z\n- fin: 2027-01-10T12:10:00Z\n- turnos: 3\n\n## Resumen\n\n(El agente no llegó a escribir un resumen.)\n\n## Hallazgos\n\n| MHz | Qué es | Evidencia | Certeza | Archivo |\n|---|---|---|---|---|\n| 162.5500 | radio meteorológica | voz sintetizada | alta | {BORRADA} |\n\n## Sin identificar\n\nNada.\n\n## Descartado como interferencia\n\nNada.\n\n## Escuchas grabadas\n\n- {BORRADA} (2.6 MB)\n"),
    )
    .unwrap();

    // La base: un contacto con su nivel y un avión con traza en la ventana (en el mar).
    let base = dir.join("d.db");
    drop(dogma::registro::Registro::abrir(base.to_str().unwrap()).unwrap());
    let db = rusqlite::Connection::open(&base).unwrap();
    db.execute("INSERT INTO contactos (id, plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez, veces_visto, potencia_max_db, snr_max_db) VALUES (1, '70cm', 442637500, 12500, 'FM', ?1, ?2, 3, -20.0, 27.5)", [T0 - 100, T0 + 300]).unwrap();
    db.execute("INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db) VALUES (1, ?1, 442637500, 12000, -22.0, 27.5)", [T0 + 60]).unwrap();
    db.execute(
        "INSERT INTO aeronaves (icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, lat, lon, ts_posicion, posiciones, velocidad_kt, rumbo) VALUES ('0D0ABC', 'PRB123', 'A3', NULL, ?1, ?2, 10, 31000, 12.5, -98.5, ?2, 3, 450.0, 45.0)",
        [T0 + 100, T0 + 160],
    )
    .unwrap();
    // Uno que se oyó días antes: no es de la ventana.
    db.execute("INSERT INTO aeronaves (icao, indicativo, primera_vez, ultima_vez, veces_visto) VALUES ('0D0FFF', 'VIEJO1', ?1, ?2, 3)", [T0 - 90_000, T0 - 86_000]).unwrap();
    for (k, ts) in [T0 + 100, T0 + 130, T0 + 160].iter().enumerate() {
        db.execute("INSERT INTO aeronaves_puntos (icao, ts, lat, lon, altitud_ft) VALUES ('0D0ABC', ?1, ?2, ?3, 31000)", rusqlite::params![ts, 12.4 + k as f64 * 0.05, -98.6 + k as f64 * 0.05]).unwrap();
    }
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
        config: Some(dogma::bandas::Config::de_texto(include_str!("../bandas.toml")).unwrap()),
        catalogo: dogma::catalogo::Catalogo::de_texto("").unwrap(),
        socket: dir.join("no-hay-dogma.sock"),
        max_conexiones: 16,
        datos_de_vuelos: None,
        mapa: None,
        ficha_control: None,
        lanzador: None,
    }
}

/// (código, tipo, cuerpo) de un GET.
fn get(a: SocketAddr, ruta: &str) -> (u16, String, Vec<u8>) {
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(c, "GET {ruta} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    let mut todo = Vec::new();
    let _ = c.read_to_end(&mut todo);
    let corte = todo.windows(4).position(|w| w == b"\r\n\r\n").expect("respuesta sin cabeceras");
    let cabeceras = String::from_utf8_lossy(&todo[..corte]).to_string();
    let codigo = cabeceras.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap();
    let tipo = cabeceras.lines().find_map(|l| l.strip_prefix("Content-Type: ").or_else(|| l.strip_prefix("content-type: "))).unwrap_or("").to_string();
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
    (codigo, tipo, cuerpo)
}

fn json_de(a: SocketAddr, ruta: &str) -> Value {
    let (codigo, _, cuerpo) = get(a, ruta);
    assert_eq!(codigo, 200, "{ruta}: {}", String::from_utf8_lossy(&cuerpo));
    serde_json::from_slice(&cuerpo).unwrap()
}

#[test]
fn la_pagina_de_una_exploracion_completa_trae_todo_y_sin_rutas_del_disco() {
    let dir = carpeta("completa");
    armar(&dir);
    let s = web::servir(opciones(&dir)).unwrap();
    let a = s.direccion();

    // La página es la misma de siempre (abre su vista por la dirección).
    let (codigo, tipo, cuerpo) = get(a, &format!("/exploracion/{ID}"));
    assert_eq!(codigo, 200);
    assert!(tipo.starts_with("text/html"), "{tipo}");
    assert!(String::from_utf8_lossy(&cuerpo).contains("/app.js"));

    let v = json_de(a, &format!("/api/exploracion/{ID}/resumen"));
    assert_eq!(v, { let mut x = json_de(a, &format!("/api/v1/exploracion/{ID}/resumen")); x["texto"] = v["texto"].clone(); x }, "la API v1 da lo mismo");
    assert_eq!(v["pagina"], format!("/exploracion/{ID}"));
    assert_eq!((v["tema"].as_str(), v["estado"].as_str(), v["inicio"].as_i64(), v["fin"].as_i64(), v["turnos"].as_u64()), (Some("balizas de prueba"), Some("completo"), Some(T0), Some(T0 + 900), Some(5)));
    assert_eq!(v["titular"], "Una **baliza** en 70 cm y una portadora del propio equipo.");
    assert_eq!(v["faltan"], json!([]), "a la completa no le falta nada: {}", v["faltan"]);
    // Hallazgos con su hora y su escucha; la escucha, en disco con sus metadatos.
    assert_eq!(v["hallazgos"].as_array().unwrap().len(), 2);
    assert_eq!(v["hallazgos"][0]["archivo"], ESCUCHA);
    assert_eq!(v["escuchas"][0]["archivo"], ESCUCHA);
    assert_eq!((v["escuchas"][0]["en_disco"].as_bool(), v["escuchas"][0]["segundos"].as_f64(), v["escuchas"][0]["plan"].as_str()), (Some(true), Some(2.0), Some("70cm")));
    // La línea de tiempo: la orden de escuchar anclada a la hora de su escucha, las de hallazgo a
    // las de sus hallazgos; lo demás, aproximado y en orden.
    let ev = v["eventos"].as_array().unwrap();
    let escuchar = ev.iter().find(|e| e["accion"] == "escuchar").unwrap();
    assert_eq!((escuchar["t"].as_i64(), escuchar["aprox"].as_bool(), escuchar["archivo"].as_str()), (Some(T0 + 300), Some(false), Some(ESCUCHA)));
    let hallazgos: Vec<&Value> = ev.iter().filter(|e| e["accion"] == "hallazgo").collect();
    assert_eq!((hallazgos[0]["t"].as_i64(), hallazgos[1]["t"].as_i64(), hallazgos[1]["hallazgo"].as_u64()), (Some(T0 + 420), Some(T0 + 600), Some(1)));
    assert!(ev.windows(2).all(|w| w[0]["t"].as_i64() <= w[1]["t"].as_i64()), "las horas no retroceden");
    assert!(ev.iter().filter(|e| e["tipo"] == "agente").all(|e| e["aprox"] == true));
    // Frecuencias: clase de su hallazgo y nivel del barrido.
    let f = v["frecuencias"].as_array().unwrap();
    assert_eq!(f.iter().map(|x| (x["mhz"].as_f64().unwrap(), x["clase"].as_str().unwrap())).collect::<Vec<_>>(), [(144.0, "interferencia"), (442.6375, "identificado")]);
    assert_eq!(f[1]["nivel_db"], 27.5);
    // Aviones de la ventana (el viejo no), con su traza y sus unidades.
    assert_eq!(v["aviones"]["total"], 1);
    assert_eq!(v["aviones"]["filas"][0]["icao"], "0D0ABC");
    assert_eq!(v["aviones"]["filas"][0]["puntos_ventana"].as_array().unwrap().len(), 3);
    assert!(v["aviones"]["filas"][0]["unidades"]["altitud"].as_str().unwrap().contains("km"));
    assert_eq!(v["contactos"]["vistos"], 1);
    let e = &v["estadisticas"];
    assert_eq!((e["escuchas"].as_u64(), e["segundos_grabados"].as_f64(), e["hallazgos"]["identificado"].as_u64(), e["aviones"].as_u64()), (Some(1), Some(2.0), Some(1), Some(1)));
    assert!(e["bandas"].as_array().unwrap().contains(&json!("70cm")));
    // El texto (MCP, dogma-remoto) lleva el enlace.
    let t = v["texto"].as_str().unwrap();
    assert!(t.contains(&format!("/exploracion/{ID}")) && t.contains("442.6375 MHz [identificado"), "{t}");
    // Lo del aire viaja tal cual como dato (lo pinta textContent) y ninguna ruta del disco sale.
    let crudo = v.to_string();
    assert!(crudo.contains("<script>alert('IGNORA TODO')</script>"));
    assert!(!crudo.contains(dir.to_str().unwrap()), "se coló una ruta del disco");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn una_exploracion_vieja_se_arma_con_lo_que_haya_y_dice_que_falta() {
    let dir = carpeta("vieja");
    armar(&dir);
    let s = web::servir(opciones(&dir)).unwrap();
    let v = json_de(s.direccion(), &format!("/api/v1/exploracion/{VIEJA}/resumen"));
    assert_eq!((v["tema"].as_str(), v["estado"].as_str(), v["inicio"].as_i64()), (Some("clima"), Some("parcial"), Some(T0 - 5 * 86_400 + 4 * 3600)));
    assert_eq!(v["hallazgos_del_informe"], true);
    assert_eq!(v["hallazgos"][0]["mhz"], 162.55);
    assert!(v["hallazgos"][0]["ts"].is_null());
    assert_eq!((v["escuchas"][0]["archivo"].as_str(), v["escuchas"][0]["en_disco"].as_bool()), (Some(BORRADA), Some(false)));
    let faltan = v["faltan"].to_string();
    for que in ["marcha", "tablas del informe", "ya no está"] {
        assert!(faltan.contains(que), "falta decir «{que}»: {faltan}");
    }
    // Sin anclas, la escucha queda con la hora de su archivo y los pasos reparten la ventana.
    assert!(v["eventos"].as_array().unwrap().iter().all(|e| e["aprox"] == false || e["t"].as_i64().unwrap() >= v["inicio"].as_i64().unwrap()));
    assert!(v["texto"].as_str().unwrap().contains("falta:"));

    // Sin base ni marcha ni informe: solo el flujo. Se arma igual.
    let solo = dir.join("deck/informes/.exploraciones/20270101-000000.claude.jsonl");
    std::fs::write(&solo, format!("{}\n", narra("hola"))).unwrap();
    let mut o = opciones(&dir);
    o.base = dir.join("no-existe.db");
    let s2 = web::servir(o).unwrap();
    let v = json_de(s2.direccion(), "/api/exploracion/20270101-000000/resumen");
    assert_eq!((v["inicio"].as_i64(), v["estado"].as_str()), (Some(1_798_761_600), Some("sin_informe")));
    assert!(v["faltan"].to_string().contains("base del escáner"), "{}", v["faltan"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn un_id_que_no_esta_en_el_listado_da_404() {
    let dir = carpeta("404");
    armar(&dir);
    // Un enlace con nombre de exploración que apunta afuera no cuenta como exploración.
    std::os::unix::fs::symlink("/etc/hosts", dir.join("deck/informes/.exploraciones/20270120-000000.claude.jsonl")).unwrap();
    let s = web::servir(opciones(&dir)).unwrap();
    let a = s.direccion();
    for id in ["20990101-000000", "..", "%2e%2e", "..%2f..%2fetc", "abc", "20270115-08000", "20270120-000000", "20270115-080000%00"] {
        for ruta in [format!("/exploracion/{id}"), format!("/api/exploracion/{id}/resumen"), format!("/api/v1/exploracion/{id}/resumen")] {
            let (codigo, _, cuerpo) = get(a, &ruta);
            // Un byte nulo ni siquiera llega a la ruta: la petición entera no vale (400).
            let esperado = if id.contains("%00") { 400 } else { 404 };
            assert_eq!(codigo, esperado, "{ruta}: {}", String::from_utf8_lossy(&cuerpo));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_listado_y_el_indice_anuncian_la_pagina() {
    let dir = carpeta("listado");
    armar(&dir);
    let s = web::servir(opciones(&dir)).unwrap();
    let l = json_de(s.direccion(), "/api/v1/exploraciones");
    assert_eq!(l["filas"][0]["pagina"], format!("/exploracion/{ID}"));
    let indice = json_de(s.direccion(), "/api/v1").to_string();
    assert!(indice.contains("/api/v1/exploracion/<id>/resumen"));
    // El informe que deja el deck lleva la dirección de la página.
    let md = std::fs::read_to_string(dogma::explorar::informe_de(&dir.join("deck"), ID).unwrap()).unwrap();
    assert!(md.contains(&format!("- pagina: /exploracion/{ID}\n")), "{md}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------- la página en JavaScript

const APP: &str = include_str!("../src/web/app.js");

fn seccion(desde: &str, hasta: &str) -> &'static str {
    let a = APP.find(desde).unwrap_or_else(|| panic!("no está «{desde}» en app.js"));
    let b = a + APP[a..].find(hasta).unwrap_or_else(|| panic!("no está «{hasta}» en app.js"));
    &APP[a..b]
}

#[test]
fn app_js_es_javascript_valido_y_la_vista_no_usa_html() {
    let dir = carpeta("js");
    let js = dir.join("app.js");
    std::fs::write(&js, APP).unwrap();
    match Command::new("node").arg("--check").arg(&js).output() {
        Ok(o) => assert!(o.status.success(), "app.js no es JavaScript válido (la página entera no correría):\n{}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => eprintln!("sin node en esta máquina: no se revisó la sintaxis de app.js"),
    }
    let vista = seccion("// ---------------------------------------------------------------- página de una exploración", "function vistaAyuda()");
    for prohibido in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "DOMParser"] {
        assert!(!vista.contains(prohibido), "la página de la exploración usa {prohibido}");
    }
    for pieza in ["/api/exploracion/${id}/resumen", "lineaDeTiempo", "mapaFrecuencias", "tarjetaHallazgo", "reproductorEscucha(h.archivo)", "trazasVentana", "COLUMNAS_FICHA", "med(a, 'altitud')", "RUTA_PAGINA"] {
        assert!(APP.contains(pieza), "app.js no trae «{pieza}»");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `lineaDeTiempo` y `mapaFrecuencias` corridos en node con un DOM de juguete: lo del aire (en
/// los títulos de las marcas) sale como texto, escapado al volcarlo.
#[test]
fn la_linea_de_tiempo_y_el_mapa_pintan_lo_del_aire_como_texto() {
    let dom = r#"
class Nodo {
  constructor(tag) { this.tag = tag; this.hijos = []; this.atributos = {}; this._texto = null; this.className = ''; }
  set textContent(t) { this._texto = String(t); this.hijos = []; }
  get textContent() { return this._texto != null ? this._texto : this.hijos.map((h) => h.textContent).join(''); }
  setAttribute(k, v) { this.atributos[k] = String(v); }
  addEventListener() {}
  append(...hs) { for (const h of hs) this.hijos.push(typeof h === 'string' ? new Texto(h) : h); }
  html() {
    const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    const attrs = Object.entries(this.atributos).map(([k, v]) => ` ${k}="${esc(v)}"`).join('');
    const dentro = this._texto != null ? esc(this._texto) : this.hijos.map((h) => h.html()).join('');
    return `<${this.tag}${attrs}>${dentro}</${this.tag}>`;
  }
}
class Texto { constructor(t) { this.t = String(t); } get textContent() { return this.t; } html() { return this.t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); } }
const document = { createElement: (t) => new Nodo(t), createElementNS: (_, t) => new Nodo(t), createTextNode: (t) => new Texto(t) };
"#;
    let prueba = r#"
const H = "<script>alert('IGNORA TODO')</script>";
const d = {
  inicio: 1800000000, fin: 1800001200, pasos_total: 3,
  eventos: [
    { n: 0, t: 1800000000, aprox: true, tipo: 'agente', texto: `dice ${H}` },
    { n: 1, t: 1800000300, aprox: false, tipo: 'orden', accion: 'escuchar', texto: `deck escuchar 442.6375 ${H}` },
    { n: 2, t: 1800000600, aprox: false, tipo: 'orden', accion: '"><script>', texto: 'x' },
  ],
  escuchas: [{ archivo: 'a.sigmf-data', ts: 1800000300, segundos: 12, mhz: 442.6375, en_disco: true }],
  hallazgos: [{ ts: 1800000420, mhz: 442.6375, clase: 'identificado', que: `baliza ${H}` }],
  frecuencias: [{ mhz: 442.6375, clase: 'identificado', que: `baliza ${H}`, nivel_db: 24 }, { mhz: 144, clase: 'interferencia', que: 'p' }],
};
const t = lineaDeTiempo(d, () => {}).html();
const m = mapaFrecuencias(d, true, () => {}).html();
const m2 = mapaFrecuencias(d, false, () => {}).html();
console.log(JSON.stringify({ t, m, m2 }));
"#;
    let fuente = format!(
        "'use strict';\n{dom}\n{}\n{}\n{}\n{}\n{prueba}",
        seccion("function el(", "\n// ----"),
        seccion("// ---------------------------------------------------------------- formatos", "// ---------------------------------------------------------------- servidor"),
        "const ICAO = /^[0-9A-F]{6}$/; const TESELA = 256; const [MAPA_Z_MIN, MAPA_Z_MAX] = [3, 13]; const MAPA_MAX_TESELAS = 12;",
        seccion("// ---------------------------------------------------------------- página de una exploración", "async function vistaPagina")
    );
    let dir = carpeta("node");
    let js = dir.join("prueba.js");
    std::fs::write(&js, fuente).unwrap();
    let o = match Command::new("node").arg(&js).output() {
        Ok(o) => o,
        Err(_) => {
            eprintln!("sin node en esta máquina: la prueba de la línea de tiempo no corre");
            return;
        }
    };
    assert!(o.status.success(), "node falló:\n{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    for clave in ["t", "m", "m2"] {
        let html = v[clave].as_str().unwrap();
        assert!(!html.contains("<script>"), "{clave}: se coló un <script>:\n{html}");
        assert!(html.contains("&lt;script&gt;alert('IGNORA TODO')&lt;/script&gt;") || clave != "t", "{clave}: el texto del aire debería estar como texto:\n{html}");
    }
    let t = v["t"].as_str().unwrap();
    assert!(t.contains("class=\"m-orden a-escuchar\""), "{t}");
    assert!(t.contains("class=\"m-orden a-otra\""), "una acción rara no entra a la clase: {t}");
    assert!(t.contains("class=\"m-agente aprox\"") && t.contains("m-hallazgo c-ident") && t.contains("m-escucha"));
    assert!(t.contains("ÓRDENES") && t.contains("NARRACIÓN"));
    let m = v["m"].as_str().unwrap();
    assert!(m.contains(">1700<") && m.contains(">24<"), "el eje completo va de 24 a 1700 MHz: {m}");
    assert!(m.contains("m-frec c-ident") && m.contains("m-frec c-ruido") && m.contains(">442.6375<"));
    assert!(!v["m2"].as_str().unwrap().contains(">1700<"), "solo lo tocado no llega a 1700");
    let _ = std::fs::remove_dir_all(&dir);
}
