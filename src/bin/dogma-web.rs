//! dogma-web: ver el deck desde otro equipo de la red, y la API `/api/v1/` para operarlo.
//!
//! Sirve una página con el estado del escáner, los contactos y las grabaciones (que demodula al
//! vuelo para oírlas). La página no opera el receptor: lee la base, la carpeta de capturas y le
//! pregunta `estado` a `dogma`. De fábrica escucha solo en este equipo; para la red hay que
//! pedirlo con `--escucha 0.0.0.0:8737`, y entonces exige la ficha (`dogma-web --ficha` la muestra).
//!
//! La API de control (`POST`/`DELETE` en `/api/v1/`) exige otra ficha, la de control, que se crea
//! con `dogma-web --renovar-ficha-control` y nunca se imprime. Sin ella, el control está apagado.

use anyhow::{Context, Result};
use clap::Parser;
use dogma::web;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "dogma-web", version, about = "Página del escáner (solo lectura) y API /api/v1/ (control con ficha de control)")]
struct Args {
    /// Base SQLite del escáner (la misma de `dogma --base`). Se abre en solo lectura.
    #[arg(long, default_value = "dogma.db")]
    base: PathBuf,

    /// Carpeta de capturas. Sin esto: «capturas» junto a la base.
    #[arg(long, value_name = "CARPETA")]
    capturas: Option<PathBuf>,

    /// Carpeta de las escuchas a pedido (las de `deck escuchar`), para el botón ANALIZAR. Sin
    /// esto: la de `[explorar] directorio` en bandas.toml (de fábrica ~/dogma/escucha).
    #[arg(long, value_name = "CARPETA")]
    escuchas: Option<PathBuf>,

    /// Carpeta del agente del deck, de donde se leen las exploraciones (sus pasos en
    /// informes/.exploraciones y sus informes). Sin esto: $DOGMA_DECK o ~/deck.
    #[arg(long, value_name = "CARPETA")]
    deck: Option<PathBuf>,

    /// Dirección y puerto donde escucha. Para entrar desde otro equipo: 0.0.0.0:8737 (pide ficha).
    #[arg(long, default_value = web::ESCUCHA_DEFECTO, value_name = "IP:PUERTO")]
    escucha: String,

    /// Planes de banda: dicen cómo se oye cada plan (AM, FM angosta, FM ancha).
    #[arg(long, default_value = "bandas.toml")]
    bandas: PathBuf,

    /// Catálogo de señales conocidas: le pone nombre a las frecuencias.
    #[arg(long, default_value = "catalogo.toml")]
    catalogo: PathBuf,

    /// Muestra la ficha de acceso (la genera si no existe) y sale.
    #[arg(long)]
    ficha: bool,

    /// Cambia la ficha por una nueva, la muestra y sale. Quien tenía la anterior deja de entrar
    /// en cuanto se reinicie dogma-web.
    #[arg(long)]
    renovar_ficha: bool,

    /// Fuera de este equipo, entrar sin ficha: cualquiera que alcance el puerto ve todo. Úsalo
    /// solo si el cortafuegos limita quién llega (la red de casa).
    #[arg(long)]
    sin_ficha: bool,

    /// Pregunta a un servicio público (adsbdb.com) la matrícula, el tipo, el operador y la ruta
    /// de los aviones oídos. Apagado de fábrica: encendido, ese servicio ve la dirección IP
    /// pública de donde esté el deck y qué aviones se le preguntan (los que pasan por encima).
    #[arg(long)]
    datos_de_vuelos: bool,

    /// Pone un mapa de OpenStreetMap debajo de la traza de cada avión. Las teselas las baja el
    /// deck (no el navegador) y las guarda. Apagado de fábrica: encendido, OpenStreetMap ve la
    /// dirección IP pública de donde esté el deck y qué zona se está mirando.
    #[arg(long)]
    mapa: bool,

    /// Tope de conexiones atendidas a la vez.
    #[arg(long, default_value_t = web::MAX_CONEXIONES_DEFECTO)]
    max_conexiones: usize,

    /// Archivo de la ficha de control de la API (POST/DELETE). Sin esto:
    /// ~/.config/central-dogma/ficha-control. Si no existe, el control está apagado (503).
    #[arg(long, value_name = "ARCHIVO")]
    ficha_control_archivo: Option<PathBuf>,

    /// Crea (o cambia) la ficha de control y sale. No la imprime: dice dónde quedó, su largo y
    /// el principio de su huella sha256, para comparar con la copia del cliente. Vale sin reiniciar.
    #[arg(long)]
    renovar_ficha_control: bool,

