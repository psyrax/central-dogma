//! El tablero: lo que el motor publica para que la pantalla lo dibuje.
//!
//! No depende de nada gráfico (se prueba sin ventana) y todo lo que guarda tiene tope: `dogma`
//! corre días y aquí nada puede crecer sin límite.

use crate::bandas::{Config, Plan};
use crate::barrido::EspectroBanda;
use crate::catalogo::Senal;
use crate::detector::Contacto;
use crate::fija::{Medida, Ventana};
use crate::registro::Registro;
use crate::sondas::{Posicion, Sondas};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Columnas a las que se reduce cada barrido (un espectro puede traer decenas de miles de bins).
pub const COLUMNAS: usize = 960;
pub const FILAS_CASCADA: usize = 160;
pub const MAX_VISTOS: usize = 400;
pub const MAX_AVISOS: usize = 60;
pub const MAX_EMISORES: usize = 80;
pub const MAX_RECORRIDO: usize = 2000;
/// Rango de la cascada, en dB sobre el piso.
pub const CASCADA_DB: (f32, f32) = (-3.0, 30.0);

/// Un barrido reducido a `COLUMNAS` columnas: en cada una queda el bin más fuerte, para que una
/// señal angosta no desaparezca al reducir.
#[derive(Debug, Clone, PartialEq)]
pub struct Traza {
    pub inicio_hz: f64,
    pub fin_hz: f64,
    pub db: Vec<f32>,
    pub piso_db: Vec<f32>,
}

pub fn reducir(e: &EspectroBanda, columnas: usize) -> Traza {
    let n = e.db.len();
    let columnas = columnas.min(n).max(1);
    let (mut db, mut piso) = (Vec::with_capacity(columnas), Vec::with_capacity(columnas));
    for c in 0..columnas {
        let (a, b) = (c * n / columnas, ((c + 1) * n / columnas).max(c * n / columnas + 1).min(n));
        if a >= n {
            break;
        }
        db.push(e.db[a..b].iter().copied().fold(f32::MIN, f32::max));
        piso.push(e.piso_db[a]);
    }
    Traza { inicio_hz: e.f0_hz, fin_hz: e.f0_hz + n as f64 * e.bin_hz, db, piso_db: piso }
}

/// Una fila de la cascada: dB sobre el piso llevados a 0–255.
pub fn fila_cascada(t: &Traza) -> Vec<u8> {
    let (lo, hi) = CASCADA_DB;
    t.db.iter().zip(&t.piso_db).map(|(d, p)| (((d - p - lo) / (hi - lo)).clamp(0.0, 1.0) * 255.0) as u8).collect()
}

#[derive(Debug, Clone)]
pub struct VistaPlan {
    pub nombre: String,
    pub titulo: String,
    pub inicio_mhz: f64,
    pub fin_mhz: f64,
    pub paso_khz: f64,
    pub modulacion: String,
    pub traza: Option<Traza>,
    /// La fila más reciente va al frente.
    pub cascada: VecDeque<Vec<u8>>,
    pub barridos: u64,
    pub ultimo: Option<Instant>,
    pub piso_db: f32,
    pub contactos: usize,
    pub segundos: f64,
    /// Centros (Hz) de los contactos del último barrido.
    pub marcas: Vec<f64>,
}

/// Una señal vista en esta sesión.
#[derive(Debug, Clone, PartialEq)]
pub struct Visto {
    pub plan: String,
    /// Frecuencia en la rejilla del plan.
    pub canal_hz: i64,
    pub ancho_hz: f64,
    pub pico_db: f32,
    pub snr_db: f32,
    pub clase: String,
    pub primera: i64,
    pub ultima: i64,
    pub veces: u32,
    /// No estaba en la base (o, sin base, es la primera vez en la sesión).
    pub nuevo: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fase {
    Arrancando,
    Barriendo,
    Turno(String),
    /// El motor falló; se reintenta. El texto es el error tal cual.
    Fallo(String),
    Terminado,
    /// El receptor está quieto en una señal (su nombre); no se barre.
    Fija(String),
}

/// Frecuencias excluidas de «seguir» que se recuerdan en una sesión.
pub const MAX_EXCLUIDAS: usize = 200;

/// Estaciones con RDS por pasar a la base que se aguantan en la cola (sin registro, nadie la vacía).
pub const MAX_RDS_POR_GUARDAR: usize = 50;
/// Nombres RDS de la base que se tienen a la mano para CONTACTOS.
pub const MAX_RDS_CONOCIDOS: usize = 300;

/// Historia del nivel de la señal fija que se guarda (a 5 lecturas por segundo, unos 2 minutos).
pub const MAX_HISTORIA: usize = 600;

/// La señal en la que el receptor está quieto.
#[derive(Debug, Clone)]
pub struct Fija {
    pub senal: Senal,
    /// Su ventana, con espectro y cascada, como la de un plan.
    pub vista: VistaPlan,
    pub nivel_db: f32,
    pub sobre_piso_db: f32,
    pub desvio_hz: f32,
    /// Rebasa el umbral de detección en la última lectura.
    pub presente: bool,
    /// Nivel sobre el piso de cada lectura; la más reciente al final.
    pub historia: VecDeque<f32>,
    pub lecturas: u64,
    pub presentes: u64,
    pub desde: Instant,
    /// El escáner se detuvo aquí solo (`Some` = tope de la estancia en segundos); `None` = la fijó el usuario.
    pub seguida: Option<f64>,
    /// El RDS de la estación, si es FM de radiodifusión y ya se leyó algo (del mismo flujo que se
    /// demodula; ver `fija::oir`). Se va con la señal fija.
    pub rds: Option<crate::rds::EnVivo>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Emisor {
    pub protocolo: String,
    pub identificador: String,
    pub descripcion: String,
    pub frecuencia_hz: Option<i64>,
    pub ultima_vez: i64,
    pub veces: i64,
    pub potencia_db: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct EstadoSonda {
    pub nombre: String,
    pub titulo: String,
    pub protocolo: String,
    pub corriendo: bool,
    pub caidas: u32,
    pub distintos: usize,
    pub nuevos: usize,
}

#[derive(Debug, Clone, Default)]
pub struct EstadoTurno {
    pub nombre: String,
    pub titulo: String,
    pub protocolo: String,
    pub activo: bool,
    pub corridas: u64,
    pub ultima: Option<i64>,
    pub mensajes: usize,
    pub problema: Option<String>,
}

/// Lecturas del equipo (ver `sistema`). `None` = no hay dato, nunca un valor inventado.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Equipo {
    pub temperatura_c: Option<f64>,
    pub carga: Option<f64>,
    pub memoria_usada_mb: Option<f64>,
    pub memoria_total_mb: Option<f64>,
    pub rss_mb: Option<f64>,
    pub consumo_w: Option<f64>,
    pub disco_libre_gb: Option<f64>,
}

/// Un canal de alerta temprana y lo último que se midió en él.
#[derive(Debug, Clone, PartialEq)]
pub struct CanalAlerta {
    pub mhz: f64,
    /// Potencia del canal sobre el piso, en dB. `None` = todavía no se ha medido en esta sesión.
    pub sobre_piso_db: Option<f32>,
    /// Rebasaba el umbral en la última medición.
    pub presente: bool,
    /// Última vez que se le vio portadora (segundos Unix).
    pub ultima_portadora: Option<i64>,
}

/// El último encabezado SAME que se oyó.
#[derive(Debug, Clone, PartialEq)]
pub struct SameVisto {
    pub ts: i64,
    pub mhz: f64,
    pub same: crate::same::Same,
}

/// El último boletín registrado. Su texto es dato captado del aire: se muestra, no se obedece.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoletinVisto {
    /// Fila en la tabla `boletines`. `None` = se corre sin registro.
    pub id: Option<i64>,
    pub ts: i64,
    pub mhz: f64,
    pub segundos: f64,
    pub nivel_db: f64,
    /// Encabezado SAME crudo, si lo hubo.
    pub same: Option<String>,
    /// `1050` o `853+960` si sonó el tono de atención.
    pub tono: Option<String>,
    /// pendiente | transcribiendo | listo | sin-voz | sin-whisper | tope | error | silencio | corto | sin-audio | omitido
    pub estado: String,
    /// Transcripción automática; puede equivocarse.
    pub texto: Option<String>,
    /// Por qué no hay texto o audio, y qué hacer.
    pub nota: Option<String>,
    pub con_audio: bool,
    /// ¿Se oyó el mensaje SAME entero? `si` | `sin-final` | `sin-inicio` | `no-aplica`.
    pub completo: Option<String>,
}

/// Todo lo que la pantalla ALERTAS necesita: lo publica la escucha de los canales de alerta
/// temprana (`alerta.rs`) y la cola de transcripción.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoAlerta {
    /// `[alerta] activo` de bandas.toml.
    pub activo: bool,
    /// Los siete canales, de menor a mayor frecuencia.
    pub canales: Vec<CanalAlerta>,
    /// dB sobre el piso para dar un canal por portadora.
    pub umbral_db: f32,
    /// El receptor está en los canales de alerta ahora mismo.
    pub escuchando: bool,
    /// Modo `--alerta`: escucha continua, sin barrido. Fuera de él solo se escucha unos segundos
    /// cada tantas vueltas y una alerta real casi seguro se pierde.
    pub continuo: bool,
    /// Canal que se está demodulando (MHz). `None` = ninguno trae portadora.
    pub canal_abierto: Option<f64>,
    /// Segundos de cada escucha y cada cuántas vueltas toca (fuera del modo continuo).
    pub segundos: f64,
    pub cada: u64,
    /// Si está, la escucha va por tiempo (minutos) y no por vueltas.
    pub cada_min: Option<f64>,
    /// Última vez que el receptor estuvo en estos canales.
    pub ultima_escucha: Option<i64>,
    /// Última vez que alguno trajo portadora.
    pub ultima_portadora: Option<i64>,
    pub ultimo_same: Option<SameVisto>,
    pub ultimo_boletin: Option<BoletinVisto>,
    /// Boletines registrados en esta sesión.
    pub boletines: u64,
    /// Boletines en la base (todas las sesiones).
    pub boletines_en_base: Option<i64>,
    /// Boletines que esperan transcripción, y el que se está transcribiendo.
    pub cola: usize,
    pub transcribiendo: Option<i64>,
    /// Algo que el usuario debe saber (falta whisper, falta multimon-ng, tope de disco).
    pub aviso: Option<String>,
    /// Hay una escucha a pedido (`alerta ahora`) esperando turno o corriendo. Se apaga al terminar.
    pub pedida: bool,
    /// Cuándo se pidió la que está en `pedida` (segundos Unix).
    pub pedida_ts: Option<i64>,
    /// Cómo acabó la última escucha a pedido de esta sesión.
    pub ultima_pedida: Option<PedidaHecha>,
}

