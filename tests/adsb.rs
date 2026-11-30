//! Pruebas del decodificador ADS-B y del rastreador de aviones, sin radio.
//!
//! Las tramas de referencia son las del libro abierto «The 1090MHz Riddle» (Junzi Sun), con los
//! valores que da el libro. Todas las demás se inventan aquí con `adsb::simulada`: ninguna se
//! captó del aire, y las direcciones y los indicativos son de mentira.

use dogma::adsb::{self, simulada, Cuerpo, Descarte, Novedad, Rastreador};
use dogma::registro::{Registro, MAX_DIAS_PUNTOS, MAX_PUNTOS_POR_AVION};

const IDENTIFICACION: &str = "*8D4840D6202CC371C32CE0576098;";
const POSICION_PAR: &str = "*8D40621D58C382D690C8AC2863A7;";
const POSICION_IMPAR: &str = "*8D40621D58C386435CC412692AD6;";
const VELOCIDAD: &str = "*8D485020994409940838175B284F;";
const VELOCIDAD_AIRE: &str = "*8DA05F219B06B6AF189400CBC33F;";

/// Una dirección del bloque de México y un punto sobre el Valle de México, inventados.
const AVION: u32 = 0x0D0123;
const T0: f64 = 1_800_000_000.0;
const VALLE: (f64, f64) = (19.43, -99.13);

fn cerca(a: f64, b: f64, tolerancia: f64) -> bool {
    (a - b).abs() <= tolerancia
}

#[test]
fn la_identificacion_de_referencia_da_su_indicativo() {
    let t = adsb::decodificar(IDENTIFICACION).unwrap();
    assert_eq!((t.df, t.icao, t.por_paridad), (17, 0x4840D6, false));
    // El libro lo escribe «KLM1023_»: el guion bajo es el espacio de relleno, que aquí se quita.
    assert_eq!(t.cuerpo, Cuerpo::Identificacion { indicativo: Some("KLM1023".into()), categoria: None });
    println!("identificación: ICAO {:06X}, {:?}", t.icao, t.cuerpo);
    // dump1090 imprime el hex en minúsculas y con espacios alrededor no debe importar.
    assert_eq!(adsb::decodificar(&format!("  {}\r", IDENTIFICACION.to_lowercase())).unwrap(), t);
}

#[test]
fn la_pareja_de_referencia_da_su_posicion_y_su_altitud() {
    let par = adsb::decodificar(POSICION_PAR).unwrap();
    let impar = adsb::decodificar(POSICION_IMPAR).unwrap();
    assert_eq!((par.icao, impar.icao), (0x40621D, 0x40621D));
    let (Cuerpo::Posicion { altitud_ft, gnss, impar: f0, lat_cpr: y0, lon_cpr: x0 }, Cuerpo::Posicion { impar: f1, lat_cpr: y1, lon_cpr: x1, .. }) = (par.cuerpo, impar.cuerpo) else {
        panic!("las dos deben ser de posición");
    };
    assert_eq!((altitud_ft, gnss, f0, f1), (Some(38000), false, false, true));
    assert_eq!(((y0, x0), (y1, x1)), ((93000, 51372), (74158, 50194)), "los campos CPR del libro");
    // En el libro la par es la más reciente.
    let (lat, lon) = adsb::cpr_global((y0, x0), (y1, x1), false).unwrap();
    println!("posición global: {lat:.5}, {lon:.5}, altitud {altitud_ft:?} ft");
    assert!(cerca(lat, 52.2572, 0.0001) && cerca(lon, 3.91937, 0.0001), "{lat}, {lon}");
    // Con la impar como reciente sale el mismo sitio (el avión casi no se movió entre las dos).
    let (lat_i, lon_i) = adsb::cpr_global((y0, x0), (y1, x1), true).unwrap();
    assert!(adsb::distancia_km((lat, lon), (lat_i, lon_i)) < 2.0, "{lat_i}, {lon_i}");
    // Y con una sola trama y una referencia cercana, lo mismo (el otro ejemplo del libro).
    let (lat_l, lon_l) = adsb::cpr_local((y0, x0), false, (52.258, 3.918)).unwrap();
    println!("posición local: {lat_l:.5}, {lon_l:.5}");
    assert!(cerca(lat_l, 52.2572, 0.0001) && cerca(lon_l, 3.91937, 0.0001), "{lat_l}, {lon_l}");
}

