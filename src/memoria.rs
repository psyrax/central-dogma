//! Memoria de largo plazo y búsqueda del agente del deck.
//!
//! La memoria son notas en Markdown (`memoria/AAAA-MM.md`), que es el registro que se conserva.
//! La búsqueda es de texto completo (SQLite FTS5, orden BM25, sin distinguir acentos) sobre la
//! memoria y los documentos que se le indiquen, partidos por encabezado. El índice es desechable:
//! se rehace solo a partir de los archivos.

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Un trozo no pasa de esto; los apartados más largos se parten por párrafos.
const MAX_TROZO: usize = 1500;

pub struct Memoria {
    carpeta: PathBuf,
    db: Connection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hallazgo {
    pub ruta: String,
    /// El encabezado bajo el que está.
    pub titulo: String,
    pub fragmento: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Indexado {
    pub archivos: usize,
    /// Los que se leyeron de nuevo porque cambiaron o no estaban.
    pub actualizados: usize,
    pub quitados: usize,
    pub trozos: usize,
}

/// Parte un Markdown en (encabezado, texto). Lo que hay antes del primer encabezado va con el
/// nombre del archivo.
pub fn trozos(nombre: &str, texto: &str) -> Vec<(String, String)> {
    let mut salida: Vec<(String, String)> = Vec::new();
    let mut titulo = nombre.to_string();
    let mut actual = String::new();
    let mut en_codigo = false;
    let cerrar = |titulo: &str, actual: &mut String, salida: &mut Vec<(String, String)>| {
        let cuerpo = actual.trim();
        if !cuerpo.is_empty() {
            // Un apartado largo se parte por párrafos, sin cortar ninguno a la mitad si cabe.
            let mut parte = String::new();
            for parrafo in cuerpo.split("\n\n") {
                if !parte.is_empty() && parte.len() + parrafo.len() > MAX_TROZO {
                    salida.push((titulo.to_string(), std::mem::take(&mut parte)));
                }
                if !parte.is_empty() {
                    parte.push_str("\n\n");
                }
                parte.push_str(parrafo);
            }
            if !parte.trim().is_empty() {
                salida.push((titulo.to_string(), parte));
            }
        }
        actual.clear();
    };
    for linea in texto.lines() {
        if linea.trim_start().starts_with("```") {
            en_codigo = !en_codigo;
        }
        if !en_codigo && linea.starts_with('#') && linea.trim_start_matches('#').starts_with(' ') {
            cerrar(&titulo, &mut actual, &mut salida);
            titulo = linea.trim_start_matches('#').trim().to_string();
        } else {
            actual.push_str(linea);
            actual.push('\n');
        }
    }
    cerrar(&titulo, &mut actual, &mut salida);
    salida
}

/// Convierte lo que escribió una persona en una consulta de FTS5: cada palabra entre comillas,
/// unidas con OR. Así ningún signo de la pregunta se toma por sintaxis.
fn consulta_fts(texto: &str) -> Option<String> {
    let palabras: Vec<String> = texto
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| p.chars().count() >= 2)
        .map(|p| format!("\"{}\"", p.to_lowercase()))
        .collect();
    if palabras.is_empty() {
        None
    } else {
        Some(palabras.join(" OR "))
    }
}

fn archivos_md(carpeta: &Path, salida: &mut Vec<PathBuf>, fondo: usize) {
    let Ok(entradas) = std::fs::read_dir(carpeta) else { return };
    for e in entradas.flatten() {
        let ruta = e.path();
        let nombre = e.file_name().to_string_lossy().to_string();
        if nombre.starts_with('.') {
            continue;
        }
        // `metadata` sigue los enlaces: una carpeta enlazada también se recorre, con tope de fondo.
        match std::fs::metadata(&ruta) {
            Ok(m) if m.is_dir() && fondo > 0 => archivos_md(&ruta, salida, fondo - 1),
            Ok(m) if m.is_file() && nombre.to_lowercase().ends_with(".md") => salida.push(ruta),
            _ => {}
        }
    }
}

impl Memoria {
    /// Abre (o crea) la memoria en `carpeta`: notas en `carpeta/memoria`, índice en `carpeta/.indice.db`.
    pub fn abrir(carpeta: &Path) -> Result<Self> {
        std::fs::create_dir_all(carpeta.join("memoria")).with_context(|| format!("no se pudo crear {}/memoria", carpeta.display()))?;
        let indice = carpeta.join(".indice.db");
        let db = match Self::preparar(&indice) {
            Ok(db) => db,
            Err(_) => {
                // El índice no guarda nada propio: si está dañado se tira y se rehace.
                let _ = std::fs::remove_file(&indice);
                Self::preparar(&indice).with_context(|| format!("no se pudo crear el índice {}. Revisa permisos y espacio", indice.display()))?
            }
        };
        Ok(Memoria { carpeta: carpeta.to_path_buf(), db })
    }

