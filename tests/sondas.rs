//! Pruebas de las sondas (GPS, Bluetooth, wifi) sin radios: analizadores con salidas capturadas en
//! la Pi el 2026-11-28 (direcciones y nombres cambiados) y el manejo del proceso con guiones falsos.

use dogma::bandas::{Config, FormatoSonda, Sonda};
use dogma::detector::Contacto;
use dogma::registro::Registro;
use dogma::sondas::{lanzar, Analizador, Evento, Fix, Posicion, Ritmo, DIRECCIONES_QUE_ROTAN, DIR_ALEATORIA, DIR_FIJA, DIR_ROTA};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn eventos(formato: FormatoSonda, texto: &str) -> Vec<Evento> {
    let mut a = Analizador::nuevo(formato);
    texto.lines().filter_map(|l| a.linea(l)).collect()
}

fn emisores(formato: FormatoSonda, texto: &str) -> Vec<dogma::turnos::Mensaje> {
    eventos(formato, texto)
        .into_iter()
        .filter_map(|e| match e {
            Evento::Emisor(m) => Some(m),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------- GPS

// Lo que entrega el u-blox bajo techo, tal cual.
const SIN_FIX: &str = "$GNRMC,,V,,,,,,,,,,N*4D\r\n$GNGGA,,,,,,0,00,99.99,,,,,,*56\r\n$GNGSA,A,1,,,,,,,,,,,,,99.99,99.99,99.99*2E\r\n";
// Tramas de ejemplo de la norma NMEA, con su suma correcta.
const RMC: &str = "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A";
const GGA: &str = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47";

#[test]
fn gps_sin_fix_dice_sin_posicion() {
    assert_eq!(eventos(FormatoSonda::Nmea, SIN_FIX), vec![Evento::SinFix { satelites: 0 }]);
}

#[test]
fn gps_con_fix_convierte_a_grados() {
    let e = eventos(FormatoSonda::Nmea, &format!("{RMC}\n{GGA}\n"));
    let [Evento::Fix(f)] = e.as_slice() else { panic!("{e:?}") };
    assert!((f.lat - 48.1173).abs() < 1e-4 && (f.lon - 11.516_667).abs() < 1e-4, "{f:?}");
    assert_eq!((f.satelites, f.hdop, f.alt_m), (8, Some(0.9), Some(545.4)));
}

#[test]
fn gps_no_inventa_posicion() {
    // Suma mal: la trama se ignora entera.
    assert!(eventos(FormatoSonda::Nmea, &GGA.replace("*47", "*48")).is_empty());
    // Un dígito cambiado sin corregir la suma: tampoco.
    assert!(eventos(FormatoSonda::Nmea, &GGA.replace("4807", "4907")).is_empty());
    // El receptor dice «V» (no válido) aunque la GGA traiga coordenadas: sin posición.
    let e = eventos(FormatoSonda::Nmea, &format!("$GNRMC,,V,,,,,,,,,,N*4D\n{GGA}\n"));
    assert_eq!(e, vec![Evento::SinFix { satelites: 8 }]);
    // Basura, líneas cortadas, texto de arranque del receptor.
    for l in ["", "$", "$*", "$GNGGA", "ruido", "$GNTXT,01,01,02,ANTSTATUS=OK*25", "\u{f1}\u{f1}*zz"] {
        assert!(eventos(FormatoSonda::Nmea, l).is_empty(), "{l}");
    }
}

fn fix(lat: f64, lon: f64) -> Fix {
    Fix { lat, lon, alt_m: None, satelites: 7, hdop: Some(1.2) }
}

#[test]
fn la_posicion_caduca_y_nunca_queda_una_vieja() {
    let p = Posicion::default();
    let t0 = Instant::now();
    assert_eq!(p.vigente_en(t0), None);
    assert_eq!(p.texto_en(t0), "sin posición (el GPS no responde)");

    p.fijar(fix(19.4, -99.1), t0);
    assert_eq!(p.vigente_en(t0 + Duration::from_secs(4)).map(|f| (f.lat, f.lon)), Some((19.4, -99.1)));
    assert!(p.texto_en(t0).starts_with("19.40000, -99.10000 (7"));
    // El GPS se quedó callado (desconectado): a los 5 s ya no hay posición.
    assert_eq!(p.vigente_en(t0 + Duration::from_secs(6)), None);
    assert_eq!(p.texto_en(t0 + Duration::from_secs(6)), "sin posición (el GPS no responde)");

    // El GPS avisa que perdió el fix: se descarta en el acto, no a los 5 s.
    p.fijar(fix(19.4, -99.1), t0);
    p.sin_fix(3, t0 + Duration::from_secs(1));
    assert_eq!(p.vigente_en(t0 + Duration::from_secs(1)), None);
    assert_eq!(p.texto_en(t0 + Duration::from_secs(1)), "sin posición (3 satélites)");
}

// ---------------------------------------------------------------- Bluetooth

const BTMON: &str = "\
Bluetooth monitor ver 5.66
= Note: Linux version 6.12.115+rpt-rpi-2712 (aarch64)                  0.853812
< HCI Command: LE Set Scan Parameters (0x08|0x000b) plen 7          #1 1.355573
        Type: Passive (0x00)
        Own address type: Public (0x00)
> HCI Event: Command Complete (0x0e) plen 4                         #2 1.356613
> HCI Event: LE Meta Event (0x3e) plen 40                           #8 1.448618
      LE Advertising Report (0x02)
        Num reports: 1
        Event type: Non connectable undirected - ADV_NONCONN_IND (0x03)
        Address type: Public (0x00)
        Address: 00:11:22:00:00:01 (Samsung Electronics Co.,Ltd)
        Data length: 28
        Company: Samsung Electronics Co. Ltd. (117)
          Data: 42040180a000112200000102112200000001000000000000
        RSSI: -86 dBm (0xaa)
> HCI Event: LE Meta Event (0x3e) plen 31                           #9 1.461220
      LE Advertising Report (0x02)
        Num reports: 1
        Event type: Connectable undirected - ADV_IND (0x00)
        Address type: Random (0x01)
        Address: 5a:bb:cc:01:02:03 (Resolvable)
        Data length: 19
        Flags: 0x1a
        Name (complete): Audifonos de prueba
        Company: Apple, Inc. (76)
          Type: Unknown (16)
          Data: 1c2a5f
        RSSI: -61 dBm (0xc3)
> HCI Event: LE Meta Event (0x3e) plen 20                          #10 1.470000
      LE Advertising Report (0x02)
        Num reports: 1
        Event type: Scannable undirected - ADV_SCAN_IND (0x02)
        Address type: Random (0x01)
        Address: C4:00:00:0A:0B:0C (Static)
        Data length: 3
        RSSI: -70 dBm (0xba)
> HCI Event: Disconnect Complete (0x05) plen 4                     #11 1.480000
        Address: 99:99:99:99:99:99 (OUI 99-99-99)
        RSSI: -10 dBm
";

#[test]
fn ble_toma_quien_anuncia_y_no_los_datos() {
    let m = emisores(FormatoSonda::Btmon, BTMON);
    assert_eq!(m.len(), 3, "{m:?}");
    assert_eq!(m[0].identificador, "00:11:22:00:00:01");
    assert_eq!(m[0].descripcion, "Samsung Electronics Co. Ltd. · dirección pública");
    assert_eq!(m[0].potencia_db, Some(-86.0));
    assert_eq!(m[1].identificador, "5A:BB:CC:01:02:03");
    assert_eq!(m[1].descripcion, "Audifonos de prueba · Apple, Inc. · dirección aleatoria (rota)");
    assert_eq!(m[2].descripcion, "dirección aleatoria fija");
    // Ni los datos del anuncio ni lo que no es un informe de anuncio llegan a ningún campo.
    let todo = format!("{m:?}");
    assert!(!todo.contains("42040180") && !todo.contains("1c2a5f") && !todo.contains("99:99"), "{todo}");
}

#[test]
fn ble_informe_extendido_y_varios_por_evento() {
    // En los informes extendidos el RSSI llega antes que el nombre; y un evento puede traer dos.
    let texto = "\
> HCI Event: LE Meta Event (0x3e) plen 60                           #3 2.000000
      LE Extended Advertising Report (0x0d)
        Num reports: 2
        Entry 0
          Event type: 0x0013
          Address type: Public (0x00)
          Address: 00:AA:00:AA:00:01 (OUI 00-AA-00)
          RSSI: -40 dBm (0xd8)
          Data length: 0x0c
          Name (short): Sensor
        Entry 1
          Event type: 0x0010
          Address type: Random (0x01)
          Address: 7B:AA:00:AA:00:02 (Non-Resolvable)
          RSSI: -77 dBm (0xb3)
> HCI Event: Command Complete (0x0e) plen 4                         #4 2.100000
";
    let m = emisores(FormatoSonda::Btmon, texto);
    assert_eq!(m.len(), 2, "{m:?}");
    assert_eq!((m[0].identificador.as_str(), m[0].descripcion.as_str()), ("00:AA:00:AA:00:01", "Sensor · dirección pública"));
    assert_eq!((m[1].descripcion.as_str(), m[1].potencia_db), ("dirección aleatoria", Some(-77.0)));
    // Sin RSSI o con dirección rota no hay emisor.
    assert!(emisores(FormatoSonda::Btmon, "      LE Advertising Report (0x02)\n        Address: ZZ:11:22:33:44:55 (x)\n        RSSI: -5 dBm\n> fin\n").is_empty());
    assert!(emisores(FormatoSonda::Btmon, "      LE Advertising Report (0x02)\n        Address: 00:11:22:33:44:55 (x)\n> fin\n").is_empty());
}

// --------------------------------------------------------------------- wifi

const BALIZA: &str = "16:00:11.406691 1.0 Mb/s 2437 MHz 11b -30dBm signal 100 sq -64dBm signal antenna 0 -60dBm signal antenna 1 BSSID:02:00:00:00:00:47 DA:ff:ff:ff:ff:ff:ff SA:02:00:00:00:00:47 Beacon (RedDePrueba) [1.0* 2.0* 5.5* 11.0* 18.0 24.0 36.0 54.0 Mbit] ESS CH: 6, PRIVACY";

#[test]
fn wifi_toma_la_red_de_la_baliza() {
    let m = emisores(FormatoSonda::Tcpdump, BALIZA);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].identificador, "02:00:00:00:00:47");
    assert_eq!(m[0].descripcion, "RedDePrueba · canal 6 · cifrada");
    assert_eq!((m[0].frecuencia_hz, m[0].potencia_db), (Some(2437e6), Some(-30.0)));

    let oculta = "09:00:00.000001 6.0 Mb/s 5180 MHz 11a -71dBm signal antenna 0 BSSID:02:00:00:00:00:02 DA:Broadcast SA:02:00:00:00:00:02 Beacon () [6.0* 9.0 12.0* Mbit] ESS CH: 36";
    let m = emisores(FormatoSonda::Tcpdump, oculta);
    assert_eq!(m[0].descripcion, "(red oculta) · canal 36 · abierta");
    assert_eq!(m[0].frecuencia_hz, Some(5180e6));
    // En 5 GHz la baliza casi nunca anuncia su canal: se deduce de la frecuencia.
    let m = emisores(FormatoSonda::Tcpdump, &oculta.replace(" ESS CH: 36", " ESS").replace("5180 MHz", "5745 MHz"));
    assert_eq!((m[0].descripcion.as_str(), m[0].frecuencia_hz), ("(red oculta) · canal 149 · abierta", Some(5745e6)));
    // En 2.4 GHz una red del canal 6 se oye desde el 7: se anota en el canal que ella anuncia.
    let m = emisores(FormatoSonda::Tcpdump, &BALIZA.replace("2437 MHz", "2442 MHz"));
    assert_eq!((m[0].descripcion.as_str(), m[0].frecuencia_hz), ("RedDePrueba · canal 6 · cifrada", Some(2437e6)));

    let rara = BALIZA.replace("RedDePrueba", "Casa (2.4) [vieja]");
    assert_eq!(emisores(FormatoSonda::Tcpdump, &rara)[0].descripcion, "Casa (2.4) [vieja] · canal 6 · cifrada");

    // Lo que no es baliza no produce nada: ni datos, ni sondeos, ni texto de tcpdump.
    for l in [
        "listening on wlan1, link-type IEEE802_11_RADIO (802.11 plus radiotap header), snapshot length 262144 bytes",
        "16:00:11.5 2437 MHz 11b -30dBm signal BSSID:02:00:00:00:00:47 DA:Broadcast SA:02:00:00:00:00:99 Probe Request (RedDePrueba) [1.0 2.0 Mbit]",
        "16:00:11.5 2437 MHz BSSID:Broadcast Beacon (x) [1.0 Mbit] ESS CH: 6",
        "",
    ] {
        assert!(emisores(FormatoSonda::Tcpdump, l).is_empty(), "{l}");
    }
}

// ----------------------------------------------------------------- registro

fn contacto() -> Contacto {
    Contacto { centro_hz: 98.5e6, ancho_hz: 150e3, pico_db: -20.0, snr_db: 25.0 }
}

#[test]
fn el_registro_guarda_posicion_solo_si_la_hay() {
    let mut reg = Registro::en_memoria().unwrap();
    reg.guardar("fm", 100e3, 100, &[(contacto(), "wfm")], Some((19.4, -99.1))).unwrap();
    assert_eq!(reg.ultima_posicion_de_avistamiento().unwrap(), Some((19.4, -99.1)));
    // Se perdió el fix: el siguiente avistamiento del mismo canal queda sin posición.
    reg.guardar("fm", 100e3, 101, &[(contacto(), "wfm")], None).unwrap();
    assert_eq!(reg.ultima_posicion_de_avistamiento().unwrap(), None);
}

#[test]
fn un_emisor_recuerda_donde_se_oyo_mas_fuerte() {
    let mut reg = Registro::en_memoria().unwrap();
    let red = |db: f64, desc: &str| dogma::turnos::Mensaje {
        identificador: "02:00:00:00:00:01".into(),
        descripcion: desc.into(),
        frecuencia_hz: Some(2437e6),
        potencia_db: Some(db),
    };
    reg.guardar_emisores("wifi", 100, &[red(-80.0, "Red · canal 6 · cifrada")], None, None).unwrap();
    assert_eq!(reg.donde("wifi", "02:00:00:00:00:01").unwrap().1, None, "sin fix no hay posición");
    reg.guardar_emisores("wifi", 101, &[red(-85.0, "Red · canal 6 · cifrada")], None, Some((1.0, 1.0))).unwrap();
    assert_eq!(reg.donde("wifi", "02:00:00:00:00:01").unwrap().1, Some(1.0), "primera posición conocida");
    reg.guardar_emisores("wifi", 102, &[red(-50.0, "Red · canal 11 · cifrada")], None, Some((2.0, 2.0))).unwrap();
    reg.guardar_emisores("wifi", 103, &[red(-70.0, "Red · canal 11 · cifrada")], None, Some((3.0, 3.0))).unwrap();
    let (desc, lat, lon) = reg.donde("wifi", "02:00:00:00:00:01").unwrap();
    assert_eq!((lat, lon), (Some(2.0), Some(2.0)), "se queda donde sonó a -50, no donde se oyó al final");
    assert_eq!(desc, "Red · canal 11 · cifrada", "la descripción sí se pone al día");
    // Perder el fix no borra la posición ya anotada.
    reg.guardar_emisores("wifi", 104, &[red(-40.0, "Red · canal 11 · cifrada")], None, None).unwrap();
    assert_eq!(reg.donde("wifi", "02:00:00:00:00:01").unwrap().1, Some(2.0));
    assert_eq!(reg.emisor("wifi", "02:00:00:00:00:01").unwrap(), (5, Some(-40.0)));
}

fn temporal(nombre: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-sondas-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_file(&d);
    d
}

#[test]
fn una_base_de_antes_de_las_sondas_se_pone_al_dia() {
    let ruta = temporal("vieja.db");
    rusqlite::Connection::open(&ruta)
        .unwrap()
        .execute_batch(
            "CREATE TABLE emisores (id INTEGER PRIMARY KEY, protocolo TEXT NOT NULL, identificador TEXT NOT NULL,
               descripcion TEXT NOT NULL, frecuencia_hz INTEGER, primera_vez INTEGER NOT NULL, ultima_vez INTEGER NOT NULL,
               veces_visto INTEGER NOT NULL, potencia_max_db REAL, UNIQUE (protocolo, identificador));
             INSERT INTO emisores VALUES (1, 'adsb', '4840D6', 'Modo S DF17', 1090000000, 1, 1, 4, NULL);",
        )
        .unwrap();
    for _ in 0..2 {
        // Abrir dos veces: la migración no debe fallar ni repetirse.
        let reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
        assert_eq!(reg.emisor("adsb", "4840D6").unwrap().0, 4, "lo que había se conserva");
        assert_eq!(reg.donde("adsb", "4840D6").unwrap(), ("Modo S DF17".into(), None, None));
        assert!(reg.depurados("ble").unwrap().is_empty(), "y gana la tabla de depurados");
    }
    let _ = std::fs::remove_file(&ruta);
}

