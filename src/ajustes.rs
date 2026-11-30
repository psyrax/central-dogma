//! Ajustes que se cambian desde la pantalla (tecla C) y se guardan en `ajustes.toml`.
//! Aquí no hay nada gráfico: lo guardado, los valores en uso, los renglones del menú, la detección
//! de salidas de audio y el tono de prueba. Diseño en SPEC-ajustes.md.

use crate::audio::{Destino, Salida, TASA_AUDIO, VOLUMEN_MAX};
use crate::bandas::Config;
use crate::seleccion::{Oferta, Seleccion};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ROTACION_MAX_S: f64 = 120.0;
pub const UMBRAL_DB: (f32, f32) = (3.0, 30.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Idioma {
    Japones,
    Ingles,
}

/// Lo que el usuario cambió. Lo que no aparece sigue saliendo de `bandas.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ajustes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_salida: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_volumen: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotacion_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idioma: Option<Idioma>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub umbral_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grabar: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seguir: Option<bool>,
    /// Planes que se barren. Sin la clave: todos los que no son de fondo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planes: Option<Vec<String>>,
    /// Turnos de decodificador que corren (`alerta` es la alerta temprana). Sin la clave: los activos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turnos: Option<Vec<String>>,
}

impl Ajustes {
    /// Sin archivo no hay ajustes: es lo normal la primera vez.
    pub fn leer(ruta: &Path) -> Result<Ajustes> {
        let texto = match std::fs::read_to_string(ruta) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Ajustes::default()),
            Err(e) => return Err(e).with_context(|| format!("no se pudo leer {}", ruta.display())),
        };
        toml::from_str(&texto).with_context(|| format!("{} no es válido: corrígelo o bórralo (se vuelve a crear desde la pantalla, tecla C)", ruta.display()))
    }

    /// Escribe a un temporal y renombra, para no dejar el archivo a medias.
    pub fn guardar(&self, ruta: &Path) -> Result<()> {
        let texto = format!("# Ajustes de dogma. Los escribe la pantalla (tecla C); lo que falta sale de bandas.toml.\n{}", toml::to_string(self)?);
        let mut temporal = ruta.as_os_str().to_owned();
        temporal.push(".tmp");
        let temporal = PathBuf::from(temporal);
        std::fs::write(&temporal, texto).with_context(|| format!("no se pudo escribir {}", temporal.display()))?;
        std::fs::rename(&temporal, ruta).with_context(|| format!("no se pudo dejar {}", ruta.display()))
    }
}

/// Los valores en uso.
#[derive(Debug, Clone, PartialEq)]
pub struct Vigentes {
    /// `""` = la del sistema; `alsa:<pcm>` o `pipewire:<sink>`.
    pub salida: String,
    pub volumen: u8,
    /// Cero = no rota.
    pub rotacion_s: f64,
    pub idioma: Idioma,
    pub umbral_db: f32,
    pub grabar: bool,
    /// El escáner se detiene solo en los contactos de los planes con `seguir = true`.
    pub seguir: bool,
    /// Qué planes y turnos se barren (se elige en «BANDAS A BARRER»).
    pub seleccion: Seleccion,
}

impl Vigentes {
    /// Lo que dice `bandas.toml`, más lo que no vive ahí.
    pub fn de(cfg: &Config, rotacion_s: f64) -> Vigentes {
        Vigentes {
            salida: cfg.audio.salida.clone(),
            volumen: cfg.audio.volumen.min(VOLUMEN_MAX),
            rotacion_s,
            idioma: Idioma::Japones,
            umbral_db: cfg.deteccion.umbral_db,
            grabar: cfg.grabacion.activo,
            seguir: cfg.seguir.activo,
            seleccion: Seleccion::default(),
        }
    }

    /// Con lo guardado encima, ya dentro de sus límites.
    pub fn con(&self, a: &Ajustes) -> Vigentes {
        Vigentes {
            salida: a.audio_salida.clone().unwrap_or_else(|| self.salida.clone()),
            volumen: a.audio_volumen.unwrap_or(self.volumen).min(VOLUMEN_MAX),
            rotacion_s: a.rotacion_s.filter(|r| r.is_finite()).map_or(self.rotacion_s, |r| r.clamp(0.0, ROTACION_MAX_S)),
            idioma: a.idioma.unwrap_or(self.idioma),
            umbral_db: a.umbral_db.filter(|u| u.is_finite()).map_or(self.umbral_db, |u| u.clamp(UMBRAL_DB.0, UMBRAL_DB.1)),
            grabar: a.grabar.unwrap_or(self.grabar),
            seguir: a.seguir.unwrap_or(self.seguir),
            // Tal cual: quien conoce bandas.toml (el arranque) quita los nombres que ya no existen.
            seleccion: if a.planes.is_some() || a.turnos.is_some() { Seleccion { planes: a.planes.clone(), turnos: a.turnos.clone() } } else { self.seleccion.clone() },
        }
    }

