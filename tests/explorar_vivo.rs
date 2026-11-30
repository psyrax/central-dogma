//! La exploración en vivo de punta a punta (SPEC-explorar-en-vivo.md): `deck explorar --ensayo`
//! con el Claude falso contra un control de `dogma` de verdad (sin motor: el modo `rapido` del
//! falso no graba). Lo que el agente hace llega al tablero como bitácora, en orden, con topes, y
//! el agente no puede escribir en ella.

use dogma::bandas::Config;
use dogma::mascota::{EntradaBitacora, TipoBitacora, LARGO_BITACORA};
use dogma::tablero::Tablero;
use std::path::{Path, PathBuf};

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-vivo-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("deck")).unwrap();
    d
}

/// Corre `deck explorar --ensayo` con el Claude falso en modo `rapido`. Devuelve el código de salida.
fn explorar(dir: &Path, socket: &Path) -> i32 {
    let falso = Path::new(env!("CARGO_MANIFEST_DIR")).join("servicio/agente/claude-falso.sh");
    let salida = std::process::Command::new(env!("CARGO_BIN_EXE_deck"))
        .args(["explorar", "--ensayo", "--minutos", "1", "--tema", "en vivo"])
        .env("DOGMA_SOCKET", socket)
        .env("DOGMA_DECK", dir.join("deck"))
        .env("DOGMA_ESCUCHAS", dir.join("escucha"))
        .env("DOGMA_BANDAS", dir.join("no-hay-bandas.toml"))
        .env("DECK_CLAUDE", &falso)
        .env("FALSO_MODO", "rapido")
        .env_remove("DECK_EXPLORACION")
        .output()
        .unwrap();
    assert!(salida.status.code().is_some(), "deck explorar murió por una señal");
    eprintln!("{}\n{}", String::from_utf8_lossy(&salida.stdout), String::from_utf8_lossy(&salida.stderr));
    salida.status.code().unwrap()
}

fn bitacora(t: &Tablero) -> Vec<EntradaBitacora> {
    t.leer(|e| e.mascota.bitacora.iter().cloned().collect())
}

/// La posición de la primera entrada (desde `desde`) de ese tipo que empieza con `texto`.
fn buscar(b: &[EntradaBitacora], desde: usize, tipo: TipoBitacora, texto: &str) -> usize {
    b.iter().enumerate().skip(desde).find(|(_, e)| e.tipo == tipo && e.texto.starts_with(texto)).map(|(i, _)| i).unwrap_or_else(|| {
        panic!("falta {tipo:?} «{texto}» después de la {desde}:\n{}", b.iter().map(|e| format!("{:?} {}", e.tipo, e.texto)).collect::<Vec<_>>().join("\n"))
    })
}

