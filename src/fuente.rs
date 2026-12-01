//! Fuentes de muestras IQ: sintética (pruebas), archivo (reproducción) y radio real (SoapySDR).
//! Ninguna transmite: la interfaz solo sabe sintonizar y leer.

use anyhow::{bail, Context, Result};
use num_complex::Complex32;
use std::io::Read;

pub trait FuenteIq {
    fn nombre(&self) -> String;
    fn tasa(&self) -> f64;
    /// Sintoniza y deja la fuente lista para leer muestras ya asentadas en esa frecuencia.
    fn sintonizar(&mut self, hz: f64) -> Result<()>;
    /// Llena `buf` completo o devuelve error.
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()>;
    /// Ganancias que ofrece el sintonizador, en dB y de menor a mayor. Vacía = esta fuente no
    /// tiene ganancia que ajustar (sintética, captura) y `fijar_ganancia` no hace nada.
    fn ganancias(&self) -> Vec<f64> {
        Vec::new()
    }
    /// Fija la ganancia (`None` = el control automático del chip) y deja la fuente asentada.
    /// Toda la decisión de cuál poner vive en `ganancia.rs`; aquí solo se obedece.
    fn fijar_ganancia(&mut self, _db: Option<f64>) -> Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------- sintética

/// Un emisor simulado. `db` es su potencia respecto a la potencia total del ruido (0 dB).
#[derive(Debug, Clone)]
pub struct Emisor {
    pub hz: f64,
    pub db: f64,
    /// 0 = portadora pura. Mayor que 0 = FM con esta desviación y un tono modulador de 1 kHz.
    pub desviacion_hz: f64,
}

/// Ruido gaussiano de potencia 1 más emisores. Determinista: misma semilla, mismas muestras.
pub struct Sintetica {
    tasa: f64,
    centro: f64,
    emisores: Vec<Emisor>,
    t: u64,
    rng: u64,
    ruido: bool,
    /// Amplitud del ruido (1 = potencia 1 por muestra).
    amplitud_ruido: f64,
    /// (periodo en segundos, fracción encendida): los emisores transmiten a ráfagas.
    pulsos: Option<(f64, f64)>,
    /// Estaciones de FM de radiodifusión con RDS (para probar el RDS en vivo sin radio).
    con_rds: Vec<EstacionRds>,
}

/// Una estación de FM inventada: tono de 1 kHz, piloto de 19 kHz y la subportadora de 57 kHz
/// con un ciclo de grupos RDS que se repite. Solo existe dentro de la fuente sintética.
#[derive(Debug, Clone)]
pub struct EstacionRds {
    pub hz: f64,
    pub db: f64,
    /// Signo de cada bit ya con la codificación diferencial (un 1 cambia el signo).
    signos: Vec<f64>,
    fase: f64,
}

impl EstacionRds {
    /// `bits`: un ciclo de grupos (p. ej. `rds::ciclo_de_prueba`).
    pub fn nueva(hz: f64, db: f64, bits: &[bool]) -> Self {
        let mut signo = 1.0;
        let signos = bits
            .iter()
            .map(|b| {
                if *b {
                    signo = -signo;
                }
                signo
            })
            .collect();
        EstacionRds { hz, db, signos, fase: 0.0 }
    }
}

impl Sintetica {
    pub fn nueva(tasa: f64, emisores: Vec<Emisor>, semilla: u64) -> Self {
        Sintetica { tasa, centro: 0.0, emisores, t: 0, rng: semilla.max(1), ruido: true, amplitud_ruido: 1.0, pulsos: None, con_rds: Vec::new() }
    }

    /// Agrega una estación de FM con RDS.
    pub fn con_rds(mut self, e: EstacionRds) -> Self {
        self.con_rds.push(e);
        self
    }

    /// Sube o baja el ruido de fondo estos dB respecto a la potencia 1.
    pub fn con_ruido_db(mut self, db: f64) -> Self {
        self.amplitud_ruido = 10f64.powf(db / 20.0);
        self
    }

    /// Los emisores transmiten a ráfagas: encendidos `ciclo` (0–1) de cada `periodo_s`.
    pub fn con_pulsos(mut self, periodo_s: f64, ciclo: f64) -> Self {
        self.pulsos = Some((periodo_s, ciclo));
        self
    }

