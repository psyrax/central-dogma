//! Control del muro: `dogma` atiende órdenes de una línea en un socket Unix del usuario. Es por
//! donde el agente del deck «opera» la aplicación: pone la pantalla que toca, fija una señal o
//! pregunta qué está pasando. No es red: solo procesos del mismo usuario en el mismo equipo.

use crate::catalogo::{Catalogo, Senal, RANGO_RECEPTOR_MHZ};
use crate::tablero::{Fase, Orden, Tablero};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Nombres de las pantallas de la rotación, en su orden.
pub const PANTALLAS: [&str; 6] = ["espectro", "contactos", "bandas", "posicion", "redes", "sistema"];

const AYUDA: &str = "órdenes: estado | pantalla <espectro|contactos|bandas|posicion|redes|sistema> | rotar | fijar <MHz> | barrer | audio <si|no> | aviso <texto>";

/// Dónde vive el socket: `DOGMA_SOCKET`, o la carpeta de la sesión del usuario, o (sin ella) una
/// carpeta privada en su casa. Nunca en una carpeta compartida como `/tmp`: ahí otro usuario
/// podría plantar un socket con el mismo nombre.
pub fn ruta() -> PathBuf {
    if let Some(r) = std::env::var_os("DOGMA_SOCKET").filter(|r| !r.is_empty()) {
        return PathBuf::from(r);
    }
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|r| !r.is_empty()) {
        Some(d) => PathBuf::from(d).join("dogma.sock"),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".cache/dogma/dogma.sock"),
    }
}

fn mi_uid() -> u32 {
    // SAFETY: getuid no tiene condiciones ni falla.
    unsafe { libc::getuid() }
}

