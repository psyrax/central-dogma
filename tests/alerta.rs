//! Escucha de los canales de alerta temprana, de punta a punta y sin radio: el «aire» es una
//! fuente sintética que transmite en FM un sonido fabricado aquí mismo (encabezado SAME, tono de
//! atención y un zumbido que hace de voz), y `whisper-cli` y `multimon-ng` son programas falsos.
//! Todos los indicativos, zonas y textos son inventados.

use dogma::alerta::{centro_hz, ruta_wav, DetectorTono, Medidor, Oyente, Resumen, TASA_VOZ};
use dogma::bandas::{Alerta, Config, CANALES_ALERTA_MHZ};
use dogma::fuente::{FuenteIq, Modulada, Sintetica};
use dogma::registro::{Boletin, Cierre, Registro};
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

/// `[alerta] cada_min`: la escucha va por tiempo y no por vueltas; la primera vuelta siempre toca.
#[test]
fn con_cada_min_la_escucha_va_por_tiempo() {
    use std::time::Duration;
    let mut a = dogma::bandas::Alerta { cada: 6, cada_min: Some(60.0), ..Default::default() };
    assert!(a.toca_ahora(1, None), "sin escucha previa toca en la primera vuelta");
    assert!(!a.toca_ahora(6, Some(Duration::from_secs(59 * 60))), "antes de la hora no toca aunque la vuelta sea múltiplo");
    assert!(a.toca_ahora(7, Some(Duration::from_secs(60 * 60))));
    assert_eq!(a.cada_texto(), "cada 60 min");
    a.cada_min = None;
    assert!(!a.toca_ahora(5, None) && a.toca_ahora(6, None), "sin cada_min mandan las vueltas, como antes");
    assert_eq!(a.cada_texto(), "cada 6 vueltas");
    a.activo = false;
    a.cada_min = Some(60.0);
    assert!(!a.toca_ahora(1, None), "apagada no toca");
}

// ------------------------------------- completo, sin cortes y limpio (ampliación)

/// Portadora que sigue al vencer el turno: la escucha se alarga hasta que calla.
#[test]
fn si_la_portadora_sigue_al_vencer_el_turno_la_escucha_se_alarga_hasta_que_calla() {
    let dir = carpeta("alarga");
    let reg = registro(&dir);
    let mut oyente = Oyente::nuevo(&config(&dir, "echo texto"), &dir, Some(reg.clone()), tablero());
    // Ocho segundos de emisión y un turno de tres.
    let mut aire = Modulada::nueva(TASA, 162.525e6, 20.0, zumbido(8.0), 16_000.0, 31);
    let r = escuchar(&mut oyente, &mut aire, 3.0);
    assert_eq!(r.boletines.len(), 1, "{:?}", r.boletines);
    let b = &r.boletines[0];
    assert!((b.segundos - 8.0).abs() < 0.3, "se grabó la emisión entera: {} s", b.segundos);
    assert_eq!((b.cierre, b.completo), ("fin-portadora", "no-aplica"));
    // Lo pedido, más lo que faltaba de emisión, más el segundo de margen para darla por terminada.
    assert!((r.segundos - 9.0).abs() < 0.4 && (r.alargada_s - 6.0).abs() < 0.4, "escucha {} s, alargada {} s", r.segundos, r.alargada_s);
    assert!(!b.linea().contains("cortado"), "{}", b.linea());
    let fila = reg.lock().unwrap().boletines(1).unwrap().remove(0);
    assert_eq!((fila.cierre.cierre.as_deref(), fila.cierre.completo.as_deref()), (Some("fin-portadora"), Some("no-aplica")));

    // Sin portadora al vencer no se alarga nada, y una que llega después del turno no se espera.
    let mut calla = Modulada::nueva(TASA, 162.525e6, 20.0, zumbido(1.5), 16_000.0, 32);
    let r = escuchar(&mut oyente, &mut calla, 3.0);
    assert_eq!(r.alargada_s, 0.0);
    assert!((r.segundos - 3.0).abs() < 0.11, "{}", r.segundos);
}

