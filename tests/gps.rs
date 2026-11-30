//! Lo que el GPS dice de sí mismo aunque no tenga posición: satélites a la vista (`GSV`), tipo de
//! fix y precisión (`GSA`), hora y fecha (`RMC`), módulo (`PMTK705`), tramas crudas y pulso por
//! segundo. Las tramas sin fix son las de un PA1616D (MediaTek MT3333) bajo techo; las que traen
//! satélites y posición son inventadas, con su suma calculada aquí.

use dogma::bandas::{FormatoSonda, Sonda};
use dogma::sondas::{lanzar, trama_nmea, Constelacion, DetalleGps, Pps, Ritmo, VigiaPps, TRAMAS_CRUDAS};
use std::time::{Duration, Instant};

/// Lo que manda de verdad el receptor sin fix y sin ver ningún satélite.
const MTK_SIN_FIX: [&str; 8] = [
    "$GNGGA,072805.759,,,,,0,0,,,M,,M,,*55",
    "$GPGSA,A,1,,,,,,,,,,,,,,,*1E",
    "$GLGSA,A,1,,,,,,,,,,,,,,,*02",
    "$GPGSV,1,1,00*79",
    "$GLGSV,1,1,00*65",
    "$GNRMC,072805.759,V,,,,,0.00,0.00,301126,,,N*57",
    "$GNVTG,0.00,T,,M,0.00,N,0.00,K,N*2C",
    "$PMTK705,AXN_5.1.6_3333_18041700,0005,1616D,1.0*6F",
];

/// Una ronda con satélites pero todavía sin fix (el cielo es inventado).
fn con_satelites() -> Vec<String> {
    [
        "GNGGA,072806.000,,,,,0,0,,,M,,M,,",
        "GPGSA,A,1,,,,,,,,,,,,,,,",
        "GLGSA,A,1,,,,,,,,,,,,,,,",
        "GPGSV,2,1,07,02,65,123,31,05,40,045,27,12,22,300,19,13,08,210,",
        "GPGSV,2,2,07,17,51,010,35,19,33,180,22,24,05,095,",
        "GLGSV,1,1,03,66,48,270,29,75,15,330,,82,71,060,33",
        "GNRMC,072806.000,V,,,,,0.00,0.00,301126,,,N",
    ]
    .iter()
    .map(|c| trama_nmea(c))
    .collect()
}

fn detalle(lineas: &[impl AsRef<str>]) -> (DetalleGps, Instant) {
    let mut d = DetalleGps::default();
    let t = Instant::now();
    for l in lineas {
        d.trama(l.as_ref(), t);
    }
    (d, t)
}

#[test]
fn sin_fix_y_sin_satelites_se_sabe_que_el_receptor_vive() {
    let (d, t) = detalle(&MTK_SIN_FIX);
    assert_eq!((d.tramas, d.errores), (8, 0));
    assert!(d.hablando(t) && !d.hablando(t + Duration::from_secs(6)));
    // «0 a la vista» dicho por el receptor no es lo mismo que «no ha dicho nada».
    assert_eq!(d.a_la_vista(t), Some(0));
    assert_eq!(DetalleGps::default().a_la_vista(t), None);
    assert_eq!((d.vistos_de(Constelacion::Gps, t), d.vistos_de(Constelacion::Glonass, t), d.vistos_de(Constelacion::Galileo, t)), (Some(0), Some(0), None));
    assert_eq!(d.satelites(t).count(), 0);
    assert_eq!(d.tipo_fix(t), Some(1));
    assert_eq!((d.pdop, d.hdop, d.vdop), (None, None, None));
    assert_eq!(d.hora_utc, Some((7, 28, 5)));
    assert_eq!((d.fecha, d.fecha_creible()), (Some((30, 11, 2026)), Some(true)));
    assert_eq!((d.firmware.as_deref(), d.modelo.as_deref()), (Some("AXN_5.1.6_3333_18041700"), Some("1616D")));
    // La consola guarda las líneas tal cual, la más vieja primero.
    let crudas: Vec<(&str, bool)> = d.crudas().collect();
    assert_eq!(crudas.iter().map(|c| c.0).collect::<Vec<_>>(), MTK_SIN_FIX);
    assert!(crudas.iter().all(|c| c.1));
    // Lo que dijo caduca: pasado un rato ya no se afirma nada.
    let tarde = t + Duration::from_secs(11);
    assert_eq!((d.a_la_vista(tarde), d.tipo_fix(tarde)), (None, None));
}

