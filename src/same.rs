//! SAME: el encabezado digital de las alertas de la radio meteorológica y del EAS.
//!
//! Formato: `ZCZC-ORG-EEE-PSSCCC(-PSSCCC…)+TTTT-JJJHHMM-LLLLLLLL-`, enviado tres veces en AFSK a
//! 520.83 baudios (marca 2083.3 Hz, espacio 1562.5 Hz), cada vez tras 16 bytes 0xAB de preámbulo.
//! El mensaje termina con tres `NNNN`.
//!
//! Aquí vive el desglose, la tabla de eventos, un decodificador propio (para no depender de
//! `multimon-ng`) y el generador que usan las pruebas. Todo lo que sale de aquí es dato captado
//! del aire: se guarda y se muestra, nunca se obedece.

use num_complex::Complex32;

pub const BAUDIOS: f64 = 520.83;
pub const MARCA_HZ: f64 = 2083.3;
pub const ESPACIO_HZ: f64 = 1562.5;
const PREAMBULO: u8 = 0xAB;
const BYTES_PREAMBULO: usize = 16;
/// Largo máximo de un encabezado según la norma (31 zonas).
const MAX_ENCABEZADO: usize = 268;

/// Un encabezado SAME ya desglosado. Los campos son texto tal cual llegó (ya validado).
#[derive(Debug, Clone, PartialEq)]
pub struct Same {
    pub crudo: String,
    /// Quién origina: EAS, CIV, WXR o PEP.
    pub origen: String,
    /// Código de evento de tres letras (RWT, EQW…).
    pub evento: String,
    /// Códigos de zona de seis dígitos, tal cual. No se traducen: no hay tabla pública mexicana
    /// verificada y la de EE. UU. no aplica aquí.
    pub zonas: Vec<String>,
    /// Vigencia del aviso, en minutos.
    pub vigencia_min: u32,
    /// Momento de emisión, UTC: día del año, hora y minuto.
    pub dia_del_ano: u16,
    pub hora: u8,
    pub minuto: u8,
    /// Indicativo de la emisora que lo transmite.
    pub emisora: String,
}

/// Lo que puede traer una ráfaga SAME.
#[derive(Debug, Clone, PartialEq)]
pub enum Trama {
    /// Un encabezado, tal como se leyó (puede traer errores: se desglosa aparte).
    Encabezado(String),
    /// `NNNN`: fin del mensaje.
    Fin,
}

/// Desglosa un encabezado. `None` si no cumple el formato: no se adivina nada.
pub fn desglosar(texto: &str) -> Option<Same> {
    let texto = texto.trim();
    let cuerpo = texto.strip_prefix("ZCZC-")?;
    let (antes, despues) = cuerpo.split_once('+')?;
    let mut partes = antes.split('-');
    let origen = partes.next()?;
    let evento = partes.next()?;
    let zonas: Vec<String> = partes.map(str::to_string).collect();
    let letras = |t: &str| t.len() == 3 && t.bytes().all(|b| b.is_ascii_uppercase());
    let digitos = |t: &str, n: usize| t.len() == n && t.bytes().all(|b| b.is_ascii_digit());
    if !letras(origen) || evento.len() != 3 || !evento.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return None;
    }
    if zonas.is_empty() || zonas.len() > 31 || !zonas.iter().all(|z| digitos(z, 6)) {
        return None;
    }
    let mut cola = despues.split('-');
    let (vigencia, emision, emisora) = (cola.next()?, cola.next()?, cola.next()?);
    // Tras la emisora va un guion final y nada más.
    if cola.next() != Some("") || cola.next().is_some() {
        return None;
    }
    if !digitos(vigencia, 4) || !digitos(emision, 7) {
        return None;
    }
    if emisora.is_empty() || emisora.len() > 8 || !emisora.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'/' || b == b' ') {
        return None;
    }
    let n = |t: &str| t.parse::<u32>().ok();
    let (dia, hora, minuto) = (n(&emision[..3])?, n(&emision[3..5])?, n(&emision[5..])?);
    if !(1..=366).contains(&dia) || hora > 23 || minuto > 59 {
        return None;
    }
    Some(Same {
        crudo: texto.to_string(),
        origen: origen.to_string(),
        evento: evento.to_string(),
        zonas,
        vigencia_min: n(&vigencia[..2])? * 60 + n(&vigencia[2..])?,
        dia_del_ano: dia as u16,
        hora: hora as u8,
        minuto: minuto as u8,
        emisora: emisora.trim().to_string(),
    })
}

