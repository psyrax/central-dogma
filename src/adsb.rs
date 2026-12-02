//! ADS-B y Modo S (1090 MHz): qué dice cada trama que difunde un avión y qué se sabe de cada uno.
//!
//! Solo recepción. Son balizas públicas: se guarda lo que el avión difunde (indicativo, posición,
//! altitud, velocidad, rumbo, código de transpondedor) y, de su dirección ICAO, el país que la
//! asignó. No se consulta internet ni se cruza con bases de matrículas o de personas.
//!
//! Tres piezas:
//! - `decodificar`: una línea `*8D4840D6202CC371C32CE0576098;` (como las imprimen `rtl_adsb` y
//!   `dump1090 --raw`) → una `Trama`. Solo pasa lo que trae el CRC de 24 bits correcto.
//! - `Rastreador`: junta las tramas de cada avión. Aquí vive lo delicado: la posición viaja
//!   comprimida (CPR) y una pareja mal armada da un punto a miles de kilómetros.
//! - `pais`: la tabla de bloques de direcciones de la OACI.

use crate::tablero::AvionVisto;
use std::collections::HashMap;

pub mod simulada;

/// Polinomio generador del CRC de 24 bits de Modo S.
pub const GENERADOR: u32 = 0xFF_F409;

/// Una pareja par/impar solo sirve si las dos tramas se oyeron con esta separación como mucho:
/// con más, el avión ya se movió lo bastante para que la cuenta salga en otra zona.
pub const MAX_PAREJA_S: f64 = 10.0;
/// La posición propia del avión sirve de referencia para la siguiente (CPR local) este tiempo.
const MAX_REFERENCIA_S: f64 = 60.0;
/// Pasado este tiempo, la última posición ya no avala a la siguiente: hay que confirmar de nuevo.
const MAX_ANCLA_S: f64 = 900.0;
/// Lo más rápido que se acepta que se mueva un avión entre dos posiciones (0.5 km/s ≈ 970 kt)…
const VELOCIDAD_MAX_KM_S: f64 = 0.5;
/// …más este margen fijo, por la imprecisión de la hora de llegada.
const MARGEN_KM: f64 = 10.0;
/// Más lejos que esto del deck no se oye un avión (el horizonte de radio a 45 000 ft son ~480 km).
pub const ALCANCE_MAX_KM: f64 = 600.0;
/// Una dirección sacada del CRC (DF4/5/20/21) solo se cree si ese avión se oyó hace menos que esto.
const MAX_CONOCIDO_S: f64 = 60.0;
/// Cada cuánto se guarda un punto de la traza de un avión.
pub const PASO_TRAZA_S: f64 = 10.0;
/// La velocidad acompaña a un punto de la traza si se oyó hace menos que esto.
const MAX_VELOCIDAD_S: f64 = 30.0;
/// Aviones que el rastreador recuerda a la vez; lo que lleva una hora sin oírse se olvida antes.
pub const MAX_EN_MEMORIA: usize = 2000;
const OLVIDO_S: f64 = 3600.0;

// ------------------------------------------------------------------ tramas

/// Residuo del CRC de 24 bits sobre toda la trama. En DF17/DF18 (y en un DF11 espontáneo) debe
/// dar 0; en DF4/5/20/21 la paridad viaja mezclada con la dirección y el residuo ES la dirección.
pub fn sindrome(trama: &[u8]) -> u32 {
    if trama.len() < 4 {
        return u32::MAX;
    }
    let (datos, paridad) = trama.split_at(trama.len() - 3);
    let mut crc: u32 = 0;
    for b in datos {
        crc ^= (*b as u32) << 16;
        for _ in 0..8 {
            crc = if crc & 0x80_0000 != 0 { (crc << 1) ^ GENERADOR } else { crc << 1 };
            crc &= 0xFF_FFFF;
        }
    }
    crc ^ ((paridad[0] as u32) << 16 | (paridad[1] as u32) << 8 | paridad[2] as u32)
}

/// Los bytes de una línea `*…;` con 14 o 28 dígitos hex. `None` = no es una trama.
pub fn bytes(linea: &str) -> Option<Vec<u8>> {
    let hex = linea.trim().strip_prefix('*')?.strip_suffix(';')?;
    if !(hex.len() == 14 || hex.len() == 28) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect()
}

/// Arma la línea `*…;` de una trama poniéndole su paridad: sirve para las pruebas y para
/// inventar tramas válidas sin copiar ninguna captada del aire. `cuerpo` va sin los 3 bytes de CRC.
pub fn con_paridad(cuerpo: &[u8]) -> String {
    let mut todo = cuerpo.to_vec();
    todo.extend_from_slice(&[0, 0, 0]);
    let crc = sindrome(&todo);
    let n = todo.len();
    todo[n - 3..].copy_from_slice(&[(crc >> 16) as u8, (crc >> 8) as u8, crc as u8]);
    format!("*{};", todo.iter().map(|b| format!("{b:02X}")).collect::<String>())
}

