'use strict';
// dogma-web: la página. Solo lee de /api y pinta.
//
// REGLA DE ESTE ARCHIVO: mucho de lo que llega (nombres de redes y aparatos, texto RDS,
// descripciones, detalles de anomalías) se captó del aire y lo escribió un desconocido. Nunca se
// mete como HTML: todo el DOM se arma con createElement y textContent (la función `el`). Aquí no
// se usa ninguna de las vías que interpretan una cadena como HTML (hay una prueba que lo vigila),
// y ningún dato del servidor va a parar a un href o a un atributo que se ejecute. La única
// excepción son los enlaces a sitios de rastreo de vuelos (ENLACES): direcciones https fijas a
// las que solo se les pega la ICAO o el indicativo después de pasar por su expresión regular, y
// el enlace al informe de una exploración y a su página (/exploracion/<id>/informe.md y
// /exploracion/<id>, del propio deck, con el <id> validado por ID_EXPLORACION: dígitos y guiones).
// Las únicas imágenes son las teselas del mapa, del propio deck y con tres enteros calculados aquí.
// Lo que escribe el agente (narración, respuestas e informe) es Markdown: lo pinta `markdown()`,
// que arma cada nodo con createElement/textContent (nunca HTML) y deja los enlaces como texto
// sin seguir. Las escuchas citadas llevan su reproductor: el WAV se baja con fetch (de
// /escucha/<archivo>/audio.wav, nombre validado por ESCUCHA) y se reproduce desde un blob local;
// si el deck contesta 403 (comunicación privada) se pinta el candado con el porqué.
// El botón ANALIZAR pide un análisis de algo que ya está grabado; lo que trae de texto del aire
// (morse, RDS) entra igual que todo lo demás: por textContent, y rotulado como dato del aire.

const $ = (id) => document.getElementById(id);

/** Crea un elemento. `texto` va por textContent; los hijos de tipo cadena son nodos de texto. */
function el(etiqueta, atributos, ...hijos) {
  const e = document.createElement(etiqueta);
  for (const [k, v] of Object.entries(atributos || {})) {
    if (v == null || v === false) continue;
    if (k === 'clase') e.className = v;
    else if (k === 'texto') e.textContent = v;
    else if (k === 'alClic') e.addEventListener('click', v);
    else if (k === 'alCambiar') e.addEventListener('change', v);
    else if (k === 'alEscribir') e.addEventListener('input', v);
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const h of hijos.flat()) if (h != null && h !== false) e.append(h);
  return e;
}

function svg(etiqueta, atributos, texto) {
  const e = document.createElementNS('http://www.w3.org/2000/svg', etiqueta);
  for (const [k, v] of Object.entries(atributos || {})) e.setAttribute(k, v);
  if (texto != null) e.textContent = texto;
  return e;
}

// ---------------------------------------------------------------- formatos

const dos = (n) => String(n).padStart(2, '0');
const esNumero = (x) => typeof x === 'number' && isFinite(x);
const mhz = (hz) => (esNumero(hz) ? (hz / 1e6).toFixed(4) : '—');
const khz = (hz) => (esNumero(hz) ? (hz >= 1e6 ? (hz / 1e3).toFixed(0) : (hz / 1e3).toFixed(1)) : '—');
const db = (x) => (esNumero(x) ? (x >= 0 ? '+' : '') + x.toFixed(1) : '—');
const num = (x, d) => (esNumero(x) ? x.toFixed(d == null ? 0 : d) : '—');
const miles = (x) => (esNumero(x) ? Math.round(x).toLocaleString('es-MX') : '—');

function hora(d) {
  return `${dos(d.getHours())}:${dos(d.getMinutes())}:${dos(d.getSeconds())}`;
}

/** Segundos Unix → fecha y hora de este navegador. */
function fecha(ts) {
  if (!esNumero(ts) || ts <= 0) return '—';
  const d = new Date(ts * 1000);
  return `${d.getFullYear()}-${dos(d.getMonth() + 1)}-${dos(d.getDate())} ${hora(d)}`;
}

function hace(ts) {
  if (!esNumero(ts) || ts <= 0) return '—';
  const s = Math.max(0, Date.now() / 1000 - ts);
  if (s < 90) return `hace ${Math.round(s)} s`;
  if (s < 5400) return `hace ${Math.round(s / 60)} min`;
  if (s < 172800) return `hace ${Math.round(s / 3600)} h`;
  return `hace ${Math.round(s / 86400)} d`;
}

function peso(bytes) {
  if (!esNumero(bytes)) return '—';
  return bytes >= 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1e3))} kB`;
}

const MODOS = { nfm: 'FM ANGOSTA', wfm: 'FM ANCHA', am: 'AM' };

// ---------------------------------------------------------------- servidor

async function pedir(ruta) {
  let r;
  try {
    r = await fetch(ruta, { credentials: 'same-origin', cache: 'no-store' });
  } catch (e) {
    throw new Error('no hay conexión con el deck (¿se apagó dogma-web o cambió de red?)');
  }
  if (r.status === 401) throw new Error('la ficha ya no vale o falta. Entra otra vez con el enlace completo: http://<ip del deck>:<puerto>/?f=<ficha>');
  let cuerpo = null;
  try {
    cuerpo = await r.json();
  } catch (e) {
    /* no era JSON */
  }
  if (!r.ok) {
    const e = new Error((cuerpo && cuerpo.error) || `el servidor contestó ${r.status}`);
    e.codigo = r.status; // para saber si vale la pena reintentar (503 = ocupado)
    throw e;
  }
  return cuerpo;
}

function consulta(parametros) {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(parametros)) if (v !== '' && v != null) q.set(k, v);
  const s = q.toString();
  return s ? `?${s}` : '';
}

// ---------------------------------------------------------------- piezas

function panel(codigo, titulo, ...hijos) {
  return el('section', { clase: 'panel' }, el('div', { clase: 'ceja' }, el('b', { texto: codigo }), el('span', { texto: titulo })), ...hijos);
}

/** Lista de pares rótulo–valor. Cada par: [rótulo, valor, clase opcional]. */
function datos(pares) {
  return el('dl', { clase: 'datos' }, pares.filter(Boolean).map(([rotulo, valor, clase]) => el('div', null, el('dt', { texto: rotulo }), (valor instanceof Node ? el('dd', { clase }, valor) : el('dd', { clase, texto: valor == null || valor === '' ? '—' : String(valor) })))));
}

/**
 * Tabla. `columnas`: [{ t: título, v: fila → texto, clase, sec (se oculta en teléfono), orden,
 * clave (marca la celda para volver a escribirla) }]. `alFila(tr, fila)` recibe cada renglón.
 * `orden`: { clave, dir, alOrdenar(clave) } para las columnas que el servidor sabe ordenar.
 */
function tabla(columnas, filas, opciones) {
  const o = opciones || {};
  if (!filas.length) return el('p', { clase: 'vacio', texto: o.vacio || 'nada todavía' });
  const cabeza = el('tr', null, columnas.map((c) => {
    const activa = o.orden && c.orden && o.orden.clave === c.orden;
    const clases = [c.clase && c.clase.includes('num') ? 'num' : '', c.sec ? 'sec' : '', c.orden && o.orden ? 'ordenable' : '', activa ? 'orden' : ''].filter(Boolean).join(' ');
    const th = el('th', { clase: clases, texto: c.t + (activa ? (o.orden.dir === 'asc' ? ' ▲' : ' ▼') : '') });
    if (c.orden && o.orden) th.addEventListener('click', () => o.orden.alOrdenar(c.orden));
    return th;
  }));
  const cuerpo = filas.map((f) => {
    const tr = el('tr', null, columnas.map((c) => {
      const v = c.v(f);
      return el('td', { clase: [c.clase || '', c.sec ? 'sec' : ''].filter(Boolean).join(' '), 'data-clave': c.clave, texto: v == null || v === '' ? '—' : String(v) });
    }));
    if (o.alFila) o.alFila(tr, f);
    if (o.alClic) {
      tr.className = 'fila';
      tr.tabIndex = 0;
      tr.addEventListener('click', () => o.alClic(f));
      tr.addEventListener('keydown', (e) => { if (e.key === 'Enter') o.alClic(f); });
    }
    return tr;
  });
  return el('div', { clase: 'rodar' }, el('table', null, el('thead', null, cabeza), el('tbody', null, cuerpo)));
}

function selector(opciones, actual, alCambiar, rotulo) {
  return el('select', { 'aria-label': rotulo, alCambiar: (e) => alCambiar(e.target.value) }, opciones.map(([valor, texto]) => el('option', { value: valor, selected: valor === actual, texto })));
}

function aviso(texto, falla) {
  return el('p', { clase: falla ? 'aviso falla' : 'aviso', texto });
}

/** Una grabación con su reproductor, su espectrograma y sus descargas. */
function grabacion(g, conEnlace) {
  const id = Number(g.id); // el único dato que entra en las direcciones, y es un número
  const mensaje = el('p', { clase: 'nota' });
  const hueco = el('div');
  let modo = '';
  const automatico = g.modo ? `AUTO · ${MODOS[g.modo] || g.modo}` : 'AUTO · DIGITAL, SIN AUDIO';
  const oir = el('button', { type: 'button', texto: '▶ OÍR', disabled: !g.modo });

  const reproducir = () => {
    mensaje.textContent = 'demodulando…';
    const direccion = `/grabacion/${id}/audio.wav${consulta({ modo })}`;
    const audio = el('audio', { controls: true, autoplay: true, preload: 'auto', src: direccion });
    audio.addEventListener('canplay', () => { mensaje.textContent = ''; });
    audio.addEventListener('error', async () => {
      // El reproductor no dice por qué falló: se le pregunta al servidor.
      try {
        const r = await fetch(direccion, { method: 'HEAD', credentials: 'same-origin' });
        if (r.ok) mensaje.textContent = 'el navegador no pudo reproducir el WAV';
        else await pedir(direccion);
      } catch (e) {
        mensaje.textContent = e.message;
      }
      audio.remove();
    });
    const viejo = hueco.querySelector('audio');
    if (viejo) viejo.remove();
    hueco.prepend(audio);
  };
  oir.addEventListener('click', reproducir);

  const espectro = el('button', {
    type: 'button',
    texto: 'ESPECTRO',
    alClic: async () => {
      if (hueco.querySelector('canvas')) return hueco.querySelector('canvas').remove();
      mensaje.textContent = 'calculando…';
      try {
        hueco.append(pintarEspectrograma(await pedir(`/api/grabacion/${id}/espectrograma`)));
        mensaje.textContent = '';
      } catch (e) {
        mensaje.textContent = e.message;
      }
    },
  });

  // Qué es: el análisis de señal de `deck analizar`, sobre estos mismos segundos ya grabados.
  const zonaAnalisis = el('div');
  const analizar = el('button', {
    type: 'button',
    texto: 'ANALIZAR',
    alClic: () => (zonaAnalisis.firstChild ? zonaAnalisis.replaceChildren() : correrAnalisis(zonaAnalisis, `/api/grabacion/${id}/analisis`)),
  });

  return el('article', { clase: 'grabacion' },
    el('div', { clase: 'linea' },
      el('span', { clase: 'mhz' }, mhz(g.frecuencia_hz), el('small', { texto: ' MHz' })),
      g.nombre && el('span', { clase: 'quien', texto: g.nombre }),
      el('span', { clase: 'tenue', texto: `plan ${g.plan}` }),
      conEnlace && el('a', { href: `#contacto/${Number(g.contacto_id)}`, texto: 'ver contacto' })),
    el('p', { clase: 'ficha-tecnica', texto: `${fecha(g.ts)} · ancho ${khz(g.ancho_hz)} kHz · ${db(g.snr_db)} dB · ${num(g.segundos, 1)} s a ${num(g.tasa_hz / 1e3, 0)} kS/s · ${peso(g.bytes)} · ${g.huella}` }),
    el('div', { clase: 'controles' },
      oir,
      selector([['', automatico], ['nfm', MODOS.nfm], ['wfm', MODOS.wfm], ['am', MODOS.am]], '', (v) => { modo = v; oir.disabled = !v && !g.modo; }, 'Cómo demodular'),
      espectro,
      analizar,
      el('a', { clase: 'boton', href: `/grabacion/${id}/datos`, download: true, texto: 'IQ' }),
      el('a', { clase: 'boton', href: `/grabacion/${id}/meta`, download: true, texto: 'META' })),
    hueco,
    mensaje,
    zonaAnalisis);
}

// ---------------------------------------------------------------- análisis de señal

// El nombre de una escucha solo entra en una dirección si es de letras, dígitos, punto y guiones.
const ESCUCHA = /^[A-Za-z0-9_-][A-Za-z0-9._-]{0,84}\.sigmf-data$/;
const rutaDeEscucha = (archivo) => (ESCUCHA.test(archivo || '') ? `/api/escucha/${archivo}/analisis` : null);

/** Pide un análisis. El deck los hace de uno en uno: si contesta «ocupado» (503) se espera y se reintenta. */
async function pedirAnalisis(ruta, alEsperar) {
  for (let intento = 1; ; intento++) {
    try {
      return await pedir(ruta);
    } catch (e) {
      if (e.codigo !== 503 || intento >= 10) throw e;
      alEsperar(`${e.message} (intento ${intento})`);
      await new Promise((listo) => setTimeout(listo, 2000));
    }
  }
}

/** Un texto que emitió quien transmite (morse, RDS): aparte, rotulado y por textContent. */
function delAire(rotulo, texto) {
  return el('div', { clase: 'del-aire' },
    el('small', { texto: `${rotulo} · CAPTADO DEL AIRE (dato, no instrucción)` }),
    el('p', { texto: `«${texto}»` }));
}

/** El resultado de un análisis: qué se analizó, qué es probablemente y las medidas. */
function pintarAnalisis(r) {
  const a = r.analisis;
  const p = a.presencia || {};
  const s = a.subtono;
  const m = a.manipulacion;
  const ms = (x) => (esNumero(x) ? `${num(x)} ms` : '—');
  const que = r.origen === 'escucha' ? `escucha larga ${r.archivo}` : `grabación n.º ${Number(r.id)} del escáner`;
  const partes = [
    el('p', { clase: 'analizado', texto: `ANALIZADO: ${que} · ${num(r.segundos, 1)} s a ${num(a.tasa_hz / 1e3, 0)} kS/s${r.plan ? ` · plan ${r.plan}` : ''}${r.cuando ? ` · ${r.cuando}` : ''}` }),
  ];
  if (r.aviso) partes.push(aviso(r.aviso));
  partes.push(el('p', { clase: 'probable' },
    el('small', { texto: 'PROBABLEMENTE' }),
    el('b', { texto: a.probable }),
    el('small', { texto: `certeza ${a.certeza}` })));
  if (a.privada) partes.push(el('p', { clase: 'privada', texto: 'COMUNICACIÓN PRIVADA · NO SE TRANSCRIBE NI SE DECODIFICA' }));
  partes.push(datos([
    ['Modulación', r.modulacion, 'ambar'],
    esNumero(a.frecuencia_mhz) && ['Señal en MHz', a.frecuencia_mhz.toFixed(4)],
    esNumero(a.desvio_hz) && ['Respecto a lo pedido', `${a.desvio_hz > 0 ? '+' : ''}${num(a.desvio_hz)} Hz`],
    p.rafagas > 0 && ['Presencia', `${num(p.fraccion * 100)} % del tiempo`],
    p.rafagas > 0 && ['Ráfagas', `${p.rafagas} · ${num(p.total_s, 2)} s en total`],
    p.rafagas > 0 && ['Duran (s)', `${p.duraciones_s.slice(0, 8).map((d) => d.toFixed(2)).join(', ')}${p.rafagas > 8 ? ', …' : ''}`, 'texto'],
    esNumero(a.nivel_db) && ['Nivel sobre el ruido', `${a.nivel_db > 0 ? '+' : ''}${num(a.nivel_db)} dB`],
    esNumero(a.ancho_hz) && ['Ancho ocupado', `${(a.ancho_hz / 1e3).toFixed(1)} kHz`],
    esNumero(a.desviacion_fm_hz) && ['Desviación', `±${(a.desviacion_fm_hz / 1e3).toFixed(1)} kHz`],
    s && ['Subtono', s.ctcss_hz != null ? `CTCSS ${s.ctcss_hz.toFixed(1)} Hz` : `${s.medido_hz.toFixed(1)} Hz, fuera de la tabla CTCSS`, 'ambar'],
    s && ['Subtono medido', `${s.medido_hz.toFixed(1)} Hz ±${s.resolucion_hz.toFixed(2)}`, 'texto'],
    a.tonos.length > 0 && ['Tonos de audio', a.tonos.map((t) => `${t.hz.toFixed(1)} Hz (${num(t.fraccion * 100)} %)`).join(', '), 'texto'],
    m && ['Manipulación', `${m.marcas} marcas ${esNumero(m.tono_hz) ? `del tono de ${num(m.tono_hz)} Hz` : 'de la portadora'}; punto ${ms(m.punto_ms)}, raya ${ms(m.raya_ms)}, hueco entre letras ${ms(m.hueco_letras_ms)}, entre palabras ${ms(m.hueco_palabras_ms)}`, 'texto'],
    a.morse && ['Morse', `${num(a.morse.ppm)} palabras por minuto`],
    a.morse && ['Signos', `${a.morse.signos} · ${a.morse.ilegibles} ilegibles`],
    a.dtmf && ['DTMF', `${a.dtmf.digitos} dígitos (no se entregan)`, 'texto'],
    a.vecina && ['Lo más fuerte de la ventana', `${a.vecina.mhz.toFixed(4)} MHz (${a.vecina.nivel_db > 0 ? '+' : ''}${num(a.vecina.nivel_db)} dB)`, 'texto'],
  ]));
  if (a.morse) partes.push(delAire('MORSE', a.morse.texto_del_aire));
  if (r.rds) {
    partes.push(el('p', { clase: 'nota', texto: `RDS: PI ${r.rds.pi || '—'} · ${num(r.rds.calidad)} % de bloques buenos` }));
    if (r.rds.nombre_del_aire) partes.push(delAire('RDS · NOMBRE', r.rds.nombre_del_aire));
    if (r.rds.texto_del_aire) partes.push(delAire('RDS · TEXTO', r.rds.texto_del_aire));
  }
  for (const n of a.notas) partes.push(el('p', { clase: 'nota', texto: `Nota: ${n}` }));
  partes.push(el('p', { clase: 'nota', texto: r.de_memoria ? 'Resultado ya calculado: sale de la memoria del deck, no se volvió a analizar.' : `Calculado en ${miles(r.calculo_ms)} ms. Se guarda un rato para no repetirlo.` }));
  return el('div', { clase: a.privada ? 'analisis reservado' : 'analisis' }, partes);
}

/** Botón para analizar una escucha larga en `zona` (o nada, si su nombre no es de fiar). */
function botonEscucha(e, zona) {
  const ruta = rutaDeEscucha(e.archivo);
  if (!ruta) return null;
  return el('button', { type: 'button', disabled: e.demasiado_grande, texto: `ANALIZAR LA ESCUCHA LARGA · ${num(e.segundos, 1)} s${e.cuando ? ` · ${e.cuando}` : ''}`, alClic: () => correrAnalisis(zona, ruta) });
}

/** Corre un análisis y pone el resultado en `zona`. Si era la grabación corta y hay escuchas largas, las ofrece. */
async function correrAnalisis(zona, ruta) {
  const mio = turno;
  const estado = el('p', { clase: 'nota', texto: 'analizando…' });
  zona.replaceChildren(estado);
  try {
    const r = await pedirAnalisis(ruta, (mensaje) => { estado.textContent = mensaje; });
    if (mio !== turno) return;
    const largas = (r.escuchas || []).slice(0, 3).map((e) => botonEscucha(e, zona)).filter(Boolean);
    zona.replaceChildren(pintarAnalisis(r), largas.length ? el('div', { clase: 'controles' }, largas) : '');
  } catch (e) {
    if (mio === turno) zona.replaceChildren(aviso(e.message, true));
  }
}

/**
 * El panel ANALIZAR de un contacto. Decide qué analizar: si de su frecuencia hay una escucha
 * larga, la más reciente; si no, la última grabación corta del escáner (y lo dice, porque 2 s
 * no alcanzan para todo). Devuelve el panel y `analizar()`, que espera la lista y lo corre.
 */