    fn uniforme(&mut self) -> f64 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let x = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

impl FuenteIq for Sintetica {
    fn nombre(&self) -> String {
        format!("sintética ({} emisores)", self.emisores.len() + self.con_rds.len())
    }
    fn tasa(&self) -> f64 {
        self.tasa
    }
    fn sintonizar(&mut self, hz: f64) -> Result<()> {
        self.centro = hz;
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
        use std::f64::consts::TAU;
        let visibles: Vec<(f64, f64, f64)> = self
            .emisores
            .iter()
            .filter(|e| (e.hz - self.centro).abs() < self.tasa / 2.0)
            .map(|e| (e.hz - self.centro, 10f64.powf(e.db / 20.0), e.desviacion_hz))
            .collect();
        for m in buf.iter_mut() {
            let seg = self.t as f64 / self.tasa;
            let (mut re, mut im) = (0.0f64, 0.0f64);
            if self.ruido {
                // Box-Muller; cada componente con varianza 1/2 para potencia total 1.
                let r = (-self.uniforme().ln()).sqrt();
                let a = TAU * self.uniforme();
                re += self.amplitud_ruido * r * a.cos();
                im += self.amplitud_ruido * r * a.sin();
            }
            if self.pulsos.is_some_and(|(periodo, ciclo)| (seg / periodo).fract() >= ciclo) {
                *m = Complex32::new(re as f32, im as f32);
                self.t += 1;
                continue;
            }
            for (off, amp, desv) in &visibles {
                let mut fase = TAU * off * seg;
                if *desv > 0.0 {
                    fase += (desv / 1000.0) * (TAU * 1000.0 * seg).sin();
                }
                re += amp * fase.cos();
                im += amp * fase.sin();
            }
            for e in self.con_rds.iter_mut() {
                let off = e.hz - self.centro;
                if off.abs() >= self.tasa / 2.0 || e.signos.is_empty() {
                    continue;
                }
                // Cada bit (1187.5 por segundo) va en dos mitades de signo contrario.
                let medio = (seg * crate::rds::BITS_POR_SEGUNDO * 2.0) as usize;
                let signo = e.signos[(medio / 2) % e.signos.len()] * if medio % 2 == 0 { 1.0 } else { -1.0 };
                let mpx = 0.35 * (TAU * 1000.0 * seg).sin() + 0.09 * (TAU * 19_000.0 * seg).sin() + 0.04 * signo * (TAU * 57_000.0 * seg).sin();
                e.fase = (e.fase + TAU * 75_000.0 * mpx / self.tasa) % TAU;
                let angulo = TAU * off * seg + e.fase;
                let amp = 10f64.powf(e.db / 20.0);
                re += amp * angulo.cos();
                im += amp * angulo.sin();
            }
            *m = Complex32::new(re as f32, im as f32);
            self.t += 1;
        }
        Ok(())
    }
}

// ----------------------------------------------------------------- modulada

/// Ruido más un emisor de FM angosta que transmite un sonido dado, una sola vez: la portadora
/// dura lo que dura el sonido y después solo queda ruido. Es para probar sin radio todo lo que
/// va del aire al sonido (pruebas y `dogma --alerta-prueba`). No transmite nada.
pub struct Modulada {
    tasa: f64,
    centro: f64,
    hz: f64,
    amplitud: f64,
    desviacion_hz: f64,
    sonido: Vec<f32>,
    tasa_sonido: f64,
    t: u64,
    fase: f64,
    ruido: Sintetica,
}

impl Modulada {
    /// `db`: potencia de la portadora respecto a la potencia total del ruido. `sonido` va de −1 a 1.
    pub fn nueva(tasa: f64, hz: f64, db: f64, sonido: Vec<f32>, tasa_sonido: f64, semilla: u64) -> Self {
        Modulada { tasa, centro: 0.0, hz, amplitud: 10f64.powf(db / 20.0), desviacion_hz: 5_000.0, sonido, tasa_sonido, t: 0, fase: 0.0, ruido: Sintetica::nueva(tasa, Vec::new(), semilla) }
    }