impl Same {
    /// Emisión como llegó: `JJJHHMM`.
    pub fn emision(&self) -> String {
        format!("{:03}{:02}{:02}", self.dia_del_ano, self.hora, self.minuto)
    }

    /// Una línea para la terminal y los avisos.
    pub fn linea(&self) -> String {
        format!(
            "SAME {} · {} ({}) · origen {} · zonas {} · vigencia {} min · emitido día {} {:02}:{:02} UTC · emisora {}",
            self.evento,
            evento(&self.evento).unwrap_or("evento sin traducción"),
            if es_prueba(&self.evento) { "prueba" } else { "no es prueba" },
            origen(&self.origen).unwrap_or(&self.origen),
            self.zonas.join(" "),
            self.vigencia_min,
            self.dia_del_ano,
            self.hora,
            self.minuto,
            self.emisora
        )
    }
}

/// Quién origina el mensaje. `None` = código que no está en la norma.
pub fn origen(codigo: &str) -> Option<&'static str> {
    Some(match codigo {
        "EAS" => "emisora o cable participante",
        "CIV" => "autoridades civiles",
        "WXR" => "servicio meteorológico",
        "PEP" => "sistema nacional (punto de entrada primario)",
        _ => return None,
    })
}

/// Códigos de evento de la norma SAME (47 CFR 11.31 y la lista del servicio meteorológico de
/// EE. UU.), traducidos. `None` = código desconocido: se muestra tal cual, sin inventar.
pub fn evento(codigo: &str) -> Option<&'static str> {
    Some(match codigo {
        // Nacionales y de prueba
        "EAN" => "emergencia nacional",
        "EAT" => "fin de emergencia nacional",
        "NIC" => "centro de información nacional",
        "NPT" => "prueba nacional periódica",
        "NAT" => "prueba nacional de audio",
        "NST" => "prueba nacional silenciosa",
        "RMT" => "prueba mensual obligatoria",
        "RWT" => "prueba semanal obligatoria",
        "DMO" => "demostración o práctica",
        "ADR" => "mensaje administrativo",
        // Meteorología
        "TOA" => "vigilancia de tornado",
        "TOR" => "aviso de tornado",
        "SVA" => "vigilancia de tormenta severa",
        "SVR" => "aviso de tormenta severa",
        "SVS" => "comunicado de tiempo severo",
        "SPS" => "comunicado especial del tiempo",
        "FFA" => "vigilancia de inundación repentina",
        "FFW" => "aviso de inundación repentina",
        "FFS" => "comunicado de inundación repentina",
        "FLA" => "vigilancia de inundación",
        "FLW" => "aviso de inundación",
        "FLS" => "comunicado de inundación",
        "WSA" => "vigilancia de tormenta invernal",
        "WSW" => "aviso de tormenta invernal",
        "BZW" => "aviso de ventisca",
        "HWA" => "vigilancia de viento fuerte",
        "HWW" => "aviso de viento fuerte",
        "HUA" => "vigilancia de huracán",
        "HUW" => "aviso de huracán",
        "HLS" => "comunicado de huracán",
        "TRA" => "vigilancia de tormenta tropical",
        "TRW" => "aviso de tormenta tropical",
        "SSA" => "vigilancia de marea de tormenta",
        "SSW" => "aviso de marea de tormenta",
        "EWW" => "aviso de viento extremo",
        "DSW" => "aviso de tormenta de polvo",
        "SQW" => "aviso de turbonada de nieve",
        "SMW" => "aviso marítimo especial",
        "CFA" => "vigilancia de inundación costera",
        "CFW" => "aviso de inundación costera",
        "TSA" => "vigilancia de tsunami",
        "TSW" => "aviso de tsunami",
        // No meteorológicos
        "EQW" => "aviso de sismo",
        "VOW" => "aviso de volcán",
        "AVA" => "vigilancia de avalancha",
        "AVW" => "aviso de avalancha",
        "FRW" => "aviso de incendio",
        "CAE" => "emergencia por sustracción de menor",
        "CDW" => "aviso de peligro civil",
        "CEM" => "mensaje de emergencia civil",
        "EVI" => "evacuación inmediata",
        "HMW" => "aviso de materiales peligrosos",
        "LAE" => "emergencia local",
        "LEW" => "aviso de las fuerzas del orden",
        "NUW" => "aviso de central nuclear",
        "RHW" => "aviso de peligro radiológico",
        "SPW" => "aviso de resguardarse en el lugar",
        "TOE" => "falla del teléfono de emergencias",
        "BLU" => "alerta por agresión a un agente",
        "NMN" => "aviso de mensaje de red",
        _ => return None,
    })
}

