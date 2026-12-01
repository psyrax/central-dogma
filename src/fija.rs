//! Señal fija: el receptor deja de barrer y se queda en una frecuencia para verla de cerca.
//! Primer paso de «seguir» (SPEC-seguir.md). Mide el nivel y, si se pide, saca el sonido. No graba.
//! Si la señal la puso el escáner al detenerse solo (etapa 3), un vigía la suelta cuando calla.

use crate::bandas::{Config, Plan};
use crate::audio::{Demodulador, Destino, Modo, Salida};
use crate::barrido::{barrer, espectro_salto, geometria, EspectroBanda};
use crate::dsp::Espectrometro;
use num_complex::Complex32;
use crate::catalogo::Senal;
use crate::fuente::FuenteIq;
use crate::seguir::{Estancia, Motivo, Vigia};
use crate::tablero::Tablero;
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Tiempo entre lecturas: unas cinco por segundo bastan para ver una señal ir y venir.
pub const PERIODO: Duration = Duration::from_millis(200);

/// Cómo se sintoniza para mirar una señal.
#[derive(Debug, Clone)]
pub struct Ventana {
    /// Plan de un solo salto. El receptor queda centrado a un lado de la señal, para que su pico
    /// de continua no le caiga encima.
    pub plan: Plan,
    /// Tramo que se muestra y se mide (Hz), con la señal al centro.
    pub visible: (f64, f64),
}

pub fn ventana(senal: &Senal, tasa: f64) -> Ventana {
    let resolucion_khz = (senal.ancho_khz / 16.0).clamp(0.5, 12.5);
    let mut plan = Plan {
        nombre: "fija".into(),
        titulo: senal.nombre.clone(),
        inicio_mhz: senal.mhz,
        fin_mhz: senal.mhz,
        paso_khz: senal.ancho_khz,
        resolucion_khz,
        modulacion: senal.modulacion.clone(),
        prioridad: 0,
        fondo: false,
        grabar: false,
        seguir: false,
        ganancia_db: None,
    };
    let g = geometria(&plan, tasa);
    let salto = g.utiles as f64 * g.bin_hz;
    let inicio = senal.hz() - salto / 4.0;
    plan.inicio_mhz = inicio / 1e6;
    // Un pelo menos que un salto entero, para que el redondeo no pida dos.
    plan.fin_mhz = (inicio + salto - g.bin_hz / 2.0) / 1e6;
    Ventana { plan, visible: (inicio, inicio + salto / 2.0) }
}

