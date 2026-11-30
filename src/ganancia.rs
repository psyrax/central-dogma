//! Ganancia por plan, calibrada sola (SPEC-ganancia.md).
//!
//! Una sola ganancia no sirve para todo el espectro: de 88 a 162 MHz manda el ruido que entra por
//! la antena (más ganancia solo quita margen y la FM recorta el convertidor), y de 433 MHz para
//! arriba el piso es el del propio receptor (ahí falta ganancia). Aquí se decide cuál lleva cada
//! plan, y se vigila en cada barrido.
//!
//! Nada de esto depende del radio: se habla con la fuente por `FuenteIq::ganancias` y
//! `FuenteIq::fijar_ganancia`. Una fuente sin escalones (sintética, captura) deja todo inerte.
//! La ganancia nunca cambia dentro de un barrido: las decisiones de `tras_barrido` se aplican al
//! empezar el siguiente barrido de ese plan (`aplicar`).

use crate::bandas::{AjusteGanancia, Config, Ganancia, Plan};
use crate::barrido::{espectro_salto, geometria};
use crate::dsp::{percentil, Espectrometro};
use crate::fuente::FuenteIq;
use crate::registro::{ahora, Registro};
use crate::tablero::Tablero;
use anyhow::Result;
use num_complex::Complex32;
use std::sync::Mutex;

/// Las ganancias que ofrece el sintonizador R820T/R820T2 (dB). SoapySDR solo informa el rango.
pub const R820T_DB: [f64; 29] = [
    0.0, 0.9, 1.4, 2.7, 3.7, 7.7, 8.7, 12.5, 14.4, 15.7, 16.6, 19.7, 20.7, 22.9, 25.4, 28.0, 29.7, 32.8, 33.8, 36.4, 37.2, 38.6, 40.2, 42.1, 43.4, 43.9, 44.5, 48.0,
    49.6,
];

/// Ganancia con la que se abre el receptor cuando la global es `"auto"`, mientras cada plan
/// recibe la suya. Intermedia: ni recorta con la FM ni deja sordo el UHF.
pub const ARRANQUE_DB: f64 = 19.7;

/// Una muestra cuenta como «en el tope» si |I| o |Q| llega aquí (las muestras van de −1 a 1; el
/// RTL entrega 8 bits y sus extremos quedan en ±0.996).
pub const TOPE: f32 = 0.99;

/// Margen que debe quedar entre los picos y el tope para dar una ganancia por buena.
pub const MARGEN_PICO_DB: f64 = 3.0;

/// Piso propio de un receptor de 8 bits, para cuando no se pudo medir.
pub const PISO_PROPIO_DB: f64 = -45.0;

/// Saltos que se miden de un plan en cada paso de la búsqueda (repartidos por la banda): con
/// ~65 ms por salto y seis pasos, la calibración de un plan queda en unos tres segundos.
pub const SALTOS_DE_MEDIDA: usize = 8;

/// Escalones de un sintonizador del que solo se conoce el rango. Si el rango es el del R820T se
/// devuelve su tabla; si no, pasos de 1 dB (64 a lo más). Rango vacío = sin lista.
pub fn escalones(minimo: f64, maximo: f64) -> Vec<f64> {
    if !(maximo > minimo) || !minimo.is_finite() || !maximo.is_finite() {
        return Vec::new();
    }
    let (primero, ultimo) = (R820T_DB[0], R820T_DB[R820T_DB.len() - 1]);
    if (minimo - primero).abs() <= 0.5 && (maximo - ultimo).abs() <= 0.5 {
        return R820T_DB.to_vec();
    }
    let paso = ((maximo - minimo) / 63.0).max(1.0);
    let n = ((maximo - minimo) / paso).floor() as usize;
    let mut v: Vec<f64> = (0..=n).map(|i| minimo + i as f64 * paso).collect();
    if maximo - v[v.len() - 1] > 0.05 {
        v.push(maximo);
    }
    v
}

