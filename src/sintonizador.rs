//! Sintonizador manual: el dial que mueve la frecuencia a mano sobre la señal fija, la búsqueda
//! de la siguiente señal dentro del plan y las memorias (las propias, en `memorias.toml`, y las
//! automáticas, que salen de lo que el barrido ya encontró). Aquí no hay nada gráfico. Solo
//! recepción: una memoria es una frecuencia, un modo y un nombre. Diseño en SPEC-seguir.md,
//! «Sintonizador manual».

use crate::bandas::{Config, Plan};
use crate::barrido::{barrer, geometria};
use crate::catalogo::{Catalogo, Grupo, Senal, RANGO_RECEPTOR_MHZ};
use crate::detector::detectar;
use crate::fuente::FuenteIq;
use crate::seleccion::Oferta;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Tamaños del paso del dial, en kHz.
pub const PASOS_KHZ: [f64; 7] = [1.0, 5.0, 6.25, 12.5, 25.0, 100.0, 1000.0];
/// El paso con el que arranca el dial (25 kHz).
pub const PASO_INICIAL: usize = 4;
/// Tope del silenciador, en dB sobre el piso, y de cuánto en cuánto se mueve.
pub const SILENCIADOR_MAX_DB: f32 = 40.0;
pub const SILENCIADOR_PASO_DB: f32 = 2.0;
/// Memorias propias que se guardan y automáticas que se muestran, como mucho.
pub const MAX_PROPIAS: usize = 200;
pub const MAX_AUTOMATICAS: usize = 60;
/// Dos memorias a menos de esto son la misma frecuencia.
const MISMA_MHZ: f64 = 0.002;

/// Cómo se escucha lo que marca el dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Escucha {
    /// El modo del plan que cubre la frecuencia.
    #[default]
    Auto,
    Am,
    /// FM angosta.
    Nfm,
    /// FM ancha.
    Wfm,
}

impl Escucha {
    /// Auto → AM → FM angosta → FM ancha → auto.
    pub fn siguiente(self) -> Escucha {
        match self {
            Escucha::Auto => Escucha::Am,
            Escucha::Am => Escucha::Nfm,
            Escucha::Nfm => Escucha::Wfm,
            Escucha::Wfm => Escucha::Auto,
        }
    }

    pub fn rotulo(self) -> &'static str {
        match self {
            Escucha::Auto => "AUTO",
            Escucha::Am => "AM",
            Escucha::Nfm => "FM ANGOSTA",
            Escucha::Wfm => "FM ANCHA",
        }
    }

    /// El modo por su nombre corto (el de `memorias.toml`): auto, am, nfm, wfm.
    pub fn de_nombre(nombre: &str) -> Option<Escucha> {
        match nombre {
            "auto" => Some(Escucha::Auto),
            "am" => Some(Escucha::Am),
            "nfm" => Some(Escucha::Nfm),
            "wfm" => Some(Escucha::Wfm),
            _ => None,
        }
    }

    /// El modo que le toca a un plan por su modulación; lo que no es voz ni radiodifusión, auto.
    pub fn de_modulacion(modulacion: &str) -> Escucha {
        match modulacion.to_lowercase().as_str() {
            "wfm" => Escucha::Wfm,
            "nfm" | "fm" => Escucha::Nfm,
            "am" => Escucha::Am,
            _ => Escucha::Auto,
        }
    }

    /// (modulación, ancho en kHz) con que se arma la señal fija; el ancho decide la ventana.
    fn senal(self) -> Option<(&'static str, f64)> {
        match self {
            Escucha::Auto => None,
            Escucha::Am => Some(("am", 10.0)),
            Escucha::Nfm => Some(("nfm", 12.5)),
            Escucha::Wfm => Some(("wfm", 200.0)),
        }
    }
}

fn redondear(mhz: f64) -> f64 {
    (mhz * 1e6).round() / 1e6
}

fn en_rango(mhz: f64) -> bool {
    mhz.is_finite() && mhz >= RANGO_RECEPTOR_MHZ.0 && mhz <= RANGO_RECEPTOR_MHZ.1
}

