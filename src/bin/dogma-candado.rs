//! dogma-candado: seguro del teclado del cyberdeck para llevarlo cargado.
//!
//! Bloquear = tomar en exclusiva (EVIOCGRAB) los dispositivos del teclado integrado y el botón de
//! encendido: mientras dure, ni el escritorio ni la consola ni logind reciben sus teclas. Se
//! bloquea y desbloquea sosteniendo una combinación, o con `dogma-candado bloquear|desbloquear`.
//! Si este programa muere, el kernel suelta los dispositivos: nunca deja el equipo encerrado.

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "dogma-candado", version, about = "Seguro del teclado del cyberdeck (modo portátil)")]
struct Args {
    #[command(subcommand)]
    orden: Orden,
}

#[derive(Subcommand, Debug)]
enum Orden {
    /// Corre el seguro (es lo que lanza el servicio). Arranca libre.
    Correr(Opciones),
    /// Pide al seguro que bloquee el teclado.
    Bloquear,
    /// Pide al seguro que lo desbloquee.
    Desbloquear,
    /// Dice si el teclado está «libre» o «bloqueado».
    Estado,
}

#[derive(Parser, Debug, Clone)]
struct Opciones {
    /// Texto que debe contener el nombre de un dispositivo de entrada para bloquearlo (se puede repetir).
    #[arg(long = "dispositivo", default_values_t = ["Pi 500+ Keyboard".to_string(), "pwr_button".to_string()])]
    dispositivos: Vec<String>,

    /// Teclas que, sostenidas juntas y solas, bloquean y desbloquean.
    #[arg(long, default_value = "LEFTSHIFT+RIGHTSHIFT+ESC")]
    combinacion: String,

    /// Segundos que hay que sostener la combinación.
    #[arg(long, default_value_t = 1.5)]
    segundos: f64,

    /// Bloquear solo tras estos minutos sin teclas. 0 = nunca.
    #[arg(long, default_value_t = 0.0)]
    auto_minutos: f64,

    /// Comando que se corre al bloquear (indicador: luces, aviso en pantalla).
    #[arg(long)]
    al_bloquear: Option<String>,

    /// Comando que se corre al desbloquear.
    #[arg(long)]
    al_desbloquear: Option<String>,

    /// Arrancar ya bloqueado (por defecto arranca libre, que es lo seguro).
    #[arg(long)]
    bloqueado: bool,
}