#[test]
fn la_velocidad_de_referencia_da_nudos_rumbo_y_descenso() {
    let t = adsb::decodificar(VELOCIDAD).unwrap();
    let Cuerpo::Velocidad { velocidad_kt: Some(v), rumbo: Some(r), vertical_fpm, respecto_al_aire } = t.cuerpo else { panic!("{:?}", t.cuerpo) };
    println!("velocidad: {v:.2} kt, rumbo {r:.2}°, vertical {vertical_fpm:?} ft/min");
    assert_eq!(t.icao, 0x485020);
    assert!(cerca(v, 159.20, 0.01) && cerca(r, 182.88, 0.01), "{v} kt, {r}°");
    assert_eq!((vertical_fpm, respecto_al_aire), (Some(-832), false));
    // El otro ejemplo del libro: subtipo 3, velocidad respecto al aire y rumbo de la nariz.
    let t = adsb::decodificar(VELOCIDAD_AIRE).unwrap();
    let Cuerpo::Velocidad { velocidad_kt: Some(v), rumbo: Some(r), vertical_fpm, respecto_al_aire } = t.cuerpo else { panic!("{:?}", t.cuerpo) };
    println!("velocidad en el aire: {v:.0} kt, rumbo {r:.2}°, vertical {vertical_fpm:?} ft/min");
    assert!(cerca(v, 375.0, 0.01) && cerca(r, 243.98, 0.01), "{v} kt, {r}°");
    assert_eq!((vertical_fpm, respecto_al_aire), (Some(-2304), true));
}

#[test]
fn solo_pasa_lo_que_trae_el_crc_correcto() {
    for buena in [IDENTIFICACION, POSICION_PAR, POSICION_IMPAR, VELOCIDAD, VELOCIDAD_AIRE] {
        assert_eq!(adsb::sindrome(&adsb::bytes(buena).unwrap()), 0, "{buena}");
        // Cualquier bit cambiado, en cualquier lugar de la trama, la invalida.
        let b = adsb::bytes(buena).unwrap();
        for bit in 0..112 {
            let mut mala = b.clone();
            mala[bit / 8] ^= 0x80 >> (bit % 8);
            let linea = format!("*{};", mala.iter().map(|x| format!("{x:02X}")).collect::<String>());
            match adsb::decodificar(&linea) {
                // Si el bit cambiado está en el formato, la trama pasa a ser de otro tipo: lo que
                // importa es que nunca sale como un mensaje validado de ese avión.
                Ok(t) => assert!(t.por_paridad, "bit {bit} de {buena}: {t:?}"),
                Err(_) => {}
            }
        }
    }
    assert_eq!(adsb::decodificar("*8D4840D6202CC371C32CE0576099;"), Err(Descarte::CrcMalo));
    assert_eq!(adsb::decodificar("8D4840D6202CC371C32CE0576098"), Err(Descarte::Ilegible));
    assert_eq!(adsb::decodificar("*8D4840D6202CC371C32CE05760;"), Err(Descarte::Ilegible));
    assert_eq!(adsb::decodificar("*8D4840D6202CC371C32CE05760ñ;"), Err(Descarte::Ilegible));
    assert_eq!(adsb::decodificar(""), Err(Descarte::Ilegible));
    // Una trama larga con formato de corta (y al revés) no es una trama.
    assert_eq!(adsb::decodificar("*5D4840D6202CC371C32CE0576098;"), Err(Descarte::Ilegible));
    assert_eq!(adsb::decodificar("*8D4840D6202CC3;"), Err(Descarte::Ilegible));
    // El generador de tramas de prueba y el decodificador coinciden en la paridad.
    assert_eq!(adsb::con_paridad(&adsb::bytes(IDENTIFICACION).unwrap()[..11]), IDENTIFICACION);
}

#[test]
fn el_indicativo_solo_admite_el_alfabeto_de_modo_s() {
    let t = adsb::decodificar(&simulada::identificacion(AVION, "PRB123", 3)).unwrap();
    assert_eq!(t.cuerpo, Cuerpo::Identificacion { indicativo: Some("PRB123".into()), categoria: Some("A3".into()) });
    assert_eq!(adsb::categoria_nombre("A3"), Some("mediana (34 a 136 t)"));
    assert_eq!(adsb::categoria_nombre("<b>"), None);
    // Un carácter fuera del alfabeto (aquí viaja como un código que no existe) invalida el
    // indicativo entero: la trama cuenta, el texto no.
    let t = adsb::decodificar(&simulada::identificacion(AVION, "PR<B>12", 0)).unwrap();
    assert_eq!(t.cuerpo, Cuerpo::Identificacion { indicativo: None, categoria: None });
    let t = adsb::decodificar(&simulada::identificacion(AVION, "        ", 0)).unwrap();
    assert_eq!(t.cuerpo, Cuerpo::Identificacion { indicativo: None, categoria: None });
    for (texto, vale) in [("KLM1023", true), ("XA ABC", true), ("A", true), ("", false), ("klm1023", false), ("KLM1023 ", false), (" KLM", false), ("AEROMEXICO", false), ("AM<1>", false), ("AM\n1", false), ("ÑU1", false)] {
        assert_eq!(adsb::indicativo_valido(texto), vale, "«{texto}»");
    }
    assert!(adsb::codigo_valido("7500") && !adsb::codigo_valido("7800") && !adsb::codigo_valido("75") && !adsb::codigo_valido("75000"));
    assert!(adsb::icao_valido("0D0A0F") && !adsb::icao_valido("0d0a0f") && !adsb::icao_valido("0D0A0") && !adsb::icao_valido("0D0A0G") && !adsb::icao_valido("'; DROP"));
}