/// El dial: dónde está, con qué paso, cómo se escucha y lo que se va tecleando.
#[derive(Debug, Clone, PartialEq)]
pub struct Dial {
    /// El muro está en el sintonizador (la señal fija la pone el dial).
    pub activo: bool,
    pub mhz: f64,
    /// Índice en `PASOS_KHZ`.
    pub paso: usize,
    pub modo: Escucha,
    /// dB sobre el piso por debajo de los cuales no suena. Cero = abierto (suena siempre).
    pub silenciador_db: f32,
    /// La frecuencia que se está tecleando (dígitos y un punto), hasta Enter.
    pub tecleo: String,
    /// Lo último que hay que decirle a quien gira el dial (tope, frecuencia mal tecleada, búsqueda).
    pub aviso: Option<String>,
    /// Búsqueda pedida al motor: +1 hacia arriba, −1 hacia abajo.
    pub busqueda: Option<i8>,
    /// El motor está buscando.
    pub buscando: bool,
}

impl Dial {
    pub fn nuevo(mhz: f64) -> Dial {
        Dial { activo: false, mhz: redondear(mhz), paso: PASO_INICIAL, modo: Escucha::Auto, silenciador_db: 0.0, tecleo: String::new(), aviso: None, busqueda: None, buscando: false }
    }

    pub fn paso_khz(&self) -> f64 {
        PASOS_KHZ[self.paso.min(PASOS_KHZ.len() - 1)]
    }

    /// Gira el dial `pasos` pasos (negativo = hacia abajo). Se detiene en la orilla del receptor.
    pub fn mover(&mut self, pasos: i64) {
        let pedida = self.mhz + pasos as f64 * self.paso_khz() / 1e3;
        self.tecleo.clear();
        self.aviso = (!en_rango(pedida)).then(|| format!("TOPE DEL RECEPTOR: sintoniza de {} a {} MHz", RANGO_RECEPTOR_MHZ.0, RANGO_RECEPTOR_MHZ.1));
        self.mhz = redondear(pedida.clamp(RANGO_RECEPTOR_MHZ.0, RANGO_RECEPTOR_MHZ.1));
    }

    /// Agranda (+1) o achica (−1) el paso.
    pub fn cambiar_paso(&mut self, cuanto: i64) {
        self.paso = (self.paso as i64 + cuanto).clamp(0, PASOS_KHZ.len() as i64 - 1) as usize;
    }

    /// Una tecla de la frecuencia: dígito, punto o coma. Lo demás no entra.
    pub fn teclear(&mut self, c: char) {
        let c = if c == ',' { '.' } else { c };
        let cabe = self.tecleo.chars().count() < 10;
        if cabe && (c.is_ascii_digit() || (c == '.' && !self.tecleo.contains('.'))) {
            self.tecleo.push(c);
            self.aviso = None;
        }
    }

    pub fn borrar(&mut self) {
        self.tecleo.pop();
    }

    /// Enter: va a la frecuencia tecleada. Mal tecleada o fuera del receptor se ignora con aviso
    /// y el dial conserva su lugar. Devuelve si se movió.
    pub fn confirmar(&mut self) -> bool {
        let texto = std::mem::take(&mut self.tecleo);
        if texto.is_empty() {
            return false;
        }
        match texto.parse::<f64>() {
            Ok(mhz) => self.ir(mhz).is_ok(),
            Err(_) => {
                self.aviso = Some(format!("«{texto}» no es una frecuencia: teclea MHz con punto, p. ej. 96.1"));
                false
            }
        }
    }

    /// Va directo a una frecuencia. Fuera del receptor no se mueve y deja el aviso.
    pub fn ir(&mut self, mhz: f64) -> Result<(), String> {
        if !en_rango(mhz) {
            let aviso = format!("{mhz} MHz está fuera de lo que sintoniza el receptor ({} a {} MHz)", RANGO_RECEPTOR_MHZ.0, RANGO_RECEPTOR_MHZ.1);
            self.aviso = Some(aviso.clone());
            return Err(aviso);
        }
        self.mhz = redondear(mhz);
        self.aviso = None;
        self.tecleo.clear();
        Ok(())
    }

    pub fn rotar_modo(&mut self) {
        self.modo = self.modo.siguiente();
    }

    /// Sube (+1) o baja (−1) el silenciador.
    pub fn silenciador(&mut self, cuanto: i64) {
        self.silenciador_db = (self.silenciador_db + cuanto as f32 * SILENCIADOR_PASO_DB).clamp(0.0, SILENCIADOR_MAX_DB);
    }