/// Cuánto se acercan las muestras al tope del convertidor.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Recorte {
    pub muestras: u64,
    /// Muestras con |I| o |Q| en el tope: recorte de verdad.
    pub en_tope: u64,
    /// `cerca[k]`: muestras cuyo pico cae entre −k dB y −(k−1) dB del tope (k = 0: en 0 dB o más).
    cerca: [u64; 9],
    /// La mayor |I| o |Q| vista.
    pub pico: f32,
}

/// 10^(−k/20) para k de 0 a 8.
const NIVELES: [f32; 9] = [1.0, 0.891_250_9, 0.794_328_2, 0.707_945_8, 0.630_957_3, 0.562_341_3, 0.501_187_2, 0.446_683_6, 0.398_107_2];

impl Recorte {
    pub fn contar(&mut self, muestras: &[Complex32]) {
        self.muestras += muestras.len() as u64;
        for m in muestras {
            let a = m.re.abs().max(m.im.abs());
            if a > self.pico {
                self.pico = a;
            }
            // Casi todas las muestras quedan lejos del tope: salen aquí.
            if a < NIVELES[8] {
                continue;
            }
            if a >= TOPE {
                self.en_tope += 1;
            }
            let k = NIVELES.iter().position(|n| a >= *n).unwrap_or(8);
            self.cerca[k] += 1;
        }
    }

    /// Fracción de muestras en el tope.
    pub fn fraccion(&self) -> f64 {
        self.en_tope as f64 / self.muestras.max(1) as f64
    }

    /// Fracción de muestras a menos de `margen_db` del tope. Redondea el margen hacia arriba al
    /// dB entero (peca de prudente) y no ve más allá de 8 dB.
    pub fn fraccion_a_menos_de(&self, margen_db: f64) -> f64 {
        let k = (margen_db.max(0.0).ceil() as usize).min(8);
        self.cerca[..=k].iter().sum::<u64>() as f64 / self.muestras.max(1) as f64
    }

    /// El pico en dB respecto al tope.
    pub fn pico_db(&self) -> f64 {
        20.0 * (self.pico as f64).max(1e-6).log10()
    }
}

/// Lo que se midió de un plan con una ganancia: en un barrido completo o en un paso de la búsqueda.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Medida {
    /// Mediana del piso de ruido de los saltos, en dB respecto al tope.
    pub piso_db: f64,
    pub recorte: Recorte,
}

/// De dónde sale la ganancia de un plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modo {
    /// Un número de `bandas.toml` (el del plan o el global).
    Fija(f64),
    /// Se calibra y se vigila.
    Auto,
    /// El control automático del propio chip (sin `ganancia_db` en `[radio]`).
    Chip,
}

impl Modo {
    pub fn clave(&self) -> &'static str {
        match self {
            Modo::Fija(_) => "fija",
            Modo::Auto => "auto",
            Modo::Chip => "chip",
        }
    }
}

/// Por qué quedó un plan en una ganancia.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motivo {
    /// Resultado de la búsqueda.
    Calibracion,
    /// El convertidor recortaba: un escalón abajo.
    Recorte,
    /// El piso llevaba varios barridos muy por debajo del objetivo: un escalón arriba.
    PisoBajo,
    /// El piso llevaba varios barridos muy por encima del objetivo: un escalón abajo.
    PisoAlto,
    /// El número de `bandas.toml` ya no es el que la base tenía anotado para el plan.
    Configuracion,
}

impl Motivo {
    pub fn clave(&self) -> &'static str {
        match self {
            Motivo::Calibracion => "calibración",
            Motivo::Recorte => "recorte",
            Motivo::PisoBajo => "piso bajo",
            Motivo::PisoAlto => "piso alto",
            Motivo::Configuracion => "configuración",
        }
    }
}

/// Un cambio de ganancia de un plan, para avisar y registrar.
#[derive(Debug, Clone, PartialEq)]
pub struct Cambio {
    pub plan: String,
    pub anterior_db: Option<f64>,
    pub db: f64,
    pub motivo: Motivo,
    /// Piso y fracción de recorte que llevaron a la decisión. En una calibración son los medidos
    /// ya con la ganancia elegida; en la vigilancia, los del barrido con la ganancia anterior.
    pub piso_db: f64,
    pub recorte: f64,
    /// Algo que el usuario debe saber (recorta aun en la mínima).
    pub aviso: Option<String>,
    /// Pasos de medición que costó (0 fuera de la calibración).
    pub medidas: usize,
}

