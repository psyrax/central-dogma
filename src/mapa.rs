//! Teselas de OpenStreetMap para poner un mapa debajo de la traza de un avión. Apagado de
//! fábrica (`dogma-web --mapa`): sin esa opción este módulo ni se construye.
//!
//! Las teselas las pide el deck y no el navegador: así la página sigue sin cargar nada de otros
//! orígenes y lo que sale a internet pasa por la misma puerta que los datos de vuelos (`curl`,
//! un anfitrión fijo, HTTPS, sin redirecciones, topes de tiempo y de tamaño).
//!
//! Se sigue la política de uso de teselas de OpenStreetMap
//! (<https://operations.osmfoundation.org/policies/tiles/>):
//! - la dirección exacta `https://tile.openstreetmap.org/{z}/{x}/{y}.png`;
//! - quién pregunta: el programa y su repositorio público;
//! - se guarda cada tesela y se respeta su `Cache-Control` (sin él, 7 días); al caducar se
//!   pregunta con su `ETag` y un 304 la renueva sin bajarla otra vez;
//! - nada de bajar por adelantado: solo la tesela que una página abierta pide en ese momento,
//!   hasta el zoom `Z_MAX`, de una en una y con tope por minuto;
//! - la atribución la pone la página, visible sobre el mapa.
//!
//! Lo que llega es de un desconocido: solo se guarda y se sirve si es un PNG de 256 × 256.

use crate::datos_vuelos::{candado, curl, Ritmo, Tropiezo};
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// El único anfitrión de teselas, tal como lo pide la política.
pub const ANFITRION: &str = "tile.openstreetmap.org";
/// Zoom que se sirve: del continente (3) a la colonia (13). Más cerca no hace falta para un
/// avión y es donde la política pide más cuidado.
pub const Z_MIN: u32 = 3;
pub const Z_MAX: u32 = 13;
/// Una tesela de verdad pesa de 1 a 60 kB.
const MAX_TESELA: usize = 512 << 10;
/// Sin `Cache-Control` que se entienda, lo mínimo que pide la política.
const VALE_MINIMO: i64 = 7 * 86_400;
const VALE_MAXIMO: i64 = 60 * 86_400;
pub const POR_MINUTO: usize = 60;
pub const TOPE_MB: u64 = 64;
const FIRMA_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// De dónde salen las teselas. Fuera de las pruebas solo existe `publico()`.
#[derive(Clone, Debug)]
pub struct Origen {
    raiz: String,
    protocolo: &'static str,
    tope: Duration,
}

impl Origen {
    pub fn publico() -> Origen {
        Origen { raiz: format!("https://{ANFITRION}"), protocolo: "https", tope: Duration::from_secs(8) }
    }

    /// Un servidor de teselas falso para las pruebas: solo en este mismo equipo.
    pub fn de_prueba(direccion: SocketAddr, tope: Duration) -> Result<Origen> {
        if !direccion.ip().is_loopback() {
            bail!("el origen de prueba solo puede estar en este equipo (127.0.0.1), no en {direccion}");
        }
        Ok(Origen { raiz: format!("http://{direccion}"), protocolo: "http", tope })
    }
}

pub struct Ajustes {
    pub origen: Origen,
    /// La caché de teselas: un archivo aparte, junto a la base del escáner.
    pub cache: PathBuf,
    pub programa: PathBuf,
    pub por_minuto: usize,
    pub fallos_para_descanso: u32,
    pub descanso: Duration,
    /// Lo más que ocupa la caché; al pasarse se borran las teselas que hace más que no se usan.
    pub tope_bytes: u64,
}

impl Ajustes {
    pub fn de_fabrica(base: &Path) -> Ajustes {
        Ajustes {
            origen: Origen::publico(),
            cache: ruta_cache(base),
            programa: PathBuf::from("curl"),
            por_minuto: POR_MINUTO,
            fallos_para_descanso: crate::datos_vuelos::FALLOS_PARA_DESCANSO,
            descanso: crate::datos_vuelos::DESCANSO,
            tope_bytes: TOPE_MB << 20,
        }
    }
}

