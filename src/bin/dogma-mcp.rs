//! dogma-mcp: el deck como servidor MCP por stdio (SPEC-api-mcp.md).
//!
//! Corre en la Pi y se usa por ssh, sin abrir ningún puerto:
//!   claude mcp add dogma -- ssh terminal-dogma Code/central-dogma/target/release/dogma-mcp
//! Lee un mensaje JSON-RPC por línea en su entrada y contesta uno por línea en su salida; lo que
//! cuenta para quien lo opera va a stderr. Cada herramienta es la API `/api/v1/` de dogma-web en
//! este mismo proceso: mismas órdenes cerradas, misma validación, mismos topes.

use anyhow::Result;
use clap::Parser;
use dogma::web;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(name = "dogma-mcp", version, about = "Servidor MCP del deck por stdio (para usarlo por ssh): estado, contactos, aviones, fijar, barrer, escuchar, exploraciones…")]
struct Args {
    /// Base SQLite del escáner. Sin esto: ~/dogma/dogma.db
    #[arg(long)]
    base: Option<PathBuf>,

    /// Carpeta de capturas. Sin esto: «capturas» junto a la base.
    #[arg(long, value_name = "CARPETA")]
    capturas: Option<PathBuf>,

    /// Carpeta de las escuchas a pedido. Sin esto: la de [explorar] directorio en bandas.toml.
    #[arg(long, value_name = "CARPETA")]
    escuchas: Option<PathBuf>,

    /// Carpeta del agente del deck (exploraciones). Sin esto: $DOGMA_DECK o ~/deck.
    #[arg(long, value_name = "CARPETA")]
    deck: Option<PathBuf>,

    /// Planes de banda. Sin esto: el bandas.toml del repo de este programa.
    #[arg(long)]
    bandas: Option<PathBuf>,

    /// Catálogo de señales. Sin esto: el catalogo.toml del repo de este programa.
    #[arg(long)]
    catalogo: Option<PathBuf>,

    /// El programa deck, para lanzar exploraciones. Sin esto: el que está junto a este.
    #[arg(long, value_name = "RUTA")]
    deck_bin: Option<PathBuf>,

    /// No lanza exploraciones (exploracion_iniciar da error).
    #[arg(long)]
    sin_exploracion: bool,

    /// (Pruebas.) Las exploraciones corren con el Claude falso de DECK_CLAUDE.
    #[arg(long, hide = true)]
    explorar_ensayo: bool,

    /// (Pruebas, solo con --explorar-ensayo.) El reloj de la exploración en segundos.
    #[arg(long, hide = true)]
    explorar_reloj_s: Option<f64>,

    /// (Pruebas.) Cuánto esperar a una escucha además de su duración, en segundos.
    #[arg(long, hide = true, default_value_t = 120.0)]
    espera_escucha_s: f64,
}

/// El repo de este programa (`<repo>/target/release/dogma-mcp` → `<repo>`), si se reconoce.
fn repo() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let repo = exe.parent()?.parent()?.parent()?.to_path_buf();
    repo.join("bandas.toml").is_file().then_some(repo)
}

fn junto_al_repo(pedido: Option<PathBuf>, nombre: &str) -> PathBuf {
    pedido.or_else(|| repo().map(|r| r.join(nombre))).unwrap_or_else(|| PathBuf::from(nombre))
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.explorar_reloj_s.is_some() && !args.explorar_ensayo {
        anyhow::bail!("--explorar-reloj-s solo vale con --explorar-ensayo");
    }
    let casa = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()));
    let base = args.base.clone().unwrap_or_else(|| casa.join("dogma/dogma.db"));
    let bandas = junto_al_repo(args.bandas.clone(), "bandas.toml");
    let config = match dogma::bandas::Config::leer(&bandas) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("dogma-mcp: sin planes de banda ({e:#}); pasa --bandas <archivo>");
            None
        }
    };
    let catalogo = dogma::catalogo::Catalogo::leer(&junto_al_repo(args.catalogo.clone(), "catalogo.toml")).unwrap_or_else(|e| {
        eprintln!("dogma-mcp: sin catálogo ({e:#}); pasa --catalogo <archivo>");
        Default::default()
    });
    let capturas = args.capturas.clone().unwrap_or_else(|| base.parent().unwrap_or(Path::new("")).join("capturas"));
    let escuchas = args.escuchas.clone().unwrap_or_else(|| dogma::explorar::carpeta_escuchas(&config.as_ref().map(|c| c.explorar.clone()).unwrap_or_default()));
    let deck_bin = args.deck_bin.clone().or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("deck"))).filter(|d| d.is_file()));
    let lanzador = if args.sin_exploracion { None } else { deck_bin.map(|deck_bin| web::api::Lanzador { deck_bin, ensayo: args.explorar_ensayo, reloj_s: args.explorar_reloj_s }) };
    let api = web::api::Local::nueva(web::Opciones {
        base,
        capturas,
        escuchas,
        deck: args.deck.clone().unwrap_or_else(dogma::explorar::carpeta_deck),
        // No escucha en ningún puerto: este campo no se usa sin servidor.
        escucha: "127.0.0.1:0".parse()?,
        ficha: None,
        abierta: false,
        config,
        catalogo,
        socket: dogma::control::ruta(),
        max_conexiones: 1,
        datos_de_vuelos: None,
        mapa: None,
        ficha_control: None,
        lanzador,
    })?;
    let mut servidor = dogma::mcp::Servidor::nuevo(api);
    servidor.espera_escucha = std::time::Duration::from_secs_f64(args.espera_escucha_s.clamp(1.0, 3600.0));
    eprintln!("dogma-mcp: listo (stdio, un mensaje JSON-RPC por línea). Solo recepción.");
    let mut entrada = std::io::stdin().lock();
    let mut salida = std::io::stdout().lock();
    let mut linea = String::new();
    loop {
        linea.clear();
        // Tope por mensaje: ninguna petición legítima se acerca a esto.
        let n = (&mut entrada).take(1 << 20).read_line(&mut linea)?;
        if n == 0 {
            // Se cerró la entrada (el cliente o ssh se fueron): se termina sin más.
            return Ok(());
        }
        if !linea.ends_with('\n') && n >= 1 << 20 {
            eprintln!("dogma-mcp: un mensaje de más de 1 MB: lo descarto y cierro");
            return Ok(());
        }
        if linea.trim().is_empty() {
            continue;
        }
        if let Some(respuesta) = servidor.atender(linea.trim()) {
            writeln!(salida, "{respuesta}")?;
            salida.flush()?;
        }
    }
}
