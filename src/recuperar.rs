//! Recuperar el receptor cuando se cae. Una escalera, cada peldaño solo si el anterior no bastó:
//!
//! 1. **Reabrir**: esperar y volver a abrir el receptor.
//! 2. **Reinicio USB**: si el aparato sigue en el bus pero no abre o no entrega muestras, se le
//!    manda `USBDEVFS_RESET` (lo mismo que `usbreset`), sin `sudo`, y se reabre.
//! 3. **Fuera del bus**: el aparato ya no está enumerado. Eso no tiene remedio seguro por software:
//!    se dice «desconéctalo y vuelve a conectarlo» y se mira el bus hasta que reaparezca.
//!
//! Aquí vive toda la decisión (esperas, topes, qué peldaño toca, a qué turno culpar) sin depender
//! del radio real: el bus USB y el reloj van detrás de un trait para probarlo sin hardware.

use crate::fuente::FuenteIq;
use anyhow::{bail, Result};
use num_complex::Complex32;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ bus USB

/// El id USB del receptor que trae `bandas.toml` cuando no dice otro (RTL2832U).
pub const ID_POR_OMISION: &str = "0bda:2838";

/// Identificador USB `vendedor:producto`, como lo escribe `lsusb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdUsb {
    pub vendedor: u16,
    pub producto: u16,
}

impl IdUsb {
    pub fn de_texto(texto: &str) -> Result<IdUsb> {
        let hex = |s: &str| (s.len() == 4).then(|| u16::from_str_radix(s, 16).ok()).flatten();
        match texto.trim().split_once(':').and_then(|(v, p)| Some((hex(v)?, hex(p)?))) {
            Some((vendedor, producto)) => Ok(IdUsb { vendedor, producto }),
            None => bail!("«{texto}» no es un id USB: se escribe vendedor:producto en hexadecimal, como en lsusb (p. ej. {ID_POR_OMISION})"),
        }
    }
}

impl std::fmt::Display for IdUsb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vendedor, self.producto)
    }
}

/// Un aparato enumerado en el bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dispositivo {
    /// Su lugar en el árbol USB, como lo nombra el kernel (`3-1`).
    pub puerto: String,
    pub bus: u16,
    pub numero: u16,
}

