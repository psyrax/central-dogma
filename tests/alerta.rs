//! Escucha de los canales de alerta temprana, de punta a punta y sin radio: el «aire» es una
//! fuente sintética que transmite en FM un sonido fabricado aquí mismo (encabezado SAME, tono de
//! atención y un zumbido que hace de voz), y `whisper-cli` y `multimon-ng` son programas falsos.
//! Todos los indicativos, zonas y textos son inventados.

use dogma::alerta::{centro_hz, ruta_wav, DetectorTono, Medidor, Oyente, Resumen, TASA_VOZ};
use dogma::bandas::{Alerta, Config, CANALES_ALERTA_MHZ};
use dogma::fuente::{FuenteIq, Modulada, Sintetica};
use dogma::registro::{Boletin, Registro};
use dogma::same;
use dogma::tablero::Tablero;
use dogma::transcribir::{limpiar, transcribir, Cola, Novedad, Trabajo};
use num_complex::Complex32;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Tasa del receptor de mentira: la menor que cubre los siete canales, para que la prueba sea ágil.
const TASA: f64 = 512_000.0;
const ENCABEZADO: &str = "ZCZC-CIV-EQW-000000+0015-3331205-XEPRUEBA-";
const TEXTO: &str = "Este es un mensaje de prueba del sistema de alerta.";

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dogma-alerta-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Un programa falso: un guion de shell ejecutable.
fn guion(dir: &Path, nombre: &str, cuerpo: &str) -> String {
    let ruta = dir.join(nombre);
    std::fs::write(&ruta, format!("#!/bin/sh\n{cuerpo}\n")).unwrap();
    std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o755)).unwrap();
    ruta.to_string_lossy().into_owned()
}

/// Configuración con un whisper falso que contesta `cuerpo`, sin multimon.
fn config(dir: &Path, cuerpo_whisper: &str) -> Alerta {
    let modelo = dir.join("modelo-falso.bin");
    std::fs::write(&modelo, b"no es un modelo").unwrap();
    Alerta { whisper: guion(dir, "whisper-falso", cuerpo_whisper), modelo: modelo.to_string_lossy().into_owned(), multimon: String::new(), tope_s: 20.0, ..Alerta::default() }
}

fn tablero() -> Tablero {
    Tablero::nuevo(&Config::de_texto(include_str!("../bandas.toml")).unwrap())
}

fn registro(dir: &Path) -> Arc<Mutex<Registro>> {
    Arc::new(Mutex::new(Registro::abrir(dir.join("dogma.db").to_str().unwrap()).unwrap()))
}

/// Algo que suena a voz para el detector de silencio: tres tonos que suben y bajan.
fn zumbido(segundos: f64) -> Vec<f32> {
    let tasa = TASA_VOZ as f64;
    (0..(segundos * tasa) as usize)
        .map(|i| {
            let t = i as f64 / tasa;
            let envolvente = 0.5 + 0.5 * (std::f64::consts::TAU * 3.0 * t).sin();
            (0.3 * envolvente * ((std::f64::consts::TAU * 220.0 * t).sin() + 0.6 * (std::f64::consts::TAU * 660.0 * t).sin() + 0.3 * (std::f64::consts::TAU * 1500.0 * t).sin())) as f32
        })
        .collect()
}

/// Un mensaje completo como sale al aire: encabezado ×3, tono de atención, voz y cierre ×3.
fn mensaje() -> Vec<f32> {
    let tasa = TASA_VOZ as f64;
    let mut s = vec![0.0; 8000];
    s.extend(same::generar(ENCABEZADO, tasa, 0.5));
    s.extend(same::tono(&[1050.0], 2.0, tasa, 0.5));
    s.extend(vec![0.0; 4000]);
    s.extend(zumbido(3.0));
    s.extend(vec![0.0; 4000]);
    s.extend(same::generar("NNNN", tasa, 0.5));
    s
}

fn escuchar(oyente: &mut Oyente, fuente: &mut dyn FuenteIq, segundos: f64) -> Resumen {
    oyente.escuchar(fuente, Some(segundos), false, &AtomicBool::new(false), &|| None, &mut |_| ()).unwrap()
}

fn esperar_cola(oyente: &Oyente) {
    assert!(oyente.cola().esperar_vacia(Duration::from_secs(30), &AtomicBool::new(false)), "la cola de transcripción no se vació");
}

// ---------------------------------------------------------------- la tubería

