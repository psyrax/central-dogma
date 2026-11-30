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
exec 3<&0
( cat <&3; kill -TERM $$ ) >/dev/null 2>&1 &
VIGIA=$!
cat "$DEV" &
LECTOR=$!
trap 'kill $LECTOR $VIGIA 2>/dev/null; exit 0' TERM INT HUP
wait $LECTOR
kill $VIGIA 2>/dev/null
echo "gps: $DEV dejó de entregar datos (¿se desconectó el GPS?)" >&2
exit 1