impl Cambio {
    pub fn linea(&self) -> String {
        let de = self.anterior_db.map_or(String::new(), |a| format!(" (antes {a:.1})"));
        let aviso = self.aviso.as_ref().map_or(String::new(), |a| format!(" — {a}"));
        format!(
            "GANANCIA [{}] {} dB{de} por {} · piso {:.1} dB · recorte {:.2} %{aviso}",
            self.plan,
            decima(self.db),
            self.motivo.clave(),
            self.piso_db,
            self.recorte * 100.0
        )
    }
}

fn decima(db: f64) -> String {
    format!("{db:.1}")
}

/// Cómo va la ganancia de un plan.
#[derive(Debug, Clone, PartialEq)]
pub struct EstadoPlan {
    pub nombre: String,
    pub inicio_hz: f64,
    pub fin_hz: f64,
    pub fondo: bool,
    pub modo: Modo,
    /// La ganancia en uso. `None` = la decide el chip, o es `"auto"` y aún no se calibra.
    pub db: Option<f64>,
    /// Lo último medido en un barrido (o en la calibración).
    pub piso_db: Option<f64>,
    pub recorte: Option<f64>,
    pub pico_db: Option<f64>,
    /// El último cambio: motivo y ganancia anterior.
    pub ultimo: Option<(Motivo, Option<f64>)>,
    pub aviso: Option<String>,
    /// Barridos del plan desde su último cambio.
    desde_cambio: u32,
    /// Barridos seguidos con el piso bajo y sin recorte; y con el piso alto.
    bajos: u32,
    altos: u32,
    /// Ganancia a la que no se vuelve todavía, y cuántos barridos faltan.
    veda: Option<(f64, u32)>,
}

/// La ganancia de todos los planes: qué pide la configuración, qué hay puesto y qué se decide.
#[derive(Debug, Clone)]
pub struct Control {
    cfg: Config,
    escalones: Vec<f64>,
    planes: Vec<EstadoPlan>,
    /// La global: lo que se pone fuera de todo plan.
    global: Modo,
    piso_propio_db: Option<f64>,
    /// Lo que el receptor tiene puesto. `None` = no se sabe (recién abierto): `aplicar` lo pone.
    puesta: Option<Option<f64>>,
}

impl Control {
    /// Conoce todos los planes de la configuración (también los de fondo), porque una señal
    /// fija puede caer en un plan que no se está barriendo.
    pub fn nuevo(cfg: &Config) -> Self {
        let global = match cfg.radio.ganancia_db {
            Some(Ganancia::Fija(db)) => Modo::Fija(db),
            Some(Ganancia::Auto) => Modo::Auto,
            None => Modo::Chip,
        };
        let planes = cfg
            .planes
            .iter()
            .map(|p| {
                let modo = match p.ganancia_db {
                    Some(Ganancia::Fija(db)) => Modo::Fija(db),
                    Some(Ganancia::Auto) => Modo::Auto,
                    None => global,
                };
                EstadoPlan {
                    nombre: p.nombre.clone(),
                    inicio_hz: p.inicio_hz(),
                    fin_hz: p.fin_hz(),
                    fondo: p.fondo,
                    modo,
                    db: match modo {
                        Modo::Fija(db) => Some(db),
                        _ => None,
                    },
                    piso_db: None,
                    recorte: None,
                    pico_db: None,
                    ultimo: None,
                    aviso: None,
                    desde_cambio: 0,
                    bajos: 0,
                    altos: 0,
                    veda: None,
                }
            })
            .collect();
        Control { cfg: cfg.clone(), escalones: Vec::new(), planes, global, piso_propio_db: cfg.ganancia.piso_propio_db, puesta: None }
    }