impl Dispositivo {
    /// Su nodo bajo `/dev/bus/usb`.
    pub fn nodo(&self, raiz: &Path) -> PathBuf {
        raiz.join(format!("{:03}", self.bus)).join(format!("{:03}", self.numero))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Presencia {
    /// Enumerado; si hay varios con el mismo id, van todos.
    Presente(Vec<Dispositivo>),
    Ausente,
    /// No se pudo mirar el bus (no es Linux, o no hay sysfs). El texto dice por qué.
    NoSeSabe(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum FalloReinicio {
    /// No hay permiso de escritura sobre el nodo (el texto es su ruta).
    SinPermiso(String),
    /// El nodo ya no existe: el aparato se fue del bus.
    Desaparecio,
    /// Este sistema no tiene el reinicio USB (no es Linux).
    NoAplica,
    Otro(String),
}

pub trait BusUsb: Send + Sync {
    fn buscar(&self, id: IdUsb) -> Presencia;
    fn reiniciar(&self, d: &Dispositivo) -> Result<(), FalloReinicio>;
}

/// El bus de verdad: sysfs para buscar y usbfs para reiniciar.
pub struct BusSysfs {
    /// `/sys/bus/usb/devices`.
    pub sys: PathBuf,
    /// `/dev/bus/usb`.
    pub dev: PathBuf,
}

impl Default for BusSysfs {
    fn default() -> Self {
        BusSysfs { sys: "/sys/bus/usb/devices".into(), dev: "/dev/bus/usb".into() }
    }
}

impl BusUsb for BusSysfs {
    fn buscar(&self, id: IdUsb) -> Presencia {
        let entradas = match std::fs::read_dir(&self.sys) {
            Ok(e) => e,
            Err(e) => return Presencia::NoSeSabe(format!("no se puede leer {} ({e}): aquí no hay cómo mirar el bus USB", self.sys.display())),
        };
        let mut hallados = Vec::new();
        for entrada in entradas.flatten() {
            let carpeta = entrada.path();
            // Las interfaces (`3-1:1.0`) no traen idVendor: solo los aparatos.
            let leer = |nombre: &str| std::fs::read_to_string(carpeta.join(nombre)).ok().map(|t| t.trim().to_string());
            let hex = |nombre: &str| leer(nombre).and_then(|t| u16::from_str_radix(&t, 16).ok());
            let (Some(vendedor), Some(producto)) = (hex("idVendor"), hex("idProduct")) else { continue };
            if (IdUsb { vendedor, producto }) != id {
                continue;
            }
            let numero = |nombre: &str| leer(nombre).and_then(|t| t.parse::<u16>().ok());
            if let (Some(bus), Some(numero)) = (numero("busnum"), numero("devnum")) {
                hallados.push(Dispositivo { puerto: entrada.file_name().to_string_lossy().into_owned(), bus, numero });
            }
        }
        hallados.sort_by(|a, b| a.puerto.cmp(&b.puerto));
        if hallados.is_empty() {
            Presencia::Ausente
        } else {
            Presencia::Presente(hallados)
        }
    }

    fn reiniciar(&self, d: &Dispositivo) -> Result<(), FalloReinicio> {
        let nodo = d.nodo(&self.dev);
        let archivo = std::fs::OpenOptions::new().write(true).open(&nodo).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => FalloReinicio::SinPermiso(nodo.display().to_string()),
            std::io::ErrorKind::NotFound => FalloReinicio::Desaparecio,
            _ => FalloReinicio::Otro(format!("no se pudo abrir {}: {e}", nodo.display())),
        })?;
        reinicio_usb(&archivo)
    }
}

/// `USBDEVFS_RESET` = `_IO('U', 20)`: el kernel reinicia el puerto y vuelve a enumerar el aparato.
#[cfg(target_os = "linux")]
fn reinicio_usb(nodo: &std::fs::File) -> Result<(), FalloReinicio> {
    use std::os::fd::AsRawFd;
    const USBDEVFS_RESET: u32 = 0x5514;
    // SAFETY: el descriptor es válido mientras viva `nodo`, y este ioctl no lleva argumento.
    let r = unsafe { libc::ioctl(nodo.as_raw_fd(), USBDEVFS_RESET as _, 0) };
    if r == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::ENODEV) => Err(FalloReinicio::Desaparecio),
        Some(libc::EACCES) | Some(libc::EPERM) => Err(FalloReinicio::SinPermiso("el nodo USB".into())),
        _ => Err(FalloReinicio::Otro(format!("el kernel rechazó el reinicio USB: {e}"))),
    }
}

#[cfg(not(target_os = "linux"))]
fn reinicio_usb(_nodo: &std::fs::File) -> Result<(), FalloReinicio> {
    Err(FalloReinicio::NoAplica)
}

// -------------------------------------------------------------------- reloj

/// El tiempo, detrás de un trait para que las pruebas no esperen de verdad.
pub trait Reloj: Send + Sync {
    /// Tiempo transcurrido desde que arrancó el reloj. Nunca retrocede.
    fn ahora(&self) -> Duration;
    /// Espera `d`. Devuelve `false` si hay que dejar todo (se pidió cerrar).
    fn dormir(&self, d: Duration) -> bool;
}

/// El reloj de verdad; deja de dormir en cuanto se enciende `parar`.
pub struct RelojReal {
    inicio: Instant,
    parar: Arc<AtomicBool>,
}

impl RelojReal {
    pub fn nuevo(parar: Arc<AtomicBool>) -> Self {
        RelojReal { inicio: Instant::now(), parar }
    }
}

impl Reloj for RelojReal {
    fn ahora(&self) -> Duration {
        self.inicio.elapsed()
    }
    fn dormir(&self, d: Duration) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < d && !self.parar.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100).min(d));
        }
        !self.parar.load(Ordering::SeqCst)
    }
}

// ------------------------------------------------------------------ estado

/// Tiempos y topes de la escalera.
#[derive(Debug, Clone)]
pub struct Ajustes {
    /// Espera antes del primer reintento; se duplica en cada fallo seguido.
    pub espera_inicial: Duration,
    pub espera_tope: Duration,
    /// Reinicios USB (logrados o no) que se permiten en una hora corrida.
    pub reinicios_por_hora: usize,
    /// Cuánto se espera a que el aparato vuelva a enumerarse tras el reinicio.
    pub reaparicion: Duration,
    /// Tras reaparecer, respiro antes de abrirlo (udev vuelve a poner los permisos del nodo).
    pub asiento: Duration,
    /// Cada cuánto se mira el bus mientras el aparato no está.
    pub sondeo: Duration,
    /// Veces seguidas que un turno puede dejar caído el radio antes de suspenderlo.
    pub culpas_para_suspender: u32,
}

