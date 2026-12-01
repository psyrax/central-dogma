//! Lecturas del equipo para la pantalla SISTEMA: temperatura, carga, memoria, consumo y disco.
//! Lo que no se puede leer queda en `None` («sin dato»); nunca se inventa un valor.

use crate::tablero::Equipo;
use std::path::Path;

/// Suma V·I de los rieles que reporta `vcgencmd pmic_read_adc` (Raspberry Pi 5 / 500).
/// Es el consumo de la placa: lo que cuelga de los USB (SDR, wifi, GPS) no pasa por estos rieles.
pub fn consumo_pmic(texto: &str) -> Option<f64> {
    let mut amperes = std::collections::HashMap::new();
    let mut volts = std::collections::HashMap::new();
    for linea in texto.lines() {
        let mut partes = linea.split_whitespace();
        let (Some(nombre), Some(resto)) = (partes.next(), partes.next()) else { continue };
        let Some(valor) = resto.split('=').nth(1) else { continue };
        let numero: String = valor.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
        let Ok(x) = numero.parse::<f64>() else { continue };
        if let Some(riel) = nombre.strip_suffix("_A") {
            amperes.insert(riel.to_string(), x);
        } else if let Some(riel) = nombre.strip_suffix("_V") {
            volts.insert(riel.to_string(), x);
        }
    }
    let pares: Vec<f64> = amperes.iter().filter_map(|(riel, a)| volts.get(riel).map(|v| a * v)).collect();
    if pares.is_empty() {
        None
    } else {
        Some(pares.iter().sum())
    }
}

/// (usada, total) en MB a partir de `/proc/meminfo`.
pub fn memoria(meminfo: &str) -> Option<(f64, f64)> {
    let kb = |clave: &str| {
        meminfo.lines().find(|l| l.starts_with(clave)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<f64>().ok())
    };
    let (total, libre) = (kb("MemTotal:")?, kb("MemAvailable:")?);
    Some(((total - libre) / 1024.0, total / 1024.0))
}

fn leer(ruta: &str) -> Option<String> {
    std::fs::read_to_string(ruta).ok()
}

/// Memoria residente de este proceso, en MB.
pub fn rss_mb() -> Option<f64> {
    let estado = leer("/proc/self/status")?;
    let kb = estado.lines().find(|l| l.starts_with("VmRSS:"))?.split_whitespace().nth(1)?.parse::<f64>().ok()?;
    Some(kb / 1024.0)
}

