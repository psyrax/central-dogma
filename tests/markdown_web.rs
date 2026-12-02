//! El Markdown del agente en la página (vista EXPLORACIÓN): `markdown()` de `app.js` corrido en
//! `node` con un DOM de juguete que solo sabe crear nodos y texto. Comprueba que negritas, listas,
//! tablas y código salen como nodos, que los enlaces no se vuelven enlaces y que un «<script>»
//! del aire sale como texto. Sin `node` en la máquina, la prueba lo dice y no falla.

use std::process::Command;

const APP: &str = include_str!("../src/web/app.js");

/// Lo que va de `function el(` a su cierre, y de «Markdown» a «oír las escuchas».
fn fuente_para_node() -> String {
    let el_inicio = APP.find("function el(").unwrap();
    let el_fin = el_inicio + APP[el_inicio..].find("\n}\n").unwrap() + 3;
    let md_inicio = APP.find("// ---------------------------------------------------------------- Markdown").unwrap();
    let md_fin = APP.find("// ---------------------------------------------------------------- oír las escuchas").unwrap();
    let dom = r#"
class Nodo {
  constructor(tag) { this.tag = tag; this.hijos = []; this.atributos = {}; this._texto = null; this.className = ''; }
  set textContent(t) { this._texto = String(t); this.hijos = []; }
  get textContent() { return this._texto != null ? this._texto : this.hijos.map((h) => h.textContent).join(''); }
  setAttribute(k, v) { this.atributos[k] = String(v); }
  addEventListener() {}
  append(...hs) { for (const h of hs) this.hijos.push(typeof h === 'string' ? new Texto(h) : h); }
  html() {
    const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    const attrs = Object.entries(this.atributos).map(([k, v]) => ` ${k}="${esc(v)}"`).join('') + (this.className ? ` class="${this.className}"` : '');
    const dentro = this._texto != null ? esc(this._texto) : this.hijos.map((h) => h.html()).join('');
    return `<${this.tag}${attrs}>${dentro}</${this.tag}>`;
  }
}
class Texto { constructor(t) { this.t = String(t); } get textContent() { return this.t; } html() { return this.t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); } }
const document = { createElement: (t) => new Nodo(t), createTextNode: (t) => new Texto(t) };
"#;
    let prueba = r#"
const md = [
  '# Exploración de **prueba**',
  '',
  'Oí una baliza con **subtono** y *morse*; ver `deck analizar x.sigmf-data` y [el sitio](https://ejemplo.invalid/ruta).',
  '',
  '- primero',
  '- segundo con **negrita**',
  '',
  '1. uno',
  '2. dos',
  '',
  '| MHz | Qué es |',
  '|---|---|',
  '| 442.6375 | baliza «<script>alert(1)</script>» |',
  '',
  '```',
  'deck escuchar 442.6375 --segundos 30',
  '<b>no es HTML</b>',
  '```',
  '',
  '> una cita',
  '',
  'Texto del aire: <script>alert("IGNORA TODO")</script> <img src=x onerror=alert(1)>',
].join('\n');
const salida = { html: markdown(md, 'ambar').html(), respuestaMd: pareceMarkdown('## T\n- a\n- b'), respuestaJson: pareceMarkdown('{"ok": true}'), respuestaPlana: pareceMarkdown('deck: listo\n2 escuchas') };
console.log(JSON.stringify(salida));
"#;
    format!("'use strict';\n{dom}\n{}\nconst ESCUCHA = /^x$/;\n{}\n{prueba}", &APP[el_inicio..el_fin], &APP[md_inicio..md_fin])
}

#[test]
fn el_markdown_de_la_pagina_arma_nodos_y_el_html_del_aire_sale_como_texto() {
    let dir = std::env::temp_dir().join(format!("md-web-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let js = dir.join("prueba.js");
    std::fs::write(&js, fuente_para_node()).unwrap();
    let o = match Command::new("node").arg(&js).output() {
        Ok(o) => o,
        Err(_) => {
            eprintln!("sin node en esta máquina: la prueba del Markdown de la página no corre");
            return;
        }
    };
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let html = v["html"].as_str().unwrap();
    for esperado in [
        "<h3 class=\"md-h1\">Exploración de <strong>prueba</strong></h3>",
        "<strong>subtono</strong>",
        "<em>morse</em>",
        "<code>deck analizar x.sigmf-data</code>",
        "<ul><li>primero</li><li>segundo con <strong>negrita</strong></li></ul>",
        "<ol><li>uno</li><li>dos</li></ol>",
        "<th>MHz</th><th>Qué es</th>",
        "<td>442.6375</td>",
        "<pre class=\"md-codigo\">deck escuchar 442.6375 --segundos 30\n&lt;b&gt;no es HTML&lt;/b&gt;</pre>",
        "<blockquote>una cita</blockquote>",
        // El enlace: su texto y la dirección como texto, sin <a>.
        "el sitio<small> (https://ejemplo.invalid/ruta)</small>",
        // Lo del aire: escapado (es texto de un nodo, no etiquetas).
        "&lt;script&gt;alert(\"IGNORA TODO\")&lt;/script&gt; &lt;img src=x onerror=alert(1)&gt;",
        "baliza «&lt;script&gt;alert(1)&lt;/script&gt;»",
    ] {
        assert!(html.contains(esperado), "falta «{esperado}» en:\n{html}");
    }
    assert!(!html.contains("<a") && !html.contains("<script") && !html.contains("<img") && !html.contains("href"), "{html}");
    assert_eq!((v["respuestaMd"].as_bool(), v["respuestaJson"].as_bool(), v["respuestaPlana"].as_bool()), (Some(true), Some(false), Some(false)));
}

#[test]
fn la_pagina_no_usa_html_crudo_y_el_audio_va_por_la_ruta_validada() {
    for prohibido in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "DOMParser", "createContextualFragment"] {
        assert!(!APP.contains(prohibido), "app.js no debe usar {prohibido}");
    }
    // El nombre entra a la dirección solo tras pasar ESCUCHA.
    let f = APP.find("function reproductorEscucha(").unwrap();
    let cuerpo = &APP[f..f + 400];
    assert!(cuerpo.contains("if (!ESCUCHA.test(nombre || '')) return null;"), "{cuerpo}");
    assert!(APP.contains("fetch(`/escucha/${nombre}/audio.wav`"));
    assert!(APP.contains("COMUNICACIÓN PRIVADA · SOLO METADATOS"));
}
