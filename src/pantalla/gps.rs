//! POSICIÓN cuando el GPS no tiene fix: en vez de un «SIN POSICIÓN» a secas, lo que el receptor
//! dice de sí mismo. Si manda tramas, qué satélites oye, qué le falta y sus últimas líneas tal cual.

use super::*;
use crate::sondas::{Constelacion, DetalleGps, Posicion, Pps, Satelite};

/// Nivel de señal (dB-Hz) con el que la barra de un satélite se ve llena.
const SENAL_LLENA_DB: f32 = 50.0;

/// POSICIÓN sin fix. Reglas:
/// - normal y angosta: el GPS a la izquierda (50 %); a la derecha, SATÉLITES arriba y el
///   recorrido abajo; si a la derecha no hay 560 unidades de alto (chica), el recorrido se quita;
/// - ancha: tres columnas (GPS, SATÉLITES, recorrido); vertical: los tres apilados;
/// - en el panel del GPS mandan el titular, el diagnóstico y los datos más importantes; la consola
///   de tramas crudas se queda con al menos tres renglones si el alto da para ello;
/// - en SATÉLITES la tabla va primero: el cielo se dibuja si además caben 500 unidades de ancho
///   (a su lado) o 520 de alto (encima); la tabla pierde elevación y azimut antes que las barras.
pub(super) fn sin_fix(l: &L, r: Rect, e: &Estado, p: &Posicion, ahora: Instant) {
    let hueco = l.s(20.0);
    let (izq, sat, rec) = match l.forma {
        Forma::Vertical => {
            let (a, b) = (r.top() + r.height() * 0.46, r.top() + r.height() * 0.76);
            (
                Rect::from_min_max(r.min, pos2(r.right(), a)),
                Rect::from_min_max(pos2(r.left(), a + hueco), pos2(r.right(), b)),
                Some(Rect::from_min_max(pos2(r.left(), b + hueco), r.max)),
            )
        }
        Forma::Ancha => {
            let (a, b) = (r.left() + r.width() * 0.40, r.left() + r.width() * 0.74);
            (
                Rect::from_min_max(r.min, pos2(a, r.bottom())),
                Rect::from_min_max(pos2(a + hueco, r.top()), pos2(b, r.bottom())),
                Some(Rect::from_min_max(pos2(b + hueco, r.top()), r.max)),
            )
        }
        _ => {
            let a = r.left() + r.width() * 0.5;
            let izq = Rect::from_min_max(r.min, pos2(a, r.bottom()));
            if r.height() / l.k < 560.0 {
                (izq, Rect::from_min_max(pos2(a + hueco, r.top()), r.max), None)
            } else {
                let b = r.top() + r.height() * 0.62;
                (izq, Rect::from_min_max(pos2(a + hueco, r.top()), pos2(r.right(), b)), Some(Rect::from_min_max(pos2(a + hueco, b + hueco), r.max)))
            }
        }
    };
    let d = l.panel(izq, "D-01", &format!("GPS / {}", l.l2("受信機", "RECEIVER")), AMBAR);
    let s = l.panel(sat, "D-03", &format!("SATÉLITES / {}", l.l2("衛星", "SATELLITES")), VERDE_MEDIO);
    // Qué pasa con la sonda, por si el receptor no dice nada: no hay, está caída o corre muda.
    let sonda = match e.sondas.iter().find(|s| s.protocolo == "gps") {
        None => "No hay sonda de GPS activa: revisa su [[sonda]] en bandas.toml.",
        Some(s) if !s.corriendo && s.caidas > 0 => "La sonda de GPS está caída: revisa el puerto, el cable y que el receptor tenga corriente.",
        Some(_) => "El GPS no ha mandado ninguna trama: revisa el puerto, el cable y que el receptor tenga corriente.",
    };
    // Todo se dibuja con el candado del detalle tomado: aquí dentro no se vuelve a tocar `p`.
    p.detalle(|g| {
        receptor(l, d, g, sonda, ahora);
        satelites(l, s, g, ahora);
    });
    if let Some(rec) = rec {
        let dd = l.panel(rec, "D-02", &format!("RECORRIDO / {}", l.l2("航跡", "TRACK")), VERDE_MEDIO);
        recorrido(l, dd, e);
    }
}

