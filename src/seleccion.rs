//! Qué se barre: la selección de planes y de turnos de decodificador, que se cambia en caliente
//! desde AJUSTES (tecla C) o por el control (`solo …`). Aquí no hay nada gráfico ni del motor:
//! la oferta (lo que existe en `bandas.toml`), la selección y sus reglas. Diseño en
//! SPEC-ajustes.md, «Elegir qué bandas se barren».

use crate::bandas::{Config, Formato, Turno};

/// Nombre del turno de alerta temprana en la selección (no es un `[[turno]]` de `bandas.toml`).
pub const ALERTA: &str = "alerta";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    Plan,
    /// Un `[[turno]]` cualquiera (sensores, APRS).
    Decodificador,
    /// El turno de aviones (formato `adsb`).
    Aviones,
    /// La escucha de alerta temprana.
    Alerta,
}

/// Algo que se puede marcar: un plan de barrido o un turno.
#[derive(Debug, Clone, PartialEq)]
pub struct Opcion {
    pub nombre: String,
    pub titulo: String,
    pub clase: Clase,
    /// Marcada cuando no hay selección guardada: los planes, todos; los turnos, los activos.
    pub de_fabrica: bool,
    /// Solo en los planes.
    pub inicio_mhz: f64,
    pub fin_mhz: f64,
    pub paso_khz: f64,
    pub modulacion: String,
}

/// Lo que hay para elegir, tal como está en `bandas.toml`: los planes que no son de fondo (en el
/// orden en que se barren) y los turnos, con la alerta temprana al final si está activa.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Oferta {
    pub planes: Vec<Opcion>,
    pub turnos: Vec<Opcion>,
}

/// Lo elegido. `None` = lo de fábrica (todos los planes; los turnos activos en `bandas.toml`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seleccion {
    pub planes: Option<Vec<String>>,
    pub turnos: Option<Vec<String>>,
}

impl Seleccion {
    pub fn es_todo(&self) -> bool {
        self.planes.is_none() && self.turnos.is_none()
    }

    /// ¿Se barre este plan?
    pub fn plan(&self, nombre: &str) -> bool {
        self.planes.as_ref().is_none_or(|l| l.iter().any(|n| n == nombre))
    }

    /// ¿Corre este turno? `de_fabrica`: si corre cuando no hay selección de turnos.
    pub fn turno(&self, nombre: &str, de_fabrica: bool) -> bool {
        match &self.turnos {
            None => de_fabrica,
            Some(l) => l.iter().any(|n| n == nombre),
        }
    }

    /// ¿Se escucha la alerta temprana? (Si además está activa en `bandas.toml`, que lo sabe el motor.)
    pub fn alerta(&self) -> bool {
        self.turno(ALERTA, true)
    }
}

/// Los turnos de decodificador que tocan en esta vuelta. Sin selección es lo de siempre (los
/// activos, cada tantas vueltas). Con ella corren los marcados, aunque estén apagados en
/// `bandas.toml`; y si no se barre ningún plan (`sin_planes`), en todas las vueltas: de continuo.
pub fn turnos_que_tocan<'a>(cfg: &'a Config, sel: &Seleccion, vuelta: u64, sin_planes: bool) -> Vec<&'a Turno> {
    cfg.turnos.iter().filter(|t| sel.turno(&t.nombre, t.activo) && t.cada > 0 && (sin_planes || vuelta % t.cada == 0)).collect()
}

impl Oferta {
    pub fn de(cfg: &Config) -> Oferta {
        let planes = cfg
            .elegir(&[])
            .unwrap_or_default()
            .into_iter()
            .map(|p| Opcion {
                nombre: p.nombre,
                titulo: p.titulo,
                clase: Clase::Plan,
                de_fabrica: true,
                inicio_mhz: p.inicio_mhz,
                fin_mhz: p.fin_mhz,
                paso_khz: p.paso_khz,
                modulacion: p.modulacion,
            })
            .collect();
        let turno = |nombre: &str, titulo: &str, clase, de_fabrica| Opcion { nombre: nombre.into(), titulo: titulo.into(), clase, de_fabrica, inicio_mhz: 0.0, fin_mhz: 0.0, paso_khz: 0.0, modulacion: String::new() };
        let mut turnos: Vec<Opcion> = cfg
            .turnos
            .iter()
            .filter(|t| t.nombre != ALERTA)
            .map(|t| turno(&t.nombre, &t.titulo, if t.formato == Formato::Adsb { Clase::Aviones } else { Clase::Decodificador }, t.activo))
            .collect();
        if cfg.alerta.activo {
            turnos.push(turno(ALERTA, "Alerta temprana 162.400–162.550", Clase::Alerta, true));
        }
        Oferta { planes, turnos }
    }

