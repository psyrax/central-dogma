//! Planes de banda y parámetros, leídos de `bandas.toml`.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub radio: Radio,
    #[serde(default)]
    pub deteccion: Deteccion,
    #[serde(default, rename = "ignorada")]
    pub ignoradas: Vec<Ignorada>,
    #[serde(rename = "plan")]
    pub planes: Vec<Plan>,
    #[serde(default, rename = "turno")]
    pub turnos: Vec<Turno>,
    #[serde(default, rename = "sonda")]
    pub sondas: Vec<Sonda>,
    #[serde(default)]
    pub grabacion: Grabacion,
    #[serde(default)]
    pub anomalias: Anomalias,
    #[serde(default)]
    pub audio: Audio,
    #[serde(default)]
    pub seguir: Seguir,
    #[serde(default)]
    pub agente: Agente,
}

/// El agente del deck: la tecla T de la pantalla abre una terminal con Claude Code encima del
/// muro. `dogma` solo lanza el comando; el barrido sigue por debajo.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Agente {
    /// Se corre con `sh -c` desde la carpeta donde corre `dogma`. Vacío = la tecla no hace nada.
    pub comando: String,
    /// `panel`: el muro se encoge y la terminal va dentro de un marco suyo. `completa`: la
    /// terminal tapa el muro.
    pub modo: String,
}

impl Default for Agente {
    fn default() -> Self {
        Agente { comando: "sh servicio/agente/abrir.sh".into(), modo: "panel".into() }
    }
}

/// Seguir sola (etapa 3 de SPEC-seguir.md): tras barrer un plan con `seguir = true`, el receptor
/// se queda en un contacto mientras haya señal. Apagado de fábrica; se enciende en AJUSTES.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Seguir {
    pub activo: bool,
    /// Segundos para que la señal aparezca tras resintonizar; si no, era fugaz.
    pub confirmar_s: f64,
    /// Segundos de silencio para darla por callada y volver a barrer.
    pub espera_s: f64,
    /// Tope de una estancia, para que nada atrape al escáner.
    pub max_s: f64,
    /// Tras una fugaz, un tope o un salto con B: segundos sin volver a detenerse en ese canal.
    pub reposo_s: f64,
    /// Contactos que se atienden por barrido de un plan.
    pub max_por_plan: usize,
    /// dB por encima del umbral de detección para que valga la pena detenerse: a ras del umbral
    /// el ruido parpadea y el escáner se la pasaría entrando y saliendo.
    pub margen_db: f32,
    /// Fracción del tiempo presente con la que, al llegar al tope, se da por portadora constante
    /// y se excluye por el resto de la sesión.
    pub constante: f64,
}

impl Default for Seguir {
    fn default() -> Self {
        Seguir { activo: false, confirmar_s: 1.5, espera_s: 3.0, max_s: 60.0, reposo_s: 120.0, max_por_plan: 2, margen_db: 3.0, constante: 0.95 }
    }
}

/// Sonido de la señal fija. Siempre arranca apagado: se enciende con la tecla A (o `--audio`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Audio {
    /// Reproductor: recibe PCM crudo de 16 bits, mono, 48 kHz por su entrada estándar.
    pub comando: String,
    /// De 0 a 10.
    pub volumen: u8,
    /// Por dónde suena: vacío = la del sistema (el comando tal cual); `alsa:<pcm>` o
    /// `pipewire:<sink>`. Se elige en AJUSTES (tecla C), que lo guarda en `ajustes.toml`.
    pub salida: String,
}

impl Default for Audio {
    fn default() -> Self {
        Audio { comando: "aplay -q -t raw -f S16_LE -r 48000 -c 1 -".into(), volumen: 7, salida: String::new() }
    }
}

/// Grabación de un segmento cuando aparece una señal en un canal sin grabación.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Grabacion {
    pub activo: bool,
    /// Carpeta de las grabaciones y del directorio. Sin esto: `capturas` junto a la base.
    pub directorio: Option<String>,
    pub segundos: f64,
    /// Grabaciones (o intentos) por vuelta de barrido, para que grabar no frene el barrido.
    pub max_por_vuelta: usize,
    /// Tope de todo lo grabado. Al llegar se deja de grabar y se avisa.
    pub max_mb: f64,
    /// Vueltas en que se intenta grabar un canal cuya señal ya no estaba al resintonizar.
    pub intentos: i64,
}