/// Lo que dejó una escucha de alerta a pedido. Solo números y texto del programa.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PedidaHecha {
    /// Cuándo se pidió, cuándo empezó a escuchar y cuándo terminó (segundos Unix).
    pub pedida_ts: i64,
    pub inicio_ts: Option<i64>,
    pub fin_ts: i64,
    pub segundos: f64,
    /// Boletines que salieron de esta escucha.
    pub boletines: usize,
    pub mas_fuerte_mhz: Option<f64>,
    pub mas_fuerte_db: Option<f32>,
    /// Por qué no corrió (lo escribe dogma). `None` = corrió.
    pub error: Option<String>,
}

/// Aviones que se muestran a la vez (los oídos más recientemente).
pub const MAX_AVIONES: usize = 40;

/// Un avión oído por ADS-B en esta sesión. Todo sale de lo que el avión difunde; el indicativo ya
/// viene validado (A–Z, 0–9 y espacio) y el país sale de la tabla de bloques de la OACI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AvionVisto {
    /// Dirección ICAO: seis dígitos hex en mayúsculas.
    pub icao: String,
    pub indicativo: Option<String>,
    /// País que asignó la dirección. `None` = no está en la tabla.
    pub pais: Option<String>,
    /// Código de categoría de emisor (`A3`); su nombre: `adsb::categoria_nombre`.
    pub categoria: Option<String>,
    pub altitud_ft: Option<i32>,
    pub velocidad_kt: Option<f64>,
    /// Hacia dónde va, en grados desde el norte.
    pub rumbo: Option<f64>,
    /// Régimen de ascenso (positivo) o descenso, en pies por minuto.
    pub vertical_fpm: Option<i32>,
    /// Código de transpondedor: cuatro dígitos del 0 al 7.
    pub codigo: Option<String>,
    /// Última posición confirmada (lat, lon) y cuándo.
    pub posicion: Option<(f64, f64)>,
    pub ts_posicion: Option<i64>,
    /// Distancia desde el deck y hacia dónde queda (grados desde el norte), medidas cuando se
    /// oyó esa posición. `None` = no había GPS.
    pub distancia_km: Option<f64>,
    pub marcacion: Option<f64>,
    pub primera_vez: i64,
    pub ultima_vez: i64,
    /// Tramas válidas en esta sesión.
    pub mensajes: u64,
}

/// Lo que el muro necesita de los aviones: lo publica el turno `adsb` (o el modo `--adsb`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoAviones {
    /// Hay un turno de formato `adsb` activo en bandas.toml (o se corre `--adsb`).
    pub activo: bool,
    /// El receptor está en 1090 MHz ahora mismo.
    pub escuchando: bool,
    /// Modo `--adsb`: escucha continua, sin barrido.
    pub continuo: bool,
    /// Programa que decodifica (`dump1090-mutability`, `rtl_adsb`).
    pub decodificador: String,
    /// Segundos de cada escucha y cada cuántas vueltas toca (fuera del modo continuo).
    pub segundos: f64,
    pub cada: u64,
    pub ultima_escucha: Option<i64>,
    /// Los oídos más recientemente, primero el último; como mucho `MAX_AVIONES`.
    pub recientes: Vec<AvionVisto>,
    /// Aviones que el rastreador recuerda en esta sesión (se olvidan tras una hora callados).
    pub en_sesion: usize,
    /// Qué pasó con las tramas en esta sesión.
    pub cuentas: crate::adsb::Cuentas,
    /// Aviones en la base (todas las sesiones) y cuántos de ellos con alguna posición.
    pub en_base: Option<i64>,
    pub con_posicion_en_base: Option<i64>,
    /// Ruta corta («MEX → CUN») de los indicativos recientes, de lo que `dogma-web
    /// --datos-de-vuelos` guardó en su caché (se lee sin salir a la red): (indicativo, ruta).
    pub rutas: Vec<(String, String)>,
}

impl EstadoAviones {
    /// La ruta corta de un indicativo, si la caché la tiene vigente.
    pub fn ruta_de(&self, indicativo: Option<&str>) -> Option<&str> {
        let i = indicativo?.trim();
        self.rutas.iter().find(|(x, _)| x == i).map(|(_, r)| r.as_str())
    }
}

pub struct Estado {
    pub inicio: Instant,
    pub fuente: String,
    pub fase: Fase,
    pub vuelta: u64,
    /// Plan que se está barriendo o se acaba de barrer.
    pub plan_actual: Option<usize>,
    pub frecuencia_hz: Option<f64>,
    pub umbral_db: f32,
    pub planes: Vec<VistaPlan>,
    pub vistos: Vec<Visto>,
    pub nuevos: u64,
    /// Cuándo apareció el último contacto nuevo: la pantalla detiene la rotación con esto.
    pub ultimo_nuevo: Option<Instant>,
    pub avisos: VecDeque<(i64, String)>,
    pub sondas: Vec<EstadoSonda>,
    pub posicion: Option<Posicion>,
    pub turnos: Vec<EstadoTurno>,
    pub emisores: Vec<Emisor>,
    /// (protocolo, cuántos hay en la base).
    pub conteo_emisores: Vec<(String, i64)>,
    pub recorrido: Vec<(f64, f64)>,
    pub posiciones: i64,
    pub grabaciones: i64,
    pub bytes_grabados: i64,
    pub tope_grabacion_mb: f64,
    pub con_registro: bool,
    pub equipo: Equipo,
    /// Lo que pide la pantalla: quedarse en esta señal (`None` = barrer).
    pub objetivo: Option<Senal>,
    /// Lo que el motor está haciendo de verdad con ese pedido.
    pub fija: Option<Fija>,
    pub audio: EstadoAudio,
    /// Se graban segmentos de las señales nuevas (se cambia en AJUSTES).
    pub grabar: bool,
    /// «Seguir contactos» encendido (se cambia en AJUSTES).
    pub seguir: bool,
    /// El objetivo lo puso el escáner al detenerse solo, no el usuario.
    pub seguida: bool,
    /// Tope de una estancia seguida, en segundos.
    pub seguir_max_s: f64,
    /// Lo que ya no se sigue en esta sesión: (frecuencia, medio ancho) en Hz.
    pub excluidas: Vec<(f64, f64)>,
    /// Órdenes para la pantalla que llegaron por el control (el agente); la pantalla las recoge.
    pub ordenes: VecDeque<Orden>,
    /// Lo que la pantalla dice de sí misma: `None` = no hay pantalla.
    pub muro: Option<Muro>,
    /// Lo último que el agente dijo que está haciendo, y cuándo.
    pub aviso_agente: Option<(i64, String)>,
    /// Cómo está el receptor: caído o no, en qué peldaño de la recuperación va y cuántas caídas lleva.
    pub radio: crate::recuperar::EstadoRadio,
    /// Canales de alerta temprana: niveles, último SAME, último boletín y cola de transcripción.
    pub alerta: EstadoAlerta,
    /// Aviones oídos por ADS-B: los recientes y las cuentas de la sesión.
    pub aviones: EstadoAviones,
    /// Escuchas a pedido (`deck escuchar`): la que espera, la que se graba y la última hecha.
    pub escucha: EstadoEscucha,
    /// «Seguir contactos» mientras dura una exploración: manda sobre `seguir` sin tocar lo
    /// guardado en AJUSTES. `None` = vale lo del muro.
    pub seguir_temporal: Option<bool>,
    /// La mascota del agente: gesto fijado, reloj de la exploración y últimos hallazgos.
    pub mascota: crate::mascota::EstadoMascota,
    /// Dónde está la base (para que el control lea de ella lo que no vive en el tablero: la traza
    /// de un avión, el RDS guardado). `None` = se corre sin registro.
    pub ruta_base: Option<std::path::PathBuf>,
    /// RDS de las estaciones que se dejaron de escuchar y falta pasar a la base (lo vacía el motor).
    pub rds_por_guardar: Vec<crate::rds::EnVivo>,
    /// El último RDS conocido de cada estación (de la base): frecuencia redondeada a 100 kHz y nombre.
    /// Para mostrar el nombre en CONTACTOS sin sintonizarla.
    pub rds_conocidos: Vec<(i64, String)>,
}