/// Por qué una línea no dio una trama útil.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Descarte {
    /// No es `*hex;` del largo que corresponde a su formato.
    Ilegible,
    /// El CRC no cuadra: ruido o una trama dañada.
    CrcMalo,
    /// Trama íntegra de un formato que aquí no se usa (ACAS, TIS-B, etc.).
    Ajena,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cuerpo {
    /// TC 1–4. El indicativo ya viene validado (A–Z, 0–9, espacio) y sin espacios al final;
    /// la categoría es el código de emisor (`A3`), `None` si el avión no la declara.
    Identificacion { indicativo: Option<String>, categoria: Option<String> },
    /// TC 9–18 (altitud barométrica) y 20–22 (altura GNSS). La latitud y la longitud vienen en
    /// CPR de 17 bits: solas no dicen dónde está el avión.
    Posicion { altitud_ft: Option<i32>, gnss: bool, impar: bool, lat_cpr: u32, lon_cpr: u32 },
    /// TC 19. Con subtipo 1–2 es velocidad y rumbo respecto al suelo; con 3–4, velocidad respecto
    /// al aire y hacia dónde apunta la nariz.
    Velocidad { velocidad_kt: Option<f64>, rumbo: Option<f64>, vertical_fpm: Option<i32>, respecto_al_aire: bool },
    /// DF4/DF20: altitud barométrica.
    Altitud(Option<i32>),
    /// DF5/DF21 y TC 28: código de transpondedor, cuatro dígitos del 0 al 7.
    Codigo(String),
    /// Trama íntegra que solo dice «aquí estoy» (DF11) o de un tipo que no se desglosa.
    Presencia,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trama {
    /// Formato de enlace descendente (los 5 primeros bits).
    pub df: u8,
    /// Dirección ICAO de 24 bits.
    pub icao: u32,
    /// La trama no se puede validar sola: su dirección salió del CRC (DF4/5/20/21) o es una
    /// respuesta a un radar, que mezcla en la paridad el identificador de ese radar (DF11). Solo
    /// vale si esa dirección es la de un avión ya oído con CRC completo hace poco.
    pub por_paridad: bool,
    pub cuerpo: Cuerpo,
}

/// `n` bits del mensaje extendido (56 bits) empezando en el bit `inicio`, que se cuenta desde 1
/// como en la norma.
fn bits(me: u64, inicio: u32, n: u32) -> u32 {
    ((me >> (56 - (inicio - 1) - n)) & ((1u64 << n) - 1)) as u32
}

/// Campo de 13 bits de identidad o altitud → código Modo A como dígitos hex (A en 0x7000, B en
/// 0x0700, C en 0x0070, D en 0x0007). Los bits vienen intercalados: C1 A1 C2 A2 C4 A4 X B1 D1 B2 D2 B4 D4.
fn id13_a_modo_a(id13: u32) -> u32 {
    const PARES: [(u32, u32); 12] = [
        (0x1000, 0x0010),
        (0x0800, 0x1000),
        (0x0400, 0x0020),
        (0x0200, 0x2000),
        (0x0100, 0x0040),
        (0x0080, 0x4000),
        (0x0020, 0x0100),
        (0x0010, 0x0001),
        (0x0008, 0x0200),
        (0x0004, 0x0002),
        (0x0002, 0x0400),
        (0x0001, 0x0004),
    ];
    PARES.iter().filter(|(de, _)| id13 & de != 0).fold(0, |a, (_, hacia)| a | hacia)
}

/// Código Gillham (Modo C, pasos de 100 ft) → altitud en centenas de pies. `None` = código que
/// no existe. Es la tabla de los altímetros codificadores: Gray para los 500 ft y un ciclo de
/// cinco pasos para los 100 ft.
fn modo_a_a_centenas(modo_a: u32) -> Option<i32> {
    // D1 no se usa para altitud y C no puede ir en cero.
    if modo_a & 0xFFFF_8889 != 0 || modo_a & 0x00F0 == 0 {
        return None;
    }
    let mut cien = 0u32;
    for (bit, mascara) in [(0x0010, 7), (0x0020, 3), (0x0040, 1)] {
        if modo_a & bit != 0 {
            cien ^= mascara;
        }
    }
    if cien & 5 == 5 {
        cien ^= 2;
    }
    if cien > 5 {
        return None;
    }
    let mut quinientos = 0u32;
    for (bit, mascara) in [(0x0002, 0xFF), (0x0004, 0x7F), (0x1000, 0x3F), (0x2000, 0x1F), (0x4000, 0x0F), (0x0100, 0x07), (0x0200, 0x03), (0x0400, 0x01)] {
        if modo_a & bit != 0 {
            quinientos ^= mascara;
        }
    }
    if quinientos & 1 != 0 {
        cien = 6 - cien;
    }
    Some(quinientos as i32 * 5 + cien as i32 - 13)
}

/// Altitud barométrica de un campo de 13 bits (DF4/DF20), en pies. `None` = sin dato, en metros
/// (no se usa en la práctica) o un código que no existe.
pub fn altitud_ac13(ac13: u32) -> Option<i32> {
    if ac13 == 0 || ac13 & 0x0040 != 0 {
        return None;
    }
    if ac13 & 0x0010 != 0 {
        // Bit Q: pasos de 25 ft desde −1000.
        let n = ((ac13 & 0x1F80) >> 2) | ((ac13 & 0x0020) >> 1) | (ac13 & 0x000F);
        return Some(n as i32 * 25 - 1000);
    }
    modo_a_a_centenas(id13_a_modo_a(ac13)).map(|c| c * 100)
}

/// El campo de 12 bits de las tramas de posición es el de 13 sin el bit M (métrico).
fn altitud_ac12(ac12: u32) -> Option<i32> {
    altitud_ac13(((ac12 & 0xFC0) << 1) | (ac12 & 0x03F))
}

fn codigo_de(id13: u32) -> String {
    format!("{:04X}", id13_a_modo_a(id13 & 0x1FBF))
}

/// ¿Es un indicativo como los que caben en Modo S? Hasta 8 caracteres de A–Z, 0–9 y espacio, con
/// algo más que espacios. Se usa al decodificar y otra vez antes de mostrar lo que hay en la base.
pub fn indicativo_valido(texto: &str) -> bool {
    !texto.is_empty()
        && texto.len() <= 8
        && texto.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
        && texto.bytes().any(|b| b != b' ')
        && !texto.starts_with(' ')
        && !texto.ends_with(' ')
}

/// ¿Es un código de transpondedor? Cuatro dígitos del 0 al 7.
pub fn codigo_valido(texto: &str) -> bool {
    texto.len() == 4 && texto.bytes().all(|b| (b'0'..=b'7').contains(&b))
}

/// Deja una fila de `aeronaves` (la base) lista para salir hacia la web, la app o el MCP. Lo único que ahí escribió alguien de fuera es
/// el indicativo: si no cumple el alfabeto de Modo S (A–Z, 0–9 y espacio; ocho caracteres) no
/// sale. El país y el nombre de la categoría se sacan aquí de las tablas del programa, y el
/// código de transpondedor solo sale si son cuatro dígitos del 0 al 7. `false` = la dirección
/// no es una dirección ICAO y la fila entera se descarta.
pub fn sanear_fila(f: &mut serde_json::Value) -> bool {
    use serde_json::json;
    use crate::adsb;
    let icao = f["icao"].as_str().unwrap_or("").to_string();
    if !adsb::icao_valido(&icao) {
        return false;
    }
    let texto = |f: &serde_json::Value, campo: &str| f[campo].as_str().map(String::from);
    f["indicativo"] = json!(texto(f, "indicativo").filter(|i| adsb::indicativo_valido(i)));
    f["codigo"] = json!(texto(f, "codigo").filter(|c| adsb::codigo_valido(c)));
    let categoria = texto(f, "categoria").filter(|c| adsb::categoria_nombre(c).is_some());
    f["categoria_nombre"] = json!(categoria.as_deref().and_then(adsb::categoria_nombre));
    f["categoria"] = json!(categoria);
    f["pais"] = json!(adsb::pais_de_texto(&icao));
    crate::unidades::agregar(f);
    true
}

/// ¿Es una dirección ICAO como se guarda? Seis dígitos hex en mayúsculas.
pub fn icao_valido(texto: &str) -> bool {
    texto.len() == 6 && texto.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

/// Nombre de una categoría de emisor (`A1`…`C7`). Sale de esta tabla, no del aire.
pub fn categoria_nombre(codigo: &str) -> Option<&'static str> {
    Some(match codigo {
        "A1" => "ligera (menos de 7 t)",
        "A2" => "mediana (7 a 34 t)",
        "A3" => "mediana (34 a 136 t)",
        "A4" => "de estela fuerte",
        "A5" => "pesada (más de 136 t)",
        "A6" => "de alto desempeño",
        "A7" => "helicóptero",
        "B1" => "planeador",
        "B2" => "más ligera que el aire",
        "B3" => "paracaidista",
        "B4" => "ultraligera",
        "B6" => "no tripulada",
        "B7" => "vehículo espacial",
        "C1" => "vehículo de emergencia en tierra",
        "C3" => "vehículo de servicio en tierra",
        "C4" | "C5" | "C6" | "C7" => "obstáculo",
        _ => return None,
    })
}

fn identificacion(me: u64, tc: u32) -> Cuerpo {
    // Alfabeto de 6 bits de Modo S: 1–26 letras, 32 espacio, 48–57 dígitos; lo demás no existe.
    let letra = |c: u32| match c {
        1..=26 => Some((b'A' + c as u8 - 1) as char),
        32 => Some(' '),
        48..=57 => Some((b'0' + c as u8 - 48) as char),
        _ => None,
    };
    let texto: Option<String> = (0..8).map(|i| letra(bits(me, 9 + 6 * i, 6))).collect();
    // Un solo carácter fuera del alfabeto invalida el indicativo entero: no se adivina.
    let indicativo = texto.map(|t| t.trim().to_string()).filter(|t| indicativo_valido(t));
    let ca = bits(me, 6, 3);
    let categoria = (ca != 0).then(|| format!("{}{ca}", ["D", "C", "B", "A"][tc as usize - 1]));
    Cuerpo::Identificacion { indicativo, categoria }
}

fn velocidad(me: u64) -> Cuerpo {
    let subtipo = bits(me, 6, 3);
    let vertical = {
        let crudo = bits(me, 38, 9) as i32;
        (crudo != 0).then(|| (crudo - 1) * 64 * if bits(me, 37, 1) == 1 { -1 } else { 1 })
    };
    match subtipo {
        1 | 2 => {
            let (ew, ns) = (bits(me, 15, 10) as f64, bits(me, 26, 10) as f64);
            if ew == 0.0 || ns == 0.0 {
                return Cuerpo::Velocidad { velocidad_kt: None, rumbo: None, vertical_fpm: vertical, respecto_al_aire: false };
            }
            // El subtipo 2 es el supersónico: mismos campos en pasos de 4 nudos.
            let paso = if subtipo == 2 { 4.0 } else { 1.0 };
            let este = (ew - 1.0) * paso * if bits(me, 14, 1) == 1 { -1.0 } else { 1.0 };
            let norte = (ns - 1.0) * paso * if bits(me, 25, 1) == 1 { -1.0 } else { 1.0 };
            let rumbo = este.atan2(norte).to_degrees().rem_euclid(360.0);
            Cuerpo::Velocidad { velocidad_kt: Some(este.hypot(norte)), rumbo: Some(rumbo), vertical_fpm: vertical, respecto_al_aire: false }
        }
        3 | 4 => {
            let rumbo = (bits(me, 14, 1) == 1).then(|| bits(me, 15, 10) as f64 * 360.0 / 1024.0);
            let crudo = bits(me, 26, 10) as f64;
            let velocidad_kt = (crudo != 0.0).then(|| (crudo - 1.0) * if subtipo == 4 { 4.0 } else { 1.0 });
            Cuerpo::Velocidad { velocidad_kt, rumbo, vertical_fpm: vertical, respecto_al_aire: true }
        }
        _ => Cuerpo::Presencia,
    }
}

fn squitter(me: u64) -> Cuerpo {
    let tc = bits(me, 1, 5);
    match tc {
        1..=4 => identificacion(me, tc),
        9..=18 | 20..=22 => {
            let gnss = tc >= 20;
            let campo = bits(me, 9, 12);
            // Con TC 20–22 el campo es la altura GNSS en metros, tal cual.
            let altitud_ft = if gnss { (campo != 0).then(|| (campo as f64 * 3.28084).round() as i32) } else { altitud_ac12(campo) };
            Cuerpo::Posicion { altitud_ft, gnss, impar: bits(me, 22, 1) == 1, lat_cpr: bits(me, 23, 17), lon_cpr: bits(me, 40, 17) }
        }
        19 => velocidad(me),
        // Estado de la aeronave, subtipo 1: emergencia y código de transpondedor.
        28 if bits(me, 6, 3) == 1 && bits(me, 12, 13) != 0 => Cuerpo::Codigo(codigo_de(bits(me, 12, 13))),
        _ => Cuerpo::Presencia,
    }
}

/// Una línea de `rtl_adsb` o `dump1090 --raw` → lo que dice. Solo con CRC correcto.
pub fn decodificar(linea: &str) -> Result<Trama, Descarte> {
    let b = bytes(linea).ok_or(Descarte::Ilegible)?;
    let df = b[0] >> 3;
    // Los formatos 16 en adelante son de 112 bits; los demás, de 56.
    if b.len() != if df >= 16 { 14 } else { 7 } {
        return Err(Descarte::Ilegible);
    }
    let residuo = sindrome(&b);
    let directa = (b[1] as u32) << 16 | (b[2] as u32) << 8 | b[3] as u32;
    let campo13 = ((b[2] as u32) << 8 | b[3] as u32) & 0x1FFF;
    match df {
        17 | 18 => {
            if residuo != 0 {
                return Err(Descarte::CrcMalo);
            }
            // DF18 es de quien no tiene transpondedor; solo con CF = 0 trae ADS-B con una
            // dirección ICAO. Lo demás (TIS-B, retransmisiones) no es el avión hablando.
            if df == 18 && b[0] & 7 != 0 {
                return Err(Descarte::Ajena);
            }
            let me = b[4..11].iter().fold(0u64, |a, x| a << 8 | *x as u64);
            Ok(Trama { df, icao: directa, por_paridad: false, cuerpo: squitter(me) })
        }
        // Respuesta «a todos»: la dirección viaja a la vista. La espontánea trae residuo 0 y se
        // valida sola. Si contesta a un radar, el residuo es el identificador de ese radar (7
        // bits): con tan poco no se distingue de una trama dañada, así que queda a lo que diga
        // el rastreador (solo si ese avión ya se oyó).
        11 => match residuo {
            0 => Ok(Trama { df, icao: directa, por_paridad: false, cuerpo: Cuerpo::Presencia }),
            1..=0x7F => Ok(Trama { df, icao: directa, por_paridad: true, cuerpo: Cuerpo::Presencia }),
            _ => Err(Descarte::CrcMalo),
        },
        4 | 20 => Ok(Trama { df, icao: residuo, por_paridad: true, cuerpo: Cuerpo::Altitud(altitud_ac13(campo13)) }),
        5 | 21 => Ok(Trama { df, icao: residuo, por_paridad: true, cuerpo: Cuerpo::Codigo(codigo_de(campo13)) }),
        _ => Err(Descarte::Ajena),
    }
}

// ------------------------------------------------------------------ posición (CPR)

/// Zonas de longitud que caben en una latitud (de 59 en el ecuador a 1 en los polos).
fn nl(lat: f64) -> f64 {
    let lat = lat.abs();
    if lat < 1e-9 {
        return 59.0;
    }
    if lat >= 87.0 {
        return if lat > 87.0 { 1.0 } else { 2.0 };
    }
    let a = 1.0 - (std::f64::consts::PI / 30.0).cos();
    let b = lat.to_radians().cos().powi(2);
    (std::f64::consts::TAU / (1.0 - a / b).acos()).floor()
}

const DOS_17: f64 = 131_072.0;

/// Posición sin ninguna referencia, con una trama par y una impar del mismo avión. `reciente_impar`
/// dice cuál de las dos llegó al final: la posición es la de esa. `None` = las dos tramas no
/// cuadran entre sí (el avión cruzó de zona entre una y otra, o no eran pareja).
pub fn cpr_global(par: (u32, u32), impar: (u32, u32), reciente_impar: bool) -> Option<(f64, f64)> {
    let (lat_p, lon_p) = (par.0 as f64 / DOS_17, par.1 as f64 / DOS_17);
    let (lat_i, lon_i) = (impar.0 as f64 / DOS_17, impar.1 as f64 / DOS_17);
    let j = (59.0 * lat_p - 60.0 * lat_i + 0.5).floor();
    let mut lat_par = 360.0 / 60.0 * (j.rem_euclid(60.0) + lat_p);
    let mut lat_impar = 360.0 / 59.0 * (j.rem_euclid(59.0) + lat_i);
    if lat_par >= 270.0 {
        lat_par -= 360.0;
    }
    if lat_impar >= 270.0 {
        lat_impar -= 360.0;
    }
    if !(-90.0..=90.0).contains(&lat_par) || !(-90.0..=90.0).contains(&lat_impar) || nl(lat_par) != nl(lat_impar) {
        return None;
    }
    let lat = if reciente_impar { lat_impar } else { lat_par };
    let zonas = nl(lat);
    let m = (lon_p * (zonas - 1.0) - lon_i * zonas + 0.5).floor();
    let n = if reciente_impar { (zonas - 1.0).max(1.0) } else { zonas.max(1.0) };
    let mut lon = 360.0 / n * (m.rem_euclid(n) + if reciente_impar { lon_i } else { lon_p });
    if lon >= 180.0 {
        lon -= 360.0;
    }
    Some((lat, lon))
}

/// Posición con una sola trama y una referencia cercana (menos de 180 millas náuticas): la del
/// propio avión unos segundos antes.
pub fn cpr_local(cpr: (u32, u32), impar: bool, referencia: (f64, f64)) -> Option<(f64, f64)> {
    let (lat_c, lon_c) = (cpr.0 as f64 / DOS_17, cpr.1 as f64 / DOS_17);
    let i = if impar { 1.0 } else { 0.0 };
    let d_lat = 360.0 / (60.0 - i);
    let j = (referencia.0 / d_lat).floor() + (referencia.0.rem_euclid(d_lat) / d_lat - lat_c + 0.5).floor();
    let lat = d_lat * (j + lat_c);
    if !(-90.0..=90.0).contains(&lat) {
        return None;
    }
    let d_lon = 360.0 / (nl(lat) - i).max(1.0);
    let m = (referencia.1 / d_lon).floor() + (referencia.1.rem_euclid(d_lon) / d_lon - lon_c + 0.5).floor();
    let lon = d_lon * (m + lon_c);
    (-180.0..=180.0).contains(&lon).then_some((lat, lon))
}

/// Kilómetros entre dos puntos (lat, lon), por el círculo máximo.
pub fn distancia_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la, lb) = (a.0.to_radians(), b.0.to_radians());
    let (d_lat, d_lon) = (lb - la, (b.1 - a.1).to_radians());
    let h = (d_lat / 2.0).sin().powi(2) + la.cos() * lb.cos() * (d_lon / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// Hacia dónde queda `b` visto desde `a`, en grados desde el norte (0–360).
pub fn marcacion(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la, lb, d_lon) = (a.0.to_radians(), b.0.to_radians(), (b.1 - a.1).to_radians());
    (d_lon.sin() * lb.cos()).atan2(la.cos() * lb.sin() - la.sin() * lb.cos() * d_lon.cos()).to_degrees().rem_euclid(360.0)
}