/// ¿El código es de prueba o demostración (no una emergencia)?
pub fn es_prueba(codigo: &str) -> bool {
    matches!(codigo, "RWT" | "RMT" | "NPT" | "NAT" | "NST" | "DMO" | "ADR")
}

/// ¿Solo ASCII imprimible (0x20 a 0x7E)? Un encabezado SAME no lleva otra cosa; lo demás
/// (escapes de terminal, retornos de carro) es basura del aire que no debe llegar a la
/// terminal, a la bitácora ni a la base.
pub fn imprimible(texto: &str) -> bool {
    texto.bytes().all(|b| (0x20..0x7F).contains(&b))
}

/// Una línea de `multimon-ng -a EAS`: `EAS: ZCZC-…` o `EAS: NNNN`. Lo parcial (`EAS (part):`) no cuenta.
/// Lo que trae viene del aire: una línea con caracteres de control o fuera de ASCII se rechaza entera.
pub fn de_multimon(linea: &str) -> Option<Trama> {
    let resto = linea.trim_end_matches(['\n']).strip_prefix("EAS:")?;
    if !imprimible(resto) {
        return None;
    }
    let resto = resto.trim();
    if resto.starts_with("NNNN") {
        Some(Trama::Fin)
    } else if resto.starts_with("ZCZC") && resto.len() <= MAX_ENCABEZADO {
        Some(Trama::Encabezado(resto.to_string()))
    } else {
        None
    }
}

/// De las copias recibidas de un encabezado (se manda tres veces), la mejor lectura.
/// Dos copias iguales mandan; si no, voto bit a bit entre tres; si no, la primera que cumpla el
/// formato. `None` si ninguna lectura se sostiene.
pub fn mejor(copias: &[String]) -> Option<Same> {
    for (i, a) in copias.iter().enumerate() {
        if copias[i + 1..].contains(a) {
            if let Some(s) = desglosar(a) {
                return Some(s);
            }
        }
    }
    if copias.len() >= 3 {
        let c: Vec<&[u8]> = copias[copias.len() - 3..].iter().map(|t| t.as_bytes()).collect();
        let n = c.iter().map(|t| t.len()).min().unwrap_or(0);
        let votado: Vec<u8> = (0..n).map(|i| (c[0][i] & c[1][i]) | (c[0][i] & c[2][i]) | (c[1][i] & c[2][i])).collect();
        if let Some(s) = std::str::from_utf8(&votado).ok().map(recortar).and_then(desglosar) {
            return Some(s);
        }
    }
    copias.iter().find_map(|t| desglosar(recortar(t)))
}

/// El texto de un encabezado que no se pudo desglosar, listo para guardarse y mostrarse: lo que
/// no es ASCII imprimible sale como `?` y se corta al largo máximo de la norma.
pub fn saneado(texto: &str) -> String {
    texto.chars().take(MAX_ENCABEZADO).map(|c| if c.is_ascii() && (0x20..0x7F).contains(&(c as u8)) { c } else { '?' }).collect()
}

/// Corta el texto donde termina el encabezado (tercer guion tras el `+`), por si trae cola.
fn recortar(texto: &str) -> &str {
    let Some(mas) = texto.find('+') else { return texto };
    let mut guiones = 0;
    for (i, b) in texto.bytes().enumerate().skip(mas) {
        if b == b'-' {
            guiones += 1;
            if guiones == 3 {
                return &texto[..=i];
            }
        }
    }
    texto
}