/// Lo que se sabe en una frase: por qué no hay posición y si vale la pena esperar.
fn diagnostico(g: &DetalleGps, sonda: &str, ahora: Instant) -> (String, Color32) {
    if g.tramas == 0 {
        return (sonda.to_string(), ROJO);
    }
    if !g.hablando(ahora) {
        let hace_s = g.ultima.map_or(0, |t| ahora.saturating_duration_since(t).as_secs() as i64);
        return (format!("El GPS dejó de mandar tramas hace {}: revisa el puerto y la sonda.", hace(hace_s)), ROJO);
    }
    let con_senal = g.satelites(ahora).filter(|s| s.senal_db.is_some()).count();
    let (mut texto, color) = match g.a_la_vista(ahora) {
        None => ("El receptor manda tramas pero todavía no dice qué satélites ve.".to_string(), VERDE),
        Some(0) => ("El receptor responde pero no oye ningún satélite: es la antena o el lugar, no cuestión de esperar.".to_string(), AMBAR),
        Some(n) if con_senal == 0 => (format!("Tiene {n} satélites en su lista pero no oye a ninguno: es la antena o el lugar."), AMBAR),
        Some(n) if con_senal < 4 => (format!("Oye {con_senal} de {n} satélites: necesita al menos cuatro con buena señal. Busca cielo abierto."), AMBAR),
        Some(n) => (format!("Oye {con_senal} de {n} satélites: está calculando la posición; a cielo abierto es cuestión de esperar."), VERDE),
    };
    if g.fecha_creible() == Some(false) {
        texto.push_str(" Arrancó en frío (cree que es otra época): el primer fix tarda más.");
    }
    (texto, color)
}

