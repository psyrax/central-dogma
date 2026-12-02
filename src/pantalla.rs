//! La pantalla: siete vistas que rotan, dibujadas a mano sobre egui.
//!
//! Solo lee del `Tablero`. Se redibuja cuando el tablero cambia, una vez por segundo para el
//! reloj y dos veces por segundo durante una alerta; nunca en animación continua.
//! Todo se mide en unidades de «alto de pantalla / 1080» para que escale a pantallas más chicas.

use crate::ajustes::{Dispositivo, Fila, Idioma, Panel, Prueba, FILAS};
use crate::catalogo::{Catalogo, Cursor, Senal, RANGO_RECEPTOR_MHZ};
use crate::mascota::Gesto;
use crate::tablero::{Emisor, Estado, EstadoAlerta, Fase, Rotacion, Tablero, VistaPlan, CASCADA_DB};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Shape, Stroke};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod dixie;
mod gps;

pub struct Opciones {
    pub ventana: bool,
    /// Con `ventana`: tamaño en píxeles (para probar otras proporciones sin cambiar de monitor).
    pub tamano: Option<(f32, f32)>,
    /// Guarda un PNG de cada pantalla aquí y cierra.
    pub capturas: Option<PathBuf>,
    pub capturas_tras: Duration,
    /// Señales conocidas: el menú (tecla M) y los nombres de los contactos.
    pub catalogo: Catalogo,
    /// Lo que se cambia con la tecla C: rotación, idioma, audio, umbral y grabación.
    pub ajustes: Panel,
    /// Comando que abre el agente (tecla T). Vacío = sin agente.
    pub agente: String,
    /// El agente va en un panel junto al muro en vez de taparlo.
    pub agente_panel: bool,
    /// Dibuja con el estado de ejemplo (`estado_ejemplo`) en vez de lo que diga el tablero: para
    /// revisar el diseño con todas las tablas llenas. Los datos son inventados.
    pub ejemplo: bool,
    /// De dónde salen las memorias del sintonizador: `memorias.toml` y la base de contactos.
    pub memorias: crate::sintonizador::Fuentes,
}

/// (título, japonés, inglés, archivo).
pub const PANTALLAS: [(&str, &str, &str, &str); 7] = [
    ("ESPECTRO", "スペクトル", "SPECTRUM", "espectro"),
    ("CONTACTOS", "接触", "CONTACTS", "contactos"),
    ("BANDAS", "周波数帯", "BANDS", "bandas"),
    ("POSICIÓN", "位置", "POSITION", "posicion"),
    ("REDES", "無線網", "NETWORKS", "redes"),
    ("SISTEMA", "システム", "SYSTEM", "sistema"),
    ("ALERTAS", "警報", "ALERTS", "alertas"),
];
const CONTACTOS: usize = 1;
/// Cuánto se queda la pantalla en CONTACTOS cuando aparece una señal nueva.
const ALERTA: Duration = Duration::from_secs(30);
/// ESPECTRO sigue al plan en curso, pero no cambia de plan más seguido que esto.
const MINIMO_POR_PLAN: Duration = Duration::from_secs(4);
/// Cuántos segundos se anuncia en la cabecera un encabezado SAME recién oído.
const SAME_RECIENTE_S: i64 = 600;

const NEGRO: Color32 = Color32::from_rgb(0, 0, 0);
const VERDE: Color32 = Color32::from_rgb(0x39, 0xff, 0x6a);
const VERDE_MEDIO: Color32 = Color32::from_rgb(0x1f, 0x9c, 0x45);
const VERDE_TENUE: Color32 = Color32::from_rgb(0x12, 0x55, 0x28);
const VERDE_FONDO: Color32 = Color32::from_rgb(0x06, 0x1c, 0x0d);
const AMBAR: Color32 = Color32::from_rgb(0xff, 0xb0, 0x00);
const ROJO: Color32 = Color32::from_rgb(0xff, 0x2a, 0x1a);

pub fn correr(tablero: Tablero, parar: Arc<AtomicBool>, opciones: Opciones) -> anyhow::Result<()> {
    let mut ventana = egui::ViewportBuilder::default().with_title("central-dogma").with_app_id("central-dogma");
    ventana = if opciones.ventana { ventana.with_inner_size(opciones.tamano.map(|(a, h)| [a, h]).unwrap_or([1280.0, 720.0])) } else { ventana.with_fullscreen(true) };
    let nativas = eframe::NativeOptions { viewport: ventana, vsync: true, ..Default::default() };
    let fallo = Arc::new(Mutex::new(None::<String>));
    let fallo_muro = fallo.clone();
    eframe::run_native("central-dogma", nativas, Box::new(move |cc| Ok(Box::new(Muro::nuevo(&cc.egui_ctx, tablero, parar, opciones, fallo_muro)))))
        .map_err(|e| {
            anyhow::anyhow!(
                "no se pudo abrir la pantalla: {e}. Para correr sin ella: --sin-pantalla. \
                 Por ssh en la Pi hace falta WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/$(id -u)"
            )
        })?;
    let fallo = fallo.lock().unwrap_or_else(|e| e.into_inner()).take();
    match fallo {
        Some(f) => Err(anyhow::anyhow!(f)),
        None => Ok(()),
    }
}

/// Fuente con japonés del sistema, si la hay. Sin ella el segundo idioma es inglés.
fn fuente_cjk() -> Option<Vec<u8>> {
    [
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ]
    .iter()
    .find_map(|r| std::fs::read(r).ok())
}

struct Captura {
    carpeta: PathBuf,
    tras: Duration,
    siguiente: usize,
    pendiente: Option<(String, Instant)>,
    hechas: Vec<String>,
    /// Señal que se fija para la última captura y desde cuándo se pidió.
    senal: Option<Senal>,
    /// Si esa captura va con el sonido encendido (`--audio`).
    audio: bool,
    fija_desde: Option<Instant>,
}

/// Qué ocupa el cuerpo de la pantalla.
#[derive(Clone, Copy, PartialEq)]
enum Vista {
    Rotacion,
    Menu,
    Fija,
    Ajustes,
}

struct Muro {
    tablero: Tablero,
    parar: Arc<AtomicBool>,
    rot: Rotacion,
    japones: bool,
    nuevo_atendido: Option<Instant>,
    /// Plan que ESPECTRO muestra y desde cuándo.
    plan_visto: (usize, Instant),
    /// Textura de la cascada y de qué (plan, barrido) es.
    cascada: Option<(usize, u64, egui::TextureHandle)>,
    captura: Option<Captura>,
    alerta_forzada: bool,
    completa: bool,
    fallo: Arc<Mutex<Option<String>>>,
    catalogo: Catalogo,
    cursor: Cursor,
    menu: bool,
    panel: Panel,
    ajustes_abierto: bool,
    /// Hay fuente japonesa en el sistema (sin ella el segundo idioma es inglés).
    hay_japones: bool,
    /// Las salidas de audio que encontró el hilo que las busca, hasta que se recogen.
    detectadas: Arc<Mutex<Option<Vec<Dispositivo>>>>,
    prueba: Arc<Mutex<Prueba>>,
    /// Comando de la tecla T y el proceso que lanzó, mientras siga abierto.
    agente: String,
    agente_abierto: Option<std::process::Child>,
    /// Desde cuándo está abierto (hora Unix): la mascota se duerme si lleva rato sin señales.
    agente_desde: Option<i64>,
    agente_panel: bool,
    /// En modo capturas con ejemplo: dibujar la exploración en vivo (panel del agente sin terminal).
    vivo_forzado: bool,
    /// Nombre de lo que se dibujó en el último cuadro, para contarlo por el control.
    vista_nombre: String,
    /// Estado inventado que se dibuja en lugar del tablero (`--ejemplo` y las pruebas).
    ejemplo: Option<Estado>,
    /// En modo capturas con ejemplo: dibujar como si el panel del agente estuviera abierto.
    agente_forzado: bool,
    /// Las memorias del sintonizador manual: las propias y las que salen del barrido.
    memorias: crate::sintonizador::Lista,
    /// Qué dice el GPS del estado de ejemplo (las capturas lo cambian para POSICIÓN sin fix).
    gps_ejemplo: GpsEjemplo,
}

/// Parte del ancho que conserva el muro con el panel del agente abierto.
const MURO_CON_AGENTE: f32 = 0.6;

/// Lo que necesita el panel de la tarea para verse completo, en unidades: (ancho, alto).
const TAREA_NATURAL: (f32, f32) = (900.0, 258.0);

/// Con el agente en panel: (el muro, el panel de la tarea, el marco del agente, el hueco de la
/// terminal). Reglas:
/// - pantalla apaisada: el muro arriba a la izquierda en 16:9 (o más bajo, si hace falta para que
///   la tarea conserve su alto), la tarea debajo y el agente a la derecha;
/// - pantalla vertical: todo apilado (muro en 16:9, tarea, agente).
fn zonas_agente(rect: Rect) -> (Rect, Rect, Rect, Rect) {
    let k = rect.height() / 1080.0;
    if rect.height() > rect.width() * VERTICAL_DESDE {
        let k = k.min(rect.width() / TAREA_NATURAL.0);
        let muro = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + rect.width() * 9.0 / 16.0));
        let tarea = Rect::from_min_max(pos2(rect.left() + 17.0 * k, muro.bottom() + 16.0 * k), pos2(rect.right() - 17.0 * k, muro.bottom() + (16.0 + TAREA_NATURAL.1) * k));
        let marco = Rect::from_min_max(pos2(rect.left() + 17.0 * k, tarea.bottom() + 28.0 * k), rect.max - vec2(17.0 * k, 18.0 * k));
        let terminal = Rect::from_min_max(marco.min + vec2(14.0 * k, 46.0 * k), marco.max - vec2(14.0 * k, 16.0 * k));
        return (muro, tarea, marco, terminal);
    }
    let corte = rect.left() + rect.width() * MURO_CON_AGENTE;
    let alto_muro = ((corte - rect.left()) * 9.0 / 16.0).min(rect.height() - (TAREA_NATURAL.1 + 42.0) * k);
    let muro = Rect::from_min_max(rect.min, pos2(corte, rect.top() + alto_muro));
    let tarea = Rect::from_min_max(pos2(rect.left() + 17.0 * k, muro.bottom() + 16.0 * k), pos2(corte - 17.0 * k, rect.bottom() - 18.0 * k));
    let marco = Rect::from_min_max(pos2(corte, rect.top() + 28.0 * k), rect.max - vec2(28.0 * k, 18.0 * k));
    let terminal = Rect::from_min_max(marco.min + vec2(14.0 * k, 46.0 * k), marco.max - vec2(14.0 * k, 16.0 * k));
    (muro, tarea, marco, terminal)
}

impl Muro {
    fn agente_vivo(&mut self) -> bool {
        let vivo = self.agente_abierto.as_mut().is_some_and(|hijo| matches!(hijo.try_wait(), Ok(None)));
        if !vivo {
            self.agente_abierto = None;
            self.agente_desde = None;
        }
        vivo
    }

    /// Abre la terminal del agente. Si ya está abierta no lanza otra. En modo panel le dice al
    /// guion en qué rectángulo de la pantalla (en píxeles) debe quedar la ventana.
    ///
    /// `modo`: vacío = el agente para conversar (tecla T); `explorar` = la misma terminal corre
    /// una exploración con el tiempo por omisión (tecla E). La terminal pide confirmar con Enter
    /// antes de empezar: una exploración gasta uso de la cuenta y no debe arrancar por un dedazo.
    fn abrir_agente(&mut self, ctx: &egui::Context, modo: &str) {
        if self.agente.trim().is_empty() || self.captura.is_some() || self.agente_vivo() {
            return;
        }
        let mut comando = std::process::Command::new("sh");
        comando.arg("-c").arg(&self.agente).stdin(std::process::Stdio::null()).env("DOGMA_AGENTE_MODO", modo);
        if self.agente_panel {
            let (_, _, _, t) = zonas_agente(ctx.screen_rect());
            let px = ctx.pixels_per_point();
            comando.env(
                "DOGMA_AGENTE_GEOM",
                format!("{} {} {} {}", (t.left() * px).round(), (t.top() * px).round(), (t.width() * px).round(), (t.height() * px).round()),
            );
        } else {
            comando.env_remove("DOGMA_AGENTE_GEOM");
        }
        match comando.spawn() {
            Ok(hijo) => {
                self.agente_abierto = Some(hijo);
                self.agente_desde = Some(crate::registro::ahora());
            }
            Err(e) => eprintln!("dogma: no se pudo abrir el agente ({}): {e}. Revisa [agente] comando en bandas.toml.", self.agente),
        }
    }

    fn nuevo(ctx: &egui::Context, tablero: Tablero, parar: Arc<AtomicBool>, op: Opciones, fallo: Arc<Mutex<Option<String>>>) -> Self {
        let mut f = egui::FontDefinitions::default();
        f.font_data.insert(
            "barlow".into(),
            Arc::new(egui::FontData::from_static(include_bytes!("../recursos/BarlowCondensed-SemiBold.ttf"))),
        );
        let mut titulo = vec!["barlow".to_string()];
        let cjk = fuente_cjk();
        let hay_japones = cjk.is_some();
        if let Some(bytes) = cjk {
            f.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
            titulo.push("cjk".into());
            for familia in [FontFamily::Proportional, FontFamily::Monospace] {
                f.families.entry(familia).or_default().push("cjk".into());
            }
        }
        titulo.extend(f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        f.families.insert(FontFamily::Name("titulo".into()), titulo);
        ctx.set_fonts(f);
        ctx.set_visuals(egui::Visuals::dark());

        let despertar = ctx.clone();
        tablero.al_cambiar(move |plazo| despertar.request_repaint_after(plazo));

        let ahora = Instant::now();
        let mut rot = Rotacion::nueva(PANTALLAS.len(), Duration::from_secs_f64(op.ajustes.vigentes.rotacion_s.max(0.0)), ahora);
        rot.pausada = op.capturas.is_some();
        // En modo capturas la señal fija se deja para el final: primero van las pantallas del barrido.
        let mut senal_captura = None;
        let audio_captura = tablero.audio_pedido().0;
        if op.capturas.is_some() {
            senal_captura = tablero.objetivo().or_else(|| op.catalogo.grupos.iter().flat_map(|g| &g.senales).find(|s| s.sintonizable()).cloned());
            tablero.fijar(None);
        }
        let detectadas = Arc::new(Mutex::new(None));
        buscar_salidas(&detectadas, ctx);
        // Las memorias propias del sintonizador son un grupo más del menú de señales.
        let memorias = crate::sintonizador::Lista::nueva(op.memorias);
        if let Some(m) = &memorias.propias.ilegible {
            eprintln!("dogma: SIN MEMORIAS PROPIAS: {m}. No se escribe encima: corrígelo o renómbralo.");
        }
        let mut catalogo = op.catalogo;
        crate::sintonizador::catalogo_con_memorias(&mut catalogo, &memorias.propias);
        Muro {
            tablero,
            parar,
            rot,
            japones: hay_japones && op.ajustes.vigentes.idioma == Idioma::Japones,
            nuevo_atendido: None,
            plan_visto: (0, ahora),
            cascada: None,
            captura: op.capturas.map(|carpeta| Captura {
                carpeta,
                tras: op.capturas_tras,
                siguiente: 0,
                pendiente: None,
                hechas: vec![],
                senal: senal_captura,
                audio: audio_captura,
                fija_desde: None,
            }),
            alerta_forzada: false,
            completa: !op.ventana,
            fallo,
            catalogo,
            cursor: Cursor::default(),
            menu: false,
            panel: op.ajustes,
            ajustes_abierto: false,
            hay_japones,
            detectadas,
            prueba: Arc::new(Mutex::new(Prueba::Nada)),
            agente: op.agente,
            agente_abierto: None,
            vivo_forzado: false,
            agente_desde: None,
            agente_panel: op.agente_panel,
            vista_nombre: String::new(),
            ejemplo: op.ejemplo.then(|| estado_ejemplo(false)),
            agente_forzado: false,
            gps_ejemplo: GpsEjemplo::ConFix,
            memorias,
        }
    }

    /// Entra al sintonizador manual: el dial donde estaba (o en la señal fija que hubiera) y las
    /// memorias recién consultadas. Es el único momento, con R, en que se lee la base.
    fn abrir_sintonizador(&mut self) {
        let t = self.tablero.clone();
        self.memorias.refrescar(&self.catalogo, &|hz| t.excluida(hz), crate::registro::ahora());
        crate::sintonizador::catalogo_con_memorias(&mut self.catalogo, &self.memorias.propias);
        if let Err(e) = t.sintonizar(None) {
            eprintln!("dogma: {e}");
        }
        self.memorias.seguir_dial(t.dial().mhz);
    }

    /// Tecla W: pide una escucha de alerta ya (`alerta ahora`) y enseña ALERTAS, que dice si
    /// espera turno, escucha o ya terminó. Si ya va una, el aviso lo dice y no se pide otra.
    fn pedir_alerta(&mut self, ahora: Instant) {
        let ts = crate::registro::ahora();
        let aviso = match self.tablero.alerta_pedir(ts) {
            Ok(()) => "alerta a pedido: corre al terminar el plan en curso".to_string(),
            Err(e) => format!("alerta a pedido: {e}"),
        };
        self.tablero.avisos(ts, &[aviso]);
        if let Some(i) = crate::control::PANTALLAS.iter().position(|p| *p == "alertas") {
            self.rot.alerta(i, ALERTA, ahora);
        }
    }

    /// Las teclas del sintonizador. Aquí las flechas mueven el dial y los dígitos teclean una
    /// frecuencia: nada de esto llega a la rotación de pantallas ni a AJUSTES.
    fn teclas_sintonizador(&mut self, ctx: &egui::Context) {
        use egui::Key;
        let tecla = |k| ctx.input(|i| i.key_pressed(k));
        let t = self.tablero.clone();
        let ts = crate::registro::ahora();
        let antes = t.dial().mhz;
        for (k, pasos) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1), (Key::PageUp, 10), (Key::PageDown, -10)] {
            if tecla(k) {
                t.dial_con(|d| d.mover(pasos));
            }
        }
        for (k, cuanto) in [(Key::ArrowUp, 1), (Key::ArrowDown, -1)] {
            if tecla(k) {
                t.dial_con(|d| d.cambiar_paso(cuanto));
            }
        }
        let digitos = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (k, c) in digitos.into_iter().zip('0'..='9').chain([(Key::Period, '.'), (Key::Comma, ',')]) {
            if tecla(k) {
                t.dial_con(|d| d.teclear(c));
            }
        }
        if tecla(Key::Backspace) {
            t.dial_con(|d| d.borrar());
        }
        if tecla(Key::Enter) {
            t.dial_con(|d| {
                d.confirmar();
            });
        }
        if tecla(Key::O) {
            t.dial_con(|d| d.rotar_modo());
        }
        for (k, cuanto) in [(Key::K, 1), (Key::J, -1)] {
            if tecla(k) {
                t.dial_con(|d| d.silenciador(cuanto));
            }
        }
        for (k, direccion) in [(Key::U, 1i8), (Key::D, -1)] {
            if tecla(k) {
                t.dial_con(|d| {
                    d.busqueda = Some(direccion);
                    d.aviso = Some(format!("BUSCANDO la siguiente señal hacia {}…", if direccion > 0 { "arriba" } else { "abajo" }));
                });
            }
        }
        // Memorias: N y P las recorren (y sintonizan), L muestra la lista, G guarda o fija,
        // X borra una propia, I cambia el orden, V filtra por plan y R las vuelve a consultar.
        for (k, pasos) in [(Key::N, 1), (Key::P, -1)] {
            if tecla(k) {
                match self.memorias.recorrer(pasos) {
                    Some(r) => t.dial_con(|d| {
                        if d.ir(r.mhz).is_ok() {
                            d.modo = r.modo;
                        }
                    }),
                    None => t.dial_con(|d| d.aviso = Some("no hay memorias: G guarda la frecuencia del dial".into())),
                }
            }
        }
        if tecla(Key::L) {
            self.memorias.visible = !self.memorias.visible;
        }
        let excluida = |hz: f64| t.excluida(hz);
        if tecla(Key::R) {
            self.memorias.refrescar(&self.catalogo, &excluida, ts);
        }
        if tecla(Key::I) {
            self.memorias.rotar_orden(&self.catalogo, &excluida, ts);
        }
        if tecla(Key::V) {
            self.memorias.rotar_plan(&self.catalogo, &excluida, ts);
        }
        let dial = t.dial();
        let mut resultado = None;
        if tecla(Key::G) {
            // El nombre sale del catálogo si la señal está en él (el grupo de memorias no cuenta).
            let nombre = self.catalogo.grupos.iter().filter(|g| g.nombre != "memorias").flat_map(|g| &g.senales).find(|s| (s.hz() - dial.mhz * 1e6).abs() <= (s.ancho_hz() / 2.0).max(10e3)).map(|s| s.nombre.clone());
            resultado = Some(self.memorias.guardar(dial.mhz, dial.modo, nombre.as_deref()));
        }
        if tecla(Key::X) {
            resultado = Some(self.memorias.borrar(dial.mhz));
        }
        if let Some(r) = resultado {
            crate::sintonizador::catalogo_con_memorias(&mut self.catalogo, &self.memorias.propias);
            let aviso = r.unwrap_or_else(|e| format!("NO SE GUARDÓ: {e:#}"));
            t.dial_con(|d| d.aviso = Some(aviso));
        }
        let ahora = t.dial().mhz;
        if ahora != antes {
            self.memorias.seguir_dial(ahora);
        }
    }

    /// Lleva los valores del panel a donde se usan: el motor (por el tablero) y esta pantalla.
    fn aplicar_ajustes(&mut self, ahora: Instant) {
        let v = &self.panel.vigentes;
        self.tablero.ajustar(v);
        self.rot.periodo(Duration::from_secs_f64(v.rotacion_s.max(0.0)), ahora);
        self.japones = self.hay_japones && v.idioma == Idioma::Japones;
    }

    /// Enter en un renglón de AJUSTES.
    fn accion_ajustes(&mut self, ctx: &egui::Context, ahora: Instant) {
        match self.panel.actual() {
            Fila::Probar => {
                let mut estado = candado(&self.prueba);
                if *estado == Prueba::Sonando {
                    return;
                }
                match self.panel.destino_prueba() {
                    Ok(destino) => {
                        *estado = Prueba::Sonando;
                        let (prueba, ctx) = (self.prueba.clone(), ctx.clone());
                        std::thread::spawn(move || {
                            let r = crate::ajustes::probar(&destino);
                            *candado(&prueba) = match r {
                                Ok(()) => Prueba::Bien,
                                Err(e) => Prueba::Fallo(format!("{e:#}")),
                            };
                            ctx.request_repaint();
                        });
                    }
                    Err(e) => *estado = Prueba::Fallo(format!("{e:#}")),
                }
            }
            Fila::Restablecer => {
                self.panel.restablecer();
                self.aplicar_ajustes(ahora);
            }
            Fila::Bandas => self.panel.abrir_lista(),
            Fila::Sintonizador => {
                self.ajustes_abierto = false;
                self.abrir_sintonizador();
            }
            _ => {
                if self.panel.cambiar(1) {
                    self.aplicar_ajustes(ahora);
                }
            }
        }
    }

    fn cerrar(&self, ctx: &egui::Context) {
        self.parar.store(true, Ordering::SeqCst);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Modo `--capturas`: una pantalla por cuadro, cada una a su PNG. Devuelve `true` si en este
    /// cuadro hay que pedir la captura.
    fn avanzar_captura(&mut self, ctx: &egui::Context, ahora: Instant) -> bool {
        let Some(c) = self.captura.as_mut() else { return false };
        ctx.request_repaint();
        if let Some((nombre, desde)) = c.pendiente.clone() {
            let imagen = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            match imagen {
                Some(img) => {
                    let ruta = c.carpeta.join(&nombre);
                    if let Err(e) = guardar_png(&ruta, &img) {
                        *self.fallo.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("no se pudo guardar {}: {e:#}. Revisa que la carpeta exista y tenga espacio", ruta.display()));
                        self.cerrar(ctx);
                        return false;
                    }
                    c.hechas.push(ruta.display().to_string());
                    c.pendiente = None;
                    c.siguiente += 1;
                }
                None if ahora.duration_since(desde) > Duration::from_secs(8) => {
                    *self.fallo.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(format!("la captura de {nombre} no llegó en 8 s (¿la pantalla está apagada o la ventana oculta?)"));
                    self.cerrar(ctx);
                    return false;
                }
                None => return false,
            }
        }
        // Con el estado de ejemplo no hay que esperar al barrido: ya trae de todo.
        let listo = self.ejemplo.is_some() || self.tablero.leer(|e| matches!(e.fase, Fase::Terminado | Fase::Fallo(_)) || e.inicio.elapsed() >= c.tras);
        if !listo {
            return false;
        }
        let total = PANTALLAS.len();
        // Tras las pantallas: CONTACTOS con el aviso de contacto nuevo, los ajustes, el menú y una
        // señal fija. Con el estado de ejemplo, además, ESPECTRO con el panel del agente abierto,
        // ESPECTRO con la franja de un encabezado SAME recién oído, POSICIÓN sin fix (con satélites,
        // sin ninguno y con el GPS recién encendido) y el panel del agente con cada gesto de la mascota.
        let extra_gps = c.siguiente.checked_sub(total + 9);
        let ultima = match (&self.ejemplo, &c.senal) {
            (Some(_), _) => total + 12 + Gesto::TODOS.len(),
            (None, Some(_)) => total + 3,
            (None, None) => total + 1,
        };
        if c.siguiente > ultima {
            for h in c.hechas.drain(..) {
                println!("captura: {h}");
            }
            self.tablero.fijar(None);
            self.cerrar(ctx);
            return false;
        }
        self.alerta_forzada = c.siguiente == total;
        // Con el estado de ejemplo, al final: la lista de «BANDAS A BARRER» y el sintonizador
        // (con la cascada y con la lista de memorias, que también son de ejemplo).
        let extra = if self.ejemplo.is_some() { c.siguiente.saturating_sub(total) } else { 0 };
        self.ajustes_abierto = c.siguiente == total + 1 || extra == 6;
        match (extra == 6, self.panel.lista) {
            (true, None) => self.panel.abrir_lista(),
            (false, Some(_)) => self.panel.cerrar_lista(),
            _ => {}
        }
        if matches!(extra, 7 | 8) && !self.tablero.dial().activo {
            let mhz = fija_ejemplo().senal.mhz;
            if self.tablero.sintonizar(Some(mhz)).is_ok() {
                memorias_ejemplo(&mut self.memorias);
                self.memorias.seguir_dial(mhz);
            }
        }
        self.memorias.visible = extra == 8;
        self.menu = c.siguiente == total + 2;
        if let Some(ej) = self.ejemplo.as_mut() {
            ej.fija = matches!(extra, 3 | 7 | 8).then(fija_ejemplo);
            c.fija_desde = ej.fija.is_some().then_some(ahora);
            let ts = crate::registro::ahora();
            // El encabezado de ejemplo «recién oído» solo en su captura.
            if let Some(s) = ej.alerta.ultimo_same.as_mut() {
                s.ts = ts - if c.siguiente == total + 5 { 45 } else { 1500 };
            }
            let variante = match extra_gps {
                Some(0) => GpsEjemplo::SinFix,
                Some(1) => GpsEjemplo::SinSatelites,
                Some(2) => GpsEjemplo::Frio,
                _ => GpsEjemplo::ConFix,
            };
            if variante != self.gps_ejemplo {
                // Otro receptor: empieza de cero y `refrescar_ejemplo` lo alimenta.
                self.gps_ejemplo = variante;
                ej.posicion = Some(crate::sondas::Posicion::default());
            }
            let gesto = extra_gps.and_then(|x| x.checked_sub(3)).and_then(|i| Gesto::TODOS.get(i)).copied();
            ej.mascota.fijada = gesto.map(|g| (g, ts));
            self.agente_forzado = c.siguiente == total + 4 || gesto.is_some();
            // La última: la exploración en vivo, como si se hubiera lanzado por ssh.
            self.vivo_forzado = c.siguiente == total + 12 + Gesto::TODOS.len();
        } else if c.siguiente == total + 3 {
            match c.fija_desde {
                None => {
                    self.tablero.fijar(c.senal.clone());
                    self.tablero.audio_pedir(c.audio);
                    c.fija_desde = Some(ahora);
                    return false;
                }
                // El motor la atiende al terminar su plan (o su turno): se le da tiempo y luego se
                // juntan lecturas para que la cascada tenga algo.
                Some(desde) => {
                    let lecturas = self.tablero.leer(|e| e.fija.as_ref().map_or(0, |f| f.lecturas));
                    if lecturas < 60 && ahora.duration_since(desde) < Duration::from_secs(90) {
                        return false;
                    }
                }
            }
        }
        let (indice, nombre) = match c.siguiente {
            n if n < total => (n, format!("{:02}-{}.png", n + 1, PANTALLAS[n].3)),
            // «contacto-nuevo» era «07-alerta»: cambió de nombre para no confundirse con la
            // pantalla ALERTAS (07-alertas), y todo lo que sigue se recorrió un número.
            n if n == total => (CONTACTOS, "08-contacto-nuevo.png".to_string()),
            n if n == total + 1 => (0, "11-ajustes.png".to_string()),
            n if n == total + 2 => (0, "09-menu.png".to_string()),
            n if n == total + 3 => (0, "10-senal.png".to_string()),
            n if n == total + 4 => (0, "12-agente.png".to_string()),
            n if n == total + 5 => (0, "13-same.png".to_string()),
            n if n == total + 6 => (0, "14-bandas-a-barrer.png".to_string()),
            n if n == total + 7 => (0, "15-sintonizador.png".to_string()),
            n if n == total + 8 => (0, "16-memorias.png".to_string()),
            n if n == total + 9 => (3, "17-posicion-sin-fix.png".to_string()),
            n if n == total + 10 => (3, "18-posicion-sin-satelites.png".to_string()),
            n if n == total + 11 => (3, "19-posicion-gps-frio.png".to_string()),
            n if n == total + 12 + Gesto::TODOS.len() => (0, format!("{}-exploracion-en-vivo.png", 20 + Gesto::TODOS.len())),
            n => {
                let i = (n - total - 12).min(Gesto::TODOS.len() - 1);
                (0, format!("{}-mascota-{}.png", 20 + i, Gesto::TODOS[i].nombre()))
            }
        };
        self.rot.ir(indice, ahora);
        c.pendiente = Some((nombre, ahora));
        true
    }
}

fn candado<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Pregunta en un hilo aparte qué salidas de audio hay, para no congelar la pantalla.
fn buscar_salidas(destino: &Arc<Mutex<Option<Vec<Dispositivo>>>>, ctx: &egui::Context) {
    let (destino, ctx) = (destino.clone(), ctx.clone());
    std::thread::spawn(move || {
        let d = crate::ajustes::detectar();
        *candado(&destino) = Some(d);
        ctx.request_repaint();
    });
}

fn guardar_png(ruta: &std::path::Path, img: &egui::ColorImage) -> anyhow::Result<()> {
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(ruta)?), img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(img.as_raw())?;
    Ok(())
}