    /// ¿Se calla el sonido con este nivel sobre el piso?
    pub fn calla(&self, sobre_piso_db: f32) -> bool {
        self.silenciador_db > 0.0 && !(sobre_piso_db >= self.silenciador_db)
    }

    /// La señal fija que corresponde al dial: la frecuencia, y la modulación y el ancho del modo
    /// elegido (en auto, los del plan que la cubre; fuera de todo plan se deduce al oír).
    pub fn senal(&self, oferta: &Oferta) -> Senal {
        let (modulacion, ancho_khz) = match self.modo.senal() {
            Some((m, a)) => (m.to_string(), a),
            None => match oferta.plan_de(self.mhz) {
                Some(p) => match Escucha::de_modulacion(&p.modulacion).senal() {
                    Some((m, a)) => (m.to_string(), a),
                    None => (p.modulacion.clone(), p.paso_khz.clamp(12.5, 200.0)),
                },
                None => ("desconocida".to_string(), 25.0),
            },
        };
        Senal { mhz: self.mhz, nombre: "Sintonizador".into(), indicativo: String::new(), modulacion, ancho_khz, nota: String::new(), confirmada: false }
    }
}

// --------------------------------------------------------------------------- búsqueda

/// Busca la siguiente señal que rebase el umbral dentro del plan que cubre `desde_hz`, hacia
/// arriba (`direccion` > 0) o hacia abajo, barriendo de ahí a la orilla del plan. Devuelve su
/// frecuencia en la rejilla del plan, o por qué no hay a dónde ir (el dial se queda donde está).
/// El error de fuera es del receptor.
pub fn buscar(fuente: &mut dyn FuenteIq, cfg: &Config, desde_hz: f64, direccion: i8) -> Result<Result<f64, String>> {
    let Some(plan) = cfg.planes.iter().filter(|p| !p.fondo && p.inicio_hz() <= desde_hz && desde_hz <= p.fin_hz()).min_by(|a, b| (a.fin_mhz - a.inicio_mhz).total_cmp(&(b.fin_mhz - b.inicio_mhz))) else {
        return Ok(Err(format!("{:.4} MHz no cae en ningún plan de bandas.toml: no hay dónde buscar. Gira el dial a una banda", desde_hz / 1e6)));
    };
    let arriba = direccion > 0;
    let hacia = if arriba { "arriba" } else { "abajo" };
    let paso = plan.paso_hz();
    let (inicio, fin) = if arriba { (desde_hz + paso / 2.0, plan.fin_hz()) } else { (plan.inicio_hz(), desde_hz - paso / 2.0) };
    if fin - inicio < paso {
        return Ok(Err(format!("el dial ya está en la orilla de {hacia} del plan {}", plan.nombre)));
    }
    let tramo = Plan { inicio_mhz: inicio / 1e6, fin_mhz: fin / 1e6, ..plan.clone() };
    let g = geometria(&tramo, fuente.tasa());
    let espectro = barrer(fuente, &tramo, &cfg.deteccion, cfg.bloques(g.n))?;
    let canal = |hz: f64| (hz / paso).round() * paso;
    let candidatos = detectar(&espectro, &cfg.deteccion)
        .into_iter()
        .filter(|c| c.centro_hz >= inicio && c.centro_hz <= fin && !cfg.esta_ignorada(c.centro_hz))
        // Lo que todavía es la señal en la que está el dial (su falda) no cuenta.
        .filter(|c| (c.centro_hz - desde_hz).abs() > paso.max(c.ancho_hz / 2.0) && (canal(c.centro_hz) - desde_hz).abs() >= paso / 2.0)
        .map(|c| canal(c.centro_hz));
    let hallada = if arriba { candidatos.min_by(f64::total_cmp) } else { candidatos.max_by(f64::total_cmp) };
    Ok(hallada.ok_or_else(|| format!("no hay otra señal sobre el umbral hacia {hacia} en el plan {}", plan.nombre)))
}

// --------------------------------------------------------------------------- memorias propias

/// Una memoria propia: lo que el usuario guardó. El nombre es opcional y lo escribe él.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memoria {
    pub mhz: f64,
    #[serde(default)]
    pub modo: Escucha,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nombre: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchivoMemorias {
    #[serde(default, rename = "memoria")]
    memorias: Vec<Memoria>,
}