    /// Deja la configuración del motor con estos valores.
    pub fn aplicar(&self, cfg: &mut Config) {
        cfg.audio.salida = self.salida.clone();
        cfg.audio.volumen = self.volumen;
        cfg.deteccion.umbral_db = self.umbral_db;
        cfg.grabacion.activo = self.grabar;
        cfg.seguir.activo = self.seguir;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fila {
    Salida,
    Volumen,
    Probar,
    Rotacion,
    Idioma,
    Umbral,
    Grabar,
    Seguir,
    Bandas,
    Sintonizador,
    Restablecer,
}

pub const FILAS: [Fila; 11] =
    [Fila::Salida, Fila::Volumen, Fila::Probar, Fila::Rotacion, Fila::Idioma, Fila::Umbral, Fila::Grabar, Fila::Seguir, Fila::Bandas, Fila::Sintonizador, Fila::Restablecer];

impl Fila {
    pub fn titulo(self) -> &'static str {
        match self {
            Fila::Salida => "SALIDA DE AUDIO",
            Fila::Volumen => "VOLUMEN",
            Fila::Probar => "PROBAR SALIDA",
            Fila::Rotacion => "ROTACIÓN DE PANTALLAS",
            Fila::Idioma => "SEGUNDO IDIOMA",
            Fila::Umbral => "UMBRAL DE DETECCIÓN",
            Fila::Grabar => "GRABAR SEÑALES NUEVAS",
            Fila::Seguir => "SEGUIR CONTACTOS",
            Fila::Bandas => "BANDAS A BARRER",
            Fila::Sintonizador => "SINTONIZADOR MANUAL",
            Fila::Restablecer => "RESTABLECER",
        }
    }

    pub fn ayuda(self) -> &'static str {
        match self {
            Fila::Salida => "Por dónde suena la señal fija. «Sistema» sigue a la salida predeterminada del escritorio. Las bocinas Bluetooth y las tarjetas USB aparecen aquí cuando están conectadas. Si el sonido está encendido, cambia al momento.",
            Fila::Volumen => "De 0 a 10. Es el mismo que se cambia con + y − en la pantalla de la señal fija.",
            Fila::Probar => "Enter manda un tono de un segundo por la salida elegida. Sirve para comprobar que suena sin tener una señal en el aire.",
            Fila::Rotacion => "Segundos que dura cada pantalla antes de pasar a la siguiente. En 0 no rota: se cambia con las flechas.",
            Fila::Idioma => "El idioma de los rótulos secundarios. El japonés necesita una fuente del sistema; si no la hay se usa inglés.",
            Fila::Umbral => "Decibeles sobre el piso de ruido para dar una señal por presente. Más bajo ve señales débiles y también más ruido. Aplica desde el siguiente plan del barrido.",
            Fila::Grabar => "Al aparecer una señal nueva se guardan unos segundos de IQ para medirla. Apagado solo se anota que apareció. Aplica desde el siguiente plan.",
            Fila::Seguir => "Como un escáner de mano: al encontrar una señal en las bandas de voz (aérea, aficionados, marino, FRS) el receptor se queda en ella mientras haya señal y vuelve a barrer cuando calla. B la salta; X la excluye hasta cerrar. Lo que nunca calla se excluye solo. Aplica desde el siguiente plan.",
            Fila::Bandas => "Enter abre la lista de planes y turnos para elegir cuáles se barren, con los modos rápidos TODO, SOLO AVIONES y SOLO ALERTAS. Aplica al empezar la siguiente vuelta, sin reiniciar.",
            Fila::Sintonizador => "Enter abre el sintonizador (también con la tecla S): el receptor deja de barrer y la frecuencia se mueve a mano con las flechas o tecleándola. Tiene búsqueda de la siguiente señal, silenciador y memorias. B vuelve a barrer.",
            Fila::Restablecer => "Enter borra lo guardado y vuelve a los valores de bandas.toml.",
        }
    }