    /// Los planes que se barren con esta selección, en su orden.
    pub fn planes_de(&self, sel: &Seleccion) -> Vec<&Opcion> {
        self.planes.iter().filter(|p| sel.plan(&p.nombre)).collect()
    }

    /// Los turnos que corren con esta selección.
    pub fn turnos_de(&self, sel: &Seleccion) -> Vec<&Opcion> {
        self.turnos.iter().filter(|t| sel.turno(&t.nombre, t.de_fabrica)).collect()
    }

    /// Ni un plan ni un turno: el escáner se quedaría sin nada que hacer.
    pub fn vacia(&self, sel: &Seleccion) -> bool {
        self.planes_de(sel).is_empty() && self.turnos_de(sel).is_empty()
    }

    /// La misma selección sin nombres que ya no existen (cada uno con su aviso), sin repetidos, en
    /// el orden de la oferta, y como `None` lo que resulte igual a lo de fábrica.
    pub fn normalizar(&self, sel: &Seleccion) -> (Seleccion, Vec<String>) {
        let mut avisos = Vec::new();
        let mut limpiar = |lista: &Option<Vec<String>>, oferta: &[Opcion], que: &str| -> Option<Vec<String>> {
            let lista = lista.as_ref()?;
            for n in lista.iter().filter(|n| !oferta.iter().any(|o| o.nombre == **n)) {
                avisos.push(format!("la selección guardada nombra el {que} «{n}», que ya no existe en bandas.toml: se ignora"));
            }
            let quedan: Vec<String> = oferta.iter().filter(|o| lista.contains(&o.nombre)).map(|o| o.nombre.clone()).collect();
            let fabrica: Vec<&str> = oferta.iter().filter(|o| o.de_fabrica).map(|o| o.nombre.as_str()).collect();
            (quedan != fabrica).then_some(quedan)
        };
        let planes = limpiar(&sel.planes, &self.planes, "plan");
        let turnos = limpiar(&sel.turnos, &self.turnos, "turno");
        (Seleccion { planes, turnos }, avisos)
    }

    /// «SOLO AVIONES»: ningún plan y solo el turno de aviones.
    pub fn solo_aviones(&self) -> Result<Seleccion, String> {
        let aviones: Vec<String> = self.turnos.iter().filter(|t| t.clase == Clase::Aviones).map(|t| t.nombre.clone()).collect();
        if aviones.is_empty() {
            return Err("bandas.toml no tiene un [[turno]] de aviones (formato = \"adsb\"): agrégalo para usar SOLO AVIONES".into());
        }
        Ok(Seleccion { planes: Some(Vec::new()), turnos: Some(aviones) })
    }

    /// «SOLO ALERTAS»: ningún plan y solo la escucha de alerta temprana.
    pub fn solo_alertas(&self) -> Result<Seleccion, String> {
        if !self.turnos.iter().any(|t| t.clase == Clase::Alerta) {
            return Err("la alerta temprana está apagada en bandas.toml ([alerta] activo = false): enciéndela para usar SOLO ALERTAS".into());
        }
        Ok(Seleccion { planes: Some(Vec::new()), turnos: Some(vec![ALERTA.into()]) })
    }

    /// Lo que la cabecera dice cuando no se barre todo. `None` = todo.
    pub fn resumen(&self, sel: &Seleccion) -> Option<String> {
        let (sel, _) = self.normalizar(sel);
        if sel.es_todo() {
            return None;
        }
        let (p, t) = (self.planes_de(&sel), self.turnos_de(&sel));
        let turnos = |n: usize| if n == 1 { "1 TURNO".to_string() } else { format!("{n} TURNOS") };
        Some(if p.is_empty() {
            match t.as_slice() {
                [] => "NADA".into(),
                todos if todos.iter().all(|x| x.clase == Clase::Aviones) => "SOLO: AVIONES".into(),
                [x] if x.clase == Clase::Alerta => "SOLO: ALERTAS".into(),
                [x] => format!("SOLO: {}", x.nombre.to_uppercase()),
                varios => format!("SIN BANDAS · {}", turnos(varios.len())),
            }
        } else if p.len() == 1 && t.is_empty() {
            format!("SOLO: {}", p[0].nombre.to_uppercase())
        } else if p.len() < self.planes.len() {
            let bandas = format!("{} DE {} BANDAS", p.len(), self.planes.len());
            if sel.turnos.is_some() {
                format!("{bandas} · {}", turnos(t.len()))
            } else {
                bandas
            }
        } else {
            format!("{} DE {} TURNOS", t.len(), self.turnos.len())
        })
    }

