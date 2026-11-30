use anyhow::{bail, Result};
use clap::Parser;
use dogma::bandas::{Config, Plan};
use dogma::catalogo::{Catalogo, Senal};
use dogma::barrido::{barrer_con, geometria};
use dogma::detector::{clasificar, detectar};
use dogma::fuente::{ArchivoIq, Emisor, FuenteIq, Sintetica};
use dogma::registro::Registro;
use dogma::atribuciones::Atribuciones;
use dogma::recuperar::{Ajustes as AjustesRadio, BusSysfs, EstadoRadio, Novedad, RelojReal, Vigia, Vigilada};
use dogma::registro::ahora;
use dogma::seguimiento::{tras_barrido, Contexto};
use dogma::sondas::{self, Ritmo};
use dogma::tablero::{Fase, Tablero};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// central-dogma: escáner automático de radio. Solo recepción.
#[derive(Parser, Debug, Clone)]
#[command(name = "dogma", version)]
struct Args {
    /// Archivo de planes de banda.
    #[arg(long, default_value = "bandas.toml")]
    bandas: PathBuf,

    /// Plan a barrer (se puede repetir). Sin esto: todos los que no son de fondo.
    #[arg(long = "plan")]
    planes: Vec<String>,

    /// Vueltas completas por los planes. 0 = hasta que se interrumpa.
    #[arg(long, default_value_t = 1)]
    vueltas: u64,

    /// Base SQLite donde se registran los contactos.
    #[arg(long, default_value = "dogma.db")]
    base: String,

    /// No registrar nada en la base.
    #[arg(long)]
    sin_registro: bool,

    /// Corre sin pantalla aunque haya dónde mostrarla (por ssh ya corre así).
    #[arg(long)]
    sin_pantalla: bool,

    /// Segundos que dura cada pantalla antes de rotar. 0 = no rota.
    /// Sin esto vale lo guardado en AJUSTES, o 20.
    #[arg(long)]
    rotacion: Option<f64>,

    /// Pantalla en una ventana en vez de pantalla completa.
    #[arg(long)]
    ventana: bool,

    /// Con --ventana: tamaño de la ventana en píxeles, ANCHOxALTO (p. ej. 1024x768), para ver otras proporciones.
    #[arg(long, value_name = "ANCHOxALTO")]
    tamano: Option<String>,

    /// Guarda un PNG de cada pantalla en esta carpeta y sale.
    #[arg(long, value_name = "CARPETA")]
    capturas: Option<PathBuf>,

    /// Dibuja la pantalla con un estado de ejemplo inventado (tablas llenas, nombres largos) en vez
    /// de lo que capte el radio. Para revisar el diseño; con --capturas agrega la vista con agente.
    #[arg(long)]
    ejemplo: bool,

    /// Con --capturas: segundos de espera antes de capturar si el barrido no ha terminado.
    #[arg(long, default_value_t = 20.0)]
    capturas_tras: f64,

    /// Reproduce una captura de rtl_sdr (u8 IQ) en vez de usar el radio. Requiere --centro-mhz.
    #[arg(long, value_name = "ARCHIVO")]
    reproducir: Option<String>,

    /// Frecuencia central de la captura, en MHz.
    #[arg(long)]
    centro_mhz: Option<f64>,

    /// Señal sintética en vez del radio: ruido más un emisor por cada MHZ:DB[:DESVIACION_HZ].
    #[arg(long, value_name = "MHZ:DB[:DESV]", num_args = 0..)]
    sintetico: Option<Vec<String>>,

    /// No ceder el SDR a los decodificadores ([[turno]] de bandas.toml); solo barrer.
    #[arg(long)]
    sin_turnos: bool,

    /// No lanzar las sondas ([[sonda]] de bandas.toml: GPS, Bluetooth, wifi).
    #[arg(long)]
    sin_sondas: bool,

    /// Lanzar las sondas aunque la fuente sea sintética o una captura.
    #[arg(long, conflicts_with = "sin_sondas")]
    sondas: bool,

    /// Omite la comprobación de salud del receptor al arrancar.
    #[arg(long)]
    sin_chequeo: bool,

    /// Tabla de atribuciones del espectro (qué servicio hay en cada segmento).
    #[arg(long, default_value = "atribuciones.toml")]
    atribuciones: PathBuf,

    /// Señales conocidas de la zona, para el menú de la pantalla y para nombrar los contactos.
    #[arg(long, default_value = "catalogo.toml")]
    catalogo: PathBuf,

    /// Lo que se cambia desde la pantalla AJUSTES (tecla C). Se crea solo; va encima de bandas.toml.
    #[arg(long, default_value = "ajustes.toml")]
    ajustes: PathBuf,

    /// Arranca quieto en esta frecuencia en vez de barrer (señal fija). En la pantalla se suelta
    /// con B; sin pantalla, con Ctrl-C.
    #[arg(long, value_name = "MHZ")]
    fijar: Option<f64>,

    /// Con --fijar: arranca con el sonido encendido (en la pantalla se alterna con A).
    #[arg(long, requires = "fijar")]
    audio: bool,

    /// Manda el sonido a este WAV en vez de al reproductor (para comprobar sin oír).
    #[arg(long, value_name = "ARCHIVO")]
    audio_wav: Option<PathBuf>,

    /// Lista las salidas de audio que se pueden elegir en AJUSTES y sale.
    #[arg(long)]
    salidas: bool,

    /// Manda un tono de un segundo por una salida (sin valor: la elegida en AJUSTES) y sale.
    #[arg(long, value_name = "SALIDA", num_args = 0..=1, default_missing_value = "")]
    probar_audio: Option<String>,

    /// No grabar segmentos de las señales nuevas.
    #[arg(long)]
    sin_grabar: bool,