    /// Se ejecuta con Enter en vez de cambiarse con las flechas.
    pub fn es_accion(self) -> bool {
        matches!(self, Fila::Probar | Fila::Bandas | Fila::Sintonizador | Fila::Restablecer)
    }
}

/// Una salida de audio detectada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dispositivo {
    pub id: String,
    pub nombre: String,
}

/// Las entradas `sysdefault:CARD=…` de `aplay -L`: la salida propia de cada tarjeta, con sus
/// conversiones. No se usa `plughw:` porque el HDMI de la Pi pide tramas IEC958 que solo arma la
/// configuración de la tarjeta (medido el 2026-11-29: `/usr/share/alsa/cards/vc4-hdmi.conf`).
pub fn de_aplay(texto: &str) -> Vec<Dispositivo> {
    let mut lineas = texto.lines().peekable();
    let mut salida = Vec::new();
    while let Some(linea) = lineas.next() {
        if linea.starts_with(char::is_whitespace) || !linea.starts_with("sysdefault:CARD=") {
            continue;
        }
        let descripcion = lineas.peek().filter(|l| l.starts_with(char::is_whitespace)).map(|l| l.trim()).unwrap_or("");
        let tarjeta = descripcion.split(',').next().unwrap_or("").trim();
        let nombre = if tarjeta.is_empty() { linea.trim().trim_start_matches("sysdefault:CARD=") } else { tarjeta };
        salida.push(Dispositivo { id: format!("alsa:{}", linea.trim()), nombre: format!("{nombre} · directo") });
    }
    salida
}

/// Las salidas de PipeWire (`pactl -f json list sinks`). La salida nula no cuenta.
pub fn de_pactl(json: &str) -> Vec<Dispositivo> {
    let Ok(serde_json::Value::Array(sinks)) = serde_json::from_str(json) else { return Vec::new() };
    sinks
        .iter()
        .filter_map(|s| {
            let nombre = s.get("name")?.as_str()?;
            if nombre == "auto_null" {
                return None;
            }
            let descripcion = s.get("description").and_then(|d| d.as_str()).filter(|d| !d.is_empty()).unwrap_or(nombre);
            Some(Dispositivo { id: format!("pipewire:{nombre}"), nombre: descripcion.to_string() })
        })
        .collect()
}

/// Pregunta al sistema qué salidas hay. Lo que no esté instalado simplemente no aporta nada.
pub fn detectar() -> Vec<Dispositivo> {
    let correr = |programa: &str, args: &[&str]| {
        Command::new(programa).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let mut d = correr("pactl", &["-f", "json", "list", "sinks"]).map(|t| de_pactl(&t)).unwrap_or_default();
    d.extend(correr("aplay", &["-L"]).map(|t| de_aplay(&t)).unwrap_or_default());
    d
}

/// Cómo se llama una salida en la pantalla.
pub fn nombre_salida(id: &str, dispositivos: &[Dispositivo]) -> String {
    if id.is_empty() {
        return "Sistema (predeterminada)".into();
    }
    match dispositivos.iter().find(|d| d.id == id) {
        Some(d) => d.nombre.clone(),
        None => format!("{} (no conectada)", id.split_once(':').map_or(id, |(_, n)| n)),
    }
}

fn entre_comillas(s: &str) -> Result<String> {
    if s.is_empty() || s.contains('\'') || s.chars().any(char::is_control) {
        bail!("el nombre de la salida de audio «{s}» no es válido. Elige otra en AJUSTES (tecla C)");
    }
    Ok(format!("'{s}'"))
}

/// El comando que reproduce PCM crudo (16 bits, mono, 48 kHz) por una salida. `base` es el de
/// `[audio] comando`, que se usa tal cual para la salida del sistema.
pub fn comando_de(salida: &str, base: &str) -> Result<String> {
    if salida.is_empty() {
        return Ok(base.to_string());
    }
    match salida.split_once(':') {
        Some(("alsa", pcm)) => Ok(format!("aplay -q -D {} -t raw -f S16_LE -r {TASA_AUDIO} -c 1 -", entre_comillas(pcm)?)),
        Some(("pipewire", sink)) => {
            Ok(format!("paplay --raw --format=s16le --rate={TASA_AUDIO} --channels=1 --latency-msec=100 --device={}", entre_comillas(sink)?))
        }
        _ => bail!("no sé reproducir por la salida «{salida}» (se esperaba alsa:… o pipewire:…). Elige otra en AJUSTES (tecla C)"),
    }
}

/// El destino del sonido para una salida. Un WAV de prueba no depende de ella.
pub fn destino_para(base: &Destino, salida: &str) -> Result<Destino> {
    Ok(match base {
        Destino::Comando(c) => Destino::Comando(comando_de(salida, c)?),
        Destino::Wav(r) => Destino::Wav(r.clone()),
    })
}

/// Un tono de 880 Hz de un segundo. Espera a que el reproductor termine para saber si falló.
pub fn probar(destino: &Destino) -> Result<()> {
    let tasa = TASA_AUDIO as f32;
    let n = TASA_AUDIO as usize;
    let borde = n / 50;
    let pcm: Vec<i16> = (0..n)
        .map(|i| {
            // Entra y sale suave para que no truene.
            let rampa = (i.min(n - 1 - i) as f32 / borde as f32).min(1.0);
            ((std::f32::consts::TAU * 880.0 * i as f32 / tasa).sin() * 0.25 * rampa * i16::MAX as f32) as i16
        })
        .collect();
    let mut salida = Salida::abrir(destino)?;
    for parte in pcm.chunks(4800) {
        salida.escribir(parte)?;
    }
    salida.terminar()
}

/// Cómo va el tono de prueba.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Prueba {
    #[default]
    Nada,
    Sonando,
    Bien,
    Fallo(String),
}