#[test]
fn la_altitud_sale_bien_en_pasos_de_25_y_de_100_pies() {
    // Pasos de 25 ft (bit Q): ida y vuelta por todo el rango útil.
    for alt in [-1000, -975, 0, 25, 7300, 38000, 45000, 50175] {
        let Cuerpo::Posicion { altitud_ft, .. } = adsb::decodificar(&simulada::posicion(AVION, VALLE.0, VALLE.1, alt, false)).unwrap().cuerpo else { panic!() };
        assert_eq!(altitud_ft, Some(alt));
    }
    // Pasos de 100 ft (código Gillham, sin bit Q): cada altitud de −1200 a 126 700 ft le toca a
    // un código y solo a uno. Si la tabla estuviera mal transcrita habría huecos o repetidos.
    let mut vistas = std::collections::BTreeSet::new();
    for campo in 0..0x2000u32 {
        if campo & 0x0050 != 0 {
            continue; // con bit M o con bit Q no es Gillham
        }
        if let Some(alt) = adsb::altitud_ac13(campo) {
            assert_eq!(alt % 100, 0);
            assert!(vistas.insert(alt), "la altitud {alt} sale de dos códigos");
        }
    }
    assert_eq!(vistas.len(), 1280);
    assert_eq!((vistas.first(), vistas.last()), (Some(&-1200), Some(&126_700)));
    assert_eq!(adsb::altitud_ac13(0), None, "todo en ceros es «sin dato»");
    assert_eq!(adsb::altitud_ac13(0x0040 | 0x0010 | 0x0800), None, "en metros no se usa");
}

#[test]
fn el_pais_sale_del_bloque_de_la_direccion_y_lo_desconocido_no_se_inventa() {
    for (icao, pais) in [
        (0x0D0A0F, Some("México")),
        (0x0D0AB0, Some("México")),
        (0x0D0000, Some("México")),
        (0x0D7FFF, Some("México")),
        (0x0D8000, Some("Venezuela")),
        (0x0CFFFF, None),
        (0xA1B37E, Some("Estados Unidos")),
        (0xAD5622, Some("Estados Unidos")),
        (0xA00000, Some("Estados Unidos")),
        (0xAFFFFF, Some("Estados Unidos")),
        (0xB00000, None),
        (0xC00000, Some("Canadá")),
        (0xC3FFFF, Some("Canadá")),
        (0xC40000, None),
        (0x4840D6, Some("Países Bajos")),
        (0x40621D, Some("Reino Unido")),
        (0x3C6444, Some("Alemania")),
        (0xE48000, Some("Brasil")),
        (0x000000, None),
        (0xFFFFFF, None),
    ] {
        assert_eq!(adsb::pais(icao), pais, "{icao:06X}");
    }
    assert_eq!(adsb::pais_de_texto("0D0A0F"), Some("México"));
    assert_eq!(adsb::pais_de_texto("no-es"), None);
}

/// Un avión inventado que vuela hacia el noreste sobre el Valle de México: una trama de posición
/// cada medio segundo, alternando par e impar, más identificación y velocidad.
fn vuelo(r: &mut Rastreador, icao: u32, desde: f64, segundos: f64) -> Vec<(u32, Novedad)> {
    let mut novedades = Vec::new();
    let pasos = (segundos * 2.0) as usize;
    for i in 0..pasos {
        let t = desde + i as f64 * 0.5;
        // 0.12 km por paso ≈ 470 nudos.
        let (lat, lon) = (VALLE.0 + i as f64 * 0.0008, VALLE.1 + i as f64 * 0.0008);
        if i == 0 {
            novedades.extend(r.linea(&simulada::identificacion(icao, "PRB123", 3), t));
            novedades.extend(r.linea(&simulada::velocidad(icao, 330, 330, 1280), t + 0.1));
        }
        novedades.extend(r.linea(&simulada::posicion(icao, lat, lon, 30_000 + i as i32 * 25, i % 2 == 1), t + 0.2));
    }
    novedades
}