pub fn ruta_cache(base: &Path) -> PathBuf {
    base.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join("mapa-teselas.db")
}

/// ¿Existe esa tesela? El zoom acotado y la columna y el renglón dentro de su zoom.
pub fn tesela_valida(z: u32, x: u32, y: u32) -> bool {
    (Z_MIN..=Z_MAX).contains(&z) && x < (1 << z) && y < (1 << z)
}

/// ¿Es una imagen PNG de 256 × 256? Se mira la firma y la cabecera IHDR, no el nombre ni el
/// tipo que diga el servidor.
pub fn es_tesela_png(b: &[u8]) -> bool {
    b.len() >= 33 && b.starts_with(FIRMA_PNG) && &b[12..16] == b"IHDR" && b[16..20] == 256u32.to_be_bytes() && b[20..24] == 256u32.to_be_bytes()
}

/// Segundos que dice `Cache-Control: max-age=N` (acotados); sin eso, los 7 días de la política.
fn vigencia(cache_control: Option<&str>) -> i64 {
    cache_control
        .and_then(|c| c.split(',').find_map(|p| p.trim().strip_prefix("max-age=")).and_then(|n| n.parse::<i64>().ok()))
        .map_or(VALE_MINIMO, |n| n.clamp(3_600, VALE_MAXIMO))
}

/// Un `ETag` que se puede devolver tal cual en una cabecera: corto y sin nada raro.
fn etag_limpio(texto: Option<&str>) -> Option<String> {
    texto.filter(|t| (3..=130).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"\"/-_.:+=".contains(&b))).map(String::from)
}

/// Por qué no hay tesela: el código HTTP que se le da al navegador y la explicación.
pub type SinTesela = (u16, String);

pub struct Mapa {
    aj: Ajustes,
    db: Mutex<Connection>,
    /// Una sola bajada a la vez; las demás peticiones esperan y suelen encontrarla ya guardada.
    turno: Mutex<()>,
    ritmo: Mutex<Ritmo>,
}

struct Guardada {
    vence: i64,
    etag: Option<String>,
    png: Vec<u8>,
}

impl Mapa {
    pub fn abrir(aj: Ajustes) -> Result<Mapa> {
        let db = Connection::open(&aj.cache).with_context(|| format!("no se pudo abrir la caché del mapa {}. Revisa los permisos de esa carpeta o arranca sin --mapa", aj.cache.display()))?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS teselas (z INTEGER NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, bajada INTEGER NOT NULL, vence INTEGER NOT NULL, usada INTEGER NOT NULL, etag TEXT, png BLOB NOT NULL, PRIMARY KEY (z, x, y))")
            .with_context(|| format!("la caché del mapa {} no se pudo preparar. Si está dañada, bórrala: se vuelve a llenar sola", aj.cache.display()))?;
        Ok(Mapa { aj, db: Mutex::new(db), turno: Mutex::new(()), ritmo: Mutex::new(Ritmo::default()) })
    }

