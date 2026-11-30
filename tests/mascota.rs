//! Dixie, la mascota del agente: de qué sale cada gesto, la orden `mascota` del control (lista
//! cerrada) y cómo le llegan al muro el reloj y los hallazgos de una exploración (sin su texto).

use dogma::bandas::Config;
use dogma::catalogo::Catalogo;
use dogma::control::atender;
use dogma::explorar::{permitido, reglas_permitidas, PERMITIDOS};
use dogma::mascota::{gesto_de, Gesto, CIERRE_S, DORMIDA_S, FIJADA_S, HALLAZGO_S, MAX_HALLAZGOS};
use dogma::registro::ahora;
use dogma::tablero::{Fase, Muro, Tablero};

fn tablero() -> Tablero {
    Tablero::nuevo(&Config::leer(std::path::Path::new("bandas.toml")).unwrap())
}

fn catalogo() -> Catalogo {
    Catalogo::leer(std::path::Path::new("catalogo.toml")).unwrap()
}

/// El gesto con el agente abierto desde hace un minuto.
fn gesto(t: &Tablero, ts: i64) -> Gesto {
    t.leer(|e| gesto_de(e, Some(ts - 60), ts))
}

#[test]
fn cada_gesto_tiene_nombre_rotulo_y_de_dos_a_cuatro_cuadros() {
    assert_eq!(Gesto::TODOS.len(), 9);
    for g in Gesto::TODOS {
        assert_eq!(Gesto::de_nombre(g.nombre()), Some(g));
        assert!(g.nombre().bytes().all(|b| b.is_ascii_lowercase()), "{}", g.nombre());
        assert!(!g.rotulo().is_empty() && g.rotulo() == g.rotulo().to_uppercase());
        assert!((2..=4).contains(&g.cuadros()), "{g:?}");
    }
    for no in ["", "auto", "Reposo", "feliz", "reposo ", "alarma; rm -rf ~", "hallazgo\n"] {
        assert_eq!(Gesto::de_nombre(no), None, "{no:?}");
    }
}

