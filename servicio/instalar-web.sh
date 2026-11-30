#!/bin/sh
# Instala (o actualiza) dogma-web como servicio del usuario. Se puede correr varias veces.
# Uso, en la Pi y desde la carpeta del repo:
#   sh servicio/instalar-web.sh [--dry-run] [--red | --local] [--puerto N]
#     (sin opción)  conserva dónde escuchaba; la primera vez, solo este equipo (127.0.0.1)
#     --red         escucha en toda la red (0.0.0.0), con ficha obligatoria y sin TLS
#     --local       vuelve a escuchar solo en este equipo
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
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run) ENSAYO=si ;;
        --red) MODO=red ;;
        --local) MODO=local ;;
        --sin-ficha) EXTRA=--sin-ficha ;;
        --con-ficha) EXTRA= ; CAMBIA_EXTRA=si ;;
        --puerto) shift; PUERTO="$1" ;;
        *) echo "no conozco «$1». Uso: sh servicio/instalar-web.sh [--dry-run] [--red | --local] [--puerto N]" >&2; exit 2 ;;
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

if [ "$ENSAYO" = si ]; then
    echo "copiaría servicio/dogma-web.service a $DESTINO"
    if [ -n "$ESCUCHA" ]; then
        echo "escribiría DOGMA_WEB_ESCUCHA=$ESCUCHA en $AJUSTE"
    elif [ -f "$AJUSTE" ]; then
        echo "conservaría $AJUSTE: $(grep '^DOGMA_WEB_ESCUCHA=' "$AJUSTE" || echo 'sin dirección propia')"
    else
        echo "sin $AJUSTE: escucharía solo en este equipo (127.0.0.1:8737)"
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
if [ -n "$ESCUCHA" ]; then
    mkdir -p "$(dirname "$AJUSTE")"
    NUEVO="DOGMA_WEB_ESCUCHA=$ESCUCHA"
    # --sin-ficha solo tiene efecto junto con --red o --local: la dirección y la ficha se escriben juntas.
    [ -n "$EXTRA" ] && NUEVO="$NUEVO
DOGMA_WEB_EXTRA=$EXTRA"
    if [ -f "$AJUSTE" ] && [ "$(cat "$AJUSTE")" = "$NUEVO" ]; then
        echo "la dirección ya era $ESCUCHA"
    else
        echo "$NUEVO" > "$AJUSTE"
        echo "escucha en $ESCUCHA (anotado en $AJUSTE)"
    fi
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
    if grep -q '^DOGMA_WEB_EXTRA=--sin-ficha' "$AJUSTE"; then
        echo "SIN FICHA: entra cualquiera que alcance el puerto, con http://<ip del deck>:<puerto>. Para volver a pedirla: sh servicio/instalar-web.sh --red"
    else
        echo "Se entra con http://<ip del deck>:<puerto>/?f=<ficha>. La ficha: $BIN --ficha --base $BASE"
    fi
else
    echo "Escucha solo en este equipo. Para la red: sh servicio/instalar-web.sh --red"
fi