/// El tramo `[desde, hasta)` de un espectro.
pub fn recortar(e: &EspectroBanda, desde_hz: f64, hasta_hz: f64) -> EspectroBanda {
    let n = e.db.len();
    let a = (((desde_hz - e.f0_hz) / e.bin_hz).round().max(0.0) as usize).min(n);
    let b = (((hasta_hz - e.f0_hz) / e.bin_hz).round().max(0.0) as usize).clamp(a, n);
    EspectroBanda { f0_hz: e.hz(a as f64), bin_hz: e.bin_hz, db: e.db[a..b].to_vec(), piso_db: e.piso_db[a..b].to_vec() }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Medida {
    /// El bin más fuerte dentro del ancho de la señal.
    pub nivel_db: f32,
    pub piso_db: f32,
    /// Nivel sobre el piso.
    pub sobre_piso_db: f32,
    /// Centro de la energía respecto a la frecuencia nominal. Solo significa algo con señal presente.
    pub desvio_hz: f32,
}

pub fn medir(e: &EspectroBanda, hz: f64, ancho_hz: f64) -> Option<Medida> {
    let n = e.db.len();
    if n == 0 {
        return None;
    }
    let bin = |f: f64| ((f - e.f0_hz) / e.bin_hz).round().clamp(0.0, (n - 1) as f64) as usize;
    let (a, b) = (bin(hz - ancho_hz / 2.0), bin(hz + ancho_hz / 2.0));
    let nivel = e.db[a..=b].iter().copied().fold(f32::MIN, f32::max);
    let piso = crate::dsp::percentil(&e.piso_db, 50.0);
    // Centro de la energía de lo que está a menos de 10 dB del pico (potencia lineal).
    let (mut suma, mut momento) = (0.0f64, 0.0f64);
    for i in a..=b {
        if e.db[i] >= nivel - 10.0 {
            let p = 10f64.powf(e.db[i] as f64 / 10.0);
            suma += p;
            momento += p * (e.hz(i as f64) - hz);
        }
    }
    let desvio = if suma > 0.0 { momento / suma } else { 0.0 };
    Some(Medida { nivel_db: nivel, piso_db: piso, sobre_piso_db: nivel - piso, desvio_hz: desvio as f32 })
}

/// Se queda en la señal pedida mientras el tablero la siga pidiendo; al soltarla (o al encenderse
/// `parar`) regresa para que el motor retome el barrido. Devuelve cuántas lecturas hizo.
/// Sin sonido lee a ráfagas (cinco por segundo); con sonido pedido lee de corrido.
pub fn seguir(fuente: &mut dyn FuenteIq, cfg: &Config, tablero: &Tablero, parar: &AtomicBool, destino: &Destino) -> Result<u64> {
    Ok(estancias(fuente, cfg, tablero, parar, destino)?.0)
}

/// Como `seguir`, y además devuelve lo que pasó en cada señal en la que el escáner se había
/// detenido solo (las que fija el usuario no dejan estancia).
pub fn estancias(fuente: &mut dyn FuenteIq, cfg: &Config, tablero: &Tablero, parar: &AtomicBool, destino: &Destino) -> Result<(u64, Vec<Estancia>)> {
    estancias_con(fuente, cfg, tablero, parar, destino, &mut |_, _| Ok(()))
}

/// Como `estancias`, llamando a `al_fijar` antes de sintonizar cada señal (también cuando el
/// usuario cambia de una a otra sin soltar): ahí el motor pone la ganancia del plan que la cubre.
pub fn estancias_con(
    fuente: &mut dyn FuenteIq,
    cfg: &Config,
    tablero: &Tablero,
    parar: &AtomicBool,
    destino: &Destino,
    al_fijar: &mut dyn FnMut(&mut dyn FuenteIq, &Senal) -> Result<()>,
) -> Result<(u64, Vec<Estancia>)> {
    let mut lecturas = 0u64;
    let mut hechas = Vec::new();
    while let Some(senal) = tablero.objetivo() {
        if parar.load(Ordering::SeqCst) || tablero.escucha_pendiente() || tablero.alerta_pedida() {
            break;
        }
        // El sintonizador pidió ir a la siguiente señal: se barre su plan desde aquí y el dial
        // salta a lo que se encuentre (o se queda, con el porqué).
        if let Some(direccion) = tablero.busqueda_tomar() {
            al_fijar(fuente, &senal)?;
            let hallada = crate::sintonizador::buscar(fuente, cfg, senal.hz(), direccion);
            if hallada.is_err() {
                tablero.busqueda_resultado(Err("la búsqueda se interrumpió: falló el receptor".into()));
            }
            tablero.busqueda_resultado(hallada?);
            continue;
        }
        al_fijar(fuente, &senal)?;
        let v = ventana(&senal, fuente.tasa());
        let g = geometria(&v.plan, fuente.tasa());
        let bloques = cfg.bloques(g.n);
        tablero.fija_inicio(&senal, &v);
        println!(
            "fija: {:.4} MHz  {}  ventana {:.4}–{:.4} MHz  bin {:.2} kHz",
            senal.mhz,
            senal.nombre,
            v.visible.0 / 1e6,
            v.visible.1 / 1e6,
            g.bin_hz / 1e3
        );
        let seguida = tablero.es_seguida(&senal);
        let inicio_ts = crate::registro::ahora();
        let mut bitacora =
            Bitacora { senal: &senal, impreso: Instant::now(), vigia: seguida.then(|| Vigia::nuevo(&cfg.seguir, Instant::now())), salida: None };
        // Una escucha a pedido (`deck escuchar`, `alerta ahora`) necesita el receptor: se sale, el motor la hace y vuelve aquí.
        let sigue = || !parar.load(Ordering::SeqCst) && !tablero.escucha_pendiente() && !tablero.alerta_pedida() && !tablero.busqueda_pendiente() && tablero.objetivo().as_ref() == Some(&senal);
        while sigue() {
            // Suena si lo pidió quien está frente al deck o si hay un oyente remoto (`dogma-remoto`).
            let pedido = tablero.audio_pedido().0;
            match Modo::de(&senal) {
                // La FM de radiodifusión se demodula de corrido aunque nadie la oiga: de ese mismo
                // flujo sale su RDS (nombre, texto). Las demás, solo si alguien escucha.
                Some(modo) if pedido || tablero.oyentes_remotos() > 0 || con_rds(modo, &senal) => {
                    if let Err(e) = oir(fuente, cfg, tablero, &sigue, &senal, &v, modo, destino, &mut lecturas, &mut bitacora) {
                        // Un fallo del radio no se puede ignorar; uno del sonido solo lo apaga.
                        if format!("{e:#}").contains("SIN RADIO") {
                            tablero.audio_activo(false);
                            return Err(e);
                        }
                        eprintln!("dogma: SIN AUDIO: {e:#}");
                        tablero.audio_fallo(format!("{e:#}"));
                    }
                    tablero.audio_activo(false);
                    continue;
                }
                None if pedido => {
                    tablero.audio_fallo("esta señal es digital: no hay sonido que oír".into());
                    continue;
                }
                _ => {}
            }
            let t0 = Instant::now();
            let completo = barrer(fuente, &v.plan, &cfg.deteccion, bloques)?;
            if publicar(tablero, &completo, &v, &senal, &mut bitacora).is_some() {
                lecturas += 1;
            }
            if let Some(resto) = PERIODO.checked_sub(t0.elapsed()) {
                std::thread::sleep(resto);
            }
        }
        if let Some(vigia) = &bitacora.vigia {
            // Sin veredicto del vigía la soltó alguien más: el cierre, otra señal fijada a mano, X o B.
            let salida = bitacora.salida.unwrap_or_else(|| {
                if parar.load(Ordering::SeqCst) || tablero.objetivo().is_some() {
                    Motivo::Interrumpida
                } else if tablero.excluida(senal.hz()) {
                    Motivo::Excluida
                } else {
                    Motivo::Saltada
                }
            });
            hechas.push(vigia.estancia(&senal, inicio_ts, salida, Instant::now()));
        }
    }
    tablero.fija_fin();
    if lecturas > 0 {
        println!("fija: suelta tras {lecturas} lecturas; vuelvo a barrer");
    }
    Ok((lecturas, hechas))
}

struct Bitacora<'a> {
    senal: &'a Senal,
    impreso: Instant,
    /// Solo en una señal seguida: decide cuándo soltarla.
    vigia: Option<Vigia>,
    salida: Option<Motivo>,
}

