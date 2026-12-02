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
    let panel = Panel::nuevo("/home/ejemplo/.config/dogma/ajustes.toml".into(), Ajustes::default(), vigentes.clone(), vigentes, String::new()).con_oferta(dogma::seleccion::Oferta::de(&cfg));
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

/// La escucha de alerta a pedido (tecla W): esperando turno, escuchando, terminada y la que no
/// pudo correr caben en los 11 tamaños, con y sin agente, y la espera se dice en el titular.
#[test]
fn la_alerta_pedida_cabe_y_se_dice() {
    use dogma::tablero::PedidaHecha;
    let mut banco = banco();
    let mut malas = Vec::new();
    let ts = dogma::registro::ahora();
    for (ancho, alto) in TAMANOS {
        for nombre in ["esperando", "escuchando", "terminó", "no corrió"] {
            for agente in [false, true] {
                let mut e = estado_ejemplo(false);
                let a = &mut e.alerta;
                match nombre {
                    "esperando" => (a.pedida, a.pedida_ts) = (true, Some(ts - 5)),
                    "escuchando" => (a.pedida, a.escuchando, a.canal_abierto) = (true, true, Some(162.55)),
                    "terminó" => a.ultima_pedida = Some(PedidaHecha { pedida_ts: ts - 90, inicio_ts: Some(ts - 80), fin_ts: ts - 20, segundos: 60.0, boletines: 12, ..Default::default() }),
                    _ => a.ultima_pedida = Some(PedidaHecha { fin_ts: ts - 3, error: Some("dogma corre con --sin-turnos: sin él, la escucha de alerta sí corre".into()), ..Default::default() }),
                }
                let c = banco.cuadro(ancho, alto, "alertas", agente, &e);
                let textos: Vec<&str> = c.textos.iter().map(|t| t.texto.as_str()).collect();
                if nombre == "esperando" {
                    assert!(textos.contains(&"ESPERANDO TURNO"), "{ancho}x{alto}: la espera no se dice en el titular: {textos:?}");
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{ancho}x{alto} alertas a pedido {nombre}{}: {falla}", if agente { " (con agente)" } else { "" }));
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

/// La lista de «BANDAS A BARRER» de AJUSTES con los diez planes y los cinco turnos del repo: con
/// todo marcado, en SOLO AVIONES, con el aviso de un cambio rechazado y con el cursor en cada
/// columna. La ruta de ajustes no existe: los cambios valen aunque no se guarden.
#[test]
fn la_lista_de_bandas_de_ajustes_cabe_en_todos_los_tamanos() {
    use dogma::ajustes::Rapido;
    let mut banco = banco();
    let mut malas = Vec::new();
    assert_eq!((banco.panel().oferta.planes.len(), banco.panel().oferta.turnos.len()), (10, 5));
    for (ancho, alto) in TAMANOS {
        for caso in ["todo", "aviones", "rechazo", "turnos"] {
            let p = banco.panel();
            p.abrir_lista();
            p.modo_rapido(Rapido::Todo);
            match caso {
                "aviones" => {
                    p.modo_rapido(Rapido::Aviones);
                    p.lista = Some(11);
                }
                "rechazo" => {
                    // Solo alertas y luego apagar la alerta: no se acepta y sale el aviso.
                    p.modo_rapido(Rapido::Alertas);
                    p.lista = Some(17);
                    assert!(!p.marcar() && p.aviso_lista.is_some());
                }
                "turnos" => p.lista = Some(15),
                _ => {}
            }
            for agente in [false, true] {
                let e = estado_ejemplo(false);
                let c = banco.cuadro(ancho, alto, "ajustes", agente, &e);
                let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
                for esperado in ["FM", "AEREA", "SENSORES-915", "ALERTA", "SOLO AVIONES", "SOLO ALERTAS", "TODO", "MODOS RÁPIDOS"] {
                    assert!(c.textos.iter().any(|t| t.texto == esperado), "{ancho}x{alto} {caso}: falta «{esperado}»");
                }
                let nombres = c.textos.iter().filter(|t| ["FM", "AEREA", "2M", "MARINO", "ALERTA", "70CM", "433", "FRS", "915", "ADSB"].contains(&t.texto.as_str())).count();
                // Los diez planes y los turnos adsb y alerta (el pie puede repetir el plan en curso).
                assert!(nombres >= 12, "{ancho}x{alto} {caso}: faltan planes en la lista ({nombres})");
                match caso {
                    "rechazo" => assert!(dice("TODO APAGADO"), "{ancho}x{alto}: falta el aviso del cambio rechazado"),
                    "aviones" => assert!(dice("SOLO: AVIONES"), "{ancho}x{alto}: falta cómo queda la selección"),
                    _ => assert!(dice("SE BARRE TODO"), "{ancho}x{alto} {caso}: falta cómo queda la selección"),
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{ancho}x{alto} lista de bandas ({caso}){}: {falla}", if agente { " (con agente)" } else { "" }));
                }
            }
        }
    }
    banco.panel().cerrar_lista();
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// Cuando no se barre todo, la cabecera lo dice en todas las vistas sin encimarse con nada, y
/// BANDAS atenúa los planes apagados.
#[test]
fn la_cabecera_marca_la_seleccion_y_bandas_atenua_lo_apagado() {
    use dogma::seleccion::{Oferta, Seleccion};
    let mut banco = banco();
    let cfg = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let oferta = Oferta::de(&cfg);
    let tres = Seleccion { planes: Some(vec!["fm".into(), "aerea".into(), "2m".into()]), turnos: None };
    let mut malas = Vec::new();
    for (ancho, alto) in TAMANOS {
        for (sel, marca) in [(oferta.solo_aviones().unwrap(), "SOLO: AVIONES"), (oferta.solo_alertas().unwrap(), "SOLO: ALERTAS"), (tres.clone(), "3 DE 10 BANDAS")] {
            banco.tablero().seleccion_temporal(Some(sel)).unwrap();
            for vista in VISTAS {
                let e = estado_ejemplo(vista == "senal");
                let c = banco.cuadro(ancho, alto, vista, false, &e);
                assert!(c.textos.iter().any(|t| t.texto == marca), "{ancho}x{alto} {vista}: la cabecera no dice «{marca}»");
                if vista == "bandas" {
                    let apagadas = c.textos.iter().filter(|t| t.texto == "apagada en AJUSTES").count();
                    assert_eq!(apagadas, if marca == "3 DE 10 BANDAS" { 7 } else { 10 }, "{ancho}x{alto} {marca}");
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{ancho}x{alto} {vista} con «{marca}»: {falla}"));
                }
            }
        }
        // Con todo, ni marca ni planes apagados.
        banco.tablero().seleccion_temporal(None).unwrap();
        let c = banco.cuadro(ancho, alto, "bandas", false, &estado_ejemplo(false));
        assert!(!c.textos.iter().any(|t| t.texto.starts_with("SOLO:") || t.texto.contains("BANDAS ·") || t.texto == "apagada en AJUSTES"), "{ancho}x{alto}: con todo no va marca");
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// El sintonizador manual a los once tamaños: con la cascada, con la lista de memorias (propias y
/// del barrido, de ejemplo), tecleando una frecuencia, con un aviso largo, con el archivo de
/// memorias ilegible y sin lectura todavía.
#[test]
fn el_sintonizador_cabe_en_todos_los_tamanos() {
    use dogma::pantalla::{fija_ejemplo, memorias_ejemplo};
    let mut banco = banco();
    let mhz = fija_ejemplo().senal.mhz;
    let mut malas = Vec::new();
    for (ancho, alto) in TAMANOS {
        for caso in ["cascada", "memorias", "tecleo", "aviso", "ilegible", "sin-lectura", "sin-memorias"] {
            banco.tablero().sintonizar(Some(mhz)).unwrap();
            banco.tablero().dial_con(|d| {
                d.tecleo = if caso == "tecleo" { "1090.12345".into() } else { String::new() };
                d.aviso = (caso == "aviso").then(|| "no hay otra señal sobre el umbral hacia arriba en el plan sensores-915: el dial se queda donde estaba y puedes probar hacia abajo".into());
            });
            let m = banco.memorias();
            memorias_ejemplo(m);
            m.visible = matches!(caso, "memorias" | "ilegible" | "sin-memorias");
            m.seguir_dial(mhz);
            if caso == "ilegible" {
                m.propias.ilegible = Some("/home/ejemplo/dogma/memorias.toml no es válido: se esperaba un número en la línea 3".into());
                m.aviso = Some("sin base (se corre con --sin-registro o con una fuente de prueba): no hay memorias del barrido".into());
            }
            if caso == "sin-memorias" {
                m.propias.lista.clear();
                m.automaticas.clear();
            }
            if caso == "sin-lectura" {
                banco.tablero().dial_con(|d| d.mover(40));
            }
            for agente in [false, true] {
                let e = estado_ejemplo(true);
                let c = banco.cuadro(ancho, alto, "senal", agente, &e);
                let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
                assert!(c.textos.iter().any(|t| t.texto == "SINTONIZADOR"), "{ancho}x{alto} {caso}: no es la vista del sintonizador");
                assert!(dice("PASO 25 kHz") && dice("MHz"), "{ancho}x{alto} {caso}: falta el paso o la frecuencia");
                match caso {
                    "tecleo" => assert!(dice("1090.12345_"), "{ancho}x{alto}: no se ve lo que se teclea"),
                    "sin-lectura" => assert!(dice("463.5625") && dice("SINTONIZANDO"), "{ancho}x{alto}: el dial debe verse aunque el receptor no haya llegado"),
                    "sin-memorias" => assert!(dice("0 PROPIAS"), "{ancho}x{alto}: falta la lista vacía"),
                    "memorias" | "ilegible" => assert!(dice("3 PROPIAS · 13 DEL BARRIDO") || dice("3 PROPIAS"), "{ancho}x{alto} {caso}: falta la lista de memorias"),
                    _ => assert!(dice("462.5625"), "{ancho}x{alto} {caso}: falta la frecuencia del dial"),
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{ancho}x{alto} sintonizador ({caso}){}: {falla}", if agente { " (con agente)" } else { "" }));
                }
            }
        }
    }
    // Al soltar vuelve a ser la señal fija de siempre.
    banco.tablero().fijar(None);
    let c = banco.cuadro(1920.0, 1080.0, "senal", false, &estado_ejemplo(true));
    assert!(c.textos.iter().any(|t| t.texto == "SEÑAL FIJA") && !c.textos.iter().any(|t| t.texto == "SINTONIZADOR"));
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// POSICIÓN sin fix: con satélites a la vista, sin ninguno, con el GPS recién encendido (1980),
/// con tramas rotas en la consola y con la sonda muda. Con y sin el panel del agente.
#[test]
fn posicion_sin_fix_cabe_y_dice_lo_que_sabe_el_receptor() {
    use dogma::pantalla::{posicion_ejemplo, GpsEjemplo};
    let mut banco = banco();
    let mut malas = Vec::new();
    for (ancho, alto) in TAMANOS {
        for caso in ["satelites", "ninguno", "frio", "rotas", "muda"] {
            for agente in [false, true] {
                let mut e = estado_ejemplo(false);
                let p = posicion_ejemplo(match caso {
                    "satelites" | "rotas" => GpsEjemplo::SinFix,
                    "ninguno" => GpsEjemplo::SinSatelites,
                    "frio" => GpsEjemplo::Frio,
                    _ => GpsEjemplo::ConFix,
                });
                if caso == "rotas" {
                    for l in ["$GPGSV,3,1,11,02,65,123,31*00", "\u{1b}[31mruido de ejemplo con caracteres raros \u{0}\u{7f} y una línea larguísima que no cabe en ninguna consola del muro"] {
                        p.trama(l, std::time::Instant::now());
                    }
                }
                e.posicion = Some(if caso == "muda" { dogma::sondas::Posicion::default() } else { p });
                // La sonda muda: en unos tamaños corre sin decir nada; en otros (600 y 1080 de alto) ni está en bandas.toml.
                let sin_sonda = caso == "muda" && (alto as u32 / 8) % 2 == 1;
                if sin_sonda {
                    e.sondas.retain(|s| s.protocolo != "gps");
                }
                if caso != "satelites" {
                    e.recorrido.clear();
                }
                let c = banco.cuadro(ancho, alto, "posicion", agente, &e);
                let donde = format!("{ancho}x{alto} posición sin fix ({caso}){}", if agente { " con agente" } else { "" });
                let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
                assert!(dice("SIN POSICIÓN") && dice("TRAMAS") && dice("TIPO DE FIX"), "{donde}: falta el titular o los datos del enlace");
                assert!(!dice("LATITUD"), "{donde}: sin fix no se enseña ninguna coordenada");
                match caso {
                    "satelites" | "rotas" => {
                        assert!(dice("A LA VISTA 21") && dice("EN USO 0"), "{donde}: falta el resumen de satélites");
                        assert!(dice("SIS  N.") && dice("GPS  29"), "{donde}: falta la tabla (el más fuerte primero)");
                        assert!(dice("Oye 15 de 21"), "{donde}: falta el diagnóstico");
                    }
                    "ninguno" | "frio" => {
                        assert!(dice("0 A LA VISTA"), "{donde}: «0 satélites» debe decirse claro");
                        assert!(dice("antena"), "{donde}: debe decir que es la antena");
                    }
                    _ => assert!(dice("SIN TRAMAS") && dice(if sin_sonda { "No hay sonda" } else { "ninguna trama" }) && dice("SIN DATOS"), "{donde}: una sonda muda debe decirse"),
                }
                // Lo que solo cabe donde hay lugar: la consola de tramas crudas y los datos de abajo.
                if !agente && alto >= 720.0 {
                    assert!(dice("TRAMAS DEL RECEPTOR"), "{donde}: falta la consola de tramas crudas");
                    match caso {
                        "satelites" => assert!(dice("$GNRMC,072806.000,V") || dice("$PMTK705,AXN"), "{donde}: la consola no trae las últimas tramas"),
                        "frio" => assert!(dice("06/01/1980") && dice("NO ES DE HOY") && dice("otra época"), "{donde}: falta el aviso de la fecha de 1980"),
                        "ninguno" => {
                            assert!(dice("30/11/2026") && dice("07:28:05"), "{donde}: faltan la fecha y la hora del GPS");
                            // En la vertical chica el panel del GPS es bajo: módulo y firmware ceden su lugar a la consola.
                            if alto < ancho || alto >= 1400.0 {
                                assert!(dice("1616D") && dice("AXN_5.1.6_3333_18041700") && dice("SIN /dev/pps0"), "{donde}: faltan módulo, firmware o PPS");
                            }
                        }
                        _ => {}
                    }
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{donde}: {falla}"));
                }
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// El panel del agente con cada gesto de la mascota (en sus cuatro cuadros no cambia ningún
/// texto), con y sin aviso, con y sin exploración, y con una escucha en curso.
#[test]
fn el_panel_del_agente_cabe_con_cada_gesto_de_la_mascota() {
    use dogma::mascota::{Gesto, NOMBRE};
    use dogma::tablero::{EstadoEscucha, PedidoEscucha};
    let mut banco = banco();
    let mut malas = Vec::new();
    for (ancho, alto) in TAMANOS {
        // El gesto fijado dura dos minutos: la hora se toma en cada tamaño, no al empezar la prueba.
        let ts = dogma::registro::ahora();
        for gesto in Gesto::TODOS {
            // Los cuatro casos con el rótulo más corto y el más largo; con los demás gestos, uno.
            let casos: &[&str] = if matches!(gesto, Gesto::Reposo | Gesto::Informe) { &["explorando", "conversando", "callado", "escucha"] } else { &["explorando"] };
            for caso in casos.iter().copied() {
                let mut e = estado_ejemplo(false);
                e.mascota.fijada = Some((gesto, ts));
                match caso {
                    "conversando" => e.mascota = dogma::mascota::EstadoMascota { fijada: e.mascota.fijada, ..Default::default() },
                    "callado" => {
                        e.mascota = dogma::mascota::EstadoMascota { fijada: e.mascota.fijada, ..Default::default() };
                        e.aviso_agente = None;
                    }
                    "escucha" => {
                        e.escucha = EstadoEscucha { en_curso: Some(PedidoEscucha { id: 7, mhz: 1296.2005, segundos: 30.0, ancha: false }), ..Default::default() };
                        e.mascota.fin_exploracion = Some(ts + 95);
                        for i in 0..6 {
                            e.mascota.anotar(i % 3, Some(1000.0 + 37.123 * i as f64), ts - 9 * i as i64);
                        }
                        e.aviso_agente = Some((ts, "x".repeat(160)));
                    }
                    _ => {}
                }
                let c = banco.cuadro(ancho, alto, "espectro", true, &e);
                let donde = format!("{ancho}x{alto} agente con mascota {} ({caso})", gesto.nombre());
                let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
                assert!(dice(&format!("{NOMBRE} · {}", gesto.rotulo())), "{donde}: falta el rótulo de la mascota");
                assert!(dice("EN EL MURO") && dice("ROTACIÓN"), "{donde}: falta lo que el agente puso en el muro");
                match caso {
                    "explorando" => assert!(dice("12:3") || dice("RESTAN"), "{donde}: falta el reloj de la exploración"),
                    "callado" => assert!(dice("EN ESPERA") && dice("BARRIENDO"), "{donde}: sin aviso debe decir EN ESPERA"),
                    "escucha" => assert!(dice("1296.2005 MHz"), "{donde}: falta la frecuencia de la escucha"),
                    _ => {}
                }
                for falla in fallas(&c, true) {
                    malas.push(format!("{donde}: {falla}"));
                }
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// Sin gesto fijado, el panel enseña el que sale del estado: alarma con el receptor caído.
#[test]
fn la_mascota_del_panel_reacciona_sola() {
    let mut banco = banco();
    let mut e = estado_ejemplo(false);
    let rotulo = |banco: &mut Banco, e: &dogma::tablero::Estado| {
        let c = banco.cuadro(1920.0, 1080.0, "espectro", true, e);
        c.textos.iter().find(|t| t.texto.starts_with(dogma::mascota::NOMBRE)).map(|t| t.texto.clone()).unwrap_or_default()
    };
    assert_eq!(rotulo(&mut banco, &e), "DIXIE · ANALIZANDO", "el ejemplo trae una exploración y un aviso de que revisa");
    e.fase = Fase::Fallo("SIN RADIO: receptor de ejemplo desconectado.".into());
    assert_eq!(rotulo(&mut banco, &e), "DIXIE · ALARMA");
    e.fase = Fase::Barriendo;
    e.mascota = Default::default();
    e.aviso_agente = None;
    assert_eq!(rotulo(&mut banco, &e), "DIXIE · EN REPOSO", "el banco dibuja como si el agente acabara de abrirse");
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

/// Una exploración lanzada por ssh no tiene terminal en el muro: el panel del agente aparece
/// igual, con Dixie, la tarea y la terminal en vivo (órdenes, respuestas, narración y notas que
/// manda `deck explorar`), llena hasta el tope y sin encimarse ni salirse del panel. Sin terminal
/// el pie de TAREA no dice cómo pasarle el teclado ni cómo cerrarla.
#[test]
fn la_exploracion_sin_terminal_enseña_la_bitacora_en_vivo() {
    use dogma::mascota::{TipoBitacora, LARGO_BITACORA, MAX_BITACORA};
    let mut banco = banco();
    let mut malas = Vec::new();
    let ts = dogma::registro::ahora();
    // Lo más largo que deja pasar el tablero, sin espacios (una ruta o un volcado), y con espacios.
    let pegado = "x".repeat(LARGO_BITACORA * 2);
    let largo = "Revisando ADS-B: AMX509 a 8.2 km al noreste, 7500 ft, en aproximación; voy a escuchar 118.475 MHz para ver si es la torre (solo metadatos) y después la 129.650 que se vio cuatro veces sin estar en el catálogo. ".repeat(3);
    let mut e = estado_ejemplo(false);
    e.mascota.explorar(ts + 1200, ts);
    for i in 0..(MAX_BITACORA + 20) {
        let (tipo, texto) = match i % 6 {
            0 => (TipoBitacora::Orden, "deck escuchar 118.475 --segundos 60".to_string()),
            1 => (TipoBitacora::Respuesta, pegado.clone()),
            2 => (TipoBitacora::Respuesta, "modulación AM · ancho 8.1 kHz · nivel +18.2 dB sobre el piso".to_string()),
            3 => (TipoBitacora::Agente, largo.clone()),
            4 => (TipoBitacora::Nota, "fin: el reloj la cortó a los 1200 s".to_string()),
            _ => (TipoBitacora::Agente, format!("Escuchando banda aérea 118.475 MHz (paso {i})")),
        };
        assert!(e.mascota.anotar_bitacora(tipo, &texto, ts - 600 + i as i64));
    }
    assert_eq!(e.mascota.bitacora.len(), MAX_BITACORA, "la bitácora tiene tope de cantidad");
    assert!(e.mascota.bitacora.iter().all(|b| b.texto.chars().count() <= LARGO_BITACORA), "y de largo");
    let ultimo = format!("(paso {})", (0..MAX_BITACORA + 20).rev().find(|i| i % 6 == 5).unwrap());
    for (ancho, alto) in TAMANOS {
        let c = banco.cuadro_sin_terminal(ancho, alto, &e);
        let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
        assert!(dice("EN VIVO"), "{ancho}x{alto}: falta el rótulo de la terminal en vivo");
        // Lo más nuevo (una narración larga) se ve siempre, aunque sea recortado en un hueco chico.
        assert!(dice("Revisando ADS-B"), "{ancho}x{alto}: falta lo último que narró el agente");
        if alto <= ancho {
            // En las apaisadas cabe más: las órdenes con su $ y una narración anterior.
            let todo: String = c.textos.iter().map(|t| t.texto.as_str()).collect::<String>().replace(' ', "");
            assert!(todo.contains(&ultimo.replace(' ', "")), "{ancho}x{alto}: falta la narración anterior");
            assert!(dice("$ deck escuchar"), "{ancho}x{alto}: faltan las órdenes con su $");
        }
        assert!(dice("DIXIE"), "{ancho}x{alto}: falta la mascota");
        assert!(!dice("ALT+TAB") && !dice("/exit"), "{ancho}x{alto}: sin terminal no hay teclado que pasar ni agente que cerrar");
        for falla in fallas(&c, true) {
            malas.push(format!("{ancho}x{alto} exploración sin terminal: {falla}"));
        }
    }
    // Con la terminal del agente abierta, el pie sí lo dice.
    let c = banco.cuadro(1920.0, 1080.0, "espectro", true, &estado_ejemplo(false));
    assert!(c.textos.iter().any(|t| t.texto.contains("ALT+TAB")));
    let mut vacio = estado_ejemplo(false);
    vacio.mascota.bitacora.clear();
    let c = banco.cuadro_sin_terminal(1920.0, 1080.0, &vacio);
    assert!(c.textos.iter().any(|t| t.texto.contains("esperando la primera orden")));
    // El estado de ejemplo (el de las capturas) también cabe a cada tamaño.
    for (ancho, alto) in TAMANOS {
        for falla in fallas(&banco.cuadro_sin_terminal(ancho, alto, &estado_ejemplo(false)), true) {
            malas.push(format!("{ancho}x{alto} bitácora de ejemplo: {falla}"));
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// POSICIÓN con aviones oídos en la sesión (con y sin fix): la lista cabe a cada tamaño.
#[test]
fn los_aviones_de_la_sesion_caben_en_posicion_en_todos_los_tamanos() {
    use dogma::tablero::AvionVisto;
    let mut banco = banco();
    let mut malas = Vec::new();
    let aviones: Vec<AvionVisto> = (0..30)
        .map(|i| AvionVisto {
            icao: format!("0D0{:03X}", 0xA00 + i),
            indicativo: Some(format!("PRB{i:03}")),
            altitud_ft: Some(31000 - i as i32 * 500),
            velocidad_kt: Some(452.5),
            distancia_km: Some(12.5 + i as f64),
            codigo: Some(if i == 0 { "7700".into() } else { "4521".into() }),
            ..Default::default()
        })
        .collect();
    for (ancho, alto) in TAMANOS {
        for sin_fix in [false, true] {
            let mut e = estado_ejemplo(false);
            e.aviones.recientes = aviones.clone();
            e.aviones.en_sesion = aviones.len();
            e.aviones.en_base = Some(120);
            // Rutas inventadas, como las que deja la caché de dogma-web --datos-de-vuelos.
            e.aviones.rutas = (0..30).map(|i| (format!("PRB{i:03}"), "EJA → EJB".to_string())).collect();
            if sin_fix {
                e.posicion = None;
            }
            let c = banco.cuadro(ancho, alto, "posicion", false, &e);
            let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
            assert!(dice("30 EN LA SESIÓN") && dice("0D0A00"), "{ancho}x{alto}: falta la lista de aviones");
            // La altitud siempre con su valor métrico al lado (31 000 ft = 9.4 km).
            assert!(dice("31 000 ft · 9.4 km"), "{ancho}x{alto}: falta la altitud en km junto a los pies");
            if ancho >= 1920.0 && ancho > alto {
                assert!(dice("EJA → EJB"), "{ancho}x{alto}: en pantalla ancha cabe la ruta");
            }
            for falla in fallas(&c, true) {
                malas.push(format!("{ancho}x{alto} aviones{}: {falla}", if sin_fix { " sin GPS" } else { "" }));
            }
        }
    }
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}

/// La señal fija en una estación de FM con su RDS (nombre, tipo, PI, calidad y el texto más
/// largo que permite la norma), y lo mismo en el sintonizador: cabe a cada tamaño, con y sin el
/// panel del agente, y el nombre se ve siempre.
#[test]
fn el_rds_de_la_senal_fija_y_del_sintonizador_cabe_en_todos_los_tamanos() {
    use dogma::pantalla::fija_fm_ejemplo;
    let mut banco = banco();
    let mut malas = Vec::new();
    for sintonizador in [false, true] {
        if sintonizador {
            banco.tablero().sintonizar(Some(98.5)).unwrap();
        } else {
            banco.tablero().fijar(None);
        }
        for (ancho, alto) in TAMANOS {
            for agente in [false, true] {
                let mut e = estado_ejemplo(true);
                e.fija = Some(fija_fm_ejemplo());
                let c = banco.cuadro(ancho, alto, "senal", agente, &e);
                let dice = |que: &str| c.textos.iter().any(|t| t.texto.contains(que));
                let donde = format!("{ancho}x{alto}{}{}", if sintonizador { " sintonizador" } else { "" }, if agente { " (con agente)" } else { "" });
                assert!(dice("«EJEMPLO»"), "{donde}: falta el nombre RDS");
                for falla in fallas(&c, true) {
                    malas.push(format!("{donde} RDS: {falla}"));
                }
            }
        }
    }
    banco.tablero().fijar(None);
    assert!(malas.is_empty(), "{} fallas:\n{}", malas.len(), malas.join("\n"));
}