    fn preparar(indice: &Path) -> Result<Connection> {
        let db = Connection::open(indice)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS archivos (ruta TEXT PRIMARY KEY, mtime INTEGER NOT NULL, tam INTEGER NOT NULL);
             CREATE VIRTUAL TABLE IF NOT EXISTS trozos USING fts5(ruta UNINDEXED, titulo, texto, tokenize = 'unicode61 remove_diacritics 2');",
        )?;
        // Lectura de prueba: un archivo que no es una base falla aquí y no más tarde.
        db.query_row("SELECT COUNT(*) FROM archivos", [], |f| f.get::<_, i64>(0))?;
        Ok(db)
    }

    pub fn carpeta_notas(&self) -> PathBuf {
        self.carpeta.join("memoria")
    }

    /// Agrega una nota fechada al archivo del mes. Nunca reescribe lo anterior.
    pub fn recordar(&mut self, texto: &str, etiqueta: &str, ts: i64) -> Result<PathBuf> {
        let texto = texto.trim();
        if texto.is_empty() {
            anyhow::bail!("no hay nada que recordar: pasa el texto, p. ej.: deck recordar \"la antena discone va en el puerto de arriba\"");
        }
        let fecha = crate::captura::iso(ts);
        let ruta = self.carpeta_notas().join(format!("{}.md", &fecha[..7]));
        let nuevo = !ruta.exists();
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&ruta).with_context(|| format!("no se pudo escribir {}", ruta.display()))?;
        if nuevo {
            writeln!(f, "# Memoria del deck — {}\n", &fecha[..7])?;
        }
        let etiqueta: String = etiqueta.chars().filter(|c| !c.is_control() && *c != '#').collect();
        let cabeza = if etiqueta.trim().is_empty() { fecha.clone() } else { format!("{fecha} · {}", etiqueta.trim()) };
        // Un «#» al inicio de una línea del texto abriría otra nota: se desarma.
        let cuerpo: Vec<String> = texto.lines().map(|l| if l.starts_with('#') { format!("\\{l}") } else { l.to_string() }).collect();
        writeln!(f, "## {cabeza}\n\n{}\n", cuerpo.join("\n"))?;
        Ok(ruta)
    }

    /// Pone el índice al día con las notas y con los `.md` de `fuentes` (carpetas o archivos).
    /// Solo relee lo que cambió de fecha o tamaño; lo que ya no existe se quita.
    pub fn indexar(&mut self, fuentes: &[PathBuf]) -> Result<Indexado> {
        let mut rutas = Vec::new();
        archivos_md(&self.carpeta_notas(), &mut rutas, 2);
        for f in fuentes {
            if f.is_file() {
                rutas.push(f.clone());
            } else {
                archivos_md(f, &mut rutas, 4);
            }
        }
        rutas.sort();
        rutas.dedup();
        let mut r = Indexado { archivos: rutas.len(), ..Default::default() };
        let tx = self.db.transaction()?;
        let conocidos: Vec<String> = {
            let mut q = tx.prepare("SELECT ruta FROM archivos")?;
            let filas = q.query_map([], |f| f.get(0))?;
            filas.collect::<rusqlite::Result<_>>()?
        };
        let vigentes: std::collections::HashSet<String> = rutas.iter().map(|p| p.to_string_lossy().to_string()).collect();
        for viejo in conocidos.iter().filter(|c| !vigentes.contains(*c)) {
            tx.execute("DELETE FROM trozos WHERE ruta = ?1", [viejo])?;
            tx.execute("DELETE FROM archivos WHERE ruta = ?1", [viejo])?;
            r.quitados += 1;
        }
        for ruta in &rutas {
            let Ok(meta) = std::fs::metadata(ruta) else { continue };
            let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64);
            let tam = meta.len() as i64;
            let clave = ruta.to_string_lossy().to_string();
            let igual: bool = tx
                .query_row("SELECT mtime = ?2 AND tam = ?3 FROM archivos WHERE ruta = ?1", params![clave, mtime, tam], |f| f.get(0))
                .unwrap_or(false);
            if igual {
                continue;
            }
            // Un archivo ilegible (binario, sin permiso) se salta; no detiene a los demás.
            let Ok(texto) = std::fs::read_to_string(ruta) else { continue };
            tx.execute("DELETE FROM trozos WHERE ruta = ?1", [&clave])?;
            let nombre = ruta.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for (titulo, cuerpo) in trozos(&nombre, &texto) {
                tx.execute("INSERT INTO trozos (ruta, titulo, texto) VALUES (?1, ?2, ?3)", params![clave, titulo, cuerpo])?;
            }
            tx.execute("INSERT OR REPLACE INTO archivos (ruta, mtime, tam) VALUES (?1, ?2, ?3)", params![clave, mtime, tam])?;
            r.actualizados += 1;
        }
        r.trozos = tx.query_row("SELECT COUNT(*) FROM trozos", [], |f| f.get::<_, i64>(0))? as usize;
        tx.commit()?;
        Ok(r)
    }

    /// Los trozos que mejor responden a la consulta. Vacío si no hay nada: nunca inventa.
    pub fn buscar(&self, consulta: &str, limite: usize) -> Result<Vec<Hallazgo>> {
        let Some(fts) = consulta_fts(consulta) else { return Ok(Vec::new()) };
        // El encabezado pesa más que el cuerpo.
        let mut q = self.db.prepare(
            "SELECT ruta, titulo, snippet(trozos, 2, '', '', ' … ', 48) FROM trozos WHERE trozos MATCH ?1
             ORDER BY bm25(trozos, 0.0, 4.0, 1.0) LIMIT ?2",
        )?;
        let filas = q.query_map(params![fts, limite.clamp(1, 50) as i64], |f| {
            Ok(Hallazgo { ruta: f.get(0)?, titulo: f.get(1)?, fragmento: f.get::<_, String>(2)?.split_whitespace().collect::<Vec<_>>().join(" ") })
        })?;
        Ok(filas.collect::<rusqlite::Result<_>>()?)
    }

    /// Las últimas notas de la memoria (encabezado, texto), de la más nueva a la más vieja.
    pub fn recientes(&self, limite: usize) -> Result<Vec<(String, String)>> {
        let mut meses = Vec::new();
        archivos_md(&self.carpeta_notas(), &mut meses, 0);
        meses.sort();
        let mut notas = Vec::new();
        for mes in meses.iter().rev() {
            let Ok(texto) = std::fs::read_to_string(mes) else { continue };
            let nombre = mes.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // Dentro del mes van en orden de escritura: se toman del final. Lo que hay antes de la
            // primera nota (el título del archivo) no es una nota.
            let mut del_mes: Vec<(String, String)> = trozos(&nombre, &texto).into_iter().filter(|(t, _)| *t != nombre && !t.starts_with("Memoria del deck")).collect();
            del_mes.reverse();
            notas.extend(del_mes);
            if notas.len() >= limite {
                break;
            }
        }
        notas.truncate(limite);
        Ok(notas)
    }
}
