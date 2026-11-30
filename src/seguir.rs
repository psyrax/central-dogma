//! Seguir sola: el escáner se detiene en un contacto y vuelve a barrer cuando calla.
//! Etapa 3 de «seguir» (SPEC-seguir.md). Aquí no hay radio ni pantalla: el vigía que decide cuándo
//! soltar una señal, a cuáles contactos de un barrido vale la pena ir, y el reposo de cada canal.

use crate::bandas::{Config, Plan, Seguir};
use crate::catalogo::{Catalogo, Senal};
use crate::detector::Contacto;
use std::time::{Duration, Instant};

/// Canales en reposo que se recuerdan a la vez.
pub const MAX_REPOSO: usize = 200;

/// Por qué terminó una estancia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motivo {
    /// No apareció al resintonizar.
    Fugaz,
    /// Estuvo presente y dejó de estarlo.
    Callo,
    /// Llegó al tope de tiempo yendo y viniendo.
    Tope,
    /// Llegó al tope sin callar: portadora. Queda excluida por la sesión.
    Constante,
    /// El usuario la saltó (B).
    Saltada,
    /// El usuario la excluyó (X).
    Excluida,
    /// Se cerró `dogma` o el usuario fijó otra señal a mano.
    Interrumpida,
}

impl Motivo {
    pub fn rotulo(self) -> &'static str {
        match self {
            Motivo::Fugaz => "fugaz",
            Motivo::Callo => "calló",
            Motivo::Tope => "tope",
            Motivo::Constante => "constante",
            Motivo::Saltada => "saltada",
            Motivo::Excluida => "excluida",
            Motivo::Interrumpida => "interrumpida",
        }
    }

    /// Tras esta salida el canal descansa: no se vuelve a él en `reposo_s`.
    pub fn con_reposo(self) -> bool {
        matches!(self, Motivo::Fugaz | Motivo::Tope | Motivo::Saltada)
    }
}

/// Lo que pasó en una señal seguida. Solo metadatos.
#[derive(Debug, Clone, PartialEq)]
pub struct Estancia {
    pub senal: Senal,
    /// Cuándo empezó (segundos Unix).
    pub ts: i64,
    pub segundos: f64,
    /// Segundos con la señal presente.
    pub presente_s: f64,
    /// Nivel máximo sobre el piso; `None` si no hubo lecturas.
    pub maximo_db: Option<f32>,
    pub salida: Motivo,
}

impl Estancia {
    pub fn linea(&self) -> String {
        let nivel = self.maximo_db.map_or(String::new(), |d| format!(", hasta {d:+.0} dB"));
        let extra = match self.salida {
            Motivo::Constante => " — no calla: excluida por esta sesión",
            Motivo::Excluida => " — excluida por esta sesión",
            _ => "",
        };
        format!(
            "seguida    {:.4} MHz — {} · {:.0} s, con señal {:.0} s{nivel} · {}{extra}",
            self.senal.mhz,
            self.senal.nombre,
            self.segundos,
            self.presente_s,
            self.salida.rotulo()
        )
    }
}

/// Mira cada lectura de una señal seguida y dice cuándo soltarla. El reloj entra por parámetro
/// para poder probarlo sin esperar.
#[derive(Debug, Clone)]
pub struct Vigia {
    reglas: Seguir,
    inicio: Instant,
    anterior: Instant,
    ultima_presente: Option<Instant>,
    lecturas: u64,
    presentes: u64,
    presente_s: f64,
    maximo_db: Option<f32>,
}

impl Vigia {
    pub fn nuevo(reglas: &Seguir, ahora: Instant) -> Self {
        Vigia { reglas: reglas.clone(), inicio: ahora, anterior: ahora, ultima_presente: None, lecturas: 0, presentes: 0, presente_s: 0.0, maximo_db: None }
    }

    /// Anota una lectura. Devuelve la salida si ya toca soltar.
    pub fn lectura(&mut self, presente: bool, sobre_piso_db: f32, ahora: Instant) -> Option<Motivo> {
        let dt = ahora.saturating_duration_since(self.anterior).as_secs_f64();
        self.anterior = ahora;
        self.lecturas += 1;
        if sobre_piso_db.is_finite() {
            self.maximo_db = Some(self.maximo_db.map_or(sobre_piso_db, |m| m.max(sobre_piso_db)));
        }
        if presente {
            self.presentes += 1;
            self.presente_s += dt;
            self.ultima_presente = Some(ahora);
        }
        let llevo = ahora.saturating_duration_since(self.inicio).as_secs_f64();
        if llevo >= self.reglas.max_s {
            let fraccion = self.presentes as f64 / self.lecturas as f64;
            return Some(if fraccion >= self.reglas.constante { Motivo::Constante } else { Motivo::Tope });
        }
        match self.ultima_presente {
            None if llevo >= self.reglas.confirmar_s => Some(Motivo::Fugaz),
            Some(t) if ahora.saturating_duration_since(t).as_secs_f64() >= self.reglas.espera_s => Some(Motivo::Callo),
            _ => None,
        }
    }