impl Default for Ajustes {
    fn default() -> Self {
        Ajustes {
            espera_inicial: Duration::from_secs(10),
            espera_tope: Duration::from_secs(120),
            reinicios_por_hora: 6,
            reaparicion: Duration::from_secs(10),
            asiento: Duration::from_secs(2),
            sondeo: Duration::from_secs(2),
            culpas_para_suspender: 2,
        }
    }
}

impl Ajustes {
    /// Espera que toca tras el fallo seguido número `n` (el primero es 1): 10, 20, 40, 80, 120…
    pub fn espera(&self, n: u32) -> Duration {
        let veces = 1u32 << n.saturating_sub(1).min(16);
        self.espera_inicial.saturating_mul(veces).min(self.espera_tope)
    }
}

/// Qué le pasó al receptor, deducido del error del motor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sintoma {
    NoAbre,
    SinMuestras,
    Sordo,
    Lectura,
    /// El error no es del receptor (base, configuración…): la escalera no aplica.
    Ajeno,
}

impl Sintoma {
    pub fn de(error: &str) -> Sintoma {
        if error.contains("RADIO SORDO") {
            Sintoma::Sordo
        } else if error.contains("no se pudo abrir «") {
            Sintoma::NoAbre
        } else if error.contains("Timeout") || error.contains("TIMEOUT") || error.contains("dejó de entregar muestras") {
            Sintoma::SinMuestras
        } else if error.contains("SIN RADIO") || error.contains("SoapySDR") {
            Sintoma::Lectura
        } else {
            Sintoma::Ajeno
        }
    }

    /// Palabra corta, la que va a la base y a `estado`.
    pub fn clave(self) -> &'static str {
        match self {
            Sintoma::NoAbre => "no-abre",
            Sintoma::SinMuestras => "sin-muestras",
            Sintoma::Sordo => "sordo",
            Sintoma::Lectura => "error-de-lectura",
            Sintoma::Ajeno => "ajeno",
        }
    }

    fn texto(self) -> &'static str {
        match self {
            Sintoma::NoAbre => "el receptor no abre",
            Sintoma::SinMuestras => "el receptor no entrega muestras",
            Sintoma::Sordo => "lo que entrega el receptor no viene del sintonizador",
            Sintoma::Lectura => "error leyendo del receptor",
            Sintoma::Ajeno => "fallo del motor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peldano {
    Reabrir = 1,
    ReinicioUsb = 2,
    FueraDelBus = 3,
}

impl Peldano {
    pub fn numero(self) -> u8 {
        self as u8
    }
    fn nombre(self) -> &'static str {
        match self {
            Peldano::Reabrir => "REABRIR",
            Peldano::ReinicioUsb => "REINICIO USB",
            Peldano::FueraDelBus => "FUERA DEL BUS · SIN REMEDIO POR SOFTWARE",
        }
    }
}

/// Cómo está el receptor. Es lo que ven la pantalla, `estado` y la base.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoRadio {
    /// `false` = fuente sintética o captura: nada de esto aplica.
    pub aplica: bool,
    pub id_usb: Option<String>,
    pub caido: bool,
    pub peldano: Option<Peldano>,
    pub sintoma: Option<Sintoma>,
    /// El error del motor, tal cual.
    pub detalle: String,
    /// `None` = no se pudo mirar el bus.
    pub en_bus: Option<bool>,
    pub puerto: Option<String>,
    /// Lo que el motor hacía justo antes de la caída.
    pub antes: String,
    /// Fallos seguidos del motor en esta caída.
    pub fallos: u32,
    /// Reinicios USB de esta caída: (intentados, logrados).
    pub reinicios: (u32, u32),
    /// Reinicios USB en la última hora y su tope.
    pub reinicios_hora: usize,
    pub tope_reinicios_hora: usize,
    /// Espera en curso antes del siguiente intento, en segundos.
    pub espera_s: f64,
    /// Qué hacer, o qué está haciendo `dogma`.
    pub instruccion: String,
    /// Lo último que pasó (resultado del reinicio, permisos…).
    pub nota: String,
    /// Caídas y recuperaciones de esta sesión.
    pub caidas: u64,
    pub recuperaciones: u64,
    /// Cuánto duró la última caída de la que se volvió, en segundos.
    pub ultima_duracion_s: Option<f64>,
    /// Turnos suspendidos por dejar caído el receptor varias veces seguidas.
    pub suspendidos: Vec<String>,
    /// Caídas registradas en la base (todas las sesiones). La llena quien registra.
    pub caidas_en_base: Option<i64>,
}