#[test]
fn el_rastreador_junta_lo_que_dice_un_avion() {
    let mut r = Rastreador::nuevo();
    let novedades = vuelo(&mut r, AVION, T0, 30.0);
    assert_eq!(novedades[0], (AVION, Novedad::Indicativo("PRB123".into())));
    let Some((_, Novedad::PrimeraPosicion(lat, lon))) = novedades.iter().find(|n| matches!(n.1, Novedad::PrimeraPosicion(..))) else { panic!("{novedades:?}") };
    assert!(adsb::distancia_km((*lat, *lon), VALLE) < 2.0, "{lat}, {lon}");
    let c = r.cuentas();
    // 60 de posición + identificación + velocidad; la primera posición espera a su pareja y las
    // dos siguientes a que una pareja distinta confirme.
    assert_eq!((c.lineas, c.validas, c.crc_malo, c.sin_pareja, c.en_espera, c.saltos), (62, 62, 0, 1, 2, 0), "{c:?}");
    assert_eq!(c.posiciones, 57);
    assert_eq!(r.indicativo(AVION), Some("PRB123"));

    let v = &r.recientes(10)[0];
    assert_eq!((v.icao.as_str(), v.indicativo.as_deref(), v.pais.as_deref(), v.categoria.as_deref()), ("0D0123", Some("PRB123"), Some("México"), Some("A3")));
    assert_eq!(v.altitud_ft, Some(30_000 + 59 * 25));
    assert!(cerca(v.velocidad_kt.unwrap(), 466.69, 0.01) && cerca(v.rumbo.unwrap(), 45.0, 0.01));
    assert_eq!((v.vertical_fpm, v.mensajes, v.distancia_km), (Some(1280), 62, None));
    let (lat, lon) = v.posicion.unwrap();
    assert!(cerca(lat, VALLE.0 + 59.0 * 0.0008, 0.0002) && cerca(lon, VALLE.1 + 59.0 * 0.0008, 0.0002), "{lat}, {lon}");

    // El volcado trae lo acumulado y deja al avión sin pendientes.
    let lote = r.volcar();
    assert_eq!(lote.len(), 1);
    let x = &lote[0];
    assert_eq!((x.icao, x.mensajes, x.posiciones, x.indicativo.as_deref()), (AVION, 62, 57, Some("PRB123")));
    assert_eq!((x.altitud_min_ft, x.altitud_max_ft), (Some(30_000), Some(30_000 + 59 * 25)));
    // Un punto de traza cada 10 s, no uno por trama.
    assert_eq!(x.puntos.len(), 3, "{:?}", x.puntos);
    assert!(x.puntos.windows(2).all(|p| p[1].ts - p[0].ts >= 10));
    assert_eq!(x.puntos[0].velocidad_kt.map(|v| v.round()), Some(467.0));
    assert!(r.volcar().is_empty(), "sin tramas nuevas no hay nada que guardar");
}

#[test]
fn media_pareja_no_da_posicion_pero_si_altitud() {
    let mut r = Rastreador::nuevo();
    assert_eq!(r.linea(&simulada::posicion(AVION, VALLE.0, VALLE.1, 12_000, false), T0), Some((AVION, Novedad::AvionNuevo)));
    // Otra par, y una impar que llega demasiado tarde para ser su pareja.
    r.linea(&simulada::posicion(AVION, VALLE.0, VALLE.1, 12_100, false), T0 + 1.0);
    r.linea(&simulada::posicion(AVION, VALLE.0, VALLE.1, 12_200, true), T0 + 1.0 + adsb::MAX_PAREJA_S + 0.5);
    let c = r.cuentas();
    assert_eq!((c.validas, c.posiciones, c.sin_pareja, c.en_espera), (3, 0, 3, 0), "{c:?}");
    let v = &r.recientes(1)[0];
    assert_eq!((v.posicion, v.altitud_ft), (None, Some(12_200)));
    let lote = r.volcar();
    assert_eq!((lote[0].posicion, lote[0].altitud_min_ft, lote[0].altitud_max_ft, lote[0].puntos.len()), (None, Some(12_000), Some(12_200), 0));
}

#[test]
fn la_pareja_debe_ser_del_mismo_avion() {
    // Dos aviones lejos uno del otro: uno solo manda pares y el otro solo impares. Mezclarlas
    // daría un punto en cualquier parte; no deben dar ninguno.
    let mut r = Rastreador::nuevo();
    for i in 0..10 {
        let t = T0 + i as f64;
        r.linea(&simulada::posicion(0x0D0001, 19.4, -99.1, 30_000, false), t);
        r.linea(&simulada::posicion(0x0D0002, 25.7, -100.3, 30_000, true), t + 0.3);
    }
    let c = r.cuentas();
    assert_eq!((c.validas, c.posiciones, c.sin_pareja), (20, 0, 20), "{c:?}");
    assert!(r.recientes(10).iter().all(|v| v.posicion.is_none()));
}

