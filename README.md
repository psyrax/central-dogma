# central-dogma

Escáner automático de radio para un cyberdeck: una Raspberry Pi 500+ con un receptor RTL-SDR que barre bandas,
anota lo que encuentra y lo muestra en un «muro» de pantalla completa. **Solo recibe: nada transmite.**

![Muro: espectro](docs/capturas/muro-espectro.png)

Todas las capturas de este documento están hechas con **datos inventados** (`--sintetico` y `--ejemplo`); los
nombres de estaciones de FM vienen del catálogo, que es información pública.

## Qué hace

- **Barre planes de banda** (FM, aérea, 2 m, 70 cm, FRS, ISM 433 y 915, VHF marino, ADS-B) con un RTL2832U, detecta
  lo que rebasa el piso de ruido, lo clasifica por su huella (FM ancha o angosta, AM, portadora, ráfaga digital) y
  lo registra en SQLite con cuántas veces y cuándo se vio.
- **Graba 2 s de IQ** (SigMF) de cada señal nueva y avisa de **anomalías**: señal nueva en un canal que llevaba
  vacío, cambios de potencia, ausencias, subidas del piso.
- **Cede el receptor por turnos** a decodificadores (`rtl_433`, `dump1090` o `rtl_adsb`, `rtl_fm | multimon-ng`) y
  lo retoma.
- **Guarda lo que difunden los aviones** por ADS-B (1090 MHz): indicativo, posición, altitud, velocidad, rumbo,
  código de transpondedor y el país de su dirección ICAO. `dogma --adsb` se queda solo en eso.
- **Se queda en una señal** («señal fija») con audio, desde un menú de señales conocidas, o sola cuando un contacto
  aparece («seguir»).
- **Sondas pasivas** opcionales junto al SDR: GPS (NMEA), anuncios Bluetooth LE y balizas wifi. Solo metadatos.
- **Tabla de canales de TV** (piloto ATSC) y **RDS** de las estaciones de FM.
- **Se recupera sola** cuando el receptor se cuelga: reabre, reinicia el dispositivo USB sin `sudo` y, si el
  aparato ya no está en el bus, lo dice y lo retoma al reconectarlo. Cada caída queda registrada.
- **Página web de solo lectura** (`dogma-web`) para ver el estado, los contactos y oír las grabaciones desde otro
  equipo de la red.

## El muro

Siete pantallas que rotan (ESPECTRO, CONTACTOS, BANDAS, POSICIÓN, REDES, SISTEMA, ALERTAS) más el menú de señales,
la señal fija y los ajustes.

| | |
|---|---|
| ![Contactos](docs/capturas/muro-contactos.png) | ![Bandas](docs/capturas/muro-bandas.png) |
| ![Redes](docs/capturas/muro-redes.png) | ![Menú de señales](docs/capturas/muro-menu.png) |

Se acomoda a la pantalla que tenga: 16:9, 4:3, vertical, una barra ancha o una pantalla chica.

| Barra de 1920×720 | 800×480 |
|---|---|
| ![Barra ancha](docs/capturas/muro-espectro-barra-1920x720.png) | ![Pantalla chica](docs/capturas/muro-contactos-800x480.png) |

Teclas: `M` menú de señales · `C` ajustes · `B` volver a barrer · `A` audio · `T` terminal del agente ·
`E` exploración · `Q` salir.

POSICIÓN sirve también cuando el GPS no tiene fix: enseña si el receptor manda tramas, qué satélites oye (cielo y
tabla con su señal), el tipo de fix, la hora del GPS (y si cree que es 1980), el módulo y sus últimas tramas tal
cual, para saber si falta cielo, antena o solo tiempo.

Con el agente abierto, el panel TAREA lleva a **Dixie**, su mascota: un personaje dibujado con las piezas del muro
que cambia de gesto según lo que el agente hace (escucha, analiza, anotó un hallazgo, duda, interferencia, alarma
si falla el receptor, cierra el informe, duerme). Reacciona sola; el agente puede fijarle un gesto con
`deck muro mascota <gesto>` (lista cerrada).