/// Mide una lectura y la publica. Devuelve si la señal está presente.
fn publicar(tablero: &Tablero, completo: &EspectroBanda, v: &Ventana, senal: &Senal, b: &mut Bitacora) -> Option<bool> {
    let visible = recortar(completo, v.visible.0, v.visible.1);
    let m = medir(&visible, senal.hz(), senal.ancho_hz())?;
    let presente = m.sobre_piso_db >= tablero.umbral_db();
    tablero.fija_lectura(&visible, m, presente);
    if b.impreso.elapsed() >= Duration::from_secs(1) {
        b.impreso = Instant::now();
        // Sin señal el desvío es el del ruido: no se imprime.
        let estado = if presente { format!("desvío {:>+6.1} kHz  PRESENTE", m.desvio_hz / 1e3) } else { "sin señal".to_string() };
        println!("      {:>10.4} MHz  {:>+5.1} dB sobre el piso  {estado}", b.senal.mhz, m.sobre_piso_db);
    }
    if b.salida.is_none() {
        if let Some(salida) = b.vigia.as_mut().and_then(|v| v.lectura(presente, m.sobre_piso_db, Instant::now())) {
            b.salida = Some(salida);
            if salida == Motivo::Constante {
                tablero.excluir_hz(senal.hz(), senal.ancho_hz() / 2.0);
            }
            tablero.soltar_seguida(senal);
        }
    }
    Some(presente)
}