impl eframe::App for Muro {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let ahora = Instant::now();
        if self.parar.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.parar.store(true, Ordering::SeqCst);
        }
        // Sin Esc: es parte de la combinación del seguro del teclado.
        let tecla = |k| ctx.input(|i| i.key_pressed(k));
        if tecla(egui::Key::Q) {
            self.cerrar(ctx);
        }
        if tecla(egui::Key::M) {
            self.menu = !self.menu;
            self.ajustes_abierto = false;
        }
        // C: ajustes. Al abrir se vuelve a preguntar qué salidas de audio hay.
        if tecla(egui::Key::C) {
            self.ajustes_abierto = !self.ajustes_abierto;
            self.menu = false;
            self.panel.cerrar_lista();
            if self.ajustes_abierto {
                buscar_salidas(&self.detectadas, ctx);
            }
        }
        if let Some(d) = candado(&self.detectadas).take() {
            self.panel.dispositivos = d;
        }
        // S: sintonizador manual. Dentro de él las teclas son suyas (ver `teclas_sintonizador`).
        if tecla(egui::Key::S) && !self.menu && !self.ajustes_abierto && self.captura.is_none() && !self.tablero.dial().activo {
            self.abrir_sintonizador();
        }
        let sintonizando = !self.menu && !self.ajustes_abierto && self.tablero.dial().activo;
        // A: sonido de la señal fija; + y -: volumen. Solo con una señal fijada.
        if !self.menu && !self.ajustes_abierto && self.tablero.objetivo().is_some() {
            if tecla(egui::Key::A) {
                let (pedido, _) = self.tablero.audio_pedido();
                self.tablero.audio_pedir(!pedido);
            }
            let sube = tecla(egui::Key::Plus) || tecla(egui::Key::Equals);
            let pasos = sube as i64 - tecla(egui::Key::Minus) as i64;
            if pasos != 0 && self.panel.cambiar_fila(Fila::Volumen, pasos) {
                self.aplicar_ajustes(ahora);
            }
        }
        // B: soltar la señal fija y volver a barrer.
        if tecla(egui::Key::B) {
            self.tablero.fijar(None);
            self.menu = false;
        }
        // W: escuchar la alerta ahora (la misma escucha del turno, al terminar el plan en curso).
        // El muro pasa a ALERTAS, donde se ve si espera turno, escucha o ya terminó.
        if tecla(egui::Key::W) && !self.menu && !self.ajustes_abierto {
            self.pedir_alerta(ahora);
        }
        // X: no volver a detenerse en la señal seguida en lo que queda de la sesión.
        if tecla(egui::Key::X) && !self.menu && !self.ajustes_abierto {
            self.tablero.excluir();
        }
        if self.ajustes_abierto && self.panel.lista.is_some() {
            // La lista de «BANDAS A BARRER»: ↑↓ renglón, ←→ columna, Enter o espacio marca,
            // 1 todas las bandas, 0 ninguna, Retroceso vuelve a los renglones de AJUSTES.
            let mut cambio = false;
            for (k, pasos) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
                if tecla(k) {
                    self.panel.mover_lista(pasos);
                }
            }
            if tecla(egui::Key::ArrowLeft) || tecla(egui::Key::ArrowRight) {
                self.panel.saltar_columna();
            }
            if tecla(egui::Key::Enter) || tecla(egui::Key::Space) {
                cambio |= self.panel.marcar();
            }
            if tecla(egui::Key::Num1) {
                cambio |= self.panel.todas(true);
            }
            if tecla(egui::Key::Num0) {
                cambio |= self.panel.todas(false);
            }
            if tecla(egui::Key::Backspace) {
                self.panel.cerrar_lista();
            }
            if cambio {
                self.aplicar_ajustes(ahora);
            }
        } else if self.ajustes_abierto {
            for (k, fila, valor) in [(egui::Key::ArrowDown, 1, 0), (egui::Key::ArrowUp, -1, 0), (egui::Key::ArrowRight, 0, 1), (egui::Key::ArrowLeft, 0, -1)] {
                if tecla(k) {
                    self.panel.mover(fila);
                    if valor != 0 && self.panel.cambiar(valor) {
                        self.aplicar_ajustes(ahora);
                    }
                }
            }
            if tecla(egui::Key::Enter) {
                self.accion_ajustes(ctx, ahora);
            }
        } else if self.menu {
            for (k, grupo, fila) in [
                (egui::Key::ArrowRight, 1, 0),
                (egui::Key::ArrowLeft, -1, 0),
                (egui::Key::ArrowDown, 0, 1),
                (egui::Key::ArrowUp, 0, -1),
                (egui::Key::PageDown, 0, 10),
                (egui::Key::PageUp, 0, -10),
            ] {
                if tecla(k) {
                    self.cursor.mover_grupo(&self.catalogo, grupo);
                    self.cursor.mover_fila(&self.catalogo, fila);
                }
            }
            if tecla(egui::Key::Enter) {
                if let Some(s) = self.cursor.actual(&self.catalogo).filter(|s| s.sintonizable()) {
                    self.tablero.fijar(Some(s.clone()));
                    self.menu = false;
                }
            }
        } else if sintonizando {
            self.teclas_sintonizador(ctx);
        } else {
            if tecla(egui::Key::ArrowRight) {
                self.rot.mover(1, ahora);
            }
            if tecla(egui::Key::ArrowLeft) {
                self.rot.mover(-1, ahora);
            }
            if tecla(egui::Key::Space) {
                self.rot.pausada = !self.rot.pausada;
            }
        }
        if tecla(egui::Key::T) {
            self.abrir_agente(ctx, "");
        }
        if tecla(egui::Key::E) {
            self.abrir_agente(ctx, "explorar");
        }
        // Lo que pidió el agente por el control.
        for orden in self.tablero.tomar_ordenes() {
            match orden {
                crate::tablero::Orden::Pantalla(i) => {
                    self.menu = false;
                    self.ajustes_abierto = false;
                    self.rot.ir(i, ahora);
                    self.rot.pausada = true;
                }
                crate::tablero::Orden::Rotar => self.rot.pausada = false,
            }
        }
        let agente_vivo = self.agente_vivo();
        if tecla(egui::Key::F) {
            self.completa = !self.completa;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.completa));
        }
        if self.completa {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }

        let ultimo_nuevo = self.tablero.leer(|e| e.ultimo_nuevo);
        if ultimo_nuevo != self.nuevo_atendido {
            self.nuevo_atendido = ultimo_nuevo;
            if self.captura.is_none() {
                self.rot.alerta(CONTACTOS, ALERTA, ahora);
            }
        }
        self.rot.avanzar(ahora);
        let capturar = self.avanzar_captura(ctx, ahora);

        let tablero = self.tablero.clone();
        // Una exploración en curso enseña el panel aunque el muro no haya abierto la terminal (se
        // lanzó con `deck explorar` por ssh o desde otra terminal): sin ella, el hueco del agente
        // se vuelve una terminal en vivo con la bitácora que manda `deck explorar`.
        let ts_ahora = crate::registro::ahora();
        let explorando = self.tablero.leer(|e| e.mascota.restan_s(ts_ahora).is_some());
        let sin_terminal = (explorando && !agente_vivo && !self.agente_forzado) || self.vivo_forzado;
        let con_agente = (agente_vivo && self.agente_panel) || self.agente_forzado || sin_terminal;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(NEGRO)).show(ctx, |ui| {
            let rect = ui.max_rect();
            let p = ui.painter_at(rect);
            // El estado de ejemplo se saca un momento para poder prestarlo mientras se dibuja.
            match self.ejemplo.take() {
                Some(ej) => {
                    refrescar_ejemplo(&ej, self.gps_ejemplo);
                    self.pintar(ctx, &p, rect, &ej, ahora, con_agente, sin_terminal);
                    self.ejemplo = Some(ej);
                }
                None => tablero.leer(|e| self.pintar(ctx, &p, rect, e, ahora, con_agente, sin_terminal)),
            }
        });
        if self.captura.is_none() {
            self.tablero.publicar_muro(Some(crate::tablero::Muro { vista: self.vista_nombre.clone(), rotando: !self.rot.pausada, agente_abierto: agente_vivo }));
        }
        if capturar {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }

        // Siguiente cuadro: al cambiar el segundo, o antes si toca rotar o hay alerta parpadeando.
        let milis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0);
        let mut plazo = Duration::from_millis(1000 - milis as u64 % 1000);
        if let Some(f) = self.rot.falta(ahora) {
            plazo = plazo.min(f);
        }
        if self.rot.en_alerta(ahora) {
            plazo = plazo.min(Duration::from_millis(500));
        }
        // Con el panel del agente a la vista, la mascota se mueve dos veces por segundo.
        if con_agente {
            plazo = plazo.min(Duration::from_millis(500 - milis as u64 % 500));
        }
        ctx.request_repaint_after(plazo.max(Duration::from_millis(66)));
    }
}

impl Muro {
    /// Todo lo que va en la pantalla en un cuadro: el muro solo, o el muro con el panel del agente.
    fn pintar(&mut self, ctx: &egui::Context, p: &Painter, rect: Rect, e: &Estado, ahora: Instant, con_agente: bool, sin_terminal: bool) {
        if !con_agente {
            self.dibujar(ctx, p, rect, e, ahora);
            return;
        }
        let (muro, tarea, marco, hueco) = zonas_agente(rect);
        self.dibujar(ctx, &p.with_clip_rect(muro), muro, e, ahora);
        // El marco del agente va a la escala de la pantalla; la tarea, a la que le deje su panel.
        let k = rect.height() / 1080.0;
        let l = L { p, k, japones: self.japones, forma: Forma::Normal, chica: false, angosta: false, ancho_u: rect.width() / k };
        l.panel(marco, "AG-01", &format!("AGENTE / {}", l.l2("エージェント", "AGENT")), AMBAR);
        if sin_terminal {
            bitacora_agente(&l, hueco, &e.mascota.bitacora);
        }
        let k_tarea = k.min(tarea.width() / TAREA_NATURAL.0).min(tarea.height() / TAREA_NATURAL.1);
        let l = L { k: k_tarea, ancho_u: tarea.width() / k_tarea, ..l };
        // La mascota: su gesto sale del estado, y su animación avanza un cuadro cada medio segundo.
        let ts = crate::registro::ahora();
        let gesto = crate::mascota::gesto_de(e, self.agente_desde.or(self.agente_forzado.then_some(ts)), ts);
        let medios = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() / 500).unwrap_or(0);
        tarea_agente(&l, tarea, e, &self.vista_nombre, self.rot.pausada, gesto, (medios % gesto.cuadros() as u128) as u32, ts, !sin_terminal);
    }
}

/// Las respuestas en la terminal en vivo: un verde entre el tenue y el medio, que se lea de lejos
/// sin competir con las órdenes.
const VERDE_SALIDA: Color32 = Color32::from_rgb(0x2a, 0x7c, 0x45);
/// Renglones que puede ocupar una sola entrada de la bitácora en el muro.
const RENGLONES_POR_ENTRADA: usize = 4;

/// En el hueco de la terminal, cuando la exploración corre sin ella: una terminal en vivo con lo
/// que manda `deck explorar` (SPEC-explorar-en-vivo.md), lo más nuevo abajo. La orden en verde con
/// `$`, lo que respondió en verde apagado y sangrado, lo que narra el agente en ámbar y las notas
/// del guion en verde medio. Lo que citan las respuestas puede venir del aire: es texto, recortado
/// a lo que cabe y sin caracteres de control (`partir` y `recorta`).
fn bitacora_agente(l: &L, r: Rect, entradas: &std::collections::VecDeque<crate::mascota::EntradaBitacora>) {
    use crate::mascota::TipoBitacora;
    let tam = 20.0;
    let pitch = l.s(tam * 1.3);
    l.mono_cabe(pos2(r.left(), r.top()), Align2::LEFT_TOP, "EXPLORACIÓN EN VIVO · ÓRDENES, RESPUESTAS Y LO QUE NARRA EL AGENTE", 16.0, 12.0, VERDE_MEDIO, r.width());
    let por_letra = (l.ancho("0000000000", tam, FontFamily::Monospace) / 10.0).max(1.0);
    let sangria = l.ancho("00:00:00  ", tam, FontFamily::Monospace);
    let sangria_respuesta = sangria + l.ancho("  ", tam, FontFamily::Monospace);
    // De lo más nuevo hacia atrás, mientras quepa.
    let mut y = r.bottom();
    let tope = r.top() + l.s(34.0);
    for entrada in entradas.iter().rev() {
        let (x, color, texto, con_hora) = match entrada.tipo {
            TipoBitacora::Orden => (sangria, VERDE, format!("$ {}", entrada.texto), true),
            TipoBitacora::Respuesta => (sangria_respuesta, VERDE_SALIDA, entrada.texto.clone(), false),
            TipoBitacora::Agente => (sangria, AMBAR, entrada.texto.clone(), true),
            TipoBitacora::Nota => (sangria, VERDE_MEDIO, format!("» {}", entrada.texto), true),
        };
        let limpio: String = texto.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let por_renglon = (((r.width() - x) / por_letra).floor() as usize).max(8);
        // Antes de cada orden, narración o nota, un respiro: así se ve dónde empieza cada paso.
        let aire = if entrada.tipo == TipoBitacora::Respuesta { 0.0 } else { l.s(5.0) };
        // Lo que cabe: hasta RENGLONES_POR_ENTRADA, y en un hueco chico, lo que quede (lo más
        // nuevo se ve aunque sea recortado).
        let caben = (((y - aire - tope) / pitch).floor().max(0.0) as usize).min(RENGLONES_POR_ENTRADA);
        if caben == 0 {
            break;
        }
        let mut renglones = partir(&limpio, por_renglon);
        // Recortada por falta de lugar (no por su tope): ya no cabe nada más arriba.
        let completa = renglones.len() <= caben || caben == RENGLONES_POR_ENTRADA;
        if renglones.len() > caben {
            renglones.truncate(caben);
            let ultimo = renglones.last_mut().expect("hay renglones");
            *ultimo = format!("{}…", recorta(ultimo, por_renglon.saturating_sub(1)).trim_end_matches('…'));
        }
        let alto = pitch * renglones.len() as f32;
        y -= alto;
        if con_hora {
            l.mono_cabe(pos2(r.left(), y), Align2::LEFT_TOP, &reloj(entrada.ts), tam, tam * 0.8, VERDE_TENUE, sangria);
        }
        for (j, renglon) in renglones.iter().enumerate() {
            l.mono_cabe(pos2(r.left() + x, y + pitch * j as f32), Align2::LEFT_TOP, renglon, tam, tam * 0.8, color, r.width() - x);
        }
        y -= aire;
        if !completa {
            break;
        }
    }
    if entradas.is_empty() {
        l.mono_cabe(pos2(r.left(), r.bottom()), Align2::LEFT_BOTTOM, "esperando la primera orden del agente…", tam, tam * 0.8, VERDE_MEDIO, r.width());
    }
}

/// Debajo del muro, con el agente abierto: Dixie (la mascota, con el gesto de lo que el agente
/// hace), qué dijo el agente que está haciendo, en qué frecuencia, cuánto le queda a la
/// exploración y sus últimos hallazgos; a la derecha, qué puso en el muro. Reglas:
/// - la mascota ocupa un cuadrado a la izquierda, tan alto como el panel (sin pasar del 30 % del ancho);
/// - panel bajo (menos de 330 unidades): frecuencia, reloj y hallazgos van en un solo renglón al pie;
/// - panel alto: van como datos, y debajo la lista de los últimos hallazgos que quepan;
/// - el aviso se queda con los renglones que sobren (de uno a seis).
///
/// `con_terminal`: el agente tiene su terminal en el muro. Sin ella (una exploración lanzada por
/// ssh) el pie no enseña cómo pasarle el teclado ni cómo cerrarla: no hay a quién.
#[allow(clippy::too_many_arguments)]
fn tarea_agente(l: &L, r: Rect, e: &Estado, vista: &str, pausada: bool, gesto: Gesto, cuadro: u32, ts: i64, con_terminal: bool) {
    let c = l.panel(r, "AG-02", &format!("TAREA / {}", l.l2("任務", "TASK")), VERDE_MEDIO);
    let (ancho_u, alto_u) = (c.width() / l.k, c.height() / l.k);
    let lado = l.s(alto_u.min(ancho_u * 0.3).min(380.0));
    dixie::dibujar(l, Rect::from_min_size(pos2(c.left(), c.center().y - lado / 2.0), vec2(lado, lado)), gesto, cuadro);
    let columna = l.s(if ancho_u < 1000.0 { 215.0 } else { 250.0 });
    let derecha = c.right() - columna;
    let x0 = c.left() + lado + l.s(22.0);
    let medio = (derecha - l.s(44.0) - x0).max(l.s(120.0));

    l.mono_cabe(pos2(x0, c.top() + l.s(8.0)), Align2::LEFT_CENTER, &format!("{} · {}", crate::mascota::NOMBRE, gesto.rotulo()), 15.0, 13.0, dixie::color(gesto), medio);

    // Frecuencia: la de la escucha en curso o pedida; si no, la señal fija; si no, barre.
    let m = &e.mascota;
    let frecuencia = e.escucha.en_curso.as_ref().or(e.escucha.pendiente.as_ref()).map(|p| p.mhz).or(e.objetivo.as_ref().map(|s| s.mhz)).map(|f| format!("{f:.4} MHz"));
    let restan = m.restan_s(ts);
    let reloj_restan = restan.map(|s| format!("{:02}:{:02}", s / 60, s % 60));
    let color_reloj = if restan.is_some_and(|s| s <= crate::mascota::CIERRE_S) { AMBAR } else { VERDE };
    let color_hallazgo = |h: &crate::mascota::HallazgoVisto| match h.clase_nombre() {
        "identificado" => VERDE,
        "sin-identificar" => AMBAR,
        _ => VERDE_MEDIO,
    };
    // Lo de abajo se dibuja primero para saber cuánto alto le queda al aviso.
    let tope_aviso = if alto_u < 330.0 {
        let mut partes = vec![frecuencia.unwrap_or_else(|| "BARRIENDO".to_string())];
        if let Some(t) = &reloj_restan {
            partes.push(format!("RESTAN {t}"));
        }
        if m.hallazgos_total > 0 || restan.is_some() {
            partes.push(format!("{} HALLAZGO{}", m.hallazgos_total, if m.hallazgos_total == 1 { "" } else { "S" }));
        }
        let caja = l.mono_cabe(pos2(x0, c.bottom()), Align2::LEFT_BOTTOM, &partes.join(" · "), 17.0, 13.0, color_reloj, medio);
        caja.top() - l.s(6.0)
    } else {
        let paso = l.s(24.0);
        let (tam_dato, pitch_aviso) = (34.0, l.s(34.0));
        // Caben los hallazgos que dejen al menos dos renglones al aviso.
        let libres = c.height() - l.s(26.0) - pitch_aviso * 2.0 - l.alto_dato(tam_dato) - l.s(10.0);
        let lineas = m.hallazgos.len().min(4).min((libres / paso).floor().max(0.0) as usize);
        let y_lista = c.bottom() - paso * lineas as f32;
        let y_datos = y_lista - l.alto_dato(tam_dato) - l.s(2.0);
        let tercio = medio / 3.0;
        let ancho_dato = tercio - l.s(14.0);
        l.dato_cabe(pos2(x0, y_datos), "FRECUENCIA", frecuencia.as_deref().unwrap_or("BARRIENDO"), tam_dato, VERDE, ancho_dato);
        l.dato_cabe(pos2(x0 + tercio, y_datos), "RESTAN", reloj_restan.as_deref().unwrap_or("—"), tam_dato, color_reloj, ancho_dato);
        l.dato_cabe(pos2(x0 + tercio * 2.0, y_datos), "HALLAZGOS", &format!("{}", m.hallazgos_total), tam_dato, if m.hallazgos_total > 0 { AMBAR } else { VERDE_MEDIO }, ancho_dato);
        // Los últimos, el más nuevo arriba. Solo clase y frecuencia: el texto está en el informe.
        for (i, h) in m.hallazgos.iter().rev().take(lineas).enumerate() {
            let texto = format!("{}  {}  {}", reloj(h.ts), h.mhz.map_or("    —    MHz".to_string(), |f| format!("{f:>9.4} MHz")), h.clase_nombre().replace('-', " ").to_uppercase());
            l.mono_cabe(pos2(x0, y_lista + paso * i as f32 + l.s(3.0)), Align2::LEFT_TOP, &texto, 16.0, 13.0, color_hallazgo(h), medio);
        }
        y_datos - l.s(8.0)
    };

    let y_aviso = c.top() + l.s(26.0);
    match &e.aviso_agente {
        Some((_, texto)) => {
            // Renglones partidos por palabras; lo que no quepa se corta con puntos.
            let tam = if ancho_u < 1000.0 { 24.0 } else { 28.0 };
            let pitch = l.s(tam * 1.3);
            let por_letra = (l.ancho("0000000000", tam, FontFamily::Monospace) / 10.0).max(1.0);
            let por_renglon = ((medio / por_letra).floor() as usize).max(8);
            let caben = (((tope_aviso - y_aviso) / pitch).floor() as usize).clamp(1, 6);
            let renglones = partir(texto, por_renglon);
            let sobran = renglones.len() > caben;
            for (i, renglon) in renglones.into_iter().take(caben).enumerate() {
                let s = if i + 1 == caben && sobran { format!("{}…", recorta(&renglon, por_renglon.saturating_sub(1)).trim_end_matches('…')) } else { renglon };
                l.mono_cabe(pos2(x0, y_aviso + pitch * i as f32), Align2::LEFT_TOP, &s, tam, tam * 0.8, AMBAR, medio);
            }
        }
        None => {
            let tam = ((tope_aviso - y_aviso) / l.k * 0.7).clamp(30.0, 64.0);
            l.tit_cabe(pos2(x0, y_aviso), Align2::LEFT_TOP, "EN ESPERA", tam, VERDE_TENUE, medio);
        }
    }

    l.linea(pos2(derecha - l.s(22.0), c.top()), pos2(derecha - l.s(22.0), c.bottom()), 1.0, VERDE_TENUE);
    let renglones = [
        ("EN EL MURO", if vista == "senal" { "SEÑAL FIJA".to_string() } else { vista.to_uppercase() }, VERDE),
        ("ROTACIÓN", if pausada { "DETENIDA".to_string() } else { "ANDANDO".to_string() }, if pausada { AMBAR } else { VERDE }),
    ];
    for (i, (rotulo, valor, color)) in renglones.iter().enumerate() {
        let y = c.top() + l.s(8.0 + 74.0 * i as f32);
        l.mono(pos2(derecha, y), Align2::LEFT_CENTER, rotulo, 15.0, VERDE_MEDIO);
        l.tit_cabe(pos2(derecha, y + l.s(34.0)), Align2::LEFT_CENTER, valor, 40.0, *color, columna);
    }
    if con_terminal {
        l.mono(pos2(derecha, c.bottom() - l.s(34.0)), Align2::LEFT_CENTER, "ALT+TAB  TECLADO AL MURO", 14.0, VERDE_MEDIO);
        l.mono(pos2(derecha, c.bottom() - l.s(12.0)), Align2::LEFT_CENTER, "/exit    CIERRA EL AGENTE", 14.0, VERDE_MEDIO);
    }
}

// ------------------------------------------------------------------ utilidades

fn hora_local(ts: i64) -> (i32, i32, i32) {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: ambos punteros son válidos durante la llamada.
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_hour, tm.tm_min, tm.tm_sec)
}

fn reloj(ts: i64) -> String {
    let (h, m, s) = hora_local(ts);
    format!("{h:02}:{m:02}:{s:02}")
}

fn duracion(seg: u64) -> String {
    format!("{:02}:{:02}:{:02}", seg / 3600, seg / 60 % 60, seg % 60)
}

fn hace(seg: i64) -> String {
    match seg.max(0) {
        s if s < 90 => format!("{s} s"),
        s if s < 5400 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    }
}

fn recorta(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).chain(std::iter::once('…')).collect()
    }
}

/// Parte un texto en renglones de hasta `ancho` letras, cortando en los espacios cuando se puede.
pub fn partir(texto: &str, ancho: usize) -> Vec<String> {
    let ancho = ancho.max(8);
    let mut renglones = vec![String::new()];
    for palabra in texto.split_whitespace() {
        let letras: Vec<char> = palabra.chars().collect();
        // Una palabra más larga que el renglón (una ruta, por ejemplo) se corta donde caiga.
        for trozo in letras.chunks(ancho) {
            let actual = renglones.last_mut().expect("siempre hay un renglón");
            let largo = actual.chars().count();
            if largo > 0 && largo + 1 + trozo.len() > ancho {
                renglones.push(trozo.iter().collect());
            } else {
                if largo > 0 {
                    actual.push(' ');
                }
                actual.extend(trozo);
            }
        }
    }
    renglones
}

/// Paso «redondo» (1, 2, 5 × 10ⁿ) para unas `marcas` divisiones de `tramo`.
fn paso_redondo(tramo: f64, marcas: f64) -> f64 {
    let crudo = (tramo / marcas).max(1e-9);
    let base = 10f64.powf(crudo.log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * base).find(|p| *p >= crudo).unwrap_or(10.0 * base)
}

/// Color de la cascada: negro → verde → ámbar → casi blanco.
fn color_cascada(v: u8) -> [u8; 3] {
    let x = v as f32 / 255.0;
    let mezcla = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as u8);
    if x < 0.45 {
        mezcla([0.0, 0.0, 0.0], [0x18 as f32, 0xc8 as f32, 0x50 as f32], x / 0.45)
    } else if x < 0.8 {
        mezcla([0x18 as f32, 0xc8 as f32, 0x50 as f32], [255.0, 176.0, 0.0], (x - 0.45) / 0.35)
    } else {
        mezcla([255.0, 176.0, 0.0], [255.0, 250.0, 220.0], (x - 0.8) / 0.2)
    }
}

/// Qué decir en grande cuando el motor falla.
fn titular_fallo(error: &str) -> &'static str {
    if error.contains("RADIO SORDO") {
        "RADIO SORDO"
    } else if error.contains("SIN RADIO") || error.contains("sin radio") || error.contains("SoapySDR") {
        "SIN RADIO"
    } else {
        "FALLO DEL MOTOR"
    }
}

// ------------------------------------------------------------ clase de pantalla
//
// Todo el muro se dibuja en «unidades»: una unidad es un píxel del diseño de referencia
// (1920x1080). `clase_de` decide una vez por cuadro cuántos píxeles mide la unidad (`k`) y qué
// forma tiene la pantalla; las reglas de cada vista se escriben contra eso.

/// Proporción de la pantalla: decide cómo se acomodan los paneles.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Forma {
    /// Más alta que ancha: los paneles se apilan.
    Vertical,
    /// 4:3, 5:4 o chica: caben menos columnas y los textos largos se acortan.
    Angosta,
    /// 16:9 y 16:10: el diseño de referencia.
    Normal,
    /// 21:9, 8:3: el ancho de sobra se usa para poner gráficas lado a lado, más columnas o un panel extra.
    Ancha,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Clase {
    /// Píxeles por unidad de diseño.
    pub k: f32,
    pub forma: Forma,
    /// Poco alto (menos de `CHICA_HASTA` unidades): cabecera y pie compactos, fichas encogidas.
    pub chica: bool,
    /// La letra chica del diseño alcanza el mínimo legible. Solo es `false` por debajo del lienzo
    /// mínimo (p. ej. el muro junto al panel del agente en una pantalla chica).
    pub legible: bool,
}

impl Clase {
    pub fn forma_nombre(&self) -> &'static str {
        match self.forma {
            Forma::Vertical => "vertical",
            Forma::Angosta => "angosta",
            Forma::Normal => "normal",
            Forma::Ancha => "ancha",
        }
    }
}

/// Lienzo del diseño apaisado: a esta medida (o más ancho) todo cabe a escala completa.
const LIENZO: (f32, f32) = (1440.0, 1080.0);
/// Lienzo del diseño vertical.
const LIENZO_VERTICAL: (f32, f32) = (1080.0, 1400.0);
/// El lienzo más chico con el que todavía se arma una pantalla (quitando columnas y paneles).
/// Por debajo de esto ya no hay qué quitar: se encoge la letra.
const LIENZO_MINIMO: (f32, f32) = (1040.0, 640.0);
/// La letra chica del diseño (rótulos), en unidades, y lo mínimo que debe medir en píxeles.
const LETRA_CHICA: f32 = 15.0;
const LETRA_MINIMA_PX: f32 = 11.0;
/// Lo más que se encoge un texto para hacerlo caber, en unidades (los rótulos más chicos del diseño).
const LETRA_MINIMA: f32 = 13.0;
/// Alto entre ancho a partir del cual la pantalla se trata como vertical.
const VERTICAL_DESDE: f32 = 1.15;
/// Menos unidades de ancho que esto: angosta.
const ANGOSTA_HASTA: f32 = 1700.0;
/// Ancho entre alto a partir del cual hay ancho de sobra.
const ANCHA_DESDE: f32 = 2.1;
/// Menos unidades de alto que esto: chica.
const CHICA_HASTA: f32 = 900.0;
/// Menos unidades de ancho que esto: además de angosta, estrecha (se quitan paneles secundarios).
const ESTRECHA_HASTA: f32 = 1200.0;

/// La clase de una pantalla de `ancho` x `alto` píxeles.
///
/// La escala es la que hace caber el lienzo de diseño, pero no baja de la que deja la letra chica
/// en `LETRA_MINIMA_PX`: en una pantalla chica el lienzo resulta de menos unidades y las vistas
/// quitan columnas o paneles en vez de achicar la letra.
pub fn clase_de(ancho: f32, alto: f32) -> Clase {
    let vertical = alto > ancho * VERTICAL_DESDE;
    let lienzo = if vertical { LIENZO_VERTICAL } else { LIENZO };
    let k_diseno = (ancho / lienzo.0).min(alto / lienzo.1);
    let k_legible = LETRA_MINIMA_PX / LETRA_CHICA;
    let k = k_diseno.max(k_legible.min(ancho / LIENZO_MINIMO.0).min(alto / LIENZO_MINIMO.1)).max(1e-3);
    let (a, h) = (ancho / k, alto / k);
    let forma = if vertical {
        Forma::Vertical
    } else if a < ANGOSTA_HASTA {
        Forma::Angosta
    } else if a / h >= ANCHA_DESDE {
        Forma::Ancha
    } else {
        Forma::Normal
    };
    Clase { k, forma, chica: !vertical && h < CHICA_HASTA, legible: k >= k_legible - 1e-3 }
}

thread_local! {
    /// Los paneles dibujados en el cuadro, cuando el banco de pruebas pide anotarlos.
    static PANELES: std::cell::RefCell<Option<Vec<Rect>>> = const { std::cell::RefCell::new(None) };
}

fn anotar_panel(r: Rect) {
    PANELES.with(|p| {
        if let Some(v) = p.borrow_mut().as_mut() {
            v.push(r);
        }
    });
}

/// Pincel con la escala de la pantalla.
#[derive(Clone, Copy)]
struct L<'a> {
    p: &'a Painter,
    k: f32,
    japones: bool,
    forma: Forma,
    chica: bool,
    /// Angosta o vertical: caben menos columnas y los textos largos se acortan.
    angosta: bool,
    /// Ancho de la pantalla en unidades.
    ancho_u: f32,
}