    /// Segundos que dura la transmisión.
    pub fn segundos(&self) -> f64 {
        self.sonido.len() as f64 / self.tasa_sonido
    }
}

impl FuenteIq for Modulada {
    fn nombre(&self) -> String {
        format!("sintética (FM angosta en {:.3} MHz, {:.0} s)", self.hz / 1e6, self.segundos())
    }
    fn tasa(&self) -> f64 {
        self.tasa
    }
    fn sintonizar(&mut self, hz: f64) -> Result<()> {
        self.centro = hz;
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
        use std::f64::consts::TAU;
        self.ruido.leer(buf)?;
        let desfase = self.hz - self.centro;
        if desfase.abs() >= self.tasa / 2.0 {
            self.t += buf.len() as u64;
            return Ok(());
        }
        for m in buf.iter_mut() {
            let pos = self.t as f64 * self.tasa_sonido / self.tasa;
            let i = pos as usize;
            if i + 1 < self.sonido.len() {
                let x = self.sonido[i] as f64 + (self.sonido[i + 1] - self.sonido[i]) as f64 * pos.fract();
                self.fase = (self.fase + TAU * self.desviacion_hz * x / self.tasa) % TAU;
                let angulo = TAU * desfase * (self.t as f64 / self.tasa) + self.fase;
                *m += Complex32::new((self.amplitud * angulo.cos()) as f32, (self.amplitud * angulo.sin()) as f32);
            }
            self.t += 1;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ archivo

/// Reproduce una captura en el formato de `rtl_sdr` (u8 intercalado I,Q).
/// La captura tiene una sola frecuencia central: sintonizar otra es un error.
pub struct ArchivoIq {
    ruta: String,
    lector: std::io::BufReader<std::fs::File>,
    tasa: f64,
    centro: f64,
}

impl ArchivoIq {
    pub fn abrir(ruta: &str, tasa: f64, centro: f64) -> Result<Self> {
        let f = std::fs::File::open(ruta).with_context(|| format!("no se pudo abrir la captura {ruta}"))?;
        if f.metadata()?.len() == 0 {
            bail!("la captura {ruta} está vacía: vuelve a grabarla con rtl_sdr");
        }
        Ok(ArchivoIq { ruta: ruta.into(), lector: std::io::BufReader::new(f), tasa, centro })
    }
    pub fn centro(&self) -> f64 {
        self.centro
    }
}

impl FuenteIq for ArchivoIq {
    fn nombre(&self) -> String {
        format!("archivo {}", self.ruta)
    }
    fn tasa(&self) -> f64 {
        self.tasa
    }
    fn sintonizar(&mut self, hz: f64) -> Result<()> {
        if (hz - self.centro).abs() > 1.0 {
            bail!("la captura está centrada en {:.4} MHz y no se puede resintonizar a {:.4} MHz", self.centro / 1e6, hz / 1e6);
        }
        Ok(())
    }
    fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
        let mut crudo = vec![0u8; buf.len() * 2];
        self.lector
            .read_exact(&mut crudo)
            .with_context(|| format!("la captura {} se acabó: es más corta que lo que pide el barrido", self.ruta))?;
        for (m, par) in buf.iter_mut().zip(crudo.chunks_exact(2)) {
            *m = Complex32::new((par[0] as f32 - 127.5) / 127.5, (par[1] as f32 - 127.5) / 127.5);
        }
        Ok(())
    }
}

// ------------------------------------------------------------ soltar con tope

/// Cuánto se espera a que el receptor suelte el USB al cerrarse.
pub const TOPE_SOLTAR: std::time::Duration = std::time::Duration::from_secs(5);

/// Suelta `cosa` en un hilo aparte y espera a lo más `tope`. Devuelve `true` si soltó a tiempo.
/// Si no, el hilo se abandona (con `cosa` dentro) y quien llamó sigue: es mejor dejar un hilo
/// colgado que un motor congelado. Visto el 2026-11-30 en la Pi 4: `SoapySDRDevice_deactivateStream`
/// esperó para siempre al hilo de `rtlsdr_read_async`, atorado en libusb, y el escáner se quedó
/// 40 min quieto. Lo que queda atorado lo destraba el reinicio USB de la escala de recuperación.
pub fn soltar_con_tope<T: Send + 'static>(cosa: T, tope: std::time::Duration) -> bool {
    let (listo, espera) = std::sync::mpsc::channel::<()>();
    let hilo = std::thread::Builder::new().name("dogma:soltar".into()).spawn(move || {
        drop(cosa);
        let _ = listo.send(());
    });
    match hilo {
        Ok(_) => espera.recv_timeout(tope).is_ok(),
        // Sin hilo no hay cómo poner tope: se suelta aquí, como antes.
        Err(_) => true,
    }
}

// -------------------------------------------------------------------- radio

#[cfg(feature = "soapy")]
pub use radio::Soapy;

#[cfg(feature = "soapy")]
mod radio {
    use super::FuenteIq;
    use anyhow::{anyhow, bail, Result};
    use num_complex::Complex32;
    use soapysdr::Direction::Rx;