#[test]
fn un_mensaje_completo_sale_desglosado_con_tono_audio_y_texto() {
    let dir = carpeta("completo");
    let (reg, tab) = (registro(&dir), tablero());
    let cfg = config(&dir, &format!("echo ' {TEXTO}'"));
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tab.clone());
    let sonido = mensaje();
    let dura = sonido.len() as f64 / TASA_VOZ as f64;
    // Portadora 20 dB sobre el ruido total del receptor, en el cuarto canal.
    let mut aire = Modulada::nueva(TASA, 162.475e6, 20.0, sonido, TASA_VOZ as f64, 7);
    let resumen = escuchar(&mut oyente, &mut aire, dura + 3.0);

    assert_eq!(resumen.boletines.len(), 1, "{:?}", resumen.boletines);
    let b = &resumen.boletines[0];
    assert_eq!(b.mhz, 162.475);
    assert_eq!(resumen.mas_fuerte().0, 162.475);
    assert!(b.nivel_db > 20.0, "nivel {}", b.nivel_db);
    let s = b.same.as_ref().expect("el encabezado SAME");
    assert_eq!(s.crudo, ENCABEZADO);
    assert_eq!((s.origen.as_str(), s.evento.as_str(), s.emisora.as_str(), s.vigencia_min), ("CIV", "EQW", "XEPRUEBA", 15));
    assert!(b.fin_same, "el NNNN de cierre");
    assert_eq!(b.tono.as_deref(), Some("1050"));
    assert_eq!(b.estado, "pendiente");
    assert!((b.segundos - dura).abs() < 0.5, "duró {} y se transmitió {dura}", b.segundos);

    // El WAV: 16 kHz mono, dentro de la carpeta de alerta, con la duración de la portadora.
    let wav = ruta_wav(&dir, b.wav.as_ref().unwrap()).unwrap();
    let crudo = std::fs::read(&wav).unwrap();
    assert_eq!(&crudo[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(crudo[24..28].try_into().unwrap()), 16_000);
    assert_eq!(u16::from_le_bytes(crudo[22..24].try_into().unwrap()), 1);
    assert!(((crudo.len() - 44) as f64 / 32_000.0 - b.segundos).abs() < 0.01);
    // Y lo que quedó grabado se vuelve a decodificar: el audio guardado es el que se oyó.
    let pcm: Vec<f32> = crudo[44..].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0).collect();
    assert!(same::decodificar(&pcm, 16_000.0).contains(&same::Trama::Encabezado(ENCABEZADO.into())));

    esperar_cola(&oyente);
    let filas = reg.lock().unwrap().boletines(10).unwrap();
    assert_eq!(filas.len(), 1);
    let f = &filas[0];
    assert_eq!(Some(f.id), b.id);
    assert_eq!(f.boletin.estado, "listo", "{:?}", f.boletin.nota);
    assert_eq!(f.texto.as_deref(), Some(TEXTO));
    assert_eq!(f.boletin.same.as_ref().unwrap().zonas, ["000000"]);
    assert_eq!(f.boletin.decodificador.as_deref(), Some("propio"));
    assert_eq!(f.boletin.tono.as_deref(), Some("1050"));
    assert!(f.boletin.tono_s > 1.5 && f.boletin.tono_s < 2.5, "tono {}", f.boletin.tono_s);

    // El tablero trae lo que la pantalla ALERTAS va a dibujar.
    tab.leer(|e| {
        let a = &e.alerta;
        assert!(a.activo && !a.escuchando && a.canal_abierto.is_none());
        assert_eq!(a.canales.len(), 7);
        assert!(a.canales.iter().all(|c| c.sobre_piso_db.is_some()));
        assert!(a.canales[3].ultima_portadora.is_some() && a.canales[0].ultima_portadora.is_none());
        assert_eq!(a.ultimo_same.as_ref().unwrap().same.evento, "EQW");
        assert_eq!(a.ultimo_same.as_ref().unwrap().mhz, 162.475);
        let u = a.ultimo_boletin.as_ref().unwrap();
        assert_eq!((u.id, u.estado.as_str(), u.texto.as_deref(), u.con_audio), (b.id, "listo", Some(TEXTO), true));
        assert_eq!((a.boletines, a.boletines_en_base, a.cola, a.transcribiendo), (1, Some(1), 0, None));
        assert!(a.ultima_escucha.is_some() && a.ultima_portadora.is_some());
        assert!(e.avisos.iter().any(|(_, l)| l.contains("aviso de sismo")), "{:?}", e.avisos);
    });
}

