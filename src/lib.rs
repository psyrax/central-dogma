//! central-dogma: escáner automático de radio. Solo recepción.

pub mod adsb;
pub mod ajustes;
pub mod alerta;
pub mod bandas;
pub mod atribuciones;
pub mod audio;
pub mod barrido;
pub mod candado;
pub mod captura;
pub mod catalogo;
pub mod control;
pub mod datos_vuelos;
pub mod detector;
pub mod directorio;
pub mod dsp;
pub mod escucha;
pub mod explorar;
pub mod fija;
pub mod fuente;
pub mod ganancia;
pub mod huella;
pub mod mapa;
pub mod mascota;
pub mod mcp;
pub mod oir;
pub mod memoria;
pub mod rds;
pub mod recuperar;
pub mod registro;
pub mod remoto;
pub mod same;
pub mod seguimiento;
pub mod seguir;
pub mod seleccion;
pub mod sintonizador;
pub mod sistema;
pub mod sondas;
pub mod tablero;
pub mod transcribir;
pub mod turnos;
pub mod tv;
pub mod unidades;
pub mod voz;
pub mod web;

/// La pantalla (fase 2). Aparte porque arrastra la biblioteca gráfica:
///   cargo build --release --features soapy,pantalla
#[cfg(feature = "pantalla")]
pub mod pantalla;
