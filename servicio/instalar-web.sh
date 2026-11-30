#!/bin/sh
# Instala (o actualiza) dogma-web como servicio del usuario. Se puede correr varias veces.
# Uso, en la Pi y desde la carpeta del repo:
#   sh servicio/instalar-web.sh [--dry-run] [--red | --local] [--puerto N] [--sin-ficha | --con-ficha]
#                               [--datos-de-vuelos | --sin-datos-de-vuelos] [--mapa | --sin-mapa]
#     (sin opción)  conserva lo que había; la primera vez, solo este equipo (127.0.0.1)
#     --red         escucha en toda la red (0.0.0.0), con ficha obligatoria y sin TLS
#     --local       vuelve a escuchar solo en este equipo
#     --datos-de-vuelos / --sin-datos-de-vuelos
#                   enciende o apaga la consulta de matrícula, tipo, operador y ruta de los
#                   aviones a adsbdb.com. Apagado de fábrica: encendido, ese servicio ve la IP
#                   pública de donde esté el deck y qué aviones se le preguntan.
#     --mapa / --sin-mapa
#                   enciende o apaga el mapa de OpenStreetMap debajo de la traza de un avión.
#                   Apagado de fábrica: encendido, OpenStreetMap ve la IP pública y la zona.
#   Las dos últimas se conservan entre instalaciones y no dependen de --red ni --local.
# No abre el cortafuegos: eso se hace aparte y a mano (ufw, solo a la red de casa).
# No imprime la ficha: se consulta con  dogma-web --ficha --base <base>
set -e
AQUI=$(cd "$(dirname "$0")/.." && pwd)
DESTINO="$HOME/.config/systemd/user/dogma-web.service"
AJUSTE="$HOME/.config/central-dogma/web.env"
BIN="$AQUI/target/release/dogma-web"
BASE="$HOME/dogma/dogma.db"

ENSAYO=no
MODO=
PUERTO=8737
EXTRA=
CAMBIA_EXTRA=no
VUELOS=
MAPA=
USO="Uso: sh servicio/instalar-web.sh [--dry-run] [--red | --local] [--puerto N] [--sin-ficha | --con-ficha] [--datos-de-vuelos | --sin-datos-de-vuelos] [--mapa | --sin-mapa]"
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run) ENSAYO=si ;;
        --red) MODO=red ;;
        --local) MODO=local ;;
        --sin-ficha) EXTRA=--sin-ficha ;;
        --con-ficha) EXTRA= ; CAMBIA_EXTRA=si ;;
        --datos-de-vuelos) VUELOS=si ;;
        --sin-datos-de-vuelos) VUELOS=no ;;
        --mapa) MAPA=si ;;
        --sin-mapa) MAPA=no ;;
        --puerto) shift; PUERTO="$1" ;;
        *) echo "no conozco «$1». $USO" >&2; exit 2 ;;
    esac
    shift
done
case "$PUERTO" in
    ''|*[!0-9]*) echo "--puerto necesita un número (p. ej. 8737)" >&2; exit 2 ;;
esac

[ -x "$BIN" ] || { echo "falta $BIN. Compila primero: ~/.cargo/bin/cargo build --release --features soapy,pantalla" >&2; exit 1; }
[ -d "$(dirname "$BASE")" ] || { echo "no existe $(dirname "$BASE"): ahí vive la base del escáner. Corre dogma una vez con --base $BASE" >&2; exit 1; }

case "$MODO" in
    red) ESCUCHA="0.0.0.0:$PUERTO" ;;
    local) ESCUCHA="127.0.0.1:$PUERTO" ;;
    *) ESCUCHA= ;;
esac

# Lo que ya estaba anotado. DOGMA_WEB_EXTRA lleva varias opciones separadas por espacios: cada
# una se conserva salvo que se pida cambiarla, para que encender una no apague otra.
ESCUCHA_ANTES=
EXTRA_ANTES=
if [ -f "$AJUSTE" ]; then
    ESCUCHA_ANTES=$(sed -n 's/^DOGMA_WEB_ESCUCHA=//p' "$AJUSTE" | tail -1)
    EXTRA_ANTES=$(sed -n 's/^DOGMA_WEB_EXTRA=//p' "$AJUSTE" | tail -1)