    /// Seguir contactos: detenerse en las señales de los planes con `seguir = true` mientras haya
    /// señal (también se enciende en AJUSTES).
    #[arg(long)]
    seguir: bool,

    /// Regenera el directorio de bandas y frecuencias desde la base, lo imprime y sale.
    #[arg(long)]
    directorio: bool,

    /// Lista los planes y sale.
    #[arg(long)]
    listar: bool,

    /// Manda una orden al dogma que ya está corriendo y sale. Órdenes: estado | pantalla <nombre> |
    /// rotar | fijar <MHz> | barrer | audio si|no | aviso <texto>
    #[arg(long, value_name = "ORDEN", num_args = 1..)]
    ctl: Option<Vec<String>>,

    /// Tabla de canales de televisión: busca el piloto de cada canal ATSC, mide cuáles llegan y sale.
    #[arg(long)]
    tv: bool,

    /// Datos digitales (RDS) de las estaciones de FM: nombre, tipo y texto. Sin valores recorre
    /// las del catálogo; con valores, solo esas frecuencias en MHz. Imprime la tabla y sale.
    #[arg(long, value_name = "MHZ", num_args = 0..)]
    rds: Option<Vec<f64>>,

    /// Con --rds: segundos que se escucha cada estación.
    #[arg(long, default_value_t = 6.0)]
    rds_segundos: f64,
}

fn main() {
    if let Err(e) = correr() {
        eprintln!("dogma: {e:#}");
        std::process::exit(1);
    }
}

fn correr() -> Result<()> {
    let args = Args::parse();
    if let Some(orden) = &args.ctl {
        println!("{}", dogma::control::pedir(&dogma::control::ruta(), &orden.join(" "))?);
        return Ok(());
    }
    let mut cfg = Config::leer(&args.bandas)?;
    // Ajustes de la pantalla encima de bandas.toml; las banderas mandan sobre los dos.
    // Un archivo ilegible no detiene el arranque: se sigue sin él.
    let guardados = dogma::ajustes::Ajustes::leer(&args.ajustes).unwrap_or_else(|e| {
        eprintln!("dogma: SIN AJUSTES: {e:#}. Sigo con bandas.toml.");
        Default::default()
    });
    let base = dogma::ajustes::Vigentes::de(&cfg, 20.0);
    let mut vigentes = base.con(&guardados);
    if let Some(r) = args.rotacion {
        vigentes.rotacion_s = r.max(0.0);
    }
    if args.sin_grabar {
        vigentes.grabar = false;
    }
    if args.seguir {
        vigentes.seguir = true;
    }
    vigentes.aplicar(&mut cfg);
    if args.salidas {
        let detectadas = dogma::ajustes::detectar();
        let mut ids = vec![String::new()];
        ids.extend(detectadas.iter().map(|d| d.id.clone()));
        if !ids.contains(&vigentes.salida) {
            ids.push(vigentes.salida.clone());
        }
        for id in ids {
            let marca = if id == vigentes.salida { "*" } else { " " };
            println!("{marca} {:<44} {}", if id.is_empty() { "(sistema)" } else { &id }, dogma::ajustes::nombre_salida(&id, &detectadas));
        }
        eprintln!("* = la elegida. Se cambia en la pantalla (tecla C) o con audio_salida en {}", args.ajustes.display());
        return Ok(());
    }
    if let Some(pedida) = &args.probar_audio {
        let salida = if pedida.is_empty() { &vigentes.salida } else { pedida };
        let comando = dogma::ajustes::comando_de(salida, &cfg.audio.comando)?;
        eprintln!("tono de 1 s por: {comando}");
        dogma::ajustes::probar(&dogma::audio::Destino::Comando(comando))?;
        eprintln!("el reproductor terminó sin error");
        return Ok(());
    }
    let panel = dogma::ajustes::Panel::nuevo(args.ajustes.clone(), guardados, base, vigentes, cfg.audio.comando.clone());

    if args.listar {
        for p in &cfg.planes {
            let g = geometria(p, cfg.radio.tasa_hz);
            println!(
                "{:8} {:>9.3}–{:<9.3} MHz  bin {:>6.2} kHz  {:>4} saltos  prioridad {}{}{}  {}",
                p.nombre,
                p.inicio_mhz,
                p.fin_mhz,
                g.bin_hz / 1e3,
                g.centros.len(),
                p.prioridad,
                if p.fondo { " (fondo)" } else { "" },
                if p.seguir { " (seguir)" } else { "" },
                p.titulo
            );
        }
        for t in &cfg.turnos {
            println!(
                "turno {:14} {:>5.0} s cada {} vueltas{}  [{}]  {}",
                t.nombre,
                t.segundos,
                t.cada,
                if t.activo { "" } else { " (inactivo)" },
                t.protocolo,
                t.comando
            );
        }
        for s in &cfg.sondas {
            println!("sonda {:14} {}  [{}]  {}", s.nombre, if s.activo { "siempre" } else { "(inactiva)" }, s.protocolo, s.comando);
        }
        return Ok(());
    }

    // Sin la tabla de atribuciones todo sigue; solo falta la columna de servicio y la anomalía de perfil.
    let atribuciones = Atribuciones::leer(&args.atribuciones).unwrap_or_else(|e| {
        eprintln!("dogma: SIN ATRIBUCIONES: {e:#}. Sigo sin ellas; pasa la ruta con --atribuciones <archivo>.");
        Atribuciones::default()
    });
    // Las grabaciones y el directorio viven junto a la base, no en el repo.
    let capturas = match &cfg.grabacion.directorio {
        Some(d) => PathBuf::from(d),
        None => std::path::Path::new(&args.base).parent().unwrap_or(std::path::Path::new("")).join("capturas"),
    };

    if args.directorio {
        if !std::path::Path::new(&args.base).exists() {
            bail!("no existe la base {}. Pasa la ruta con --base <archivo> o corre primero un barrido", args.base);
        }
        let texto = dogma::directorio::generar(&Registro::abrir(&args.base)?, &cfg, &atribuciones, ahora())?;
        let ruta = dogma::directorio::escribir(&capturas, &texto)?;
        print!("{texto}");
        eprintln!("directorio: {}", ruta.display());
        return Ok(());
    }

    // Sin catálogo todo sigue: el menú queda vacío y los contactos sin nombre.
    let catalogo = Catalogo::leer(&args.catalogo).unwrap_or_else(|e| {
        eprintln!("dogma: SIN CATÁLOGO: {e:#}. Sigo sin él.");
        Catalogo::default()
    });
    let tablero = Tablero::nuevo(&cfg);
    if let Some(mhz) = args.fijar {
        let senal = catalogo.exacta(mhz).cloned().unwrap_or_else(|| Senal::manual(mhz, 200.0));
        if !senal.sintonizable() {
            let (a, b) = dogma::catalogo::RANGO_RECEPTOR_MHZ;
            bail!("--fijar {mhz}: el receptor solo sintoniza de {a} a {b} MHz");
        }
        tablero.fijar(Some(senal));
        tablero.audio_pedir(args.audio);
    }
    // Ctrl-C o SIGTERM: se termina el salto en curso, se cierran turno y sondas y se sale limpio.
    // Un segundo Ctrl-C sale de inmediato; las sondas se apagan solas al cerrarse su tubería.
    let parar = Arc::new(AtomicBool::new(false));
    {
        let parar = parar.clone();
        ctrlc::set_handler(move || {
            if parar.swap(true, Ordering::SeqCst) {
                std::process::exit(130);
            }
            eprintln!("\ndogma: cerrando (otro Ctrl-C para salir ya)…");
        })?;
    }

    if args.tv || args.rds.is_some() {
        return tablas(&args, &cfg, &capturas, &catalogo, &parar);
    }
    // El control (por donde el agente opera el muro). Sin él todo lo demás sigue igual.
    let _control = if args.capturas.is_some() {
        None
    } else {
        match dogma::control::servir(tablero.clone(), catalogo.clone(), dogma::control::ruta()) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("dogma: SIN CONTROL: {e:#}");
                None
            }
        }
    };
    if hay_pantalla(&args)? {
        let vigia = vigia_de(&args, &cfg, &tablero, &parar, false)?;
        return con_pantalla(&args, &cfg, &atribuciones, &capturas, catalogo, panel, &tablero, &parar, &vigia);
    }
    // Sin pantalla un fallo ajeno al receptor termina el programa, como siempre. La escalera del
    // receptor solo corre en marcha continua (--vueltas 0): con vueltas contadas alguien espera el
    // resultado en la terminal y es mejor que el error salga de una vez.
    let vigia = vigia_de(&args, &cfg, &tablero, &parar, true)?;
    if args.vueltas == 0 && vigia.estado().aplica {
        return vigia.vigilar(|| motor(&args, &cfg, &atribuciones, &capturas, &catalogo, &tablero, &parar, &vigia));
    }
    motor(&args, &cfg, &atribuciones, &capturas, &catalogo, &tablero, &parar, &vigia)
}