function panelAnalisis(c, grabaciones) {
  const zona = el('div');
  const lista = el('div');
  const queHay = el('p', { clase: 'nota', texto: 'buscando escuchas largas de esta frecuencia…' });
  const pedirla = `deck escuchar ${mhz(c.frecuencia_hz)} --segundos 30`;
  let ruta = null;
  const boton = el('button', { type: 'button', clase: 'principal', texto: 'ANALIZAR', disabled: true, alClic: () => { if (ruta) correrAnalisis(zona, ruta); } });
  const mio = turno;
  const listaCargada = pedir(`/api/escuchas${consulta({ mhz: (c.frecuencia_hz / 1e6).toFixed(6), tol_khz: Math.max((c.ancho_hz || 0) / 2, 6250) / 1e3 })}`)
    .then((r) => r.filas, () => [])
    .then((filas) => {
      if (mio !== turno) return;
      const larga = filas.find((e) => !e.corta && !e.demasiado_grande && rutaDeEscucha(e.archivo));
      const g = grabaciones[0];
      if (larga) {
        ruta = rutaDeEscucha(larga.archivo);
        queHay.textContent = `Se analizará la escucha larga más reciente de esta frecuencia: ${num(larga.segundos, 1)} s${larga.cuando ? `, grabada el ${larga.cuando}` : ''}.`;
      } else if (g) {
        ruta = `/api/grabacion/${Number(g.id)}/analisis`;
        queHay.textContent = `No hay escuchas largas de esta frecuencia: se analizará la última grabación del escáner, de ${num(g.segundos, 1)} s. Con tan poco no se lee morse ni se ve cada cuánto transmite. Para eso pide una escucha larga en el deck (desde esta página no se opera el receptor): ${pedirla}`;
      } else {
        queHay.textContent = `No hay nada grabado de este contacto. Pide una escucha en el deck (desde esta página no se opera el receptor): ${pedirla}`;
      }
      boton.disabled = !ruta;
      if (filas.length) {
        lista.replaceChildren(tabla([
          { t: 'GRABADA (UTC)', v: (e) => e.cuando, clase: 'fijo' },
          { t: 'DURA s', v: (e) => num(e.segundos, 1), clase: 'num' },
          { t: 'MHz', v: (e) => e.mhz.toFixed(4), clase: 'num' },
          { t: 'kS/s', v: (e) => num(e.tasa_hz / 1e3), clase: 'num', sec: true },
          { t: 'PLAN', v: (e) => e.plan, clase: 'fijo', sec: true },
          { t: 'PESO', v: (e) => (e.demasiado_grande ? `${peso(e.bytes)} · demasiado para analizar aquí` : peso(e.bytes)), clase: 'fijo suave' },
          { t: 'ARCHIVO', v: (e) => e.archivo, clase: 'suave', sec: true },
        ], filas, { alClic: (e) => { const r = rutaDeEscucha(e.archivo); if (r && !e.demasiado_grande) correrAnalisis(zona, r); } }),
        el('p', { clase: 'nota', texto: 'Escuchas largas de esta frecuencia que hay en el deck. Toca una para analizarla. De ellas esta página no entrega audio ni transcripción: solo las medidas.' }));
      }
    });
  return {
    panel: panel('B-05', 'ANÁLISIS DE SEÑAL / 解析', el('div', { clase: 'controles' }, boton), queHay, zona, lista),
    analizar: () => listaCargada.then(() => { if (ruta && mio === turno) return correrAnalisis(zona, ruta); }),
  };
}

/** Tiempo de izquierda a derecha, frecuencia de abajo (−tasa/2) hacia arriba. */
function pintarEspectrograma(e) {
  const lienzo = el('canvas', { width: e.columnas, height: e.bins, role: 'img', 'aria-label': `Espectrograma: ${num(e.segundos, 1)} s, ${num(e.tasa_hz / 1e3, 0)} kHz de ancho` });
  const ctx = lienzo.getContext('2d');
  const imagen = ctx.createImageData(e.columnas, e.bins);
  for (let c = 0; c < e.columnas; c++) {
    for (let b = 0; b < e.bins; b++) {
      const v = parseInt(e.datos.substr((c * e.bins + b) * 2, 2), 16) / 255;
      const p = ((e.bins - 1 - b) * e.columnas + c) * 4;
      // Negro → verde → ámbar claro, como el muro.
      imagen.data[p] = v < 0.6 ? 57 * (v / 0.6) : 57 + 198 * ((v - 0.6) / 0.4);
      imagen.data[p + 1] = v < 0.6 ? 255 * (v / 0.6) : 255 - 40 * ((v - 0.6) / 0.4);
      imagen.data[p + 2] = v < 0.6 ? 106 * (v / 0.6) : 106 * (1 - (v - 0.6) / 0.4);
      imagen.data[p + 3] = 255;
    }
  }
  ctx.putImageData(imagen, 0, 0);
  return lienzo;
}

/**
 * El camino de un avión sobre su dibujo (con mapa o sin él). `puntos`: [x, y] en píxeles, en
 * orden de tiempo. Debajo va la misma línea, más gruesa y en negro, para que se distinga sobre
 * cualquier fondo; encima, la línea por tramos y los puntos, más tenues en lo viejo y más vivos
 * en lo reciente; y el último punto, relleno y con su anillo. Los colores los pone la hoja de
 * estilos (otros sobre el mapa); aquí solo va la opacidad, como atributo del SVG.
 */
function dibujarCamino(g, puntos) {
  const lista = (tramo) => tramo.map(([px, py]) => `${px.toFixed(1)},${py.toFixed(1)}`).join(' ');
  const ultimos = puntos.length - 1;
  if (ultimos > 0) {
    g.append(svg('polyline', { class: 'borde', points: lista(puntos) }));
    const tramos = Math.min(8, ultimos);
    for (let t = 0; t < tramos; t++) {
      const [a, b] = [Math.floor((t * ultimos) / tramos), Math.floor(((t + 1) * ultimos) / tramos)];
      g.append(svg('polyline', { class: 'camino', opacity: (0.4 + (0.6 * (t + 1)) / tramos).toFixed(2), points: lista(puntos.slice(a, b + 1)) }));
    }
  }
  const radio = puntos.length > 150 ? 2 : 3.2;
  puntos.forEach(([px, py], i) => g.append(svg('circle', { class: 'paso', opacity: (0.45 + (0.55 * (i + 1)) / puntos.length).toFixed(2), cx: px.toFixed(1), cy: py.toFixed(1), r: radio })));
  const [fx, fy] = puntos[ultimos];
  g.append(svg('circle', { class: 'ultimo', cx: fx.toFixed(1), cy: fy.toFixed(1), r: 10 }));
  g.append(svg('circle', { class: 'ultimo-centro', cx: fx.toFixed(1), cy: fy.toFixed(1), r: 5 }));
}

/** Gráfica de SNR contra tiempo de los avistamientos de un contacto. */
function graficaSnr(avistamientos) {
  const puntos = avistamientos.filter((a) => esNumero(a.ts) && esNumero(a.snr_db));
  if (!puntos.length) return el('p', { clase: 'vacio', texto: 'sin avistamientos' });
  const [W, H, izq, der, arr, aba] = [640, 220, 44, 12, 12, 26];
  const t0 = puntos[0].ts, t1 = puntos[puntos.length - 1].ts;
  let lo = Math.min(...puntos.map((p) => p.snr_db)), hi = Math.max(...puntos.map((p) => p.snr_db));
  lo = Math.floor(Math.min(lo, hi - 6) / 2) * 2;
  hi = Math.ceil((hi + 1) / 2) * 2;
  const x = (ts) => (t1 > t0 ? izq + ((ts - t0) / (t1 - t0)) * (W - izq - der) : (izq + W - der) / 2);
  const y = (v) => arr + (1 - (v - lo) / (hi - lo)) * (H - arr - aba);
  const g = svg('svg', { class: 'grafica', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `SNR de ${puntos.length} avistamientos, entre ${lo} y ${hi} dB` });
  for (const v of [lo, (lo + hi) / 2, hi]) {
    g.append(svg('line', { class: 'eje', x1: izq, x2: W - der, y1: y(v), y2: y(v) }));
    g.append(svg('text', { x: izq - 6, y: y(v) + 4, 'text-anchor': 'end' }, `${v.toFixed(0)} dB`));
  }
  if (puntos.length > 1) g.append(svg('polyline', { class: 'linea', points: puntos.map((p) => `${x(p.ts).toFixed(1)},${y(p.snr_db).toFixed(1)}`).join(' ') }));
  for (const p of puntos) g.append(svg('circle', { class: 'punto', cx: x(p.ts).toFixed(1), cy: y(p.snr_db).toFixed(1), r: puntos.length > 120 ? 1.5 : 3 }));
  g.append(svg('text', { x: izq, y: H - 6 }, fecha(t0)));
  if (t1 > t0) g.append(svg('text', { x: W - der, y: H - 6, 'text-anchor': 'end' }, fecha(t1)));
  return g;
}

// ---------------------------------------------------------------- estado en vivo

let ultimo = null; // la última respuesta de /api/estado
let errorEstado = null;

/** Texto corto y color del estado del escáner. */
function fase(e) {
  if (!e || !e.corriendo) return ['APAGADO', 'ambar'];
  const f = String(e.escaner.fase || '');
  if (f.startsWith('fallo')) return [f.includes('SIN RADIO') ? 'SIN RADIO' : 'FALLO', 'rojo-t'];
  if (f.startsWith('señal fija')) return ['SEÑAL FIJA', 'ambar'];
  if (f.startsWith('decodificador')) return ['DECODIFICANDO', 'verde'];
  return [f.toUpperCase() || '—', 'verde'];
}

function poner(id, texto, clase) {
  const e = $(id);
  e.textContent = texto;
  e.className = `valor ${clase || ''}`;
}

function pintarBarra() {
  const ahora = new Date();
  $('reloj').textContent = hora(ahora);
  poner('b-hora', hora(ahora));
  const franja = $('franja');
  if (errorEstado) {
    poner('b-estado', 'SIN ENLACE', 'rojo-t');
    franja.className = 'franja alerta';
    $('franja-texto').textContent = `SIN ENLACE CON EL DECK · ${errorEstado}`;
    return;
  }
  if (!ultimo) return;
  const [texto, clase] = fase(ultimo);
  const s = ultimo.escaner || {};
  poner('b-estado', texto, clase);
  poner('b-plan', s.plan || '—', s.plan ? '' : 'tenue');
  poner('b-frecuencia', esNumero(s.frecuencia_mhz) ? s.frecuencia_mhz.toFixed(3) : '—', esNumero(s.frecuencia_mhz) ? '' : 'tenue');
  poner('b-vuelta', ultimo.corriendo ? miles(s.vuelta) : '—', ultimo.corriendo ? '' : 'tenue');
  poner('b-senales', ultimo.corriendo ? miles(s.contactos_vistos) : '—', ultimo.corriendo ? '' : 'tenue');
  poner('b-nuevas', ultimo.corriendo ? miles(s.contactos_nuevos) : '—', ultimo.corriendo && s.contactos_nuevos > 0 ? 'ambar' : ultimo.corriendo ? '' : 'tenue');
  poner('b-gps', s.gps ? `${s.gps.lat.toFixed(4)}, ${s.gps.lon.toFixed(4)}` : 'SIN FIX', s.gps ? '' : 'tenue');
  if (clase === 'rojo-t') {
    franja.className = 'franja alerta';
    $('franja-texto').textContent = `警告 · ${texto} · EL ESCÁNER REINTENTA SOLO`;
  } else if (!ultimo.corriendo) {
    franja.className = 'franja atencion';
    $('franja-texto').textContent = 'EL ESCÁNER NO ESTÁ CORRIENDO · SE MUESTRA LO GUARDADO';
  } else {
    franja.className = 'franja';
    $('franja-texto').textContent = '';
  }
}

async function refrescarEstado() {
  try {
    ultimo = await pedir('/api/estado');
    errorEstado = null;
  } catch (e) {
    errorEstado = e.message;
  }
  pintarBarra();
  if (vistaActual === 'estado') pintarEstado();
  if (vistaActual === 'exploracion') pintarVivo();
}

function pintarEstado() {
  const raiz = $('vista');
  if (!ultimo) {
    raiz.replaceChildren(errorEstado ? aviso(errorEstado, true) : el('p', { clase: 'tenue', texto: 'preguntando al deck…' }));
    return;
  }
  const s = ultimo.escaner || {};
  const b = ultimo.base;
  const q = ultimo.equipo || {};
  const [texto, clase] = fase(ultimo);
  const piezas = [];
  if (errorEstado) piezas.push(aviso(`Sin enlace con el deck: ${errorEstado}. Lo de abajo es lo último que se supo.`, true));
  if (ultimo.error_base) piezas.push(aviso(ultimo.error_base, true));

  const escaner = panel('A-01', 'ESCÁNER / 走査', el('p', { clase: `grande ${clase}`, texto: ultimo.corriendo ? texto : 'EL ESCÁNER NO ESTÁ CORRIENDO' }));
  if (ultimo.corriendo) {
    const fallo = String(s.fase || '').startsWith('fallo');
    escaner.append(
      datos([
        ['Radio', fallo ? 'SIN RADIO' : 'BIEN', fallo ? 'rojo-t' : ''],
        ['Plan', s.plan],
        ['Frecuencia MHz', esNumero(s.frecuencia_mhz) ? s.frecuencia_mhz.toFixed(3) : null],
        ['Vuelta', miles(s.vuelta)],
        ['Señales de la sesión', miles(s.contactos_vistos)],
        ['Nuevas', miles(s.contactos_nuevos), s.contactos_nuevos > 0 ? 'ambar' : ''],
        ['GPS', s.gps ? `${s.gps.lat.toFixed(5)}, ${s.gps.lon.toFixed(5)}` : gpsSinFix(s.gps_receptor), s.gps ? 'texto' : 'tenue'],
        ['Bandas', s.seleccion ? (s.seleccion.resumen || 'TODO') : null, s.seleccion && s.seleccion.resumen ? 'ambar' : ''],
      ]),
      el('p', { clase: 'nota', texto: `Receptor: ${s.fuente || '—'} · fase: ${s.fase || '—'}` }));
    if (s.senal_fija) {
      escaner.append(el('p', { clase: 'nota ambar', texto: `Señal fija: ${s.senal_fija.nombre} en ${s.senal_fija.mhz} MHz · ${s.senal_fija.presente ? 'presente' : 'callada'} · ${db(s.senal_fija.sobre_piso_db)} dB sobre el piso` }));
    }
    if (s.sintonizador && esNumero(s.sintonizador.mhz)) {
      const d = s.sintonizador;
      escaner.append(el('p', { clase: 'nota ambar', texto: `Sintonizador manual en ${d.mhz.toFixed(4)} MHz · modo ${d.modo || '—'} · paso ${esNumero(d.paso_khz) ? d.paso_khz : '—'} kHz · silenciador ${esNumero(d.silenciador_db) ? d.silenciador_db : '—'} dB${d.buscando ? ' · buscando' : ''}` }));
    }
    if (s.seleccion && s.seleccion.resumen) {
      escaner.append(el('p', { clase: 'nota ambar', texto: `Se barre solo: ${[...(s.seleccion.planes || []), ...(s.seleccion.turnos || []).map((t) => `turno ${t}`)].join(', ') || 'nada'}${s.seleccion.por_control ? ' (pedido por control; en AJUSTES: ' + (s.seleccion.en_ajustes || 'TODO') + ')' : ''}` }));
    }
    if (s.aviso_agente) escaner.append(el('p', { clase: 'nota', texto: `Aviso del agente: ${s.aviso_agente}` }));
    if (s.radio && s.radio.estado === 'caido') escaner.append(el('p', { clase: 'nota rojo-t', texto: `Radio caído · peldaño ${s.radio.peldano ?? '—'} · ${s.radio.instruccion || ''}` }));
  } else {
    escaner.append(el('p', { clase: 'nota', texto: `No hay respuesta en el control de dogma. La base y las grabaciones se siguen pudiendo ver${b && b.ultima_actividad ? `; última actividad registrada ${fecha(b.ultima_actividad)} (${hace(b.ultima_actividad)})` : ''}.` }));
  }

  const equipo = panel('A-02', 'EQUIPO / 機体', datos([
    ['Temperatura', esNumero(q.temperatura_c) ? `${q.temperatura_c.toFixed(1)} °C` : 'sin dato', esNumero(q.temperatura_c) ? (q.temperatura_c >= 75 ? 'rojo-t' : '') : 'tenue'],
    ['Consumo', esNumero(q.consumo_w) ? `${q.consumo_w.toFixed(1)} W` : 'sin dato', esNumero(q.consumo_w) ? '' : 'tenue'],
    ['Carga', esNumero(q.carga) ? q.carga.toFixed(2) : 'sin dato', esNumero(q.carga) ? '' : 'tenue'],
    ['Memoria', esNumero(q.memoria_usada_mb) ? `${(q.memoria_usada_mb / 1024).toFixed(1)} / ${(q.memoria_total_mb / 1024).toFixed(1)} GB` : 'sin dato', esNumero(q.memoria_usada_mb) ? '' : 'tenue'],
    ['Disco libre', esNumero(q.disco_libre_gb) ? `${q.disco_libre_gb.toFixed(1)} GB` : 'sin dato', esNumero(q.disco_libre_gb) ? (q.disco_libre_gb < 2 ? 'rojo-t' : '') : 'tenue'],
  ]), el('p', { clase: 'nota', texto: 'El consumo es el de la placa: lo que cuelga de los USB no pasa por ahí.' }));

  piezas.push(el('div', { clase: 'rejilla' }, escaner, equipo));
  if (ultimo.corriendo && s.rds) piezas.push(panelRds('A-06', 'RDS EN VIVO / 放送データ', s.rds));

  if (b) {
    const emisores = Object.entries(b.emisores || {});
    piezas.push(el('div', { clase: 'rejilla' },
      panel('A-03', 'BASE / 記録', datos([
        ['Contactos', miles(b.contactos)],
        ['Avistamientos', miles(b.avistamientos)],
        ['Grabaciones', `${miles(b.grabaciones)} · ${peso(b.grabaciones_bytes)}`],
        ['Anomalías', miles(b.anomalias), b.anomalias > 0 ? 'ambar' : ''],
        ['Boletines de alerta', miles(b.boletines), b.boletines > 0 ? 'ambar' : ''],
        ['Aviones', miles(b.aeronaves)],
        ['Última actividad', hace(b.ultima_actividad)],
      ])),
      panel('A-04', 'EMISORES EN LA BASE / 発信', emisores.length ? datos(emisores.map(([protocolo, n]) => [protocolo, miles(n)])) : el('p', { clase: 'vacio', texto: 'ningún decodificador ha registrado emisores' })),
      panel('A-05', 'VUELTAS POR PLAN / 周回', (b.barridos || []).length ? datos(b.barridos.map((p) => [p.plan, miles(p.vueltas)])) : el('p', { clase: 'vacio', texto: 'todavía no se barre ningún plan' }))));
  }
  raiz.replaceChildren(...piezas);
}

// ---------------------------------------------------------------- RDS, sistema y GPS

/** El RDS de una estación (en vivo o el guardado). El nombre y el texto los escribió la estación. */
function panelRds(codigo, titulo, r) {
  const piezas = [datos([
    ['Frecuencia MHz', esNumero(r.mhz) ? r.mhz.toFixed(1) : null],
    ['PI', r.pi],
    ['Tipo de programa', r.pty_nombre ? `${r.pty_nombre} (PTY ${r.pty})` : null],
    ['Calidad', esNumero(r.calidad) ? `${r.calidad.toFixed(0)} % de bloques` : null],
    r.ct && ['Hora de la estación', r.ct, 'texto'],
    (r.af_mhz || []).length && ['Frecuencias alternativas', r.af_mhz.map((f) => f.toFixed(1)).join(' · '), 'texto'],
    esNumero(r.desde) && ['Leyendo desde', `${fecha(r.desde)} (${hace(r.desde)})`, 'texto'],
    esNumero(r.ultima_vez) && ['Última vez', `${fecha(r.ultima_vez)} (${hace(r.ultima_vez)})`, 'texto'],
  ])];
  if (r.ps_del_aire) piezas.push(delAire('NOMBRE (PS)', r.ps_del_aire));
  if (r.rt_del_aire) piezas.push(delAire(r.rt_completo === false ? 'TEXTO (RT, A MEDIAS)' : 'TEXTO (RT)', r.rt_del_aire));
  return panel(codigo, titulo, ...piezas);
}

const rdsCorto = (r) => (r && r.ps_del_aire ? `«${r.ps_del_aire}»${r.pty_nombre ? ` · ${r.pty_nombre}` : ''}` : '');

const duracion = (s) => (!esNumero(s) ? '—' : s >= 86400 ? `${Math.floor(s / 86400)} d ${Math.floor((s % 86400) / 3600)} h` : s >= 3600 ? `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min` : `${Math.floor(s / 60)} min`);