impl L<'_> {
    fn s(&self, v: f32) -> f32 {
        v * self.k
    }

    /// Menos de `ESTRECHA_HASTA` unidades de ancho sin ser vertical (800x480).
    fn estrecha(&self) -> bool {
        self.forma != Forma::Vertical && self.ancho_u < ESTRECHA_HASTA
    }

    fn l2<'b>(&self, jp: &'b str, en: &'b str) -> &'b str {
        if self.japones {
            jp
        } else {
            en
        }
    }

    fn mono(&self, pos: Pos2, al: Align2, s: impl ToString, tam: f32, c: Color32) -> Rect {
        self.p.text(pos, al, s, FontId::new(self.s(tam), FontFamily::Monospace), c)
    }

    fn tit(&self, pos: Pos2, al: Align2, s: impl ToString, tam: f32, c: Color32) -> Rect {
        self.p.text(pos, al, s, FontId::new(self.s(tam), FontFamily::Name("titulo".into())), c)
    }

    /// Ancho en píxeles que ocuparía un texto, sin dibujarlo.
    fn ancho(&self, s: &str, tam: f32, familia: FontFamily) -> f32 {
        self.p.layout_no_wrap(s.to_string(), FontId::new(self.s(tam), familia), NEGRO).size().x
    }

    /// Alto en píxeles de un renglón de títulos de tamaño `tam`.
    fn alto_tit(&self, tam: f32) -> f32 {
        self.p.layout_no_wrap("0".to_string(), FontId::new(self.s(tam), FontFamily::Name("titulo".into())), NEGRO).size().y
    }

    /// Tamaño (en unidades de diseño) con el que el texto cabe en `max` píxeles, sin pasar de `tam`.
    fn tam_que_cabe(&self, s: &str, tam: f32, familia: FontFamily, max: f32) -> f32 {
        let a = self.ancho(s, tam, familia);
        if a <= max || a <= 0.0 {
            tam
        } else {
            // Un pelo menos de lo justo: el ancho no escala exactamente con el tamaño.
            tam * (max / a).max(0.2) * 0.99
        }
    }

    /// Título que se encoge hasta caber en `max` píxeles.
    fn tit_cabe(&self, pos: Pos2, al: Align2, s: &str, tam: f32, c: Color32, max: f32) -> Rect {
        self.tit(pos, al, s, self.tam_que_cabe(s, tam, FontFamily::Name("titulo".into()), max.max(1.0)), c)
    }

    /// Texto que se encoge hasta `minimo` y, si aun así no cabe, se recorta. El mínimo nunca baja
    /// de `LETRA_MINIMA`: antes que una letra ilegible, puntos suspensivos.
    fn mono_cabe(&self, pos: Pos2, al: Align2, s: &str, tam: f32, minimo: f32, c: Color32, max: f32) -> Rect {
        let minimo = minimo.max(LETRA_MINIMA);
        let t = self.tam_que_cabe(s, tam, FontFamily::Monospace, max);
        // Se vuelve a medir: con letra muy chica el ancho va por píxeles enteros y encoger no basta.
        if t >= minimo.min(tam) && (t >= tam || self.ancho(s, t, FontFamily::Monospace) <= max) {
            return self.mono(pos, al, s, t, c);
        }
        // Ni con la letra mínima cabe: se recorta, midiendo lo que de verdad ocupa cada letra.
        let por_letra = self.ancho(s, minimo, FontFamily::Monospace) / s.chars().count().max(1) as f32;
        self.mono(pos, al, recorta(s, ((max / por_letra).floor() as usize).max(2)), minimo, c)
    }

    /// Texto partido en renglones que caben en `max` píxeles. Devuelve la `y` donde termina.
    fn parrafo(&self, pos: Pos2, s: &str, tam: f32, c: Color32, max: f32) -> f32 {
        let letras = ((max / (self.s(tam) * 0.61)) as usize).max(12);
        let mut y = pos.y;
        for renglon in partir(s, letras) {
            self.mono(pos2(pos.x, y), Align2::LEFT_TOP, renglon, tam, c);
            y += self.s(tam * 1.35);
        }
        y
    }

    /// Como `parrafo`, pero sin pasar de la `y` de `tope` ni de `lineas` renglones: si sobra texto,
    /// el último renglón termina en «…». Devuelve la `y` donde termina.
    fn parrafo_hasta(&self, pos: Pos2, s: &str, tam: f32, c: Color32, max: f32, tope: f32, lineas: usize) -> f32 {
        let alto = self.s(tam * 1.35);
        let caben = (((tope + 0.5 - pos.y) / alto).floor().max(0.0) as usize).min(lineas);
        // Las letras por renglón salen de lo que mide la letra de verdad, para que ningún renglón
        // tenga que encogerse y quede de otro tamaño que sus vecinos.
        let por_letra = (self.ancho("0000000000", tam, FontFamily::Monospace) / 10.0).max(1.0);
        let letras = ((max / por_letra).floor() as usize).max(12);
        let renglones = partir(s, letras);
        let mut y = pos.y;
        for (i, renglon) in renglones.iter().take(caben).enumerate() {
            let texto: String = if i + 1 == caben && renglones.len() > caben {
                renglon.chars().take(letras - 1).chain(std::iter::once('…')).collect()
            } else {
                renglon.clone()
            };
            self.mono_cabe(pos2(pos.x, y), Align2::LEFT_TOP, &texto, tam, tam * 0.85, c, max);
            y += alto;
        }
        y
    }

    fn linea(&self, a: Pos2, b: Pos2, grosor: f32, c: Color32) {
        self.p.line_segment([a, b], Stroke::new(self.s(grosor).max(1.0), c));
    }

    /// Contorno con dos esquinas cortadas.
    fn puntos_marco(&self, r: Rect, corte: f32) -> Vec<Pos2> {
        let c = self.s(corte);
        vec![
            pos2(r.left() + c, r.top()),
            pos2(r.right(), r.top()),
            pos2(r.right(), r.bottom() - c),
            pos2(r.right() - c, r.bottom()),
            pos2(r.left(), r.bottom()),
            pos2(r.left(), r.top() + c),
        ]
    }

    fn marco(&self, r: Rect, corte: f32, relleno: Color32, borde: Color32, grosor: f32) {
        self.p.add(Shape::convex_polygon(self.puntos_marco(r, corte), relleno, Stroke::new(self.s(grosor).max(1.0), borde)));
    }

    /// Panel numerado con su rótulo. Devuelve el interior. El rótulo se encoge o se recorta para
    /// no salirse de un panel angosto.
    fn panel(&self, r: Rect, numero: &str, rotulo: &str, color: Color32) -> Rect {
        anotar_panel(r.expand(self.s(2.0)));
        self.marco(r, 22.0, Color32::from_rgb(0, 6, 2), color, 2.0);
        let etiqueta = Rect::from_min_size(pos2(r.left() + self.s(34.0), r.top() - self.s(1.0)), vec2(self.s(74.0), self.s(26.0)));
        self.p.rect_filled(etiqueta, 0.0, color);
        self.mono(etiqueta.center(), Align2::CENTER_CENTER, numero, 17.0, NEGRO);
        let x = etiqueta.right() + self.s(12.0);
        let libre = r.right() - self.s(22.0) - x;
        // Si no cabe con el segundo idioma («RÓTULO / 言葉»), se queda solo el rótulo.
        let rotulo = match rotulo.split_once(" / ") {
            Some((solo, _)) if self.ancho(rotulo, 14.0, FontFamily::Monospace) > libre => solo,
            _ => rotulo,
        };
        if libre > self.s(60.0) {
            self.mono_cabe(pos2(x, etiqueta.center().y), Align2::LEFT_CENTER, rotulo, 17.0, 14.0, color, libre);
        }
        Rect::from_min_max(r.min + vec2(self.s(22.0), self.s(40.0)), r.max - vec2(self.s(22.0), self.s(18.0)))
    }

    /// Franjas diagonales de advertencia.
    fn franjas(&self, r: Rect, color: Color32) {
        let p = self.p.with_clip_rect(r);
        let (ancho, h) = (self.s(26.0), r.height());
        let mut x = r.left() - h;
        while x < r.right() {
            p.add(Shape::convex_polygon(
                vec![pos2(x, r.bottom()), pos2(x + h, r.top()), pos2(x + h + ancho, r.top()), pos2(x + ancho, r.bottom())],
                color,
                Stroke::NONE,
            ));
            x += ancho * 2.0;
        }
    }

    fn hexagono(&self, centro: Pos2, radio: f32, relleno: Color32, borde: Color32, grosor: f32) {
        let puntos = (0..6)
            .map(|i| {
                let a = std::f32::consts::PI / 3.0 * i as f32 + std::f32::consts::PI / 6.0;
                centro + vec2(a.cos(), a.sin()) * self.s(radio)
            })
            .collect();
        self.p.add(Shape::convex_polygon(puntos, relleno, Stroke::new(self.s(grosor).max(1.0), borde)));
    }

    /// Texto grande al centro para una pantalla sin nada que mostrar.
    fn vacio(&self, r: Rect, titular: &str, detalle: &str) {
        let max = r.width() - self.s(20.0);
        // En un panel bajo el titular se achica para dejarle lugar al detalle.
        let tam = (r.height() / self.k * 0.3).clamp(30.0, 84.0);
        let f = tam / 84.0;
        self.tit_cabe(r.center() - vec2(0.0, self.s(20.0 * f)), Align2::CENTER_CENTER, titular, tam, VERDE_TENUE, max);
        let letras = ((max / (self.s(20.0) * 0.61)) as usize).max(12);
        for (i, renglon) in partir(detalle, letras).iter().take(4).enumerate() {
            let y = r.center().y + self.s(50.0 * f + 27.0 * i as f32);
            if y + self.s(14.0) > r.bottom() {
                break;
            }
            self.mono(pos2(r.center().x, y), Align2::CENTER_CENTER, renglon, 20.0, VERDE_MEDIO);
        }
    }

    /// Dato con su rótulo arriba; rótulo y valor se encogen para caber en `max` píxeles.
    /// Devuelve la `y` donde sigue el siguiente.
    fn dato_cabe(&self, pos: Pos2, rotulo: &str, valor: &str, tam: f32, color: Color32, max: f32) -> f32 {
        self.mono_cabe(pos, Align2::LEFT_TOP, rotulo, 15.0, 11.0, VERDE_MEDIO, max);
        let r = self.tit_cabe(pos + vec2(0.0, self.s(16.0)), Align2::LEFT_TOP, valor, tam, color, max);
        r.bottom() + self.s(8.0)
    }

    /// Alto que ocupa un `dato_cabe` de tamaño `tam`, con su separación.
    fn alto_dato(&self, tam: f32) -> f32 {
        self.s(16.0) + self.alto_tit(tam) + self.s(8.0)
    }

    /// ¿Cabe un dato de tamaño `tam` empezando en `y` sin pasar de `tope`?
    fn cabe_dato(&self, y: f32, tam: f32, tope: f32) -> bool {
        y + self.alto_dato(tam) - self.s(8.0) <= tope + 0.5
    }

    /// Datos con su rótulo, uno bajo otro dentro de `r`. Al acabarse el alto siguen en otra columna
    /// si el ancho da para una más de `columna` unidades; si no, los que faltan se quedan fuera:
    /// por eso van en orden de importancia. Devuelve la `y` donde terminó la primera columna.
    fn datos(&self, r: Rect, datos: &[(&str, String, Color32)], tam: f32, columna: f32) -> f32 {
        let hueco = self.s(20.0);
        let columnas = (((r.width() + hueco) / (self.s(columna) + hueco)).floor() as usize).max(1);
        let w = (r.width() - hueco * (columnas - 1) as f32) / columnas as f32;
        let (mut col, mut y, mut fin) = (0, r.top(), r.top());
        for (rotulo, valor, color) in datos {
            if !self.cabe_dato(y, tam, r.bottom()) {
                (col, y) = (col + 1, r.top());
                if col >= columnas || !self.cabe_dato(y, tam, r.bottom()) {
                    break;
                }
            }
            y = self.dato_cabe(pos2(r.left() + (w + hueco) * col as f32, y), rotulo, valor, tam, *color, w);
            if col == 0 {
                fin = y;
            }
        }
        fin
    }

    /// Cuánto hay que encoger una ficha que necesita `natural` unidades de alto para que quepa en `r`.
    fn encoge(&self, r: Rect, natural: f32) -> f32 {
        (r.height() / self.s(natural)).clamp(0.55, 1.0)
    }

    /// Altura de renglón y de letra para tablas: no bajan de lo legible en pantallas chicas.
    fn renglon(&self) -> (f32, f32) {
        (self.s(36.0).max(17.0), (self.s(22.0).max(11.0)) / self.k)
    }
}

// --------------------------------------------------------------------- dibujo

/// Reparto de ESPECTRO y SEÑAL FIJA: dos gráficas, la ficha y, si sobra ancho, un panel extra.
struct Graficas {
    arriba: Rect,
    abajo: Option<Rect>,
    info: Rect,
    extra: Option<Rect>,
}

/// Menos alto que esto (en unidades) no da para dos gráficas legibles una sobre otra.
const ALTO_DOS_GRAFICAS: f32 = 520.0;

/// Reglas de las pantallas con gráficas, por clase:
/// - normal y angosta: espectro sobre cascada a la izquierda y la ficha a la derecha (`ancho_info`);
///   si el alto no da para dos gráficas (chica), la cascada es lo primero que se sacrifica;
/// - ancha: espectro y cascada lado a lado, luego la ficha y, con `ancho_extra`, un panel más;
/// - vertical: espectro, cascada y la ficha abajo, a lo ancho (`alto_info`).
fn graficas(l: &L, r: Rect, ancho_info: f32, alto_info: f32, ancho_extra: f32) -> Graficas {
    let hueco = l.s(20.0);
    let apiladas = |g: Rect| {
        if g.height() < l.s(ALTO_DOS_GRAFICAS) {
            return (g, None);
        }
        let arriba = Rect::from_min_max(g.min, pos2(g.right(), g.top() + g.height() * 0.56));
        (arriba, Some(Rect::from_min_max(pos2(g.left(), arriba.bottom() + hueco), g.max)))
    };
    match l.forma {
        Forma::Vertical => {
            let info = Rect::from_min_max(pos2(r.left(), r.bottom() - l.s(alto_info)), r.max);
            let (arriba, abajo) = apiladas(Rect::from_min_max(r.min, pos2(r.right(), info.top() - hueco)));
            Graficas { arriba, abajo, info, extra: None }
        }
        Forma::Ancha => {
            let extra = (ancho_extra > 0.0).then(|| Rect::from_min_max(pos2(r.right() - l.s(ancho_extra), r.top()), r.max));
            let derecha = extra.map_or(r.right(), |x| x.left() - hueco);
            let info = Rect::from_min_max(pos2(derecha - l.s(ancho_info), r.top()), pos2(derecha, r.bottom()));
            let medio = (r.left() + info.left() - hueco) / 2.0;
            let arriba = Rect::from_min_max(r.min, pos2(medio - hueco / 2.0, r.bottom()));
            let abajo = Rect::from_min_max(pos2(medio + hueco / 2.0, r.top()), pos2(info.left() - hueco, r.bottom()));
            Graficas { arriba, abajo: Some(abajo), info, extra }
        }
        _ => {
            let g = Rect::from_min_max(r.min, pos2(r.right() - l.s(ancho_info) - hueco, r.bottom()));
            let info = Rect::from_min_max(pos2(g.right() + hueco, r.top()), r.max);
            let (arriba, abajo) = apiladas(g);
            Graficas { arriba, abajo, info, extra: None }
        }
    }
}

impl Muro {
    fn dibujar(&mut self, ctx: &egui::Context, p: &Painter, rect: Rect, e: &Estado, ahora: Instant) {
        let clase = clase_de(rect.width(), rect.height());
        let k = clase.k;
        let l = L {
            p,
            k,
            japones: self.japones,
            forma: clase.forma,
            chica: clase.chica,
            angosta: matches!(clase.forma, Forma::Angosta | Forma::Vertical),
            ancho_u: rect.width() / k,
        };
        let vista = if self.ajustes_abierto {
            Vista::Ajustes
        } else if self.menu {
            Vista::Menu
        } else if (e.fija.is_some() || e.objetivo.is_some()) && self.captura.as_ref().is_none_or(|c| c.fija_desde.is_some()) {
            Vista::Fija
        } else {
            Vista::Rotacion
        };
        let dial = vista == Vista::Fija && self.tablero.dial().activo;
        self.vista_nombre = match vista {
            Vista::Ajustes => "ajustes",
            Vista::Menu => "menu",
            Vista::Fija if dial => "sintonizador",
            Vista::Fija => "senal",
            Vista::Rotacion => crate::control::PANTALLAS.get(self.rot.actual).copied().unwrap_or("sistema"),
        }
        .to_string();
        let alerta = vista == Vista::Rotacion && (self.rot.en_alerta(ahora) || self.alerta_forzada);
        let fallo = match &e.fase {
            Fase::Fallo(m) => Some(m.as_str()),
            _ => None,
        };
        let ts = crate::registro::ahora();
        // Reglas del marco común, en unidades: (alto de la cabecera, alto del pie, aire bajo el pie,
        // aire entre cabecera/pie y el cuerpo).
        // - vertical: la cabecera lleva un segundo renglón para las teclas;
        // - chica: cabecera y pie compactos, para dejarle el alto al cuerpo.
        let (alto_cabecera, alto_pie, bajo_pie, aire) = match (l.forma, l.chica) {
            (Forma::Vertical, _) => (196.0, 104.0, 18.0, (20.0, 18.0)),
            (_, true) => (96.0, 72.0, 12.0, (14.0, 12.0)),
            _ => (150.0, 104.0, 18.0, (20.0, 18.0)),
        };
        let margen = l.s(28.0);
        let cabecera = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + l.s(alto_cabecera)));
        let pie = Rect::from_min_max(pos2(rect.left() + margen, rect.bottom() - l.s(alto_pie)), rect.max - vec2(margen, l.s(bajo_pie)));
        let cuerpo = Rect::from_min_max(pos2(rect.left() + margen, cabecera.bottom() + l.s(aire.0)), pos2(rect.right() - margen, pie.top() - l.s(aire.1)));

        self.cabecera(&l, cabecera, e, vista, alerta, fallo.is_some(), ts);
        match (vista, self.rot.actual) {
            (Vista::Ajustes, _) => ajustes(&l, cuerpo, &self.panel, &candado(&self.prueba), self.hay_japones),
            (Vista::Menu, _) => menu(&l, cuerpo, e, &self.catalogo, &self.cursor),
            (Vista::Fija, _) if dial => self.sintonizador(ctx, &l, cuerpo, e),
            (Vista::Fija, _) => self.senal_fija(ctx, &l, cuerpo, e),
            (_, 0) => self.espectro(ctx, &l, cuerpo, e, ahora, ts),
            (_, 1) => contactos(&l, cuerpo, e, ts, &self.catalogo),
            (_, 2) => bandas(&l, cuerpo, e, ahora, &self.tablero.seleccion_vigente()),
            (_, 3) => posicion(&l, cuerpo, e, ahora),
            (_, 4) => redes(&l, cuerpo, e, ts),
            (_, 5) => sistema(&l, cuerpo, e, ts),
            _ => alertas(&l, cuerpo, e, ts),
        }
        if let Some(m) = fallo {
            aviso_fallo(&l, cuerpo, m);
        }
        pie_fijo(&l, pie, e, ts, ahora);
    }

    /// Reglas de la cabecera por clase:
    /// - normal: hexágono, título (hasta media pantalla), segundo idioma y teclas en el hueco que
    ///   queda antes del bloque de la derecha (equipo, hora, indicador de pantallas);
    /// - angosta: el título no pasa del 36 % y las teclas van abreviadas;
    /// - chica: todo al 64 % menos la letra de las teclas, que no baja de la mínima; en pantalla
    ///   estrecha las teclas se quedan en lo indispensable;
    /// - vertical: el título toma todo el renglón y el segundo idioma y las teclas bajan a otro.
    fn cabecera(&self, l: &L, r: Rect, e: &Estado, vista: Vista, alerta: bool, fallo: bool, ts: i64) {
        let dial = vista == Vista::Fija && self.tablero.dial().activo;
        let (numero, titulo, jp, en) = match vista {
            Vista::Fija if dial => ("S".to_string(), "SINTONIZADOR", "手動同調", "MANUAL TUNING"),
            Vista::Ajustes => ("C".to_string(), "AJUSTES", "設定", "SETTINGS"),
            Vista::Menu => ("M".to_string(), "SEÑALES", "信号選択", "SIGNAL SELECT"),
            Vista::Fija if e.seguida => ("S".to_string(), "SEÑAL SEGUIDA", "自動追跡", "AUTO TRACKING"),
            Vista::Fija => ("F".to_string(), "SEÑAL FIJA", "追跡", "TRACKING"),
            Vista::Rotacion => {
                let (t, jp, en, _) = PANTALLAS[self.rot.actual];
                (format!("{:02}", self.rot.actual + 1), t, jp, en)
            }
        };
        let vertical = l.forma == Forma::Vertical;
        let f = if l.chica { 0.64 } else { 1.0 };
        let (tam_equipo, tam_hora, radio, paso_hex) = if l.chica { (30.0, 15.0, 9.0, 22.0) } else { (44.0, 20.0, 14.0, 34.0) };
        let (tam_l2, tam_teclas, min_teclas, y_teclas) = if l.chica { (26.0, 15.0, 15.0, 17.0) } else { (40.0, 17.0, 13.0, 24.0) };
        let color = if fallo { ROJO } else if alerta { AMBAR } else { VERDE };
        let cy = r.top() + l.s(70.0 * f);
        let hex = pos2(r.left() + l.s(84.0 * f), cy);
        l.hexagono(hex, 54.0 * f, Color32::from_rgb(0, 10, 3), AMBAR, 3.0);
        l.tit(hex, Align2::CENTER_CENTER, numero, 58.0 * f, AMBAR);

        // Derecha: nombre del equipo, tiempo de sesión y el indicador de pantallas.
        let x = r.right() - l.s(36.0);
        let equipo = l.tit(pos2(x, r.top() + l.s(38.0 * f)), Align2::RIGHT_CENTER, "CENTRAL DOGMA", tam_equipo, VERDE);
        let hora = l.mono(pos2(x, r.top() + l.s(76.0 * f)), Align2::RIGHT_CENTER, format!("{} · T+{}", reloj(ts), duracion(e.inicio.elapsed().as_secs())), tam_hora, VERDE_MEDIO);
        for i in 0..PANTALLAS.len() {
            let c = pos2(x - l.s(radio) - l.s(paso_hex) * (PANTALLAS.len() - 1 - i) as f32, r.top() + l.s(112.0 * f));
            let actual = i == self.rot.actual && vista == Vista::Rotacion;
            l.hexagono(c, radio, if actual { AMBAR } else { NEGRO }, if actual { AMBAR } else { VERDE_TENUE }, 2.0);
        }
        // Lo que queda a la izquierda de ese bloque es para el título, el segundo idioma y las teclas.
        let tope = equipo.left().min(hora.left()).min(x - l.s(radio + paso_hex * (PANTALLAS.len() - 1) as f32 + 16.0)) - l.s(24.0);

        // El título no pasa de la mitad del ancho: en 4:3 «SEÑAL SEGUIDA» se comería la cabecera.
        let x_titulo = r.left() + l.s(164.0 * f);
        let max_titulo = if vertical { tope - x_titulo } else { r.width() * if l.angosta { 0.36 } else { 0.5 } };
        let t = l.tit_cabe(pos2(x_titulo, cy), Align2::LEFT_CENTER, titulo, 118.0 * f, color, max_titulo);
        let giro = if self.captura.is_some() {
            "CAPTURA".to_string()
        } else if self.panel.vigentes.rotacion_s <= 0.0 {
            "SIN ROTACIÓN".to_string()
        } else if self.rot.pausada {
            "ROTACIÓN EN PAUSA".to_string()
        } else {
            match self.rot.falta(Instant::now()) {
                Some(f) if l.angosta => format!("SIGUE EN {:>2} s", f.as_secs() + 1),
                Some(f) => format!("SIGUIENTE EN {:>2} s", f.as_secs() + 1),
                None => "FIJA".to_string(),
            }
        };
        // Chica y estrecha (800x480): solo las teclas indispensables.
        let minimas = l.chica && l.estrecha();
        let sub = match vista {
            Vista::Ajustes if self.panel.lista.is_some() && minimas => "↑↓ ←→ · ENTER · 1 · 0 · C".to_string(),
            Vista::Ajustes if self.panel.lista.is_some() && l.angosta => "↑↓ ←→ · ENTER MARCA · 1 TODAS · 0 NINGUNA · C CERRAR".to_string(),
            Vista::Ajustes if self.panel.lista.is_some() => "↑↓ RENGLÓN · ←→ COLUMNA · ENTER MARCA · 1 TODAS · 0 NINGUNA · RETROCESO VOLVER · C CERRAR".to_string(),
            Vista::Fija if dial && minimas => "←→ DIAL · A AUDIO · B SALIR".to_string(),
            Vista::Fija if dial && l.angosta => "←→ DIAL · ↑↓ PASO · A AUDIO · B SALIR".to_string(),
            Vista::Fija if dial => "←→ DIAL · ↑↓ PASO · TECLEA MHz Y ENTER · A AUDIO · + − VOLUMEN · B VOLVER A BARRER".to_string(),
            Vista::Ajustes if minimas => "↑↓ ←→ · ENTER · C CERRAR".to_string(),
            Vista::Menu if minimas => "←→ ↑↓ · ENTER FIJAR · M".to_string(),
            Vista::Fija if minimas => "A AUDIO · B BARRER · M OTRA".to_string(),
            Vista::Rotacion if minimas => "M SEÑALES · C AJUSTES · T".to_string(),
            Vista::Ajustes => "↑↓ RENGLÓN · ←→ CAMBIAR · ENTER ACCIÓN · C CERRAR".to_string(),
            Vista::Menu if l.angosta => "←→ GRUPO · ↑↓ SEÑAL · ENTER FIJAR · M CERRAR".to_string(),
            Vista::Fija if l.angosta && e.seguida => "A AUDIO · +− VOL · B SALTAR · X EXCLUIR · M OTRA · C AJUSTES".to_string(),
            Vista::Fija if l.angosta => "A AUDIO · +− VOL · B BARRER · M OTRA · C AJUSTES".to_string(),
            Vista::Menu => format!("{} SEÑALES · ←→ GRUPO · ↑↓ SEÑAL · ENTER FIJAR · M CERRAR", self.catalogo.total()),
            Vista::Fija if e.seguida => "A AUDIO · + − VOLUMEN · B SALTAR · X EXCLUIR · M FIJAR OTRA · C AJUSTES".to_string(),
            Vista::Fija => "A AUDIO · + − VOLUMEN · B VOLVER A BARRER · M OTRA SEÑAL · C AJUSTES".to_string(),
            Vista::Rotacion if l.angosta => format!("{}/{} · {giro} · M SEÑALES · C AJUSTES · T AGENTE", self.rot.actual + 1, PANTALLAS.len()),
            Vista::Rotacion => format!("PANTALLA {}/{} · {giro} · M SEÑALES · C AJUSTES · T AGENTE · E EXPLORAR · W ALERTA", self.rot.actual + 1, PANTALLAS.len()),
        };
        // Cuando no se barre todo se dice aquí, en ámbar («SOLO: AVIONES», «3 DE 10 BANDAS»): junto
        // al segundo idioma si los dos caben; si no, en su lugar.
        let marca = self.tablero.resumen_seleccion();
        if vertical {
            let y2 = r.top() + l.s(152.0);
            let segundo = match &marca {
                Some(m) => l.tit(pos2(r.left() + l.s(36.0), y2), Align2::LEFT_CENTER, m, 34.0, AMBAR),
                None => l.tit(pos2(r.left() + l.s(36.0), y2), Align2::LEFT_CENTER, l.l2(jp, en), 34.0, VERDE_MEDIO),
            };
            l.mono_cabe(pos2(segundo.right() + l.s(20.0), y2 + l.s(2.0)), Align2::LEFT_CENTER, &sub, 17.0, 15.0, VERDE_MEDIO, x - segundo.right() - l.s(20.0));
        } else {
            let x_sub = t.right() + l.s(28.0 * f);
            let libre = (tope - x_sub).max(l.s(40.0));
            let y_l2 = cy - l.s(22.0 * f);
            let familia = || FontFamily::Name("titulo".into());
            match &marca {
                Some(m) if l.ancho(l.l2(jp, en), tam_l2, familia()) + l.ancho(m, tam_l2, familia()) + l.s(30.0) <= libre => {
                    let segundo = l.tit(pos2(x_sub - l.s(2.0), y_l2), Align2::LEFT_CENTER, l.l2(jp, en), tam_l2, VERDE_MEDIO);
                    l.tit(pos2(segundo.right() + l.s(26.0), y_l2), Align2::LEFT_CENTER, m, tam_l2, AMBAR);
                }
                Some(m) => drop(l.tit_cabe(pos2(x_sub - l.s(2.0), y_l2), Align2::LEFT_CENTER, m, tam_l2, AMBAR, libre)),
                None => drop(l.tit_cabe(pos2(x_sub - l.s(2.0), y_l2), Align2::LEFT_CENTER, l.l2(jp, en), tam_l2, VERDE_MEDIO, libre)),
            }
            l.mono_cabe(pos2(x_sub, cy + l.s(y_teclas)), Align2::LEFT_CENTER, &sub, tam_teclas, min_teclas, VERDE_MEDIO, libre);
        }

        // Banda bajo el título: una línea, o franjas de advertencia si hay alerta o fallo.
        let (sobre, bajo, tam_banda) = if l.chica { (10.0, 6.0, 15.0) } else { (14.0, 10.0, 20.0) };
        let banda = Rect::from_min_max(pos2(r.left() + l.s(28.0), r.bottom() - l.s(sobre)), pos2(r.right() - l.s(28.0), r.bottom() + l.s(bajo)));
        // Un encabezado SAME recién oído se anuncia en cualquier pantalla. El fallo manda sobre él,
        // y él sobre el contacto nuevo. Una prueba se dice como prueba: franja quieta y atenuada.
        let same = e.alerta.ultimo_same.as_ref().filter(|s| (0..SAME_RECIENTE_S).contains(&(ts - s.ts)));
        if fallo || alerta || same.is_some() {
            let (c, texto, encendida) = if fallo {
                (ROJO, format!("{} · FALLO · REINTENTANDO", l.l2("警告", "WARNING")), true)
            } else if let Some(s) = same {
                let prueba = crate::same::es_prueba(&s.same.evento);
                let evento = crate::same::evento(&s.same.evento).map(str::to_uppercase).unwrap_or_else(|| s.same.evento.clone());
                let texto = if prueba {
                    format!("SAME · PRUEBA · {evento} · HACE {}", hace(ts - s.ts).to_uppercase())
                } else {
                    format!("{} · ALERTA SAME · {evento} · HACE {}", l.l2("警告", "WARNING"), hace(ts - s.ts).to_uppercase())
                };
                // Lo que no quepa en la banda se recorta.
                let caben = ((banda.width() - l.s(120.0)) / (l.s(tam_banda + 2.0) * 0.62)) as usize;
                (AMBAR, recorta(&texto, caben.max(12)), !prueba && (self.captura.is_some() || ts % 2 == 0))
            } else {
                // Parpadeo lento: medio segundo sí, medio no.
                (AMBAR, format!("{} · CONTACTO NUEVO · {}", l.l2("警告", "WARNING"), l.l2("新規信号", "NEW SIGNAL")), self.alerta_forzada || ts % 2 == 0 || !alerta)
            };
            l.franjas(banda, if encendida { c } else { c.gamma_multiply(0.45) });
            let caja = Rect::from_center_size(banda.center(), vec2(l.s(tam_banda + 2.0) * texto.chars().count() as f32 * 0.62 + l.s(40.0), banda.height()));
            l.p.rect_filled(caja, 0.0, NEGRO);
            l.mono(caja.center(), Align2::CENTER_CENTER, texto, tam_banda, c);
        } else {
            l.linea(pos2(banda.left(), banda.center().y), pos2(banda.right(), banda.center().y), 2.0, VERDE_TENUE);
            l.p.rect_filled(Rect::from_min_size(pos2(banda.left(), banda.center().y - l.s(4.0)), vec2(l.s(220.0), l.s(8.0))), 0.0, VERDE_MEDIO);
        }
    }

    fn espectro(&mut self, ctx: &egui::Context, l: &L, r: Rect, e: &Estado, ahora: Instant, ts: i64) {
        // Sigue al plan en curso, sin cambiar de plan más seguido de lo que se alcanza a leer.
        let actual = e.plan_actual.unwrap_or(0);
        let visto_valido = e.planes.get(self.plan_visto.0).is_some_and(|v| v.traza.is_some());
        if actual != self.plan_visto.0
            && e.planes.get(actual).is_some_and(|v| v.traza.is_some())
            && (!visto_valido || ahora.duration_since(self.plan_visto.1) >= MINIMO_POR_PLAN)
        {
            self.plan_visto = (actual, ahora);
        }
        // Reparto: ver `graficas`. En pantalla ancha el panel extra son los avisos de la sesión.
        let g = graficas(l, r, 390.0, 330.0, 520.0);
        let dentro = l.panel(g.arriba, "A-01", &format!("ESPECTRO / {}", l.l2("電波強度", "SIGNAL LEVEL")), VERDE_MEDIO);
        let dentro_c = g.abajo.map(|abajo| l.panel(abajo, "A-02", &format!("CASCADA / {}", l.l2("時間変化", "WATERFALL")), VERDE_MEDIO));
        let info_d = l.panel(g.info, "A-03", &format!("PLAN / {}", l.l2("計画", "PLAN")), VERDE_MEDIO);
        if let Some(extra) = g.extra {
            let d = l.panel(extra, "A-04", &format!("AVISOS / {}", l.l2("異常", "ANOMALIES")), VERDE_MEDIO);
            lista_avisos(l, d, e, ts);
        }

        let Some(v) = e.planes.get(self.plan_visto.0).filter(|v| v.traza.is_some()) else {
            l.vacio(dentro, "SIN BARRIDO", "esperando el primer barrido");
            return;
        };
        traza(l, dentro, v, e.umbral_db, true);
        if let Some(dentro_c) = dentro_c {
            self.cascada(ctx, l, dentro_c, v, self.plan_visto.0, None);
        }
        ficha_plan(l, info_d, v);
    }
}

/// La ficha del plan que se ve en ESPECTRO. Angosta y alta (a la derecha) va todo en columna y, si
/// falta alto, se encoge y deja fuera los últimos datos; apaisada (pantalla vertical) lleva el
/// nombre a la izquierda y los datos en columnas.
fn ficha_plan(l: &L, d: Rect, v: &VistaPlan) {
    // En orden de importancia: los últimos son los que se quedan fuera si no hay lugar.
    let datos = [
        ("RANGO  MHz", format!("{:.3} – {:.3}", v.inicio_mhz, v.fin_mhz), VERDE),
        ("PASO / MODULACIÓN", format!("{} kHz · {}", v.paso_khz, v.modulacion.to_uppercase()), VERDE),
        ("PISO DE RUIDO", format!("{:.1} dB", v.piso_db), VERDE),
        ("CONTACTOS EN EL BARRIDO", format!("{}", v.contactos), VERDE),
        ("BARRIDOS / DURACIÓN", format!("{} · {:.2} s", v.barridos, v.segundos), VERDE),
    ];
    let nombre = v.nombre.to_uppercase();
    let titulo = recorta(&v.titulo, 34);
    if d.width() > l.s(700.0) {
        let col = l.s(300.0);
        l.tit_cabe(d.left_top(), Align2::LEFT_TOP, &nombre, 96.0, AMBAR, col);
        l.mono_cabe(pos2(d.left(), d.top() + l.s(108.0)), Align2::LEFT_TOP, &titulo, 17.0, 13.0, VERDE, col);
        l.mono(pos2(d.left(), d.bottom()), Align2::LEFT_BOTTOM, "dB relativos, sin calibrar", 14.0, VERDE_TENUE);
        l.datos(Rect::from_min_max(pos2(d.left() + col + l.s(30.0), d.top()), d.max), &datos, 42.0, 280.0);
        return;
    }
    let f = l.encoge(d, 530.0);
    let x = d.left();
    let mut y = d.top();
    l.tit_cabe(pos2(x, y), Align2::LEFT_TOP, &nombre, 96.0 * f, AMBAR, d.width());
    y += l.s(100.0 * f);
    l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, &titulo, 17.0, 13.0, VERDE, d.width());
    y += l.s(36.0 * f.max(0.7));
    l.datos(Rect::from_min_max(pos2(x, y), pos2(d.right(), d.bottom() - l.s(22.0))), &datos, 42.0 * f, f32::MAX);
    l.mono(pos2(x, d.bottom()), Align2::LEFT_BOTTOM, "dB relativos, sin calibrar", 14.0, VERDE_TENUE);
}

