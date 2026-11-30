//! Seguro del teclado para llevar el deck cargado: la lógica de cuándo bloquear y desbloquear.
//! Aquí no se toca ningún dispositivo: entran teclas y tiempo, salen órdenes (`Accion`).
//! Quien las ejecuta (tomar o soltar el teclado en exclusiva) es `dogma-candado`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    Libre,
    Bloqueado,
}

impl Estado {
    pub fn texto(self) -> &'static str {
        match self {
            Estado::Libre => "libre",
            Estado::Bloqueado => "bloqueado",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accion {
    /// Tomar los dispositivos en exclusiva.
    Tomar,
    /// Soltarlos.
    Soltar,
}

pub struct Candado {
    estado: Estado,
    combinacion: BTreeSet<u16>,
    sostener: Duration,
    /// Bloqueo automático tras este tiempo sin teclas.
    inactividad: Option<Duration>,
    abajo: BTreeSet<u16>,
    /// Desde cuándo están abajo exactamente las teclas de la combinación.
    desde: Option<Instant>,
    /// Hay que bloquear en cuanto no quede ninguna tecla abajo.
    por_bloquear: bool,
    /// La combinación ya hizo efecto: no vuelve a contar hasta que se suelte todo.
    gastada: bool,
    ultima_tecla: Instant,
}

impl Candado {
    pub fn nuevo(combinacion: &[u16], sostener: Duration, inactividad: Option<Duration>, ahora: Instant) -> Self {
        Candado {
            estado: Estado::Libre,
            combinacion: combinacion.iter().copied().collect(),
            sostener,
            inactividad,
            abajo: BTreeSet::new(),
            desde: None,
            por_bloquear: false,
            gastada: false,
            ultima_tecla: ahora,
        }
    }

    pub fn estado(&self) -> Estado {
        self.estado
    }

    /// Se pidió bloquear y se está esperando a que se suelten las teclas.
    pub fn esperando_soltar(&self) -> bool {
        self.por_bloquear
    }

    /// Una tecla cambió: `valor` 1 = bajó, 0 = subió, 2 = repetición (se ignora).
    pub fn tecla(&mut self, codigo: u16, valor: i32, ahora: Instant) -> Option<Accion> {
        match valor {
            1 => {
                self.abajo.insert(codigo);
                self.ultima_tecla = ahora;
            }
            0 => {
                self.abajo.remove(&codigo);
            }
            _ => return self.tic(ahora),
        }
        if self.abajo.is_empty() {
            self.gastada = false;
        }
        // Cuenta solo si están abajo esas teclas y ninguna otra.
        if self.abajo == self.combinacion && !self.gastada {
            self.desde.get_or_insert(ahora);
        } else {
            self.desde = None;
        }
        self.tic(ahora)
    }

    /// Llamar seguido (varias veces por segundo): aquí se cumplen los plazos.
    pub fn tic(&mut self, ahora: Instant) -> Option<Accion> {
        if self.desde.is_some_and(|d| ahora.saturating_duration_since(d) >= self.sostener) {
            self.desde = None;
            self.gastada = true;
            match self.estado {
                // Desbloquear es inmediato: soltar el teclado con teclas abajo no le hace daño a nadie.
                Estado::Bloqueado => return self.soltar(ahora),
                // Bloquear espera a que se suelte todo; si no, el escritorio nunca vería subir las
                // teclas de la combinación y se quedaría repitiéndolas.
                Estado::Libre => self.por_bloquear = true,
            }
        }
        if self.estado == Estado::Libre
            && !self.por_bloquear
            && self.inactividad.is_some_and(|i| ahora.saturating_duration_since(self.ultima_tecla) >= i)
        {
            self.por_bloquear = true;
        }
        if self.por_bloquear && self.estado == Estado::Libre && self.abajo.is_empty() {
            self.por_bloquear = false;
            self.estado = Estado::Bloqueado;
            return Some(Accion::Tomar);
        }
        None
    }

    /// Pedido desde afuera (comando o señal). Bloquear espera a que no haya teclas abajo.
    pub fn pedir(&mut self, estado: Estado, ahora: Instant) -> Option<Accion> {
        match (estado, self.estado) {
            (Estado::Bloqueado, Estado::Libre) => {
                self.por_bloquear = true;
                self.tic(ahora)
            }
            (Estado::Libre, Estado::Bloqueado) => self.soltar(ahora),
            (Estado::Libre, Estado::Libre) => {
                self.por_bloquear = false; // se arrepintió antes de soltar las teclas
                None
            }
            _ => None,
        }
    }

    fn soltar(&mut self, ahora: Instant) -> Option<Accion> {
        self.estado = Estado::Libre;
        self.por_bloquear = false;
        // Recién desbloqueado no debe volver a bloquearse por inactividad en el acto.
        self.ultima_tecla = ahora;
        Some(Accion::Soltar)
    }

    /// No se pudo tomar el teclado (otro programa lo tiene): se queda libre, sin insistir.
    pub fn fallo_al_tomar(&mut self, ahora: Instant) {
        self.estado = Estado::Libre;
        self.por_bloquear = false;
        self.ultima_tecla = ahora;
    }
}

/// Códigos de tecla de Linux (`input-event-codes.h`) para las que tiene sentido usar en una combinación.
const TECLAS: &[(&str, u16)] = &[
    ("ESC", 1),
    ("BACKSPACE", 14),
    ("TAB", 15),
    ("ENTER", 28),
    ("LEFTCTRL", 29),
    ("LEFTSHIFT", 42),
    ("RIGHTSHIFT", 54),
    ("LEFTALT", 56),
    ("SPACE", 57),
    ("CAPSLOCK", 58),
    ("F1", 59),
    ("F2", 60),
    ("F3", 61),
    ("F4", 62),
    ("F5", 63),
    ("F6", 64),
    ("F7", 65),
    ("F8", 66),
    ("F9", 67),
    ("F10", 68),
    ("F11", 87),
    ("F12", 88),
    ("RIGHTCTRL", 97),
    ("RIGHTALT", 100),
    ("HOME", 102),
    ("UP", 103),
    ("LEFT", 105),
    ("RIGHT", 106),
    ("END", 107),
    ("DOWN", 108),
    ("DELETE", 111),
    ("LEFTMETA", 125),
    ("RIGHTMETA", 126),
];

/// `LEFTSHIFT+RIGHTSHIFT+ESC` (o códigos numéricos) → códigos. Pide al menos dos teclas distintas.
pub fn combinacion(texto: &str) -> Result<Vec<u16>, String> {
    let mut codigos = BTreeSet::new();
    for parte in texto.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        let nombre = parte.strip_prefix("KEY_").unwrap_or(&parte);
        let codigo = TECLAS
            .iter()
            .find(|(n, _)| *n == nombre)
            .map(|(_, c)| *c)
            .or_else(|| nombre.parse().ok().filter(|c| (1..768).contains(c)))
            .ok_or_else(|| {
                format!(
                    "no conozco la tecla «{parte}». Usa un código numérico de Linux o una de: {}",
                    TECLAS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
                )
            })?;
        codigos.insert(codigo);
    }
    if codigos.len() < 2 {
        return Err("la combinación necesita al menos dos teclas distintas: con una sola se dispararía por accidente".into());
    }
    Ok(codigos.into_iter().collect())
}