/// El vigía del receptor, con todo lo que pasa al caerse y al volver: el cartel de la pantalla,
/// el aviso en el muro, la fila en la base y el renglón en la terminal.
fn vigia_de(args: &Args, cfg: &Config, tablero: &Tablero, parar: &Arc<AtomicBool>, ajenos_fatales: bool) -> Result<Arc<Vigia>> {
    let es_radio = args.reproducir.is_none() && args.sintetico.is_none();
    let base = (es_radio && !args.sin_registro).then(|| args.base.clone());
    let tablero_inicial = tablero.clone();
    let tablero = tablero.clone();
    let ajustes = AjustesRadio::default();
    let culpas = ajustes.culpas_para_suspender;
    // Fila de la caída abierta en la base.
    let fila: Mutex<Option<i64>> = Mutex::new(None);
    let avisar = move |r: &EstadoRadio, novedad: &Novedad| {
        if let Novedad::FalloAjeno(texto, espera) = novedad {
            eprintln!("dogma: {texto}\ndogma: reintento en {} s", espera.as_secs());
            tablero.fase(Fase::Fallo(format!("{texto}\nSe reintenta en {} s.", espera.as_secs())));
            return;
        }
        let mut r = r.clone();
        if let Some(ruta) = &base {
            // Conexión propia y breve: el motor tiene la suya, y mientras el receptor está caído ni corre.
            let anotado = (|| -> Result<i64> {
                let mut reg = Registro::abrir(ruta)?;
                let mut fila = fila.lock().unwrap_or_else(|e| e.into_inner());
                match novedad {
                    Novedad::Cayo => *fila = Some(reg.caida_abrir(ahora(), &r)?),
                    Novedad::Volvio(segundos) => {
                        if let Some(id) = fila.take() {
                            reg.caida_actualizar(id, &r, Some(*segundos))?;
                        }
                    }
                    _ => {
                        if let Some(id) = fila.filter(|_| r.caido) {
                            reg.caida_actualizar(id, &r, None)?;
                        }
                    }
                }
                reg.total_caidas()
            })();
            match anotado {
                Ok(n) => r.caidas_en_base = Some(n),
                Err(e) => eprintln!("dogma: no se pudo anotar la caída del receptor en {ruta}: {e:#}"),
            }
        }
        tablero.radio(r.clone());
        match novedad {
            Novedad::Cayo => {
                let linea = format!("RADIO CAÍDO · {} · justo antes: {}", r.sintoma.map_or("", |s| s.clave()), r.antes);
                eprintln!("dogma: {linea}\ndogma: {}", r.detalle);
                tablero.avisos(ahora(), &[linea]);
            }
            Novedad::Avance if r.caido => {
                let cartel = r.cartel();
                eprintln!("dogma: {}", cartel.lines().take(4).collect::<Vec<_>>().join(" | "));
                tablero.fase(Fase::Fallo(cartel));
            }
            Novedad::Volvio(segundos) => {
                let linea = format!("RADIO DE VUELTA tras {segundos:.0} s · {}", r.intentado());
                eprintln!("dogma: {linea}");
                tablero.avisos(ahora(), &[linea]);
            }
            Novedad::Suspendido(turno) => {
                let linea = format!(
                    "TURNO SUSPENDIDO: «{turno}» dejó caído el receptor {culpas} veces seguidas y ya no se corre en esta sesión. \
                     Reinicia dogma para reactivarlo, o ponle activo = false en bandas.toml"
                );
                eprintln!("dogma: {linea}");
                tablero.turno_problema(turno, linea.clone());
                tablero.avisos(ahora(), &[linea]);
            }
            _ => {}
        }
    };
    let vigia = Vigia::nuevo(ajustes, Box::new(RelojReal::nuevo(parar.clone())), avisar).ajenos_fatales(ajenos_fatales);
    let vigia = if es_radio { vigia.con_radio(cfg.radio.id_usb()?, Box::new(BusSysfs::default())) } else { vigia };
    // El tablero nace con el estado «no aplica»: sin esto, `--ctl estado` y la web dirían que la fuente
    // no es el receptor hasta la primera caída (visto en la Pi el 2026-11-29).
    tablero_inicial.radio(vigia.estado());
    Ok(Arc::new(vigia))
}