/// Una emisora continua no se queda con el receptor: se corta en `max_boletin_s` y se anota.
#[test]
fn una_emisora_continua_se_corta_en_el_tope_y_el_barrido_sigue() {
    let dir = carpeta("continua");
    let reg = registro(&dir);
    let cfg = Alerta { max_boletin_s: 6.0, ..config(&dir, "echo texto") };
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tablero());
    // Emite 30 s seguidos, y para colmo empieza un encabezado SAME justo antes del tope: en la
    // prórroga de un turno el tope es duro y ni eso lo estira.
    let mut sonido = zumbido(4.5);
    sonido.extend(same::generar(ENCABEZADO, 16_000.0, 0.5));
    sonido.extend(zumbido(20.0));
    let mut aire = Modulada::nueva(TASA, 162.525e6, 20.0, sonido, 16_000.0, 33);
    let r = escuchar(&mut oyente, &mut aire, 3.0);
    assert_eq!(r.boletines.len(), 1, "en la prórroga no se abre otro boletín: {:?}", r.boletines);
    let b = &r.boletines[0];
    assert_eq!(b.cierre, "tope");
    assert!((b.segundos - 6.0).abs() < 0.2 && (r.segundos - 6.0).abs() < 0.2, "boletín {} s, escucha {} s", b.segundos, r.segundos);
    assert!(b.linea().contains("cortado en el tope"), "{}", b.linea());
    assert_eq!(reg.lock().unwrap().boletines(1).unwrap()[0].cierre.cierre.as_deref(), Some("tope"));

    // En escucha continua (sin límite) una portadora que se va a media escucha, al pedir parar,
    // queda como interrumpida.
    let parar = AtomicBool::new(false);
    let mut aire = Modulada::nueva(TASA, 162.525e6, 20.0, zumbido(10.0), 16_000.0, 34);
    let r = oyente.escuchar(&mut aire, None, true, &parar, &|| None, &mut |l| {
        if l.segundos >= 3.0 {
            parar.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    let r = r.unwrap();
    assert_eq!((r.boletines.len(), r.boletines[0].cierre), (1, "interrumpido"));
    assert!(r.boletines[0].linea().contains("interrumpida"));
}

/// `completo`: solo `si` cuando se oyeron el ZCZC y, después, el NNNN dentro del mismo boletín.
#[test]
fn completo_dice_si_se_oyeron_el_inicio_y_el_final_del_mensaje() {
    use dogma::alerta::Mensaje;
    use same::Trama::{Encabezado, Fin};
    let con = |tramas: &[same::Trama]| {
        let mut m = Mensaje::default();
        tramas.iter().for_each(|t| m.anotar(t));
        m
    };
    let e = || Encabezado(ENCABEZADO.into());
    assert_eq!(Mensaje::completo(&[con(&[e(), e(), e(), Fin, Fin, Fin])]), "si");
    assert_eq!(Mensaje::completo(&[con(&[e(), e()])]), "sin-final");
    assert_eq!(Mensaje::completo(&[con(&[Fin, Fin])]), "sin-inicio");
    assert_eq!(Mensaje::completo(&[con(&[])]), "no-aplica");
    // El cierre de un mensaje anterior seguido del inicio de otro no hace un mensaje completo.
    assert_eq!(Mensaje::completo(&[con(&[Fin, e(), e()])]), "sin-final");
    assert_eq!(Mensaje::completo(&[con(&[Fin, e(), Fin])]), "si");
    // Un mensaje entero y el principio de otro: uno se oyó completo.
    assert_eq!(Mensaje::completo(&[con(&[e(), Fin, e()])]), "si");
    // Cada decodificador lleva su cuenta: una lectura atrasada de multimon no desordena la del
    // propio, y basta con que uno haya oído las dos puntas en orden.
    assert_eq!(Mensaje::completo(&[con(&[e(), Fin]), con(&[e()])]), "si");
    assert_eq!(Mensaje::completo(&[con(&[e()]), con(&[Fin])]), "sin-final", "inicio de uno y final de otro no prueban el orden");
    assert_eq!(Mensaje::completo(&[con(&[]), con(&[Fin])]), "sin-inicio");

    // De punta a punta, los tres casos que no cubre la prueba del mensaje completo.
    let dir = carpeta("completo-casos");
    let reg = registro(&dir);
    let mut oyente = Oyente::nuevo(&config(&dir, "echo texto"), &dir, Some(reg.clone()), tablero());
    let tasa = 16_000.0;
    let silencio = || vec![0.0f32; 4000];
    let mut sin_final = silencio();
    sin_final.extend(same::generar(ENCABEZADO, tasa, 0.5));
    sin_final.extend(zumbido(2.0));
    let mut sin_inicio = zumbido(2.0);
    sin_inicio.extend(silencio());
    sin_inicio.extend(same::generar("NNNN", tasa, 0.5));
    for (semilla, (sonido, esperado)) in [(sin_final, "sin-final"), (sin_inicio, "sin-inicio"), (zumbido(3.0), "no-aplica")].into_iter().enumerate() {
        let dura = sonido.len() as f64 / tasa;
        let mut aire = Modulada::nueva(TASA, 162.450e6, 20.0, sonido, tasa, 50 + semilla as u64);
        let r = escuchar(&mut oyente, &mut aire, dura + 2.0);
        assert_eq!(r.boletines.len(), 1);
        assert_eq!(r.boletines[0].completo, esperado);
        assert_eq!(reg.lock().unwrap().boletines(1).unwrap()[0].cierre.completo.as_deref(), Some(esperado));
        assert_eq!(r.boletines[0].linea().contains("SIN FINAL"), esperado == "sin-final", "{}", r.boletines[0].linea());
        std::thread::sleep(Duration::from_millis(1100)); // el nombre del archivo lleva el segundo
    }
}

// ---- señal de prueba para medir el ruido: «sílabas» de cinco tonos con pausas entre ellas

/// Ventana de las mediciones (128 ms): los tonos caen justo en una banda de su transformada.
const N_MEDIR: usize = 2048;
const BANDAS_TONO: [usize; 5] = [58, 102, 160, 243, 333]; // 453, 797, 1250, 1898 y 2602 Hz
const PERIODO_S: f64 = 0.7;
const SILABA_S: f64 = 0.4;

/// Cinco tonos de la banda de voz que suenan 0.4 s y callan 0.3 s, con el preénfasis que pone
/// un transmisor de FM angosta.
fn habla(segundos: f64) -> Vec<f32> {
    let tasa = TASA_VOZ as f64;
    let mut s: Vec<f32> = (0..(segundos * tasa) as usize)
        .map(|i| {
            let t = i as f64 / tasa;
            let en = t % PERIODO_S;
            // Rampas de 10 ms para que la sílaba no entre ni salga con un chasquido.
            let envolvente = (en / 0.01).min(1.0).min(((SILABA_S - en) / 0.01).clamp(0.0, 1.0));
            (0.09 * envolvente * BANDAS_TONO.iter().map(|b| (std::f64::consts::TAU * (*b as f64 * tasa / N_MEDIR as f64) * t).sin()).sum::<f64>()) as f32
        })
        .collect();
    dogma::voz::preenfasis(&mut s, 530.0, tasa);
    s
}

/// Lo que se mide de un audio de `habla`, en dB: señal contra ruido dentro de la banda de voz
/// (300–3400 Hz) y contra todo el ruido que se oye (0–8 kHz), ambas durante las sílabas; y señal
/// de las sílabas contra lo que suena en las pausas.
#[derive(Debug, Clone, Copy)]
struct Ruido {
    snr_voz: f64,
    snr_todo: f64,
    pausas: f64,
}

fn medir_ruido(pcm: &[f32]) -> Ruido {
    use rustfft::{num_complex::Complex32 as C, FftPlanner};
    let tasa = TASA_VOZ as f64;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N_MEDIR);
    let potencias = |centro_s: f64| -> Option<Vec<f64>> {
        let i = (centro_s * tasa) as usize - N_MEDIR / 2;
        let mut buf: Vec<C> = pcm.get(i..i + N_MEDIR)?.iter().enumerate().map(|(k, v)| C::new(v * (0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / N_MEDIR as f32).cos()), 0.0)).collect();
        fft.process(&mut buf);
        Some(buf[..N_MEDIR / 2].iter().map(|b| b.norm_sqr() as f64).collect())
    };
    let es_tono = |k: usize| BANDAS_TONO.iter().any(|b| k.abs_diff(*b) <= 3);
    let en_voz = |k: usize| (300.0..=3400.0).contains(&(k as f64 * tasa / N_MEDIR as f64));
    let (mut senal, mut ruido_voz, mut ruido_todo, mut pausa, mut n) = (0.0, 0.0, 0.0, 0.0, 0);
    // Se saltan las dos primeras sílabas: los filtros y la compuerta todavía se están asentando.
    for p in 2.. {
        let inicio = p as f64 * PERIODO_S;
        let (Some(silaba), Some(hueco)) = (potencias(inicio + SILABA_S / 2.0), potencias(inicio + SILABA_S + (PERIODO_S - SILABA_S) / 2.0)) else { break };
        let (bandas_voz, bandas_todo) = ((0..silaba.len()).filter(|k| en_voz(*k)).count() as f64, silaba.len() as f64);
        let sin_tono = |filtro: &dyn Fn(usize) -> bool| -> (f64, f64) {
            let v: Vec<f64> = (0..silaba.len()).filter(|k| filtro(*k) && !es_tono(*k)).map(|k| silaba[k]).collect();
            (v.iter().sum::<f64>(), v.len() as f64)
        };
        // El ruido que cae debajo de los tonos no se puede separar: se estima con el de sus vecinas.
        let (rv, nv) = sin_tono(&en_voz);
        let (rt, nt) = sin_tono(&|_| true);
        ruido_voz += rv * bandas_voz / nv;
        ruido_todo += rt * bandas_todo / nt;
        senal += (0..silaba.len()).filter(|k| es_tono(*k)).map(|k| silaba[k]).sum::<f64>();
        pausa += hueco.iter().sum::<f64>();
        n += 1;
    }
    assert!(n >= 5, "audio demasiado corto para medir: {n} sílabas");
    let db = |a: f64, b: f64| 10.0 * (a / b.max(1e-30)).log10();
    Ruido { snr_voz: db(senal, ruido_voz), snr_todo: db(senal, ruido_todo), pausas: db(senal, pausa) }
}