#[test]
fn recien_encendido_y_sin_pila_el_receptor_cree_que_es_1980() {
    let (d, _) = detalle(&[trama_nmea("GNRMC,000012.800,V,,,,,0.00,0.00,060180,,,N")]);
    assert_eq!((d.fecha, d.fecha_creible()), (Some((6, 1, 1980)), Some(false)));
    assert_eq!(d.hora_utc, Some((0, 0, 12)));
    assert_eq!(DetalleGps::default().fecha_creible(), None);
}

#[test]
fn los_satelites_salen_de_las_gsv_y_los_usados_de_las_gsa() {
    let (mut d, t) = detalle(&con_satelites());
    assert_eq!(d.errores, 0);
    assert_eq!(d.a_la_vista(t), Some(10));
    assert_eq!((d.vistos_de(Constelacion::Gps, t), d.vistos_de(Constelacion::Glonass, t)), (Some(7), Some(3)));
    // Del más fuerte al más débil; los que no se oyen, al final.
    let vistos: Vec<(Constelacion, u16, Option<u8>)> = d.satelites(t).map(|s| (s.constelacion, s.numero, s.senal_db)).collect();
    assert_eq!(vistos.len(), 10);
    assert_eq!(vistos[0], (Constelacion::Gps, 17, Some(35)));
    assert_eq!(vistos[1], (Constelacion::Glonass, 82, Some(33)));
    assert!(vistos[..7].iter().all(|v| v.2.is_some()) && vistos[7..].iter().all(|v| v.2.is_none()), "{vistos:?}");
    let s = d.satelites(t).find(|s| s.numero == 5).unwrap().clone();
    assert_eq!((s.elevacion, s.azimut, s.senal_db), (Some(40), Some(45), Some(27)));
    assert_eq!((d.tipo_fix(t), d.en_uso_total(t)), (Some(1), 0));

    // Ya con fix 3D: cada GSA dice cuáles usa su constelación y con qué precisión.
    for c in ["GNGGA,072807.000,1234.0000,N,09845.0000,W,1,5,1.4,2240.0,M,,M,,", "GPGSA,A,3,02,05,17,19,,,,,,,,,2.1,1.4,1.6", "GLGSA,A,3,66,82,,,,,,,,,,,2.1,1.4,1.6"] {
        d.trama(&trama_nmea(c), t);
    }
    assert_eq!((d.tipo_fix(t), d.en_uso_total(t)), (Some(3), 6));
    assert_eq!((d.pdop, d.hdop, d.vdop), (Some(2.1), Some(1.4), Some(1.6)));
    let usa = |k: Constelacion, n: u16| d.satelites(t).find(|s| s.constelacion == k && s.numero == n).is_some_and(|s| d.en_uso(s, t));
    assert!(usa(Constelacion::Gps, 17) && usa(Constelacion::Glonass, 82) && !usa(Constelacion::Gps, 12) && !usa(Constelacion::Glonass, 75));
    // La ronda siguiente reemplaza a la anterior: si pierde el fix, deja de decir 3D.
    for c in ["GNGGA,072808.000,,,,,0,0,,,M,,M,,", "GPGSA,A,1,,,,,,,,,,,,,,,", "GLGSA,A,1,,,,,,,,,,,,,,,"] {
        d.trama(&trama_nmea(c), t);
    }
    assert_eq!((d.tipo_fix(t), d.en_uso_total(t), d.pdop), (Some(1), 0, None));
    // Un u-blox manda GNGSA con el número de sistema al final (NMEA 4.10) y se presenta con TXT.
    for c in [
        "GNRMC,072809.00,A,1234.00000,N,09845.00000,W,0.0,,301126,,,A",
        "GNGSA,A,3,02,05,,,,,,,,,,,2.0,1.2,1.5,1",
        "GNGSA,A,3,66,,,,,,,,,,,,2.0,1.2,1.5,2",
        "GNTXT,01,01,02,MOD=NEO-M8N-0",
        "GNTXT,01,01,02,FWVER=SPG 3.01",
    ] {
        d.trama(&trama_nmea(c), t);
    }
    assert_eq!((d.tipo_fix(t), d.en_uso_total(t)), (Some(3), 3));
    assert_eq!((d.modelo.as_deref(), d.firmware.as_deref()), (Some("NEO-M8N-0"), Some("SPG 3.01")));
}

