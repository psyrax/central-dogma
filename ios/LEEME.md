# Dogma para iPhone

App nativa (SwiftUI, iOS 17+, sin dependencias de terceros) para manejar y **escuchar en vivo** el deck
central-dogma desde el iPhone, en la red de casa. Es solo un cliente de la API `/api/v1/` de `dogma-web`
(ver «La API y el servidor MCP» en el `README.md` del repo). **Solo recepción:** la app no transmite nada.

## Qué trae

Se navega con el **menú (☰)** de arriba a la izquierda: un panel lateral con todas las secciones, cada una con un
dato vivo (fase, frecuencia, aviones en sesión, «RADIO CAÍDO», etc.) y la activa marcada. Se cierra con **CERRAR**,
tocando fuera o deslizándolo a la izquierda. No hay barra de pestañas.

| Sección | Qué hace |
|---|---|
| MURO | Estado en vivo (SSE): fase, frecuencia, plan, vuelta, radio, GPS, alerta, aviones, aviso del agente, últimos contactos. Bandas a barrer: TODO / AVIONES / ALERTAS, o planes y turnos sueltos. Barrer, seguir. Los botones del panel EQUIPO llevan a **SISTEMA** y **GPS**. |
| SISTEMA | Temperatura de la CPU, cargas (1/5/15), memoria, disco, ventilador, tiempo encendido, consumo; gráficas de los últimos minutos (las junta la app mientras la pantalla está abierta); el radio y su escala de recuperación (caídas, reinicios USB, turnos suspendidos); sondas, turnos y los últimos avisos. `GET /api/v1/sistema`. |
| GPS | Fix y tipo, lat/lon/alt, DOP, satélites a la vista/con señal/en uso por constelación, cielo polar, tabla de satélites (número, elevación, azimut, señal), PPS, módulo, firmware, tramas/s, errores, las últimas tramas NMEA y, sin fix, el diagnóstico en una frase. `GET /api/v1/gps`. |
| DIAL | Sintonizador: frecuencia grande, regla que se arrastra para girar, botones de paso, teclear frecuencia (sintonizar o fijar), modo, silenciador, buscar, memorias (tocar una la sintoniza; guardar). |
| AVIONES | Lista (indicativo, altitud, velocidad, distancia, cada cifra con su valor métrico: «31 000 ft · 9.4 km»; y la ruta corta «MEX → CUN» si el deck tiene la ficha) y mapa. Al tocar uno: indicativo, ICAO, país, categoría, squawk (7500/7600/7700 en rojo), altitud mín/máx, velocidad, rumbo, vertical, distancia y marcación, primera/última vez, tramas, mapa con la traza, la **ficha del vuelo** (ruta con aeropuertos, aerolínea, tipo, matrícula, operador y la foto si la fuente la da; de adsbdb.com, un tercero, vía el deck: si está apagada lo dice) y los enlaces a sitios de rastreo (los mismos que la web; se abren en Safari). La conversión de unidades es una sola función (`Unidades`, en DogmaKit). La app no consulta servicios externos: solo carga la foto (airport-data.com) al abrir el detalle. |
| ALERTAS | ESCUCHAR ALERTA AHORA (a pedido) y los boletines con su transcripción automática y el WAV. |
| AGENTE | Lanzar una exploración (con confirmación: gasta tu cuenta de Claude), parar, informes. La bitácora en vivo va en tarjetas: AGENTE (narración, letra grande), ORDEN con su RESPUESTA plegable (cerrada, tres líneas; abierta, el JSON con sangría), errores y negaciones de la guardia en rojo; la más nueva arriba y el texto se puede seleccionar. El informe se lee en Markdown renderizado (títulos, listas y cada fila de tabla como tarjeta). |
| RDS | Solo aparece en el menú si la estación que suena manda RDS: nombre, tipo, texto, PI, calidad (dato del aire, como texto). |
| CONEXIÓN | Deck, ficha (enmascarada, con su huella), tasa de audio, volumen local y el retardo medido. También la abre la llave de arriba; sin ficha y sin deck guardado, la app empieza aquí. |

Las hojas (detalle de avión, informe) llevan un botón **CERRAR** visible arriba a la derecha,
además del gesto de bajarlas.

Abajo, en todas las secciones, **una sola barra de audio fija** (fuera de lo que se desplaza: cada sección termina
arriba de ella, nada queda debajo): play/stop, qué suena, nivel, y si está en vivo, callado, sintonizando o si se
cortó. Si el nombre no cabe, el estado baja a una segunda línea. Con el teclado arriba la barra se esconde. El texto
sigue el tamaño de letra del sistema (Dynamic Type) hasta 1.35× (las cifras grandes, hasta 1.1×).

## El audio en vivo

- `GET /api/v1/audio?tasa=24000&formato=pcm` (PCM S16LE crudo, chunked, ~40 ms por pedazo) → `AVAudioEngine` +
  `AVAudioPlayerNode`. Cola acotada: tras un hueco se pone un colchón de 100 ms contra el vaivén de la red, y lo
  que pase de 400 ms en cola se tira, así el retardo no crece aunque la red mande ráfagas.