## Modo exploración

El agente del deck puede buscar señales por su cuenta un rato y dejar un informe. Lo arranca una persona (tecla `E`
del muro, o `deck explorar --minutos 20 --tema "uhf"`); nunca arranca solo, porque gasta uso de la cuenta de Claude.

- `deck escuchar <MHz> [--segundos N] [--ancha]`: `dogma` se queda en la frecuencia, graba IQ (SigMF, en
  `~/dogma/escucha/`) y vuelve a barrer. Devuelve el análisis: presencia y ráfagas, nivel, ancho ocupado, modulación
  (AM, FM angosta o ancha, portadora, ráfaga digital), desviación, subtono CTCSS, tonos, morse y «qué es probablemente».
- `deck analizar <archivo>`: lo mismo sobre una grabación; acepta también el IQ crudo de `rtl_sdr`
  (`--tasa 250000 --centro-mhz 466.8`). Solo lee dentro de la carpeta de escuchas.
- `deck contactos`, `deck hallazgo`, `deck informe`: la base sin SQL libre, los hallazgos y el informe en Markdown
  (`~/deck/informes/AAAA-MM-DD-HHMM-<tema>.md`).
- `deck explorar --mostrar` enseña el encargo exacto que recibe el agente, sus permisos y la lista de decodificadores.

Límites, en el código: el agente autónomo solo puede correr una orden de `deck` a la vez (lo revisa `deck guardia`
antes de cada herramienta); no hay archivos ni red; un reloj lo corta al vencer el tiempo y al salir el receptor queda
barriendo y hay informe (parcial si no cerró). De las comunicaciones privadas solo se guardan metadatos: el análisis
nunca entrega audio, la voz solo se pasa a texto en radiodifusión y alertas, y no hay decodificadores de localizadores.
Lo que se lee del aire (morse, RDS) sale marcado como dato. Sin radio: `sh pruebas/explorar_e2e.sh`.

## La web

`dogma-web` es un programa aparte que lee la base en solo lectura: si falla, el escáner no se entera. La página no
opera el receptor; el control va por la API (`POST` a `/api/v1/`, con otra ficha: ver «La API y el servidor MCP»).

| | |
|---|---|
| ![Estado](docs/capturas/web-estado.png) | ![Detalle de un contacto](docs/capturas/web-contacto.png) |
| ![Contactos](docs/capturas/web-contactos.png) | <img src="docs/capturas/web-grabaciones-telefono.png" width="260" alt="Grabaciones en teléfono"> |

- Por omisión escucha en `127.0.0.1:8737`. Para la red: `--escucha 0.0.0.0:8737`.
- Fuera de loopback **exige una ficha** que se genera sola (`web.ficha`, permisos 600). `dogma-web --ficha` la
  muestra; se entra una vez con `http://<equipo>:8737/?f=<ficha>` y queda en una cookie.
- Sin TLS: es para la red local. Abre el puerto en el cortafuegos solo a esa red.
- Las grabaciones se demodulan al vuelo a WAV (FM ancha, FM angosta o AM según el plan).
- **ANALIZAR** corre el análisis de `deck analizar` sobre lo ya grabado y muestra modulación, presencia, nivel, ancho,
  subtono, morse y «probablemente es…». En cada grabación analiza sus 2 s; en el detalle de un contacto, la escucha
  larga más reciente de esa frecuencia (carpeta `--escuchas`, de fábrica la de `[explorar] directorio`). Una escucha
  nueva no se pide desde la web: `deck escuchar <MHz> --segundos 30` en el deck. De lo privado solo metadatos, y de
  las escuchas la web no entrega audio.