/// Una escucha pedida por el control: quedarse en una frecuencia y grabar unos segundos de IQ.
#[derive(Debug, Clone, PartialEq)]
pub struct PedidoEscucha {
    pub id: u64,
    pub mhz: f64,
    pub segundos: f64,
    /// Grabar con ventana ancha (radiodifusión de FM) en vez de la angosta.
    pub ancha: bool,
}

/// Una escucha ya grabada.
#[derive(Debug, Clone, PartialEq)]
pub struct EscuchaHecha {
    /// Ruta completa del `.sigmf-data`. La escribe dogma: no trae nada del aire.
    pub archivo: String,
    pub mhz: f64,
    pub segundos: f64,
    pub tasa_hz: f64,
    pub bytes: u64,
    /// El plan de bandas.toml al que pertenece la frecuencia.
    pub plan: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoEscucha {
    pub ultimo_id: u64,
    pub pendiente: Option<PedidoEscucha>,
    pub en_curso: Option<PedidoEscucha>,
    /// La última que terminó, bien o mal (el error dice qué hacer).
    pub hecha: Option<(u64, Result<EscuchaHecha, String>)>,
}

/// Lo que el control le pide a la pantalla.
#[derive(Debug, Clone, PartialEq)]
pub enum Orden {
    /// Mostrar esta pantalla de la rotación y detener la rotación.
    Pantalla(usize),
    /// Reanudar la rotación.
    Rotar,
}

/// Cómo está la pantalla ahora.
#[derive(Debug, Clone, PartialEq)]
pub struct Muro {
    /// Nombre de lo que se ve: una pantalla de la rotación, `menu`, `senal` o `ajustes`.
    pub vista: String,
    pub rotando: bool,
    pub agente_abierto: bool,
}

/// La ganancia de un plan, para el muro y para `--ctl estado`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GananciaPlan {
    pub plan: String,
    /// `fija` (número de bandas.toml), `auto` (calibrada y vigilada) o `chip` (control del chip).
    pub modo: String,
    /// La ganancia en uso, en dB. `None` = la decide el chip o todavía no se calibra.
    pub db: Option<f64>,
    /// Del último barrido: piso del plan (dB respecto al tope), fracción de muestras en el tope
    /// (0–1) y pico (dB respecto al tope; 0 = tocó el tope).
    pub piso_db: Option<f64>,
    pub recorte: Option<f64>,
    pub pico_db: Option<f64>,
    /// El último cambio: cuándo (segundos Unix), por qué y desde qué ganancia.
    pub cambio: Option<(i64, String, Option<f64>)>,
    /// Algo que el usuario debe saber (recorta aun con la mínima: falta un filtro).
    pub aviso: Option<String>,
}

/// La ganancia de todos los planes. Va aparte de `Estado` (se lee con `Tablero::ganancia`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoGanancia {
    /// Hay ganancia por plan en juego. `false` = una sola ganancia fija para todo, o la fuente
    /// no es el receptor: no hay nada que mostrar aparte de `planes[..].db`.
    pub activo: bool,
    /// Piso propio del receptor y el piso que no conviene rebasar (propio + objetivo), en dB.
    pub piso_propio_db: Option<f64>,
    pub objetivo_db: Option<f64>,
    /// Fracción de recorte a partir de la cual se baja la ganancia.
    pub recorte_max: f64,
    /// Un renglón por plan de la configuración, en su orden.
    pub planes: Vec<GananciaPlan>,
}

impl EstadoGanancia {
    pub fn de(&self, plan: &str) -> Option<&GananciaPlan> {
        self.planes.iter().find(|p| p.plan == plan)
    }
}

/// Sonido de la señal fija.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EstadoAudio {
    /// Lo pidió el usuario (tecla A). Se apaga solo al soltar la señal.
    pub pedido: bool,
    /// Está sonando de verdad.
    pub activo: bool,
    /// De 0 a 10.
    pub volumen: u8,
    /// Por qué no suena, si se pidió y no se pudo.
    pub aviso: Option<String>,
    /// Por dónde suena (vacío = la del sistema). Ver `ajustes::comando_de`.
    pub salida: String,
}

type Despertador = Box<dyn Fn(Duration) + Send>;

/// Estado compartido entre el motor (escribe) y la pantalla (lee).
#[derive(Clone)]
pub struct Tablero {
    estado: Arc<Mutex<Estado>>,
    despertar: Arc<Mutex<Option<Despertador>>>,
    /// La ganancia por plan. Aparte de `Estado` para no cambiarle la forma a quien lo arma entero.
    ganancia: Arc<Mutex<EstadoGanancia>>,
    /// Qué se barre. También aparte de `Estado`, por lo mismo.
    seleccion: Arc<Mutex<EstadoSeleccion>>,
    /// El dial del sintonizador manual. Aparte de `Estado`, por lo mismo.
    dial: Arc<Mutex<crate::sintonizador::Dial>>,
    /// El sonido de la señal fija hacia los oyentes remotos (`dogma-remoto`). Por lo mismo.
    difusion: Arc<crate::remoto::Difusion>,
    /// Las memorias del sintonizador que recorre el control (`memoria …`). El muro lleva las
    /// suyas; las dos leen el mismo `memorias.toml`. `None` = nadie dijo de dónde salen.
    memorias: Arc<Mutex<Option<MemoriasControl>>>,
}

/// Las memorias del sintonizador vistas desde el control, y cuándo se consultó la base.
pub struct MemoriasControl {
    pub lista: crate::sintonizador::Lista,
    pub consultada: Option<Instant>,
}

/// Qué planes y turnos se barren: lo que hay, lo elegido en AJUSTES y lo que pidió el control.
#[derive(Debug, Clone, Default)]
struct EstadoSeleccion {
    oferta: crate::seleccion::Oferta,
    /// Lo de AJUSTES (lo guardado).
    guardada: crate::seleccion::Seleccion,
    /// Lo pedido por el control (`solo …`): manda sin tocar lo guardado. `None` = vale lo de AJUSTES.
    temporal: Option<crate::seleccion::Seleccion>,
    /// Los planes vienen de `--plan`: en esta corrida la selección de planes no aplica.
    planes_por_linea: bool,
}

fn candado<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Prisa con la que se pide redibujar: un cambio de sintonía puede esperar, un barrido no.
const PRONTO: Duration = Duration::from_millis(66);
const LUEGO: Duration = Duration::from_millis(250);

