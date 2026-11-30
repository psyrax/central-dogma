//! Pruebas de la recuperación del receptor, sin hardware: un motor que falla a voluntad, un bus
//! USB falso, un reloj que no espera de verdad y un sysfs de mentira en una carpeta temporal.

use anyhow::{anyhow, Result};
use dogma::bandas::Config;
use dogma::fuente::FuenteIq;
use dogma::recuperar::{
    Ajustes, BusSysfs, BusUsb, Dispositivo, EstadoRadio, FalloReinicio, IdUsb, Novedad, Peldano, Presencia, Reloj, Sintoma, Vigia, Vigilada,
};
use dogma::registro::Registro;
use num_complex::Complex32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TIMEOUT: &str = "SIN RADIO: error leyendo del receptor (Timeout). ¿Se desconectó?";
const NO_ABRE: &str = "SIN RADIO: no se pudo abrir «driver=rtlsdr» (no match).\n  · ¿Está conectado? Revisa con: lsusb | grep -i rtl\n  · Si otro programa lo tiene, ciérralo";

fn seg(s: u64) -> Duration {
    Duration::from_secs(s)
}

// ------------------------------------------------------------------ dobles

/// Reloj que avanza solo al «dormir» y anota cada espera. Pasado `limite`, pide cerrar.
struct RelojFalso {
    t: Mutex<Duration>,
    dormidas: Mutex<Vec<Duration>>,
    limite: Duration,
}

struct Tiempo(Arc<RelojFalso>);

impl Reloj for Tiempo {
    fn ahora(&self) -> Duration {
        *self.0.t.lock().unwrap()
    }
    fn dormir(&self, d: Duration) -> bool {
        let mut t = self.0.t.lock().unwrap();
        *t += d;
        self.0.dormidas.lock().unwrap().push(d);
        *t < self.0.limite
    }
}

#[derive(Default)]
struct BusFalso {
    /// `None` = no se puede mirar el bus.
    presente: Mutex<Option<bool>>,
    /// Búsquedas que faltan para que el aparato reaparezca (0 = no cambia solo).
    reaparece_en: Mutex<u32>,
    reinicios: Mutex<u32>,
    /// Lo que contesta el reinicio. `None` = sale bien.
    fallo: Mutex<Option<FalloReinicio>>,
    /// Tras un reinicio logrado el aparato se va del bus.
    se_va_al_reiniciar: Mutex<bool>,
}

struct Bus(Arc<BusFalso>);

fn aparato() -> Dispositivo {
    Dispositivo { puerto: "3-1".into(), bus: 3, numero: 5 }
}

impl BusUsb for Bus {
    fn buscar(&self, _: IdUsb) -> Presencia {
        let mut falta = self.0.reaparece_en.lock().unwrap();
        if *falta > 0 {
            *falta -= 1;
            if *falta == 0 {
                *self.0.presente.lock().unwrap() = Some(true);
            }
        }
        match *self.0.presente.lock().unwrap() {
            Some(true) => Presencia::Presente(vec![aparato()]),
            Some(false) => Presencia::Ausente,
            None => Presencia::NoSeSabe("sin sysfs".into()),
        }
    }
    fn reiniciar(&self, d: &Dispositivo) -> Result<(), FalloReinicio> {
        assert_eq!(d, &aparato());
        *self.0.reinicios.lock().unwrap() += 1;
        if let Some(f) = self.0.fallo.lock().unwrap().clone() {
            return Err(f);
        }
        if *self.0.se_va_al_reiniciar.lock().unwrap() {
            *self.0.presente.lock().unwrap() = Some(false);
        }
        Ok(())
    }
}

type Bitacora = Arc<Mutex<Vec<(EstadoRadio, Novedad)>>>;

struct Banco {
    vigia: Arc<Vigia>,
    reloj: Arc<RelojFalso>,
    bus: Arc<BusFalso>,
    bitacora: Bitacora,
}