impl EstadoRadio {
    /// Resumen de lo intentado, para la base.
    pub fn intentado(&self) -> String {
        let mut partes = vec![format!("reabrir ×{}", self.fallos.saturating_sub(1))];
        if self.reinicios.0 > 0 {
            partes.push(format!("reinicio USB ×{} ({} logrados)", self.reinicios.0, self.reinicios.1));
        }
        if self.en_bus == Some(false) {
            partes.push("esperar a que lo reconecten".into());
        }
        partes.join(", ")
    }

    /// El texto del cartel rojo: en qué peldaño va y qué hacer.
    pub fn cartel(&self) -> String {
        let sintoma = self.sintoma.unwrap_or(Sintoma::Ajeno);
        let titulo = if sintoma == Sintoma::Sordo { "RADIO SORDO" } else { "SIN RADIO" };
        let mut l = Vec::new();
        match self.peldano {
            Some(Peldano::FueraDelBus) => l.push(format!("{titulo}: el receptor ya no está en el bus USB")),
            _ => l.push(format!("{titulo}: {}", sintoma.texto())),
        }
        if let Some(p) = self.peldano {
            l.push(format!("PELDAÑO {} DE 3 · {}", p.numero(), p.nombre()));
        }
        if !self.instruccion.is_empty() {
            l.push(self.instruccion.clone());
        }
        if !self.nota.is_empty() {
            l.push(self.nota.clone());
        }
        l.push(format!(
            "Caída {} de esta sesión · fallos seguidos {} · reinicios USB en la última hora {} de {}",
            self.caidas, self.fallos, self.reinicios_hora, self.tope_reinicios_hora
        ));
        if !self.antes.is_empty() {
            l.push(format!("Justo antes: {}", self.antes));
        }
        // Con el bus a la vista sobra la lista genérica del error («¿está conectado?…»): basta su
        // primer renglón. Sin poder mirarlo, esa lista es lo mejor que hay.
        match self.en_bus {
            Some(_) => l.extend(self.detalle.lines().next().map(|d| format!("Error: {d}"))),
            None => l.push(self.detalle.clone()),
        }
        l.join("\n")
    }
}

/// Lo que acaba de pasar; acompaña al estado en cada aviso.
#[derive(Debug, Clone, PartialEq)]
pub enum Novedad {
    /// El receptor se cayó: empieza una caída.
    Cayo,
    /// La caída sigue; cambió el peldaño, la espera o la nota.
    Avance,
    /// El receptor volvió a entregar muestras, tras estos segundos.
    Volvio(f64),
    /// Este turno dejó caído el receptor varias veces seguidas y ya no se corre.
    Suspendido(String),
    /// El motor falló por algo que no es el receptor; se reintenta tras esta espera.
    FalloAjeno(String, Duration),
}

struct Interno {
    estado: EstadoRadio,
    inicio_caida: Option<Duration>,
    ajenos: u32,
    reinicios: VecDeque<Duration>,
    sin_permiso: bool,
    actividad: String,
    /// Turno que corrió y tras el cual todavía no se han vuelto a leer muestras, y cómo salió.
    en_prueba: Option<(String, String)>,
    culpas: HashMap<String, u32>,
}

type Aviso = Box<dyn Fn(&EstadoRadio, &Novedad) + Send + Sync>;

/// Vigila el receptor: el motor le cuenta qué hace y cuándo lee muestras; cuando el motor falla,
/// sube la escalera y lo vuelve a correr.
pub struct Vigia {
    ajustes: Ajustes,
    id: Option<IdUsb>,
    bus: Option<Box<dyn BusUsb>>,
    reloj: Box<dyn Reloj>,
    ajenos_fatales: bool,
    interno: Mutex<Interno>,
    avisar: Aviso,
}