impl Tablero {
    pub fn nuevo(cfg: &Config) -> Self {
        let estado = Estado {
            inicio: Instant::now(),
            fuente: String::new(),
            fase: Fase::Arrancando,
            vuelta: 0,
            plan_actual: None,
            frecuencia_hz: None,
            umbral_db: cfg.deteccion.umbral_db,
            planes: Vec::new(),
            vistos: Vec::new(),
            nuevos: 0,
            ultimo_nuevo: None,
            avisos: VecDeque::new(),
            sondas: Vec::new(),
            posicion: None,
            turnos: cfg
                .turnos
                .iter()
                .map(|t| EstadoTurno {
                    nombre: t.nombre.clone(),
                    titulo: t.titulo.clone(),
                    protocolo: t.protocolo.clone(),
                    activo: t.activo,
                    ..Default::default()
                })
                // La escucha de alerta temprana es un turno más, aunque no lo corra un programa externo.
                .chain(cfg.alerta.activo.then(|| EstadoTurno { nombre: "alerta".into(), titulo: "Alerta temprana 162.400–162.550".into(), protocolo: "same".into(), activo: true, ..Default::default() }))
                .collect(),
            emisores: Vec::new(),
            conteo_emisores: Vec::new(),
            recorrido: Vec::new(),
            posiciones: 0,
            grabaciones: 0,
            bytes_grabados: 0,
            tope_grabacion_mb: cfg.grabacion.max_mb,
            con_registro: false,
            equipo: Equipo::default(),
            objetivo: None,
            fija: None,
            audio: EstadoAudio { volumen: cfg.audio.volumen.min(crate::audio::VOLUMEN_MAX), salida: cfg.audio.salida.clone(), ..Default::default() },
            grabar: cfg.grabacion.activo,
            seguir: cfg.seguir.activo,
            seguida: false,
            seguir_max_s: cfg.seguir.max_s,
            excluidas: Vec::new(),
            ordenes: VecDeque::new(),
            muro: None,
            aviso_agente: None,
            ruta_base: None,
            rds_por_guardar: Vec::new(),
            rds_conocidos: Vec::new(),
            radio: Default::default(),
            alerta: EstadoAlerta {
                activo: cfg.alerta.activo,
                canales: crate::bandas::CANALES_ALERTA_MHZ.iter().map(|m| CanalAlerta { mhz: *m, sobre_piso_db: None, presente: false, ultima_portadora: None }).collect(),
                umbral_db: cfg.alerta.umbral_db,
                segundos: cfg.alerta.segundos,
                cada: cfg.alerta.cada,
                cada_min: cfg.alerta.cada_min,
                ..Default::default()
            },
            aviones: cfg
                .turnos
                .iter()
                .find(|t| t.formato == crate::bandas::Formato::Adsb)
                .map(|t| EstadoAviones { activo: t.activo, decodificador: crate::adsb::decodificador_de(&t.comando), segundos: t.segundos, cada: t.cada, ..Default::default() })
                .unwrap_or_default(),
            escucha: EstadoEscucha::default(),
            seguir_temporal: None,
            mascota: Default::default(),
        };
        let seleccion = EstadoSeleccion { oferta: crate::seleccion::Oferta::de(cfg), ..Default::default() };
        // El dial arranca a media banda del primer plan, con el silenciador en el umbral de
        // detección: lo que no se daría por señal, no suena.
        let mut dial = crate::sintonizador::Dial::nuevo(seleccion.oferta.planes.first().map_or(100.0, |p| ((p.inicio_mhz + p.fin_mhz) / 2.0).round()));
        dial.silenciador_db = ((cfg.deteccion.umbral_db / crate::sintonizador::SILENCIADOR_PASO_DB).round() * crate::sintonizador::SILENCIADOR_PASO_DB).clamp(0.0, crate::sintonizador::SILENCIADOR_MAX_DB);
        Tablero {
            estado: Arc::new(Mutex::new(estado)),
            despertar: Arc::new(Mutex::new(None)),
            ganancia: Default::default(),
            seleccion: Arc::new(Mutex::new(seleccion)),
            dial: Arc::new(Mutex::new(dial)),
            difusion: Default::default(),
            memorias: Default::default(),
        }
    }

    /// La pantalla deja aquí cómo pedir que se redibuje dentro de cierto plazo.
    pub fn al_cambiar(&self, f: impl Fn(Duration) + Send + 'static) {
        *candado(&self.despertar) = Some(Box::new(f));
    }

    pub fn leer<R>(&self, f: impl FnOnce(&Estado) -> R) -> R {
        f(&candado(&self.estado))
    }

    /// La ganancia de cada plan, como la dejó el motor.
    pub fn ganancia(&self) -> EstadoGanancia {
        candado(&self.ganancia).clone()
    }

    /// El motor publica la ganancia de los planes. `cambio`: (plan, cuándo) del que acaba de cambiar.
    pub fn publicar_ganancia(&self, control: &crate::ganancia::Control, cambio: Option<(&str, i64)>) {
        let previo = self.ganancia();
        let nuevo = EstadoGanancia {
            activo: control.activo(),
            piso_propio_db: control.piso_propio_db(),
            objetivo_db: control.activo().then(|| control.objetivo_db()),
            recorte_max: control.recorte_max(),
            planes: control
                .planes()
                .iter()
                .map(|p| GananciaPlan {
                    plan: p.nombre.clone(),
                    modo: p.modo.clave().to_string(),
                    db: if control.inerte() { None } else { p.db },
                    piso_db: p.piso_db,
                    recorte: p.recorte,
                    pico_db: p.pico_db,
                    cambio: match (cambio, &p.ultimo) {
                        (Some((plan, ts)), Some((motivo, anterior))) if plan == p.nombre => Some((ts, motivo.clave().to_string(), *anterior)),
                        _ => previo.de(&p.nombre).and_then(|v| v.cambio.clone()),
                    },
                    aviso: p.aviso.clone(),
                })
                .collect(),
        };
        if nuevo != previo {
            *candado(&self.ganancia) = nuevo;
            if let Some(d) = candado(&self.despertar).as_ref() {
                d(PRONTO);
            }
        }
    }

    fn cambiar(&self, plazo: Duration, f: impl FnOnce(&mut Estado)) {
        f(&mut candado(&self.estado));
        if let Some(d) = candado(&self.despertar).as_ref() {
            d(plazo);
        }
    }

    /// Los planes que se van a barrer, en orden. Borra lo de un arranque anterior del motor.
    pub fn planes(&self, planes: &[Plan], fuente: &str, con_registro: bool) {
        self.cambiar(PRONTO, |e| {
            e.fuente = fuente.to_string();
            e.con_registro = con_registro;
            e.fase = Fase::Barriendo;
            if e.planes.len() != planes.len() || e.planes.iter().zip(planes).any(|(v, p)| v.nombre != p.nombre) {
                e.planes = planes
                    .iter()
                    .map(|p| VistaPlan {
                        nombre: p.nombre.clone(),
                        titulo: p.titulo.clone(),
                        inicio_mhz: p.inicio_mhz,
                        fin_mhz: p.fin_mhz,
                        paso_khz: p.paso_khz,
                        modulacion: p.modulacion.clone(),
                        traza: None,
                        cascada: VecDeque::new(),
                        barridos: 0,
                        ultimo: None,
                        piso_db: f32::NAN,
                        contactos: 0,
                        segundos: 0.0,
                        marcas: Vec::new(),
                    })
                    .collect();
            }
        });
    }

    pub fn fase(&self, fase: Fase) {
        self.cambiar(PRONTO, |e| e.fase = fase);
    }

    pub fn vuelta(&self, vuelta: u64) {
        self.cambiar(LUEGO, |e| e.vuelta = vuelta);
    }

    /// Salto en curso dentro de un plan.
    pub fn sintonia(&self, plan: usize, hz: f64) {
        self.cambiar(LUEGO, |e| {
            e.plan_actual = Some(plan);
            e.frecuencia_hz = Some(hz);
            e.fase = Fase::Barriendo;
        });
    }

    /// Resultado de barrer un plan. `nuevos_en_base`: cuántos de los contactos no estaban en la
    /// base (`None` = no hay base; entonces «nuevo» es «primera vez en la sesión»).
    #[allow(clippy::too_many_arguments)]
    pub fn barrido(
        &self,
        plan: usize,
        paso_hz: f64,
        espectro: &EspectroBanda,
        contactos: &[(Contacto, &str)],
        segundos: f64,
        nuevos_en_base: Option<usize>,
        ts: i64,
    ) {
        let traza = reducir(espectro, COLUMNAS);
        let fila = fila_cascada(&traza);
        let piso = crate::dsp::percentil(&espectro.piso_db, 50.0);
        self.cambiar(PRONTO, |e| {
            let Some(v) = e.planes.get_mut(plan) else { return };
            v.cascada.push_front(fila);
            v.cascada.truncate(FILAS_CASCADA);
            v.traza = Some(traza);
            v.barridos += 1;
            v.ultimo = Some(Instant::now());
            v.piso_db = piso;
            v.contactos = contactos.len();
            v.segundos = segundos;
            v.marcas = contactos.iter().map(|(c, _)| c.centro_hz).collect();
            let nombre = v.nombre.clone();

            let mut cupo_nuevos = nuevos_en_base;
            for (c, clase) in contactos {
                let canal = ((c.centro_hz / paso_hz).round() * paso_hz).round() as i64;
                if let Some(x) = e.vistos.iter_mut().find(|x| x.plan == nombre && x.canal_hz == canal) {
                    x.ultima = ts;
                    x.veces += 1;
                    x.ancho_hz = x.ancho_hz.max(c.ancho_hz);
                    x.pico_db = x.pico_db.max(c.pico_db);
                    x.snr_db = x.snr_db.max(c.snr_db);
                    continue;
                }
                // La base no dice cuáles fueron los nuevos, solo cuántos: se reparten entre los
                // que la sesión no había visto.
                let nuevo = match cupo_nuevos.as_mut() {
                    None => true,
                    Some(0) => false,
                    Some(n) => {
                        *n -= 1;
                        true
                    }
                };
                if nuevo {
                    e.nuevos += 1;
                    e.ultimo_nuevo = Some(Instant::now());
                }
                e.vistos.push(Visto {
                    plan: nombre.clone(),
                    canal_hz: canal,
                    ancho_hz: c.ancho_hz,
                    pico_db: c.pico_db,
                    snr_db: c.snr_db,
                    clase: clase.to_string(),
                    primera: ts,
                    ultima: ts,
                    veces: 1,
                    nuevo,
                });
            }
            if e.vistos.len() > MAX_VISTOS {
                // Se van los que llevan más tiempo sin verse.
                e.vistos.sort_by_key(|x| std::cmp::Reverse(x.ultima));
                e.vistos.truncate(MAX_VISTOS);
            }
        });
    }