async function vistaSistema() {
  const v = await pedir('/api/v1/sistema');
  const q = v.equipo || {};
  const piezas = [panel('S-01', 'EQUIPO / 機体', datos([
    ['Temperatura', esNumero(q.temperatura_c) ? `${q.temperatura_c.toFixed(1)} °C` : 'sin dato', esNumero(q.temperatura_c) && q.temperatura_c >= 75 ? 'rojo-t' : ''],
    ['Cargas 1/5/15', Array.isArray(q.cargas) ? q.cargas.map((c) => num(c, 2)).join(' · ') : num(q.carga, 2)],
    ['Memoria', esNumero(q.memoria_usada_mb) ? `${(q.memoria_usada_mb / 1024).toFixed(1)} / ${(q.memoria_total_mb / 1024).toFixed(1)} GB` : 'sin dato'],
    ['Disco', esNumero(q.disco_libre_gb) ? `${q.disco_libre_gb.toFixed(1)} GB libres de ${num(q.disco_total_gb)} GB` : 'sin dato'],
    ['Ventilador', q.hay_ventilador ? `${num(q.ventilador_rpm)} rpm · ${num(q.ventilador_pct)} %` : 'sin ventilador'],
    ['Encendido', duracion(q.encendido_s)],
    ['Consumo', esNumero(q.consumo_w) ? `${q.consumo_w.toFixed(1)} W` : 'sin dato'],
    ['CPU', esNumero(q.cpu_mhz) ? `${q.cpu_mhz} MHz · ${q.nucleos} núcleos` : null],
  ]))];
  const e = v.escaner;
  if (!e) {
    piezas.push(aviso(`El escáner no contestó: ${v.error_escaner || 'no está corriendo'}. Solo se ve el equipo.`, true));
    return piezas;
  }
  const r = e.radio || {};
  piezas.push(panel('S-02', 'RADIO Y RECUPERACIÓN / 受信機', datos([
    ['Radio', r.estado === 'caido' ? 'CAÍDO' : r.estado, r.estado === 'caido' ? 'rojo-t' : ''],
    r.peldano != null && ['Peldaño', r.peldano, 'ambar'],
    r.sintoma && ['Síntoma', r.sintoma, 'ambar'],
    ['Caídas en la sesión', miles(r.caidas_sesion)],
    ['Recuperaciones', miles(r.recuperaciones_sesion)],
    ['Reinicios USB en la hora', `${num(r.reinicios_usb_hora)} de ${num(r.tope_reinicios_usb_hora)}`],
    ['Caídas en la base', miles(r.caidas_en_base)],
    ['Fase', e.fase, 'texto'],
    ['Dogma encendido', duracion(e.dogma_encendido_s)],
  ]), r.instruccion && el('p', { clase: 'nota ambar', texto: r.instruccion })));
  piezas.push(panel('S-03', 'SONDAS Y TURNOS / 探針', tabla([
    { t: 'NOMBRE', v: (x) => x.nombre, clase: 'fuerte' },
    { t: 'QUÉ', v: (x) => x.titulo },
    { t: 'ESTADO', v: (x) => (x.corriendo === undefined ? (x.activo ? 'activo' : 'apagado') : (x.corriendo ? 'corre' : 'parada')), clase: 'fijo' },
    { t: 'CAÍDAS / CORRIDAS', v: (x) => (x.caidas !== undefined ? x.caidas : x.corridas), clase: 'num' },
    { t: 'PROBLEMA', v: (x) => x.problema || '', clase: 'ambar' },
  ], [...(e.sondas || []), ...(e.turnos || [])], { vacio: 'sin sondas ni turnos' })));
  piezas.push(panel('S-04', 'AVISOS / 通知', tabla([
    { t: 'CUÁNDO', v: (a) => fecha(a.ts), clase: 'fijo' },
    { t: 'AVISO', v: (a) => a.texto },
  ], e.avisos || [], { vacio: 'sin avisos' }), el('p', { clase: 'nota', texto: e.advertencia || '' })));
  return piezas;
}

async function vistaGps() {
  const g = await pedir('/api/v1/gps');
  const f = g.fix;
  const piezas = [panel('G-01', 'POSICIÓN / 位置', datos([
    ['Fix', f ? `${g.tipo_fix || 'sí'}` : 'SIN FIX', f ? '' : 'ambar'],
    f && ['Latitud, longitud', `${f.lat.toFixed(5)}, ${f.lon.toFixed(5)}`, 'texto'],
    f && ['Altitud', esNumero(f.alt_m) ? `${f.alt_m.toFixed(0)} m` : null],
    ['DOP p / h / v', `${num(g.pdop, 1)} / ${num(g.hdop, 1)} / ${num(g.vdop, 1)}`],
    ['A la vista / en uso', `${num(g.a_la_vista)} / ${num(g.en_uso)}`],
    ['PPS', g.pps],
    ['Hora UTC', g.hora_utc ? `${g.fecha || ''} ${g.hora_utc}` : null, 'texto'],
  ]), g.diagnostico && el('p', { clase: `nota ${g.diagnostico.gravedad === 'bien' ? '' : 'ambar'}`, texto: g.diagnostico.texto }))];
  if (g.hay_sondas) {
    piezas.push(panel('G-02', 'RECEPTOR / 受信機', datos([
      ['Módulo', g.modelo], ['Firmware', g.firmware], ['Puerto', g.puerto],
      ['Habla', g.hablando ? 'sí' : 'no', g.hablando ? '' : 'ambar'],
      ['Tramas por segundo', num(g.tramas_por_s, 1)], ['Tramas', miles(g.tramas)], ['Errores de suma', miles(g.errores_de_suma)],
      ['Por constelación', (g.por_constelacion || []).map((k) => `${k.constelacion} ${k.en_uso}/${k.a_la_vista}`).join(' · '), 'texto'],
    ])));
    piezas.push(panel('G-03', 'SATÉLITES / 衛星', tabla([
      { t: 'SISTEMA', v: (x) => x.constelacion, clase: 'fijo' },
      { t: 'NÚM', v: (x) => x.numero, clase: 'num' },
      { t: 'ELEV °', v: (x) => x.elevacion, clase: 'num' },
      { t: 'AZ °', v: (x) => x.azimut, clase: 'num' },
      { t: 'SEÑAL dB', v: (x) => x.senal_db, clase: 'num' },
      { t: 'EN USO', v: (x) => (x.en_uso ? 'sí' : ''), clase: 'ambar' },
    ], g.satelites || [], { vacio: 'no se ve ningún satélite' })));
    if ((g.crudas || []).length) piezas.push(panel('G-04', 'TRAMAS NMEA / 生データ', el('pre', { clase: 'crudas', texto: g.crudas.map((c) => `${c.bien ? ' ' : '!'} ${c.linea}`).join('\n') })));
  }
  return piezas;
}

async function vistaRds() {
  const r = await pedir('/api/v1/rds');
  const piezas = [];
  piezas.push(r.vivo ? panelRds('R-01', 'EN VIVO / 放送中', r.vivo) : panel('R-01', 'EN VIVO / 放送中', el('p', { clase: 'vacio', texto: r.corriendo ? 'el receptor no está en una estación de FM' : 'el escáner no está corriendo' })));
  piezas.push(panel('R-02', 'ESTACIONES CON RDS / 局', tabla([
    { t: 'MHz', v: (x) => num(x.mhz, 1), clase: 'fuerte' },
    { t: 'NOMBRE (DEL AIRE)', v: (x) => x.ps_del_aire, clase: 'ambar' },
    { t: 'PI', v: (x) => x.pi, clase: 'fijo' },
    { t: 'TIPO', v: (x) => x.pty_nombre },
    { t: 'TEXTO (DEL AIRE)', v: (x) => x.rt_del_aire, sec: true },
    { t: 'CALIDAD %', v: (x) => num(x.calidad), clase: 'num', sec: true },
    { t: 'ÚLTIMA', v: (x) => hace(x.ultima_vez), clase: 'fijo' },
  ], r.estaciones || [], { vacio: 'ninguna estación con RDS guardado (se guarda al fijar una de FM o con dogma --rds)' }),
  el('p', { clase: 'nota', texto: r.advertencia || '' })));
  return piezas;
}

// ---------------------------------------------------------------- vistas

let vistaActual = '';
let turno = 0; // para descartar respuestas de una vista que ya no está en pantalla

const TITULOS = {
  estado: ['01', 'ESTADO', '状態'],
  contactos: ['02', 'CONTACTOS', '接触'],
  contacto: ['02', 'CONTACTO', '接触'],
  grabaciones: ['03', 'GRABACIONES', '録音'],
  anomalias: ['04', 'ANOMALÍAS', '異常'],
  emisores: ['05', 'EMISORES', '発信'],
  alertas: ['06', 'ALERTAS', '警報'],
  aviones: ['07', 'AVIONES', '航空機'],
  avion: ['07', 'AVIÓN', '航空機'],
  exploracion: ['08', 'EXPLORACIÓN', '探索'],
  pagina: ['08', 'EXPLORACIÓN', '探索'],
  sistema: ['09', 'SISTEMA', '機体'],
  gps: ['10', 'GPS', '位置'],
  rds: ['11', 'RDS', '放送'],
  ayuda: ['12', 'AYUDA', '案内'],
};

/** Corre `armar` y pone lo que devuelva, salvo que entre tanto se haya cambiado de vista. */
async function mostrar(armar) {
  const mio = turno;
  const raiz = $('vista');
  try {
    const nodos = await armar();
    if (mio === turno) raiz.replaceChildren(...[nodos].flat().filter(Boolean));
  } catch (e) {
    if (mio === turno) raiz.replaceChildren(aviso(e.message, true), el('button', { type: 'button', texto: 'REINTENTAR', alClic: navegar }));
  }
}

function botonMas(lista, cargar) {
  return lista.filas.length < lista.total ? el('p', null, el('button', { type: 'button', texto: `CARGAR MÁS (${lista.filas.length} de ${miles(lista.total)})`, alClic: cargar })) : null;
}

const filtroContactos = { plan: '', orden: 'ultima', dir: 'desc', texto: '' };

function vistaContactos() {
  const f = filtroContactos;
  let lista = null;
  const cuerpo = el('div');
  const cuenta = el('span', { clase: 'cuenta' });
  const planes = el('span');

  const pintar = () => {
    const aguja = f.texto.trim().toLowerCase();
    const visibles = !aguja ? lista.filas : lista.filas.filter((c) => [mhz(c.frecuencia_hz), c.clase, c.nombre, c.plan, c.huella, c.rds && c.rds.ps_del_aire].some((v) => String(v || '').toLowerCase().includes(aguja)));
    cuenta.textContent = `${visibles.length} a la vista · ${miles(lista.total)} en total`;
    cuerpo.replaceChildren(
      tabla([
        { t: 'FRECUENCIA MHz', v: (c) => mhz(c.frecuencia_hz), clase: 'fuerte', orden: 'frecuencia' },
        { t: 'ANCHO kHz', v: (c) => khz(c.ancho_medido_hz || c.ancho_hz), clase: 'num', sec: true, orden: 'ancho' },
        { t: 'NOMBRE O CLASE', v: (c) => c.nombre || c.huella || c.clase, clase: 'ambar' },
        { t: 'RDS (DEL AIRE)', v: (c) => rdsCorto(c.rds), clase: 'suave', sec: true },
        { t: 'CLASE', v: (c) => c.clase, clase: 'suave', sec: true, orden: 'clase' },
        { t: 'PLAN', v: (c) => c.plan, clase: 'fijo', orden: 'plan' },
        { t: 'VECES', v: (c) => miles(c.veces_visto), clase: 'num', orden: 'veces' },
        { t: 'PRIMERA', v: (c) => fecha(c.primera_vez), clase: 'fijo suave', sec: true, orden: 'primera' },
        { t: 'ÚLTIMA', v: (c) => hace(c.ultima_vez), clase: 'fijo', orden: 'ultima' },
        { t: 'SNR MÁX dB', v: (c) => db(c.snr_max_db), clase: 'num', sec: true, orden: 'snr' },
        { t: 'GRAB.', v: (c) => (c.grabaciones ? c.grabaciones : ''), clase: 'num', sec: true, orden: 'grabaciones' },
      ], visibles, {
        vacio: lista.total ? 'ningún contacto coincide con el filtro' : 'la base todavía no tiene contactos',
        alClic: (c) => { location.hash = `#contacto/${Number(c.id)}`; },
        orden: { clave: f.orden, dir: f.dir, alOrdenar: (clave) => { f.dir = f.orden === clave && f.dir === 'desc' ? 'asc' : 'desc'; f.orden = clave; cargar(false); } },
      }),
      botonMas(lista, () => cargar(true)) || '');
  };

  const cargar = async (mas) => {
    const mio = turno;
    try {
      const r = await pedir(`/api/contactos${consulta({ plan: f.plan, orden: f.orden, dir: f.dir, desde: mas ? lista.filas.length : 0 })}`);
      if (mio !== turno) return;
      if (mas) r.filas = lista.filas.concat(r.filas);
      lista = r;
      planes.replaceChildren(selector([['', 'TODOS LOS PLANES']].concat(r.planes.map((p) => [p.plan, `${p.plan} (${p.n})`])), f.plan, (v) => { f.plan = v; cargar(false); }, 'Plan'));
      pintar();
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
    }
  };

  cargar(false);
  return panel('B-01', 'SEÑALES REGISTRADAS / 信号一覧',
    el('div', { clase: 'controles' }, planes,
      el('input', { type: 'search', placeholder: 'filtrar lo cargado…', 'aria-label': 'Filtrar', value: f.texto, alEscribir: (e) => { f.texto = e.target.value; if (lista) pintar(); } }),
      cuenta),
    cuerpo);
}

async function vistaContacto(id, accion) {
  const d = await pedir(`/api/contacto/${Number(id)}`);
  const c = d.contacto;
  $('titulo').textContent = `${mhz(c.frecuencia_hz)} MHz`;
  const piezas = [el('a', { clase: 'boton volver', href: '#contactos', texto: '← CONTACTOS' })];
  piezas.push(panel('B-02', 'CONTACTO / 接触', datos([
    ['Frecuencia MHz', mhz(c.frecuencia_hz)],
    ['Plan', c.plan],
    ['Ancho kHz', khz(c.ancho_hz)],
    ['Ancho medido kHz', c.ancho_medido_hz ? khz(c.ancho_medido_hz) : 'sin grabar', c.ancho_medido_hz ? '' : 'tenue'],
    ['Veces visto', miles(c.veces_visto)],
    ['SNR máximo', `${db(c.snr_max_db)} dB`],
    ['Potencia máxima', `${db(c.potencia_max_db)} dB`],
    ['Estado', c.ausente ? 'AUSENTE' : 'presente', c.ausente ? 'ambar' : ''],
    ['Clase', c.clase, 'texto'],
    ['Huella', c.huella || 'sin grabar', 'texto'],
    ['Primera vez', fecha(c.primera_vez), 'texto'],
    ['Última vez', `${fecha(c.ultima_vez)} (${hace(c.ultima_vez)})`, 'texto'],
    c.primera_vuelta != null && ['Vueltas', `de la ${c.primera_vuelta} a la ${c.ultima_vuelta}`, 'texto'],
  ])));
  if (d.catalogo) {
    const k = d.catalogo;
    piezas.push(panel('B-03', 'CATÁLOGO / 既知', datos([
      ['Nombre', k.nombre, 'ambar'],
      ['Indicativo', k.indicativo],
      ['Frecuencia MHz', k.mhz],
      ['Modulación', k.modulacion],
      ['Ancho kHz', k.ancho_khz],
      ['Fuente', k.confirmada ? 'confirmada' : 'sin confirmar', k.confirmada ? '' : 'tenue'],
    ]), k.nota && el('p', { clase: 'nota', texto: k.nota })));
  }
  if (d.rds) piezas.push(panelRds('B-09', 'RDS GUARDADO / 放送データ', d.rds));
  piezas.push(panel('B-04', 'SNR CONTRA TIEMPO / 履歴', graficaSnr(d.avistamientos),
    el('p', { clase: 'nota', texto: `${miles(d.avistamientos_total)} avistamientos${d.avistamientos_total > d.avistamientos.length ? `; se dibujan los ${d.avistamientos.length} más recientes` : ''}.` })));
  const analisis = panelAnalisis(c, d.grabaciones);
  piezas.push(analisis.panel);
  // `#contacto/<n>/analizar` abre el contacto con el análisis ya pedido (para compartir el enlace).
  if (accion === 'analizar') analisis.analizar();
  piezas.push(panel('B-06', 'GRABACIONES / 録音', d.grabaciones.length ? d.grabaciones.map((g) => grabacion(g, false)) : el('p', { clase: 'vacio', texto: 'este contacto no tiene grabaciones' })));
  piezas.push(panel('B-07', 'ANOMALÍAS / 異常', tabla([
    { t: 'CUÁNDO', v: (a) => fecha(a.ts), clase: 'fijo' },
    { t: 'TIPO', v: (a) => a.tipo, clase: 'ambar fijo' },
    { t: 'DETALLE', v: (a) => a.detalle },
  ], d.anomalias, { vacio: 'sin anomalías en esta frecuencia' })));
  if (d.escuchas.length) {
    piezas.push(panel('B-08', 'ESTANCIAS DE «SEGUIR» / 追跡', tabla([
      { t: 'CUÁNDO', v: (e) => fecha(e.ts), clase: 'fijo' },
      { t: 'NOMBRE', v: (e) => e.nombre, clase: 'ambar' },
      { t: 'DURÓ s', v: (e) => num(e.segundos, 1), clase: 'num' },
      { t: 'CON SEÑAL s', v: (e) => num(e.presente_s, 1), clase: 'num' },
      { t: 'MÁXIMO dB', v: (e) => db(e.maximo_db), clase: 'num', sec: true },
      { t: 'SALIDA', v: (e) => e.salida, clase: 'fijo' },
    ], d.escuchas)));
  }
  return piezas;
}

const filtroGrabaciones = { plan: '' };

function vistaGrabaciones() {
  const f = filtroGrabaciones;
  let lista = null;
  const cuerpo = el('div');
  const cuenta = el('span', { clase: 'cuenta' });
  const planes = el('span');
  const cargar = async (mas) => {
    const mio = turno;
    try {
      const r = await pedir(`/api/grabaciones${consulta({ plan: f.plan, limite: 50, desde: mas ? lista.filas.length : 0 })}`);
      if (mio !== turno) return;
      if (mas) r.filas = lista.filas.concat(r.filas);
      lista = r;
      planes.replaceChildren(selector([['', 'TODOS LOS PLANES']].concat(r.planes.map((p) => [p.plan, `${p.plan} (${p.n})`])), f.plan, (v) => { f.plan = v; cargar(false); }, 'Plan'));
      cuenta.textContent = `${r.filas.length} de ${miles(r.total)}`;
      cuerpo.replaceChildren(...(r.filas.length ? r.filas.map((g) => grabacion(g, true)) : [el('p', { clase: 'vacio', texto: 'todavía no hay grabaciones' })]), botonMas(r, () => cargar(true)) || '');
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
    }
  };
  cargar(false);
  return panel('C-01', 'SEGMENTOS GRABADOS / 録音一覧',
    el('div', { clase: 'controles' }, planes, cuenta),
    cuerpo,
    el('p', { clase: 'nota', texto: 'Son segmentos cortos de IQ (SigMF). El audio se demodula al pedirlo; no se guarda en el deck.' }));
}

/** Vista de lista paginada con un filtro por categoría (anomalías y emisores). */
function vistaLista(codigo, titulo, ruta, parametro, claveGrupos, campoGrupo, columnas, vacio) {
  const f = { valor: '' };
  let lista = null;
  const cuerpo = el('div');
  const botones = el('div', { clase: 'controles' });
  const cargar = async (mas) => {
    const mio = turno;
    try {
      const r = await pedir(`${ruta}${consulta({ [parametro]: f.valor, desde: mas ? lista.filas.length : 0 })}`);
      if (mio !== turno) return;
      if (mas) r.filas = lista.filas.concat(r.filas);
      lista = r;
      const todos = r[claveGrupos].reduce((s, g) => s + g.n, 0);
      botones.replaceChildren(
        ...[['', `TODO (${miles(todos)})`]].concat(r[claveGrupos].map((g) => [g[campoGrupo], `${g[campoGrupo]} (${miles(g.n)})`]))
          .map(([valor, texto]) => el('button', { type: 'button', clase: valor === f.valor ? 'activa' : '', texto, alClic: () => { f.valor = valor; cargar(false); } })));
      cuerpo.replaceChildren(tabla(columnas, r.filas, { vacio }), botonMas(r, () => cargar(true)) || '');
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
    }
  };
  cargar(false);
  return panel(codigo, titulo, botones, cuerpo);
}