/// El panel del receptor: titular, diagnóstico, datos y consola de tramas crudas.
fn receptor(l: &L, d: Rect, g: &DetalleGps, sonda: &str, ahora: Instant) {
    let alto_u = d.height() / l.k;
    let tam = (alto_u * 0.17).clamp(44.0, 120.0);
    let titular = l.tit_cabe(d.left_top(), Align2::LEFT_TOP, "SIN POSICIÓN", tam, AMBAR, d.width() * 0.66);
    l.tit_cabe(pos2(d.right(), titular.bottom()), Align2::RIGHT_BOTTOM, l.l2("位置不明", "NO FIX"), tam * 0.42, VERDE_MEDIO, d.width() * 0.3);
    let (texto, color) = diagnostico(g, sonda, ahora);
    let mut y = titular.bottom() + l.s(6.0);
    y = l.parrafo_hasta(pos2(d.left(), y), &texto, 20.0, color, d.width(), d.bottom(), if alto_u < 520.0 { 2 } else { 4 }) + l.s(10.0);

    let hablando = g.hablando(ahora);
    let raya = || "—".to_string();
    let vista = g.a_la_vista(ahora);
    let fix = g.tipo_fix(ahora);
    let dop = |v: Option<f32>| v.map_or("—".to_string(), |x| format!("{x:.1}"));
    let datos: [(&str, String, Color32); 12] = [
        (
            "TRAMAS",
            match g.por_segundo {
                _ if !hablando => "SIN TRAMAS".to_string(),
                Some(t) => format!("{t:.1} /s"),
                None => format!("{}", g.tramas),
            },
            if hablando { VERDE } else { ROJO },
        ),
        (
            "TIPO DE FIX",
            match fix {
                Some(3) => "3D",
                Some(2) => "2D",
                Some(_) => "SIN FIX",
                None => "—",
            }
            .to_string(),
            if fix.is_some_and(|m| m >= 2) { VERDE } else { AMBAR },
        ),
        ("A LA VISTA · EN USO", vista.map_or_else(raya, |n| format!("{n} · {}", g.en_uso_total(ahora))), if vista == Some(0) { AMBAR } else { VERDE }),
        ("ÚLTIMA TRAMA", g.ultima.map_or_else(raya, |t| format!("hace {}", hace(ahora.saturating_duration_since(t).as_secs() as i64))), if hablando { VERDE } else { ROJO }),
        ("HORA UTC DEL GPS", g.hora_utc.map_or_else(raya, |(h, m, s)| format!("{h:02}:{m:02}:{s:02}")), VERDE),
        (
            if g.fecha_creible() == Some(false) { "FECHA · NO ES DE HOY" } else { "FECHA DEL GPS" },
            g.fecha.map_or_else(raya, |(d, m, a)| format!("{d:02}/{m:02}/{a}")),
            if g.fecha_creible() == Some(false) { AMBAR } else { VERDE },
        ),
        ("ERRORES DE SUMA", format!("{}", g.errores), if g.errores > 0 { AMBAR } else { VERDE }),
        ("PDOP · HDOP · VDOP", if g.pdop.or(g.hdop).or(g.vdop).is_some() { format!("{} · {} · {}", dop(g.pdop), dop(g.hdop), dop(g.vdop)) } else { raya() }, VERDE),
        (
            "PULSO POR SEGUNDO",
            match g.pps {
                Pps::Pulso => "HAY PULSO",
                Pps::SinPulso => "SIN PULSO",
                Pps::SinDispositivo => "SIN /dev/pps0",
            }
            .to_string(),
            if g.pps == Pps::Pulso { VERDE } else { VERDE_MEDIO },
        ),
        ("MÓDULO", g.modelo.as_deref().map_or_else(raya, |m| recorta(m, 20)), VERDE),
        ("FIRMWARE", g.firmware.as_deref().map_or_else(raya, |f| recorta(f, 26)), VERDE),
        // Del puerto basta el final de la ruta: lo que distingue a un dispositivo de otro.
        ("PUERTO", g.puerto.as_deref().map_or("EL DEL GUION".to_string(), |p| recorta(p.rsplit('/').next().unwrap_or(p), 22)), VERDE),
    ];

    // Reparto del alto que queda: los datos piden sus renglones; la consola, al menos tres.
    const TAM_DATO: f32 = 30.0;
    const COLUMNA: f32 = 200.0;
    let (tam_cruda, paso_cruda, cabeza_consola) = (15.0, l.s(20.0), l.s(30.0));
    let libre = d.bottom() - y;
    let columnas = (((d.width() + l.s(20.0)) / l.s(COLUMNA + 20.0)).floor() as usize).max(1);
    let piden = l.alto_dato(TAM_DATO) * datos.len().div_ceil(columnas) as f32;
    let minimo_consola = cabeza_consola + paso_cruda * 3.0;
    let para_datos = if libre >= piden + minimo_consola {
        piden
    } else if libre >= l.alto_dato(TAM_DATO) + minimo_consola {
        // No cabe todo: los datos ceden renglones enteros hasta dejarle su mínimo a la consola.
        (((libre - minimo_consola) / l.alto_dato(TAM_DATO)).floor() * l.alto_dato(TAM_DATO)).max(l.alto_dato(TAM_DATO))
    } else {
        libre
    };
    l.datos(Rect::from_min_max(pos2(d.left(), y), pos2(d.right(), y + para_datos)), &datos, TAM_DATO, COLUMNA);
    y += para_datos + l.s(4.0);

    let renglones = ((d.bottom() - y - cabeza_consola) / paso_cruda).floor();
    if renglones < 2.0 {
        return;
    }
    l.mono_cabe(pos2(d.left(), y + l.s(8.0)), Align2::LEFT_CENTER, &format!("TRAMAS DEL RECEPTOR / {}", l.l2("生データ", "RAW NMEA")), 15.0, 13.0, VERDE_MEDIO, d.width());
    l.linea(pos2(d.left(), y + l.s(20.0)), pos2(d.right(), y + l.s(20.0)), 1.0, VERDE_TENUE);
    // Las letras que caben se miden: cada renglón se recorta en vez de encogerse distinto que su vecino.
    let por_letra = (l.ancho("0000000000", tam_cruda, FontFamily::Monospace) / 10.0).max(1.0);
    let letras = ((d.width() / por_letra).floor() as usize).max(8);
    let caben = renglones as usize;
    let saltar = g.crudas().len().saturating_sub(caben);
    for (i, (linea, bien)) in g.crudas().skip(saltar).enumerate() {
        let color = if !bien {
            ROJO
        } else if linea.starts_with("$P") {
            AMBAR
        } else if linea.get(3..6) == Some("GSV") {
            VERDE
        } else {
            VERDE_MEDIO
        };
        l.mono(pos2(d.left(), y + cabeza_consola + paso_cruda * i as f32), Align2::LEFT_TOP, recorta(linea, letras), tam_cruda, color);
    }
    if g.crudas().len() == 0 {
        l.mono(pos2(d.left(), y + cabeza_consola), Align2::LEFT_TOP, "(nada todavía)", tam_cruda, VERDE_TENUE);
    }
}

