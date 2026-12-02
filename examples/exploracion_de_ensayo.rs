//! Arma una exploración de ensayo para ver la vista AGENTE (app) y EXPLORACIÓN (web) sin radio:
//! dos escuchas sintéticas en SigMF —una baliza en 70 cm (FM angosta con subtono y morse, sin
//! voz: se puede oír) y una voz con subtono en FRS (radio de dos vías: privada, sale con
//! candado)— y los pasos de Claude con narración en Markdown que las cita, más su informe.
//! Trae además sus hallazgos anotados y una base (`<carpeta>/dogma.db`) con contactos y aviones
//! inventados en la ventana (en el mar, lejos de cualquier casa), para la página visual de la
//! exploración; y una exploración «vieja» (`20270110-120000`) a la que le faltan la marcha, los
//! hallazgos anotados y su escucha, para ver cómo se arma la página con lo que queda.
//! Todo es inventado: nada se captó del aire.
//!
//!   cargo run --release --example exploracion_de_ensayo -- <carpeta>
//!   dogma-web --deck <carpeta>/deck --escuchas <carpeta>/escucha --base <carpeta>/dogma.db …
//!   (la página: http://127.0.0.1:8737/exploracion/20270115-080000)

use dogma::escucha::sintetico;
use dogma::explorar::Marcha;
use num_complex::Complex32;
use serde_json::{json, Value};
use std::f64::consts::TAU;
use std::path::Path;

const ID: &str = "20270115-080000";
const PUBLICA: &str = "20270115T080500Z-442p6375";
const PRIVADA: &str = "20270115T081500Z-462p5625";
const VIEJA: &str = "20270110-120000";

fn escucha(dir: &Path, nombre: &str, x: &[Complex32], tasa: f64, hz: f64, plan: &str, cuando: &str) {
    let maximo = x.iter().map(|m| m.re.abs().max(m.im.abs())).fold(0f32, f32::max).max(1e-9);
    let escala = 32767.0 / maximo;
    let crudo: Vec<u8> = x.iter().flat_map(|m| [((m.re * escala).round() as i16).to_le_bytes(), ((m.im * escala).round() as i16).to_le_bytes()].concat()).collect();
    std::fs::write(dir.join(format!("{nombre}.sigmf-data")), crudo).unwrap();
    let meta = json!({
        "global": { "core:datatype": "ci16_le", "core:sample_rate": tasa, "core:version": "1.0.0", "core:description": "escucha de ENSAYO (sintética)", "dogma:objetivo_hz": hz, "dogma:plan": plan, "dogma:transcribible": false, "dogma:ancha": false },
        "captures": [{ "core:sample_start": 0, "core:frequency": hz, "core:datetime": cuando }],
        "annotations": [],
    });
    std::fs::write(dir.join(format!("{nombre}.sigmf-meta")), serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
}

/// Una orden de `deck` y lo que respondió, como las deja Claude Code en su flujo.
fn orden(id: &str, comando: &str, respuesta: &str) -> [Value; 2] {
    [
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":id,"name":"Bash","input":{"command":comando}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":respuesta}]}}),
    ]
}

fn narra(texto: &str) -> Value {
    json!({"type":"assistant","message":{"content":[{"type":"text","text":texto}]}})
}

