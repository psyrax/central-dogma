//! Pruebas del seguro del teclado: la máquina de estados, sin dispositivos.

use dogma::candado::{combinacion, Accion, Candado, Estado};
use std::time::{Duration, Instant};

const ESC: u16 = 1;
const SHIFT_I: u16 = 42;
const SHIFT_D: u16 = 54;
const A: u16 = 30;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn candado(t0: Instant) -> Candado {
    Candado::nuevo(&[SHIFT_I, SHIFT_D, ESC], ms(1500), None, t0)
}

/// Baja las tres teclas en `t`, las sostiene `sostenidas` ms y las suelta. Devuelve todas las órdenes.
fn hacer_combinacion(c: &mut Candado, t: Instant, sostenidas: u64) -> Vec<Accion> {
    let mut ordenes = Vec::new();
    for (i, k) in [SHIFT_I, SHIFT_D, ESC].into_iter().enumerate() {
        ordenes.extend(c.tecla(k, 1, t + ms(i as u64 * 20)));
    }
    for paso in (100..=sostenidas).step_by(100) {
        ordenes.extend(c.tic(t + ms(40 + paso)));
    }
    for (i, k) in [ESC, SHIFT_D, SHIFT_I].into_iter().enumerate() {
        ordenes.extend(c.tecla(k, 0, t + ms(40 + sostenidas + 10 + i as u64 * 20)));
    }
    ordenes
}

#[test]
fn la_combinacion_sostenida_bloquea_al_soltar_y_desbloquea_al_cumplirse() {
    let t0 = Instant::now();
    let mut c = candado(t0);
    assert_eq!(c.estado(), Estado::Libre, "siempre arranca libre");

    // Bloquear: mientras las teclas siguen abajo no se toma el teclado.
    for k in [SHIFT_I, SHIFT_D, ESC] {
        assert_eq!(c.tecla(k, 1, t0), None);
    }
    assert_eq!(c.tic(t0 + ms(1400)), None);
    assert_eq!(c.tic(t0 + ms(1600)), None, "cumplido el tiempo, espera a que se suelten");
    assert!(c.esperando_soltar() && c.estado() == Estado::Libre);
    assert_eq!(c.tecla(ESC, 0, t0 + ms(1700)), None);
    assert_eq!(c.tecla(SHIFT_D, 0, t0 + ms(1710)), None);
    assert_eq!(c.tecla(SHIFT_I, 0, t0 + ms(1720)), Some(Accion::Tomar), "al soltar la última");
    assert_eq!(c.estado(), Estado::Bloqueado);

    // Desbloquear: en cuanto se cumple el tiempo, sin esperar a soltar.
    let t1 = t0 + ms(5000);
    for k in [ESC, SHIFT_I, SHIFT_D] {
        assert_eq!(c.tecla(k, 1, t1), None);
    }
    assert_eq!(c.tic(t1 + ms(1499)), None);
    assert_eq!(c.tic(t1 + ms(1500)), Some(Accion::Soltar));
    assert_eq!(c.estado(), Estado::Libre);
    // Seguir sosteniendo no la vuelve a bloquear: hay que soltar todo primero.
    assert_eq!(c.tic(t1 + ms(4000)), None);
    assert_eq!(c.tic(t1 + ms(9000)), None);
    for k in [ESC, SHIFT_I, SHIFT_D] {
        assert_eq!(c.tecla(k, 0, t1 + ms(9100)), None);
    }
    assert_eq!(c.estado(), Estado::Libre);
    // Y la siguiente vez funciona de nuevo.
    assert_eq!(hacer_combinacion(&mut c, t1 + ms(10_000), 1600), vec![Accion::Tomar]);
}

#[test]
fn lo_que_no_es_la_combinacion_exacta_no_hace_nada() {
    let t0 = Instant::now();
    // Soltada antes de tiempo.
    let mut c = candado(t0);
    assert!(hacer_combinacion(&mut c, t0, 1300).is_empty());
    assert_eq!(c.estado(), Estado::Libre);

    // Con otra tecla abajo (el deck aplastado en la mochila): no cuenta, por mucho que dure.
    let mut c = candado(t0);
    for k in [SHIFT_I, SHIFT_D, ESC, A] {
        c.tecla(k, 1, t0);
    }
    assert_eq!(c.tic(t0 + ms(60_000)), None);
    assert!(!c.esperando_soltar());
    // Al soltar la tecla de más, el tiempo empieza de cero.
    assert_eq!(c.tecla(A, 0, t0 + ms(60_000)), None);
    assert_eq!(c.tic(t0 + ms(61_000)), None);
    assert_eq!(c.tic(t0 + ms(61_500)), None);
    assert!(c.esperando_soltar(), "1.5 s después de quedar solo las tres");

    // Una tecla de más a media cuenta la cancela.
    let mut c = candado(t0);
    for k in [SHIFT_I, SHIFT_D, ESC] {
        c.tecla(k, 1, t0);
    }
    c.tecla(A, 1, t0 + ms(1000));
    c.tecla(A, 0, t0 + ms(1100));
    assert_eq!(c.tic(t0 + ms(1600)), None);
    assert!(!c.esperando_soltar(), "la cuenta se reinició en 1100 ms");
    assert_eq!(c.tic(t0 + ms(2600)), None);
    assert!(c.esperando_soltar());

    // Solo dos de las tres, o teclas sueltas, o repeticiones del teclado.
    let mut c = candado(t0);
    c.tecla(SHIFT_I, 1, t0);
    c.tecla(SHIFT_D, 1, t0);
    c.tecla(SHIFT_D, 2, t0 + ms(500));
    assert_eq!(c.tic(t0 + ms(10_000)), None);
    assert!(!c.esperando_soltar());
    // Subir una tecla que nunca se vio bajar (estaba apretada al arrancar) no rompe nada.
    assert_eq!(c.tecla(A, 0, t0 + ms(10_001)), None);
}