impl Banco {
    fn armar(en_bus: Option<bool>, limite: Duration, con_radio: bool, ajenos_fatales: bool) -> Banco {
        let reloj = Arc::new(RelojFalso { t: Mutex::new(Duration::ZERO), dormidas: Mutex::new(vec![]), limite });
        let bus = Arc::new(BusFalso { presente: Mutex::new(en_bus), ..Default::default() });
        let bitacora: Bitacora = Default::default();
        let copia = bitacora.clone();
        let mut vigia = Vigia::nuevo(Ajustes::default(), Box::new(Tiempo(reloj.clone())), move |e, n| copia.lock().unwrap().push((e.clone(), n.clone())))
            .ajenos_fatales(ajenos_fatales);
        if con_radio {
            vigia = vigia.con_radio(Some(IdUsb::de_texto("0bda:2838").unwrap()), Box::new(Bus(bus.clone())));
        }
        Banco { vigia: Arc::new(vigia), reloj, bus, bitacora }
    }

    fn nuevo(en_bus: Option<bool>) -> Banco {
        Banco::armar(en_bus, seg(24 * 3600), true, false)
    }

    fn dormidas(&self) -> Vec<f64> {
        self.reloj.dormidas.lock().unwrap().iter().map(|d| d.as_secs_f64()).collect()
    }

    fn reinicios(&self) -> u32 {
        *self.bus.reinicios.lock().unwrap()
    }

    fn novedades(&self) -> Vec<Novedad> {
        self.bitacora.lock().unwrap().iter().map(|(_, n)| n.clone()).collect()
    }

    /// Los peldaños por los que pasó, sin repetir seguidos.
    fn peldanos(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self.bitacora.lock().unwrap().iter().filter(|(e, _)| e.caido).filter_map(|(e, _)| e.peldano.map(|p| p.numero())).collect();
        v.dedup();
        v
    }

    /// El estado más reciente que cumple la condición.
    fn ultimo(&self, cual: impl Fn(&EstadoRadio) -> bool) -> EstadoRadio {
        self.bitacora.lock().unwrap().iter().rev().map(|(e, _)| e.clone()).find(|e| cual(e)).expect("ningún estado cumple")
    }
}

// ---------------------------------------------------------------- escalera

#[test]
fn un_cuelgue_con_el_aparato_en_el_bus_sube_a_reinicio_usb_y_vuelve() {
    // Lo medido el 2026-11-29: sigue en el bus, no entrega muestras, reabrir no basta y el
    // reinicio USB lo revive.
    let b = Banco::nuevo(Some(true));
    let mut corridas = 0;
    b.vigia.actividad("barría el plan fm");
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        if b.reinicios() == 0 {
            return Err(anyhow!(TIMEOUT));
        }
        b.vigia.sano();
        Ok(())
    });
    assert!(r.is_ok());
    assert_eq!(corridas, 3, "falla, reabre y falla, reinicia y vuelve");
    assert_eq!(b.reinicios(), 1);
    // 10 s y reabrir; al fallar, reinicio USB sin más espera, medio segundo para verlo de nuevo
    // en el bus y 2 s de respiro.
    assert_eq!(b.dormidas(), vec![10.0, 0.5, 2.0]);
    assert_eq!(b.peldanos(), vec![1, 2]);
    let n = b.novedades();
    assert_eq!(n.first(), Some(&Novedad::Cayo));
    assert!(n.contains(&Novedad::Volvio(12.5)), "{n:?}");
    let e = b.vigia.estado();
    assert!(!e.caido && e.peldano.is_none());
    assert_eq!((e.caidas, e.recuperaciones, e.fallos, e.ultima_duracion_s), (1, 1, 0, Some(12.5)));
    assert_eq!(e.antes, "barría el plan fm");
    // Lo que quedó anotado al volver: qué síntoma fue y qué se intentó.
    let (al_volver, _) = b.bitacora.lock().unwrap().iter().find(|(_, n)| matches!(n, Novedad::Volvio(_))).cloned().unwrap();
    assert_eq!(al_volver.sintoma, Some(Sintoma::SinMuestras));
    assert_eq!(al_volver.intentado(), "reabrir ×1, reinicio USB ×1 (1 logrados)");
}