/// De qué usuario es el proceso del otro lado del socket.
fn uid_del_otro(c: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let fd = c.as_raw_fd();
    #[cfg(target_os = "linux")]
    {
        let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
        let mut largo = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` y `largo` son válidos y del tamaño que se declara.
        let r = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut largo) };
        (r == 0).then_some(cred.uid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let (mut uid, mut gid) = (0 as libc::uid_t, 0 as libc::gid_t);
        // SAFETY: los dos punteros son válidos.
        let r = unsafe { libc::getpeereid(fd, &mut uid, &mut gid) };
        (r == 0).then_some(uid)
    }
}

fn fallo(mensaje: impl Into<String>) -> Value {
    json!({ "ok": false, "error": mensaje.into() })
}

/// Atiende una orden contra el tablero. Devuelve siempre un objeto con `ok`.
pub fn atender(tablero: &Tablero, catalogo: &Catalogo, linea: &str) -> Value {
    let linea = linea.trim();
    let (orden, resto) = linea.split_once(char::is_whitespace).map_or((linea, ""), |(o, r)| (o, r.trim()));
    let hay_muro = tablero.leer(|e| e.muro.is_some());
    let sin_muro = || fallo("dogma corre sin pantalla: no hay muro que mover. Las demás órdenes sí funcionan");
    match orden.to_lowercase().as_str() {
        "estado" => estado(tablero),
        "pantalla" => {
            let nombre = resto.to_lowercase();
            let indice = PANTALLAS.iter().position(|p| *p == nombre).or_else(|| nombre.parse::<usize>().ok().filter(|n| (1..=PANTALLAS.len()).contains(n)).map(|n| n - 1));
            match indice {
                None => fallo(format!("no conozco la pantalla «{resto}». Hay: {}", PANTALLAS.join(", "))),
                Some(_) if !hay_muro => sin_muro(),
                Some(i) => {
                    tablero.ordenar(Orden::Pantalla(i));
                    json!({ "ok": true, "pantalla": PANTALLAS[i], "nota": "la rotación queda detenida; «rotar» la reanuda" })
                }
            }
        }
        "rotar" => {
            if !hay_muro {
                return sin_muro();
            }
            tablero.ordenar(Orden::Rotar);
            json!({ "ok": true, "rotando": true })
        }
        "fijar" => match resto.replace(',', ".").trim_end_matches("mhz").trim_end_matches("MHz").trim().parse::<f64>() {
            Ok(mhz) if mhz >= RANGO_RECEPTOR_MHZ.0 && mhz <= RANGO_RECEPTOR_MHZ.1 => {
                let senal = catalogo.exacta(mhz).cloned().unwrap_or_else(|| Senal::manual(mhz, 200.0));
                let nombre = senal.nombre.clone();
                tablero.fijar(Some(senal));
                json!({ "ok": true, "fijada_mhz": mhz, "nombre": nombre, "nota": "el receptor llega al terminar el plan en curso; «barrer» la suelta" })
            }
            Ok(mhz) => fallo(format!("{mhz} MHz está fuera de lo que sintoniza el receptor ({} a {} MHz)", RANGO_RECEPTOR_MHZ.0, RANGO_RECEPTOR_MHZ.1)),
            Err(_) => fallo("fijar necesita una frecuencia en MHz, p. ej.: fijar 98.5"),
        },
        "barrer" => {
            tablero.fijar(None);
            json!({ "ok": true, "barriendo": true })
        }
        "audio" => match resto.to_lowercase().as_str() {
            "si" | "sí" | "on" | "1" => {
                if tablero.leer(|e| e.objetivo.is_none()) {
                    return fallo("el sonido es de la señal fija y no hay ninguna: primero «fijar <MHz>»");
                }
                tablero.audio_pedir(true);
                json!({ "ok": true, "audio": true })
            }
            "no" | "off" | "0" => {
                tablero.audio_pedir(false);
                json!({ "ok": true, "audio": false })
            }
            _ => fallo("audio necesita «si» o «no»"),
        },
        "aviso" => {
            tablero.avisar_agente(crate::registro::ahora(), resto);
            json!({ "ok": true })
        }
        "" | "ayuda" => json!({ "ok": true, "ayuda": AYUDA }),
        otra => fallo(format!("no conozco la orden «{otra}». {AYUDA}")),
    }
}

fn estado(tablero: &Tablero) -> Value {
    tablero.leer(|e| {
        let fase = match &e.fase {
            Fase::Arrancando => "arrancando".to_string(),
            Fase::Barriendo => "barriendo".to_string(),
            Fase::Turno(t) => format!("decodificador: {t}"),
            Fase::Fallo(m) => format!("fallo: {m}"),
            Fase::Terminado => "terminado".to_string(),
            Fase::Fija(n) => format!("señal fija: {n}"),
        };
        json!({
            "ok": true,
            "fase": fase,
            "fuente": e.fuente,
            "vuelta": e.vuelta,
            "plan": e.plan_actual.and_then(|i| e.planes.get(i)).map(|p| p.nombre.clone()),
            "frecuencia_mhz": e.frecuencia_hz.map(|h| (h / 1e3).round() / 1e3),
            "contactos_vistos": e.vistos.len(),
            "contactos_nuevos": e.nuevos,
            "senal_fija": e.objetivo.as_ref().map(|s| json!({
                "mhz": s.mhz,
                "nombre": s.nombre,
                "presente": e.fija.as_ref().map(|f| f.presente),
                "sobre_piso_db": e.fija.as_ref().map(|f| (f.sobre_piso_db * 10.0).round() / 10.0),
                "audio": e.audio.pedido,
            })),
            "gps": e.posicion.as_ref().and_then(|p| p.vigente()).map(|(lat, lon)| json!({ "lat": lat, "lon": lon })),
            "sondas": e.sondas.iter().map(|s| json!({ "nombre": s.nombre, "corriendo": s.corriendo, "emisores": s.distintos, "nuevos": s.nuevos })).collect::<Vec<_>>(),
            "emisores_en_base": e.conteo_emisores.iter().map(|(p, n)| (p.clone(), json!(n))).collect::<serde_json::Map<_, _>>(),
            "muro": e.muro.as_ref().map(|m| json!({ "vista": m.vista, "rotando": m.rotando, "agente_abierto": m.agente_abierto })),
            "aviso_agente": e.aviso_agente.as_ref().map(|(_, t)| t.clone()),
            "radio": radio(&e.radio),
        })
    })
}

/// El receptor: si está caído, en qué peldaño de la recuperación va y qué hacer; y las cuentas.
fn radio(r: &crate::recuperar::EstadoRadio) -> Value {
    if !r.aplica {
        return json!({ "estado": "no aplica", "nota": "la fuente no es el receptor (sintética o captura)" });
    }
    json!({
        "estado": if r.caido { "caido" } else { "bien" },
        "usb_id": r.id_usb,
        "en_bus": r.en_bus,
        "puerto": r.puerto,
        "peldano": r.peldano.map(|p| p.numero()),
        "sintoma": r.sintoma.filter(|_| r.caido).map(|s| s.clave()),
        "fallos_seguidos": r.fallos,
        "espera_s": r.espera_s,
        "instruccion": r.instruccion,
        "nota": r.nota,
        "antes": r.antes,
        "reinicios_usb_hora": r.reinicios_hora,
        "tope_reinicios_usb_hora": r.tope_reinicios_hora,
        "caidas_sesion": r.caidas,
        "recuperaciones_sesion": r.recuperaciones,
        "ultima_caida_duro_s": r.ultima_duracion_s.map(|s| (s * 10.0).round() / 10.0),
        "caidas_en_base": r.caidas_en_base,
        "turnos_suspendidos": r.suspendidos,
    })
}

/// El servidor de control. Al soltarlo deja de atender y quita su socket.
pub struct Servidor {
    ruta: PathBuf,
    parar: Arc<AtomicBool>,
    hilo: Option<std::thread::JoinHandle<()>>,
}

impl Servidor {
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::SeqCst);
        // Una conexión vacía saca al hilo de su espera.
        let _ = UnixStream::connect(&self.ruta);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.ruta);
    }
}

/// Empieza a atender en `ruta`. Si otro `dogma` ya atiende ahí, no lo pisa: devuelve error.
pub fn servir(tablero: Tablero, catalogo: Catalogo, ruta: PathBuf) -> Result<Servidor> {
    if ruta.exists() {
        if UnixStream::connect(&ruta).is_ok() {
            bail!("ya hay otro dogma atendiendo en {}. Este corre sin control; cierra el otro si no lo quieres", ruta.display());
        }
        // Quedó de un dogma que murió sin limpiar.
        std::fs::remove_file(&ruta).with_context(|| format!("no se pudo quitar el socket viejo {}", ruta.display()))?;
    }
    // Si la carpeta hay que crearla, queda solo para el usuario.
    if let Some(carpeta) = ruta.parent().filter(|c| !c.as_os_str().is_empty() && !c.exists()) {
        std::fs::create_dir_all(carpeta).with_context(|| format!("no se pudo crear {}", carpeta.display()))?;
        std::fs::set_permissions(carpeta, std::fs::Permissions::from_mode(0o700))?;
    }
    let escucha = UnixListener::bind(&ruta).with_context(|| format!("no se pudo abrir el control en {}. Pon otra ruta en DOGMA_SOCKET", ruta.display()))?;
    std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o600))?;
    let parar = Arc::new(AtomicBool::new(false));
    let hilo = {
        let parar = parar.clone();
        std::thread::spawn(move || {
            for conexion in escucha.incoming() {
                if parar.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut c) = conexion else { continue };
                // Solo el mismo usuario: los permisos del socket ya lo piden; esto lo comprueba.
                if uid_del_otro(&c) != Some(mi_uid()) {
                    continue;
                }
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = c.set_write_timeout(Some(Duration::from_secs(2)));
                let mut linea = String::new();
                // Tope de tamaño: una orden es una línea corta.
                if BufReader::new(std::io::Read::take(&c, 4096)).read_line(&mut linea).is_err() {
                    continue;
                }
                let respuesta = atender(&tablero, &catalogo, &linea);
                let _ = writeln!(c, "{respuesta}");
            }
        })
    };
    Ok(Servidor { ruta, parar, hilo: Some(hilo) })
}

/// Manda una orden al `dogma` que esté corriendo y devuelve su respuesta (una línea de JSON).
pub fn pedir(ruta: &Path, orden: &str) -> Result<String> {
    let mut c = UnixStream::connect(ruta).with_context(|| {
        format!("dogma no está corriendo (no hay control en {}). Ábrelo primero; por ssh: cd ~/Code/central-dogma && ./target/release/dogma --vueltas 0 --base ~/dogma/dogma.db", ruta.display())
    })?;
    // Que quien atiende sea un proceso de este usuario, no un socket que plantó otro.
    if uid_del_otro(&c) != Some(mi_uid()) {
        bail!("el control en {} lo atiende otro usuario: no le mando nada. Revisa quién lo creó (ls -l) o usa DOGMA_SOCKET", ruta.display());
    }
    c.set_read_timeout(Some(Duration::from_secs(3)))?;
    c.set_write_timeout(Some(Duration::from_secs(3)))?;
    writeln!(c, "{}", orden.replace(['\n', '\r'], " "))?;
    let mut respuesta = String::new();
    BufReader::new(c).read_line(&mut respuesta).context("dogma no contestó a tiempo")?;
    if respuesta.trim().is_empty() {
        bail!("dogma cerró la conexión sin contestar");
    }
    Ok(respuesta.trim().to_string())
}
