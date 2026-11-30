//! Dixie, la mascota del agente, dibujada con las piezas del muro: un cuerpo hexagonal de trazo
//! fino, un visor con dos ojos, dos antenas y un núcleo que late. Todo son líneas y polígonos de
//! egui en los colores del muro; nada de imágenes. El gesto lo decide `crate::mascota`.
//!
//! Se dibuja en un cuadrado de 100 x 100 «pasos» centrado en (0, 0): x hacia la derecha, y hacia
//! abajo. Cada gesto tiene de 2 a 4 cuadros de animación; el muro avanza uno cada medio segundo.

use super::*;
use crate::mascota::Gesto;

/// El color que manda en cada gesto (trazo del cuerpo, ojos y rótulo del panel).
pub(super) fn color(g: Gesto) -> Color32 {
    match g {
        Gesto::Hallazgo | Gesto::Fastidio | Gesto::Duda => AMBAR,
        Gesto::Alarma => ROJO,
        Gesto::Dormida => VERDE_MEDIO,
        _ => VERDE,
    }
}

/// Pincel de la mascota: convierte pasos en píxeles dentro de su cuadrado.
struct Lienzo<'a> {
    p: &'a Painter,
    centro: Pos2,
    paso: f32,
}

impl Lienzo<'_> {
    fn en(&self, x: f32, y: f32) -> Pos2 {
        self.centro + vec2(x, y) * self.paso
    }

    /// Trazo de `grosor` pasos; nunca menos de un píxel y medio, para que se lea en chico.
    fn trazo(&self, grosor: f32, c: Color32) -> Stroke {
        Stroke::new((grosor * self.paso).max(1.5), c)
    }

    fn linea(&self, puntos: &[(f32, f32)], grosor: f32, c: Color32) {
        self.p.add(Shape::line(puntos.iter().map(|(x, y)| self.en(*x, *y)).collect(), self.trazo(grosor, c)));
    }

    /// Polígono convexo relleno.
    fn poligono(&self, puntos: &[(f32, f32)], relleno: Color32, grosor: f32, borde: Color32) {
        self.p.add(Shape::convex_polygon(puntos.iter().map(|(x, y)| self.en(*x, *y)).collect(), relleno, self.trazo(grosor, borde)));
    }

    fn caja(&self, x: f32, y: f32, ancho: f32, alto: f32, c: Color32) {
        self.p.rect_filled(Rect::from_center_size(self.en(x, y), vec2(ancho, alto) * self.paso), 0.0, c);
    }

    /// Hexágono con un vértice arriba, como los del resto del muro.
    fn hexagono(&self, x: f32, y: f32, radio: f32, relleno: Color32, grosor: f32, borde: Color32) {
        let puntos: Vec<(f32, f32)> = (0..6)
            .map(|i| {
                let a = std::f32::consts::PI / 3.0 * i as f32 + std::f32::consts::PI / 6.0;
                (x + a.cos() * radio, y + a.sin() * radio)
            })
            .collect();
        self.poligono(&puntos, relleno, grosor, borde);
    }

    /// Arco de circunferencia entre dos ángulos (grados; 0 = derecha, 90 = abajo).
    fn arco(&self, x: f32, y: f32, radio: f32, desde: f32, hasta: f32, grosor: f32, c: Color32) {
        let puntos: Vec<(f32, f32)> = (0..=10)
            .map(|i| {
                let a = (desde + (hasta - desde) * i as f32 / 10.0).to_radians();
                (x + a.cos() * radio, y + a.sin() * radio)
            })
            .collect();
        self.linea(&puntos, grosor, c);
    }
}