#[test]
fn sin_senal_no_se_guarda_ni_se_inventa_nada() {
    let dir = carpeta("sin-senal");
    let (reg, tab) = (registro(&dir), tablero());
    let mut oyente = Oyente::nuevo(&config(&dir, "echo no-deberia-correr"), &dir, Some(reg.clone()), tab.clone());
    let mut aire = Sintetica::nueva(TASA, vec![], 3);
    let mut lecturas = 0;
    let resumen = oyente.escuchar(&mut aire, Some(3.0), false, &AtomicBool::new(false), &|| None, &mut |l| {
        lecturas += 1;
        assert!(l.abierto.is_none());
    });
    let resumen = resumen.unwrap();
    assert!(lecturas >= 29, "diez mediciones por segundo: {lecturas}");
    assert!(resumen.boletines.is_empty());
    assert!(resumen.maximos.iter().all(|db| db.abs() < 3.0), "con puro ruido todo queda cerca de 0 dB: {:?}", resumen.maximos);
    assert_eq!(reg.lock().unwrap().total_boletines().unwrap(), 0);
    assert!(!dir.join("alerta").exists(), "sin portadora no se crea ni la carpeta");
    tab.leer(|e| {
        assert!(e.alerta.canales.iter().all(|c| !c.presente && c.ultima_portadora.is_none()));
        assert!(e.alerta.ultima_portadora.is_none() && e.alerta.ultimo_boletin.is_none() && e.alerta.ultimo_same.is_none());
        assert!(e.alerta.ultima_escucha.is_some());
    });
}

#[test]
fn una_portadora_muda_o_muy_corta_no_se_transcribe() {
    let dir = carpeta("muda");
    let reg = registro(&dir);
    let llamado = dir.join("llamado");
    let mut oyente = Oyente::nuevo(&config(&dir, &format!("touch {}", llamado.display())), &dir, Some(reg.clone()), tablero());
    // Cuatro segundos de portadora sin modular.
    let mut muda = Modulada::nueva(TASA, 162.400e6, 20.0, vec![0.0; 4 * 16_000], 16_000.0, 5);
    let r = escuchar(&mut oyente, &mut muda, 6.0);
    assert_eq!(r.boletines.len(), 1);
    assert_eq!((r.boletines[0].estado.as_str(), r.boletines[0].mhz), ("silencio", 162.400));
    assert!(r.boletines[0].wav.is_some(), "hubo portadora: el audio sí se guarda");
    // Segundo y medio con sonido: menos que min_voz_s.
    let mut corta = Modulada::nueva(TASA, 162.550e6, 20.0, zumbido(1.5), 16_000.0, 6);
    let r = escuchar(&mut oyente, &mut corta, 4.0);
    assert_eq!((r.boletines[0].estado.as_str(), r.boletines[0].mhz), ("corto", 162.550));
    // Un parpadeo de tres décimas no deja ni fila.
    let mut parpadeo = Modulada::nueva(TASA, 162.500e6, 20.0, zumbido(0.3), 16_000.0, 8);
    assert!(escuchar(&mut oyente, &mut parpadeo, 2.0).boletines.is_empty());
    esperar_cola(&oyente);
    assert!(!llamado.exists(), "whisper no debió correr");
    assert_eq!(reg.lock().unwrap().total_boletines().unwrap(), 2);
}

#[test]
fn con_canal_fijo_no_se_abre_otro_aunque_traiga_portadora() {
    let dir = carpeta("fijo");
    let cfg = Alerta { canal_mhz: Some(162.400), ..config(&dir, "echo x") };
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(registro(&dir)), tablero());
    let mut aire = Modulada::nueva(TASA, 162.525e6, 20.0, zumbido(3.0), 16_000.0, 9);
    let r = escuchar(&mut oyente, &mut aire, 4.0);
    assert!(r.boletines.is_empty());
    assert_eq!(r.mas_fuerte().0, 162.525, "se mide, pero no se escucha");
}

