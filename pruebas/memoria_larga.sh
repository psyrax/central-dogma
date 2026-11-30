#!/bin/sh
# Corrida larga de dogma con pantalla vigilando la memoria (pendiente de la fase 2: 24 h sin fuga).
# Uso (en la Pi, desde la carpeta del repo):
#   sh pruebas/memoria_larga.sh [horas] [opciones de dogma]      # por defecto 24
#   nohup sh pruebas/memoria_larga.sh 24 > /dev/null 2>&1 &      # para dejarla corriendo por ssh
# Deja una fila cada 5 min en ~/dogma/memoria/<inicio>.csv y la salida de dogma en el .log de al lado.
# No transmite nada: es el barrido de siempre, con la base en ~/dogma/dogma.db.
# Se puede usar la pantalla mientras corre; Q la cierra y termina la medición (queda anotado).
set -u
HORAS="${1:-24}"
[ $# -gt 0 ] && shift
PERIODO="${PERIODO:-300}"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
[ -x ./target/release/dogma ] || { echo "falta ./target/release/dogma: compila con cargo build --release --features soapy,pantalla" >&2; exit 2; }
[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] || { echo "no hay pantalla en $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY: inicia sesión en el escritorio de la Pi" >&2; exit 2; }
DIR="$HOME/dogma/memoria"
mkdir -p "$DIR" || exit 2
# Una sola a la vez: dos dogma se pelearían el receptor.
exec 9> "$DIR/.candado"
flock -n 9 || { echo "ya hay una corrida larga en marcha (mira $DIR); espera a que termine o ciérrala con Q en la pantalla" >&2; exit 3; }
if pgrep -x dogma > /dev/null; then echo "ya hay un dogma corriendo y el receptor es uno solo: ciérralo primero (Q o Ctrl-C)" >&2; exit 3; fi

INICIO="$(date +%Y%m%dT%H%M%S)"
CSV="$DIR/$INICIO.csv"
LOG="$DIR/$INICIO.log"
./target/release/dogma --vueltas 0 --base "$HOME/dogma/dogma.db" "$@" > "$LOG" 2>&1 9>&- &
pid=$!
echo "segundos,rss_mb,anon_mb,archivo_mb,compartida_mb,hilos,descriptores,cpu_pct,temp_c" > "$CSV"
fin=$(awk -v h="$HORAS" 'BEGIN {printf "%d", h * 3600}')
t=0
sleep 30; t=30
while [ "$t" -lt "$fin" ] && kill -0 "$pid" 2>/dev/null; do
    awk -v t="$t" -v fd="$(ls "/proc/$pid/fd" 2>/dev/null | wc -l)" -v cpu="$(ps -o %cpu= -p "$pid" | tr -d ' ')" \
        -v temp="$(vcgencmd measure_temp 2>/dev/null | sed 's/[^0-9.]//g')" '
        /^VmRSS/ {rss=$2} /^RssAnon/ {anon=$2} /^RssFile/ {arch=$2} /^RssShmem/ {sh=$2} /^Threads/ {hilos=$2}
        END {printf "%d,%.1f,%.1f,%.1f,%.1f,%d,%d,%s,%s\n", t, rss/1024, anon/1024, arch/1024, sh/1024, hilos, fd, cpu, temp}' "/proc/$pid/status" >> "$CSV"
    sleep "$PERIODO"; t=$((t + PERIODO))
done
if kill -0 "$pid" 2>/dev/null; then
    kill -INT "$pid"
    wait "$pid"; echo "# fin: se cumplieron $HORAS h; dogma salió con rc=$?" >> "$CSV"
else
    wait "$pid"; echo "# fin: dogma terminó antes de tiempo, a los ~${t} s, con rc=$? (¿Q en la pantalla? mira $LOG)" >> "$CSV"
fi
echo "$CSV"