impl Muro {
    /// Cascada de una vista. `clave` distingue de quién es la textura, que solo se vuelve a subir
    /// cuando llega otro barrido. `por_fila`: segundos por fila, si se conocen.
    fn cascada(&mut self, ctx: &egui::Context, l: &L, r: Rect, v: &VistaPlan, clave: usize, por_fila: Option<f32>) {
        let Some(t) = &v.traza else { return };
        let ancho = t.db.len();
        let filas = crate::tablero::FILAS_CASCADA;
        let vigente = self.cascada.as_ref().is_some_and(|(pl, b, _)| *pl == clave && *b == v.barridos);
        if !vigente && ancho > 0 {
            let mut rgb = vec![0u8; ancho * filas * 3];
            for (y, fila) in v.cascada.iter().take(filas).enumerate() {
                for (x, valor) in fila.iter().take(ancho).enumerate() {
                    rgb[(y * ancho + x) * 3..(y * ancho + x) * 3 + 3].copy_from_slice(&color_cascada(*valor));
                }
            }
            let imagen = egui::ColorImage::from_rgb([ancho, filas], &rgb);
            match &mut self.cascada {
                Some((pl, b, tex)) => {
                    tex.set(imagen, egui::TextureOptions::NEAREST);
                    (*pl, *b) = (clave, v.barridos);
                }
                None => self.cascada = Some((clave, v.barridos, ctx.load_texture("cascada", imagen, egui::TextureOptions::NEAREST))),
            }
        }
        let zona = Rect::from_min_max(pos2(r.left() + l.s(70.0), r.top()), r.max);
        let visibles = v.cascada.len().clamp(24, filas);
        if let Some((_, _, tex)) = &self.cascada {
            // Con pocos barridos se muestran filas gruesas en vez de una raya arriba de un cuadro negro.
            l.p.image(tex.id(), zona, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, visibles as f32 / filas as f32)), Color32::WHITE);
        }
        let fondo = match por_fila {
            Some(seg) => format!("-{:.0} s", visibles as f32 * seg),
            None => format!("-{visibles}"),
        };
        l.mono(pos2(zona.left() - l.s(10.0), zona.top()), Align2::RIGHT_TOP, "AHORA", 14.0, VERDE_MEDIO);
        l.mono(pos2(zona.left() - l.s(10.0), zona.bottom()), Align2::RIGHT_BOTTOM, fondo, 14.0, VERDE_MEDIO);
        l.mono(pos2(zona.right(), zona.bottom() + l.s(2.0)), Align2::RIGHT_TOP, format!("{:+.0} a {:+.0} dB sobre el piso", CASCADA_DB.0, CASCADA_DB.1), 13.0, VERDE_TENUE);
    }

    /// El receptor quieto en una señal: acercamiento, cascada rápida y nivel.
    fn senal_fija(&mut self, ctx: &egui::Context, l: &L, r: Rect, e: &Estado) {
        // Reparto: ver `graficas`. Aquí no hay panel extra: la ficha ya trae la historia del nivel.
        let g = graficas(l, r, 450.0, 400.0, 0.0);
        let dentro = l.panel(g.arriba, "F-01", &format!("ACERCAMIENTO / {}", l.l2("拡大", "ZOOM")), VERDE_MEDIO);
        let dentro_c = g.abajo.map(|abajo| l.panel(abajo, "F-02", &format!("CASCADA / {}", l.l2("時間変化", "WATERFALL")), VERDE_MEDIO));
        let d = l.panel(g.info, "F-03", &format!("SEÑAL / {}", l.l2("目標", "TARGET")), AMBAR);

        let Some(f) = &e.fija else {
            let nombre = e.objetivo.as_ref().map(|s| format!("{:.4} MHz · {}", s.mhz, s.nombre)).unwrap_or_default();
            l.vacio(dentro, "SINTONIZANDO", &format!("el receptor termina lo que estaba haciendo y se queda en {nombre}"));
            return;
        };
        if f.vista.traza.is_some() {
            traza(l, dentro, &f.vista, e.umbral_db, true);
            if let Some(dentro_c) = dentro_c {
                self.cascada(ctx, l, dentro_c, &f.vista, usize::MAX, Some(crate::fija::PERIODO.as_secs_f32()));
            }
        } else {
            l.vacio(dentro, "SINTONIZANDO", "esperando la primera lectura");
        }
        ficha_fija(l, d, e, f);
    }
}

impl Muro {
    /// El sintonizador manual: la señal fija con el dial a la vista. El espectro arriba y, abajo,
    /// la cascada o (tecla L) la lista de memorias; si no hay alto para dos paneles, la lista
    /// toma el lugar del espectro mientras esté abierta. A la derecha, la ficha del dial.
    fn sintonizador(&mut self, ctx: &egui::Context, l: &L, r: Rect, e: &Estado) {
        let dial = self.tablero.dial();
        let oferta = self.tablero.oferta();
        let g = graficas(l, r, 450.0, 400.0, 0.0);
        let (espectro, cascada, lista) = match (self.memorias.visible, g.abajo) {
            (true, Some(abajo)) => (Some(g.arriba), None, Some(abajo)),
            (true, None) => (None, None, Some(g.arriba)),
            (false, abajo) => (Some(g.arriba), abajo, None),
        };
        let dentro = espectro.map(|z| l.panel(z, "S-01", &format!("ACERCAMIENTO / {}", l.l2("拡大", "ZOOM")), VERDE_MEDIO));
        let dentro_c = cascada.map(|z| l.panel(z, "S-02", &format!("CASCADA / {}", l.l2("時間変化", "WATERFALL")), VERDE_MEDIO));
        let dentro_l = lista.map(|z| l.panel(z, "S-04", &format!("MEMORIAS / {}", l.l2("記憶", "MEMORIES")), VERDE_MEDIO));
        let d = l.panel(g.info, "S-03", &format!("DIAL / {}", l.l2("同調", "TUNING")), AMBAR);

        // Lo medido vale solo si el receptor ya está en la frecuencia del dial.
        let fija = e.fija.as_ref().filter(|f| (f.senal.mhz - dial.mhz).abs() < 1e-6);
        if let Some(dentro) = dentro {
            match fija {
                Some(f) if f.vista.traza.is_some() => {
                    traza(l, dentro, &f.vista, e.umbral_db, true);
                    if let Some(dentro_c) = dentro_c {
                        self.cascada(ctx, l, dentro_c, &f.vista, usize::MAX, Some(crate::fija::PERIODO.as_secs_f32()));
                    }
                }
                _ => l.vacio(dentro, "SINTONIZANDO", &format!("el receptor termina lo que estaba haciendo y se queda en {:.4} MHz", dial.mhz)),
            }
        }
        if let Some(dentro_l) = dentro_l {
            lista_memorias(l, dentro_l, &self.memorias);
        }
        // Nombre: el del catálogo si hay una señal conocida ahí; si no, el de la memoria.
        let senal = dial.senal(&oferta);
        let renglones = self.memorias.renglones();
        let memoria = self.memorias.cursor.and_then(|i| renglones.get(i)).filter(|m| (m.mhz - dial.mhz).abs() < 0.002);
        let nombre = self
            .catalogo
            .buscar(senal.hz())
            .map(|s| s.nombre.clone())
            .or_else(|| memoria.filter(|m| !m.nombre.is_empty()).map(|m| m.nombre.clone()))
            .unwrap_or_else(|| "Frecuencia manual".to_string());
        let plan = oferta.plan_de(dial.mhz).map(|p| p.nombre.to_uppercase());
        // La ganancia es la del plan que cubre la frecuencia o, si ninguno, la del más cercano.
        let ganancia = self.tablero.ganancia();
        let ganancia = match oferta.plan_cercano(dial.mhz).and_then(|p| ganancia.de(&p.nombre).map(|g| (p, g.db))) {
            Some((p, Some(db))) => format!("{db:.1} dB · {}", p.nombre.to_uppercase()),
            Some((p, None)) => format!("DEL CHIP · {}", p.nombre.to_uppercase()),
            None => "—".to_string(),
        };
        let propias = renglones.iter().filter(|m| m.propia).count();
        let memorias = format!("{propias} · {}", renglones.len() - propias);
        ficha_dial(l, d, e, fija, &FichaDial { dial: &dial, senal: &senal, nombre: &nombre, plan: plan.as_deref(), ganancia: &ganancia, memorias: &memorias, aviso_memorias: self.memorias.propias.ilegible.as_deref() });
    }
}

/// Lo que la ficha del dial necesita además del estado.
struct FichaDial<'a> {
    dial: &'a crate::sintonizador::Dial,
    senal: &'a Senal,
    nombre: &'a str,
    plan: Option<&'a str>,
    ganancia: &'a str,
    /// «propias · del barrido».
    memorias: &'a str,
    aviso_memorias: Option<&'a str>,
}

/// Ayuda de teclas del sintonizador, de lo más usado a lo menos: se dibujan las que quepan.
const AYUDA_DIAL: [&str; 7] = [
    "←→ DIAL · ↑↓ PASO · REPÁG/AVPÁG ×10",
    "0-9 Y PUNTO, ENTER: IR A ESA FRECUENCIA",
    "O MODO · J K SILENCIADOR · A AUDIO",
    "U D: BUSCAR LA SIGUIENTE SEÑAL",
    "N P MEMORIAS · L LISTA · G GUARDAR",
    "X BORRAR · I ORDEN · V PLAN · R REFRESCAR",
    "B VOLVER A BARRER",
];

/// La ficha del dial, en tres bloques: dónde está (nombre, frecuencia o lo que se teclea, paso,
/// modo y sonido), cómo llega (nivel, silenciador, ganancia, memorias y el aviso) y la ayuda de
/// teclas. Reglas, como en la ficha de la señal fija:
/// - a la derecha (angosta y alta): un bloque bajo otro; si falta alto se encoge y se quedan
///   fuera, en este orden, la ayuda, las memorias y el silenciador;
/// - apaisada (pantalla vertical): los tres bloques lado a lado.
fn ficha_dial(l: &L, d: Rect, e: &Estado, fija: Option<&crate::tablero::Fija>, x: &FichaDial) {
    let dial = x.dial;
    let apaisada = d.width() > l.s(700.0);
    let fz = l.encoge(d, if apaisada { 330.0 } else { 760.0 });
    let (ca, cb, cc) = if apaisada {
        let w = (d.width() - l.s(60.0)) / 3.0;
        let col = |i: usize| Rect::from_min_size(pos2(d.left() + (w + l.s(30.0)) * i as f32, d.top()), vec2(w, d.height()));
        (col(0), col(1), col(2))
    } else {
        (d, d, d)
    };

    // Dónde está.
    let x0 = ca.left();
    let mut y = ca.top();
    l.tit_cabe(pos2(x0, y), Align2::LEFT_TOP, &recorta(&x.nombre.to_uppercase(), 26), 40.0 * fz, AMBAR, ca.width());
    y += l.s(44.0 * fz);
    let (texto, color) = if dial.tecleo.is_empty() { (format!("{:.4}", dial.mhz), VERDE) } else { (format!("{}_", dial.tecleo), AMBAR) };
    let mhz = l.tit_cabe(pos2(x0, y), Align2::LEFT_TOP, &texto, 104.0 * fz, color, ca.width() - l.s(56.0));
    l.mono(pos2(mhz.right() + l.s(10.0), mhz.bottom() - l.s(22.0 * fz)), Align2::LEFT_BOTTOM, "MHz", 20.0, VERDE_MEDIO);
    y = mhz.bottom() + l.s(2.0);
    let paso = dial.paso_khz();
    let paso = if paso >= 1000.0 { format!("{:.0} MHz", paso / 1e3) } else { format!("{paso} kHz") };
    let modo = crate::audio::Modo::de(x.senal);
    let escucha = match (dial.modo, modo) {
        (crate::sintonizador::Escucha::Auto, Some(m)) => format!("AUTO: {}", m.rotulo()),
        (crate::sintonizador::Escucha::Auto, None) => "AUTO: DIGITAL".to_string(),
        (m, _) => m.rotulo().to_string(),
    };
    let linea = format!("PASO {paso} · {escucha} · {}", x.plan.map_or("FUERA DE PLAN".to_string(), |p| format!("PLAN {p}")));
    l.mono_cabe(pos2(x0, y), Align2::LEFT_TOP, &linea, 17.0, 13.0, VERDE, ca.width());
    y += l.s(30.0);
    let a = &e.audio;
    let (texto, c) = match (&a.aviso, a.activo, a.pedido, modo) {
        (Some(m), ..) => (format!("SIN AUDIO · {}", recorta(m, 60)), AMBAR),
        (_, true, _, Some(m)) => (format!("AUDIO ENCENDIDO · {} · VOLUMEN {}/10", m.rotulo(), a.volumen), AMBAR),
        (_, false, true, _) => ("AUDIO · ABRIENDO…".to_string(), AMBAR),
        (_, _, _, None) => ("SIN AUDIO · el plan es digital: O elige el modo".to_string(), VERDE_TENUE),
        (_, _, _, Some(m)) => (format!("AUDIO APAGADO · A PARA OÍR ({})", m.rotulo()), VERDE_MEDIO),
    };
    let caja = Rect::from_min_max(pos2(x0, y), pos2(ca.right(), y + l.s(34.0)));
    l.marco(caja, 8.0, if a.activo { Color32::from_rgb(20, 14, 0) } else { NEGRO }, c, 1.5);
    if let Some(linea) = partir(&texto, 44).first() {
        l.mono_cabe(pos2(caja.left() + l.s(12.0), caja.center().y), Align2::LEFT_CENTER, linea, 15.0, 13.0, c, caja.width() - l.s(24.0));
    }
    y += l.s(46.0);

    // Cómo llega.
    let (x0, mut y) = if apaisada { (cb.left(), cb.top()) } else { (x0, y) };
    let (ancho, tope) = (cb.width(), cb.bottom());
    let hay = fija.is_some_and(|f| f.lecturas > 0);
    let presente = fija.is_some_and(|f| f.presente);
    let sobre_piso = fija.map_or(f32::NAN, |f| f.sobre_piso_db);
    let color = if presente { AMBAR } else { VERDE_MEDIO };
    if l.cabe_dato(y, 64.0 * fz, tope) {
        let nivel = if hay { format!("{sobre_piso:+.1} dB") } else { "—".into() };
        if hay {
            let estado = if dial.calla(sobre_piso) { "CALLADA" } else if presente { "PRESENTE" } else { "SIN SEÑAL" };
            l.mono(pos2(cb.right(), y), Align2::RIGHT_TOP, estado, 17.0, color);
        }
        y = l.dato_cabe(pos2(x0, y), "NIVEL SOBRE EL PISO", &nivel, 64.0 * fz, color, ancho - l.s(110.0));
    }
    if let Some(r) = fija.and_then(|f| f.rds.as_ref()) {
        y = bloque_rds(l, x0, y, ancho, tope, fz, r);
    }
    if l.cabe_dato(y, 38.0 * fz, tope) {
        let silenciador = if dial.silenciador_db > 0.0 { format!("+{:.0} dB", dial.silenciador_db) } else { "ABIERTO".into() };
        l.dato_cabe(pos2(x0, y), "SILENCIADOR", &silenciador, 38.0 * fz, VERDE, ancho * 0.4 - l.s(10.0));
        y = l.dato_cabe(pos2(x0 + ancho * 0.4, y), "GANANCIA", x.ganancia, 38.0 * fz, VERDE, ancho * 0.6);
    }
    if l.cabe_dato(y, 38.0 * fz, tope) {
        y = l.dato_cabe(pos2(x0, y), "MEMORIAS PROPIAS · DEL BARRIDO", x.memorias, 38.0 * fz, VERDE, ancho);
    }
    // El aviso del dial (tope, frecuencia mal tecleada, búsqueda, memoria guardada) o el de un
    // archivo de memorias que no se pudo leer.
    let aviso = dial.aviso.as_deref().or(x.aviso_memorias).or(dial.buscando.then_some("BUSCANDO…"));
    if let Some(aviso) = aviso {
        let letras = ((ancho / (l.s(15.0) * 0.61)) as usize).clamp(12, 60);
        for linea in partir(aviso, letras).iter().take(3) {
            if y + l.s(21.0) > tope {
                break;
            }
            l.mono_cabe(pos2(x0, y), Align2::LEFT_TOP, linea, 15.0, 13.0, AMBAR, ancho);
            y += l.s(21.0);
        }
        y += l.s(6.0);
    }

    // La ayuda de teclas: las que quepan.
    let (x0, mut y, ancho, tope) = if apaisada { (cc.left(), cc.top(), cc.width(), cc.bottom()) } else { (x0, y + l.s(4.0), ancho, tope) };
    for linea in AYUDA_DIAL {
        if y + l.s(21.0) > tope {
            break;
        }
        l.mono_cabe(pos2(x0, y), Align2::LEFT_TOP, linea, 14.0, 13.0, VERDE_MEDIO, ancho);
        y += l.s(21.0);
    }
}

/// El RDS de la estación (señal fija o sintonizador): el nombre grande, tipo, PI y calidad, y el
/// texto en hasta dos renglones. Lo escribió la estación: se pinta tal cual, sin interpretarlo
/// (ya viene sin caracteres de control y con su tope). Pone lo que quepa antes de `tope`.
fn bloque_rds(l: &L, x: f32, mut y: f32, ancho: f32, tope: f32, fz: f32, r: &crate::rds::EnVivo) -> f32 {
    use crate::rds::{del_aire, nombre_pty, MAX_PS, MAX_RT};
    let lec = &r.lectura;
    if !l.cabe_dato(y, 40.0 * fz, tope) {
        return y;
    }
    let nombre = lec.ps.as_deref().map(|p| format!("«{}»", del_aire(p, MAX_PS))).unwrap_or_else(|| "SIN NOMBRE".into());
    y = l.dato_cabe(pos2(x, y), "RDS · NOMBRE DE LA ESTACIÓN", &nombre, 40.0 * fz, AMBAR, ancho);
    if y + l.s(21.0) <= tope {
        let mut partes = Vec::new();
        if let Some(p) = lec.pty.filter(|p| *p != 0) {
            partes.push(nombre_pty(p).to_uppercase());
        }
        if let Some(pi) = lec.pi {
            partes.push(format!("PI {pi:04X}"));
        }
        partes.push(format!("{:.0} % BLOQUES", lec.calidad()));
        l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, &partes.join(" · "), 15.0, 13.0, VERDE, ancho);
        y += l.s(21.0);
    }
    let (texto, completo) = match (&lec.rt_completo, &lec.rt) {
        (Some(t), _) => (Some(t), true),
        (None, Some(t)) => (Some(t), false),
        _ => (None, false),
    };
    if let Some(t) = texto {
        let t = del_aire(t, MAX_RT) + if completo { "" } else { " …" };
        let letras = ((ancho / (l.s(15.0) * 0.61)) as usize).clamp(12, 70);
        for linea in partir(&t, letras).iter().take(2) {
            if y + l.s(21.0) > tope {
                break;
            }
            l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, linea, 15.0, 13.0, AMBAR, ancho);
            y += l.s(21.0);
        }
    }
    y + l.s(8.0)
}

/// La lista de memorias del sintonizador: las propias primero (con su cuadro lleno, en ámbar) y
/// luego las que salieron del barrido, con su plan y las veces que se han visto.
fn lista_memorias(l: &L, d: Rect, m: &crate::sintonizador::Lista) {
    let renglones = m.renglones();
    let propias = renglones.iter().filter(|r| r.propia).count();
    // En pantalla angosta todo va abreviado para dejarle lugar al nombre.
    let plan = m.plan.as_deref().map_or("TODOS".to_string(), str::to_uppercase);
    let cabecera = if l.angosta {
        format!("{propias} PROPIAS · {} DEL BARRIDO · {} · {plan}", renglones.len() - propias, m.orden.rotulo())
    } else {
        format!("{propias} PROPIAS · {} DEL BARRIDO · ORDEN (I) {} · PLAN (V) {plan}", renglones.len() - propias, m.orden.rotulo())
    };
    l.mono_cabe(pos2(d.left(), d.top()), Align2::LEFT_TOP, &cabecera, 14.0, 13.0, VERDE_MEDIO, d.width());
    let mut y0 = d.top() + l.s(24.0);
    if let Some(aviso) = m.propias.ilegible.as_ref().or(m.aviso.as_ref()) {
        l.mono_cabe(pos2(d.left(), y0), Align2::LEFT_TOP, aviso, 14.0, 13.0, AMBAR, d.width());
        y0 += l.s(22.0);
    }
    l.linea(pos2(d.left(), y0 - l.s(3.0)), pos2(d.right(), y0 - l.s(3.0)), 1.0, VERDE_TENUE);
    let pie = l.s(20.0);
    let zona = Rect::from_min_max(pos2(d.left(), y0), pos2(d.right(), d.bottom() - pie));
    if renglones.is_empty() {
        if zona.height() > l.s(60.0) {
            l.vacio(zona, "SIN MEMORIAS", "G guarda la frecuencia del dial · las del barrido aparecen cuando la base tenga contactos");
        }
        return;
    }
    let (alto, tam) = l.renglon();
    let letra = l.s(tam) * 0.61;
    let x_mhz = d.left() + l.s(22.0);
    let x_nombre = x_mhz + l.s(tam * 1.35) * 0.47 * 9.4;
    let ancho_derecha = if l.angosta { (d.width() * 0.3).min(letra * 0.9 * 17.0) } else { (d.width() * 0.4).min(letra * 0.9 * 30.0) };
    let letras_nombre = (((d.right() - ancho_derecha - x_nombre) / letra) as usize).saturating_sub(1).clamp(4, 40);
    let caben = ((zona.height() / alto).floor() as usize).max(1);
    let cursor = m.cursor.filter(|i| *i < renglones.len());
    let primera = cursor.unwrap_or(0).saturating_sub(caben / 2).min(renglones.len().saturating_sub(caben));
    for (i, r) in renglones.iter().enumerate().skip(primera).take(caben) {
        let y = y0 + alto * (i - primera) as f32 + alto / 2.0;
        let actual = cursor == Some(i);
        if actual {
            l.p.rect_filled(Rect::from_min_max(pos2(d.left() - l.s(8.0), y - alto / 2.0 + 1.0), pos2(d.right(), y + alto / 2.0 - 1.0)), 0.0, AMBAR);
        }
        let c = if actual { NEGRO } else if r.propia { AMBAR } else { VERDE };
        if r.propia {
            l.p.rect_filled(Rect::from_center_size(pos2(d.left() + l.s(7.0), y), vec2(l.s(10.0), l.s(10.0))), 0.0, c);
        }
        l.tit(pos2(x_mhz, y), Align2::LEFT_CENTER, format!("{:.4}", r.mhz), tam * 1.35, c);
        let nombre = if r.nombre.is_empty() { "sin nombre" } else { r.nombre.as_str() };
        l.mono(pos2(x_nombre, y), Align2::LEFT_CENTER, recorta(nombre, letras_nombre), tam, c);
        let derecha = match (r.propia, l.angosta) {
            (true, false) => format!("{} · PROPIA", r.modo.rotulo()),
            (true, true) => r.modo.rotulo().to_string(),
            (false, false) => format!("{} · {} · ×{}", r.modo.rotulo(), r.plan.to_uppercase(), r.veces),
            (false, true) => format!("{} ×{}", r.plan.to_uppercase(), r.veces),
        };
        l.mono_cabe(pos2(d.right(), y), Align2::RIGHT_CENTER, &derecha, tam * 0.9, 13.0, c, ancho_derecha - letra);
    }
    let cual = cursor.map_or("—".to_string(), |i| (i + 1).to_string());
    l.mono_cabe(pos2(d.right(), d.bottom() - pie + l.s(4.0)), Align2::RIGHT_TOP, &format!("{cual} de {} · N P recorre · cuadro lleno = propia", renglones.len()), 14.0, 13.0, VERDE_MEDIO, d.width());
}

/// La ficha de la señal fija, en tres bloques: quién es (nombre, frecuencia, sonido), cómo llega
/// (nivel, desvío, presencia) y la historia del nivel.
/// - a la derecha (angosta y alta): un bloque bajo otro; si falta alto se encoge todo y, en este
///   orden, se quedan fuera la historia, el tiempo fija y el desvío;
/// - apaisada (pantalla vertical): los tres bloques lado a lado.
fn ficha_fija(l: &L, d: Rect, e: &Estado, f: &crate::tablero::Fija) {
    let s = &f.senal;
    let apaisada = d.width() > l.s(700.0);
    let fz = l.encoge(d, if apaisada { 330.0 } else { 700.0 });
    let (ca, cb, cc) = if apaisada {
        let w = (d.width() - l.s(60.0)) / 3.0;
        let col = |i: usize| Rect::from_min_size(pos2(d.left() + (w + l.s(30.0)) * i as f32, d.top()), vec2(w, d.height()));
        (col(0), col(1), col(2))
    } else {
        (d, d, d)
    };

    // Quién es.
    let x = ca.left();
    let mut y = ca.top();
    // Con la ficha encogida el nombre va en un solo renglón, recortado si hace falta.
    let nombre = s.nombre.to_uppercase();
    let renglones = if fz < 0.8 { vec![recorta(&nombre, 24)] } else { partir(&nombre, 20) };
    for linea in renglones.iter().take(2) {
        l.tit_cabe(pos2(x, y), Align2::LEFT_TOP, linea, 52.0 * fz, AMBAR, ca.width());
        y += l.s(54.0 * fz);
    }
    let mhz = l.tit_cabe(pos2(x, y), Align2::LEFT_TOP, &format!("{:.4}", s.mhz), 104.0 * fz, VERDE, ca.width() - l.s(56.0));
    l.mono(pos2(mhz.right() + l.s(10.0), mhz.bottom() - l.s(22.0 * fz)), Align2::LEFT_BOTTOM, "MHz", 20.0, VERDE_MEDIO);
    y = mhz.bottom() + l.s(2.0);
    let ficha = [s.indicativo.as_str(), &s.modulacion.to_uppercase(), &format!("{} kHz", s.ancho_khz)].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, &ficha, 17.0, 13.0, VERDE, ca.width());
    y += l.s(30.0);

    // Sonido: apagado de fábrica, se alterna con A.
    let a = &e.audio;
    let modo = crate::audio::Modo::de(s);
    let (texto, c) = match (&a.aviso, a.activo, a.pedido, modo) {
        (Some(m), ..) => (format!("SIN AUDIO · {}", recorta(m, 60)), AMBAR),
        (_, true, _, Some(m)) => (format!("AUDIO ENCENDIDO · {} · VOLUMEN {}/10", m.rotulo(), a.volumen), AMBAR),
        (_, false, true, _) => ("AUDIO · ABRIENDO…".to_string(), AMBAR),
        (_, _, _, None) => ("SIN AUDIO · señal digital".to_string(), VERDE_TENUE),
        (_, _, _, Some(m)) => (format!("AUDIO APAGADO · A PARA OÍR ({})", m.rotulo()), VERDE_MEDIO),
    };
    let caja = Rect::from_min_max(pos2(x, y), pos2(ca.right(), y + l.s(34.0)));
    l.marco(caja, 8.0, if a.activo { Color32::from_rgb(20, 14, 0) } else { NEGRO }, c, 1.5);
    if let Some(linea) = partir(&texto, 44).first() {
        l.mono_cabe(pos2(caja.left() + l.s(12.0), caja.center().y), Align2::LEFT_CENTER, linea, 15.0, 13.0, c, caja.width() - l.s(24.0));
    }
    y += l.s(46.0);

    // Cómo llega.
    let (x, mut y) = if apaisada { (cb.left(), cb.top()) } else { (x, y) };
    let (ancho, tope) = (cb.width(), cb.bottom());
    let hay = f.lecturas > 0;
    let color = if f.presente { AMBAR } else { VERDE_MEDIO };
    if l.cabe_dato(y, 78.0 * fz, tope) {
        let nivel = if hay { format!("{:+.1} dB", f.sobre_piso_db) } else { "—".into() };
        if hay {
            l.mono(pos2(cb.right(), y), Align2::RIGHT_TOP, if f.presente { "PRESENTE" } else { "SIN SEÑAL" }, 17.0, color);
        }
        y = l.dato_cabe(pos2(x, y), "NIVEL SOBRE EL PISO", &nivel, 78.0 * fz, color, ancho - l.s(110.0));
    }
    if let Some(r) = &f.rds {
        y = bloque_rds(l, x, y, ancho, tope, fz, r);
    }
    if l.cabe_dato(y, 40.0 * fz, tope) {
        let desvio = if f.presente { format!("{:+.1} kHz", f.desvio_hz / 1e3) } else { "—".into() };
        l.dato_cabe(pos2(x, y), "DESVÍO DEL CENTRO", &desvio, 40.0 * fz, VERDE, ancho * 0.52 - l.s(10.0));
        let presencia = if hay { format!("{:.0} %", 100.0 * f.presentes as f64 / f.lecturas as f64) } else { "—".into() };
        y = l.dato_cabe(pos2(x + ancho * 0.52, y), "TIEMPO PRESENTE", &presencia, 40.0 * fz, VERDE, ancho * 0.48);
    }
    if l.cabe_dato(y, 40.0 * fz, tope) {
        y = match f.seguida {
            // Una señal seguida se suelta sola: se dice cuánto le queda como máximo.
            Some(tope_s) => {
                let resta = (tope_s - f.desde.elapsed().as_secs_f64()).max(0.0);
                l.dato_cabe(pos2(x, y), "SEGUIDA DESDE HACE / SUELTA A MÁS TARDAR EN", &format!("{} · {resta:.0} s", duracion(f.desde.elapsed().as_secs())), 40.0 * fz, VERDE, ancho)
            }
            None => l.dato_cabe(pos2(x, y), "FIJA DESDE HACE / LECTURAS", &format!("{} · {}", duracion(f.desde.elapsed().as_secs()), f.lecturas), 40.0 * fz, VERDE, ancho),
        };
    }

    // Historia del nivel: los últimos minutos, lo más reciente a la derecha.
    let h = if apaisada {
        Rect::from_min_max(pos2(cc.left(), cc.top() + l.s(22.0)), pos2(cc.right(), cc.bottom() - l.s(24.0)))
    } else {
        Rect::from_min_max(pos2(x, y + l.s(22.0)), pos2(d.right(), d.bottom() - l.s(24.0)))
    };
    if h.height() > l.s(50.0) {
        l.mono(pos2(h.left(), h.top() - l.s(20.0)), Align2::LEFT_TOP, "NIVEL EN EL TIEMPO", 15.0, VERDE_MEDIO);
        l.p.rect_stroke(h, 0.0, Stroke::new(1.0_f32, VERDE_TENUE), egui::StrokeKind::Inside);
        let tope = f.historia.iter().copied().fold(40.0f32, f32::max);
        let y_de = |db: f32| h.bottom() - (db / tope).clamp(0.0, 1.0) * h.height();
        let yu = y_de(e.umbral_db);
        l.p.extend(Shape::dashed_line(&[pos2(h.left(), yu), pos2(h.right(), yu)], Stroke::new(1.0_f32, AMBAR), l.s(8.0), l.s(6.0)));
        let n = crate::tablero::MAX_HISTORIA as f32;
        let desde = n - f.historia.len() as f32;
        let puntos: Vec<Pos2> = f.historia.iter().enumerate().map(|(i, db)| pos2(h.left() + h.width() * (desde + i as f32) / (n - 1.0), y_de(*db))).collect();
        if puntos.len() > 1 {
            l.p.add(Shape::line(puntos, Stroke::new(l.s(2.0).max(1.0), VERDE)));
        }
        l.mono_cabe(pos2(h.right(), h.bottom() + l.s(3.0)), Align2::RIGHT_TOP, &format!("últimos {:.0} s · tope {tope:.0} dB", n * crate::fija::PERIODO.as_secs_f32()), 13.0, 13.0, VERDE_TENUE, h.width());
    }
}