fn muestras_de(wav: &Path) -> Vec<f32> {
    std::fs::read(wav).unwrap()[44..].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0).collect()
}

/// Escucha la misma emisión ruidosa (misma semilla) y devuelve lo medido en el WAV guardado y
/// el nivel que marcó el canal, en dB sobre el piso.
fn medir_emision(nombre: &str, db: f64, limpiar: bool, ajuste: &dyn Fn(Alerta) -> Alerta) -> (Ruido, f32) {
    let dir = carpeta(nombre);
    let cfg = ajuste(Alerta { limpiar, ..config(&dir, "echo texto") });
    let mut oyente = Oyente::nuevo(&cfg, &dir, Some(registro(&dir)), tablero());
    let mut aire = Modulada::nueva(TASA, 162.525e6, db, habla(14.0), 16_000.0, 77);
    let r = escuchar(&mut oyente, &mut aire, 15.5);
    assert_eq!(r.boletines.len(), 1, "{:?}", r.boletines);
    assert_eq!(r.boletines[0].limpio, limpiar);
    let wav = ruta_wav(&dir, r.boletines[0].wav.as_ref().unwrap()).unwrap();
    (medir_ruido(&muestras_de(&wav)), r.boletines[0].nivel_db)
}

/// Potencia de portadora (parámetro de `Modulada`) con la que el canal marca unos +10 dB y
/// unos +20 dB sobre el piso con la tasa de estas pruebas.
const DB_MODESTA: f64 = -6.5;
const DB_BUENA: f64 = 3.5;

/// Con una señal modesta (+10 dB sobre el piso, como la que se midió en 162.525 MHz) el WAV
/// limpio tiene bastante menos ruido que el crudo, dentro de la voz y sobre todo fuera de ella,
/// y la voz no sale dañada.
#[test]
fn el_audio_limpio_tiene_menos_ruido_que_el_crudo_con_una_senal_modesta() {
    let igual = |a: Alerta| a;
    let (crudo, nivel) = medir_emision("ruido-crudo", DB_MODESTA, false, &igual);
    let (limpio, _) = medir_emision("ruido-limpio", DB_MODESTA, true, &igual);
    assert!((8.0..13.0).contains(&nivel), "la prueba debe ser con unos +10 dB sobre el piso: {nivel}");
    assert!(limpio.snr_todo > crudo.snr_todo + 10.0, "todo lo que se oye: crudo {crudo:?}, limpio {limpio:?}");
    assert!(limpio.snr_voz > crudo.snr_voz + 6.0, "dentro de la banda de voz: crudo {crudo:?}, limpio {limpio:?}");
    assert!(limpio.pausas > crudo.pausas + 12.0, "entre palabras: crudo {crudo:?}, limpio {limpio:?}");
    // Las etapas se apagan por separado: sin la reducción de ruido quedan el deénfasis y el
    // paso de banda, que ya quitan buena parte; la reducción es la que limpia las pausas.
    let (sin_reduccion, _) = medir_emision("ruido-sin-reduccion", DB_MODESTA, true, &|a| Alerta { reduccion_db: 0.0, ..a });
    assert!(sin_reduccion.snr_todo > crudo.snr_todo + 5.0 && sin_reduccion.pausas < limpio.pausas - 5.0, "sin reducción {sin_reduccion:?}, limpio {limpio:?}");
}