#[test]
fn las_tramas_malas_se_cuentan_y_no_rompen_nada() {
    let (mut d, t) = detalle(&con_satelites());
    let antes = d.tramas;
    let malas = [
        "$GPGSV,2,1,07,02,65,123,31*00".to_string(), // la suma no cuadra
        "ruido sin pies ni cabeza".to_string(),
        "$".to_string(),
        "$*".to_string(),
        "$GPGSV".to_string(),
        "\u{f1}\u{1}\u{7f}binario\u{0}*zz".to_string(),
        format!("$GPGSV,1,1,99,{}", "02,65,123,31,".repeat(40)), // sin suma
        "$GPGSA,A,3,02*ZZ".to_string(),
        "$GPGSA,A,3,02*1".to_string(),
    ];
    for m in &malas {
        d.trama(m, t);
    }
    assert_eq!((d.tramas, d.errores), (antes, malas.len() as u64));
    assert_eq!(d.a_la_vista(t), Some(10));
    // Bien sumadas pero con campos absurdos: cuentan como trama y no cambian lo que se sabe.
    let absurdas = ["GPGSV,3,5,07,02,65,123,31", "GPGSV,0,0,00", "GPGSV,x,y,z", "GPGSA,A,9,,,,,,,,,,,,,,,", "GNRMC,996199,V,,,,,,,991399,,,N", "GPGSV,2,2,07,17,51,010,35", "PMTK705,,,,", "GP", "G", ""];
    for c in absurdas {
        d.trama(&trama_nmea(c), t);
    }
    assert_eq!((d.tramas, d.errores), (antes + absurdas.len() as u64, malas.len() as u64));
    assert_eq!((d.a_la_vista(t), d.tipo_fix(t)), (Some(10), Some(1)));
    assert_eq!((d.hora_utc, d.fecha), (Some((7, 28, 6)), Some((30, 11, 2026))));
    // Elevaciones, azimutes y niveles imposibles se quedan sin dato; nunca más de 24 por constelación.
    let muchos: String = (1..=40).map(|i| format!(",{i},95,400,0")).collect();
    d.trama(&trama_nmea(&format!("GAGSV,1,1,40{muchos}")), t);
    assert_eq!(d.satelites(t).filter(|s| s.constelacion == Constelacion::Galileo).count(), 24);
    assert!(d.satelites(t).filter(|s| s.constelacion == Constelacion::Galileo).all(|s| s.elevacion.is_none() && s.azimut.is_none() && s.senal_db.is_none()));
    // La consola tiene tope, y lo que guarda es texto imprimible y corto.
    assert_eq!(d.crudas().len(), TRAMAS_CRUDAS);
    for i in 0..100 {
        d.trama(&format!("basura {i} \u{1b}[31m {}", "x".repeat(500)), t);
    }
    assert_eq!(d.crudas().len(), TRAMAS_CRUDAS);
    assert!(d.crudas().all(|(l, bien)| !bien && l.len() <= 96 && l.chars().all(|c| c.is_ascii_graphic() || c == ' ')));
}