/// El menú de ajustes: en qué renglón está, qué vale cada cosa y dónde se guarda.
#[derive(Debug, Clone)]
pub struct Panel {
    pub ruta: PathBuf,
    pub guardados: Ajustes,
    /// Los valores sin ajustes, para «restablecer».
    pub base: Vigentes,
    pub vigentes: Vigentes,
    pub fila: usize,
    pub dispositivos: Vec<Dispositivo>,
    /// El comando de `[audio]` para la salida del sistema.
    pub comando_audio: String,
    /// Por qué no se pudo guardar el último cambio.
    pub aviso: Option<String>,
    /// Los planes y turnos que existen, para «BANDAS A BARRER».
    pub oferta: Oferta,
    /// La lista de bandas está abierta, con el cursor en este renglón (ver `items`).
    pub lista: Option<usize>,
    /// Por qué no se aceptó el último cambio de la lista (dejaría todo apagado).
    pub aviso_lista: Option<String>,
}

/// Un modo rápido de «BANDAS A BARRER»: un atajo que pone la selección equivalente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rapido {
    Todo,
    Aviones,
    Alertas,
}

impl Rapido {
    pub fn titulo(self) -> &'static str {
        match self {
            Rapido::Todo => "TODO",
            Rapido::Aviones => "SOLO AVIONES",
            Rapido::Alertas => "SOLO ALERTAS",
        }
    }
}

/// Un renglón de la lista de bandas: los planes, los modos rápidos y los turnos, en ese orden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// Índice en `oferta.planes`.
    Plan(usize),
    Modo(Rapido),
    /// Índice en `oferta.turnos`.
    Turno(usize),
}

impl Panel {
    pub fn nuevo(ruta: PathBuf, guardados: Ajustes, base: Vigentes, vigentes: Vigentes, comando_audio: String) -> Panel {
        Panel { ruta, guardados, base, vigentes, fila: 0, dispositivos: Vec::new(), comando_audio, aviso: None, oferta: Oferta::default(), lista: None, aviso_lista: None }
    }

    pub fn actual(&self) -> Fila {
        FILAS[self.fila.min(FILAS.len() - 1)]
    }

    /// Sube o baja de renglón, con vuelta.
    pub fn mover(&mut self, pasos: i64) {
        self.fila = (self.fila as i64 + pasos).rem_euclid(FILAS.len() as i64) as usize;
    }

    /// Las salidas entre las que se elige: la del sistema, las detectadas y la guardada si ya no está.
    pub fn salidas(&self) -> Vec<String> {
        let mut ids = vec![String::new()];
        ids.extend(self.dispositivos.iter().map(|d| d.id.clone()));
        if !ids.contains(&self.vigentes.salida) {
            ids.push(self.vigentes.salida.clone());
        }
        ids
    }