#[test]
fn un_salto_imposible_se_descarta_y_no_ensucia_la_traza() {
    let mut r = Rastreador::nuevo();
    vuelo(&mut r, AVION, T0, 20.0);
    let antes = r.recientes(1)[0].posicion.unwrap();
    let aceptadas = r.cuentas().posiciones;
    // Una pareja íntegra (CRC correcto) que pone al avión a 700 km un segundo después: una sola
    // no basta para moverlo.
    let t = T0 + 21.0;
    r.linea(&simulada::posicion(AVION, 25.7, -100.3, 30_000, false), t);
    r.linea(&simulada::posicion(AVION, 25.7, -100.3, 30_000, true), t + 0.4);
    let c = r.cuentas();
    assert_eq!(c.posiciones, aceptadas, "{c:?}");
    assert!(c.saltos >= 1, "{c:?}");
    assert_eq!(r.recientes(1)[0].posicion.unwrap(), antes);
    // El avión sigue donde iba: sus posiciones siguientes se aceptan.
    r.linea(&simulada::posicion(AVION, antes.0 + 0.001, antes.1 + 0.001, 30_000, false), t + 1.0);
    r.linea(&simulada::posicion(AVION, antes.0 + 0.002, antes.1 + 0.002, 30_000, true), t + 1.5);
    assert!(r.cuentas().posiciones > aceptadas);
    let lote = r.volcar();
    assert!(lote[0].puntos.iter().all(|p| adsb::distancia_km((p.lat, p.lon), VALLE) < 50.0), "{:?}", lote[0].puntos);
}

#[test]
fn si_el_avion_de_verdad_esta_en_otro_lado_dos_parejas_lo_confirman() {
    // Misma dirección oída enseguida y lejos (como si la posición anterior hubiera estado mal):
    // una pareja no basta, dos parejas distintas que coinciden sí.
    let mut r = Rastreador::nuevo();
    vuelo(&mut r, AVION, T0, 10.0);
    let t = T0 + 20.0;
    for i in 0..6 {
        r.linea(&simulada::posicion(AVION, 25.7 + i as f64 * 0.001, -100.3, 30_000, i % 2 == 1), t + i as f64 * 0.5);
    }
    let (lat, lon) = r.recientes(1)[0].posicion.unwrap();
    assert!(adsb::distancia_km((lat, lon), (25.7, -100.3)) < 2.0, "{lat}, {lon}");
    assert!(r.cuentas().saltos >= 1);
}

#[test]
fn con_gps_se_anota_distancia_y_direccion_y_se_descarta_lo_inalcanzable() {
    let mut r = Rastreador::nuevo();
    // El deck, 50 km al sur del avión.
    r.deck(Some((VALLE.0 - 0.45, VALLE.1)));
    vuelo(&mut r, AVION, T0, 10.0);
    let v = &r.recientes(1)[0];
    let (d, m) = (v.distancia_km.unwrap(), v.marcacion.unwrap());
    assert!(cerca(d, 51.0, 2.0), "{d} km");
    assert!(m < 5.0 || m > 355.0, "queda al norte: {m}°");
    assert!(cerca(r.volcar()[0].distancia_max_km.unwrap(), d, 1.0));
    // Otro «avión» cuya pareja lo pone al otro lado del mundo: con GPS se sabe que no puede ser.
    for i in 0..6 {
        r.linea(&simulada::posicion(0x0D0999, 52.25, 3.92, 30_000, i % 2 == 1), T0 + 30.0 + i as f64 * 0.5);
    }
    assert!(r.cuentas().fuera_de_alcance >= 1, "{:?}", r.cuentas());
    assert!(r.recientes(10).iter().find(|v| v.icao == "0D0999").unwrap().posicion.is_none());
    assert_eq!(adsb::marcacion((0.0, 0.0), (0.0, 1.0)).round(), 90.0);
    assert!(cerca(adsb::distancia_km((19.0, -99.0), (20.0, -99.0)), 111.2, 0.2));
}