    fn leer(&self, z: u32, x: u32, y: u32) -> Option<Guardada> {
        let ahora = crate::registro::ahora();
        let db = candado(&self.db);
        let (vence, usada, etag, png): (i64, i64, Option<String>, Vec<u8>) = db.query_row("SELECT vence, usada, etag, png FROM teselas WHERE z = ?1 AND x = ?2 AND y = ?3", [z, x, y], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?))).optional().ok()??;
        // Lo guardado está en disco: se le cree tan poco como a la red.
        if !es_tesela_png(&png) {
            return None;
        }
        // Cuándo se usó sirve para decidir qué borrar; con anotarlo una vez al día basta.
        if ahora - usada > 86_400 {
            let _ = db.execute("UPDATE teselas SET usada = ?4 WHERE z = ?1 AND x = ?2 AND y = ?3", params![z, x, y, ahora]);
        }
        Some(Guardada { vence, etag: etag_limpio(etag.as_deref()), png })
    }

    fn guardar(&self, z: u32, x: u32, y: u32, vence: i64, etag: Option<&str>, png: &[u8]) {
        let ahora = crate::registro::ahora();
        let db = candado(&self.db);
        let hecho = db.execute("INSERT OR REPLACE INTO teselas (z, x, y, bajada, vence, usada, etag, png) VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6, ?7)", params![z, x, y, ahora, vence, etag, png]).and_then(|_| {
            // Tope de disco: fuera las que hace más que nadie mira, hasta dejar un 10 % libre.
            let total: i64 = db.query_row("SELECT COALESCE(SUM(LENGTH(png)), 0) FROM teselas", [], |f| f.get(0))?;
            if total as u64 > self.aj.tope_bytes {
                let mut sobra = total - (self.aj.tope_bytes - self.aj.tope_bytes / 10) as i64;
                // La que se acaba de guardar se queda aunque el tope sea diminuto.
                let mut st = db.prepare("SELECT z, x, y, LENGTH(png) FROM teselas WHERE NOT (z = ?1 AND x = ?2 AND y = ?3) ORDER BY usada, bajada, rowid")?;
                let viejas: Vec<(u32, u32, u32, i64)> = st.query_map([z, x, y], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)))?.filter_map(|f| f.ok()).take_while(|f| {
                    let sigue = sobra > 0;
                    sobra -= f.3;
                    sigue
                }).collect();
                for (vz, vx, vy, _) in viejas {
                    db.execute("DELETE FROM teselas WHERE z = ?1 AND x = ?2 AND y = ?3", [vz, vx, vy])?;
                }
            }
            Ok(0)
        });
        if let Err(e) = hecho {
            eprintln!("dogma-web: no se pudo escribir en la caché del mapa ({e}). ¿Disco lleno o sin permisos en {}?", self.aj.cache.display());
        }
    }

    /// Una tesela: de la caché si está vigente; si no, se baja (o se renueva con su `ETag`).
    /// Si no se puede salir y hay una guardada aunque caducada, se sirve esa.
    pub fn tesela(&self, z: u32, x: u32, y: u32) -> std::result::Result<Vec<u8>, SinTesela> {
        if !tesela_valida(z, x, y) {
            return Err((404, "esa tesela no existe".into()));
        }
        let vigente = |g: &Guardada| g.vence > crate::registro::ahora();
        if let Some(g) = self.leer(z, x, y).filter(vigente) {
            return Ok(g.png);
        }
        let _turno = candado(&self.turno);
        // Mientras se esperaba el turno, otra petición pudo haberla bajado.
        let guardada = match self.leer(z, x, y) {
            Some(g) if vigente(&g) => return Ok(g.png),
            otra => otra,
        };
        match self.bajar(z, x, y, guardada.as_ref()) {
            Ok(png) => Ok(png),
            // Sin red, pero con una vieja: mejor que nada.
            Err(e) => guardada.map(|g| g.png).ok_or(e),
        }
    }

    fn bajar(&self, z: u32, x: u32, y: u32, vieja: Option<&Guardada>) -> std::result::Result<Vec<u8>, SinTesela> {
        candado(&self.ritmo).permiso(self.aj.por_minuto).map_err(|(_, m)| (503, m))?;
        let condicion = vieja.and_then(|g| g.etag.as_ref()).map(|e| format!("If-None-Match: {e}"));
        let cabeceras: Vec<&str> = std::iter::once("Accept: image/png").chain(condicion.as_deref()).collect();
        // La dirección: el anfitrión fijo y tres enteros ya comprobados contra su rango.
        let direccion = format!("{}/{z}/{x}/{y}.png", self.aj.origen.raiz);
        let anotar = |bien: bool, ya: bool| candado(&self.ritmo).anotar(bien, ya, self.aj.fallos_para_descanso, self.aj.descanso);
        let fallo = |ya: bool, codigo: u16, m: String| {
            anotar(false, ya);
            eprintln!("dogma-web: mapa: {m}");
            Err((codigo, m))
        };
        let r = match curl(&self.aj.programa, self.aj.origen.protocolo, self.aj.origen.tope, MAX_TESELA, &direccion, &cabeceras) {
            Ok(r) => r,
            Err(Tropiezo::SinCurl) => return Err((503, "falta el programa curl en el deck. Instálalo: sudo apt install curl".into())),
            Err(Tropiezo::Red(m)) => return fallo(false, 503, m),
        };
        let vence = crate::registro::ahora() + vigencia(r.cabecera("cache-control"));
        match (r.codigo, vieja) {
            (200, _) if es_tesela_png(&r.cuerpo) => {
                anotar(true, false);
                self.guardar(z, x, y, vence, etag_limpio(r.cabecera("etag")).as_deref(), &r.cuerpo);
                Ok(r.cuerpo)
            }
            (304, Some(g)) => {
                anotar(true, false);
                self.guardar(z, x, y, vence, g.etag.as_deref(), &g.png);
                Ok(g.png.clone())
            }
            (200, _) => fallo(false, 503, "el servicio de teselas mandó algo que no es una imagen PNG de 256 × 256; se descartó".into()),
            // Que no exista una tesela no es un fallo del servicio.
            (404, _) => {
                anotar(true, false);
                Err((404, "el servicio de teselas no tiene esa tesela".into()))
            }
            (c @ (403 | 418 | 429), _) => fallo(true, 503, format!("el servicio de teselas contestó {c}: pide ir más despacio o bloqueó el acceso")),
            (c, _) => fallo(false, 503, format!("el servicio de teselas contestó {c}")),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn las_teselas_se_validan_contra_su_zoom() {
        assert!(tesela_valida(3, 7, 0) && tesela_valida(13, 8191, 8191));
        for (z, x, y) in [(2, 0, 0), (14, 0, 0), (3, 8, 0), (3, 0, 8), (13, 8192, 0), (40, 0, 0)] {
            assert!(!tesela_valida(z, x, y), "{z}/{x}/{y}");
        }
    }

    #[test]
    fn la_vigencia_sale_de_cache_control_y_sin_el_son_siete_dias() {
        assert_eq!(vigencia(None), 7 * 86_400);
        assert_eq!(vigencia(Some("public, max-age=1209600")), 14 * 86_400);
        assert_eq!(vigencia(Some("max-age=5")), 3_600, "ni tan corta que se martille");
        assert_eq!(vigencia(Some("max-age=999999999")), 60 * 86_400);
        assert_eq!(vigencia(Some("no-store")), 7 * 86_400);
    }

    #[test]
    fn el_etag_solo_se_devuelve_si_es_inofensivo() {
        assert_eq!(etag_limpio(Some("\"abc123\"")).as_deref(), Some("\"abc123\""));
        assert_eq!(etag_limpio(Some("W/\"abc-1\"")).as_deref(), Some("W/\"abc-1\""));
        assert!(etag_limpio(Some("\"a\"\r\nX-Otra: 1")).is_none() && etag_limpio(Some("\"a b\"")).is_none() && etag_limpio(None).is_none());
    }

    #[test]
    fn solo_pasa_un_png_de_256() {
        let mut png = FIRMA_PNG.to_vec();
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&256u32.to_be_bytes());
        png.extend_from_slice(&256u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert!(es_tesela_png(&png));
        let mut otra = png.clone();
        otra[19] = 1; // 257 de ancho
        assert!(!es_tesela_png(&otra) && !es_tesela_png(b"<html>no</html>") && !es_tesela_png(&png[..20]) && !es_tesela_png(b"GIF89a"));
    }
}