/// La pantalla de ajustes: los renglones y el detalle del elegido. Reglas:
/// - normal, angosta y ancha: renglones a la izquierda, detalle a la derecha (560 unidades);
/// - estrecha: el detalle se angosta a 420 y sus textos se parten a ese ancho;
/// - vertical: renglones arriba, detalle abajo a lo ancho.
fn ajustes(l: &L, r: Rect, panel: &Panel, prueba: &Prueba, hay_japones: bool) {
    let hueco = l.s(20.0);
    let (lista, detalle) = if l.forma == Forma::Vertical {
        let corte = r.top() + r.height() * 0.58;
        (Rect::from_min_max(r.min, pos2(r.right(), corte)), Rect::from_min_max(pos2(r.left(), corte + hueco), r.max))
    } else {
        let ancho_d = l.s(if l.estrecha() { 420.0 } else { 560.0 });
        let lista = Rect::from_min_max(r.min, pos2(r.right() - ancho_d - hueco, r.bottom()));
        (lista, Rect::from_min_max(pos2(lista.right() + hueco, r.top()), r.max))
    };
    if panel.lista.is_some() {
        bandas_a_barrer(l, lista, detalle, panel);
        return;
    }
    let d = l.panel(lista, "C-01", &format!("AJUSTES / {}", l.l2("設定", "SETTINGS")), VERDE_MEDIO);
    let alto = (d.height() / FILAS.len() as f32).min(l.s(88.0));
    let actual = panel.actual();
    for (i, fila) in FILAS.iter().enumerate() {
        let caja = Rect::from_min_size(pos2(d.left(), d.top() + alto * i as f32), vec2(d.width(), alto - l.s(8.0)));
        let elegida = *fila == actual;
        if elegida {
            l.marco(caja, 12.0, AMBAR, AMBAR, 1.0);
        }
        let (c, c2) = if elegida { (NEGRO, NEGRO) } else { (VERDE, VERDE_MEDIO) };
        let tam = (alto / l.k * 0.46).min(40.0);
        // El título se queda con poco más de la mitad del renglón y el valor con el resto.
        let util = caja.width() - l.s(36.0);
        let t = l.tit_cabe(pos2(caja.left() + l.s(18.0), caja.center().y), Align2::LEFT_CENTER, fila.titulo(), tam, c, util * 0.55);
        let texto = panel.texto(*fila);
        let valor = recorta(&if *fila == Fila::Salida { texto.to_uppercase() } else { texto }, 34);
        let valor = if elegida && !fila.es_accion() { format!("<  {valor}  >") } else { valor };
        l.tit_cabe(pos2(caja.right() - l.s(18.0), caja.center().y), Align2::RIGHT_CENTER, &valor, tam, if fila.es_accion() { c2 } else { c }, util - t.width() - l.s(24.0));
    }

    let f = l.panel(detalle, "C-02", &format!("DETALLE / {}", l.l2("詳細", "DETAIL")), AMBAR);
    let x = f.left();
    // Letras por renglón: las del diseño, o menos si el panel es más angosto.
    let letras = |tam: f32, tope: usize| ((f.width() / (l.s(tam) * 0.61)) as usize).clamp(12, tope);

    // Abajo: dónde queda guardado, o por qué no se pudo guardar. Se mide primero porque lo de
    // arriba no debe encimársele.
    let (texto, c) = match &panel.aviso {
        Some(m) => (format!("NO SE GUARDÓ (el cambio vale hasta cerrar) · {m}"), ROJO),
        None => (format!("Los cambios aplican al momento y se guardan en {}", panel.ruta.display()), VERDE_MEDIO),
    };
    let lineas = partir(&texto, letras(15.0, 50));
    let mut yb = f.bottom() - l.s(21.0) * lineas.len().min(4) as f32;
    let tope = yb - l.s(8.0);
    for linea in lineas.iter().take(4) {
        l.mono(pos2(x, yb), Align2::LEFT_TOP, linea, 15.0, c);
        yb += l.s(21.0);
    }

    let mut y = f.top();
    for linea in partir(actual.titulo(), 24).iter().take(2) {
        l.tit_cabe(pos2(x, y), Align2::LEFT_TOP, linea, 48.0, AMBAR, f.width());
        y += l.s(50.0);
    }
    y += l.s(8.0);
    // Un renglón de texto, si todavía cabe antes del bloque de abajo.
    let renglon = |y: &mut f32, x: f32, texto: &str, tam: f32, paso: f32, c: Color32| {
        if *y + l.s(paso) <= tope {
            l.mono(pos2(x, *y), Align2::LEFT_TOP, texto, tam, c);
            *y += l.s(paso);
        }
    };
    for linea in partir(actual.ayuda(), letras(16.0, 50)) {
        renglon(&mut y, x, &linea, 16.0, 23.0, VERDE);
    }
    y += l.s(18.0);
    match actual {
        Fila::Salida | Fila::Probar => {
            renglon(&mut y, x, "SALIDAS DISPONIBLES", 15.0, 26.0, VERDE_MEDIO);
            for id in panel.salidas() {
                let elegida = id == panel.vigentes.salida;
                let nombre = crate::ajustes::nombre_salida(&id, &panel.dispositivos);
                let c = if elegida { AMBAR } else { VERDE_MEDIO };
                if y + l.s(27.0) <= tope {
                    l.mono(pos2(x, y), Align2::LEFT_TOP, if elegida { "▶" } else { "·" }, 17.0, c);
                }
                renglon(&mut y, x + l.s(26.0), &recorta(&nombre, letras(17.0, 49).saturating_sub(3)), 17.0, 27.0, c);
            }
            if panel.dispositivos.is_empty() {
                y += l.s(6.0);
                for linea in partir("No se detectó ninguna otra salida. Conecta un monitor con bocinas, una tarjeta USB o una bocina Bluetooth y vuelve a abrir AJUSTES.", letras(15.0, 50)) {
                    renglon(&mut y, x, &linea, 15.0, 21.0, VERDE_MEDIO);
                }
            }
            y += l.s(14.0);
            let (texto, c) = match prueba {
                Prueba::Nada => (String::new(), VERDE_MEDIO),
                Prueba::Sonando => ("PRUEBA · sonando…".to_string(), AMBAR),
                Prueba::Bien => ("PRUEBA · el reproductor terminó sin error. Si no se oyó, revisa el volumen de la bocina o elige otra salida.".to_string(), VERDE),
                Prueba::Fallo(m) => (format!("PRUEBA · FALLÓ · {m}"), ROJO),
            };
            for linea in partir(&texto, letras(15.0, 50)).iter().take(6) {
                renglon(&mut y, x, linea, 15.0, 21.0, c);
            }
        }
        Fila::Idioma if !hay_japones => {
            for linea in partir("Este equipo no tiene fuente japonesa: se usa inglés.", letras(15.0, 60)) {
                renglon(&mut y, x, &linea, 15.0, 21.0, AMBAR);
            }
        }
        _ => {}
    }
}

/// Un renglón con casilla: la casilla, el nombre y, a la derecha, un texto que se recorta si no cabe.
fn renglon_casilla(l: &L, caja: Rect, cursor: bool, marcada: bool, apagada: bool, nombre: &str, derecha: &str) {
    if cursor {
        l.marco(caja, 8.0, AMBAR, AMBAR, 1.0);
    }
    let (c, c2) = if cursor { (NEGRO, NEGRO) } else if apagada { (VERDE_MEDIO, VERDE_TENUE) } else { (VERDE, VERDE_MEDIO) };
    let lado = (caja.height() * 0.5).min(l.s(26.0));
    let casilla = Rect::from_center_size(pos2(caja.left() + l.s(14.0) + lado / 2.0, caja.center().y), vec2(lado, lado));
    l.p.rect_stroke(casilla, 0.0, Stroke::new(l.s(2.0).max(1.0), c), egui::StrokeKind::Inside);
    if marcada {
        l.p.rect_filled(casilla.shrink(lado * 0.24), 0.0, c);
    }
    let tam = (caja.height() / l.k * 0.5).min(34.0);
    let x = casilla.right() + l.s(12.0);
    let util = caja.right() - l.s(14.0) - x;
    let t = l.tit_cabe(pos2(x, caja.center().y), Align2::LEFT_CENTER, nombre, tam, c, util * 0.5);
    let libre = caja.right() - l.s(14.0) - t.right() - l.s(16.0);
    if !derecha.is_empty() && libre > l.s(90.0) {
        l.mono_cabe(pos2(caja.right() - l.s(14.0), caja.center().y), Align2::RIGHT_CENTER, derecha, 15.0, 13.0, c2, libre);
    }
}

/// La lista de «BANDAS A BARRER»: los planes con su casilla a la izquierda; a la derecha los
/// modos rápidos y los turnos de decodificador, y abajo la ayuda o el aviso de un cambio que no
/// se aceptó. Usa el mismo reparto que AJUSTES (en vertical, planes arriba y lo demás abajo).
fn bandas_a_barrer(l: &L, lista: Rect, detalle: Rect, panel: &Panel) {
    use crate::ajustes::Item;
    let cursor = panel.item();
    let sel = &panel.vigentes.seleccion;
    let o = &panel.oferta;
    let d = l.panel(lista, "C-03", &format!("BANDAS A BARRER / {}", l.l2("周波数帯", "BANDS")), VERDE_MEDIO);
    if o.planes.is_empty() {
        l.vacio(d, "SIN PLANES", "bandas.toml no trae planes que elegir");
    }
    let alto = (d.height() / o.planes.len().max(1) as f32).min(l.s(64.0));
    for (i, p) in o.planes.iter().enumerate() {
        let caja = Rect::from_min_size(pos2(d.left(), d.top() + alto * i as f32), vec2(d.width(), alto - l.s(5.0)));
        let marcada = sel.plan(&p.nombre);
        renglon_casilla(l, caja, cursor == Some(Item::Plan(i)), marcada, !marcada, &p.nombre.to_uppercase(), &format!("{:.3}–{:.3}", p.inicio_mhz, p.fin_mhz));
    }

    let f = l.panel(detalle, "C-04", &format!("MODOS Y TURNOS / {}", l.l2("選択", "MODES")), AMBAR);
    // Abajo: el aviso de lo que no se aceptó, o cómo queda. Se mide primero para no encimarse.
    let (texto, c) = match &panel.aviso_lista {
        Some(m) => (m.clone(), ROJO),
        None => (format!("{} · aplica en la siguiente vuelta", o.resumen(sel).unwrap_or_else(|| "SE BARRE TODO".into())), VERDE_MEDIO),
    };
    let letras = ((f.width() / (l.s(15.0) * 0.61)) as usize).clamp(12, 60);
    let lineas: Vec<String> = partir(&texto, letras).into_iter().take(3).collect();
    let abajo = l.s(21.0) * lineas.len() as f32 + l.s(6.0);
    let rotulo = l.s(24.0);
    let renglones = 3 + o.turnos.len();
    let alto = ((f.height() - abajo - rotulo * 2.0) / renglones as f32).min(l.s(64.0));
    let mut y = f.top();
    l.mono_cabe(pos2(f.left(), y), Align2::LEFT_TOP, "MODOS RÁPIDOS", 15.0, 13.0, VERDE_MEDIO, f.width());
    y += rotulo;
    for modo in [crate::ajustes::Rapido::Todo, crate::ajustes::Rapido::Aviones, crate::ajustes::Rapido::Alertas] {
        let item = Item::Modo(modo);
        let caja = Rect::from_min_size(pos2(f.left(), y), vec2(f.width(), alto - l.s(5.0)));
        renglon_casilla(l, caja, cursor == Some(item), panel.marcado(item), false, modo.titulo(), "");
        y += alto;
    }
    l.mono_cabe(pos2(f.left(), y + l.s(2.0)), Align2::LEFT_TOP, "TURNOS DE DECODIFICADOR", 15.0, 13.0, VERDE_MEDIO, f.width());
    y += rotulo;
    for (i, t) in o.turnos.iter().enumerate() {
        let caja = Rect::from_min_size(pos2(f.left(), y), vec2(f.width(), alto - l.s(5.0)));
        let marcada = sel.turno(&t.nombre, t.de_fabrica);
        renglon_casilla(l, caja, cursor == Some(Item::Turno(i)), marcada, !marcada, &t.nombre.to_uppercase(), &t.titulo);
        y += alto;
    }
    let mut yb = f.bottom() - l.s(21.0) * lineas.len() as f32;
    for linea in &lineas {
        l.mono(pos2(f.left(), yb), Align2::LEFT_TOP, linea, 15.0, c);
        yb += l.s(21.0);
    }
}

/// El menú de señales conocidas: grupos, lista del grupo y ficha de la señal bajo el cursor. Reglas:
/// - normal, angosta y ancha: grupos (330), lista y ficha (450);
/// - estrecha: la ficha es lo primero que se sacrifica y los grupos se angostan (240);
/// - vertical: grupos y lista arriba, ficha abajo a lo ancho.
fn menu(l: &L, r: Rect, e: &Estado, cat: &Catalogo, cursor: &Cursor) {
    if cat.vacio() {
        l.vacio(r, "SIN CATÁLOGO", "no se encontró catalogo.toml · pasa la ruta con --catalogo <archivo>");
        return;
    }
    let hueco = l.s(20.0);
    let (grupos, lista, ficha) = if l.forma == Forma::Vertical {
        let corte = r.bottom() - l.s(330.0);
        let grupos = Rect::from_min_max(r.min, pos2(r.left() + l.s(300.0), corte - hueco));
        (grupos, Rect::from_min_max(pos2(grupos.right() + hueco, r.top()), pos2(r.right(), corte - hueco)), Some(Rect::from_min_max(pos2(r.left(), corte), r.max)))
    } else if l.estrecha() {
        let grupos = Rect::from_min_max(r.min, pos2(r.left() + l.s(240.0), r.bottom()));
        (grupos, Rect::from_min_max(pos2(grupos.right() + hueco, r.top()), r.max), None)
    } else {
        let (ancho_g, ancho_f) = (l.s(330.0), l.s(450.0));
        let grupos = Rect::from_min_max(r.min, pos2(r.left() + ancho_g, r.bottom()));
        let ficha = Rect::from_min_max(pos2(r.right() - ancho_f, r.top()), r.max);
        (grupos, Rect::from_min_max(pos2(grupos.right() + hueco, r.top()), pos2(ficha.left() - hueco, r.bottom())), Some(ficha))
    };
    let n_grupo = cursor.grupo.min(cat.grupos.len() - 1);
    let grupo = &cat.grupos[n_grupo];

    let dg = l.panel(grupos, "M-01", &format!("GRUPOS / {}", l.l2("分類", "GROUPS")), VERDE_MEDIO);
    let alto_g = (dg.height() / cat.grupos.len() as f32).min(l.s(86.0));
    // Renglones bajos: solo el nombre, centrado; la descripción no cabe debajo.
    let bajo = alto_g < l.s(64.0);
    for (i, g) in cat.grupos.iter().enumerate() {
        let caja = Rect::from_min_size(pos2(dg.left(), dg.top() + alto_g * i as f32), vec2(dg.width(), alto_g - l.s(8.0)));
        let actual = i == n_grupo;
        if actual {
            l.marco(caja, 12.0, AMBAR, AMBAR, 1.0);
        }
        let (c, c2) = if actual { (NEGRO, NEGRO) } else { (VERDE, VERDE_MEDIO) };
        let cuenta = l.tit(pos2(caja.right() - l.s(14.0), caja.center().y - l.s(if bajo { 0.0 } else { 6.0 })), Align2::RIGHT_CENTER, g.senales.len(), (alto_g / l.k * 0.6).min(34.0), c);
        let libre = cuenta.left() - caja.left() - l.s(26.0);
        l.tit_cabe(pos2(caja.left() + l.s(14.0), caja.center().y - l.s(if bajo { 0.0 } else { 8.0 })), Align2::LEFT_CENTER, &g.nombre.to_uppercase(), (alto_g / l.k * 0.5).min(44.0), c, libre);
        if !bajo {
            let letras = ((libre / (l.s(13.0) * 0.61)) as usize).min(26);
            l.mono(pos2(caja.left() + l.s(14.0), caja.bottom() - l.s(6.0)), Align2::LEFT_BOTTOM, recorta(&g.titulo, letras), 13.0, c2);
        }
    }

    let titulo = if grupo.titulo.is_empty() { grupo.nombre.to_uppercase() } else { grupo.titulo.to_uppercase() };
    let d = l.panel(lista, "M-02", &recorta(&titulo, 44), VERDE_MEDIO);
    let (alto, tam) = l.renglon();
    // Columnas medidas en letras (ver `contactos`): el nombre se queda con lo que sobre.
    let letra = l.s(tam) * 0.61;
    let letras_ind = if l.angosta { 7 } else { 11 };
    let x_nombre = d.left() + l.s(tam * 1.35) * 0.47 * 9.4;
    // En pantalla angosta el ancho en kHz se queda solo en la ficha: ese lugar es para el nombre.
    let x_khz = d.right() - if l.angosta { 0.0 } else { letra * 0.9 * 4.4 };
    let x_modo = x_khz - letra * 0.9 * 6.0;
    let x_ind = x_modo - letra * 0.9 * (letras_ind as f32 + 1.0);
    let letras_nombre = (((x_ind - x_nombre) / letra) as usize).saturating_sub(1).clamp(6, 30);
    for (x, nombre) in [(d.left(), "MHz"), (x_nombre, "NOMBRE"), (x_ind, if l.angosta { "INDIC." } else { "INDICATIVO" }), (x_modo, "MODO"), (x_khz, if l.angosta { "" } else { "kHz" })] {
        l.mono(pos2(x, d.top()), Align2::LEFT_TOP, nombre, 14.0, VERDE_MEDIO);
    }
    let y0 = d.top() + l.s(28.0);
    l.linea(pos2(d.left(), y0 - l.s(4.0)), pos2(d.right(), y0 - l.s(4.0)), 1.0, VERDE_TENUE);
    let caben = (((d.bottom() - y0) / alto).floor() as usize).max(1);
    let fila = cursor.fila().min(grupo.senales.len() - 1);
    // La lista se desplaza para dejar el cursor a media altura.
    let primera = fila.saturating_sub(caben / 2).min(grupo.senales.len().saturating_sub(caben));
    for (i, s) in grupo.senales.iter().enumerate().skip(primera).take(caben) {
        let y = y0 + alto * (i - primera) as f32 + alto / 2.0;
        let actual = i == fila;
        if actual {
            l.p.rect_filled(Rect::from_min_max(pos2(d.left() - l.s(8.0), y - alto / 2.0 + 1.0), pos2(d.right(), y + alto / 2.0 - 1.0)), 0.0, AMBAR);
        }
        let c = if actual { NEGRO } else if !s.sintonizable() { VERDE_TENUE } else { VERDE };
        l.tit(pos2(d.left(), y), Align2::LEFT_CENTER, format!("{:.4}", s.mhz), tam * 1.35, c);
        l.mono(pos2(x_nombre, y), Align2::LEFT_CENTER, recorta(&s.nombre, letras_nombre), tam, c);
        l.mono(pos2(x_ind, y), Align2::LEFT_CENTER, recorta(&s.indicativo, letras_ind), tam * 0.9, c);
        l.mono(pos2(x_modo, y), Align2::LEFT_CENTER, recorta(&s.modulacion.to_uppercase(), 5), tam * 0.9, c);
        if !l.angosta {
            l.mono(pos2(x_khz, y), Align2::LEFT_CENTER, format!("{:.0}", s.ancho_khz), tam * 0.9, c);
        }
        if !s.confirmada {
            l.mono(pos2(x_nombre - l.s(4.0), y), Align2::RIGHT_CENTER, "?", tam, if actual { NEGRO } else { AMBAR });
        }
    }
    l.mono_cabe(pos2(d.right(), d.bottom() + l.s(2.0)), Align2::RIGHT_TOP, &format!("{} de {} · ? = sin confirmar en fuente pública", fila + 1, grupo.senales.len()), 14.0, 13.0, VERDE_MEDIO, d.width());

    let (Some(ficha), Some(s)) = (ficha, grupo.senales.get(fila)) else { return };
    let df = l.panel(ficha, "M-03", &format!("FICHA / {}", l.l2("詳細", "DETAIL")), AMBAR);
    ficha_senal(l, df, e, s);
}

/// La ficha de una señal del catálogo. A la derecha va en columna y se encoge si falta alto;
/// apaisada (pantalla vertical) lleva nombre, frecuencia y botón a la izquierda y los datos en
/// columnas a la derecha (la nota es lo que se sacrifica).
fn ficha_senal(l: &L, df: Rect, e: &Estado, s: &Senal) {
    let apaisada = df.width() > l.s(700.0);
    let fz = l.encoge(df, if apaisada { 330.0 } else { 650.0 });
    let ca = if apaisada { Rect::from_min_max(df.min, pos2(df.left() + df.width() * 0.38, df.bottom())) } else { df };
    let xf = ca.left();
    let mut y = ca.top();
    for linea in partir(&s.nombre.to_uppercase(), 20).iter().take(2) {
        l.tit_cabe(pos2(xf, y), Align2::LEFT_TOP, linea, 52.0 * fz, AMBAR, ca.width());
        y += l.s(54.0 * fz);
    }
    let mhz = l.tit_cabe(pos2(xf, y), Align2::LEFT_TOP, &format!("{:.4}", s.mhz), 104.0 * fz, VERDE, ca.width() - l.s(56.0));
    l.mono(pos2(mhz.right() + l.s(10.0), mhz.bottom() - l.s(22.0 * fz)), Align2::LEFT_BOTTOM, "MHz", 20.0, VERDE_MEDIO);
    y = mhz.bottom() + l.s(8.0);
    let boton = Rect::from_min_max(pos2(xf, df.bottom() - l.s(54.0)), pos2(ca.right(), df.bottom()));

    let plan = e.planes.iter().find(|p| s.mhz >= p.inicio_mhz && s.mhz <= p.fin_mhz).map(|p| p.nombre.to_uppercase()).unwrap_or("NINGUNO".into());
    let tolerancia = (s.ancho_hz() / 2.0).max(10e3);
    let vista = e.vistos.iter().filter(|v| (v.canal_hz as f64 - s.hz()).abs() <= tolerancia).max_by(|a, b| a.snr_db.total_cmp(&b.snr_db));
    let sesion = match vista {
        Some(v) => (format!("+{:.0} dB · {} veces", v.snr_db, v.veces), AMBAR),
        None => ("no detectada".to_string(), VERDE_MEDIO),
    };
    let datos = [
        ("INDICATIVO", if s.indicativo.is_empty() { "—".to_string() } else { s.indicativo.clone() }, VERDE),
        ("MODULACIÓN / ANCHO", format!("{} · {} kHz", s.modulacion.to_uppercase(), s.ancho_khz), VERDE),
        ("FUENTE", if s.confirmada { "confirmada".to_string() } else { "sin confirmar".to_string() }, if s.confirmada { VERDE } else { AMBAR }),
        ("PLAN QUE LA BARRE", plan, VERDE),
        ("EN ESTA SESIÓN", sesion.0, sesion.1),
    ];
    if apaisada {
        l.datos(Rect::from_min_max(pos2(ca.right() + l.s(30.0), df.top()), df.max), &datos, 36.0 * fz, 240.0);
    } else {
        y = l.datos(Rect::from_min_max(pos2(xf, y), pos2(df.right(), boton.top() - l.s(8.0))), &datos, 36.0 * fz, f32::MAX);
        let letras = ((df.width() / (l.s(16.0) * 0.61)) as usize).clamp(12, 40);
        for linea in partir(&s.nota, letras).iter().take(4) {
            if y + l.s(22.0) > boton.top() - l.s(4.0) {
                break;
            }
            l.mono(pos2(xf, y), Align2::LEFT_TOP, linea, 16.0, VERDE_MEDIO);
            y += l.s(22.0);
        }
    }
    if s.sintonizable() {
        l.marco(boton, 12.0, Color32::from_rgb(20, 14, 0), AMBAR, 2.0);
        l.mono_cabe(boton.center(), Align2::CENTER_CENTER, "ENTER · FIJAR EL RECEPTOR AQUÍ", 18.0, 13.0, AMBAR, boton.width() - l.s(24.0));
    } else {
        l.marco(boton, 12.0, NEGRO, VERDE_TENUE, 2.0);
        l.mono_cabe(boton.center(), Align2::CENTER_CENTER, &format!("FUERA DEL RECEPTOR ({:.0}–{:.0} MHz)", RANGO_RECEPTOR_MHZ.0, RANGO_RECEPTOR_MHZ.1), 16.0, 13.0, VERDE_MEDIO, boton.width() - l.s(24.0));
    }
}

