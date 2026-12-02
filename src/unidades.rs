//! Unidades de aviación con su valor métrico al lado. Es el único lugar del código Rust donde se
//! convierte: el muro, la web, la API, el MCP, `dogma-remoto` y `deck` usan estas funciones (o
//! el texto que ya dejaron en el JSON) y no hacen cuentas por su lado. La app del iPhone tiene
//! una sola función equivalente (`Unidades` en DogmaKit) y una prueba que compara su salida con
//! la de aquí.
//!
//! Criterio (SPEC-adsb, ampliación 2026-12-02):
//! - altitud: «7 500 ft · 2.3 km» (km con un decimal); por debajo de 1 km, en metros: «900 ft · 274 m».
//! - velocidad: «452 kt · 837 km/h».
//! - vertical: «+1 280 ft/min · +6.5 m/s» (signo explícito; 0 sin signo).
//! - distancia: «51.2 km · 27.6 NM».
//!
//! Los miles se separan con un espacio («31 000»), igual en todas las interfaces. Redondeo: al
//! entero o a la décima más cercana, las mitades lejos de cero (`f64::round`).

use serde_json::{json, Map, Value};

/// Metros en un pie (exacto, por definición).
pub const METROS_POR_PIE: f64 = 0.3048;
/// Kilómetros en una milla náutica (exacto, por definición).
pub const KM_POR_MILLA_NAUTICA: f64 = 1.852;

/// Un entero con los miles separados por espacio: 31000 → «31 000», -1500 → «-1 500».
pub fn miles(n: i64) -> String {
    let digitos = n.unsigned_abs().to_string();
    let mut s = String::with_capacity(digitos.len() + digitos.len() / 3 + 1);
    if n < 0 {
        s.push('-');
    }
    for (i, c) in digitos.chars().enumerate() {
        if i > 0 && (digitos.len() - i) % 3 == 0 {
            s.push(' ');
        }
        s.push(c);
    }
    s
}