#[test]
fn las_esperas_crecen_hasta_el_tope_y_los_reinicios_usb_tienen_cupo_por_hora() {
    // El reinicio sale bien pero no cura nada: el motor nunca vuelve. Se corta a los 50 minutos.
    let b = Banco::armar(Some(true), seg(50 * 60), true, false);
    let r = b.vigia.vigilar(|| Err(anyhow!(TIMEOUT)));
    assert!(r.is_ok(), "pedir cerrar no es un error");
    let largas: Vec<f64> = b.dormidas().into_iter().filter(|d| *d >= 10.0).collect();
    // 10 → (reinicio inmediato) → 20 → 40 → 80 → 120 → 120…: nunca más de 120 s ni menos de 10.
    assert_eq!(&largas[..7], &[10.0, 20.0, 40.0, 80.0, 120.0, 120.0, 120.0]);
    assert!(largas.iter().all(|d| *d <= 120.0));
    assert_eq!(b.reinicios(), 6, "el cupo es de 6 por hora");
    // Agotado el cupo vuelve al peldaño 1 y pide lo único que queda.
    let e = b.vigia.estado();
    assert_eq!(e.peldano, Some(Peldano::Reabrir));
    assert_eq!((e.reinicios_hora, e.tope_reinicios_hora), (6, 6));
    assert!(e.instruccion.contains("Tope de 6 reinicios USB por hora") && e.instruccion.contains("DESCONÉCTALO Y VUELVE A CONECTARLO"), "{}", e.instruccion);
    // Ni un solo tramo sin esperar: entre dos corridas del motor siempre hubo al menos medio segundo.
    assert!(b.dormidas().iter().all(|d| *d >= 0.5));
}

#[test]
fn pasada_la_hora_el_cupo_de_reinicios_se_renueva() {
    let b = Banco::armar(Some(true), seg(2 * 3600), true, false);
    let _ = b.vigia.vigilar(|| Err(anyhow!(TIMEOUT)));
    let n = b.reinicios();
    assert!(n > 6 && n <= 12, "en dos horas caben entre 7 y 12 reinicios, hubo {n}");
}

#[test]
fn fuera_del_bus_pide_reconectarlo_y_lo_retoma_al_reaparecer() {
    let b = Banco::nuevo(Some(false));
    // A la quinta mirada alguien ya lo reconectó.
    *b.bus.reaparece_en.lock().unwrap() = 5;
    let mut corridas = 0;
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        if corridas == 1 {
            return Err(anyhow!(NO_ABRE));
        }
        b.vigia.sano();
        Ok(())
    });
    assert!(r.is_ok());
    assert_eq!(b.reinicios(), 0, "no hay a quién reiniciar");
    // Cuatro miradas al bus cada 2 s, y al verlo, 2 s de respiro antes de abrir.
    assert_eq!(b.dormidas(), vec![2.0, 2.0, 2.0, 2.0, 2.0]);
    assert_eq!(b.peldanos(), vec![1, 3, 1]);
    let fuera = b.ultimo(|e| e.peldano == Some(Peldano::FueraDelBus));
    assert_eq!(fuera.en_bus, Some(false));
    assert!(fuera.instruccion.starts_with("DESCONÉCTALO Y VUELVE A CONECTARLO"), "{}", fuera.instruccion);
    let cartel = fuera.cartel();
    assert!(cartel.starts_with("SIN RADIO: el receptor ya no está en el bus USB\nPELDAÑO 3 DE 3"), "{cartel}");
    assert!(cartel.contains("0bda:2838") && cartel.contains("usb_id"), "{cartel}");
    assert!(!cartel.contains("lsusb"), "la lista genérica sobra cuando ya se sabe que no está: {cartel}");
    assert_eq!(fuera.intentado(), "reabrir ×0, esperar a que lo reconecten");
    assert!(b.novedades().contains(&Novedad::Volvio(10.0)));
}

#[test]
fn si_tras_el_reinicio_no_vuelve_a_enumerarse_cae_al_peldano_tres() {
    let b = Banco::armar(Some(true), seg(120), true, false);
    *b.bus.se_va_al_reiniciar.lock().unwrap() = true;
    let _ = b.vigia.vigilar(|| Err(anyhow!(TIMEOUT)));
    assert_eq!(b.reinicios(), 1);
    assert_eq!(b.peldanos(), vec![1, 2, 3]);
    let e = b.vigia.estado();
    assert_eq!(e.peldano, Some(Peldano::FueraDelBus));
    assert!(e.nota.contains("no volvió a enumerarse"), "{}", e.nota);
    assert_eq!(e.intentado(), "reabrir ×1, reinicio USB ×1 (1 logrados), esperar a que lo reconecten");
}