/// Dibuja a Dixie con el gesto `g` en su cuadro `cuadro` dentro del cuadrado `r`.
pub(super) fn dibujar(l: &L, r: Rect, g: Gesto, cuadro: u32) {
    let lado = r.width().min(r.height());
    let d = Lienzo { p: l.p, centro: r.center(), paso: lado / 100.0 };
    let cuadro = cuadro % g.cuadros();
    let principal = color(g);
    let tenue = if g == Gesto::Alarma { Color32::from_rgb(0x55, 0x10, 0x0a) } else { VERDE_TENUE };
    let fondo = Color32::from_rgb(0, 6, 2);
    let late = cuadro % 2 == 0;

    // Suelo: una línea de instrumento con sus marcas, como las de las gráficas.
    d.linea(&[(-34.0, 43.0), (34.0, 43.0)], 0.6, tenue);
    for x in [-34.0, -17.0, 0.0, 17.0, 34.0] {
        d.linea(&[(x, 43.0), (x, 45.5)], 0.6, tenue);
    }

    // Antenas: cada gesto las lleva distinto.
    let (izq, der): (Vec<(f32, f32)>, Vec<(f32, f32)>) = match g {
        Gesto::Dormida => (vec![(-12.0, -28.0), (-20.0, -33.0), (-27.0, -30.0)], vec![(12.0, -28.0), (20.0, -33.0), (27.0, -30.0)]),
        Gesto::Duda => (vec![(-12.0, -28.0), (-16.0, -42.0)], vec![(12.0, -28.0), (15.0, -36.0), (22.0, -38.0)]),
        Gesto::Fastidio => (vec![(-12.0, -28.0), (-17.0, -33.0), (-12.0, -37.0), (-17.0, -42.0)], vec![(12.0, -28.0), (17.0, -33.0), (12.0, -37.0), (17.0, -42.0)]),
        Gesto::Escuchando | Gesto::Alarma | Gesto::Hallazgo => (vec![(-12.0, -28.0), (-14.0, -43.0)], vec![(12.0, -28.0), (14.0, -43.0)]),
        _ => (vec![(-12.0, -28.0), (-17.0, -41.0)], vec![(12.0, -28.0), (17.0, -41.0)]),
    };
    for antena in [&izq, &der] {
        d.linea(antena, 1.6, principal);
        let (x, y) = *antena.last().expect("toda antena tiene punta");
        let encendida = match g {
            Gesto::Alarma | Gesto::Hallazgo => late,
            Gesto::Dormida => false,
            _ => true,
        };
        d.hexagono(x, y, 3.0, if encendida { principal } else { NEGRO }, 1.2, principal);
    }
    // Escuchando: ondas que salen de las antenas, una más en cada cuadro.
    if g == Gesto::Escuchando {
        for (x, y) in [*izq.last().unwrap(), *der.last().unwrap()] {
            for onda in 0..cuadro {
                let radio = 6.0 + 5.0 * onda as f32;
                let lado_onda = if x < 0.0 { 180.0 } else { 0.0 };
                d.arco(x, y, radio, lado_onda - 60.0, lado_onda + 60.0, 1.2, if onda == 2 { VERDE_MEDIO } else { AMBAR });
            }
        }
    }

    // Patas cortas.
    for x in [-14.0, 14.0] {
        d.linea(&[(x, 30.0), (x, 38.0)], 1.6, principal);
        d.linea(&[(x - 5.0, 38.0), (x + 5.0, 38.0)], 1.6, principal);
    }

    // Cuerpo: hexágono ancho de trazo doble (el de fuera manda, el de dentro es un filete).
    let cuerpo = [(-40.0, 1.0), (-23.0, -28.0), (23.0, -28.0), (40.0, 1.0), (23.0, 30.0), (-23.0, 30.0)];
    let relleno = if g == Gesto::Alarma && late { Color32::from_rgb(0x30, 0x06, 0x03) } else { fondo };
    d.poligono(&cuerpo, relleno, 2.2, principal);
    let filete: Vec<(f32, f32)> = cuerpo.iter().map(|(x, y)| (x * 0.88, 1.0 + (y - 1.0) * 0.86)).collect();
    d.poligono(&filete, Color32::TRANSPARENT, 0.6, tenue);
    // Asas en los vértices de los lados.
    d.linea(&[(-40.0, 1.0), (-46.0, 1.0)], 1.6, principal);
    d.linea(&[(40.0, 1.0), (46.0, 1.0)], 1.6, principal);

    // Visor: una franja oscura con dos esquinas cortadas, como los paneles.
    let visor = [(-22.0, -19.0), (26.0, -19.0), (26.0, 0.0), (22.0, 4.0), (-26.0, 4.0), (-26.0, -15.0)];
    d.poligono(&visor, if g == Gesto::Dormida { NEGRO } else { VERDE_FONDO }, 1.0, if g == Gesto::Alarma { ROJO } else { VERDE_MEDIO });

    // Ojos y boca.
    let (ox, oy) = (12.0, -8.5);
    match g {
        Gesto::Reposo => {
            // Parpadea en el último cuadro.
            let alto = if cuadro == 3 { 1.6 } else { 11.0 };
            for x in [-ox, ox] {
                d.caja(x, oy, 6.0, alto, principal);
            }
            d.linea(&[(-4.0, 0.5), (4.0, 0.5)], 1.2, VERDE_MEDIO);
        }
        Gesto::Escuchando => {
            // Mira hacia arriba, a las antenas.
            for x in [-ox, ox] {
                d.caja(x, oy - 2.5, 6.0, 9.0, principal);
            }
            d.hexagono(0.0, 0.5, 1.8, NEGRO, 1.0, principal);
        }
        Gesto::Analizando => {
            // Los ojos siguen a una línea de barrido que cruza el visor.
            let barrido = -18.0 + 12.0 * cuadro as f32;
            let mira = -3.0 + 2.0 * cuadro as f32;
            for x in [-ox, ox] {
                d.caja(x + mira, oy, 7.0, 7.0, principal);
            }
            d.linea(&[(barrido, -17.5), (barrido, 2.5)], 1.0, AMBAR);
            d.linea(&[(-4.0, 0.5), (4.0, 0.5)], 1.2, VERDE_MEDIO);
        }
        Gesto::Hallazgo => {
            // Ojos contentos (dos cuñas) y sonrisa.
            for x in [-ox, ox] {
                d.linea(&[(x - 5.0, oy + 3.0), (x, oy - 4.0), (x + 5.0, oy + 3.0)], 2.2, principal);
            }
            d.linea(&[(-6.0, -1.5), (-3.0, 1.5), (3.0, 1.5), (6.0, -1.5)], 1.6, principal);
            // Chispas alrededor, en otro sitio en cada cuadro.
            let chispas: [(f32, f32); 3] = if late { [(-36.0, -34.0), (38.0, -24.0), (-44.0, -14.0)] } else { [(36.0, -36.0), (-38.0, -26.0), (45.0, -12.0)] };
            for (x, y) in chispas {
                d.linea(&[(x - 4.0, y), (x + 4.0, y)], 1.2, AMBAR);
                d.linea(&[(x, y - 4.0), (x, y + 4.0)], 1.2, AMBAR);
            }
        }
        Gesto::Duda => {
            // Un ojo chico y otro muy abierto, con la ceja levantada.
            d.caja(-ox, oy + 1.0, 5.0, 6.0, principal);
            d.hexagono(ox, oy, 6.0, NEGRO, 1.6, principal);
            d.caja(ox + if late { 1.5 } else { -1.5 }, oy, 3.0, 3.0, principal);
            d.linea(&[(-17.0, oy - 5.0), (-7.0, oy - 5.0)], 1.4, principal);
            d.linea(&[(6.0, -17.5), (18.0, -18.5)], 1.4, principal);
            d.linea(&[(-4.0, 1.5), (4.0, -0.5)], 1.4, principal);
            // Un signo de interrogación de trazos que sube y baja.
            let dy = if late { 0.0 } else { -3.0 };
            d.arco(38.0, -36.0 + dy, 5.0, 180.0, 400.0, 1.6, AMBAR);
            d.linea(&[(41.2, -32.2 + dy), (38.0, -28.5 + dy), (38.0, -25.5 + dy)], 1.6, AMBAR);
            d.caja(38.0, -20.5 + dy, 2.4, 2.4, AMBAR);
        }
        Gesto::Fastidio => {
            // Ceño fruncido, ojos entrecerrados y la boca hecha un garabato.
            for (x, signo) in [(-ox, 1.0), (ox, -1.0)] {
                d.caja(x, oy + 1.5, 8.0, 3.5, principal);
                d.linea(&[(x - 6.0 * signo, oy - 5.5), (x + 6.0 * signo, oy - 1.5)], 1.6, principal);
            }
            let dy = if late { 0.0 } else { 1.2 };
            d.linea(&[(-7.0, 1.5 - dy), (-3.5, -0.8 + dy), (0.0, 1.5 - dy), (3.5, -0.8 + dy), (7.0, 1.5 - dy)], 1.2, principal);
            // Ruido a los lados: rayas quebradas que cambian con el cuadro.
            for lado_ruido in [-1.0, 1.0] {
                let x = 47.0 * lado_ruido;
                let dx = if late { 2.5 } else { -2.5 };
                d.linea(&[(x, -22.0), (x + dx, -17.0), (x - dx, -12.0), (x + dx, -7.0), (x, -2.0)], 1.0, VERDE_MEDIO);
            }
        }
        Gesto::Alarma => {
            // Ojos en cruz, y una franja de advertencia en el pecho.
            for x in [-ox, ox] {
                d.linea(&[(x - 4.5, oy - 4.5), (x + 4.5, oy + 4.5)], 2.0, principal);
                d.linea(&[(x - 4.5, oy + 4.5), (x + 4.5, oy - 4.5)], 2.0, principal);
            }
            d.linea(&[(-5.0, 1.0), (5.0, 1.0)], 1.4, principal);
        }
        Gesto::Informe => {
            // Mira hacia abajo, a lo que escribe.
            for x in [-ox, ox] {
                d.caja(x + 2.0, oy + 3.0, 6.0, 6.0, principal);
                d.linea(&[(x - 4.0, oy - 2.5), (x + 6.0, oy - 2.5)], 1.2, principal);
            }
            d.linea(&[(-3.0, 1.0), (3.0, 1.0)], 1.2, VERDE_MEDIO);
        }
        Gesto::Dormida => {
            for x in [-ox, ox] {
                d.linea(&[(x - 5.0, oy + 1.0), (x + 5.0, oy + 1.0)], 1.6, principal);
            }
            // Zetas de trazos que suben, una más en cada cuadro.
            for z in 0..cuadro.min(3) {
                let (x, y, t) = (30.0 + 6.0 * z as f32, -30.0 - 7.0 * z as f32, 2.5 + 1.0 * z as f32);
                d.linea(&[(x - t, y - t), (x + t, y - t), (x - t, y + t), (x + t, y + t)], 1.2, VERDE_MEDIO);
            }
        }
    }

    // Núcleo: un hexágono en el pecho que late (en alarma lo tapa la franja de advertencia).
    if g == Gesto::Alarma {
        let banda = Rect::from_min_max(d.en(-24.0, 11.0), d.en(24.0, 22.0));
        l.p.rect_filled(banda, 0.0, NEGRO);
        let recortado = l.p.with_clip_rect(banda);
        let franjas = Lienzo { p: &recortado, centro: d.centro, paso: d.paso };
        let corrido = if late { 0.0 } else { 6.0 };
        let mut x = -40.0 + corrido;
        while x < 30.0 {
            franjas.poligono(&[(x, 22.0), (x + 11.0, 11.0), (x + 17.0, 11.0), (x + 6.0, 22.0)], ROJO, 0.0, ROJO);
            x += 12.0;
        }
        d.linea(&[(-24.0, 11.0), (24.0, 11.0), (24.0, 22.0), (-24.0, 22.0), (-24.0, 11.0)], 1.0, ROJO);
    } else {
        let (radio, relleno) = match g {
            Gesto::Dormida => (4.0, if cuadro == 0 { VERDE_TENUE } else { NEGRO }),
            Gesto::Hallazgo => (if late { 7.0 } else { 5.5 }, AMBAR),
            Gesto::Informe | Gesto::Analizando => (5.0, if late { principal } else { VERDE_MEDIO }),
            _ => (if late { 6.0 } else { 4.5 }, principal),
        };
        d.hexagono(0.0, 16.5, 9.0, NEGRO, 0.8, tenue);
        d.hexagono(0.0, 16.5, radio, relleno, 1.0, principal);
        // Dos rayas a cada lado del núcleo, como rejillas.
        for x in [-21.0, 15.0] {
            d.linea(&[(x, 14.0), (x + 6.0, 14.0)], 0.8, tenue);
            d.linea(&[(x, 19.0), (x + 6.0, 19.0)], 0.8, tenue);
        }
    }

    // Informe: una hoja con esquina cortada que se va llenando de renglones.
    if g == Gesto::Informe {
        d.poligono(&[(27.0, 14.0), (45.0, 14.0), (49.0, 18.0), (49.0, 42.0), (27.0, 42.0)], NEGRO, 1.4, principal);
        for renglon in 0..=cuadro.min(3) {
            let y = 21.0 + 5.5 * renglon as f32;
            let ancho = if renglon == cuadro { 8.0 } else { 15.0 };
            d.linea(&[(31.0, y), (31.0 + ancho, y)], 1.2, if renglon == cuadro { AMBAR } else { VERDE_MEDIO });
        }
    }
}