    /// El valor de un renglón, como se muestra.
    pub fn texto(&self, fila: Fila) -> String {
        let v = &self.vigentes;
        match fila {
            Fila::Salida => nombre_salida(&v.salida, &self.dispositivos),
            Fila::Volumen => format!("{}/{}", v.volumen, VOLUMEN_MAX),
            Fila::Probar => "ENTER".into(),
            Fila::Rotacion if v.rotacion_s <= 0.0 => "NO ROTA".into(),
            Fila::Rotacion => format!("{:.0} s", v.rotacion_s),
            Fila::Idioma => if v.idioma == Idioma::Japones { "JAPONÉS" } else { "INGLÉS" }.into(),
            Fila::Umbral => format!("+{:.0} dB", v.umbral_db),
            Fila::Grabar => if v.grabar { "SÍ" } else { "NO" }.into(),
            Fila::Seguir => if v.seguir { "SÍ" } else { "NO" }.into(),
            Fila::Bandas => self.oferta.resumen(&v.seleccion).unwrap_or_else(|| "TODO".into()),
            Fila::Sintonizador => "ENTER".into(),
            Fila::Restablecer => "ENTER".into(),
        }
    }

    /// Cambia el renglón actual. Devuelve si cambió algo.
    pub fn cambiar(&mut self, paso: i64) -> bool {
        self.cambiar_fila(self.actual(), paso)
    }

    /// Cambia un renglón un paso hacia arriba o hacia abajo y lo guarda. Devuelve si cambió algo.
    pub fn cambiar_fila(&mut self, fila: Fila, paso: i64) -> bool {
        let antes = self.vigentes.clone();
        let ids = self.salidas();
        let v = &mut self.vigentes;
        match fila {
            Fila::Salida => {
                let i = ids.iter().position(|id| *id == v.salida).unwrap_or(0) as i64;
                v.salida = ids[(i + paso).rem_euclid(ids.len() as i64) as usize].clone();
                self.guardados.audio_salida = Some(v.salida.clone());
            }
            Fila::Volumen => {
                v.volumen = (v.volumen as i64 + paso).clamp(0, VOLUMEN_MAX as i64) as u8;
                self.guardados.audio_volumen = Some(v.volumen);
            }
            Fila::Rotacion => {
                v.rotacion_s = ((v.rotacion_s / 5.0).round() * 5.0 + 5.0 * paso as f64).clamp(0.0, ROTACION_MAX_S);
                self.guardados.rotacion_s = Some(v.rotacion_s);
            }
            Fila::Idioma => {
                v.idioma = if v.idioma == Idioma::Japones { Idioma::Ingles } else { Idioma::Japones };
                self.guardados.idioma = Some(v.idioma);
            }
            Fila::Umbral => {
                v.umbral_db = (v.umbral_db.round() + paso as f32).clamp(UMBRAL_DB.0, UMBRAL_DB.1);
                self.guardados.umbral_db = Some(v.umbral_db);
            }
            Fila::Grabar => {
                v.grabar = !v.grabar;
                self.guardados.grabar = Some(v.grabar);
            }
            Fila::Seguir => {
                v.seguir = !v.seguir;
                self.guardados.seguir = Some(v.seguir);
            }
            Fila::Probar | Fila::Bandas | Fila::Sintonizador | Fila::Restablecer => return false,
        }
        if self.vigentes == antes {
            return false;
        }
        self.guardar();
        true
    }

    /// Olvida lo guardado y vuelve a los valores de `bandas.toml`.
    pub fn restablecer(&mut self) {
        self.guardados = Ajustes::default();
        self.vigentes = self.base.clone();
        self.guardar();
    }

    /// Con los planes y turnos de `bandas.toml`, para que «BANDAS A BARRER» tenga qué listar.
    pub fn con_oferta(mut self, oferta: Oferta) -> Panel {
        self.oferta = oferta;
        self
    }

    /// Los renglones de la lista de bandas, en el orden del cursor.
    pub fn items(&self) -> Vec<Item> {
        let planes = (0..self.oferta.planes.len()).map(Item::Plan);
        let modos = [Rapido::Todo, Rapido::Aviones, Rapido::Alertas].map(Item::Modo);
        planes.chain(modos).chain((0..self.oferta.turnos.len()).map(Item::Turno)).collect()
    }

    pub fn abrir_lista(&mut self) {
        self.lista = Some(0);
        self.aviso_lista = None;
    }

    pub fn cerrar_lista(&mut self) {
        self.lista = None;
        self.aviso_lista = None;
    }