    /// La selección que pide la orden `solo …` del control: `todo`, `aviones`, `alertas` o una
    /// lista de nombres de planes y turnos. Un nombre que es las dos cosas (hay un plan `adsb` y
    /// un turno `adsb`) se escribe `plan:adsb` o `turno:adsb`.
    pub fn de_palabras(&self, palabras: &[&str]) -> Result<Seleccion, String> {
        let hay = || {
            format!(
                "Planes: {}. Turnos: {}. Atajos: todo, aviones, alertas",
                self.planes.iter().map(|p| p.nombre.as_str()).collect::<Vec<_>>().join(", "),
                self.turnos.iter().map(|t| t.nombre.as_str()).collect::<Vec<_>>().join(", ")
            )
        };
        match palabras {
            [] => return Err(format!("solo necesita qué barrer. {}", hay())),
            ["todo"] => return Ok(Seleccion::default()),
            ["aviones"] => return self.solo_aviones(),
            ["alertas"] => return self.solo_alertas(),
            _ => {}
        }
        let (mut planes, mut turnos) = (Vec::new(), Vec::new());
        for palabra in palabras {
            let es_plan = |n: &str| self.planes.iter().any(|p| p.nombre == n);
            let es_turno = |n: &str| self.turnos.iter().any(|t| t.nombre == n);
            match palabra.split_once(':') {
                Some(("plan", n)) if es_plan(n) => planes.push(n.to_string()),
                Some(("turno", n)) if es_turno(n) => turnos.push(n.to_string()),
                None if es_plan(palabra) && es_turno(palabra) => {
                    return Err(format!("«{palabra}» es un plan de barrido y también un turno: escribe plan:{palabra} o turno:{palabra}"));
                }
                None if es_plan(palabra) => planes.push(palabra.to_string()),
                None if es_turno(palabra) => turnos.push(palabra.to_string()),
                _ => return Err(format!("no existe «{palabra}». {}", hay())),
            }
        }
        Ok(self.normalizar(&Seleccion { planes: Some(planes), turnos: Some(turnos) }).0)
    }

    /// La selección con un plan marcado o desmarcado.
    pub fn alternar_plan(&self, sel: &Seleccion, nombre: &str) -> Seleccion {
        let mut planes: Vec<String> = self.planes_de(sel).iter().map(|p| p.nombre.clone()).collect();
        match planes.iter().position(|n| n == nombre) {
            Some(i) => drop(planes.remove(i)),
            None => planes.push(nombre.to_string()),
        }
        self.normalizar(&Seleccion { planes: Some(planes), turnos: sel.turnos.clone() }).0
    }

    /// La selección con un turno marcado o desmarcado.
    pub fn alternar_turno(&self, sel: &Seleccion, nombre: &str) -> Seleccion {
        let mut turnos: Vec<String> = self.turnos_de(sel).iter().map(|t| t.nombre.clone()).collect();
        match turnos.iter().position(|n| n == nombre) {
            Some(i) => drop(turnos.remove(i)),
            None => turnos.push(nombre.to_string()),
        }
        self.normalizar(&Seleccion { planes: sel.planes.clone(), turnos: Some(turnos) }).0
    }

    /// El plan al que pertenece una frecuencia: el más angosto que la contiene.
    pub fn plan_de(&self, mhz: f64) -> Option<&Opcion> {
        self.planes.iter().filter(|p| p.inicio_mhz <= mhz && mhz <= p.fin_mhz).min_by(|a, b| (a.fin_mhz - a.inicio_mhz).total_cmp(&(b.fin_mhz - b.inicio_mhz)))
    }

    /// El plan que cubre una frecuencia o, si ninguno, el más cercano (de él sale la ganancia).
    pub fn plan_cercano(&self, mhz: f64) -> Option<&Opcion> {
        let distancia = |p: &Opcion| if mhz < p.inicio_mhz { p.inicio_mhz - mhz } else if mhz > p.fin_mhz { mhz - p.fin_mhz } else { 0.0 };
        self.planes.iter().min_by(|a, b| distancia(a).total_cmp(&distancia(b)).then((a.fin_mhz - a.inicio_mhz).total_cmp(&(b.fin_mhz - b.inicio_mhz))))
    }
}
