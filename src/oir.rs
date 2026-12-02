//! Oír las escuchas grabadas (`deck escuchar`, el modo exploración): de IQ SigMF a sonido, para
//! la web, la app del teléfono y `dogma-remoto`. Solo recepción: se lee lo que ya está en disco.
//!
//! **Regla de la casa: de lo ajeno solo metadatos.** Una escucha se entrega como audio solo si
//! 1. su plan está en `[explorar] escuchar` (de fábrica `["*"]`: todos), y
//! 2. el análisis de `escucha` NO la marca `privada` (radio de dos vías: voz en FM angosta, con o
//!    sin subtono). Esto vale siempre, diga lo que diga la lista.
//!
//! Si no, se niega con «comunicación privada: solo metadatos» y el porqué. El servidor MCP no
//! entrega audio de ninguna clase.

use crate::audio::Modo;
use crate::bandas::{Config, Explorar};
use crate::catalogo::{Catalogo, Senal};
use crate::escucha;
use std::path::{Path, PathBuf};

/// El principio de todo «no» por privacidad (la app y la web lo muestran con un candado).
pub const PRIVADA: &str = "comunicación privada: solo metadatos";
/// Lo más grande que se demodula o se analiza para oír: 64 MB (4 min angosta, 1 min ancha).
pub const MAX_BYTES: u64 = 64 << 20;
/// Desde esta tasa la escucha es «ancha» (256 kS/s; la angosta es de 64 kS/s).
const TASA_ANCHA_MINIMA: f64 = 150_000.0;

/// Por qué no se oye.
#[derive(Debug, Clone, PartialEq)]
pub enum Negado {
    /// Ese nombre no está en la carpeta (o no es un nombre de escucha): 404.
    NoHay(String),
    /// La regla de privacidad: 403.
    Privada(String),
    /// No se puede demodular (digital, dañada, demasiado grande): 422.
    Imposible(String),
}

impl Negado {
    pub fn mensaje(&self) -> &str {
        match self {
            Negado::NoHay(m) | Negado::Privada(m) | Negado::Imposible(m) => m,
        }
    }
}

/// ¿Puede ser el nombre de una escucha? Letras, dígitos, punto, guion y guion bajo, sin punto al
/// principio y terminado en `.sigmf-data`: no cabe ni una barra ni un `..`.
pub fn nombre_valido(nombre: &str) -> bool {
    nombre.len() <= 96 && nombre.ends_with(".sigmf-data") && !nombre.starts_with('.') && nombre.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// La regla 1 (el plan). `None` = pasa.
pub fn negado_por_plan(cfg: &Explorar, plan: Option<&str>) -> Option<String> {
    (!cfg.plan_audible(plan)).then(|| format!("{PRIVADA} (el plan «{}» no está en [explorar] escuchar)", plan.unwrap_or("desconocido")))
}

/// La regla 2 (el análisis). `None` = pasa.
pub fn negado_por_analisis(cfg: &Explorar, privada: bool, probable: &str) -> Option<String> {
    (privada && !cfg.oir_privadas).then(|| format!("{PRIVADA} (el análisis dice: {probable}; [explorar] oir_privadas = false)"))
}

/// Cómo se demodula: la modulación del plan en `bandas.toml`; si el plan no la dice, la del
/// catálogo o la que sugiere el ancho. `None` = digital (no hay sonido que sacar).
pub fn modo(cfg: Option<&Config>, catalogo: &Catalogo, plan: Option<&str>, hz: f64, ancha: bool) -> Option<Modo> {
    let del_plan = cfg.zip(plan).and_then(|(c, plan)| c.planes.iter().find(|p| p.nombre == plan)).map(|p| p.modulacion.to_lowercase());
    match del_plan.as_deref() {
        Some("digital") => return None,
        Some("wfm") => return Some(Modo::Wfm),
        Some("nfm" | "fm") => return Some(Modo::Nfm),
        Some("am") => return Some(Modo::Am),
        _ => {}
    }
    match catalogo.buscar(hz) {
        Some(s) => Modo::de(s),
        None => Modo::de(&Senal::manual(hz / 1e6, if ancha { 200.0 } else { 12.5 })),
    }
}

pub fn es_ancha(tasa_hz: f64) -> bool {
    tasa_hz >= TASA_ANCHA_MINIMA
}

/// Busca `nombre` en la carpeta de escuchas: tiene que estar, letra por letra, en su listado, y
/// sus dos archivos (`.sigmf-data` y `.sigmf-meta`) dentro de la carpeta (un enlace hacia afuera
/// no pasa). Devuelve la ruta real del `.sigmf-data`.
pub fn buscar(dir: &Path, nombre: &str) -> Result<PathBuf, Negado> {
    let no_hay = || Negado::NoHay("esa escucha no está (los nombres salen del listado de escuchas)".into());
    if !nombre_valido(nombre) {
        return Err(no_hay());
    }
    let en_listado = std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name().to_str() == Some(nombre));
    if !en_listado {
        return Err(no_hay());
    }
    let datos = crate::explorar::dentro_de_escuchas(dir, nombre).map_err(|_| no_hay())?;
    let meta = crate::explorar::dentro_de_escuchas(dir, &format!("{}.sigmf-meta", nombre.trim_end_matches(".sigmf-data"))).map_err(|_| no_hay())?;
    if datos.with_extension("sigmf-meta") != meta {
        return Err(no_hay());
    }
    Ok(datos)
}