    /// Deja una orden para la pantalla.
    pub fn ordenar(&self, orden: Orden) {
        self.cambiar(PRONTO, |e| {
            if e.ordenes.len() < 32 {
                e.ordenes.push_back(orden);
            }
        });
    }

    /// La pantalla recoge lo que le pidieron.
    pub fn tomar_ordenes(&self) -> Vec<Orden> {
        candado(&self.estado).ordenes.drain(..).collect()
    }

    /// La pantalla cuenta qué muestra. No pide redibujo: lo llama ella misma en cada cuadro.
    pub fn publicar_muro(&self, muro: Option<Muro>) {
        let mut e = candado(&self.estado);
        if e.muro != muro {
            e.muro = muro;
        }
    }

    /// El agente dice qué está haciendo (vacío = borra el renglón).
    pub fn avisar_agente(&self, ts: i64, texto: &str) {
        let texto: String = texto.chars().filter(|c| !c.is_control()).take(160).collect();
        self.cambiar(PRONTO, |e| e.aviso_agente = if texto.trim().is_empty() { None } else { Some((ts, texto.trim().to_string())) });
    }

    /// Pide quedarse en una señal (o, con `None`, volver a barrer). El motor lo atiende al
    /// terminar el plan en curso.
    pub fn fijar(&self, senal: Option<Senal>) {
        // Fijar o soltar por cualquier otro camino (menú, control, B) saca al muro del sintonizador.
        {
            let mut d = candado(&self.dial);
            (d.activo, d.busqueda, d.buscando) = (false, None, false);
        }
        self.fijar_objetivo(senal);
    }

    fn fijar_objetivo(&self, senal: Option<Senal>) {
        self.cambiar(PRONTO, |e| {
            // Soltar la señal apaga el sonido; cambiar de una a otra lo conserva. Con una señal
            // seguida es al revés: saltarla (B) conserva el sonido para la siguiente, y fijar a
            // mano desde el barrido lo arranca apagado aunque viniera encendido de una seguida.
            let apagar = match &senal {
                None => !e.seguida,
                Some(_) => e.objetivo.is_none(),
            };
            if apagar {
                e.audio.pedido = false;
            }
            e.audio.aviso = None;
            e.objetivo = senal;
            e.seguida = false;
        });
    }

    pub fn seguir_activo(&self) -> bool {
        let e = candado(&self.estado);
        e.seguir_temporal.unwrap_or(e.seguir)
    }

    /// El escáner se detiene solo en un contacto. No pisa una señal que ya esté pedida.
    pub fn seguir_contacto(&self, senal: Senal) -> bool {
        let mut puesto = false;
        self.cambiar(PRONTO, |e| {
            if e.objetivo.is_none() {
                e.objetivo = Some(senal);
                e.seguida = true;
                e.audio.aviso = None;
                puesto = true;
            }
        });
        puesto
    }

    /// ¿Esta es la señal en la que el escáner se detuvo solo?
    pub fn es_seguida(&self, senal: &Senal) -> bool {
        let e = candado(&self.estado);
        e.seguida && e.objetivo.as_ref() == Some(senal)
    }

    /// El motor suelta la señal seguida (calló, fugaz, tope). El pedido de sonido se conserva.
    pub fn soltar_seguida(&self, senal: &Senal) {
        self.cambiar(PRONTO, |e| {
            if e.seguida && e.objetivo.as_ref() == Some(senal) {
                e.objetivo = None;
                e.seguida = false;
            }
        });
    }

    /// No volver a detenerse en esta frecuencia en lo que queda de la sesión.
    pub fn excluir_hz(&self, hz: f64, medio_ancho_hz: f64) {
        self.cambiar(LUEGO, |e| {
            if !e.excluidas.iter().any(|x| (x.0 - hz).abs() <= x.1) {
                if e.excluidas.len() >= MAX_EXCLUIDAS {
                    e.excluidas.remove(0);
                }
                e.excluidas.push((hz, medio_ancho_hz));
            }
        });
    }

    /// Tecla X: excluye la señal seguida y la suelta. Devuelve si había una.
    pub fn excluir(&self) -> bool {
        let Some(s) = self.objetivo().filter(|s| self.es_seguida(s)) else { return false };
        self.excluir_hz(s.hz(), s.ancho_hz() / 2.0);
        self.soltar_seguida(&s);
        true
    }

    pub fn excluida(&self, hz: f64) -> bool {
        candado(&self.estado).excluidas.iter().any(|x| (x.0 - hz).abs() <= x.1)
    }

    /// Enciende o apaga el pedido de sonido (tecla A).
    pub fn audio_pedir(&self, encendido: bool) {
        self.cambiar(PRONTO, |e| {
            e.audio.pedido = encendido;
            e.audio.aviso = None;
        });
    }

    /// (pedido, volumen).
    pub fn audio_pedido(&self) -> (bool, u8) {
        let e = candado(&self.estado);
        (e.audio.pedido, e.audio.volumen)
    }

    pub fn audio_volumen(&self, pasos: i32) {
        self.cambiar(PRONTO, |e| e.audio.volumen = (e.audio.volumen as i32 + pasos).clamp(0, crate::audio::VOLUMEN_MAX as i32) as u8);
    }

    /// Pone el volumen del deck (0 a 10) tal cual.
    pub fn audio_volumen_a(&self, volumen: u8) {
        self.cambiar(PRONTO, |e| e.audio.volumen = volumen.min(crate::audio::VOLUMEN_MAX));
    }

    /// El reparto del sonido a los oyentes remotos.
    pub fn difusion(&self) -> Arc<crate::remoto::Difusion> {
        self.difusion.clone()
    }

    /// Cuántos oyentes remotos hay ahora. Con alguno, la señal fija se demodula aunque el
    /// sonido del deck esté apagado.
    pub fn oyentes_remotos(&self) -> usize {
        self.difusion.oyentes()
    }

    pub fn audio_salida(&self) -> String {
        candado(&self.estado).audio.salida.clone()
    }

    /// Lo que se cambió en AJUSTES y le toca al motor. Una salida nueva borra el aviso de la anterior.
    pub fn ajustar(&self, v: &crate::ajustes::Vigentes) {
        self.cambiar(PRONTO, |e| {
            if e.audio.salida != v.salida {
                e.audio.aviso = None;
            }
            e.audio.salida = v.salida.clone();
            e.audio.volumen = v.volumen.min(crate::audio::VOLUMEN_MAX);
            e.umbral_db = v.umbral_db;
            e.grabar = v.grabar;
            e.seguir = v.seguir;
        });
        self.seleccionar(&v.seleccion);
    }

    pub fn umbral_db(&self) -> f32 {
        candado(&self.estado).umbral_db
    }

    /// La configuración con los ajustes en uso encima. El motor la pide al empezar cada plan.
    pub fn vigente(&self, base: &Config) -> Config {
        let mut cfg = base.clone();
        let e = candado(&self.estado);
        cfg.deteccion.umbral_db = e.umbral_db;
        cfg.grabacion.activo = e.grabar;
        cfg.seguir.activo = e.seguir_temporal.unwrap_or(e.seguir);
        cfg
    }

    /// El motor avisa si de verdad está sonando.
    pub fn audio_activo(&self, activo: bool) {
        self.cambiar(PRONTO, |e| e.audio.activo = activo);
    }