fn disco_libre_gb(carpeta: &Path) -> Option<f64> {
    let ruta = std::ffi::CString::new(carpeta.to_str()?).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `ruta` es una cadena C válida y `s` es del tamaño que `statvfs` espera.
    if unsafe { libc::statvfs(ruta.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(s.f_bavail as f64 * s.f_frsize as f64 / 1e9)
}

/// Las tres cargas de `/proc/loadavg` (1, 5 y 15 min).
pub fn cargas(loadavg: &str) -> Option<[f64; 3]> {
    let mut p = loadavg.split_whitespace().map(|x| x.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    Some([p.next()??, p.next()??, p.next()??])
}

/// Segundos encendido, de `/proc/uptime`.
pub fn encendido_s(uptime: &str) -> Option<f64> {
    uptime.split_whitespace().next()?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

/// Lo que se sabe del ventilador: vueltas por minuto y cuánto se le pide (0–100 %).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ventilador {
    pub rpm: Option<f64>,
    pub pwm_pct: Option<f64>,
}

/// Busca el ventilador en `/sys/class/hwmon/*` (en la Pi 5 / 500 es `cooling_fan`, con
/// `fan1_input` y `pwm1` de 0 a 255). `None` = este equipo no tiene ventilador que se pueda leer.
pub fn ventilador_en(hwmon: &Path) -> Option<Ventilador> {
    let mut dirs: Vec<_> = std::fs::read_dir(hwmon).ok()?.filter_map(|d| d.ok().map(|d| d.path())).collect();
    dirs.sort();
    dirs.into_iter().find_map(|d| {
        let num = |archivo: &str| std::fs::read_to_string(d.join(archivo)).ok().and_then(|t| t.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
        let rpm = num("fan1_input");
        let pwm = num("pwm1").map(|p| (p.min(255.0) / 255.0 * 100.0).round());
        (rpm.is_some() || pwm.is_some()).then_some(Ventilador { rpm, pwm_pct: pwm })
    })
}

/// Lo que la pantalla SISTEMA de la app necesita además de [`Equipo`]: las tres cargas, cuánto
/// lleva encendido el equipo, el ventilador y la frecuencia de la CPU. Lo que no se pueda leer
/// queda en `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mas {
    pub cargas: Option<[f64; 3]>,
    pub encendido_s: Option<f64>,
    pub ventilador: Option<Ventilador>,
    pub cpu_mhz: Option<f64>,
    pub nucleos: Option<usize>,
    pub disco_total_gb: Option<f64>,
}

pub fn leer_mas(carpeta: &Path) -> Mas {
    let existente = carpeta.ancestors().find(|p| p.exists() && !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Mas {
        cargas: leer("/proc/loadavg").and_then(|t| cargas(&t)).or_else(cargas_libc),
        encendido_s: leer("/proc/uptime").and_then(|t| encendido_s(&t)).or_else(encendido_boottime),
        ventilador: ventilador_en(Path::new("/sys/class/hwmon")),
        cpu_mhz: leer("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").and_then(|t| t.trim().parse::<f64>().ok()).map(|k| k / 1000.0),
        nucleos: std::thread::available_parallelism().ok().map(|n| n.get()),
        disco_total_gb: disco_total_gb(existente),
    }
}

/// Las cargas por `getloadavg` (para un equipo sin `/proc`, como la Mac de desarrollo).
fn cargas_libc() -> Option<[f64; 3]> {
    let mut c = [0f64; 3];
    // SAFETY: el arreglo tiene los tres lugares que se piden.
    (unsafe { libc::getloadavg(c.as_mut_ptr(), 3) } == 3).then_some(c)
}

/// Tiempo encendido por `kern.boottime` (macOS); en Linux vale `/proc/uptime`.
#[cfg(target_os = "macos")]
fn encendido_boottime() -> Option<f64> {
    let mut tv: libc::timeval = unsafe { std::mem::zeroed() };
    let mut largo = std::mem::size_of::<libc::timeval>();
    let nombre = std::ffi::CString::new("kern.boottime").ok()?;
    // SAFETY: `tv` y `largo` son válidos y del tamaño que se declara.
    let r = unsafe { libc::sysctlbyname(nombre.as_ptr(), &mut tv as *mut _ as *mut libc::c_void, &mut largo, std::ptr::null_mut(), 0) };
    if r != 0 {
        return None;
    }
    let ahora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64();
    Some((ahora - tv.tv_sec as f64).max(0.0))
}

#[cfg(not(target_os = "macos"))]
fn encendido_boottime() -> Option<f64> {
    None
}

fn disco_total_gb(carpeta: &Path) -> Option<f64> {
    let ruta = std::ffi::CString::new(carpeta.to_str()?).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `ruta` es una cadena C válida y `s` es del tamaño que `statvfs` espera.
    if unsafe { libc::statvfs(ruta.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(s.f_blocks as f64 * s.f_frsize as f64 / 1e9)
}

/// Una lectura completa. `carpeta`: dónde se graba (para el disco libre).
pub fn leer_equipo(carpeta: &Path) -> Equipo {
    let mem = leer("/proc/meminfo").and_then(|t| memoria(&t));
    let pmic = std::process::Command::new("vcgencmd").arg("pmic_read_adc").output().ok().filter(|o| o.status.success());
    // La carpeta de grabaciones puede no existir todavía: se mide donde va a quedar.
    let existente = carpeta.ancestors().find(|p| p.exists() && !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Equipo {
        temperatura_c: leer("/sys/class/thermal/thermal_zone0/temp").and_then(|t| t.trim().parse::<f64>().ok()).map(|m| m / 1000.0),
        carga: leer("/proc/loadavg").and_then(|t| t.split_whitespace().next().and_then(|x| x.parse().ok())),
        memoria_usada_mb: mem.map(|m| m.0),
        memoria_total_mb: mem.map(|m| m.1),
        rss_mb: rss_mb(),
        consumo_w: pmic.and_then(|o| consumo_pmic(&String::from_utf8_lossy(&o.stdout))),
        disco_libre_gb: disco_libre_gb(existente),
    }
}