// ---------------------------------------------------------------- generador

/// Añade a `salida` los bytes en AFSK de SAME (bit menos significativo primero, fase continua).
fn modular(bytes: &[u8], tasa: f64, amplitud: f32, salida: &mut Vec<f32>) {
    let por_bit = tasa / BAUDIOS;
    let (mut fase, mut t) = (0.0f64, 0.0f64);
    let inicio = salida.len();
    for (i, byte) in bytes.iter().enumerate() {
        for bit in 0..8 {
            let hz = if byte >> bit & 1 == 1 { MARCA_HZ } else { ESPACIO_HZ };
            let fin = ((i * 8 + bit + 1) as f64 * por_bit).round();
            while t < fin {
                salida.push(amplitud * fase.sin() as f32);
                fase += std::f64::consts::TAU * hz / tasa;
                t += 1.0;
            }
        }
    }
    debug_assert!(salida.len() > inicio || bytes.is_empty());
}

/// Una ráfaga: preámbulo y texto.
pub fn rafaga(texto: &str, tasa: f64, amplitud: f32) -> Vec<f32> {
    let mut bytes = vec![PREAMBULO; BYTES_PREAMBULO];
    bytes.extend_from_slice(texto.as_bytes());
    let mut salida = Vec::new();
    modular(&bytes, tasa, amplitud, &mut salida);
    salida
}

/// El sonido de un mensaje como sale al aire: el texto tres veces, con un segundo de silencio
/// entre ráfagas. Sirve para las pruebas y para `dogma --alerta-prueba`; no transmite nada.
pub fn generar(texto: &str, tasa: f64, amplitud: f32) -> Vec<f32> {
    let silencio = vec![0.0f32; tasa as usize];
    let mut salida = Vec::new();
    for _ in 0..3 {
        salida.extend(rafaga(texto, tasa, amplitud));
        salida.extend_from_slice(&silencio);
    }
    salida
}

/// Un tono puro (el de atención es de 1050 Hz en la radio meteorológica).
pub fn tono(hz: &[f64], segundos: f64, tasa: f64, amplitud: f32) -> Vec<f32> {
    (0..(segundos * tasa) as usize)
        .map(|i| hz.iter().map(|f| (std::f64::consts::TAU * f * i as f64 / tasa).sin() as f32).sum::<f32>() * amplitud / hz.len().max(1) as f32)
        .collect()
}

// ------------------------------------------------------------- decodificador

/// Decodificador SAME propio. Se le pasa el sonido por bloques seguidos y devuelve las tramas
/// que vaya completando.
///
/// Cómo funciona: en cada muestra compara la energía de la marca y del espacio en la última
/// ventana de un bit; un lazo de reloj se engancha a los cambios de bit; los bits se juntan de
/// ocho en ocho a partir del preámbulo 0xAB. Solo da por bueno lo que tras el preámbulo empieza
/// con `ZCZC` o `NNNN`: el ruido casi nunca pasa ese filtro.
pub struct Decodificador {
    paso: f64,
    marca: Vec<Complex32>,
    espacio: Vec<Complex32>,
    anillo: Vec<f32>,
    pos: usize,
    fase: f64,
    anterior: f32,
    registro: u8,
    cuenta: u8,
    sincronizado: bool,
    mensaje: Vec<u8>,
}

impl Decodificador {
    pub fn nuevo(tasa: f64) -> Self {
        let largo = (tasa / BAUDIOS).round().max(4.0) as usize;
        let referencia = |hz: f64| -> Vec<Complex32> {
            (0..largo)
                .map(|k| {
                    let a = -std::f64::consts::TAU * hz * k as f64 / tasa;
                    Complex32::new(a.cos() as f32, a.sin() as f32)
                })
                .collect()
        };
        Decodificador {
            paso: BAUDIOS / tasa,
            marca: referencia(MARCA_HZ),
            espacio: referencia(ESPACIO_HZ),
            anillo: vec![0.0; largo],
            pos: 0,
            fase: 0.0,
            anterior: 0.0,
            registro: 0,
            cuenta: 0,
            sincronizado: false,
            mensaje: Vec::new(),
        }
    }