    pub fn estancia(&self, senal: &Senal, ts: i64, salida: Motivo, ahora: Instant) -> Estancia {
        Estancia {
            senal: senal.clone(),
            ts,
            segundos: ahora.saturating_duration_since(self.inicio).as_secs_f64(),
            presente_s: self.presente_s,
            maximo_db: self.maximo_db,
            salida,
        }
    }
}

/// La señal en la que se detiene el escáner por un contacto: la ficha del catálogo si la conoce;
/// si no, el canal de la rejilla del plan con su modulación.
pub fn senal_de(plan: &Plan, c: &Contacto, catalogo: &Catalogo) -> Senal {
    let canal_hz = (c.centro_hz / plan.paso_hz()).round() * plan.paso_hz();
    if let Some(s) = catalogo.buscar(canal_hz).filter(|s| s.sintonizable()) {
        return s.clone();
    }
    Senal {
        // A la rejilla, sin colas de coma flotante.
        mhz: (canal_hz / 100.0).round() / 1e4,
        nombre: format!("Contacto en {}", if plan.titulo.is_empty() { &plan.nombre } else { &plan.titulo }),
        indicativo: String::new(),
        modulacion: plan.modulacion.clone(),
        ancho_khz: plan.paso_khz.max(c.ancho_hz / 1e3).min(250.0),
        nota: String::new(),
        confirmada: false,
    }
}

/// A cuáles contactos de un barrido ir, del más fuerte al más débil. Quedan fuera lo que apenas
/// rebasa el umbral, lo excluido, lo que está en reposo, lo que no se puede sintonizar y las
/// espurias del cristal del receptor.
pub fn candidatos(
    plan: &Plan,
    contactos: &[(Contacto, &str)],
    cfg: &Config,
    catalogo: &Catalogo,
    excluida: &dyn Fn(f64) -> bool,
    seguidor: &Seguidor,
    ahora: Instant,
) -> Vec<Senal> {
    if !(cfg.seguir.activo && plan.seguir) {
        return Vec::new();
    }
    let mut orden: Vec<&Contacto> = contactos.iter().map(|(c, _)| c).collect();
    orden.sort_by(|a, b| b.snr_db.total_cmp(&a.snr_db));
    let mut elegidas: Vec<Senal> = Vec::new();
    for c in orden {
        if elegidas.len() >= cfg.seguir.max_por_plan {
            break;
        }
        let s = senal_de(plan, c, catalogo);
        let fuera = c.snr_db < cfg.deteccion.umbral_db + cfg.seguir.margen_db
            || !s.sintonizable()
            || excluida(s.hz())
            || seguidor.en_reposo(s.hz(), ahora)
            || cfg.radio.multiplo_del_cristal(c.centro_hz).is_some()
            || elegidas.iter().any(|e| (e.hz() - s.hz()).abs() < 1.0);
        if !fuera {
            elegidas.push(s);
        }
    }
    elegidas
}

/// La memoria del motor entre estancias: qué canales descansan y hasta cuándo.
#[derive(Debug, Default)]
pub struct Seguidor {
    /// (frecuencia, medio ancho, hasta cuándo).
    reposo: Vec<(f64, f64, Instant)>,
}

impl Seguidor {
    pub fn anotar(&mut self, e: &Estancia, reglas: &Seguir, ahora: Instant) {
        self.reposo.retain(|r| r.2 > ahora);
        if e.salida.con_reposo() && reglas.reposo_s > 0.0 {
            if self.reposo.len() >= MAX_REPOSO {
                self.reposo.remove(0);
            }
            self.reposo.push((e.senal.hz(), e.senal.ancho_hz() / 2.0, ahora + Duration::from_secs_f64(reglas.reposo_s)));
        }
    }

    pub fn en_reposo(&self, hz: f64, ahora: Instant) -> bool {
        self.reposo.iter().any(|r| r.2 > ahora && (r.0 - hz).abs() <= r.1)
    }

    pub fn en_reposo_total(&self) -> usize {
        self.reposo.len()
    }
}