impl Vigia {
    /// Un vigía que todavía no vigila ningún receptor (fuente sintética o captura): si el motor
    /// falla, solo espera y reintenta. `avisar` recibe cada cambio, ya sin candados tomados.
    pub fn nuevo(ajustes: Ajustes, reloj: Box<dyn Reloj>, avisar: impl Fn(&EstadoRadio, &Novedad) + Send + Sync + 'static) -> Self {
        let estado = EstadoRadio { tope_reinicios_hora: ajustes.reinicios_por_hora, ..Default::default() };
        Vigia {
            ajustes,
            id: None,
            bus: None,
            reloj,
            ajenos_fatales: false,
            interno: Mutex::new(Interno {
                estado,
                inicio_caida: None,
                ajenos: 0,
                reinicios: VecDeque::new(),
                sin_permiso: false,
                actividad: String::new(),
                en_prueba: None,
                culpas: HashMap::new(),
            }),
            avisar: Box::new(avisar),
        }
    }

    /// La fuente es el receptor de verdad: la escalera aplica. Sin `id` no se mira el bus y solo
    /// queda el peldaño 1.
    pub fn con_radio(mut self, id: Option<IdUsb>, bus: Box<dyn BusUsb>) -> Self {
        self.bus = id.is_some().then_some(bus);
        self.id = id;
        let e = &mut self.interno.get_mut().unwrap_or_else(|x| x.into_inner()).estado;
        e.aplica = true;
        e.id_usb = id.map(|i| i.to_string());
        self
    }

    /// Un fallo que no es del receptor termina la vigilancia con ese error (sin pantalla no hay
    /// dónde mostrarlo y reintentar una configuración mala no la arregla).
    pub fn ajenos_fatales(mut self, si: bool) -> Self {
        self.ajenos_fatales = si;
        self
    }

    fn interno(&self) -> MutexGuard<'_, Interno> {
        self.interno.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn estado(&self) -> EstadoRadio {
        self.interno().estado.clone()
    }

    fn publicar(&self, novedad: Novedad, cambio: impl FnOnce(&mut EstadoRadio)) {
        let foto = {
            let mut i = self.interno();
            cambio(&mut i.estado);
            i.estado.clone()
        };
        (self.avisar)(&foto, &novedad);
    }

    // ----- lo que cuenta el motor

    /// Qué hace el motor ahora; si el receptor se cae, es el «justo antes».
    pub fn actividad(&self, texto: impl Into<String>) {
        self.interno().actividad = texto.into();
    }

    /// ¿Este turno está suspendido por dejar caído el receptor?
    pub fn suspendido(&self, turno: &str) -> bool {
        self.interno().estado.suspendidos.iter().any(|t| t == turno)
    }

    /// Terminó un turno; `como` dice cómo salió el decodificador. Si lo siguiente que pasa es una
    /// caída, la culpa es suya.
    pub fn turno_termino(&self, turno: &str, como: &str) {
        let mut i = self.interno();
        i.en_prueba = Some((turno.to_string(), como.to_string()));
        i.actividad = como.to_string();
    }

    /// El receptor entrega muestras: si había una caída, terminó; y el turno anterior queda limpio.
    pub fn sano(&self) {
        let ahora = self.reloj.ahora();
        let volvio = {
            let mut i = self.interno();
            if let Some((turno, _)) = i.en_prueba.take() {
                i.culpas.remove(&turno);
            }
            i.ajenos = 0;
            i.sin_permiso = false;
            i.inicio_caida.take().map(|inicio| {
                let segundos = (ahora.saturating_sub(inicio)).as_secs_f64();
                let e = &mut i.estado;
                e.caido = false;
                e.peldano = None;
                e.espera_s = 0.0;
                e.recuperaciones += 1;
                e.ultima_duracion_s = Some(segundos);
                e.instruccion.clear();
                e.nota = format!("el receptor volvió tras {segundos:.0} s ({})", e.intentado());
                (e.clone(), segundos)
            })
        };
        if let Some((foto, segundos)) = volvio {
            (self.avisar)(&foto, &Novedad::Volvio(segundos));
            self.publicar(Novedad::Avance, |e| {
                e.fallos = 0;
                e.reinicios = (0, 0);
            });
        }
    }

    // ----- la escalera