fn color_satelite(g: &DetalleGps, s: &Satelite, ahora: Instant) -> Color32 {
    if g.en_uso(s, ahora) {
        VERDE
    } else if s.senal_db.is_some() {
        AMBAR
    } else {
        VERDE_MEDIO
    }
}

/// El panel de satélites: resumen, cielo (si cabe) y tabla del más fuerte al más débil.
fn satelites(l: &L, s: Rect, g: &DetalleGps, ahora: Instant) {
    let ancho_u = s.width() / l.k;
    let vista = g.a_la_vista(ahora).filter(|_| g.hablando(ahora));
    let total = g.satelites(ahora).count();
    let Some(n) = vista.filter(|n| *n > 0 && total > 0) else {
        let (titular, detalle) = match vista {
            Some(_) => {
                let lleva = g.primera.map_or(String::new(), |t| format!(" Lleva {} mandando tramas.", hace(ahora.saturating_duration_since(t).as_secs() as i64)));
                ("0 A LA VISTA", format!("el receptor no oye ningún satélite: antena desconectada, sin cielo a la vista o pegada a la pantalla.{lleva}"))
            }
            None => ("SIN DATOS", "el receptor no ha dicho qué satélites ve (tramas GSV)".to_string()),
        };
        l.vacio(s, titular, &detalle);
        return;
    };
    let con_senal = g.satelites(ahora).filter(|x| x.senal_db.is_some()).count();
    let mut resumen = format!("A LA VISTA {n} · CON SEÑAL {con_senal} · EN USO {}", g.en_uso_total(ahora));
    let por_constelacion: Vec<String> = Constelacion::TODAS.iter().filter_map(|k| g.vistos_de(*k, ahora).map(|v| format!("{} {v}", k.corto()))).collect();
    if ancho_u >= 700.0 {
        resumen = format!("{resumen}   ({})", por_constelacion.join(" · "));
    }
    l.mono_cabe(pos2(s.left(), s.top() + l.s(8.0)), Align2::LEFT_CENTER, &resumen, 17.0, 13.0, VERDE, s.width());
    let zona = Rect::from_min_max(pos2(s.left(), s.top() + l.s(30.0)), s.max);
    let zona_u = zona.height() / l.k;

    // El cielo, si cabe: al lado de la tabla o encima de ella.
    let tabla = if ancho_u >= 500.0 && zona_u >= 200.0 {
        let lado = zona.height().min(zona.width() * 0.46);
        cielo(l, Rect::from_min_size(pos2(zona.left(), zona.center().y - lado / 2.0), vec2(lado, lado)), g, ahora);
        Rect::from_min_max(pos2(zona.left() + lado + l.s(20.0), zona.top()), zona.max)
    } else if zona_u >= 490.0 {
        let lado = zona.width().min(zona.height() * 0.45);
        cielo(l, Rect::from_min_size(pos2(zona.center().x - lado / 2.0, zona.top()), vec2(lado, lado)), g, ahora);
        Rect::from_min_max(pos2(zona.left(), zona.top() + lado + l.s(14.0)), zona.max)
    } else {
        zona
    };

    // La tabla. Columnas contadas en letras; si no caben con su barra, se van elevación y azimut.
    let (paso, tam) = l.renglon();
    let paso = paso.min(l.s(30.0)).max(l.s(tam) * 1.3);
    let por_letra = (l.ancho("0000000000", tam, FontFamily::Monospace) / 10.0).max(1.0);
    let marca = l.s(20.0);
    let completa = tabla.width() >= marca + por_letra * 22.0 + l.s(70.0);
    let (cabecera, letras) = if completa { ("SIS  N.   EL  AZIM  dB", 22.0) } else { ("SIS  N.  dB", 11.0) };
    let x = tabla.left() + marca;
    let max_texto = tabla.right() - x;
    l.mono_cabe(pos2(x, tabla.top()), Align2::LEFT_TOP, cabecera, tam, 13.0, VERDE_MEDIO, max_texto);
    let x_barra = x + por_letra * (letras + 1.5);
    let ancho_barra = tabla.right() - x_barra;
    let caben = (((tabla.height() - paso) / paso).floor() as usize).max(1);
    // Si no caben todos, el último renglón dice cuántos faltan.
    let mostrar = if total > caben { caben.saturating_sub(1) } else { total };
    for (i, sat) in g.satelites(ahora).take(mostrar).enumerate() {
        let y = tabla.top() + paso * (i + 1) as f32;
        let color = color_satelite(g, sat, ahora);
        let centro = pos2(tabla.left() + l.s(7.0), y + paso * 0.42);
        if g.en_uso(sat, ahora) {
            l.hexagono(centro, 6.0, color, color, 1.0);
        } else {
            l.hexagono(centro, 5.0, NEGRO, color, 1.5);
        }
        let db = sat.senal_db.map_or("--".to_string(), |d| format!("{d:>2}"));
        let texto = if completa {
            let elevacion = sat.elevacion.map_or("--°".to_string(), |v| format!("{v:>2}°"));
            let azimut = sat.azimut.map_or(" ---°".to_string(), |v| format!(" {v:03}°"));
            format!("{:<3} {:>3}  {elevacion} {azimut}  {db}", sat.constelacion.corto(), sat.numero)
        } else {
            format!("{:<3} {:>3}  {db}", sat.constelacion.corto(), sat.numero)
        };
        l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, &texto, tam, 13.0, color, max_texto);
        if ancho_barra >= l.s(40.0) {
            let fondo = Rect::from_min_size(pos2(x_barra, y + paso * 0.22), vec2(ancho_barra, paso * 0.42));
            l.p.rect_filled(fondo, 0.0, VERDE_FONDO);
            if let Some(d) = sat.senal_db {
                l.p.rect_filled(Rect::from_min_size(fondo.min, vec2(ancho_barra * (d as f32 / SENAL_LLENA_DB).min(1.0), fondo.height())), 0.0, color);
            }
        }
    }
    if total > mostrar {
        let y = tabla.top() + paso * (mostrar + 1) as f32;
        l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, &format!("+ {} más", total - mostrar), tam, 13.0, VERDE_MEDIO, max_texto);
    }
}

