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

/// ALERTAS sin nada que mostrar, que es lo que se ve mientras no haya señal en los siete canales:
/// con la escucha apagada (ni canales), encendida sin haber medido, y medida sin portadora.
#[test]
fn alertas_sin_senal_cabe() {
    use dogma::bandas::CANALES_ALERTA_MHZ;
    use dogma::tablero::{CanalAlerta, EstadoAlerta};
    let mut banco = banco();
    let mut malas = Vec::new();
    let apagada = EstadoAlerta::default();
    let sin_medir = EstadoAlerta {
        activo: true,
        canales: CANALES_ALERTA_MHZ.iter().map(|m| CanalAlerta { mhz: *m, sobre_piso_db: None, presente: false, ultima_portadora: None }).collect(),
        umbral_db: 6.0,
        segundos: 20.0,
        cada: 6,
        ..Default::default()
    };
    let mut sin_senal = sin_medir.clone();
    for (i, c) in sin_senal.canales.iter_mut().enumerate() {
        c.sobre_piso_db = Some(0.3 * i as f32 - 0.8);
    }
    sin_senal.ultima_escucha = Some(dogma::registro::ahora() - 75);
    sin_senal.boletines_en_base = Some(0);
    for (ancho, alto) in TAMANOS {
        for (nombre, alerta) in [("apagada", &apagada), ("sin medir", &sin_medir), ("sin señal", &sin_senal)] {
            for agente in [false, true] {
                let mut e = estado_ejemplo(false);
                e.alerta = alerta.clone();
                let c = banco.cuadro(ancho, alto, "alertas", agente, &e);
                let textos: Vec<&str> = c.textos.iter().map(|t| t.texto.as_str()).collect();
                assert!(textos.contains(&"SIN ENCABEZADO") && textos.contains(&"SIN BOLETINES"), "{ancho}x{alto} {nombre}: faltan los carteles de vacío: {textos:?}");
                if alerta.activo {
                    assert!(textos.contains(&"162.400") && textos.contains(&"162.550"), "{ancho}x{alto} {nombre}: no se dibujaron los siete canales: {textos:?}");
                    assert!(textos.iter().any(|t| t.contains("vueltas")), "{ancho}x{alto} {nombre}: falta el aviso de que casi no se escucha");
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{ancho}x{alto} alertas {nombre}{}: {falla}", if agente { " (con agente)" } else { "" }));
                }
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// Una alerta que no es prueba, con el máximo de zonas, sin texto y con avisos largos: cabe en
/// ALERTAS, y su franja se anuncia en la cabecera de todas las vistas sin encimarse con nada.
#[test]
fn una_alerta_real_cabe_y_se_anuncia_en_todas_las_vistas() {
    let mut banco = banco();
    let mut malas = Vec::new();
    let zonas: Vec<String> = (0..31).map(|i| format!("{:06}", 9000 + i)).collect();
    let crudo = format!("ZCZC-PEP-EQW-{}+0130-3340421-XEEJEMPL-", zonas.join("-"));
    let same = dogma::same::desglosar(&crudo).expect("el encabezado inventado debe cumplir el formato");
    assert_eq!(same.zonas.len(), 31);
    for (ancho, alto) in TAMANOS {
        for vista in VISTAS {
            let ts = dogma::registro::ahora();
            let mut e = estado_ejemplo(vista == "senal");
            let a = &mut e.alerta;
            a.continuo = true;
            a.escuchando = true;
            a.canal_abierto = Some(162.55);
            a.ultimo_same = Some(dogma::tablero::SameVisto { ts: ts - 200, mhz: 162.55, same: same.clone() });
            a.aviso = Some(
                "falta whisper-cli de ejemplo en /home/ejemplo/opt/whisper.cpp/build/bin/whisper-cli: los boletines se guardan con su audio \
                 pero sin texto; instálalo o corrige la ruta en [alerta] de bandas.toml y vuelve a arrancar dogma para que se transcriban"
                    .into(),
            );
            let b = a.ultimo_boletin.as_mut().expect("el ejemplo trae boletín");
            b.id = None;
            b.estado = "sin-whisper".into();
            b.texto = None;
            b.nota = Some(
                "no se encontró whisper-cli de ejemplo: el audio quedó guardado y se transcribirá cuando esté instalado; mientras tanto \
                 escucha la grabación desde la web del equipo"
                    .into(),
            );
            let c = banco.cuadro(ancho, alto, vista, false, &e);
            assert!(c.textos.iter().any(|t| t.texto.contains("ALERTA SAME")), "{ancho}x{alto} {vista}: falta la franja de la alerta en la cabecera");
            if vista == "alertas" {
                assert!(c.textos.iter().any(|t| t.texto == "ALERTA"), "{ancho}x{alto}: una alerta real no debe decirse como prueba");
                assert!(!c.textos.iter().any(|t| t.texto.contains("vueltas")), "{ancho}x{alto}: en escucha continua no va el aviso de un solo receptor");
            }
            for falla in fallas(&c, true) {
                malas.push(format!("{ancho}x{alto} {vista} con alerta: {falla}"));
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// La práctica del ejemplo se dice como PRUEBA, y la franja de la cabecera solo sale mientras el
/// encabezado es reciente; el fallo del equipo manda sobre ella.
#[test]
fn una_prueba_se_dice_como_prueba_y_el_fallo_manda() {
    let mut banco = banco();
    let ts = dogma::registro::ahora();
    let dice = |c: &Cuadro, que: &str| c.textos.iter().any(|t| t.texto.contains(que));
    for (ancho, alto) in TAMANOS {
        let mut e = estado_ejemplo(false);
        // El del ejemplo es viejo: sin franja, pero la pantalla sí lo desglosa.
        let c = banco.cuadro(ancho, alto, "alertas", false, &e);
        assert!(c.textos.iter().any(|t| t.texto == "PRUEBA"), "{ancho}x{alto}: la práctica no se dijo como PRUEBA");
        assert!(dice(&c, "XEEJEMPL") && dice(&c, "000000") && dice(&c, "15 min"), "{ancho}x{alto}: falta emisora, zona o vigencia");
        assert!(dice(&c, "puede equivocarse"), "{ancho}x{alto}: falta la advertencia de la transcripción");
        assert!(dice(&c, "vueltas"), "{ancho}x{alto}: falta el aviso de que casi no se escucha");
        assert!(!dice(&c, "SAME · PRUEBA"), "{ancho}x{alto}: un encabezado viejo no va en la cabecera");
        // Reciente: franja de prueba en otra pantalla.
        e.alerta.ultimo_same.as_mut().expect("el ejemplo trae SAME").ts = ts - 30;
        let c = banco.cuadro(ancho, alto, "sistema", false, &e);
        assert!(dice(&c, "SAME · PRUEBA") && !dice(&c, "ALERTA SAME"), "{ancho}x{alto}: la franja de una prueba debe decir PRUEBA");
        assert!(fallas(&c, true).is_empty(), "{ancho}x{alto}: {:?}", fallas(&c, true));
        // Con fallo, la franja roja es la que se ve.
        e.fase = Fase::Fallo("SIN RADIO: receptor de ejemplo desconectado.".into());
        let c = banco.cuadro(ancho, alto, "sistema", false, &e);
        assert!(dice(&c, "FALLO · REINTENTANDO") && !dice(&c, "SAME · PRUEBA"), "{ancho}x{alto}: el fallo debe mandar sobre la franja SAME");
    }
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