fn ble(direccion: &str, clase: &str) -> dogma::turnos::Mensaje {
    dogma::turnos::Mensaje { identificador: direccion.into(), descripcion: format!("Apple, Inc. · {clase}"), frecuencia_hz: None, potencia_db: Some(-70.0) }
}

#[test]
fn las_direcciones_que_rotan_se_depuran_y_quedan_contadas() {
    let dia = 86_400;
    let mut reg = Registro::en_memoria().unwrap();
    // Día 10 al mediodía UTC: cae en el mismo día local en cualquier huso de América.
    let viejo = 10 * dia + 18 * 3600;
    reg.guardar_emisores("ble", viejo, &[ble("4A:00:00:00:00:01", DIR_ROTA), ble("4A:00:00:00:00:02", DIR_ROTA), ble("1A:00:00:00:00:03", DIR_ALEATORIA)], None, Some((19.4, -99.1)))
        .unwrap();
    reg.guardar_emisores("ble", viejo, &[ble("C0:00:00:00:00:04", DIR_FIJA), ble("00:11:22:00:00:05", "dirección pública")], None, None).unwrap();
    // Una red wifi cuyo nombre termina igual que una clase de BLE: no es de este protocolo.
    reg.guardar_emisores("wifi", viejo, &[ble("02:00:00:00:00:06", DIR_ROTA)], None, None).unwrap();
    let reciente = 12 * dia + 18 * 3600;
    reg.guardar_emisores("ble", reciente, &[ble("4A:00:00:00:00:07", DIR_ROTA)], None, None).unwrap();
    // Una que rota pero se volvió a ver hace poco se queda.
    reg.guardar_emisores("ble", reciente, &[ble("4A:00:00:00:00:02", DIR_ROTA)], None, None).unwrap();

    let limite = reciente - dia;
    assert_eq!(reg.depurar_emisores("ble", &DIRECCIONES_QUE_ROTAN, limite).unwrap(), 2);
    assert!(reg.emisor("ble", "4A:00:00:00:00:01").is_err() && reg.emisor("ble", "1A:00:00:00:00:03").is_err(), "las viejas que rotan se fueron");
    for (protocolo, queda) in [("ble", "4A:00:00:00:00:02"), ("ble", "C0:00:00:00:00:04"), ("ble", "00:11:22:00:00:05"), ("ble", "4A:00:00:00:00:07"), ("wifi", "02:00:00:00:00:06")] {
        assert!(reg.emisor(protocolo, queda).is_ok(), "{queda} debía quedarse");
    }
    let contados = reg.depurados("ble").unwrap();
    assert_eq!(contados.len(), 1, "{contados:?}");
    assert_eq!(contados[0].1, 2);
    assert!(contados[0].0.starts_with("1970-01-1"), "{contados:?}");
    assert!(reg.depurados("wifi").unwrap().is_empty());

    // Repetirla no borra ni cuenta de más.
    assert_eq!(reg.depurar_emisores("ble", &DIRECCIONES_QUE_ROTAN, limite).unwrap(), 0);
    assert_eq!(reg.depurados("ble").unwrap(), contados);
    // Otra tanda del mismo día se suma a la misma fila.
    reg.guardar_emisores("ble", viejo + 60, &[ble("4A:00:00:00:00:08", DIR_ROTA)], None, None).unwrap();
    assert_eq!(reg.depurar_emisores("ble", &DIRECCIONES_QUE_ROTAN, limite).unwrap(), 1);
    assert_eq!(reg.depurados("ble").unwrap()[0].1, 3);
    // Con el reloj atrasado nada es viejo: no se borra nada.
    assert_eq!(reg.depurar_emisores("ble", &DIRECCIONES_QUE_ROTAN, 0).unwrap(), 0);
}