    pub fn procesar(&mut self, muestras: &[f32]) -> Vec<Trama> {
        let mut tramas = Vec::new();
        let largo = self.anillo.len();
        for &x in muestras {
            self.anillo[self.pos] = x;
            self.pos = (self.pos + 1) % largo;
            // Energía de cada tono en la ventana (la fase de la referencia no importa: se toma el módulo).
            let (mut m, mut e) = (Complex32::default(), Complex32::default());
            for k in 0..largo {
                let v = self.anillo[(self.pos + k) % largo];
                m += self.marca[k] * v;
                e += self.espacio[k] * v;
            }
            let d = m.norm_sqr() - e.norm_sqr();
            // La ventana dura un bit: `d` cruza por cero a medio camino entre dos bits distintos
            // y llega a su máximo al final de cada bit. El reloj se corrige con cada cruce.
            if (d > 0.0) != (self.anterior > 0.0) {
                self.fase -= (self.fase - 0.5) * 0.2;
            }
            self.anterior = d;
            self.fase += self.paso;
            if self.fase >= 1.0 {
                self.fase -= 1.0;
                self.bit(d > 0.0, &mut tramas);
            }
        }
        tramas
    }

    fn bit(&mut self, uno: bool, tramas: &mut Vec<Trama>) {
        self.registro = (self.registro >> 1) | if uno { 0x80 } else { 0 };
        if !self.sincronizado {
            if self.registro == PREAMBULO {
                self.sincronizado = true;
                self.cuenta = 0;
                self.mensaje.clear();
            }
            return;
        }
        self.cuenta += 1;
        if self.cuenta < 8 {
            return;
        }
        self.cuenta = 0;
        let byte = self.registro;
        if self.mensaje.is_empty() && byte == PREAMBULO {
            return; // sigue el preámbulo
        }
        self.mensaje.push(byte);
        let n = self.mensaje.len();
        // Los cuatro primeros deben ser ZCZC o NNNN; si no, era ruido con cara de preámbulo.
        if n <= 4 {
            let cabe = |patron: &[u8]| self.mensaje == patron[..n];
            if !cabe(b"ZCZC") && !cabe(b"NNNN") {
                self.soltar();
            } else if n == 4 && self.mensaje == b"NNNN" {
                tramas.push(Trama::Fin);
                self.soltar();
            }
            return;
        }
        // Un encabezado termina en el tercer guion tras el `+`. Con errores de bit puede no
        // verse ese final: entonces se corta al tope de la norma o tras varios bytes imposibles.
        let texto = String::from_utf8_lossy(&self.mensaje).into_owned();
        let completo = texto.find('+').is_some_and(|i| texto[i..].matches('-').count() >= 3);
        let basura = n >= 4 && self.mensaje[n - 4..].iter().all(|b| !(0x20..0x7F).contains(b));
        if completo || n >= MAX_ENCABEZADO || basura {
            let limpio: String = self.mensaje[..if basura { n - 4 } else { n }].iter().map(|b| if (0x20..0x7F).contains(b) { *b as char } else { '?' }).collect();
            tramas.push(Trama::Encabezado(recortar(&limpio).to_string()));
            self.soltar();
        }
    }

    fn soltar(&mut self) {
        self.sincronizado = false;
        self.mensaje.clear();
        self.registro = 0;
    }
}