#[test]
fn multimon_falso_suma_su_lectura_y_si_falta_se_avisa_una_vez() {
    let dir = carpeta("multimon");
    let (reg, tab) = (registro(&dir), tablero());
    // Se traga el sonido y contesta como multimon-ng -a EAS.
    // Además suelta una línea con escapes de terminal, como si vinieran del aire: no debe pasar.
    let falso = guion(&dir, "multimon-falso", &format!("cat > /dev/null\nprintf 'EAS: ZCZC-CIV-EQW-000000+0015-3331205-XE\\033[2J\\rFALSO-\\n'\necho 'EAS: {ENCABEZADO}'\necho 'EAS: NNNN'\necho 'basura que no es EAS'"));
    let cfg = Alerta { multimon: falso, ..config(&dir, "echo texto") };
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tab.clone());
    // Solo voz: el decodificador propio no ve nada; lo que haya de SAME viene del programa.
    let mut aire = Modulada::nueva(TASA, 162.450e6, 20.0, zumbido(3.0), 16_000.0, 11);
    let r = escuchar(&mut oyente, &mut aire, 5.0);
    assert_eq!(r.boletines[0].same.as_ref().unwrap().crudo, ENCABEZADO);
    assert!(r.boletines[0].fin_same);
    let fila = reg.lock().unwrap().boletines(1).unwrap().remove(0);
    assert_eq!(fila.boletin.decodificador.as_deref(), Some("multimon"));
    assert_eq!(fila.boletin.same_crudo.as_deref(), Some(ENCABEZADO));
    tab.leer(|e| {
        assert!(e.alerta.aviso.is_none());
        // Nada de lo que llegó al tablero trae caracteres de control.
        let todo = format!("{:?}{:?}", e.alerta.ultimo_same, e.alerta.ultimo_boletin) + &e.avisos.iter().map(|(_, l)| l.as_str()).collect::<String>();
        assert!(!todo.contains("FALSO") && !todo.chars().any(|c| c.is_control()), "{todo:?}");
    });
    drop(oyente);

    // Sin el programa: se avisa, se sigue con el decodificador propio y no se vuelve a intentar.
    let cfg = Alerta { multimon: "programa-que-no-existe-dogma -a EAS -".into(), ..config(&dir, "echo texto") };
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tab.clone());
    let mut sonido = vec![0.0; 4000];
    sonido.extend(same::generar(ENCABEZADO, 16_000.0, 0.5));
    let mut aire = Modulada::nueva(TASA, 162.450e6, 20.0, sonido, 16_000.0, 12);
    let r = escuchar(&mut oyente, &mut aire, 9.0);
    assert_eq!(r.boletines[0].same.as_ref().unwrap().crudo, ENCABEZADO);
    assert_eq!(reg.lock().unwrap().boletines(1).unwrap()[0].boletin.decodificador.as_deref(), Some("propio"));
    tab.leer(|e| assert!(e.alerta.aviso.as_deref().unwrap().contains("multimon-ng"), "{:?}", e.alerta.aviso));
}

#[test]
fn el_tope_de_disco_borra_lo_rutinario_viejo_y_respeta_lo_que_trae_same() {
    let dir = carpeta("tope");
    let reg = registro(&dir);
    // Caben unos 6 s de audio (32 kB por segundo).
    let cfg = Alerta { max_mb: 0.2, ..config(&dir, "echo texto") };
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tablero());
    let voz = |oyente: &mut Oyente, semilla| {
        let mut aire = Modulada::nueva(TASA, 162.425e6, 20.0, zumbido(4.0), 16_000.0, semilla);
        escuchar(oyente, &mut aire, 5.5).boletines.remove(0)
    };
    let primero = voz(&mut oyente, 21);
    esperar_cola(&oyente);
    let ruta_primero = ruta_wav(&dir, primero.wav.as_ref().unwrap()).unwrap();
    assert!(ruta_primero.is_file());
    std::thread::sleep(Duration::from_millis(1100)); // el nombre del archivo lleva el segundo
    let segundo = voz(&mut oyente, 22);
    assert!(segundo.wav.is_some(), "se hizo sitio: {:?}", segundo.nota);
    assert!(!ruta_primero.exists(), "el más viejo sin SAME ni tono se borró");
    esperar_cola(&oyente);
    let filas = reg.lock().unwrap().boletines(10).unwrap();
    assert_eq!(filas.len(), 2, "la fila del borrado se conserva");
    assert_eq!((filas[1].boletin.wav.clone(), filas[1].boletin.bytes, filas[1].texto.as_deref()), (None, 0, Some("texto")));

    // Ahora lo guardado trae SAME: no se borra, y el siguiente se queda sin audio y lo dice.
    reg.lock().unwrap().boletin_sin_audio(filas[0].id).unwrap();
    let con_same = Boletin { ts: 1, frecuencia_hz: 162.4e6, same_crudo: Some(ENCABEZADO.into()), wav: Some("alerta/intocable.wav".into()), bytes: 150_000, estado: "listo".into(), ..Default::default() };
    reg.lock().unwrap().boletin_nuevo(&con_same, None).unwrap();
    std::fs::write(dir.join("alerta/intocable.wav"), b"audio de una alerta").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let tercero = voz(&mut oyente, 23);
    assert_eq!((tercero.wav.clone(), tercero.estado.as_str()), (None, "sin-audio"));
    assert!(tercero.nota.as_deref().unwrap().contains("max_mb"), "{:?}", tercero.nota);
    assert!(dir.join("alerta/intocable.wav").is_file());
}