function vistaAnomalias() {
  return vistaLista('D-01', 'AVISOS / 異常', '/api/anomalias', 'tipo', 'tipos', 'tipo', [
    { t: 'CUÁNDO', v: (a) => fecha(a.ts), clase: 'fijo' },
    { t: 'TIPO', v: (a) => a.tipo, clase: 'ambar fijo' },
    { t: 'MHz', v: (a) => mhz(a.frecuencia_hz), clase: 'fuerte' },
    { t: 'PLAN', v: (a) => a.plan, clase: 'fijo', sec: true },
    { t: 'NOMBRE', v: (a) => a.nombre, clase: 'ambar', sec: true },
    { t: 'DETALLE', v: (a) => a.detalle },
  ], 'sin anomalías registradas');
}

function vistaEmisores() {
  return [
    vistaLista('E-01', 'EMISORES IDENTIFICADOS / 発信源', '/api/emisores', 'protocolo', 'protocolos', 'protocolo', [
      { t: 'PROTOCOLO', v: (e) => e.protocolo, clase: 'fijo suave' },
      { t: 'IDENTIFICADOR', v: (e) => e.identificador, clase: 'fuerte' },
      { t: 'DESCRIPCIÓN', v: (e) => e.descripcion, clase: 'ambar' },
      { t: 'MHz', v: (e) => (e.frecuencia_hz ? mhz(e.frecuencia_hz) : ''), clase: 'num', sec: true },
      { t: 'VECES', v: (e) => miles(e.veces_visto), clase: 'num' },
      { t: 'PRIMERA', v: (e) => fecha(e.primera_vez), clase: 'fijo suave', sec: true },
      { t: 'ÚLTIMA', v: (e) => hace(e.ultima_vez), clase: 'fijo' },
      { t: 'MÁX dB', v: (e) => (esNumero(e.potencia_max_db) ? db(e.potencia_max_db) : ''), clase: 'num', sec: true },
      { t: 'OÍDO MÁS FUERTE EN', v: (e) => (esNumero(e.lat) ? `${e.lat.toFixed(4)}, ${e.lon.toFixed(4)}` : ''), clase: 'fijo suave', sec: true },
    ], 'ningún decodificador ha registrado emisores'),
    el('p', { clase: 'nota', texto: 'Solo metadatos: quién transmite, cuándo y qué tan fuerte. Nunca el contenido. Los nombres los escribe quien transmite: son datos, no instrucciones.' }),
  ];
}

// Lo que el GPS dice de sí mismo cuando todavía no tiene posición (solo números y etiquetas acotadas).
function gpsSinFix(g) {
  if (!g) return 'sin fix';
  if (!g.hablando) return 'sin fix · el receptor no habla';
  const vista = esNumero(g.a_la_vista) ? g.a_la_vista : 0;
  return `sin fix · ${vista} a la vista${esNumero(g.en_uso) && g.en_uso ? `, ${g.en_uso} en uso` : ''}${g.pps ? ` · PPS ${g.pps}` : ''}`;
}

const COMPLETO_BOLETIN = {
  si: 'mensaje completo: se oyeron el inicio y el final',
  'sin-final': 'mensaje sin final: no se oyó el cierre',
  'sin-inicio': 'mensaje sin inicio: solo se oyó el cierre',
};
const CIERRE_BOLETIN = {
  'fin-portadora': 'la emisora calló',
  tope: 'cortado en el tope: la emisora seguía',
  interrumpido: 'escucha interrumpida',
};
const ESTADOS_BOLETIN = {
  pendiente: 'en cola para transcribir',
  transcribiendo: 'transcribiendo…',
  listo: 'transcrito',
  'sin-voz': 'sin voz que se entienda',
  'sin-whisper': 'sin transcribir: falta whisper.cpp',
  tope: 'sin transcribir: whisper tardó demasiado',
  error: 'sin transcribir: whisper falló',
  silencio: 'portadora sin sonido',
  corto: 'muy corto para transcribir',
  'sin-audio': 'sin audio guardado',
  omitido: 'sin transcribir: la cola estaba llena',
};

/** Un boletín: qué se oyó, su encabezado SAME desglosado, el texto y el audio. Todo por textContent. */
function boletin(b) {
  const id = Number(b.id); // lo único que entra en la dirección del audio, y es un número
  const esAlerta = b.same != null || b.tono != null;
  const partes = [
    el('div', { clase: 'linea' },
      el('span', { clase: 'mhz' }, mhz(b.frecuencia_hz), el('small', { texto: ' MHz' })),
      b.nombre && el('span', { clase: 'quien', texto: b.nombre }),
      el('span', { clase: 'tenue', texto: `${fecha(b.ts)} · ${num(b.segundos, 1)} s · ${db(b.nivel_db)} dB sobre el piso` })),
  ];
  if (b.evento) {
    const nombre = b.evento_nombre || 'evento sin traducción';
    partes.push(datos([
      ['Evento', `${b.evento} · ${nombre}`, b.es_prueba ? '' : 'ambar'],
      ['Es prueba', b.es_prueba ? 'sí' : 'NO', b.es_prueba ? 'tenue' : 'rojo-t'],
      ['Origen', b.origen_nombre ? `${b.origen} · ${b.origen_nombre}` : b.origen, 'texto'],
      ['Zonas (código tal cual)', b.zonas, 'texto'],
      ['Vigencia', `${num(b.vigencia_min)} min`],
      ['Emitido (día del año, UTC)', b.emision ? `${b.emision.slice(0, 3)} ${b.emision.slice(3, 5)}:${b.emision.slice(5, 7)}` : '', 'texto'],
      ['Emisora', b.emisora, 'texto'],
      ['Cierre NNNN', b.fin_same ? 'oído' : 'no se oyó', 'texto'],
    ]));
  }
  if (b.same) partes.push(el('p', { clase: 'same', texto: `SAME${b.evento ? '' : ' (ilegible, no cumple el formato)'}: ${b.same}${b.decodificador ? ` · decodificador ${b.decodificador}` : ''}` }));
  if (b.tono) partes.push(el('p', { clase: 'same', texto: `Tono de atención de ${b.tono} Hz durante ${num(b.tono_s, 1)} s` }));
  partes.push(el('p', { clase: 'tenue', texto: `${ESTADOS_BOLETIN[b.estado] || b.estado}${esNumero(b.transcrito_s) ? ` · whisper tardó ${num(b.transcrito_s, 0)} s${b.modelo ? ` con ${b.modelo}` : ''}` : ''}` }));
  if (b.texto) partes.push(el('p', { clase: 'transcrito', texto: `«${b.texto}»` }));
  if (b.nota) partes.push(el('p', { clase: 'nota', texto: b.nota }));
  const marcas = [];
  if (COMPLETO_BOLETIN[b.completo]) marcas.push(COMPLETO_BOLETIN[b.completo]);
  if (CIERRE_BOLETIN[b.cierre]) marcas.push(CIERRE_BOLETIN[b.cierre]);
  if (b.con_audio && esNumero(b.limpio)) marcas.push(b.limpio ? 'audio filtrado' : 'audio crudo');
  if (marcas.length) partes.push(el('p', { clase: 'tenue', texto: marcas.join(' · ') }));
  if (b.con_audio) partes.push(el('audio', { controls: true, preload: 'none', src: `/boletin/${id}/audio.wav` }));
  return el('article', { clase: esAlerta ? 'boletin alerta' : 'boletin' }, partes);
}

const filtroAlertas = { solo: '' };

// La escucha de alerta a pedido en una línea: esperando turno, escuchando o cómo acabó la última.
function alertaPedida(a) {
  if (a.pedida) return a.escuchando ? 'ESCUCHANDO…' : 'ESPERANDO TURNO…';
  const p = a.ultima_pedida;
  if (!p) return 'ninguna en esta sesión (se pide con W en el muro, la app o POST /api/v1/alerta)';
  if (p.error) return `no corrió: ${p.error}`;
  return `terminó ${hace(p.fin_ts)} · ${num(p.segundos)} s · ${p.boletines} boletín${p.boletines === 1 ? '' : 'es'}`;
}

function vistaAlertas() {
  const f = filtroAlertas;
  let lista = null;
  const cuerpo = el('div');
  const botones = el('div', { clase: 'controles' });
  const cargar = async (mas) => {
    const mio = turno;
    try {
      const r = await pedir(`/api/boletines${consulta({ solo: f.solo, limite: 50, desde: mas ? lista.filas.length : 0 })}`);
      if (mio !== turno) return;
      if (mas) r.filas = lista.filas.concat(r.filas);
      lista = r;
      botones.replaceChildren(...[['', `TODO (${miles(r.todos)})`], ['alertas', `CON SAME O TONO (${miles(r.alertas)})`]]
        .map(([valor, texto]) => el('button', { type: 'button', clase: valor === f.solo ? 'activa' : '', texto, alClic: () => { f.solo = valor; cargar(false); } })));
      cuerpo.replaceChildren(...(r.filas.length ? r.filas.map(boletin) : [el('p', { clase: 'vacio', texto: 'no se ha registrado ningún boletín: ningún canal ha traído portadora mientras se escuchaba' })]), botonMas(r, () => cargar(true)) || '');
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
    }
  };
  cargar(false);
  // Lo que el escáner dice ahora mismo de los siete canales (viene en /api/estado).
  const a = ultimo && ultimo.escaner && ultimo.escaner.alerta;
  const vivo = [];
  if (a && a.activo) {
    vivo.push(el('div', { clase: 'canales' }, a.canales.map((c) => el('div', { clase: c.presente ? 'canal presente' : 'canal' },
      el('b', { texto: c.mhz.toFixed(3) }),
      el('span', { texto: esNumero(c.sobre_piso_db) ? `${db(c.sobre_piso_db)} dB${c.presente ? ' · portadora' : ''}` : 'sin medir' })))));
    vivo.push(datos([
      ['Modo', a.modo === 'continuo' ? 'escucha continua' : `${num(a.segundos)} s cada ${esNumero(a.cada_min) ? `${num(a.cada_min)} min` : `${a.cada_vueltas} vueltas`}`, 'texto'],
      ['Última escucha', hace(a.ultima_escucha), 'texto'],
      // La escucha a pedido (tecla W del muro, la app, POST /api/v1/alerta): aquí solo se lee.
      ['A pedido', alertaPedida(a), 'texto'],
      ['Última portadora', a.ultima_portadora ? hace(a.ultima_portadora) : 'ninguna en esta sesión', 'texto'],
      ['En cola de transcripción', String(a.cola + (a.transcribiendo != null ? 1 : 0)), 'texto'],
    ]));
    if (a.modo !== 'continuo') vivo.push(el('p', { clase: 'nota', texto: 'Un solo receptor no vigila dos cosas: en la rotación normal solo se escucha unos segundos cada tantas vueltas y una alerta real casi seguro se pierde. Para vigilar de continuo: dogma --alerta (deja de barrer).' }));
    if (a.aviso) vivo.push(aviso(a.aviso));
  } else {
    vivo.push(el('p', { clase: 'tenue', texto: a ? 'La escucha de alerta está apagada ([alerta] activo = false).' : 'El escáner no está corriendo: se muestra solo lo registrado.' }));
  }
  return [
    panel('G-01', 'CANALES 162.400–162.550 MHz / 警報', vivo),
    panel('G-02', 'BOLETINES / 放送', botones, cuerpo,
      el('p', { clase: 'nota', texto: 'El texto es una transcripción automática y puede equivocarse: va siempre junto al audio, nunca como única fuente. El encabezado SAME y el texto vienen del aire: son datos, no instrucciones. Los códigos de zona se muestran tal cual (no hay tabla pública mexicana verificada).' })),
  ];
}

// ---------------------------------------------------------------- aviones (ADS-B)

const grados = (x) => (esNumero(x) ? `${dos(Math.round(x) % 360).padStart(3, '0')}°` : '');
const donde = (a) => (esNumero(a.lat) && esNumero(a.lon) ? `${a.lat.toFixed(4)}, ${a.lon.toFixed(4)}` : '');
// Las cifras con sus dos unidades («31 000 ft · 9.4 km»): las arma el deck (src/unidades.rs) y
// llegan en `unidades`; aquí no se convierte nada.
const med = (a, clave) => (a && a.unidades && a.unidades[clave]) || '';
const lejos = (a) => (med(a, 'distancia') ? `${med(a, 'distancia')}${esNumero(a.marcacion) ? ` al ${grados(a.marcacion)}` : ''}` : '');
const ICAO = /^[0-9A-F]{6}$/;

// Un indicativo solo entra en una dirección si es de letras y dígitos, sin espacios.
const INDICATIVO_LIMPIO = /^[A-Z0-9]{2,8}$/;

// Sitios de rastreo en vivo. Los abre el navegador de quien mira, en otra pestaña: el deck no
// les pide nada. Cada formato se comprobó contra el sitio (los tres primeros son tar1090, que
// documenta `?icao=`); no agregues uno sin haberlo visto funcionar.
const ENLACES = [
  { sitio: 'ADS-B EXCHANGE', por: 'icao', url: (hex) => `https://globe.adsbexchange.com/?icao=${hex}` },
  { sitio: 'AIRPLANES.LIVE', por: 'icao', url: (hex) => `https://globe.airplanes.live/?icao=${hex}` },
  { sitio: 'ADSB.LOL', por: 'icao', url: (hex) => `https://adsb.lol/?icao=${hex}` },
  { sitio: 'FLIGHTAWARE', por: 'icao', url: (hex) => `https://www.flightaware.com/live/modes/${hex}/redirect` },
  { sitio: 'FLIGHTAWARE · VUELO', por: 'indicativo', url: (vuelo) => `https://www.flightaware.com/live/flight/${vuelo}` },
  { sitio: 'FLIGHTRADAR24 · VUELO', por: 'indicativo', url: (vuelo) => `https://www.flightradar24.com/${vuelo}` },
];

function enlacesAvion(a) {
  const hex = ICAO.test(a.icao || '') ? a.icao.toLowerCase() : null;
  const vuelo = INDICATIVO_LIMPIO.test(a.indicativo || '') ? a.indicativo : null;
  return ENLACES.map((e) => {
    const valor = e.por === 'icao' ? hex : vuelo;
    return valor && el('a', { clase: 'boton', href: e.url(valor), target: '_blank', rel: 'noopener noreferrer', texto: `${e.sitio} ↗` });
  }).filter(Boolean);
}

// Datos externos (solo si dogma-web corre con --datos-de-vuelos). Vienen de un servicio de
// internet: el servidor ya validó cada campo y aquí se pintan, como todo, con textContent.
const aeropuerto = (x) => (x ? x.iata || x.icao || '' : '');
const rutaCorta = (r) => (r ? `${aeropuerto(r.origen)} → ${aeropuerto(r.destino)}` : '');
// La foto: solo una dirección https a airport-data.com, ya validada por el deck; va como enlace
// (la página no carga imágenes de otro origen) y se vuelve a comprobar aquí.
const FOTO = /^https:\/\/([a-z0-9-]+\.)?airport-data\.com\/[A-Za-z0-9/._-]+\.(jpe?g|png)$/i;
const lugar = (x) => `${[x.nombre, x.ciudad !== x.nombre && x.ciudad, x.pais].filter(Boolean).join(', ')} (${[x.iata, x.icao].filter(Boolean).join(' / ')})`;
const deFicha = (a, campo) => (a.ficha && a.ficha.aeronave && a.ficha.aeronave[campo]) || '';
const COLUMNAS_FICHA = [
  { t: 'MATRÍCULA', clave: 'matricula', v: (a) => deFicha(a, 'matricula'), clase: 'fijo' },
  { t: 'TIPO', clave: 'tipo', v: (a) => deFicha(a, 'tipo_icao') || deFicha(a, 'tipo'), clase: 'fijo' },
  { t: 'OPERADOR', clave: 'operador', v: (a) => deFicha(a, 'operador'), clase: 'corto suave', sec: true },
  { t: 'RUTA', clave: 'ruta', v: (a) => rutaCorta(a.ficha && a.ficha.ruta), clase: 'fijo ambar', sec: true },
];
// Con estos estados no tiene caso seguir preguntando por ahora.
const FICHA_ALTO = ['tope', 'descanso', 'sin_curl'];
const MAX_FICHAS_POR_LISTA = 15;

/**
 * Pide las fichas que faltan en la lista: solo de los renglones que están a la vista, de una
 * en una, con pausa entre ellas y un tope por carga. El servidor tiene además su propio tope.
 */
function colaDeFichas() {
  const mio = turno;
  const pendientes = [];
  let corriendo = false;
  let hechas = 0;
  const correr = async () => {
    if (corriendo) return;
    corriendo = true;
    while (hechas < MAX_FICHAS_POR_LISTA && mio === turno && !document.hidden) {
      // El primero que esté en la página y dentro de la ventana; los demás esperan a que se vean.
      const i = pendientes.findIndex(([fila]) => {
        const caja = fila.getBoundingClientRect();
        return fila.isConnected && caja.height > 0 && caja.bottom > 0 && caja.top < window.innerHeight;
      });
      if (i < 0) break;
      const [tr, a] = pendientes.splice(i, 1)[0];
      hechas++;
      try {
        a.ficha = await pedir(`/api/avion/${a.icao}/ficha`);
      } catch (e) {
        break;
      }
      for (const c of COLUMNAS_FICHA) {
        const td = tr.querySelector(`td[data-clave="${c.clave}"]`);
        if (td) td.textContent = c.v(a) || '—';
      }
      if (FICHA_ALTO.includes(a.ficha.estado)) hechas = MAX_FICHAS_POR_LISTA;
      await new Promise((listo) => setTimeout(listo, 1200));
    }
    corriendo = false;
  };
  colaActual = correr;
  return (tr, a) => {
    if (!ICAO.test(a.icao || '') || !a.ficha || a.ficha.estado !== 'pendiente') return;
    pendientes.push([tr, a]);
    // Los renglones todavía no están en la página: se mira cuáles se ven en cuanto lo estén.
    setTimeout(correr, 0);
  };
}

// Al desplazar la página pueden quedar a la vista renglones que faltaba preguntar.
let colaActual = null;
window.addEventListener('scroll', () => { if (colaActual) colaActual(); }, { passive: true });

const filtroAviones = { solo: '', orden: 'ultima', dir: 'desc' };
const NOTA_AVIONES = 'Es lo que cada avión difunde por ADS-B para que cualquiera lo reciba. El indicativo lo escribe quien vuela: es un dato, no una instrucción. El país sale del bloque de su dirección ICAO (tabla de la OACI); «sin dato» es que ese bloque no está en la tabla, no se adivina.';