/// ¿Se lee el RDS de esta señal? Solo la FM ancha dentro de la banda de radiodifusión.
fn con_rds(modo: Modo, senal: &Senal) -> bool {
    modo == Modo::Wfm && crate::rds::en_banda_fm(senal.hz())
}

/// Cuántos pedazos de señal compuesta pueden esperar al hilo del RDS. Si se atrasa más, se tiran
/// (se pierde un tramo de RDS, nunca el sonido).
const COLA_RDS: usize = 256;

/// El RDS de la señal fija: se decodifica en su propio hilo para no frenar el sonido. Recibe la
/// señal compuesta que el demodulador ya sacó (no hay otra captura) y publica en el tablero lo
/// que va leyendo. Al soltarlo, deja lo leído para que el motor lo pase a la base.
struct HiloRds {
    tx: Option<std::sync::mpsc::SyncSender<Vec<f32>>>,
    hilo: Option<std::thread::JoinHandle<()>>,
}

impl HiloRds {
    fn abrir(tablero: &Tablero, hz: f64, tasa_mpx: f64) -> HiloRds {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<f32>>(COLA_RDS);
        let tablero = tablero.clone();
        let hilo = std::thread::Builder::new()
            .name("rds".into())
            .spawn(move || {
                let mut vivo = crate::rds::Vivo::nuevo(tasa_mpx);
                let (mut desde, mut ultima, mut grupos) = (None, 0i64, 0usize);
                for mpx in rx {
                    if !vivo.alimentar(&mpx) {
                        continue;
                    }
                    let lectura = vivo.lectura();
                    let ts = crate::registro::ahora();
                    if lectura.grupos > grupos {
                        (ultima, grupos) = (ts, lectura.grupos);
                    }
                    let r = crate::rds::EnVivo { hz, desde: *desde.get_or_insert(ts), ultima, lectura };
                    if r.hay_algo() {
                        tablero.fija_rds(hz, r);
                    } else if !r.lectura.hay_algo() && grupos == 0 {
                        // Nada todavía: que no quede «desde» antes de leer algo de verdad.
                        desde = None;
                    }
                }
                if let Some(desde) = desde {
                    let r = crate::rds::EnVivo { hz, desde, ultima, lectura: vivo.lectura() };
                    if r.hay_algo() {
                        tablero.rds_guardar(r);
                    }
                }
            })
            .ok();
        HiloRds { tx: Some(tx), hilo }
    }

    fn mandar(&self, mpx: Vec<f32>) {
        if mpx.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(mpx);
        }
    }
}

impl Drop for HiloRds {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
    }
}