/// Dibuja el espectro de un plan dentro de `r`. `completo`: con ejes, piso, umbral y marcas.
/// Las marcas de los ejes se cuentan según el lugar que haya: en una gráfica angosta o baja van menos.
fn traza(l: &L, r: Rect, v: &VistaPlan, umbral_db: f32, completo: bool) {
    let Some(t) = &v.traza else { return };
    let n = t.db.len();
    if n < 2 {
        return;
    }
    let zona = if completo { Rect::from_min_max(pos2(r.left() + l.s(70.0), r.top() + l.s(26.0)), pos2(r.right(), r.bottom() - l.s(30.0))) } else { r };
    let piso = v.piso_db;
    let pico = t.db.iter().copied().fold(f32::MIN, f32::max);
    let (lo, hi) = (piso - 8.0, (piso + 42.0).max(pico + 6.0));
    let y_de = |db: f32| zona.bottom() - ((db - lo) / (hi - lo)).clamp(0.0, 1.0) * zona.height();
    let x_de = |i: usize| zona.left() + zona.width() * i as f32 / (n - 1) as f32;
    let x_hz = |hz: f64| zona.left() + zona.width() * ((hz - t.inicio_hz) / (t.fin_hz - t.inicio_hz)) as f32;

    if completo {
        let marcas_db = (zona.height() / l.s(40.0)).clamp(2.0, 5.0) as f64;
        let paso_db = paso_redondo((hi - lo) as f64, marcas_db) as f32;
        let mut db = (lo / paso_db).ceil() * paso_db;
        while db <= hi {
            l.linea(pos2(zona.left(), y_de(db)), pos2(zona.right(), y_de(db)), 1.0, VERDE_FONDO);
            l.mono(pos2(zona.left() - l.s(10.0), y_de(db)), Align2::RIGHT_CENTER, format!("{:.0}", if db.abs() < 0.5 { 0.0 } else { db }), 15.0, VERDE_MEDIO);
            db += paso_db;
        }
        let marcas_mhz = (zona.width() / l.s(110.0)).clamp(2.0, 8.0) as f64;
        let paso = paso_redondo((t.fin_hz - t.inicio_hz) / 1e6, marcas_mhz);
        let mut mhz = (t.inicio_hz / 1e6 / paso).ceil() * paso;
        let decimales = if paso < 0.1 { 3 } else if paso < 1.0 { 2 } else { 0 };
        while mhz * 1e6 <= t.fin_hz {
            let x = x_hz(mhz * 1e6);
            l.linea(pos2(x, zona.top()), pos2(x, zona.bottom()), 1.0, VERDE_FONDO);
            // La marca de la orilla derecha se alinea hacia adentro para no salirse del panel.
            let texto = format!("{mhz:.decimales$}");
            let medio = l.ancho(&texto, 15.0, FontFamily::Monospace) / 2.0;
            let al = if x + medio > r.right() { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
            l.mono(pos2(if al == Align2::RIGHT_TOP { r.right() } else { x }, zona.bottom() + l.s(6.0)), al, texto, 15.0, VERDE_MEDIO);
            mhz += paso;
        }
        l.mono(pos2(zona.right(), zona.top() - l.s(22.0)), Align2::RIGHT_TOP, "MHz →   dB ↑", 14.0, VERDE_TENUE);
    }
    // Relleno: una raya vertical por columna (más barato que teselar un polígono cóncavo).
    let paso = (n / zona.width().max(1.0) as usize).max(1);
    for i in (0..n).step_by(paso) {
        l.p.line_segment([pos2(x_de(i), zona.bottom()), pos2(x_de(i), y_de(t.db[i]))], Stroke::new(1.0_f32, VERDE_TENUE));
    }
    let puntos: Vec<Pos2> = (0..n).map(|i| pos2(x_de(i), y_de(t.db[i]))).collect();
    l.p.add(Shape::line(puntos, Stroke::new(l.s(if completo { 2.0 } else { 1.5 }).max(1.0), VERDE)));
    // Contactos del último barrido. Cada frecuencia se rotula en uno de dos renglones; la que se
    // encimaría con la anterior de su renglón se queda sin rótulo (el triángulo sí se dibuja).
    let a = l.s(if completo { 9.0 } else { 5.0 });
    let y_rotulos = zona.top() + a * 1.6 + l.s(4.0);
    let mut ocupado = [f32::MIN; 2];
    for (i, hz) in v.marcas.iter().enumerate() {
        let x = x_hz(*hz);
        l.p.add(Shape::convex_polygon(vec![pos2(x - a, zona.top()), pos2(x + a, zona.top()), pos2(x, zona.top() + a * 1.6)], AMBAR, Stroke::NONE));
        if completo && i < 14 {
            let texto = format!("{:.3}", hz / 1e6);
            let medio = l.ancho(&texto, 15.0, FontFamily::Monospace) / 2.0;
            let x = x.clamp(zona.left() + medio, (zona.right() - medio).max(zona.left() + medio));
            let fila = if x - medio > ocupado[i % 2] { i % 2 } else { 1 - i % 2 };
            if x - medio > ocupado[fila] {
                l.mono(pos2(x, y_rotulos + l.s(18.0) * fila as f32), Align2::CENTER_TOP, texto, 15.0, AMBAR);
                ocupado[fila] = x + medio + l.s(6.0);
            }
        }
    }
    if completo {
        // Los rótulos del umbral y del piso se bajan si caerían sobre los de los contactos.
        let bajo_rotulos = y_rotulos + l.s(40.0);
        let y_umbral = y_de(piso + umbral_db);
        l.p.extend(Shape::dashed_line(&[pos2(zona.left(), y_umbral), pos2(zona.right(), y_umbral)], Stroke::new(l.s(1.5).max(1.0), AMBAR), l.s(12.0), l.s(8.0)));
        let y_piso = y_de(piso);
        l.linea(pos2(zona.left(), y_piso), pos2(zona.right(), y_piso), 1.0, VERDE_MEDIO);
        let libre = v.marcas.is_empty() || y_umbral - l.s(22.0) >= bajo_rotulos;
        if libre && y_piso - y_umbral >= l.s(8.0) {
            l.mono(pos2(zona.right() - l.s(6.0), y_umbral - l.s(4.0)), Align2::RIGHT_BOTTOM, format!("UMBRAL +{umbral_db:.0} dB"), 14.0, AMBAR);
        }
        if y_piso + l.s(22.0) <= zona.bottom() && (v.marcas.is_empty() || y_piso + l.s(4.0) >= bajo_rotulos) {
            l.mono(pos2(zona.right() - l.s(6.0), y_piso + l.s(4.0)), Align2::RIGHT_TOP, "PISO", 14.0, VERDE_MEDIO);
        }
    }
}

/// CONTACTOS: la tabla de señales de la sesión y, a un lado, los contadores y los avisos. Reglas:
/// - normal: tabla a la izquierda y lado de 520 unidades; angosta: lado de 410; estrecha: 300;
/// - la tabla quita columnas hasta que al nombre le queden 10 letras, en este orden: la barra de
///   nivel, el ancho en kHz, las veces y el plan;
/// - ancha: la tabla se parte en dos mitades lado a lado (caben el doble de renglones);
/// - vertical: tabla arriba y, abajo a lo ancho, contadores a la izquierda y avisos a la derecha.
fn contactos(l: &L, r: Rect, e: &Estado, ts: i64, cat: &Catalogo) {
    let hueco = l.s(20.0);
    let (tabla, lado) = if l.forma == Forma::Vertical {
        let corte = r.bottom() - l.s(330.0);
        (Rect::from_min_max(r.min, pos2(r.right(), corte - hueco)), Rect::from_min_max(pos2(r.left(), corte), r.max))
    } else {
        let ancho_lado = l.s(if l.estrecha() { 300.0 } else if l.angosta { 410.0 } else { 520.0 });
        let tabla = Rect::from_min_max(r.min, pos2(r.right() - ancho_lado - hueco, r.bottom()));
        (tabla, Rect::from_min_max(pos2(tabla.right() + hueco, r.top()), r.max))
    };
    let d = l.panel(tabla, "B-01", &format!("SEÑALES DE LA SESIÓN / {}", l.l2("信号一覧", "SIGNALS")), VERDE_MEDIO);
    let dl = l.panel(lado, "B-02", &format!("AVISOS / {}", l.l2("異常", "ANOMALIES")), VERDE_MEDIO);

    let mut vistos: Vec<_> = e.vistos.iter().collect();
    vistos.sort_by(|a, b| b.ultima.cmp(&a.ultima).then(b.snr_db.total_cmp(&a.snr_db)));
    let (alto, _) = l.renglon();
    let caben = ((d.bottom() - d.top() - l.s(28.0)) / alto).floor().max(0.0) as usize;
    let mitades = if l.forma == Forma::Ancha && d.width() > l.s(1700.0) { 2 } else { 1 };
    let entre = l.s(40.0);
    let w = (d.width() - entre * (mitades - 1) as f32) / mitades as f32;
    for m in 0..mitades {
        let dm = Rect::from_min_size(pos2(d.left() + (w + entre) * m as f32, d.top()), vec2(w, d.height()));
        let desde = (m * caben).min(vistos.len());
        tabla_contactos(l, dm, &vistos[desde..(desde + caben).min(vistos.len())], ts, cat, &e.rds_conocidos);
    }
    if e.vistos.is_empty() {
        l.vacio(Rect::from_min_max(pos2(d.left(), d.top() + l.s(28.0)), d.max), "SIN CONTACTOS", "nada ha pasado del umbral en esta sesión · sin antena el piso es plano y eso no es un hallazgo");
    }
    if vistos.len() > caben * mitades {
        l.mono(pos2(d.right(), d.bottom() + l.s(1.0)), Align2::RIGHT_TOP, format!("+{} más", vistos.len() - caben * mitades), 14.0, VERDE_MEDIO);
    }

    // El lado: contadores y avisos. Apaisado (pantalla vertical) van lado a lado.
    let apaisado = dl.width() > l.s(700.0);
    let cont = if apaisado { Rect::from_min_max(dl.min, pos2(dl.left() + l.s(420.0), dl.bottom())) } else { dl };
    let corto = cont.width() < l.s(360.0);
    let tam = if l.chica { 52.0 } else { 72.0 };
    let medio = cont.width() * 0.5;
    let mut y = cont.top();
    y = l.dato_cabe(pos2(cont.left(), y), if corto { "SEÑALES" } else { "SEÑALES EN LA SESIÓN" }, &format!("{}", e.vistos.len()), tam, VERDE, medio - l.s(8.0));
    let nuevas = if corto { "NUEVAS" } else if e.con_registro { "NUEVAS PARA LA BASE" } else { "NUEVAS (SIN BASE)" };
    l.dato_cabe(pos2(cont.left() + medio, cont.top()), nuevas, &format!("{}", e.nuevos), tam, AMBAR, medio);
    y = l.dato_cabe(pos2(cont.left(), y), "GRABACIONES", &format!("{} · {:.0} de {:.0} MB", e.grabaciones, e.bytes_grabados as f64 / 1e6, e.tope_grabacion_mb), 34.0, VERDE, cont.width());
    let avisos = if apaisado {
        Rect::from_min_max(pos2(cont.right() + l.s(30.0), dl.top()), dl.max)
    } else {
        l.linea(pos2(dl.left(), y), pos2(dl.right(), y), 1.0, VERDE_TENUE);
        Rect::from_min_max(pos2(dl.left(), y + l.s(12.0)), dl.max)
    };
    lista_avisos(l, avisos, e, ts);
}

/// Una tabla de contactos dentro de `d`: encabezados y un renglón por señal.
fn tabla_contactos(l: &L, d: Rect, filas: &[&crate::tablero::Visto], ts: i64, cat: &Catalogo, rds: &[(i64, String)]) {
    let (alto, tam) = l.renglon();
    // Columnas medidas en letras, no en fracciones del ancho: las de la izquierda se cuentan desde la
    // izquierda, las de la derecha desde la derecha, y el nombre se queda con lo que sobre. Si al
    // nombre le quedan menos de 10 letras se quita una columna y se vuelve a medir.
    let letra = l.s(tam) * 0.61;
    let mut quitadas = 0;
    let (con_barra, con_ancho, con_veces, con_plan, x_ancho, x_barra, ancho_barra, x_db, x_nombre, x_plan, x_veces, x_vista, letras_nombre) = loop {
        let (con_barra, con_ancho, con_veces, con_plan) = (quitadas < 1, quitadas < 2, quitadas < 3, quitadas < 4);
        let x_ancho = d.left() + l.s(tam * 1.35) * 0.47 * 9.8;
        let x_barra = if con_ancho { x_ancho + letra * 8.2 } else { x_ancho };
        let ancho_barra = letra * if l.angosta { 4.5 } else { 8.0 };
        let x_db = if con_barra { x_barra + ancho_barra + letra * 0.8 } else { x_barra };
        let x_nombre = x_db + letra * 7.5;
        let x_vista = d.right() - letra * 0.9 * 6.2;
        let x_veces = if con_veces { x_vista - letra * 5.0 } else { x_vista };
        let x_plan = if con_plan { x_veces - letra * 7.0 } else { x_veces };
        let letras = ((x_plan - x_nombre) / (letra * 0.9)) as i64 - 1;
        if letras >= 10 || quitadas == 4 {
            break (con_barra, con_ancho, con_veces, con_plan, x_ancho, x_barra, ancho_barra, x_db, x_nombre, x_plan, x_veces, x_vista, letras.clamp(6, 40) as usize);
        }
        quitadas += 1;
    };
    let mut encabezados = vec![(d.left(), "FRECUENCIA MHz"), (x_nombre, "NOMBRE O CLASE"), (x_vista, "VISTA")];
    if con_ancho {
        encabezados.push((x_ancho, "ANCHO kHz"));
    }
    encabezados.push(if con_barra { (x_barra, "SOBRE PISO") } else { (x_db, "dB") });
    if con_plan {
        encabezados.push((x_plan, "PLAN"));
    }
    if con_veces {
        encabezados.push((x_veces, "VECES"));
    }
    for (x, nombre) in encabezados {
        l.mono(pos2(x, d.top()), Align2::LEFT_TOP, nombre, 14.0, VERDE_MEDIO);
    }
    let y0 = d.top() + l.s(28.0);
    l.linea(pos2(d.left(), y0 - l.s(4.0)), pos2(d.right(), y0 - l.s(4.0)), 1.0, VERDE_TENUE);
    for (i, v) in filas.iter().enumerate() {
        let y = y0 + alto * i as f32 + alto / 2.0;
        let c = if v.nuevo { AMBAR } else { VERDE };
        if v.nuevo {
            l.p.rect_filled(Rect::from_min_max(pos2(d.left() - l.s(8.0), y - alto / 2.0 + 1.0), pos2(d.left() - l.s(2.0), y + alto / 2.0 - 1.0)), 0.0, AMBAR);
        }
        l.tit(pos2(d.left(), y), Align2::LEFT_CENTER, format!("{:.4}", v.canal_hz as f64 / 1e6), tam * 1.35, c);
        if con_ancho {
            l.mono(pos2(x_ancho, y), Align2::LEFT_CENTER, format!("{:>7.1}", v.ancho_hz / 1e3), tam, c);
        }
        if con_barra {
            let barra = Rect::from_min_size(pos2(x_barra, y - alto * 0.22), vec2(ancho_barra * (v.snr_db / 40.0).clamp(0.03, 1.0), alto * 0.44));
            l.p.rect_filled(barra, 0.0, if v.nuevo { AMBAR } else { VERDE_MEDIO });
        }
        l.mono(pos2(x_db, y), Align2::LEFT_CENTER, format!("+{:.0} dB", v.snr_db), tam, c);
        // Si el catálogo la conoce, su nombre dice más que la clase; en FM, también el nombre que
        // manda la estación por RDS (el último guardado en la base).
        let hz = v.canal_hz as f64;
        let del_catalogo = cat.buscar(hz).map(|s| s.nombre.as_str());
        let del_rds = crate::rds::en_banda_fm(hz).then(|| rds.iter().find(|(h, _)| *h == crate::rds::clave_hz(hz)).map(|(_, n)| crate::rds::del_aire(n, crate::rds::MAX_PS))).flatten().filter(|n| !n.is_empty());
        let que = match (del_catalogo, del_rds) {
            (Some(n), Some(ps)) => format!("{n} «{ps}»"),
            (None, Some(ps)) => format!("«{ps}»"),
            (Some(n), None) => n.to_string(),
            (None, None) => v.clase.clone(),
        };
        l.mono(pos2(x_nombre, y), Align2::LEFT_CENTER, recorta(&que, letras_nombre), tam * 0.9, c);
        if con_plan {
            l.mono(pos2(x_plan, y), Align2::LEFT_CENTER, recorta(&v.plan, 6), tam, c);
        }
        if con_veces {
            l.mono(pos2(x_veces, y), Align2::LEFT_CENTER, v.veces.min(9999), tam, c);
        }
        l.mono(pos2(x_vista, y), Align2::LEFT_CENTER, hace(ts - v.ultima), tam * 0.9, c);
    }
}

/// Últimos avisos (anomalías y grabaciones), los más recientes arriba, partidos en renglones.
fn lista_avisos(l: &L, r: Rect, e: &Estado, ts: i64) {
    if e.avisos.is_empty() {
        l.mono_cabe(r.left_top(), Align2::LEFT_TOP, "sin avisos en esta sesión", 16.0, 13.0, VERDE_TENUE, r.width());
        return;
    }
    let por_renglon = ((r.width() / (l.s(16.0) * 0.61)) as usize).max(20);
    let alto = l.s(21.0).max(12.0);
    let mut y = r.top();
    for (cuando, texto) in &e.avisos {
        for (i, renglon) in partir(&format!("[{}] {}", hace(ts - cuando), texto.trim()), por_renglon).iter().take(4).enumerate() {
            if y + alto > r.bottom() {
                return;
            }
            let c = if texto.contains("ANOMAL") { AMBAR } else if i == 0 { VERDE } else { VERDE_MEDIO };
            l.mono(pos2(r.left(), y), Align2::LEFT_TOP, renglon, 16.0, c);
            y += alto;
        }
        y += l.s(6.0);
    }
}

/// Ancho mínimo de una celda de BANDAS, en unidades: con menos, nombre y rango no caben juntos.
const CELDA_MINIMA: f32 = 320.0;
/// Alto mínimo de una celda, en unidades: con menos no queda lugar para la traza.
const CELDA_ALTO_MINIMO: f32 = 188.0;

/// BANDAS: una celda por plan con su traza en miniatura. Reglas:
/// - las columnas salen de la cantidad de planes (1, 2, 3 o 4), sin pasar de las que caben a
///   `CELDA_MINIMA` de ancho; ancha: los planes en dos renglones;
/// - si las celdas quedarían más bajas que `CELDA_ALTO_MINIMO` (chica), se cambia a una lista: un
///   renglón por plan con nombre, rango, estado y la traza al final si sobra ancho.
fn bandas(l: &L, r: Rect, e: &Estado, ahora: Instant, sel: &crate::seleccion::Seleccion) {
    let n = e.planes.len();
    if n == 0 {
        l.vacio(r, "SIN PLANES", "el motor todavía no arranca");
        return;
    }
    let por_cantidad = match n {
        1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        _ => 4,
    };
    let hueco = l.s(18.0);
    let por_ancho = (((r.width() + hueco) / (l.s(CELDA_MINIMA) + hueco)).floor() as usize).max(1);
    let columnas = (if l.forma == Forma::Ancha { n.div_ceil(2) } else { por_cantidad }).min(por_ancho).min(n);
    let filas = n.div_ceil(columnas);
    let (w, h) = ((r.width() - hueco * (columnas - 1) as f32) / columnas as f32, (r.height() - hueco * (filas - 1) as f32) / filas as f32);
    if h < l.s(CELDA_ALTO_MINIMO) {
        lista_bandas(l, r, e, ahora, sel);
        return;
    }
    for (i, v) in e.planes.iter().enumerate() {
        let celda = Rect::from_min_size(pos2(r.left() + (w + hueco) * (i % columnas) as f32, r.top() + (h + hueco) * (i / columnas) as f32), vec2(w, h));
        // Un plan que no está marcado en «BANDAS A BARRER» va atenuado, con lo último que se le vio.
        let apagado = !sel.plan(&v.nombre);
        let en_curso = e.plan_actual == Some(i) && matches!(e.fase, Fase::Barriendo) && !apagado;
        let color = if en_curso { AMBAR } else if apagado { VERDE_TENUE } else { VERDE_MEDIO };
        let d = l.panel(celda, &format!("C-{:02}", i + 1), &recorta(&v.titulo, ((w / l.s(11.0)) as usize).saturating_sub(8).max(4)), color);
        // En una celda angosta el rango va sin unidad y más chico, para dejarle lugar al nombre.
        let angosta = d.width() < l.s(330.0);
        let (rango, tam_rango) = if angosta { (format!("{:.3}–{:.3}", v.inicio_mhz, v.fin_mhz), 14.0) } else { (format!("{:.3}–{:.3} MHz", v.inicio_mhz, v.fin_mhz), 16.0) };
        let ancho_rango = l.ancho(&rango, tam_rango, FontFamily::Monospace);
        let nombre = l.tit_cabe(d.left_top(), Align2::LEFT_TOP, &v.nombre.to_uppercase(), 58.0, if apagado { VERDE_TENUE } else if v.contactos > 0 { AMBAR } else { VERDE }, (d.width() * 0.5).min(d.width() - ancho_rango - l.s(14.0)));
        l.mono(pos2(d.right(), d.top() + l.s(4.0)), Align2::RIGHT_TOP, rango, tam_rango, if apagado { VERDE_MEDIO } else { VERDE });
        let estado = match v.ultimo {
            _ if apagado => "apagada en AJUSTES".into(),
            // En una celda angosta el estado va abreviado para no tener que recortarlo.
            Some(t) if angosta => format!("piso {:.1} dB · {} cont. · {}", v.piso_db, v.contactos, hace(ahora.duration_since(t).as_secs() as i64)),
            Some(t) => format!("piso {:.1} dB · {} contactos · hace {}", v.piso_db, v.contactos, hace(ahora.duration_since(t).as_secs() as i64)),
            None => "sin barrer todavía".into(),
        };
        // El estado va junto al nombre si cabe; si no, baja a su propio renglón para no encimarse.
        let libre = d.right() - nombre.right() - l.s(14.0);
        let mut arriba = nombre.bottom() + l.s(6.0);
        if l.ancho(&estado, 15.0, FontFamily::Monospace) <= libre {
            l.mono(pos2(d.right(), d.top() + l.s(28.0)), Align2::RIGHT_TOP, estado, 15.0, VERDE_MEDIO);
        } else {
            l.mono_cabe(pos2(d.left(), arriba - l.s(4.0)), Align2::LEFT_TOP, &estado, 15.0, 12.0, VERDE_MEDIO, d.width());
            arriba += l.s(18.0);
        }
        let mini = Rect::from_min_max(pos2(d.left(), arriba), d.max);
        l.linea(mini.left_bottom(), mini.right_bottom(), 1.0, VERDE_TENUE);
        if v.traza.is_some() && mini.height() > l.s(20.0) {
            traza(l, mini, v, e.umbral_db, false);
        }
    }
}

/// BANDAS en lista, para cuando no hay alto para celdas.
fn lista_bandas(l: &L, r: Rect, e: &Estado, ahora: Instant, sel: &crate::seleccion::Seleccion) {
    let d = l.panel(r, "C-01", &format!("PLANES / {}", l.l2("周波数帯", "BANDS")), VERDE_MEDIO);
    let alto = (d.height() / e.planes.len() as f32).clamp(l.s(30.0), l.s(64.0));
    let tam = (alto / l.k * 0.72).min(40.0);
    let x_rango = d.left() + l.s(210.0);
    let x_estado = x_rango + l.s(190.0);
    let ancho_estado = l.s(300.0).min(d.right() - x_estado);
    let x_traza = x_estado + ancho_estado + l.s(24.0);
    for (i, v) in e.planes.iter().enumerate() {
        let y = d.top() + alto * (i as f32 + 0.5);
        if y + alto / 2.0 > d.bottom() + 1.0 {
            break;
        }
        let apagado = !sel.plan(&v.nombre);
        let en_curso = e.plan_actual == Some(i) && matches!(e.fase, Fase::Barriendo) && !apagado;
        if en_curso {
            l.p.rect_filled(Rect::from_min_max(pos2(d.left() - l.s(8.0), y - alto / 2.0 + 1.0), pos2(d.left() - l.s(2.0), y + alto / 2.0 - 1.0)), 0.0, AMBAR);
        }
        let color = if apagado { VERDE_TENUE } else if en_curso || v.contactos > 0 { AMBAR } else { VERDE };
        l.tit_cabe(pos2(d.left(), y), Align2::LEFT_CENTER, &v.nombre.to_uppercase(), tam, color, l.s(196.0));
        l.mono(pos2(x_rango, y), Align2::LEFT_CENTER, format!("{:.3}–{:.3}", v.inicio_mhz, v.fin_mhz), 16.0, if apagado { VERDE_MEDIO } else { VERDE });
        let estado = match v.ultimo {
            _ if apagado => "apagada en AJUSTES".into(),
            Some(t) => format!("piso {:.1} dB · {} cont. · {}", v.piso_db, v.contactos, hace(ahora.duration_since(t).as_secs() as i64)),
            None => "sin barrer todavía".into(),
        };
        l.mono_cabe(pos2(x_estado, y), Align2::LEFT_CENTER, &estado, 15.0, 13.0, VERDE_MEDIO, ancho_estado);
        let mini = Rect::from_min_max(pos2(x_traza, y - alto * 0.38), pos2(d.right(), y + alto * 0.38));
        if v.traza.is_some() && mini.width() > l.s(120.0) {
            traza(l, mini, v, e.umbral_db, false);
        }
        if i > 0 {
            l.linea(pos2(d.left(), y - alto / 2.0), pos2(d.right(), y - alto / 2.0), 1.0, VERDE_FONDO);
        }
    }
}

/// POSICIÓN: el GPS y el recorrido. Sin fix se dibuja `gps::sin_fix` (receptor, satélites y
/// recorrido). Reglas con fix:
/// - apaisada: GPS a la izquierda (56 %) y recorrido a la derecha; vertical: uno sobre otro;
/// - las cifras grandes se achican según el alto del panel para que quepan los tres renglones.
fn posicion(l: &L, r: Rect, e: &Estado, ahora: Instant) {
    // Con aviones oídos en la sesión, abajo va su lista (lo mismo que en la web, la API, la app,
    // el MCP y dogma-remoto); lo demás se acomoda arriba.
    let r = if e.aviones.recientes.is_empty() {
        r
    } else {
        let corte = r.bottom() - (r.height() * 0.34).max(l.s(130.0));
        aviones_muro(l, Rect::from_min_max(pos2(r.left(), corte + l.s(16.0)), r.max), e);
        Rect::from_min_max(r.min, pos2(r.right(), corte))
    };
    let fix = e.posicion.as_ref().and_then(|p| p.vigente_en(ahora));
    // Sin fix la pantalla es otra: lo que el receptor dice de sí mismo (`gps::sin_fix`).
    if let (None, Some(p)) = (&fix, &e.posicion) {
        gps::sin_fix(l, r, e, p, ahora);
        return;
    }
    let (izq, der) = if l.forma == Forma::Vertical {
        let corte = r.top() + r.height() * 0.48;
        (Rect::from_min_max(r.min, pos2(r.right(), corte)), Rect::from_min_max(pos2(r.left(), corte + l.s(20.0)), r.max))
    } else {
        let izq = Rect::from_min_max(r.min, pos2(r.left() + r.width() * 0.56, r.bottom()));
        (izq, Rect::from_min_max(pos2(izq.right() + l.s(20.0), r.top()), r.max))
    };
    let d = l.panel(izq, "D-01", &format!("GPS / {}", l.l2("現在位置", "CURRENT FIX")), VERDE_MEDIO);
    let dd = l.panel(der, "D-02", &format!("RECORRIDO / {}", l.l2("航跡", "TRACK")), VERDE_MEDIO);

    let alto_u = d.height() / l.k;
    let mut y = d.top() + l.s(10.0);
    match &fix {
        Some(f) => {
            // Dos renglones grandes y uno de 0.43 de ese tamaño: (alto − rótulos) / 2.92.
            let tam = ((alto_u - 82.0) / 2.92).clamp(40.0, 150.0);
            y = l.dato_cabe(pos2(d.left(), y), "LATITUD", &format!("{:+.5}°", f.lat), tam, VERDE, d.width());
            y = l.dato_cabe(pos2(d.left(), y), "LONGITUD", &format!("{:+.5}°", f.lon), tam, VERDE, d.width());
            let alt = f.alt_m.map(|a| format!("{a:.0} m")).unwrap_or("SIN DATO".into());
            let hdop = f.hdop.map(|h| format!("{h:.1}")).unwrap_or("SIN DATO".into());
            let tercio = d.width() * 0.33 - l.s(12.0);
            let tam = (tam * 0.43).min(64.0);
            l.dato_cabe(pos2(d.left(), y), "SATÉLITES", &format!("{}", f.satelites), tam, AMBAR, tercio);
            l.dato_cabe(pos2(d.left() + d.width() * 0.33, y), "ALTITUD", &alt, tam, VERDE, tercio);
            l.dato_cabe(pos2(d.left() + d.width() * 0.66, y), "HDOP", &hdop, tam, VERDE, tercio);
        }
        None => {
            let t = l.tit_cabe(pos2(d.left(), y), Align2::LEFT_TOP, "GPS APAGADO", (alto_u * 0.3).min(170.0), VERDE_TENUE, d.width());
            l.parrafo(pos2(d.left(), t.bottom() + l.s(14.0)), "la sonda de GPS no está corriendo (fuente sin radio o --sin-sondas)", 20.0, VERDE_MEDIO, d.width());
        }
    }
    recorrido(l, dd, e);
}

/// Los aviones de la sesión, los más recientes primero: dirección, indicativo (validado), altitud,
/// velocidad y distancia con sus dos unidades (`unidades`), código y, si `dogma-web
/// --datos-de-vuelos` la guardó, la ruta corta («MEX → CUN»). Cada renglón se arma de lo más
/// completo a lo más corto y se usa el primero que cabe sin achicar la letra de más: primero se
/// suelta la ruta, luego las millas náuticas, luego lo métrico de la velocidad. Lo que no cabe se
/// queda fuera; el detalle con su traza y su ficha está en la web, la API, la app, el MCP y
/// `dogma-remoto avion <ICAO>`.
fn aviones_muro(l: &L, r: Rect, e: &Estado) {
    use crate::unidades;
    let a = &e.aviones;
    let d = l.panel(r, "D-03", &format!("AVIONES / {}", l.l2("航空機", "AIRCRAFT")), VERDE_MEDIO);
    let alto = l.s(21.0).max(12.0);
    let mut y = d.top();
    let cabeza = format!("{} EN LA SESIÓN · {} EN LA BASE", a.en_sesion, a.en_base.map_or("—".into(), |n| n.to_string()));
    l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, &cabeza, 15.0, 13.0, VERDE_MEDIO, d.width());
    y += alto + l.s(4.0);
    let letra = 13.0f32.max(LETRA_MINIMA);
    for v in a.recientes.iter().filter(|v| crate::adsb::icao_valido(&v.icao)) {
        if y + alto > d.bottom() {
            break;
        }
        let indicativo = v.indicativo.as_deref().filter(|i| crate::adsb::indicativo_valido(i)).unwrap_or("—");
        let codigo = v.codigo.as_deref().filter(|k| crate::adsb::codigo_valido(k));
        let emergencia = codigo.is_some_and(|k| ["7500", "7600", "7700"].contains(&k));
        let altitud = v.altitud_ft.map_or("—".into(), |x| unidades::altitud(x as f64));
        let (vel_doble, vel_sola) = v.velocidad_kt.map_or(("—".into(), "—".into()), |x| (unidades::velocidad(x), format!("{} kt", unidades::miles(x.round() as i64))));
        let (dist_doble, dist_km) = v.distancia_km.map_or(("—".into(), "—".into()), |x| (unidades::distancia(x), format!("{x:.1} km")));
        let ruta = a.ruta_de(v.indicativo.as_deref()).map(|r| format!(" {r}")).unwrap_or_default();
        let codigo = codigo.unwrap_or("");
        let renglon = |vel: &str, dist: &str, ruta: &str| format!("{} {:<8} {:>17} {:>16} {:>17} {codigo}{ruta}", v.icao, indicativo, altitud, vel, dist).trim_end().to_string();
        let opciones = [
            renglon(&vel_doble, &dist_doble, &ruta),
            renglon(&vel_doble, &dist_km, &ruta),
            renglon(&vel_doble, &dist_km, ""),
            renglon(&vel_sola, &dist_km, ""),
        ];
        let linea = opciones.iter().find(|o| l.ancho(o, letra, FontFamily::Monospace) <= d.width()).unwrap_or(&opciones[3]);
        l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, linea, 15.0, 13.0, if emergencia { ROJO } else { VERDE }, d.width());
        y += alto;
    }
}

