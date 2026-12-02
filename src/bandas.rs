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
    #[serde(default)]
    pub alerta: Alerta,
    /// Calibración y vigilancia de la ganancia por plan (SPEC-ganancia.md). Opcional entera.
    #[serde(default)]
    pub ganancia: AjusteGanancia,
    #[serde(default)]
    pub explorar: Explorar,
}

/// Ganancia pedida en `bandas.toml`: un número de dB o `"auto"` (se calibra sola por plan).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ganancia {
    Fija(f64),
    Auto,
}

impl<'de> Deserialize<'de> for Ganancia {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Cruda {
            Db(f64),
            Texto(String),
        }
        match Cruda::deserialize(d).map_err(|_| serde::de::Error::custom("ganancia_db debe ser un número de dB o \"auto\""))? {
            Cruda::Db(db) => Ok(Ganancia::Fija(db)),
            Cruda::Texto(t) if t.trim().eq_ignore_ascii_case("auto") => Ok(Ganancia::Auto),
            Cruda::Texto(t) => Err(serde::de::Error::custom(format!("ganancia_db = \"{t}\": debe ser un número de dB o \"auto\""))),
        }
    }
}

impl std::fmt::Display for Ganancia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ganancia::Fija(db) => write!(f, "{db:.1} dB"),
            Ganancia::Auto => write!(f, "auto"),
        }
    }
}

/// Cómo se calibra y se vigila la ganancia de los planes en `"auto"`. Todo tiene valor de fábrica:
/// un `bandas.toml` sin la sección `[ganancia]` funciona igual, y sin ningún `"auto"` nada de
/// esto se usa.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AjusteGanancia {
    /// dB que el piso de ruido de un plan puede quedar sobre el piso propio del receptor. Con el
    /// ruido de la antena 10 dB arriba del receptor, más ganancia ya no da sensibilidad: solo
    /// quita margen antes del recorte.
    pub objetivo_db: f64,
    /// Banda muerta alrededor del objetivo: se sube solo con el piso por debajo de
    /// `objetivo − histéresis` y se baja solo con el piso por encima de `objetivo + histéresis`.
    pub histeresis_db: f64,
    /// Barridos seguidos que debe durar la condición para subir o bajar por piso, y mínimo de
    /// barridos de un plan entre dos cambios suyos. El recorte no espera: baja en el acto.
    pub barridos: u32,
    /// Fracción de muestras en el tope del convertidor a partir de la cual se da por recortado.
    pub recorte_max: f64,
    /// Tras bajar un escalón, barridos del plan durante los que no se vuelve a la ganancia que
    /// se dejó: es lo que impide subir y bajar sin fin.
    pub veda_barridos: u32,
    /// `false` = se calibra al arrancar y ya no se toca.
    pub vigilar: bool,
    /// Piso propio del receptor, en dB respecto al tope. Sin la clave se mide al arrancar (el
    /// piso más bajo entre los planes con la ganancia mínima).
    pub piso_propio_db: Option<f64>,
    /// Horas que vale la ganancia guardada en la base: dentro de ese plazo se arranca con ella
    /// en vez de buscar otra vez. 0 = calibrar siempre.
    pub caduca_h: f64,
}

impl Default for AjusteGanancia {
    fn default() -> Self {
        AjusteGanancia { objetivo_db: 10.0, histeresis_db: 3.0, barridos: 3, recorte_max: 0.001, veda_barridos: 30, vigilar: true, piso_propio_db: None, caduca_h: 12.0 }
    }
}

/// Los siete canales protegidos para alertas tempranas (IFT, «Documento de Referencia», noviembre
/// de 2023; DOF del 4 de enero de 2021), 25 kHz cada uno.
pub const CANALES_ALERTA_MHZ: [f64; 7] = [162.400, 162.425, 162.450, 162.475, 162.500, 162.525, 162.550];

