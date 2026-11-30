//! Los ajustes de la pantalla: lo guardado, los renglones, las salidas de audio y el tono de prueba.

use dogma::ajustes::{comando_de, de_aplay, de_pactl, destino_para, nombre_salida, probar, Ajustes, Dispositivo, Fila, Idioma, Panel, Vigentes, FILAS};
use dogma::audio::{leer_wav, Destino, TASA_AUDIO};
use dogma::bandas::Config;
use dogma::tablero::Tablero;
use std::path::PathBuf;

fn cfg() -> Config {
    Config::de_texto(include_str!("../bandas.toml")).unwrap()
}

fn carpeta(nombre: &str) -> PathBuf {
    let c = std::env::temp_dir().join(format!("dogma-ajustes-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&c);
    std::fs::create_dir_all(&c).unwrap();
    c
}

fn panel(ruta: PathBuf) -> Panel {
    let base = Vigentes::de(&cfg(), 20.0);
    Panel::nuevo(ruta, Ajustes::default(), base.clone(), base, "reproductor-base".into())
}

/// Lo que respondió la Pi el 2026-11-29 (recortado a lo que importa).
const APLAY_PI: &str = "null
    Discard all samples (playback) or generate zero samples (capture)
default
    Playback/recording through the PulseAudio sound server
hw:CARD=vc4hdmi0,DEV=0
    vc4-hdmi-0, MAI PCM i2s-hifi-0
    Direct hardware device without any conversions
plughw:CARD=vc4hdmi0,DEV=0
    vc4-hdmi-0, MAI PCM i2s-hifi-0
    Hardware device with all software conversions
sysdefault:CARD=vc4hdmi0
    vc4-hdmi-0, MAI PCM i2s-hifi-0
    Default Audio Device
hdmi:CARD=vc4hdmi0,DEV=0
    vc4-hdmi-0, MAI PCM i2s-hifi-0
    HDMI Audio Output
sysdefault:CARD=vc4hdmi1
    vc4-hdmi-1, MAI PCM i2s-hifi-0
    Default Audio Device
sysdefault
    Default Audio Device
";

#[test]
fn sin_archivo_no_hay_ajustes_y_lo_guardado_se_vuelve_a_leer() {
    let ruta = carpeta("leer").join("ajustes.toml");
    assert_eq!(Ajustes::leer(&ruta).unwrap(), Ajustes::default());
    let a = Ajustes { audio_salida: Some("alsa:sysdefault:CARD=vc4hdmi0".into()), umbral_db: Some(14.0), idioma: Some(Idioma::Ingles), ..Default::default() };
    a.guardar(&ruta).unwrap();
    assert_eq!(Ajustes::leer(&ruta).unwrap(), a);
    let texto = std::fs::read_to_string(&ruta).unwrap();
    assert!(!texto.contains("grabar"), "solo se escribe lo que se cambió:\n{texto}");
    assert!(!ruta.with_extension("toml.tmp").exists(), "no debe quedar el temporal");
}

#[test]
fn un_archivo_roto_o_con_claves_desconocidas_se_rechaza_con_explicacion() {
    let ruta = carpeta("roto").join("ajustes.toml");
    std::fs::write(&ruta, "volumen = 3\n").unwrap();
    let e = format!("{:#}", Ajustes::leer(&ruta).unwrap_err());
    assert!(e.contains("no es válido") && e.contains("bórralo"), "{e}");
}

#[test]
fn lo_guardado_va_encima_de_bandas_y_dentro_de_sus_limites() {
    let base = Vigentes::de(&cfg(), 20.0);
    assert_eq!((base.volumen, base.umbral_db, base.grabar, base.salida.as_str()), (7, 10.0, true, ""));
    let v = base.con(&Ajustes { audio_volumen: Some(99), umbral_db: Some(-5.0), rotacion_s: Some(1e9), grabar: Some(false), ..Default::default() });
    assert_eq!((v.volumen, v.umbral_db, v.rotacion_s, v.grabar), (10, 3.0, 120.0, false));
    assert_eq!(v.salida, "", "lo que no se guardó sigue como en bandas.toml");
    let mut c = cfg();
    v.aplicar(&mut c);
    assert_eq!((c.audio.volumen, c.deteccion.umbral_db, c.grabacion.activo), (10, 3.0, false));
}

#[test]
fn las_salidas_de_la_pi_se_interpretan() {
    let alsa = de_aplay(APLAY_PI);
    assert_eq!(alsa.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["alsa:sysdefault:CARD=vc4hdmi0", "alsa:sysdefault:CARD=vc4hdmi1"]);
    assert_eq!(alsa[0].nombre, "vc4-hdmi-0 · directo");
    let pw = de_pactl(
        r#"[{"index":84,"name":"auto_null","description":"Dummy Output"},
            {"index":90,"name":"bluez_output.AA_BB.1","description":"Bocina JBL"},
            {"index":91,"name":"alsa_output.usb-0d8c","description":""}]"#,
    );
    assert_eq!(pw, [Dispositivo { id: "pipewire:bluez_output.AA_BB.1".into(), nombre: "Bocina JBL".into() }, Dispositivo { id: "pipewire:alsa_output.usb-0d8c".into(), nombre: "alsa_output.usb-0d8c".into() }]);
    assert!(de_pactl("Connection failure").is_empty() && de_aplay("").is_empty());
    assert_eq!(nombre_salida("", &pw), "Sistema (predeterminada)");
    assert_eq!(nombre_salida("pipewire:bluez_output.AA_BB.1", &pw), "Bocina JBL");
    assert_eq!(nombre_salida("pipewire:ya_no_esta", &pw), "ya_no_esta (no conectada)");
}

#[test]
fn cada_clase_de_salida_tiene_su_comando_y_lo_raro_se_rechaza() {
    assert_eq!(comando_de("", "reproductor-base").unwrap(), "reproductor-base");
    let alsa = comando_de("alsa:sysdefault:CARD=vc4hdmi0", "x").unwrap();
    assert!(alsa.starts_with("aplay ") && alsa.contains("-D 'sysdefault:CARD=vc4hdmi0'") && alsa.contains(&format!("-r {TASA_AUDIO}")), "{alsa}");
    let pw = comando_de("pipewire:bluez_output.AA_BB.1", "x").unwrap();
    assert!(pw.starts_with("paplay --raw") && pw.contains("--device='bluez_output.AA_BB.1'"), "{pw}");
    for mala in ["otra:cosa", "sin-prefijo", "alsa:", "pipewire:a'; rm -rf x; '", "alsa:a\nb"] {
        assert!(comando_de(mala, "x").is_err(), "«{mala}» debió rechazarse");
    }
    let wav = Destino::Wav("a.wav".into());
    assert_eq!(destino_para(&wav, "alsa:plughw:X").unwrap(), wav, "el WAV de prueba no depende de la salida");
}

#[test]
fn el_panel_cambia_cada_renglon_dentro_de_sus_limites_y_lo_guarda() {
    let ruta = carpeta("panel").join("ajustes.toml");
    let mut p = panel(ruta.clone());
    assert_eq!(p.actual(), Fila::Salida);
    p.mover(-1);
    assert_eq!(p.actual(), Fila::Restablecer, "da la vuelta");
    p.mover(1);

    // Salida: sistema → las detectadas → vuelta al sistema.
    assert!(!p.cambiar(1), "con una sola salida no hay a dónde cambiar");
    assert!(!ruta.exists(), "sin cambio no se escribe nada");
    p.dispositivos = de_aplay(APLAY_PI);
    assert!(p.cambiar(1));
    assert_eq!(p.vigentes.salida, "alsa:sysdefault:CARD=vc4hdmi0");
    assert_eq!(Ajustes::leer(&ruta).unwrap().audio_salida.as_deref(), Some("alsa:sysdefault:CARD=vc4hdmi0"));
    assert!(p.cambiar(-1));
    assert_eq!(p.vigentes.salida, "");
    // Una salida guardada que ya no está sigue en la lista.
    p.vigentes.salida = "pipewire:apagada".into();
    assert_eq!(p.salidas().last().map(String::as_str), Some("pipewire:apagada"));
    assert_eq!(p.texto(Fila::Salida), "apagada (no conectada)");

    for _ in 0..20 {
        p.cambiar_fila(Fila::Volumen, 1);
        p.cambiar_fila(Fila::Umbral, -1);
        p.cambiar_fila(Fila::Rotacion, -1);
    }
    assert_eq!((p.vigentes.volumen, p.vigentes.umbral_db, p.vigentes.rotacion_s), (10, 3.0, 0.0));
    assert_eq!(p.texto(Fila::Rotacion), "NO ROTA");
    assert!(!p.cambiar_fila(Fila::Volumen, 1), "en el tope ya no cambia");
    assert!(p.cambiar_fila(Fila::Grabar, 1) && !p.vigentes.grabar);
    assert!(p.cambiar_fila(Fila::Idioma, 1) && p.vigentes.idioma == Idioma::Ingles);
    assert!(!p.cambiar_fila(Fila::Probar, 1) && !p.cambiar_fila(Fila::Restablecer, 1), "las acciones no se cambian con flechas");
    let g = Ajustes::leer(&ruta).unwrap();
    assert_eq!((g.audio_volumen, g.umbral_db, g.rotacion_s, g.grabar, g.idioma), (Some(10), Some(3.0), Some(0.0), Some(false), Some(Idioma::Ingles)));

    p.restablecer();
    assert_eq!(p.vigentes, p.base);
    assert_eq!(Ajustes::leer(&ruta).unwrap(), Ajustes::default());
    for f in FILAS {
        assert!(!f.titulo().is_empty() && !f.ayuda().is_empty() && !p.texto(f).is_empty());
    }
}

#[test]
fn si_no_se_puede_guardar_el_cambio_vale_y_se_avisa() {
    let mut p = panel(carpeta("sin").join("no-existe").join("ajustes.toml"));
    assert!(p.cambiar_fila(Fila::Volumen, -1));
    assert_eq!(p.vigentes.volumen, 6);
    assert!(p.aviso.as_deref().is_some_and(|a| a.contains("no se pudo escribir")), "{:?}", p.aviso);
}

#[test]
fn el_tablero_lleva_los_ajustes_al_motor() {
    let base = cfg();
    let t = Tablero::nuevo(&base);
    assert_eq!((t.umbral_db(), t.audio_salida(), t.audio_pedido().1), (10.0, String::new(), 7));
    let mut v = Vigentes::de(&base, 20.0);
    (v.umbral_db, v.grabar, v.volumen, v.salida) = (15.0, false, 3, "alsa:plughw:X".into());
    t.audio_fallo("la salida anterior falló".into());
    t.ajustar(&v);
    let c = t.vigente(&base);
    assert_eq!((c.deteccion.umbral_db, c.grabacion.activo), (15.0, false));
    assert_eq!((t.audio_salida().as_str(), t.audio_pedido().1), ("alsa:plughw:X", 3));
    assert!(t.leer(|e| e.audio.aviso.is_none()), "al elegir otra salida se borra el aviso de la anterior");
    assert_eq!(base.deteccion.umbral_db, 10.0, "la configuración base no se toca");
}

#[test]
fn el_tono_de_prueba_dura_un_segundo_y_un_reproductor_que_falla_se_nota() {
    let ruta = carpeta("tono").join("tono.wav");
    probar(&Destino::Wav(ruta.clone())).unwrap();
    let pcm = leer_wav(&ruta).unwrap();
    assert_eq!(pcm.len(), TASA_AUDIO as usize);
    let pico = pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!((7000..9000).contains(&pico), "pico {pico}");
    assert!(pcm[0].abs() < 50 && pcm[pcm.len() - 1].abs() < 50, "entra y sale suave");

    // Un reproductor que se traga todo y termina bien; uno que sale con error; uno que no existe.
    probar(&Destino::Comando("cat > /dev/null".into())).unwrap_or_else(|e| panic!("{e:#}"));
    let e = format!("{:#}", probar(&Destino::Comando("sh -c 'cat > /dev/null; exit 3'".into())).unwrap_err());
    assert!(e.contains("salió con error") && e.contains("Pruébalo a mano"), "{e}");
    assert!(probar(&Destino::Comando("dogma-reproductor-que-no-existe".into())).is_err());
    assert!(probar(&Destino::Comando(String::new())).is_err());
}