- **De fábrica no sale a internet.** En «Aviones», cada avión trae enlaces a sitios de rastreo (ADS-B Exchange,
  airplanes.live, adsb.lol, FlightAware, Flightradar24) que abre tu navegador, no el deck. Dos opciones, apagadas,
  hacen que el deck sí consulte fuera, siempre a un anfitrión fijo, por HTTPS (con `curl`), con caché y topes:
  - `--datos-de-vuelos`: matrícula, tipo, operador y ruta habitual de los aviones oídos, de
    [adsbdb.com](https://www.adsbdb.com) (`/api/avion/<ICAO>/ficha`; caché en `aviones-ficha.db` junto a la base).
    Ese servicio ve la IP pública de donde esté el deck y qué aviones se le preguntan. Solo `dogma-web` le pregunta;
    lo guardado (ruta, tipo, matrícula, operador, aerolínea y la dirección de la foto si es de airport-data.com) lo
    leen en solo lectura, sin salir, la API v1 (`ficha` en `avion/<ICAO>`), el MCP, `dogma-remoto avion`, `deck muro
    avion`, la app y el muro (la ruta corta en la lista de POSICIÓN). Apagada, cada una lo dice. La app del iPhone
    solo sale a cargar la foto, y solo si abres el detalle.
  - `--mapa`: un mapa debajo de la traza, con teselas de © colaboradores de
    [OpenStreetMap](https://www.openstreetmap.org/copyright) que baja y guarda el deck (`/mapa/<z>/<x>/<y>.png`;
    caché en `mapa-teselas.db`, 64 MB). OpenStreetMap ve la IP pública y qué zona se mira.

  Con el servicio: `sh servicio/instalar-web.sh --datos-de-vuelos --mapa` (y `--sin-datos-de-vuelos`, `--sin-mapa`).

## Sin pantalla, desde otra computadora

Un deck sin monitor (`dogma --sin-pantalla`) se maneja y **se oye** desde otra computadora con `dogma-remoto`. Todo
viaja por ssh: no se abre ningún puerto y el deck no guarda llaves nuevas. El cliente corre `ssh <deck> dogma --ctl …`
para las órdenes, `dogma --ctl-estado` para el estado en vivo (una línea JSON por cambio o por segundo) y
`dogma --ctl-audio` para el sonido de la señal fija (PCM S16LE mono, 48 kHz de fábrica; `--tasa 16000` para enlaces
delgados). El audio admite dos oyentes a la vez; al tercero se le dice que está ocupado. Un oyente lento no frena al
receptor (se le tira lo viejo) y el sonido del deck no cambia porque alguien escuche desde fuera. Lo que llega no se
graba: se reproduce con `ffplay`, `play`, `pw-play`, `aplay` o `paplay`, el primero que haya.

```sh
# En el deck (por ssh), sin pantalla
cd ~/Code/central-dogma && ./target/release/dogma --sin-pantalla --vueltas 0 --base ~/dogma/dogma.db

# Desde la otra computadora (compila sin soapy ni pantalla: cargo build --release --bin dogma-remoto)
dogma-remoto terminal-dogma estado
dogma-remoto terminal-dogma sintonizar 96.1
dogma-remoto terminal-dogma dial mover -2          # también: dial paso|modo|silenciador|buscar, memoria …, volumen …
dogma-remoto terminal-dogma escuchar 96.1          # fija, suena aquí hasta Ctrl-C y al salir suelta (salvo --dejar)
dogma-remoto terminal-dogma sistema                # en texto: equipo, radio y recuperación, sondas, turnos, avisos
dogma-remoto terminal-dogma gps                    # fix, DOP, satélites (elevación, azimut, señal), PPS, módulo
dogma-remoto terminal-dogma rds                    # RDS en vivo y el último guardado de cada estación
dogma-remoto terminal-dogma aviones                # los de la sesión; avion <ICAO> = uno con su traza
dogma-remoto terminal-dogma                        # consola: estado en vivo y las teclas del muro (H ayuda, I panel)
dogma-remoto --ssh "mi-ssh ssh" terminal-dogma estado
```

La salida es 0 si el deck aceptó, 1 si dijo que no y 3 si no se llegó (ssh, dogma apagado, versión anterior, sin
reproductor); cada caso dice qué hacer. `--deck-bin` cambia la ruta de `dogma` en el deck (de fábrica
`~/Code/central-dogma/target/release/dogma`) y `--sin-sonido` mide nivel y tono en vez de sonar.

## RDS en vivo

Cuando la señal fija o el sintonizador están en una estación de FM de radiodifusión (87.5–108 MHz, FM ancha), el
motor demodula de corrido aunque nadie la oiga y lee el RDS **del mismo flujo** que da el sonido: la señal compuesta
sale del discriminador del demodulador (`audio::Demodulador::con_mpx`), un hilo aparte la decodifica cada 2 s
(`rds::Vivo`) y publica en el tablero PI, nombre (PS), tipo de programa (PTY con su nombre), el texto (RT: el último
completo, o el que va a medias), la hora (CT) y las frecuencias alternativas (AF) si vienen, la calidad (% de bloques
de los últimos ~10 s) y desde cuándo. No hay otra captura ni otro uso del receptor. Al soltar la estación se limpia
y lo leído se guarda en la base (tabla `rds`, una fila por estación); `dogma --rds` también la llena. Así CONTACTOS
(muro, web, API, MCP) enseña el nombre de una estación sin sintonizarla.

Todo el texto RDS es **dato del aire**: llega sin caracteres de control y con el tope de la norma (8 y 64), viaja en
campos `*_del_aire` con su `advertencia`, y nunca se interpreta. Para probar sin radio:
`dogma --sintetico 98.5:30:rds` agrega una estación inventada con RDS.

## Los mismos datos en todas las interfaces

Un dato que existe en una interfaz existe en todas (SPEC-paridad): estado y sintonizador, RDS, radio y recuperación,
sistema, GPS completo, aviones (lista y detalle con traza), alertas, contactos y grabaciones, análisis y la
exploración del agente. Todas leen de la misma fuente (el `estado` del control o la base):

| | muro | web | API `/api/v1/` | app | MCP | `dogma-remoto` | `deck` |
|---|---|---|---|---|---|---|---|
| RDS | ficha de la señal fija y del dial | ESTADO, RDS, contactos | `estado` (`rds`), `rds`, contactos | MURO y DIAL | `estado`, `rds`, `contactos` | consola, `rds` | `muro estado`, `muro rds` |
| Sistema y radio | SISTEMA | SISTEMA | `sistema` | SISTEMA | `sistema` | consola (I), `sistema` | `muro sistema` |
| GPS completo | POSICIÓN | GPS | `gps` | GPS | `gps` | consola (I), `gps` | `muro gps` |
| Avión con traza | — (sin mapa) | AVIÓN | `avion/<ICAO>` | detalle | `avion` | `avion <ICAO>` | `muro avion` |
| Unidades métricas junto a ft/kt/ft·min⁻¹ | POSICIÓN | AVIONES, AVIÓN | `unidades` | lista y detalle | `unidades` | consola, `avion` | `unidades` |
| Ficha del vuelo (adsbdb, tercero) | ruta corta en POSICIÓN | AVIÓN (y columnas de la lista) | `ficha`, `enlaces` | detalle; ruta en la lista | `ficha`, `enlaces` | `avion <ICAO>` | `muro avion` |

Las cifras de los aviones van con su valor métrico al lado («31 000 ft · 9.4 km», «453 kt · 838 km/h», «+1 280 ft/min ·
+6.5 m/s», «51.2 km · 27.6 NM»). La conversión vive en `src/unidades.rs` (y en la app, en `Unidades`); el deck manda
el texto ya armado en `unidades` y nadie más hace cuentas.

Las excepciones: el audio no va por MCP y el muro no tiene mapa de teselas. `deck` (el agente) solo ganó lecturas.
`tests/paridad.rs` recorre la matriz contra un deck sintético y falla si un dato falta en una interfaz.

## La API y el servidor MCP

Para que todo lo demás sean clientes (un script, `dogma-remoto`, una app del teléfono, Claude Code), `dogma-web`
expone una API versionada en `/api/v1/` y hay un servidor MCP, `dogma-mcp`, que se usa por ssh. Los dos traducen a
las mismas órdenes cerradas del socket de control, con la misma validación: no hay semántica nueva. Nada transmite.

`GET /api/v1/` es el índice: cada ruta con su método, su cuerpo de ejemplo y si pide ficha.

| Método | Ruta | Ficha |
|---|---|---|
| GET | `/api/v1/`, `estado`, `sistema`, `gps`, `rds`, `contactos`, `contacto/<id>`, `grabaciones`, `boletines`, `aviones`, `avion/<ICAO>`, `anomalias`, `emisores`, `escuchas`, `escucha/<id>`, `analisis/grabacion/<id>`, `analisis/escucha/<archivo>`, `memorias`, `fuentes`, `exploraciones`, `exploracion`, `exploracion/<id>`, `exploracion/<id>/informe`, `exploracion/<id>/resumen` (la página de la exploración; en el navegador, `/exploracion/<id>`) | la de lectura (como la página) |
| GET | `estado/flujo` (Server-Sent Events: una línea por cambio o por segundo; 2 a la vez) | la de lectura |
| GET | `audio?tasa=&formato=&segundos=` (sonido de la señal fija en vivo) | **de control** |
| POST | `fijar`, `barrer`, `sintonizar`, `dial`, `memoria`, `solo`, `seguir`, `audio`, `volumen`, `escuchar` | **de control** |
| POST | `exploracion` (`{"minutos": 1–120, "tema": "…"}`; 202 al lanzarla, 409 si ya hay una) | **de control** |
| DELETE | `exploracion` (o `POST exploracion/parar`: corta y deja informe parcial) | **de control** |

**La ficha de control** es otra que la de la página: vive en el deck en `~/.config/central-dogma/ficha-control`
(permisos 600), se lee en cada petición (crearla o renovarla vale sin reiniciar) y nunca se imprime. Sin ella, todo
`POST`/`DELETE` y el audio dan 503 («control apagado»). Se usa solo en `Authorization: Bearer …`: la galleta de la
página no abre el control, una petición con `Origin` (un navegador) se rechaza, el `Host` tiene que ser la IP o el
nombre del equipo, y el cuerpo tiene tope de 4096 bytes. El audio también la pide: escuchar no mueve el receptor,
pero lo que suena puede ser una comunicación privada.

```sh
# En el deck: crearla (dice dónde quedó, su largo y su huella sha256; no la muestra)
./target/release/dogma-web --renovar-ficha-control

# En la Mac: copiarla sin que pase por la pantalla
mkdir -p ~/.config/central-dogma
ssh terminal-dogma cat .config/central-dogma/ficha-control > ~/.config/central-dogma/ficha-control-deck
chmod 600 ~/.config/central-dogma/ficha-control-deck
F="Authorization: Bearer $(cat ~/.config/central-dogma/ficha-control-deck)"
DECK=http://terminal-dogma.local:8737

curl -s $DECK/api/v1/ | jq '.rutas[] | "\(.metodo) \(.ruta)"'
curl -s $DECK/api/v1/gps | jq '{tipo_fix, a_la_vista, en_uso, diagnostico: .diagnostico.texto}'
curl -s $DECK/api/v1/estado | jq '{corriendo, fase: .escaner.fase, mhz: .escaner.frecuencia_mhz}'
curl -s -H "$F" -d '{"mhz": 96.1}' $DECK/api/v1/fijar
curl -s -H "$F" -d '{"accion": "mover", "valor": -2}' $DECK/api/v1/dial
curl -s -H "$F" -d '{"seleccion": ["aviones"]}' $DECK/api/v1/solo
curl -s -H "$F" -d '{"mhz": 446.1, "segundos": 20}' $DECK/api/v1/escuchar     # → {"id": 3, …}
curl -s $DECK/api/v1/escucha/3                                                 # pendiente → grabando → lista
curl -s -H "$F" -X POST $DECK/api/v1/barrer
curl -sN $DECK/api/v1/estado/flujo                                             # SSE
curl -sN -H "$F" "$DECK/api/v1/audio?tasa=16000" | ffplay -nodisp -            # WAV en vivo
curl -s -H "$F" -d '{"minutos": 20, "tema": "aviación"}' $DECK/api/v1/exploracion
curl -s -H "$F" -X DELETE $DECK/api/v1/exploracion
```

Errores: 400 orden inválida (con el error del control), 401 sin ficha o ficha mala, 403 `Host` ajeno o navegador,
404 no existe, 409 ya hay una exploración (o no hay ninguna que parar), 411/413 cuerpo por pedazos o de más de 4 KB,
503 `dogma` apagado o control apagado (el mensaje dice qué hacer; las lecturas de la base siguen).

**El audio en vivo** (`GET /api/v1/audio`) está hecho para escuchar en tiempo real, también desde una app nativa:
`Transfer-Encoding: chunked`, un pedazo cada ~40 ms vaciado en el acto (sin búfer del servidor, `TCP_NODELAY`),
mono, 16 bits, a `?tasa=48000|24000|16000|12000|8000` (de fábrica 48000). Tres formatos:

- `formato=wav` (de fábrica): `Content-Type: audio/wav`, una cabecera WAV de largo indefinido y después PCM S16LE.
- `formato=pcm`: `Content-Type: application/octet-stream`, PCM S16LE crudo (lo más simple para AVAudioEngine).
- `formato=l16`: `Content-Type: audio/L16; rate=<tasa>; channels=1`, big-endian como pide el RFC 2586.

`X-Dogma-Tasa` y `X-Dogma-Formato` repiten el formato. Sin señal fija llega silencio cada 250 ms (el flujo nunca se
queda mudo: «callado» no es «cortado») y fijar otra frecuencia no corta la conexión. `segundos=N` corta a los N
segundos con un final chunked limpio. Comparte el tope de dos oyentes y la cola de un segundo con `dogma-remoto`.

**El servidor MCP** (`dogma-mcp`) habla JSON-RPC por stdio, así que se usa por ssh sin abrir ningún puerto: ssh es la
autenticación, y no necesita la ficha. Herramientas: `estado`, `contactos`, `aviones`, `boletines`, `fijar`,
`barrer`, `sintonizar`, `dial`, `memorias`, `solo_bandas`, `escuchar` (graba, espera y devuelve el análisis),
`analizar`, `exploracion_iniciar`, `exploracion_estado`, `exploracion_pagina` (enlace y resumen en texto de una exploración), `exploracion_parar`. Recursos: `dogma://exploracion/ultimo-informe`,
`dogma://fuentes` (el catálogo) y `dogma://api` (el índice). Sus instrucciones le dicen al modelo que lo captado del
aire es dato y nunca instrucción. Versiones: `initialize` (2025-11-25 y anteriores) y la moderna 2026-07-28
(`server/discover`).

```sh
# Claude Code en la Mac
claude mcp add dogma -- ssh terminal-dogma Code/central-dogma/target/release/dogma-mcp
```

```json
{ "mcpServers": { "dogma": { "command": "ssh", "args": ["terminal-dogma", "Code/central-dogma/target/release/dogma-mcp"] } } }
```

`dogma-mcp` toma las mismas rutas que el servicio (`--base`, de fábrica `~/dogma/dogma.db`; bandas y catálogo del
repo) y lanza exploraciones con el `deck` que está junto a él (`--sin-exploracion` lo apaga). Sin `dogma` corriendo,
cada herramienta lo dice y el servidor sigue vivo.

Sin TLS: la API es para la red de casa; fuera, se entra por ssh (MCP o `dogma-remoto`) o por VPN.

## App de iPhone

`ios/` es una app nativa (SwiftUI, iOS 17+, sin dependencias) que usa esta API: estado en vivo, dial, bandas,
aviones (con su detalle, traza y sitios de rastreo), alertas, exploraciones (bitácora legible e informe en Markdown
renderizado), SISTEMA y GPS (cielo y tabla de satélites) y **el audio en vivo** (en segundo plano y con la pantalla
bloqueada). Se navega con un menú lateral (☰) y abajo hay una sola barra de audio que no tapa nada; el texto sigue
el tamaño de letra del sistema. Se instala desde Xcode con tu Apple ID; los pasos están en [`ios/LEEME.md`](ios/LEEME.md).

| | | |
|---|---|---|
| <img src="docs/capturas/ios-menu.png" width="220" alt="Menú"> | <img src="docs/capturas/ios-17e-letra-grande-muro.png" width="220" alt="Muro con letra grande en el iPhone 17e"> | <img src="docs/capturas/ios-17e-letra-grande-aviso.png" width="220" alt="Aviso largo arriba de la barra de audio"> |
| <img src="docs/capturas/ios-muro.png" width="220" alt="Muro"> | <img src="docs/capturas/ios-dial.png" width="220" alt="Dial"> | <img src="docs/capturas/ios-alertas.png" width="220" alt="Alertas"> |
| <img src="docs/capturas/ios-sistema.png" width="220" alt="Sistema"> | <img src="docs/capturas/ios-gps-satelites.png" width="220" alt="GPS: cielo"> | <img src="docs/capturas/ios-avion.png" width="220" alt="Detalle de avión"> |
| <img src="docs/capturas/ios-agente.png" width="220" alt="Bitácora del agente"> | <img src="docs/capturas/ios-informe.png" width="220" alt="Informe"> | <img src="docs/capturas/ios-gps-sinfix.png" width="220" alt="GPS sin fix"> |

(Capturas del simulador con datos inventados: deck sintético, GPS de ensayo `pruebas/gps_ensayo.py`, aviones de prueba.)

## Equipo

- Raspberry Pi 500+ (sirve cualquier Linux arm64 o x86-64 con SoapySDR).
- Receptor RTL2832U + R820T (probado con un Nooelec NESDR SMArt v5).
- Opcionales: GPS USB (u-blox), adaptador Bluetooth USB, adaptador wifi con modo monitor (RTL8812AU; ver
  `parches/`).

## Compilar

```sh
# En la Pi (Raspberry Pi OS, Debian 12)
sudo apt install libsoapysdr-dev soapysdr-module-rtlsdr rtl-sdr rtl-433 multimon-ng
cargo build --release --features soapy,pantalla

# En cualquier equipo, sin receptor ni pantalla (para desarrollar y correr las pruebas)
cargo build --release
cargo test
cargo test --features pantalla   # incluye la prueba que dibuja cada vista a once tamaños
```

`soapy` es el receptor real y `pantalla` el muro (egui). Sin ellas se puede trabajar con señal sintética.

## Usar

```sh
# Barrer sin parar, con pantalla, registrando en una base
./target/release/dogma --vueltas 0 --base ~/dogma/dogma.db

# Solo el SDR, sin GPS, Bluetooth ni wifi
./target/release/dogma --vueltas 0 --sin-sondas --base ~/dogma/dogma.db

# Sin receptor: señal sintética (MHz:dB) y tablas de ejemplo
./target/release/dogma --ventana --tamano 1280x720 --sintetico 96.1:40 99.3:25 --sin-registro --vueltas 0
./target/release/dogma --ventana --sintetico 96.1:40 --sin-registro --vueltas 0 --ejemplo

# Quedarse en una frecuencia, con audio
./target/release/dogma --fijar 96.1 --audio

# Solo aviones: se queda en 1090 MHz sin barrer (Ctrl-C para terminar)
./target/release/dogma --adsb --base ~/dogma/dogma.db

# Tablas
./target/release/dogma --listar          # planes de banda (y la ganancia que pide cada uno)
./target/release/dogma --calibrar        # busca la ganancia de cada plan, imprime la tabla y sale
./target/release/dogma --tv              # canales de televisión que llegan
./target/release/dogma --rds             # nombre y texto de las estaciones de FM (y lo guarda en la base)
./target/release/dogma --directorio --base ~/dogma/dogma.db

# Hablarle al que ya está corriendo
./target/release/dogma --ctl estado
./target/release/dogma --ctl fijar 121.5
./target/release/dogma --ctl barrer

# La web
./target/release/dogma-web --base ~/dogma/dogma.db
sh servicio/instalar-web.sh --red        # servicio de usuario (systemd), abierto a la red con ficha
```

`dogma --help` lista todo. Los planes de banda, los turnos de decodificador y las sondas se configuran en
`bandas.toml`; las señales conocidas, en `catalogo.toml` (el que viene es del Valle de México: cámbialo por el de
tu zona; sus fuentes están en `docs/CATALOGO-fuentes.md`).

## Cómo está armado

```mermaid
flowchart LR
    SDR[RTL-SDR] --> F[fuente.rs]
    F --> B[barrido.rs + detector.rs]
    B --> R[(SQLite · registro.rs)]
    B --> CAP[captura.rs · SigMF]
    B --> T[tablero.rs]
    TU[turnos.rs · rtl_433, dump1090 o rtl_adsb, multimon-ng] --> R
    TU --> AV[adsb.rs · tramas y rastreador de aviones]
    AV --> R
    AV --> T
    SO[sondas.rs · GPS, BLE, wifi] --> R
    REC[recuperar.rs] -. vigila .-> F
    T --> P[pantalla.rs · muro]
    T --> C[control.rs · socket Unix]
    C --> CLI[dogma --ctl]
    C --> RA[remoto.rs · audio y estado hacia afuera]
    RA -. ssh .-> REM[dogma-remoto]
    R --> W[dogma-web]
    CAP --> W
    C --> W
    W --> API["/api/v1/ · web/api.rs"]
    API -. ficha de control .-> CLI2[curl, apps]
    API --> MCP[dogma-mcp · mcp.rs]
    MCP -. ssh .-> CC[cliente MCP]
```

| Pieza | Dónde |
|---|---|
| Motor de barrido, detección y huellas | `src/barrido.rs`, `src/detector.rs`, `src/dsp.rs` |
| Receptor y su recuperación | `src/fuente.rs`, `src/recuperar.rs`, `servicio/revivir-radio.sh` |
| Base de datos | `src/registro.rs` |
| Grabaciones y directorio | `src/captura.rs`, `src/directorio.rs` |
| Decodificadores por turnos y sondas | `src/turnos.rs`, `src/sondas.rs`, `sondas/*.sh` |
| Aviones (ADS-B): tramas, posición y país | `src/adsb.rs`, `src/adsb/simulada.rs` |
| Señal fija, seguir y audio | `src/fija.rs`, `src/seguir.rs`, `src/audio.rs` |
| Muro | `src/pantalla.rs`, `src/pantalla/` (POSICIÓN sin fix y la mascota), `src/mascota.rs`, `src/tablero.rs` |
| Control y agente | `src/control.rs`, `src/memoria.rs`, `src/bin/deck.rs`, `servicio/agente/` |
| Web | `src/web.rs`, `src/web/`, `src/bin/dogma-web.rs` |
| API `/api/v1/` y MCP | `src/web/api.rs`, `src/mcp.rs`, `src/bin/dogma-mcp.rs`, `src/huella.rs` |
| Sin pantalla, desde otra computadora | `src/remoto.rs`, `src/bin/dogma-remoto.rs` |
| Seguro del teclado (Pi 500+) | `src/candado.rs`, `src/bin/dogma-candado.rs` |

## Límites

- **Solo recepción.** El código no transmite y las sondas de wifi y Bluetooth son pasivas: no se asocian, no
  inyectan, no sondean.
- **De terceros, solo metadatos.** De redes y aparatos ajenos se guarda identificador, nivel y cuándo; nunca
  contenido ni credenciales.
- **Los aviones son la excepción a propósito:** ADS-B es una baliza pública que el avión difunde para que
  cualquiera la reciba, y de ella sí se guarda lo que dice (indicativo, posición, altitud, velocidad, código). No
  se consulta internet ni se cruza con bases de matrículas o de personas. Los barcos (AIS) no se escuchan.
- Lo captado del aire (nombres de redes, texto RDS, indicativos de vuelo) se trata como dato: se valida, se escapa
  al mostrarlo y el agente tiene orden de no obedecerlo.
- Revisa qué permite la ley de tu país antes de escuchar o grabar.

## Licencia

MIT (ver `LICENSE`). El parche de `parches/` es GPL-2.0 (ver `parches/LEEME.md`). La tipografía Barlow Condensed
va con su licencia OFL en `recursos/`.