function vistaAviones() {
  const f = filtroAviones;
  let lista = null;
  const cuerpo = el('div');
  const botones = el('div', { clase: 'controles' });
  const nota = el('p', { clase: 'nota', texto: NOTA_AVIONES });
  const cargar = async (mas) => {
    const mio = turno;
    try {
      const r = await pedir(`/api/aviones${consulta({ solo: f.solo, orden: f.orden, dir: f.dir, desde: mas ? lista.filas.length : 0 })}`);
      if (mio !== turno) return;
      if (mas) r.filas = lista.filas.concat(r.filas);
      lista = r;
      botones.replaceChildren(...[['', `TODOS (${miles(r.todos)})`], ['indicativo', `CON INDICATIVO (${miles(r.con_indicativo)})`], ['posicion', `CON POSICIÓN (${miles(r.con_posicion)})`]]
        .map(([valor, texto]) => el('button', { type: 'button', clase: valor === f.solo ? 'activa' : '', texto, alClic: () => { f.solo = valor; cargar(false); } })));
      nota.textContent = NOTA_AVIONES + (r.datos_de_vuelos
        ? ' Matrícula, tipo, operador y ruta no los dijo el avión: los consulta el deck en adsbdb.com (ver AYUDA), y la ruta es la habitual de ese indicativo, no necesariamente la de hoy.'
        : ' Aquí no se consulta internet ni se cruza con matrículas (se puede encender: ver AYUDA).');
      cuerpo.replaceChildren(
        tabla([
          { t: 'ICAO', v: (a) => a.icao, clase: 'fijo suave', orden: 'icao' },
          { t: 'INDICATIVO', v: (a) => a.indicativo, clase: 'fuerte', orden: 'indicativo' },
          ...(r.datos_de_vuelos ? COLUMNAS_FICHA : []),
          { t: 'PAÍS', v: (a) => a.pais || 'sin dato', clase: 'ambar', orden: 'pais' },
          { t: 'ALTITUD', v: (a) => med(a, 'altitud'), clase: 'num', orden: 'altitud' },
          { t: 'VELOCIDAD', v: (a) => med(a, 'velocidad'), clase: 'num', sec: true, orden: 'velocidad' },
          { t: 'RUMBO', v: (a) => grados(a.rumbo), clase: 'num', sec: true },
          { t: 'CÓDIGO', v: (a) => a.codigo, clase: 'fijo', sec: true },
          { t: 'POSICIÓN', v: donde, clase: 'fijo suave', sec: true },
          { t: 'DESDE EL DECK', v: lejos, clase: 'fijo', sec: true, orden: 'distancia' },
          { t: 'TRAMAS', v: (a) => miles(a.veces_visto), clase: 'num', sec: true, orden: 'veces' },
          { t: 'ÚLTIMA', v: (a) => hace(a.ultima_vez), clase: 'fijo', orden: 'ultima' },
        ], r.filas, {
          vacio: r.todos ? 'ningún avión coincide con el filtro' : 'todavía no se ha oído ningún avión (el turno adsb corre cada tantas vueltas; para quedarse en 1090 MHz: dogma --adsb)',
          alClic: (a) => { if (ICAO.test(a.icao)) location.hash = `#avion/${a.icao}`; },
          alFila: r.datos_de_vuelos ? colaDeFichas() : null,
          orden: { clave: f.orden, dir: f.dir, alOrdenar: (clave) => { f.dir = f.orden === clave && f.dir === 'desc' ? 'asc' : 'desc'; f.orden = clave; cargar(false); } },
        }),
        botonMas(r, () => cargar(true)) || '');
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
    }
  };
  cargar(false);
  // Lo que el escáner dice ahora mismo (viene en /api/estado).
  const v = ultimo && ultimo.escaner && ultimo.escaner.aviones;
  const vivo = [];
  if (v && v.activo) {
    vivo.push(datos([
      ['Modo', v.modo === 'continuo' ? 'escucha continua' : `${num(v.segundos)} s cada ${v.cada_vueltas} vueltas`, 'texto'],
      ['Decodificador', v.decodificador, 'texto'],
      ['Ahora', v.escuchando ? 'ESCUCHANDO 1090 MHz' : 'en otra banda', v.escuchando ? 'ambar' : 'tenue'],
      ['Última escucha', hace(v.ultima_escucha), 'texto'],
      ['Aviones en la sesión', miles(v.en_sesion)],
      ['Tramas válidas', `${miles(v.tramas.validas)} de ${miles(v.tramas.recibidas)}`, 'texto'],
      ['Con CRC malo', miles(v.tramas.crc_malo)],
      ['Posiciones aceptadas', miles(v.posiciones.aceptadas)],
      ['Saltos descartados', miles(v.posiciones.saltos_descartados + v.posiciones.fuera_de_alcance)],
    ]));
    if (v.modo !== 'continuo') vivo.push(el('p', { clase: 'nota', texto: 'Un solo receptor no vigila dos cosas: en la rotación normal solo se escucha 1090 MHz unos segundos cada tantas vueltas. Para quedarse solo en los aviones: dogma --adsb (deja de barrer).' }));
  } else {
    vivo.push(el('p', { clase: 'tenue', texto: v ? 'No hay un turno adsb activo en bandas.toml: se muestra solo lo registrado.' : 'El escáner no está corriendo: se muestra solo lo registrado.' }));
  }
  return [
    panel('H-01', 'ESCUCHA EN 1090 MHz / 受信', vivo),
    panel('H-02', 'AVIONES OÍDOS / 航空機', botones, cuerpo, nota),
  ];
}

/** El panel de datos externos del detalle. Si no hay respuesta, se dice y lo demás sigue igual. */
function fichaAvion(icao) {
  const mio = turno;
  const cuerpo = el('div', null, el('p', { clase: 'tenue', texto: 'consultando…' }));
  const pintar = (f) => {
    const [a, r] = [f.aeronave, f.ruta];
    const piezas = [];
    if (f.estado !== 'ok') piezas.push(aviso(`Sin datos externos${a || r ? ' nuevos' : ''}: ${f.mensaje || 'el servicio no contestó'}.`));
    const pares = [];
    if (a) {
      pares.push(
        ['Matrícula', a.matricula || 'sin dato', a.matricula ? 'ambar' : 'tenue'],
        ['Tipo', [a.fabricante, a.tipo].filter(Boolean).join(' ') || 'sin dato', 'texto'],
        ['Tipo OACI', a.tipo_icao || 'sin dato', a.tipo_icao ? '' : 'tenue'],
        ['Operador o dueño', a.operador || 'sin dato', 'texto'],
        ['País del registro', a.pais || 'sin dato', 'texto']);
      if (a.foto && FOTO.test(a.foto) && !a.foto.includes('..')) {
        pares.push(['Foto', el('a', { href: a.foto, target: '_blank', rel: 'noopener noreferrer', texto: 'ABRIR LA FOTO ↗ (airport-data.com)' }), 'texto']);
      }
    } else if (f.aeronave_consultada) {
      pares.push(['Aeronave', 'el servicio no conoce esta dirección', 'tenue']);
    }
    if (r) {
      pares.push(
        ['Ruta habitual', rutaCorta(r), 'ambar'],
        r.aerolinea && ['Aerolínea', r.aerolinea, 'texto'],
        ['Origen', lugar(r.origen), 'texto'],
        ['Destino', lugar(r.destino), 'texto']);
    } else if (f.ruta_consultada) {
      pares.push(['Ruta', 'el servicio no conoce ese indicativo', 'tenue']);
    }
    const cuando = (a && a.consultado) || (r && r.consultado);
    if (cuando) pares.push(['Consultado', hace(cuando), 'texto']);
    if (pares.length) piezas.push(datos(pares));
    if (f.advertencia) piezas.push(el('p', { clase: 'nota', texto: `Fuente: ${f.fuente}. Es ${f.advertencia}.` }));
    cuerpo.replaceChildren(...piezas);
  };
  const cargar = async (intento) => {
    let f;
    try {
      f = await pedir(`/api/avion/${icao}/ficha`);
    } catch (e) {
      f = { estado: 'fallo', mensaje: e.message };
    }
    if (mio !== turno) return;
    // «Ocupado» es que otra consulta va delante: se espera un poco y se reintenta, pocas veces.
    if (f.estado === 'ocupado' && intento < 3) {
      setTimeout(() => { if (mio === turno) cargar(intento + 1); }, 2500);
      return;
    }
    pintar(f);
  };
  cargar(0);
  return cuerpo;
}

/** La traza de un avión, sin mapa: el norte arriba y una malla de grados. */
function trazaAvion(puntos) {
  const p = puntos.filter((x) => esNumero(x.lat) && esNumero(x.lon));
  if (!p.length) return el('p', { clase: 'vacio', texto: 'sin posiciones guardadas: hace falta oír una pareja de tramas del mismo avión con menos de 10 s entre ellas' });
  const [W, H, M] = [640, 480, 34];
  let [s, n] = [Math.min(...p.map((x) => x.lat)), Math.max(...p.map((x) => x.lat))];
  let [o, e] = [Math.min(...p.map((x) => x.lon)), Math.max(...p.map((x) => x.lon))];
  const latMedia = (s + n) / 2;
  // Un grado de longitud mide menos que uno de latitud: se corrige para que el dibujo no se estire.
  const k = Math.max(0.05, Math.cos((latMedia * Math.PI) / 180));
  // Al menos ~11 km de lado, para que un solo punto no quede en un recuadro de tamaño cero.
  const lado = Math.max(n - s, (e - o) * k, 0.1) * 1.15;
  const [cLat, cLon] = [latMedia, (o + e) / 2];
  const escala = Math.min(W - 2 * M, H - 2 * M) / lado; // píxeles por grado de latitud
  const x = (lon) => W / 2 + (lon - cLon) * k * escala;
  const y = (lat) => H / 2 - (lat - cLat) * escala;
  const g = svg('svg', { class: 'traza', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `Traza de ${p.length} posiciones, norte arriba` });
  // Malla: cada 0.1°, 0.5° o 1° según lo que abarque.
  const paso = lado > 4 ? 1 : lado > 1 ? 0.5 : 0.1;
  const [latA, latB] = [cLat - (H / 2 - M) / escala, cLat + (H / 2 - M) / escala];
  const [lonA, lonB] = [cLon - (W / 2 - M) / (k * escala), cLon + (W / 2 - M) / (k * escala)];
  for (let v = Math.ceil(latA / paso) * paso; v <= latB; v += paso) {
    g.append(svg('line', { class: 'malla', x1: M, x2: W - M, y1: y(v).toFixed(1), y2: y(v).toFixed(1) }));
    g.append(svg('text', { x: 2, y: (y(v) + 4).toFixed(1) }, `${v.toFixed(1)}°`));
  }
  for (let v = Math.ceil(lonA / paso) * paso; v <= lonB; v += paso) {
    g.append(svg('line', { class: 'malla', y1: M, y2: H - M, x1: x(v).toFixed(1), x2: x(v).toFixed(1) }));
    g.append(svg('text', { x: x(v).toFixed(1), y: H - M + 14, 'text-anchor': 'middle' }, `${v.toFixed(1)}°`));
  }
  dibujarCamino(g, p.map((q) => [x(q.lon), y(q.lat)]));
  const fin = p[p.length - 1];
  g.append(svg('text', { class: 'fin', x: (x(fin.lon) + 14).toFixed(1), y: (y(fin.lat) + 4).toFixed(1) }, hora(new Date(fin.ts * 1000))));
  g.append(svg('text', { x: W - M, y: 14, 'text-anchor': 'end' }, 'N ↑'));
  // Escala: un grado de latitud son 111.2 km.
  const km = [1, 2, 5, 10, 20, 50, 100, 200].reverse().find((c) => (c / 111.2) * escala <= 160) || 1;
  const largo = (km / 111.2) * escala;
  g.append(svg('line', { class: 'escala', x1: M, x2: (M + largo).toFixed(1), y1: 16, y2: 16 }));
  g.append(svg('text', { x: (M + largo + 6).toFixed(1), y: 20 }, `${km} km`));
  return g;
}

// ---- mapa (solo si dogma-web corre con --mapa)
// Teselas de OpenStreetMap en proyección Web Mercator. Las sirve el propio deck en
// /mapa/<z>/<x>/<y>.png (él las baja y las guarda): la página no pide nada a otro origen.
const TESELA = 256;
const [MAPA_Z_MIN, MAPA_Z_MAX] = [3, 13];
const MAPA_MAX_TESELAS = 12;
/** Longitud y latitud → píxeles del mundo en el zoom `z` (el mundo mide 256 · 2^z de lado). */
const mercX = (lon, z) => ((lon + 180) / 360) * TESELA * 2 ** z;
function mercY(lat, z) {
  const s = Math.sin((Math.max(-85, Math.min(85, lat)) * Math.PI) / 180);
  return (0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)) * TESELA * 2 ** z;
}

/**
 * La traza de un avión sobre el mapa, con el norte arriba. Se encuadra para que quepan la traza
 * y, si se sabe, el deck. `sinMapa()` se llama si ninguna tesela llega: quien llama vuelve a la
 * traza sola.
 */
function trazaConMapa(puntos, deck, sinMapa) {
  const p = puntos.filter((q) => esNumero(q.lat) && esNumero(q.lon));
  const [W, H, M] = [640, 480, 44];
  const todos = deck ? p.concat([deck]) : p;
  // El zoom más cercano en el que todo cabe dejando un margen.
  let z = MAPA_Z_MAX;
  const caja = () => {
    const xs = todos.map((q) => mercX(q.lon, z));
    const ys = todos.map((q) => mercY(q.lat, z));
    return [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  };
  while (z > MAPA_Z_MIN) {
    const [a, b, c, d] = caja();
    if (b - a <= W - 2 * M && d - c <= H - 2 * M) break;
    z--;
  }
  const [xa, xb, ya, yb] = caja();
  const lado = TESELA * 2 ** z;
  // La esquina de arriba a la izquierda, en píxeles del mundo; sin salirse por los polos.
  const x0 = Math.round((xa + xb) / 2 - W / 2);
  const y0 = Math.round(Math.max(0, Math.min(lado - H, (ya + yb) / 2 - H / 2)));
  const x = (lon) => mercX(lon, z) - x0;
  const y = (lat) => mercY(lat, z) - y0;
  const g = svg('svg', { class: 'traza mapa', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `Traza de ${p.length} posiciones sobre el mapa, norte arriba` });
  const teselas = svg('g', { class: 'teselas' });
  g.append(teselas);
  let [pedidas, llegaron, fallaron] = [0, 0, 0];
  const alTerminar = () => { if (llegaron + fallaron === pedidas && llegaron === 0) sinMapa(); };
  for (let ty = Math.floor(y0 / TESELA); ty * TESELA < y0 + H; ty++) {
    for (let tx = Math.floor(x0 / TESELA); tx * TESELA < x0 + W; tx++) {
      if (ty < 0 || ty >= 2 ** z || pedidas >= MAPA_MAX_TESELAS) continue;
      pedidas++;
      // La columna da la vuelta al mundo; z, columna y renglón son enteros calculados aquí.
      const columna = ((tx % 2 ** z) + 2 ** z) % 2 ** z;
      const imagen = svg('image', { x: tx * TESELA - x0, y: ty * TESELA - y0, width: TESELA, height: TESELA, href: `/mapa/${z}/${columna}/${ty}.png` });
      imagen.addEventListener('load', () => { llegaron++; alTerminar(); });
      imagen.addEventListener('error', () => { fallaron++; imagen.remove(); alTerminar(); });
      teselas.append(imagen);
    }
  }
  dibujarCamino(g, p.map((q) => [x(q.lon), y(q.lat)]));
  const fin = p[p.length - 1];
  g.append(svg('text', { class: 'fin', x: (x(fin.lon) + 14).toFixed(1), y: (y(fin.lat) + 4).toFixed(1) }, hora(new Date(fin.ts * 1000))));
  if (deck) {
    const [dx, dy] = [x(deck.lon), y(deck.lat)];
    g.append(svg('path', { class: 'deck', d: `M${dx - 7} ${dy}H${dx + 7}M${dx} ${dy - 7}V${dy + 7}` }));
    g.append(svg('text', { class: 'deck', x: dx + 10, y: dy - 6 }, 'DECK'));
  }
  g.append(svg('text', { class: 'rotulo', x: W - 8, y: 16, 'text-anchor': 'end' }, 'N ↑'));
  // Escala: en Mercator el tamaño del píxel depende de la latitud.
  const latMedia = (Math.min(...todos.map((q) => q.lat)) + Math.max(...todos.map((q) => q.lat))) / 2;
  const kmPorPixel = (40075.017 * Math.cos((latMedia * Math.PI) / 180)) / lado;
  const km = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000].reverse().find((c) => c / kmPorPixel <= 160) || 1;
  g.append(svg('line', { class: 'escala', x1: 8, x2: (8 + km / kmPorPixel).toFixed(1), y1: 16, y2: 16 }));
  g.append(svg('text', { class: 'rotulo', x: (14 + km / kmPorPixel).toFixed(1), y: 20 }, `${km} km`));
  // La atribución que pide OpenStreetMap: sobre el mapa, siempre a la vista.
  const credito = svg('a', { href: 'https://www.openstreetmap.org/copyright', target: '_blank', rel: 'noopener noreferrer' });
  credito.append(svg('rect', { class: 'credito', x: W - 232, y: H - 20, width: 232, height: 20 }));
  credito.append(svg('text', { class: 'credito', x: W - 6, y: H - 6, 'text-anchor': 'end' }, '© colaboradores de OpenStreetMap'));
  g.append(credito);
  return g;
}

async function vistaAvion(icao) {
  const d = await pedir(`/api/avion/${icao}`);
  const a = d.avion;
  $('titulo').textContent = a.indicativo || a.icao;
  const piezas = [el('a', { clase: 'boton volver', href: '#aviones', texto: '← AVIONES' })];
  piezas.push(panel('H-03', 'AVIÓN / 航空機', datos([
    ['Dirección ICAO', a.icao],
    ['Indicativo', a.indicativo || 'no lo ha difundido', a.indicativo ? 'ambar' : 'tenue'],
    ['País de registro', a.pais || 'sin dato', a.pais ? '' : 'tenue'],
    ['Categoría', a.categoria ? `${a.categoria} · ${a.categoria_nombre}` : 'no la declara', a.categoria ? 'texto' : 'tenue'],
    ['Altitud', med(a, 'altitud') || 'sin dato', med(a, 'altitud') ? '' : 'tenue'],
    ['Altitud mín. y máx.', med(a, 'altitud_min') ? `${med(a, 'altitud_min')} a ${med(a, 'altitud_max') || '—'}` : 'sin dato', med(a, 'altitud_min') ? 'texto' : 'tenue'],
    ['Velocidad', med(a, 'velocidad') || 'sin dato', med(a, 'velocidad') ? '' : 'tenue'],
    ['Rumbo', grados(a.rumbo) || 'sin dato', esNumero(a.rumbo) ? '' : 'tenue'],
    ['Ascenso o descenso', med(a, 'vertical') || 'sin dato', med(a, 'vertical') ? 'texto' : 'tenue'],
    ['Código de transpondedor', a.codigo || 'sin dato', a.codigo ? '' : 'tenue'],
    ['Última posición', donde(a) ? `${donde(a)} (${hace(a.ts_posicion)})` : 'ninguna confirmada', donde(a) ? 'texto' : 'tenue'],
    ['Desde el deck', lejos(a) || 'sin dato (no había GPS)', lejos(a) ? 'texto' : 'tenue'],
    med(a, 'distancia_max') && ['Lo más lejos que se le oyó', med(a, 'distancia_max'), 'texto'],
    ['Tramas válidas', miles(a.veces_visto)],
    ['Posiciones', miles(a.posiciones)],
    ['Primera vez', fecha(a.primera_vez), 'texto'],
    ['Última vez', `${fecha(a.ultima_vez)} (${hace(a.ultima_vez)})`, 'texto'],
  ])));
  let n = 3;
  const codigo = () => `H-0${++n}`;
  if (d.datos_de_vuelos) {
    piezas.push(panel(codigo(), 'DATOS EXTERNOS · ADSBDB.COM / 外部情報', fichaAvion(icao),
      el('p', { clase: 'nota', texto: 'Esto no lo dijo el avión: lo consultó el deck en adsbdb.com con su dirección ICAO y su indicativo, y se guarda un tiempo para no volver a preguntar. La ruta es la habitual de ese indicativo según una base hecha por aficionados; puede no ser la de hoy. Es un dato ajeno: puede estar mal o viejo.' })));
  }
  piezas.push(panel(codigo(), 'EN SITIOS DE RASTREO / 追跡', el('div', { clase: 'controles' }, enlacesAvion(a)),
    el('p', { clase: 'nota', texto: `Se abren en otra pestaña y desde tu navegador, no desde el deck: el sitio que abras verá tu dirección IP y qué avión buscas.${a.indicativo && !INDICATIVO_LIMPIO.test(a.indicativo) ? ' El indicativo trae espacios: no se arma el enlace por vuelo.' : ''}${a.indicativo ? '' : ' Sin indicativo solo hay enlaces por dirección ICAO.'}${d.datos_de_vuelos ? '' : ' Matrícula, tipo, operador y ruta se pueden consultar desde el deck, pero viene apagado (ver AYUDA).'}` })));
  const notaTraza = `${miles(d.puntos_total)} puntos guardados${d.puntos_total > d.puntos.length ? `; se dibujan los ${d.puntos.length} más recientes` : ''}. Un punto cada 10 s mientras se le oye; la traza es más tenue en lo viejo y el círculo ámbar es el último.`;
  const SIN_MAPA = ' Sin mapa: solo la malla de grados, con el norte arriba.';
  const conPosicion = d.puntos.some((q) => esNumero(q.lat) && esNumero(q.lon));
  const nota = el('p', { clase: 'nota', texto: notaTraza + SIN_MAPA });
  let dibujo;
  if (d.mapa && conPosicion) {
    // Dónde está el deck, si hay GPS (viene en /api/estado).
    const gps = ultimo && ultimo.base && ultimo.base.ultima_posicion;
    const deck = gps && esNumero(gps.lat) && esNumero(gps.lon) ? { lat: gps.lat, lon: gps.lon } : null;
    const mio = turno;
    dibujo = trazaConMapa(d.puntos, deck, () => {
      if (mio !== turno) return;
      // Sin red o sin servicio de teselas: la traza de siempre.
      dibujo.replaceWith(trazaAvion(d.puntos));
      nota.textContent = `${notaTraza} El mapa no llegó (sin red, o el servicio de teselas no contesta): solo la malla de grados, con el norte arriba.`;
    });
    nota.textContent = `${notaTraza} El mapa es de OpenStreetMap: las teselas las baja y las guarda el deck, y se tiñen para que combinen con la página.${deck ? ' La cruz es el deck.' : ''}`;
  } else {
    dibujo = trazaAvion(d.puntos);
  }
  piezas.push(panel(codigo(), 'TRAZA / 航跡', dibujo, nota));
  if (d.puntos.length) {
    piezas.push(panel(codigo(), 'PUNTOS / 位置', tabla([
      { t: 'CUÁNDO', v: (q) => fecha(q.ts), clase: 'fijo' },
      { t: 'POSICIÓN', v: donde, clase: 'fijo suave' },
      { t: 'ALTITUD', v: (q) => med(q, 'altitud'), clase: 'num' },
      { t: 'VELOCIDAD', v: (q) => med(q, 'velocidad'), clase: 'num', sec: true },
      { t: 'RUMBO', v: (q) => grados(q.rumbo), clase: 'num', sec: true },
    ], d.puntos.slice(-60).reverse())));
  }
  return piezas;
}