    /// El receptor se acaba de abrir (o reabrir tras un turno o una caída): trae la ganancia de
    /// arranque, así que hay que volver a poner la del plan en curso. Lo calibrado se conserva.
    pub fn reabierto(&mut self, fuente: &dyn FuenteIq) {
        self.escalones = fuente.ganancias();
        self.puesta = None;
    }

    /// La fuente no tiene ganancia que ajustar: nada de esto hace nada.
    pub fn inerte(&self) -> bool {
        self.escalones.is_empty()
    }

    /// ¿La configuración pide algo distinto de «una sola ganancia para todo»? Si no, el receptor
    /// se queda como lo abrió `[radio] ganancia_db` y jamás se le toca: lo de siempre.
    pub fn pide_algo(&self) -> bool {
        self.planes.iter().any(|p| p.modo != self.global) || self.global == Modo::Auto
    }

    /// Hay algo que hacer: la configuración lo pide y la fuente lo permite.
    pub fn activo(&self) -> bool {
        self.pide_algo() && !self.inerte()
    }

    pub fn escalones(&self) -> &[f64] {
        &self.escalones
    }

    pub fn recorte_max(&self) -> f64 {
        self.cfg.ganancia.recorte_max
    }

    pub fn planes(&self) -> &[EstadoPlan] {
        &self.planes
    }

    pub fn plan(&self, nombre: &str) -> Option<&EstadoPlan> {
        self.planes.iter().find(|p| p.nombre == nombre)
    }

    fn indice(&self, nombre: &str) -> Option<usize> {
        self.planes.iter().position(|p| p.nombre == nombre)
    }

    pub fn piso_propio_db(&self) -> Option<f64> {
        self.piso_propio_db
    }

    /// El piso que no conviene rebasar: el propio más el objetivo.
    pub fn objetivo_db(&self) -> f64 {
        self.piso_propio_db.unwrap_or(PISO_PROPIO_DB) + self.cfg.ganancia.objetivo_db
    }

    /// La ganancia conocida con la que se barre este plan (para referir las potencias). `None`
    /// si la fuente no tiene ganancia, si la decide el chip o si el plan no existe.
    pub fn db_de(&self, nombre: &str) -> Option<f64> {
        if self.inerte() {
            return None;
        }
        self.plan(nombre).and_then(|p| p.db)
    }

    /// Planes en `"auto"` de esta lista que todavía no tienen ganancia.
    pub fn pendientes(&self, nombres: &[String]) -> Vec<String> {
        if self.inerte() {
            return Vec::new();
        }
        nombres.iter().filter(|n| self.plan(n).is_some_and(|p| p.modo == Modo::Auto && p.db.is_none())).cloned().collect()
    }

    /// Una ganancia guardada (de la base) para un plan en `"auto"`: se arranca con ella en vez de
    /// buscar. Se ajusta al escalón más cercano. Devuelve si se aceptó.
    pub fn recordar(&mut self, nombre: &str, db: f64) -> bool {
        let Some(e) = self.cercano(db) else { return false };
        let db = self.escalones[e];
        match self.indice(nombre).map(|i| &mut self.planes[i]) {
            Some(p) if p.modo == Modo::Auto && p.db.is_none() => {
                p.db = Some(db);
                true
            }
            _ => false,
        }
    }

    fn cercano(&self, db: f64) -> Option<usize> {
        (0..self.escalones.len()).min_by(|a, b| (self.escalones[*a] - db).abs().total_cmp(&(self.escalones[*b] - db).abs()))
    }

    /// El plan cuya ganancia le toca a una frecuencia: el más angosto que la cubre sin ser de
    /// fondo; si ninguno la cubre, el más cercano (la TV de UHF queda con la del plan de UHF
    /// vecino); y solo si no hay otro, uno de fondo.
    pub fn plan_para(&self, hz: f64) -> Option<String> {
        let distancia = |p: &EstadoPlan| if hz < p.inicio_hz { p.inicio_hz - hz } else if hz > p.fin_hz { hz - p.fin_hz } else { 0.0 };
        let frente: Vec<&EstadoPlan> = self.planes.iter().filter(|p| !p.fondo).collect();
        let candidatos = if frente.is_empty() { self.planes.iter().collect() } else { frente };
        candidatos
            .into_iter()
            .min_by(|a, b| distancia(a).total_cmp(&distancia(b)).then((a.fin_hz - a.inicio_hz).total_cmp(&(b.fin_hz - b.inicio_hz))))
            .map(|p| p.nombre.clone())
    }