/// `--tv` y `--rds`: recorre canales o estaciones una vez, imprime su tabla, la deja en la carpeta
/// de capturas y registra lo que llegó. No barre ni abre la pantalla.
fn tablas(args: &Args, cfg: &Config, capturas: &Path, catalogo: &Catalogo, parar: &Arc<AtomicBool>) -> Result<()> {
    use dogma::turnos::Mensaje;
    let (mut fuente, _, _) = abrir_fuente(args, cfg)?;
    let mut registro = if args.sin_registro { None } else { Some(Registro::abrir(&args.base)?) };
    let seguir = || !parar.load(Ordering::SeqCst);
    let cuando = dogma::captura::iso(ahora());
    let mut guardar = |protocolo: &str, mensajes: &[Mensaje]| -> Result<()> {
        if let Some(r) = registro.as_mut() {
            let resumen = r.guardar_emisores(protocolo, ahora(), mensajes, None, None)?;
            eprintln!("registrados en {}: {} nuevos, {} ya conocidos", args.base, resumen.nuevos, resumen.repetidos);
        }
        Ok(())
    };

    if args.tv {
        eprintln!("canales de TV con {}: 30 canales, cuatro saltos cada uno", fuente.nombre());
        let lecturas = dogma::tv::recorrer(fuente.as_mut(), 64, &mut |c| eprint!("\r  RF {:>2}  {:.0} MHz   ", c.rf, c.inicio_hz / 1e6), &seguir)?;
        eprintln!();
        let texto = dogma::tv::tabla(&lecturas, catalogo, &cuando);
        print!("{texto}");
        if seguir() {
            let mensajes: Vec<Mensaje> = lecturas
                .iter()
                .filter(|l| matches!(l.veredicto, dogma::tv::Veredicto::Llega | dogma::tv::Veredicto::Debil))
                .map(|l| Mensaje {
                    identificador: format!("RF {}", l.canal.rf),
                    descripcion: dogma::tv::descripcion(l, dogma::tv::nombre(catalogo, &l.canal).as_deref()),
                    frecuencia_hz: Some(l.canal.piloto_hz()),
                    potencia_db: Some(l.medida.canal_db as f64),
                })
                .collect();
            guardar("tv", &mensajes)?;
            eprintln!("tabla: {}", dogma::directorio::escribir_en(capturas, "CANALES-TV.md", &texto)?.display());
        }
    }

    if let Some(pedidas) = &args.rds {
        if !(args.rds_segundos >= 1.0 && args.rds_segundos <= 120.0) {
            bail!("--rds-segundos debe estar entre 1 y 120 (vale {})", args.rds_segundos);
        }
        let estaciones: Vec<(f64, String)> = if pedidas.is_empty() {
            catalogo.grupos.iter().filter(|g| g.nombre == "fm").flat_map(|g| &g.senales).filter(|s| s.sintonizable()).map(|s| (s.mhz, s.nombre.clone())).collect()
        } else {
            pedidas.iter().map(|m| (*m, catalogo.exacta(*m).map_or("—".to_string(), |s| s.nombre.clone()))).collect()
        };
        if estaciones.is_empty() {
            bail!("--rds: el catálogo no tiene un grupo «fm» con estaciones. Pasa frecuencias: --rds 98.5 104.9");
        }
        let (a, b) = dogma::catalogo::RANGO_RECEPTOR_MHZ;
        if let Some((mhz, _)) = estaciones.iter().find(|(m, _)| !(*m >= a && *m <= b)) {
            bail!("--rds {mhz}: el receptor solo sintoniza de {a} a {b} MHz");
        }
        eprintln!("RDS con {}: {} estaciones, hasta {:.0} s cada una", fuente.nombre(), estaciones.len(), args.rds_segundos);
        let mut filas = Vec::new();
        for (mhz, nombre) in &estaciones {
            if !seguir() {
                break;
            }
            let e = dogma::rds::escuchar(fuente.as_mut(), mhz * 1e6, args.rds_segundos, &seguir)?;
            eprintln!(
                "  {mhz:>6.1}  señal {:>5.1} dB  {}",
                e.senal_db,
                match &e.lectura {
                    None => "sin señal".to_string(),
                    Some(l) if !l.hay_algo() => "sin RDS legible".to_string(),
                    Some(l) => format!("{:.0} % de bloques  {}", l.calidad(), dogma::rds::descripcion(l, *mhz)),
                }
            );
            filas.push((e, nombre.clone()));
        }
        let texto = dogma::rds::tabla(&filas, args.rds_segundos, &cuando);
        print!("{texto}");
        if seguir() {
            let mensajes: Vec<Mensaje> = filas
                .iter()
                .filter_map(|(e, _)| {
                    let l = e.lectura.as_ref()?;
                    Some(Mensaje {
                        identificador: format!("PI {:04X}", l.pi?),
                        descripcion: dogma::rds::descripcion(l, e.hz / 1e6),
                        frecuencia_hz: Some(e.hz),
                        potencia_db: Some(e.senal_db),
                    })
                })
                .collect();
            guardar("rds", &mensajes)?;
            eprintln!("tabla: {}", dogma::directorio::escribir_en(capturas, "ESTACIONES-FM.md", &texto)?.display());
        }
    }
    Ok(())
}