#[test]
fn una_direccion_sacada_del_crc_solo_vale_si_el_avion_ya_se_oyo() {
    let mut r = Rastreador::nuevo();
    // De un avión que nadie ha oído: no se distingue de ruido y no crea nada.
    assert_eq!(r.linea(&simulada::altitud(AVION, 9000), T0), None);
    assert_eq!(r.linea(&simulada::codigo(AVION, "1200"), T0 + 0.1), None);
    assert_eq!((r.vistos(), r.cuentas().ajenas, r.cuentas().validas), (0, 2, 0));
    // Ya oído con CRC completo: su altitud y su código sí se toman.
    assert_eq!(r.linea(&simulada::presencia(AVION), T0 + 1.0), Some((AVION, Novedad::AvionNuevo)));
    r.linea(&simulada::altitud(AVION, 9000), T0 + 1.5);
    r.linea(&simulada::codigo(AVION, "1200"), T0 + 2.0);
    let v = &r.recientes(1)[0];
    assert_eq!((v.altitud_ft, v.codigo.as_deref(), v.mensajes), (Some(9000), Some("1200"), 3));
    assert_eq!(dogma::turnos::analizar(dogma::bandas::Formato::Adsb, &simulada::altitud(AVION, 9000)), None, "para `emisores` solo cuenta lo que se valida solo");
    // Lo mismo con la respuesta a un radar (DF11 con el identificador del radar en la paridad).
    let a_radar = simulada::respuesta_a_radar(0x0D0555, 5);
    assert!(adsb::decodificar(&a_radar).unwrap().por_paridad);
    assert_eq!(r.linea(&a_radar, T0 + 2.5), None, "de un avión que no se ha oído no cuenta");
    assert_eq!(r.vistos(), 1);
    r.linea(&simulada::respuesta_a_radar(AVION, 5), T0 + 2.6);
    assert_eq!(r.recientes(1)[0].mensajes, 4);
    r.linea(&simulada::respuesta_a_radar(AVION, 5), T0 + 2.7);
    // Pasado un minuto sin oírlo de verdad, ya no se le cree a la paridad.
    r.linea(&simulada::altitud(AVION, 39_000), T0 + 120.0);
    assert_eq!(r.recientes(1)[0].altitud_ft, Some(9000));
    for codigo in ["0000", "7700", "1234", "4321", "0707"] {
        let t = adsb::decodificar(&simulada::codigo(AVION, codigo)).unwrap();
        assert_eq!((t.icao, t.por_paridad, t.cuerpo), (AVION, true, Cuerpo::Codigo(codigo.into())));
    }
}

#[test]
fn el_rastreador_no_crece_sin_tope() {
    let mut r = Rastreador::nuevo();
    for i in 0..(adsb::MAX_EN_MEMORIA as u32 + 500) {
        // Todos dentro de la misma hora, para que el tope sea el que actúe y no el olvido.
        r.linea(&simulada::presencia(0x0D0000 + i), T0 + i as f64 * 0.1);
    }
    assert!(r.vistos() <= adsb::MAX_EN_MEMORIA, "{}", r.vistos());
    r.volcar();
    for i in 0..600u32 {
        r.linea(&simulada::presencia(0x0E0000 + i), T0 + 300.0 + i as f64 * 0.1);
    }
    assert!(r.vistos() <= adsb::MAX_EN_MEMORIA, "{}", r.vistos());
    assert_eq!(r.recientes(40).len(), 40);
    // Y lo que lleva una hora callado se olvida al volcar.
    r.linea(&simulada::presencia(AVION), T0 + 4000.0);
    r.volcar();
    assert_eq!(r.vistos(), 1);
}

#[test]
fn los_aviones_se_guardan_y_lo_que_falta_no_borra_lo_que_habia() {
    let mut reg = Registro::en_memoria().unwrap();
    let mut r = Rastreador::nuevo();
    r.deck(Some((VALLE.0 - 0.45, VALLE.1)));
    vuelo(&mut r, AVION, T0, 30.0);
    r.linea(&simulada::presencia(AVION), T0 + 30.0);
    r.linea(&simulada::codigo(AVION, "4521"), T0 + 30.5);
    let resumen = reg.guardar_aeronaves(T0 as i64 + 31, &r.volcar()).unwrap();
    assert_eq!((resumen.nuevos, resumen.repetidos, resumen.puntos), (1, 0, 3));
    let a = reg.aeronave("0D0123").unwrap().unwrap();
    assert_eq!((a.indicativo.as_deref(), a.categoria.as_deref(), a.pais.as_deref(), a.codigo.as_deref()), (Some("PRB123"), Some("A3"), Some("México"), Some("4521")));
    assert_eq!((a.veces, a.posiciones, a.primera_vez, a.altitud_min_ft, a.altitud_max_ft), (64, 57, T0 as i64, Some(30_000), Some(31_475)));
    assert!(a.posicion.is_some() && a.distancia_km.is_some() && a.velocidad_kt.is_some());
    assert_eq!(reg.puntos_de("0D0123").unwrap().len(), 3);

    // Más tarde solo se le oye una altitud más baja, sin GPS y sin posición: lo demás se conserva.
    r.deck(None);
    r.linea(&simulada::presencia(AVION), T0 + 40.0);
    r.linea(&simulada::altitud(AVION, 8000), T0 + 41.0);
    let resumen = reg.guardar_aeronaves(T0 as i64 + 42, &r.volcar()).unwrap();
    assert_eq!((resumen.nuevos, resumen.repetidos, resumen.puntos), (0, 1, 0));
    let b = reg.aeronave("0D0123").unwrap().unwrap();
    assert_eq!((b.veces, b.altitud_ft, b.altitud_min_ft, b.altitud_max_ft), (66, Some(8000), Some(8000), Some(31_475)));
    assert_eq!((b.posicion, b.distancia_km, b.indicativo, b.ultima_vez), (a.posicion, a.distancia_km, a.indicativo, T0 as i64 + 41));
    assert_eq!(reg.total_aeronaves().unwrap(), (1, 1));
    assert_eq!(reg.aeronave("FFFFFF").unwrap(), None);
}