    fn poner(&mut self, fuente: &mut dyn FuenteIq, db: Option<f64>) -> Result<()> {
        if self.puesta != Some(db) {
            fuente.fijar_ganancia(db)?;
            self.puesta = Some(db);
        }
        Ok(())
    }

    /// Pone en el receptor la ganancia de este plan, si no es la que ya tiene. Se llama antes de
    /// cada barrido: es el único momento en que la ganancia de un plan cambia.
    pub fn aplicar(&mut self, fuente: &mut dyn FuenteIq, nombre: &str) -> Result<Option<f64>> {
        if !self.activo() {
            return Ok(self.db_de(nombre));
        }
        let Some(i) = self.indice(nombre) else { return Ok(None) };
        let db = match self.planes[i].modo {
            Modo::Chip => None,
            // Un plan en «auto» que no se alcanzó a calibrar va con la de arranque.
            _ => Some(self.planes[i].db.unwrap_or(ARRANQUE_DB)),
        };
        self.poner(fuente, db)?;
        Ok(db)
    }

    /// Mide el piso y el recorte de un plan con la ganancia que tenga puesta el receptor, en
    /// unos cuantos saltos repartidos por la banda y con la misma cuenta que usa el barrido.
    fn medir(&self, fuente: &mut dyn FuenteIq, plan: &Plan, saltos: usize) -> Result<Medida> {
        let g = geometria(plan, fuente.tasa());
        let total = g.centros.len();
        let elegidos: Vec<usize> = if total <= saltos {
            (0..total).collect()
        } else if saltos <= 1 {
            vec![total / 2]
        } else {
            (0..saltos).map(|k| k * (total - 1) / (saltos - 1)).collect()
        };
        let mut esp = Espectrometro::nuevo(g.n);
        let mut muestras = vec![Complex32::default(); g.n * self.cfg.bloques(g.n).max(1)];
        let mut recorte = Recorte::default();
        let mut pisos = Vec::with_capacity(elegidos.len());
        for k in elegidos {
            fuente.sintonizar(g.centros[k])?;
            fuente.leer(&mut muestras)?;
            recorte.contar(&muestras);
            pisos.push(espectro_salto(&mut esp, &muestras, &g, &self.cfg.deteccion).1);
        }
        Ok(Medida { piso_db: percentil(&pisos, 50.0) as f64, recorte })
    }

    /// Mide el piso propio del receptor: el piso más bajo entre los planes dados con la ganancia
    /// mínima, un salto a media banda de cada uno. Donde entra ruido por la antena sale más alto;
    /// donde no (UHF), sale el del receptor. Con `[ganancia] piso_propio_db` no se mide.
    pub fn medir_piso_propio(&mut self, fuente: &mut dyn FuenteIq, nombres: &[String]) -> Result<f64> {
        if let Some(p) = self.piso_propio_db {
            return Ok(p);
        }
        let Some(minima) = self.escalones.first().copied() else { return Ok(PISO_PROPIO_DB) };
        self.poner(fuente, Some(minima))?;
        let mut menor = f64::INFINITY;
        for p in self.cfg.planes.clone().iter().filter(|p| nombres.contains(&p.nombre)) {
            menor = menor.min(self.medir(fuente, p, 1)?.piso_db);
        }
        let piso = if menor.is_finite() { menor } else { PISO_PROPIO_DB };
        self.piso_propio_db = Some(piso);
        Ok(piso)
    }

    /// ¿Sirve esta ganancia para el plan? Recorta (o no deja margen), o mete más ruido del útil.
    fn juzgar(&self, m: &Medida) -> Juicio {
        let aj = &self.cfg.ganancia;
        if m.recorte.fraccion() > aj.recorte_max || m.recorte.fraccion_a_menos_de(MARGEN_PICO_DB) > aj.recorte_max {
            Juicio::Recorta
        } else if m.piso_db > self.objetivo_db() {
            Juicio::Ruido
        } else {
            Juicio::Bien
        }
    }