/// Todo el camino para quien no tiene el análisis guardado (`dogma --ctl-escucha`): busca, lee,
/// aplica las dos reglas y demodula a 48 kHz.
pub fn oir(dir: &Path, nombre: &str, cfg: Option<&Config>, catalogo: &Catalogo) -> Result<(Modo, Vec<i16>), Negado> {
    let datos = buscar(dir, nombre)?;
    let bytes = std::fs::metadata(&datos).map(|m| m.len()).unwrap_or(0);
    if bytes > MAX_BYTES {
        return Err(Negado::Imposible(format!("pesa {} MB y se oye hasta {} MB", bytes >> 20, MAX_BYTES >> 20)));
    }
    let (mut entrada, origen) = escucha::leer_sigmf(&datos).map_err(|_| Negado::Imposible("no es SigMF ci16_le o sus metadatos no traen tasa y frecuencia".into()))?;
    let por_defecto = Explorar::default();
    let explorar = cfg.map(|c| &c.explorar).unwrap_or(&por_defecto);
    if let Some(m) = negado_por_plan(explorar, origen.plan.as_deref()) {
        return Err(Negado::Privada(m));
    }
    if entrada.objetivo_hz.is_none() {
        entrada.objetivo_hz = Some(entrada.centro_hz);
    }
    let a = escucha::analizar(&entrada);
    if let Some(m) = negado_por_analisis(explorar, a.privada, &a.probable) {
        return Err(Negado::Privada(m));
    }
    let hz = entrada.objetivo_hz.unwrap_or(entrada.centro_hz);
    let modo = modo(cfg, catalogo, origen.plan.as_deref(), hz, es_ancha(entrada.tasa)).ok_or_else(|| Negado::Imposible(format!("el plan «{}» es digital: no hay sonido que sacar", origen.plan.as_deref().unwrap_or("?"))))?;
    Ok((modo, crate::web::demodular(&entrada.muestras, entrada.tasa, modo)))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_lista_de_planes_de_fabrica_es_todos() {
        let e = Explorar::default();
        assert!(e.plan_audible(Some("70cm")) && e.plan_audible(Some("frs")) && e.plan_audible(None));
        let solo = Explorar { escuchar: vec!["fm".into()], ..Explorar::default() };
        assert!(solo.plan_audible(Some("fm")));
        assert!(!solo.plan_audible(Some("frs")) && !solo.plan_audible(None));
        assert!(negado_por_plan(&solo, Some("frs")).unwrap().starts_with(PRIVADA));
    }

    #[test]
    fn nombres() {
        assert!(nombre_valido("20261129T051500Z-466p8500.sigmf-data"));
        for malo in ["../x.sigmf-data", ".x.sigmf-data", "a/b.sigmf-data", "x.sigmf-meta", "x y.sigmf-data", ""] {
            assert!(!nombre_valido(malo), "{malo}");
        }
    }
}