#[test]
fn la_sonda_depura_sola_y_solo_si_se_le_pide() {
    let marca = format!("dogma-depura-{}", std::process::id());
    let guion = format!("exec 3<&0; cat <&3 >/dev/null; exit 0 # {marca}");
    let hace_dos_dias = dogma::registro::ahora() - 2 * 86_400;
    let sembrar = || {
        let mut reg = Registro::en_memoria().unwrap();
        reg.guardar_emisores("ble", hace_dos_dias, &[ble("4A:00:00:00:00:01", DIR_ROTA), ble("C0:00:00:00:00:04", DIR_FIJA)], None, None).unwrap();
        reg.guardar_emisores("ble", dogma::registro::ahora() - 3600, &[ble("4A:00:00:00:00:07", DIR_ROTA)], None, None).unwrap();
        Arc::new(Mutex::new(reg))
    };
    let quedan = |reg: &Arc<Mutex<Registro>>| ["4A:00:00:00:00:01", "C0:00:00:00:00:04", "4A:00:00:00:00:07"].map(|d| reg.lock().unwrap().emisor("ble", d).is_ok());

    let reg = sembrar();
    let s = lanzar(&[Sonda { caduca_rotativas_h: Some(24.0), ..sonda("ble", FormatoSonda::Btmon, guion.clone()) }], Some(reg.clone()), rapido());
    assert!(espera(3.0, || quedan(&reg) == [false, true, true]), "{:?}", quedan(&reg));
    assert_eq!(reg.lock().unwrap().depurados("ble").unwrap().iter().map(|d| d.1).sum::<i64>(), 1);
    s.detener();

    // Sin la clave, y con 0, la sonda no borra nada.
    for caduca in [None, Some(0.0)] {
        let reg = sembrar();
        let s = lanzar(&[Sonda { caduca_rotativas_h: caduca, ..sonda("ble", FormatoSonda::Btmon, guion.clone()) }], Some(reg.clone()), rapido());
        assert!(espera(3.0, || s.cuenta("ble").unwrap().corriendo));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(quedan(&reg), [true, true, true], "{caduca:?}");
        s.detener();
    }
    assert!(espera(2.0, || vivos(&marca).is_empty()), "quedaron procesos: {}", vivos(&marca));
}