    /// Busca la ganancia más alta que no recorta y cuyo piso no pasa del objetivo. Bisección
    /// sobre los escalones (las dos condiciones empeoran al subir): la máxima primero —es la
    /// respuesta en UHF y cuesta una sola medición— y a lo más seis mediciones en total.
    /// No cambia el estado del plan: eso lo hace `calibrar`.
    pub fn buscar(&mut self, fuente: &mut dyn FuenteIq, nombre: &str) -> Result<Cambio> {
        let plan = self.cfg.planes.iter().find(|p| p.nombre == nombre).cloned().ok_or_else(|| anyhow::anyhow!("no existe el plan «{nombre}»"))?;
        if self.inerte() {
            anyhow::bail!("esta fuente no tiene ganancia que ajustar");
        }
        let n = self.escalones.len();
        let mut medidas = 0usize;
        let mut probar = |yo: &mut Self, i: usize| -> Result<(Medida, Juicio)> {
            let db = yo.escalones[i];
            yo.poner(fuente, Some(db))?;
            let m = yo.medir(fuente, &plan, SALTOS_DE_MEDIDA)?;
            medidas += 1;
            Ok((m, yo.juzgar(&m)))
        };
        let (m, j) = probar(self, n - 1)?;
        // (escalón, lo medido en él, juicio)
        let mut elegido = (n - 1, m, j);
        if j != Juicio::Bien {
            let (mut lo, mut hi) = (0usize, n - 1);
            let mut bueno: Option<(usize, Medida)> = None;
            let mut minimo: Option<(Medida, Juicio)> = None;
            while lo < hi {
                let medio = (lo + hi) / 2;
                let (m, j) = probar(self, medio)?;
                if medio == 0 {
                    minimo = Some((m, j));
                }
                if j == Juicio::Bien {
                    bueno = Some((medio, m));
                    lo = medio + 1;
                } else {
                    hi = medio;
                }
            }
            elegido = match (bueno, minimo) {
                (Some((i, m)), _) => (i, m, Juicio::Bien),
                // Ninguna sirve: la mínima. Si `hi` llegó a 0 la mínima ya se midió.
                (None, Some((m, j))) => (0, m, j),
                (None, None) => {
                    let (m, j) = probar(self, 0)?;
                    (0, m, j)
                }
            };
        }
        let (i, m, juicio) = elegido;
        let aviso = match juicio {
            Juicio::Recorta => Some("recorta aun con la ganancia mínima: hace falta un filtro o un atenuador".to_string()),
            Juicio::Ruido if i == 0 => Some(format!("el ruido de antena ya rebasa el objetivo ({:.1} dB) con la ganancia mínima", self.objetivo_db())),
            _ => None,
        };
        Ok(Cambio {
            plan: nombre.to_string(),
            anterior_db: self.plan(nombre).and_then(|p| p.db),
            db: self.escalones[i],
            motivo: Motivo::Calibracion,
            piso_db: m.piso_db,
            recorte: m.recorte.fraccion(),
            aviso,
            medidas,
        })
    }

    /// Calibra un plan en `"auto"`: busca su ganancia y la adopta.
    pub fn calibrar(&mut self, fuente: &mut dyn FuenteIq, nombre: &str) -> Result<Cambio> {
        let c = self.buscar(fuente, nombre)?;
        if let Some(i) = self.indice(nombre) {
            let p = &mut self.planes[i];
            if p.modo == Modo::Auto {
                p.db = Some(c.db);
                p.piso_db = Some(c.piso_db);
                p.recorte = Some(c.recorte);
                p.ultimo = Some((Motivo::Calibracion, c.anterior_db));
                p.aviso = c.aviso.clone();
                p.desde_cambio = 0;
                p.bajos = 0;
                p.altos = 0;
                p.veda = None;
            }
        }
        Ok(c)
    }