    /// Corre el motor y, cada vez que falla, sube la escalera y lo vuelve a correr. Termina cuando
    /// el motor termina bien, cuando se pide cerrar, o (con `ajenos_fatales`) ante un fallo ajeno.
    pub fn vigilar(&self, mut motor: impl FnMut() -> Result<()>) -> Result<()> {
        loop {
            let error = match motor() {
                Ok(()) => return Ok(()),
                Err(e) => e,
            };
            let texto = format!("{error:#}");
            let sintoma = Sintoma::de(&texto);
            let aplica = self.interno().estado.aplica;
            if !aplica || sintoma == Sintoma::Ajeno {
                if self.ajenos_fatales {
                    return Err(error);
                }
                let espera = {
                    let mut i = self.interno();
                    i.ajenos += 1;
                    // Sin receptor que vigilar se conserva lo de siempre: reintento fijo.
                    if aplica { self.ajustes.espera(i.ajenos) } else { self.ajustes.espera_inicial }
                };
                self.publicar(Novedad::FalloAjeno(texto, espera), |_| {});
                if !self.reloj.dormir(espera) {
                    return Ok(());
                }
                continue;
            }
            self.anotar_fallo(sintoma, texto);
            if !self.recuperar() {
                return Ok(());
            }
        }
    }

    /// Cuenta el fallo; si no había caída abierta, la abre y culpa al turno que acababa de correr.
    fn anotar_fallo(&self, sintoma: Sintoma, detalle: String) {
        let ahora = self.reloj.ahora();
        let mut suspendido = None;
        let nueva = {
            let mut i = self.interno();
            let nueva = i.inicio_caida.is_none();
            if nueva {
                i.inicio_caida = Some(ahora);
                i.estado.caidas += 1;
                i.estado.fallos = 0;
                i.estado.reinicios = (0, 0);
                i.estado.antes = if i.actividad.is_empty() { "arrancaba".into() } else { i.actividad.clone() };
                i.estado.nota.clear();
                if let Some((turno, como)) = i.en_prueba.take() {
                    // Aunque el motor ya estuviera en otra cosa, el turno recién corrido es parte
                    // de lo que pasó justo antes.
                    if i.estado.antes != como {
                        i.estado.antes = format!("{} · recién había terminado el {como}", i.estado.antes);
                    }
                    let culpas = i.culpas.entry(turno.clone()).or_insert(0);
                    *culpas += 1;
                    if *culpas >= self.ajustes.culpas_para_suspender && !i.estado.suspendidos.contains(&turno) {
                        i.estado.suspendidos.push(turno.clone());
                        suspendido = Some(turno);
                    }
                }
            }
            let e = &mut i.estado;
            e.caido = true;
            e.fallos += 1;
            e.sintoma = Some(sintoma);
            e.detalle = detalle;
            nueva
        };
        if nueva {
            // El peldaño y la instrucción los pone `recuperar` enseguida; aquí solo nace la caída.
            self.publicar(Novedad::Cayo, |e| {
                e.peldano = Some(Peldano::Reabrir);
                e.instruccion.clear();
            });
        }
        if let Some(turno) = suspendido {
            self.publicar(Novedad::Suspendido(turno), |_| {});
        }
    }

    fn presencia(&self) -> Presencia {
        match (&self.bus, self.id) {
            (Some(bus), Some(id)) => bus.buscar(id),
            _ => Presencia::NoSeSabe("bandas.toml no trae [radio] usb_id: no se mira el bus USB".into()),
        }
    }

    /// Reinicios USB de la última hora, y si queda cupo para otro.
    fn cupo(&self) -> (usize, bool) {
        let ahora = self.reloj.ahora();
        let mut i = self.interno();
        while i.reinicios.front().is_some_and(|t| ahora.saturating_sub(*t) >= Duration::from_secs(3600)) {
            i.reinicios.pop_front();
        }
        let usados = i.reinicios.len();
        i.estado.reinicios_hora = usados;
        (usados, usados < self.ajustes.reinicios_por_hora && !i.sin_permiso)
    }

