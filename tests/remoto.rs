//! El modo sin pantalla con cliente remoto (SPEC-remoto.md): el reparto del audio, las órdenes
//! nuevas del control y `dogma-remoto` de punta a punta contra un `dogma --sintetico` de verdad,
//! con un «ssh» falso que corre la línea aquí mismo. Nada sale de la máquina.

use dogma::remoto::{self, Difusion, Medidor, MAX_OYENTES};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn carpeta(nombre: &str) -> PathBuf {
    // Corta: la ruta de un socket Unix tiene tope (~100 bytes en macOS).
    let d = std::env::temp_dir().join(format!("dr-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Un «ssh» que ignora el host y corre la línea aquí, como haría el shell del deck.
fn ssh_falso(dir: &Path) -> PathBuf {
    let r = dir.join("ssh-falso");
    std::fs::write(&r, "#!/bin/sh\n# ssh de prueba: el primer argumento es el host\nshift\nexec /bin/sh -c \"$*\"\n").unwrap();
    std::fs::set_permissions(&r, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    r
}

/// Un dogma sintético sin pantalla, con su control en la carpeta de la prueba. Se mata al soltarlo.
struct Deck {
    hijo: Child,
}

impl Deck {
    fn abrir(dir: &Path, extra: &[&str]) -> Deck {
        let hijo = Command::new(env!("CARGO_BIN_EXE_dogma"))
            .args(["--sintetico", "96.1:40:30000", "--sin-registro", "--sin-pantalla", "--sin-sondas", "--sin-turnos", "--plan", "fm", "--vueltas", "0"])
            .arg("--ajustes")
            .arg(dir.join("ajustes.toml"))
            .arg("--memorias")
            .arg(dir.join("memorias.toml"))
            .args(extra)
            .env("DOGMA_SOCKET", dir.join("d.sock"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deck = Deck { hijo };
        let t0 = Instant::now();
        while ctl(dir, &["estado"]).is_none() {
            assert!(t0.elapsed() < Duration::from_secs(20), "dogma no abrió su control");
            std::thread::sleep(Duration::from_millis(100));
        }
        deck
    }

    fn matar(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.matar();
    }
}

/// `dogma --ctl` directo (sin cliente), para preparar y revisar.
fn ctl(dir: &Path, orden: &[&str]) -> Option<serde_json::Value> {
    let o = Command::new(env!("CARGO_BIN_EXE_dogma")).arg("--ctl").args(orden).env("DOGMA_SOCKET", dir.join("d.sock")).output().unwrap();
    o.status.success().then(|| serde_json::from_slice(&o.stdout).unwrap())
}

fn cliente(dir: &Path) -> Command {
    cliente_con(dir, Path::new(env!("CARGO_BIN_EXE_dogma")))
}

fn cliente_con(dir: &Path, deck_bin: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dogma-remoto"));
    c.arg("--ssh").arg(ssh_falso(dir)).arg("--deck-bin").arg(deck_bin).env("DOGMA_SOCKET", dir.join("d.sock"));
    c
}

fn correr(c: &mut Command) -> (Output, String, String) {
    let o = c.stdin(Stdio::null()).output().unwrap();
    let (f, e) = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned());
    (o, f, e)
}

/// Espera hasta que `listo` diga que sí, con tope.
fn esperar(tope: Duration, que: &str, mut listo: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !listo() {
        assert!(t0.elapsed() < tope, "no pasó a tiempo: {que}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ------------------------------------------------------------------ piezas sueltas

#[test]
fn la_difusion_admite_dos_oyentes_y_al_tercero_le_dice_ocupado() {
    let d = Arc::new(Difusion::default());
    let a = d.suscribir().unwrap();
    let _b = d.suscribir().unwrap();
    assert_eq!(d.oyentes(), MAX_OYENTES);
    let e = d.suscribir().err().expect("el tercero no cabe");
    assert!(e.starts_with("ocupado") && e.contains("Cierra uno"), "{e}");
    // Al irse uno, el lugar queda libre.
    drop(a);
    assert_eq!(d.oyentes(), 1);
    assert!(d.suscribir().is_ok());
}

#[test]
fn un_oyente_que_no_lee_no_frena_al_motor_y_se_le_tira_lo_viejo() {
    let d = Arc::new(Difusion::default());
    let lento = d.suscribir().unwrap();
    // Diez segundos de sonido en bloques de 20 ms: publicar nunca espera al oyente.
    let bloque: Vec<i16> = (0..960).map(|i| i as i16).collect();
    let t0 = Instant::now();
    for _ in 0..500 {
        d.publicar(&bloque);
    }
    assert!(t0.elapsed() < Duration::from_millis(500), "publicar tardó {:?}", t0.elapsed());
    // Se queda con lo más nuevo (un segundo, como mucho) y cuenta lo tirado.
    let mut guardado = 0;
    while let Some(b) = lento.recibir(Duration::from_millis(1)) {
        guardado += b.len();
    }
    assert!(guardado <= remoto::COLA_MUESTRAS && guardado >= remoto::COLA_MUESTRAS - 960, "{guardado}");
    assert_eq!(lento.tiradas() as usize, 500 * 960 - guardado);
}

#[test]
fn el_cliente_cita_lo_que_manda_y_elige_reproductor() {
    assert_eq!(remoto::citar("96.1"), "96.1");
    assert_eq!(remoto::citar("hola mundo"), "'hola mundo'");
    assert_eq!(remoto::citar("a'b; rm -rf ~"), r"'a'\''b; rm -rf ~'");
    assert_eq!(remoto::linea_remota("~/x/dogma", &["--ctl".into(), "aviso".into(), "$(reboot)".into()]), "~/x/dogma --ctl aviso '$(reboot)'");
    assert_eq!(remoto::partir_lanzador("mi-ssh ssh").unwrap(), ["mi-ssh", "ssh"]);
    assert_eq!(remoto::partir_lanzador("'/ruta con espacio/ssh' -p 22").unwrap(), ["/ruta con espacio/ssh", "-p", "22"]);
    assert!(remoto::partir_lanzador("  ").is_err() && remoto::partir_lanzador("ssh 'abierta").is_err());
    // El primero que haya, en el orden de preferencia; ninguno: None (y el cliente dice qué instalar).
    let r = remoto::elegir_reproductor(16_000, |p| p == "aplay" || p == "play").unwrap();
    assert_eq!(r.programa, "play");
    assert!(r.argumentos.contains(&"16000".to_string()));
    assert_eq!(remoto::elegir_reproductor(48_000, |p| p == "aplay").unwrap().programa, "aplay");
    assert!(remoto::elegir_reproductor(48_000, |_| false).is_none());
    assert!(remoto::SIN_REPRODUCTOR.contains("brew install ffmpeg") && remoto::SIN_REPRODUCTOR.contains("apt install"));
    let propio = remoto::reproductor_propio("mi-bocina --tasa {tasa}", 8000).unwrap();
    assert_eq!((propio.programa.as_str(), propio.argumentos.as_slice()), ("mi-bocina", ["--tasa".to_string(), "8000".to_string()].as_slice()));
    // Lo del aire no mueve la terminal.
    assert_eq!(remoto::limpio("XEUN\u{1b}[2J\r\n"), "XEUN [2J  ");
}

#[test]
fn el_medidor_encuentra_el_tono_aunque_los_bytes_lleguen_partidos() {
    let tasa = 16_000;
    let crudo: Vec<u8> = (0..tasa).flat_map(|i| ((8000.0 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / tasa as f32).sin()) as i16).to_le_bytes()).collect();
    let mut m = Medidor::nuevo(tasa);
    let mut medidas = Vec::new();
    // Trozos impares: la mitad de una muestra queda para el siguiente.
    for trozo in crudo.chunks(777) {
        medidas.extend(m.meter(trozo));
    }
    assert_eq!(medidas.len(), 4);
    for x in &medidas {
        assert!((x.tono_hz.unwrap() - 1000.0).abs() < 5.0, "{x:?}");
        assert!((x.nivel_dbfs - (-15.3)).abs() < 0.5, "{x:?}");
    }
    let silencio = remoto::medir(&[0.0; 4000], tasa);
    assert!(silencio.nivel_dbfs.is_infinite() && silencio.tono_hz.is_none());
}

#[test]
fn explicar_fallo_dice_que_hacer() {
    let e = remoto::explicar_fallo("pi", "~/d", Some(255), "ssh: Could not resolve hostname pi: nodename nor servname provided");
    assert!(e.contains("ssh no pudo conectar con pi") && e.contains("~/.ssh/config") && e.contains("ssh pi true"), "{e}");
    let e = remoto::explicar_fallo("pi", "~/d", Some(1), "dogma: dogma no está corriendo (no hay control en /run/user/1000/dogma.sock). Ábrelo…");
    assert!(e.contains("Arráncalo") && e.contains("--sin-pantalla"), "{e}");
    let e = remoto::explicar_fallo("pi", "~/d", Some(2), "error: unexpected argument '--ctl-audio' found\n\nUsage: dogma [OPTIONS]");
    assert!(e.contains("versión anterior") && e.contains("git pull"), "{e}");
    let e = remoto::explicar_fallo("pi", "~/no/esta", Some(127), "sh: ~/no/esta: No such file or directory");
    assert!(e.contains("--deck-bin") && e.contains("~/no/esta"), "{e}");
}

// ------------------------------------------------------------------ contra un dogma de verdad

#[test]
fn las_ordenes_pasan_por_ssh_y_la_salida_dice_si_el_deck_acepto() {
    let dir = carpeta("ordenes");
    let _deck = Deck::abrir(&dir, &[]);
    // Una orden nueva del control: volumen del deck.
    let (o, fuera, _) = correr(cliente(&dir).args(["pi", "volumen", "3"]));
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&fuera).unwrap();
    assert_eq!((v["ok"].as_bool(), v["volumen"].as_u64()), (Some(true), Some(3)));
    assert_eq!(ctl(&dir, &["estado"]).unwrap()["audio"]["volumen"], 3);
    // Orden desconocida: el deck dice que no, la salida no es 0 y se dice por qué.
    let (o, _, error) = correr(cliente(&dir).args(["pi", "transmitir", "146.52"]));
    assert_eq!(o.status.code(), Some(1));
    assert!(error.contains("el deck dijo que no") && error.contains("no conozco la orden «transmitir»"), "{error}");
    // Valores fuera de la lista cerrada.
    let (o, _, error) = correr(cliente(&dir).args(["pi", "volumen", "11"]));
    assert_eq!(o.status.code(), Some(1), "{error}");
    let (o, _, error) = correr(cliente(&dir).args(["pi", "dial", "mover", "3"]));
    assert_eq!(o.status.code(), Some(1));
    assert!(error.contains("primero «sintonizar"), "{error}");
    // El dial y las memorias por control, como las teclas del muro.
    assert!(correr(cliente(&dir).args(["pi", "sintonizar", "96.1"])).0.status.success());
    let (o, fuera, _) = correr(cliente(&dir).args(["pi", "dial", "mover", "-2"]));
    assert!(o.status.success());
    assert!(fuera.contains("96.05"), "{fuera}");
    assert!(correr(cliente(&dir).args(["pi", "dial", "modo", "nfm"])).0.status.success());
    assert!(correr(cliente(&dir).args(["pi", "dial", "silenciador", "abierto"])).0.status.success());
    assert_eq!(correr(cliente(&dir).args(["pi", "dial", "modo", "usb"])).0.status.code(), Some(1));
    let (o, _, error) = correr(cliente(&dir).args(["pi", "memoria", "guardar"]));
    assert!(o.status.success(), "{error}");
    assert!(std::fs::read_to_string(dir.join("memorias.toml")).unwrap().contains("96.05"));
    let (_, fuera, _) = correr(cliente(&dir).args(["pi", "memoria", "lista"]));
    let lista: serde_json::Value = serde_json::from_str(&fuera).unwrap();
    assert_eq!(lista["memorias"][0]["mhz"], 96.05);
    let e = ctl(&dir, &["estado"]).unwrap();
    assert_eq!((e["sintonizador"]["modo"].as_str(), e["sintonizador"]["silenciador_db"].as_f64()), (Some("fm angosta"), Some(0.0)));
    // `ctl` pasa cualquier orden tal cual; B (barrer) cierra el sintonizador.
    assert!(correr(cliente(&dir).args(["pi", "ctl", "barrer"])).0.status.success());
    assert!(ctl(&dir, &["estado"]).unwrap()["sintonizador"].is_null());
}

#[test]
fn deck_apagado_ssh_caido_o_version_vieja_dan_mensaje_util_y_salida_distinta_de_cero() {
    let dir = carpeta("apagado");
    // Sin dogma: no hay socket.
    let (o, _, error) = correr(cliente(&dir).args(["pi", "estado"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("dogma no está corriendo en pi") && error.contains("Arráncalo"), "{error}");
    let (o, _, error) = correr(cliente(&dir).args(["--sin-sonido", "pi", "escuchar"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("no está corriendo"), "{error}");
    let (o, _, error) = correr(cliente(&dir).arg("pi"));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("no está corriendo"), "{error}");
    // ssh que no conecta.
    let caido = dir.join("ssh-caido");
    std::fs::write(&caido, "#!/bin/sh\necho \"ssh: connect to host $1 port 22: Connection refused\" >&2\nexit 255\n").unwrap();
    std::fs::set_permissions(&caido, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (o, _, error) = correr(Command::new(env!("CARGO_BIN_EXE_dogma-remoto")).arg("--ssh").arg(&caido).args(["deck-x", "estado"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("ssh no pudo conectar con deck-x") && error.contains("Connection refused"), "{error}");
    // Un dogma de antes, que no conoce --ctl-audio.
    let viejo = dir.join("dogma-viejo");
    std::fs::write(&viejo, "#!/bin/sh\necho \"error: unexpected argument '$1' found\" >&2\nexit 2\n").unwrap();
    std::fs::set_permissions(&viejo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (o, _, error) = correr(cliente_con(&dir, &viejo).args(["--sin-sonido", "pi", "escuchar"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("versión anterior"), "{error}");
    // Ruta de dogma equivocada en el deck.
    let (o, _, error) = correr(cliente_con(&dir, Path::new("/no/existe/dogma")).args(["pi", "estado"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("--deck-bin"), "{error}");
    // Sin con qué sonar: se dice qué instalar y no se toca el deck.
    let (o, _, error) = correr(cliente(&dir).env("PATH", "/nada").args(["pi", "escuchar", "96.1"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("brew install ffmpeg"), "{error}");
}

#[test]
fn el_flujo_de_estado_manda_lineas_y_atiende_ordenes_y_la_consola_sin_terminal_no_se_cuelga() {
    let dir = carpeta("estado");
    let _deck = Deck::abrir(&dir, &[]);
    // dogma --ctl-estado directo: líneas de estado, y las respuestas envueltas.
    let mut flujo = Command::new(env!("CARGO_BIN_EXE_dogma")).arg("--ctl-estado").env("DOGMA_SOCKET", dir.join("d.sock")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    {
        use std::io::Write;
        writeln!(flujo.stdin.as_mut().unwrap(), "volumen 4").unwrap();
    }
    let mut lineas = BufReader::new(flujo.stdout.take().unwrap()).lines();
    let (mut estados, mut respuesta) = (0, None);
    let t0 = Instant::now();
    while (estados < 3 || respuesta.is_none()) && t0.elapsed() < Duration::from_secs(10) {
        let v: serde_json::Value = serde_json::from_str(&lineas.next().unwrap().unwrap()).unwrap();
        match v.get("respuesta") {
            Some(r) => respuesta = Some(r.clone()),
            None => {
                assert!(v["ts"].is_u64() && v["fase"].is_string() && v["audio"]["tope_oyentes"] == 2, "{v}");
                estados += 1;
            }
        }
    }
    // Al menos una línea por segundo aunque nada cambie.
    assert!(estados >= 3, "{estados} estados en {:?}", t0.elapsed());
    assert_eq!(respuesta.unwrap()["volumen"], 4);
    let _ = flujo.kill();
    let _ = flujo.wait();

    // La consola sin terminal y sin entrada: imprime el estado y termina.
    let t0 = Instant::now();
    let (o, fuera, error) = correr(cliente(&dir).arg("pi"));
    assert!(o.status.success(), "{error}");
    assert!(fuera.starts_with("fase ") && fuera.contains("oyentes 0/2"), "{fuera}");
    assert!(t0.elapsed() < Duration::from_secs(10), "tardó {:?}", t0.elapsed());
    // Con órdenes por la entrada: las manda y escribe las respuestas.
    let mut h = cliente(&dir).arg("pi").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    {
        use std::io::Write;
        let mut e = h.stdin.take().unwrap();
        writeln!(e, "sintonizar 96.1\ndial paso mas\nno-existe").unwrap();
    }
    let o = h.wait_with_output().unwrap();
    let fuera = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let respuestas: Vec<serde_json::Value> = fuera.lines().filter(|l| l.starts_with('{')).map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(respuestas.len(), 3, "{fuera}");
    assert_eq!(respuestas[1]["sintonizador"]["paso_khz"], 100.0);
    assert_eq!(respuestas[2]["ok"], false);
}

#[test]
fn el_audio_de_la_senal_fija_llega_con_su_tono_y_al_salir_se_suelta() {
    let dir = carpeta("audio");
    let _deck = Deck::abrir(&dir, &[]);
    // El volcado del deck: cabecera por stderr y PCM por stdout, con el tono de 1 kHz del emisor.
    ctl(&dir, &["fijar", "96.1"]).unwrap();
    let mut volcado = Command::new(env!("CARGO_BIN_EXE_dogma")).args(["--ctl-audio", "16000"]).env("DOGMA_SOCKET", dir.join("d.sock")).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut cabecera = String::new();
    BufReader::new(volcado.stderr.take().unwrap()).read_line(&mut cabecera).unwrap();
    let c: serde_json::Value = serde_json::from_str(&cabecera).unwrap();
    assert_eq!((c["formato"].as_str(), c["tasa_hz"].as_u64(), c["canales"].as_u64()), (Some("s16le"), Some(16000), Some(1)));
    let mut salida = volcado.stdout.take().unwrap();
    let mut medidor = Medidor::nuevo(16_000);
    let mut tono = None;
    let t0 = Instant::now();
    let mut b = [0u8; 4096];
    while tono.is_none() && t0.elapsed() < Duration::from_secs(40) {
        let n = salida.read(&mut b).unwrap();
        assert!(n > 0, "el volcado se cerró");
        tono = medidor.meter(&b[..n]).into_iter().find_map(|m| m.tono_hz.filter(|_| m.nivel_dbfs > -40.0));
    }
    let tono = tono.expect("no llegó el tono en 40 s");
    assert!((tono - 1000.0).abs() < 10.0, "tono {tono} Hz");
    // Mientras haya oyente, el estado lo cuenta; el sonido del deck sigue apagado (no se pidió).
    let e = ctl(&dir, &["estado"]).unwrap();
    assert_eq!((e["audio"]["oyentes_remotos"].as_u64(), e["audio"]["activo"].as_bool()), (Some(1), Some(false)));
    let _ = volcado.kill();
    let _ = volcado.wait();
    drop(salida);
    esperar(Duration::from_secs(10), "que se vaya el oyente", || ctl(&dir, &["estado"]).unwrap()["audio"]["oyentes_remotos"] == 0);

    // El cliente: suelta lo que no fijó él → con barrer antes, fija, mide el tono y al salir suelta.
    ctl(&dir, &["barrer"]).unwrap();
    let (o, _, error) = correr(cliente(&dir).args(["--sin-sonido", "--tasa", "16000", "--segundos", "40", "pi", "escuchar", "96.1"]));
    assert!(o.status.success(), "{error}");
    assert!(error.contains("fijé 96.1 MHz") && error.contains("a 16000 Hz") && error.contains("oyentes 1/2"), "{error}");
    let tonos: Vec<f64> = error.lines().filter_map(|l| l.split("tono ").nth(1)).filter_map(|t| t.trim_end_matches(" Hz").parse().ok()).collect();
    assert!(tonos.iter().any(|t| (t - 1000.0).abs() < 10.0), "{error}");
    assert!(error.contains("solté 96.1 MHz"), "{error}");
    assert!(ctl(&dir, &["estado"]).unwrap()["senal_fija"].is_null());
    // Con --dejar se queda fija.
    let (o, _, error) = correr(cliente(&dir).args(["--sin-sonido", "--dejar", "--segundos", "3", "pi", "escuchar", "96.1"]));
    assert!(o.status.success(), "{error}");
    assert!(!error.contains("solté"), "{error}");
    assert_eq!(ctl(&dir, &["estado"]).unwrap()["senal_fija"]["mhz"], 96.1);
}

#[test]
fn el_tercer_oyente_se_entera_de_que_esta_ocupado_y_un_oyente_lento_no_frena_al_deck() {
    let dir = carpeta("oyentes");
    let _deck = Deck::abrir(&dir, &["--fijar", "96.1"]);
    // Dos oyentes que no leen nunca (la tubería se llena): ocupan los dos lugares.
    let lentos: Vec<Child> = (0..2).map(|_| Command::new(env!("CARGO_BIN_EXE_dogma")).arg("--ctl-audio").env("DOGMA_SOCKET", dir.join("d.sock")).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap()).collect();
    esperar(Duration::from_secs(10), "dos oyentes", || ctl(&dir, &["estado"]).unwrap()["audio"]["oyentes_remotos"] == 2);
    let (o, _, error) = correr(cliente(&dir).args(["--sin-sonido", "pi", "escuchar"]));
    assert_eq!(o.status.code(), Some(3));
    assert!(error.contains("ocupado") && error.contains("2 oyentes"), "{error}");
    // Con los dos colgados el motor sigue: el control contesta al momento y la señal fija se
    // sigue midiendo (el estado avanza).
    let t0 = Instant::now();
    let antes = ctl(&dir, &["estado"]).unwrap();
    assert!(t0.elapsed() < Duration::from_secs(1), "el control tardó {:?}", t0.elapsed());
    std::thread::sleep(Duration::from_millis(1500));
    let despues = ctl(&dir, &["estado"]).unwrap();
    assert!(despues["fase"].as_str().unwrap().starts_with("señal fija"), "{}", despues["fase"]);
    assert_eq!(despues["senal_fija"]["presente"], true);
    assert!(despues["contactos_vistos"].as_u64() >= antes["contactos_vistos"].as_u64());
    // Y a quien no acepta nada en 5 s se le suelta el lugar: los dos colgados dejan de contar.
    esperar(Duration::from_secs(30), "que se suelte a los oyentes colgados", || ctl(&dir, &["estado"]).unwrap()["audio"]["oyentes_remotos"] == 0);
    assert!(correr(cliente(&dir).args(["--sin-sonido", "--segundos", "2", "pi", "escuchar"])).0.status.success());
    for mut l in lentos {
        let _ = l.kill();
        let _ = l.wait();
    }
}

#[test]
fn si_se_corta_el_flujo_a_media_escucha_lo_dice_y_reintenta_hasta_volver() {
    let dir = carpeta("corte");
    let mut deck = Deck::abrir(&dir, &["--fijar", "96.1"]);
    let mut h = cliente(&dir).args(["--sin-sonido", "--segundos", "40", "pi", "escuchar"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let error = h.stderr.take().unwrap();
    std::thread::spawn(move || {
        for l in BufReader::new(error).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    let mut visto = String::new();
    let mut hasta = |que: &str, tope: Duration| {
        let t0 = Instant::now();
        while !visto.contains(que) {
            let l = rx.recv_timeout(tope.saturating_sub(t0.elapsed())).unwrap_or_else(|_| panic!("no llegó «{que}»; llevaba:\n{visto}"));
            visto.push_str(&l);
            visto.push('\n');
        }
    };
    hasta("nivel", Duration::from_secs(30));
    // Se cae dogma a media escucha.
    deck.matar();
    hasta("SE CORTÓ EL AUDIO", Duration::from_secs(10));
    hasta("Reintento en", Duration::from_secs(1));
    // Vuelve dogma: el cliente se reconecta solo.
    let _deck2 = Deck::abrir(&dir, &["--fijar", "96.1"]);
    let antes = visto.matches("oyendo a pi").count();
    let t0 = Instant::now();
    while visto.matches("oyendo a pi").count() == antes {
        let l = rx.recv_timeout(Duration::from_secs(40).saturating_sub(t0.elapsed())).unwrap_or_else(|_| panic!("no se reconectó:\n{visto}"));
        visto.push_str(&l);
        visto.push('\n');
    }
    let _ = h.kill();
    let _ = h.wait();
}