#[cfg(not(target_os = "linux"))]
fn main() {
    let _ = Args::parse();
    eprintln!("dogma-candado: solo funciona en Linux (usa los dispositivos de /dev/input). Córrelo en la Pi.");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    let args = Args::parse();
    let resultado = match args.orden {
        Orden::Correr(o) => linux::correr(o),
        Orden::Bloquear => linux::pedir(dogma::candado::Estado::Bloqueado),
        Orden::Desbloquear => linux::pedir(dogma::candado::Estado::Libre),
        Orden::Estado => linux::estado(),
    };
    match resultado {
        Ok(codigo) => std::process::exit(codigo),
        Err(e) => {
            eprintln!("dogma-candado: {e:#}");
            std::process::exit(1);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Opciones;
    use anyhow::{anyhow, bail, Context, Result};
    use dogma::candado::{combinacion, Accion, Candado, Estado};
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::time::{Duration, Instant};

    /// `EVIOCGRAB` de `linux/input.h`: `_IOW('E', 0x90, int)`.
    const EVIOCGRAB: u64 = 0x4004_4590;
    const EV_KEY: u16 = 1;

    // Lo único que hacen los manejadores de señal es dejar una marca; el ciclo principal la atiende.
    static TERMINAR: AtomicBool = AtomicBool::new(false);
    /// 0 = nada, 1 = bloquear, 2 = desbloquear.
    static PEDIDO: AtomicU8 = AtomicU8::new(0);

    extern "C" fn al_terminar(_: libc::c_int) {
        TERMINAR.store(true, Ordering::SeqCst);
    }
    extern "C" fn al_usr1(_: libc::c_int) {
        PEDIDO.store(1, Ordering::SeqCst);
    }
    extern "C" fn al_usr2(_: libc::c_int) {
        PEDIDO.store(2, Ordering::SeqCst);
    }

    fn carpeta() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
    }
    fn ruta_pid() -> PathBuf {
        carpeta().join("central-dogma-candado.pid")
    }
    fn ruta_estado() -> PathBuf {
        carpeta().join("central-dogma-candado.estado")
    }

    struct Dispositivo {
        nombre: String,
        ruta: PathBuf,
        archivo: File,
    }

    /// (eventN, nombre) de todo lo que hay en /sys/class/input.
    fn inventario() -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = std::fs::read_dir("/sys/class/input")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let nodo = e.file_name().to_string_lossy().to_string();
                if !nodo.starts_with("event") {
                    return None;
                }
                let nombre = std::fs::read_to_string(e.path().join("device/name")).ok()?;
                Some((nodo, nombre.trim().to_string()))
            })
            .collect();
        v.sort();
        v
    }

    fn abrir(patrones: &[String]) -> Result<Vec<Dispositivo>> {
        let todos = inventario();
        let mut abiertos = Vec::new();
        for (nodo, nombre) in todos.iter().filter(|(_, n)| patrones.iter().any(|p| n.contains(p.as_str()))) {
            let ruta = PathBuf::from("/dev/input").join(nodo);
            let archivo = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&ruta)
                .with_context(|| {
                    format!(
                        "no se pudo abrir {} ({nombre}). Tu usuario debe estar en el grupo input: sudo usermod -aG input $USER (y vuelve a entrar)",
                        ruta.display()
                    )
                })?;
            abiertos.push(Dispositivo { nombre: nombre.clone(), ruta, archivo });
        }
        if abiertos.is_empty() {
            bail!(
                "ningún dispositivo de entrada coincide con {patrones:?}. Los que hay:\n  {}\n  Indica el tuyo con --dispositivo \"<parte del nombre>\"",
                todos.iter().map(|(e, n)| format!("{e}: {n}")).collect::<Vec<_>>().join("\n  ")
            );
        }
        Ok(abiertos)
    }

    fn grab(d: &Dispositivo, tomar: bool) -> std::io::Result<()> {
        let r = unsafe { libc::ioctl(d.archivo.as_raw_fd(), EVIOCGRAB as _, libc::c_int::from(tomar)) };
        if r == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Todos o ninguno: si uno no se deja tomar, se sueltan los que ya se habían tomado.
    fn tomar(ds: &[Dispositivo]) -> Result<()> {
        for (i, d) in ds.iter().enumerate() {
            if let Err(e) = grab(d, true) {
                ds[..i].iter().for_each(|x| {
                    let _ = grab(x, false);
                });
                return Err(anyhow!(
                    "no se pudo tomar {} ({}): {e}. Si dice «ocupado», otro programa ya lo tiene en exclusiva",
                    d.ruta.display(),
                    d.nombre
                ));
            }
        }
        Ok(())
    }

    fn soltar(ds: &[Dispositivo]) {
        for d in ds {
            let _ = grab(d, false);
        }
    }

    /// Lee lo que haya llegado y devuelve (código, valor) de cada tecla.
    fn leer_teclas(d: &Dispositivo, teclas: &mut Vec<(u16, i32)>) -> Result<()> {
        const TAM: usize = std::mem::size_of::<libc::input_event>();
        let mut buf = [0u8; TAM * 64];
        loop {
            match (&d.archivo).read(&mut buf) {
                Ok(0) => bail!("{} ({}) se cerró", d.ruta.display(), d.nombre),
                Ok(n) => {
                    for trozo in buf[..n].chunks_exact(TAM) {
                        let ev: libc::input_event = unsafe { std::ptr::read_unaligned(trozo.as_ptr().cast()) };
                        if ev.type_ == EV_KEY {
                            teclas.push((ev.code, ev.value));
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => bail!("{} ({}) dejó de responder: {e}. ¿Se desconectó?", d.ruta.display(), d.nombre),
            }
        }
    }

    fn escribir_estado(estado: Estado) {
        let (destino, temporal) = (ruta_estado(), ruta_estado().with_extension("tmp"));
        let escrito = std::fs::write(&temporal, format!("{}\n", estado.texto())).and_then(|_| std::fs::rename(&temporal, &destino));
        if let Err(e) = escrito {
            eprintln!("dogma-candado: no se pudo escribir {}: {e}", destino.display());
        }
    }

    /// Corre el comando indicador sin esperar a que termine: las luces no deben frenar el seguro.
    fn avisar(comando: &Option<String>, estado: Estado) {
        let Some(comando) = comando.clone() else { return };
        let lanzado = std::process::Command::new("sh").arg("-c").arg(&comando).env("CANDADO_ESTADO", estado.texto()).stdin(std::process::Stdio::null()).spawn();
        match lanzado {
            Err(e) => eprintln!("dogma-candado: no se pudo correr el indicador «{comando}»: {e}. El seguro sigue funcionando."),
            Ok(mut hijo) => {
                std::thread::spawn(move || match hijo.wait() {
                    Ok(s) if !s.success() => eprintln!("dogma-candado: el indicador «{comando}» terminó con {s}. El seguro sigue funcionando."),
                    _ => {}
                });
            }
        }
    }

    pub fn correr(o: Opciones) -> Result<i32> {
        let teclas = combinacion(&o.combinacion).map_err(|e| anyhow!(e))?;
        if !(o.segundos >= 0.3 && o.segundos <= 30.0) {
            bail!("--segundos debe estar entre 0.3 y 30");
        }
        let inactividad = (o.auto_minutos > 0.0).then(|| Duration::from_secs_f64(o.auto_minutos * 60.0));

        // Uno solo a la vez: el candado es el archivo del pid.
        let mut pid = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(ruta_pid())?;
        if unsafe { libc::flock(pid.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            bail!("ya hay otro dogma-candado corriendo. Úsalo con: dogma-candado bloquear | desbloquear | estado");
        }
        pid.set_len(0)?;
        writeln!(pid, "{}", std::process::id())?;

        let dispositivos = abrir(&o.dispositivos)?;
        unsafe {
            libc::signal(libc::SIGTERM, al_terminar as *const () as libc::sighandler_t);
            libc::signal(libc::SIGINT, al_terminar as *const () as libc::sighandler_t);
            libc::signal(libc::SIGUSR1, al_usr1 as *const () as libc::sighandler_t);
            libc::signal(libc::SIGUSR2, al_usr2 as *const () as libc::sighandler_t);
        }
        eprintln!(
            "dogma-candado: vigilando {} dispositivos ({}). Combinación: {} sostenida {} s.",
            dispositivos.len(),
            dispositivos.iter().map(|d| d.ruta.file_name().unwrap_or_default().to_string_lossy().to_string()).collect::<Vec<_>>().join(", "),
            o.combinacion,
            o.segundos
        );

        let mut candado = Candado::nuevo(&teclas, Duration::from_secs_f64(o.segundos), inactividad, Instant::now());
        escribir_estado(Estado::Libre);
        let aplicar = |candado: &mut Candado, accion: Option<Accion>| match accion {
            Some(Accion::Tomar) => match tomar(&dispositivos) {
                Ok(()) => {
                    escribir_estado(Estado::Bloqueado);
                    eprintln!("dogma-candado: BLOQUEADO");
                    avisar(&o.al_bloquear, Estado::Bloqueado);
                }
                Err(e) => {
                    eprintln!("dogma-candado: NO SE BLOQUEÓ: {e:#}");
                    candado.fallo_al_tomar(Instant::now());
                }
            },
            Some(Accion::Soltar) => {
                soltar(&dispositivos);
                escribir_estado(Estado::Libre);
                eprintln!("dogma-candado: libre");
                avisar(&o.al_desbloquear, Estado::Libre);
            }
            None => {}
        };
        if o.bloqueado {
            let a = candado.pedir(Estado::Bloqueado, Instant::now());
            aplicar(&mut candado, a);
        } else {
            // El indicador se pone de acuerdo con la realidad: si el seguro anterior murió
            // bloqueado, las luces se quedaron diciendo «bloqueado» con el teclado ya libre.
            avisar(&o.al_desbloquear, Estado::Libre);
        }

        let mut sondeo: Vec<libc::pollfd> =
            dispositivos.iter().map(|d| libc::pollfd { fd: d.archivo.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        let mut teclas_leidas = Vec::new();
        let mut fallo = None;
        while !TERMINAR.load(Ordering::SeqCst) {
            // Despierta con cada tecla y, sin teclas, diez veces por segundo para cumplir los plazos.
            unsafe { libc::poll(sondeo.as_mut_ptr(), sondeo.len() as libc::nfds_t, 100) };
            let ahora = Instant::now();
            match PEDIDO.swap(0, Ordering::SeqCst) {
                1 => {
                    let a = candado.pedir(Estado::Bloqueado, ahora);
                    aplicar(&mut candado, a);
                }
                2 => {
                    let a = candado.pedir(Estado::Libre, ahora);
                    aplicar(&mut candado, a);
                }
                _ => {}
            }
            teclas_leidas.clear();
            for d in &dispositivos {
                if let Err(e) = leer_teclas(d, &mut teclas_leidas) {
                    fallo = Some(e);
                }
            }
            if fallo.is_some() {
                break;
            }
            for (codigo, valor) in &teclas_leidas {
                let a = candado.tecla(*codigo, *valor, ahora);
                aplicar(&mut candado, a);
            }
            let a = candado.tic(ahora);
            aplicar(&mut candado, a);
        }

        // Al salir, por la razón que sea, el teclado queda libre y el indicador también.
        if candado.estado() == Estado::Bloqueado {
            soltar(&dispositivos);
            if let Some(cmd) = &o.al_desbloquear {
                let _ = std::process::Command::new("sh").arg("-c").arg(cmd).env("CANDADO_ESTADO", "libre").status();
            }
        }
        let _ = std::fs::remove_file(ruta_estado());
        let _ = std::fs::remove_file(ruta_pid());
        match fallo {
            Some(e) => Err(e.context("el seguro se detiene y deja el teclado libre")),
            None => Ok(0),
        }
    }

    /// El pid del seguro, si está vivo.
    fn servicio() -> Option<i32> {
        let pid: i32 = std::fs::read_to_string(ruta_pid()).ok()?.trim().parse().ok()?;
        (pid > 1 && unsafe { libc::kill(pid, 0) } == 0).then_some(pid)
    }

    const SIN_SERVICIO: &str = "el seguro no está corriendo (el teclado está libre). Arráncalo con: systemctl --user start central-dogma-candado";

    pub fn pedir(objetivo: Estado) -> Result<i32> {
        let pid = servicio().ok_or_else(|| anyhow!(SIN_SERVICIO))?;
        let senal = if objetivo == Estado::Bloqueado { libc::SIGUSR1 } else { libc::SIGUSR2 };
        if unsafe { libc::kill(pid, senal) } != 0 {
            bail!("no se pudo avisar al seguro (pid {pid}): {}", std::io::Error::last_os_error());
        }
        let hasta = Instant::now() + Duration::from_secs(3);
        loop {
            if std::fs::read_to_string(ruta_estado()).is_ok_and(|t| t.trim() == objetivo.texto()) {
                println!("{}", objetivo.texto());
                return Ok(0);
            }
            if Instant::now() >= hasta {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if objetivo == Estado::Bloqueado {
            eprintln!("dogma-candado: todavía no se bloquea. Si hay una tecla apretada, se bloqueará al soltarla; si no, revisa: journalctl --user-unit central-dogma-candado -n 5");
        } else {
            eprintln!("dogma-candado: el seguro no respondió. Salida segura: systemctl --user stop central-dogma-candado");
        }
        Ok(1)
    }

    /// Imprime el estado. Código 0 = libre, 10 = bloqueado, 3 = sin servicio.
    pub fn estado() -> Result<i32> {
        if servicio().is_none() {
            println!("libre (sin servicio)");
            eprintln!("dogma-candado: {SIN_SERVICIO}");
            return Ok(3);
        }
        let texto = std::fs::read_to_string(ruta_estado()).unwrap_or_default();
        println!("{}", texto.trim());
        Ok(if texto.trim() == "bloqueado" { 10 } else { 0 })
    }
}