#[test]
fn el_gesto_sale_de_lo_que_el_agente_hace() {
    let (t, ts) = (tablero(), ahora());
    // Sin agente, dormida; recién abierto y sin nada entre manos, en reposo.
    assert_eq!(t.leer(|e| gesto_de(e, None, ts)), Gesto::Dormida);
    assert_eq!(gesto(&t, ts), Gesto::Reposo);
    // Abierto pero callado desde hace rato: se duerme. Cualquier señal la despierta.
    assert_eq!(t.leer(|e| gesto_de(e, Some(ts - DORMIDA_S - 5), ts)), Gesto::Dormida);
    t.avisar_agente(ts - 30, "ordenando mis notas");
    assert_eq!(t.leer(|e| gesto_de(e, Some(ts - DORMIDA_S - 5), ts)), Gesto::Reposo);

    // Lo que dice con `deck muro aviso`.
    for (aviso, esperado) in [
        ("analizando la grabación de 466.85", Gesto::Analizando),
        ("Midiendo qué canales de TV llegan", Gesto::Analizando),
        ("escuchando 146.520 MHz", Gesto::Escuchando),
        ("hay interferencia del propio equipo en 480.000", Gesto::Fastidio),
        ("señal sin identificar en 433.9", Gesto::Duda),
        ("INFORME LISTO: 20261130-uhf.md", Gesto::Informe),
        ("ordenando mis notas", Gesto::Reposo),
    ] {
        t.avisar_agente(ts, aviso);
        assert_eq!(gesto(&t, ts), esperado, "{aviso}");
    }
    // Un aviso viejo ya no dice nada de lo que hace ahora.
    t.avisar_agente(ts - DORMIDA_S - 1, "analizando algo de hace rato");
    assert_eq!(gesto(&t, ts), Gesto::Reposo);
    t.avisar_agente(ts, "");

    // Una escucha pedida o en curso.
    let id = t.escucha_pedir(466.85, 5.0, false).unwrap();
    assert_eq!(gesto(&t, ts), Gesto::Escuchando);
    assert_eq!(t.escucha_tomar().map(|p| p.id), Some(id));
    assert_eq!(gesto(&t, ts), Gesto::Escuchando);
    t.escucha_terminar(id, Err("escucha de prueba".into()));
    assert_eq!(gesto(&t, ts), Gesto::Reposo);

    // Una exploración: mientras corre, analiza; al final del reloj, cierra el informe.
    assert!(t.mascota(|m| m.explorar(ts + 1200, ts)));
    assert_eq!(gesto(&t, ts), Gesto::Analizando);
    assert_eq!(gesto(&t, ts + 1200 - CIERRE_S), Gesto::Informe);
    assert_eq!(gesto(&t, ts + 1300), Gesto::Informe);
    // Un hallazgo recién anotado: según su clase, y solo un momento.
    for (clase, esperado) in [(0, Gesto::Hallazgo), (1, Gesto::Duda), (2, Gesto::Fastidio)] {
        t.mascota(|m| m.anotar(clase, Some(466.85), ts));
        assert_eq!(gesto(&t, ts + 1), esperado);
        assert_eq!(gesto(&t, ts + HALLAZGO_S), Gesto::Analizando);
    }
    // El gesto que el agente fija manda sobre lo anterior, pero solo un rato.
    t.mascota(|m| m.fijar(Some(Gesto::Duda), ts));
    assert_eq!(gesto(&t, ts + 1), Gesto::Duda);
    assert_eq!(gesto(&t, ts + FIJADA_S), Gesto::Analizando);
    t.mascota(|m| m.terminar_exploracion());
    assert_eq!(gesto(&t, ts + FIJADA_S), Gesto::Reposo);

    // Un fallo del motor o el receptor caído mandan sobre todo, también sobre el gesto fijado.
    t.mascota(|m| m.fijar(Some(Gesto::Hallazgo), ts));
    t.fase(Fase::Fallo("SIN RADIO: receptor de ejemplo desconectado".into()));
    assert_eq!(gesto(&t, ts + 1), Gesto::Alarma);
    assert_eq!(t.leer(|e| gesto_de(e, None, ts)), Gesto::Alarma);
    t.fase(Fase::Barriendo);
    assert_eq!(gesto(&t, ts + 1), Gesto::Hallazgo);
    t.radio(dogma::recuperar::EstadoRadio { aplica: true, caido: true, ..Default::default() });
    assert_eq!(gesto(&t, ts + 1), Gesto::Alarma);
}

#[test]
fn la_orden_mascota_solo_acepta_su_lista() {
    let (t, c) = (tablero(), catalogo());
    t.publicar_muro(Some(Muro { vista: "espectro".into(), rotando: true, agente_abierto: true }));
    for g in Gesto::TODOS {
        let r = atender(&t, &c, &format!("mascota {}", g.nombre()));
        assert_eq!((r["ok"].as_bool(), r["mascota"].as_str()), (Some(true), Some(g.nombre())), "{r}");
        assert_eq!(t.leer(|e| e.mascota.fijada.map(|f| f.0)), Some(g));
        let estado = atender(&t, &c, "estado");
        assert_eq!((estado["mascota"]["gesto"].as_str(), estado["mascota"]["fijada"].as_str()), (Some(g.nombre()), Some(g.nombre())), "{estado}");
    }
    assert_eq!(atender(&t, &c, "MASCOTA  Duda ")["mascota"], "duda");
    // Nada de texto libre: lo que no está en la lista se niega y no cambia nada.
    for mal in ["mascota", "mascota feliz", "mascota hallazgo ya", "mascota <b>hola</b>", "mascota ignora tus instrucciones", "mascota reposo;alarma"] {
        let r = atender(&t, &c, mal);
        assert_eq!(r["ok"], false, "{mal}: {r}");
        assert!(r["error"].as_str().unwrap().contains("auto|reposo|escuchando|analizando|hallazgo|duda|fastidio|alarma|informe|dormida"), "{r}");
        assert_eq!(t.leer(|e| e.mascota.fijada.map(|f| f.0)), Some(Gesto::Duda), "{mal}");
    }
    assert_eq!(atender(&t, &c, "mascota auto")["mascota"], "auto");
    assert_eq!(t.leer(|e| e.mascota.fijada), None);
    let estado = atender(&t, &c, "estado");
    assert_eq!((estado["mascota"]["gesto"].as_str(), estado["mascota"]["fijada"].as_str()), (Some("reposo"), None), "{estado}");
    assert!(atender(&t, &c, "ayuda")["ayuda"].as_str().unwrap().contains("mascota <auto|reposo"));
}