/// ¿Pudo el avión ir de una posición a la otra en ese tiempo? (lat, lon, segundos)
fn creible(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
    distancia_km((a.0, a.1), (b.0, b.1)) <= MARGEN_KM + VELOCIDAD_MAX_KM_S * (b.2 - a.2).abs()
}

// ------------------------------------------------------------------ rastreador

/// Un punto de la traza de un avión.
#[derive(Debug, Clone, PartialEq)]
pub struct Punto {
    pub ts: i64,
    pub lat: f64,
    pub lon: f64,
    pub altitud_ft: Option<i32>,
    pub velocidad_kt: Option<f64>,
    pub rumbo: Option<f64>,
}

/// Lo que cambió de un avión desde el último volcado: es lo que se manda a la base.
#[derive(Debug, Clone, PartialEq)]
pub struct Cambio {
    pub icao: u32,
    pub primera: i64,
    pub ultima: i64,
    /// Tramas válidas desde el último volcado.
    pub mensajes: u64,
    pub indicativo: Option<String>,
    pub categoria: Option<String>,
    /// La última altitud oída, y la menor y la mayor desde el último volcado.
    pub altitud_ft: Option<i32>,
    pub altitud_min_ft: Option<i32>,
    pub altitud_max_ft: Option<i32>,
    /// Última posición aceptada desde el último volcado: (lat, lon, cuándo).
    pub posicion: Option<(f64, f64, i64)>,
    /// Posiciones aceptadas desde el último volcado.
    pub posiciones: u32,
    pub velocidad_kt: Option<f64>,
    pub rumbo: Option<f64>,
    pub vertical_fpm: Option<i32>,
    pub codigo: Option<String>,
    /// Distancia y dirección desde el deck a esa última posición; `None` sin GPS.
    pub distancia_km: Option<f64>,
    pub marcacion: Option<f64>,
    pub distancia_max_km: Option<f64>,
    pub puntos: Vec<Punto>,
}