#[test]
fn al_arrancar_se_retoma_lo_que_quedo_pendiente() {
    let dir = carpeta("retomar");
    let reg = registro(&dir);
    std::fs::create_dir_all(dir.join("alerta")).unwrap();
    std::fs::write(dir.join("alerta/viejo.wav"), dogma::audio::wav_a(16_000, &[0i16; 1600])).unwrap();
    let fila = |wav: &str| Boletin { ts: 5, frecuencia_hz: 162.4e6, wav: Some(wav.into()), bytes: 3244, estado: "transcribiendo".into(), ..Default::default() };
    let (a, b, c) = {
        let mut r = reg.lock().unwrap();
        (r.boletin_nuevo(&fila("alerta/viejo.wav"), None).unwrap(), r.boletin_nuevo(&fila("alerta/ya-no-esta.wav"), None).unwrap(), r.boletin_nuevo(&fila("../fuera.wav"), None).unwrap())
    };
    let oyente = Oyente::nuevo(&config(&dir, "echo retomado"), &dir, Some(reg.clone()), tablero());
    esperar_cola(&oyente);
    let filas = reg.lock().unwrap().boletines(10).unwrap();
    let de = |id: i64| filas.iter().find(|f| f.id == id).unwrap();
    assert_eq!((de(a).boletin.estado.as_str(), de(a).texto.as_deref()), ("listo", Some("retomado")));
    assert_eq!(de(b).boletin.estado, "sin-audio");
    assert_eq!(de(c).boletin.estado, "sin-audio", "una ruta que se sale de la carpeta no se le pasa a nadie");
}

// ------------------------------------------------------------ transcripción

fn alerta_con(dir: &Path, cuerpo: &str, tope_s: f64) -> (Alerta, PathBuf) {
    let wav = dir.join("voz.wav");
    std::fs::write(&wav, dogma::audio::wav_a(16_000, &[0i16; 16_000])).unwrap();
    (Alerta { tope_s, ..config(dir, cuerpo) }, wav)
}

fn vivo(pid: u32) -> bool {
    // SAFETY: la señal 0 no manda nada; solo pregunta si el proceso existe.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[test]
fn whisper_recibe_el_modelo_el_idioma_y_el_wav_y_su_texto_se_limpia() {
    let dir = carpeta("whisper-ok");
    // Contesta con sus propios argumentos, en varias líneas y con un escape de terminal.
    let (cfg, wav) = alerta_con(&dir, "printf '  %s\\n\\033[31m línea dos \\n' \"$*\"", 10.0);
    let h = transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0));
    assert_eq!(h.estado, Some("listo"));
    let texto = h.texto.unwrap();
    assert!(texto.starts_with(&format!("-m {} -l es -t 3 -nt -np -f {}", cfg.modelo, wav.display())), "{texto}");
    assert!(texto.ends_with("[31m línea dos") && !texto.contains('\n') && !texto.contains('\u{1b}'), "{texto:?}");
    assert_eq!(limpiar("  hola \t\r\n mundo\u{7}  "), "hola mundo");
    // Se van los caracteres de control (también los C1 y el DEL); los acentos y la ñ se quedan.
    assert_eq!(limpiar("\u{1b}[2JAtención:\r señal sísmica en Ñuñoa\u{9b}31m\u{7f} ¡ya!"), "[2JAtención: señal sísmica en Ñuñoa 31m ¡ya!");
    assert_eq!(limpiar(&"ñ".repeat(9000)).chars().count(), 8000);
}

#[test]
fn sin_whisper_o_sin_modelo_el_boletin_queda_sin_texto_y_dice_que_instalar() {
    let dir = carpeta("whisper-falta");
    let (mut cfg, wav) = alerta_con(&dir, "echo x", 10.0);
    cfg.whisper = dir.join("no-existe/whisper-cli").to_string_lossy().into_owned();
    let h = transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0));
    assert_eq!((h.estado, h.texto.clone()), (Some("sin-whisper"), None));
    assert!(h.nota.as_deref().unwrap().contains("[alerta] whisper"), "{:?}", h.nota);
    // Un nombre suelto que no está en el PATH.
    cfg.whisper = "whisper-cli-que-no-existe-dogma".into();
    assert_eq!(transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0)).estado, Some("sin-whisper"));
    // El programa está, el modelo no.
    let (mut cfg, wav) = alerta_con(&dir, "echo x", 10.0);
    cfg.modelo = dir.join("ggml-no-esta.bin").to_string_lossy().into_owned();
    let h = transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0));
    assert_eq!(h.estado, Some("sin-whisper"));
    assert!(h.nota.as_deref().unwrap().contains("modelo"), "{:?}", h.nota);
}

