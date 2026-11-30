//! El directorio de bandas y frecuencias: un Markdown generado desde la base con lo que se ha
//! visto en cada banda, qué servicio tiene atribuido cada frecuencia y las anomalías recientes.

use crate::atribuciones::Atribuciones;
use crate::bandas::Config;
use crate::captura::iso;
use crate::registro::Registro;
use anyhow::Result;
use std::fmt::Write;

fn khz(hz: i64) -> String {
    if hz >= 1_000_000 {
        format!("{:.2} MHz", hz as f64 / 1e6)
    } else {
        format!("{:.1} kHz", hz as f64 / 1e3)
    }
}

fn celda(texto: &str) -> String {
    texto.replace('|', "/")
}

pub fn generar(reg: &Registro, cfg: &Config, atr: &Atribuciones, ahora: i64) -> Result<String> {
    let mut s = String::new();
    let barridos = reg.planes_barridos()?;
    writeln!(s, "# Directorio de bandas y frecuencias — central-dogma\n")?;
    writeln!(s, "Generado: {}. Lo escribe `dogma` desde su base; no lo edites, se regenera.", iso(ahora))?;
    writeln!(s, "Potencias en dB relativos (sin calibrar). «Presencia» = barridos en que estuvo, desde que se vio por primera vez.\n")?;
    if barridos.is_empty() {
        writeln!(s, "Todavía no hay barridos registrados.")?;
        return Ok(s);
    }

    writeln!(s, "## Resumen por banda\n")?;
    writeln!(s, "| Banda | Rango | Barridos | Piso medio | Frecuencias | Con grabación | Anomalías |")?;
    writeln!(s, "|---|---|---|---|---|---|---|")?;
    let mut secciones = Vec::new();
    for (nombre, vueltas, piso) in &barridos {
        let frecuencias = reg.frecuencias(nombre)?;
        let plan = cfg.planes.iter().find(|p| &p.nombre == nombre);
        let rango = plan.map_or("—".to_string(), |p| format!("{:.3}–{:.3} MHz", p.inicio_mhz, p.fin_mhz));
        writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} | {} |",
            nombre,
            rango,
            vueltas,
            piso.map_or("—".to_string(), |p| format!("{p:.1} dB")),
            frecuencias.len(),
            frecuencias.iter().filter(|f| f.grabaciones > 0).count(),
            reg.total_anomalias(nombre)?
        )?;
        secciones.push((nombre, *vueltas, plan, rango, frecuencias));
    }

    for (nombre, vueltas, plan, rango, frecuencias) in secciones {
        writeln!(s, "\n## {} — {} ({})\n", nombre, plan.map_or("plan que ya no está en bandas.toml", |p| p.titulo.as_str()), rango)?;
        if let Some(p) = plan {
            // Los servicios atribuidos que toca el plan, en orden.
            let mut servicios: Vec<&str> = Vec::new();
            for seg in atr.segmentos.iter().filter(|x| x.inicio_mhz < p.fin_mhz && x.fin_mhz > p.inicio_mhz) {
                if !servicios.contains(&seg.servicio.as_str()) {
                    servicios.push(&seg.servicio);
                }
            }
            if !servicios.is_empty() && servicios.len() <= 6 {
                writeln!(s, "Atribución: {}.\n", servicios.join("; "))?;
            }
        }
        if frecuencias.is_empty() {
            writeln!(s, "Sin señales en {vueltas} barridos.")?;
            continue;
        }
        writeln!(s, "| MHz | Servicio atribuido | Ancho | Qué parece | Vista | Presencia | Primera vez | Última vez | Pico máx. | Grabación |")?;
        writeln!(s, "|---|---|---|---|---|---|---|---|---|---|")?;
        for f in &frecuencias {
            let servicio = atr.de(f.hz as f64).map_or("—", |x| x.servicio.as_str());
            let presencia = match (f.primera_vuelta, f.ultima_vuelta) {
                (Some(a), Some(_)) if vueltas >= a => format!("{:.0} %", 100.0 * f.veces as f64 / (vueltas - a + 1) as f64),
                _ => "—".to_string(),
            };
            let parece = match &f.huella {
                Some(h) => h.clone(),
                None if f.intentos > 0 => format!("{} (no se dejó grabar: fugaz o espuria del receptor)", f.clase),
                None => format!("{} (sin grabar)", f.clase),
            };
            let grabacion = match &f.ultima_grabacion {
                Some(r) if f.grabaciones > 1 => format!("`{r}` (+{})", f.grabaciones - 1),
                Some(r) => format!("`{r}`"),
                None => "—".to_string(),
            };
            writeln!(
                s,
                "| {:.4} | {} | {} | {}{} | {} | {} | {} | {} | {:.1} dB (+{:.0}) | {} |",
                f.hz as f64 / 1e6,
                celda(servicio),
                khz(f.ancho_medido_hz.unwrap_or(f.ancho_hz)),
                celda(&parece),
                if f.ausente { " · **ausente**" } else { "" },
                f.veces,
                presencia,
                iso(f.primera_vez),
                iso(f.ultima_vez),
                f.pico_db,
                f.snr_db,
                grabacion
            )?;
        }
    }

    let anomalias = reg.anomalias(None, 50)?;
    writeln!(s, "\n## Anomalías recientes\n")?;
    if anomalias.is_empty() {
        writeln!(s, "Ninguna registrada.")?;
    } else {
        writeln!(s, "| Cuándo | Tipo | Banda | MHz | Servicio atribuido | Qué pasó |")?;
        writeln!(s, "|---|---|---|---|---|---|")?;
        for a in anomalias {
            writeln!(
                s,
                "| {} | {} | {} | {:.4} | {} | {} |",
                iso(a.ts),
                a.tipo,
                a.plan,
                a.hz as f64 / 1e6,
                celda(atr.de(a.hz as f64).map_or("—", |x| x.servicio.as_str())),
                celda(&a.detalle)
            )?;
        }
    }
    Ok(s)
}

/// Escribe `DIRECTORIO.md` en la carpeta de capturas (primero a un temporal, para no dejarlo a medias).
pub fn escribir(carpeta: &std::path::Path, texto: &str) -> Result<std::path::PathBuf> {
    escribir_en(carpeta, "DIRECTORIO.md", texto)
}

/// Escribe una tabla Markdown en la carpeta de capturas, sin dejarla a medias.
pub fn escribir_en(carpeta: &std::path::Path, nombre: &str, texto: &str) -> Result<std::path::PathBuf> {
    std::fs::create_dir_all(carpeta)?;
    let destino = carpeta.join(nombre);
    let temporal = carpeta.join(format!(".{nombre}.tmp"));
    std::fs::write(&temporal, texto)?;
    std::fs::rename(&temporal, &destino)?;
    Ok(destino)
}