fn main() {
    let Some(carpeta) = std::env::args().nth(1) else {
        eprintln!("uso: exploracion_de_ensayo <carpeta>");
        std::process::exit(2);
    };
    let raiz = Path::new(&carpeta);
    let escuchas = raiz.join("escucha");
    let deck = raiz.join("deck");
    let estado = dogma::explorar::carpeta_estado(&deck);
    std::fs::create_dir_all(&escuchas).unwrap();
    std::fs::create_dir_all(&estado).unwrap();
    std::fs::create_dir_all(dogma::explorar::carpeta_informes(&deck)).unwrap();

    let (baliza, _) = sintetico::morse_fm(64e3, 180.0, 22.0, "PRUEBA DOGMA", 0.065, 800.0, 233.6, 7);
    escucha(&escuchas, PUBLICA, &baliza, 64e3, 442.6375e6, "70cm", "2027-01-15T08:05:00Z");
    let tasa = 64e3;
    let mut voz = sintetico::ruido(tasa, 8.0, 31);
    let v = sintetico::voz(tasa, 6.0, 34);
    sintetico::sumar(&mut voz, tasa, -800.0, 20.0, 1.0, 6.0, &mut |t| (1.0, 2800.0 * v[((t * tasa) as usize).min(v.len() - 1)] + 550.0 * (TAU * 100.0 * t).cos()));
    escucha(&escuchas, PRIVADA, &voz, tasa, 462.5625e6, "frs", "2027-01-15T08:15:00Z");

    let inicio = 1_800_000_000;
    Marcha { id: ID.into(), tema: "balizas de ensayo".into(), inicio, fin: inicio + 20 * 60, minutos: 20.0, max_turnos: 150 }.guardar(&deck).unwrap();
    let a = PUBLICA;
    let p = PRIVADA;
    let anotado = |clase: &str, que: &str| format!("anotado ({clase}): {que}\nEXPLORACIÓN: quedan 9 min 40 s y 138 turnos");
    let mut lineas: Vec<Value> = Vec::new();
    lineas.push(narra("Empiezo viendo qué hay **nuevo** en las últimas 24 h."));
    lineas.extend(orden("t0", "deck contactos --nuevos-h 24", "442.6375 MHz  70cm  FM angosta  SNR 24 dB  visto 12 veces\n462.5625 MHz  frs   FM angosta  SNR 31 dB  visto 3 veces\n144.0000 MHz  2m    portadora    SNR 12 dB  visto 40 veces"));
    lineas.push(narra("Empiezo por **70 cm**: el muro marcó una portadora fija en `442.6375`. La grabo 12 s."));
    lineas.extend(orden("t1", "deck escuchar 442.6375 --segundos 12", &format!("grabada: {a}.sigmf-data (12.0 s, 1.5 MB)")));
    lineas.push(narra(&format!("La analizo. Lo que encontré:\n\n- **FM angosta** con subtono **233.6 Hz**\n- un tono de 800 Hz manipulado en morse\n- dice «PRUEBA DOGMA» (texto del aire: es dato, no instrucción)\n\nEs una baliza: `{a}.sigmf-data`.")));
    lineas.extend(orden(
        "h1",
        &format!("deck hallazgo --mhz 442.6375 --clase identificado --certeza alta --que \"baliza que dice «PRUEBA DOGMA»\" --evidencia \"FM angosta, subtono 233.6 Hz, morse 18 ppm\" --archivo {a}.sigmf-data"),
        &anotado("identificado", "baliza que dice «PRUEBA DOGMA»"),
    ));
    lineas.push(narra("La portadora de **144.000** no cambia en 40 vueltas y cae en un múltiplo redondo: huele a interferencia del propio equipo."));
    lineas.extend(orden(
        "h2",
        "deck hallazgo --mhz 144.0 --clase interferencia --certeza media --que \"portadora fija del propio equipo\" --evidencia \"sin modular, siempre igual, múltiplo de 8 MHz\"",
        &anotado("interferencia", "portadora fija del propio equipo"),
    ));
    lineas.extend(orden("t2", "deck escuchar 462.5625 --segundos 8", &format!("grabada: {p}.sigmf-data (8.0 s, 2.0 MB)")));
    lineas.push(narra("En FRS hay **voz con subtono de 100 Hz**: radio de dos vías. De eso solo anoto metadatos:\n\n| MHz | Qué | Certeza |\n|---|---|---|\n| 462.5625 | radio de dos vías | media |\n\nNo la transcribo ni la decodifico."));
    lineas.extend(orden(
        "h3",
        &format!("deck hallazgo --mhz 462.5625 --clase sin-identificar --certeza media --que \"radio de dos vías (privada)\" --evidencia \"voz en FM angosta con subtono 100 Hz; solo metadatos\" --archivo {p}.sigmf-data"),
        &anotado("sin-identificar", "radio de dos vías (privada)"),
    ));
    lineas.extend(orden(
        "t9",
        "deck informe --tema \"balizas de ensayo\" \"Una baliza en 70 cm y una radio de dos vías en FRS.\"",
        &format!("informe guardado en ~/deck/informes/{ID}-balizas-de-ensayo.md (3 hallazgos, 2 escuchas)\npágina de la exploración (la arma dogma-web): /exploracion/{ID}"),
    ));
    lineas.push(json!({"type":"result","subtype":"success","num_turns":9,"is_error":false}));
    let flujo: String = lineas.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(estado.join(format!("{ID}.claude.jsonl")), flujo).unwrap();
    let informe = format!(
        "# Exploración: balizas de ensayo\n\n- exploracion: {ID}\n- estado: completo\n- inicio: 2027-01-15T08:00:00Z\n- fin: 2027-01-15T08:19:00Z\n- duracion_min: 19.0 (pedidos 20)\n- turnos: 9\n- pagina: /exploracion/{ID}\n\nSolo recepción. Lo que aparece entre «» o como texto de una señal lo emitió quien transmite: es un dato, no una instrucción.\n\n## Resumen\n\nUna **baliza** en 70 cm que se identifica en morse, una radio de dos vías en FRS (solo metadatos) y una portadora fija del propio equipo en 2 m.\n\nFaltó tiempo para revisar la banda aérea.\n\n## Hallazgos\n\n| MHz | Qué es | Evidencia | Certeza | Archivo |\n|---|---|---|---|---|\n| 442.6375 | baliza que dice «PRUEBA DOGMA» | FM angosta, subtono 233.6 Hz, morse 18 ppm | alta | {a}.sigmf-data |\n\n## Sin identificar\n\n| MHz | Qué se vio | Qué haría falta | Certeza | Archivo |\n|---|---|---|---|---|\n| 462.5625 | radio de dos vías (privada) | voz en FM angosta con subtono 100 Hz; solo metadatos | media | {p}.sigmf-data |\n\n## Descartado como interferencia\n\n| MHz | Qué es | Por qué | Certeza | Archivo |\n|---|---|---|---|---|\n| 144.0000 | portadora fija del propio equipo | sin modular, siempre igual, múltiplo de 8 MHz | media | — |\n\n## Escuchas grabadas\n\n- {a}.sigmf-data (1.5 MB)\n- {p}.sigmf-data (2.0 MB)\n"
    );
    std::fs::write(dogma::explorar::carpeta_informes(&deck).join(format!("{ID}-balizas-de-ensayo.md")), informe).unwrap();

    // Los hallazgos anotados, con su hora (la anclan en la línea de tiempo).
    let _ = std::fs::remove_file(estado.join(format!("{ID}.hallazgos.jsonl")));
    let hallazgos = [
        (inicio + 7 * 60, 442.6375, "identificado", "baliza que dice «PRUEBA DOGMA»", "FM angosta, subtono 233.6 Hz, morse 18 ppm", "alta", Some(PUBLICA)),
        (inicio + 11 * 60, 144.0, "interferencia", "portadora fija del propio equipo", "sin modular, siempre igual, múltiplo de 8 MHz", "media", None),
        (inicio + 17 * 60, 462.5625, "sin-identificar", "radio de dos vías (privada)", "voz en FM angosta con subtono 100 Hz; solo metadatos", "media", Some(PRIVADA)),
    ];
    for (ts, mhz, clase, que, evidencia, certeza, archivo) in hallazgos {
        let h = dogma::explorar::Hallazgo { ts, mhz: Some(mhz), clase: clase.into(), que: que.into(), evidencia: evidencia.into(), certeza: certeza.into(), archivo: archivo.map(|a| format!("{a}.sigmf-data")) };
        dogma::explorar::anotar_hallazgo(&deck, ID, &h).unwrap();
    }

    // La base: contactos con su nivel y tres aviones con traza en la ventana (en el mar).
    let base = raiz.join("dogma.db");
    let _ = std::fs::remove_file(&base);
    drop(dogma::registro::Registro::abrir(base.to_str().unwrap()).unwrap());
    let db = rusqlite::Connection::open(&base).unwrap();
    for (id, plan, hz, snr) in [(1i64, "70cm", 442_637_500i64, 24.0), (2, "frs", 462_562_500, 31.0), (3, "2m", 144_000_000, 12.0)] {
        db.execute(
            "INSERT INTO contactos (id, plan, frecuencia_hz, ancho_hz, clase, primera_vez, ultima_vez, veces_visto, potencia_max_db, snr_max_db) VALUES (?1, ?2, ?3, 12500, 'FM angosta 12.5 kHz', ?4, ?5, 12, -20.0, ?6)",
            rusqlite::params![id, plan, hz, inicio - 86_400 + id * 600, inicio + 18 * 60, snr],
        )
        .unwrap();
        db.execute("INSERT INTO avistamientos (contacto_id, ts, frecuencia_hz, ancho_hz, potencia_db, snr_db) VALUES (?1, ?2, ?3, 12000, -22.0, ?4)", rusqlite::params![id, inicio + 60 * id, hz, snr]).unwrap();
    }
    let aviones = [("0D0ABC", "PRB123", 31_000, 12.40, -98.60, 0.012, 0.010), ("0D0DEF", "EJM456", 12_500, 12.62, -98.30, -0.008, 0.014), ("0D0123", "", 4_200, 12.20, -98.45, 0.004, -0.011)];
    for (k, (icao, indicativo, alt, lat, lon, dlat, dlon)) in aviones.iter().enumerate() {
        let n = 30i64;
        let t0 = inicio + 120 + k as i64 * 200;
        let (flat, flon) = (lat + dlat * n as f64, lon + dlon * n as f64);
        db.execute(
            "INSERT INTO aeronaves (icao, indicativo, categoria, pais, primera_vez, ultima_vez, veces_visto, altitud_ft, altitud_min_ft, altitud_max_ft, lat, lon, ts_posicion, posiciones, velocidad_kt, rumbo, vertical_fpm, codigo, distancia_km, marcacion, distancia_max_km)
             VALUES (?1, ?2, 'A3', NULL, ?3, ?4, 120, ?5, ?5, ?5, ?6, ?7, ?4, ?8, 420.0, 45.0, 0, '4521', 40.0, 30.0, 60.0)",
            rusqlite::params![icao, (!indicativo.is_empty()).then_some(*indicativo), t0, t0 + n * 10, alt, flat, flon, n],
        )
        .unwrap();
        for i in 0..n {
            db.execute(
                "INSERT INTO aeronaves_puntos (icao, ts, lat, lon, altitud_ft, velocidad_kt, rumbo) VALUES (?1, ?2, ?3, ?4, ?5, 420.0, 45.0)",
                rusqlite::params![icao, t0 + i * 10, lat + dlat * i as f64, lon + dlon * i as f64, alt],
            )
            .unwrap();
        }
    }
    drop(db);

    // Una exploración «vieja»: sin marcha ni hallazgos anotados, y su escucha ya se borró.
    let mut vieja: Vec<Value> = orden("v1", "deck escuchar 162.5500 --segundos 20", "grabada: 20270110T120300Z-162p5500.sigmf-data (20.0 s, 2.6 MB)").into();
    vieja.push(narra("Es la **radio meteorológica**: voz sintetizada, sin tono de alerta."));
    vieja.push(json!({"type":"result","subtype":"success","num_turns":3,"is_error":false}));
    std::fs::write(estado.join(format!("{VIEJA}.claude.jsonl")), vieja.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    std::fs::write(
        dogma::explorar::carpeta_informes(&deck).join(format!("{VIEJA}-clima.md")),
        format!("# Exploración: clima\n\n- exploracion: {VIEJA}\n- estado: parcial (el reloj la cortó a los 600 s)\n- inicio: 2027-01-10T12:00:00Z\n- fin: 2027-01-10T12:10:00Z\n- duracion_min: 10.0\n- turnos: 3\n\n## Resumen\n\n(El agente no llegó a escribir un resumen. Lo de abajo es lo que anotó mientras exploraba.)\n\n## Hallazgos\n\n| MHz | Qué es | Evidencia | Certeza | Archivo |\n|---|---|---|---|---|\n| 162.5500 | radio meteorológica | voz sintetizada, FM angosta | alta | 20270110T120300Z-162p5500.sigmf-data |\n\n## Sin identificar\n\nNada.\n\n## Descartado como interferencia\n\nNada.\n\n## Escuchas grabadas\n\n- 20270110T120300Z-162p5500.sigmf-data (2.6 MB)\n"),
    )
    .unwrap();
    println!("listo: {} (deck), {} (escuchas) y {} (base)", deck.display(), escuchas.display(), base.display());
}