impl Default for Grabacion {
    fn default() -> Self {
        Grabacion { activo: true, directorio: None, segundos: 2.0, max_por_vuelta: 3, max_mb: 500.0, intentos: 3 }
    }
}

/// Cuándo algo cuenta como anomalía. Todo se compara contra la historia del propio plan.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Anomalias {
    pub activo: bool,
    /// Barridos de un plan antes de dar por conocido lo que hay en él.
    pub aprendizaje: i64,
    /// dB sobre su máximo histórico para avisar de una señal conocida.
    pub potencia_db: f64,
    /// dB que debe subir el piso de un salto sobre su media.
    pub piso_db: f64,
    /// Presencia mínima (0–1) para considerar habitual una señal.
    pub presencia: f64,
    /// Barridos seguidos sin ver una señal habitual para avisar que falta.
    pub ausencia: i64,
    /// Una señal nueva que apenas pasa el umbral de detección (por menos que esto) se registra y
    /// se graba, pero no se anuncia como anomalía: a ras del umbral el ruido también parpadea.
    pub margen_db: f64,
}

impl Default for Anomalias {
    fn default() -> Self {
        Anomalias { activo: true, aprendizaje: 5, potencia_db: 10.0, piso_db: 6.0, presencia: 0.8, ausencia: 5, margen_db: 3.0 }
    }
}

/// Cómo leer la salida de una sonda.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatoSonda {
    /// Tramas NMEA de un GPS.
    Nmea,
    /// Texto de `btmon` con informes de anuncios BLE.
    Btmon,
    /// Una línea de `tcpdump -e` por baliza wifi.
    Tcpdump,
}

/// Una sonda: un radio que no es el SDR (GPS, Bluetooth, wifi). Corre todo el tiempo, a la vez
/// que el barrido, y termina cuando `dogma` le cierra la entrada estándar.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sonda {
    pub nombre: String,
    #[serde(default)]
    pub titulo: String,
    /// Etiqueta con la que se registran sus emisores.
    pub protocolo: String,
    pub formato: FormatoSonda,
    /// Se corre con `sh -c`.
    pub comando: String,
    #[serde(default = "activo_defecto")]
    pub activo: bool,
    /// Horas sin verse tras las que un emisor de dirección que rota sale de la base (queda
    /// contado en `depurados`). Sin la clave, o con 0, no se borra nada.
    #[serde(default)]
    pub caduca_rotativas_h: Option<f64>,
}

/// Cómo leer la salida de un decodificador.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Formato {
    Rtl433,
    Adsb,
    Aprs,
}

/// Un turno: el SDR se le cede a un decodificador externo por un tiempo fijo.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turno {
    pub nombre: String,
    #[serde(default)]
    pub titulo: String,
    /// Etiqueta con la que se registran sus emisores.
    pub protocolo: String,
    pub formato: Formato,
    /// Se corre con `sh -c`; puede ser una tubería.
    pub comando: String,
    pub segundos: f64,
    /// Corre cada cuántas vueltas de barrido.
    #[serde(default = "cada_defecto")]
    pub cada: u64,
    /// Frecuencia que se anota cuando el decodificador no la reporta.
    #[serde(default)]
    pub frecuencia_mhz: Option<f64>,
    #[serde(default = "activo_defecto")]
    pub activo: bool,
}

fn cada_defecto() -> u64 {
    1
}

fn activo_defecto() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Radio {
    pub args: String,
    pub tasa_hz: f64,
    pub ganancia_db: Option<f64>,
    pub asentamiento_ms: f64,
    /// Cristal del receptor. Una portadora fija en un múltiplo de la mitad de esta frecuencia
    /// casi siempre es una espuria del propio receptor, no algo del aire.
    pub cristal_mhz: Option<f64>,
    /// Id USB del receptor (`vendedor:producto`, como en `lsusb`). Con él `dogma` lo busca en el
    /// bus cuando se cae, para reiniciarlo por USB o decir que ya no está. Vacío = no mirar el bus.
    pub usb_id: String,
}