    /// Receptor por SoapySDR. Solo abre flujo de recepción.
    pub struct Soapy {
        // El flujo va primero: Rust suelta los campos en orden y debe cerrarse antes que el equipo.
        // Los dos se sueltan a mano, con tope (ver `Drop` y `soltar_con_tope`).
        flujo: std::mem::ManuallyDrop<soapysdr::RxStream<Complex32>>,
        dev: std::mem::ManuallyDrop<soapysdr::Device>,
        tasa: f64,
        descarte: Vec<Complex32>,
        etiqueta: String,
        ganancia_db: Option<f64>,
    }

    impl Soapy {
        pub fn abrir(args: &str, tasa: f64, ganancia_db: Option<f64>, asentamiento_ms: f64) -> Result<Self> {
            let dev = soapysdr::Device::new(args).map_err(|e| {
                anyhow!(
                    "SIN RADIO: no se pudo abrir «{args}» ({e}).\n  \
                     · ¿Está conectado? Revisa con: lsusb | grep -i rtl\n  \
                     · Si el kernel lo tomó como TV: sudo modprobe -r dvb_usb_rtl28xxu\n  \
                     · Si otro programa lo tiene (rtl_433, dump1090, rtl_power), ciérralo"
                )
            })?;
            dev.set_sample_rate(Rx, 0, tasa)?;
            let real = dev.sample_rate(Rx, 0)?;
            if (real - tasa).abs() > 1.0 {
                bail!("el radio no acepta {tasa} muestras/s (dio {real}). Cambia radio.tasa_hz en bandas.toml");
            }
            match ganancia_db {
                Some(g) => {
                    dev.set_gain_mode(Rx, 0, false)?;
                    dev.set_gain(Rx, 0, g)?;
                }
                None => dev.set_gain_mode(Rx, 0, true)?,
            }
            // Búferes chicos (16384 bytes = 4 ms a 2.048 MS/s). Con los de fábrica (~64 ms) el primer
            // búfer tras resintonizar trae casi todo de la frecuencia ANTERIOR, y un descarte corto
            // dejaba cada salto leyendo el espectro del salto previo (visto el 2026-11-28: el mismo
            // contacto repetido un salto más arriba).
            let mut flujo = dev.rx_stream_args::<Complex32, _>(&[0], "bufflen=16384,buffers=64")?;
            flujo.activate(None)?;
            let etiqueta = format!(
                "{} / {}",
                dev.driver_key().unwrap_or_default(),
                dev.hardware_key().unwrap_or_default()
            );
            let n_descarte = ((asentamiento_ms / 1000.0) * tasa) as usize;
            Ok(Soapy { dev: std::mem::ManuallyDrop::new(dev), flujo: std::mem::ManuallyDrop::new(flujo), tasa, descarte: vec![Complex32::default(); n_descarte], etiqueta, ganancia_db })
        }

        /// Cuántos dB sube el ruido al pasar de la ganancia mínima a la máxima, en `hz`.
        /// Un receptor sano sube varios dB aun sin antena; si no cambia, lo que entrega no viene
        /// del sintonizador (PLL sin enganchar, equipo colgado) y cualquier barrido sería basura.
        /// Deja la ganancia como estaba configurada.
        pub fn respuesta_a_ganancia(&mut self, hz: f64) -> Result<f64> {
            let rango = self.dev.gain_range(Rx, 0)?;
            self.dev.set_gain_mode(Rx, 0, false)?;
            let baja = self.potencia_con(rango.minimum, hz)?;
            let alta = self.potencia_con(rango.maximum, hz)?;
            eprintln!(
                "receptor: ruido {baja:.1} dB con ganancia {:.1} y {alta:.1} dB con {:.1}",
                rango.minimum, rango.maximum
            );
            match self.ganancia_db {
                Some(g) => self.dev.set_gain(Rx, 0, g)?,
                None => self.dev.set_gain_mode(Rx, 0, true)?,
            }
            Ok(alta - baja)
        }

        fn potencia_con(&mut self, ganancia: f64, hz: f64) -> Result<f64> {
            self.dev.set_gain(Rx, 0, ganancia)?;
            self.sintonizar(hz)?;
            let mut buf = vec![Complex32::default(); 32768];
            Self::leer_en(&mut self.flujo, &mut buf)?;
            let n = buf.len() as f64;
            let (mut mr, mut mi) = (0.0f64, 0.0f64);
            for m in &buf {
                mr += m.re as f64;
                mi += m.im as f64;
            }
            let (mr, mi) = (mr / n, mi / n);
            let pot: f64 = buf.iter().map(|m| (m.re as f64 - mr).powi(2) + (m.im as f64 - mi).powi(2)).sum::<f64>() / n;
            Ok(10.0 * pot.max(1e-20).log10())
        }

