//! Lo que pasa después de barrer un plan: se guarda lo visto, se compara contra la historia del
//! plan para avisar de anomalías, y se graba un segmento de cada canal que no tenía grabación.

use crate::atribuciones::Atribuciones;
use crate::bandas::{Config, Plan};
use crate::barrido::{EspectroBanda, Geometria};
use crate::captura::{capturar, escribir_sigmf, Resultado};
use crate::detector::Contacto;
use crate::fuente::FuenteIq;
use crate::registro::{Registro, Resumen};
use anyhow::Result;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub struct Contexto<'a> {
    pub cfg: &'a Config,
    pub atribuciones: &'a Atribuciones,
    /// Carpeta de las grabaciones.
    pub capturas: &'a Path,
    /// Nombre del receptor, para los metadatos.
    pub equipo: &'a str,
    /// Ganancia con la que se barrió el plan, si se conoce: las potencias se guardan referidas a ella.
    pub ganancia_db: Option<f64>,
}

#[derive(Debug)]
pub struct Informe {
    pub resumen: Resumen,
    /// Líneas para mostrar: anomalías y grabaciones.
    pub avisos: Vec<String>,
    pub grabadas: usize,
    pub anomalias: usize,
    /// Hubo algo que amerita regenerar el directorio.
    pub novedades: bool,
}

fn mhz(hz: f64) -> String {
    format!("{:.4} MHz", hz / 1e6)
}