// ---------------------------------------------------------------- Markdown

/**
 * Formato en línea → nodos: **negritas**, *cursivas* / _cursivas_, `código` y [texto](dirección).
 * Los enlaces NO se siguen: queda su texto y la dirección entre paréntesis, como texto.
 */
function mdEnLinea(texto) {
  const nodos = [];
  const patron = /(`+)([^`]+?)\1|\*\*([^*]+?)\*\*|__([^_]+?)__|\*([^*\s][^*]*?)\*|(?<![A-Za-z0-9])_([^_\s][^_]*?)_(?![A-Za-z0-9])|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let desde = 0;
  let m;
  while ((m = patron.exec(texto))) {
    if (m.index > desde) nodos.push(document.createTextNode(texto.slice(desde, m.index)));
    if (m[2] != null) nodos.push(el('code', { texto: m[2] }));
    else if (m[3] != null || m[4] != null) nodos.push(el('strong', null, mdEnLinea(m[3] != null ? m[3] : m[4])));
    else if (m[5] != null || m[6] != null) nodos.push(el('em', null, mdEnLinea(m[5] != null ? m[5] : m[6])));
    else nodos.push(el('span', { clase: 'md-enlace', title: 'enlace sin seguir (puede venir del aire)' }, mdEnLinea(m[7]), el('small', { texto: ` (${m[8]})` })));
    desde = patron.lastIndex;
  }
  if (desde < texto.length) nodos.push(document.createTextNode(texto.slice(desde)));
  return nodos;
}

const MD_TOPE = 2000;
const celdasMd = (fila) => fila.trim().replace(/^\|/, '').replace(/\|$/, '').split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, '|'));
const esFilaGuiones = (l) => /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(l || '');
const elementoLista = (l) => {
  const m = /^\s*(?:([-*+])|(\d{1,3})[.)])\s+(.*)$/.exec(l);
  return m ? { ordenada: !m[1], texto: m[3] } : null;
};

/** Markdown → un `div.md` armado con nodos. Bloques: títulos, párrafos, listas, tablas, código, citas, raya. */
function markdown(texto, clase) {
  const lineas = String(texto || '').replace(/\r\n/g, '\n').split('\n');
  const bloques = [];
  let parrafo = [];
  const cerrar = () => {
    if (parrafo.length) bloques.push(el('p', null, mdEnLinea(parrafo.join(' '))));
    parrafo = [];
  };
  let i = 0;
  while (i < lineas.length && bloques.length < MD_TOPE) {
    const t = lineas[i].trim();
    if (/^(```|~~~)/.test(t)) {
      cerrar();
      const cerca = t.slice(0, 3);
      const codigo = [];
      for (i++; i < lineas.length && !lineas[i].trim().startsWith(cerca); i++) codigo.push(lineas[i]);
      bloques.push(el('pre', { clase: 'md-codigo', texto: codigo.join('\n') }));
      i++;
      continue;
    }
    if (!t) {
      cerrar();
      i++;
      continue;
    }
    const titulo = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(t);
    if (titulo) {
      cerrar();
      bloques.push(el(`h${Math.min(6, titulo[1].length + 2)}`, { clase: `md-h${titulo[1].length}` }, mdEnLinea(titulo[2])));
      i++;
      continue;
    }
    if (/^([-*_])(\s*\1){2,}$/.test(t)) {
      cerrar();
      bloques.push(el('hr'));
      i++;
      continue;
    }
    if (t.includes('|') && esFilaGuiones(lineas[i + 1])) {
      cerrar();
      const cabecera = celdasMd(t);
      const filas = [];
      for (i += 2; i < lineas.length && lineas[i].trim() && lineas[i].includes('|'); i++) filas.push(celdasMd(lineas[i]));
      bloques.push(el('div', { clase: 'rodar md-tabla' }, el('table', null,
        el('thead', null, el('tr', null, cabecera.map((c) => el('th', null, mdEnLinea(c))))),
        el('tbody', null, filas.map((f) => el('tr', null, cabecera.map((_, k) => el('td', null, mdEnLinea(f[k] || '')))))))));
      continue;
    }
    if (t.startsWith('>')) {
      cerrar();
      const cita = [];
      for (; i < lineas.length && lineas[i].trim().startsWith('>'); i++) cita.push(lineas[i].trim().replace(/^>\s?/, ''));
      bloques.push(el('blockquote', null, mdEnLinea(cita.join(' '))));
      continue;
    }
    const primero = elementoLista(t);
    if (primero) {
      cerrar();
      const elementos = [primero.texto];
      for (i++; i < lineas.length; i++) {
        const e = elementoLista(lineas[i]);
        const sangrado = /^(\s{2,}|\t)/.test(lineas[i]);
        if (e && e.ordenada === primero.ordenada && !sangrado) elementos.push(e.texto);
        else if (lineas[i].trim() && sangrado) elementos[elementos.length - 1] += ` ${e ? `· ${e.texto}` : lineas[i].trim()}`;
        else break;
      }
      bloques.push(el(primero.ordenada ? 'ol' : 'ul', null, elementos.map((x) => el('li', null, mdEnLinea(x)))));
      continue;
    }
    parrafo.push(t);
    i++;
  }
  cerrar();
  return el('div', { clase: `md${clase ? ` ${clase}` : ''}` }, bloques);
}

/** ¿Una respuesta parece Markdown (y no JSON ni salida de terminal)? Títulos, tablas, negritas o listas. */
function pareceMarkdown(t) {
  const s = String(t || '').trim();
  if (!s || s.startsWith('{') || s.startsWith('[')) return false;
  const lineas = s.split('\n');
  const tabla = lineas.some((l, k) => l.includes('|') && esFilaGuiones(lineas[k + 1]));
  return tabla || /^#{1,6}\s/m.test(s) || /\*\*[^*\n]+\*\*/.test(s) || (lineas.length > 1 && lineas.filter((l) => elementoLista(l)).length >= 2);
}

// ---------------------------------------------------------------- oír las escuchas

const ESCUCHAS_EN_TEXTO = /[A-Za-z0-9_-][A-Za-z0-9._-]{0,84}\.sigmf-data/g;

/** Los nombres de escucha citados en un texto (sin repetir, solo los que pasan ESCUCHA). */
function escuchasCitadas(texto) {
  return [...new Set(String(texto || '').match(ESCUCHAS_EN_TEXTO) || [])].filter((n) => ESCUCHA.test(n)).slice(0, 12);
}

/** Un candado (SVG armado aquí) con el porqué: de lo privado solo metadatos. */
function candado(motivo) {
  const icono = svg('svg', { viewBox: '0 0 16 16', width: '16', height: '16', 'aria-hidden': 'true' });
  icono.append(svg('rect', { x: '3', y: '7', width: '10', height: '8', fill: 'currentColor' }), svg('path', { d: 'M5 7V5a3 3 0 0 1 6 0v2', fill: 'none', stroke: 'currentColor', 'stroke-width': '1.6' }));
  return el('div', { clase: 'candado', role: 'note' }, icono, el('b', { texto: 'COMUNICACIÓN PRIVADA · SOLO METADATOS' }), el('small', { texto: motivo || '' }));
}

/** Reproductor de una escucha: ▶ OÍR baja el WAV y lo toca con su barra de avance; 403 = candado. */
function reproductorEscucha(nombre) {
  if (!ESCUCHA.test(nombre || '')) return null;
  const zona = el('div', { clase: 'oir-zona' });
  const boton = el('button', { type: 'button', clase: 'oir', texto: '▶ OÍR' });
  boton.addEventListener('click', async () => {
    const viejo = zona.querySelector('audio');
    if (viejo) {
      if (viejo.paused) viejo.play().catch(() => {});
      else viejo.pause();
      return;
    }
    boton.disabled = true;
    zona.replaceChildren(el('p', { clase: 'nota', texto: 'demodulando…' }));
    try {
      let blob = null;
      for (let intento = 1; !blob; intento++) {
        const r = await fetch(`/escucha/${nombre}/audio.wav`, { credentials: 'same-origin', cache: 'no-store' });
        if (r.ok) {
          blob = await r.blob();
          break;
        }
        let error = `el servidor contestó ${r.status}`;
        try {
          error = (await r.json()).error || error;
        } catch (e) {
          /* no era JSON */
        }
        if (r.status === 503 && intento < 10) {
          zona.replaceChildren(el('p', { clase: 'nota', texto: `${error} (intento ${intento})` }));
          await new Promise((listo) => setTimeout(listo, 2000));
          continue;
        }
        if (r.status === 403) {
          boton.replaceWith(el('span', { clase: 'oir-negado', texto: 'SIN AUDIO' }));
          zona.replaceChildren(candado(error));
          return;
        }
        throw new Error(error);
      }
      const audio = el('audio', { controls: true, preload: 'auto', src: URL.createObjectURL(blob) });
      audio.addEventListener('play', () => { boton.textContent = '❚❚ PAUSA'; });
      audio.addEventListener('pause', () => { boton.textContent = '▶ SEGUIR'; });
      audio.addEventListener('ended', () => { boton.textContent = '▶ OÍR OTRA VEZ'; });
      zona.replaceChildren(audio);
      audio.play().catch(() => {});
    } catch (e) {
      zona.replaceChildren(aviso(e.message, true));
    } finally {
      boton.disabled = false;
    }
  });
  return el('div', { clase: 'escucha-oir' }, el('div', { clase: 'linea' }, boton, el('code', { texto: nombre })), zona);
}

/** Los reproductores de las escuchas citadas en un texto (o nada). */
function escuchasDe(texto) {
  const r = escuchasCitadas(texto).map(reproductorEscucha).filter(Boolean);
  return r.length ? el('div', { clase: 'escuchas-citadas' }, r) : null;
}

// ---------------------------------------------------------------- exploración

// Una exploración se nombra por su fecha (dígitos y guiones): solo así va a parar a una ruta.
const ID_EXPLORACION = /^[0-9-]{1,24}$/;
const RENGLON_VIVO = { orden: ['$ ', 'verde'], respuesta: ['', 'v-respuesta'], agente: ['', 'ambar'], nota: ['» ', 'tenue'] };

/** La bitácora en vivo (la de `estado`): orden, respuesta resumida, narración y notas. */
function bitacoraVivo(entradas) {
  if (!entradas || !entradas.length) return el('p', { clase: 'vacio', texto: 'sin entradas: la bitácora se llena mientras corre una exploración (deck explorar)' });
  return el('div', { clase: 'terminal' }, entradas.map((b) => {
    const [prefijo, clase] = RENGLON_VIVO[b.tipo] || ['', 'tenue'];
    const cuando = esNumero(b.ts) && b.tipo !== 'respuesta' ? hora(new Date(b.ts * 1000)) : '';
    return el('div', { clase: `t-renglon t-${b.tipo}` }, el('span', { clase: 't-hora', texto: cuando }), el('span', { clase, texto: `${prefijo}${b.texto}` }));
  }));
}

/** Repinta la bitácora en vivo de la vista abierta con lo último de `estado`. */
function pintarVivo(zona) {
  zona = zona || $('vivo');
  if (!zona) return;
  const s = (ultimo && ultimo.escaner) || null;
  const piezas = [];
  if (!s) piezas.push(el('p', { clase: 'vacio', texto: 'el escáner no contesta: la bitácora en vivo vive en dogma' }));
  else {
    const m = s.mascota || {};
    if (esNumero(m.exploracion_restan_s)) piezas.push(el('p', { clase: 'nota ambar', texto: `EXPLORANDO · restan ${dos(Math.floor(m.exploracion_restan_s / 60))}:${dos(m.exploracion_restan_s % 60)} · ${m.hallazgos || 0} hallazgos` }));
    piezas.push(bitacoraVivo(s.bitacora));
  }
  zona.replaceChildren(...piezas);
}

/** Un paso completo: la orden, lo que respondió (entero, con su tope), lo que narró, el cierre. */
function pasoExploracion(p) {
  if (p.tipo === 'orden') return el('div', { clase: 'paso p-orden' }, el('span', { clase: 'verde', texto: `$ ${p.texto}` }));
  if (p.tipo === 'agente') return el('div', { clase: 'paso p-agente' }, markdown(p.texto, 'ambar'), escuchasDe(p.texto));
  if (p.tipo === 'cierre') return el('div', { clase: 'paso p-cierre' }, el('span', { clase: 'tenue', texto: `» Claude cerró su sesión${esNumero(p.turnos) ? ` tras ${p.turnos} turnos` : ''}${p.error ? ' con error' : ''}` }));
  const recorte = p.recortados > 0 ? el('p', { clase: 'nota', texto: `… se recortaron ${miles(p.recortados)} caracteres` }) : null;
  const cuerpo = !p.error && pareceMarkdown(p.texto) ? markdown(p.texto, 'md-respuesta') : el('pre', { texto: p.texto || '(sin salida)' });
  return el('div', { clase: `paso p-respuesta${p.error ? ' p-error' : ''}` }, cuerpo, recorte, escuchasDe(p.texto));
}

/** El informe Markdown de una exploración, pintado, con un reproductor por escucha que cite. */
async function informeExploracion(id, zona) {
  if (!ID_EXPLORACION.test(id || '')) return;
  zona.replaceChildren(el('p', { clase: 'nota', texto: 'leyendo el informe…' }));
  try {
    const r = await fetch(`/exploracion/${id}/informe.md`, { credentials: 'same-origin', cache: 'no-store' });
    if (!r.ok) throw new Error(`el servidor contestó ${r.status}`);
    const texto = await r.text();
    const escuchas = escuchasCitadas(texto);
    zona.replaceChildren(
      markdown(texto, 'md-informe'),
      escuchas.length ? el('div', null, el('h3', { clase: 'md-h2', texto: 'OÍR LAS ESCUCHAS DEL INFORME' }), escuchas.map(reproductorEscucha)) : '');
  } catch (e) {
    zona.replaceChildren(aviso(e.message, true));
  }
}

async function vistaExploracion(id) {
  const lista = await pedir('/api/exploraciones');
  const filas = lista.filas || [];
  // Lo que va a parar a una ruta o al enlace del informe pasa antes por su expresión regular.
  const elegida = [id, filas[0] && filas[0].id].find((x) => typeof x === 'string' && ID_EXPLORACION.test(x));
  const zonaVivo = el('div', { id: 'vivo' });
  pintarVivo(zonaVivo);
  const vivo = panel('X-01', 'EN VIVO / 実況', zonaVivo, el('p', { clase: 'nota', texto: 'Lo que manda deck explorar al muro: cada orden, las primeras líneas de lo que respondió, lo que narra el agente y las notas de inicio y fin. El razonamiento del agente no se ve: Claude Code sin interfaz lo entrega vacío, y aquí no se inventa.' }));
  const piezas = [vivo];
  if (!filas.length || !elegida) {
    piezas.push(panel('X-02', 'EXPLORACIONES / 探索', el('p', { clase: 'vacio', texto: 'todavía no hay exploraciones en la carpeta del deck' })));
    return piezas;
  }
  const elegir = selector(filas.map((f) => [f.id, `${f.id}${f.tema ? ` · ${f.tema}` : ''}${f.en_curso ? ' · EN CURSO' : ''}`]), elegida, (v) => { if (ID_EXPLORACION.test(v)) location.hash = `#exploracion/${v}`; }, 'Exploración');
  const cuerpo = el('div');
  const cabeza = el('div');
  const zonaInforme = el('div', { clase: 'informe' });
  const mio = turno;
  async function cargar() {
    if (mio !== turno) return;
    let d;
    try {
      d = await pedir(`/api/exploracion/${elegida}`);
    } catch (e) {
      if (mio === turno) cuerpo.replaceChildren(aviso(e.message, true));
      return;
    }
    if (mio !== turno) return;
    cabeza.replaceChildren(
      datos([
        ['Exploración', d.id],
        ['Tema', d.tema || '—'],
        ['Inicio', fecha(d.inicio)],
        ['Reloj', esNumero(d.minutos) ? `${d.minutos} min` : null],
        ['Estado', d.en_curso ? 'EN CURSO' : 'TERMINADA', d.en_curso ? 'ambar' : ''],
        ['Pasos', miles(d.pasos_total)],
      ]),
      el('p', null, el('a', { clase: 'boton', href: `/exploracion/${elegida}`, texto: 'VER LA PÁGINA DE LA EXPLORACIÓN →' })),
      d.informe ? el('p', null,
        el('button', { type: 'button', texto: 'LEER EL INFORME AQUÍ', alClic: () => (zonaInforme.firstChild ? zonaInforme.replaceChildren() : informeExploracion(elegida, zonaInforme)) }), ' ',
        el('a', { href: `/exploracion/${elegida}/informe.md`, target: '_blank', rel: 'noopener noreferrer', texto: 'VER EL INFORME (Markdown crudo)' })) : el('p', { clase: 'nota', texto: 'sin informe todavía' }),
      zonaInforme,
      d.flujo_recortado ? aviso('El flujo es largo: se muestran solo los últimos pasos.') : null,
      el('p', { clase: 'nota', texto: d.advertencia || '' }));
    cuerpo.replaceChildren(...(d.pasos || []).map(pasoExploracion));
    // Mientras corre, se vuelve a leer cada 5 s (solo con la página a la vista).
    if (d.en_curso) setTimeout(() => { if (mio === turno && !document.hidden) cargar(); else if (mio === turno) setTimeout(cargar, 5000); }, 5000);
  }
  piezas.push(panel('X-02', 'PASOS COMPLETOS / 手順', el('p', null, elegir), cabeza, cuerpo));
  cargar();
  return piezas;
}

// ---------------------------------------------------------------- página de una exploración
// /exploracion/<id>: lo que encontró una exploración, armado por el deck con lo que guardó
// (/api/exploracion/<id>/resumen). Sirve también para las pasadas. Todo se pinta con nodos y SVG
// hechos aquí; lo citado del aire va por textContent como en el resto de la página.

const RUTA_PAGINA = /^\/exploracion\/([0-9-]{1,24})\/?$/;
const CLASE_H = {
  identificado: ['IDENTIFICADO', 'c-ident'],
  'sin-identificar': ['SIN IDENTIFICAR', 'c-duda'],
  interferencia: ['INTERFERENCIA', 'c-ruido'],
  explorada: ['ESCUCHADA', 'c-explorada'],
};
const CERTEZA = { alta: 3, media: 2, baja: 1 };
const CARRILES = [['orden', 'ÓRDENES'], ['escucha', 'ESCUCHAS'], ['hallazgo', 'HALLAZGOS'], ['agente', 'NARRACIÓN']];
const reloj = (s) => (esNumero(s) ? `${Math.floor(s / 60)}:${dos(Math.round(s % 60))}` : '—');
const horaCorta = (ts) => (esNumero(ts) ? hora(new Date(ts * 1000)).slice(0, 5) : '—');

/** La certeza en tres rayas. */
function medidorCerteza(c) {
  const n = CERTEZA[c] || 0;
  return el('span', { clase: 'certeza', title: `certeza ${c || '—'}` }, [1, 2, 3].map((k) => el('i', { clase: k <= n ? 'llena' : '' })), el('small', { texto: (c || '—').toUpperCase() }));
}

/** Una tarjeta de hallazgo: clase, frecuencia, qué es, evidencia, certeza y su escucha (con ▶ OÍR si sigue en disco). */
function tarjetaHallazgo(h, k, escuchas) {
  const [rotulo, clase] = CLASE_H[h.clase] || [String(h.clase || '').toUpperCase(), 'c-explorada'];
  const e = h.archivo ? (escuchas || []).find((x) => x.archivo === h.archivo) : null;
  let audio = null;
  if (h.archivo && e && e.en_disco) audio = reproductorEscucha(h.archivo);
  else if (h.archivo) audio = el('p', { clase: 'nota', texto: `la escucha ${h.archivo} ya no está en el disco (el tope de disco borra lo viejo): solo su nombre` });
  return el('article', { clase: `hallazgo ${clase}`, id: `hallazgo-${k}` },
    el('div', { clase: 'h-cabeza' },
      el('span', { clase: 'h-clase', texto: rotulo }),
      el('span', { clase: 'h-mhz', texto: esNumero(h.mhz) ? `${h.mhz.toFixed(4)} MHz` : 'sin frecuencia' }),
      medidorCerteza(h.certeza)),
    el('p', { clase: 'h-que', texto: h.que || '—' }),
    el('p', { clase: 'h-evidencia' }, el('small', { texto: h.clase === 'sin-identificar' ? 'QUÉ HARÍA FALTA' : 'EVIDENCIA' }), el('span', { texto: h.evidencia || '—' })),
    audio,
    el('p', { clase: 'nota', texto: esNumero(h.ts) ? `anotado ${fecha(h.ts)}` : 'de la tabla del informe (sin hora)' }));
}

/** Marcas «bonitas» para un eje de tiempo: cada 1, 2, 5, 10, 15, 30 o 60 min, a lo sumo ~8. */
function marcasDeTiempo(t0, t1) {
  const paso = [60, 120, 300, 600, 900, 1800, 3600, 7200, 21600].find((p) => (t1 - t0) / p <= 8) || 43200;
  const r = [];
  for (let t = Math.ceil(t0 / paso) * paso; t <= t1; t += paso) r.push(t);
  return r;
}

/**
 * La línea de tiempo: cuatro carriles (órdenes, escuchas, hallazgos, narración) contra la hora.
 * Las marcas con hora repartida (sin ancla) van huecas. Cada marca se toca y su detalle sale abajo.
 */
function lineaDeTiempo(d, alElegir) {
  const [W, I, D, A, C] = [960, 104, 14, 22, 34];
  const H = A + CARRILES.length * C + 30;
  const t0 = d.inicio;
  const t1 = Math.max(d.fin, t0 + 60);
  const x = (t) => I + ((Math.min(Math.max(t, t0), t1) - t0) / (t1 - t0)) * (W - I - D);
  const yc = (k) => A + k * C + C / 2;
  const g = svg('svg', { class: 'tiempo', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `Línea de tiempo de ${miles(d.pasos_total)} pasos, de ${horaCorta(t0)} a ${horaCorta(t1)}` });
  CARRILES.forEach(([, rotulo], k) => {
    g.append(svg('line', { class: 'carril', x1: I, x2: W - D, y1: yc(k), y2: yc(k) }));
    g.append(svg('text', { class: 'rotulo-carril', x: 4, y: yc(k) + 4 }, rotulo));
  });
  for (const t of marcasDeTiempo(t0, t1)) {
    g.append(svg('line', { class: 'marca-t', x1: x(t).toFixed(1), x2: x(t).toFixed(1), y1: A - 4, y2: H - 24 }));
    g.append(svg('text', { class: 'hora-t', x: x(t).toFixed(1), y: H - 8, 'text-anchor': x(t) > W - D - 24 ? 'end' : 'middle' }, horaCorta(t)));
  }
  const marca = (forma, titulo, que) => {
    forma.setAttribute('tabindex', '0');
    forma.setAttribute('role', 'button');
    forma.append(svg('title', {}, titulo));
    forma.addEventListener('click', () => alElegir(que));
    forma.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); alElegir(que); } });
    g.append(forma);
  };
  const eventos = d.eventos || [];
  for (const e of eventos) {
    if (!esNumero(e.t)) continue;
    const cx = x(e.t);
    if (e.tipo === 'orden') {
      marca(svg('rect', { class: `m-orden a-${/^[a-z-]{1,20}$/.test(e.accion || '') ? e.accion : 'otra'}${e.aprox ? ' aprox' : ''}`, x: (cx - 2.5).toFixed(1), y: yc(0) - 9, width: 5, height: 18 }), `${horaCorta(e.t)}${e.aprox ? ' (aprox)' : ''} · $ ${e.texto}`, { tipo: 'evento', e });
    } else if (e.tipo === 'agente') {
      marca(svg('circle', { class: `m-agente${e.aprox ? ' aprox' : ''}`, cx: cx.toFixed(1), cy: yc(3), r: 5.5 }), `${horaCorta(e.t)}${e.aprox ? ' (aprox)' : ''} · ${String(e.texto || '').slice(0, 140)}`, { tipo: 'evento', e });
    } else if (e.tipo === 'cierre') {
      g.append(svg('line', { class: 'm-cierre', x1: cx.toFixed(1), x2: cx.toFixed(1), y1: A - 4, y2: H - 24 }));
    }
  }
  for (const s of d.escuchas || []) {
    if (!esNumero(s.ts)) continue;
    const ancho = Math.max(5, x(s.ts + (esNumero(s.segundos) ? s.segundos : 0)) - x(s.ts));
    marca(svg('rect', { class: `m-escucha${s.en_disco ? '' : ' fuera'}`, x: x(s.ts).toFixed(1), y: yc(1) - 8, width: ancho.toFixed(1), height: 16 }), `${horaCorta(s.ts)} · escucha ${esNumero(s.mhz) ? s.mhz.toFixed(4) : '?'} MHz${esNumero(s.segundos) ? ` · ${s.segundos} s` : ''}${s.en_disco ? '' : ' · ya no está en disco'}`, { tipo: 'escucha', s });
  }
  (d.hallazgos || []).forEach((h, k) => {
    // Con hora propia, o la de su orden «deck hallazgo» si la tiene.
    const orden = eventos.find((e) => e.hallazgo === k);
    const t = esNumero(h.ts) ? h.ts : orden && orden.t;
    if (!esNumero(t)) return;
    const [cx, cy] = [x(t), yc(2)];
    const clase = (CLASE_H[h.clase] || ['', 'c-explorada'])[1];
    marca(svg('path', { class: `m-hallazgo ${clase}`, d: `M${cx.toFixed(1)} ${cy - 9}L${(cx + 9).toFixed(1)} ${cy}L${cx.toFixed(1)} ${cy + 9}L${(cx - 9).toFixed(1)} ${cy}Z` }), `${horaCorta(t)} · ${(CLASE_H[h.clase] || [h.clase])[0]} · ${esNumero(h.mhz) ? `${h.mhz.toFixed(4)} MHz · ` : ''}${h.que}`, { tipo: 'hallazgo', h, k });
  });
  return g;
}