    /// El renglón bajo el cursor de la lista de bandas.
    pub fn item(&self) -> Option<Item> {
        let items = self.items();
        self.lista.map(|i| items[i.min(items.len() - 1)])
    }

    /// Sube o baja en la lista de bandas, con vuelta.
    pub fn mover_lista(&mut self, pasos: i64) {
        let n = self.items().len() as i64;
        if let Some(i) = self.lista.as_mut() {
            *i = (*i as i64 + pasos).rem_euclid(n) as usize;
        }
    }

    /// Salta entre la columna de los planes y la de modos y turnos.
    pub fn saltar_columna(&mut self) {
        let planes = self.oferta.planes.len();
        if let Some(i) = self.lista.as_mut() {
            *i = if *i < planes { planes } else { 0 };
        }
    }

    /// ¿Está marcado este renglón? Un modo rápido lo está si la selección es justo la suya.
    pub fn marcado(&self, item: Item) -> bool {
        let sel = &self.vigentes.seleccion;
        match item {
            Item::Plan(i) => sel.plan(&self.oferta.planes[i].nombre),
            Item::Turno(i) => sel.turno(&self.oferta.turnos[i].nombre, self.oferta.turnos[i].de_fabrica),
            Item::Modo(Rapido::Todo) => sel.es_todo(),
            Item::Modo(Rapido::Aviones) => self.oferta.solo_aviones().is_ok_and(|s| self.oferta.normalizar(&s).0 == *sel),
            Item::Modo(Rapido::Alertas) => self.oferta.solo_alertas().is_ok_and(|s| self.oferta.normalizar(&s).0 == *sel),
        }
    }

    /// Enter o espacio en la lista: marca o desmarca el plan o el turno, o pone el modo rápido.
    /// Devuelve si la selección cambió.
    pub fn marcar(&mut self) -> bool {
        let Some(item) = self.item() else { return false };
        let sel = &self.vigentes.seleccion;
        let nueva = match item {
            Item::Plan(i) => Ok(self.oferta.alternar_plan(sel, &self.oferta.planes[i].nombre)),
            Item::Turno(i) => Ok(self.oferta.alternar_turno(sel, &self.oferta.turnos[i].nombre)),
            Item::Modo(m) => self.modo(m),
        };
        self.poner(nueva)
    }

    fn modo(&self, modo: Rapido) -> Result<Seleccion, String> {
        match modo {
            Rapido::Todo => Ok(Seleccion::default()),
            Rapido::Aviones => self.oferta.solo_aviones(),
            Rapido::Alertas => self.oferta.solo_alertas(),
        }
    }

    /// Pone un modo rápido. Devuelve si la selección cambió.
    pub fn modo_rapido(&mut self, modo: Rapido) -> bool {
        let nueva = self.modo(modo);
        self.poner(nueva)
    }

    /// Atajo: marca todos los planes (`true`) o ninguno. Los turnos no se tocan.
    pub fn todas(&mut self, todas: bool) -> bool {
        let nueva = Seleccion { planes: if todas { None } else { Some(Vec::new()) }, turnos: self.vigentes.seleccion.turnos.clone() };
        self.poner(Ok(nueva))
    }

    /// Deja la selección nueva y la guarda. La que apagaría todo se rechaza con aviso y se
    /// conserva la anterior.
    fn poner(&mut self, nueva: Result<Seleccion, String>) -> bool {
        let nueva = match nueva.map(|n| self.oferta.normalizar(&n).0) {
            Ok(n) if self.oferta.vacia(&n) => Err("NO SE PUEDE DEJAR TODO APAGADO: se conserva la selección anterior.".to_string()),
            otra => otra,
        };
        match nueva {
            Err(aviso) => {
                self.aviso_lista = Some(aviso);
                false
            }
            Ok(n) => {
                self.aviso_lista = None;
                if n == self.vigentes.seleccion {
                    return false;
                }
                (self.guardados.planes, self.guardados.turnos) = (n.planes.clone(), n.turnos.clone());
                self.vigentes.seleccion = n;
                self.guardar();
                true
            }
        }
    }

    fn guardar(&mut self) {
        self.aviso = self.guardados.guardar(&self.ruta).err().map(|e| format!("{e:#}"));
    }

    /// El destino del tono de prueba: siempre el reproductor, por la salida elegida.
    pub fn destino_prueba(&self) -> Result<Destino> {
        Ok(Destino::Comando(comando_de(&self.vigentes.salida, &self.comando_audio)?))
    }
}
