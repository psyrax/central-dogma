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