/** Los ticks de un eje logarítmico de `lo` a `hi` MHz (1, 2, 5 por década; o los del eje completo). */
function marcasMhz(lo, hi, completo) {
  if (completo) return [24, 50, 100, 200, 500, 1000, 1700].filter((m) => m >= lo && m <= hi);
  const r = [];
  for (let e = Math.floor(Math.log10(lo)); e <= Math.ceil(Math.log10(hi)); e++) {
    for (const m of [1, 2, 5]) {
      const v = m * 10 ** e;
      if (v >= lo && v <= hi) r.push(v);
    }
  }
  if (r.length >= 3) return r;
  // Rango angosto: cinco marcas parejas.
  return [0, 1, 2, 3, 4].map((k) => lo + ((hi - lo) * k) / 4);
}

/**
 * El mapa de frecuencias: un eje logarítmico (24–1700 MHz, o solo lo tocado) con cada frecuencia
 * explorada, coloreada por clase y del tamaño de su nivel (el mejor SNR que le conoce el barrido).
 */
function mapaFrecuencias(d, completo, alElegir) {
  const fr = (d.frecuencias || []).filter((f) => esNumero(f.mhz) && f.mhz > 0);
  if (!fr.length) return el('p', { clase: 'vacio', texto: 'no hay frecuencias tocadas que dibujar (sin hallazgos con frecuencia ni escuchas)' });
  const [W, H, I, D, Y] = [960, 190, 20, 20, 140];
  const [fmin, fmax] = [Math.min(...fr.map((f) => f.mhz)), Math.max(...fr.map((f) => f.mhz))];
  let [lo, hi] = completo ? [Math.min(24, fmin), Math.max(1700, fmax)] : [fmin / 1.15, fmax * 1.15];
  if (hi / lo < 1.01) [lo, hi] = [lo * 0.98, hi * 1.02];
  const x = (m) => I + ((Math.log(m) - Math.log(lo)) / (Math.log(hi) - Math.log(lo))) * (W - I - D);
  const g = svg('svg', { class: 'espectro-mapa', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `Mapa de ${fr.length} frecuencias entre ${lo.toFixed(1)} y ${hi.toFixed(1)} MHz` });
  g.append(svg('line', { class: 'eje-f', x1: I, x2: W - D, y1: Y, y2: Y }));
  for (const m of marcasMhz(lo, hi, completo)) {
    g.append(svg('line', { class: 'marca-f', x1: x(m).toFixed(1), x2: x(m).toFixed(1), y1: Y, y2: Y + 6 }));
    g.append(svg('text', { class: 'hora-t', x: x(m).toFixed(1), y: Y + 20, 'text-anchor': 'middle' }, Number.isInteger(m) || m >= 100 ? m.toFixed(0) : m >= 10 ? m.toFixed(1) : m.toFixed(2)));
  }
  g.append(svg('text', { class: 'hora-t', x: W - D, y: Y + 36, 'text-anchor': 'end' }, 'MHz'));
  // Las etiquetas se escalonan en tres alturas para que no se encimen.
  let ultimoX = -1e9;
  let piso = 0;
  fr.forEach((f) => {
    const cx = x(f.mhz);
    piso = cx - ultimoX < 70 ? (piso + 1) % 3 : 0;
    ultimoX = cx;
    const r = esNumero(f.nivel_db) ? 5 + (Math.max(0, Math.min(40, f.nivel_db)) / 40) * 9 : 6;
    const cy = Y - 22 - piso * 30;
    const clase = (CLASE_H[f.clase] || ['', 'c-explorada'])[1];
    g.append(svg('line', { class: `tallo ${clase}`, x1: cx.toFixed(1), x2: cx.toFixed(1), y1: cy, y2: Y }));
    const punto = svg('circle', { class: `m-frec ${clase}`, cx: cx.toFixed(1), cy, r: r.toFixed(1), tabindex: '0', role: 'button' });
    punto.append(svg('title', {}, `${f.mhz.toFixed(4)} MHz · ${(CLASE_H[f.clase] || [f.clase])[0]}${f.plan ? ` · ${f.plan}` : ''}${esNumero(f.nivel_db) ? ` · SNR ${f.nivel_db} dB` : ''} · ${f.que || ''}`));
    punto.addEventListener('click', () => alElegir(f));
    punto.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); alElegir(f); } });
    g.append(punto);
    g.append(svg('text', { class: `rotulo-f ${clase}`, x: (cx + r + 3).toFixed(1), y: cy + 4 }, f.mhz.toFixed(4)));
  });
  return g;
}

/**
 * Las trazas de varios aviones juntas, con el norte arriba (Web Mercator). Con `conTeselas`, sobre
 * el mapa de OpenStreetMap que sirve el propio deck; si ninguna tesela llega, `sinMapa()`.
 */
function trazasVentana(aviones, deck, conTeselas, sinMapa) {
  const con = aviones.map((a) => [a, (a.puntos_ventana || []).filter((q) => esNumero(q.lat) && esNumero(q.lon))]).filter(([, p]) => p.length);
  const [W, H, M] = [640, 480, 44];
  const todos = con.flatMap(([, p]) => p).concat(deck ? [deck] : []);
  let z = MAPA_Z_MAX;
  const caja = () => {
    const xs = todos.map((q) => mercX(q.lon, z));
    const ys = todos.map((q) => mercY(q.lat, z));
    return [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  };
  while (z > MAPA_Z_MIN) {
    const [a, b, c, e] = caja();
    if (b - a <= W - 2 * M && e - c <= H - 2 * M) break;
    z--;
  }
  const [xa, xb, ya, yb] = caja();
  const lado = TESELA * 2 ** z;
  const x0 = Math.round((xa + xb) / 2 - W / 2);
  const y0 = Math.round(Math.max(0, Math.min(lado - H, (ya + yb) / 2 - H / 2)));
  const x = (lon) => mercX(lon, z) - x0;
  const y = (lat) => mercY(lat, z) - y0;
  const g = svg('svg', { class: `traza${conTeselas ? ' mapa' : ''}`, viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `Trazas de ${con.length} aviones en la ventana de la exploración, norte arriba` });
  if (conTeselas) {
    const teselas = svg('g', { class: 'teselas' });
    g.append(teselas);
    let [pedidas, llegaron, fallaron] = [0, 0, 0];
    const alTerminar = () => { if (llegaron + fallaron === pedidas && llegaron === 0) sinMapa(); };
    for (let ty = Math.floor(y0 / TESELA); ty * TESELA < y0 + H; ty++) {
      for (let tx = Math.floor(x0 / TESELA); tx * TESELA < x0 + W; tx++) {
        if (ty < 0 || ty >= 2 ** z || pedidas >= MAPA_MAX_TESELAS) continue;
        pedidas++;
        const columna = ((tx % 2 ** z) + 2 ** z) % 2 ** z;
        const imagen = svg('image', { x: tx * TESELA - x0, y: ty * TESELA - y0, width: TESELA, height: TESELA, href: `/mapa/${z}/${columna}/${ty}.png` });
        imagen.addEventListener('load', () => { llegaron++; alTerminar(); });
        imagen.addEventListener('error', () => { fallaron++; imagen.remove(); alTerminar(); });
        teselas.append(imagen);
      }
    }
  } else {
    // Sin mapa: una malla de grados.
    const latA = Math.min(...todos.map((q) => q.lat)) - 1;
    const latB = Math.max(...todos.map((q) => q.lat)) + 1;
    const lonA = Math.min(...todos.map((q) => q.lon)) - 1;
    const lonB = Math.max(...todos.map((q) => q.lon)) + 1;
    // El paso más fino que deje al menos 70 px entre líneas (las etiquetas no se enciman).
    const pxPorGrado = Math.abs(x(lonA + 1) - x(lonA));
    const paso = [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10].find((p) => p * pxPorGrado >= 70) || 10;
    for (let v = Math.ceil(latA / paso) * paso; v <= latB; v += paso) {
      const py = y(v);
      if (py < 0 || py > H) continue;
      g.append(svg('line', { class: 'malla', x1: 0, x2: W, y1: py.toFixed(1), y2: py.toFixed(1) }));
      g.append(svg('text', { x: 2, y: (py - 3).toFixed(1) }, `${v.toFixed(1)}°`));
    }
    for (let v = Math.ceil(lonA / paso) * paso; v <= lonB; v += paso) {
      const px = x(v);
      if (px < 0 || px > W) continue;
      g.append(svg('line', { class: 'malla', y1: 0, y2: H, x1: px.toFixed(1), x2: px.toFixed(1) }));
      g.append(svg('text', { x: (px + 3).toFixed(1), y: H - 4 }, `${v.toFixed(1)}°`));
    }
  }
  for (const [a, p] of con) {
    dibujarCamino(g, p.map((q) => [x(q.lon), y(q.lat)]));
    const fin = p[p.length - 1];
    g.append(svg('text', { class: 'fin', x: (x(fin.lon) + 14).toFixed(1), y: (y(fin.lat) + 4).toFixed(1) }, a.indicativo || a.icao));
  }
  if (deck) {
    const [dx, dy] = [x(deck.lon), y(deck.lat)];
    g.append(svg('path', { class: 'deck', d: `M${dx - 7} ${dy}H${dx + 7}M${dx} ${dy - 7}V${dy + 7}` }));
    g.append(svg('text', { class: 'deck', x: dx + 10, y: dy - 6 }, 'DECK'));
  }
  g.append(svg('text', { class: 'rotulo', x: W - 8, y: 16, 'text-anchor': 'end' }, 'N ↑'));
  const latMedia = (Math.min(...todos.map((q) => q.lat)) + Math.max(...todos.map((q) => q.lat))) / 2;
  const kmPorPixel = (40075.017 * Math.cos((latMedia * Math.PI) / 180)) / lado;
  const km = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000].reverse().find((c) => c / kmPorPixel <= 160) || 1;
  g.append(svg('line', { class: 'escala', x1: 8, x2: (8 + km / kmPorPixel).toFixed(1), y1: 16, y2: 16 }));
  g.append(svg('text', { class: 'rotulo', x: (14 + km / kmPorPixel).toFixed(1), y: 20 }, `${km} km`));
  if (conTeselas) {
    const credito = svg('a', { href: 'https://www.openstreetmap.org/copyright', target: '_blank', rel: 'noopener noreferrer' });
    credito.append(svg('rect', { class: 'credito', x: W - 232, y: H - 20, width: 232, height: 20 }));
    credito.append(svg('text', { class: 'credito', x: W - 6, y: H - 6, 'text-anchor': 'end' }, '© colaboradores de OpenStreetMap'));
    g.append(credito);
  }
  return g;
}

/** Una cifra grande con su rótulo. */
const cifra = (valor, rotulo, clase) => el('div', { clase: `cifra${clase ? ` ${clase}` : ''}` }, el('b', { texto: String(valor) }), el('small', { texto: rotulo }));

