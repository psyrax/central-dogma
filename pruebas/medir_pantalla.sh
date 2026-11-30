#!/bin/sh
# Mide lo que cuesta la pantalla: corre dogma N segundos con y sin ella y anota CPU, memoria y
# consumo de la placa. Uso (en la Pi, desde la carpeta del repo): sh pruebas/medir_pantalla.sh [segundos] [opciones de dogma]
# No transmite nada: es el mismo barrido de siempre. Deja la base en ~/dogma/dogma.db.
set -u
SEG="${1:-600}"
[ $# -gt 0 ] && shift   # lo que siga son opciones para dogma
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
[ -x ./target/release/dogma ] || { echo "falta ./target/release/dogma: compila con cargo build --release --features soapy,pantalla" >&2; exit 2; }

watts() { vcgencmd pmic_read_adc | awk '{split($2,a,"="); v=a[2]+0; n=$1; if (n ~ /_A$/) {sub(/_A$/,"",n); A[n]=v} else {sub(/_V$/,"",n); V[n]=v}} END {for (k in A) w+=A[k]*V[k]; printf "%.2f", w}'; }

medir() { # $1 = etiqueta, resto = opciones de dogma
    etiqueta="$1"; shift
    ./target/release/dogma --vueltas 0 --base "$HOME/dogma/dogma.db" "$@" > "/tmp/medir-$etiqueta.txt" 2>&1 &
    pid=$!
    sleep 15
    t=15
    while [ "$t" -lt "$SEG" ] && kill -0 "$pid" 2>/dev/null; do
        echo "$etiqueta t=${t}s cpu=$(ps -o %cpu= -p "$pid" | tr -d ' ')% rss=$(awk '/VmRSS/ {printf "%.0f", $2/1024}' "/proc/$pid/status")MB placa=$(watts)W temp=$(vcgencmd measure_temp | cut -d= -f2)"
        sleep 30; t=$((t + 30))
    done
    kill -INT "$pid" 2>/dev/null
    wait "$pid"; echo "$etiqueta salida rc=$?"
}

echo "reposo placa=$(watts)W"
medir pantalla "$@"
sleep 5
medir sin-pantalla --sin-pantalla "$@"