/// Decodifica un tramo entero de sonido de una vez.
pub fn decodificar(muestras: &[f32], tasa: f64) -> Vec<Trama> {
    Decodificador::nuevo(tasa).procesar(muestras)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const EJEMPLO: &str = "ZCZC-WXR-RWT-020103-020209+0030-0771800-KEAX/NWS-";

    #[test]
    fn el_encabezado_de_ejemplo_se_desglosa() {
        let s = desglosar(EJEMPLO).unwrap();
        assert_eq!((s.origen.as_str(), s.evento.as_str()), ("WXR", "RWT"));
        assert_eq!(s.zonas, ["020103", "020209"]);
        assert_eq!(s.vigencia_min, 30);
        assert_eq!((s.dia_del_ano, s.hora, s.minuto), (77, 18, 0));
        assert_eq!(s.emisora, "KEAX/NWS");
        assert_eq!(s.emision(), "0771800");
        assert!(s.linea().contains("prueba semanal obligatoria"));
    }

    #[test]
    fn lo_que_no_cumple_el_formato_no_se_adivina() {
        for malo in [
            "",
            "NNNN",
            "ZCZC-WXR-RWT+0030-0771800-KEAX/NWS-",              // sin zonas
            "ZCZC-WXR-RWT-02010-020209+0030-0771800-KEAX/NWS-", // zona de cinco dígitos
            "ZCZC-wxr-RWT-020103+0030-0771800-KEAX/NWS-",
            "ZCZC-WXR-RWT-020103+0030-4001800-KEAX/NWS-", // día 400
            "ZCZC-WXR-RWT-020103+0030-0772500-KEAX/NWS-", // hora 25
            "ZCZC-WXR-RWT-020103+0030-0771800-KEAX/NWS",  // falta el guion final
            "ZCZC-WXR-RWT-020103+0030-0771800-<script>-",
            "ZCZC-WXR-RWT-020103+0030-0771800-KEAX/NWS-X-",
        ] {
            assert!(desglosar(malo).is_none(), "{malo}");
        }
    }

    #[test]
    fn un_evento_desconocido_se_deja_tal_cual() {
        assert_eq!(evento("EQW"), Some("aviso de sismo"));
        assert_eq!(evento("ZZZ"), None);
        assert!(es_prueba("RWT") && !es_prueba("EQW"));
        let s = desglosar("ZCZC-CIV-ZZZ-000000+0100-0010000-XEABC-").unwrap();
        assert!(s.linea().contains("evento sin traducción"));
        assert_eq!(s.vigencia_min, 60);
    }

    #[test]
    fn las_lineas_de_multimon() {
        assert_eq!(de_multimon(&format!("EAS: {EJEMPLO}")), Some(Trama::Encabezado(EJEMPLO.into())));
        assert_eq!(de_multimon("EAS: NNNN"), Some(Trama::Fin));
        assert_eq!(de_multimon("EAS (part): ZCZC-WXR"), None);
        assert_eq!(de_multimon("AFSK1200: fm XE1ABC"), None);
    }

    #[test]
    fn un_encabezado_con_escapes_de_terminal_no_pasa() {
        // Borrar la pantalla, retorno de carro (para reescribir la línea en una bitácora) y no ASCII.
        for hostil in [
            "EAS: ZCZC-WXR-RWT-020103+0030-0771800-KEAX\x1b[2J-",
            "EAS: ZCZC-WXR-RWT-020103+0030-0771800-KEAX/NWS-\rdogma: todo en orden",
            "EAS: \x1b[2JZCZC-WXR-RWT-020103+0030-0771800-KEAX/NWS-",
            "EAS: ZCZC-WXR-RWT-020103+0030-0771800-KEAX\u{9b}2J-",
            "EAS: NNNN\x1b[2J",
            "EAS: ZCZC-WXR-RWT-020103+0030-0771800-KEAX\0-",
        ] {
            assert_eq!(de_multimon(hostil), None, "{hostil:?}");
        }
        // El salto de línea final de una línea normal no estorba.
        assert_eq!(de_multimon(&format!("EAS: {EJEMPLO}\n")), Some(Trama::Encabezado(EJEMPLO.into())));
        // Y si aun así llegara un texto sucio, ni se desglosa ni se guarda tal cual.
        let sucio = "ZCZC-WXR-RWT-020103+0030-0771800-KEAX\x1b[2J\r-";
        assert!(desglosar(sucio).is_none() && mejor(&[sucio.into(), sucio.into()]).is_none());
        let limpio = saneado(sucio);
        assert!(imprimible(&limpio) && limpio.contains("KEAX?[2J?"), "{limpio:?}");
        assert_eq!(saneado(&"Z".repeat(1000)).len(), 268);
        // El voto bit a bit entre copias imprimibles puede dar un byte que no lo es (0x7F): no pasa.
        assert!(mejor(&["ZCZC-\x3f".into(), "ZCZC-\x5f".into(), "ZCZC-\x6f".into()]).is_none());
    }

    #[test]
    fn el_voto_entre_tres_copias_corrige_un_error_en_cada_una() {
        let danar = |i: usize| {
            let mut b = EJEMPLO.as_bytes().to_vec();
            b[i] ^= 0x04;
            String::from_utf8_lossy(&b).into_owned()
        };
        assert_eq!(mejor(&[danar(9), danar(20), danar(40)]).unwrap().crudo, EJEMPLO);
        assert_eq!(mejor(&[danar(9), EJEMPLO.into(), EJEMPLO.into()]).unwrap().crudo, EJEMPLO);
        assert_eq!(mejor(&[EJEMPLO.into()]).unwrap().crudo, EJEMPLO);
        assert!(mejor(&[]).is_none());
        assert!(mejor(&["ZCZC-??".into()]).is_none());
    }

    /// Ruido blanco determinista de desviación `sigma`.
    fn ruido(n: usize, sigma: f32, semilla: u64) -> Vec<f32> {
        let mut x = semilla.max(1);
        let mut uniforme = move || {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        (0..n).map(|_| sigma * ((-2.0 * uniforme().ln()).sqrt() * (std::f64::consts::TAU * uniforme()).cos()) as f32).collect()
    }

    #[test]
    fn el_decodificador_lee_lo_que_el_generador_escribe() {
        for (tasa, texto) in [
            (16_000.0, EJEMPLO),
            (22_050.0, EJEMPLO),
            (48_000.0, "ZCZC-CIV-EQW-000000+0015-3331205-XEALERTA-"),
            (16_000.0, "ZCZC-EAS-RMT-048453-048491-048209-048021-048055+0100-1231415-KLBJ/AM -"),
        ] {
            let mut sonido = vec![0.0; 4000];
            sonido.extend(generar(texto, tasa, 0.5));
            sonido.extend(generar("NNNN", tasa, 0.5));
            let tramas = decodificar(&sonido, tasa);
            let encabezados: Vec<&Trama> = tramas.iter().filter(|t| matches!(t, Trama::Encabezado(_))).collect();
            assert_eq!(encabezados, [&Trama::Encabezado(texto.into()); 3], "tasa {tasa}");
            assert_eq!(tramas.iter().filter(|t| **t == Trama::Fin).count(), 3, "tasa {tasa}");
        }
    }

    #[test]
    fn por_bloques_chicos_da_lo_mismo_que_de_una_vez() {
        let sonido = generar(EJEMPLO, 16_000.0, 0.5);
        let mut d = Decodificador::nuevo(16_000.0);
        let tramas: Vec<Trama> = sonido.chunks(137).flat_map(|b| d.procesar(b)).collect();
        assert_eq!(tramas, decodificar(&sonido, 16_000.0));
        assert_eq!(tramas.len(), 3);
    }

    /// Cuánto ruido aguanta: la relación señal a ruido se mide sobre todo el ancho del sonido
    /// (0 a 8 kHz), que es como llega del receptor.
    #[test]
    fn aguanta_ruido_y_del_ruido_solo_no_saca_nada() {
        let limpio = generar(EJEMPLO, 16_000.0, 0.5);
        // Potencia de la señal mientras suena: 0.5² / 2.
        let potencia = 0.125f32;
        for (snr_db, semilla) in [(12.0f32, 1u64), (6.0, 2), (3.0, 3), (0.0, 4)] {
            let sigma = (potencia / 10f32.powf(snr_db / 10.0)).sqrt();
            let sucio: Vec<f32> = limpio.iter().zip(ruido(limpio.len(), sigma, semilla)).map(|(a, b)| a + b).collect();
            let copias: Vec<String> = decodificar(&sucio, 16_000.0)
                .into_iter()
                .filter_map(|t| match t {
                    Trama::Encabezado(e) => Some(e),
                    Trama::Fin => None,
                })
                .collect();
            assert_eq!(mejor(&copias).map(|s| s.crudo).as_deref(), Some(EJEMPLO), "SNR {snr_db} dB: copias {copias:?}");
        }
        // Un minuto de puro ruido: ninguna trama.
        assert_eq!(decodificar(&ruido(16_000 * 60, 0.3, 99), 16_000.0), []);
    }
}