/// Escucha de los canales de alerta temprana (SPEC-alerta.md): cada tantas vueltas el receptor se
/// queda unos segundos en ellos, decodifica el encabezado SAME, detecta el tono de atención y
/// guarda la voz para pasarla a texto. Todo tiene valor de fábrica: un `bandas.toml` sin la
/// sección `[alerta]` funciona igual.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Alerta {
    pub activo: bool,
    /// Canal que se escucha, en MHz. Sin la clave: el más fuerte de los siete en ese momento.
    pub canal_mhz: Option<f64>,
    /// Lo que dura el turno de escucha dentro de la rotación.
    pub segundos: f64,
    /// El turno corre cada tantas vueltas de barrido.
    pub cada: u64,
    /// Si está, manda sobre `cada`: el turno corre cuando han pasado estos minutos desde la última
    /// escucha (y en la primera vuelta). Las vueltas duran distinto según lo que haya en el aire;
    /// con minutos se sabe cuánto tiempo se le quita al barrido.
    pub cada_min: Option<f64>,
    /// dB que la potencia de un canal debe rebasar al piso para darlo por portadora. Sin
    /// portadora no se demodula ni se guarda nada.
    pub umbral_db: f32,
    /// Lo más que dura un boletín (un WAV). Una emisora continua se parte en tramos así.
    pub max_boletin_s: f64,
    /// Un audio más corto que esto no se manda a transcribir.
    pub min_voz_s: f64,
    /// Tope de todos los WAV (van en `alerta/` dentro de la carpeta de capturas). Al llegar se borran los más viejos que no traen SAME ni tono; si
    /// aun así no cabe, se deja de guardar audio y se avisa.
    pub max_mb: f64,
    /// Programa de whisper.cpp. `~` es la carpeta del usuario.
    pub whisper: String,
    pub modelo: String,
    pub idioma: String,
    pub hilos: u32,
    /// Segundos que se le dan a una transcripción antes de matarla.
    pub tope_s: f64,
    /// Boletines que pueden esperar transcripción; los que traen SAME o tono pasan primero.
    pub cola_max: usize,
    /// Segundo decodificador SAME: recibe el sonido (16 bits, mono, 22050 Hz) por su entrada
    /// estándar. Vacío = solo el decodificador propio.
    pub multimon: String,
    /// Limpiar la voz que se guarda y se transcribe (`voz.rs`). El decodificador SAME y el
    /// detector de tono reciben siempre el sonido sin estos filtros. `false` = el WAV sale crudo.
    pub limpiar: bool,
    /// Deénfasis de FM angosta, en microsegundos (530 = esquina en 300 Hz, lo normal en VHF de
    /// voz). 0 = sin deénfasis. Si la voz sale opaca, la emisora no preenfatiza: bájalo o ponlo en 0.
    pub deenfasis_us: f64,
    /// Banda de voz que se conserva. `voz_min_hz = 0` quita el pasaaltos; `voz_max_hz` de 8000 o
    /// más, el pasabajos.
    pub voz_min_hz: f64,
    pub voz_max_hz: f64,
    /// Cuánto se baja, como mucho, lo que queda al nivel del ruido (reducción espectral suave).
    /// 0 = sin reducción de ruido.
    pub reduccion_db: f32,
    /// A dónde se lleva el pico de la voz al normalizar el volumen (dB respecto a la escala
    /// completa), y lo más que se puede subir para lograrlo.
    pub pico_dbfs: f32,
    pub ganancia_max_db: f32,
}