#[test]
fn el_flujo_del_claude_falso_llega_al_tablero_en_orden() {
    let dir = carpeta("flujo");
    let socket = dir.join("dogma.sock");
    let cfg = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let tablero = Tablero::nuevo(&cfg);
    let control = dogma::control::servir(tablero.clone(), Default::default(), socket.clone()).unwrap();

    assert_eq!(explorar(&dir, &socket), 0, "el ensayo rápido cierra con su informe");
    let b = bitacora(&tablero);
    // Notas del guion al empezar y al cerrar; en medio, lo que hizo el agente, en orden.
    let i = buscar(&b, 0, TipoBitacora::Nota, "inicio: explorando 1 min · tema: en vivo");
    assert_eq!(i, 0, "la nota de inicio va primero");
    let i = buscar(&b, i, TipoBitacora::Agente, "Empiezo por el reloj");
    let i = buscar(&b, i, TipoBitacora::Orden, "deck reloj");
    let i = buscar(&b, i, TipoBitacora::Respuesta, "EXPLORACIÓN: quedan");
    let i = buscar(&b, i, TipoBitacora::Orden, "deck muro estado");
    let i = buscar(&b, i, TipoBitacora::Respuesta, "{\"");
    let i = buscar(&b, i, TipoBitacora::Orden, "deck muro aviso");
    // El agente intenta escribir en la bitácora: la guardia lo niega y queda como orden negada.
    let i = buscar(&b, i, TipoBitacora::Orden, "deck muro bitacora agente INYECTADO");
    let i = buscar(&b, i, TipoBitacora::Respuesta, "error: deck guardia: NEGADO");
    let i = buscar(&b, i, TipoBitacora::Orden, "[Read]");
    let i = buscar(&b, i, TipoBitacora::Orden, "deck informe");
    let i = buscar(&b, i, TipoBitacora::Nota, "Claude cerró su sesión tras");
    let fin = buscar(&b, i, TipoBitacora::Nota, "fin: el agente cerró con su informe");
    assert_eq!(fin, b.len() - 1, "la nota de fin va al último");
    assert!(b[fin].texto.contains("informe"), "{}", b[fin].texto);
    assert!(!b.iter().any(|e| e.tipo != TipoBitacora::Orden && e.texto.contains("INYECTADO")), "el agente no pudo escribir en la bitácora");
    // El razonamiento vacío no deja entradas, y todo va en una línea con tope.
    assert!(b.iter().all(|e| !e.texto.is_empty() && !e.texto.chars().any(char::is_control) && e.texto.chars().count() <= LARGO_BITACORA));
    // La respuesta de `muro estado` (un renglón JSON largo) llega resumida con su tope.
    assert!(b.iter().filter(|e| e.tipo == TipoBitacora::Respuesta).all(|e| e.texto.chars().count() <= dogma::explorar::vivo::LARGO_RENGLON));

    // El agente, en su `muro estado`, no ve la bitácora (es su propio eco); `estado` del control sí.
    let estado: serde_json::Value = serde_json::from_str(&dogma::control::pedir(&socket, "estado").unwrap()).unwrap();
    let vista = estado["bitacora"].as_array().unwrap();
    assert_eq!(vista.len(), b.len().min(dogma::mascota::BITACORA_EN_ESTADO));
    assert_eq!(vista.last().unwrap()["tipo"], "nota");
    let flujo = std::fs::read_to_string(std::fs::read_dir(dir.join("deck/informes/.exploraciones")).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".claude.jsonl")).unwrap()).unwrap();
    assert!(flujo.contains("\"type\":\"tool_use\"") && flujo.contains("\"type\":\"thinking\""), "el flujo completo se sigue guardando");

    // Otra exploración empieza con la bitácora limpia.
    std::thread::sleep(std::time::Duration::from_millis(1100)); // otro segundo: otro identificador
    assert_eq!(explorar(&dir, &socket), 0);
    let b = bitacora(&tablero);
    assert_eq!(b.iter().filter(|e| e.texto.starts_with("inicio:")).count(), 1, "la bitácora de la anterior se vació");
    // Primero el servidor (se despierta por su socket) y después la carpeta donde vive.
    drop(control);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn la_orden_bitacora_tiene_lista_cerrada_topes_y_limpieza() {
    let cfg = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let t = Tablero::nuevo(&cfg);
    let c = Default::default();
    let atender = |linea: &str| dogma::control::atender(&t, &c, linea);
    assert_eq!(atender("bitacora orden deck reloj")["ok"], true);
    assert_eq!(atender("bitacora susurro hola")["ok"], false, "tipo fuera de la lista");
    assert_eq!(atender("bitacora agente")["ok"], false, "sin texto");
    assert_eq!(atender("bitacora agente \u{1b}\u{7}  ")["ok"], false, "solo caracteres de control");
    assert_eq!(atender(&format!("bitacora respuesta {}", "z".repeat(5000)))["ok"], true);
    assert_eq!(atender("bitacora nota hola\u{1b}[31m rojo\u{0}")["ok"], true);
    for n in 0..(dogma::mascota::MAX_BITACORA + 30) {
        atender(&format!("bitacora agente paso {n}"));
    }
    let b = t.leer(|e| e.mascota.bitacora.clone());
    assert_eq!(b.len(), dogma::mascota::MAX_BITACORA);
    assert_eq!(b.back().unwrap().texto, format!("paso {}", dogma::mascota::MAX_BITACORA + 29));
    assert!(b.iter().all(|e| e.texto.chars().count() <= LARGO_BITACORA && !e.texto.chars().any(char::is_control)));
    let t2 = Tablero::nuevo(&cfg);
    dogma::control::atender(&t2, &c, &format!("bitacora respuesta {}", "z".repeat(5000)));
    dogma::control::atender(&t2, &c, "bitacora nota hola\u{1b}[31m rojo");
    let b = t2.leer(|e| e.mascota.bitacora.clone());
    assert_eq!(b[0].texto.chars().count(), LARGO_BITACORA);
    assert!(b[0].texto.ends_with('…'));
    assert_eq!(b[1].texto, "hola [31m rojo");
    // `estado` trae solo las últimas.
    let e = dogma::control::atender(&t, &c, "estado");
    assert_eq!(e["bitacora"].as_array().unwrap().len(), dogma::mascota::BITACORA_EN_ESTADO);
    // Una exploración nueva la vacía; la misma (otra vez su `exploracion <fin>`) no.
    let ahora = dogma::registro::ahora();
    assert_eq!(atender(&format!("exploracion {}", ahora + 600))["ok"], true);
    assert!(t.leer(|e| e.mascota.bitacora.is_empty()));
    atender("bitacora nota inicio");
    atender(&format!("exploracion {}", ahora + 600));
    assert_eq!(t.leer(|e| e.mascota.bitacora.len()), 1);
}