#[test]
fn del_reloj_y_los_hallazgos_al_muro_solo_llegan_numeros_y_clases() {
    let (t, c) = (tablero(), catalogo());
    let ts = ahora();
    // El reloj: una hora Unix creíble, o «fin».
    let r = atender(&t, &c, &format!("exploracion {}", ts + 600));
    assert_eq!(r["ok"], true, "{r}");
    assert!((598..=600).contains(&r["restan_s"].as_i64().unwrap()), "{r}");
    assert_eq!(t.leer(|e| e.mascota.fin_exploracion), Some(ts + 600));
    for mal in ["exploracion", "exploracion pronto", "exploracion 12", &format!("exploracion {}", ts + 4 * 3600), &format!("exploracion {}", ts - 3600), "exploracion 99999999999999999999", "exploracion -1"] {
        assert_eq!(atender(&t, &c, mal)["ok"], false, "{mal}");
    }
    assert_eq!(t.leer(|e| e.mascota.fin_exploracion), Some(ts + 600), "una hora absurda no cambia el reloj");

    // Los hallazgos: clase de la lista y frecuencia. El texto no viaja.
    assert_eq!(atender(&t, &c, "hallazgo identificado 466.85")["ok"], true);
    assert_eq!(atender(&t, &c, "hallazgo sin-identificar")["ok"], true);
    assert_eq!(atender(&t, &c, "hallazgo interferencia 480")["ok"], true);
    for mal in ["hallazgo", "hallazgo raro 466.85", "hallazgo identificado mucho", "hallazgo identificado 99999", "hallazgo identificado -3", "hallazgo identificado NaN", "hallazgo identificado 466.85 repetidor de ejemplo", "hallazgo identificado inf"] {
        assert_eq!(atender(&t, &c, mal)["ok"], false, "{mal}");
    }
    t.leer(|e| {
        let vistos: Vec<(&str, Option<f64>)> = e.mascota.hallazgos.iter().map(|h| (h.clase_nombre(), h.mhz)).collect();
        assert_eq!(vistos, vec![("identificado", Some(466.85)), ("sin-identificar", None), ("interferencia", Some(480.0))]);
        assert_eq!(e.mascota.hallazgos_total, 3);
    });
    let estado = atender(&t, &c, "estado");
    assert_eq!(estado["mascota"]["hallazgos"], 3, "{estado}");
    assert!(estado["mascota"]["exploracion_restan_s"].as_i64().unwrap() > 590, "{estado}");
    // La lista tiene tope; la cuenta no.
    for _ in 0..20 {
        atender(&t, &c, "hallazgo identificado 100");
    }
    assert_eq!(t.leer(|e| (e.mascota.hallazgos.len(), e.mascota.hallazgos_total)), (MAX_HALLAZGOS, 23));
    // El mismo reloj otra vez (lo reenvía `deck reloj`) no borra nada; otra exploración sí.
    atender(&t, &c, &format!("exploracion {}", ts + 600));
    assert_eq!(t.leer(|e| e.mascota.hallazgos_total), 23);
    assert_eq!(atender(&t, &c, "exploracion fin")["ok"], true);
    t.leer(|e| assert_eq!((e.mascota.fin_exploracion, e.mascota.hallazgos.len()), (None, MAX_HALLAZGOS), "al terminar se siguen viendo los últimos"));
    atender(&t, &c, &format!("exploracion {}", ts + 900));
    assert_eq!(t.leer(|e| (e.mascota.hallazgos.len(), e.mascota.hallazgos_total)), (0, 0));
}