- Suena en segundo plano y con la pantalla bloqueada (`UIBackgroundModes: audio`, sesión `.playback`). En la
  pantalla de bloqueo: frecuencia y nombre como título, play/pausa, y adelante/atrás = memoria siguiente/anterior
  cuando el sintonizador está abierto.
- Cambiar de frecuencia no corta el audio (el deck no cierra el flujo). Al **fijar**, el receptor llega cuando
  termina el plan o turno en curso (en la Pi se midieron 45 s; un turno de alerta puede durar hasta 2 min):
  mientras, la app dice **SINTONIZANDO…** y el audio es silencio, no está roto.
- Si se corta, se reconecta solo con espera creciente (0.5 s … 15 s). Fuera de la red de casa no reintenta sin
  fin: a la tercera falla dice «el deck no está en esta red» y espera a que cambies de red o toques Reintentar.
- Si se desconectan los audífonos, se calla (como cualquier app de iOS).

## Instalarla en tu iPhone (con tu Apple ID, sin App Store)

1. En la Mac: `open ios/CentralDogma.xcodeproj` (Xcode 16 o más nuevo).
2. Conecta el iPhone por cable (o en la misma red con «Connect via network») y elígelo arriba como destino.
3. Proyecto **CentralDogma** → target **CentralDogma** → **Signing & Capabilities**:
   - Marca «Automatically manage signing».
   - **Team:** tu Apple ID (si no aparece: Xcode → Settings → Accounts → +). Con una cuenta gratuita la app vale
     7 días y luego hay que volver a instalarla; con la cuenta de desarrollador de pago, un año.
   - Si dice que el *Bundle Identifier* ya está tomado, cámbialo por uno tuyo (p. ej. `mx.tunombre.dogma`).
   - Haz lo mismo en el target **DogmaKit** (mismo Team).
4. En el iPhone, la primera vez: Ajustes → Privacidad y seguridad → **Modo de desarrollador** → activar (pide
   reiniciar).
5. ⌘R en Xcode. La primera vez el iPhone pide confiar en el desarrollador: Ajustes → General → VPN y gestión
   de dispositivos → tu Apple ID → Confiar.
6. Al abrirla, iOS pregunta si la app puede **buscar dispositivos en la red local**: di que **sí**. Sin ese
   permiso no llega al deck (si dijiste que no: Ajustes → Dogma → Red local).

## Conectarla al deck

1. **El iPhone y la Pi en la misma red** (el wifi de casa). Fuera de casa no llega (sin VPN), y la app lo dice.
2. En el deck, `dogma-web` escuchando en la red: `--escucha 0.0.0.0:8737` (el servicio `servicio/instalar-web.sh`).
3. En el deck, la ficha de control: `./target/release/dogma-web --renovar-ficha-control` (no la imprime; dice su
   huella).
4. Pasarla al iPhone sin que pase por la pantalla: en la Mac,
   `ssh terminal-dogma cat .config/central-dogma/ficha-control | pbcopy`, y en el iPhone (con el portapapeles
   compartido de Continuidad) pégala en Conexión → «pega aquí la ficha» → Guardar en el Llavero. Borra luego el
   portapapeles de la Mac (`pbcopy < /dev/null`).
5. Conexión → Deck: `terminal-dogma.local` (o su IP en tu red) → «Usar y probar». Compara la huella
   que muestra la app con la de `dogma-web --ficha-control` en el deck.

La ficha vive **solo en el Llavero** del iPhone (accesible tras el primer desbloqueo, para que el audio se
reconecte con la pantalla bloqueada; no viaja en respaldos a otro teléfono). La app solo muestra sus últimos
cuatro caracteres y su huella. Sin ficha, la app es de solo lectura y sin audio.

## Compilar y probar en la Mac

```sh
cd ios
xcodegen generate            # solo si cambiaste project.yml; el .xcodeproj ya está versionado
SIM=$(xcrun simctl list devices available | grep -m1 "iPhone 17 Pro (" | grep -oE '[0-9A-F-]{36}')
xcodebuild -project CentralDogma.xcodeproj -scheme CentralDogma -destination "id=$SIM" test
```

Eso corre también las pruebas de UI (`CentralDogmaUITests`, XCUITest, ~3 min): el menú abre y cierra (botón,
tocando fuera, deslizando) y marca la sección activa; en cada sección, desplazada hasta el final, la raya de cierre
queda arriba de la barra de audio y abajo de la cabecera; con el teclado arriba la barra se esconde. Sin deck las
secciones están casi vacías; con las variables de abajo se llenan y la prueba vale más. Solo las de unidad:
`-only-testing:CentralDogmaTests`.

Para revisar encimados con letra grande: `xcrun simctl ui booted content_size extra-extra-extra-large` (y
`… content_size large` para volver). Al lanzar con `simctl`, `SIMCTL_CHILD_DOGMA_PANTALLA=<sección>` (muro, dial,
aviones, alertas, agente, sistema, gps, rds, conexion) abre esa sección, `SIMCTL_CHILD_DOGMA_MENU=1` abre el menú y
`SIMCTL_CHILD_DOGMA_FIN=1` abre la sección desplazada hasta el final (solo en compilaciones Debug).