#[test]
fn la_traza_tiene_tope_por_avion_y_de_antiguedad() {
    let mut reg = Registro::en_memoria().unwrap();
    let punto = |ts: i64| adsb::Punto { ts, lat: 19.4, lon: -99.1, altitud_ft: Some(30_000), velocidad_kt: None, rumbo: None };
    let cambio = |icao: u32, puntos: Vec<adsb::Punto>| adsb::Cambio {
        icao,
        primera: T0 as i64,
        ultima: T0 as i64,
        mensajes: 1,
        indicativo: None,
        categoria: None,
        altitud_ft: None,
        altitud_min_ft: None,
        altitud_max_ft: None,
        posicion: None,
        posiciones: 0,
        velocidad_kt: None,
        rumbo: None,
        vertical_fpm: None,
        codigo: None,
        distancia_km: None,
        marcacion: None,
        distancia_max_km: None,
        puntos,
    };
    let ahora = T0 as i64;
    // Muchos más puntos que el tope, en varios volcados: quedan los más recientes.
    for tanda in 0..3 {
        let puntos = (0..MAX_PUNTOS_POR_AVION).map(|i| punto(ahora - 3 * MAX_PUNTOS_POR_AVION + tanda * MAX_PUNTOS_POR_AVION + i)).collect();
        reg.guardar_aeronaves(ahora, &[cambio(AVION, puntos)]).unwrap();
    }
    let traza = reg.puntos_de("0D0123").unwrap();
    assert_eq!(traza.len() as i64, MAX_PUNTOS_POR_AVION);
    assert_eq!((traza[0].ts, traza.last().unwrap().ts), (ahora - MAX_PUNTOS_POR_AVION, ahora - 1));
    // Otro avión con puntos de hace más días que el tope: se van al siguiente volcado con puntos.
    let viejo = ahora - (MAX_DIAS_PUNTOS + 1) * 86_400;
    reg.guardar_aeronaves(viejo, &[cambio(0x0D0456, vec![punto(viejo)])]).unwrap();
    assert_eq!(reg.puntos_de("0D0456").unwrap().len(), 1);
    reg.guardar_aeronaves(ahora, &[cambio(AVION, vec![punto(ahora)])]).unwrap();
    assert_eq!(reg.puntos_de("0D0456").unwrap().len(), 0);
    assert_eq!(reg.total_puntos().unwrap(), MAX_PUNTOS_POR_AVION);
    // El avión sigue en `aeronaves` aunque su traza haya caducado.
    assert!(reg.aeronave("0D0456").unwrap().is_some());
    // Un indicativo o un código que no cumplen el formato no llegan a la base.
    let mut malo = cambio(0x0D0789, vec![]);
    malo.indicativo = Some("<script>".into());
    malo.codigo = Some("99x9".into());
    reg.guardar_aeronaves(ahora, &[malo]).unwrap();
    let a = reg.aeronave("0D0789").unwrap().unwrap();
    assert_eq!((a.indicativo, a.codigo), (None, None));
}