    /// Hace lo que toca tras un fallo y espera lo que toca. `false` = se pidió cerrar.
    fn recuperar(&self) -> bool {
        let a = &self.ajustes;
        let n = self.interno().estado.fallos;
        let id = self.id.map(|i| i.to_string()).unwrap_or_default();
        let mut espere = false;
        let mut estuvo_fuera = false;
        // Por qué no se pudo mirar el bus, si fue el caso.
        let mut a_ciegas = None;
        loop {
            let presentes = match self.presencia() {
                Presencia::Ausente => {
                    if !estuvo_fuera {
                        estuvo_fuera = true;
                        self.publicar(Novedad::Avance, |e| {
                            e.peldano = Some(Peldano::FueraDelBus);
                            e.en_bus = Some(false);
                            e.puerto = None;
                            e.espera_s = 0.0;
                            e.instruccion = format!(
                                "DESCONÉCTALO Y VUELVE A CONECTARLO. No hay ningún {id} enumerado y eso no tiene remedio seguro por software; \
                                 dogma lo retoma solo en cuanto reaparezca. (Si tu receptor es otro, pon su id en [radio] usb_id de bandas.toml.)"
                            );
                        });
                    }
                    if !self.reloj.dormir(a.sondeo) {
                        return false;
                    }
                    continue;
                }
                Presencia::Presente(d) if estuvo_fuera => {
                    self.publicar(Novedad::Avance, |e| {
                        e.peldano = Some(Peldano::Reabrir);
                        e.en_bus = Some(true);
                        e.puerto = Some(d[0].puerto.clone());
                        e.instruccion = "Reapareció en el bus: se reabre enseguida.".into();
                    });
                    return self.reloj.dormir(a.asiento);
                }
                Presencia::Presente(d) => Some(d),
                Presencia::NoSeSabe(porque) => {
                    a_ciegas = Some(porque);
                    None
                }
            };
            let (usados, hay_cupo) = self.cupo();
            let a_la_vista = presentes.as_ref().map(|d| d[0].puerto.clone());
            let Some(d) = presentes.filter(|_| n >= 2 && hay_cupo) else {
                // Peldaño 1: esperar y reabrir.
                let espera = a.espera(n);
                let sin_permiso = self.interno().sin_permiso;
                self.publicar(Novedad::Avance, |e| {
                    e.peldano = Some(Peldano::Reabrir);
                    if a_la_vista.is_some() {
                        e.en_bus = Some(true);
                        e.puerto = a_la_vista.clone();
                    } else if let Some(porque) = a_ciegas.take() {
                        e.en_bus = None;
                        e.puerto = None;
                        e.nota = porque;
                    }
                    e.espera_s = espera.as_secs_f64();
                    e.instruccion = if n >= 2 && e.en_bus == Some(true) && !sin_permiso && usados >= a.reinicios_por_hora {
                        format!(
                            "Tope de {} reinicios USB por hora alcanzado: DESCONÉCTALO Y VUELVE A CONECTARLO. Mientras, se reabre cada {:.0} s.",
                            a.reinicios_por_hora,
                            espera.as_secs_f64()
                        )
                    } else {
                        format!("Se reabre en {:.0} s.", espera.as_secs_f64())
                    };
                });
                return self.reloj.dormir(espera);
            };
            // Peldaño 2: reinicio USB. El primero va sin espera (reabrir ya falló una vez); los
            // siguientes esperan cada vez más.
            let previa = if n == 2 { Duration::ZERO } else { a.espera(n - 1) };
            if !previa.is_zero() && !espere {
                espere = true;
                self.publicar(Novedad::Avance, |e| {
                    e.peldano = Some(Peldano::ReinicioUsb);
                    e.en_bus = Some(true);
                    e.puerto = Some(d[0].puerto.clone());
                    e.espera_s = previa.as_secs_f64();
                    e.instruccion = format!("Otro reinicio USB del receptor ({}) en {:.0} s; dogma lo hace solo.", d[0].puerto, previa.as_secs_f64());
                });
                if !self.reloj.dormir(previa) {
                    return false;
                }
                // Pudo irse del bus mientras tanto: se vuelve a mirar.
                continue;
            }
            let puerto = d[0].puerto.clone();
            let varios = if d.len() > 1 { format!(" (hay {} con ese id; se reinicia el de {puerto})", d.len()) } else { String::new() };
            let resultado = self.bus.as_ref().expect("hay bus si hubo presencia").reiniciar(&d[0]);
            let ahora = self.reloj.ahora();
            {
                let mut i = self.interno();
                i.reinicios.push_back(ahora);
                i.estado.reinicios_hora = i.reinicios.len();
                i.estado.reinicios.0 += 1;
                if resultado.is_ok() {
                    i.estado.reinicios.1 += 1;
                }
                if matches!(resultado, Err(FalloReinicio::SinPermiso(_))) {
                    i.sin_permiso = true;
                }
            }
            match resultado {
                Ok(()) => {
                    self.publicar(Novedad::Avance, |e| {
                        e.peldano = Some(Peldano::ReinicioUsb);
                        e.en_bus = Some(true);
                        e.puerto = Some(puerto.clone());
                        e.espera_s = 0.0;
                        e.instruccion = format!("Reinicio USB del receptor ({puerto}) hecho; se reabre enseguida.");
                        e.nota = format!("reinicio USB hecho en {puerto}{varios}");
                    });
                    // El kernel lo vuelve a enumerar: se espera a verlo otra vez en el bus.
                    let limite = self.reloj.ahora() + a.reaparicion;
                    let paso = Duration::from_millis(500);
                    loop {
                        if !self.reloj.dormir(paso) {
                            return false;
                        }
                        if matches!(self.presencia(), Presencia::Presente(_)) {
                            return self.reloj.dormir(a.asiento);
                        }
                        if self.reloj.ahora() >= limite {
                            break;
                        }
                    }
                    self.publicar(Novedad::Avance, |e| e.nota = format!("tras el reinicio USB el receptor no volvió a enumerarse en {:.0} s", a.reaparicion.as_secs_f64()));
                    // No volvió: la siguiente vuelta lo verá fuera del bus (peldaño 3).
                    continue;
                }
                Err(fallo) => {
                    let nota = match &fallo {
                        FalloReinicio::SinPermiso(nodo) => format!(
                            "Sin permiso de escritura sobre {nodo}: no puedo reiniciarlo por USB. Revisa la regla udev de rtl-sdr (grupo plugdev) o corre a mano: sudo usbreset {id}"
                        ),
                        FalloReinicio::Desaparecio => "el receptor se fue del bus al intentar el reinicio USB".into(),
                        FalloReinicio::NoAplica => "este sistema no tiene reinicio USB (no es Linux)".into(),
                        FalloReinicio::Otro(m) => format!("el reinicio USB falló: {m}"),
                    };
                    if fallo == FalloReinicio::Desaparecio {
                        self.publicar(Novedad::Avance, |e| e.nota = nota);
                        // Si de verdad se fue, la siguiente vuelta cae al peldaño 3; un sondeo de
                        // por medio para que esto nunca sea un bucle apretado.
                        if !self.reloj.dormir(a.sondeo) {
                            return false;
                        }
                        continue;
                    }
                    // No se pudo: se cuenta, se dice y se sigue con el peldaño 1.
                    let espera = if espere { Duration::ZERO } else { a.espera(n) };
                    self.publicar(Novedad::Avance, |e| {
                        e.peldano = Some(Peldano::Reabrir);
                        e.en_bus = Some(true);
                        e.puerto = Some(puerto.clone());
                        e.espera_s = espera.as_secs_f64();
                        e.instruccion = format!("Se reabre en {:.0} s.", espera.as_secs_f64());
                        e.nota = nota;
                    });
                    return espera.is_zero() || self.reloj.dormir(espera);
                }
            }
        }
    }
}