    /// Se pidió sonido y no se pudo: se apaga el pedido y se dice por qué.
    pub fn audio_fallo(&self, motivo: String) {
        self.cambiar(PRONTO, |e| {
            e.audio.pedido = false;
            e.audio.activo = false;
            e.audio.aviso = Some(motivo);
        });
    }

    pub fn objetivo(&self) -> Option<Senal> {
        candado(&self.estado).objetivo.clone()
    }

    pub fn fija_inicio(&self, senal: &Senal, v: &Ventana) {
        self.cambiar(PRONTO, |e| {
            e.fase = Fase::Fija(senal.nombre.clone());
            e.fija = Some(Fija {
                senal: senal.clone(),
                vista: VistaPlan {
                    nombre: "fija".into(),
                    titulo: senal.nombre.clone(),
                    inicio_mhz: v.visible.0 / 1e6,
                    fin_mhz: v.visible.1 / 1e6,
                    paso_khz: senal.ancho_khz,
                    modulacion: senal.modulacion.clone(),
                    traza: None,
                    cascada: VecDeque::new(),
                    barridos: 0,
                    ultimo: None,
                    piso_db: f32::NAN,
                    contactos: 0,
                    segundos: 0.0,
                    marcas: vec![senal.hz()],
                },
                nivel_db: f32::NAN,
                sobre_piso_db: f32::NAN,
                desvio_hz: 0.0,
                presente: false,
                historia: VecDeque::new(),
                lecturas: 0,
                presentes: 0,
                desde: Instant::now(),
                seguida: (e.seguida && e.objetivo.as_ref() == Some(senal)).then_some(e.seguir_max_s),
                rds: None,
            });
        });
    }

    /// El RDS en vivo de la señal fija en `hz`. Si la señal fija ya es otra (o no hay), no se pone.
    pub fn fija_rds(&self, hz: f64, rds: crate::rds::EnVivo) {
        self.cambiar(PRONTO, |e| {
            if let Some(f) = e.fija.as_mut().filter(|f| (f.senal.hz() - hz).abs() < 1.0) {
                f.rds = Some(rds);
            }
        });
    }

    /// Lo que se leyó de una estación al dejarla: queda para que el motor lo pase a la base.
    pub fn rds_guardar(&self, rds: crate::rds::EnVivo) {
        self.cambiar(LUEGO, |e| {
            e.rds_por_guardar.push(rds);
            // Sin registro nadie lo vacía: se queda con lo último.
            let sobran = e.rds_por_guardar.len().saturating_sub(MAX_RDS_POR_GUARDAR);
            e.rds_por_guardar.drain(..sobran);
        });
    }

    /// Lo que falta pasar a la base (y lo quita de la cola).
    pub fn rds_tomar(&self) -> Vec<crate::rds::EnVivo> {
        let mut e = candado(&self.estado);
        std::mem::take(&mut e.rds_por_guardar)
    }

    /// Dónde está la base, para las órdenes del control que leen de ella.
    pub fn ruta_base(&self, ruta: Option<std::path::PathBuf>) {
        self.cambiar(LUEGO, |e| e.ruta_base = ruta);
    }

    /// El nombre RDS conocido de una frecuencia (en la base), si hay.
    pub fn rds_nombre(e: &Estado, hz: f64) -> Option<&str> {
        let clave = crate::rds::clave_hz(hz);
        e.rds_conocidos.iter().find(|(h, _)| *h == clave).map(|(_, n)| n.as_str())
    }

    pub fn fija_lectura(&self, espectro: &EspectroBanda, m: Medida, presente: bool) {
        let traza = reducir(espectro, COLUMNAS);
        let fila = fila_cascada(&traza);
        self.cambiar(PRONTO, |e| {
            let Some(f) = e.fija.as_mut() else { return };
            f.vista.cascada.push_front(fila);
            f.vista.cascada.truncate(FILAS_CASCADA);
            f.vista.traza = Some(traza);
            f.vista.barridos += 1;
            f.vista.ultimo = Some(Instant::now());
            f.vista.piso_db = m.piso_db;
            f.vista.contactos = presente as usize;
            f.nivel_db = m.nivel_db;
            f.sobre_piso_db = m.sobre_piso_db;
            f.desvio_hz = m.desvio_hz;
            f.presente = presente;
            f.historia.push_back(m.sobre_piso_db);
            while f.historia.len() > MAX_HISTORIA {
                f.historia.pop_front();
            }
            f.lecturas += 1;
            f.presentes += presente as u64;
        });
    }

    /// El motor dejó la señal fija y vuelve a barrer.
    pub fn fija_fin(&self) {
        self.cambiar(PRONTO, |e| {
            if e.fija.take().is_some() {
                e.fase = Fase::Barriendo;
            }
        });
    }

    pub fn avisos(&self, ts: i64, lineas: &[String]) {
        if lineas.is_empty() {
            return;
        }
        self.cambiar(PRONTO, |e| {
            for l in lineas {
                e.avisos.push_front((ts, l.clone()));
            }
            e.avisos.truncate(MAX_AVISOS);
        });
    }

    // ------------------------------------------------------------ alerta temprana

    /// Empieza o termina una escucha de los canales de alerta.
    pub fn alerta_escucha(&self, escuchando: bool, continuo: bool, ts: i64) {
        self.cambiar(PRONTO, |e| {
            e.alerta.escuchando = escuchando;
            e.alerta.continuo = continuo && escuchando;
            e.alerta.ultima_escucha = Some(ts);
            if !escuchando {
                e.alerta.canal_abierto = None;
            }
        });
    }

    /// Niveles de los siete canales (dB sobre el piso) y cuál se está demodulando.
    pub fn alerta_niveles(&self, ts: i64, niveles: &[f32], abierto: Option<f64>) {
        self.cambiar(LUEGO, |e| {
            let umbral = e.alerta.umbral_db;
            let mut alguna = false;
            for (c, db) in e.alerta.canales.iter_mut().zip(niveles) {
                c.sobre_piso_db = Some(*db);
                c.presente = *db >= umbral;
                if c.presente {
                    c.ultima_portadora = Some(ts);
                    alguna = true;
                }
            }
            if alguna {
                e.alerta.ultima_portadora = Some(ts);
            }
            e.alerta.canal_abierto = abierto;
            e.alerta.ultima_escucha = Some(ts);
        });
    }

    /// Llegó un encabezado SAME: queda como el último y sale en los avisos.
    pub fn alerta_same(&self, ts: i64, mhz: f64, same: &crate::same::Same) {
        self.cambiar(PRONTO, |e| {
            e.alerta.ultimo_same = Some(SameVisto { ts, mhz, same: same.clone() });
            e.avisos.push_front((ts, format!("ALERTA {mhz:.3} MHz · {}", same.linea())));
            e.avisos.truncate(MAX_AVISOS);
        });
    }

    pub fn alerta_boletin(&self, boletin: BoletinVisto, en_base: Option<i64>) {
        self.cambiar(PRONTO, |e| {
            e.alerta.boletines += 1;
            e.alerta.boletines_en_base = en_base.or(e.alerta.boletines_en_base);
            e.alerta.ultimo_boletin = Some(boletin);
        });
    }

    /// Cómo va la transcripción: actualiza el último boletín si es ese, y quién se transcribe.
    pub fn alerta_transcripcion(&self, id: i64, estado: &str, texto: Option<&str>, nota: Option<&str>) {
        self.cambiar(PRONTO, |e| {
            if estado == "transcribiendo" {
                e.alerta.transcribiendo = Some(id);
            } else if e.alerta.transcribiendo == Some(id) {
                e.alerta.transcribiendo = None;
            }
            if let Some(b) = e.alerta.ultimo_boletin.as_mut().filter(|b| b.id == Some(id)) {
                b.estado = estado.to_string();
                if texto.is_some() {
                    b.texto = texto.map(str::to_string);
                }
                b.nota = nota.map(str::to_string);
            }
        });
    }

    pub fn alerta_cola(&self, pendientes: usize) {
        self.cambiar(LUEGO, |e| e.alerta.cola = pendientes);
    }

    pub fn alerta_aviso(&self, aviso: Option<String>) {
        self.cambiar(PRONTO, |e| e.alerta.aviso = aviso);
    }

    /// `alerta ahora`: pide una escucha de alerta completa al terminar el plan en curso. Una a la
    /// vez: si ya hay una pedida o los canales se están escuchando, no se encola otra.
    pub fn alerta_pedir(&self, ts: i64) -> Result<(), String> {
        let mut e = candado(&self.estado);
        if !e.alerta.activo {
            return Err("la escucha de alerta está apagada en bandas.toml ([alerta] activo = false): enciéndela ahí y reinicia dogma".into());
        }
        if e.alerta.pedida {
            return Err("ya va: hay una escucha de alerta pedida; corre al terminar el plan en curso".into());
        }
        if e.alerta.escuchando {
            return Err("ya va: el receptor está escuchando los canales de alerta ahora mismo".into());
        }
        e.alerta.pedida = true;
        e.alerta.pedida_ts = Some(ts);
        drop(e);
        self.cambiar(PRONTO, |_| ());
        Ok(())
    }