impl Default for Alerta {
    fn default() -> Self {
        Alerta {
            activo: true,
            canal_mhz: None,
            segundos: 20.0,
            cada: 6,
            cada_min: None,
            umbral_db: 6.0,
            max_boletin_s: 120.0,
            min_voz_s: 2.0,
            max_mb: 200.0,
            whisper: "~/opt/whisper.cpp/build/bin/whisper-cli".into(),
            modelo: "~/opt/whisper.cpp/models/ggml-small.bin".into(),
            idioma: "es".into(),
            hilos: 3,
            tope_s: 300.0,
            cola_max: 4,
            multimon: "multimon-ng -q -t raw -a EAS -".into(),
            limpiar: true,
            deenfasis_us: 530.0,
            voz_min_hz: 300.0,
            voz_max_hz: 3400.0,
            reduccion_db: 10.0,
            pico_dbfs: -3.0,
            ganancia_max_db: 24.0,
        }
    }
}

impl Alerta {
    /// El plan de barrido de los siete canales, para cuando `bandas.toml` no lo trae.
    pub fn plan() -> Plan {
        Plan {
            nombre: "alerta".into(),
            titulo: "Alerta temprana 162.400–162.550".into(),
            inicio_mhz: 162.3875,
            fin_mhz: 162.5625,
            paso_khz: 25.0,
            resolucion_khz: 6.25,
            modulacion: "nfm".into(),
            prioridad: 6,
            fondo: false,
            grabar: true,
            // El escáner no se detiene aquí por «seguir»: de estos canales se ocupa el turno de alerta.
            seguir: false,
            ganancia_db: None,
        }
    }

    /// ¿Es uno de los siete canales (±1 kHz)?
    pub fn canal(mhz: f64) -> Option<f64> {
        CANALES_ALERTA_MHZ.iter().copied().find(|c| (c - mhz).abs() < 0.001)
    }

    /// ¿Toca escuchar en esta vuelta de barrido (la primera es la 1)?
    pub fn toca(&self, vuelta: u64) -> bool {
        self.activo && self.cada > 0 && vuelta % self.cada == 0
    }

    /// Lo mismo, sabiendo cuánto hace de la última escucha (`None` = todavía ninguna). Con
    /// `cada_min` decide el tiempo; sin él, las vueltas.
    pub fn toca_ahora(&self, vuelta: u64, desde_la_ultima: Option<std::time::Duration>) -> bool {
        match self.cada_min {
            Some(min) => self.activo && desde_la_ultima.is_none_or(|d| d.as_secs_f64() >= min * 60.0),
            None => self.toca(vuelta),
        }
    }

    /// «cada 6 vueltas» o «cada 60 min», para mostrar.
    pub fn cada_texto(&self) -> String {
        match self.cada_min {
            Some(min) => format!("cada {min:.0} min"),
            None => format!("cada {} vueltas", self.cada),
        }
    }
}