/// El recorrido guardado en la base, dentro de `dd`: la línea, dónde quedó el deck y la escala.
fn recorrido(l: &L, dd: Rect, e: &Estado) {
    l.mono_cabe(pos2(dd.left(), dd.bottom()), Align2::LEFT_BOTTOM, &format!("{} posiciones guardadas en la base", e.posiciones), 17.0, 13.0, VERDE_MEDIO, dd.width());
    let zona = Rect::from_min_max(dd.min, pos2(dd.right(), dd.bottom() - l.s(34.0)));
    if e.recorrido.len() < 2 {
        l.vacio(zona, "SIN RECORRIDO", "todavía no hay posiciones guardadas");
        return;
    }
    let (mut la0, mut la1, mut lo0, mut lo1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (la, lo) in &e.recorrido {
        (la0, la1, lo0, lo1) = (la0.min(*la), la1.max(*la), lo0.min(*lo), lo1.max(*lo));
    }
    // Misma escala en los dos ejes (la longitud se encoge con el coseno de la latitud).
    let cos = ((la0 + la1) / 2.0).to_radians().cos().max(0.05);
    let tramo = ((la1 - la0).max((lo1 - lo0) * cos)).max(1e-5);
    let lado = zona.width().min(zona.height()) * 0.9;
    let a_pantalla = |la: f64, lo: f64| {
        zona.center() + vec2((((lo - (lo0 + lo1) / 2.0) * cos / tramo) as f32) * lado, -(((la - (la0 + la1) / 2.0) / tramo) as f32) * lado)
    };
    l.p.add(Shape::line(e.recorrido.iter().map(|(la, lo)| a_pantalla(*la, *lo)).collect(), Stroke::new(l.s(2.0).max(1.0), VERDE)));
    if let Some((la, lo)) = e.recorrido.last() {
        l.hexagono(a_pantalla(*la, *lo), 12.0, AMBAR, AMBAR, 1.0);
    }
    l.mono(zona.right_top(), Align2::RIGHT_TOP, format!("lado ≈ {:.0} m", tramo * 111_320.0), 15.0, VERDE_MEDIO);
}

/// REDES: un panel de wifi y otro de Bluetooth. Reglas:
/// - apaisada: lado a lado; vertical: uno sobre otro;
/// - chica: el encabezado de cada panel se compacta para dejarle renglones a la tabla;
/// - la tabla pierde la barra de señal si el panel mide menos de 760 unidades y, si al nombre le
///   quedan menos de 8 letras, primero las veces y luego medio identificador.
fn redes(l: &L, r: Rect, e: &Estado, ts: i64) {
    let hueco = l.s(20.0);
    let vertical = l.forma == Forma::Vertical;
    let (w, h) = if vertical { (r.width(), (r.height() - hueco) / 2.0) } else { ((r.width() - hueco) / 2.0, r.height()) };
    // Encabezado del panel, en unidades: (tamaño de la cifra, x de los rótulos, y del rótulo, y del
    // estado, y de la tabla).
    let (tam_cifra, x_rot, y_rot, y_estado, y_tabla) = if l.chica { (60.0, 130.0, 10.0, 34.0, 96.0) } else { (92.0, 190.0, 22.0, 46.0, 124.0) };
    let paneles = [("wifi", "E-01", "WIFI · BALIZAS", "無線LAN", "WLAN"), ("ble", "E-02", "BLUETOOTH LE · ANUNCIOS", "近距離無線", "BLE")];
    for (i, (protocolo, numero, rotulo, jp, en)) in paneles.iter().enumerate() {
        let origen = if vertical { pos2(r.left(), r.top() + (h + hueco) * i as f32) } else { pos2(r.left() + (w + hueco) * i as f32, r.top()) };
        let d = l.panel(Rect::from_min_size(origen, vec2(w, h)), numero, &format!("{rotulo} / {}", l.l2(jp, en)), VERDE_MEDIO);
        let sonda = e.sondas.iter().find(|s| s.protocolo == *protocolo);
        let en_base = e.conteo_emisores.iter().find(|(p, _)| p == protocolo).map(|(_, n)| *n).unwrap_or(0);
        let (estado, color) = match sonda {
            Some(s) if s.corriendo => (format!("ESCUCHANDO · {} en la sesión · {} nuevos", s.distintos, s.nuevos), VERDE),
            Some(s) if s.caidas > 0 => (format!("SONDA CAÍDA ({} veces)", s.caidas), ROJO),
            Some(_) => ("ARRANCANDO".to_string(), AMBAR),
            None => ("SONDA APAGADA".to_string(), VERDE_TENUE),
        };
        l.tit_cabe(d.left_top(), Align2::LEFT_TOP, &format!("{en_base}"), tam_cifra, AMBAR, l.s(x_rot - 14.0));
        l.mono(pos2(d.left() + l.s(x_rot), d.top() + l.s(y_rot)), Align2::LEFT_TOP, "EMISORES EN LA BASE", 15.0, VERDE_MEDIO);
        l.mono_cabe(pos2(d.left() + l.s(x_rot), d.top() + l.s(y_estado)), Align2::LEFT_TOP, &estado, 18.0, 13.0, color, d.width() - l.s(x_rot));
        // La leyenda de la derecha solo si no toca al rótulo.
        if !l.chica || d.width() > l.s(x_rot + 460.0) {
            l.mono(pos2(d.right(), d.top()), Align2::RIGHT_TOP, "solo escucha · solo metadatos", 14.0, VERDE_TENUE);
        }

        let (alto, tam) = l.renglon();
        let y0 = d.top() + l.s(y_tabla);
        // Columnas medidas en letras (ver `tabla_contactos`).
        let letra = l.s(tam * 0.9) * 0.61;
        let con_barra = d.width() / l.k > 760.0;
        let ancho_barra = if con_barra { letra * 5.0 } else { 0.0 };
        let mut quitadas = 0;
        let (con_veces, letras_id, x_nombre, x_visto, x_veces, x_db, x_barra, letras) = loop {
            let (con_veces, letras_id) = (quitadas < 1, if quitadas < 2 { 17 } else { 9 });
            let x_nombre = d.left() + letra * (letras_id as f32 + 1.0);
            let x_visto = d.right() - letra * 6.2;
            let x_veces = if con_veces { x_visto - letra * 5.0 } else { x_visto };
            // Sin barra, el número de dBm queda pegado a las veces: se le da un poco más de aire.
            let x_db = x_veces - letra * if con_barra { 4.6 } else { 5.4 };
            let x_barra = x_db - ancho_barra - letra * 0.8;
            let letras = ((x_barra - x_nombre) / letra) as i64 - 1;
            if letras >= 8 || quitadas == 2 {
                break (con_veces, letras_id, x_nombre, x_visto, x_veces, x_db, x_barra, letras.max(4) as usize);
            }
            quitadas += 1;
        };
        let mut encabezados = vec![(d.left(), "IDENTIFICADOR"), (x_nombre, "NOMBRE"), (if con_barra { x_barra } else { x_db }, if con_barra { "SEÑAL dBm" } else { "dBm" }), (x_visto, "VISTO")];
        if con_veces {
            encabezados.push((x_veces, "VECES"));
        }
        for (x, nombre) in encabezados {
            l.mono(pos2(x, y0 - l.s(24.0)), Align2::LEFT_TOP, nombre, 14.0, VERDE_MEDIO);
        }
        l.linea(pos2(d.left(), y0 - l.s(2.0)), pos2(d.right(), y0 - l.s(2.0)), 1.0, VERDE_TENUE);
        let propios: Vec<&Emisor> = e.emisores.iter().filter(|m| m.protocolo == *protocolo).collect();
        if propios.is_empty() {
            l.vacio(Rect::from_min_max(pos2(d.left(), y0), d.max), "SIN EMISORES", if e.con_registro { "nada registrado todavía" } else { "se corre sin base: no hay de dónde listar" });
            continue;
        }
        let caben = ((d.bottom() - y0) / alto).floor().max(0.0) as usize;
        for (j, m) in propios.iter().take(caben).enumerate() {
            let y = y0 + alto * j as f32 + alto / 2.0;
            let reciente = ts - m.ultima_vez < 60;
            let c = if reciente { VERDE } else { VERDE_MEDIO };
            l.mono(pos2(d.left(), y), Align2::LEFT_CENTER, recorta(&m.identificador, letras_id), tam * 0.9, c);
            l.mono(pos2(x_nombre, y), Align2::LEFT_CENTER, recorta(&m.descripcion, letras), tam * 0.9, c);
            if let Some(db) = m.potencia_db {
                if con_barra {
                    let barra = Rect::from_min_size(pos2(x_barra, y - alto * 0.2), vec2(ancho_barra * ((db as f32 + 100.0) / 70.0).clamp(0.04, 1.0), alto * 0.4));
                    l.p.rect_filled(barra, 0.0, c);
                }
                l.mono(pos2(x_db, y), Align2::LEFT_CENTER, format!("{db:>4.0}"), tam * 0.9, c);
            }
            if con_veces {
                l.mono(pos2(x_veces, y), Align2::LEFT_CENTER, m.veces.min(9999), tam * 0.9, c);
            }
            l.mono(pos2(x_visto, y), Align2::LEFT_CENTER, hace(ts - m.ultima_vez), tam * 0.9, c);
        }
    }
}

/// SISTEMA: radios, equipo y avisos. Reglas:
/// - apaisada: tres columnas; vertical: RADIOS y EQUIPO arriba y AVISOS abajo, a lo ancho;
/// - cada columna se llena de arriba abajo y lo que no cabe se queda fuera: por eso los turnos van
///   después de las sondas y, en EQUIPO, los datos van en orden de importancia;
/// - EQUIPO lleva los datos chicos en pares si la columna mide 380 unidades o más; si no, uno por
///   renglón. En pantalla chica las cifras se achican.
fn sistema(l: &L, r: Rect, e: &Estado, ts: i64) {
    let hueco = l.s(20.0);
    let cajas = if l.forma == Forma::Vertical {
        let corte = r.top() + r.height() * 0.6;
        let w = (r.width() - hueco) / 2.0;
        [
            Rect::from_min_max(r.min, pos2(r.left() + w, corte)),
            Rect::from_min_max(pos2(r.left() + w + hueco, r.top()), pos2(r.right(), corte)),
            Rect::from_min_max(pos2(r.left(), corte + hueco), r.max),
        ]
    } else {
        let w = (r.width() - l.s(40.0)) / 3.0;
        [0, 1, 2].map(|i| Rect::from_min_size(pos2(r.left() + (w + hueco) * i as f32, r.top()), vec2(w, r.height())))
    };
    let d = l.panel(cajas[0], "F-01", &format!("RADIOS / {}", l.l2("受信機", "RECEIVERS")), VERDE_MEDIO);
    let de = l.panel(cajas[1], "F-02", &format!("EQUIPO / {}", l.l2("本体", "HARDWARE")), VERDE_MEDIO);
    let da = l.panel(cajas[2], "F-03", &format!("AVISOS / {}", l.l2("記録", "LOG")), VERDE_MEDIO);

    // Un renglón con su foco de estado, si todavía cabe.
    let renglon = |y: f32, color: Color32, nombre: &str, estado: &str| {
        if y + l.s(58.0) > d.bottom() {
            return y;
        }
        l.hexagono(pos2(d.left() + l.s(14.0), y + l.s(15.0)), 12.0, color, color, 1.0);
        l.tit_cabe(pos2(d.left() + l.s(40.0), y), Align2::LEFT_TOP, nombre, 32.0, VERDE, d.width() - l.s(40.0));
        l.mono(pos2(d.left() + l.s(40.0), y + l.s(36.0)), Align2::LEFT_TOP, recorta(estado, ((d.width() / (l.s(15.0) * 0.61)) as usize).saturating_sub(4).max(4)), 15.0, color);
        y + l.s(66.0)
    };
    let mut y = d.top();
    let (c_sdr, t_sdr) = match &e.fase {
        Fase::Arrancando => (AMBAR, "arrancando".to_string()),
        Fase::Barriendo => (VERDE, format!("barriendo · {}", e.fuente)),
        Fase::Turno(t) => (AMBAR, format!("cedido al decodificador «{t}»")),
        Fase::Fallo(m) => (ROJO, m.lines().next().unwrap_or("fallo").to_string()),
        Fase::Terminado => (VERDE_TENUE, "barrido terminado".to_string()),
        Fase::Fija(n) => (AMBAR, format!("quieto en «{n}»; no se barre")),
    };
    y = renglon(y, c_sdr, "SDR", &t_sdr);
    if e.sondas.is_empty() {
        y = renglon(y, VERDE_TENUE, "SONDAS", "apagadas (fuente sin radio o --sin-sondas)");
    }
    for s in &e.sondas {
        let (c, t) = if s.corriendo {
            let detalle = if s.protocolo == "gps" {
                e.posicion.as_ref().map(|p| p.texto_en(Instant::now())).unwrap_or_default()
            } else {
                format!("{} emisores ({} nuevos)", s.distintos, s.nuevos)
            };
            (VERDE, detalle)
        } else if s.caidas > 0 {
            (ROJO, format!("caída ({} veces)", s.caidas))
        } else {
            (AMBAR, "arrancando".to_string())
        };
        y = renglon(y, c, &s.nombre.to_uppercase(), &t);
    }
    if y + l.s(16.0 + 26.0 + 26.0) <= d.bottom() {
        y += l.s(6.0);
        l.linea(pos2(d.left(), y), pos2(d.right(), y), 1.0, VERDE_TENUE);
        y += l.s(10.0);
        l.mono(pos2(d.left(), y), Align2::LEFT_TOP, "TURNOS DE DECODIFICADOR", 15.0, VERDE_MEDIO);
        y += l.s(26.0);
        // El renglón de cada turno se abrevia según las letras que quepan.
        let letras = (d.width() / (l.s(16.0) * 0.61)) as usize;
        for t in e.turnos.iter().filter(|t| t.activo) {
            if y + l.s(24.0) > d.bottom() {
                break;
            }
            let (c, texto) = match (&t.problema, t.ultima) {
                (Some(p), _) => (ROJO, format!("{:14} {}", t.nombre, p)),
                (None, Some(u)) if letras < 38 => (VERDE, format!("{:10} {} msj · {}", recorta(&t.nombre, 10), t.mensajes, hace(ts - u))),
                (None, Some(u)) if l.angosta || letras < 54 => (VERDE, format!("{:13} {} msj · hace {}", t.nombre, t.mensajes, hace(ts - u))),
                (None, Some(u)) => (VERDE, format!("{:14} {} mensajes · hace {} · {} corridas", t.nombre, t.mensajes, hace(ts - u), t.corridas)),
                (None, None) => (VERDE_TENUE, format!("{:14} sin correr", t.nombre)),
            };
            l.mono(pos2(d.left(), y), Align2::LEFT_TOP, recorta(&texto, letras), 16.0, c);
            y += l.s(26.0);
        }
    }

    let q = &e.equipo;
    let o = |v: Option<String>| v.unwrap_or_else(|| "SIN DATO".to_string());
    let (grande, chico) = if l.chica { (60.0, 40.0) } else { (84.0, 50.0) };
    // El último renglón del panel es para lo grabado.
    let tope = de.bottom() - l.s(24.0);
    let ancho = de.width();
    let caliente = q.temperatura_c.is_some_and(|t| t >= 75.0);
    let consumo = if ancho < l.s(330.0) {
        "CONSUMO (PMIC, sin USB)"
    } else if l.angosta || ancho < l.s(490.0) {
        "CONSUMO DE LA PLACA (PMIC, sin USB)"
    } else {
        "CONSUMO DE LA PLACA (PMIC, sin lo conectado por USB)"
    };
    let carga = ("CARGA (1 min)", o(q.carga.map(|c| format!("{c:.2}"))));
    let memoria_dogma = ("MEMORIA DE dogma", o(q.rss_mb.map(|m| format!("{m:.0} MB"))));
    let disco = ("DISCO LIBRE", o(q.disco_libre_gb.map(|g| format!("{g:.0} GB"))));
    let memoria = ("MEMORIA DEL EQUIPO", o(q.memoria_usada_mb.zip(q.memoria_total_mb).map(|(u, t)| format!("{:.1}/{:.0} GB", u / 1024.0, t / 1024.0))));
    let mut y = de.top();
    if l.cabe_dato(y, grande, tope) {
        y = l.dato_cabe(pos2(de.left(), y), "TEMPERATURA", &o(q.temperatura_c.map(|t| format!("{t:.1} °C"))), grande, if caliente { ROJO } else { VERDE }, ancho);
    }
    if l.cabe_dato(y, grande, tope) {
        y = l.dato_cabe(pos2(de.left(), y), consumo, &o(q.consumo_w.map(|w| format!("{w:.2} W"))), grande, AMBAR, ancho);
    }
    if ancho >= l.s(380.0) {
        let medio = ancho * 0.5;
        for (izq, der) in [(&carga, &memoria_dogma), (&memoria, &disco)] {
            if l.cabe_dato(y, chico, tope) {
                l.dato_cabe(pos2(de.left() + medio, y), der.0, &der.1, chico, VERDE, medio);
                y = l.dato_cabe(pos2(de.left(), y), izq.0, &izq.1, chico, VERDE, medio - l.s(10.0));
            }
        }
    } else {
        for (rotulo, valor) in [&disco, &memoria, &carga, &memoria_dogma] {
            if l.cabe_dato(y, chico, tope) {
                y = l.dato_cabe(pos2(de.left(), y), rotulo, valor, chico, VERDE, ancho);
            }
        }
    }
    if l.cabe_dato(y, chico, tope) {
        y = l.dato_cabe(pos2(de.left(), y), "BATERÍA", "SIN DATO", chico, VERDE_TENUE, ancho);
        if y + l.s(14.0) <= tope {
            l.mono_cabe(pos2(de.left(), y - l.s(4.0)), Align2::LEFT_TOP, "el powerbank no reporta su carga", 14.0, 13.0, VERDE_TENUE, ancho);
        }
    }
    let segmentos = if ancho < l.s(330.0) { "seg." } else { "segmentos" };
    l.mono_cabe(pos2(de.left(), de.bottom()), Align2::LEFT_BOTTOM, &format!("grabado: {} {segmentos} · {:.0} de {:.0} MB", e.grabaciones, e.bytes_grabados as f64 / 1e6, e.tope_grabacion_mb), 15.0, 13.0, VERDE_MEDIO, ancho);

    lista_avisos(l, da, e, ts);
}

/// ALERTAS: los siete canales de alerta temprana (162.400–162.550 MHz), el último encabezado SAME
/// y el último boletín con su transcripción. Reglas:
/// - apaisada: tres columnas (ESCUCHA, SAME y BOLETÍN, que se queda con el ancho de sobra);
///   vertical: ESCUCHA y SAME arriba y el BOLETÍN abajo, a lo ancho;
/// - cada panel se llena de arriba abajo en orden de importancia y lo que no cabe se queda fuera;
/// - chica: titulares, renglones y letra más chicos; estrecha (800x480): ESCUCHA toma un poco más
///   de ancho, que es donde más renglones se parten.
///
/// El texto del boletín, la emisora y las zonas vienen del aire: aquí solo se dibujan como texto.
fn alertas(l: &L, r: Rect, e: &Estado, ts: i64) {
    let hueco = l.s(20.0);
    let cajas = if l.forma == Forma::Vertical {
        let corte = r.top() + r.height() * 0.54;
        let w = (r.width() - hueco) / 2.0;
        [
            Rect::from_min_max(r.min, pos2(r.left() + w, corte)),
            Rect::from_min_max(pos2(r.left() + w + hueco, r.top()), pos2(r.right(), corte)),
            Rect::from_min_max(pos2(r.left(), corte + hueco), r.max),
        ]
    } else {
        let util = r.width() - hueco * 2.0;
        let (w1, w2) = if l.estrecha() { (util * 0.33, util * 0.27) } else { (util * 0.30, util * 0.28) };
        [
            Rect::from_min_size(r.min, vec2(w1, r.height())),
            Rect::from_min_size(pos2(r.left() + w1 + hueco, r.top()), vec2(w2, r.height())),
            Rect::from_min_max(pos2(r.left() + w1 + w2 + hueco * 2.0, r.top()), r.max),
        ]
    };
    let d = l.panel(cajas[0], "G-01", &format!("ESCUCHA / {}", l.l2("受信", "LISTENING")), VERDE_MEDIO);
    let ds = l.panel(cajas[1], "G-02", &format!("ENCABEZADO SAME / {}", l.l2("警報符号", "SAME HEADER")), VERDE_MEDIO);
    let db = l.panel(cajas[2], "G-03", &format!("ÚLTIMO BOLETÍN / {}", l.l2("放送文", "BULLETIN")), VERDE_MEDIO);
    escucha_alerta(l, d, &e.alerta, ts);
    same_alerta(l, ds, &e.alerta, ts);
    boletin_alerta(l, db, &e.alerta, ts);
}

/// El renglón «A PEDIDO» de ALERTAS: la escucha pedida con W (o `alerta ahora`) y cómo acabó la última.
fn texto_pedida(a: &EstadoAlerta, ts: i64) -> String {
    match (a.pedida, a.escuchando, &a.ultima_pedida) {
        (true, false, _) => "esperando turno".into(),
        (true, true, _) => "escuchando".into(),
        (false, _, Some(p)) => match &p.error {
            Some(_) => format!("no corrió · hace {}", hace(ts - p.fin_ts)),
            None => format!("hace {} · {} boletín{}", hace(ts - p.fin_ts), p.boletines, if p.boletines == 1 { "" } else { "es" }),
        },
        (false, _, None) => "W la escucha ya".into(),
    }
}

/// Tope de la barra de nivel de un canal de alerta, en dB sobre el piso.
const ALERTA_BARRA_DB: f32 = 30.0;

/// Panel ESCUCHA de ALERTAS: qué está haciendo el receptor, el aviso de que con un solo receptor
/// casi no se escucha, los siete canales con su nivel, los contadores y, abajo, el aviso del motor.
fn escucha_alerta(l: &L, d: Rect, a: &EstadoAlerta, ts: i64) {
    let ancho = d.width();
    let (titular, color) = if !a.activo {
        ("APAGADA".to_string(), VERDE_TENUE)
    } else if let Some(mhz) = a.canal_abierto.filter(|_| a.escuchando) {
        (format!("OYENDO {mhz:.3}"), VERDE)
    } else if a.pedida && !a.escuchando {
        ("ESPERANDO TURNO".to_string(), AMBAR)
    } else if a.escuchando {
        ("ESCUCHANDO".to_string(), VERDE)
    } else if a.continuo {
        ("SIN ESCUCHAR".to_string(), VERDE_MEDIO)
    } else {
        ("EN ESPERA".to_string(), VERDE_MEDIO)
    };
    let t = l.tit_cabe(d.left_top(), Align2::LEFT_TOP, &titular, if l.chica { 34.0 } else { 52.0 }, color, ancho);
    let mut y = t.bottom() + l.s(2.0);
    // Lo honesto va arriba, donde no se pierde: fuera del modo continuo casi no se escucha.
    y = if !a.activo {
        l.parrafo_hasta(pos2(d.left(), y), "la escucha de alerta temprana no corre en esta sesión", 15.0, VERDE_MEDIO, ancho, d.bottom(), 3)
    } else if a.continuo {
        l.parrafo_hasta(pos2(d.left(), y), "escucha continua (dogma --alerta): no se barre", 15.0, VERDE_MEDIO, ancho, d.bottom(), 3)
    } else {
        let cada = match a.cada_min {
            Some(min) => format!("cada {min:.0} min"),
            None => format!("cada {} vueltas", a.cada),
        };
        let aviso = if l.angosta {
            format!("Se oye {:.0} s {cada}: una alerta real casi seguro se pierde. Vigilar: dogma --alerta", a.segundos)
        } else {
            format!("UN SOLO RECEPTOR: se oye {:.0} s {cada} y una alerta real casi seguro se pierde. Para vigilar: dogma --alerta", a.segundos)
        };
        l.parrafo_hasta(pos2(d.left(), y), &aviso, 15.0, AMBAR, ancho, d.bottom(), 5)
    } + l.s(6.0);

    // Los canales: frecuencia, barra de nivel con la marca del umbral y los dB sobre el piso.
    let (alto, tam) = if l.chica {
        (l.s(18.0), 15.0)
    } else if l.forma == Forma::Vertical {
        (l.s(28.0), 20.0)
    } else {
        (l.s(34.0), 20.0)
    };
    if a.canales.is_empty() {
        l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, "sin datos de los canales", 16.0, 13.0, VERDE_TENUE, ancho);
        y += l.s(26.0);
    } else if y + l.s(22.0) + alto * a.canales.len() as f32 <= d.bottom() {
        let letra = l.s(tam) * 0.61;
        let x_barra = d.left() + letra * 8.6;
        let fin_barra = d.right() - letra * 9.8;
        let con_barra = fin_barra - x_barra >= l.s(36.0);
        l.mono(pos2(d.left(), y), Align2::LEFT_TOP, "MHz", 14.0, VERDE_MEDIO);
        l.mono(pos2(d.right(), y), Align2::RIGHT_TOP, "dB SOBRE EL PISO", 14.0, VERDE_MEDIO);
        y += l.s(22.0);
        l.linea(pos2(d.left(), y - l.s(3.0)), pos2(d.right(), y - l.s(3.0)), 1.0, VERDE_TENUE);
        for (i, c) in a.canales.iter().enumerate() {
            let yc = y + alto * (i as f32 + 0.5);
            let color = if c.presente { AMBAR } else { VERDE };
            if c.presente {
                l.p.rect_filled(Rect::from_min_max(pos2(d.left() - l.s(8.0), yc - alto / 2.0 + 1.0), pos2(d.left() - l.s(2.0), yc + alto / 2.0 - 1.0)), 0.0, AMBAR);
            }
            l.mono(pos2(d.left(), yc), Align2::LEFT_CENTER, format!("{:.3}", c.mhz), tam, if c.sobre_piso_db.is_some() { color } else { VERDE_MEDIO });
            if con_barra {
                let riel = Rect::from_min_max(pos2(x_barra, yc - alto * 0.2), pos2(fin_barra, yc + alto * 0.2));
                l.p.rect_filled(riel, 0.0, VERDE_FONDO);
                if let Some(db) = c.sobre_piso_db {
                    let lleno = riel.width() * (db / ALERTA_BARRA_DB).clamp(0.015, 1.0);
                    l.p.rect_filled(Rect::from_min_size(riel.min, vec2(lleno, riel.height())), 0.0, if c.presente { AMBAR } else { VERDE_MEDIO });
                }
                let x_umbral = riel.left() + riel.width() * (a.umbral_db / ALERTA_BARRA_DB).clamp(0.0, 1.0);
                l.linea(pos2(x_umbral, yc - alto * 0.36), pos2(x_umbral, yc + alto * 0.36), 1.0, VERDE);
            }
            match c.sobre_piso_db {
                Some(db) => l.mono(pos2(d.right(), yc), Align2::RIGHT_CENTER, format!("{db:+.1}"), tam, color),
                None => l.mono(pos2(d.right(), yc), Align2::RIGHT_CENTER, "sin medir", tam, VERDE_TENUE),
            };
        }
        y += alto * a.canales.len() as f32 + l.s(4.0);
        let presentes: Vec<String> = a.canales.iter().filter(|c| c.presente).map(|c| format!("{:.3}", c.mhz)).collect();
        let portadora = match (a.canal_abierto, presentes.is_empty()) {
            (Some(mhz), _) => format!("demodulando {mhz:.3}"),
            (None, false) => format!("portadora en {}", presentes.join(" y ")),
            (None, true) => "sin portadora".to_string(),
        };
        if y + l.s(20.0) <= d.bottom() {
            let c = if presentes.is_empty() { VERDE_MEDIO } else { AMBAR };
            l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, &format!("umbral +{:.0} dB · {portadora}", a.umbral_db), 15.0, 13.0, c, ancho);
            y += l.s(if l.chica { 22.0 } else { 26.0 });
        }
    }

    let filas = [
        ("ÚLTIMA ESCUCHA", a.ultima_escucha.map(|t| format!("hace {}", hace(ts - t))).unwrap_or_else(|| "todavía no".into())),
        ("A PEDIDO (W)", texto_pedida(a, ts)),
        (
            "BOLETINES",
            format!("{} sesión · {} base", a.boletines, a.boletines_en_base.map(|n| n.to_string()).unwrap_or_else(|| "sin".into())),
        ),
        (
            "TRANSCRIPCIÓN",
            match (a.cola, a.transcribiendo) {
                (0, None) => "cola vacía".to_string(),
                (n, None) => format!("{n} en cola"),
                (n, Some(id)) => format!("{n} en cola · #{id}"),
            },
        ),
        ("ÚLTIMA PORTADORA", a.ultima_portadora.map(|t| format!("hace {}", hace(ts - t))).unwrap_or_else(|| "ninguna".into())),
    ];
    let alto_fila = l.s(if l.chica { 19.0 } else { 26.0 });
    // Abajo, el aviso del motor (falta whisper, tope de disco…): al menos dos renglones suyos,
    // aunque le quiten lugar a los contadores.
    let alto_aviso = l.s(15.0 * 1.35);
    let mut tope = d.bottom();
    if let Some(aviso) = a.aviso.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let texto = format!("AVISO: {aviso}");
        let letras = ((ancho / (l.s(15.0) * 0.61)) as usize).max(12);
        let sobran = ((d.bottom() - y - alto_fila * filas.len() as f32 - l.s(10.0)) / alto_aviso).floor().max(2.0) as usize;
        let renglones = partir(&texto, letras).len().min(sobran).min(6);
        let y_aviso = d.bottom() - alto_aviso * renglones as f32;
        if y_aviso >= y {
            l.parrafo_hasta(pos2(d.left(), y_aviso), &texto, 15.0, AMBAR, ancho, d.bottom(), renglones);
            tope = y_aviso - l.s(6.0);
        }
    }
    for (rotulo, valor) in &filas {
        if y + alto_fila > tope + 0.5 {
            break;
        }
        let r = l.mono(pos2(d.left(), y), Align2::LEFT_TOP, rotulo, 15.0, VERDE_MEDIO);
        l.mono_cabe(pos2(d.right(), y), Align2::RIGHT_TOP, valor, 16.0, 13.0, VERDE, d.right() - r.right() - l.s(14.0));
        y += alto_fila;
    }
}

/// Panel ENCABEZADO SAME de ALERTAS: el último encabezado, desglosado. Si es una prueba se dice en
/// grande y en verde; si no, ALERTA en ámbar (el rojo queda para los fallos del equipo).
fn same_alerta(l: &L, d: Rect, a: &EstadoAlerta, ts: i64) {
    let Some(v) = &a.ultimo_same else {
        l.vacio(d, "SIN ENCABEZADO", "no se ha oído ningún encabezado SAME en esta sesión");
        return;
    };
    let s = &v.same;
    let prueba = crate::same::es_prueba(&s.evento);
    let (titular, color) = if prueba { ("PRUEBA", VERDE) } else { ("ALERTA", AMBAR) };
    let tam = if l.chica { 64.0 } else { 104.0 };
    let t = l.tit_cabe(d.left_top(), Align2::LEFT_TOP, titular, tam, color, d.width() * 0.62);
    l.tit_cabe(pos2(d.right(), t.center().y), Align2::RIGHT_CENTER, &s.evento, tam * 0.5, VERDE_MEDIO, d.width() * 0.3);
    let mut y = t.bottom() + l.s(2.0);
    let evento = crate::same::evento(&s.evento).map(str::to_uppercase).unwrap_or_else(|| "EVENTO SIN TRADUCCIÓN".to_string());
    y = l.parrafo_hasta(pos2(d.left(), y), &evento, if l.chica { 20.0 } else { 26.0 }, color, d.width(), d.bottom(), 3);
    // SAME no trae suma de verificación: un código mal leído sigue pareciendo un encabezado bueno.
    let nota = match (prueba, l.chica) {
        (true, false) => "prueba o demostración: no es una emergencia",
        (true, true) => "no es una emergencia",
        (false, false) => "sin suma de verificación: puede venir mal leído",
        (false, true) => "puede venir mal leído",
    };
    y = l.parrafo_hasta(pos2(d.left(), y), nota, 15.0, VERDE_MEDIO, d.width(), d.bottom(), if l.chica { 1 } else { 2 }) + l.s(4.0);
    if y + l.s(12.0) > d.bottom() {
        return;
    }
    l.linea(pos2(d.left(), y), pos2(d.right(), y), 1.0, VERDE_TENUE);
    y += l.s(10.0);

    let tam_v = if l.chica { 18.0 } else { 22.0 };
    // Un dato con su rótulo arriba, si cabe. Devuelve la `y` donde sigue el siguiente.
    let campo = |x: f32, y: f32, w: f32, rotulo: &str, valor: &str, lineas: usize| -> f32 {
        if y + l.s(18.0 + tam_v * 1.35) > d.bottom() + 0.5 {
            return y;
        }
        l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, rotulo, 14.0, 13.0, VERDE_MEDIO, w);
        let y = y + l.s(18.0);
        if lineas == 1 {
            // Un dato corto se encoge antes que partirse.
            l.mono_cabe(pos2(x, y), Align2::LEFT_TOP, valor, tam_v, 13.0, VERDE, w);
            return y + l.s(tam_v * 1.35 + 8.0);
        }
        l.parrafo_hasta(pos2(x, y), valor, tam_v, VERDE, w, d.bottom(), lineas) + l.s(8.0)
    };
    let origen = format!("{} · {}", s.origen, crate::same::origen(&s.origen).unwrap_or("código fuera de la norma"));
    y = campo(d.left(), y, d.width(), "ORIGEN", &origen, 2);
    // Las zonas van tal cual llegaron: no hay tabla verificada para traducirlas.
    y = campo(d.left(), y, d.width(), &format!("ZONAS ({})", s.zonas.len()), &s.zonas.join(" "), if l.chica { 2 } else { 4 });
    let emitido = format!("día {} {:02}:{:02}", s.dia_del_ano, s.hora, s.minuto);
    let oido = format!("OÍDO {:.3}", v.mhz);
    let pares = [
        (("VIGENCIA", format!("{} min", s.vigencia_min)), ("EMITIDO (UTC)", emitido)),
        (("EMISORA", s.emisora.clone()), (oido.as_str(), format!("hace {}", hace(ts - v.ts)))),
    ];
    let medio = d.width() / 2.0;
    for (izq, der) in &pares {
        if d.width() >= l.s(200.0) {
            campo(d.left() + medio, y, medio, der.0, &der.1, 1);
            y = campo(d.left(), y, medio - l.s(10.0), izq.0, &izq.1, 1);
        } else {
            y = campo(d.left(), y, d.width(), izq.0, &izq.1, 1);
            y = campo(d.left(), y, d.width(), der.0, &der.1, 1);
        }
    }
}

/// Cómo se dice en pantalla cada estado de transcripción de un boletín (ver `BoletinVisto::estado`).
fn estado_boletin(estado: &str) -> (&'static str, Color32) {
    match estado {
        "pendiente" => ("EN COLA PARA TRANSCRIBIR", AMBAR),
        "transcribiendo" => ("TRANSCRIBIENDO", AMBAR),
        "listo" => ("TRANSCRITO", VERDE),
        "sin-voz" => ("SIN VOZ RECONOCIBLE", VERDE_MEDIO),
        "sin-whisper" => ("SIN TRANSCRIBIR: FALTA WHISPER", AMBAR),
        "tope" => ("SIN TRANSCRIBIR: SE ACABÓ EL TIEMPO", AMBAR),
        "error" => ("FALLÓ LA TRANSCRIPCIÓN", ROJO),
        "silencio" => ("SOLO SILENCIO", VERDE_MEDIO),
        "corto" => ("MUY CORTO PARA TRANSCRIBIR", VERDE_MEDIO),
        "sin-audio" => ("SIN AUDIO GUARDADO", AMBAR),
        "omitido" => ("OMITIDO: LA COLA ESTABA LLENA", VERDE_MEDIO),
        _ => ("ESTADO DESCONOCIDO", VERDE_MEDIO),
    }
}

/// Panel ÚLTIMO BOLETÍN de ALERTAS: de dónde salió, en qué va su transcripción, si trajo tono de
/// atención o SAME y el texto, hasta donde quepa. El texto es de una máquina y se dice.
fn boletin_alerta(l: &L, d: Rect, a: &EstadoAlerta, ts: i64) {
    let Some(b) = &a.ultimo_boletin else {
        l.vacio(d, "SIN BOLETINES", "ningún canal ha traído voz en esta sesión");
        return;
    };
    let ancho = d.width();
    // En orden de importancia: si no cabe, lo que se recorta es el número de fila en la base.
    let numero = b.id.map(|i| format!("#{i}")).unwrap_or_else(|| "sin base".into());
    let ficha = if l.estrecha() {
        format!("{:.3} · hace {} · {:.0} s · +{:.0} dB · {numero}", b.mhz, hace(ts - b.ts), b.segundos, b.nivel_db)
    } else {
        format!("{:.3} MHz · hace {} · dura {:.0} s · +{:.0} dB · {numero}", b.mhz, hace(ts - b.ts), b.segundos, b.nivel_db)
    };
    let mut y = d.top();
    l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, &ficha, 18.0, 13.0, VERDE, ancho);
    y += l.s(28.0);
    let (estado, color) = estado_boletin(&b.estado);
    let tam_estado = if l.chica { 22.0 } else { 30.0 };
    l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, estado, tam_estado, 15.0, color, ancho);
    y += l.s(tam_estado * 1.35 + 2.0);
    let tono = match &b.tono {
        Some(t) => format!("TONO DE ATENCIÓN DE {t} Hz"),
        None => "sin tono de atención".to_string(),
    };
    l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, &tono, 16.0, 13.0, if b.tono.is_some() { AMBAR } else { VERDE_MEDIO }, ancho);
    y += l.s(22.0);
    let senas = format!("{} · {}", if b.same.is_some() { "con encabezado SAME" } else { "sin encabezado SAME" }, if b.con_audio { "audio guardado" } else { "sin audio guardado" });
    l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, &senas, 16.0, 13.0, VERDE_MEDIO, ancho);
    y += l.s(28.0);
    l.linea(pos2(d.left(), y), pos2(d.right(), y), 1.0, VERDE_TENUE);
    y += l.s(10.0);

    let texto = b.texto.as_deref().map(str::trim).filter(|t| !t.is_empty());
    // El último renglón del panel es para la advertencia.
    let tope = if texto.is_some() { d.bottom() - l.s(28.0) } else { d.bottom() };
    if let Some(nota) = b.nota.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        y = l.parrafo_hasta(pos2(d.left(), y), nota, 16.0, VERDE_MEDIO, ancho, tope, 3) + l.s(8.0);
    }
    match texto {
        Some(t) => {
            let tam = match (l.chica, l.forma) {
                (true, _) => 17.0,
                (_, Forma::Vertical) => 20.0,
                _ => 22.0,
            };
            l.parrafo_hasta(pos2(d.left(), y), t, tam, VERDE, ancho, tope, usize::MAX);
            l.mono_cabe(pos2(d.left(), d.bottom()), Align2::LEFT_BOTTOM, "transcripción automática: puede equivocarse", 15.0, 13.0, AMBAR, ancho);
        }
        None if y + l.s(22.0) <= d.bottom() => {
            l.mono_cabe(pos2(d.left(), y), Align2::LEFT_TOP, "sin texto", 16.0, 13.0, VERDE_TENUE, ancho);
        }
        None => {}
    }
}

/// Cartel de fallo sobre el cuerpo de cualquier pantalla: qué pasó y qué hacer, tal cual lo dice el motor.
/// El titular se achica con el alto del cartel y nunca pasa de poco más de la mitad de su ancho.
fn aviso_fallo(l: &L, r: Rect, mensaje: &str) {
    l.p.rect_filled(r, 0.0, Color32::from_black_alpha(215));
    let caja = Rect::from_center_size(r.center(), vec2(r.width() * 0.82, r.height() * 0.78));
    anotar_panel(caja);
    l.marco(caja, 40.0, NEGRO, ROJO, 4.0);
    l.franjas(Rect::from_min_max(caja.min + vec2(l.s(40.0), l.s(14.0)), pos2(caja.right() - l.s(14.0), caja.top() + l.s(44.0))), ROJO);
    l.franjas(Rect::from_min_max(pos2(caja.left() + l.s(14.0), caja.bottom() - l.s(44.0)), caja.max - vec2(l.s(40.0), l.s(14.0))), ROJO);
    let x = caja.left() + l.s(60.0);
    let util = caja.width() - l.s(120.0);
    let tam = (caja.height() / l.k * 0.3).min(170.0);
    let t = l.tit_cabe(pos2(x, caja.top() + l.s(64.0)), Align2::LEFT_TOP, titular_fallo(mensaje), tam, ROJO, util * 0.58);
    l.tit_cabe(pos2(t.right() + l.s(30.0), t.center().y), Align2::LEFT_CENTER, l.l2("受信不能", "NO SIGNAL PATH"), 54.0 * tam / 170.0, ROJO.gamma_multiply(0.7), x + util - t.right() - l.s(30.0));
    let por_renglon = (util / (l.s(20.0) * 0.61)) as usize;
    let mut y = t.bottom() + l.s(16.0);
    'lineas: for linea in mensaje.lines() {
        for renglon in partir(linea, por_renglon) {
            if y + l.s(90.0) > caja.bottom() {
                break 'lineas;
            }
            l.mono(pos2(x, y), Align2::LEFT_TOP, renglon, 20.0, AMBAR);
            y += l.s(27.0);
        }
    }
    l.mono_cabe(pos2(x, caja.bottom() - l.s(80.0)), Align2::LEFT_TOP, "DOGMA REINTENTA SOLO · Q PARA SALIR", 20.0, 15.0, ROJO, util);
}

/// El pie: una fila de celdas con lo esencial. Reglas:
/// - chica: valores más chicos (el pie mide menos);
/// - estrecha y vertical (menos de `ESTRECHA_HASTA` unidades): se quitan VUELTA y NUEVAS y su
///   lugar se reparte entre las demás.
fn pie_fijo(l: &L, r: Rect, e: &Estado, ts: i64, ahora: Instant) {
    anotar_panel(r);
    let (fase, color) = match &e.fase {
        Fase::Arrancando => ("ARRANCANDO".to_string(), AMBAR),
        Fase::Barriendo if e.seguir => ("BARRIENDO · SIGUE".to_string(), VERDE),
        Fase::Barriendo => ("BARRIENDO".to_string(), VERDE),
        Fase::Turno(t) => (format!("TURNO {}", t.to_uppercase()), AMBAR),
        Fase::Fallo(m) => (titular_fallo(m).to_string(), ROJO),
        Fase::Terminado => ("TERMINADO".to_string(), VERDE_MEDIO),
        Fase::Fija(_) if e.seguida => ("SEÑAL SEGUIDA".to_string(), AMBAR),
        Fase::Fija(_) => ("SEÑAL FIJA".to_string(), AMBAR),
    };
    l.marco(r, 18.0, Color32::from_rgb(0, 8, 3), if matches!(e.fase, Fase::Fallo(_)) { ROJO } else { VERDE_MEDIO }, 2.0);
    let barriendo = matches!(e.fase, Fase::Barriendo);
    let plan = e.plan_actual.and_then(|i| e.planes.get(i)).filter(|_| barriendo).map(|v| v.nombre.to_uppercase()).unwrap_or("—".into());
    let frecuencia = match &e.fija {
        Some(f) => format!("{:.3} MHz", f.senal.mhz),
        None => e.frecuencia_hz.filter(|_| barriendo).map(|f| format!("{:.3} MHz", f / 1e6)).unwrap_or("—".into()),
    };
    let gps = match e.posicion.as_ref().map(|p| p.vigente_en(ahora)) {
        Some(Some(f)) => (format!("{:+.4} {:+.4}", f.lat, f.lon), VERDE),
        Some(None) => ("SIN POSICIÓN".to_string(), AMBAR),
        None => ("APAGADO".to_string(), VERDE_TENUE),
    };
    let mut celdas: Vec<(&str, String, Color32, f32)> = vec![
        ("HORA", reloj(ts), VERDE, 0.11),
        ("ESTADO", recorta(&fase, 20), color, 0.19),
        ("PLAN", plan, VERDE, 0.09),
        ("FRECUENCIA", frecuencia, AMBAR, 0.17),
        ("VUELTA", format!("{}", e.vuelta), VERDE, 0.08),
        ("SEÑALES", format!("{}", e.vistos.len()), VERDE, 0.09),
        ("NUEVAS", format!("{}", e.nuevos), if e.nuevos > 0 { AMBAR } else { VERDE }, 0.08),
        ("GPS", gps.0, gps.1, 0.19),
    ];
    if l.ancho_u < ESTRECHA_HASTA {
        celdas.retain(|c| c.0 != "VUELTA" && c.0 != "NUEVAS");
    }
    let total: f32 = celdas.iter().map(|c| c.3).sum();
    let (tam, y_rotulo, y_valor) = if l.chica { (32.0, 6.0, 2.0) } else { (46.0, 10.0, 6.0) };
    let mut x = r.left() + l.s(28.0);
    let util = r.width() - l.s(56.0);
    for (i, (rotulo, valor, c, fraccion)) in celdas.iter().enumerate() {
        let ancho = util * fraccion / total;
        if i > 0 {
            l.linea(pos2(x - l.s(12.0), r.top() + l.s(12.0)), pos2(x - l.s(12.0), r.bottom() - l.s(12.0)), 1.0, VERDE_TENUE);
        }
        l.mono_cabe(pos2(x, r.top() + l.s(y_rotulo)), Align2::LEFT_TOP, rotulo, 14.0, 12.0, VERDE_MEDIO, ancho - l.s(26.0));
        l.tit_cabe(pos2(x, r.bottom() - l.s(y_valor)), Align2::LEFT_BOTTOM, valor, tam, *c, ancho - l.s(26.0));
        x += ancho;
    }
}