    /// Hay una escucha de alerta pedida que todavía no termina.
    pub fn alerta_pedida(&self) -> bool {
        candado(&self.estado).alerta.pedida
    }

    /// El motor terminó (o no pudo correr) la escucha pedida.
    pub fn alerta_pedida_terminar(&self, mut hecha: PedidaHecha) {
        self.cambiar(PRONTO, |e| {
            hecha.pedida_ts = e.alerta.pedida_ts.unwrap_or(hecha.fin_ts);
            e.alerta.pedida = false;
            e.alerta.pedida_ts = None;
            e.alerta.ultima_pedida = Some(hecha);
        });
    }

    // ------------------------------------------------------------ aviones (ADS-B)

    /// Empieza o termina una escucha de 1090 MHz.
    pub fn aviones_escucha(&self, escuchando: bool, continuo: bool, ts: i64) {
        self.cambiar(PRONTO, |e| {
            e.aviones.activo = true;
            e.aviones.escuchando = escuchando;
            e.aviones.continuo = continuo && escuchando;
            e.aviones.ultima_escucha = Some(ts);
        });
    }

    /// Lo que el rastreador sabe ahora: los aviones recientes (primero el último oído; se
    /// recortan a `MAX_AVIONES`), cuántos recuerda y las cuentas de la sesión.
    pub fn aviones(&self, mut recientes: Vec<AvionVisto>, en_sesion: usize, cuentas: crate::adsb::Cuentas, ts: i64) {
        recientes.truncate(MAX_AVIONES);
        self.cambiar(LUEGO, |e| {
            e.aviones.recientes = recientes;
            e.aviones.en_sesion = en_sesion;
            e.aviones.cuentas = cuentas;
            e.aviones.ultima_escucha = Some(ts);
        });
    }

    /// Estado del receptor, tal como lo deja el vigía.
    pub fn radio(&self, radio: crate::recuperar::EstadoRadio) {
        self.cambiar(PRONTO, |e| e.radio = radio);
    }

    /// Deja un problema en un turno sin contarlo como corrida (p. ej. que quedó suspendido).
    pub fn turno_problema(&self, nombre: &str, problema: String) {
        self.cambiar(PRONTO, |e| {
            if let Some(t) = e.turnos.iter_mut().find(|t| t.nombre == nombre) {
                t.problema = Some(problema);
            }
        });
    }

    pub fn turno(&self, nombre: &str, ts: i64, mensajes: usize, problema: Option<String>) {
        self.cambiar(PRONTO, |e| {
            if let Some(t) = e.turnos.iter_mut().find(|t| t.nombre == nombre) {
                t.corridas += 1;
                t.ultima = Some(ts);
                t.mensajes = mensajes;
                t.problema = problema;
            }
        });
    }

    /// Cuentas de las sondas y la posición compartida (la pantalla la lee en vivo).
    pub fn sondas(&self, cfg: &Config, sondas: &Sondas) {
        let estados: Vec<EstadoSonda> = cfg
            .sondas
            .iter()
            .filter_map(|s| {
                let c = sondas.cuenta(&s.nombre)?;
                Some(EstadoSonda {
                    nombre: s.nombre.clone(),
                    titulo: s.titulo.clone(),
                    protocolo: s.protocolo.clone(),
                    corriendo: c.corriendo,
                    caidas: c.caidas,
                    distintos: c.distintos,
                    nuevos: c.nuevos,
                })
            })
            .collect();
        let posicion = sondas.hay().then(|| sondas.posicion.clone());
        self.cambiar(LUEGO, |e| {
            e.sondas = estados;
            e.posicion = posicion;
        });
    }

    /// Lo que la pantalla muestra de la base: emisores recientes, recorrido y grabaciones.
    /// Si la base falla aquí no se detiene nada: la pantalla se queda con lo anterior.
    pub fn base(&self, reg: &Registro) {
        let emisores = reg.emisores_recientes(MAX_EMISORES as i64);
        let conteo = reg.conteo_emisores();
        let recorrido = reg.recorrido(MAX_RECORRIDO as i64);
        let (posiciones, grabaciones, bytes) = (reg.total_posiciones(), reg.total_grabaciones(), reg.bytes_grabados());
        let aeronaves = reg.total_aeronaves();
        let rds = reg.rds_estaciones(MAX_RDS_CONOCIDOS as i64);
        // Las rutas de los aviones recientes, de la caché de dogma-web (solo lectura, sin red).
        let (ruta_base, indicativos) = self.leer(|e| (e.ruta_base.clone(), e.aviones.recientes.iter().filter_map(|v| v.indicativo.clone()).collect::<Vec<_>>()));
        let rutas: Vec<(String, String)> = match ruta_base {
            Some(b) if !indicativos.is_empty() => {
                let g = crate::datos_vuelos::Guardadas::abrir(&crate::datos_vuelos::ruta_cache(&b));
                indicativos.iter().filter_map(|i| Some((i.trim().to_string(), g.ruta_corta(i)?))).collect()
            }
            _ => Vec::new(),
        };
        self.cambiar(LUEGO, |e| {
            e.aviones.rutas = rutas;
            if let Ok(x) = rds {
                e.rds_conocidos = x.into_iter().filter_map(|r| Some((r.frecuencia_hz, r.ps?))).collect();
            }
            if let Ok(x) = emisores {
                e.emisores = x;
            }
            if let Ok(x) = conteo {
                e.conteo_emisores = x;
            }
            if let Ok(x) = recorrido {
                e.recorrido = x;
            }
            if let Ok((total, con_posicion)) = aeronaves {
                e.aviones.en_base = Some(total);
                e.aviones.con_posicion_en_base = Some(con_posicion);
            }
            e.posiciones = posiciones.unwrap_or(e.posiciones);
            e.grabaciones = grabaciones.unwrap_or(e.grabaciones);
            e.bytes_grabados = bytes.unwrap_or(e.bytes_grabados);
        });
    }

    pub fn equipo(&self, equipo: Equipo) {
        self.cambiar(LUEGO, |e| e.equipo = equipo);
    }

    /// Pide una escucha. Una a la vez: si hay otra esperando o grabándose, no se acepta.
    pub fn escucha_pedir(&self, mhz: f64, segundos: f64, ancha: bool) -> Result<u64, String> {
        let mut e = candado(&self.estado);
        if let Some(p) = e.escucha.pendiente.as_ref().or(e.escucha.en_curso.as_ref()) {
            return Err(format!("ya hay una escucha en curso (la {} en {} MHz): espera a que termine", p.id, p.mhz));
        }
        e.escucha.ultimo_id += 1;
        let id = e.escucha.ultimo_id;
        e.escucha.pendiente = Some(PedidoEscucha { id, mhz, segundos, ancha });
        Ok(id)
    }

    /// Hay una escucha esperando al receptor.
    pub fn escucha_pendiente(&self) -> bool {
        candado(&self.estado).escucha.pendiente.is_some()
    }

    /// El motor toma la escucha pendiente para grabarla.
    pub fn escucha_tomar(&self) -> Option<PedidoEscucha> {
        let mut e = candado(&self.estado);
        let p = e.escucha.pendiente.take()?;
        e.escucha.en_curso = Some(p.clone());
        Some(p)
    }

    /// El motor dice cómo acabó la escucha que tomó.
    pub fn escucha_terminar(&self, id: u64, resultado: Result<EscuchaHecha, String>) {
        self.cambiar(PRONTO, |e| {
            e.escucha.en_curso = None;
            e.escucha.hecha = Some((id, resultado));
        });
    }

    /// Enciende o apaga «seguir contactos» solo por ahora (una exploración), sin tocar lo que
    /// está guardado en AJUSTES. Con `None` vuelve a valer lo del muro.
    pub fn seguir_temporal(&self, valor: Option<bool>) {
        self.cambiar(PRONTO, |e| e.seguir_temporal = valor);
    }

    // ------------------------------------------------------------ sintonizador manual

    pub fn dial(&self) -> crate::sintonizador::Dial {
        candado(&self.dial).clone()
    }

    /// Entra al sintonizador (o, si ya está, va a `mhz`). Sin frecuencia arranca donde estaba el
    /// dial, o en la señal fija que hubiera. Devuelve dónde quedó; fuera del receptor no se mueve.
    pub fn sintonizar(&self, mhz: Option<f64>) -> Result<f64, String> {
        let fijada = self.objetivo().map(|s| s.mhz);
        {
            let mut d = candado(&self.dial);
            match mhz {
                Some(m) => d.ir(m)?,
                None if !d.activo => drop(fijada.map(|f| d.ir(f))),
                None => {}
            }
            d.activo = true;
        }
        self.dial_con(|_| ());
        Ok(self.dial().mhz)
    }