#[test]
fn sin_permiso_sobre_el_nodo_lo_dice_y_sigue_reabriendo() {
    let b = Banco::nuevo(Some(true));
    *b.bus.fallo.lock().unwrap() = Some(FalloReinicio::SinPermiso("/dev/bus/usb/003/005".into()));
    let mut corridas = 0;
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        if corridas <= 4 {
            return Err(anyhow!(TIMEOUT));
        }
        b.vigia.sano();
        Ok(())
    });
    assert!(r.is_ok());
    assert_eq!(b.reinicios(), 1, "sin permiso no se insiste con el reinicio");
    assert_eq!(b.dormidas(), vec![10.0, 20.0, 40.0, 80.0]);
    let e = b.ultimo(|e| e.caido);
    assert_eq!(e.peldano, Some(Peldano::Reabrir));
    assert!(e.nota.contains("Sin permiso de escritura sobre /dev/bus/usb/003/005") && e.nota.contains("sudo usbreset 0bda:2838"), "{}", e.nota);
    assert!(e.cartel().contains("Sin permiso"), "{}", e.cartel());
    assert_eq!(e.reinicios, (1, 0));
}

#[test]
fn un_reinicio_que_falla_cuenta_para_el_cupo() {
    let b = Banco::armar(Some(true), seg(50 * 60), true, false);
    *b.bus.fallo.lock().unwrap() = Some(FalloReinicio::Otro("EIO".into()));
    let _ = b.vigia.vigilar(|| Err(anyhow!(TIMEOUT)));
    assert_eq!(b.reinicios(), 6);
    assert!(b.dormidas().iter().all(|d| *d >= 10.0), "tras un reinicio fallido siempre se espera: {:?}", b.dormidas());
}

#[test]
fn sin_poder_mirar_el_bus_solo_queda_reabrir() {
    let b = Banco::armar(None, seg(400), true, false);
    let _ = b.vigia.vigilar(|| Err(anyhow!(NO_ABRE)));
    assert_eq!(b.reinicios(), 0);
    assert_eq!(b.peldanos(), vec![1]);
    assert_eq!(&b.dormidas()[..4], &[10.0, 20.0, 40.0, 80.0]);
    let e = b.vigia.estado();
    assert_eq!(e.en_bus, None);
    // Sin bus a la vista, la lista genérica del error es lo mejor que hay.
    assert!(e.cartel().contains("lsusb"), "{}", e.cartel());
}

#[test]
fn un_fallo_que_no_es_del_receptor_no_toca_el_usb() {
    let b = Banco::armar(Some(true), seg(100), true, false);
    let _ = b.vigia.vigilar(|| Err(anyhow!("no se pudo abrir la base dogma.db")));
    assert_eq!(b.reinicios(), 0);
    assert_eq!(b.vigia.estado().caidas, 0);
    assert_eq!(&b.dormidas()[..3], &[10.0, 20.0, 40.0]);
    assert!(b.novedades().iter().all(|n| matches!(n, Novedad::FalloAjeno(..))));

    // Sin pantalla ese fallo termina el programa con su error.
    let b = Banco::armar(Some(true), seg(100), true, true);
    let r = b.vigia.vigilar(|| Err(anyhow!("no existe el plan «x»")));
    assert_eq!(format!("{:#}", r.unwrap_err()), "no existe el plan «x»");
    assert!(b.dormidas().is_empty());
}

#[test]
fn con_fuente_sintetica_o_captura_nada_de_esto_aplica() {
    let b = Banco::armar(Some(true), seg(35), false, false);
    // Aunque el texto parezca del radio: no hay receptor que vigilar.
    let _ = b.vigia.vigilar(|| Err(anyhow!(TIMEOUT)));
    assert_eq!(b.reinicios(), 0);
    let e = b.vigia.estado();
    assert!(!e.aplica && !e.caido && e.caidas == 0);
    assert_eq!(b.dormidas(), vec![10.0, 10.0, 10.0, 10.0], "el reintento fijo de siempre");
}

