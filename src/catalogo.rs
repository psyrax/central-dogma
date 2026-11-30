//! Catálogo de señales conocidas (`catalogo.toml`): lo que se sabe que transmite en la zona, por
//! grupos. Sirve para el menú de la pantalla y para ponerle nombre a lo que el barrido detecta.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::Path;

/// Rango que sintoniza el receptor (R820T/R860). Fuera de esto una señal se lista pero no se fija.
pub const RANGO_RECEPTOR_MHZ: (f64, f64) = (24.0, 1766.0);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Senal {
    pub mhz: f64,
    pub nombre: String,
    #[serde(default)]
    pub indicativo: String,
    #[serde(default = "modulacion_defecto")]
    pub modulacion: String,
    pub ancho_khz: f64,
    #[serde(default)]
    pub nota: String,
    /// Se vio en una fuente pública (ver docs/CATALOGO-fuentes.md). `false` = de memoria
    /// o con fuentes que se contradicen.
    #[serde(default)]
    pub confirmada: bool,
}

fn modulacion_defecto() -> String {
    "desconocida".into()
}

impl Senal {
    /// Una frecuencia tecleada a mano, sin entrada en el catálogo.
    pub fn manual(mhz: f64, ancho_khz: f64) -> Senal {
        Senal { mhz, nombre: "Frecuencia manual".into(), indicativo: String::new(), modulacion: modulacion_defecto(), ancho_khz, nota: String::new(), confirmada: false }
    }

    pub fn hz(&self) -> f64 {
        self.mhz * 1e6
    }

    pub fn ancho_hz(&self) -> f64 {
        self.ancho_khz * 1e3
    }

    pub fn sintonizable(&self) -> bool {
        self.mhz >= RANGO_RECEPTOR_MHZ.0 && self.mhz <= RANGO_RECEPTOR_MHZ.1
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grupo {
    pub nombre: String,
    #[serde(default)]
    pub titulo: String,
    #[serde(default, rename = "senal")]
    pub senales: Vec<Senal>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogo {
    #[serde(default, rename = "grupo")]
    pub grupos: Vec<Grupo>,
}

impl Catalogo {
    pub fn leer(ruta: &Path) -> Result<Catalogo> {
        let texto = std::fs::read_to_string(ruta)
            .with_context(|| format!("no se pudo leer {}. Pasa la ruta con --catalogo <archivo>", ruta.display()))?;
        Catalogo::de_texto(&texto).with_context(|| format!("{} no es válido", ruta.display()))
    }

    /// Valida y deja cada grupo ordenado por frecuencia. Los grupos vacíos se quitan.
    pub fn de_texto(texto: &str) -> Result<Catalogo> {
        let mut c: Catalogo = toml::from_str(texto)?;
        for g in &mut c.grupos {
            if g.nombre.trim().is_empty() {
                bail!("hay un [[grupo]] sin nombre");
            }
            for s in &g.senales {
                if !(s.mhz.is_finite() && s.mhz > 0.0) {
                    bail!("grupo «{}», «{}»: mhz debe ser mayor que cero (vale {})", g.nombre, s.nombre, s.mhz);
                }
                if !(s.ancho_khz.is_finite() && s.ancho_khz > 0.0) {
                    bail!("grupo «{}», {} MHz: ancho_khz debe ser mayor que cero", g.nombre, s.mhz);
                }
                if s.nombre.trim().is_empty() {
                    bail!("grupo «{}», {} MHz: falta el nombre", g.nombre, s.mhz);
                }
            }
            g.senales.sort_by(|a, b| a.mhz.total_cmp(&b.mhz));
        }
        c.grupos.retain(|g| !g.senales.is_empty());
        Ok(c)
    }

    pub fn total(&self) -> usize {
        self.grupos.iter().map(|g| g.senales.len()).sum()
    }

    pub fn vacio(&self) -> bool {
        self.total() == 0
    }

    /// La señal conocida más cercana a `hz`, si queda dentro de medio ancho suyo (mínimo 10 kHz,
    /// porque el barrido redondea a la rejilla del plan).
    pub fn buscar(&self, hz: f64) -> Option<&Senal> {
        self.grupos
            .iter()
            .flat_map(|g| &g.senales)
            .filter(|s| (s.hz() - hz).abs() <= (s.ancho_hz() / 2.0).max(10e3))
            .min_by(|a, b| (a.hz() - hz).abs().total_cmp(&(b.hz() - hz).abs()))
    }

    /// La entrada exacta de una frecuencia (±1 kHz), para `--fijar`.
    pub fn exacta(&self, mhz: f64) -> Option<&Senal> {
        self.grupos.iter().flat_map(|g| &g.senales).find(|s| (s.mhz - mhz).abs() <= 0.001)
    }
}

/// Dónde está el cursor del menú. Recuerda la fila de cada grupo al cambiar de uno a otro.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cursor {
    pub grupo: usize,
    filas: Vec<usize>,
}

impl Cursor {
    pub fn fila(&self) -> usize {
        self.filas.get(self.grupo).copied().unwrap_or(0)
    }

    /// Deja el cursor dentro del catálogo (por si cambió de tamaño).
    fn ajustar(&mut self, c: &Catalogo) {
        self.filas.resize(c.grupos.len(), 0);
        self.grupo = self.grupo.min(c.grupos.len().saturating_sub(1));
        for (f, g) in self.filas.iter_mut().zip(&c.grupos) {
            *f = (*f).min(g.senales.len().saturating_sub(1));
        }
    }

    /// Cambia de grupo, con vuelta al llegar al final.
    pub fn mover_grupo(&mut self, c: &Catalogo, pasos: i64) {
        self.ajustar(c);
        let n = c.grupos.len() as i64;
        if n > 0 {
            self.grupo = (self.grupo as i64 + pasos).rem_euclid(n) as usize;
        }
    }

    /// Sube o baja dentro del grupo. Un paso da la vuelta; un salto de página se detiene en la orilla.
    pub fn mover_fila(&mut self, c: &Catalogo, pasos: i64) {
        self.ajustar(c);
        let Some(g) = c.grupos.get(self.grupo) else { return };
        let n = g.senales.len() as i64;
        let actual = self.filas[self.grupo] as i64;
        let nueva = if pasos.abs() == 1 { (actual + pasos).rem_euclid(n) } else { (actual + pasos).clamp(0, n - 1) };
        self.filas[self.grupo] = nueva as usize;
    }

    pub fn actual<'a>(&self, c: &'a Catalogo) -> Option<&'a Senal> {
        c.grupos.get(self.grupo)?.senales.get(self.fila())
    }
}