AGENTE con escuchas para oír, sin radio: `cargo run --release --example exploracion_de_ensayo -- <carpeta>` arma
una exploración inventada (narración en Markdown, una baliza de 70 cm que se oye y una voz con subtono en FRS que
sale con candado) y `dogma-web --deck <carpeta>/deck --escuchas <carpeta>/escucha` la sirve. Con
`SIMCTL_CHILD_DOGMA_OIR=1` cada escucha citada se pide al abrir (la pública suena; la privada muestra el candado) y
`SIMCTL_CHILD_DOGMA_INFORME=1` abre el informe.

La página de cada exploración (AGENTE → «Informes» → el botón de puntos al lado de cada una) es nativa: SwiftUI con
Charts (línea de tiempo y mapa de frecuencias) y MapKit (aviones de la ventana), con los datos de
`GET /api/v1/exploracion/<id>/resumen`. No es un `WKWebView` porque la app solo guarda la ficha de control y la página
web pide la de lectura en una galleta, y así el audio pasa por el mismo reproductor (baja el audio en vivo). El
ejemplo de ensayo trae además `<carpeta>/dogma.db` (contactos y aviones inventados, en el mar) y una exploración
vieja (`20270110-120000`) a la que le faltan cosas: `dogma-web --base <carpeta>/dogma.db …`. Para capturas:
`SIMCTL_CHILD_DOGMA_PAGINA=20270115-080000` la abre y `SIMCTL_CHILD_DOGMA_DESPLAZAR=tiempo|frecuencias|hallazgos|aviones`
baja a esa parte (solo Debug).

Las pruebas de integración (`IntegracionTests`) corren contra un `dogma-web` de verdad si se les da dónde y la
ficha (en un archivo, no en la línea de órdenes):

```sh
# Terminal 1: el deck sintético (96.1 con un tono de 1 kHz, 446.1 con otro)
DOGMA_SOCKET=/tmp/dg.sock ./target/release/dogma --sintetico 96.1:30:5000 121.5:20 446.1:25:2500 \
    --vueltas 0 --sin-turnos --sin-pantalla --base /tmp/deck/dogma.db
# Terminal 2
./target/release/dogma-web --ficha-control-archivo /tmp/deck/ficha-control --renovar-ficha-control
DOGMA_SOCKET=/tmp/dg.sock ./target/release/dogma-web --escucha 127.0.0.1:8737 --sin-ficha \
    --base /tmp/deck/dogma.db --ficha-control-archivo /tmp/deck/ficha-control
# Terminal 3
TEST_RUNNER_DOGMA_DECK=127.0.0.1:8737 TEST_RUNNER_DOGMA_FICHA_ARCHIVO=/tmp/deck/ficha-control \
    xcodebuild -project ios/CentralDogma.xcodeproj -scheme CentralDogma -destination "id=$SIM" test
```

### Ver SISTEMA y GPS en el simulador sin hardware

`pruebas/gps_ensayo.py` es una sonda de GPS de ensayo (NMEA inventado, posición en una plaza pública):

```sh
head -n "$(grep -n '^\[\[sonda\]\]' bandas.toml | head -1 | cut -d: -f1)" bandas.toml | sed '$d' > /tmp/deck/bandas.toml
printf '[[sonda]]\nnombre = "gps"\ntitulo = "GPS de ensayo"\nprotocolo = "gps"\nformato = "nmea"\ncomando = "python3 pruebas/gps_ensayo.py con-fix"\n' >> /tmp/deck/bandas.toml
DOGMA_SOCKET=/tmp/dg.sock ./target/release/dogma --sintetico 96.1:30:5000 --vueltas 0 --sin-turnos --sin-pantalla \
    --sondas --bandas /tmp/deck/bandas.toml --base /tmp/deck/dogma.db
```

(`sin-fix` en vez de `con-fix` simula un arranque en frío: cree que es 1980 y oye pocos satélites.)

## Dónde está cada cosa

- `DogmaKit/` — el módulo de red y audio, sin interfaz: `ClienteAPI` (peticiones, errores con qué hacer),
  `FlujoHTTP` (respuestas por pedazos), `FlujoEstado` (SSE con reconexión), `Llavero` (Keychain), `Ficha`,
  `Modelos`, `ModelosSistema` (sistema, GPS, sitios de rastreo), `Bitacora` (orden + respuesta), `Markdown`
  (el informe en bloques; enlaces apagados), `ReproductorPCM` y `MotorEscucha` (el audio en vivo).
- `CentralDogma/` — la app: `ModeloApp` (estado), `SalidaDeAudio` (sesión de audio, pantalla de bloqueo), vistas.
- `CentralDogmaTests/` — pruebas; `Muestras/` son respuestas reales capturadas de `dogma-web` (aviones y boletines
  son filas de prueba metidas en una base de ensayo).
- `project.yml` — la definición del proyecto para XcodeGen.