/// ¿Se abre la pantalla? Solo si se compiló con ella, no se pidió lo contrario y hay dónde.
fn hay_pantalla(args: &Args) -> Result<bool> {
    let compilada = cfg!(feature = "pantalla");
    if !compilada && args.capturas.is_some() {
        bail!("--capturas necesita la pantalla y este binario se compiló sin ella. Compila con: cargo build --release --features soapy,pantalla");
    }
    if !compilada || args.sin_pantalla {
        return Ok(false);
    }
    let hay = |v: &str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
    if cfg!(target_os = "macos") || hay("WAYLAND_DISPLAY") || hay("DISPLAY") {
        return Ok(true);
    }
    if args.capturas.is_some() {
        bail!(
            "--capturas necesita una pantalla y no hay WAYLAND_DISPLAY ni DISPLAY. Por ssh en la Pi:\n  \
             WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/$(id -u) ./target/release/dogma --capturas <carpeta>"
        );
    }
    eprintln!("dogma: no hay pantalla disponible (ni WAYLAND_DISPLAY ni DISPLAY); corro sin ella");
    Ok(false)
}

#[cfg(not(feature = "pantalla"))]
fn con_pantalla(_: &Args, _: &Config, _: &Atribuciones, _: &Path, _: Catalogo, _: dogma::ajustes::Panel, _: &Tablero, _: &Arc<AtomicBool>, _: &Arc<Vigia>) -> Result<()> {
    unreachable!("hay_pantalla devuelve false sin la feature")
}

