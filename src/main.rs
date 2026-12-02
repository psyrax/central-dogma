use anyhow::{bail, Result};
use clap::Parser;
use dogma::bandas::{Config, Plan};
use dogma::catalogo::{Catalogo, Senal};
use dogma::barrido::{barrer_midiendo, geometria};
use dogma::detector::{clasificar, detectar};
use dogma::fuente::{ArchivoIq, Emisor, FuenteIq, Sintetica};
use dogma::ganancia::{Control, Medida, Modo};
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

    /// Señal sintética en vez del radio: ruido más un emisor por cada MHZ:DB[:DESVIACION_HZ]
    /// (MHZ:DB:rds = una estación de FM inventada con RDS).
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

    /// Memorias propias del sintonizador manual (tecla S del muro). Se crea al guardar la primera.
    #[arg(long, default_value = "~/dogma/memorias.toml")]
    memorias: String,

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
    /// rotar | fijar <MHz> | barrer | audio si|no | aviso <texto> | boletin [id]
    #[arg(long, value_name = "ORDEN", num_args = 1.., allow_hyphen_values = true)]
    ctl: Option<Vec<String>>,

    /// Vuelca a la salida estándar el sonido de la señal fija del dogma que está corriendo, en PCM
    /// crudo S16LE mono a esta tasa (48000, 24000, 16000, 12000 u 8000; sin valor, 48000), hasta
    /// que alguien cierre. La cabecera JSON sale por stderr. Es lo que abre `dogma-remoto escuchar`
    /// por ssh; no graba nada.
    #[arg(long, value_name = "TASA", num_args = 0..=1, default_missing_value = "48000", conflicts_with = "ctl")]
    ctl_audio: Option<u32>,

    /// Vuelca a la salida estándar una escucha grabada (`deck escuchar`, el modo exploración)
    /// demodulada al modo de su plan: PCM crudo S16LE mono a 48000 Hz; la cabecera JSON sale por
    /// stderr. El nombre tiene que ser uno del listado de la carpeta de escuchas. Si el análisis
    /// la marca privada (radio de dos vías), no sale audio: «comunicación privada: solo
    /// metadatos». Es lo que abre `dogma-remoto oir` por ssh; no necesita a dogma corriendo.
    #[arg(long, value_name = "ARCHIVO", conflicts_with_all = ["ctl", "ctl_audio"])]
    ctl_escucha: Option<String>,

    /// Imprime en JSON la página de una exploración del agente (la misma que arma dogma-web en
    /// /exploracion/<id>), con su resumen en texto en «texto». Sin id, la más reciente. Lee la
    /// carpeta del deck, las escuchas y la base (en solo lectura; sin --base, ~/dogma/dogma.db si
    /// no hay dogma.db aquí). Es lo que pide `dogma-remoto exploracion` por ssh; no necesita a
    /// dogma corriendo.
    #[arg(long, value_name = "ID", num_args = 0..=1, default_missing_value = "", conflicts_with_all = ["ctl", "ctl_audio", "ctl_escucha"])]
    ctl_exploracion: Option<String>,

    /// Imprime el estado del dogma que está corriendo, una línea JSON cada vez que cambia o cada
    /// segundo, y atiende órdenes que lleguen por la entrada estándar (una por línea; su respuesta
    /// sale como {"respuesta": …}). Es la conexión de la consola de `dogma-remoto`.
    #[arg(long, conflicts_with_all = ["ctl", "ctl_audio"])]
    ctl_estado: bool,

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

    /// Alerta temprana: se queda escuchando los siete canales de 162.400–162.550 MHz sin barrer,
    /// hasta Ctrl-C (es lo que sirve para no perderse una alerta). Con un valor, solo ese canal en MHz.
    #[arg(long, value_name = "MHZ", num_args = 0..=1, default_missing_value = "0")]
    alerta: Option<f64>,

    /// Con --alerta: termina tras estos segundos de escucha y espera a que acabe la transcripción.
    #[arg(long, value_name = "SEGUNDOS")]
    alerta_segundos: Option<f64>,

    /// Prueba la cadena de alerta completa sin radio y sale: una fuente sintética «transmite» un
    /// encabezado SAME de práctica, el tono de 1050 Hz y, si se da, la voz de ese WAV (16 bits,
    /// mono). Nada sale al aire y nada toca la base real: todo va a una carpeta temporal.
    #[arg(long, value_name = "WAV", num_args = 0..=1, default_missing_value = "")]
    alerta_prueba: Option<String>,

    /// Pasa un WAV ya grabado (16 bits, mono) por los filtros de voz de [alerta] y escribe el
    /// resultado en otro, para comparar de oído el mismo boletín crudo y limpio. No usa el radio.
    #[arg(long, value_names = ["ENTRADA", "SALIDA"], num_args = 2)]
    alerta_limpiar: Option<Vec<String>>,

    /// Aviones: se queda solo en 1090 MHz con el decodificador del turno `adsb`, sin barrer, hasta
    /// Ctrl-C. Guarda lo que cada avión difunde (indicativo, posición, altitud, velocidad, código).
    #[arg(long, conflicts_with = "alerta")]
    adsb: bool,

    /// Con --adsb: termina tras estos segundos de escucha.
    #[arg(long, value_name = "SEGUNDOS", requires = "adsb")]
    adsb_segundos: Option<f64>,

    /// Busca la mejor ganancia de cada plan (la más alta que no recorta ni mete más ruido del
    /// útil), imprime la tabla, la guarda para los planes en "auto" y sale. Con --plan, solo esos.
    #[arg(long)]
    calibrar: bool,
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
    if let Some(tasa) = args.ctl_audio {
        if !dogma::remoto::TASAS.contains(&tasa) {
            bail!("--ctl-audio {tasa}: la tasa es una de {}", dogma::remoto::TASAS.map(|t| t.to_string()).join(", "));
        }
        let mut salida = std::io::stdout().lock();
        return dogma::remoto::volcar_audio(&dogma::control::ruta(), tasa, &mut salida, &mut std::io::stderr());
    }
    if let Some(nombre) = &args.ctl_escucha {
        let cfg = Config::leer(&args.bandas).ok();
        let catalogo = Catalogo::leer(&args.catalogo).unwrap_or_default();
        let dir = dogma::explorar::carpeta_escuchas(&cfg.as_ref().map(|c| c.explorar.clone()).unwrap_or_default());
        let (modo, pcm) = dogma::oir::oir(&dir, nombre, cfg.as_ref(), &catalogo).map_err(|n| anyhow::anyhow!("{}", n.mensaje()))?;
        eprintln!("{}", serde_json::json!({ "formato": "pcm", "tasa": dogma::audio::TASA_AUDIO, "modo": modo.rotulo(), "segundos": pcm.len() as f64 / dogma::audio::TASA_AUDIO as f64 }));
        let crudo: Vec<u8> = pcm.iter().flat_map(|m| m.to_le_bytes()).collect();
        let mut salida = std::io::stdout().lock();
        // Quien escucha puede cerrar antes de que acabe: no es un error.
        let _ = std::io::Write::write_all(&mut salida, &crudo).and_then(|_| std::io::Write::flush(&mut salida));
        return Ok(());
    }
    if let Some(id) = &args.ctl_exploracion {
        use dogma::explorar::{carpeta_deck, carpeta_escuchas, pagina};
        let cfg = Config::leer(&args.bandas).ok();
        let deck = carpeta_deck();
        let escuchas = carpeta_escuchas(&cfg.as_ref().map(|c| c.explorar.clone()).unwrap_or_default());
        let mut base = PathBuf::from(&args.base);
        if !base.exists() && args.base == "dogma.db" {
            if let Some(casa) = std::env::var_os("HOME") {
                base = PathBuf::from(casa).join("dogma/dogma.db");
            }
        }
        let id = if id.is_empty() { pagina::ids(&deck).into_iter().next().unwrap_or_default() } else { id.clone() };
        let fuentes = pagina::Fuentes { deck: &deck, escuchas: &escuchas, base: Some(&base), config: cfg.as_ref() };
        let respuesta = match pagina::armar(&fuentes, &id, dogma::registro::ahora()) {
            Some(mut v) => {
                v["texto"] = serde_json::json!(pagina::texto(&v));
                v["ok"] = serde_json::json!(true);
                v
            }
            None if id.is_empty() => serde_json::json!({ "ok": false, "error": "todavía no hay exploraciones en la carpeta del deck (deck explorar)" }),
            None => serde_json::json!({ "ok": false, "error": "esa exploración no existe (los nombres son fechas: AAAAMMDD-HHMMSS)" }),
        };
        println!("{respuesta}");
        return Ok(());
    }
    if args.ctl_estado {
        let salida: Arc<Mutex<dyn std::io::Write + Send>> = Arc::new(Mutex::new(std::io::stdout()));
        return dogma::remoto::sesion_estado(&dogma::control::ruta(), std::io::BufReader::new(std::io::stdin()), salida);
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
    // El turno de aviones corre el mejor decodificador que haya instalado. Se decide aquí y no en
    // bandas.toml porque el equipo puede tener una copia vieja de ese archivo.
    let notas_adsb = dogma::adsb::resolver_turnos(&mut cfg, &std::env::var_os("PATH").unwrap_or_default());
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
    // Qué se barre: lo guardado, sin los planes o turnos que ya no existan en bandas.toml. Una
    // selección que dejaría todo apagado no se acepta: se barre todo.
    let oferta = dogma::seleccion::Oferta::de(&cfg);
    let (seleccion, avisos) = oferta.normalizar(&vigentes.seleccion);
    avisos.iter().for_each(|a| eprintln!("dogma: {a}"));
    vigentes.seleccion = if oferta.vacia(&seleccion) {
        eprintln!("dogma: la selección de bandas guardada en {} no deja nada que barrer: se barre todo. Corrígela en AJUSTES (tecla C)", args.ajustes.display());
        Default::default()
    } else {
        seleccion
    };
    let seleccion = vigentes.seleccion.clone();
    let panel = dogma::ajustes::Panel::nuevo(args.ajustes.clone(), guardados, base, vigentes, cfg.audio.comando.clone()).con_oferta(oferta);

    if args.listar {
        for p in &cfg.planes {
            let g = geometria(p, cfg.radio.tasa_hz);
            println!(
                "{:8} {:>9.3}–{:<9.3} MHz  bin {:>6.2} kHz  {:>4} saltos  prioridad {}{}{}  ganancia {}  {}",
                p.nombre,
                p.inicio_mhz,
                p.fin_mhz,
                g.bin_hz / 1e3,
                g.centros.len(),
                p.prioridad,
                if p.fondo { " (fondo)" } else { "" },
                if p.seguir { " (seguir)" } else { "" },
                ganancia_pedida(&cfg, p),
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
        let a = &cfg.alerta;
        println!(
            "turno {:14} {:>5.0} s {}{}  [same]  receptor propio; whisper {} ({})",
            "alerta",
            a.segundos,
            a.cada_texto(),
            if a.activo { "" } else { " (inactivo)" },
            a.whisper,
            a.modelo.rsplit('/').next().unwrap_or("")
        );
        for s in &cfg.sondas {
            println!("sonda {:14} {}  [{}]  {}", s.nombre, if s.activo { "siempre" } else { "(inactiva)" }, s.protocolo, s.comando);
        }
        return Ok(());
    }

    if args.adsb || !args.sin_turnos {
        notas_adsb.iter().for_each(|n| eprintln!("{n}"));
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
    tablero.seleccionar(&seleccion);
    // Las memorias del sintonizador para el control (`memoria …`), las mismas que lee el muro.
    tablero.memorias_de(dogma::sintonizador::Fuentes {
        propias: dogma::bandas::expandir(&args.memorias),
        base: (!args.sin_registro).then(|| PathBuf::from(&args.base)),
        cfg: cfg.clone(),
    });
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
    if args.calibrar {
        return calibrar(&args, &cfg, &parar);
    }
    if args.alerta_prueba.is_some() {
        return alerta_prueba(&args, &cfg, &tablero, &parar);
    }
    if let Some([entrada, salida]) = args.alerta_limpiar.as_deref() {
        return alerta_limpiar(&cfg, Path::new(entrada), Path::new(salida));
    }
    // El control (por donde el agente opera el muro). Sin él todo lo demás sigue igual.
    let _control = if args.capturas.is_some() {
        None
    } else {
        // Si otro `dogma` todavía está cerrando (puede tardar: espera a su turno o a su transcripción),
        // su socket sigue atendiendo y al salir lo borra. Por eso no se abre una sola vez: se reintenta
        // un rato en segundo plano, y este proceso se queda con el control en cuanto el otro termina
        // (visto en la Pi el 2026-11-29: el nuevo quedaba sin control para siempre).
        let puesto: Arc<Mutex<Option<dogma::control::Servidor>>> = Arc::new(Mutex::new(None));
        match dogma::control::servir(tablero.clone(), catalogo.clone(), dogma::control::ruta()) {
            Ok(s) => *puesto.lock().unwrap_or_else(|e| e.into_inner()) = Some(s),
            Err(e) => {
                eprintln!("dogma: SIN CONTROL por ahora: {e:#}. Reintento cada 3 s durante 3 min");
                let (puesto, tablero, catalogo, parar) = (puesto.clone(), tablero.clone(), catalogo.clone(), parar.clone());
                std::thread::spawn(move || {
                    for _ in 0..60 {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                        if parar.load(Ordering::SeqCst) {
                            return;
                        }
                        if let Ok(s) = dogma::control::servir(tablero.clone(), catalogo.clone(), dogma::control::ruta()) {
                            eprintln!("dogma: control abierto en {}", s.ruta().display());
                            *puesto.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
                            return;
                        }
                    }
                    eprintln!("dogma: SIN CONTROL: el otro dogma sigue atendiendo; este corre sin control");
                });
            }
        }
        Some(puesto)
    };
    if args.adsb {
        // Sin pantalla y sin abrir el receptor: el decodificador lo toma entero. El control sí atiende.
        return adsb_continuo(&args, &cfg, &tablero, &parar);
    }
    if args.alerta.is_some() {
        // Sin pantalla: la del muro para esto (ALERTAS) todavía no existe. El control sí atiende.
        let vigia = vigia_de(&args, &cfg, &tablero, &parar, true)?;
        let escuchar = || alerta_continua(&args, &cfg, &capturas, &tablero, &parar, &vigia);
        return if args.alerta_segundos.is_none() && vigia.estado().aplica { vigia.vigilar(escuchar) } else { escuchar() };
    }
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

/// Pasa a la base el RDS de las estaciones que se dejaron de escuchar (lo deja `fija` en el
/// tablero). Si la base falla, se avisa y se sigue: el RDS es un extra.
fn guardar_rds(tablero: &Tablero, registro: Option<&Arc<Mutex<Registro>>>) {
    let pendientes = tablero.rds_tomar();
    let Some(reg) = registro else { return };
    let mut reg = reg.lock().unwrap_or_else(|e| e.into_inner());
    for r in pendientes {
        match reg.guardar_rds(r.ultima.max(r.desde), r.hz, &r.lectura, "vivo") {
            Ok(true) => println!("rds: {:.1} MHz guardado en la base ({})", r.hz / 1e6, r.lectura.ps.as_deref().unwrap_or("sin nombre")),
            Ok(false) => {}
            Err(e) => eprintln!("dogma: no se pudo guardar el RDS de {:.1} MHz en la base: {e:#}", r.hz / 1e6),
        }
    }
    tablero.base(&reg);
}

/// `--tv` y `--rds`: recorre canales o estaciones una vez, imprime su tabla, la deja en la carpeta
/// de capturas y registra lo que llegó. No barre ni abre la pantalla.
fn tablas(args: &Args, cfg: &Config, capturas: &Path, catalogo: &Catalogo, parar: &Arc<AtomicBool>) -> Result<()> {
    use dogma::turnos::Mensaje;
    let (mut fuente, _, _) = abrir_fuente(args, cfg)?;
    let mut registro = if args.sin_registro { None } else { Some(Registro::abrir(&args.base)?) };
    // La ganancia del plan que cubre lo que se va a medir (o del más cercano).
    let mut control = Control::nuevo(cfg);
    control.reabierto(fuente.as_ref());
    let sin_muro = Tablero::nuevo(cfg);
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
        // Los canales van de 470 a 608 MHz: toda la tabla con la ganancia del plan de UHF vecino.
        ganancia_en(&mut control, fuente.as_mut(), 539e6, None, &sin_muro)?;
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
            ganancia_en(&mut control, fuente.as_mut(), mhz * 1e6, None, &sin_muro)?;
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
            // Y el último RDS de cada estación, para mostrar su nombre y su texto en contactos.
            if let Some(r) = registro.as_mut() {
                for (e, _) in &filas {
                    if let Some(l) = &e.lectura {
                        r.guardar_rds(ahora(), e.hz, l, "tabla")?;
                    }
                }
            }
            eprintln!("tabla: {}", dogma::directorio::escribir_en(capturas, "ESTACIONES-FM.md", &texto)?.display());
        }
    }
    Ok(())
}

/// La configuración de alerta con el canal pedido en `--alerta <MHz>` (0 = el más fuerte).
fn alerta_con_canal(cfg: &Config, pedido: f64) -> Result<dogma::bandas::Alerta> {
    let mut alerta = cfg.alerta.clone();
    if pedido != 0.0 {
        let Some(canal) = dogma::bandas::Alerta::canal(pedido) else {
            bail!("--alerta {pedido}: no es uno de los siete canales ({}). Sin valor se escuchan los siete", dogma::bandas::CANALES_ALERTA_MHZ.map(|c| format!("{c:.3}")).join(", "));
        };
        alerta.canal_mhz = Some(canal);
    }
    Ok(alerta)
}

/// Escucha los canales de alerta e imprime lo que va pasando: los siete niveles cada cinco
/// segundos y, enseguida, cada vez que una portadora aparece o se va.
fn escuchar_alerta(oyente: &mut dogma::alerta::Oyente, fuente: &mut dyn FuenteIq, limite: Option<f64>, umbral_db: f32, parar: &AtomicBool) -> Result<dogma::alerta::Resumen> {
    use dogma::alerta::Resumen;
    use dogma::bandas::CANALES_ALERTA_MHZ;
    let (mut impreso, mut antes) = (f64::MIN, None);
    let resumen = oyente.escuchar(fuente, limite, true, parar, &|| None, &mut |l| {
        if l.abierto == antes && l.segundos - impreso < 5.0 {
            return;
        }
        let estado = match l.abierto {
            Some(c) => format!("PORTADORA en {:.3} MHz ({:+.1} dB)", CANALES_ALERTA_MHZ[c], l.niveles[c]),
            None => "sin señal".to_string(),
        };
        println!("{:>7.1} s  {}  → {estado}", l.segundos, Resumen::niveles(&l.niveles));
        (impreso, antes) = (l.segundos, l.abierto);
    })?;
    let (mhz, db) = resumen.mas_fuerte();
    if resumen.boletines.is_empty() && db < umbral_db {
        println!(
            "alerta: sin señal. En {:.0} s ninguno de los siete canales rebasó +{umbral_db:.0} dB sobre el piso (el más alto: {mhz:.3} MHz con {db:+.1} dB). No se guardó ni se transcribió nada.",
            resumen.segundos
        );
    } else {
        println!("alerta: {:.0} s de escucha, {} boletines; el canal más fuerte fue {mhz:.3} MHz con {db:+.1} dB", resumen.segundos, resumen.boletines.len());
    }
    Ok(resumen)
}

/// Lo que quedó en la base de los boletines de esta escucha, ya con su transcripción.
fn imprimir_boletines(registro: &Arc<Mutex<Registro>>, resumen: &dogma::alerta::Resumen, capturas: &Path) {
    let filas = registro.lock().unwrap_or_else(|e| e.into_inner()).boletines(50).unwrap_or_default();
    for b in resumen.boletines.iter().filter_map(|b| filas.iter().find(|f| Some(f.id) == b.id)) {
        println!("boletín {}  {:.3} MHz  {:.1} s  estado: {}", b.id, b.boletin.frecuencia_hz / 1e6, b.boletin.segundos, b.boletin.estado);
        println!(
            "    mensaje completo: {} · cierre: {} · audio {}",
            b.cierre.completo.as_deref().unwrap_or("?"),
            b.cierre.cierre.as_deref().unwrap_or("?"),
            match b.cierre.limpio {
                Some(true) => "limpio (filtros de voz)",
                Some(false) => "crudo",
                None => "no guardado",
            }
        );
        if let Some(s) = &b.boletin.same {
            println!("    {}", s.linea());
        }
        if let Some(t) = &b.boletin.tono {
            println!("    tono de atención de {t} Hz durante {:.1} s", b.boletin.tono_s);
        }
        if let Some(w) = &b.boletin.wav {
            println!("    audio: {}", capturas.join(w).display());
        }
        match (&b.texto, &b.boletin.nota) {
            (Some(t), _) => println!("    texto (transcripción automática, puede equivocarse): «{t}»"),
            (None, Some(n)) => println!("    sin texto: {n}"),
            _ => {}
        }
    }
}

/// `--alerta`: escucha continua de los canales de alerta temprana, sin barrer.
fn alerta_continua(args: &Args, cfg: &Config, capturas: &Path, tablero: &Tablero, parar: &Arc<AtomicBool>, vigia: &Arc<Vigia>) -> Result<()> {
    let alerta = alerta_con_canal(cfg, args.alerta.unwrap_or(0.0))?;
    if args.alerta_segundos.is_some_and(|s| !(s > 0.0)) {
        bail!("--alerta-segundos debe ser mayor que 0");
    }
    let (fuente, _, es_radio) = abrir_fuente(args, cfg)?;
    let mut fuente: Box<dyn FuenteIq> = if es_radio { Box::new(Vigilada::nueva(fuente, vigia.clone())) } else { fuente };
    let registro = if args.sin_registro { None } else { Some(Arc::new(Mutex::new(Registro::abrir(&args.base)?))) };
    tablero.planes(&[], &fuente.nombre(), registro.is_some());
    // Los siete canales con la ganancia de su plan.
    let mut control = Control::nuevo(cfg);
    control.reabierto(fuente.as_ref());
    ganancia_en(&mut control, fuente.as_mut(), dogma::bandas::CANALES_ALERTA_MHZ[3] * 1e6, registro.as_ref(), tablero)?;
    tablero.fase(Fase::Turno("alerta".into()));
    vigia.actividad("escuchaba los canales de alerta temprana");
    eprintln!(
        "alerta: {} con {} · umbral +{:.0} dB sobre el piso · {}. Ctrl-C para terminar",
        match alerta.canal_mhz {
            Some(m) => format!("solo {m:.3} MHz"),
            None => "los siete canales, 162.400–162.550 MHz".to_string(),
        },
        fuente.nombre(),
        alerta.umbral_db,
        if registro.is_some() { "con registro" } else { "sin registro: no se guarda audio ni se transcribe" }
    );
    let mut oyente = dogma::alerta::Oyente::nuevo(&alerta, capturas, registro.clone(), tablero.clone());
    let resumen = escuchar_alerta(&mut oyente, fuente.as_mut(), args.alerta_segundos, alerta.umbral_db, parar)?;
    drop(fuente);
    // Con duración pedida alguien espera el resultado: se aguarda a whisper. Con Ctrl-C no: lo
    // que falte queda pendiente y se retoma la próxima vez.
    if let (Some(reg), Some(_)) = (&registro, args.alerta_segundos) {
        if !resumen.boletines.is_empty() && !parar.load(Ordering::SeqCst) {
            eprintln!("alerta: esperando la transcripción (tope de {:.0} s por boletín)…", alerta.tope_s);
            oyente.cola().esperar_vacia(std::time::Duration::from_secs_f64((alerta.tope_s + 10.0) * resumen.boletines.len() as f64), parar);
        }
        imprimir_boletines(reg, &resumen, capturas);
    }
    Ok(())
}

/// Reloj para las tramas de los aviones: la hora del sistema al arrancar más el tiempo que ha
/// pasado desde entonces. Así un ajuste de hora a media escucha (NTP) no junta como pareja dos
/// tramas que no lo son.
fn reloj_de_tramas() -> impl Fn() -> f64 {
    let base = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let inicio = Instant::now();
    move || base + inicio.elapsed().as_secs_f64()
}

/// Manda a la base lo que el rastreador juntó y pone al día el tablero. Con `con_emisores` deja
/// además la fila de cada avión en `emisores` (en un turno eso ya lo hizo el propio turno).
/// Si la base falla se avisa una vez y se sigue sin guardar, como en el resto de dogma.
fn volcar_aviones(rastreador: &mut dogma::adsb::Rastreador, registro: &mut Option<Arc<Mutex<Registro>>>, tablero: &Tablero, base: &str, con_emisores: bool) -> Option<dogma::registro::ResumenAviones> {
    let lote = rastreador.volcar();
    let mut resumen = None;
    if let Some(reg) = registro.clone() {
        let mut reg = reg.lock().unwrap_or_else(|e| e.into_inner());
        let mut guardado = reg.guardar_aeronaves(ahora(), &lote);
        if con_emisores && guardado.is_ok() {
            let mensajes: Vec<dogma::turnos::Mensaje> = lote
                .iter()
                .map(|c| dogma::turnos::Mensaje {
                    identificador: format!("{:06X}", c.icao),
                    descripcion: descripcion_avion("Modo S", c.indicativo.as_deref()),
                    frecuencia_hz: Some(1090e6),
                    potencia_db: None,
                })
                .collect();
            if let Err(e) = reg.guardar_emisores("adsb", ahora(), &mensajes, Some(1090e6), None) {
                guardado = Err(e);
            }
        }
        match guardado {
            Ok(r) => {
                resumen = Some(r);
                tablero.base(&reg);
            }
            Err(e) => {
                eprintln!("dogma: SIN REGISTRO: {e:#}. Libera espacio o revisa {base}; sigo sin guardar.");
                drop(reg);
                *registro = None;
            }
        }
    }
    tablero.aviones(rastreador.recientes(dogma::tablero::MAX_AVIONES), rastreador.vistos(), rastreador.cuentas(), ahora());
    resumen
}

/// Descripción de un avión en `emisores`: el formato y, si se le oyó, el indicativo (ya validado).
fn descripcion_avion(formato: &str, indicativo: Option<&str>) -> String {
    match indicativo {
        Some(i) => format!("{formato} · {i}"),
        None => formato.to_string(),
    }
}

/// `--adsb`: solo aviones. El decodificador del turno `adsb` se queda con el receptor hasta
/// Ctrl-C (o `--adsb-segundos`); no se barre nada. Cada pocos segundos se guarda lo oído.
fn adsb_continuo(args: &Args, cfg: &Config, tablero: &Tablero, parar: &Arc<AtomicBool>) -> Result<()> {
    use dogma::adsb::{Novedad as Nueva, Rastreador};
    use dogma::bandas::{Formato, Turno};
    use dogma::turnos::{Escucha, Fin};
    /// Cada cuánto se manda a la base lo oído.
    const VOLCADO: std::time::Duration = std::time::Duration::from_secs(5);
    /// Veces seguidas que el decodificador puede cerrarse solo, recién lanzado, antes de rendirse.
    const MAX_FALLOS: u32 = 3;
    if args.adsb_segundos.is_some_and(|s| !(s > 0.0)) {
        bail!("--adsb-segundos debe ser mayor que 0");
    }
    // El turno de bandas.toml, esté activo o no (aquí se pidió a propósito); sin él, el de fábrica.
    let turno = cfg.turnos.iter().find(|t| t.formato == Formato::Adsb).cloned().unwrap_or_else(|| Turno {
        nombre: "adsb".into(),
        titulo: "Aviones ADS-B 1090".into(),
        protocolo: "adsb".into(),
        formato: Formato::Adsb,
        comando: dogma::adsb::mejor_comando("rtl_adsb", &std::env::var_os("PATH").unwrap_or_default()).0,
        segundos: 20.0,
        cada: 1,
        frecuencia_mhz: Some(1090.0),
        activo: true,
    });
    let decodificador = dogma::adsb::decodificador_de(&turno.comando);
    let mut registro = if args.sin_registro { None } else { Some(Arc::new(Mutex::new(Registro::abrir(&args.base)?))) };
    // El GPS (si está) da la distancia a cada avión; las demás sondas corren como siempre.
    let sondas = sondas::lanzar(if args.sin_sondas { &[] } else { &cfg.sondas }, registro.clone(), Ritmo::default());
    tablero.planes(&[], &format!("{decodificador} en 1090 MHz"), registro.is_some());
    tablero.sondas(cfg, &sondas);
    tablero.fase(Fase::Turno(turno.nombre.clone()));
    eprintln!(
        "adsb: escucha continua en 1090 MHz con «{}» · {}. Ctrl-C para terminar",
        turno.comando,
        if registro.is_some() { "con registro" } else { "sin registro: no se guarda nada" }
    );
    let reloj = reloj_de_tramas();
    let mut rastreador = Rastreador::nuevo();
    let inicio = Instant::now();
    let mut fallos = 0;
    let mut salida = Ok(());
    while !parar.load(Ordering::SeqCst) {
        let resta = args.adsb_segundos.map(|s| s - inicio.elapsed().as_secs_f64());
        if resta.is_some_and(|r| r <= 0.0) {
            break;
        }
        tablero.aviones_escucha(true, true, ahora());
        let mut ultimo = Instant::now();
        let r = dogma::turnos::correr_escuchando(
            &turno,
            parar,
            Escucha {
                segundos: resta,
                acumular: false,
                oyente: &mut |linea| {
                    if let Some((icao, novedad)) = linea.and_then(|l| rastreador.linea(l, reloj())) {
                        let que = match novedad {
                            Nueva::AvionNuevo => format!("avión nuevo ({})", dogma::adsb::pais(icao).unwrap_or("país sin dato")),
                            Nueva::Indicativo(i) => format!("indicativo {i}"),
                            Nueva::PrimeraPosicion(lat, lon) => format!("posición {lat:.4}, {lon:.4}"),
                        };
                        println!("{}  {icao:06X}  {que}", dogma::captura::iso(ahora()));
                    }
                    if ultimo.elapsed() >= VOLCADO {
                        ultimo = Instant::now();
                        rastreador.deck(sondas.posicion.vigente());
                        volcar_aviones(&mut rastreador, &mut registro, tablero, &args.base, true);
                        tablero.sondas(cfg, &sondas);
                    }
                },
            },
        );
        volcar_aviones(&mut rastreador, &mut registro, tablero, &args.base, true);
        tablero.aviones_escucha(false, true, ahora());
        let r = r?;
        match r.fin {
            // Se cumplió el tiempo pedido o llegó Ctrl-C.
            Fin::TiempoCumplido => break,
            Fin::Salio(0) => {
                eprintln!("adsb: el decodificador terminó solo a los {:.1} s; no se relanza", r.segundos);
                break;
            }
            Fin::Salio(codigo) => {
                let problema = r.problema(&turno).unwrap_or_default();
                // Si corrió un buen rato fue un tropiezo (el receptor se soltó): se relanza. Si
                // muere recién lanzado varias veces seguidas, relanzarlo no lo va a arreglar.
                fallos = if r.segundos < 10.0 { fallos + 1 } else { 1 };
                if codigo == 127 || fallos >= MAX_FALLOS {
                    salida = Err(anyhow::anyhow!("{problema}\n    Revisa que el receptor esté conectado y libre (¿hay otro dogma corriendo?) y vuelve a lanzar dogma --adsb"));
                    break;
                }
                eprintln!("dogma: ADSB CAÍDO: {problema}\n    Se relanza en 3 s (intento {fallos} de {MAX_FALLOS}).");
                let espera = Instant::now();
                while espera.elapsed().as_secs() < 3 && !parar.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }
    tablero.fase(Fase::Terminado);
    println!("adsb: {:.0} s de escucha · {} aviones en memoria · {}", inicio.elapsed().as_secs_f64(), rastreador.vistos(), rastreador.cuentas().texto());
    for a in rastreador.recientes(dogma::tablero::MAX_AVIONES) {
        println!("{}", linea_avion(&a));
    }
    if sondas.hay() {
        println!("sondas al cerrar  {}", sondas.detener());
    }
    salida
}

/// Un avión en una línea, para la terminal.
fn linea_avion(a: &dogma::tablero::AvionVisto) -> String {
    let o = |t: Option<String>| t.unwrap_or_else(|| "—".into());
    format!(
        "      {}  {:<8}  {:<22}  alt {:>6} ft  vel {:>4} kt  rumbo {:>4}  código {}  pos {}{}  tramas {}",
        a.icao,
        a.indicativo.as_deref().unwrap_or("—"),
        a.pais.as_deref().unwrap_or("país sin dato"),
        o(a.altitud_ft.map(|v| v.to_string())),
        o(a.velocidad_kt.map(|v| format!("{v:.0}"))),
        o(a.rumbo.map(|v| format!("{v:.0}°"))),
        a.codigo.as_deref().unwrap_or("—"),
        o(a.posicion.map(|(lat, lon)| format!("{lat:.4}, {lon:.4}"))),
        a.distancia_km.zip(a.marcacion).map(|(d, m)| format!(" (a {d:.0} km, al {m:.0}°)")).unwrap_or_default(),
        a.mensajes
    )
}

/// Día del año (1–366) y hora UTC de un instante, para armar un encabezado SAME.
fn emision_same(ts: i64) -> String {
    let iso = dogma::captura::iso(ts);
    let n = |a: usize, b: usize| iso[a..b].parse::<i64>().unwrap_or(1);
    let (ano, mes, dia) = (n(0, 4), n(5, 7), n(8, 10));
    let bisiesto = ano % 4 == 0 && (ano % 100 != 0 || ano % 400 == 0);
    let antes: i64 = [31, if bisiesto { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].iter().take((mes - 1) as usize).sum();
    format!("{:03}{}{}", antes + dia, &iso[11..13], &iso[14..16])
}

/// `--alerta-limpiar`: los filtros de voz de `[alerta]` sobre un WAV ya grabado. El original no
/// se toca; sirve para oír el mismo boletín crudo y limpio, o para limpiar los de antes.
fn alerta_limpiar(cfg: &Config, entrada: &Path, salida: &Path) -> Result<()> {
    if salida.exists() {
        bail!("{} ya existe y no se sobrescribe: da otro nombre para la salida", salida.display());
    }
    let (tasa, pcm) = dogma::audio::leer_wav_mono(entrada)?;
    let t0 = Instant::now();
    let limpio = dogma::voz::limpiar(&pcm, tasa as f64, &cfg.alerta);
    let tardo = t0.elapsed().as_secs_f64();
    std::fs::write(salida, dogma::audio::wav_a(tasa, &limpio)).map_err(|e| anyhow::anyhow!("no se pudo escribir {} ({e}). Revisa permisos y espacio en disco", salida.display()))?;
    let a = &cfg.alerta;
    println!(
        "{} → {}: {:.1} s de audio limpiados en {:.2} s (deénfasis {:.0} µs, voz {:.0}–{:.0} Hz, ruido −{:.0} dB, pico {:.0} dBFS)",
        entrada.display(),
        salida.display(),
        pcm.len() as f64 / tasa as f64,
        tardo,
        a.deenfasis_us,
        a.voz_min_hz,
        a.voz_max_hz,
        a.reduccion_db,
        a.pico_dbfs
    );
    Ok(())
}

/// `--alerta-prueba`: toda la cadena (medir, demodular, SAME, tono, WAV, whisper) contra una
/// transmisión fabricada aquí mismo. Sirve para comprobar en el equipo real que multimon-ng y
/// whisper responden, sin esperar a que haya una alerta. Usa base y carpeta temporales.
fn alerta_prueba(args: &Args, cfg: &Config, tablero: &Tablero, parar: &Arc<AtomicBool>) -> Result<()> {
    use dogma::alerta::TASA_VOZ;
    let tasa_voz = TASA_VOZ as f64;
    let encabezado = format!("ZCZC-CIV-DMO-000000+0015-{}-DOGMA-", emision_same(ahora()));
    let mut sonido = vec![0.0f32; TASA_VOZ as usize / 2];
    sonido.extend(dogma::same::generar(&encabezado, tasa_voz, 0.5));
    sonido.extend(dogma::same::tono(&[1050.0], 3.0, tasa_voz, 0.5));
    sonido.extend(vec![0.0; TASA_VOZ as usize / 2]);
    let voz = args.alerta_prueba.as_deref().filter(|r| !r.is_empty());
    if let Some(ruta) = voz {
        let (tasa, pcm) = dogma::audio::leer_wav_mono(Path::new(ruta))?;
        if pcm.is_empty() {
            bail!("{ruta} no trae sonido");
        }
        // A la tasa de la prueba, tomando la muestra más cercana (para una prueba basta).
        let n = (pcm.len() as f64 * tasa_voz / tasa as f64) as usize;
        sonido.extend((0..n).map(|i| pcm[((i as f64 * tasa as f64 / tasa_voz) as usize).min(pcm.len() - 1)] as f32 / 32768.0 * 0.9));
        sonido.extend(vec![0.0; TASA_VOZ as usize / 2]);
    }
    sonido.extend(dogma::same::generar("NNNN", tasa_voz, 0.5));
    let dura = sonido.len() as f64 / tasa_voz;

    let dir = std::env::temp_dir().join(format!("dogma-alerta-prueba-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let base = dir.join("prueba.db");
    let registro = Arc::new(Mutex::new(Registro::abrir(&base.to_string_lossy())?));
    let alerta = alerta_con_canal(cfg, 0.0)?;
    println!("PRUEBA de la cadena de alerta: nada de esto se recibió del aire ni toca la base real.");
    println!("se «transmite» en 162.475 MHz: {encabezado} ×3, tono de 1050 Hz 3 s{} y NNNN ×3 ({dura:.0} s)", if voz.is_some() { ", la voz del WAV" } else { "" });
    println!("multimon: {}", if alerta.multimon.trim().is_empty() { "(no se usa)" } else { &alerta.multimon });
    println!("whisper:  {} -m {} -l {}", alerta.whisper, alerta.modelo, alerta.idioma);
    // Portadora 20 dB sobre el ruido total del receptor: una señal buena, no perfecta.
    let mut fuente = dogma::fuente::Modulada::nueva(cfg.radio.tasa_hz, 162.475e6, 20.0, sonido, tasa_voz, 0xA1E47A);
    let mut oyente = dogma::alerta::Oyente::nuevo(&alerta, &dir, Some(registro.clone()), tablero.clone());
    let resumen = escuchar_alerta(&mut oyente, &mut fuente, Some(dura + 3.0), alerta.umbral_db, parar)?;
    if !parar.load(Ordering::SeqCst) {
        oyente.cola().esperar_vacia(std::time::Duration::from_secs_f64(alerta.tope_s + 10.0), parar);
    }
    imprimir_boletines(&registro, &resumen, &dir);
    if let Some(aviso) = tablero.leer(|e| e.alerta.aviso.clone()) {
        println!("aviso: {aviso}");
    }
    let leido = resumen.boletines.iter().any(|b| b.same.as_ref().is_some_and(|s| s.crudo == encabezado) && b.tono.as_deref() == Some("1050"));
    println!("carpeta de la prueba (se puede borrar): {}", dir.display());
    if !leido {
        bail!("la prueba no leyó de vuelta el encabezado y el tono que transmitió: algo falla entre la demodulación y el decodificador");
    }
    println!("PRUEBA: el encabezado SAME y el tono se leyeron de vuelta bien.");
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
        memorias: dogma::sintonizador::Fuentes {
            propias: dogma::bandas::expandir(&args.memorias),
            base: (!args.sin_registro).then(|| PathBuf::from(&args.base)),
            cfg: cfg.clone(),
        },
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
    // El control lee de la base lo que no vive en el tablero (la traza de un avión, el RDS guardado).
    tablero.ruta_base(registro.is_some().then(|| PathBuf::from(&args.base)));

    // La ganancia de cada plan. Vive fuera del motor: si el receptor se cae y el motor vuelve a
    // arrancar, lo calibrado se conserva y solo hay que volver a ponerlo.
    let mut ganancias = GANANCIAS.lock().unwrap_or_else(|e| e.into_inner());
    let control = ganancias.get_or_insert_with(|| Control::nuevo(cfg));
    {
        let f = fuente.as_mut().expect("recién abierta");
        control.reabierto(f.as_ref());
        vigia.actividad("calibraba la ganancia de los planes");
        let nombres: Vec<String> = planes.iter().map(|p| p.nombre.clone()).collect();
        dogma::ganancia::preparar(control, f.as_mut(), &nombres, registro.as_deref(), tablero)?;
    }

    let escribir_directorio = |registro: &Arc<Mutex<Registro>>| {
        let texto = dogma::directorio::generar(&registro.lock().unwrap_or_else(|e| e.into_inner()), cfg, atribuciones, ahora());
        if let Err(e) = texto.and_then(|t| dogma::directorio::escribir(capturas, &t)) {
            eprintln!("dogma: no se pudo escribir el directorio en {}: {e:#}", capturas.display());
        }
    };
    // La escucha de alerta temprana usa el receptor propio (no lo cede), así que también corre
    // con fuente sintética; con una captura no, porque no se resintoniza.
    let mut oyente = (cfg.alerta.activo && !args.sin_turnos && se_resintoniza).then(|| dogma::alerta::Oyente::nuevo(&cfg.alerta, capturas, registro.clone(), tablero.clone()));
    // Lo que se sabe de cada avión vive entre un turno `adsb` y el siguiente.
    let mut rastreador = dogma::adsb::Rastreador::nuevo();
    let reloj = reloj_de_tramas();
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
    // Cuándo fue la última escucha de alerta (para `[alerta] cada_min`).
    let mut ultima_alerta: Option<Instant> = None;
    // Con `--plan` (o una captura) los planes de esta corrida ya vienen elegidos.
    if !args.planes.is_empty() || args.reproducir.is_some() {
        tablero.planes_por_linea();
    }
    // Sin ningún plan que barrer (SOLO AVIONES, SOLO ALERTAS): veces seguidas que un decodificador
    // murió recién lanzado, y si ya se avisó de que no hay nada que pueda correr.
    let mut fallos_rapidos = 0u32;
    let mut ocio_avisado = false;
    'vueltas: loop {
        vuelta += 1;
        tablero.vuelta(vuelta);
        let mut cupo = cfg.grabacion.max_por_vuelta;
        // Qué se barre en esta vuelta (AJUSTES o `--ctl solo …`). Un cambio a media vuelta aplica
        // en la siguiente. Sin ningún plan marcado queda un solo paso vacío, para que las señales
        // fijas y las escuchas pedidas se sigan atendiendo.
        let inicio_vuelta = Instant::now();
        let seleccion = tablero.seleccion_vigente();
        let mut pasos: Vec<Option<(usize, &Plan)>> = planes.iter().enumerate().filter(|(_, p)| seleccion.plan(&p.nombre)).map(Some).collect();
        let sin_planes = pasos.is_empty();
        if sin_planes {
            pasos.push(None);
        }
        let mut corrio_algo = false;
        for paso in pasos {
            if parar.load(Ordering::SeqCst) {
                break 'vueltas;
            }
            let f = fuente.as_mut().expect("el radio se reabre al terminar cada turno");
            // Umbral y grabación se pueden cambiar en AJUSTES: cada plan arranca con lo vigente.
            let vigente = tablero.vigente(cfg);
            let cfg = &vigente;
            let ctx = Contexto { cfg, atribuciones, capturas, equipo: &equipo, ganancia_db: None };
            // Señal fija pedida desde el menú (o con --fijar): el barrido espera hasta que se suelte.
            // Una escucha a pedido (`deck escuchar`) pasa antes: graba y se vuelve a lo que se hacía.
            // La señal fija la suelta un momento para eso; por eso aquí es un ciclo. Lo mismo una
            // escucha de alerta pedida (`alerta ahora`): corre aquí, al terminar el plan en curso.
            atender_escucha(f.as_mut(), cfg, tablero, &equipo, se_resintoniza, parar, vigia)?;
            atender_alerta(oyente.as_mut(), f.as_mut(), control, cfg, tablero, registro.as_ref(), &sondas, vigia, parar, vuelta, sin_planes, args, &mut ultima_alerta)?;
            while tablero.objetivo().is_some() {
                if se_resintoniza {
                    vigia.actividad("estaba en una señal fija");
                    // Cada señal fija se escucha con la ganancia del plan que la cubre.
                    let fijas = dogma::fija::estancias_con(f.as_mut(), cfg, tablero, parar, &destino_audio(cfg), &mut |f, senal| {
                        ganancia_en(control, f, senal.hz(), registro.as_ref(), tablero)
                    });
                    guardar_rds(tablero, registro.as_ref());
                    fijas?;
                    if parar.load(Ordering::SeqCst) {
                        break 'vueltas;
                    }
                    atender_escucha(f.as_mut(), cfg, tablero, &equipo, se_resintoniza, parar, vigia)?;
                    atender_alerta(oyente.as_mut(), f.as_mut(), control, cfg, tablero, registro.as_ref(), &sondas, vigia, parar, vuelta, sin_planes, args, &mut ultima_alerta)?;
                } else {
                    tablero.fijar(None);
                    let aviso = "no se puede fijar una señal: la fuente es una captura y no se resintoniza".to_string();
                    eprintln!("dogma: {aviso}");
                    tablero.avisos(ahora(), &[aviso]);
                }
            }
            let Some((n_plan, plan)) = paso else { continue };
            vigia.actividad(format!("barría el plan {}", plan.nombre));
            // La ganancia del plan se pone aquí y no se toca hasta que termine su barrido.
            control.aplicar(f.as_mut(), &plan.nombre)?;
            let ctx = Contexto { ganancia_db: control.db_de(&plan.nombre), ..ctx };
            let t0 = Instant::now();
            let g = geometria(plan, f.tasa());
            let (espectro, recorte) = barrer_midiendo(f.as_mut(), plan, &cfg.deteccion, cfg.bloques(g.n), &mut |hz| tablero.sintonia(n_plan, hz))?;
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
            // Con ganancia por plan, el renglón dice con cuál se barrió y cuánto recortó.
            if let Some(db) = control.db_de(&plan.nombre).filter(|_| control.activo()) {
                nota += &format!("  ganancia {db:.1} dB  recorte {:.2} %", recorte.fraccion() * 100.0);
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
            // Vigilancia de la ganancia: lo que se decida aquí se aplica en el siguiente barrido
            // de este plan. El piso de este barrido ya quedó en la historia con la ganancia vieja.
            match control.tras_barrido(&plan.nombre, &Medida { piso_db: piso as f64, recorte }) {
                Some(cambio) => dogma::ganancia::anotar(&cambio, control, registro.as_deref(), tablero),
                None => tablero.publicar_ganancia(control, None),
            }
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
                    let fijas = dogma::fija::estancias_con(f.as_mut(), cfg, tablero, parar, &destino_audio(cfg), &mut |f, senal| {
                        ganancia_en(control, f, senal.hz(), registro.as_ref(), tablero)
                    });
                    guardar_rds(tablero, registro.as_ref());
                    let (_, estancias) = fijas?;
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
            for turno in dogma::seleccion::turnos_que_tocan(cfg, &seleccion, vuelta, sin_planes) {
                if parar.load(Ordering::SeqCst) {
                    break 'vueltas;
                }
                // Con una señal pedida no se cede el radio: se atiende al empezar la vuelta siguiente.
                // Una alerta pedida corre al final de esta vuelta.
                if tablero.objetivo().is_some() || tablero.escucha_pendiente() || tablero.alerta_pedida() {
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
                let es_adsb = turno.formato == dogma::bandas::Formato::Adsb;
                let cuentas_antes = rastreador.cuentas();
                let mut r = if es_adsb {
                    // Las mismas líneas que cuenta el turno pasan, con su hora, al rastreador.
                    rastreador.deck(sondas.posicion.vigente());
                    tablero.aviones_escucha(true, sin_planes, ahora());
                    // «SOLO AVIONES» en marcha continua: tramos más largos (menos relevos del SDR), que
                    // se cortan en cuanto hay otra cosa que atender. En cualquier otro caso, lo de siempre.
                    let continuo = sin_planes && args.vueltas == 0;
                    let segundos = if continuo { turno.segundos.max(TRAMO_CONTINUO_S) } else { turno.segundos };
                    let mut correr = |alto: &AtomicBool| {
                        let escucha = dogma::turnos::Escucha { segundos: Some(segundos), acumular: true, oyente: &mut |linea| drop(linea.and_then(|l| rastreador.linea(l, reloj()))) };
                        dogma::turnos::correr_escuchando(turno, alto, escucha)
                    };
                    let r = if continuo { atento(tablero, parar, &seleccion, |alto| correr(alto)) } else { correr(parar) };
                    tablero.aviones_escucha(false, sin_planes, ahora());
                    r?
                } else {
                    dogma::turnos::correr_hasta(turno, &parar)?
                };
                if es_adsb {
                    // La fila de `emisores` lleva el indicativo, si el avión ya lo dijo.
                    for m in &mut r.mensajes {
                        let indicativo = u32::from_str_radix(&m.identificador, 16).ok().and_then(|icao| rastreador.indicativo(icao));
                        m.descripcion = descripcion_avion(&m.descripcion, indicativo);
                    }
                }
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
                if es_adsb {
                    let guardado = volcar_aviones(&mut rastreador, &mut registro, tablero, &args.base, false);
                    println!(
                        "      aviones: {}{}",
                        rastreador.cuentas().desde(cuentas_antes).texto(),
                        guardado.map(|g| format!(" · en la base: {} nuevos, {} ya conocidos, {} puntos de traza", g.nuevos, g.repetidos, g.puntos)).unwrap_or_default()
                    );
                }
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
                // Un decodificador que muere recién lanzado no se relanza a toda prisa (ver la espera al final).
                corrio_algo = true;
                fallos_rapidos = if problema.is_some() && r.segundos < 5.0 { fallos_rapidos + 1 } else { 0 };
                tablero.turno(&turno.nombre, ahora(), r.mensajes.len(), problema);
                tablero.sondas(cfg, &sondas);
                if let Some(reg) = &registro {
                    tablero.base(&reg.lock().unwrap_or_else(|e| e.into_inner()));
                }
                if parar.load(Ordering::SeqCst) {
                    break 'vueltas;
                }
                std::thread::sleep(RESPIRO_SDR);
                let reabierta = vigilada(reabrir_radio(cfg)?);
                // Vuelve con la ganancia de arranque: el siguiente barrido pone la de su plan.
                control.reabierto(reabierta.as_ref());
                fuente = Some(reabierta);
            }
        }
        // Turno de alerta temprana: unos segundos en los siete canales. Con una señal pedida no se
        // atiende: toca en la siguiente vuelta que le corresponda.
        // Sin planes que barrer la alerta no espera su turno: se escucha en todas las vueltas.
        // Una escucha pedida (`alerta ahora`) que quedó para aquí (se pidió durante el último plan o
        // un decodificador) corre ya, aunque la selección tenga apagada la alerta.
        let pedida = tablero.alerta_pedida();
        let toca_alerta = pedida || seleccion.alerta() && (sin_planes || cfg.alerta.toca_ahora(vuelta, ultima_alerta.map(|t| t.elapsed())));
        if pedida && oyente.is_none() {
            alerta_pedida_imposible(tablero, args);
        }
        if let Some(oyente) = oyente.as_mut().filter(|_| toca_alerta && (pedida || tablero.objetivo().is_none() && !(sin_planes && tablero.escucha_pendiente()))) {
            ultima_alerta = Some(Instant::now());
            corrio_algo = true;
            if parar.load(Ordering::SeqCst) {
                break 'vueltas;
            }
            let f = fuente.as_mut().expect("el radio se reabre al terminar cada turno");
            // «SOLO ALERTAS» (ni planes ni decodificadores): escucha de corrido, sin partir los
            // boletines en tramos; un hilo la corta cuando cambia la selección, se pide una señal
            // fija o una escucha, o se cierra. En cualquier otro caso (y siempre que sea a pedido),
            // los segundos de siempre (también con vueltas contadas: ahí alguien espera a que el
            // programa termine).
            let de_corrido = !pedida && sin_planes && args.vueltas == 0 && turnos_que_corren(con_turnos, cfg, &seleccion, vigia) == 0;
            let pedida_inicio = pedida.then(ahora);
            let r = turno_alerta(oyente, f.as_mut(), control, cfg, tablero, registro.as_ref(), &sondas, vigia, parar, vuelta, de_corrido.then_some(&seleccion), sin_planes);
            if let Some(inicio) = pedida_inicio {
                alerta_pedida_hecha(tablero, inicio, &r);
            }
            r?;
        }
        if sondas.hay() {
            println!("[{}] sondas  {}", vuelta, sondas.resumen());
        }
        if args.vueltas != 0 && vuelta >= args.vueltas {
            break;
        }
        // Sin planes que barrer una vuelta puede durar nada (el turno está suspendido, la fuente
        // no es el radio, el decodificador muere al instante): se espera para no girar en vacío,
        // cada vez más si el decodificador sigue muriendo. La espera se corta si hay algo que atender.
        if sin_planes {
            let minima = ESPERA_SIN_PLANES * (1u32 << fallos_rapidos.min(4));
            if !corrio_algo && !ocio_avisado {
                ocio_avisado = true;
                let aviso = format!(
                    "NADA QUE BARRER: con la selección actual ({}) no hay plan marcado y sus turnos no pueden correr aquí (fuente sin radio, --sin-turnos o turno suspendido). Cámbiala en AJUSTES (tecla C) o con: dogma --ctl solo todo",
                    tablero.resumen_seleccion().unwrap_or_else(|| "todo".into())
                );
                eprintln!("dogma: {aviso}");
                tablero.avisos(ahora(), &[aviso]);
            }
            if !corrio_algo {
                tablero.fase(Fase::Turno("en espera".into()));
            }
            while inicio_vuelta.elapsed() < minima
                && !parar.load(Ordering::SeqCst)
                && tablero.seleccion_vigente() == seleccion
                && tablero.objetivo().is_none()
                && !tablero.escucha_pendiente()
                && !tablero.alerta_pedida()
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        } else {
            (fallos_rapidos, ocio_avisado) = (0, false);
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

/// Lo mínimo que dura una vuelta en la que no se barre ningún plan (se duplica, hasta 16 veces,
/// mientras el decodificador siga muriendo recién lanzado).
const ESPERA_SIN_PLANES: std::time::Duration = std::time::Duration::from_secs(2);

/// Lo menos que dura cada tramo del decodificador de aviones en «SOLO AVIONES» de marcha continua.
const TRAMO_CONTINUO_S: f64 = 60.0;

/// Una escucha de los canales de alerta temprana (el turno de alerta, o una pedida con `alerta
/// ahora`): mide, demodula, registra y encola, e imprime su renglón. Con `de_corrido` escucha sin
/// tope hasta que cambie la selección o haya otra cosa que atender («SOLO ALERTAS»).
#[allow(clippy::too_many_arguments)]
fn turno_alerta(
    oyente: &mut dogma::alerta::Oyente,
    f: &mut dyn FuenteIq,
    control: &mut Control,
    cfg: &Config,
    tablero: &Tablero,
    registro: Option<&Arc<Mutex<Registro>>>,
    sondas: &sondas::Sondas,
    vigia: &Arc<Vigia>,
    parar: &AtomicBool,
    vuelta: u64,
    de_corrido: Option<&dogma::seleccion::Seleccion>,
    sin_planes: bool,
) -> Result<dogma::alerta::Resumen> {
    vigia.actividad("escuchaba los canales de alerta temprana");
    tablero.fase(Fase::Turno("alerta".into()));
    ganancia_en(control, f, dogma::bandas::CANALES_ALERTA_MHZ[3] * 1e6, registro, tablero)?;
    let mut escuchar = |limite: Option<f64>, alto: &AtomicBool| oyente.escuchar(f, limite, sin_planes, alto, &|| sondas.posicion.vigente(), &mut |_| ());
    let r = match de_corrido {
        Some(seleccion) => atento(tablero, parar, seleccion, |alto| escuchar(None, alto))?,
        None => escuchar(Some(cfg.alerta.segundos), parar)?,
    };
    let (mhz, db) = r.mas_fuerte();
    println!(
        "[{}] turno {:14} {:>5.1} s  boletines {}  más fuerte {mhz:.3} MHz {db:+.1} dB{}{}",
        vuelta,
        "alerta",
        r.segundos,
        r.boletines.len(),
        if db < cfg.alerta.umbral_db { "  (sin señal)" } else { "" },
        if r.alargada_s > 0.0 { format!("  (alargada {:.0} s para no cortar la emisión)", r.alargada_s) } else { String::new() }
    );
    println!("      {}", dogma::alerta::Resumen::niveles(&r.maximos));
    tablero.turno("alerta", ahora(), r.boletines.len(), None);
    if let Some(reg) = registro {
        tablero.base(&reg.lock().unwrap_or_else(|e| e.into_inner()));
    }
    Ok(r)
}

/// Si hay una escucha de alerta pedida (`alerta ahora`), la corre ya, con el receptor que tiene
/// el barrido, y reinicia la cuenta de `cada_min`. Sin oyente (captura, `--sin-turnos`, alerta
/// apagada) la suelta diciendo por qué.
#[allow(clippy::too_many_arguments)]
fn atender_alerta(
    oyente: Option<&mut dogma::alerta::Oyente>,
    f: &mut dyn FuenteIq,
    control: &mut Control,
    cfg: &Config,
    tablero: &Tablero,
    registro: Option<&Arc<Mutex<Registro>>>,
    sondas: &sondas::Sondas,
    vigia: &Arc<Vigia>,
    parar: &AtomicBool,
    vuelta: u64,
    sin_planes: bool,
    args: &Args,
    ultima_alerta: &mut Option<Instant>,
) -> Result<()> {
    if !tablero.alerta_pedida() || parar.load(Ordering::SeqCst) {
        return Ok(());
    }
    let Some(oyente) = oyente else {
        alerta_pedida_imposible(tablero, args);
        return Ok(());
    };
    *ultima_alerta = Some(Instant::now());
    let inicio = ahora();
    let r = turno_alerta(oyente, f, control, cfg, tablero, registro, sondas, vigia, parar, vuelta, None, sin_planes);
    alerta_pedida_hecha(tablero, inicio, &r);
    // De vuelta al barrido (o a la señal fija, que vuelve a poner su fase).
    tablero.fase(Fase::Barriendo);
    r.map(drop)
}

/// Anota en el tablero cómo acabó una escucha de alerta pedida (y la da por terminada).
fn alerta_pedida_hecha(tablero: &Tablero, inicio: i64, r: &Result<dogma::alerta::Resumen>) {
    let fin = ahora();
    let hecha = match r {
        Ok(r) => {
            let (mhz, db) = r.mas_fuerte();
            println!("alerta a pedido: {:.0} s, {} boletines", r.segundos, r.boletines.len());
            dogma::tablero::PedidaHecha { inicio_ts: Some(inicio), fin_ts: fin, segundos: r.segundos, boletines: r.boletines.len(), mas_fuerte_mhz: Some(mhz), mas_fuerte_db: Some(db), ..Default::default() }
        }
        Err(e) => dogma::tablero::PedidaHecha { inicio_ts: Some(inicio), fin_ts: fin, error: Some(format!("la escucha falló: {e:#}")), ..Default::default() },
    };
    tablero.alerta_pedida_terminar(hecha);
}

/// Se pidió una escucha de alerta, pero aquí no hay quien la haga: se dice por qué y se suelta.
fn alerta_pedida_imposible(tablero: &Tablero, args: &Args) {
    let porque = if args.reproducir.is_some() {
        "la fuente es una captura y no se resintoniza a los canales de alerta"
    } else if args.sin_turnos {
        "dogma corre con --sin-turnos: sin él, la escucha de alerta sí corre"
    } else {
        "la escucha de alerta está apagada en bandas.toml ([alerta] activo = false)"
    };
    eprintln!("dogma: alerta a pedido: {porque}");
    tablero.avisos(ahora(), &[format!("alerta a pedido: no corrió, {porque}")]);
    tablero.alerta_pedida_terminar(dogma::tablero::PedidaHecha { fin_ts: ahora(), error: Some(porque.to_string()), ..Default::default() });
}

/// Corre `f` con una bandera que se enciende cuando hay algo más que atender: se cierra dogma,
/// cambió la selección de bandas o se pidió una señal fija, una escucha o una alerta. Es para lo que corre de
/// continuo cuando no se barre ningún plan: así un cambio en AJUSTES no espera al final del tramo.
fn atento<R>(tablero: &Tablero, parar: &AtomicBool, seleccion: &dogma::seleccion::Seleccion, f: impl FnOnce(&AtomicBool) -> R) -> R {
    let cortar = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !cortar.load(Ordering::SeqCst) {
                if parar.load(Ordering::SeqCst) || tablero.seleccion_vigente() != *seleccion || tablero.objetivo().is_some() || tablero.escucha_pendiente() || tablero.alerta_pedida() {
                    cortar.store(true, Ordering::SeqCst);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        let r = f(&cortar);
        cortar.store(true, Ordering::SeqCst);
        r
    })
}

/// Cuántos decodificadores de la selección pueden correr ahora (ni apagados ni suspendidos).
fn turnos_que_corren(con_turnos: bool, cfg: &Config, seleccion: &dogma::seleccion::Seleccion, vigia: &Vigia) -> usize {
    if !con_turnos {
        return 0;
    }
    dogma::seleccion::turnos_que_tocan(cfg, seleccion, 0, true).iter().filter(|t| !vigia.suspendido(&t.nombre)).count()
}

/// La ganancia de cada plan en la sesión. Fuera del motor para que sobreviva a sus reinicios.
static GANANCIAS: Mutex<Option<Control>> = Mutex::new(None);

/// Lo que `bandas.toml` pide de ganancia para un plan, para `--listar` y `--calibrar`.
fn ganancia_pedida(cfg: &Config, plan: &Plan) -> String {
    match (plan.ganancia_db, cfg.radio.ganancia_db) {
        (Some(g), _) => g.to_string(),
        (None, Some(g)) => format!("{g} (global)"),
        (None, None) => "del chip (global)".to_string(),
    }
}

/// Pone la ganancia que le toca a una frecuencia suelta (señal fija, alerta, TV, RDS): la del
/// plan que la cubre o, si ninguno, la del más cercano.
fn ganancia_en(control: &mut Control, fuente: &mut dyn FuenteIq, hz: f64, registro: Option<&Arc<Mutex<Registro>>>, tablero: &Tablero) -> Result<()> {
    if !control.activo() {
        return Ok(());
    }
    let Some(nombre) = control.plan_para(hz) else { return Ok(()) };
    dogma::ganancia::preparar(control, fuente, std::slice::from_ref(&nombre), registro.map(|r| r.as_ref()), tablero)?;
    control.aplicar(fuente, &nombre)?;
    Ok(())
}

/// `--calibrar`: busca la ganancia de cada plan, imprime la tabla y sale.
fn calibrar(args: &Args, cfg: &Config, parar: &Arc<AtomicBool>) -> Result<()> {
    let (mut fuente, planes, _) = abrir_fuente(args, cfg)?;
    let mut control = Control::nuevo(cfg);
    control.reabierto(fuente.as_ref());
    if control.inerte() {
        bail!("--calibrar necesita el receptor: {} no tiene ganancia que ajustar", fuente.nombre());
    }
    let mut registro = if args.sin_registro { None } else { Some(Registro::abrir(&args.base)?) };
    let nombres: Vec<String> = planes.iter().map(|p| p.nombre.clone()).collect();
    let (minima, maxima) = (control.escalones()[0], control.escalones()[control.escalones().len() - 1]);
    let propio = control.medir_piso_propio(fuente.as_mut(), &nombres)?;
    println!("calibración de ganancia con {}: {} escalones de {minima:.1} a {maxima:.1} dB", fuente.nombre(), control.escalones().len());
    println!(
        "piso propio del receptor {propio:.1} dB{}. Se busca la ganancia más alta con el piso del plan en {:.1} dB o menos,",
        if cfg.ganancia.piso_propio_db.is_some() { " (de bandas.toml)" } else { " (el más bajo de estos planes con la ganancia mínima)" },
        control.objetivo_db()
    );
    println!("recorte de {:.2} % o menos y picos a {:.0} dB o más del tope del convertidor.", cfg.ganancia.recorte_max * 100.0, dogma::ganancia::MARGEN_PICO_DB);
    println!();
    println!("{:8} {:>16} {:>9} {:>9} {:>11} {:>9} {:>8} {:>7}", "plan", "bandas.toml", "elegida", "piso dB", "sobre el", "recorte", "medidas", "tardó");
    println!("{:8} {:>16} {:>9} {:>9} {:>11} {:>9} {:>8} {:>7}", "", "", "dB", "", "propio dB", "%", "", "s");
    let mut guardadas = 0;
    let mut avisos = Vec::new();
    for plan in &planes {
        if parar.load(Ordering::SeqCst) {
            break;
        }
        let t0 = Instant::now();
        let c = control.buscar(fuente.as_mut(), &plan.nombre)?;
        println!(
            "{:8} {:>16} {:>9.1} {:>9.1} {:>+11.1} {:>9.2} {:>8} {:>7.1}",
            plan.nombre,
            ganancia_pedida(cfg, plan),
            c.db,
            c.piso_db,
            c.piso_db - propio,
            c.recorte * 100.0,
            c.medidas,
            t0.elapsed().as_secs_f64()
        );
        if let Some(a) = &c.aviso {
            avisos.push(format!("{}: {a}", plan.nombre));
        }
        // Solo los planes en «auto» usan lo guardado; para los demás la tabla es una sugerencia.
        if control.plan(&plan.nombre).is_some_and(|p| p.modo == Modo::Auto) {
            if let Some(reg) = registro.as_mut() {
                reg.ganancia_asentar(ahora(), &c, true)?;
                guardadas += 1;
            }
        }
    }
    println!();
    for a in &avisos {
        println!("AVISO  {a}");
    }
    if guardadas > 0 {
        println!("{guardadas} planes en \"auto\" arrancan con su ganancia de esta tabla (guardada en {}).", args.base);
    }
    println!("Para dejar fija una ganancia: ganancia_db = <dB> dentro de su [[plan]]; para que se calibre sola: ganancia_db = \"auto\".");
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

/// Graba la escucha que esté esperando (`deck escuchar`): el receptor se queda en la frecuencia
/// pedida unos segundos y guarda el IQ en la carpeta de escuchas. Un fallo que no sea del radio
/// (disco lleno, carpeta sin permiso) se le dice a quien la pidió y el barrido sigue.
fn atender_escucha(f: &mut dyn FuenteIq, cfg: &Config, tablero: &Tablero, equipo: &str, se_resintoniza: bool, parar: &AtomicBool, vigia: &Arc<Vigia>) -> Result<()> {
    use dogma::explorar::{carpeta_deck, carpeta_escuchas, carpeta_informes, grabar};
    let Some(pedido) = tablero.escucha_tomar() else { return Ok(()) };
    if !se_resintoniza {
        tablero.escucha_terminar(pedido.id, Err("la fuente es una captura y no se resintoniza: no se puede escuchar otra frecuencia".into()));
        return Ok(());
    }
    vigia.actividad(format!("grababa una escucha en {} MHz", pedido.mhz));
    tablero.fase(Fase::Turno(format!("escucha {:.4}", pedido.mhz)));
    match grabar(f, &pedido, cfg, &carpeta_escuchas(&cfg.explorar), &carpeta_informes(&carpeta_deck()), equipo, ahora(), parar) {
        Ok(hecha) => {
            println!("escucha: {:.4} MHz  {:.1} s  {:.0} kS/s  {}", hecha.mhz, hecha.segundos, hecha.tasa_hz / 1e3, hecha.archivo);
            tablero.escucha_terminar(pedido.id, Ok(hecha));
            Ok(())
        }
        Err(e) => {
            let texto = format!("{e:#}");
            eprintln!("dogma: no se pudo grabar la escucha en {} MHz: {texto}", pedido.mhz);
            tablero.escucha_terminar(pedido.id, Err(texto.clone()));
            // Un fallo del radio lo atiende la recuperación; lo demás no detiene el barrido.
            if texto.contains("SIN RADIO") {
                Err(e)
            } else {
                Ok(())
            }
        }
    }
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
        let mut con_rds = Vec::new();
        for s in spec {
            let p: Vec<&str> = s.split(':').collect();
            let num = |i: usize| -> Result<f64> {
                p.get(i)
                    .and_then(|x| x.parse::<f64>().ok())
                    .ok_or_else(|| anyhow::anyhow!("emisor «{s}» mal escrito: usa MHZ:DB o MHZ:DB:DESVIACION_HZ, p. ej. 98.5:-10"))
            };
            // MHZ:DB:rds = una estación de FM inventada con RDS (para probar el RDS sin radio).
            if p.get(2).is_some_and(|x| x.eq_ignore_ascii_case("rds")) {
                let bits = dogma::rds::ciclo_de_prueba(0x1A2B, 25, b"DOGMA FM", b"Central Dogma: estacion de prueba");
                con_rds.push(dogma::fuente::EstacionRds::nueva(num(0)? * 1e6, num(1)?, &bits));
                continue;
            }
            emisores.push(Emisor { hz: num(0)? * 1e6, db: num(1)?, desviacion_hz: if p.len() > 2 { num(2)? } else { 0.0 } });
        }
        let fuente = con_rds.into_iter().fold(Sintetica::nueva(cfg.radio.tasa_hz, emisores, 0xD06A), |f, e| f.con_rds(e));
        return Ok((Box::new(fuente), planes, false));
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
    let mut radio = dogma::fuente::Soapy::abrir(&r.args, r.tasa_hz, r.ganancia_al_abrir(), r.asentamiento_ms)?;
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