// ------------------------------------------------------------ fuente vigilada

/// Envuelve al receptor para avisarle al vigía cuando de verdad entrega muestras: es la señal de
/// que una caída terminó, venga de donde venga la lectura (barrido, señal fija, grabación).
pub struct Vigilada {
    dentro: Box<dyn FuenteIq>,
    vigia: Arc<Vigia>,
    /// Muestras que faltan para darlo por sano; 0 = ya se avisó.
    faltan: usize,
}

impl Vigilada {
    /// Se da por sano tras leer medio segundo de muestras sin error.
    pub fn nueva(dentro: Box<dyn FuenteIq>, vigia: Arc<Vigia>) -> Self {
        let faltan = ((dentro.tasa() / 2.0) as usize).max(1);
        Vigilada { dentro, vigia, faltan }
    }
}

impl FuenteIq for Vigilada {
    fn nombre(&self) -> String {
        self.dentro.nombre()
    }
    fn tasa(&self) -> f64 {
        self.dentro.tasa()
    }
    fn sintonizar(&mut self, hz: f64) -> Result<()> {
        self.dentro.sintonizar(hz)
    }
    fn ganancias(&self) -> Vec<f64> {
        self.dentro.ganancias()
    }
    fn fijar_ganancia(&mut self, db: Option<f64>) -> Result<()> {
        self.dentro.fijar_ganancia(db)
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
        self.dentro.leer(buf)?;
        if self.faltan > 0 {
            self.faltan = self.faltan.saturating_sub(buf.len());
            if self.faltan == 0 {
                self.vigia.sano();
            }
        }
        Ok(())
    }
}