/// Qué pasó con cada línea que se le dio al rastreador.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cuentas {
    pub lineas: u64,
    /// Tramas íntegras de un avión conocido o que se da a conocer.
    pub validas: u64,
    pub ilegibles: u64,
    pub crc_malo: u64,
    /// Íntegras de un formato que no se usa, o con dirección por paridad de alguien no oído
    /// (que no se distingue de una trama dañada).
    pub ajenas: u64,
    /// Posiciones aceptadas.
    pub posiciones: u64,
    /// Tramas de posición que se quedaron esperando a su pareja.
    pub sin_pareja: u64,
    /// Posiciones que esperan a que otra pareja las confirme (la primera de cada avión).
    pub en_espera: u64,
    /// Posiciones descartadas por dar un salto imposible respecto a la anterior.
    pub saltos: u64,
    /// Posiciones descartadas por quedar más lejos del deck de lo que alcanza el radio.
    pub fuera_de_alcance: u64,
}

impl Cuentas {
    /// Lo que pasó desde `antes` (las cuentas son de toda la sesión; esto da las de un turno).
    pub fn desde(self, antes: Cuentas) -> Cuentas {
        Cuentas {
            lineas: self.lineas - antes.lineas,
            validas: self.validas - antes.validas,
            ilegibles: self.ilegibles - antes.ilegibles,
            crc_malo: self.crc_malo - antes.crc_malo,
            ajenas: self.ajenas - antes.ajenas,
            posiciones: self.posiciones - antes.posiciones,
            sin_pareja: self.sin_pareja - antes.sin_pareja,
            en_espera: self.en_espera - antes.en_espera,
            saltos: self.saltos - antes.saltos,
            fuera_de_alcance: self.fuera_de_alcance - antes.fuera_de_alcance,
        }
    }