/// Redondea a una décima, las mitades lejos de cero.
fn decima(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Una décima con signo explícito («+6.5», «-0.3»), o «0.0».
fn con_signo(x: f64) -> String {
    let d = decima(x);
    if d == 0.0 {
        "0.0".into()
    } else {
        format!("{}{:.1}", if d > 0.0 { "+" } else { "-" }, d.abs())
    }
}

/// La altitud en metros o kilómetros: bajo 1 km en metros enteros, desde 1 km con un decimal.
pub fn metros_o_km(metros: f64) -> String {
    let m = metros.round();
    if m.abs() < 1000.0 {
        format!("{} m", m as i64)
    } else {
        format!("{:.1} km", decima(metros / 1000.0))
    }
}

/// «31 000 ft · 9.4 km».
pub fn altitud(pies: f64) -> String {
    format!("{} ft · {}", miles(pies.round() as i64), metros_o_km(pies * METROS_POR_PIE))
}

/// «452 kt · 837 km/h».
pub fn velocidad(nudos: f64) -> String {
    format!("{} kt · {} km/h", miles(nudos.round() as i64), miles((nudos * KM_POR_MILLA_NAUTICA).round() as i64))
}

/// «+1 280 ft/min · +6.5 m/s»; nivelado: «0 ft/min · 0.0 m/s».
pub fn vertical(pies_por_minuto: f64) -> String {
    let p = pies_por_minuto.round() as i64;
    let signo = if p > 0 { "+" } else { "" };
    format!("{signo}{} ft/min · {} m/s", miles(p), con_signo(pies_por_minuto * METROS_POR_PIE / 60.0))
}

/// «51.2 km · 27.6 NM».
pub fn distancia(km: f64) -> String {
    format!("{:.1} km · {:.1} NM", decima(km), decima(km / KM_POR_MILLA_NAUTICA))
}

/// Los textos con las dos unidades de lo que traiga un avión (o un punto de su traza) en JSON:
/// `altitud_ft`, `altitud_min_ft`, `altitud_max_ft`, `velocidad_kt`, `vertical_fpm`,
/// `distancia_km`, `distancia_max_km`. Solo van los que tienen número.
pub fn de_avion(a: &Value) -> Value {
    let mut m = Map::new();
    let mut poner = |clave: &str, campo: &str, f: fn(f64) -> String| {
        if let Some(x) = a[campo].as_f64().filter(|x| x.is_finite()) {
            m.insert(clave.into(), json!(f(x)));
        }
    };
    poner("altitud", "altitud_ft", altitud);
    poner("altitud_min", "altitud_min_ft", altitud);
    poner("altitud_max", "altitud_max_ft", altitud);
    poner("velocidad", "velocidad_kt", velocidad);
    poner("vertical", "vertical_fpm", vertical);
    poner("distancia", "distancia_km", distancia);
    poner("distancia_max", "distancia_max_km", distancia);
    Value::Object(m)
}

/// Agrega a un objeto JSON de avión su campo `unidades` (ver `de_avion`).
pub fn agregar(a: &mut Value) {
    if a.is_object() {
        a["unidades"] = de_avion(a);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn miles_con_espacio() {
        assert_eq!(miles(0), "0");
        assert_eq!(miles(999), "999");
        assert_eq!(miles(1000), "1 000");
        assert_eq!(miles(31000), "31 000");
        assert_eq!(miles(1234567), "1 234 567");
        assert_eq!(miles(-1500), "-1 500");
    }

    #[test]
    fn altitud_en_km_y_bajo_un_km_en_metros() {
        assert_eq!(altitud(7500.0), "7 500 ft · 2.3 km"); // 2286 m
        assert_eq!(altitud(31000.0), "31 000 ft · 9.4 km"); // 9448.8 m
        assert_eq!(altitud(35000.0), "35 000 ft · 10.7 km"); // 10668 m
        assert_eq!(altitud(900.0), "900 ft · 274 m"); // 274.32 m
        assert_eq!(altitud(0.0), "0 ft · 0 m");
        assert_eq!(altitud(-1000.0), "-1 000 ft · -305 m");
        // 3280 ft = 999.74 m: redondeado ya es 1 km.
        assert_eq!(altitud(3280.0), "3 280 ft · 1.0 km");
        assert_eq!(altitud(3275.0), "3 275 ft · 998 m");
        // 1 640 ft = 499.87 m; 4 921 ft = 1499.92 m → 1.5 km.
        assert_eq!(altitud(1640.0), "1 640 ft · 500 m");
        assert_eq!(altitud(4921.0), "4 921 ft · 1.5 km");
    }

    #[test]
    fn velocidad_vertical_y_distancia() {
        assert_eq!(velocidad(452.5), "453 kt · 838 km/h"); // 838.03
        assert_eq!(velocidad(280.0), "280 kt · 519 km/h"); // 518.56
        assert_eq!(velocidad(0.0), "0 kt · 0 km/h");
        assert_eq!(vertical(1280.0), "+1 280 ft/min · +6.5 m/s"); // 6.5024
        assert_eq!(vertical(-640.0), "-640 ft/min · -3.3 m/s"); // -3.2512
        assert_eq!(vertical(0.0), "0 ft/min · 0.0 m/s");
        assert_eq!(vertical(-5.0), "-5 ft/min · 0.0 m/s", "una décima de cero no lleva signo");
        assert_eq!(distancia(51.2), "51.2 km · 27.6 NM"); // 27.646
        assert_eq!(distancia(1.852), "1.9 km · 1.0 NM");
        assert_eq!(distancia(0.0), "0.0 km · 0.0 NM");
    }

    #[test]
    fn de_un_avion_en_json_solo_lo_que_tiene_numero() {
        let a = json!({ "altitud_ft": 31000, "altitud_min_ft": 28000, "altitud_max_ft": null, "velocidad_kt": 452.5, "vertical_fpm": 1280, "distancia_km": 51.2, "rumbo": 44.8 });
        assert_eq!(
            de_avion(&a),
            json!({ "altitud": "31 000 ft · 9.4 km", "altitud_min": "28 000 ft · 8.5 km", "velocidad": "453 kt · 838 km/h", "vertical": "+1 280 ft/min · +6.5 m/s", "distancia": "51.2 km · 27.6 NM" })
        );
        assert_eq!(de_avion(&json!({})), json!({}));
    }
}
