'use strict';
// dogma-web: la página. Solo lee de /api y pinta.
//
// REGLA DE ESTE ARCHIVO: mucho de lo que llega (nombres de redes y aparatos, texto RDS,
// descripciones, detalles de anomalías) se captó del aire y lo escribió un desconocido. Nunca se
// mete como HTML: todo el DOM se arma con createElement y textContent (la función `el`). Aquí no
// se usa ninguna de las vías que interpretan una cadena como HTML (hay una prueba que lo vigila),
// y ningún dato del servidor va a parar a un href o a un atributo que se ejecute.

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
  if (!r.ok) throw new Error((cuerpo && cuerpo.error) || `el servidor contestó ${r.status}`);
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
  return el('dl', { clase: 'datos' }, pares.filter(Boolean).map(([rotulo, valor, clase]) => el('div', null, el('dt', { texto: rotulo }), el('dd', { clase, texto: valor == null || valor === '' ? '—' : String(valor) }))));
}

/**
 * Tabla. `columnas`: [{ t: título, v: fila → texto, clase, sec (se oculta en teléfono), orden }].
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
      return el('td', { clase: [c.clase || '', c.sec ? 'sec' : ''].filter(Boolean).join(' '), texto: v == null || v === '' ? '—' : String(v) });
    }));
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
      el('a', { clase: 'boton', href: `/grabacion/${id}/datos`, download: true, texto: 'IQ' }),
      el('a', { clase: 'boton', href: `/grabacion/${id}/meta`, download: true, texto: 'META' })),
    hueco,
    mensaje);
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
        ['GPS', s.gps ? `${s.gps.lat.toFixed(5)}, ${s.gps.lon.toFixed(5)}` : 'sin fix', s.gps ? 'texto' : 'tenue'],
      ]),
      el('p', { clase: 'nota', texto: `Receptor: ${s.fuente || '—'} · fase: ${s.fase || '—'}` }));
    if (s.senal_fija) {
      escaner.append(el('p', { clase: 'nota ambar', texto: `Señal fija: ${s.senal_fija.nombre} en ${s.senal_fija.mhz} MHz · ${s.senal_fija.presente ? 'presente' : 'callada'} · ${db(s.senal_fija.sobre_piso_db)} dB sobre el piso` }));
    }
    if (s.aviso_agente) escaner.append(el('p', { clase: 'nota', texto: `Aviso del agente: ${s.aviso_agente}` }));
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

  if (b) {
    const emisores = Object.entries(b.emisores || {});
    piezas.push(el('div', { clase: 'rejilla' },
      panel('A-03', 'BASE / 記録', datos([
        ['Contactos', miles(b.contactos)],
        ['Avistamientos', miles(b.avistamientos)],
        ['Grabaciones', `${miles(b.grabaciones)} · ${peso(b.grabaciones_bytes)}`],
        ['Anomalías', miles(b.anomalias), b.anomalias > 0 ? 'ambar' : ''],
        ['Última actividad', hace(b.ultima_actividad)],
      ])),
      panel('A-04', 'EMISORES EN LA BASE / 発信', emisores.length ? datos(emisores.map(([protocolo, n]) => [protocolo, miles(n)])) : el('p', { clase: 'vacio', texto: 'ningún decodificador ha registrado emisores' })),
      panel('A-05', 'VUELTAS POR PLAN / 周回', (b.barridos || []).length ? datos(b.barridos.map((p) => [p.plan, miles(p.vueltas)])) : el('p', { clase: 'vacio', texto: 'todavía no se barre ningún plan' }))));
  }
  raiz.replaceChildren(...piezas);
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
  ayuda: ['06', 'AYUDA', '案内'],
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
    const visibles = !aguja ? lista.filas : lista.filas.filter((c) => [mhz(c.frecuencia_hz), c.clase, c.nombre, c.plan, c.huella].some((v) => String(v || '').toLowerCase().includes(aguja)));
    cuenta.textContent = `${visibles.length} a la vista · ${miles(lista.total)} en total`;
    cuerpo.replaceChildren(
      tabla([
        { t: 'FRECUENCIA MHz', v: (c) => mhz(c.frecuencia_hz), clase: 'fuerte', orden: 'frecuencia' },
        { t: 'ANCHO kHz', v: (c) => khz(c.ancho_medido_hz || c.ancho_hz), clase: 'num', sec: true, orden: 'ancho' },
        { t: 'NOMBRE O CLASE', v: (c) => c.nombre || c.huella || c.clase, clase: 'ambar' },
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

async function vistaContacto(id) {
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
  piezas.push(panel('B-04', 'SNR CONTRA TIEMPO / 履歴', graficaSnr(d.avistamientos),
    el('p', { clase: 'nota', texto: `${miles(d.avistamientos_total)} avistamientos${d.avistamientos_total > d.avistamientos.length ? `; se dibujan los ${d.avistamientos.length} más recientes` : ''}.` })));
  piezas.push(panel('B-05', 'GRABACIONES / 録音', d.grabaciones.length ? d.grabaciones.map((g) => grabacion(g, false)) : el('p', { clase: 'vacio', texto: 'este contacto no tiene grabaciones' })));
  piezas.push(panel('B-06', 'ANOMALÍAS / 異常', tabla([
    { t: 'CUÁNDO', v: (a) => fecha(a.ts), clase: 'fijo' },
    { t: 'TIPO', v: (a) => a.tipo, clase: 'ambar fijo' },
    { t: 'DETALLE', v: (a) => a.detalle },
  ], d.anomalias, { vacio: 'sin anomalías en esta frecuencia' })));
  if (d.escuchas.length) {
    piezas.push(panel('B-07', 'ESTANCIAS DE «SEGUIR» / 追跡', tabla([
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
    el('h2', { texto: 'Lo que viene del aire' }),
    p('Los nombres de redes, de aparatos y el texto de las estaciones los escribió quien transmite. Aquí se muestran siempre como texto, nunca se interpretan.'),
    el('h2', { texto: 'Si algo no se ve' }),
    p('«El escáner no está corriendo»: dogma está apagado, pero la base y las grabaciones se siguen viendo. «La base está ocupada»: dogma está escribiendo; se reintenta solo. «Sin enlace con el deck»: se cayó dogma-web o cambiaste de red.')));
}

function navegar() {
  turno++;
  const [nombre, argumento] = location.hash.replace(/^#/, '').split('/');
  const vista = TITULOS[nombre] ? nombre : 'estado';
  vistaActual = vista;
  const [numero, titulo, kanji] = TITULOS[vista];
  $('numero').textContent = numero;
  $('titulo').textContent = titulo;
  $('kanji').textContent = kanji;
  document.title = `${titulo} · CENTRAL DOGMA`;
  for (const a of $('menu').querySelectorAll('a')) a.className = a.dataset.vista === (vista === 'contacto' ? 'contactos' : vista) ? 'activa' : '';
  window.scrollTo(0, 0);
  if (vista === 'estado') return pintarEstado();
  $('vista').replaceChildren(el('p', { clase: 'tenue', texto: 'cargando…' }));
  if (vista === 'contacto') return mostrar(() => (/^\d+$/.test(argumento || '') ? vistaContacto(argumento) : Promise.reject(new Error('ese contacto no existe'))));
  mostrar(async () => ({ contactos: vistaContactos, grabaciones: vistaGrabaciones, anomalias: vistaAnomalias, emisores: vistaEmisores, ayuda: vistaAyuda })[vista]());
}

window.addEventListener('hashchange', navegar);
navegar();
refrescarEstado();
// Cada 2 s, y solo con la página a la vista: una pestaña olvidada no le pregunta nada al deck.
setInterval(() => { if (!document.hidden) refrescarEstado(); else pintarBarra(); }, 2000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refrescarEstado(); });
