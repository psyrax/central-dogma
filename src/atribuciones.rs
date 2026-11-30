//! A qué está atribuido cada segmento del espectro (`atribuciones.toml`): la referencia de «qué
//! debería haber aquí» para el directorio y para notar señales fuera de perfil.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segmento {
    pub inicio_mhz: f64,
    pub fin_mhz: f64,
    pub servicio: String,
    #[serde(default)]
    pub nota: String,
    /// Ancho de señal que se espera en el segmento. Fuera de este rango, la señal es rara aquí.
    #[serde(default)]
    pub ancho_min_khz: Option<f64>,
    #[serde(default)]
    pub ancho_max_khz: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Atribuciones {
    #[serde(default, rename = "segmento")]
    pub segmentos: Vec<Segmento>,
}

impl Atribuciones {
    pub fn leer(ruta: &Path) -> Result<Self> {
        let texto = std::fs::read_to_string(ruta).with_context(|| format!("no se pudo leer {}", ruta.display()))?;
        Self::de_texto(&texto).with_context(|| format!("{} no es válido", ruta.display()))
    }

    pub fn de_texto(texto: &str) -> Result<Self> {
        let a: Atribuciones = toml::from_str(texto)?;
        for s in &a.segmentos {
            if !(s.fin_mhz > s.inicio_mhz) {
                bail!("segmento «{}»: fin_mhz debe ser mayor que inicio_mhz", s.servicio);
            }
        }
        Ok(a)
    }

    /// El segmento que contiene esa frecuencia; si varios se traslapan, el más angosto (el más específico).
    pub fn de(&self, hz: f64) -> Option<&Segmento> {
        let mhz = hz / 1e6;
        self.segmentos
            .iter()
            .filter(|s| mhz >= s.inicio_mhz && mhz < s.fin_mhz)
            .min_by(|a, b| (a.fin_mhz - a.inicio_mhz).total_cmp(&(b.fin_mhz - b.inicio_mhz)))
    }

    /// Si el ancho medido no encaja con lo atribuido, por qué. Tolerancia de ×1.5 a cada lado.
    pub fn fuera_de_perfil(&self, hz: f64, ancho_hz: f64) -> Option<String> {
        let s = self.de(hz)?;
        let khz = ancho_hz / 1e3;
        if let Some(max) = s.ancho_max_khz.filter(|max| khz > max * 1.5) {
            return Some(format!("ocupa {khz:.1} kHz y en «{}» se esperan señales de hasta {max:.0} kHz", s.servicio));
        }
        if let Some(min) = s.ancho_min_khz.filter(|min| khz < min / 1.5) {
            return Some(format!("ocupa {khz:.1} kHz y en «{}» se esperan señales de al menos {min:.0} kHz", s.servicio));
        }
        None
    }
}
