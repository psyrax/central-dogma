//! Tramas inventadas: arma tramas válidas a partir de los datos, al revés que `decodificar`.
//!
//! Es para las pruebas y para probar la cadena completa sin receptor: así nada de lo que hay en
//! el repo se captó del aire. Nada de esto transmite: solo produce texto.

use super::{con_paridad, nl, sindrome, DOS_17};

fn poner(me: &mut u64, inicio: u32, n: u32, valor: u32) {
    *me |= (valor as u64 & ((1u64 << n) - 1)) << (56 - (inicio - 1) - n);
}

fn df17(icao: u32, me: u64) -> String {
    let mut cuerpo = vec![0x8D, (icao >> 16) as u8, (icao >> 8) as u8, icao as u8];
    cuerpo.extend_from_slice(&me.to_be_bytes()[1..]);
    con_paridad(&cuerpo)
}

/// Campo de altitud de 13 bits con pasos de 25 ft (bit Q).
fn ac13(altitud_ft: i32) -> u32 {
    let n = ((altitud_ft + 1000) / 25) as u32;
    ((n & 0x7E0) << 2) | ((n & 0x010) << 1) | (n & 0x00F) | 0x0010
}

/// Código de cuatro dígitos (0–7) → campo de identidad de 13 bits.
fn id13(codigo: &str) -> u32 {
    let d: Vec<u32> = codigo.bytes().map(|b| (b - b'0') as u32).collect();
    let (a, b, c, e) = (d[0], d[1], d[2], d[3]);
    let bit = |v: u32, peso: u32, hacia: u32| if v & peso != 0 { hacia } else { 0 };
    bit(c, 1, 0x1000)
        | bit(a, 1, 0x0800)
        | bit(c, 2, 0x0400)
        | bit(a, 2, 0x0200)
        | bit(c, 4, 0x0100)
        | bit(a, 4, 0x0080)
        | bit(b, 1, 0x0020)
        | bit(e, 1, 0x0010)
        | bit(b, 2, 0x0008)
        | bit(e, 2, 0x0004)
        | bit(b, 4, 0x0002)
        | bit(e, 4, 0x0001)
}

/// Latitud y longitud → los dos campos CPR de 17 bits de una trama par o impar.
pub fn cpr(lat: f64, lon: f64, impar: bool) -> (u32, u32) {
    let i = if impar { 1.0 } else { 0.0 };
    let d_lat = 360.0 / (60.0 - i);
    let yz = (DOS_17 * lat.rem_euclid(d_lat) / d_lat + 0.5).floor();
    let lat_redonda = d_lat * (yz / DOS_17 + (lat / d_lat).floor());
    let d_lon = 360.0 / (nl(lat_redonda) - i).max(1.0);
    let xz = (DOS_17 * lon.rem_euclid(d_lon) / d_lon + 0.5).floor();
    ((yz as u32) & 0x1FFFF, (xz as u32) & 0x1FFFF)
}

/// Identificación (TC 4): indicativo de hasta 8 caracteres y categoría de 0 a 7.
pub fn identificacion(icao: u32, indicativo: &str, categoria: u32) -> String {
    let mut me = 0u64;
    poner(&mut me, 1, 5, 4);
    poner(&mut me, 6, 3, categoria);
    for (i, c) in format!("{indicativo:<8}").bytes().take(8).enumerate() {
        let codigo = match c {
            b'A'..=b'Z' => c - b'A' + 1,
            b'0'..=b'9' => c,
            b' ' => 32,
            // Lo que no cabe en el alfabeto va como un código que no existe: sirve para probar
            // que un indicativo dañado se rechaza.
            _ => 0,
        };
        poner(&mut me, 9 + 6 * i as u32, 6, codigo as u32);
    }
    df17(icao, me)
}

/// Posición en vuelo (TC 11) con altitud barométrica.
pub fn posicion(icao: u32, lat: f64, lon: f64, altitud_ft: i32, impar: bool) -> String {
    let (yz, xz) = cpr(lat, lon, impar);
    let a13 = ac13(altitud_ft);
    let mut me = 0u64;
    poner(&mut me, 1, 5, 11);
    poner(&mut me, 9, 12, ((a13 & 0x1F80) >> 1) | (a13 & 0x003F));
    poner(&mut me, 22, 1, u32::from(impar));
    poner(&mut me, 23, 17, yz);
    poner(&mut me, 40, 17, xz);
    df17(icao, me)
}

/// Velocidad respecto al suelo (TC 19, subtipo 1): componentes hacia el este y el norte en nudos
/// y régimen vertical en pies por minuto.
pub fn velocidad(icao: u32, este_kt: i32, norte_kt: i32, vertical_fpm: i32) -> String {
    let mut me = 0u64;
    poner(&mut me, 1, 5, 19);
    poner(&mut me, 6, 3, 1);
    poner(&mut me, 14, 1, u32::from(este_kt < 0));
    poner(&mut me, 15, 10, este_kt.unsigned_abs() + 1);
    poner(&mut me, 25, 1, u32::from(norte_kt < 0));
    poner(&mut me, 26, 10, norte_kt.unsigned_abs() + 1);
    poner(&mut me, 37, 1, u32::from(vertical_fpm < 0));
    poner(&mut me, 38, 9, vertical_fpm.unsigned_abs() / 64 + 1);
    df17(icao, me)
}

/// Una trama corta con la dirección mezclada en la paridad (DF4 o DF5).
fn corta(df: u8, icao: u32, campo13: u32) -> String {
    let mut b = vec![df << 3, 0, (campo13 >> 8) as u8 & 0x1F, campo13 as u8, 0, 0, 0];
    let paridad = sindrome(&b) ^ (icao & 0xFF_FFFF);
    b[4..].copy_from_slice(&[(paridad >> 16) as u8, (paridad >> 8) as u8, paridad as u8]);
    format!("*{};", b.iter().map(|x| format!("{x:02X}")).collect::<String>())
}

/// Respuesta de altitud (DF4).
pub fn altitud(icao: u32, altitud_ft: i32) -> String {
    corta(4, icao, ac13(altitud_ft))
}

/// Respuesta de identidad (DF5) con un código de cuatro dígitos del 0 al 7.
pub fn codigo(icao: u32, codigo: &str) -> String {
    corta(5, icao, id13(codigo))
}

/// Respuesta espontánea «a todos» (DF11).
pub fn presencia(icao: u32) -> String {
    con_paridad(&[0x5D, (icao >> 16) as u8, (icao >> 8) as u8, icao as u8])
}

/// Respuesta «a todos» a un radar con ese identificador (1–127): va mezclado en la paridad.
pub fn respuesta_a_radar(icao: u32, radar: u8) -> String {
    let limpia = presencia(icao);
    let ultimo = u8::from_str_radix(&limpia[13..15], 16).expect("hex recién armado") ^ (radar & 0x7F);
    format!("{}{ultimo:02X};", &limpia[..13])
}