/// El cielo visto desde el deck: el borde es el horizonte, el centro el cenit y el norte va arriba.
/// Los satélites en uso van rellenos de verde; los que se oyen, de ámbar; los que no, huecos.
fn cielo(l: &L, r: Rect, g: &DetalleGps, ahora: Instant) {
    let margen = l.s(20.0);
    let radio = (r.width().min(r.height()) / 2.0 - margen).max(l.s(20.0));
    let c = r.center() + vec2(0.0, margen * 0.4);
    let fino = Stroke::new(l.s(1.0).max(1.0), VERDE_TENUE);
    for fraccion in [1.0, 2.0 / 3.0, 1.0 / 3.0] {
        l.p.circle_stroke(c, radio * fraccion, if fraccion == 1.0 { Stroke::new(l.s(2.0).max(1.0), VERDE_MEDIO) } else { fino });
    }
    l.p.line_segment([c - vec2(radio, 0.0), c + vec2(radio, 0.0)], fino);
    l.p.line_segment([c - vec2(0.0, radio), c + vec2(0.0, radio)], fino);
    l.mono(c - vec2(0.0, radio + l.s(3.0)), Align2::CENTER_BOTTOM, "N", 15.0, VERDE_MEDIO);
    for sat in g.satelites(ahora) {
        let (Some(elevacion), Some(azimut)) = (sat.elevacion, sat.azimut) else { continue };
        let distancia = radio * (90.0 - elevacion as f32) / 90.0;
        let angulo = (azimut as f32).to_radians();
        let donde = c + vec2(angulo.sin(), -angulo.cos()) * distancia;
        let color = color_satelite(g, sat, ahora);
        let relleno = if sat.senal_db.is_some() { color } else { NEGRO };
        // GPS en hexágono; las demás constelaciones, en rombo.
        if sat.constelacion == Constelacion::Gps {
            l.hexagono(donde, 8.0, relleno, color, 1.5);
        } else {
            let m = l.s(8.0);
            l.p.add(Shape::convex_polygon(vec![donde - vec2(0.0, m), donde + vec2(m, 0.0), donde + vec2(0.0, m), donde - vec2(m, 0.0)], relleno, Stroke::new(l.s(1.5).max(1.0), color)));
        }
    }
}