// ------------------------------------------------------- ejemplo y banco de pruebas

/// Ruido repetible para el estado de ejemplo (0..1).
fn azar(n: u64) -> f32 {
    let x = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((x >> 33) % 10_000) as f32 / 10_000.0
}

fn plan_ejemplo(i: usize, nombre: &str, titulo: &str, inicio_mhz: f64, fin_mhz: f64, paso_khz: f64, modulacion: &str, ahora: Instant) -> VistaPlan {
    let columnas = crate::tablero::COLUMNAS;
    let piso = -62.0 - i as f32;
    // Tres portadoras inventadas sobre un piso con ruido.
    let picos = [0.21 + 0.05 * i as f32 % 0.5, 0.48, 0.83];
    let fila = |semilla: u64| -> Vec<f32> {
        (0..columnas)
            .map(|x| {
                let u = x as f32 / columnas as f32;
                let senal: f32 = picos.iter().enumerate().map(|(j, c)| (28.0 - 7.0 * j as f32) * (-((u - c) * 160.0).powi(2)).exp()).sum();
                piso + 3.0 * azar(semilla * 977 + x as u64) + senal
            })
            .collect()
    };
    let db = fila(i as u64);
    let ancho_hz = (fin_mhz - inicio_mhz) * 1e6;
    let traza = crate::tablero::Traza { inicio_hz: inicio_mhz * 1e6, fin_hz: fin_mhz * 1e6, db, piso_db: vec![piso; columnas] };
    let cascada = (0..90u64).map(|f| fila(i as u64 * 131 + f).iter().map(|v| ((v - piso - CASCADA_DB.0) / (CASCADA_DB.1 - CASCADA_DB.0) * 255.0).clamp(0.0, 255.0) as u8).collect()).collect();
    let contactos = if i % 3 == 2 { 0 } else { 3 };
    VistaPlan {
        nombre: nombre.into(),
        titulo: titulo.into(),
        inicio_mhz,
        fin_mhz,
        paso_khz,
        modulacion: modulacion.into(),
        traza: Some(traza),
        cascada,
        barridos: 120 + i as u64,
        ultimo: Some(ahora.checked_sub(Duration::from_secs(7 * i as u64)).unwrap_or(ahora)),
        piso_db: piso,
        contactos,
        segundos: 0.42 + 0.1 * i as f64,
        marcas: if contactos > 0 { picos.iter().map(|c| inicio_mhz * 1e6 + ancho_hz * *c as f64).collect() } else { Vec::new() },
    }
}

/// La señal fija del estado de ejemplo. Inventada.
pub fn fija_ejemplo() -> crate::tablero::Fija {
    let ahora = Instant::now();
    let senal = Senal {
        mhz: 462.5625,
        nombre: "Canal de ejemplo con un nombre largo".into(),
        indicativo: "XX-EJEMPLO".into(),
        modulacion: "nfm".into(),
        ancho_khz: 12.5,
        nota: "Señal inventada para revisar el diseño de la pantalla; no corresponde a ninguna estación.".into(),
        confirmada: false,
    };
    crate::tablero::Fija {
        vista: plan_ejemplo(3, "fija", "Acercamiento de ejemplo", 462.4625, 462.6625, 0.5, "nfm", ahora),
        senal,
        nivel_db: -41.5,
        sobre_piso_db: 23.4,
        desvio_hz: 1250.0,
        presente: true,
        historia: (0..400u64).map(|i| 8.0 + 22.0 * azar(i / 25) + 2.0 * azar(i + 9000)).collect(),
        lecturas: 1284,
        presentes: 963,
        desde: ahora,
        seguida: None,
        rds: None,
    }
}

/// Una estación de FM fija del estado de ejemplo, con su RDS. Inventada.
pub fn fija_fm_ejemplo() -> crate::tablero::Fija {
    let mut f = fija_ejemplo();
    f.senal = Senal {
        mhz: 98.5,
        nombre: "Estación de ejemplo con nombre largo".into(),
        indicativo: "XX-FM".into(),
        modulacion: "wfm".into(),
        ancho_khz: 200.0,
        nota: "Inventada para revisar el diseño; no corresponde a ninguna estación.".into(),
        confirmada: false,
    };
    f.vista = plan_ejemplo(4, "fija", "Acercamiento de ejemplo", 98.4, 98.6, 2.0, "wfm", Instant::now());
    let ts = crate::registro::ahora();
    f.rds = Some(rds_ejemplo(98.5e6, ts));
    f
}

/// Un RDS inventado con todo lleno y el texto más largo que permite la norma.
pub fn rds_ejemplo(hz: f64, ts: i64) -> crate::rds::EnVivo {
    crate::rds::EnVivo {
        hz,
        desde: ts - 95,
        ultima: ts - 1,
        lectura: crate::rds::Lectura {
            pi: Some(0x1A2B),
            ps: Some("EJEMPLO ".into()),
            pty: Some(25),
            rt: Some("Texto de ejemplo del RDS: sesenta y cuatro caracteres justos aqu".into()),
            rt_completo: Some("Texto de ejemplo del RDS: sesenta y cuatro caracteres justos aqu".into()),
            rt_ab: Some('A'),
            ct: Some("2026-12-01 18:30 UTC (local UTC-06:00)".into()),
            af_mhz: vec![88.0, 90.1],
            grupos: 240,
            bloques_buenos: 950,
            bloques: 960,
            tipos: Default::default(),
        },
    }
}

const FIX_EJEMPLO: (f64, f64) = (12.34567, -98.76543);

/// Un estado inventado con de todo y con nombres largos: planes con traza, contactos, emisores,
/// posición, avisos, turnos y el aviso del agente. Sirve para revisar el diseño (`--ejemplo`) y
/// para las pruebas. Nada de esto se captó del aire.
pub fn estado_ejemplo(con_fija: bool) -> Estado {
    let ts = crate::registro::ahora();
    let ahora = Instant::now();
    let definidos: [(&str, &str, f64, f64, f64, &str); 10] = [
        ("fm", "Radiodifusión FM comercial (ejemplo)", 88.0, 108.0, 100.0, "wfm"),
        ("aerea", "Banda aérea civil, voz en AM (ejemplo)", 118.0, 137.0, 25.0, "am"),
        ("2m", "Radioaficionados de 2 metros (ejemplo)", 144.0, 148.0, 12.5, "nfm"),
        ("marino", "VHF marino y estaciones costeras (ejemplo)", 156.0, 162.5, 25.0, "nfm"),
        ("70cm", "Radioaficionados de 70 centímetros (ejemplo)", 430.0, 440.0, 12.5, "nfm"),
        ("433", "ISM de 433 MHz: sensores y controles (ejemplo)", 433.05, 434.79, 25.0, "digital"),
        ("frs", "FRS y GMRS: radios de mano (ejemplo)", 462.5, 467.75, 12.5, "nfm"),
        ("915", "ISM de 915 MHz: LoRa y medidores (ejemplo)", 902.0, 928.0, 100.0, "digital"),
        ("adsb", "ADS-B de aviones en 1090 MHz (ejemplo)", 1088.0, 1092.0, 500.0, "digital"),
        ("sensores-915", "Sensores de 915 MHz con decodificador (ejemplo)", 914.0, 916.0, 50.0, "digital"),
    ];
    let planes: Vec<VistaPlan> = definidos.iter().enumerate().map(|(i, (n, t, a, b, p, m))| plan_ejemplo(i, n, t, *a, *b, *p, m, ahora)).collect();
    let vistos = (0..34usize)
        .map(|i| {
            let p = &planes[i % planes.len()];
            crate::tablero::Visto {
                plan: p.nombre.clone(),
                canal_hz: ((p.inicio_mhz + (p.fin_mhz - p.inicio_mhz) * (0.07 + 0.027 * i as f64)) * 1e6) as i64,
                ancho_hz: 12_500.0 + 9_000.0 * (i % 5) as f64,
                pico_db: -40.0 - i as f32,
                snr_db: 6.0 + (i * 7 % 33) as f32,
                clase: format!("emisión de ejemplo {:02} con una clase de nombre largo", i + 1),
                primera: ts - 4000,
                ultima: ts - 37 * i as i64,
                veces: (1 + i * i * 7 % 9000) as u32,
                nuevo: i < 3,
            }
        })
        .collect();
    let mut emisores = Vec::new();
    for i in 0..26i64 {
        emisores.push(Emisor {
            protocolo: "wifi".into(),
            identificador: format!("02:00:00:00:00:{:02X}", i + 1),
            descripcion: format!("RED-EJEMPLO-{:02} con un nombre de red bastante largo", i + 1),
            frecuencia_hz: Some(2_412_000_000 + 5_000_000 * (i % 11)),
            ultima_vez: ts - 23 * i,
            veces: 1 + i * 397 % 9000,
            potencia_db: Some(-34.0 - 2.5 * i as f64),
        });
        emisores.push(Emisor {
            protocolo: "ble".into(),
            identificador: format!("02:00:00:00:01:{:02X}", i + 1),
            descripcion: if i % 4 == 3 { String::new() } else { format!("SENSOR-EJEMPLO-{:02} de un fabricante inventado", i + 1) },
            frecuencia_hz: None,
            ultima_vez: ts - 31 * i,
            veces: 1 + i * 211 % 9000,
            potencia_db: (i % 5 != 4).then_some(-48.0 - 1.5 * i as f64),
        });
    }
    let avisos = (0..14i64)
        .map(|i| {
            let texto = match i % 3 {
                0 => format!("ANOMALÍA de ejemplo {}: portadora nueva en 433.920 MHz que no está en el catálogo ni se había visto en sesiones anteriores", i + 1),
                1 => format!("grabación de ejemplo {}: 12 s de 462.5625 MHz guardados en capturas/ejemplo-{:03}.iq", i + 1, i + 1),
                _ => format!("señal seguida de ejemplo {}: se soltó sola al cumplirse el tiempo máximo sin actividad", i + 1),
            };
            (ts - 95 * i, texto)
        })
        .collect();
    let sonda = |nombre: &str, protocolo: &str, distintos: usize| crate::tablero::EstadoSonda {
        nombre: nombre.into(),
        titulo: format!("Sonda de ejemplo {nombre}"),
        protocolo: protocolo.into(),
        corriendo: true,
        caidas: 0,
        distintos,
        nuevos: distintos / 9,
    };
    let turno = |nombre: &str, ultima: Option<i64>, problema: Option<&str>| crate::tablero::EstadoTurno {
        nombre: nombre.into(),
        titulo: format!("Decodificador de ejemplo {nombre}"),
        protocolo: "ejemplo".into(),
        activo: true,
        corridas: 18,
        ultima,
        mensajes: 345,
        problema: problema.map(str::to_string),
    };
    let posicion = crate::sondas::Posicion::default();
    posicion.fijar(crate::sondas::Fix { lat: FIX_EJEMPLO.0, lon: FIX_EJEMPLO.1, alt_m: Some(2240.0), satelites: 9, hdop: Some(1.2) }, ahora);
    Estado {
        inicio: ahora,
        fuente: "sintética de ejemplo".into(),
        fase: Fase::Barriendo,
        vuelta: 42,
        plan_actual: Some(1),
        frecuencia_hz: Some(121.5e6),
        umbral_db: 10.0,
        planes,
        vistos,
        nuevos: 3,
        ultimo_nuevo: None,
        avisos,
        sondas: vec![sonda("wifi", "wifi", 128), sonda("bluetooth", "ble", 347), sonda("gps", "gps", 0)],
        posicion: Some(posicion),
        turnos: vec![
            turno("sensores-433", Some(ts - 200), None),
            turno("sensores-915", Some(ts - 4000), None),
            turno("adsb-1090", None, None),
            turno("pocsag-ejemplo", None, Some("no se encontró el decodificador de ejemplo en el PATH; instálalo o apaga el turno")),
        ],
        emisores,
        conteo_emisores: vec![("wifi".into(), 1284), ("ble".into(), 3577)],
        recorrido: (0..80).map(|i| (FIX_EJEMPLO.0 + 0.0004 * (i as f64 * 0.21).sin() * (1.0 + i as f64 / 40.0), FIX_EJEMPLO.1 + 0.0004 * (i as f64 * 0.17).cos() * (1.0 + i as f64 / 60.0))).collect(),
        posiciones: 1934,
        grabaciones: 14,
        bytes_grabados: 123_456_789,
        tope_grabacion_mb: 500.0,
        con_registro: true,
        equipo: crate::tablero::Equipo {
            temperatura_c: Some(58.4),
            carga: Some(1.37),
            memoria_usada_mb: Some(3120.0),
            memoria_total_mb: Some(16_218.0),
            rss_mb: Some(184.0),
            consumo_w: Some(6.83),
            disco_libre_gb: Some(412.0),
        },
        objetivo: None,
        fija: con_fija.then(fija_ejemplo),
        audio: crate::tablero::EstadoAudio { volumen: 6, ..Default::default() },
        grabar: true,
        seguir: true,
        seguida: false,
        seguir_max_s: 60.0,
        excluidas: Vec::new(),
        ordenes: Default::default(),
        muro: None,
        ruta_base: None,
        rds_por_guardar: Vec::new(),
        rds_conocidos: vec![(crate::rds::clave_hz(98.5e6), "EJEMPLO ".into())],
        aviso_agente: Some((ts, "revisando la banda aérea de ejemplo y comparando los contactos nuevos contra el catálogo antes de proponer cuáles conviene seguir de cerca durante la próxima vuelta completa del barrido de todas las bandas".into())),
        radio: Default::default(),
        alerta: alerta_ejemplo(ts),
        aviones: Default::default(),
        escucha: Default::default(),
        seguir_temporal: None,
        // Una exploración a medias con tres hallazgos de hace rato (sin su texto: el muro no lo conoce).
        mascota: crate::mascota::EstadoMascota {
            fijada: None,
            fin_exploracion: Some(ts + 754),
            hallazgos: [(ts - 640, 0, Some(466.85)), (ts - 410, 2, Some(480.0)), (ts - 190, 1, None)].into_iter().map(|(ts, clase, mhz)| crate::mascota::HallazgoVisto { ts, clase, mhz }).collect(),
            hallazgos_total: 3,
            bitacora: bitacora_ejemplo(ts),
        },
    }
}

/// La bitácora en vivo del estado de ejemplo: una exploración inventada a medio camino, con
/// órdenes, respuestas, narración y notas (y renglones largos, para ver cómo se parten).
pub fn bitacora_ejemplo(ts: i64) -> std::collections::VecDeque<crate::mascota::EntradaBitacora> {
    use crate::mascota::TipoBitacora::{Agente, Nota, Orden, Respuesta};
    let pasos = [
        (Nota, "inicio: explorando 20 min · tema: banda aérea de ejemplo · exploración 20261130-120000"),
        (Agente, "Empiezo por el reloj y por lo que el barrido vio en las últimas 24 horas."),
        (Orden, "deck reloj"),
        (Respuesta, "EXPLORACIÓN: quedan 19 min 48 s y 148 turnos"),
        (Orden, "deck contactos --nuevos-h 24 --plan aerea"),
        (Respuesta, "118.4750 MHz  aerea  AM  12.5 kHz  visto 14 veces  SNR 21.3 dB  sin nombre en el catálogo"),
        (Respuesta, "129.6500 MHz  aerea  AM  10.0 kHz  visto 4 veces   SNR 9.8 dB   sin nombre en el catálogo"),
        (Respuesta, "… 6 renglones más"),
        (Agente, "La 118.475 aparece seguido y no está en el catálogo: la escucho 60 s para ver si es la torre (solo metadatos) y después reviso la 129.650."),
        (Orden, "deck muro aviso \"escuchando 118.475 MHz (banda aérea, solo metadatos)\""),
        (Respuesta, "{\"ok\":true}"),
        (Orden, "deck escuchar 118.475 --segundos 60"),
        (Respuesta, "escucha 20261130T120412Z-118p4750.sigmf-data · 60.0 s a 64 kS/s · presencia 38 % en 11 ráfagas"),
        (Respuesta, "modulación AM · ancho 8.1 kHz · nivel +18.2 dB sobre el piso · sin subtono"),
        (Respuesta, "probablemente: voz de banda aérea (torre o aproximación), certeza media"),
        (Orden, "[Read] {\"file_path\":\"/etc/passwd\"}"),
        (Respuesta, "error: deck guardia: NEGADO. En una exploración solo se usa Bash con deck"),
        (Agente, "Ráfagas cortas de voz en AM: encaja con una torre. La anoto como identificada con certeza media."),
        (Orden, "deck hallazgo --mhz 118.475 --clase identificado --certeza media --que \"voz de banda aérea\" --evidencia \"AM, 11 ráfagas en 60 s\""),
        (Respuesta, "anotado (identificado): voz de banda aérea"),
    ];
    let n = pasos.len() as i64;
    pasos.into_iter().enumerate().map(|(i, (tipo, texto))| crate::mascota::EntradaBitacora { ts: ts - (n - i as i64) * 17, tipo, texto: texto.to_string() }).collect()
}

/// Qué dice el GPS del estado de ejemplo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GpsEjemplo {
    /// Con posición (la del ejemplo de siempre).
    ConFix,
    /// Sin fix, oyendo satélites de tres constelaciones.
    SinFix,
    /// Sin fix y sin oír ninguno: lo que manda un PA1616D bajo techo.
    SinSatelites,
    /// Recién encendido, sin pila: cree que es 1980 y todavía no dice qué módulo es.
    Frio,
}

/// Una posición alimentada con tramas de ejemplo (el cielo es inventado).
pub fn posicion_ejemplo(variante: GpsEjemplo) -> crate::sondas::Posicion {
    let p = crate::sondas::Posicion::default();
    alimentar_gps_ejemplo(&p, variante);
    p
}

/// Le da a `p` una ronda fresca de tramas: lo que diga el GPS caduca como en un receptor de verdad.
fn alimentar_gps_ejemplo(p: &crate::sondas::Posicion, variante: GpsEjemplo) {
    let ahora = Instant::now();
    let sin_satelites = ["GPGSA,A,1,,,,,,,,,,,,,,,", "GLGSA,A,1,,,,,,,,,,,,,,,", "GPGSV,1,1,00", "GLGSV,1,1,00", "GNVTG,0.00,T,,M,0.00,N,0.00,K,N"];
    let (tramas, puerto): (Vec<&str>, &str) = match variante {
        GpsEjemplo::ConFix => {
            p.fijar(crate::sondas::Fix { lat: FIX_EJEMPLO.0, lon: FIX_EJEMPLO.1, alt_m: Some(2240.0), satelites: 9, hdop: Some(1.2) }, ahora);
            return;
        }
        GpsEjemplo::SinFix => (
            vec![
                "GNGGA,072806.000,,,,,0,0,,,M,,M,,",
                "GPGSA,A,1,,,,,,,,,,,,,,,",
                "GLGSA,A,1,,,,,,,,,,,,,,,",
                "GPGSV,3,1,11,02,65,123,31,05,40,045,27,12,22,300,19,13,08,210,",
                "GPGSV,3,2,11,17,51,010,35,19,33,180,22,24,05,095,,25,14,255,15",
                "GPGSV,3,3,11,29,72,330,38,31,27,150,,32,44,075,24",
                "GLGSV,2,1,07,66,48,270,29,75,15,330,,82,71,060,33,67,20,200,18",
                "GLGSV,2,2,07,68,09,120,,76,37,020,21,83,55,165,26",
                "GAGSV,1,1,03,04,35,290,23,11,60,100,30,19,12,040,",
                "GNRMC,072806.000,V,,,,,0.00,0.00,301126,,,N",
                "GNVTG,0.00,T,,M,0.00,N,0.00,K,N",
                "PMTK705,AXN_5.1.6_3333_18041700,0005,1616D,1.0",
            ],
            "/dev/serial/by-id/usb-GPS_de_ejemplo_con_un_nombre_de_puerto_muy_largo-if00",
        ),
        GpsEjemplo::SinSatelites => (
            [&["GNGGA,072805.759,,,,,0,0,,,M,,M,,"][..], &sin_satelites[..], &["GNRMC,072805.759,V,,,,,0.00,0.00,301126,,,N", "PMTK705,AXN_5.1.6_3333_18041700,0005,1616D,1.0"][..]].concat(),
            "/dev/serial0",
        ),
        GpsEjemplo::Frio => ([&["GNGGA,000012.800,,,,,0,0,,,M,,M,,"][..], &sin_satelites[..], &["GNRMC,000012.800,V,,,,,0.00,0.00,060180,,,N"][..]].concat(), "/dev/serial0"),
    };
    // Dos rondas separadas dos segundos, para que también haya una tasa de tramas que mostrar.
    for cuando in [ahora.checked_sub(Duration::from_millis(2100)).unwrap_or(ahora), ahora] {
        for cuerpo in &tramas {
            p.trama(&crate::sondas::trama_nmea(cuerpo), cuando);
        }
    }
    p.sin_fix(0, ahora);
    p.anotar_puerto(Some(puerto.to_string()));
}

/// La alerta temprana del estado de ejemplo: una práctica (DMO) y su boletín, inventados. El
/// encabezado es de hace rato para que no encienda la franja de la cabecera.
pub fn alerta_ejemplo(ts: i64) -> EstadoAlerta {
    let niveles = [Some(1.2), Some(0.4), None, Some(3.8), Some(-0.6), Some(2.1), Some(18.4)];
    let canales = crate::bandas::CANALES_ALERTA_MHZ
        .iter()
        .zip(niveles)
        .map(|(mhz, sobre_piso_db)| {
            let presente = sobre_piso_db.is_some_and(|db| db >= 6.0);
            crate::tablero::CanalAlerta { mhz: *mhz, sobre_piso_db, presente, ultima_portadora: presente.then_some(ts - 40) }
        })
        .collect();
    let crudo = "ZCZC-CIV-DMO-000000+0015-3340421-XEEJEMPL-";
    EstadoAlerta {
        activo: true,
        canales,
        umbral_db: 6.0,
        escuchando: false,
        continuo: false,
        canal_abierto: None,
        segundos: 20.0,
        cada: 6,
        cada_min: None,
        ultima_escucha: Some(ts - 40),
        ultima_portadora: Some(ts - 40),
        ultimo_same: crate::same::desglosar(crudo).map(|same| crate::tablero::SameVisto { ts: ts - 1500, mhz: 162.55, same }),
        ultimo_boletin: Some(crate::tablero::BoletinVisto {
            id: Some(41),
            ts: ts - 1490,
            mhz: 162.55,
            segundos: 47.0,
            nivel_db: 18.4,
            same: Some(crudo.into()),
            tono: Some("1050".into()),
            estado: "listo".into(),
            texto: Some(
                "Este es un mensaje de práctica del sistema de alerta de ejemplo. Repetimos: esto es solamente una práctica y no se \
                 requiere ninguna acción de su parte. Si esto hubiera sido una emergencia real, a continuación habría escuchado \
                 las instrucciones de las autoridades de ejemplo para su zona, los lugares de reunión y los teléfonos de \
                 información. Las emisoras de esta región de ejemplo participan en estas prácticas el primer miércoles de cada \
                 mes. Con esto termina la práctica; continuamos con la programación habitual de ejemplo. Gracias por su atención."
                    .into(),
            ),
            nota: None,
            con_audio: true,
            completo: Some("si".into()),
        }),
        boletines: 3,
        boletines_en_base: Some(42),
        cola: 1,
        transcribiendo: Some(42),
        aviso: Some("multimon-ng de ejemplo no está instalado: se usa solo el decodificador propio".into()),
        pedida: false,
        pedida_ts: None,
        ultima_pedida: Some(crate::tablero::PedidaHecha {
            pedida_ts: ts - 1560,
            inicio_ts: Some(ts - 1520),
            fin_ts: ts - 1460,
            segundos: 60.0,
            boletines: 1,
            mas_fuerte_mhz: Some(162.55),
            mas_fuerte_db: Some(18.4),
            error: None,
        }),
    }
}

/// Memorias de ejemplo para el sintonizador: tres propias y una docena «del barrido». Inventadas.
pub fn memorias_ejemplo(lista: &mut crate::sintonizador::Lista) {
    use crate::sintonizador::{Automatica, Escucha, Memoria};
    let ts = crate::registro::ahora();
    lista.propias.ilegible = None;
    lista.propias.lista = vec![
        Memoria { mhz: 96.1, modo: Escucha::Wfm, nombre: "Estación de ejemplo con un nombre largo".into() },
        Memoria { mhz: 121.5, modo: Escucha::Am, nombre: String::new() },
        Memoria { mhz: 462.5625, modo: Escucha::Nfm, nombre: "Canal de ejemplo".into() },
    ];
    let planes = [("fm", 88.1, 0.4, Escucha::Wfm), ("aerea", 118.1, 0.75, Escucha::Am), ("2m", 144.39, 0.12, Escucha::Nfm), ("frs", 462.6375, 0.025, Escucha::Nfm), ("915", 902.3, 1.7, Escucha::Auto)];
    lista.automaticas = (0..14usize)
        .map(|i| {
            let (plan, base, paso, modo) = planes[i % planes.len()];
            Automatica {
                mhz: base + paso * (i / planes.len()) as f64,
                plan: plan.into(),
                modo,
                nombre: if i % 3 == 0 { format!("Señal de ejemplo {:02} del catálogo inventado", i + 1) } else { String::new() },
                clase: "emisión de ejemplo con una clase de nombre largo".into(),
                veces: (9000 / (i + 1)) as i64,
                ultima_vez: ts - 600 * i as i64,
                snr_max_db: 30.0 - i as f64,
            }
        })
        .collect();
    lista.aviso = None;
}

/// La posición del ejemplo (o lo que diga su GPS) caduca como cualquier otra: se renueva en cada cuadro.
fn refrescar_ejemplo(e: &Estado, variante: GpsEjemplo) {
    if let Some(p) = &e.posicion {
        alimentar_gps_ejemplo(p, variante);
    }
}

/// Las vistas que se pueden pedir al banco: las siete de la rotación, CONTACTOS con el aviso de
/// contacto nuevo, el menú, la señal fija (pide un estado con `fija`) y los ajustes.
pub const VISTAS: [&str; 11] = ["espectro", "contactos", "bandas", "posicion", "redes", "sistema", "alertas", "contacto-nuevo", "menu", "senal", "ajustes"];

/// Un texto dibujado en un cuadro.
pub struct Texto {
    pub texto: String,
    /// Lo que ocupa la tinta, en píxeles.
    pub caja: Rect,
    /// El recorte con el que se dibujó: lo que quede fuera no se ve.
    pub recorte: Rect,
    pub letra_px: f32,
}

/// Lo que se dibujó en un cuadro del banco.
pub struct Cuadro {
    pub pantalla: Rect,
    pub textos: Vec<Texto>,
    /// Paneles, pie y cartel de fallo: cada texto debe caber en el suyo.
    pub paneles: Vec<Rect>,
    /// La escala alcanza la letra mínima (ver `Clase::legible`); con el agente abierto no se exige.
    pub escala_legible: bool,
}

/// El muro sin ventana: dibuja un cuadro en un contexto de egui suelto y devuelve qué textos y
/// paneles salieron, para que las pruebas comprueben que nada se encima ni se sale.
pub struct Banco {
    ctx: egui::Context,
    muro: Muro,
    sin_terminal: bool,
}

impl Banco {
    pub fn nuevo(cfg: &crate::bandas::Config, catalogo: Catalogo, panel: Panel) -> Banco {
        let ctx = egui::Context::default();
        let opciones = Opciones {
            ventana: true,
            tamano: None,
            capturas: None,
            capturas_tras: Duration::ZERO,
            catalogo,
            ajustes: panel,
            agente: String::new(),
            agente_panel: true,
            ejemplo: false,
            // Sin archivo de memorias ni base: las pruebas ponen las suyas con `memorias()`.
            memorias: crate::sintonizador::Fuentes { propias: PathBuf::from("memorias-del-banco-que-no-existen.toml"), base: None, cfg: cfg.clone() },
        };
        let muro = Muro::nuevo(&ctx, Tablero::nuevo(cfg), Arc::new(AtomicBool::new(false)), opciones, Arc::new(Mutex::new(None)));
        Banco { ctx, muro, sin_terminal: false }
    }

    /// El panel de AJUSTES del muro, para dejarlo como la prueba lo necesite.
    pub fn panel(&mut self) -> &mut Panel {
        &mut self.muro.panel
    }

    /// Las memorias del sintonizador, para dejarlas como la prueba las necesite.
    pub fn memorias(&mut self) -> &mut crate::sintonizador::Lista {
        &mut self.muro.memorias
    }

    /// El tablero del muro (lo que no viaja en `Estado`: la selección de bandas, el dial).
    pub fn tablero(&self) -> &Tablero {
        &self.muro.tablero
    }

    /// Dibuja `vista` (una de `VISTAS`) con el estado `e` en una pantalla de `ancho` x `alto`.
    /// Como una exploración lanzada por ssh: panel del agente sin terminal, con la bitácora en
    /// vivo que traiga `e` (`e.mascota.bitacora`).
    pub fn cuadro_sin_terminal(&mut self, ancho: f32, alto: f32, e: &Estado) -> Cuadro {
        self.sin_terminal = true;
        let c = self.cuadro(ancho, alto, "espectro", false, e);
        self.sin_terminal = false;
        c
    }

    pub fn cuadro(&mut self, ancho: f32, alto: f32, vista: &str, agente: bool, e: &Estado) -> Cuadro {
        let ahora = Instant::now();
        let indice = PANTALLAS.iter().position(|p| p.3 == vista).unwrap_or(if vista == "contacto-nuevo" { CONTACTOS } else { 0 });
        self.muro.rot.ir(indice, ahora);
        self.muro.alerta_forzada = vista == "contacto-nuevo";
        self.muro.ajustes_abierto = vista == "ajustes";
        self.muro.menu = vista == "menu";
        // Con el panel del agente, como si se acabara de abrir: la mascota está despierta.
        self.muro.agente_forzado = agente;
        let pantalla = Rect::from_min_size(Pos2::ZERO, vec2(ancho, alto));
        PANELES.with(|p| *p.borrow_mut() = Some(Vec::new()));
        let mut salida = None;
        // Dos cuadros: las fuentes quedan cargadas hasta el segundo.
        for _ in 0..2 {
            PANELES.with(|p| p.borrow_mut().as_mut().expect("recién puesto").clear());
            let entrada = egui::RawInput { screen_rect: Some(pantalla), ..Default::default() };
            let muro = &mut self.muro;
            let sin_terminal = self.sin_terminal;
            salida = Some(self.ctx.run(entrada, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(NEGRO)).show(ctx, |ui| {
                    let rect = ui.max_rect();
                    let p = ui.painter_at(rect);
                    muro.pintar(ctx, &p, rect, e, ahora, agente || sin_terminal, sin_terminal);
                });
            }));
        }
        let paneles = PANELES.with(|p| p.borrow_mut().take()).unwrap_or_default();
        fn juntar(s: &Shape, recorte: Rect, a: &mut Vec<Texto>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|x| juntar(x, recorte, a)),
                Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                    let caja = t.visual_bounding_rect();
                    // Lo que queda del todo fuera de su recorte no se ve: no cuenta.
                    if recorte.intersects(caja) {
                        let letra_px = t.galley.job.sections.first().map_or(0.0, |s| s.format.font_id.size);
                        a.push(Texto { texto: t.galley.text().to_string(), caja, recorte, letra_px });
                    }
                }
                _ => {}
            }
        }
        let mut textos = Vec::new();
        for c in &salida.expect("se dibujó al menos un cuadro").shapes {
            juntar(&c.shape, c.clip_rect, &mut textos);
        }
        Cuadro { pantalla, textos, paneles, escala_legible: clase_de(ancho, alto).legible && !agente && !self.sin_terminal }
    }
}