/// Señal fija con sonido (o FM de radiodifusión, por su RDS): lee de corrido, demodula todo y saca
/// el espectro de las mismas muestras. Regresa cuando se apaga el sonido (y no hay RDS que leer),
/// se suelta la señal, se elige otra salida o falla la que hay.
#[allow(clippy::too_many_arguments)]
fn oir(
    fuente: &mut dyn FuenteIq,
    cfg: &Config,
    tablero: &Tablero,
    sigue: &dyn Fn() -> bool,
    senal: &Senal,
    v: &Ventana,
    modo: Modo,
    destino: &Destino,
    lecturas: &mut u64,
    bitacora: &mut Bitacora,
) -> Result<()> {
    let g = geometria(&v.plan, fuente.tasa());
    let centro = g.centros[0];
    let elegida = tablero.audio_salida();
    // El sonido del deck solo si se pidió ahí: un oyente remoto no enciende la bocina.
    let local = tablero.audio_pedido().0;
    let mut salida = if local { Some(Salida::abrir(&crate::ajustes::destino_para(destino, &elegida)?)?) } else { None };
    let rds = con_rds(modo, senal);
    let mut demod = Demodulador::nuevo(modo, fuente.tasa(), senal.hz() - centro);
    if rds {
        demod = demod.con_mpx();
    }
    let hilo_rds = rds.then(|| HiloRds::abrir(tablero, senal.hz(), demod.tasa_mpx()));
    let mut esp = Espectrometro::nuevo(g.n);
    // Bloques de ~20 ms: alcanza para un espectro y no se nota en el sonido.
    let n = (g.n * cfg.bloques(g.n)).max((fuente.tasa() / 50.0) as usize).div_ceil(g.n) * g.n;
    let mut muestras = vec![Complex32::default(); n];
    fuente.sintonizar(centro)?;
    tablero.audio_activo(local);
    let para = if local {
        ""
    } else if tablero.oyentes_remotos() > 0 {
        " (solo para el oyente remoto)"
    } else {
        " (sin sonido: solo para leer el RDS)"
    };
    println!("audio: {} en {:.4} MHz{para}", modo.rotulo().to_lowercase(), senal.mhz);
    let mut medido: Option<Instant> = None;
    let mut presente = false;
    let mut pleno = Vec::new();
    // Sin bocina nada marca el paso: un radio de verdad entrega a su ritmo, pero una fuente
    // sintética o una captura correrían sin freno y le mandarían al oyente remoto más sonido del
    // que cabe en tiempo real. Se espera lo que falte para ir al ritmo de la tasa.
    let (inicio, mut leidas) = (Instant::now(), 0u64);
    loop {
        let (pedido, volumen) = tablero.audio_pedido();
        let remotos = tablero.oyentes_remotos() > 0;
        // Si en AJUSTES se eligió otra salida, se cierra esta y quien llama la vuelve a abrir. Lo
        // mismo si el sonido del deck se encendió o se apagó mientras había un oyente remoto.
        if pedido != local || !(pedido || remotos || rds) || !sigue() || (local && tablero.audio_salida() != elegida) {
            return Ok(());
        }
        fuente.leer(&mut muestras)?;
        leidas += muestras.len() as u64;
        if salida.is_none() {
            let debido = std::time::Duration::from_secs_f64(leidas as f64 / fuente.tasa());
            if let Some(falta) = debido.checked_sub(inicio.elapsed()) {
                std::thread::sleep(falta);
            }
        }
        if medido.is_none_or(|t| t.elapsed() >= PERIODO) {
            medido = Some(Instant::now());
            let (db, piso) = espectro_salto(&mut esp, &muestras, &g, &cfg.deteccion);
            let completo = EspectroBanda { f0_hz: v.plan.inicio_hz(), bin_hz: g.bin_hz, piso_db: vec![piso; db.len()], db };
            if let Some(p) = publicar(tablero, &completo, v, senal, bitacora) {
                presente = p;
                *lecturas += 1;
            }
        }
        // En voz, sin señal solo hay ruido fuerte: se calla. La FM de radiodifusión suena siempre.
        // En el sintonizador manual decide su silenciador.
        let silencio = tablero.silenciado(presente, modo == Modo::Wfm);
        if remotos {
            // Al oyente remoto le llega a todo volumen (el suyo lo pone él); al deck, con el del
            // deck y exactamente como sonaba sin oyentes (el recorte se aplica después del volumen).
            let local = demod.procesar_con_pleno(&muestras, volumen, silencio, Some(&mut pleno));
            tablero.difusion().publicar(&pleno);
            if let Some(s) = &mut salida {
                s.escribir(&local)?;
            }
        } else if let Some(s) = &mut salida {
            s.escribir(&demod.procesar(&muestras, volumen, silencio))?;
        } else if rds {
            // Nadie oye: se demodula igual, solo para la señal compuesta.
            demod.procesar(&muestras, 0, true);
        }
        if let Some(h) = &hilo_rds {
            h.mandar(demod.tomar_mpx());
        }
    }
}