/// Las memorias propias y su archivo (`memorias.toml`).
#[derive(Debug, Clone, PartialEq)]
pub struct Memorias {
    pub ruta: PathBuf,
    /// Ordenadas por frecuencia.
    pub lista: Vec<Memoria>,
    /// El archivo existe pero no se pudo leer o no es válido: no se pisa hasta que se arregle.
    pub ilegible: Option<String>,
}

impl Memorias {
    /// Sin archivo no hay memorias (lo normal la primera vez). Un archivo dañado no detiene
    /// nada: queda anotado en `ilegible` y no se escribe encima.
    pub fn leer(ruta: &Path) -> Memorias {
        let vacias = |ilegible| Memorias { ruta: ruta.to_path_buf(), lista: Vec::new(), ilegible };
        let texto = match std::fs::read_to_string(ruta) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return vacias(None),
            Err(e) => return vacias(Some(format!("no se pudo leer {}: {e}", ruta.display()))),
        };
        match toml::from_str::<ArchivoMemorias>(&texto) {
            Ok(a) if a.memorias.iter().all(|m| en_rango(m.mhz)) => {
                let mut m = vacias(None);
                m.lista = a.memorias;
                m.ordenar();
                m
            }
            Ok(_) => vacias(Some(format!("{} trae una frecuencia fuera del receptor", ruta.display()))),
            Err(e) => vacias(Some(format!("{} no es válido: {}", ruta.display(), e.message()))),
        }
    }

    fn ordenar(&mut self) {
        self.lista.sort_by(|a, b| a.mhz.total_cmp(&b.mhz));
        self.lista.dedup_by(|b, a| (a.mhz - b.mhz).abs() < MISMA_MHZ);
    }

    pub fn posicion(&self, mhz: f64) -> Option<usize> {
        self.lista.iter().position(|m| (m.mhz - mhz).abs() < MISMA_MHZ)
    }

    /// Guarda una memoria (o reemplaza la de esa misma frecuencia) y escribe el archivo. Si no
    /// se pudo escribir, la lista queda como estaba.
    pub fn guardar(&mut self, memoria: Memoria) -> Result<()> {
        self.editable()?;
        if !en_rango(memoria.mhz) {
            anyhow::bail!("{} MHz está fuera de lo que sintoniza el receptor", memoria.mhz);
        }
        let antes = self.lista.clone();
        match self.posicion(memoria.mhz) {
            Some(i) => self.lista[i] = memoria,
            None if self.lista.len() >= MAX_PROPIAS => anyhow::bail!("ya hay {MAX_PROPIAS} memorias propias: borra alguna (X) antes de guardar otra"),
            None => self.lista.push(memoria),
        }
        self.ordenar();
        self.escribir().inspect_err(|_| self.lista = antes)
    }

    /// Borra la memoria de esa frecuencia. Devuelve si había una.
    pub fn borrar(&mut self, mhz: f64) -> Result<bool> {
        self.editable()?;
        let Some(i) = self.posicion(mhz) else { return Ok(false) };
        let antes = self.lista.clone();
        self.lista.remove(i);
        self.escribir().inspect_err(|_| self.lista = antes)?;
        Ok(true)
    }

    fn editable(&self) -> Result<()> {
        match &self.ilegible {
            Some(m) => anyhow::bail!("{m}. No se escribe encima: corrígelo o renómbralo y vuelve a abrir el sintonizador"),
            None => Ok(()),
        }
    }

    /// A un temporal y se renombra, para no dejar el archivo a medias.
    fn escribir(&self) -> Result<()> {
        let texto = format!(
            "# Memorias propias del sintonizador de dogma (tecla G). Se puede editar a mano:\n# mhz, modo (auto | am | nfm | wfm) y un nombre opcional.\n{}",
            toml::to_string(&ArchivoMemorias { memorias: self.lista.clone() })?
        );
        if let Some(carpeta) = self.ruta.parent().filter(|c| !c.as_os_str().is_empty()) {
            std::fs::create_dir_all(carpeta).with_context(|| format!("no se pudo crear {}", carpeta.display()))?;
        }
        let mut temporal = self.ruta.as_os_str().to_owned();
        temporal.push(".tmp");
        let temporal = PathBuf::from(temporal);
        std::fs::write(&temporal, texto).with_context(|| format!("no se pudo escribir {}", temporal.display()))?;
        std::fs::rename(&temporal, &self.ruta).with_context(|| format!("no se pudo dejar {}", self.ruta.display()))
    }

    /// Las memorias propias como grupo «MEMORIAS» del menú de señales (tecla M). Sin memorias no hay grupo.
    pub fn grupo(&self) -> Option<Grupo> {
        if self.lista.is_empty() {
            return None;
        }
        let senales = self
            .lista
            .iter()
            .map(|m| {
                let (modulacion, ancho_khz) = m.modo.senal().map_or(("desconocida".to_string(), 25.0), |(mo, a)| (mo.to_string(), a));
                let nombre = if m.nombre.trim().is_empty() { format!("Memoria {:.4}", m.mhz) } else { m.nombre.clone() };
                Senal { mhz: m.mhz, nombre, indicativo: String::new(), modulacion, ancho_khz, nota: "Memoria propia del sintonizador (memorias.toml).".into(), confirmada: true }
            })
            .collect();
        Some(Grupo { nombre: "memorias".into(), titulo: "Memorias propias del sintonizador".into(), senales })
    }
}