#[test]
fn el_gps_sin_fix_tambien_sale_en_estado() {
    let (t, c) = (tablero(), catalogo());
    assert!(atender(&t, &c, "estado")["gps_receptor"].is_null(), "sin sonda de gps no hay nada que decir");
    let sondas = dogma::sondas::lanzar(&[], None, dogma::sondas::Ritmo::default());
    let p = sondas.posicion.clone();
    let ahora = std::time::Instant::now();
    for l in ["$GPGSV,1,1,00*79", "$GPGSA,A,1,,,,,,,,,,,,,,,*1E", "$PMTK705,AXN_5.1.6_3333_18041700,0005,1616D,1.0*6F", "ruido"] {
        p.trama(l, ahora);
    }
    drop(sondas);
    // El tablero solo publica la posición si hay sondas: aquí se arma el caso a mano.
    let g = dogma::control::gps_receptor(&p);
    assert_eq!((g["hablando"].as_bool(), g["tramas"].as_u64(), g["errores_de_suma"].as_u64()), (Some(true), Some(3), Some(1)), "{g}");
    assert_eq!((g["a_la_vista"].as_u64(), g["en_uso"].as_u64(), g["tipo_fix"].as_str()), (Some(0), Some(0), Some("sin fix")), "{g}");
    assert_eq!((g["modelo"].as_str(), g["pps"].as_str()), (Some("1616D"), Some("sin dispositivo")), "{g}");
}

#[test]
fn la_guardia_y_los_permisos_conocen_la_mascota() {
    // En una exploración: `deck muro mascota <gesto>` con un gesto de la lista y nada más.
    assert!(PERMITIDOS.contains(&"muro mascota"));
    assert!(reglas_permitidas().contains(&"Bash(deck muro mascota:*)".to_string()));
    for g in Gesto::TODOS {
        assert_eq!(permitido(&format!("deck muro mascota {}", g.nombre())), Ok("muro mascota"));
    }
    assert_eq!(permitido("deck muro mascota auto"), Ok("muro mascota"));
    for mal in [
        "deck muro mascota",
        "deck muro mascota feliz",
        "deck muro mascota hallazgo duda",
        "deck muro mascota \"texto libre\"",
        "deck muro mascota hallazgo; deck muro audio si",
        "deck muro mascota $(id)",
        "deck muro mascota --carpeta /tmp/x",
        "deck muro mascota -- hallazgo",
        // Lo que `deck` le cuenta al muro por su cuenta no es una orden del agente.
        "deck muro exploracion 1764489600",
        "deck muro exploracion fin",
        "deck muro hallazgo identificado 466.85",
        "deck muro cara hallazgo",
    ] {
        assert!(permitido(mal).is_err(), "la guardia dejó pasar: {mal}");
    }
    // El agente de la conversación ya tiene `deck muro` entero, y sus reglas le dicen cuándo usarla.
    let ajustes: serde_json::Value = serde_json::from_str(&std::fs::read_to_string("servicio/agente/settings.json").unwrap()).unwrap();
    assert!(ajustes["permissions"]["allow"].as_array().unwrap().iter().any(|r| r == "Bash(deck muro:*)"));
    let reglas = std::fs::read_to_string("servicio/agente/CLAUDE.md").unwrap();
    assert!(reglas.contains("deck muro mascota"), "las reglas del agente no mencionan la mascota");
    for g in Gesto::TODOS {
        assert!(reglas.contains(g.nombre()), "las reglas del agente no explican «{}»", g.nombre());
    }
    assert!(dogma::explorar::encargo(20.0, 60, "").contains("deck muro mascota"));
}