/// `fuente`: con qué grabar (None = no se puede resintonizar, no se graba).
/// `cupo`: grabaciones que todavía se permiten en esta vuelta; se descuenta aquí.
/// `parar`: si se enciende (Ctrl-C), no se empiezan más grabaciones.
#[allow(clippy::too_many_arguments)]
pub fn tras_barrido(
    registro: &Mutex<Registro>,
    mut fuente: Option<&mut dyn FuenteIq>,
    plan: &Plan,
    geometria: &Geometria,
    espectro: &EspectroBanda,
    contactos: &[(Contacto, &str)],
    ctx: &Contexto,
    posicion: Option<(f64, f64)>,
    cupo: &mut usize,
    ts: i64,
    parar: &AtomicBool,
) -> Result<Informe> {
    let reg = || registro.lock().unwrap_or_else(|e| e.into_inner());
    let (resumen, altas, vuelta) = reg().guardar_con_ganancia(&plan.nombre, plan.paso_hz(), ts, contactos, posicion, ctx.ganancia_db)?;
    let mut informe = Informe { novedades: resumen.nuevos > 0, resumen, avisos: vec![], grabadas: 0, anomalias: 0 };
    let an = &ctx.cfg.anomalias;
    let anomalia = |informe: &mut Informe, tipo: &str, hz: f64, detalle: String| -> Result<()> {
        reg().anomalia(ts, tipo, &plan.nombre, hz, &detalle, posicion)?;
        informe.avisos.push(format!("ANOMALÍA [{tipo}] {} — {detalle}", mhz(hz)));
        informe.anomalias += 1;
        informe.novedades = true;
        Ok(())
    };

    if an.activo {
        for a in &altas {
            let c = &contactos[a.indice].0;
            if a.nuevo && vuelta > an.aprendizaje && c.snr_db as f64 >= ctx.cfg.deteccion.umbral_db as f64 + an.margen_db {
                anomalia(
                    &mut informe,
                    "nueva",
                    a.canal_hz as f64,
                    format!("señal nueva de {:.1} kHz y +{:.0} dB en un canal vacío durante {} barridos", c.ancho_hz / 1e3, c.snr_db, vuelta - 1),
                )?;
            } else if let Some(previo) = a.pico_previo_db.filter(|p| a.veces > an.aprendizaje && c.pico_db as f64 >= p + an.potencia_db) {
                anomalia(
                    &mut informe,
                    "potencia",
                    a.canal_hz as f64,
                    format!("llegó {:.0} dB más fuerte que su máximo en {} avistamientos", c.pico_db as f64 - previo, a.veces - 1),
                )?;
            }
        }
        // El piso es el mismo para todos los bins de un salto: basta el primero de cada uno.
        // Si sube en varios saltos a la vez es un solo suceso: se avisa una vez, con el tramo completo.
        let mut subidas: Vec<(f64, f64)> = Vec::new();
        for (k, centro) in geometria.centros.iter().enumerate() {
            let Some(piso) = espectro.piso_db.get(k * geometria.utiles) else { break };
            if let Some(db) = reg().piso(&plan.nombre, *centro, *piso as f64, an.aprendizaje, an.piso_db)? {
                subidas.push((*centro, db));
            }
        }
        if let (Some(primera), Some(ultima)) = (subidas.first(), subidas.last()) {
            let medio = geometria.utiles as f64 * geometria.bin_hz / 2.0;
            let maxima = subidas.iter().map(|s| s.1).fold(f64::MIN, f64::max);
            anomalia(
                &mut informe,
                "piso",
                subidas.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(primera.0, |s| s.0),
                format!(
                    "el piso de ruido subió hasta {maxima:.1} dB sobre su media en {} de {} tramos, entre {:.3} y {:.3} MHz",
                    subidas.len(),
                    geometria.centros.len(),
                    (primera.0 - medio) / 1e6,
                    (ultima.0 + medio) / 1e6
                ),
            )?;
        }
        let ausentes = reg().ausentes(&plan.nombre, vuelta, an.aprendizaje, an.presencia, an.ausencia)?;
        for (hz, veces, presencia) in ausentes {
            anomalia(
                &mut informe,
                "ausencia",
                hz as f64,
                format!("señal habitual (vista {veces} veces, {:.0} % de los barridos) lleva {} barridos sin aparecer", presencia * 100.0, an.ausencia),
            )?;
        }
    }

    let g = &ctx.cfg.grabacion;
    if !(g.activo && plan.grabar) {
        return Ok(informe);
    }
    let Some(fuente) = fuente.as_mut() else { return Ok(informe) };
    // Los más fuertes primero: son los que más probablemente sigan ahí al resintonizar.
    let mut pendientes: Vec<_> = altas.iter().filter(|a| a.sin_grabar && a.intentos < g.intentos).collect();
    pendientes.sort_by(|a, b| contactos[b.indice].0.snr_db.total_cmp(&contactos[a.indice].0.snr_db));
    // Lo grabado en este barrido: (orilla baja, orilla alta, centro, ancho, huella).
    let mut hechas: Vec<(f64, f64, f64, f64, String)> = Vec::new();
    for a in pendientes {
        // Una señal ancha puede abrir varios contactos: si este canal cae dentro de una que se
        // acaba de grabar, es la misma señal y no se graba dos veces.
        let centro = contactos[a.indice].0.centro_hz;
        if let Some((_, _, hz, ancho, clase)) = hechas.iter().find(|h| centro >= h.0 && centro <= h.1) {
            reg().anotar_parte(a.id, &format!("parte de la señal de {} ({clase})", mhz(*hz)), *ancho)?;
            continue;
        }
        // Ctrl-C: no se empieza otra grabación de 2 s.
        if *cupo == 0 || parar.load(Ordering::Relaxed) {
            break;
        }
        let usados_mb = reg().bytes_grabados()? as f64 / 1e6;
        if usados_mb >= g.max_mb {
            informe.avisos.push(format!(
                "SIN GRABACIÓN: las grabaciones ya ocupan {usados_mb:.0} MB (tope {:.0}). Libera espacio en {} o sube grabacion.max_mb",
                g.max_mb,
                ctx.capturas.display()
            ));
            break;
        }
        *cupo -= 1;
        let c = &contactos[a.indice].0;
        match capturar(&mut **fuente, c.centro_hz, c.ancho_hz, g, ctx.cfg.deteccion.umbral_db, Some(c.pico_db - c.snr_db))? {
            Resultado::Fugaz => {
                reg().anotar_intento(a.id)?;
                informe.avisos.push(format!(
                    "fugaz      {} — ya no estaba al resintonizar (intento {} de {}){}",
                    mhz(c.centro_hz),
                    a.intentos + 1,
                    g.intentos,
                    if a.intentos + 1 >= g.intentos { "; si siempre pasa, suele ser una espuria del receptor, que se mueve al resintonizar" } else { "" }
                ));
            }
            Resultado::Grabada(mut cap) => {
                // Una portadora fija justo en un múltiplo del cristal del receptor viene del receptor.
                if cap.huella.clase == "portadora fija" {
                    if let Some(n) = ctx.cfg.radio.multiplo_del_cristal(cap.frecuencia_hz) {
                        cap.huella.clase = format!(
                            "portadora fija ({n} × {} MHz: espuria del cristal del receptor)",
                            ctx.cfg.radio.cristal_mhz.unwrap_or_default()
                        );
                    }
                }
                match escribir_sigmf(ctx.capturas, &plan.nombre, a.canal_hz as f64, &cap, ts, posicion, ctx.equipo) {
                Err(e) => {
                    informe.avisos.push(format!("SIN GRABACIÓN: {e:#}. El barrido sigue."));
                    break;
                }
                Ok((ruta, bytes)) => {
                    reg().anotar_grabacion(a.id, ts, &ruta.to_string_lossy(), &cap, bytes)?;
                    let medio = cap.medida.ancho_hz / 2.0;
                    hechas.push((cap.frecuencia_hz - medio, cap.frecuencia_hz + medio, cap.frecuencia_hz, cap.medida.ancho_hz, cap.huella.clase.clone()));
                    informe.grabadas += 1;
                    informe.novedades = true;
                    informe.avisos.push(format!(
                        "grabada    {} — {:.1} kHz de ancho, +{:.0} dB, {} → {} ({:.1} s a {:.0} kS/s{})",
                        mhz(cap.frecuencia_hz),
                        cap.medida.ancho_hz / 1e3,
                        cap.medida.snr_db,
                        cap.huella.clase,
                        ruta.display(),
                        cap.segundos(),
                        cap.tasa_hz / 1e3,
                        if cap.ensanches > 0 { ", vista ensanchada" } else { "" }
                    ));
                    if an.activo {
                        if cap.medida.toca_orilla {
                            anomalia(
                                &mut informe,
                                "ancha",
                                cap.frecuencia_hz,
                                format!("ocupa al menos {:.0} kHz: no cabe en lo que ve el receptor", cap.medida.ancho_hz / 1e3),
                            )?;
                        } else if let Some(porque) = ctx.atribuciones.fuera_de_perfil(cap.frecuencia_hz, cap.medida.ancho_hz) {
                            anomalia(&mut informe, "perfil", cap.frecuencia_hz, porque)?;
                        }
                    }
                }
            }}
        }
    }
    Ok(informe)
}