/// El motor en un hilo y la pantalla en el principal. Si el motor falla (sin radio, radio sordo)
/// la pantalla lo muestra y el vigía lo recupera: el deck no se queda con la pantalla cerrada.
#[cfg(feature = "pantalla")]
#[allow(clippy::too_many_arguments)]
fn con_pantalla(args: &Args, cfg: &Config, atribuciones: &Atribuciones, capturas: &Path, catalogo: Catalogo, panel: dogma::ajustes::Panel, tablero: &Tablero, parar: &Arc<AtomicBool>, vigia: &Arc<Vigia>) -> Result<()> {
    use std::time::Duration;
    let dormir = |total: Duration| {
        let t0 = Instant::now();
        while t0.elapsed() < total && !parar.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let del_motor = catalogo.clone();
    let opciones = dogma::pantalla::Opciones {
        ventana: args.ventana,
        tamano: args.tamano.as_deref().and_then(|t| {
            let (a, h) = t.split_once(['x', 'X'])?;
            Some((a.trim().parse().ok()?, h.trim().parse().ok()?))
        }),
        capturas: args.capturas.clone(),
        capturas_tras: Duration::from_secs_f64(args.capturas_tras.max(0.0)),
        catalogo,
        ajustes: panel,
        agente: cfg.agente.comando.clone(),
        agente_panel: cfg.agente.modo == "panel",
        ejemplo: args.ejemplo,
    };
    std::thread::scope(|s| {
        s.spawn(|| {
            // Con la pantalla ningún fallo es fatal: el vigía espera, sube la escalera y reintenta.
            let r = vigia.vigilar(|| motor(args, cfg, atribuciones, capturas, &del_motor, tablero, parar, vigia));
            if r.is_ok() && !parar.load(Ordering::SeqCst) {
                tablero.fase(Fase::Terminado);
            }
        });
        s.spawn(|| {
            while !parar.load(Ordering::SeqCst) {
                tablero.equipo(dogma::sistema::leer_equipo(capturas));
                dormir(Duration::from_secs(5));
            }
        });
        let r = dogma::pantalla::correr(tablero.clone(), parar.clone(), opciones);
        // Cerrar la ventana cierra todo: el motor termina su salto y suelta radios y sondas.
        parar.store(true, Ordering::SeqCst);
        r
    })
}

/// El ciclo del escáner: barrer los planes, registrar, ceder turnos. Corre hasta completar las
/// vueltas pedidas o hasta que se encienda `parar`.
#[allow(clippy::too_many_arguments)]
fn motor(args: &Args, cfg: &Config, atribuciones: &Atribuciones, capturas: &Path, catalogo: &Catalogo, tablero: &Tablero, parar: &Arc<AtomicBool>, vigia: &Arc<Vigia>) -> Result<()> {
    /// Respiro entre que un programa suelta el SDR y otro lo toma. Es una precaución, no un
    /// remedio comprobado: el cuelgue del 2026-11-29 apareció justo en uno de esos relevos.
    const RESPIRO_SDR: std::time::Duration = std::time::Duration::from_millis(300);
    let (fuente, planes, es_radio) = abrir_fuente(args, cfg)?;
    // El receptor va envuelto: así el vigía sabe cuándo vuelve a entregar muestras.
    let vigilada = |f: Box<dyn FuenteIq>| -> Box<dyn FuenteIq> {
        if es_radio {
            Box::new(Vigilada::nueva(f, vigia.clone()))
        } else {
            f
        }
    };
    let fuente = vigilada(fuente);
    let equipo = fuente.nombre();
    let se_resintoniza = args.reproducir.is_none();
    eprintln!("fuente: {} a {:.3} MS/s", fuente.nombre(), fuente.tasa() / 1e6);
    // Opcional porque durante un turno el SDR se suelta: el decodificador lo necesita entero.
    let mut fuente = Some(fuente);
    let con_turnos = es_radio && !args.sin_turnos;
    if !es_radio && !args.sin_turnos && cfg.turnos.iter().any(|t| t.activo) {
        eprintln!("turnos: no corren con fuente sintética o captura (necesitan el radio)");
    }

    // Compartido con los hilos de las sondas, que escriben en la misma base.
    let mut registro = if args.sin_registro { None } else { Some(Arc::new(Mutex::new(Registro::abrir(&args.base)?))) };

    let con_sondas = !args.sin_sondas && (es_radio || args.sondas);
    let sondas = sondas::lanzar(if con_sondas { &cfg.sondas } else { &[] }, registro.clone(), Ritmo::default());
    tablero.planes(&planes, &equipo, registro.is_some());
    tablero.sondas(cfg, &sondas);

    let escribir_directorio = |registro: &Arc<Mutex<Registro>>| {
        let texto = dogma::directorio::generar(&registro.lock().unwrap_or_else(|e| e.into_inner()), cfg, atribuciones, ahora());
        if let Err(e) = texto.and_then(|t| dogma::directorio::escribir(capturas, &t)) {
            eprintln!("dogma: no se pudo escribir el directorio en {}: {e:#}", capturas.display());
        }
    };
    let mut directorio_viejo = false;
    let mut seguidor = dogma::seguir::Seguidor::default();
    let destino_audio = |cfg: &Config| match &args.audio_wav {
        Some(ruta) => dogma::audio::Destino::Wav(ruta.clone()),
        None => dogma::audio::Destino::Comando(cfg.audio.comando.clone()),
    };
    // Lo que pasó en cada señal seguida: reposo del canal, fila en la base y aviso en pantalla.
    let anotar_estancias = |estancias: &[dogma::seguir::Estancia],
                            plan: &str,
                            cfg: &Config,
                            seguidor: &mut dogma::seguir::Seguidor,
                            registro: &Option<Arc<Mutex<Registro>>>| {
        let mut lineas = Vec::new();
        for e in estancias {
            seguidor.anotar(e, &cfg.seguir, Instant::now());
            if let Some(reg) = registro {
                if let Err(err) = reg.lock().unwrap_or_else(|x| x.into_inner()).escucha(plan, e, sondas.posicion.vigente()) {
                    eprintln!("dogma: no se pudo anotar la estancia en la base: {err:#}");
                }
            }
            println!("      {}", e.linea());
            lineas.push(e.linea());
        }
        tablero.avisos(ahora(), &lineas);
    };

    let mut vuelta = 0u64;
    'vueltas: loop {
        vuelta += 1;
        tablero.vuelta(vuelta);
        let mut cupo = cfg.grabacion.max_por_vuelta;
        for (n_plan, plan) in planes.iter().enumerate() {
            if parar.load(Ordering::SeqCst) {
                break 'vueltas;
            }
            let f = fuente.as_mut().expect("el radio se reabre al terminar cada turno");
            // Umbral y grabación se pueden cambiar en AJUSTES: cada plan arranca con lo vigente.
            let vigente = tablero.vigente(cfg);
            let cfg = &vigente;
            let ctx = Contexto { cfg, atribuciones, capturas, equipo: &equipo };
            // Señal fija pedida desde el menú (o con --fijar): el barrido espera hasta que se suelte.
            if tablero.objetivo().is_some() {
                if se_resintoniza {
                    vigia.actividad("estaba en una señal fija");
                    dogma::fija::seguir(f.as_mut(), cfg, tablero, parar, &destino_audio(cfg))?;
                    if parar.load(Ordering::SeqCst) {
                        break 'vueltas;
                    }
                } else {
                    tablero.fijar(None);
                    let aviso = "no se puede fijar una señal: la fuente es una captura y no se resintoniza".to_string();
                    eprintln!("dogma: {aviso}");
                    tablero.avisos(ahora(), &[aviso]);
                }
            }
            vigia.actividad(format!("barría el plan {}", plan.nombre));
            let t0 = Instant::now();
            let g = geometria(plan, f.tasa());
            let espectro = barrer_con(f.as_mut(), plan, &cfg.deteccion, cfg.bloques(g.n), &mut |hz| tablero.sintonia(n_plan, hz))?;
            let seg = t0.elapsed().as_secs_f64();
            let saltos = g.centros.len();

            let contactos: Vec<_> = detectar(&espectro, &cfg.deteccion)
                .into_iter()
                .filter(|c| c.centro_hz >= plan.inicio_hz() && c.centro_hz <= plan.fin_hz())
                .filter(|c| !cfg.esta_ignorada(c.centro_hz))
                .map(|c| {
                    let clase = clasificar(&plan.modulacion, c.ancho_hz);
                    (c, clase)
                })
                .collect();

            let piso = dogma::dsp::percentil(&espectro.piso_db, 50.0);
            let mut nota = String::new();
            let mut avisos = Vec::new();
            let mut nuevos_en_base = None;
            if let Some(reg) = registro.clone() {
                let grabadora: Option<&mut dyn FuenteIq> = if se_resintoniza { Some(&mut **f) } else { None };
                match tras_barrido(&reg, grabadora, plan, &g, &espectro, &contactos, &ctx, sondas.posicion.vigente(), &mut cupo, ahora(), &parar) {
                    Ok(i) => {
                        nota = format!("  nuevos {}  repetidos {}", i.resumen.nuevos, i.resumen.repetidos);
                        directorio_viejo |= i.novedades;
                        nuevos_en_base = Some(i.resumen.nuevos);
                        avisos = i.avisos;
                    }
                    // Un fallo del radio a media grabación no se puede ignorar: lo siguiente también fallaría.
                    Err(e) if format!("{e:#}").contains("SIN RADIO") => return Err(e),
                    Err(e) => {
                        // Disco lleno o base dañada: se deja de registrar, pero el barrido sigue.
                        eprintln!("dogma: SIN REGISTRO: {e:#}. Libera espacio o revisa {}; sigo barriendo sin guardar.", args.base);
                        registro = None;
                    }
                }
            }
            println!(
                "[{}] {:6} {:>4} saltos en {:>6.2} s ({:>5.1} ms/salto)  piso {:>6.1} dB  contactos {}{}",
                vuelta,
                plan.nombre,
                saltos,
                seg,
                seg * 1000.0 / saltos as f64,
                piso,
                contactos.len(),
                nota
            );
            for (c, clase) in &contactos {
                println!(
                    "      {:>10.4} MHz  {:>7.1} kHz  pico {:>6.1} dB  +{:>4.1} dB  {}",
                    c.centro_hz / 1e6,
                    c.ancho_hz / 1e3,
                    c.pico_db,
                    c.snr_db,
                    clase
                );
            }
            for a in &avisos {
                println!("      {a}");
            }
            tablero.barrido(n_plan, plan.paso_hz(), &espectro, &contactos, seg, nuevos_en_base, ahora());
            tablero.avisos(ahora(), &avisos);
            tablero.sondas(cfg, &sondas);
            if let Some(reg) = &registro {
                tablero.base(&reg.lock().unwrap_or_else(|e| e.into_inner()));
            }
            // Seguir sola: quedarse en los contactos de este plan mientras haya señal.
            if se_resintoniza {
                let excluida = |hz: f64| tablero.excluida(hz);
                for senal in dogma::seguir::candidatos(plan, &contactos, cfg, catalogo, &excluida, &seguidor, Instant::now()) {
                    // Si ya hay una señal pedida (el usuario fijó algo), manda esa.
                    if parar.load(Ordering::SeqCst) || !tablero.seguir_contacto(senal) {
                        break;
                    }
                    let (_, estancias) = dogma::fija::estancias(f.as_mut(), cfg, tablero, parar, &destino_audio(cfg))?;
                    anotar_estancias(&estancias, &plan.nombre, cfg, &mut seguidor, &registro);
                }
            }
        }
        if directorio_viejo {
            if let Some(reg) = &registro {
                escribir_directorio(reg);
                directorio_viejo = false;
            }
        }
        if con_turnos {
            for turno in cfg.turnos_de(vuelta) {
                if parar.load(Ordering::SeqCst) {
                    break 'vueltas;
                }
                // Con una señal pedida no se cede el radio: se atiende al empezar la vuelta siguiente.
                if tablero.objetivo().is_some() {
                    break;
                }
                // Un turno que dejó caído el receptor varias veces seguidas ya no se corre.
                if vigia.suspendido(&turno.nombre) {
                    continue;
                }
                vigia.actividad(format!("le cedía el SDR al turno {}", turno.nombre));
                drop(fuente.take()); // suelta el SDR
                tablero.fase(Fase::Turno(turno.nombre.clone()));
                std::thread::sleep(RESPIRO_SDR);
                let r = dogma::turnos::correr_hasta(turno, &parar)?;
                // Si lo siguiente que pasa es que el receptor no vuelve, esto es lo que queda anotado.
                let como = r.como_salio(&turno.nombre);
                vigia.turno_termino(&turno.nombre, &como);
                let mut nota = String::new();
                if let Some(reg) = registro.clone() {
                    let guardado = reg.lock().unwrap_or_else(|e| e.into_inner()).guardar_emisores(
                        &turno.protocolo,
                        ahora(),
                        &r.mensajes,
                        turno.frecuencia_mhz.map(|m| m * 1e6),
                        sondas.posicion.vigente(),
                    );
                    match guardado {
                        Ok(x) => nota = format!("  nuevos {}  repetidos {}", x.nuevos, x.repetidos),
                        Err(e) => {
                            eprintln!("dogma: SIN REGISTRO: {e:#}. Libera espacio o revisa {}; sigo sin guardar.", args.base);
                            registro = None;
                        }
                    }
                }
                println!(
                    "[{}] turno {:14} {:>5.1} s  líneas {}  mensajes {}  descartadas {}{}",
                    vuelta,
                    turno.nombre,
                    r.segundos,
                    r.lineas,
                    r.mensajes.len(),
                    r.descartadas,
                    nota
                );
                println!("      {como}");
                let mut vistos: Vec<&str> = r.mensajes.iter().map(|m| m.identificador.as_str()).collect();
                vistos.sort();
                vistos.dedup();
                for id in vistos {
                    println!("      {}  {}", turno.protocolo, id);
                }
                let problema = r.problema(turno);
                if let Some(p) = &problema {
                    eprintln!("dogma: TURNO FALLIDO: {p}");
                }
                tablero.turno(&turno.nombre, ahora(), r.mensajes.len(), problema);
                tablero.sondas(cfg, &sondas);
                if let Some(reg) = &registro {
                    tablero.base(&reg.lock().unwrap_or_else(|e| e.into_inner()));
                }
                if parar.load(Ordering::SeqCst) {
                    break 'vueltas;
                }
                std::thread::sleep(RESPIRO_SDR);
                fuente = Some(vigilada(reabrir_radio(cfg)?));
            }
        }
        if sondas.hay() {
            println!("[{}] sondas  {}", vuelta, sondas.resumen());
        }
        if args.vueltas != 0 && vuelta >= args.vueltas {
            break;
        }
    }
    drop(fuente);
    if let Some(reg) = &registro {
        escribir_directorio(reg);
        println!("directorio: {}", capturas.join("DIRECTORIO.md").display());
    }
    if sondas.hay() {
        println!("sondas al cerrar  {}", sondas.detener());
    }
    Ok(())
}