    /// Vigilancia: lo medido en un barrido completo de un plan. Devuelve el cambio decidido, que
    /// se aplica al empezar el siguiente barrido de ese plan (nunca a media banda).
    ///
    /// - Recorta → un escalón abajo, en el acto.
    /// - `barridos` seguidos con el piso bajo `objetivo − histéresis`, sin recorte, y con margen
    ///   para el escalón siguiente → un escalón arriba.
    /// - `barridos` seguidos con el piso sobre `objetivo + histéresis` → un escalón abajo.
    ///
    /// Contra la oscilación: la banda muerta de la histéresis, el mínimo de barridos entre
    /// cambios, la veda de la ganancia de la que se acaba de bajar, y que para subir se exige
    /// que el piso y los picos previstos (lo medido más el tamaño del escalón) sigan cabiendo.
    pub fn tras_barrido(&mut self, nombre: &str, m: &Medida) -> Option<Cambio> {
        if self.inerte() {
            return None;
        }
        let aj: AjusteGanancia = self.cfg.ganancia.clone();
        let objetivo = self.objetivo_db();
        let i = self.indice(nombre)?;
        let recorte = m.recorte.fraccion();
        {
            let p = &mut self.planes[i];
            p.piso_db = Some(m.piso_db);
            p.recorte = Some(recorte);
            p.pico_db = Some(m.recorte.pico_db());
        }
        let actual = self.planes[i].db?;
        if self.planes[i].modo != Modo::Auto || !aj.vigilar {
            return None;
        }
        let e = self.cercano(actual)?;
        let escalones = self.escalones.clone();
        let p = &mut self.planes[i];
        p.desde_cambio = p.desde_cambio.saturating_add(1);
        if let Some((_, faltan)) = p.veda.as_mut() {
            *faltan = faltan.saturating_sub(1);
            if *faltan == 0 {
                p.veda = None;
            }
        }
        let recorta = recorte > aj.recorte_max;
        let decidir = |p: &mut EstadoPlan, a: usize, motivo: Motivo| {
            let db = escalones[a];
            if a < e {
                p.veda = Some((actual, aj.veda_barridos));
            }
            p.db = Some(db);
            p.ultimo = Some((motivo, Some(actual)));
            p.aviso = None;
            p.desde_cambio = 0;
            p.bajos = 0;
            p.altos = 0;
            Some(Cambio { plan: p.nombre.clone(), anterior_db: Some(actual), db, motivo, piso_db: m.piso_db, recorte, aviso: None, medidas: 0 })
        };
        if recorta {
            p.bajos = 0;
            p.altos = 0;
            if e == 0 {
                p.aviso = Some("recorta aun con la ganancia mínima: hace falta un filtro o un atenuador".into());
                return None;
            }
            return decidir(p, e - 1, Motivo::Recorte);
        }
        if m.piso_db < objetivo - aj.histeresis_db {
            p.bajos += 1;
            p.altos = 0;
        } else if m.piso_db > objetivo + aj.histeresis_db {
            p.altos += 1;
            p.bajos = 0;
        } else {
            p.bajos = 0;
            p.altos = 0;
        }
        if p.desde_cambio < aj.barridos {
            return None;
        }
        if p.bajos >= aj.barridos && e + 1 < escalones.len() {
            let siguiente = escalones[e + 1];
            let salto = siguiente - actual;
            let vedada = p.veda.is_some_and(|(db, _)| siguiente >= db - 0.05);
            let cabe_el_piso = m.piso_db + salto <= objetivo;
            let caben_los_picos = m.recorte.fraccion_a_menos_de(MARGEN_PICO_DB + salto) <= aj.recorte_max;
            if !vedada && cabe_el_piso && caben_los_picos {
                return decidir(p, e + 1, Motivo::PisoBajo);
            }
            return None;
        }
        if p.altos >= aj.barridos && e > 0 {
            return decidir(p, e - 1, Motivo::PisoAlto);
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Juicio {
    Bien,
    Recorta,
    Ruido,
}

// ------------------------------------------------------------------ lo que hace el motor con esto

/// Avisa de un cambio de ganancia (terminal y muro), lo anota en la base y, si la ganancia del
/// plan ya no es la que la base conocía, reinicia su historia de piso para que el salto no salga
/// como anomalía.
pub fn anotar(c: &Cambio, control: &Control, registro: Option<&Mutex<Registro>>, tablero: &Tablero) {
    let linea = c.linea();
    println!("      {linea}");
    // Una calibración que sale bien no es noticia para el muro; un cambio en marcha o un aviso, sí.
    if c.motivo != Motivo::Calibracion || c.aviso.is_some() {
        tablero.avisos(ahora(), &[linea]);
    }
    if let Some(reg) = registro {
        match reg.lock().unwrap_or_else(|e| e.into_inner()).ganancia_asentar(ahora(), c, true) {
            Ok(true) => eprintln!("ganancia: la historia de piso de «{}» empieza de nuevo con {:.1} dB", c.plan, c.db),
            Ok(false) => {}
            Err(e) => eprintln!("dogma: no se pudo anotar la ganancia de «{}» en la base: {e:#}", c.plan),
        }
    }
    tablero.publicar_ganancia(control, Some((&c.plan, ahora())));
}

/// Deja lista la ganancia de estos planes: los de número fijo se cotejan con la base, los de
/// «auto» arrancan con la guardada si es reciente y, si no, se calibran. Con un `bandas.toml` de
/// una sola ganancia fija no se mide ni se toca nada del receptor.
pub fn preparar(control: &mut Control, fuente: &mut dyn FuenteIq, nombres: &[String], registro: Option<&Mutex<Registro>>, tablero: &Tablero) -> Result<()> {
    if control.inerte() {
        if control.pide_algo() {
            eprintln!("ganancia: {} no tiene ganancia que ajustar; «auto» y las ganancias por plan no hacen nada aquí", fuente.nombre());
        }
        tablero.publicar_ganancia(control, None);
        return Ok(());
    }
    if let Some(reg) = registro {
        let mut reg = reg.lock().unwrap_or_else(|e| e.into_inner());
        for nombre in nombres {
            // Un número fijo que cambió en bandas.toml: el piso aprendido ya no vale.
            if let Some(Modo::Fija(db)) = control.plan(nombre).map(|p| p.modo) {
                let previa = reg.ganancia_guardada(nombre).ok().flatten();
                if !previa.is_some_and(|(_, g)| (g - db).abs() <= 0.05) {
                    let c = Cambio { plan: nombre.clone(), anterior_db: previa.map(|p| p.1), db, motivo: Motivo::Configuracion, piso_db: f64::NAN, recorte: 0.0, aviso: None, medidas: 0 };
                    match reg.ganancia_asentar(ahora(), &c, false) {
                        Ok(true) => eprintln!("ganancia: «{nombre}» pasa a {db:.1} dB por bandas.toml; su historia de piso empieza de nuevo"),
                        Ok(false) => {}
                        Err(e) => eprintln!("dogma: no se pudo anotar la ganancia de «{nombre}» en la base: {e:#}"),
                    }
                }
            }
        }
        let caduca_s = (control.cfg.ganancia.caduca_h * 3600.0) as i64;
        for nombre in control.pendientes(nombres) {
            if let Ok(Some((ts, db))) = reg.ganancia_guardada(&nombre) {
                if ahora() - ts <= caduca_s && control.recordar(&nombre, db) {
                    eprintln!("ganancia: «{nombre}» arranca con {db:.1} dB, guardada hace {} min (dogma --calibrar la busca de nuevo)", (ahora() - ts) / 60);
                }
            }
        }
    }
    let hay_auto = nombres.iter().any(|n| control.plan(n).is_some_and(|p| p.modo == Modo::Auto));
    if hay_auto && control.piso_propio_db().is_none() {
        let propio = control.medir_piso_propio(fuente, nombres)?;
        eprintln!("ganancia: piso propio del receptor {propio:.1} dB; el piso de cada plan no debe pasar de {:.1} dB", control.objetivo_db());
    }
    for nombre in control.pendientes(nombres) {
        let c = control.calibrar(fuente, &nombre)?;
        anotar(&c, control, registro, tablero);
    }
    tablero.publicar_ganancia(control, None);
    Ok(())
}