    /// Una línea para la terminal.
    pub fn texto(&self) -> String {
        format!(
            "tramas {} · válidas {} · CRC malo {} · ilegibles {} · ajenas {} · posiciones {} (sin pareja {}, por confirmar {}, saltos {}, fuera de alcance {})",
            self.lineas, self.validas, self.crc_malo, self.ilegibles, self.ajenas, self.posiciones, self.sin_pareja, self.en_espera, self.saltos, self.fuera_de_alcance
        )
    }
}

/// Lo que una trama trajo de nuevo, para decirlo en la terminal.
#[derive(Debug, Clone, PartialEq)]
pub enum Novedad {
    AvionNuevo,
    Indicativo(String),
    /// La primera posición confirmada del avión.
    PrimeraPosicion(f64, f64),
}

#[derive(Debug, Clone, Default)]
struct Avion {
    primera: f64,
    ultima: f64,
    mensajes: u64,
    indicativo: Option<String>,
    categoria: Option<String>,
    altitud_ft: Option<i32>,
    velocidad: Option<f64>,
    /// La velocidad guardada es respecto al suelo (y no la del aire).
    velocidad_suelo: bool,
    rumbo: Option<f64>,
    vertical_fpm: Option<i32>,
    ts_velocidad: f64,
    codigo: Option<String>,
    /// Última trama de posición par e impar: (lat, lon, cuándo).
    cpr: [Option<(u32, u32, f64)>; 2],
    /// Última posición aceptada (lat, lon, cuándo).
    posicion: Option<(f64, f64, f64)>,
    /// Posición sin confirmar y las horas de las dos tramas de las que salió.
    candidata: Option<((f64, f64, f64), (f64, f64))>,
    distancia_km: Option<f64>,
    marcacion: Option<f64>,
    ultimo_punto: f64,
    // Lo pendiente de volcar a la base.
    sucio: bool,
    mensajes_nuevos: u64,
    altitud_min: Option<i32>,
    altitud_max: Option<i32>,
    posicion_nueva: bool,
    posiciones_nuevas: u32,
    distancia_max: Option<f64>,
    puntos: Vec<Punto>,
}

/// Junta lo que dice cada avión. Vive toda la sesión (entre un turno y el siguiente) y no crece
/// sin tope: lo que lleva una hora callado se olvida.
#[derive(Debug, Default)]
pub struct Rastreador {
    aviones: HashMap<u32, Avion>,
    cuentas: Cuentas,
    deck: Option<(f64, f64)>,
}

impl Rastreador {
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Posición vigente del deck (GPS), o `None`. Solo se usa para descartar lo que cae fuera
    /// de alcance y para anotar distancia y dirección; nunca para deducir dónde está un avión.
    pub fn deck(&mut self, posicion: Option<(f64, f64)>) {
        self.deck = posicion;
    }

    pub fn cuentas(&self) -> Cuentas {
        self.cuentas
    }

    /// Aviones que se recuerdan en esta sesión.
    pub fn vistos(&self) -> usize {
        self.aviones.len()
    }

    pub fn indicativo(&self, icao: u32) -> Option<&str> {
        self.aviones.get(&icao)?.indicativo.as_deref()
    }

    /// Una línea de la salida del decodificador, con la hora en que llegó (segundos Unix).
    pub fn linea(&mut self, linea: &str, ts: f64) -> Option<(u32, Novedad)> {
        self.cuentas.lineas += 1;
        match decodificar(linea) {
            Ok(t) => self.trama(&t, ts),
            Err(d) => {
                match d {
                    Descarte::Ilegible => self.cuentas.ilegibles += 1,
                    Descarte::CrcMalo => self.cuentas.crc_malo += 1,
                    Descarte::Ajena => self.cuentas.ajenas += 1,
                }
                None
            }
        }
    }

