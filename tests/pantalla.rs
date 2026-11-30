//! El muro a cada tamaño de pantalla, dibujado sin abrir ninguna ventana.
//!
//! Por cada tamaño de la tabla del SPEC (`SPEC-pantalla-adaptable.md`) y cada vista se comprueba,
//! con un estado de ejemplo de nombres largos, que ningún texto se sale de la pantalla ni de su
//! panel, que ninguno queda cortado y que no hay dos encimados. Los datos son inventados.
#![cfg(feature = "pantalla")]

use dogma::ajustes::{Ajustes, Panel, Vigentes};
use dogma::bandas::Config;
use dogma::catalogo::Catalogo;
use dogma::pantalla::{clase_de, estado_ejemplo, Banco, Cuadro, VISTAS};
use dogma::tablero::Fase;
use eframe::egui::Rect;

/// Los tamaños del SPEC.
const TAMANOS: [(f32, f32); 11] = [
    (800.0, 480.0),
    (1024.0, 600.0),
    (1024.0, 768.0),
    (1280.0, 1024.0),
    (1280.0, 720.0),
    (1280.0, 800.0),
    (1920.0, 1080.0),
    (1920.0, 720.0),
    (2560.0, 1080.0),
    (768.0, 1024.0),
    (1080.0, 1920.0),
];

/// Letra más chica que se acepta, en píxeles (los rótulos de 13 unidades a la escala mínima).
const LETRA_MINIMA_PX: f32 = 9.5;

fn banco() -> Banco {
    let cfg = Config::de_texto(include_str!("../bandas.toml")).expect("bandas.toml del repo debe ser válido");
    let catalogo = Catalogo::de_texto(include_str!("../catalogo.toml")).expect("catalogo.toml del repo debe ser válido");
    let vigentes = Vigentes::de(&cfg, 12.0);
    let panel = Panel::nuevo("/home/ejemplo/.config/dogma/ajustes.toml".into(), Ajustes::default(), vigentes.clone(), vigentes, String::new());
    Banco::nuevo(&cfg, catalogo, panel)
}

fn dentro(chico: Rect, grande: Rect, holgura: f32) -> bool {
    grande.expand(holgura).contains_rect(chico)
}

/// Lo que está mal en un cuadro, en palabras.
fn fallas(c: &Cuadro, con_encimados: bool) -> Vec<String> {
    let mut f = Vec::new();
    for t in &c.textos {
        if !dentro(t.caja, c.pantalla, 1.0) {
            f.push(format!("fuera de la pantalla: «{}» {:?}", t.texto, t.caja));
        } else if !dentro(t.caja, t.recorte, 1.0) {
            f.push(format!("cortado por su recorte: «{}» {:?} en {:?}", t.texto, t.caja, t.recorte));
        }
        // Su panel es el más chico que contiene su centro.
        let panel = c.paneles.iter().filter(|p| p.contains(t.caja.center())).min_by(|a, b| a.area().total_cmp(&b.area()));
        if let Some(p) = panel {
            if !dentro(t.caja, *p, 2.0) {
                f.push(format!("fuera de su panel: «{}» {:?} en {:?}", t.texto, t.caja, p));
            }
        }
        if t.letra_px < LETRA_MINIMA_PX && c.escala_legible {
            f.push(format!("letra de {:.1} px: «{}»", t.letra_px, t.texto));
        }
    }
    if con_encimados {
        for (i, a) in c.textos.iter().enumerate() {
            for b in &c.textos[i + 1..] {
                let cruce = a.caja.intersect(b.caja);
                if cruce.width() > 1.5 && cruce.height() > 1.5 {
                    f.push(format!("encimados: «{}» {:?} y «{}» {:?}", a.texto, a.caja, b.texto, b.caja));
                }
            }
        }
    }
    f
}