/// Cambia un `~/` inicial por la carpeta del usuario.
pub fn expandir(ruta: &str) -> std::path::PathBuf {
    match (ruta.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(resto), Some(casa)) => Path::new(&casa).join(resto),
        _ => ruta.into(),
    }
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
    /// Ganancia de todos los planes que no traen la suya: un número de dB (fija) o `"auto"`
    /// (cada plan se calibra solo). Sin la clave: el control automático del chip, que mueve el
    /// piso entre saltos y por eso no se recomienda.
    pub ganancia_db: Option<Ganancia>,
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
            ganancia_db: Some(Ganancia::Fija(32.8)),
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
    /// Ganancia de este plan: un número de dB o `"auto"`. Sin la clave vale la de `[radio]`.
    #[serde(default)]
    pub ganancia_db: Option<Ganancia>,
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
    /// Ganancia con la que se abre el receptor: la global si es un número; con `"auto"`, una
    /// intermedia mientras cada plan recibe la suya; `None` = control automático del chip.
    pub fn ganancia_al_abrir(&self) -> Option<f64> {
        self.ganancia_db.map(|g| match g {
            Ganancia::Fija(db) => db,
            Ganancia::Auto => crate::ganancia::ARRANQUE_DB,
        })
    }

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
        let mut cfg: Config = toml::from_str(texto)?;
        // Un bandas.toml anterior a la escucha de alertas no trae su plan: se agrega aquí para
        // que los siete canales salgan en el barrido sin tocar ese archivo.
        if cfg.alerta.activo && !cfg.planes.is_empty() && !cfg.planes.iter().any(|p| p.nombre == "alerta") {
            cfg.planes.push(Alerta::plan());
        }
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
            if let Some(Ganancia::Fija(db)) = p.ganancia_db {
                if !(-20.0..=120.0).contains(&db) {
                    bail!("plan «{}»: ganancia_db debe ser un número de dB razonable (vale {db}) o \"auto\"", p.nombre);
                }
            }
        }
        if let Some(Ganancia::Fija(db)) = self.radio.ganancia_db {
            if !(-20.0..=120.0).contains(&db) {
                bail!("[radio] ganancia_db debe ser un número de dB razonable (vale {db}) o \"auto\"");
            }
        }
        let g = &self.ganancia;
        if !(g.objetivo_db >= 0.0 && g.objetivo_db <= 40.0) || !(g.histeresis_db >= 0.0 && g.histeresis_db <= 20.0) {
            bail!("[ganancia] objetivo_db debe estar entre 0 y 40, e histeresis_db entre 0 y 20");
        }
        if g.barridos == 0 || !(g.recorte_max > 0.0 && g.recorte_max < 1.0) || !(g.caduca_h >= 0.0) {
            bail!("[ganancia] barridos debe ser al menos 1; recorte_max, una fracción entre 0 y 1; caduca_h, 0 o más");
        }
        if g.piso_propio_db.is_some_and(|p| !(-120.0..=0.0).contains(&p)) {
            bail!("[ganancia] piso_propio_db va en dB respecto al tope del convertidor: entre -120 y 0");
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
        let a = &self.alerta;
        if a.cada_min.is_some_and(|m| !(m > 0.0 && m <= 1440.0)) {
            bail!("[alerta] cada_min debe estar entre 0 y 1440 minutos (un día)");
        }
        if !(a.segundos > 0.0 && a.segundos <= 3600.0) || a.cada == 0 {
            bail!("[alerta] segundos debe estar entre 0 y 3600, y cada ser al menos 1");
        }
        if a.canal_mhz.is_some_and(|m| Alerta::canal(m).is_none()) {
            bail!("[alerta] canal_mhz debe ser uno de los siete canales: {}", CANALES_ALERTA_MHZ.map(|c| format!("{c:.3}")).join(", "));
        }
        if !(a.max_boletin_s >= 5.0 && a.min_voz_s >= 0.0 && a.max_mb >= 0.0 && a.tope_s > 0.0) || a.hilos == 0 {
            bail!("[alerta] max_boletin_s debe ser al menos 5; min_voz_s y max_mb, 0 o más; tope_s mayor que 0 e hilos al menos 1");
        }
        if !(a.umbral_db > 0.0) {
            bail!("[alerta] umbral_db debe ser mayor que 0");
        }
        if !((0.0..=5000.0).contains(&a.deenfasis_us) && a.voz_min_hz >= 0.0 && a.voz_max_hz >= a.voz_min_hz + 500.0) {
            bail!("[alerta] deenfasis_us debe estar entre 0 y 5000, y voz_max_hz quedar al menos 500 Hz arriba de voz_min_hz (de fábrica: 530, 300 y 3400)");
        }
        if !((0.0..=30.0).contains(&a.reduccion_db) && (-40.0..=0.0).contains(&a.pico_dbfs) && (0.0..=60.0).contains(&a.ganancia_max_db)) {
            bail!("[alerta] reduccion_db debe estar entre 0 y 30, pico_dbfs entre -40 y 0, y ganancia_max_db entre 0 y 60 (de fábrica: 10, -3 y 24)");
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

/// Modo exploración (SPEC-explorar.md): el agente del deck busca señales por su cuenta un rato,
/// las graba con `deck escuchar`, las analiza y deja un informe. Nunca arranca sola. Todo tiene
/// valor de fábrica: un `bandas.toml` sin la sección `[explorar]` funciona igual.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Explorar {
    /// Planes cuya voz sí se puede pasar a texto: emisiones públicas por naturaleza. De todo lo
    /// demás (radios de dos vías, enlaces) solo se anotan metadatos.
    pub transcribir: Vec<String>,
    /// Planes cuyas escuchas grabadas se pueden oír (WAV por la web, la app y `dogma-remoto`).
    /// `["*"]` (de fábrica) = todos. Una escucha que el análisis marca `privada` se entrega solo si
    /// `oir_privadas` (ver abajo).
    pub escuchar: Vec<String>,
    /// ¿Se pueden reproducir las escuchas que el análisis marca como comunicación privada? Sí de
    /// fábrica por decisión del usuario (2026-12-02); van con la etiqueta «COMUNICACIÓN PRIVADA».
    /// Aun así nunca se transcriben ni se decodifican, y al agente solo le llegan metadatos.
    pub oir_privadas: bool,
    /// Lo que dura una exploración si no se dice (el tope es `MAX_MINUTOS_EXPLORAR`).
    pub minutos: f64,
    /// Tope de turnos del agente en una exploración.
    pub max_turnos: u32,
    /// Carpeta de las escuchas a pedido. `~` es la carpeta del usuario.
    pub directorio: String,
    /// Tope de todo lo que hay en esa carpeta. Al llegar se borran las escuchas más viejas que
    /// ningún informe cita; si aun así no cabe, no se graba y se avisa.
    pub max_mb: f64,
    /// Segundos de una escucha si no se dice (el tope es `MAX_SEGUNDOS_ESCUCHA`).
    pub segundos: f64,
}

/// Lo más que dura una exploración, se pida lo que se pida.
pub const MAX_MINUTOS_EXPLORAR: f64 = 120.0;
/// Lo más que dura una escucha angosta; la ancha (256 kS/s) se queda en `MAX_SEGUNDOS_ANCHA`.
pub const MAX_SEGUNDOS_ESCUCHA: f64 = 120.0;
pub const MAX_SEGUNDOS_ANCHA: f64 = 30.0;

impl Default for Explorar {
    fn default() -> Self {
        Explorar {
            transcribir: vec!["fm".into(), "alerta".into()],
            escuchar: vec!["*".into()],
            oir_privadas: true,
            minutos: 20.0,
            max_turnos: 150,
            directorio: "~/dogma/escucha".into(),
            max_mb: 300.0,
            segundos: 20.0,
        }
    }
}

impl Explorar {
    /// ¿Se pueden oír las escuchas de este plan? `*` en la lista = todos. Sin plan, solo con `*`.
    /// (Lo privado se niega aparte, con el análisis de cada escucha.)
    pub fn plan_audible(&self, plan: Option<&str>) -> bool {
        self.escuchar.iter().any(|p| p == "*") || plan.is_some_and(|plan| self.escuchar.iter().any(|p| p == plan))
    }
}

impl Config {
    /// El plan al que pertenece una frecuencia: el más angosto que la contiene («todo» no cuenta
    /// si hay otro). `None` = ninguno la cubre.
    pub fn plan_de(&self, mhz: f64) -> Option<&Plan> {
        self.planes.iter().filter(|p| p.inicio_mhz <= mhz && mhz <= p.fin_mhz).min_by(|a, b| (a.fin_mhz - a.inicio_mhz).total_cmp(&(b.fin_mhz - b.inicio_mhz)))
    }

    /// ¿Se puede pasar a texto la voz de esta frecuencia? Solo si su plan está en `[explorar] transcribir`.
    pub fn transcribible(&self, mhz: f64) -> bool {
        self.plan_de(mhz).is_some_and(|p| self.explorar.transcribir.iter().any(|t| *t == p.nombre))
    }
}