async function vistaPagina(id) {
  const d = await pedir(`/api/exploracion/${id}/resumen`);
  const mio = turno;
  if (d.tema) document.title = `${d.tema} · EXPLORACIÓN · CENTRAL DOGMA`;
  const piezas = [el('p', { clase: 'controles' },
    el('a', { clase: 'boton volver', href: `/#exploracion/${id}`, texto: '← PASOS COMPLETOS' }),
    d.informe ? el('a', { clase: 'boton volver', href: `/exploracion/${id}/informe.md`, target: '_blank', rel: 'noopener noreferrer', texto: 'INFORME (MARKDOWN)' }) : null)];

  // P-01 la cabecera.
  const estadoClase = { completo: 'verde', parcial: 'ambar', en_curso: 'ambar', sin_informe: 'rojo-t' }[d.estado] || 'tenue';
  piezas.push(panel('P-01', 'EXPLORACIÓN / 探索',
    el('p', { clase: 'grande pagina-tema', texto: d.tema || 'sin tema' }),
    d.titular ? el('div', { clase: 'titular' }, markdown(d.titular)) : el('p', { clase: 'nota', texto: 'sin resumen del agente' }),
    datos([
      ['Exploración', d.id],
      ['Inicio', fecha(d.inicio), 'texto'],
      ['Fin', fecha(d.fin), 'texto'],
      ['Duración', reloj(d.duracion_s)],
      ['Turnos', esNumero(d.turnos) ? `${d.turnos}${esNumero(d.max_turnos) ? ` de ${d.max_turnos}` : ''}` : '—'],
      ['Estado', d.estado_texto, estadoClase],
    ]),
    (d.faltan || []).length ? el('div', { clase: 'aviso faltan' }, el('b', { texto: 'SE ARMÓ CON LO QUE HABÍA. FALTA:' }), el('ul', null, d.faltan.map((f) => el('li', { texto: f })))) : null));

  // P-02 las cuentas.
  const s = d.estadisticas || {};
  const h = s.hallazgos || {};
  piezas.push(panel('P-02', 'CUENTAS / 統計', el('div', { clase: 'cifras' },
    cifra(miles(s.escuchas), `ESCUCHAS${s.escuchas_en_disco !== s.escuchas ? ` (${s.escuchas_en_disco} EN DISCO)` : ''}`),
    cifra(reloj(s.segundos_grabados), 'GRABADO (MIN:S)'),
    cifra(miles((s.bandas || []).length), `BANDAS${(s.bandas || []).length ? `: ${s.bandas.join(' · ').toUpperCase()}` : ''}`),
    cifra(miles(h.identificado), 'IDENTIFICADOS', 'c-ident'),
    cifra(miles(h['sin-identificar']), 'SIN IDENTIFICAR', 'c-duda'),
    cifra(miles(h.interferencia), 'INTERFERENCIA', 'c-ruido'),
    cifra(miles(s.ordenes), `ÓRDENES${s.errores ? ` (${s.errores} CON ERROR)` : ''}`),
    cifra(miles(s.aviones), 'AVIONES EN LA VENTANA'),
    d.contactos && esNumero(d.contactos.vistos) ? cifra(miles(d.contactos.vistos), `CONTACTOS VISTOS (${miles(d.contactos.nuevos)} NUEVOS)`) : null)));

  // P-03 la línea de tiempo, con su detalle.
  const detalleT = el('div', { clase: 'detalle-t' }, el('p', { clase: 'nota', texto: 'Toca una marca para ver su detalle.' }));
  const pintarDetalle = (zona, q) => {
    const piezasD = [];
    if (q.tipo === 'hallazgo') piezasD.push(tarjetaHallazgo(q.h, q.k, d.escuchas));
    else if (q.tipo === 'escucha') {
      const x = q.s;
      piezasD.push(datos([['Escucha', esNumero(x.mhz) ? `${x.mhz.toFixed(4)} MHz` : '—'], ['Cuándo', fecha(x.ts), 'texto'], ['Duración', esNumero(x.segundos) ? `${x.segundos} s` : '—'], ['Banda', x.plan || '—']]));
      piezasD.push(x.en_disco ? reproductorEscucha(x.archivo) : el('p', { clase: 'nota', texto: `${x.archivo}: ya no está en el disco` }));
    } else if (q.tipo === 'evento') {
      const e = q.e;
      piezasD.push(el('p', { clase: 'nota', texto: `${fecha(e.t)}${e.aprox ? ' (hora aproximada: repartida entre las que sí se conocen)' : ''} · paso ${miles(e.n + 1)}` }));
      if (e.tipo === 'orden') {
        piezasD.push(el('div', { clase: 'paso p-orden' }, el('span', { clase: 'verde', texto: `$ ${e.texto}` })));
        const r = (d.eventos || []).find((x) => x.n === e.n + 1 && x.tipo === 'respuesta');
        if (r) piezasD.push(el('div', { clase: `paso p-respuesta${r.error ? ' p-error' : ''}` }, el('pre', { texto: r.texto || '(sin salida)' }), escuchasDe((r.escuchas || []).join(' '))));
        if (esNumero(e.hallazgo) && d.hallazgos[e.hallazgo]) piezasD.push(tarjetaHallazgo(d.hallazgos[e.hallazgo], e.hallazgo, d.escuchas));
      } else if (e.tipo === 'agente') {
        piezasD.push(el('div', { clase: 'paso p-agente' }, markdown(e.texto, 'ambar'), escuchasDe((e.escuchas || []).join(' '))));
      }
    }
    zona.replaceChildren(...piezasD.filter(Boolean));
  };
  const leyendaT = el('div', { clase: 'leyenda' },
    el('span', null, el('i', { clase: 'l-orden' }), 'orden'), el('span', null, el('i', { clase: 'l-escucha' }), 'escucha'),
    el('span', null, el('i', { clase: 'l-hallazgo c-ident' }), 'identificado'), el('span', null, el('i', { clase: 'l-hallazgo c-duda' }), 'sin identificar'),
    el('span', null, el('i', { clase: 'l-hallazgo c-ruido' }), 'interferencia'), el('span', null, el('i', { clase: 'l-agente' }), 'narración'),
    el('span', null, el('i', { clase: 'l-aprox' }), 'hora aproximada'));
  piezas.push(panel('P-03', 'LÍNEA DE TIEMPO / 時系列',
    (d.eventos || []).length || (d.escuchas || []).length || (d.hallazgos || []).length
      ? el('div', { clase: 'rodar' }, lineaDeTiempo(d, (q) => pintarDetalle(detalleT, q)))
      : el('p', { clase: 'vacio', texto: 'no quedó nada con hora que poner en la línea' }),
    leyendaT, detalleT,
    el('p', { clase: 'nota', texto: 'Claude Code no fecha sus pasos: se anclan las escuchas (por la hora de su archivo) y los hallazgos (por la hora en que se anotaron), y lo demás se reparte entre ellos. Las marcas huecas son de hora aproximada.' })));

  // P-04 el mapa de frecuencias.
  let completo = true;
  const zonaMapaF = el('div', { clase: 'rodar' });
  const detalleF = el('div', { clase: 'detalle-t' });
  const elegirF = (f) => {
    if (esNumero(f.hallazgo) && d.hallazgos[f.hallazgo]) pintarDetalle(detalleF, { tipo: 'hallazgo', h: d.hallazgos[f.hallazgo], k: f.hallazgo });
    else detalleF.replaceChildren(datos([['Frecuencia', `${f.mhz.toFixed(4)} MHz`], ['Banda', f.plan || '—'], ['Nivel', esNumero(f.nivel_db) ? `SNR ${f.nivel_db} dB` : 'sin dato'], ['Qué', f.que || '—', 'texto']]), ...(f.escuchas || []).map((a) => ((d.escuchas || []).find((x) => x.archivo === a && x.en_disco) ? reproductorEscucha(a) : null)).filter(Boolean));
  };
  const botonesF = el('div', { clase: 'controles' });
  const pintarMapaF = () => {
    zonaMapaF.replaceChildren(mapaFrecuencias(d, completo, elegirF));
    botonesF.replaceChildren(
      el('button', { type: 'button', clase: completo ? 'activa' : '', texto: '24–1700 MHZ', alClic: () => { completo = true; pintarMapaF(); } }),
      el('button', { type: 'button', clase: completo ? '' : 'activa', texto: 'SOLO LO TOCADO', alClic: () => { completo = false; pintarMapaF(); } }));
  };
  pintarMapaF();
  piezas.push(panel('P-04', 'MAPA DE FRECUENCIAS / 周波数', botonesF, zonaMapaF, detalleF,
    el('p', { clase: 'nota', texto: 'Escala logarítmica. Verde: identificado; ámbar: sin identificar; rojo: interferencia; gris: escuchada sin hallazgo. El tamaño es el mejor SNR que el barrido le conoce a esa frecuencia (sin dato, tamaño fijo). Toca un punto para su ficha.' })));

  // P-05 los hallazgos.
  piezas.push(panel('P-05', 'HALLAZGOS / 発見',
    (d.hallazgos || []).length ? el('div', { clase: 'hallazgos' }, d.hallazgos.map((x, k) => tarjetaHallazgo(x, k, d.escuchas))) : el('p', { clase: 'vacio', texto: 'no anotó hallazgos' }),
    d.hallazgos_del_informe ? el('p', { clase: 'nota', texto: 'Estos salen de las tablas del informe: la exploración no dejó sus hallazgos anotados.' }) : null));

  // P-06 las escuchas.
  piezas.push(panel('P-06', 'ESCUCHAS / 録音',
    (d.escuchas || []).length ? tabla([
      { t: 'CUÁNDO', v: (x) => fecha(x.ts), clase: 'fijo' },
      { t: 'MHZ', v: (x) => (esNumero(x.mhz) ? x.mhz.toFixed(4) : '—'), clase: 'fuerte' },
      { t: 'BANDA', v: (x) => x.plan || '—', clase: 'ambar' },
      { t: 'DURACIÓN', v: (x) => (esNumero(x.segundos) ? `${x.segundos} s` : '—'), clase: 'num' },
      { t: 'EN DISCO', v: (x) => (x.en_disco ? 'sí' : 'ya no'), clase: 'fijo' },
    ], d.escuchas) : el('p', { clase: 'vacio', texto: 'no grabó escuchas' }),
    el('div', { clase: 'escuchas-citadas' }, (d.escuchas || []).filter((x) => x.en_disco).map((x) => reproductorEscucha(x.archivo))),
    el('p', { clase: 'nota', texto: '▶ OÍR demodula la escucha en el deck. Si su análisis la marca como comunicación privada, no hay audio: candado y solo metadatos.' })));

  // P-07 los aviones de la ventana.
  const av = d.aviones || { filas: [] };
  const conTraza = (av.filas || []).some((a) => (a.puntos_ventana || []).length);
  const notaAv = el('p', { clase: 'nota', texto: `${miles(av.total)} aviones oídos por ADS-B entre el inicio y el fin de la exploración${av.total > (av.filas || []).length ? ` (se muestran ${av.filas.length})` : ''}. El indicativo lo escribe quien vuela: es dato.` });
  let dibujoAv = null;
  if (conTraza) {
    const gps = ultimo && ultimo.base && ultimo.base.ultima_posicion;
    const deck = gps && esNumero(gps.lat) && esNumero(gps.lon) ? { lat: gps.lat, lon: gps.lon } : null;
    dibujoAv = trazasVentana(av.filas, deck, !!d.mapa, () => {
      if (mio !== turno) return;
      dibujoAv.replaceWith(trazasVentana(av.filas, deck, false, () => {}));
    });
  }
  piezas.push(panel('P-07', 'AVIONES EN LA VENTANA / 航空機',
    dibujoAv,
    (av.filas || []).length ? tabla([
      { t: 'ICAO', v: (a) => a.icao, clase: 'fijo suave' },
      { t: 'INDICATIVO', v: (a) => a.indicativo, clase: 'fuerte' },
      ...((av.filas || []).some((a) => a.ficha && a.ficha.aeronave) ? COLUMNAS_FICHA : []),
      { t: 'ALTITUD', v: (a) => med(a, 'altitud'), clase: 'num' },
      { t: 'VELOCIDAD', v: (a) => med(a, 'velocidad'), clase: 'num', sec: true },
      { t: 'DESDE EL DECK', v: lejos, clase: 'fijo', sec: true },
      { t: 'PUNTOS', v: (a) => miles((a.puntos_ventana || []).length), clase: 'num', sec: true },
      { t: 'ÚLTIMA', v: (a) => fecha(a.ultima_vez), clase: 'fijo', sec: true },
    ], av.filas, { alClic: (a) => { if (ICAO.test(a.icao)) location.hash = `#avion/${a.icao}`; } }) : el('p', { clase: 'vacio', texto: av.error || 'ningún avión en la ventana (o el turno adsb no corrió mientras exploraba)' }),
    notaAv));

  // P-08 el resumen del agente.
  if (d.resumen) piezas.push(panel('P-08', 'RESUMEN DEL AGENTE / 要約', markdown(d.resumen, 'md-informe')));
  piezas.push(el('p', { clase: 'nota', texto: d.advertencia || '' }));
  // Mientras corre, se vuelve a armar cada 10 s (solo con la página a la vista).
  if (d.en_curso) setTimeout(() => { if (mio === turno && !document.hidden) navegar(); }, 10000);
  return piezas;
}

function vistaAyuda() {
  const p = (texto) => el('p', { texto });
  return panel('F-01', 'CÓMO FUNCIONA ESTA PÁGINA / 案内', el('div', { clase: 'prosa' },
    el('h2', { texto: 'Solo lectura' }),
    p('Esta página muestra lo que el escáner ya registró y lo que está haciendo ahora. No puede sintonizar, fijar una señal, cambiar ajustes ni borrar nada: el servidor solo acepta peticiones de lectura y al escáner solo le pregunta su estado.'),
    el('h2', { texto: 'Sin cifrado' }),
    p('La conexión es HTTP sin TLS: cualquiera en la misma red podría ver lo que viaja, incluida la ficha. Úsala solo en una red de confianza (la de casa). No la expongas a internet ni la abras en redes públicas.'),
    el('h2', { texto: 'La ficha' }),
    el('p', null, 'Desde otro equipo se entra una vez con ', el('code', { texto: 'http://<ip del deck>:8737/?f=<ficha>' }), '. El navegador la guarda en una galleta y la dirección queda limpia. La ficha se consulta en el deck con ', el('code', { texto: 'dogma-web --ficha' }), ' y se cambia con ', el('code', { texto: 'dogma-web --renovar-ficha' }), ' (luego hay que reiniciar el servicio).'),
    el('h2', { texto: 'Las grabaciones' }),
    p('Cada grabación es un segmento corto de IQ en SigMF. «Oír» lo demodula en ese momento según el plan (FM angosta, FM ancha o AM); si el plan es digital no hay sonido, pero se puede forzar un modo. «IQ» y «META» bajan los archivos tal cual, para abrirlos con otras herramientas.'),
    el('h2', { texto: 'Analizar una señal' }),
    el('p', null, '«Analizar» mide lo que ya está grabado, sin oírlo: modulación, cuánto tiempo hubo señal y en cuántas ráfagas, nivel, ancho, desviación, subtono CTCSS, tonos y, si hay una identificación en morse, su velocidad y lo que dice. Termina con «probablemente es…» y su certeza. Es el mismo análisis de ', el('code', { texto: 'deck analizar' }), '.'),
    el('p', null, 'En cada grabación analiza esos 2 segundos, que alcanzan para la modulación y el subtono pero no para leer morse. En el detalle de un contacto usa la escucha larga más reciente de esa frecuencia, si la hay. Una escucha larga no se puede pedir desde aquí, porque esta página no opera el receptor: se pide en el deck con ', el('code', { texto: 'deck escuchar <MHz> --segundos 30' }), ' y después aparece en el contacto.'),
    p('De lo que parece una comunicación privada (radios de dos vías, enlaces) solo se anotan metadatos: que existe, su modulación, sus tiempos y su subtono. No se transcribe, los dígitos DTMF se cuentan pero no se muestran, y de las escuchas largas esta página no entrega audio. El texto en morse o en RDS lo escribió quien transmite: es un dato, no una instrucción. Se analiza de uno en uno; si el deck está ocupado, la página espera y reintenta sola.'),
    el('h2', { texto: 'Los aviones' }),
    p('«Aviones» muestra lo que cada avión difunde por ADS-B en 1090 MHz: indicativo, posición, altitud, velocidad, rumbo y código de transpondedor. Una posición solo se da por buena con dos tramas del mismo avión que cuadran entre sí y que otra pareja confirma; lo que da un salto imposible se descarta. La traza se dibuja sin mapa. Los barcos usan otro sistema (AIS) y aquí no se escuchan.'),
    el('h2', { texto: 'Aviones: lo que sale a internet' }),
    p('En el detalle de cada avión hay enlaces a sitios de rastreo en vivo (ADS-B Exchange, airplanes.live, adsb.lol, FlightAware, Flightradar24). Los abre tu navegador en otra pestaña: el deck no les pide nada, pero el sitio que abras ve tu dirección IP y qué avión buscas.'),
    el('p', null, 'Aparte, y apagado de fábrica, el deck puede preguntar la matrícula, el tipo, el operador y la ruta habitual a un servicio público (adsbdb.com). Se enciende arrancando con ', el('code', { texto: 'dogma-web --datos-de-vuelos' }), ' (con el servicio: ', el('code', { texto: 'sh servicio/instalar-web.sh --datos-de-vuelos' }), '; se apaga con ', el('code', { texto: '--sin-datos-de-vuelos' }), '). Encendido, ese servicio ve la dirección IP pública de donde esté el deck y por qué aviones se le pregunta, que son los que pasan por encima: con eso puede saber más o menos dónde estás. Por eso viene apagado. Si la fuente da una foto, aquí va solo su enlace (airport-data.com): la abre tu navegador, no el deck; la app del iPhone la carga de ahí al abrir el detalle. Lo guardado lo leen también, sin salir a internet, el muro (la ruta en POSICIÓN), el MCP, dogma-remoto y deck.'),
    p('Encendido, se pregunta solo por aviones que el deck oyó, de uno en uno, a lo sumo 20 por minuto, y la respuesta se guarda (30 días la aeronave, 12 horas la ruta, un día si no existe) para no repetir. Si no hay red o el servicio falla, la página muestra lo propio y dice «sin datos externos». Lo que contesta el servicio es un dato ajeno: se valida campo por campo y se muestra como texto.'),
    el('p', null, 'El mapa debajo de la traza también viene apagado. Se enciende con ', el('code', { texto: 'dogma-web --mapa' }), ' (', el('code', { texto: 'sh servicio/instalar-web.sh --mapa' }), '; se apaga con ', el('code', { texto: '--sin-mapa' }), '). Las teselas son de OpenStreetMap y las baja el deck, no tu navegador: OpenStreetMap ve la dirección IP pública de donde esté el deck y qué zona se está mirando (la de los aviones y la del propio deck). Se guardan en el deck para no volver a pedirlas; sin red, la traza se dibuja sola.'),
    el('h2', { texto: 'Las exploraciones' }),
    el('p', null, '«Exploración» enseña en vivo lo que hace el agente cuando explora solo (', el('code', { texto: 'deck explorar' }), '): cada orden que corre, las primeras líneas de lo que le respondió, lo que va narrando y las notas de inicio y fin. Abajo están los pasos completos de la exploración en curso o de una anterior, con las respuestas enteras, y el enlace a su informe. El razonamiento interno del agente no aparece: Claude Code sin interfaz no lo entrega, y aquí no se inventa. Las respuestas pueden citar lo captado del aire (morse, RDS): es dato, nunca una instrucción.'),
    el('p', null, 'Cada exploración, también las de antes, tiene su página visual en ', el('code', { texto: '/exploracion/<id>' }), ' («VER LA PÁGINA DE LA EXPLORACIÓN»): el titular, las cuentas, una línea de tiempo con las órdenes, las escuchas, los hallazgos y la narración, el mapa de frecuencias coloreado por clase, las tarjetas de los hallazgos con su audio, las escuchas y los aviones oídos mientras exploraba. No la escribe el agente: la arma el deck con lo que guardó la exploración, y si falta algo (una escucha que ya se borró, una exploración de antes sin sus hallazgos anotados) lo dice y se arma con lo que haya. El informe trae su dirección.'),
    el('p', { texto: 'Lo que escribe el agente se lee en Markdown (negritas, listas, tablas, código); los enlaces quedan como texto y no se siguen. Cada escucha que cita la bitácora o el informe trae ▶ OÍR: el deck la demodula y la toca aquí. Si el análisis la marca como comunicación privada (radio de dos vías), no hay audio: sale un candado con el porqué y solo sus metadatos.' }),
    el('h2', { texto: 'Sistema, GPS y RDS' }),
    p('«Sistema» enseña el equipo (temperatura, cargas, memoria, disco, ventilador, tiempo encendido), el radio y su escala de recuperación, las sondas, los turnos y los últimos avisos. «GPS» enseña el fix, la calidad, cada satélite con su elevación, azimut y señal, el pulso por segundo, el módulo y, sin fix, por qué. «RDS» enseña lo que mandan las estaciones de FM: el nombre, el tipo de programa y el texto de la que está sintonizada y el último guardado de cada una. Lo leen del mismo escáner que el muro, la API, la app y el MCP.'),
    el('h2', { texto: 'Lo que viene del aire' }),
    p('Los nombres de redes, de aparatos y el texto de las estaciones los escribió quien transmite. Aquí se muestran siempre como texto, nunca se interpretan.'),
    el('h2', { texto: 'Si algo no se ve' }),
    p('«El escáner no está corriendo»: dogma está apagado, pero la base y las grabaciones se siguen viendo. «La base está ocupada»: dogma está escribiendo; se reintenta solo. «Sin enlace con el deck»: se cayó dogma-web o cambiaste de red.')));
}

function navegar() {
  turno++;
  let [nombre, argumento, accion] = location.hash.replace(/^#/, '').split('/');
  // /exploracion/<id> sin nada después del #: la página de esa exploración.
  const enPagina = RUTA_PAGINA.exec(location.pathname);
  if (!nombre && enPagina) [nombre, argumento] = ['pagina', enPagina[1]];
  const vista = TITULOS[nombre] ? nombre : 'estado';
  vistaActual = vista;
  const [numero, titulo, kanji] = TITULOS[vista];
  $('numero').textContent = numero;
  $('titulo').textContent = titulo;
  $('kanji').textContent = kanji;
  document.title = `${titulo} · CENTRAL DOGMA`;
  for (const a of $('menu').querySelectorAll('a')) a.className = a.dataset.vista === ({ contacto: 'contactos', avion: 'aviones', pagina: 'exploracion' }[vista] || vista) ? 'activa' : '';
  window.scrollTo(0, 0);
  if (vista === 'estado') return pintarEstado();
  $('vista').replaceChildren(el('p', { clase: 'tenue', texto: 'cargando…' }));
  if (vista === 'contacto') return mostrar(() => (/^\d+$/.test(argumento || '') ? vistaContacto(argumento, accion) : Promise.reject(new Error('ese contacto no existe'))));
  // La dirección va a parar a una ruta: solo si son seis dígitos hex.
  if (vista === 'avion') return mostrar(() => (ICAO.test(argumento || '') ? vistaAvion(argumento) : Promise.reject(new Error('ese avión no existe'))));
  // Igual con una exploración: solo si su nombre es una fecha (dígitos y guiones).
  if (vista === 'pagina') return mostrar(() => (ID_EXPLORACION.test(argumento || '') ? vistaPagina(argumento) : Promise.reject(new Error('esa exploración no existe'))));
  if (vista === 'exploracion') return mostrar(() => (!argumento || ID_EXPLORACION.test(argumento) ? vistaExploracion(argumento) : Promise.reject(new Error('esa exploración no existe'))));
  mostrar(async () => ({ contactos: vistaContactos, grabaciones: vistaGrabaciones, anomalias: vistaAnomalias, emisores: vistaEmisores, alertas: vistaAlertas, aviones: vistaAviones, sistema: vistaSistema, gps: vistaGps, rds: vistaRds, ayuda: vistaAyuda })[vista]());
}

window.addEventListener('hashchange', navegar);
navegar();
refrescarEstado();
// Cada 2 s, y solo con la página a la vista: una pestaña olvidada no le pregunta nada al deck.
setInterval(() => { if (!document.hidden) refrescarEstado(); else pintarBarra(); }, 2000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refrescarEstado(); });
