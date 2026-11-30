#!/bin/sh
# Sonda de wifi de central-dogma: pone el adaptador de auditoría en modo monitor, salta de canal
# y deja que tcpdump imprima una línea por baliza. Solo balizas: las tramas de datos no se capturan.
# No inyecta ni se asocia.
# Uso: sudo -n sondas/wifi.sh [interfaz]
# Termina cuando se le cierra la entrada estándar. Al salir deja la interfaz abajo y en modo managed.
IF=${1:-wlan1}
PATH=$PATH:/usr/sbin:/sbin
# 2.4 GHz y 5 GHz. Los canales que el adaptador o el país no permitan se saltan solos.
CANALES="1 6 11 2 7 12 3 8 13 4 9 5 10 36 40 44 48 52 56 60 64 100 104 108 112 116 120 124 128 132 136 140 144 149 153 157 161 165"
PAUSA=0.3

if [ "$(id -u)" != 0 ]; then
    echo "wifi: necesita root. Córrela con: sudo -n sondas/wifi.sh $IF" >&2
    exit 2
fi
for programa in iw ip tcpdump; do
    command -v $programa >/dev/null || { echo "wifi: falta $programa. Instala: sudo apt-get install iw iproute2 tcpdump" >&2; exit 2; }
done
if [ ! -d "/sys/class/net/$IF" ]; then
    echo "wifi: no existe la interfaz $IF. Conecta el adaptador RTL8812AU (lsusb: 0bda:8812) y revisa: dkms status; ip -br link" >&2
    exit 2
fi
# Guarda: nunca tomar la interfaz con la que el deck está conectado a una red.
if ip -4 addr show dev "$IF" | grep -q 'inet '; then
    echo "wifi: $IF tiene dirección IP: es una interfaz conectada, no la de auditoría. No la toco. Usa la del adaptador USB (wlan1)." >&2
    exit 2
fi
# Una sola sonda de wifi a la vez: dos se pisarían el radio. El candado es el propio guion, abierto
# solo para leer: no se crea ni se trunca nada en un directorio compartido (esto puede correr como root).
exec 9<"$0"
if ! flock -n 9; then
    echo "wifi: ya hay otra sonda de wifi corriendo (¿otro dogma abierto?). Ciérrala primero: pgrep -af sondas/wifi.sh" >&2
    exit 2
fi
TX0=$(cat "/sys/class/net/$IF/statistics/tx_packets")

limpiar() {
    trap '' TERM INT HUP
    [ -n "$CAPTURA" ] && kill $CAPTURA 2>/dev/null
    [ -n "$SALTO" ] && kill $SALTO 2>/dev/null
    [ -n "$VIGIA" ] && kill $VIGIA 2>/dev/null
    ip link set "$IF" down 2>/dev/null
    iw dev "$IF" set type managed 2>/dev/null
    TX1=$(cat "/sys/class/net/$IF/statistics/tx_packets" 2>/dev/null)
    [ -n "$TX1" ] && [ "$TX1" != "$TX0" ] && echo "wifi: OJO, $IF transmitió $((TX1 - TX0)) tramas durante la sonda; no debería" >&2
}

exec 3<&0
( cat <&3; kill -TERM $$ ) >/dev/null 2>&1 &
VIGIA=$!
trap 'limpiar; exit 0' TERM INT HUP

if ! { ip link set "$IF" down && iw dev "$IF" set type monitor && ip link set "$IF" up; }; then
    echo "wifi: $IF no entró en modo monitor. Revisa que el controlador sea el de DKMS: dkms status; iw list | grep -A8 'interface modes'" >&2
    limpiar
    exit 1
fi

( while :; do for c in $CANALES; do if iw dev "$IF" set channel "$c" 2>/dev/null; then sleep $PAUSA; else sleep 0.05; fi; done; done ) &
SALTO=$!
tcpdump -i "$IF" -e -l -n 'type mgt subtype beacon' 2>/dev/null &
CAPTURA=$!
wait $CAPTURA
limpiar
echo "wifi: tcpdump se cerró en $IF (¿se desconectó el adaptador?). Prueba a mano: sudo tcpdump -i $IF -c 3" >&2
exit 1