    pub fn trama(&mut self, t: &Trama, ts: f64) -> Option<(u32, Novedad)> {
        let mut novedad = None;
        if t.por_paridad {
            // Sin CRC propio: solo se cree si la dirección es la de un avión oído hace nada.
            if !self.aviones.get(&t.icao).is_some_and(|a| (ts - a.ultima).abs() <= MAX_CONOCIDO_S) {
                self.cuentas.ajenas += 1;
                return None;
            }
        } else if !self.aviones.contains_key(&t.icao) {
            if self.aviones.len() >= MAX_EN_MEMORIA {
                self.olvidar(ts);
            }
            self.aviones.insert(t.icao, Avion { primera: ts, ..Default::default() });
            novedad = Some(Novedad::AvionNuevo);
        }
        self.cuentas.validas += 1;
        let deck = self.deck;
        let a = self.aviones.get_mut(&t.icao).expect("recién comprobado o insertado");
        a.ultima = ts;
        a.mensajes += 1;
        a.mensajes_nuevos += 1;
        a.sucio = true;
        let mut altitud = None;
        match &t.cuerpo {
            Cuerpo::Identificacion { indicativo, categoria } => {
                if let Some(i) = indicativo {
                    if a.indicativo.as_ref() != Some(i) {
                        novedad = Some(Novedad::Indicativo(i.clone()));
                    }
                    a.indicativo = Some(i.clone());
                }
                if categoria.is_some() {
                    a.categoria = categoria.clone();
                }
            }
            Cuerpo::Velocidad { velocidad_kt, rumbo, vertical_fpm, respecto_al_aire } => {
                // Se guarda la velocidad respecto al suelo; la del aire solo si no hay otra reciente.
                let hay_suelo = a.velocidad_suelo && ts - a.ts_velocidad <= MAX_VELOCIDAD_S;
                if !*respecto_al_aire || !hay_suelo {
                    if let Some(v) = velocidad_kt {
                        a.velocidad = Some(*v);
                        a.velocidad_suelo = !*respecto_al_aire;
                        a.ts_velocidad = ts;
                    }
                    if rumbo.is_some() {
                        a.rumbo = *rumbo;
                    }
                }
                if vertical_fpm.is_some() {
                    a.vertical_fpm = *vertical_fpm;
                }
            }
            Cuerpo::Altitud(alt) => altitud = *alt,
            Cuerpo::Codigo(c) => a.codigo = Some(c.clone()),
            Cuerpo::Presencia => {}
            Cuerpo::Posicion { altitud_ft, impar, lat_cpr, lon_cpr, .. } => {
                altitud = *altitud_ft;
                // La altitud se anota antes de la cuenta: el punto de la traza la lleva.
                if altitud.is_some() {
                    a.altitud_ft = altitud;
                }
                let tenia = a.posicion.is_some();
                if posicion(a, &mut self.cuentas, deck, *impar, (*lat_cpr, *lon_cpr), ts) && !tenia {
                    let (lat, lon, _) = a.posicion.expect("recién aceptada");
                    novedad = Some(Novedad::PrimeraPosicion(lat, lon));
                }
            }
        }
        if let Some(alt) = altitud {
            a.altitud_ft = Some(alt);
            a.altitud_min = Some(a.altitud_min.map_or(alt, |m| m.min(alt)));
            a.altitud_max = Some(a.altitud_max.map_or(alt, |m| m.max(alt)));
        }
        novedad.map(|n| (t.icao, n))
    }

    /// Saca de la memoria lo que lleva una hora callado y, si aun así no cabe, lo más viejo.
    /// Lo que estuviera pendiente de volcar de esos aviones se pierde: por eso se vuelca seguido.
    fn olvidar(&mut self, ts: f64) {
        self.aviones.retain(|_, a| a.sucio || ts - a.ultima < OLVIDO_S);
        if self.aviones.len() >= MAX_EN_MEMORIA {
            let mut horas: Vec<f64> = self.aviones.values().map(|a| a.ultima).collect();
            horas.sort_by(|x, y| x.total_cmp(y));
            let corte = horas[horas.len() / 4];
            self.aviones.retain(|_, a| a.ultima > corte);
        }
    }

    /// Lo que cambió desde la última vez, para guardarlo. Deja a cada avión sin pendientes.
    pub fn volcar(&mut self) -> Vec<Cambio> {
        let mut lote: Vec<Cambio> = self
            .aviones
            .iter_mut()
            .filter(|(_, a)| a.sucio)
            .map(|(icao, a)| {
                let cambio = Cambio {
                    icao: *icao,
                    primera: a.primera as i64,
                    ultima: a.ultima as i64,
                    mensajes: a.mensajes_nuevos,
                    indicativo: a.indicativo.clone(),
                    categoria: a.categoria.clone(),
                    altitud_ft: a.altitud_ft,
                    altitud_min_ft: a.altitud_min,
                    altitud_max_ft: a.altitud_max,
                    posicion: a.posicion.filter(|_| a.posicion_nueva).map(|(lat, lon, t)| (lat, lon, t as i64)),
                    posiciones: a.posiciones_nuevas,
                    velocidad_kt: a.velocidad,
                    rumbo: a.rumbo,
                    vertical_fpm: a.vertical_fpm,
                    codigo: a.codigo.clone(),
                    distancia_km: a.distancia_km.filter(|_| a.posicion_nueva),
                    marcacion: a.marcacion.filter(|_| a.posicion_nueva),
                    distancia_max_km: a.distancia_max,
                    puntos: std::mem::take(&mut a.puntos),
                };
                a.sucio = false;
                a.mensajes_nuevos = 0;
                a.altitud_min = None;
                a.altitud_max = None;
                a.posicion_nueva = false;
                a.posiciones_nuevas = 0;
                a.distancia_max = None;
                cambio
            })
            .collect();
        lote.sort_by_key(|c| c.icao);
        let ahora = self.aviones.values().map(|a| a.ultima).fold(0.0, f64::max);
        self.aviones.retain(|_, a| ahora - a.ultima < OLVIDO_S);
        lote
    }

    /// Los aviones oídos más recientemente, primero el último. Es lo que publica el tablero.
    pub fn recientes(&self, limite: usize) -> Vec<AvionVisto> {
        let mut todos: Vec<(&u32, &Avion)> = self.aviones.iter().collect();
        todos.sort_by(|x, y| y.1.ultima.total_cmp(&x.1.ultima).then(x.0.cmp(y.0)));
        todos
            .into_iter()
            .take(limite)
            .map(|(icao, a)| AvionVisto {
                icao: format!("{icao:06X}"),
                indicativo: a.indicativo.clone(),
                pais: pais(*icao).map(String::from),
                categoria: a.categoria.clone(),
                altitud_ft: a.altitud_ft,
                velocidad_kt: a.velocidad,
                rumbo: a.rumbo,
                vertical_fpm: a.vertical_fpm,
                codigo: a.codigo.clone(),
                posicion: a.posicion.map(|(lat, lon, _)| (lat, lon)),
                ts_posicion: a.posicion.map(|p| p.2 as i64),
                distancia_km: a.distancia_km,
                marcacion: a.marcacion,
                primera_vez: a.primera as i64,
                ultima_vez: a.ultima as i64,
                mensajes: a.mensajes,
            })
            .collect()
    }
}