#[test]
fn bloqueado_las_teclas_sueltas_no_desbloquean() {
    let t0 = Instant::now();
    let mut c = candado(t0);
    assert_eq!(c.pedir(Estado::Bloqueado, t0), Some(Accion::Tomar));
    // Mil toques de mochila.
    for i in 0..1000u64 {
        let k = [A, ESC, SHIFT_I, 57, 28][(i % 5) as usize];
        assert_eq!(c.tecla(k, 1, t0 + ms(i * 50)), None);
        assert_eq!(c.tecla(k, 0, t0 + ms(i * 50 + 30)), None);
    }
    // Esc y un Shift apretados un minuto (falta el otro Shift).
    c.tecla(ESC, 1, t0 + ms(60_000));
    c.tecla(SHIFT_I, 1, t0 + ms(60_000));
    assert_eq!(c.tic(t0 + ms(120_000)), None);
    assert_eq!(c.estado(), Estado::Bloqueado);
}

#[test]
fn pedidos_por_comando() {
    let t0 = Instant::now();
    let mut c = candado(t0);
    // Sin teclas abajo, bloquea en el acto.
    assert_eq!(c.pedir(Estado::Bloqueado, t0), Some(Accion::Tomar));
    assert_eq!(c.pedir(Estado::Bloqueado, t0), None, "ya lo estaba");
    assert_eq!(c.pedir(Estado::Libre, t0), Some(Accion::Soltar));
    assert_eq!(c.pedir(Estado::Libre, t0), None);

    // Con una tecla atorada: espera a que se suelte y sigue diciendo «libre» hasta entonces.
    c.tecla(A, 1, t0 + ms(100));
    assert_eq!(c.pedir(Estado::Bloqueado, t0 + ms(200)), None);
    assert!(c.esperando_soltar() && c.estado() == Estado::Libre);
    assert_eq!(c.tic(t0 + ms(5000)), None);
    assert_eq!(c.tecla(A, 0, t0 + ms(6000)), Some(Accion::Tomar));

    // Arrepentirse antes de soltar.
    let mut c = candado(t0);
    c.tecla(A, 1, t0);
    c.pedir(Estado::Bloqueado, t0);
    assert_eq!(c.pedir(Estado::Libre, t0), None);
    assert_eq!(c.tecla(A, 0, t0 + ms(100)), None);
    assert_eq!(c.estado(), Estado::Libre);

    // Si no se pudo tomar el teclado, queda libre y no insiste sola.
    let mut c = candado(t0);
    assert_eq!(c.pedir(Estado::Bloqueado, t0), Some(Accion::Tomar));
    c.fallo_al_tomar(t0);
    assert_eq!(c.estado(), Estado::Libre);
    assert_eq!(c.tic(t0 + ms(10_000)), None);
}

#[test]
fn bloqueo_por_inactividad() {
    let t0 = Instant::now();
    let min = |n: u64| Duration::from_secs(60 * n);
    let mut c = Candado::nuevo(&[SHIFT_I, SHIFT_D, ESC], ms(1500), Some(min(5)), t0);
    assert_eq!(c.tic(t0 + min(4)), None);
    // Escribir reinicia la cuenta.
    c.tecla(A, 1, t0 + min(4));
    c.tecla(A, 0, t0 + min(4) + ms(50));
    assert_eq!(c.tic(t0 + min(8)), None);
    assert_eq!(c.tic(t0 + min(9)), Some(Accion::Tomar));
    // Desbloquear no vuelve a bloquear en el acto, aunque hayan pasado horas bloqueado.
    let t1 = t0 + min(600);
    assert_eq!(c.pedir(Estado::Libre, t1), Some(Accion::Soltar));
    assert_eq!(c.tic(t1 + min(4)), None);
    assert_eq!(c.tic(t1 + min(5)), Some(Accion::Tomar));
    // Con una tecla atorada al cumplirse el tiempo, espera a que se suelte.
    let mut c = Candado::nuevo(&[SHIFT_I, SHIFT_D, ESC], ms(1500), Some(min(5)), t0);
    c.tecla(A, 1, t0);
    assert_eq!(c.tic(t0 + min(6)), None);
    assert_eq!(c.tecla(A, 0, t0 + min(7)), Some(Accion::Tomar));
    // Sin inactividad configurada nunca se bloquea sola.
    let mut c = candado(t0);
    assert_eq!(c.tic(t0 + min(100_000)), None);
}

#[test]
fn la_combinacion_se_escribe_con_nombres_o_codigos() {
    assert_eq!(combinacion("LEFTSHIFT+RIGHTSHIFT+ESC").unwrap(), vec![1, 42, 54]);
    assert_eq!(combinacion(" key_leftctrl + rightctrl ").unwrap(), vec![29, 97]);
    assert_eq!(combinacion("42+54+ESC").unwrap(), vec![1, 42, 54]);
    assert!(combinacion("ESC").unwrap_err().contains("al menos dos"));
    assert!(combinacion("ESC+ESC").unwrap_err().contains("al menos dos"));
    assert!(combinacion("ESC+BANANA").unwrap_err().contains("«BANANA»"));
    assert!(combinacion("ESC+0").is_err() && combinacion("ESC+99999").is_err() && combinacion("").is_err());
}
