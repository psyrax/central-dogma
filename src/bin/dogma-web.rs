//! dogma-web: ver el deck desde otro equipo de la red. Solo lectura.
//!
//! Sirve una página con el estado del escáner, los contactos y las grabaciones (que demodula al
//! vuelo para oírlas). No opera el receptor: lee la base, la carpeta de capturas y le pregunta
//! `estado` a `dogma`. De fábrica escucha solo en este equipo; para la red hay que pedirlo con
//! `--escucha 0.0.0.0:8737`, y entonces exige la ficha (`dogma-web --ficha` la muestra).

use anyhow::{Context, Result};
use clap::Parser;
use dogma::web;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "dogma-web", version, about = "Página de solo lectura del escáner: estado, contactos y grabaciones")]
struct Args {
    /// Base SQLite del escáner (la misma de `dogma --base`). Se abre en solo lectura.
    #[arg(long, default_value = "dogma.db")]
    base: PathBuf,

    /// Carpeta de capturas. Sin esto: «capturas» junto a la base.
    #[arg(long, value_name = "CARPETA")]
    capturas: Option<PathBuf>,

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

    /// Tope de conexiones atendidas a la vez.
    #[arg(long, default_value_t = web::MAX_CONEXIONES_DEFECTO)]
    max_conexiones: usize,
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
    if !args.base.exists() {
        eprintln!("dogma-web: todavía no existe la base {}; la página lo dirá hasta que aparezca", args.base.display());
    }

    let servidor = web::servir(web::Opciones {
        base: args.base.clone(),
        capturas,
        escucha,
        ficha: ficha.clone(),
        abierta: args.sin_ficha,
        config,
        catalogo,
        socket: dogma::control::ruta(),
        max_conexiones: args.max_conexiones,
    })?;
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