fn revisar(agente: bool) {
    let mut banco = banco();
    let mut malas = Vec::new();
    let mut cuadros = 0;
    for (ancho, alto) in TAMANOS {
        for vista in VISTAS {
            let e = estado_ejemplo(vista == "senal");
            let c = banco.cuadro(ancho, alto, vista, agente, &e);
            assert!(c.textos.len() > 8, "{ancho}x{alto} {vista}: casi no se dibujó texto ({})", c.textos.len());
            cuadros += 1;
            for falla in fallas(&c, true) {
                malas.push(format!("{ancho}x{alto} {vista}{}: {falla}", if agente { " (con agente)" } else { "" }));
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas en {cuadros} cuadros:\n{}", malas.len(), malas.join("\n"));
}

#[test]
fn ningun_texto_encimado_cortado_ni_fuera_de_su_panel() {
    revisar(false);
}

#[test]
fn con_el_panel_del_agente_abierto_tampoco() {
    revisar(true);
}

/// El cartel de fallo tapa el cuerpo a propósito: ahí solo se pide que nada se salga ni se corte.
#[test]
fn el_cartel_de_fallo_cabe_en_todos_los_tamanos() {
    let mut banco = banco();
    let mut malas = Vec::new();
    let mut con_encimados = 0;
    for (ancho, alto) in TAMANOS {
        let mut e = estado_ejemplo(false);
        e.fase = Fase::Fallo("SIN RADIO: no se encontró ningún receptor RTL-SDR conectado.\nRevisa el cable USB y que el dongle tenga corriente; luego espera el reintento.".into());
        let mensaje = match &e.fase {
            Fase::Fallo(m) => m.clone(),
            _ => unreachable!(),
        };
        let c = banco.cuadro(ancho, alto, "espectro", false, &e);
        // Se anotan en orden: los paneles del cuerpo, el cartel y el pie.
        let cartel = c.paneles[c.paneles.len() - 2];
        let del_cartel = |t: &str| mensaje.contains(t) || ["SIN RADIO", "NO SIGNAL PATH", "受信不能"].contains(&t) || t.starts_with("SE REINTENTA");
        let mut vistos = 0;
        for t in &c.textos {
            if !dentro(t.caja, c.pantalla, 1.0) {
                malas.push(format!("{ancho}x{alto}: fuera de la pantalla: «{}» {:?}", t.texto, t.caja));
            }
            if del_cartel(&t.texto) && cartel.contains(t.caja.center()) {
                vistos += 1;
                if !dentro(t.caja, cartel, 2.0) {
                    malas.push(format!("{ancho}x{alto}: fuera del cartel: «{}» {:?} en {:?}", t.texto, t.caja, cartel));
                }
            }
        }
        assert!(vistos >= 4, "{ancho}x{alto}: el cartel casi no trae texto ({vistos})");
        if fallas(&c, true).iter().any(|f| f.starts_with("encimados")) {
            con_encimados += 1;
        }
    }
    // El cartel tapa a propósito lo de abajo: si el detector de encimados nunca lo nota, no sirve.
    assert!(con_encimados >= TAMANOS.len() / 2, "el detector de encimados solo vio el cartel sobre el cuerpo en {con_encimados} tamaños");
    assert!(malas.is_empty(), "{}", malas.join("\n"));
}

/// Un estado recién arrancado (sin planes, sin emisores, sin posición) también debe caber.
#[test]
fn las_pantallas_vacias_caben() {
    let mut banco = banco();
    let mut malas = Vec::new();
    for (ancho, alto) in TAMANOS {
        for vista in VISTAS.iter().filter(|v| **v != "senal") {
            let mut e = estado_ejemplo(false);
            e.planes.clear();
            e.plan_actual = None;
            e.vistos.clear();
            e.emisores.clear();
            e.avisos.clear();
            e.sondas.clear();
            e.posicion = None;
            e.recorrido.clear();
            e.fase = Fase::Arrancando;
            let c = banco.cuadro(ancho, alto, vista, false, &e);
            for falla in fallas(&c, true) {
                malas.push(format!("{ancho}x{alto} {vista} vacía: {falla}"));
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

#[test]
fn la_clase_de_pantalla_de_cada_tamano() {
    let clase = |a: f32, h: f32| {
        let c = clase_de(a, h);
        (c.forma_nombre(), c.chica)
    };
    assert_eq!(clase(1920.0, 1080.0), ("normal", false));
    assert_eq!(clase(1280.0, 720.0), ("normal", false));
    assert_eq!(clase(1280.0, 800.0), ("normal", false));
    assert_eq!(clase(1024.0, 768.0), ("angosta", false));
    assert_eq!(clase(1280.0, 1024.0), ("angosta", false));
    assert_eq!(clase(800.0, 480.0), ("angosta", true));
    assert_eq!(clase(1024.0, 600.0), ("angosta", true));
    assert_eq!(clase(1920.0, 720.0), ("ancha", false));
    assert_eq!(clase(2560.0, 1080.0), ("ancha", false));
    assert_eq!(clase(768.0, 1024.0), ("vertical", false));
    assert_eq!(clase(1080.0, 1920.0), ("vertical", false));
    // El diseño de referencia no se escala.
    assert_eq!(clase_de(1920.0, 1080.0).k, 1.0);
    // En pantallas chicas la escala no baja de la letra legible.
    assert!(clase_de(800.0, 480.0).k > 0.7);
}