#[test]
fn al_volver_la_escalera_empieza_de_nuevo_en_diez_segundos() {
    let b = Banco::nuevo(Some(true));
    let mut corridas = 0;
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        match corridas {
            // Primera caída: dos fallos y vuelve con el reinicio.
            1 | 2 => Err(anyhow!(TIMEOUT)),
            // Barre un rato y se vuelve a caer.
            3 => {
                b.vigia.sano();
                Err(anyhow!(TIMEOUT))
            }
            _ => {
                b.vigia.sano();
                Ok(())
            }
        }
    });
    assert!(r.is_ok());
    // La segunda caída vuelve a esperar 10 s y a probar primero reabrir, sin reinicio.
    assert_eq!(b.dormidas(), vec![10.0, 0.5, 2.0, 10.0]);
    assert_eq!(b.reinicios(), 1);
    let e = b.vigia.estado();
    assert_eq!((e.caidas, e.recuperaciones), (2, 2));
}

// ------------------------------------------------------------------ turnos

#[test]
fn un_turno_que_deja_caido_el_receptor_dos_veces_seguidas_se_suspende() {
    let b = Banco::nuevo(Some(true));
    let como = "turno sensores-915: se cerró solo con código 1 a los 3.7 s · Async read stalled, exiting!";
    let mut corridas = 0;
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        match corridas {
            // El motor barre, corre el turno y al reabrir el receptor ya no responde.
            1 | 3 => {
                b.vigia.sano();
                b.vigia.turno_termino("sensores-915", como);
                Err(anyhow!(TIMEOUT))
            }
            2 => Err(anyhow!(TIMEOUT)),
            _ => {
                b.vigia.sano();
                Ok(())
            }
        }
    });
    assert!(r.is_ok());
    assert!(b.vigia.suspendido("sensores-915"));
    assert!(!b.vigia.suspendido("adsb"));
    assert_eq!(b.novedades().iter().filter(|n| **n == Novedad::Suspendido("sensores-915".into())).count(), 1);
    let e = b.vigia.estado();
    assert_eq!(e.suspendidos, vec!["sensores-915".to_string()]);
    assert_eq!(e.antes, como, "lo que hacía justo antes queda con la caída");
}

#[test]
fn un_turno_que_corre_bien_entre_dos_caidas_no_se_suspende() {
    let b = Banco::nuevo(Some(true));
    let mut corridas = 0;
    let _ = b.vigia.vigilar(|| {
        corridas += 1;
        match corridas {
            1 | 4 => {
                b.vigia.turno_termino("aprs", "turno aprs: cumplió su tiempo a los 20.0 s");
                Err(anyhow!(TIMEOUT))
            }
            2 => Err(anyhow!(TIMEOUT)),
            // Aquí el turno corre y el receptor vuelve a entregar muestras: queda limpio.
            3 => {
                b.vigia.sano();
                b.vigia.turno_termino("aprs", "turno aprs: cumplió su tiempo a los 20.0 s");
                b.vigia.sano();
                Err(anyhow!("otro fallo cualquiera"))
            }
            5 => Err(anyhow!(TIMEOUT)),
            _ => {
                b.vigia.sano();
                Ok(())
            }
        }
    });
    assert!(!b.vigia.suspendido("aprs"), "dos caídas, pero no seguidas");
    assert_eq!(b.vigia.estado().caidas, 2);
}

// ----------------------------------------------------------- fuente vigilada

/// Fuente que entrega ceros hasta que se le acaba la cuerda.
struct Cuerda {
    lecturas: u32,
}

impl FuenteIq for Cuerda {
    fn nombre(&self) -> String {
        "cuerda".into()
    }
    fn tasa(&self) -> f64 {
        1000.0
    }
    fn sintonizar(&mut self, _: f64) -> Result<()> {
        Ok(())
    }
    fn leer(&mut self, _: &mut [Complex32]) -> Result<()> {
        if self.lecturas == 0 {
            return Err(anyhow!(TIMEOUT));
        }
        self.lecturas -= 1;
        Ok(())
    }
}