/// El catálogo con el grupo «MEMORIAS» al día (se quita si ya no hay memorias).
pub fn catalogo_con_memorias(catalogo: &mut Catalogo, memorias: &Memorias) {
    catalogo.grupos.retain(|g| g.nombre != "memorias");
    catalogo.grupos.extend(memorias.grupo());
}

// --------------------------------------------------------------------------- memorias automáticas

/// Cómo se ordenan las memorias automáticas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orden {
    /// Las más vistas primero; a igual número de veces, la más reciente.
    #[default]
    MasVistas,
    Frecuencia,
    Recientes,
}

impl Orden {
    pub fn siguiente(self) -> Orden {
        match self {
            Orden::MasVistas => Orden::Frecuencia,
            Orden::Frecuencia => Orden::Recientes,
            Orden::Recientes => Orden::MasVistas,
        }
    }

    pub fn rotulo(self) -> &'static str {
        match self {
            Orden::MasVistas => "MÁS VISTAS",
            Orden::Frecuencia => "FRECUENCIA",
            Orden::Recientes => "RECIENTES",
        }
    }
}

/// Una memoria automática: un contacto que el barrido ya encontró (tabla `contactos` de la base).
#[derive(Debug, Clone, PartialEq)]
pub struct Automatica {
    /// En la rejilla de su plan.
    pub mhz: f64,
    pub plan: String,
    /// Deducido de la modulación del plan.
    pub modo: Escucha,
    /// El del catálogo, si la señal está en él; si no, vacío.
    pub nombre: String,
    /// Cómo la clasificó el barrido (y su huella, si se grabó).
    pub clase: String,
    pub veces: i64,
    pub ultima_vez: i64,
    pub snr_max_db: f64,
}