    /// Dice si hay ficha de control, su largo y su huella (no la ficha), y sale.
    #[arg(long)]
    ficha_control: bool,

    /// El programa deck, para lanzar exploraciones desde la API. Sin esto: el deck que está
    /// junto a este programa (target/release/deck).
    #[arg(long, value_name = "RUTA")]
    deck_bin: Option<PathBuf>,

    /// La API no lanza exploraciones (POST /api/v1/exploracion da 503).
    #[arg(long)]
    sin_exploracion: bool,

    /// (Pruebas.) Las exploraciones de la API corren con el Claude falso de DECK_CLAUDE.
    #[arg(long, hide = true)]
    explorar_ensayo: bool,

    /// (Pruebas, solo con --explorar-ensayo.) El reloj de la exploración en segundos.
    #[arg(long, hide = true)]
    explorar_reloj_s: Option<f64>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let ruta_ficha = web::ruta_ficha(&args.base);

    if args.ficha || args.renovar_ficha {
        // El único lugar donde la ficha se escribe en una salida: quien la pide en la terminal.
        let ficha = if args.renovar_ficha { web::ficha_renovar(&ruta_ficha)? } else { web::ficha_leer_o_crear(&ruta_ficha)? };
        println!("{ficha}");
        eprintln!("ficha en {}. Se entra con http://<ip del deck>:<puerto>/?f=<ficha>", ruta_ficha.display());
        if args.renovar_ficha {
            eprintln!("reinicia dogma-web para que valga la nueva: systemctl --user restart dogma-web");
        }
        return Ok(());
    }

    let ruta_control = args.ficha_control_archivo.clone().unwrap_or_else(web::api::ruta_ficha_control);
    if args.renovar_ficha_control || args.ficha_control {
        // La ficha de control no sale en ninguna pantalla: se confirma con su largo y su huella.
        let ficha = if args.renovar_ficha_control {
            web::ficha_renovar(&ruta_control)?
        } else {
            match std::fs::metadata(&ruta_control) {
                Ok(_) => web::ficha_leer_o_crear(&ruta_control)?,
                Err(_) => {
                    println!("no hay ficha de control en {}: el control de la API está apagado. Créala con: dogma-web --renovar-ficha-control", ruta_control.display());
                    return Ok(());
                }
            }
        };
        println!("ficha de control en {} ({}, permisos 600)", ruta_control.display(), dogma::huella::de_ficha(&ficha));
        println!("cópiala al cliente sin que pase por la pantalla, p. ej. desde la Mac:");
        println!("  ssh <deck> cat {} > ~/.config/central-dogma/ficha-control-deck && chmod 600 ~/.config/central-dogma/ficha-control-deck", ruta_control.display());
        println!("y compara la huella allá: shasum -a 256 ~/.config/central-dogma/ficha-control-deck (sin el salto de línea final: tr -d '\\n' < archivo | shasum -a 256)");
        if args.renovar_ficha_control {
            println!("vale desde ya (no hace falta reiniciar dogma-web); la anterior dejó de servir");
        }
        return Ok(());
    }
    if args.explorar_reloj_s.is_some() && !args.explorar_ensayo {
        anyhow::bail!("--explorar-reloj-s solo vale con --explorar-ensayo");
    }

    let escucha: SocketAddr = args
        .escucha
        .parse()
        .with_context(|| format!("«{}» no es una dirección válida. Formato: IP:PUERTO, p. ej. 127.0.0.1:8737 o 0.0.0.0:8737", args.escucha))?;
    // Fuera de este equipo no se arranca sin ficha: si no se puede leer ni crear, es un error.
    let ficha = if escucha.ip().is_loopback() || args.sin_ficha {
        None
    } else {
        Some(web::ficha_leer_o_crear(&ruta_ficha).context("sin ficha no se escucha fuera de este equipo")?)
    };

