//! Elegir qué bandas se barren: la selección de planes y turnos, AJUSTES, el control y el motor.
//! (SPEC-ajustes.md, «Elegir qué bandas se barren».)

use dogma::ajustes::{Ajustes, Fila, Item, Panel, Rapido, Vigentes};
use dogma::bandas::Config;
use dogma::catalogo::Catalogo;
use dogma::control::atender;
use dogma::seleccion::{turnos_que_tocan, Oferta, Seleccion};
use dogma::tablero::Tablero;
use std::path::{Path, PathBuf};

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).unwrap()
}

fn carpeta(nombre: &str) -> PathBuf {
    let c = std::env::temp_dir().join(format!("dogma-seleccion-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&c);
    std::fs::create_dir_all(&c).unwrap();
    c
}

fn panel(ruta: PathBuf) -> Panel {
    let c = cfg();
    let base = Vigentes::de(&c, 20.0);
    Panel::nuevo(ruta, Ajustes::default(), base.clone(), base, String::new()).con_oferta(Oferta::de(&c))
}

fn lista(n: &[&str]) -> Option<Vec<String>> {
    Some(n.iter().map(|s| s.to_string()).collect())
}

fn nombres(v: Vec<&dogma::seleccion::Opcion>) -> Vec<String> {
    v.iter().map(|o| o.nombre.clone()).collect()
}

/// Estos planes en el orden en que se barren (por prioridad), que es como queda una selección.
fn en_orden(n: &[&str]) -> Vec<String> {
    cfg().elegir(&[]).unwrap().iter().filter(|p| n.contains(&p.nombre.as_str())).map(|p| p.nombre.clone()).collect()
}

/// El renglón de un plan en la lista de AJUSTES.
fn renglon(nombre: &str) -> usize {
    cfg().elegir(&[]).unwrap().iter().position(|p| p.nombre == nombre).unwrap()
}

#[test]
fn la_oferta_del_repo_son_diez_planes_y_cinco_turnos_y_sin_seleccion_es_lo_de_siempre() {
    let c = cfg();
    let o = Oferta::de(&c);
    // Los planes que no son de fondo, en el orden en que se barren; «todo» (de fondo) no se ofrece.
    assert_eq!(nombres(o.planes.iter().collect()), c.elegir(&[]).unwrap().iter().map(|p| p.nombre.clone()).collect::<Vec<_>>());
    assert_eq!(o.planes.len(), 10);
    assert!(!o.planes.iter().any(|p| p.nombre == "todo"));
    assert_eq!(nombres(o.turnos.iter().collect()), ["sensores-433", "sensores-915", "adsb", "aprs", "alerta"]);

    let todo = Seleccion::default();
    assert!(todo.es_todo() && o.resumen(&todo).is_none() && !o.vacia(&todo));
    assert!(o.planes.iter().all(|p| todo.plan(&p.nombre)) && todo.alerta());
    // Con «todo», los turnos de cada vuelta son exactamente los de antes.
    for vuelta in 1..=24 {
        let antes: Vec<&str> = c.turnos_de(vuelta).iter().map(|t| t.nombre.as_str()).collect();
        let ahora: Vec<&str> = turnos_que_tocan(&c, &todo, vuelta, false).iter().map(|t| t.nombre.as_str()).collect();
        assert_eq!(antes, ahora, "vuelta {vuelta}");
    }
}

#[test]
fn la_seleccion_filtra_planes_y_turnos() {
    let c = cfg();
    let o = Oferta::de(&c);
    let sel = Seleccion { planes: lista(&["fm", "aerea"]), turnos: lista(&["adsb"]) };
    assert_eq!(nombres(o.planes_de(&sel)), en_orden(&["fm", "aerea"]));
    assert_eq!(nombres(o.turnos_de(&sel)), ["adsb"]);
    assert!(sel.plan("fm") && !sel.plan("2m") && !sel.alerta());
    assert_eq!(o.resumen(&sel).as_deref(), Some("2 DE 10 BANDAS · 1 TURNO"));
    // El turno marcado sigue su «cada» mientras haya planes; sin planes corre en todas las vueltas.
    let cada = c.turnos.iter().find(|t| t.nombre == "adsb").unwrap().cada;
    for vuelta in 1..=12 {
        let con: Vec<&str> = turnos_que_tocan(&c, &sel, vuelta, false).iter().map(|t| t.nombre.as_str()).collect();
        assert_eq!(con, if vuelta % cada == 0 { vec!["adsb"] } else { vec![] }, "vuelta {vuelta}");
        let sin: Vec<&str> = turnos_que_tocan(&c, &sel, vuelta, true).iter().map(|t| t.nombre.as_str()).collect();
        assert_eq!(sin, ["adsb"], "sin planes, vuelta {vuelta}");
    }
    // Un turno apagado en bandas.toml corre si se marca a propósito.
    let mut c2 = cfg();
    c2.turnos.iter_mut().find(|t| t.nombre == "aprs").unwrap().activo = false;
    assert!(turnos_que_tocan(&c2, &Seleccion::default(), 60, false).iter().all(|t| t.nombre != "aprs"));
    assert!(!Oferta::de(&c2).turnos.iter().find(|t| t.nombre == "aprs").unwrap().de_fabrica);
    let con_el = Seleccion { planes: None, turnos: lista(&["aprs"]) };
    assert!(turnos_que_tocan(&c2, &con_el, 60, false).iter().any(|t| t.nombre == "aprs"));
    // Más resúmenes para la cabecera.
    assert_eq!(o.resumen(&Seleccion { planes: lista(&["fm"]), turnos: lista(&[]) }).as_deref(), Some("SOLO: FM"));
    assert_eq!(o.resumen(&Seleccion { planes: lista(&["fm", "aerea", "2m"]), turnos: None }).as_deref(), Some("3 DE 10 BANDAS"));
    assert_eq!(o.resumen(&Seleccion { planes: lista(&[]), turnos: lista(&["adsb", "alerta"]) }).as_deref(), Some("SIN BANDAS · 2 TURNOS"));
    assert_eq!(o.resumen(&Seleccion { planes: None, turnos: lista(&["alerta"]) }).as_deref(), Some("1 DE 5 TURNOS"));
}

#[test]
fn un_nombre_que_ya_no_existe_se_ignora_con_aviso_y_lo_igual_a_fabrica_se_guarda_como_nada() {
    let o = Oferta::de(&cfg());
    let (sel, avisos) = o.normalizar(&Seleccion { planes: lista(&["aerea", "plan-viejo", "fm", "fm"]), turnos: lista(&["turno-viejo", "adsb"]) });
    assert_eq!(sel, Seleccion { planes: Some(en_orden(&["fm", "aerea"])), turnos: lista(&["adsb"]) }, "sin repetidos y en el orden del barrido");
    assert_eq!(avisos.len(), 2);
    assert!(avisos[0].contains("plan-viejo") && avisos[1].contains("turno-viejo") && avisos[0].contains("se ignora"), "{avisos:?}");
    // Todos los planes y los turnos activos, escritos uno por uno, son «todo».
    let todos: Vec<String> = o.planes.iter().map(|p| p.nombre.clone()).collect();
    let activos: Vec<String> = o.turnos.iter().filter(|t| t.de_fabrica).map(|t| t.nombre.clone()).collect();
    assert!(o.normalizar(&Seleccion { planes: Some(todos), turnos: Some(activos) }).0.es_todo());
    // Si solo quedaban nombres viejos, no queda nada: el arranque lo detecta y barre todo.
    let (nada, _) = o.normalizar(&Seleccion { planes: lista(&["plan-viejo"]), turnos: lista(&["turno-viejo"]) });
    assert!(o.vacia(&nada));
}

#[test]
fn en_ajustes_se_marca_se_guarda_se_relee_y_lo_vacio_se_rechaza() {
    let ruta = carpeta("panel").join("ajustes.toml");
    let mut p = panel(ruta.clone());
    assert_eq!(p.texto(Fila::Bandas), "TODO");
    assert!(Fila::Bandas.es_accion() && !p.cambiar_fila(Fila::Bandas, 1), "se abre con Enter, no se cambia con flechas");
    assert!(p.lista.is_none() && !p.marcar(), "con la lista cerrada no se marca nada");
    p.abrir_lista();
    assert_eq!(p.items().len(), 10 + 3 + 5);
    assert_eq!(p.item(), Some(Item::Plan(0)));
    // Desmarca fm y 2m.
    p.lista = Some(renglon("fm"));
    assert!(p.marcar());
    p.lista = Some(renglon("2m"));
    assert!(p.marcar());
    assert!(!p.vigentes.seleccion.plan("fm") && !p.vigentes.seleccion.plan("2m") && p.vigentes.seleccion.plan("aerea"));
    assert_eq!(p.texto(Fila::Bandas), "8 DE 10 BANDAS");
    assert!(!p.marcado(Item::Plan(renglon("fm"))) && p.marcado(Item::Plan(renglon("aerea"))) && !p.marcado(Item::Modo(Rapido::Todo)));
    // Quedó guardado, y al volver a arrancar se relee igual.
    let guardado = Ajustes::leer(&ruta).unwrap();
    assert_eq!(guardado.planes.as_ref().map(Vec::len), Some(8));
    assert_eq!(guardado.turnos, None, "los turnos no se tocaron: sin la clave");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    assert!(texto.contains("planes = [") && !texto.contains("turnos"), "{texto}");
    assert_eq!(Vigentes::de(&cfg(), 20.0).con(&guardado).seleccion, p.vigentes.seleccion);
    // La vuelta: el cursor da la vuelta y salta de columna.
    p.lista = Some(0);
    p.mover_lista(-1);
    assert_eq!(p.item(), Some(Item::Turno(4)));
    p.saltar_columna();
    assert_eq!(p.item(), Some(Item::Plan(0)));
    p.saltar_columna();
    assert_eq!(p.item(), Some(Item::Modo(Rapido::Todo)));

    // Atajos: ninguna banda (quedan los turnos) y, sin turnos, ya no se puede.
    assert!(p.todas(false));
    assert_eq!(p.texto(Fila::Bandas), "SIN BANDAS · 5 TURNOS");
    let turnos: Vec<usize> = (0..5).filter(|i| p.marcado(Item::Turno(*i))).collect();
    p.lista = Some(13);
    for (n, i) in turnos.iter().enumerate() {
        p.lista = Some(13 + i);
        let ultimo = n + 1 == turnos.len();
        assert_eq!(p.marcar(), !ultimo, "el último turno no se puede apagar");
    }
    assert!(p.aviso_lista.as_deref().is_some_and(|a| a.contains("TODO APAGADO")), "{:?}", p.aviso_lista);
    assert_eq!(nombres(p.oferta.turnos_de(&p.vigentes.seleccion)).len(), 1, "se conserva lo anterior");
    assert_eq!(Ajustes::leer(&ruta).unwrap().turnos.map(|t| t.len()), Some(1));
    // Todas de vuelta, y el aviso se borra con el siguiente cambio aceptado.
    assert!(p.todas(true) && p.aviso_lista.is_none());
    assert!(p.vigentes.seleccion.planes.is_none());
    // Restablecer vuelve a todo y borra las claves.
    p.restablecer();
    assert!(p.vigentes.seleccion.es_todo());
    assert_eq!(Ajustes::leer(&ruta).unwrap(), Ajustes::default());
}

#[test]
fn los_modos_rapidos_equivalen_a_su_seleccion() {
    let ruta = carpeta("modos").join("ajustes.toml");
    let mut p = panel(ruta.clone());
    p.abrir_lista();
    assert!(p.marcado(Item::Modo(Rapido::Todo)));
    assert!(!p.modo_rapido(Rapido::Todo), "ya estaba en todo: no cambia nada");

    assert!(p.modo_rapido(Rapido::Aviones));
    assert_eq!(p.vigentes.seleccion, Seleccion { planes: lista(&[]), turnos: lista(&["adsb"]) });
    assert_eq!(p.texto(Fila::Bandas), "SOLO: AVIONES");
    assert!(p.marcado(Item::Modo(Rapido::Aviones)) && !p.marcado(Item::Modo(Rapido::Todo)) && !p.marcado(Item::Plan(0)) && p.marcado(Item::Turno(2)));
    let g = Ajustes::leer(&ruta).unwrap();
    assert_eq!((g.planes, g.turnos), (lista(&[]), lista(&["adsb"])));

    assert!(p.modo_rapido(Rapido::Alertas));
    assert_eq!(p.vigentes.seleccion, Seleccion { planes: lista(&[]), turnos: lista(&["alerta"]) });
    assert_eq!(p.texto(Fila::Bandas), "SOLO: ALERTAS");
    assert!(p.vigentes.seleccion.alerta());

    // Con el cursor en «TODO», Enter lo pone.
    p.lista = Some(10);
    assert_eq!(p.item(), Some(Item::Modo(Rapido::Todo)));
    assert!(p.marcar() && p.vigentes.seleccion.es_todo());
    assert_eq!(Ajustes::leer(&ruta).unwrap(), Ajustes::default(), "todo = sin claves");

    // Sin turno de aviones o sin alerta en bandas.toml, el modo se rechaza con su porqué.
    let mut c = cfg();
    c.turnos.retain(|t| t.nombre != "adsb");
    c.alerta.activo = false;
    let o = Oferta::de(&c);
    assert!(o.solo_aviones().unwrap_err().contains("adsb") && o.solo_alertas().unwrap_err().contains("[alerta]"));
    let base = Vigentes::de(&c, 20.0);
    let mut p = Panel::nuevo(ruta, Ajustes::default(), base.clone(), base, String::new()).con_oferta(o);
    assert!(!p.modo_rapido(Rapido::Aviones) && p.aviso_lista.is_some() && p.vigentes.seleccion.es_todo());
}

#[test]
fn el_control_valida_nombres_y_no_toca_lo_guardado() {
    let c = cfg();
    let t = Tablero::nuevo(&c);
    let cat = Catalogo::default();
    let estado = |t: &Tablero| atender(t, &cat, "estado")["seleccion"].clone();
    let s = estado(&t);
    assert_eq!((s["todo"].clone(), s["resumen"].clone(), s["por_control"].clone()), (true.into(), serde_json::Value::Null, false.into()), "{s}");
    assert_eq!(s["planes"].as_array().unwrap().len(), 10);

    let r = atender(&t, &cat, "solo fm aerea");
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["seleccion"]["planes"], serde_json::json!(en_orden(&["fm", "aerea"])));
    assert_eq!(r["seleccion"]["turnos"], serde_json::json!([]));
    assert_eq!(t.seleccion_vigente(), Seleccion { planes: Some(en_orden(&["fm", "aerea"])), turnos: lista(&[]) });
    assert!(t.selecciones().0.es_todo(), "lo de AJUSTES no se tocó");
    let s = estado(&t);
    assert_eq!((s["todo"].clone(), s["resumen"].clone(), s["por_control"].clone(), s["en_ajustes"].clone()), (false.into(), "2 DE 10 BANDAS · 0 TURNOS".into(), true.into(), "TODO".into()), "{s}");
    assert_eq!(t.resumen_seleccion().as_deref(), Some("2 DE 10 BANDAS · 0 TURNOS"));

    // Lista cerrada: lo que no existe se rechaza, y un nombre que es plan y turno pide prefijo.
    for (mala, dice) in [("solo", "necesita"), ("solo nada", "no existe"), ("solo fm; rm -rf x", "no existe"), ("solo adsb", "plan:adsb o turno:adsb"), ("solo plan:aprs", "no existe"), ("solo turno:fm", "no existe"), ("solo alerta", "plan:alerta")] {
        let r = atender(&t, &cat, mala);
        assert!(r["ok"] == false && r["error"].as_str().unwrap().contains(dice), "{mala}: {r}");
    }
    assert_eq!(t.seleccion_vigente().planes, Some(en_orden(&["fm", "aerea"])), "una orden rechazada no cambia nada");
    assert_eq!(atender(&t, &cat, "solo turno:adsb plan:adsb FM")["seleccion"]["planes"], serde_json::json!(en_orden(&["fm", "adsb"])));
    assert_eq!(atender(&t, &cat, "solo aviones")["seleccion"]["resumen"], "SOLO: AVIONES");
    assert_eq!(t.seleccion_vigente(), Oferta::de(&c).solo_aviones().unwrap());
    assert_eq!(atender(&t, &cat, "solo alertas")["seleccion"]["resumen"], "SOLO: ALERTAS");
    let r = atender(&t, &cat, "solo todo");
    assert_eq!((r["seleccion"]["todo"].clone(), r["seleccion"]["por_control"].clone()), (true.into(), true.into()));

    // «restaurar» deja lo de AJUSTES; y un cambio en AJUSTES manda sobre lo del control.
    let en_ajustes = Seleccion { planes: lista(&["2m"]), turnos: None };
    t.seleccionar(&en_ajustes);
    atender(&t, &cat, "solo aviones");
    assert_eq!(atender(&t, &cat, "solo restaurar")["seleccion"]["planes"], serde_json::json!(["2m"]));
    assert_eq!(t.seleccion_vigente(), en_ajustes);
    atender(&t, &cat, "solo aviones");
    t.seleccionar(&en_ajustes);
    assert_eq!(t.resumen_seleccion().as_deref(), Some("SOLO: AVIONES"), "repetir lo mismo en AJUSTES no borra lo del control");
    t.seleccionar(&Seleccion::default());
    assert!(t.seleccion_vigente().es_todo() && t.selecciones().1.is_none());
    // Con --plan los planes de la corrida mandan: la selección de planes no aplica.
    atender(&t, &cat, "solo fm");
    t.planes_por_linea();
    assert_eq!(t.seleccion_vigente(), Seleccion { planes: None, turnos: lista(&[]) });
    assert!(atender(&t, &cat, "ayuda")["ayuda"].as_str().unwrap().contains("solo <"));
}

#[test]
fn la_guardia_de_la_exploracion_deja_pasar_solo_con_nombres() {
    use dogma::explorar::permitido;
    for bien in ["deck muro solo fm aerea", "deck muro solo turno:adsb", "deck muro solo todo", "deck muro solo restaurar"] {
        assert_eq!(permitido(bien), Ok("muro solo"), "{bien}");
    }
    for mal in ["deck muro solo", "deck muro solo --todo", "deck muro solo fm; ls", "deck muro solo $(ls)"] {
        assert!(permitido(mal).is_err(), "{mal}");
    }
}

// ------------------------------------------------------------------ el motor, de punta a punta

/// Un bandas.toml como el del repo, con la escucha de alerta de un segundo y por vueltas.
fn bandas_rapidas(dir: &Path) -> PathBuf {
    let original = include_str!("../bandas.toml");
    let (largo, por_hora) = ("segundos = 60          # lo que dura cada escucha", "cada_min = 1440 ");
    assert!(original.contains(largo) && original.contains(por_hora));
    let ruta = dir.join("bandas.toml");
    std::fs::write(&ruta, original.replace(largo, "segundos = 1 #").replace(por_hora, "# cada_min = 1440 ")).unwrap();
    ruta
}

fn dogma(dir: &Path, ajustes: &str, extra: &[&str]) -> (String, String) {
    if !ajustes.is_empty() {
        std::fs::write(dir.join("ajustes.toml"), ajustes).unwrap();
    }
    let salida = std::process::Command::new(env!("CARGO_BIN_EXE_dogma"))
        .args(["--sintetico", "96.1:40", "--sin-registro", "--sin-pantalla", "--sin-sondas", "--bandas"])
        .arg(bandas_rapidas(dir))
        .arg("--ajustes")
        .arg(dir.join("ajustes.toml"))
        .args(extra)
        .env("DOGMA_SOCKET", dir.join("dogma.sock"))
        .output()
        .unwrap();
    let (fuera, error) = (String::from_utf8_lossy(&salida.stdout).into_owned(), String::from_utf8_lossy(&salida.stderr).into_owned());
    assert!(salida.status.success(), "{error}");
    (fuera, error)
}

/// Los planes barridos, en orden, tal como salen en la terminal (`[1] fm  …`).
fn barridos(fuera: &str) -> Vec<String> {
    fuera.lines().filter(|l| l.starts_with('[') && l.contains(" saltos en ")).map(|l| l.split_whitespace().nth(1).unwrap().to_string()).collect()
}

#[test]
fn el_motor_barre_solo_lo_marcado_y_con_todo_barre_lo_de_siempre() {
    let dir = carpeta("motor");
    let todos: Vec<String> = cfg().elegir(&[]).unwrap().iter().map(|p| p.nombre.clone()).collect();
    // Sin ajustes: los diez planes, en su orden, y el emisor sintético aparece en FM.
    let (fuera, _) = dogma(&dir, "", &["--vueltas", "1"]);
    assert_eq!(barridos(&fuera), todos);
    assert!(fuera.contains("96.1000 MHz"), "{fuera}");
    // Con dos planes marcados, solo esos; la alerta (sin tocar los turnos) sigue con su «cada».
    let (fuera, _) = dogma(&dir, "planes = [\"aerea\", \"fm\"]\n", &["--vueltas", "2"]);
    assert_eq!(barridos(&fuera), [en_orden(&["fm", "aerea"]), en_orden(&["fm", "aerea"])].concat());
    // Un plan que ya no existe se ignora con aviso; --plan manda sobre lo guardado.
    let (fuera, error) = dogma(&dir, "planes = [\"fm\", \"plan-viejo\"]\n", &["--vueltas", "1"]);
    assert_eq!(barridos(&fuera), ["fm"]);
    assert!(error.contains("plan-viejo") && error.contains("se ignora"), "{error}");
    let (fuera, _) = dogma(&dir, "planes = [\"fm\"]\n", &["--vueltas", "1", "--plan", "2m"]);
    assert_eq!(barridos(&fuera), ["2m"]);
    // Una selección que no deja nada: se avisa y se barre todo.
    let (fuera, error) = dogma(&dir, "planes = [\"plan-viejo\"]\nturnos = []\n", &["--vueltas", "1"]);
    assert_eq!(barridos(&fuera), todos);
    assert!(error.contains("no deja nada que barrer"), "{error}");
}

#[test]
fn solo_alertas_escucha_en_cada_vuelta_y_solo_aviones_sin_radio_espera_sin_girar_en_vacio() {
    let dir = carpeta("solo");
    // SOLO ALERTAS: ningún plan; la escucha corre en las tres vueltas aunque su «cada» sea 6.
    let (fuera, _) = dogma(&dir, "planes = []\nturnos = [\"alerta\"]\n", &["--vueltas", "3"]);
    assert!(barridos(&fuera).is_empty(), "{fuera}");
    assert_eq!(fuera.lines().filter(|l| l.contains("turno alerta")).count(), 3, "{fuera}");
    // SOLO AVIONES con fuente sintética: el decodificador no puede correr. No barre nada, lo dice
    // una vez y cada vuelta espera en vez de girar en vacío.
    let t0 = std::time::Instant::now();
    let (fuera, error) = dogma(&dir, "planes = []\nturnos = [\"adsb\"]\n", &["--vueltas", "3"]);
    assert!(barridos(&fuera).is_empty() && !fuera.contains("turno alerta"), "{fuera}");
    assert_eq!(error.matches("NADA QUE BARRER").count(), 1, "{error}");
    assert!(error.contains("SOLO: AVIONES") && error.contains("solo todo"), "{error}");
    assert!(t0.elapsed().as_secs_f64() >= 3.9, "dos esperas de 2 s entre tres vueltas: tardó {:.1} s", t0.elapsed().as_secs_f64());
}
