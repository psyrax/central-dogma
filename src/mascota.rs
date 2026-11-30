//! Dixie, la mascota del agente del deck: qué gesto pone según lo que el agente hace.
//!
//! Aquí solo se decide el gesto (lo dibuja `pantalla`). Sale de lo que ya ocurre —un fallo del
//! receptor, una escucha en curso, un hallazgo recién anotado, el reloj de la exploración, lo que
//! el agente dijo con `deck muro aviso`— y el agente puede fijarlo un rato con
//! `deck muro mascota <gesto>`. Por el control solo llegan valores de listas cerradas y números:
//! de un hallazgo se sabe su clase y su frecuencia, nunca su texto.

use crate::tablero::{Estado, Fase};
use std::collections::VecDeque;

/// Cómo se llama. Sale en el panel TAREA.
pub const NOMBRE: &str = "DIXIE";

/// Cuánto dura un gesto fijado con `deck muro mascota`, en segundos: después vuelve al automático.
pub const FIJADA_S: i64 = 120;
/// Cuánto dura la reacción a un hallazgo recién anotado.
pub const HALLAZGO_S: i64 = 20;
/// Con menos de esto en el reloj de la exploración, el agente está cerrando su informe.
pub const CIERRE_S: i64 = 180;
/// Tras este rato sin señales del agente, se duerme.
pub const DORMIDA_S: i64 = 600;
/// Hallazgos que se recuerdan para el panel.
pub const MAX_HALLAZGOS: usize = 6;
/// Lo más lejos que puede quedar el fin de una exploración (el tope de `deck explorar` son 120 min).
const MAX_EXPLORACION_S: i64 = 3 * 3600;
/// Entradas de la bitácora en vivo que se guardan (las más viejas se van).
pub const MAX_BITACORA: usize = 200;
/// Tope de cada entrada de la bitácora, en caracteres.
pub const LARGO_BITACORA: usize = 400;
/// Las últimas entradas que viajan en `estado`.
pub const BITACORA_EN_ESTADO: usize = 30;

/// De qué es una entrada de la bitácora en vivo de la exploración (lista cerrada).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoBitacora {
    /// La orden que corrió el agente (`deck escuchar 119.750 …`).
    Orden,
    /// Un renglón del resumen de lo que le respondió.
    Respuesta,
    /// Lo que narra el agente.
    Agente,
    /// Inicio, fin, corte por reloj o por turnos: lo escribe el guion.
    Nota,
}

impl TipoBitacora {
    pub const TODOS: [TipoBitacora; 4] = [TipoBitacora::Orden, TipoBitacora::Respuesta, TipoBitacora::Agente, TipoBitacora::Nota];

    pub fn nombre(self) -> &'static str {
        match self {
            TipoBitacora::Orden => "orden",
            TipoBitacora::Respuesta => "respuesta",
            TipoBitacora::Agente => "agente",
            TipoBitacora::Nota => "nota",
        }
    }

    pub fn de_nombre(nombre: &str) -> Option<TipoBitacora> {
        Self::TODOS.into_iter().find(|t| t.nombre() == nombre)
    }
}

/// Una entrada de la bitácora en vivo: cuándo llegó, de qué es y su texto (una línea, sin
/// caracteres de control y con tope). El texto puede citar lo que se captó del aire: es dato.
#[derive(Debug, Clone, PartialEq)]
pub struct EntradaBitacora {
    pub ts: i64,
    pub tipo: TipoBitacora,
    pub texto: String,
}