#[test]
fn whisper_que_falla_o_no_dice_nada_queda_anotado() {
    let dir = carpeta("whisper-error");
    let (cfg, wav) = alerta_con(&dir, "echo 'texto a medias'\necho 'error: modelo corrupto' >&2\nexit 3", 10.0);
    let h = transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0));
    assert_eq!((h.estado, h.texto.clone()), (Some("error"), None), "lo que diga un whisper que falló no se guarda como texto");
    assert!(h.nota.as_deref().unwrap().contains("modelo corrupto"), "{:?}", h.nota);
    let (cfg, wav) = alerta_con(&dir, "echo '   '", 10.0);
    assert_eq!(transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0)).estado, Some("sin-voz"));
}

#[test]
fn whisper_que_tarda_mas_que_el_tope_se_mata() {
    let dir = carpeta("whisper-tope");
    let marca = dir.join("pid");
    let (cfg, wav) = alerta_con(&dir, &format!("echo $$ > {}\nexec sleep 60", marca.display()), 0.6);
    let t0 = Instant::now();
    let h = transcribir(&cfg, &wav, &AtomicBool::new(false), &AtomicU32::new(0));
    assert_eq!(h.estado, Some("tope"));
    assert!(t0.elapsed() < Duration::from_secs(5), "tardó {:?}", t0.elapsed());
    assert!(h.nota.as_deref().unwrap().contains("tope_s"));
    let pid: u32 = std::fs::read_to_string(&marca).unwrap().trim().parse().unwrap();
    assert!(!vivo(pid), "el whisper lento sigue vivo");
}