/// Vuelve a tomar el SDR después de un turno. El decodificador puede tardar un momento en soltarlo.
fn reabrir_radio(cfg: &Config) -> Result<Box<dyn FuenteIq>> {
    let mut ultimo = None;
    for _ in 0..8 {
        match abrir_radio(cfg, false, 0.0) {
            Ok(f) => return Ok(f),
            Err(e) => ultimo = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    Err(ultimo.expect("hubo al menos un intento"))
}

fn abrir_fuente(args: &Args, cfg: &Config) -> Result<(Box<dyn FuenteIq>, Vec<Plan>, bool)> {
    if let Some(ruta) = &args.reproducir {
        let Some(centro_mhz) = args.centro_mhz else {
            bail!("--reproducir necesita --centro-mhz <frecuencia central de la captura>");
        };
        let f = ArchivoIq::abrir(ruta, cfg.radio.tasa_hz, centro_mhz * 1e6)?;
        // Una captura cubre un solo salto: se arma un plan a su medida, con los datos del plan
        // elegido (o del primero) para la resolución y la clasificación.
        let base = cfg.elegir(&args.planes)?.into_iter().next().expect("validado: hay planes");
        let g = geometria(&base, cfg.radio.tasa_hz);
        let medio_mhz = g.utiles as f64 * g.bin_hz / 2e6;
        let plan = Plan {
            nombre: format!("captura-{}", base.nombre),
            inicio_mhz: centro_mhz - medio_mhz,
            fin_mhz: centro_mhz + medio_mhz,
            ..base
        };
        return Ok((Box::new(f), vec![plan], false));
    }

    let planes = cfg.elegir(&args.planes)?;

    if let Some(spec) = &args.sintetico {
        let mut emisores = Vec::new();
        for s in spec {
            let p: Vec<&str> = s.split(':').collect();
            let num = |i: usize| -> Result<f64> {
                p.get(i)
                    .and_then(|x| x.parse::<f64>().ok())
                    .ok_or_else(|| anyhow::anyhow!("emisor «{s}» mal escrito: usa MHZ:DB o MHZ:DB:DESVIACION_HZ, p. ej. 98.5:-10"))
            };
            emisores.push(Emisor { hz: num(0)? * 1e6, db: num(1)?, desviacion_hz: if p.len() > 2 { num(2)? } else { 0.0 } });
        }
        return Ok((Box::new(Sintetica::nueva(cfg.radio.tasa_hz, emisores, 0xD06A)), planes, false));
    }

    // La salud del receptor se prueba a media banda del primer plan: en la orilla baja del
    // sintonizador (24 MHz) casi no responde a la ganancia y parecía sordo sin estarlo.
    let prueba_hz = (planes[0].inicio_hz() + planes[0].fin_hz()) / 2.0;
    abrir_radio(cfg, !args.sin_chequeo, prueba_hz).map(|f| (f, planes, true))
}

#[cfg(feature = "soapy")]
fn abrir_radio(cfg: &Config, chequear: bool, prueba_hz: f64) -> Result<Box<dyn FuenteIq>> {
    /// Menos que esto entre ganancia mínima y máxima se considera «no responde».
    const MINIMO_DB: f64 = 3.0;
    let r = &cfg.radio;
    let mut radio = dogma::fuente::Soapy::abrir(&r.args, r.tasa_hz, r.ganancia_db, r.asentamiento_ms)?;
    if chequear {
        let delta = radio.respuesta_a_ganancia(prueba_hz)?;
        if delta < MINIMO_DB {
            bail!(
                "RADIO SORDO: el ruido solo cambia {delta:.1} dB entre la ganancia mínima y la máxima \
                 (un receptor sano sube más de {MINIMO_DB} dB aun sin antena). Lo que entrega no viene del \
                 sintonizador, así que no barro para no registrar basura.\n  \
                 · Desconecta y vuelve a conectar el receptor (de preferencia directo a la Pi, no al hub)\n  \
                 · Comprueba con: rtl_test   (si dice «PLL not locked», sigue mal)\n  \
                 · Para barrer de todos modos: --sin-chequeo"
            );
        }
        eprintln!("receptor: el ruido sube {delta:.1} dB de ganancia mínima a máxima (responde)");
    }
    Ok(Box::new(radio))
}

#[cfg(not(feature = "soapy"))]
fn abrir_radio(_cfg: &Config, _chequear: bool, _prueba_hz: f64) -> Result<Box<dyn FuenteIq>> {
    bail!(
        "este binario se compiló sin radio. Opciones:\n  \
         · en la Pi: cargo build --release --features soapy\n  \
         · sin radio: --sintetico 98.5:-10  o  --reproducir captura.iq --centro-mhz 98.5"
    )
}