/// Deja un texto en una sola línea: los caracteres de control (saltos incluidos) se vuelven
/// espacio, se quitan los espacios de las orillas y se corta en `tope` caracteres (con «…»).
pub fn una_linea(texto: &str, tope: usize) -> String {
    let limpio: String = texto.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let limpio = limpio.trim();
    if limpio.chars().count() <= tope {
        return limpio.to_string();
    }
    limpio.chars().take(tope.saturating_sub(1)).chain(std::iter::once('…')).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesto {
    /// Atenta, sin nada entre manos: late y parpadea.
    Reposo,
    /// El receptor está (o va a estar) en una frecuencia por encargo suyo.
    Escuchando,
    Analizando,
    /// Acaba de anotar algo identificado.
    Hallazgo,
    /// Algo que no supo identificar.
    Duda,
    /// Interferencia.
    Fastidio,
    /// Fallo del motor o receptor caído.
    Alarma,
    /// Cerrando el informe.
    Informe,
    /// No hay agente, o lleva rato callado.
    Dormida,
}

impl Gesto {
    pub const TODOS: [Gesto; 9] = [
        Gesto::Reposo,
        Gesto::Escuchando,
        Gesto::Analizando,
        Gesto::Hallazgo,
        Gesto::Duda,
        Gesto::Fastidio,
        Gesto::Alarma,
        Gesto::Informe,
        Gesto::Dormida,
    ];

    /// El nombre con que se pide por el control.
    pub fn nombre(self) -> &'static str {
        match self {
            Gesto::Reposo => "reposo",
            Gesto::Escuchando => "escuchando",
            Gesto::Analizando => "analizando",
            Gesto::Hallazgo => "hallazgo",
            Gesto::Duda => "duda",
            Gesto::Fastidio => "fastidio",
            Gesto::Alarma => "alarma",
            Gesto::Informe => "informe",
            Gesto::Dormida => "dormida",
        }
    }

    /// Lo que dice el panel junto a la mascota.
    pub fn rotulo(self) -> &'static str {
        match self {
            Gesto::Reposo => "EN REPOSO",
            Gesto::Escuchando => "ESCUCHANDO",
            Gesto::Analizando => "ANALIZANDO",
            Gesto::Hallazgo => "HALLAZGO",
            Gesto::Duda => "CON DUDA",
            Gesto::Fastidio => "INTERFERENCIA",
            Gesto::Alarma => "ALARMA",
            Gesto::Informe => "CERRANDO INFORME",
            Gesto::Dormida => "DORMIDA",
        }
    }

    pub fn de_nombre(nombre: &str) -> Option<Gesto> {
        Gesto::TODOS.into_iter().find(|g| g.nombre() == nombre)
    }

    /// Cuadros de su animación (de 2 a 4).
    pub fn cuadros(self) -> u32 {
        match self {
            Gesto::Reposo | Gesto::Escuchando | Gesto::Analizando | Gesto::Informe | Gesto::Dormida => 4,
            Gesto::Hallazgo | Gesto::Duda | Gesto::Fastidio | Gesto::Alarma => 2,
        }
    }
}

/// Los gestos, para el texto de ayuda y de error.
pub fn lista() -> String {
    Gesto::TODOS.map(Gesto::nombre).join("|")
}

/// Un hallazgo de la exploración tal como lo conoce el muro: cuándo, de qué clase (posición en
/// `explorar::CLASES`) y en qué frecuencia. El texto se queda en el informe.
#[derive(Debug, Clone, PartialEq)]
pub struct HallazgoVisto {
    pub ts: i64,
    pub clase: usize,
    pub mhz: Option<f64>,
}

impl HallazgoVisto {
    pub fn clase_nombre(&self) -> &'static str {
        crate::explorar::CLASES.get(self.clase).copied().unwrap_or("hallazgo")
    }
}

/// Lo que el muro sabe de la mascota y de la exploración en curso.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoMascota {
    /// Gesto pedido por el agente y cuándo.
    pub fijada: Option<(Gesto, i64)>,
    /// Cuándo corta el reloj a la exploración en curso. `None` = no hay ninguna.
    pub fin_exploracion: Option<i64>,
    /// Los últimos hallazgos, el más viejo primero.
    pub hallazgos: VecDeque<HallazgoVisto>,
    /// Cuántos van en esta exploración (la lista solo guarda los últimos).
    pub hallazgos_total: u32,
    /// La bitácora en vivo de la exploración (órdenes, respuestas, narración y notas), la más
    /// vieja primero. La manda `deck explorar`, no el agente; se vacía al empezar otra.
    pub bitacora: VecDeque<EntradaBitacora>,
}

impl EstadoMascota {
    /// `mascota <gesto>` o `mascota auto`.
    pub fn fijar(&mut self, gesto: Option<Gesto>, ts: i64) {
        self.fijada = gesto.map(|g| (g, ts));
    }

    /// Empieza (o sigue) una exploración que termina en `fin`. Devuelve `false` si `fin` no es creíble.
    pub fn explorar(&mut self, fin: i64, ts: i64) -> bool {
        if fin < ts - 60 || fin > ts + MAX_EXPLORACION_S {
            return false;
        }
        // Otra exploración: los hallazgos de la anterior ya no son «los de ahora».
        if self.fin_exploracion != Some(fin) {
            self.hallazgos.clear();
            self.hallazgos_total = 0;
            self.bitacora.clear();
        }
        self.fin_exploracion = Some(fin);
        true
    }

    pub fn terminar_exploracion(&mut self) {
        self.fin_exploracion = None;
    }