    /// Cambia el dial (girar, teclear, modo, silenciador) y, si con eso cambió la señal, deja al
    /// receptor en la nueva. El sonido pedido se conserva de una frecuencia a otra.
    pub fn dial_con(&self, f: impl FnOnce(&mut crate::sintonizador::Dial)) {
        let oferta = self.oferta();
        let senal = {
            let mut d = candado(&self.dial);
            f(&mut d);
            d.activo.then(|| d.senal(&oferta))
        };
        match senal {
            Some(s) if self.objetivo().as_ref() != Some(&s) => self.fijar_objetivo(Some(s)),
            _ => self.cambiar(PRONTO, |_| ()),
        }
    }

    /// Hay una búsqueda del sintonizador esperando al receptor.
    pub fn busqueda_pendiente(&self) -> bool {
        let d = candado(&self.dial);
        d.activo && d.busqueda.is_some()
    }

    /// El motor toma la búsqueda pedida: +1 hacia arriba, −1 hacia abajo.
    pub fn busqueda_tomar(&self) -> Option<i8> {
        let mut d = candado(&self.dial);
        let direccion = d.busqueda.take().filter(|_| d.activo)?;
        d.buscando = true;
        Some(direccion)
    }

    /// El motor dice dónde está la siguiente señal (Hz) o por qué el dial se queda donde está.
    pub fn busqueda_resultado(&self, hallada: Result<f64, String>) {
        self.dial_con(|d| {
            d.buscando = false;
            match hallada {
                Ok(hz) => drop(d.ir(hz / 1e6)),
                Err(aviso) => d.aviso = Some(aviso),
            }
        });
    }

    /// ¿Se calla el sonido de la señal fija? En el sintonizador decide su silenciador (el nivel
    /// sobre el piso de la última lectura); fuera de él, lo de siempre: la voz se calla sin
    /// señal y la radiodifusión suena siempre.
    pub fn silenciado(&self, presente: bool, radiodifusion: bool) -> bool {
        let d = self.dial();
        if d.activo {
            d.calla(candado(&self.estado).fija.as_ref().map_or(f32::NAN, |f| f.sobre_piso_db))
        } else {
            !radiodifusion && !presente
        }
    }

    /// De dónde salen las memorias que recorre el control (`memorias.toml` y la base).
    pub fn memorias_de(&self, fuentes: crate::sintonizador::Fuentes) {
        *candado(&self.memorias) = Some(MemoriasControl { lista: crate::sintonizador::Lista::nueva(fuentes), consultada: None });
    }

    /// Trabaja con las memorias del control. `None` = no se dijo de dónde salen.
    pub fn con_memorias<R>(&self, f: impl FnOnce(&mut MemoriasControl) -> R) -> Option<R> {
        candado(&self.memorias).as_mut().map(f)
    }

    // ------------------------------------------------------------ qué se barre

    /// Los planes y turnos que existen en `bandas.toml`.
    pub fn oferta(&self) -> crate::seleccion::Oferta {
        candado(&self.seleccion).oferta.clone()
    }

    /// Lo elegido en AJUSTES. Si cambia, lo que hubiera pedido el control deja de valer: manda
    /// quien está frente al muro.
    pub fn seleccionar(&self, sel: &crate::seleccion::Seleccion) {
        let mut s = candado(&self.seleccion);
        if s.guardada != *sel {
            s.guardada = sel.clone();
            s.temporal = None;
        }
    }

    /// La selección por el control (`solo …`), sin tocar lo guardado en AJUSTES. Con `None`
    /// vuelve a valer lo del muro. La que dejaría todo apagado se rechaza.
    pub fn seleccion_temporal(&self, sel: Option<crate::seleccion::Seleccion>) -> Result<(), String> {
        let mut s = candado(&self.seleccion);
        if sel.as_ref().is_some_and(|x| s.oferta.vacia(x)) {
            return Err("esa selección dejaría todo apagado: no se acepta".into());
        }
        s.temporal = sel;
        Ok(())
    }

    /// Lo que el motor barre de verdad: lo del control si lo hay; si no, lo de AJUSTES.
    pub fn seleccion_vigente(&self) -> crate::seleccion::Seleccion {
        let s = candado(&self.seleccion);
        let mut sel = s.temporal.clone().unwrap_or_else(|| s.guardada.clone());
        if s.planes_por_linea {
            sel.planes = None;
        }
        sel
    }

    /// (lo de AJUSTES, lo que pidió el control).
    pub fn selecciones(&self) -> (crate::seleccion::Seleccion, Option<crate::seleccion::Seleccion>) {
        let s = candado(&self.seleccion);
        (s.guardada.clone(), s.temporal.clone())
    }

    /// El motor avisa que los planes de esta corrida vienen de `--plan`.
    pub fn planes_por_linea(&self) {
        candado(&self.seleccion).planes_por_linea = true;
    }

    /// Lo que la cabecera dice cuando no se barre todo.
    pub fn resumen_seleccion(&self) -> Option<String> {
        let sel = self.seleccion_vigente();
        candado(&self.seleccion).oferta.resumen(&sel)
    }

    /// Cambia lo que el muro sabe de la mascota del agente (gesto fijado, exploración, hallazgos).
    pub fn mascota<R>(&self, f: impl FnOnce(&mut crate::mascota::EstadoMascota) -> R) -> R {
        let mut r = None;
        self.cambiar(PRONTO, |e| r = Some(f(&mut e.mascota)));
        r.expect("cambiar siempre corre su función")
    }
}

// ----------------------------------------------------------------- rotación

/// Qué pantalla toca. La rotación avanza sola, se detiene durante una alerta y vuelve después.
#[derive(Debug, Clone)]
pub struct Rotacion {
    pub actual: usize,
    total: usize,
    /// Cero = no rota.
    periodo: Duration,
    cambio: Instant,
    pub pausada: bool,
    alerta_hasta: Option<Instant>,
}

impl Rotacion {
    pub fn nueva(total: usize, periodo: Duration, ahora: Instant) -> Self {
        Rotacion { actual: 0, total: total.max(1), periodo, cambio: ahora, pausada: false, alerta_hasta: None }
    }

    /// Cambia cuánto dura cada pantalla (cero = no rota) y reinicia la cuenta.
    pub fn periodo(&mut self, periodo: Duration, ahora: Instant) {
        if periodo != self.periodo {
            self.periodo = periodo;
            self.cambio = ahora;
        }
    }

    pub fn en_alerta(&self, ahora: Instant) -> bool {
        self.alerta_hasta.is_some_and(|t| ahora < t)
    }

    /// Avanza si ya toca. Devuelve `true` si cambió de pantalla.
    pub fn avanzar(&mut self, ahora: Instant) -> bool {
        if let Some(t) = self.alerta_hasta {
            if ahora < t {
                return false;
            }
            // La alerta terminó: la pantalla en la que quedó se ve un periodo completo más.
            self.alerta_hasta = None;
            self.cambio = t;
        }
        if self.pausada || self.periodo.is_zero() || ahora.saturating_duration_since(self.cambio) < self.periodo {
            return false;
        }
        self.actual = (self.actual + 1) % self.total;
        self.cambio = ahora;
        true
    }

    /// Detiene la rotación en `pantalla` durante `duracion`.
    pub fn alerta(&mut self, pantalla: usize, duracion: Duration, ahora: Instant) {
        self.actual = pantalla.min(self.total - 1);
        self.alerta_hasta = Some(ahora + duracion);
    }

    /// Cambio a mano: cancela la alerta y reinicia la cuenta.
    pub fn mover(&mut self, pasos: i64, ahora: Instant) {
        let n = self.total as i64;
        self.actual = (((self.actual as i64 + pasos) % n + n) % n) as usize;
        self.cambio = ahora;
        self.alerta_hasta = None;
    }

    pub fn ir(&mut self, pantalla: usize, ahora: Instant) {
        self.actual = pantalla.min(self.total - 1);
        self.cambio = ahora;
        self.alerta_hasta = None;
    }

    /// Cuánto falta para el siguiente cambio (para pedir el redibujo justo entonces).
    pub fn falta(&self, ahora: Instant) -> Option<Duration> {
        if let Some(t) = self.alerta_hasta {
            if ahora < t {
                return Some(t - ahora);
            }
        }
        if self.pausada || self.periodo.is_zero() {
            return None;
        }
        Some((self.cambio + self.periodo).saturating_duration_since(ahora))
    }
}