#[test]
fn una_base_anterior_abre_sin_perder_nada_y_hereda_sus_aviones() {
    let dir = std::env::temp_dir().join(format!("dogma-adsb-base-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("vieja.db");
    // Una base como la del equipo antes de este cambio: sin las tablas de aviones y con los
    // emisores que dejó el turno adsb (solo la dirección).
    {
        let db = rusqlite::Connection::open(&ruta).unwrap();
        db.execute_batch(
            "CREATE TABLE emisores (id INTEGER PRIMARY KEY, protocolo TEXT NOT NULL, identificador TEXT NOT NULL, descripcion TEXT NOT NULL, frecuencia_hz INTEGER,
                                    primera_vez INTEGER NOT NULL, ultima_vez INTEGER NOT NULL, veces_visto INTEGER NOT NULL, potencia_max_db REAL, UNIQUE (protocolo, identificador));
             INSERT INTO emisores (protocolo, identificador, descripcion, frecuencia_hz, primera_vez, ultima_vez, veces_visto) VALUES
                ('adsb', '0D0123', 'Modo S DF17', 1090000000, 100, 200, 7),
                ('adsb', 'A00123', 'Modo S DF17', 1090000000, 110, 210, 2),
                ('adsb', 'B00001', 'Modo S DF17', 1090000000, 120, 220, 1),
                ('adsb', 'no-es-icao', 'basura', 1090000000, 1, 2, 3),
                ('wifi', '02:00:00:00:00:01', 'RED-EJEMPLO', 2437000000, 1, 2, 3);",
        )
        .unwrap();
    }
    let reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
    assert_eq!(reg.total_aeronaves().unwrap(), (3, 0));
    let a = reg.aeronave("0D0123").unwrap().unwrap();
    assert_eq!((a.pais.as_deref(), a.primera_vez, a.ultima_vez, a.veces, a.indicativo), (Some("México"), 100, 200, 7, None));
    assert_eq!(reg.aeronave("A00123").unwrap().unwrap().pais.as_deref(), Some("Estados Unidos"));
    assert_eq!(reg.aeronave("B00001").unwrap().unwrap().pais, None, "un bloque que no está en la tabla queda sin dato");
    // Los emisores siguen todos, intactos.
    assert_eq!(reg.emisor("adsb", "0D0123").unwrap(), (7, None));
    assert_eq!(reg.conteo_emisores().unwrap(), [("adsb".to_string(), 4), ("wifi".to_string(), 1)]);
    drop(reg);
    // Abrirla otra vez no duplica ni vuelve a sembrar.
    let reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
    assert_eq!(reg.total_aeronaves().unwrap(), (3, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_comando_del_turno_usa_el_mejor_decodificador_que_haya() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("dogma-adsb-ruta-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (con, sin, solo_linea) = (dir.join("con"), dir.join("sin"), dir.join("linea"));
    for d in [&con, &sin, &solo_linea] {
        std::fs::create_dir_all(d).unwrap();
    }
    let instalar = |carpeta: &std::path::Path, nombre: &str, modo: u32| {
        std::fs::write(carpeta.join(nombre), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(carpeta.join(nombre), std::fs::Permissions::from_mode(modo)).unwrap();
    };
    instalar(&con, "dump1090-mutability", 0o755);
    instalar(&con, "stdbuf", 0o755);
    instalar(&solo_linea, "stdbuf", 0o755);
    // Un archivo con ese nombre que no se puede ejecutar no cuenta como instalado.
    instalar(&sin, "dump1090-mutability", 0o644);

    let (comando, nota) = adsb::mejor_comando("rtl_adsb", con.as_os_str());
    assert_eq!(comando, "stdbuf -oL dump1090-mutability --raw --fix --gain 40");
    assert!(nota.unwrap().contains("en lugar de rtl_adsb"));
    // `--quiet` apagaría la salida que se lee; `--net` abriría puertos.
    assert!(!comando.contains("--quiet") && !comando.contains("--net"));
    let (comando, nota) = adsb::mejor_comando("rtl_adsb", sin.as_os_str());
    assert_eq!(comando, "rtl_adsb");
    let nota = nota.unwrap();
    assert!(nota.contains("apt install dump1090-mutability") && nota.contains("stdbuf"), "{nota}");
    assert_eq!(adsb::mejor_comando(" rtl_adsb ", solo_linea.as_os_str()).0, "stdbuf -oL rtl_adsb");
    // Un comando escrito a mano se respeta tal cual.
    for propio in ["rtl_adsb -g 40", "dump1090 --raw --gain 30", "/opt/otro/decodificador"] {
        assert_eq!(adsb::mejor_comando(propio, con.as_os_str()), (propio.to_string(), None));
    }
    // El bandas.toml del repo (y las copias viejas, que traen lo mismo) quedan resueltos sin tocarlos.
    let mut cfg = dogma::bandas::Config::de_texto(include_str!("../bandas.toml")).unwrap();
    let notas = adsb::resolver_turnos(&mut cfg, con.as_os_str());
    assert_eq!(notas.len(), 1);
    let turno = cfg.turnos.iter().find(|t| t.nombre == "adsb").unwrap();
    assert_eq!(turno.comando, "stdbuf -oL dump1090-mutability --raw --fix --gain 40");
    assert_eq!(adsb::decodificador_de(&turno.comando), "dump1090-mutability");
    assert_eq!(adsb::decodificador_de("rtl_adsb"), "rtl_adsb");
    // Los demás turnos no se tocan.
    assert!(cfg.turnos.iter().find(|t| t.nombre == "sensores-433").unwrap().comando.starts_with("rtl_433"));
    let _ = std::fs::remove_dir_all(&dir);
}