#[test]
fn el_receptor_se_da_por_sano_solo_cuando_entrega_muestras() {
    let b = Banco::nuevo(Some(true));
    let mut corridas = 0;
    let r = b.vigia.vigilar(|| {
        corridas += 1;
        // La primera vez abre pero se cuelga a las 200 muestras: no alcanza a contar como sano.
        let mut f = Vigilada::nueva(Box::new(Cuerda { lecturas: if corridas == 1 { 2 } else { 100 } }), b.vigia.clone());
        assert_eq!((f.nombre(), f.tasa()), ("cuerda".to_string(), 1000.0));
        let mut buf = vec![Complex32::default(); 100];
        for _ in 0..10 {
            f.leer(&mut buf)?;
        }
        Ok(())
    });
    assert!(r.is_ok());
    assert_eq!(corridas, 2);
    let n = b.novedades();
    assert_eq!(n.iter().filter(|n| matches!(n, Novedad::Volvio(_))).count(), 1, "{n:?}");
    assert!(!b.vigia.estado().caido);
}

// -------------------------------------------------------------------- sysfs

struct Carpeta(PathBuf);

impl Carpeta {
    fn nueva(nombre: &str) -> Carpeta {
        let ruta = std::env::temp_dir().join(format!("dogma-usb-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ruta);
        std::fs::create_dir_all(&ruta).unwrap();
        Carpeta(ruta)
    }
    fn aparato(&self, puerto: &str, vendedor: &str, producto: &str, bus: u16, numero: u16) {
        let c = self.0.join("sys").join(puerto);
        std::fs::create_dir_all(&c).unwrap();
        // Como en sysfs: cada valor con su salto de línea.
        for (archivo, valor) in [("idVendor", vendedor.to_string()), ("idProduct", producto.to_string()), ("busnum", bus.to_string()), ("devnum", numero.to_string())] {
            std::fs::write(c.join(archivo), format!("{valor}\n")).unwrap();
        }
    }
    fn bus(&self) -> BusSysfs {
        BusSysfs { sys: self.0.join("sys"), dev: self.0.join("dev") }
    }
}

impl Drop for Carpeta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn el_receptor_se_busca_en_sysfs_por_su_id() {
    let c = Carpeta::nueva("buscar");
    let id = IdUsb::de_texto("0bda:2838").unwrap();
    // Un bus sin el receptor: el concentrador raíz, un teclado y una interfaz (sin idVendor).
    c.aparato("usb3", "1d6b", "0002", 3, 1);
    c.aparato("3-2", "2e8a", "0010", 3, 2);
    std::fs::create_dir_all(c.0.join("sys/3-2:1.0")).unwrap();
    assert_eq!(c.bus().buscar(id), Presencia::Ausente);

    c.aparato("3-1", "0bda", "2838", 3, 5);
    std::fs::create_dir_all(c.0.join("sys/3-1:1.0")).unwrap();
    let hallado = Dispositivo { puerto: "3-1".into(), bus: 3, numero: 5 };
    assert_eq!(c.bus().buscar(id), Presencia::Presente(vec![hallado.clone()]));
    assert_eq!(hallado.nodo(&c.bus().dev), c.0.join("dev/003/005"));
    // El id se compara como número: mayúsculas en el archivo de configuración no importan.
    assert_eq!(c.bus().buscar(IdUsb::de_texto("0BDA:2838").unwrap()), Presencia::Presente(vec![hallado]));

    // Dos receptores iguales: van los dos, en orden de puerto.
    c.aparato("1-1.4", "0bda", "2838", 1, 9);
    let Presencia::Presente(varios) = c.bus().buscar(id) else { panic!("deberían estar") };
    assert_eq!(varios.iter().map(|d| d.puerto.as_str()).collect::<Vec<_>>(), vec!["1-1.4", "3-1"]);

    // Sin sysfs (otro sistema) no se inventa una ausencia.
    let sin = BusSysfs { sys: c.0.join("no-existe"), dev: c.0.join("dev") };
    assert!(matches!(sin.buscar(id), Presencia::NoSeSabe(_)));
}

#[test]
fn el_reinicio_distingue_nodo_ausente_sin_permiso_y_sistema_sin_usbfs() {
    use std::os::unix::fs::PermissionsExt;
    let c = Carpeta::nueva("reiniciar");
    let d = Dispositivo { puerto: "3-1".into(), bus: 3, numero: 5 };
    let bus = c.bus();
    assert_eq!(bus.reiniciar(&d), Err(FalloReinicio::Desaparecio), "sin nodo, el aparato se fue");

    let nodo = d.nodo(&bus.dev);
    std::fs::create_dir_all(nodo.parent().unwrap()).unwrap();
    std::fs::write(&nodo, b"").unwrap();
    // Un archivo común no es un aparato USB: en Linux el kernel rechaza el ioctl; en otros
    // sistemas ni se intenta.
    let r = bus.reiniciar(&d);
    if cfg!(target_os = "linux") {
        assert!(matches!(r, Err(FalloReinicio::Otro(_))), "{r:?}");
    } else {
        assert_eq!(r, Err(FalloReinicio::NoAplica));
    }

    std::fs::set_permissions(&nodo, std::fs::Permissions::from_mode(0o444)).unwrap();
    // root abre cualquier cosa: ahí esta parte no dice nada.
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(bus.reiniciar(&d), Err(FalloReinicio::SinPermiso(nodo.display().to_string())));
    }
}

// ------------------------------------------------------------ configuración

const MINIMA: &str = "[[plan]]\nnombre = \"fm\"\ninicio_mhz = 88\nfin_mhz = 108\npaso_khz = 200\nresolucion_khz = 10\n";

#[test]
fn un_bandas_viejo_sin_usb_id_sigue_sirviendo() {
    // Con [radio] pero sin la clave nueva, como la copia que ya vive en el equipo.
    let viejo = format!("[radio]\nargs = \"driver=rtlsdr\"\ntasa_hz = 2048000\n\n{MINIMA}");
    for texto in [viejo.as_str(), MINIMA] {
        let cfg = Config::de_texto(texto).unwrap();
        assert_eq!(cfg.radio.usb_id, "0bda:2838");
        assert_eq!(cfg.radio.id_usb().unwrap(), Some(IdUsb { vendedor: 0x0bda, producto: 0x2838 }));
    }
    // Vacío = no mirar el bus.
    let cfg = Config::de_texto(&format!("[radio]\nusb_id = \"\"\n\n{MINIMA}")).unwrap();
    assert_eq!(cfg.radio.id_usb().unwrap(), None);
    // Mal escrito se dice al leer el archivo, no cuando el receptor ya se cayó.
    for malo in ["0bda", "0bda:28", "rtl:sdr0", "0bda-2838"] {
        let e = Config::de_texto(&format!("[radio]\nusb_id = \"{malo}\"\n\n{MINIMA}")).unwrap_err();
        assert!(format!("{e:#}").contains("usb_id") && format!("{e:#}").contains("lsusb"), "{e:#}");
    }
    assert_eq!(IdUsb::de_texto(" 1D50:604b ").unwrap().to_string(), "1d50:604b");
    // El bandas.toml del repo trae la clave documentada.
    let repo = Config::leer(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/bandas.toml"))).unwrap();
    assert_eq!(repo.radio.usb_id, "0bda:2838");
}

#[test]
fn el_sintoma_se_deduce_del_error_del_motor() {
    assert_eq!(Sintoma::de(NO_ABRE), Sintoma::NoAbre);
    assert_eq!(Sintoma::de(TIMEOUT), Sintoma::SinMuestras);
    assert_eq!(Sintoma::de("SIN RADIO: el receptor dejó de entregar muestras. ¿Se desconectó?"), Sintoma::SinMuestras);
    assert_eq!(Sintoma::de("RADIO SORDO: el ruido solo cambia 0.2 dB"), Sintoma::Sordo);
    assert_eq!(Sintoma::de("SIN RADIO: error leyendo del receptor (StreamError). ¿Se desconectó?"), Sintoma::Lectura);
    assert_eq!(Sintoma::de("no se pudo abrir la base x.db"), Sintoma::Ajeno);
    assert_eq!(Sintoma::de("este binario se compiló sin radio"), Sintoma::Ajeno);
}

// --------------------------------------------------------- base y `estado`

#[test]
fn cada_caida_queda_en_la_base_abierta_al_caer_y_cerrada_al_volver() {
    let ruta = std::env::temp_dir().join(format!("dogma-caidas-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&ruta);
    let ruta_s = ruta.to_string_lossy().to_string();
    let b = Banco::nuevo(Some(true));
    b.vigia.actividad("turno sensores-915: se cerró solo con código 1 a los 3.7 s");
    let _ = b.vigia.vigilar(|| {
        if b.reinicios() == 0 {
            return Err(anyhow!(TIMEOUT));
        }
        b.vigia.sano();
        Ok(())
    });
    // Se registra como lo hace `dogma`: una conexión por novedad.
    let mut fila = None;
    for (e, n) in b.bitacora.lock().unwrap().iter() {
        let mut reg = Registro::abrir(&ruta_s).unwrap();
        match n {
            Novedad::Cayo => {
                fila = Some(reg.caida_abrir(1_800_000_000, e).unwrap());
                let abierta = &reg.caidas(1).unwrap()[0];
                assert!(!abierta.volvio && abierta.segundos.is_none(), "si dogma muere a media caída, la fila queda abierta");
            }
            Novedad::Volvio(s) => reg.caida_actualizar(fila.take().unwrap(), e, Some(*s)).unwrap(),
            _ => {
                if let Some(id) = fila.filter(|_| e.caido) {
                    reg.caida_actualizar(id, e, None).unwrap();
                }
            }
        }
    }
    let reg = Registro::abrir(&ruta_s).unwrap();
    assert_eq!(reg.total_caidas().unwrap(), 1);
    let c = &reg.caidas(10).unwrap()[0];
    assert_eq!((c.ts, c.sintoma.as_str(), c.peldano, c.en_bus, c.volvio, c.segundos), (1_800_000_000, "sin-muestras", 2, Some(true), true, Some(12.5)));
    assert_eq!(c.intentado, "reabrir ×1, reinicio USB ×1 (1 logrados)");
    assert_eq!(Banco::nuevo(Some(true)).vigia.estado().antes, "");
    assert!(c.antes.contains("sensores-915") && c.detalle.contains("Timeout"), "{c:?}");
    let _ = std::fs::remove_file(&ruta);
}

#[test]
fn estado_trae_el_receptor_y_sus_caidas() {
    let cfg = Config::de_texto(MINIMA).unwrap();
    let tablero = dogma::tablero::Tablero::nuevo(&cfg);
    let catalogo = dogma::catalogo::Catalogo::default();
    // Sin receptor que vigilar lo dice así.
    let v = dogma::control::atender(&tablero, &catalogo, "estado");
    assert_eq!(v["radio"]["estado"], "no aplica");

    let b = Banco::armar(Some(false), seg(5), true, false);
    let _ = b.vigia.vigilar(|| Err(anyhow!(NO_ABRE)));
    let mut e = b.vigia.estado();
    e.caidas_en_base = Some(7);
    tablero.radio(e);
    let v = dogma::control::atender(&tablero, &catalogo, "estado");
    let r = &v["radio"];
    assert_eq!((r["estado"].as_str(), r["peldano"].as_u64(), r["en_bus"].as_bool(), r["sintoma"].as_str()), (Some("caido"), Some(3), Some(false), Some("no-abre")));
    assert_eq!((r["caidas_sesion"].as_u64(), r["caidas_en_base"].as_i64(), r["usb_id"].as_str()), (Some(1), Some(7), Some("0bda:2838")));
    assert!(r["instruccion"].as_str().unwrap().starts_with("DESCONÉCTALO Y VUELVE A CONECTARLO"));
    assert_eq!(r["tope_reinicios_usb_hora"], 6);
}

/// Un receptor que se cuelga al soltarse no congela a quien lo suelta (2026-11-30: el motor quedó
/// 40 min en `deactivateStream`). El que sí suelta, avisa que soltó.
#[test]
fn soltar_un_receptor_colgado_no_congela_al_motor() {
    use dogma::fuente::soltar_con_tope;
    use std::time::{Duration, Instant};
    struct Colgado;
    impl Drop for Colgado {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    let t0 = Instant::now();
    assert!(!soltar_con_tope(Colgado, Duration::from_millis(300)), "uno colgado no suelta a tiempo");
    assert!(t0.elapsed() < Duration::from_secs(2), "no debe esperar más que el tope: {:?}", t0.elapsed());

    struct Lento(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Lento {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(50));
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let soltado = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    assert!(soltar_con_tope(Lento(soltado.clone()), Duration::from_secs(5)));
    assert!(soltado.load(std::sync::atomic::Ordering::SeqCst), "al volver ya debe estar suelto");
}