impl Default for Radio {
    fn default() -> Self {
        Radio {
            args: "driver=rtlsdr".into(),
            tasa_hz: 2_048_000.0,
            ganancia_db: Some(32.8),
            asentamiento_ms: 20.0,
            cristal_mhz: Some(28.8),
            usb_id: crate::recuperar::ID_POR_OMISION.into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Deteccion {
    pub umbral_db: f32,
    pub histeresis_db: f32,
    pub percentil_piso: f32,
    pub hueco_bins: usize,
    pub promedios: usize,
    pub integracion_ms: f64,
    pub anular_dc: bool,
}

impl Default for Deteccion {
    fn default() -> Self {
        Deteccion { umbral_db: 10.0, histeresis_db: 4.0, percentil_piso: 25.0, hueco_bins: 1, promedios: 16, integracion_ms: 10.0, anular_dc: true }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ignorada {
    pub mhz: f64,
    #[serde(default = "tolerancia_defecto")]
    pub tolerancia_khz: f64,
    #[serde(default)]
    pub nota: String,
}

fn tolerancia_defecto() -> f64 {
    10.0
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub nombre: String,
    #[serde(default)]
    pub titulo: String,
    pub inicio_mhz: f64,
    pub fin_mhz: f64,
    pub paso_khz: f64,
    pub resolucion_khz: f64,
    #[serde(default = "modulacion_defecto")]
    pub modulacion: String,
    #[serde(default = "prioridad_defecto")]
    pub prioridad: i32,
    #[serde(default)]
    pub fondo: bool,
    /// `false` = en este plan nunca se graba un segmento.
    #[serde(default = "activo_defecto")]
    pub grabar: bool,
    /// Con «seguir» encendido, el escáner se detiene en los contactos de este plan.
    #[serde(default)]
    pub seguir: bool,
}

fn modulacion_defecto() -> String {
    "desconocida".into()
}

fn prioridad_defecto() -> i32 {
    5
}

impl Plan {
    pub fn inicio_hz(&self) -> f64 {
        self.inicio_mhz * 1e6
    }
    pub fn fin_hz(&self) -> f64 {
        self.fin_mhz * 1e6
    }
    pub fn paso_hz(&self) -> f64 {
        self.paso_khz * 1e3
    }
    pub fn resolucion_hz(&self) -> f64 {
        self.resolucion_khz * 1e3
    }
}

impl Radio {
    /// El id USB ya leído; `None` si `usb_id` está vacío.
    pub fn id_usb(&self) -> Result<Option<crate::recuperar::IdUsb>> {
        if self.usb_id.trim().is_empty() {
            return Ok(None);
        }
        crate::recuperar::IdUsb::de_texto(&self.usb_id).map(Some).context("[radio] usb_id")
    }

    /// Si `hz` cae en un múltiplo de medio cristal (±30 ppm y 2 kHz), cuál.
    pub fn multiplo_del_cristal(&self, hz: f64) -> Option<f64> {
        let medio = self.cristal_mhz? * 1e6 / 2.0;
        let n = (hz / medio).round();
        (n >= 2.0 && (hz - n * medio).abs() <= 2000.0 + hz * 30e-6).then_some(n / 2.0)
    }
}

impl Config {
    pub fn leer(ruta: &Path) -> Result<Config> {
        let texto = std::fs::read_to_string(ruta)
            .with_context(|| format!("no se pudo leer {}. Pasa la ruta con --bandas <archivo>", ruta.display()))?;
        Config::de_texto(&texto).with_context(|| format!("{} no es válido", ruta.display()))
    }

    pub fn de_texto(texto: &str) -> Result<Config> {
        let cfg: Config = toml::from_str(texto)?;
        cfg.validar()?;
        Ok(cfg)
    }

    fn validar(&self) -> Result<()> {
        if self.planes.is_empty() {
            bail!("no hay ningún [[plan]]: agrega al menos uno");
        }
        if !(self.radio.tasa_hz > 0.0) {
            bail!("radio.tasa_hz debe ser mayor que 0");
        }
        self.radio.id_usb()?;
        if self.deteccion.promedios == 0 {
            bail!("deteccion.promedios debe ser al menos 1");
        }
        if !(0.0..=100.0).contains(&self.deteccion.percentil_piso) {
            bail!("deteccion.percentil_piso debe estar entre 0 y 100");
        }
        let mut vistos = std::collections::HashSet::new();
        for p in &self.planes {
            if !vistos.insert(p.nombre.as_str()) {
                bail!("plan «{}» está repetido", p.nombre);
            }
            if !(p.fin_mhz > p.inicio_mhz) {
                bail!("plan «{}»: fin_mhz debe ser mayor que inicio_mhz", p.nombre);
            }
            if !(p.paso_khz > 0.0) || !(p.resolucion_khz > 0.0) {
                bail!("plan «{}»: paso_khz y resolucion_khz deben ser mayores que 0", p.nombre);
            }
        }
        if !(self.grabacion.segundos > 0.0 && self.grabacion.segundos <= 30.0) {
            bail!("grabacion.segundos debe estar entre 0 y 30");
        }
        if self.anomalias.aprendizaje < 1 || self.anomalias.ausencia < 1 {
            bail!("anomalias.aprendizaje y anomalias.ausencia deben ser al menos 1");
        }
        let s = &self.seguir;
        if !(s.confirmar_s > 0.0 && s.espera_s > 0.0 && s.reposo_s >= 0.0) || !(s.max_s > s.confirmar_s) {
            bail!("seguir: confirmar_s y espera_s deben ser mayores que 0, y max_s mayor que confirmar_s");
        }
        if !(s.margen_db >= 0.0) {
            bail!("seguir.margen_db no puede ser negativo");
        }
        if !(0.0..=1.0).contains(&s.constante) {
            bail!("seguir.constante debe estar entre 0 y 1");
        }
        let mut turnos = std::collections::HashSet::new();
        for t in &self.turnos {
            if !turnos.insert(t.nombre.as_str()) {
                bail!("turno «{}» está repetido", t.nombre);
            }
            if !(t.segundos > 0.0) || t.cada == 0 {
                bail!("turno «{}»: segundos debe ser mayor que 0 y cada al menos 1", t.nombre);
            }
            if t.comando.trim().is_empty() {
                bail!("turno «{}»: falta el comando", t.nombre);
            }
        }
        let mut sondas = std::collections::HashSet::new();
        for s in &self.sondas {
            if !sondas.insert(s.nombre.as_str()) {
                bail!("sonda «{}» está repetida", s.nombre);
            }
            if s.comando.trim().is_empty() {
                bail!("sonda «{}»: falta el comando", s.nombre);
            }
            if !["panel", "completa"].contains(&self.agente.modo.as_str()) {
                bail!("[agente] modo debe ser «panel» o «completa» (vale «{}»)", self.agente.modo);
            }
            if s.caduca_rotativas_h.is_some_and(|h| !(h >= 0.0) || !h.is_finite()) {
                bail!("sonda «{}»: caduca_rotativas_h debe ser un número de horas, 0 o más (0 = no borrar nada)", s.nombre);
            }
        }
        Ok(())
    }

    /// Turnos activos que tocan en esta vuelta de barrido (la primera es la 1).
    pub fn turnos_de(&self, vuelta: u64) -> Vec<&Turno> {
        self.turnos.iter().filter(|t| t.activo && vuelta % t.cada == 0).collect()
    }

    /// Planes a correr: los nombrados, o todos los que no son de fondo. Mayor prioridad primero.
    pub fn elegir(&self, nombres: &[String]) -> Result<Vec<Plan>> {
        let mut elegidos: Vec<Plan> = if nombres.is_empty() {
            self.planes.iter().filter(|p| !p.fondo).cloned().collect()
        } else {
            let mut v = Vec::new();
            for n in nombres {
                match self.planes.iter().find(|p| &p.nombre == n) {
                    Some(p) => v.push(p.clone()),
                    None => bail!(
                        "no existe el plan «{}». Disponibles: {}",
                        n,
                        self.planes.iter().map(|p| p.nombre.as_str()).collect::<Vec<_>>().join(", ")
                    ),
                }
            }
            v
        };
        elegidos.sort_by_key(|p| -p.prioridad);
        Ok(elegidos)
    }

    /// Espectros que se promedian por salto con una FFT de `n` puntos: los que quepan en
    /// `integracion_ms`, y nunca menos que `promedios`.
    pub fn bloques(&self, n: usize) -> usize {
        let por_tiempo = (self.deteccion.integracion_ms / 1000.0 * self.radio.tasa_hz / n as f64).ceil() as usize;
        por_tiempo.max(self.deteccion.promedios)
    }

    pub fn esta_ignorada(&self, hz: f64) -> bool {
        self.ignoradas.iter().any(|i| (hz - i.mhz * 1e6).abs() <= i.tolerancia_khz * 1e3)
    }
}