// ------------------------------------------------------------------ proceso

fn sonda(nombre: &str, formato: FormatoSonda, comando: String) -> Sonda {
    Sonda { nombre: nombre.into(), titulo: String::new(), protocolo: nombre.into(), formato, comando, activo: true, caduca_rotativas_h: None }
}

fn rapido() -> Ritmo {
    Ritmo { volcado: Duration::from_millis(100), reintento: Duration::from_millis(200), recorrido: Duration::ZERO, depuracion: Duration::from_millis(150) }
}

fn espera(tope_s: f64, mut listo: impl FnMut() -> bool) -> bool {
    let hasta = Instant::now() + Duration::from_secs_f64(tope_s);
    while Instant::now() < hasta {
        if listo() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    listo()
}

fn vivos(marca: &str) -> String {
    let o = std::process::Command::new("pgrep").args(["-f", marca]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn las_sondas_registran_y_se_apagan_al_cerrarles_la_entrada() {
    let marca = format!("dogma-sonda-{}", std::process::id());
    let dir = temporal("guiones");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gps.txt"), format!("{RMC}\n{GGA}\n")).unwrap();
    std::fs::write(dir.join("wifi.txt"), format!("{BALIZA}\n{}\n{BALIZA}\n", BALIZA.replace("00:00:47", "00:00:48"))).unwrap();
    std::fs::write(dir.join("ble.txt"), BTMON).unwrap();
    // Cada guion falso repite su archivo como lo haría el radio y solo termina cuando se le cierra la entrada,
    // igual que los de verdad. Ignora TERM para comprobar que basta con cerrar la tubería.
    let guion = |archivo: &str| {
        format!(
            "exec 3<&0; (while :; do cat {}/{archivo}; sleep 0.1; done) & H=$!; trap '' TERM; cat <&3 >/dev/null; kill $H; exit 0 # {marca}",
            dir.display()
        )
    };
    let reg = Arc::new(Mutex::new(Registro::en_memoria().unwrap()));
    let s = lanzar(
        &[
            sonda("gps", FormatoSonda::Nmea, guion("gps.txt")),
            sonda("wifi", FormatoSonda::Tcpdump, guion("wifi.txt")),
            sonda("ble", FormatoSonda::Btmon, guion("ble.txt")),
            Sonda { activo: false, ..sonda("apagada", FormatoSonda::Nmea, "exit 3".into()) },
        ],
        Some(reg.clone()),
        rapido(),
    );
    assert!(s.hay());
    assert!(s.cuenta("apagada").is_none(), "una sonda inactiva no se lanza");
    let listo = espera(5.0, || {
        s.cuenta("wifi").unwrap().nuevos == 2 && s.cuenta("ble").unwrap().nuevos == 3 && reg.lock().unwrap().total_posiciones().unwrap() >= 1
    });
    assert!(listo, "wifi {:?}  ble {:?}", s.cuenta("wifi"), s.cuenta("ble"));
    assert_eq!(s.cuenta("wifi").unwrap().distintos, 2);
    assert!(s.cuenta("wifi").unwrap().corriendo);
    let (lat, lon) = s.posicion.vigente().expect("el GPS falso da fix");
    assert!((lat - 48.1173).abs() < 1e-4 && (lon - 11.5167).abs() < 1e-3);
    let resumen = s.resumen();
    assert!(resumen.contains("gps: 48.117") && resumen.contains("wifi: 2 emisores (2 nuevos)") && resumen.contains("ble: 3 emisores"), "{resumen}");
    // Las redes quedaron con la posición del momento.
    assert!(espera(3.0, || reg.lock().unwrap().donde("wifi", "02:00:00:00:00:48").unwrap().1.is_some()));
    assert!(reg.lock().unwrap().emisor("wifi", "02:00:00:00:00:47").unwrap().0 >= 1);

    let t0 = Instant::now();
    let final_ = s.detener();
    assert!(final_.contains("wifi: 2 emisores (2 nuevos)") && !final_.contains("caída"), "{final_}");
    assert!(t0.elapsed().as_secs_f64() < 3.0, "detener tardó {:.1} s", t0.elapsed().as_secs_f64());
    assert!(espera(2.0, || vivos(&marca).is_empty()), "quedaron procesos: {}", vivos(&marca));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn una_sonda_que_falla_se_reintenta_sin_tumbar_nada() {
    // Deja una marca por cada arranque y falla como fallaría sudo -n o un radio ausente.
    let marcas = temporal("arranques");
    let cmd = format!("echo x >> {}; echo 'wifi: no existe la interfaz wlan9' >&2; exit 2", marcas.display());
    let s = lanzar(
        &[sonda("wifi", FormatoSonda::Tcpdump, cmd), sonda("fantasma", FormatoSonda::Btmon, "sonda-que-no-existe".into())],
        None,
        rapido(),
    );
    let arranques = || std::fs::read_to_string(&marcas).map(|t| t.lines().count()).unwrap_or(0);
    assert!(espera(5.0, || arranques() >= 3), "solo arrancó {} veces", arranques());
    let c = s.cuenta("wifi").unwrap();
    assert!(c.caidas >= 2 && c.nuevos == 0, "{c:?}");
    assert!(espera(2.0, || s.cuenta("fantasma").unwrap().caidas >= 1));
    assert!(s.resumen().contains("fantasma: caída"), "{}", s.resumen());
    assert_eq!(s.posicion.vigente(), None);
    let t0 = Instant::now();
    s.detener();
    assert!(t0.elapsed().as_secs_f64() < 2.0, "detener no debe esperar el reintento");
    let _ = std::fs::remove_file(&marcas);
}

#[test]
fn sin_registro_las_sondas_corren_pero_no_guardan() {
    let dir = temporal("solo-lectura");
    std::fs::write(&dir, format!("{BALIZA}\n")).unwrap();
    let s = lanzar(&[sonda("wifi", FormatoSonda::Tcpdump, format!("cat {}; cat >/dev/null", dir.display()))], None, rapido());
    assert!(espera(3.0, || s.cuenta("wifi").unwrap().distintos == 1));
    assert_eq!(s.cuenta("wifi").unwrap().nuevos, 0);
    s.detener();
    let _ = std::fs::remove_file(&dir);
}

// ------------------------------------------------------------ configuración

#[test]
fn bandas_toml_del_repo_declara_las_tres_sondas() {
    let cfg = Config::leer(std::path::Path::new("bandas.toml")).unwrap();
    let nombres: Vec<_> = cfg.sondas.iter().map(|s| (s.nombre.as_str(), s.formato, s.activo)).collect();
    assert_eq!(nombres, vec![("gps", FormatoSonda::Nmea, true), ("ble", FormatoSonda::Btmon, true), ("wifi", FormatoSonda::Tcpdump, true)]);
    // Lo que necesita root se pide con sudo -n: si hiciera falta contraseña falla en el acto, no se queda esperando.
    for s in &cfg.sondas {
        assert!(!s.comando.contains("sudo") || s.comando.starts_with("sudo -n "), "{}", s.comando);
        let guion = s.comando.split_whitespace().find(|p| p.ends_with(".sh")).unwrap();
        assert!(std::path::Path::new(guion).exists(), "falta {guion}");
    }
    // Solo ble depura: sus direcciones rotan. Las redes wifi y el GPS no.
    assert_eq!(cfg.sondas.iter().map(|s| s.caduca_rotativas_h).collect::<Vec<_>>(), vec![None, Some(24.0), None]);
    let repetida = "[[plan]]\nnombre='a'\ninicio_mhz=1\nfin_mhz=2\npaso_khz=1\nresolucion_khz=1\n\
                    [[sonda]]\nnombre='x'\nprotocolo='x'\nformato='nmea'\ncomando='a'\n[[sonda]]\nnombre='x'\nprotocolo='x'\nformato='nmea'\ncomando='a'\n";
    assert!(format!("{:#}", Config::de_texto(repetida).unwrap_err()).contains("repetida"));
    assert!(Config::de_texto(&repetida.replace("formato='nmea'", "formato='kismet'")).is_err());
    let una = repetida.rsplit_once("[[sonda]]").unwrap().0;
    assert!(Config::de_texto(&format!("{una}caduca_rotativas_h = 12\n")).is_ok());
    assert!(format!("{:#}", Config::de_texto(&format!("{una}caduca_rotativas_h = -1\n")).unwrap_err()).contains("caduca_rotativas_h"));
}

/// Si el motor sale por un error y el vigía lo vuelve a lanzar, las sondas de la corrida anterior
/// se apagan al soltarlas: no se quedan con el radio (2026-12-01, el GPS «caído» que sí hablaba).
#[test]
fn soltar_las_sondas_las_apaga_y_la_siguiente_corrida_toma_el_radio() {
    let marca = format!("dogma-suelta-{}", std::process::id());
    let dir = temporal("suelta");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gps.txt"), format!("{RMC}\n{GGA}\n")).unwrap();
    // Como el gps.sh de verdad: un candado sobre el radio (aquí un directorio: la Mac no trae flock); la segunda que
    // llegue con el candado tomado sale con 2.
    let guion = format!(
        "mkdir {d}/radio.lock 2>/dev/null || exit 2; exec 3<&0; (while :; do cat {d}/gps.txt; sleep 0.1; done) & H=$!; cat <&3 >/dev/null; kill $H; rmdir {d}/radio.lock; exit 0 # {marca}",
        d = dir.display()
    );
    let primera = lanzar(&[sonda("gps", FormatoSonda::Nmea, guion.clone())], None, rapido());
    assert!(espera(5.0, || primera.posicion.vigente().is_some()), "la primera corrida no dio fix");
    drop(primera);
    assert!(espera(2.0, || vivos(&marca).is_empty()), "al soltarla quedaron procesos: {}", vivos(&marca));
    let segunda = lanzar(&[sonda("gps", FormatoSonda::Nmea, guion)], None, rapido());
    assert!(espera(5.0, || segunda.posicion.vigente().is_some()), "la segunda no tomó el radio: {}", segunda.resumen());
    assert_eq!(segunda.cuenta("gps").unwrap().caidas, 0, "{}", segunda.resumen());
    drop(segunda);
    let _ = std::fs::remove_dir_all(&dir);
}
