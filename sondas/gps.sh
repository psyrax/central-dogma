#!/bin/sh
# Sonda de GPS de central-dogma: imprime las tramas NMEA del receptor. Solo lee.
# Uso: sondas/gps.sh [dispositivo]
# Termina cuando se le cierra la entrada estándar (así la apaga dogma) o si el GPS se desconecta.
DEV=${1:-/dev/serial/by-id/usb-u-blox_AG_-_www.u-blox.com_u-blox_GNSS_receiver-if00}

if [ ! -c "$DEV" ]; then
    echo "gps: no existe $DEV. Conecta el GPS u-blox (lsusb debe mostrar 1546:01a8) o pasa la ruta: sondas/gps.sh /dev/ttyACM0" >&2
    exit 2
fi
if ! stty -F "$DEV" raw -echo 2>/dev/null; then
    echo "gps: sin permiso sobre $DEV. Agrega tu usuario al grupo dialout: sudo usermod -aG dialout \$USER (y vuelve a entrar)" >&2
    exit 2
fi

# Una sola sonda de gps a la vez: dos se pisarían el radio. El candado es el propio guion, abierto
# solo para leer: no se crea ni se trunca nada en un directorio compartido (esto puede correr como root).
exec 9<"$0"
if ! flock -n 9; then
    echo "gps: ya hay otra sonda de gps corriendo (¿otro dogma abierto?). Ciérrala primero: pgrep -af sondas/gps.sh" >&2
    exit 2
fi
# Ayuda de arranque para los GPS de MediaTek por puerto serie (el HAT de Adafruit): sin pila de
# respaldo arrancan en frío y creyendo que es 1980. Con la hora del sistema (solo si la red ya la
# puso) y, si existe, una posición aproximada en ~/dogma/gps-ayuda.txt («lat lon alt», a nivel de
# ciudad basta), el primer fix llega antes. Son tramas PMTK: un GPS de otra marca las ignora.
case "$DEV" in
    /dev/serial0|/dev/ttyS*|/dev/ttyAMA*)
        if [ "${DOGMA_GPS_AYUDA:-si}" = si ] && command -v python3 >/dev/null 2>&1 \
            && [ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" = yes ]; then
            python3 - "$DEV" "${DOGMA_GPS_AYUDA_ARCHIVO:-$HOME/dogma/gps-ayuda.txt}" <<'AYUDA' 2>/dev/null || true
import sys, os, datetime
def trama(c):
    x = 0
    for ch in c: x ^= ord(ch)
    return ("$%s*%02X\r\n" % (c, x)).encode()
u = datetime.datetime.now(datetime.timezone.utc)
hora = "%d,%d,%d,%d,%d,%d" % (u.year, u.month, u.day, u.hour, u.minute, u.second)
fd = os.open(sys.argv[1], os.O_WRONLY | os.O_NOCTTY)
os.write(fd, trama("PMTK740," + hora))
try:
    lat, lon, alt = [float(v) for v in open(sys.argv[2]).read().split()[:3]]
    if -90 <= lat <= 90 and -180 <= lon <= 180 and -500 <= alt <= 9000:
        os.write(fd, trama("PMTK741,%.2f,%.2f,%.0f,%s" % (lat, lon, alt, hora)))
except Exception:
    pass
os.close(fd)
AYUDA
        fi ;;
esac
exec 3<&0
( cat <&3; kill -TERM $$ ) >/dev/null 2>&1 &
VIGIA=$!
cat "$DEV" &
LECTOR=$!
# Ya con el lector abierto, se le pregunta al MediaTek qué módulo y firmware es (PMTK605; contesta
# con una trama PMTK705 que dogma muestra en POSICIÓN). Un GPS de otra marca lo ignora.
case "$DEV" in
    /dev/serial0|/dev/ttyS*|/dev/ttyAMA*)
        if [ "${DOGMA_GPS_AYUDA:-si}" = si ]; then
            ( sleep 1; printf '$PMTK605*31\r\n' >"$DEV" ) 2>/dev/null &
        fi ;;
esac
trap 'kill $LECTOR $VIGIA 2>/dev/null; exit 0' TERM INT HUP
wait $LECTOR
kill $VIGIA 2>/dev/null
echo "gps: $DEV dejó de entregar datos (¿se desconectó el GPS?)" >&2
exit 1