#[test]
fn la_cola_no_bloquea_va_de_uno_en_uno_y_al_soltarla_mata_al_whisper_en_curso() {
    let dir = carpeta("cola");
    let marca = dir.join("pids");
    // Cada whisper anota su pid y tarda; así se ve cuántos corren a la vez.
    let (cfg, wav) = alerta_con(&dir, &format!("echo $$ >> {}\nsleep 0.4\necho listo", marca.display()), 20.0);
    let cfg = Alerta { cola_max: 3, ..cfg };
    let novedades = Arc::new(Mutex::new(Vec::new()));
    let a_la_vez = Arc::new(Mutex::new((0i32, 0i32)));
    let cola = {
        let (novedades, a_la_vez) = (novedades.clone(), a_la_vez.clone());
        Cola::nueva(&cfg, move |n| {
            let mut c = a_la_vez.lock().unwrap();
            match &n {
                Novedad::Empieza(_) => {
                    c.0 += 1;
                    c.1 = c.1.max(c.0);
                }
                Novedad::Termina(..) => c.0 -= 1,
                _ => {}
            }
            novedades.lock().unwrap().push(n);
        })
    };
    let t0 = Instant::now();
    for id in 1..=3 {
        cola.encolar(Trabajo { id, wav: wav.clone(), urgente: false });
    }
    assert!(t0.elapsed() < Duration::from_millis(200), "encolar no espera a whisper: {:?}", t0.elapsed());
    assert!(cola.esperar_vacia(Duration::from_secs(20), &AtomicBool::new(false)));
    assert!(t0.elapsed() >= Duration::from_millis(1100), "tres transcripciones de 0.4 s, una tras otra");
    assert_eq!(a_la_vez.lock().unwrap().1, 1, "nunca dos whisper a la vez");
    let listos: Vec<i64> = novedades.lock().unwrap().iter().filter_map(|n| match n { Novedad::Termina(id, h) if h.estado == Some("listo") => Some(*id), _ => None }).collect();
    assert_eq!(listos, [1, 2, 3]);

    // Con la cola llena sale lo rutinario más viejo; lo urgente pasa primero y no se descarta.
    novedades.lock().unwrap().clear();
    cola.encolar(Trabajo { id: 10, wav: wav.clone(), urgente: false });
    std::thread::sleep(Duration::from_millis(150)); // el 10 ya se está transcribiendo
    for (id, urgente) in [(11, false), (12, false), (13, false), (14, true), (15, false)] {
        cola.encolar(Trabajo { id, wav: wav.clone(), urgente });
    }
    assert!(cola.esperar_vacia(Duration::from_secs(20), &AtomicBool::new(false)));
    let (mut omitidos, mut orden) = (Vec::new(), Vec::new());
    for n in novedades.lock().unwrap().iter() {
        match n {
            Novedad::Omitido(id) => omitidos.push(*id),
            Novedad::Empieza(id) => orden.push(*id),
            _ => {}
        }
    }
    assert_eq!(omitidos, [11, 12]);
    assert_eq!(orden, [10, 14, 13, 15]);

    // Al soltar la cola a media transcripción, el whisper muere y su boletín queda pendiente.
    let (lento, wav) = alerta_con(&dir, &format!("echo $$ > {}\nexec sleep 60", dir.join("pid-lento").display()), 120.0);
    let fin = Arc::new(Mutex::new(Vec::new()));
    let cola = {
        let fin = fin.clone();
        Cola::nueva(&lento, move |n| fin.lock().unwrap().push(n))
    };
    cola.encolar(Trabajo { id: 77, wav, urgente: true });
    let t0 = Instant::now();
    while cola.pid().is_none() || !dir.join("pid-lento").exists() {
        assert!(t0.elapsed() < Duration::from_secs(10), "whisper no arrancó");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let pid: u32 = std::fs::read_to_string(dir.join("pid-lento")).unwrap().trim().parse().unwrap();
    assert!(vivo(pid));
    let t0 = Instant::now();
    drop(cola);
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert!(!vivo(pid), "al cerrar dogma no debe quedar un whisper huérfano");
    assert!(fin.lock().unwrap().iter().any(|n| matches!(n, Novedad::Termina(77, h) if h.estado.is_none())), "{:?}", fin.lock().unwrap());
}

// -------------------------------------------------------- piezas sueltas

#[test]
fn el_medidor_ve_cada_canal_en_su_lugar() {
    let mut medidor = Medidor::nuevo(TASA).unwrap();
    let mut muestras = vec![Complex32::default(); medidor.bloque(TASA)];
    for (i, mhz) in CANALES_ALERTA_MHZ.iter().enumerate() {
        // Portadora a 0 dB del ruido total: en un canal de 12 kHz de 512 son unos +16 dB.
        let mut aire = Sintetica::nueva(TASA, vec![dogma::fuente::Emisor { hz: mhz * 1e6, db: 0.0, desviacion_hz: 3000.0 }], 40 + i as u64);
        aire.sintonizar(centro_hz()).unwrap();
        aire.leer(&mut muestras).unwrap();
        let niveles = medidor.medir(&muestras);
        for (k, db) in niveles.iter().enumerate() {
            if k == i {
                assert!((13.0..20.0).contains(db), "canal {mhz}: {db} dB");
            } else {
                assert!(db.abs() < 2.5, "canal {mhz}: el vecino {k} marca {db} dB");
            }
        }
    }
    let error = Medidor::nuevo(250_000.0).err().expect("una tasa que no cubre los siete canales").to_string();
    assert!(error.contains("tasa_hz"), "{error}");
}

#[test]
fn el_tono_de_atencion_cuenta_solo_si_dura_y_domina() {
    let tasa = 16_000.0;
    let con = |sonido: Vec<f32>| {
        let mut d = DetectorTono::nuevo(tasa);
        sonido.chunks(1000).for_each(|b| d.procesar(b));
        d.tono().map(|t| t.0)
    };
    assert_eq!(con(same::tono(&[1050.0], 2.0, tasa, 0.4)), Some("1050"));
    assert_eq!(con(same::tono(&[853.0, 960.0], 2.0, tasa, 0.4)), Some("853+960"));
    assert_eq!(con(same::tono(&[1050.0], 0.6, tasa, 0.4)), None, "medio segundo no es un tono de atención");
    assert_eq!(con(same::tono(&[1000.0], 3.0, tasa, 0.4)), None, "1000 Hz no es 1050");
    assert_eq!(con(zumbido(5.0)), None);
    assert_eq!(con(same::generar(ENCABEZADO, tasa, 0.5)), None, "el AFSK del SAME no es el tono");
    assert_eq!(con(vec![0.0; 32_000]), None);
    // Un tono débil dentro de la voz no domina.
    let mezcla: Vec<f32> = zumbido(3.0).iter().zip(same::tono(&[1050.0], 3.0, tasa, 0.05)).map(|(a, b)| a + b).collect();
    assert_eq!(con(mezcla), None);
}

// --------------------------------------------------- configuración y base

const BANDAS_VIEJO: &str = r#"
[radio]
args = "driver=rtlsdr"

[[plan]]
nombre = "fm"
inicio_mhz = 88.0
fin_mhz = 108.0
paso_khz = 100
resolucion_khz = 12.5

[[turno]]
nombre = "aprs"
protocolo = "aprs"
formato = "aprs"
comando = "rtl_fm -f 144.39M - | multimon-ng -a AFSK1200 -"
segundos = 20
"#;

#[test]
fn un_bandas_toml_sin_la_seccion_alerta_funciona_con_valores_de_fabrica() {
    let cfg = Config::de_texto(BANDAS_VIEJO).unwrap();
    let a = &cfg.alerta;
    assert!(a.activo);
    assert_eq!((a.segundos, a.cada, a.umbral_db, a.max_mb, a.tope_s, a.hilos, a.cola_max), (20.0, 6, 6.0, 200.0, 300.0, 3, 4));
    assert_eq!((a.idioma.as_str(), a.canal_mhz), ("es", None));
    assert!(a.whisper.ends_with("whisper.cpp/build/bin/whisper-cli") && a.modelo.ends_with("ggml-small.bin"));
    assert!(a.multimon.contains("-a EAS"));
    assert!(a.toca(6) && a.toca(12) && !a.toca(1) && !a.toca(7));
    // El plan de los siete canales aparece solo, una vez, y cubre de 162.400 a 162.550.
    let plan: Vec<_> = cfg.planes.iter().filter(|p| p.nombre == "alerta").collect();
    assert_eq!(plan.len(), 1);
    assert!(CANALES_ALERTA_MHZ.iter().all(|m| *m > plan[0].inicio_mhz && *m < plan[0].fin_mhz));
    assert_eq!((plan[0].paso_khz, plan[0].modulacion.as_str(), plan[0].seguir), (25.0, "nfm", false));
    assert!(cfg.elegir(&[]).unwrap().iter().any(|p| p.nombre == "alerta"));

    // El del repo ya lo trae escrito: no se duplica.
    let repo = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    assert_eq!(repo.planes.iter().filter(|p| p.nombre == "alerta").count(), 1);
    // Apagado no agrega nada ni toca en ninguna vuelta.
    let apagado = Config::de_texto(&format!("{BANDAS_VIEJO}\n[alerta]\nactivo = false\n")).unwrap();
    assert!(apagado.planes.iter().all(|p| p.nombre != "alerta") && !apagado.alerta.toca(6));
    // Lo mal escrito se dice.
    for (mal, pista) in [("canal_mhz = 162.41", "siete canales"), ("cada = 0", "cada"), ("umbral_db = 0", "umbral_db"), ("clave_que_no_existe = 1", "unknown field")] {
        let error = format!("{:#}", Config::de_texto(&format!("{BANDAS_VIEJO}\n[alerta]\n{mal}\n")).unwrap_err());
        assert!(error.contains(pista), "{mal}: {error}");
    }
}

#[test]
fn una_base_de_antes_abre_gana_la_tabla_y_no_pierde_nada() {
    let dir = carpeta("base-vieja");
    let ruta = dir.join("vieja.db");
    {
        // Una base como las de antes de este cambio: sin la tabla boletines.
        let db = rusqlite::Connection::open(&ruta).unwrap();
        db.execute_batch(
            "CREATE TABLE contactos (id INTEGER PRIMARY KEY, plan TEXT NOT NULL, frecuencia_hz INTEGER NOT NULL, ancho_hz INTEGER NOT NULL, clase TEXT NOT NULL,
               primera_vez INTEGER NOT NULL, ultima_vez INTEGER NOT NULL, veces_visto INTEGER NOT NULL, potencia_max_db REAL NOT NULL, snr_max_db REAL NOT NULL, UNIQUE (plan, frecuencia_hz));
             INSERT INTO contactos VALUES (1, 'fm', 96100000, 200000, 'FM ancha', 100, 200, 7, -20.0, 40.0);",
        )
        .unwrap();
    }
    for _ in 0..2 {
        let mut reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
        assert_eq!(reg.total_contactos().unwrap(), 1);
        assert_eq!(reg.veces_visto("fm", 96_100_000).unwrap(), 7);
        let s = same::desglosar(ENCABEZADO);
        let b = Boletin { ts: 10, frecuencia_hz: 162.55e6, nivel_db: 18.0, segundos: 12.0, same_crudo: Some(ENCABEZADO.into()), same: s, tono: Some("1050".into()), tono_s: 8.0, estado: "pendiente".into(), ..Default::default() };
        let id = reg.boletin_nuevo(&b, Some((19.4, -99.1))).unwrap();
        reg.boletin_estado(id, "listo", Some("texto"), None, Some(3.5), Some("ggml-small.bin")).unwrap();
        let guardado = reg.boletines(1).unwrap().remove(0);
        assert_eq!((guardado.id, guardado.texto.as_deref(), guardado.boletin.estado.as_str()), (id, Some("texto"), "listo"));
        assert_eq!(guardado.boletin.same.unwrap().evento, "EQW");
    }
    assert_eq!(Registro::abrir(ruta.to_str().unwrap()).unwrap().total_boletines().unwrap(), 2);
}