#[test]
fn las_tramas_por_segundo_se_miden() {
    let mut d = DetalleGps::default();
    let t = Instant::now();
    assert_eq!(d.por_segundo, None);
    for i in 0..35u64 {
        d.trama(MTK_SIN_FIX[(i % 7) as usize], t + Duration::from_millis(i * 143));
    }
    let tasa = d.por_segundo.expect("tras dos segundos ya hay medida");
    assert!((6.0..8.0).contains(&tasa), "{tasa}");
}

#[test]
fn el_pulso_por_segundo_se_nota_cuando_la_cuenta_avanza() {
    let mut v = VigiaPps::default();
    let t = Instant::now();
    let seg = |n: u64| t + Duration::from_secs(n);
    // Sin /dev/pps0.
    assert_eq!(v.observar(None, t), Pps::SinDispositivo);
    // Existe pero nunca ha pulsado (un MediaTek sin fix): la cuenta no se mueve.
    assert_eq!(v.observar(Some("0.000000000#0\n"), seg(1)), Pps::SinPulso);
    assert_eq!(v.observar(Some("0.000000000#0\n"), seg(2)), Pps::SinPulso);
    assert_eq!(v.observar(Some(""), seg(3)), Pps::SinPulso);
    // Empieza a pulsar.
    assert_eq!(v.observar(Some("1764489600.000012345#1\n"), seg(4)), Pps::Pulso);
    assert_eq!(v.observar(Some("1764489601.000012001#2\n"), seg(5)), Pps::Pulso);
    // Se detiene: a los pocos segundos ya no se afirma.
    assert_eq!(v.observar(Some("1764489601.000012001#2\n"), seg(6)), Pps::Pulso);
    assert_eq!(v.observar(Some("1764489601.000012001#2\n"), seg(9)), Pps::SinPulso);
    // Una cuenta vieja al arrancar dogma no es un pulso: hace falta verla avanzar.
    let mut v = VigiaPps::default();
    assert_eq!(v.observar(Some("1764480000.000000000#977\n"), t), Pps::SinPulso);
    assert_eq!(v.observar(Some("1764480001.000000000#978\n"), seg(1)), Pps::Pulso);
    assert_eq!(v.observar(None, seg(2)), Pps::SinDispositivo);
}

#[test]
fn la_sonda_de_gps_deja_el_detalle_en_la_posicion() {
    let archivo = std::env::temp_dir().join(format!("dogma-gps-{}.txt", std::process::id()));
    std::fs::write(&archivo, format!("{}\n$GPGSV,rota*00\n", con_satelites().join("\n"))).unwrap();
    // Imprime las tramas y se queda viva hasta que le cierran la entrada, como la de verdad.
    let comando = format!("cat {}; test -e /dev/ttyEJEMPLO0; cat >/dev/null", archivo.display());
    let sonda = Sonda { nombre: "gps".into(), titulo: String::new(), protocolo: "gps".into(), formato: FormatoSonda::Nmea, comando, activo: true, caduca_rotativas_h: None };
    let ritmo = Ritmo { volcado: Duration::from_millis(100), reintento: Duration::from_millis(200), recorrido: Duration::ZERO, depuracion: Duration::from_millis(150) };
    let sondas = lanzar(&[sonda], None, ritmo);
    let p = sondas.posicion.clone();
    let hasta = Instant::now() + Duration::from_secs(5);
    while Instant::now() < hasta && !p.detalle(|d| d.tramas == 7 && d.errores == 1) {
        std::thread::sleep(Duration::from_millis(30));
    }
    let ahora = Instant::now();
    p.detalle(|d| {
        assert_eq!((d.tramas, d.errores), (7, 1), "la sonda no entregó sus tramas");
        assert_eq!(d.a_la_vista(ahora), Some(10));
        assert_eq!(d.puerto.as_deref(), Some("/dev/ttyEJEMPLO0"));
        // En la Mac no hay /dev/pps0; en una Pi sin pulso cableado tampoco avanza.
        assert_ne!(d.pps, Pps::Pulso);
    });
    assert!(p.vigente().is_none(), "sin fix no hay posición, por muchos satélites que se vean");
    sondas.detener();
    let _ = std::fs::remove_file(&archivo);
}