    // Sin estos dos archivos la web sigue sirviendo: solo pierde nombres y la modulación de cada plan.
    let config = match dogma::bandas::Config::leer(&args.bandas) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("dogma-web: sin planes de banda ({e:#}). El modo de audio se deducirá por el ancho; pasa --bandas <archivo>");
            None
        }
    };
    let catalogo = dogma::catalogo::Catalogo::leer(&args.catalogo).unwrap_or_else(|e| {
        eprintln!("dogma-web: sin catálogo ({e:#}). Las frecuencias saldrán sin nombre; pasa --catalogo <archivo>");
        Default::default()
    });
    let capturas = args.capturas.clone().unwrap_or_else(|| args.base.parent().unwrap_or(std::path::Path::new("")).join("capturas"));
    // La misma carpeta donde dogma deja las escuchas: DOGMA_ESCUCHAS o [explorar] directorio.
    let escuchas = args.escuchas.clone().unwrap_or_else(|| dogma::explorar::carpeta_escuchas(&config.as_ref().map(|c| c.explorar.clone()).unwrap_or_default()));
    if !args.base.exists() {
        eprintln!("dogma-web: todavía no existe la base {}; la página lo dirá hasta que aparezca", args.base.display());
    }

    let datos_de_vuelos = args.datos_de_vuelos.then(|| dogma::datos_vuelos::Ajustes::de_fabrica(&args.base));
    if let Some(d) = &datos_de_vuelos {
        eprintln!(
            "dogma-web: datos de vuelos ENCENDIDOS: se pregunta a {} por los aviones oídos (ese servicio ve la IP pública del deck y qué aviones se le preguntan). Caché en {}",
            dogma::datos_vuelos::ANFITRION,
            d.cache.display()
        );
        if !dogma::datos_vuelos::hay_curl(&d.programa) {
            eprintln!("dogma-web: falta el programa curl: sin él no hay datos de vuelos (lo demás sigue igual). Instálalo: sudo apt install curl");
        }
    }

    let mapa = args.mapa.then(|| dogma::mapa::Ajustes::de_fabrica(&args.base));
    if let Some(m) = &mapa {
        eprintln!(
            "dogma-web: mapa ENCENDIDO: las teselas se bajan de {} (ese servicio ve la IP pública del deck y qué zona se mira). Caché en {} (tope {} MB)",
            dogma::mapa::ANFITRION,
            m.cache.display(),
            m.tope_bytes >> 20
        );
        if !dogma::datos_vuelos::hay_curl(&m.programa) {
            eprintln!("dogma-web: falta el programa curl: sin él no hay mapa (la traza se dibuja sola). Instálalo: sudo apt install curl");
        }
    }

    // De fábrica, el deck que está junto a este programa (los dos salen de cargo build).
    let deck_bin = args.deck_bin.clone().or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("deck"))).filter(|d| d.is_file()));
    let lanzador = match (args.sin_exploracion, deck_bin) {
        (true, _) => None,
        (false, None) => {
            eprintln!("dogma-web: no encontré el programa deck junto a este: la API no lanzará exploraciones. Pasa --deck-bin <ruta>");
            None
        }
        (false, Some(deck_bin)) => Some(web::api::Lanzador { deck_bin, ensayo: args.explorar_ensayo, reloj_s: args.explorar_reloj_s }),
    };
    let servidor = web::servir(web::Opciones {
        base: args.base.clone(),
        capturas,
        escuchas,
        deck: args.deck.clone().unwrap_or_else(dogma::explorar::carpeta_deck),
        escucha,
        ficha: ficha.clone(),
        abierta: args.sin_ficha,
        config,
        catalogo,
        socket: dogma::control::ruta(),
        max_conexiones: args.max_conexiones,
        datos_de_vuelos,
        mapa,
        ficha_control: Some(ruta_control.clone()),
        lanzador,
    })?;
    eprintln!(
        "dogma-web: API en /api/v1/. Control (POST/DELETE): {}",
        match std::fs::read_to_string(&ruta_control) {
            Ok(f) => format!("encendido, ficha de control {} ({})", ruta_control.display(), dogma::huella::de_ficha(f.trim())),
            Err(_) => format!("APAGADO hasta que exista {} (dogma-web --renovar-ficha-control)", ruta_control.display()),
        }
    );
    match ficha {
        None if args.sin_ficha && !escucha.ip().is_loopback() => {
            eprintln!("dogma-web: escuchando en http://{} SIN FICHA y sin TLS: lo ve cualquiera que alcance el puerto. Que el cortafuegos lo limite a la red de casa", servidor.direccion())
        }
        None => eprintln!("dogma-web: escuchando en http://{} (solo este equipo, sin ficha)", servidor.direccion()),
        Some(_) => eprintln!(
            "dogma-web: escuchando en http://{} con ficha obligatoria y sin TLS (solo para la red local). La ficha: dogma-web --ficha --base {}",
            servidor.direccion(),
            args.base.display()
        ),
    }
    // El servidor atiende en sus hilos; este solo espera a que lo cierren (Ctrl+C o systemd).
    loop {
        std::thread::park();
    }
}