/// Las memorias automáticas: los contactos de la base, sin lo ignorado (`[[ignorada]]`), sin las
/// espurias del propio receptor (múltiplos de su cristal) y sin lo que `excluida` diga (lo que
/// «seguir» ya dio por portadora constante en esta sesión). Con `plan`, solo las de ese plan.
/// Como mucho `MAX_AUTOMATICAS`, ya en el orden pedido. Sin base (`--sin-registro`) no hay
/// lista y se dice por qué. La base se abre en solo lectura.
pub fn automaticas(base: Option<&Path>, cfg: &Config, catalogo: &Catalogo, excluida: &dyn Fn(f64) -> bool, plan: Option<&str>, orden: Orden, ahora: i64) -> Result<Vec<Automatica>, String> {
    let Some(base) = base else {
        return Err("sin base (se corre con --sin-registro o con una fuente de prueba): no hay memorias del barrido".into());
    };
    if !base.exists() {
        return Err(format!("todavía no existe la base {}: las memorias del barrido aparecen cuando haya contactos", base.display()));
    }
    let filtro = crate::explorar::Filtro { plan: plan.map(str::to_string), cuantos: 200, ..Default::default() };
    let contactos = crate::explorar::contactos(base, &filtro, ahora).map_err(|e| format!("no se pudo leer la base: {e:#}"))?;
    let mut lista: Vec<Automatica> = contactos
        .into_iter()
        .filter(|c| en_rango(c.mhz))
        .filter(|c| !cfg.esta_ignorada(c.mhz * 1e6) && cfg.radio.multiplo_del_cristal(c.mhz * 1e6).is_none() && !excluida(c.mhz * 1e6))
        .map(|c| {
            let modulacion = cfg.planes.iter().find(|p| p.nombre == c.plan).map(|p| p.modulacion.as_str()).unwrap_or("");
            Automatica {
                mhz: c.mhz,
                modo: Escucha::de_modulacion(modulacion),
                nombre: catalogo.buscar(c.mhz * 1e6).map(|s| s.nombre.clone()).unwrap_or_default(),
                clase: match &c.huella {
                    Some(h) => format!("{} · {h}", c.clase),
                    None => c.clase.clone(),
                },
                plan: c.plan,
                veces: c.veces,
                ultima_vez: c.ultima_vez,
                snr_max_db: c.snr_max_db,
            }
        })
        .collect();
    // Primero las más útiles: de ahí sale el tope. Luego, el orden pedido.
    lista.sort_by(|a, b| b.veces.cmp(&a.veces).then(b.ultima_vez.cmp(&a.ultima_vez)).then(a.mhz.total_cmp(&b.mhz)));
    lista.truncate(MAX_AUTOMATICAS);
    match orden {
        Orden::MasVistas => {}
        Orden::Frecuencia => lista.sort_by(|a, b| a.mhz.total_cmp(&b.mhz)),
        Orden::Recientes => lista.sort_by(|a, b| b.ultima_vez.cmp(&a.ultima_vez).then(a.mhz.total_cmp(&b.mhz))),
    }
    Ok(lista)
}

/// Un renglón de la lista de memorias del sintonizador.
#[derive(Debug, Clone, PartialEq)]
pub struct Renglon {
    pub mhz: f64,
    pub modo: Escucha,
    pub nombre: String,
    /// Propia (de `memorias.toml`) o automática (del barrido).
    pub propia: bool,
    /// Solo en las automáticas.
    pub plan: String,
    pub veces: i64,
}

/// De dónde salen las memorias y lo que se necesita para armarlas.
#[derive(Debug, Clone)]
pub struct Fuentes {
    /// `memorias.toml`.
    pub propias: PathBuf,
    /// La base de contactos. `None` = se corre sin registro.
    pub base: Option<PathBuf>,
    pub cfg: Config,
}

/// La lista de memorias del sintonizador: las propias primero y luego las automáticas, con el
/// orden y el filtro de plan elegidos, y el cursor con el que se recorren.
#[derive(Debug, Clone)]
pub struct Lista {
    pub fuentes: Fuentes,
    pub propias: Memorias,
    pub automaticas: Vec<Automatica>,
    /// Por qué no hay automáticas (sin base, base ilegible).
    pub aviso: Option<String>,
    pub orden: Orden,
    /// Solo las automáticas de este plan. `None` = todos.
    pub plan: Option<String>,
    pub cursor: Option<usize>,
    /// La lista se ve en pantalla.
    pub visible: bool,
}

impl Lista {
    pub fn nueva(fuentes: Fuentes) -> Lista {
        let propias = Memorias::leer(&fuentes.propias);
        Lista { fuentes, propias, automaticas: Vec::new(), aviso: None, orden: Orden::default(), plan: None, cursor: None, visible: false }
    }

    /// Vuelve a leer `memorias.toml` y a consultar la base. Se llama al abrir el sintonizador y
    /// al pedirlo; nunca en cada cuadro.
    pub fn refrescar(&mut self, catalogo: &Catalogo, excluida: &dyn Fn(f64) -> bool, ahora: i64) {
        self.propias = Memorias::leer(&self.fuentes.propias);
        self.consultar(catalogo, excluida, ahora);
    }

    fn consultar(&mut self, catalogo: &Catalogo, excluida: &dyn Fn(f64) -> bool, ahora: i64) {
        match automaticas(self.fuentes.base.as_deref(), &self.fuentes.cfg, catalogo, excluida, self.plan.as_deref(), self.orden, ahora) {
            Ok(a) => (self.automaticas, self.aviso) = (a, None),
            Err(e) => (self.automaticas, self.aviso) = (Vec::new(), Some(e)),
        }
        self.cursor = None;
    }