    pub fn anotar(&mut self, clase: usize, mhz: Option<f64>, ts: i64) {
        if self.hallazgos.len() == MAX_HALLAZGOS {
            self.hallazgos.pop_front();
        }
        self.hallazgos.push_back(HallazgoVisto { ts, clase, mhz });
        self.hallazgos_total = self.hallazgos_total.saturating_add(1);
    }

    /// Suma una entrada a la bitácora en vivo. Devuelve `false` (y no guarda nada) si el texto
    /// queda vacío después de limpiarlo.
    pub fn anotar_bitacora(&mut self, tipo: TipoBitacora, texto: &str, ts: i64) -> bool {
        let texto = una_linea(texto, LARGO_BITACORA);
        if texto.is_empty() {
            return false;
        }
        while self.bitacora.len() >= MAX_BITACORA {
            self.bitacora.pop_front();
        }
        self.bitacora.push_back(EntradaBitacora { ts, tipo, texto });
        true
    }

    /// Segundos que le quedan a la exploración (0 = se le acabó y no ha cerrado).
    pub fn restan_s(&self, ts: i64) -> Option<i64> {
        self.fin_exploracion.map(|fin| (fin - ts).max(0))
    }
}

/// Minúsculas y sin acentos, para buscar palabras en el aviso.
fn llano(texto: &str) -> String {
    texto
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// Lo que sugiere el aviso del agente («analizando 466.85», «escuchando el repetidor»…).
fn gesto_del_aviso(aviso: &str) -> Option<Gesto> {
    let t = llano(aviso);
    let dice = |palabras: &[&str]| palabras.iter().any(|p| t.contains(p));
    if dice(&["informe", "resumen", "cerrando"]) {
        Some(Gesto::Informe)
    } else if dice(&["interferencia", "ruido"]) {
        Some(Gesto::Fastidio)
    } else if dice(&["sin identificar", "no identific", "desconocid", "no se que"]) {
        Some(Gesto::Duda)
    } else if dice(&["escuch", "sintoniz", "graband", "oyendo"]) {
        Some(Gesto::Escuchando)
    } else if dice(&["analiz", "compar", "revis", "midiendo", "mido ", "buscando", "explorando"]) {
        Some(Gesto::Analizando)
    } else {
        None
    }
}

/// El gesto que toca ahora. Orden: la alarma manda sobre todo; luego lo que el agente fijó a
/// propósito; luego lo que acaba de pasar (hallazgo), lo que está pasando (escucha, cierre del
/// informe) y lo que el agente dijo; sin nada de eso, reposo, o dormida si no hay agente.
///
/// `agente_desde`: desde cuándo está abierto el agente (`None` = no hay).
pub fn gesto_de(e: &Estado, agente_desde: Option<i64>, ts: i64) -> Gesto {
    if matches!(e.fase, Fase::Fallo(_)) || e.radio.caido {
        return Gesto::Alarma;
    }
    let m = &e.mascota;
    if let Some((g, cuando)) = m.fijada {
        if (0..FIJADA_S).contains(&(ts - cuando)) {
            return g;
        }
    }
    if let Some(h) = m.hallazgos.back().filter(|h| (0..HALLAZGO_S).contains(&(ts - h.ts))) {
        return match h.clase_nombre() {
            "sin-identificar" => Gesto::Duda,
            "interferencia" => Gesto::Fastidio,
            _ => Gesto::Hallazgo,
        };
    }
    if e.escucha.en_curso.is_some() || e.escucha.pendiente.is_some() {
        return Gesto::Escuchando;
    }
    let explorando = m.fin_exploracion.is_some();
    if m.restan_s(ts).is_some_and(|s| s <= CIERRE_S) {
        return Gesto::Informe;
    }
    let aviso = e.aviso_agente.as_ref().filter(|(cuando, _)| ts - cuando < DORMIDA_S);
    if let Some(g) = aviso.and_then(|(_, texto)| gesto_del_aviso(texto)) {
        return g;
    }
    if explorando {
        return Gesto::Analizando;
    }
    // Sin agente duerme; con agente, si hace rato que no abre, dice ni fija nada.
    let ultima_senal = [agente_desde, aviso.map(|a| a.0), m.fijada.map(|f| f.1), m.hallazgos.back().map(|h| h.ts)].into_iter().flatten().max();
    match (agente_desde, ultima_senal) {
        (Some(_), Some(ultima)) if ts - ultima < DORMIDA_S => Gesto::Reposo,
        _ => Gesto::Dormida,
    }
}