fi
tenia() { case " $EXTRA_ANTES " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# La dirección y la ficha se escriben juntas, como siempre: --sin-ficha solo tiene efecto con
# --red o --local, y --red a secas vuelve a pedir la ficha.
if [ -n "$ESCUCHA" ]; then
    SIN_FICHA=no; [ "$EXTRA" = --sin-ficha ] && SIN_FICHA=si
else
    ESCUCHA="$ESCUCHA_ANTES"
    SIN_FICHA=no; tenia --sin-ficha && SIN_FICHA=si
    [ "$CAMBIA_EXTRA" = si ] && SIN_FICHA=no
    [ "$EXTRA" = --sin-ficha ] && [ "$SIN_FICHA" = no ] && echo "aviso: --sin-ficha solo tiene efecto junto con --red o --local; se deja como estaba" >&2
fi
[ -n "$VUELOS" ] || { VUELOS=no; tenia --datos-de-vuelos && VUELOS=si; }
[ -n "$MAPA" ] || { MAPA=no; tenia --mapa && MAPA=si; }
EXTRA_NUEVO=
[ "$SIN_FICHA" = si ] && EXTRA_NUEVO="--sin-ficha"
[ "$VUELOS" = si ] && EXTRA_NUEVO="${EXTRA_NUEVO:+$EXTRA_NUEVO }--datos-de-vuelos"
[ "$MAPA" = si ] && EXTRA_NUEVO="${EXTRA_NUEVO:+$EXTRA_NUEVO }--mapa"
# Si alguien anotó a mano otra variable en el archivo, se queda.
NUEVO=
[ -f "$AJUSTE" ] && NUEVO=$(grep -v -e '^DOGMA_WEB_ESCUCHA=' -e '^DOGMA_WEB_EXTRA=' -e '^$' "$AJUSTE" || true)
[ -n "$ESCUCHA" ] && NUEVO="${NUEVO:+$NUEVO
}DOGMA_WEB_ESCUCHA=$ESCUCHA"
[ -n "$EXTRA_NUEVO" ] && NUEVO="${NUEVO:+$NUEVO
}DOGMA_WEB_EXTRA=$EXTRA_NUEVO"

if [ "$ENSAYO" = si ]; then
    echo "copiaría servicio/dogma-web.service a $DESTINO"
    if [ -z "$NUEVO" ] && [ ! -f "$AJUSTE" ]; then
        echo "sin $AJUSTE: escucharía solo en este equipo (127.0.0.1:8737), sin salir a internet"
    elif [ -f "$AJUSTE" ] && [ "$(cat "$AJUSTE")" = "$NUEVO" ]; then
        echo "conservaría $AJUSTE:"
        echo "$NUEVO" | sed 's/^/    /'
    else
        echo "escribiría en $AJUSTE:"
        echo "${NUEVO:-(vacío)}" | sed 's/^/    /'
    fi
    echo "y haría: systemctl --user enable dogma-web && systemctl --user restart dogma-web"
    exit 0
fi

mkdir -p "$(dirname "$DESTINO")"
if cmp -s "$AQUI/servicio/dogma-web.service" "$DESTINO"; then
    echo "la unidad ya estaba al día"
else
    cp "$AQUI/servicio/dogma-web.service" "$DESTINO"
    systemctl --user daemon-reload
fi
if [ -f "$AJUSTE" ] && [ "$(cat "$AJUSTE")" = "$NUEVO" ]; then
    echo "los ajustes ya estaban al día ($AJUSTE)"
elif [ -n "$NUEVO" ] || [ -f "$AJUSTE" ]; then
    mkdir -p "$(dirname "$AJUSTE")"
    # Se escribe aparte y se cambia de un golpe: un corte a medias no deja el archivo trunco.
    echo "$NUEVO" > "$AJUSTE.nuevo"
    mv "$AJUSTE.nuevo" "$AJUSTE"
    echo "ajustes anotados en $AJUSTE:"
    echo "${NUEVO:-(vacío)}" | sed 's/^/    /'
fi
systemctl --user enable dogma-web >/dev/null 2>&1
# restart y no start: si ya corría, toma el binario y la dirección nuevos.
systemctl --user restart dogma-web
sleep 1
if ! systemctl --user is-active dogma-web; then
    echo "dogma-web no quedó corriendo. Mira por qué: journalctl --user -u dogma-web -n 20" >&2
    exit 1
fi
if [ -f "$AJUSTE" ] && grep -q '^DOGMA_WEB_ESCUCHA=0\.0\.0\.0' "$AJUSTE"; then
    echo "Escucha en toda la red, sin TLS: solo para la red de casa. Falta abrir el puerto en el cortafuegos SOLO a esa red."
    if [ "$SIN_FICHA" = si ]; then
        echo "SIN FICHA: entra cualquiera que alcance el puerto, con http://<ip del deck>:<puerto>. Para volver a pedirla: sh servicio/instalar-web.sh --red"
    else
        echo "Se entra con http://<ip del deck>:<puerto>/?f=<ficha>. La ficha: $BIN --ficha --base $BASE"
    fi
else
    echo "Escucha solo en este equipo. Para la red: sh servicio/instalar-web.sh --red"
fi
if [ "$VUELOS" = si ]; then
    echo "Datos de vuelos ENCENDIDOS: el deck pregunta a adsbdb.com por los aviones que oye (ese servicio ve la IP pública y qué aviones). Para apagarlo: sh servicio/instalar-web.sh --sin-datos-de-vuelos"
    command -v curl >/dev/null 2>&1 || echo "aviso: falta curl; sin él no hay datos de vuelos. Instálalo: sudo apt install curl" >&2
fi
if [ "$MAPA" = si ]; then
    echo "Mapa ENCENDIDO: el deck baja teselas de OpenStreetMap (ese servicio ve la IP pública y qué zona se mira). Para apagarlo: sh servicio/instalar-web.sh --sin-mapa"
    command -v curl >/dev/null 2>&1 || echo "aviso: falta curl; sin él no hay mapa. Instálalo: sudo apt install curl" >&2
fi