/// Atiende una trama de posición. `true` = se aceptó una posición nueva.
///
/// Reglas, en orden (el riesgo es dar por buena una posición a miles de kilómetros):
/// 1. Sin referencia externa: hace falta la otra mitad de la pareja, del MISMO avión y de hace
///    menos de `MAX_PAREJA_S`. Si el avión ya tiene una posición aceptada hace segundos, esa
///    sirve de referencia para una trama sola. La posición del deck nunca se usa para esto:
///    más allá de 180 millas náuticas daría, sin aviso, un punto falso más cercano.
/// 2. Con GPS, lo que queda más lejos de lo que alcanza el radio se descarta.
/// 3. La posición se acepta si es creíble respecto a la anterior (no da un salto imposible) o,
///    cuando no hay anterior vigente, si la confirma otra posición sacada de dos tramas
///    distintas. La primera posición de un avión siempre espera esa confirmación.
fn posicion(a: &mut Avion, cuentas: &mut Cuentas, deck: Option<(f64, f64)>, impar: bool, cpr: (u32, u32), ts: f64) -> bool {
    let yo = usize::from(impar);
    a.cpr[yo] = Some((cpr.0, cpr.1, ts));
    let pareja = a.cpr[1 - yo].filter(|o| (ts - o.2).abs() <= MAX_PAREJA_S);
    let ancla = a.posicion.filter(|p| (ts - p.2).abs() <= MAX_ANCLA_S);
    let (calculada, marcas) = match pareja {
        Some(otra) => {
            let (par, non) = if impar { ((otra.0, otra.1), cpr) } else { (cpr, (otra.0, otra.1)) };
            (cpr_global(par, non, impar), (ts, otra.2))
        }
        None => match ancla.filter(|p| (ts - p.2).abs() <= MAX_REFERENCIA_S) {
            Some(p) => (cpr_local(cpr, impar, (p.0, p.1)), (ts, ts)),
            None => (None, (ts, ts)),
        },
    };
    let Some((lat, lon)) = calculada else {
        cuentas.sin_pareja += 1;
        return false;
    };
    let nueva = (lat, lon, ts);
    if let Some(d) = deck {
        if distancia_km(d, (lat, lon)) > ALCANCE_MAX_KM {
            // Alguna de las dos mitades estaba mal: que no se vuelva a usar.
            cuentas.fuera_de_alcance += 1;
            a.cpr[1 - yo] = None;
            a.candidata = None;
            return false;
        }
    }
    let avalada = match ancla {
        Some(p) => creible(p, nueva),
        None => false,
    };
    // La confirmación debe venir de dos tramas distintas a las de la candidata: si una mitad
    // estaba mal, dos cuentas que la comparten se equivocan igual y se darían la razón.
    let confirmada = a.candidata.is_some_and(|(c, usadas)| creible(c, nueva) && marcas.0 != usadas.0 && marcas.0 != usadas.1 && marcas.1 != usadas.0 && marcas.1 != usadas.1);
    if !avalada && !confirmada {
        if ancla.is_some() {
            cuentas.saltos += 1;
        } else {
            cuentas.en_espera += 1;
        }
        // Si la candidata comparte una mitad con esta cuenta se queda la primera: así la
        // siguiente pareja completa sí puede confirmarla.
        let comparte = a.candidata.is_some_and(|(c, usadas)| creible(c, nueva) && (marcas.1 == usadas.0 || marcas.1 == usadas.1));
        if !comparte {
            a.candidata = Some((nueva, marcas));
        }
        return false;
    }
    a.posicion = Some(nueva);
    a.candidata = None;
    a.posicion_nueva = true;
    a.posiciones_nuevas += 1;
    cuentas.posiciones += 1;
    a.distancia_km = deck.map(|d| distancia_km(d, (lat, lon)));
    a.marcacion = deck.map(|d| marcacion(d, (lat, lon)));
    if let Some(d) = a.distancia_km {
        a.distancia_max = Some(a.distancia_max.map_or(d, |m| m.max(d)));
    }
    if ts - a.ultimo_punto >= PASO_TRAZA_S {
        a.ultimo_punto = ts;
        let fresca = ts - a.ts_velocidad <= MAX_VELOCIDAD_S;
        a.puntos.push(Punto {
            ts: ts as i64,
            lat,
            lon,
            altitud_ft: a.altitud_ft,
            velocidad_kt: a.velocidad.filter(|_| fresca),
            rumbo: a.rumbo.filter(|_| fresca),
        });
    }
    true
}

// ------------------------------------------------------------------ país de registro

/// Bloques de direcciones de 24 bits que la OACI asigna a cada Estado (Anexo 10, volumen III).
/// (primera, última, país). La tabla es parcial a propósito: solo los bloques de los que se tiene
/// certeza. Una dirección fuera de ella sale «sin dato»; no se adivina.
const BLOQUES: &[(u32, u32, &str)] = &[
    (0x008000, 0x00FFFF, "Sudáfrica"),
    (0x010000, 0x017FFF, "Egipto"),
    (0x018000, 0x01FFFF, "Libia"),
    (0x020000, 0x027FFF, "Marruecos"),
    (0x028000, 0x02FFFF, "Túnez"),
    (0x0A0000, 0x0A7FFF, "Argelia"),
    (0x0A8000, 0x0A8FFF, "Bahamas"),
    (0x0AA000, 0x0AA3FF, "Barbados"),
    (0x0AB000, 0x0AB3FF, "Belice"),
    (0x0AC000, 0x0ACFFF, "Colombia"),
    (0x0AE000, 0x0AEFFF, "Costa Rica"),
    (0x0B0000, 0x0B0FFF, "Cuba"),
    (0x0B2000, 0x0B2FFF, "El Salvador"),
    (0x0B4000, 0x0B4FFF, "Guatemala"),
    (0x0B6000, 0x0B6FFF, "Guyana"),
    (0x0B8000, 0x0B8FFF, "Haití"),
    (0x0BA000, 0x0BAFFF, "Honduras"),
    (0x0BE000, 0x0BEFFF, "Jamaica"),
    (0x0C0000, 0x0C0FFF, "Nicaragua"),
    (0x0C2000, 0x0C2FFF, "Panamá"),
    (0x0C4000, 0x0C4FFF, "República Dominicana"),
    (0x0C6000, 0x0C6FFF, "Trinidad y Tobago"),
    (0x0C8000, 0x0C8FFF, "Surinam"),
    (0x0D0000, 0x0D7FFF, "México"),
    (0x0D8000, 0x0DFFFF, "Venezuela"),
    (0x100000, 0x1FFFFF, "Rusia"),
    (0x300000, 0x33FFFF, "Italia"),
    (0x340000, 0x37FFFF, "España"),
    (0x380000, 0x3BFFFF, "Francia"),
    (0x3C0000, 0x3FFFFF, "Alemania"),
    (0x400000, 0x43FFFF, "Reino Unido"),
    (0x440000, 0x447FFF, "Austria"),
    (0x448000, 0x44FFFF, "Bélgica"),
    (0x450000, 0x457FFF, "Bulgaria"),
    (0x458000, 0x45FFFF, "Dinamarca"),
    (0x460000, 0x467FFF, "Finlandia"),
    (0x468000, 0x46FFFF, "Grecia"),
    (0x470000, 0x477FFF, "Hungría"),
    (0x478000, 0x47FFFF, "Noruega"),
    (0x480000, 0x487FFF, "Países Bajos"),
    (0x488000, 0x48FFFF, "Polonia"),
    (0x490000, 0x497FFF, "Portugal"),
    (0x498000, 0x49FFFF, "Chequia"),
    (0x4A0000, 0x4A7FFF, "Rumania"),
    (0x4A8000, 0x4AFFFF, "Suecia"),
    (0x4B0000, 0x4B7FFF, "Suiza"),
    (0x4B8000, 0x4BFFFF, "Turquía"),
    (0x4C0000, 0x4C7FFF, "Serbia"),
    (0x4CA000, 0x4CAFFF, "Irlanda"),
    (0x4CC000, 0x4CCFFF, "Islandia"),
    (0x508000, 0x50FFFF, "Ucrania"),
    (0x710000, 0x717FFF, "Arabia Saudita"),
    (0x718000, 0x71FFFF, "Corea del Sur"),
    (0x720000, 0x727FFF, "Corea del Norte"),
    (0x728000, 0x72FFFF, "Irak"),
    (0x730000, 0x737FFF, "Irán"),
    (0x738000, 0x73FFFF, "Israel"),
    (0x740000, 0x747FFF, "Jordania"),
    (0x748000, 0x74FFFF, "Líbano"),
    (0x750000, 0x757FFF, "Malasia"),
    (0x758000, 0x75FFFF, "Filipinas"),
    (0x760000, 0x767FFF, "Pakistán"),
    (0x768000, 0x76FFFF, "Singapur"),
    (0x770000, 0x777FFF, "Sri Lanka"),
    (0x778000, 0x77FFFF, "Siria"),
    (0x780000, 0x7BFFFF, "China"),
    (0x7C0000, 0x7FFFFF, "Australia"),
    (0x800000, 0x83FFFF, "India"),
    (0x840000, 0x87FFFF, "Japón"),
    (0x880000, 0x887FFF, "Tailandia"),
    (0x888000, 0x88FFFF, "Vietnam"),
    (0x896000, 0x896FFF, "Emiratos Árabes Unidos"),
    (0x8A0000, 0x8A7FFF, "Indonesia"),
    (0xA00000, 0xAFFFFF, "Estados Unidos"),
    (0xC00000, 0xC3FFFF, "Canadá"),
    (0xC80000, 0xC87FFF, "Nueva Zelanda"),
    (0xE00000, 0xE3FFFF, "Argentina"),
    (0xE40000, 0xE7FFFF, "Brasil"),
    (0xE80000, 0xE80FFF, "Chile"),
    (0xE84000, 0xE84FFF, "Ecuador"),
    (0xE88000, 0xE88FFF, "Paraguay"),
    (0xE8C000, 0xE8CFFF, "Perú"),
    (0xE90000, 0xE90FFF, "Uruguay"),
    (0xE94000, 0xE94FFF, "Bolivia"),
];