    /// Cambia el orden de las automáticas y las vuelve a consultar.
    pub fn rotar_orden(&mut self, catalogo: &Catalogo, excluida: &dyn Fn(f64) -> bool, ahora: i64) {
        self.orden = self.orden.siguiente();
        self.consultar(catalogo, excluida, ahora);
    }

    /// Filtro por plan: todos → cada plan de `bandas.toml` que no es de fondo → todos.
    pub fn rotar_plan(&mut self, catalogo: &Catalogo, excluida: &dyn Fn(f64) -> bool, ahora: i64) {
        let planes: Vec<&str> = self.fuentes.cfg.planes.iter().filter(|p| !p.fondo).map(|p| p.nombre.as_str()).collect();
        self.plan = match &self.plan {
            None => planes.first().map(|p| p.to_string()),
            Some(actual) => planes.iter().position(|p| p == actual).and_then(|i| planes.get(i + 1)).map(|p| p.to_string()),
        };
        self.consultar(catalogo, excluida, ahora);
    }

    /// Las propias y, después, las automáticas que no sean ya una propia.
    pub fn renglones(&self) -> Vec<Renglon> {
        let propias = self.propias.lista.iter().map(|m| Renglon { mhz: m.mhz, modo: m.modo, nombre: m.nombre.clone(), propia: true, plan: String::new(), veces: 0 });
        let autos = self.automaticas.iter().filter(|a| self.propias.posicion(a.mhz).is_none()).map(|a| Renglon {
            mhz: a.mhz,
            modo: a.modo,
            nombre: if a.nombre.is_empty() { a.clase.clone() } else { a.nombre.clone() },
            propia: false,
            plan: a.plan.clone(),
            veces: a.veces,
        });
        propias.chain(autos).collect()
    }

    /// Pasa a la memoria siguiente (o anterior), con vuelta. Devuelve a cuál hay que sintonizar.
    pub fn recorrer(&mut self, pasos: i64) -> Option<Renglon> {
        let r = self.renglones();
        if r.is_empty() {
            return None;
        }
        let n = r.len() as i64;
        let i = match self.cursor {
            Some(i) => (i as i64 + pasos).rem_euclid(n),
            None if pasos >= 0 => 0,
            None => n - 1,
        } as usize;
        self.cursor = Some(i);
        Some(r[i].clone())
    }

    /// Deja el cursor en la memoria de esta frecuencia, si la hay (para marcarla al girar el dial).
    pub fn seguir_dial(&mut self, mhz: f64) {
        self.cursor = self.renglones().iter().position(|r| (r.mhz - mhz).abs() < MISMA_MHZ);
    }

    /// Guarda la frecuencia del dial como memoria propia. Si es una automática, la «fija»: pasa a
    /// propias con su nombre y ya no depende de la base. Devuelve lo que hay que decir.
    pub fn guardar(&mut self, mhz: f64, modo: Escucha, nombre_catalogo: Option<&str>) -> Result<String> {
        let auto = self.automaticas.iter().find(|a| (a.mhz - mhz).abs() < MISMA_MHZ).cloned();
        let ya = self.propias.posicion(mhz).map(|i| self.propias.lista[i].nombre.clone());
        let nombre = ya.clone().filter(|n| !n.is_empty()).or(nombre_catalogo.map(str::to_string)).or(auto.as_ref().map(|a| a.nombre.clone())).unwrap_or_default();
        let modo = if modo == Escucha::Auto { auto.as_ref().map_or(modo, |a| a.modo) } else { modo };
        self.propias.guardar(Memoria { mhz: redondear(mhz), modo, nombre })?;
        self.seguir_dial(mhz);
        Ok(format!(
            "MEMORIA {} · {mhz:.4} MHz · {} (el nombre se edita en {})",
            if ya.is_some() { "ACTUALIZADA" } else if auto.is_some() { "FIJADA" } else { "GUARDADA" },
            modo.rotulo(),
            self.propias.ruta.display()
        ))
    }

    /// Borra la memoria propia de esta frecuencia.
    pub fn borrar(&mut self, mhz: f64) -> Result<String> {
        let borrada = self.propias.borrar(mhz)?;
        self.seguir_dial(mhz);
        Ok(if borrada { format!("MEMORIA BORRADA · {mhz:.4} MHz (G la guarda de nuevo)") } else { format!("no hay una memoria propia en {mhz:.4} MHz: X solo borra las propias") })
    }
}