/// La regla que no se rompe: con la limpieza encendida el SAME y el tono se leen igual (salen
/// del sonido sin filtrar), y whisper recibe el WAV limpio, que es el que queda guardado.
#[test]
fn con_la_limpieza_el_same_se_lee_igual_y_whisper_recibe_el_audio_limpio() {
    let mut resultados = Vec::new();
    for limpiar in [false, true] {
        let dir = carpeta(if limpiar { "regla-limpio" } else { "regla-crudo" });
        let reg = registro(&dir);
        // El whisper falso se queda con una copia del archivo que le pasaron (va tras `-f`).
        let recibido = dir.join("recibido.wav");
        let cfg = Alerta { limpiar, ..config(&dir, &format!("for a; do f=$a; done\ncp \"$f\" {}\necho texto", recibido.display())) };
        let mut oyente = Oyente::nuevo(&cfg, &dir, Some(reg.clone()), tablero());
        let sonido = mensaje();
        let dura = sonido.len() as f64 / TASA_VOZ as f64;
        // Señal modesta: es donde los filtros trabajan de verdad.
        let mut aire = Modulada::nueva(TASA, 162.525e6, DB_MODESTA + 3.0, sonido, TASA_VOZ as f64, 91);
        let r = escuchar(&mut oyente, &mut aire, dura + 3.0);
        assert_eq!(r.boletines.len(), 1, "{:?}", r.boletines);
        let b = r.boletines[0].clone();
        esperar_cola(&oyente);
        let guardado = std::fs::read(ruta_wav(&dir, b.wav.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(std::fs::read(&recibido).unwrap(), guardado, "whisper transcribe el mismo archivo que queda guardado");
        let fila = reg.lock().unwrap().boletines(1).unwrap().remove(0);
        assert_eq!(fila.cierre.limpio, Some(limpiar));
        resultados.push((b, guardado));
    }
    let ((crudo, wav_crudo), (limpio, wav_limpio)) = (&resultados[0], &resultados[1]);
    assert_eq!(crudo.same.as_ref().unwrap().crudo, ENCABEZADO);
    assert_eq!((&limpio.same, limpio.fin_same, &limpio.tono, limpio.completo), (&crudo.same, crudo.fin_same, &crudo.tono, "si"));
    assert_eq!((limpio.segundos, wav_limpio.len()), (crudo.segundos, wav_crudo.len()), "limpiar no cambia la duración");
    assert_ne!(wav_limpio, wav_crudo, "el audio guardado sí cambia");
    assert!(limpio.limpio && !crudo.limpio);
}

/// Las piezas de `voz.rs`, una por una.
#[test]
fn los_filtros_de_voz_hacen_lo_que_dicen() {
    use dogma::voz;
    let tasa = 16_000.0;
    let tono = |hz: f64, amplitud: f32| same::tono(&[hz], 4.0, tasa, amplitud);
    // Potencia de la segunda mitad (ya asentado el filtro), en dB respecto a la de entrada.
    let db = |salida: &[f32], entrada: &[f32]| {
        let p = |x: &[f32]| x[x.len() / 2..].iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
        10.0 * (p(salida) / p(entrada)).log10()
    };
    // Paso de banda: la voz pasa, el zumbido de la red y el soplido agudo no.
    let banda = |hz: f64| {
        let entrada = tono(hz, 0.5);
        let mut salida = entrada.clone();
        voz::pasabanda(&mut salida, 300.0, 3400.0, tasa);
        db(&salida, &entrada)
    };
    assert!(banda(1000.0).abs() < 0.2 && banda(500.0).abs() < 1.0 && banda(2500.0).abs() < 1.0, "{} {} {}", banda(1000.0), banda(500.0), banda(2500.0));
    assert!((banda(300.0) + 3.0).abs() < 0.5 && (banda(3400.0) + 3.0).abs() < 0.5, "las orillas quedan a −3 dB: {} {}", banda(300.0), banda(3400.0));
    assert!(banda(60.0) < -50.0 && banda(120.0) < -30.0 && banda(6000.0) < -20.0, "{} {} {}", banda(60.0), banda(120.0), banda(6000.0));
    // Deénfasis: 0 dB en 1 kHz, −6 dB por octava hacia arriba; el preénfasis lo deshace.
    let enfasis = |hz: f64| {
        let entrada = tono(hz, 0.3);
        let mut salida = entrada.clone();
        voz::deenfasis(&mut salida, 530.0, tasa);
        let caida = db(&salida, &entrada);
        voz::preenfasis(&mut salida, 530.0, tasa);
        assert!(db(&salida, &entrada).abs() < 0.05, "{hz} Hz no volvió a su nivel");
        caida
    };
    assert!(enfasis(1000.0).abs() < 0.3, "{}", enfasis(1000.0));
    assert!((enfasis(2000.0) + 5.6).abs() < 0.6 && (enfasis(500.0) - 4.6).abs() < 0.6, "{} {}", enfasis(2000.0), enfasis(500.0));
    let mut intacto = tono(1000.0, 0.3);
    voz::deenfasis(&mut intacto, 0.0, tasa);
    assert_eq!(intacto, tono(1000.0, 0.3), "con 0 no hay deénfasis");

    // Reducción de ruido: el puro ruido baja lo que se pidió (ni más: no se borra) y un tono
    // fuerte encima del ruido sale igual.
    let mut semilla = 12345u64;
    let mut ruido = || {
        // Suma de doce uniformes: casi gaussiano, sin depender de nadie.
        (0..12).map(|_| {
            semilla = semilla.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (semilla >> 40) as f32 / (1u64 << 24) as f32
        }).sum::<f32>() - 6.0
    };
    let soplido: Vec<f32> = (0..(8.0 * tasa) as usize).map(|_| 0.02 * ruido()).collect();
    let bajado = db(&voz::reducir_ruido(&soplido, 10.0), &soplido);
    assert!((-10.5..-8.5).contains(&bajado), "el ruido solo debe bajar unos 10 dB: {bajado}");
    assert_eq!(voz::reducir_ruido(&soplido, 0.0), soplido, "con 0 no se reduce nada");
    assert_eq!(voz::reducir_ruido(&soplido[..8000], 10.0), soplido[..8000], "medio segundo no alcanza para estimar el ruido: se deja igual");
    // Un tono que aparece a ratos (como una voz) sobre ese ruido conserva su nivel.
    let con_tono: Vec<f32> = soplido.iter().enumerate().map(|(i, r)| r + if (i / 8000) % 2 == 1 { 0.3 * (std::f32::consts::TAU * 1000.0 * i as f32 / tasa as f32).sin() } else { 0.0 }).collect();
    let salida = voz::reducir_ruido(&con_tono, 10.0);
    let nivel = |x: &[f32]| dogma::dsp::goertzel(&x[9000..15000], 1000.0, tasa);
    assert!((10.0 * (nivel(&salida) / nivel(&con_tono)).log10()).abs() < 0.3, "el tono cambió de nivel");
    let hueco = |x: &[f32]| x[17000..23000].iter().map(|v| v * v).sum::<f32>();
    assert!(10.0 * (hueco(&salida) / hueco(&con_tono)).log10() < -8.0, "entre tono y tono el ruido baja");

    // Volumen: una voz baja sube hasta el pico pedido; el tope de ganancia manda; nada se sale de escala.
    let mut baja = tono(800.0, 0.05);
    let subio = voz::normalizar(&mut baja, -3.0, 24.0);
    let pico = baja.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((subio - 23.0).abs() < 0.3 && (pico - 0.708).abs() < 0.02, "subió {subio} dB, pico {pico}");
    let mut casi_muda = tono(800.0, 0.001);
    assert!((voz::normalizar(&mut casi_muda, -3.0, 24.0) - 24.0).abs() < 0.01, "no se sube más que el tope");
    // Un chasquido suelto no decide el volumen, y se recorta en vez de desbordar.
    let mut con_chasquido = tono(800.0, 0.05);
    con_chasquido[5000] = 0.9;
    voz::normalizar(&mut con_chasquido, -3.0, 24.0);
    assert!(con_chasquido[5000] == 1.0 && con_chasquido.iter().all(|v| v.abs() <= 1.0));
    let mut vacio: Vec<f32> = Vec::new();
    assert_eq!(voz::normalizar(&mut vacio, -3.0, 24.0), 0.0);
    assert!(voz::limpiar(&[], tasa, &Alerta::default()).is_empty());
}

#[test]
fn las_claves_de_limpieza_tienen_valor_de_fabrica_y_se_validan() {
    let a = Config::de_texto(BANDAS_VIEJO).unwrap().alerta;
    assert!(a.limpiar);
    assert_eq!((a.deenfasis_us, a.voz_min_hz, a.voz_max_hz, a.reduccion_db, a.pico_dbfs, a.ganancia_max_db), (530.0, 300.0, 3400.0, 10.0, -3.0, 24.0));
    assert_eq!(a.max_boletin_s, 120.0);
    // El del repo dice lo mismo que la fábrica, para que la documentación no se aparte del código.
    let repo = Config::de_texto(include_str!("../bandas.toml")).unwrap().alerta;
    assert_eq!((repo.limpiar, repo.deenfasis_us, repo.voz_min_hz, repo.voz_max_hz, repo.reduccion_db, repo.pico_dbfs, repo.ganancia_max_db), (true, 530.0, 300.0, 3400.0, 10.0, -3.0, 24.0));
    let apagada = Config::de_texto(&format!("{BANDAS_VIEJO}\n[alerta]\nlimpiar = false\nreduccion_db = 0\ndeenfasis_us = 0\n")).unwrap().alerta;
    assert!(!apagada.limpiar && apagada.reduccion_db == 0.0 && apagada.deenfasis_us == 0.0);
    for (mal, pista) in [("voz_min_hz = 3000\nvoz_max_hz = 3200", "voz_max_hz"), ("deenfasis_us = -1", "deenfasis_us"), ("reduccion_db = 40", "reduccion_db"), ("pico_dbfs = 3", "pico_dbfs"), ("ganancia_max_db = -1", "ganancia_max_db")] {
        let error = format!("{:#}", Config::de_texto(&format!("{BANDAS_VIEJO}\n[alerta]\n{mal}\n")).unwrap_err());
        assert!(error.contains(pista), "{mal}: {error}");
    }
}

/// La base real ya tiene boletines de antes de estas columnas: abre, los conserva y las gana.
#[test]
fn una_base_con_boletines_de_antes_gana_las_columnas_nuevas_sin_perder_nada() {
    let dir = carpeta("base-boletines");
    let ruta = dir.join("vieja.db");
    {
        // La tabla tal como era antes de `completo`, `cierre` y `limpio`, con un boletín.
        let db = rusqlite::Connection::open(&ruta).unwrap();
        db.execute_batch(
            "CREATE TABLE boletines (id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, frecuencia_hz INTEGER NOT NULL, nivel_db REAL NOT NULL, segundos REAL NOT NULL,
               same TEXT, origen TEXT, evento TEXT, zonas TEXT, vigencia_min INTEGER, emision TEXT, emisora TEXT, fin_same INTEGER NOT NULL DEFAULT 0, decodificador TEXT,
               tono TEXT, tono_s REAL, wav TEXT, bytes INTEGER NOT NULL DEFAULT 0, estado TEXT NOT NULL, texto TEXT, nota TEXT, transcrito_s REAL, modelo TEXT, lat REAL, lon REAL);
             INSERT INTO boletines (ts, frecuencia_hz, nivel_db, segundos, wav, bytes, estado, texto) VALUES (100, 162525000, 10.5, 20.0, 'alerta/2026-11-30/viejo.wav', 640020, 'listo', 'texto de antes');",
        )
        .unwrap();
    }
    for vez in 0..2 {
        let mut reg = Registro::abrir(ruta.to_str().unwrap()).unwrap();
        let filas = reg.boletines(10).unwrap();
        let viejo = filas.last().unwrap();
        assert_eq!((viejo.texto.as_deref(), viejo.boletin.bytes, viejo.boletin.segundos), (Some("texto de antes"), 640_020, 20.0));
        assert_eq!(viejo.cierre, Cierre::default(), "de lo viejo no se inventa nada");
        assert_eq!(filas.len(), 1 + vez);
        if vez == 0 {
            let nuevo = Boletin { ts: 200, frecuencia_hz: 162.525e6, estado: "pendiente".into(), ..Default::default() };
            let acabo = Cierre { completo: Some("sin-final".into()), cierre: Some("tope".into()), limpio: Some(true) };
            reg.boletin_cerrado(&nuevo, &acabo, None).unwrap();
            assert_eq!(reg.boletines(1).unwrap().remove(0).cierre, acabo);
        }
    }
}

/// No es una prueba: es la medición que se cita en el SPEC. Imprime la relación señal/ruido del
/// audio crudo y del limpio con +10 y +20 dB de portadora, y lo que cuesta de procesador.
///   cargo test --release --test alerta medicion -- --ignored --nocapture
#[test]
#[ignore = "medición: tarda y solo imprime"]
fn medicion_del_ruido_y_del_costo() {
    let igual = |a: Alerta| a;
    println!("portadora   audio     S/R en voz (300–3400 Hz)   S/R con todo el ruido (0–8 kHz)   sílabas contra pausas");
    for (nombre, db) in [("modesta", DB_MODESTA), ("buena", DB_BUENA)] {
        for limpiar in [false, true] {
            let (r, nivel) = medir_emision(&format!("medicion-{nombre}-{limpiar}"), db, limpiar, &igual);
            println!("{nivel:>+6.1} dB   {:<7}   {:>10.1} dB              {:>10.1} dB                      {:>10.1} dB", if limpiar { "limpio" } else { "crudo" }, r.snr_voz, r.snr_todo, r.pausas);
        }
    }
    for (nombre, ajuste) in [("solo deénfasis y banda", Alerta { reduccion_db: 0.0, ..Alerta::default() }), ("sin deénfasis", Alerta { deenfasis_us: 0.0, ..Alerta::default() })] {
        let (r, nivel) = medir_emision("medicion-etapas", DB_MODESTA, true, &|a| Alerta { whisper: a.whisper, modelo: a.modelo, multimon: a.multimon, ..ajuste.clone() });
        println!("{nivel:>+6.1} dB   {nombre}: voz {:.1} dB, todo {:.1} dB, pausas {:.1} dB", r.snr_voz, r.snr_todo, r.pausas);
    }

    // Con DOGMA_VOZ=<voz.wav> (16 bits, mono) y DOGMA_SALIDA=<carpeta>: esa voz «transmitida» con
    // señal modesta y con señal buena, y el audio que queda guardado sin limpiar y limpio, para
    // oírlos y compararlos. Nada de esto sale al aire ni se versiona.
    if let (Ok(voz), Ok(salida)) = (std::env::var("DOGMA_VOZ"), std::env::var("DOGMA_SALIDA")) {
        let (tasa, pcm) = dogma::audio::leer_wav_mono(Path::new(&voz)).unwrap();
        let mut sonido: Vec<f32> = pcm.iter().map(|v| *v as f32 / 32768.0).collect();
        dogma::voz::preenfasis(&mut sonido, 530.0, tasa as f64);
        // Como el limitador de un transmisor: los picos, ya con preénfasis, al 80 % de la desviación.
        let pico = sonido.iter().fold(1e-9f32, |m, v| m.max(v.abs()));
        sonido.iter_mut().for_each(|v| *v *= 0.8 / pico);
        let dura = sonido.len() as f64 / tasa as f64;
        std::fs::create_dir_all(&salida).unwrap();
        for (nombre, db) in [("modesta", DB_MODESTA), ("buena", DB_BUENA)] {
            for limpiar in [false, true] {
                let dir = carpeta("medicion-voz");
                let mut oyente = Oyente::nuevo(&Alerta { limpiar, ..config(&dir, "echo texto") }, &dir, Some(registro(&dir)), tablero());
                let mut aire = Modulada::nueva(TASA, 162.525e6, db, sonido.clone(), tasa as f64, 80);
                let r = escuchar(&mut oyente, &mut aire, dura + 1.5);
                let destino = Path::new(&salida).join(format!("{nombre}-{}.wav", if limpiar { "limpio" } else { "crudo" }));
                std::fs::copy(ruta_wav(&dir, r.boletines[0].wav.as_ref().unwrap()).unwrap(), &destino).unwrap();
                println!("voz con señal {nombre} ({:+.1} dB): {}", r.boletines[0].nivel_db, destino.display());
            }
        }
    }

    // Costo de la limpieza: un minuto de audio ruidoso.
    let dir = carpeta("medicion-costo");
    let mut oyente = Oyente::nuevo(&Alerta { limpiar: false, ..config(&dir, "echo texto") }, &dir, Some(registro(&dir)), tablero());
    let mut aire = Modulada::nueva(TASA, 162.525e6, DB_MODESTA, habla(20.0), 16_000.0, 78);
    let r = escuchar(&mut oyente, &mut aire, 21.5);
    let crudo: Vec<i16> = muestras_de(&ruta_wav(&dir, r.boletines[0].wav.as_ref().unwrap()).unwrap()).iter().map(|v| (v * 32768.0) as i16).collect();
    let minuto: Vec<i16> = crudo.iter().cycle().take(60 * 16_000).copied().collect();
    let t0 = Instant::now();
    let veces = 5;
    for _ in 0..veces {
        std::hint::black_box(dogma::voz::limpiar(&minuto, 16_000.0, &Alerta::default()));
    }
    println!("limpieza (voz.rs): {:.3} s de procesador por minuto de audio", t0.elapsed().as_secs_f64() / veces as f64);

    // Costo de la escucha completa (medir los siete canales, demodular, SAME, tono) con la tasa
    // real del receptor, sobre IQ ya fabricado para no contar lo que cuesta fabricarlo.
    struct Grabada {
        tasa: f64,
        iq: Vec<Complex32>,
        pos: usize,
    }
    impl FuenteIq for Grabada {
        fn nombre(&self) -> String {
            "IQ en memoria".into()
        }
        fn tasa(&self) -> f64 {
            self.tasa
        }
        fn sintonizar(&mut self, _: f64) -> anyhow::Result<()> {
            Ok(())
        }
        fn leer(&mut self, buf: &mut [Complex32]) -> anyhow::Result<()> {
            for m in buf.iter_mut() {
                *m = self.iq[self.pos % self.iq.len()];
                self.pos += 1;
            }
            Ok(())
        }
    }
    let tasa = Config::de_texto(include_str!("../bandas.toml")).unwrap().radio.tasa_hz;
    let segundos = 10.0;
    let mut origen = Modulada::nueva(tasa, 162.525e6, DB_MODESTA, habla(segundos + 1.0), 16_000.0, 79);
    origen.sintonizar(centro_hz()).unwrap();
    let mut iq = vec![Complex32::default(); (tasa * segundos) as usize];
    origen.leer(&mut iq).unwrap();
    for limpiar in [false, true, false, true] {
        let dir = carpeta("medicion-escucha");
        let mut oyente = Oyente::nuevo(&Alerta { limpiar, ..config(&dir, "echo texto") }, &dir, Some(registro(&dir)), tablero());
        let mut fuente = Grabada { tasa, iq: iq.clone(), pos: 0 };
        // La emisión no calla nunca: se para a mano para no esperar al tope de dos minutos.
        let parar = AtomicBool::new(false);
        let t0 = Instant::now();
        let r = oyente.escuchar(&mut fuente, Some(segundos - 0.5), false, &parar, &|| None, &mut |l| {
            if l.segundos >= segundos - 0.6 {
                parar.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let r = r.unwrap();
        println!(
            "escucha completa a {:.0} kHz, limpiar = {limpiar}: {:.2} s de procesador por minuto de señal ({} boletín de {:.1} s)",
            tasa / 1e3,
            t0.elapsed().as_secs_f64() * 60.0 / r.segundos,
            r.boletines.len(),
            r.boletines.first().map_or(0.0, |b| b.segundos)
        );
    }
}

// ------------------------------------- escucha a pedido (ampliación 2026-12-01)

/// `alerta ahora` en el tablero: una a la vez, «ya va» si ya hay una pedida o en curso, y al
/// terminar queda cómo acabó. Con la alerta apagada en bandas.toml se niega diciendo dónde.
#[test]
fn la_alerta_pedida_va_de_una_en_una_y_dice_ya_va() {
    let t = tablero();
    assert!(!t.alerta_pedida());
    t.alerta_pedir(1000).unwrap();
    assert!(t.alerta_pedida());
    let e = t.alerta_pedir(1001).unwrap_err();
    assert!(e.starts_with("ya va"), "{e}");
    t.alerta_pedida_terminar(dogma::tablero::PedidaHecha { inicio_ts: Some(1010), fin_ts: 1070, segundos: 60.0, boletines: 1, ..Default::default() });
    assert!(!t.alerta_pedida());
    let ultima = t.leer(|e| e.alerta.ultima_pedida.clone()).unwrap();
    assert_eq!((ultima.pedida_ts, ultima.fin_ts, ultima.boletines), (1000, 1070, 1));
    // Con los canales escuchándose ahora mismo (el turno normal o `--alerta`) tampoco se encola.
    t.alerta_escucha(true, false, 1100);
    assert!(t.alerta_pedir(1101).unwrap_err().starts_with("ya va"));
    t.alerta_escucha(false, false, 1102);
    t.alerta_pedir(1103).unwrap();

    // Por el control: «ya_va» es ok (no es un error de quien pide) y `estado` lo trae.
    let cat = dogma::catalogo::Catalogo::de_texto("").unwrap();
    let r = dogma::control::atender(&t, &cat, "alerta ahora");
    assert_eq!((r["ok"].clone(), r["ya_va"].clone(), r["pedida"].clone()), (serde_json::json!(true), serde_json::json!(true), serde_json::json!(true)), "{r}");
    let estado = dogma::control::atender(&t, &cat, "estado");
    assert_eq!(estado["alerta"]["pedida"], true);
    assert_eq!(estado["alerta"]["ultima_pedida"]["boletines"], 1);
    assert_eq!(dogma::control::atender(&t, &cat, "alerta")["alerta"]["pedida"], true);
    assert_eq!(dogma::control::atender(&t, &cat, "alerta luego")["ok"], false);

    let mut cfg = Config::de_texto(include_str!("../bandas.toml")).unwrap();
    cfg.alerta.activo = false;
    let apagada = Tablero::nuevo(&cfg);
    let r = dogma::control::atender(&apagada, &cat, "alerta ahora");
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("[alerta] activo = false"), "{r}");
}

/// Un `dogma --sintetico` con una emisora en 162.400 MHz que solo barre `433`, sin pantalla, con
/// turnos de alerta de 2 s cada `cada_min` y sin whisper ni multimon (nada pesado corre).
struct Dogma(std::process::Child);

impl Drop for Dogma {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn abrir_dogma(dir: &Path, cada_min: f64, extra: &[&str]) -> Dogma {
    let base = include_str!("../bandas.toml");
    let corte = base.find("[[sonda]]").unwrap_or(base.len());
    let mut texto = base[..corte].to_string();
    for (viejo, nuevo) in [
        ("cada_min = 1440 ", format!("cada_min = {cada_min} ")),
        ("segundos = 60          # lo que dura cada escucha", "segundos = 2           # lo que dura cada escucha".to_string()),
        ("whisper = \"~/opt/whisper.cpp/build/bin/whisper-cli\"", "whisper = \"/no/hay/whisper-cli\"".to_string()),
        ("multimon = \"multimon-ng -q -t raw -a EAS -\"", "multimon = \"\"".to_string()),
        // La emisora sintética no calla: sin esto cada escucha se alargaría hasta 120 s.
        ("max_boletin_s = 120 ", "max_boletin_s = 5 ".to_string()),
    ] {
        assert!(texto.contains(viejo), "bandas.toml cambió: no encuentro «{viejo}»");
        texto = texto.replace(viejo, &nuevo);
    }
    std::fs::write(dir.join("bandas.toml"), texto).unwrap();
    let hijo = std::process::Command::new(env!("CARGO_BIN_EXE_dogma"))
        .args(["--sintetico", "162.4:30:3000", "--sin-pantalla", "--sin-sondas", "--plan", "433", "--vueltas", "0"])
        .args(extra)
        .arg("--base")
        .arg(dir.join("d.db"))
        .arg("--bandas")
        .arg(dir.join("bandas.toml"))
        .arg("--ajustes")
        .arg(dir.join("ajustes.toml"))
        .arg("--memorias")
        .arg(dir.join("memorias.toml"))
        .env("DOGMA_SOCKET", dir.join("d.sock"))
        .env("DOGMA_ESCUCHAS", dir.join("escucha"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let d = Dogma(hijo);
    let t0 = Instant::now();
    while dogma::control::pedir(&dir.join("d.sock"), "estado").is_err() {
        assert!(t0.elapsed() < Duration::from_secs(20), "dogma no abrió su control");
        std::thread::sleep(Duration::from_millis(100));
    }
    d
}

fn ctl(dir: &Path, orden: &str) -> serde_json::Value {
    serde_json::from_str(&dogma::control::pedir(&dir.join("d.sock"), orden).unwrap()).unwrap()
}

fn alerta_de(dir: &Path) -> serde_json::Value {
    ctl(dir, "estado")["alerta"].clone()
}

fn esperar_que(tope: Duration, que: &str, mut listo: impl FnMut() -> bool) -> Instant {
    let t0 = Instant::now();
    while !listo() {
        assert!(t0.elapsed() < tope, "no pasó a tiempo: {que}");
        std::thread::sleep(Duration::from_millis(150));
    }
    Instant::now()
}

fn unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Pedir → el turno corre aunque `cada_min` no haya vencido; doble pedido → «ya va»; y la cuenta
/// se reinicia: el siguiente turno normal llega `cada_min` después del pedido, no del anterior.
#[test]
fn alerta_ahora_corre_sin_esperar_su_turno_y_reinicia_la_cuenta() {
    let dir = carpeta("pedida");
    let _d = abrir_dogma(&dir, 0.5, &[]);
    // La primera vuelta siempre escucha (no hay «última»).
    let t_primera = esperar_que(Duration::from_secs(30), "la primera escucha empieza", || alerta_de(&dir)["escuchando"] == true);
    esperar_que(Duration::from_secs(30), "la primera escucha termina", || alerta_de(&dir)["escuchando"] == false);
    // A media cuenta (30 s), se pide.
    while t_primera.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let r = ctl(&dir, "alerta ahora");
    assert_eq!((r["ok"].clone(), r["ya_va"].clone()), (serde_json::json!(true), serde_json::Value::Null), "{r}");
    let r2 = ctl(&dir, "alerta ahora");
    assert_eq!(r2["ya_va"], true, "el segundo pedido no se encola: {r2}");
    assert!(r2["nota"].as_str().unwrap().starts_with("ya va"), "{r2}");
    assert_eq!(alerta_de(&dir)["pedida"], true);

    esperar_que(Duration::from_secs(25), "la escucha pedida termina", || !alerta_de(&dir)["ultima_pedida"].is_null());
    assert!(t_primera.elapsed() < Duration::from_secs(29), "corrió antes de que venciera cada_min: {:?}", t_primera.elapsed());
    let a = alerta_de(&dir);
    let p = &a["ultima_pedida"];
    assert_eq!(a["pedida"], false, "{a}");
    assert!(p["error"].is_null(), "{p}");
    assert!(p["segundos"].as_f64().unwrap() >= 1.5, "la misma escucha del turno ({p})");
    assert!((p["mas_fuerte_mhz"].as_f64().unwrap() - 162.4).abs() < 1e-6, "oyó la emisora de 162.400: {p}");
    assert!(p["mas_fuerte_db"].as_f64().unwrap() >= 6.0, "{p}");
    let inicio = p["inicio_ts"].as_i64().unwrap();

    // Cuenta reiniciada: sin reinicio el siguiente turno vendría ~18 s después del pedido
    // (30 s desde el primero); con reinicio, ~30 s después del pedido.
    esperar_que(Duration::from_secs(60), "el siguiente turno normal", || alerta_de(&dir)["escuchando"] == true);
    let desde_el_pedido = unix() - inicio;
    assert!(desde_el_pedido >= 27, "el turno normal llegó {desde_el_pedido} s después del pedido: la cuenta no se reinició");
    let _ = std::fs::remove_dir_all(&dir);
}

/// La selección de bandas sin alerta no la detiene (el pedido es explícito); sin oyente
/// (`--sin-turnos`) se suelta diciendo por qué.
#[test]
fn alerta_ahora_corre_con_la_alerta_fuera_de_la_seleccion_y_sin_oyente_dice_por_que() {
    let dir = carpeta("pedida-sel");
    {
        let _d = abrir_dogma(&dir, 1440.0, &[]);
        esperar_que(Duration::from_secs(30), "la primera escucha termina", || {
            let a = alerta_de(&dir);
            !a["ultima_escucha"].is_null() && a["escuchando"] == false
        });
        assert_eq!(ctl(&dir, "solo 433")["ok"], true);
        assert_eq!(ctl(&dir, "alerta ahora")["ok"], true);
        esperar_que(Duration::from_secs(30), "la escucha pedida termina", || !alerta_de(&dir)["ultima_pedida"].is_null());
        let p = alerta_de(&dir)["ultima_pedida"].clone();
        assert!(p["error"].is_null() && p["segundos"].as_f64().unwrap() >= 1.5, "{p}");
    }
    let dir2 = carpeta("pedida-sin");
    let _d = abrir_dogma(&dir2, 1440.0, &["--sin-turnos"]);
    assert_eq!(ctl(&dir2, "alerta ahora")["ok"], true);
    esperar_que(Duration::from_secs(30), "el motor suelta el pedido", || !alerta_de(&dir2)["ultima_pedida"].is_null());
    let a = alerta_de(&dir2);
    assert_eq!(a["pedida"], false);
    assert!(a["ultima_pedida"]["error"].as_str().unwrap().contains("--sin-turnos"), "{a}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}