        /// Tira lo que ya esté en la cola del receptor, sin esperar muestras nuevas.
        fn vaciar(flujo: &mut soapysdr::RxStream<Complex32>) -> Result<()> {
            let mut tiradero = [Complex32::default(); 8192];
            for _ in 0..4096 {
                match flujo.read(&mut [&mut tiradero[..]], 0) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.code == soapysdr::ErrorCode::Timeout => break,
                    Err(e) if e.code == soapysdr::ErrorCode::Overflow => {}
                    Err(e) => bail!("SIN RADIO: error leyendo del receptor ({e}). ¿Se desconectó?"),
                }
            }
            Ok(())
        }

        fn leer_en(flujo: &mut soapysdr::RxStream<Complex32>, buf: &mut [Complex32]) -> Result<()> {
            let mut hechas = 0;
            let mut vacias = 0;
            while hechas < buf.len() {
                match flujo.read(&mut [&mut buf[hechas..]], 500_000) {
                    Ok(0) => {
                        vacias += 1;
                        if vacias > 10 {
                            bail!("SIN RADIO: el receptor dejó de entregar muestras. ¿Se desconectó?");
                        }
                    }
                    Ok(n) => {
                        hechas += n;
                        vacias = 0;
                    }
                    // Desbordamiento: se perdieron muestras; para un espectro promediado no importa.
                    Err(e) if e.code == soapysdr::ErrorCode::Overflow => {}
                    Err(e) => bail!("SIN RADIO: error leyendo del receptor ({e}). ¿Se desconectó?"),
                }
            }
            Ok(())
        }
    }

    impl Drop for Soapy {
        fn drop(&mut self) {
            // SAFETY: es el único lugar que los saca, y después `self` ya no se usa.
            let (flujo, dev) = unsafe { (std::mem::ManuallyDrop::take(&mut self.flujo), std::mem::ManuallyDrop::take(&mut self.dev)) };
            // La tupla suelta en orden: primero el flujo, luego el equipo.
            if !super::soltar_con_tope((flujo, dev), super::TOPE_SOLTAR) {
                eprintln!(
                    "dogma: el receptor no soltó el USB en {} s (deactivateStream colgado): se abandona y se sigue; si no reabre, la escala de recuperación lo reinicia",
                    super::TOPE_SOLTAR.as_secs()
                );
            }
        }
    }

    impl FuenteIq for Soapy {
        fn nombre(&self) -> String {
            self.etiqueta.clone()
        }
        fn tasa(&self) -> f64 {
            self.tasa
        }
        fn sintonizar(&mut self, hz: f64) -> Result<()> {
            self.dev.set_frequency(Rx, 0, hz, ())?;
            // Resintonizar tarda ~50 ms (medido) y mientras tanto el receptor sigue entregando
            // muestras de la frecuencia anterior: se tira todo lo acumulado y después se espera
            // el asentamiento con muestras ya nuevas.
            Self::vaciar(&mut self.flujo)?;
            if !self.descarte.is_empty() {
                Self::leer_en(&mut self.flujo, &mut self.descarte)?;
            }
            Ok(())
        }
        fn leer(&mut self, buf: &mut [Complex32]) -> Result<()> {
            Self::leer_en(&mut self.flujo, buf)
        }
        fn ganancias(&self) -> Vec<f64> {
            // SoapySDR solo da el rango; los escalones reales los pone `ganancia::escalones`.
            match self.dev.gain_range(Rx, 0) {
                Ok(r) => crate::ganancia::escalones(r.minimum, r.maximum),
                Err(_) => Vec::new(),
            }
        }
        fn fijar_ganancia(&mut self, db: Option<f64>) -> Result<()> {
            match db {
                Some(g) => {
                    self.dev.set_gain_mode(Rx, 0, false)?;
                    self.dev.set_gain(Rx, 0, g)?;
                }
                None => self.dev.set_gain_mode(Rx, 0, true)?,
            }
            // El chequeo de salud restaura esta ganancia, no la de arranque.
            self.ganancia_db = db;
            // Como al resintonizar: lo que ya está en la cola se leyó con la ganancia anterior.
            Self::vaciar(&mut self.flujo)?;
            if !self.descarte.is_empty() {
                Self::leer_en(&mut self.flujo, &mut self.descarte)?;
            }
            Ok(())
        }
    }
}
