//! Escribe un IQ sintético del caso que motivó `deck analizar`: una ráfaga de FM angosta con
//! subtono de 250.3 Hz y un tono de 800 Hz manipulado en morse a ~18 palabras por minuto, en el
//! formato crudo de `rtl_sdr` (8 bits sin signo, 250 kS/s, centro 49.4 kHz por debajo de la señal).
//! Todo es generado: no hay nada captado del aire.
//!
//!   cargo run --release --example escucha_sintetica -- <carpeta> ["TEXTO EN MORSE"]
//!   DOGMA_ESCUCHAS=<carpeta> deck analizar morse-sintetico.iq --tasa 250000 --centro-mhz 466.8

use dogma::escucha::sintetico::{a_u8, morse_fm};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(carpeta) = args.next() else {
        eprintln!("uso: escucha_sintetica <carpeta> [\"TEXTO\"]");
        std::process::exit(2);
    };
    let texto = args.next().unwrap_or_else(|| "PRUEBA DOGMA".into());
    let (x, dura) = morse_fm(250e3, 49_400.0, 14.0, &texto, 0.065, 799.9, 250.3, 11);
    let ruta = std::path::Path::new(&carpeta).join("morse-sintetico.iq");
    std::fs::create_dir_all(&carpeta).expect("no se pudo crear la carpeta");
    std::fs::write(&ruta, a_u8(&x, 12.0)).expect("no se pudo escribir el archivo");
    println!("{} ({:.1} s, ráfaga de {dura:.1} s que dice «{texto}»)", ruta.display(), x.len() as f64 / 250e3);
}
