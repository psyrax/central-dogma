#!/bin/sh
# Sonda de Bluetooth LE de central-dogma: escaneo PASIVO (no pide respuesta a nadie) y btmon.
# No consulta, no empareja, no conecta. Solo usa el adaptador USB indicado; el interno no se toca.
# Uso: sudo -n sondas/ble.sh [idVendor:idProduct]
# Termina cuando se le cierra la entrada estándar. Al salir baja el adaptador y lo deja bloqueado
# por rfkill si así estaba.
ID=${1:-10d7:b012}
PATH=$PATH:/usr/sbin:/sbin

if [ "$(id -u)" != 0 ]; then
    echo "ble: necesita root. Córrela con: sudo -n sondas/ble.sh $ID" >&2
    exit 2
fi
for programa in btmon hcitool hciconfig rfkill; do
    command -v $programa >/dev/null || { echo "ble: falta $programa. Instala: sudo apt-get install bluez rfkill" >&2; exit 2; }
done

# El índice hciN cambia entre reinicios: se busca por el id USB.
HCI=
for h in /sys/class/bluetooth/hci*; do
    [ "$(cat "$h/device/../idVendor" 2>/dev/null):$(cat "$h/device/../idProduct" 2>/dev/null)" = "$ID" ] && HCI=${h##*/}
done
if [ -z "$HCI" ]; then
    echo "ble: no está el adaptador Bluetooth USB $ID. Conéctalo (lsusb) o pasa otro id: sondas/ble.sh vvvv:pppp" >&2
    exit 2
fi
RF=$(cat /sys/class/bluetooth/$HCI/rfkill*/index 2>/dev/null | head -1)
BLOQUEADO=$(cat /sys/class/bluetooth/$HCI/rfkill*/soft 2>/dev/null | head -1)

limpiar() {
    trap '' TERM INT HUP
    # Con INT, hcitool apaga el escaneo antes de salir.
    [ -n "$ESCANEO" ] && kill -INT $ESCANEO 2>/dev/null
    [ -n "$MONITOR" ] && kill $MONITOR 2>/dev/null
    [ -n "$VIGIA" ] && kill $VIGIA 2>/dev/null
    sleep 0.3
    hciconfig $HCI down 2>/dev/null
    [ "$BLOQUEADO" = 1 ] && [ -n "$RF" ] && rfkill block "$RF"
}

# Una sola sonda de ble a la vez: dos se pisarían el radio. El candado es el propio guion, abierto
# solo para leer: no se crea ni se trunca nada en un directorio compartido (esto puede correr como root).
exec 9<"$0"
if ! flock -n 9; then
    echo "ble: ya hay otra sonda de ble corriendo (¿otro dogma abierto?). Ciérrala primero: pgrep -af sondas/ble.sh" >&2
    exit 2
fi
exec 3<&0
( cat <&3; kill -TERM $$ ) >/dev/null 2>&1 &
VIGIA=$!
trap 'limpiar; exit 0' TERM INT HUP

[ -n "$RF" ] && rfkill unblock "$RF"
if ! hciconfig $HCI up; then
    echo "ble: no se pudo levantar $HCI ($ID). Revisa: rfkill list; dmesg | tail" >&2
    limpiar
    exit 1
fi
hciconfig $HCI noscan 2>/dev/null     # ni visible ni conectable

stdbuf -oL btmon -i $HCI &
MONITOR=$!
sleep 0.5
hcitool -i $HCI lescan --passive --duplicates >/dev/null &
ESCANEO=$!
sleep 1
if ! kill -0 $ESCANEO 2>/dev/null; then
    echo "ble: el escaneo pasivo no arrancó en $HCI. ¿Otro programa está escaneando? Revisa: bluetoothctl show" >&2
    limpiar
    exit 1
fi
wait $MONITOR
limpiar
echo "ble: btmon se cerró en $HCI (¿se desconectó el adaptador?)" >&2
exit 1