/// País que asignó una dirección ICAO. `None` = no está en la tabla (sin dato).
pub fn pais(icao: u32) -> Option<&'static str> {
    BLOQUES.iter().find(|(a, b, _)| (*a..=*b).contains(&icao)).map(|(_, _, p)| *p)
}

/// Igual, desde el texto de seis dígitos hex.
pub fn pais_de_texto(icao: &str) -> Option<&'static str> {
    icao_valido(icao).then(|| u32::from_str_radix(icao, 16).ok()).flatten().and_then(pais)
}

// ------------------------------------------------------------------ el comando del turno

/// Decodificadores que corrigen errores de bit y ven bastante más que `rtl_adsb`, en orden de
/// preferencia. Los dos imprimen `*hex;` con `--raw`.
const MEJORES: [&str; 2] = ["dump1090-mutability", "dump1090"];
/// `--raw`: solo las tramas en hex (y vacía la salida en cada una); `--fix`: corrige un bit con
/// el CRC. Sin `--net`, así que no abre ningún puerto. No lleva `--quiet`, que apaga justo la
/// salida que aquí se lee. Para otra ganancia u otro receptor: escribir el comando completo en
/// el `[[turno]]` de bandas.toml (solo se sustituye el `rtl_adsb` a secas).
const OPCIONES_MEJOR: &str = "--raw --fix --gain 40";

fn en_ruta(programa: &str, ruta: &std::ffi::OsStr) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(ruta).any(|d| std::fs::metadata(d.join(programa)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// El comando que de verdad se corre para un turno de formato `adsb`, y qué decir en el log.
/// Solo se toca el `rtl_adsb` a secas (lo que trae el bandas.toml de fábrica, también las copias
/// viejas): si hay un decodificador mejor instalado se usa ese; si no, se queda `rtl_adsb`.
/// Cualquier otro comando es una decisión de quien lo escribió y se respeta. `ruta` es el PATH.
pub fn mejor_comando(comando: &str, ruta: &std::ffi::OsStr) -> (String, Option<String>) {
    if comando.trim() != "rtl_adsb" {
        return (comando.to_string(), None);
    }
    // Sin esto la salida llega a la tubería en bloques de 4 kB y todas las tramas de un bloque
    // parecerían de la misma hora, que es justo lo que decide si dos mitades son pareja.
    let linea = if en_ruta("stdbuf", ruta) { "stdbuf -oL " } else { "" };
    match MEJORES.iter().find(|p| en_ruta(p, ruta)) {
        Some(p) => (
            format!("{linea}{p} {OPCIONES_MEJOR}"),
            Some(format!("adsb: se usa {p} ({OPCIONES_MEJOR}) en lugar de rtl_adsb: corrige errores de bit y ve más")),
        ),
        None => (
            format!("{linea}rtl_adsb"),
            Some(format!(
                "adsb: se usa rtl_adsb (no hay {} instalado; con él se ven bastantes más aviones: sudo apt install dump1090-mutability){}",
                MEJORES.join(" ni "),
                if linea.is_empty() { ". Tampoco hay stdbuf: las horas de las tramas serán aproximadas" } else { "" }
            )),
        ),
    }
}

/// Nombre corto del decodificador de un comando, para mostrarlo.
pub fn decodificador_de(comando: &str) -> String {
    comando.split_whitespace().find(|p| *p != "stdbuf" && !p.starts_with('-')).unwrap_or("").rsplit('/').next().unwrap_or("").to_string()
}

/// Pone en cada turno de formato `adsb` el mejor comando disponible. Devuelve lo que hay que
/// decir en el log.
pub fn resolver_turnos(cfg: &mut crate::bandas::Config, ruta: &std::ffi::OsStr) -> Vec<String> {
    let mut notas = Vec::new();
    for t in cfg.turnos.iter_mut().filter(|t| t.formato == crate::bandas::Formato::Adsb) {
        let (comando, nota) = mejor_comando(&t.comando, ruta);
        t.comando = comando;
        notas.extend(nota);
    }
    notas
}
