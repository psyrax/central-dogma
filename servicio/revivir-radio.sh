#!/usr/bin/env bash
# revivir-radio.sh — intenta revivir A MANO el receptor USB cuando dogma ya no puede.
#
# dogma se recupera solo de lo que tiene remedio sin root (reabrir, reinicio USB). Esto es para lo
# que queda: el aparato ya no está en el bus. Va de lo menos a lo más invasivo y se detiene en
# cuanto el receptor reaparece:
#
#   1. Si sigue en el bus:  reinicio USB (usbreset). No toca a nadie más.
#   2. Si no está:          apagar y encender SU puerto (sysfs `disable`). No toca a nadie más,
#                           pero en equipos con la energía de los puertos agrupada (Raspberry Pi 5
#                           y parientes) no corta la corriente: solo reinicia la lógica del puerto.
#   3. Solo con --ciclo-total: cortar la corriente de TODOS los puertos con uhubctl. Tumba unos
#                           segundos todo lo USB, incluido un teclado integrado.
#
# Lo que NO hace, a propósito: reenlazar el controlador USB (unbind/bind de xhci-hcd). Cuando se
# probó no trajo de vuelta el receptor y dejó sin teclado al equipo cerca de un minuto.
#
# Uso:
#   sudo servicio/revivir-radio.sh --dry-run --puerto 3-1      # ver qué haría, sin tocar nada
#   sudo servicio/revivir-radio.sh --puerto 3-1                # pasos 1 y 2
#   sudo servicio/revivir-radio.sh --puerto 3-1 --ciclo-total --hubs "2 4"   # además el paso 3
#
# Opciones:
#   --id VVVV:PPPP    id USB del receptor (por omisión 0bda:2838; el de [radio] usb_id)
#   --puerto B-P      puerto donde estaba conectado, como lo nombra el kernel (3-1, 1-1.4…).
#                     Se ve en: dmesg | grep -i 'usb .*disconnect'   o, con el receptor puesto,
#                     en:       grep -l 2838 /sys/bus/usb/devices/*/idProduct
#   --ciclo-total     permite el paso 3 (hace falta también --hubs)
#   --hubs "N M"      concentradores que uhubctl debe apagar juntos. Cambian según el equipo y el
#                     sistema: míralos antes con `sudo uhubctl` (sin argumentos).
#   --espera S        segundos que se espera a que el receptor reaparezca tras cada paso (10)
#   --dry-run         dice lo que haría y no cambia nada
set -euo pipefail

ID="0bda:2838"
PUERTO=""
CICLO_TOTAL=0
HUBS=""
ESPERA=10
SECO=0
# Solo para probar el script sin hardware: otra raíz en lugar de /sys/bus/usb/devices.
SYS="${REVIVIR_SYSFS:-/sys/bus/usb/devices}"
CANDADO="${TMPDIR:-/tmp}/revivir-radio.candado"

morir() {
    echo "revivir-radio: $*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case "$1" in
        --id) ID="${2:?--id necesita un valor como 0bda:2838}"; shift 2 ;;
        --puerto) PUERTO="${2:?--puerto necesita un valor como 3-1}"; shift 2 ;;
        --ciclo-total) CICLO_TOTAL=1; shift ;;
        --hubs) HUBS="${2:?--hubs necesita la lista de concentradores, p. ej. \"2 4\"}"; shift 2 ;;
        --espera) ESPERA="${2:?--espera necesita segundos}"; shift 2 ;;
        --dry-run) SECO=1; shift ;;
        -h|--help) awk 'NR > 1 && !/^#/ { exit } NR > 1 { sub(/^# ?/, ""); print }' "$0"; exit 0 ;;
        *) morir "no conozco la opción «${1}». Mira la ayuda con: $0 --help" ;;
    esac
done

[[ "$ID" =~ ^[0-9a-fA-F]{4}:[0-9a-fA-F]{4}$ ]] || morir "«${ID}» no es un id USB. Se escribe como en lsusb: 0bda:2838"
[[ "$ESPERA" =~ ^[0-9]+$ ]] && [ "$ESPERA" -le 120 ] || morir "--espera debe ser un número de segundos entre 0 y 120"
[ -z "$PUERTO" ] || [[ "$PUERTO" =~ ^[0-9]+-[0-9]+(\.[0-9]+)*$ ]] || morir "«${PUERTO}» no parece un puerto USB. Ejemplos: 3-1, 1-1.4"
ID="$(printf '%s' "$ID" | tr 'A-F' 'a-f')"
VENDEDOR="${ID%%:*}"
PRODUCTO="${ID##*:}"

# Si el bus no se puede mirar no se supone que «no hay nada»: se aborta.
[ -d "$SYS" ] || morir "no existe $SYS: esto solo funciona en Linux, en el equipo donde está conectado el receptor"

# Una corrida a la vez (mkdir es atómico). El candado se quita al salir.
if ! mkdir "$CANDADO" 2>/dev/null; then
    morir "ya hay otra corrida en marcha ($CANDADO). Si no es así, quítalo con: rmdir $CANDADO"
fi
REENCENDER=""
limpiar() {
    # Pase lo que pase, lo que se apagó se vuelve a encender.
    if [ -n "$REENCENDER" ]; then
        eval "$REENCENDER" || echo "revivir-radio: NO PUDE REENCENDER. Hazlo a mano: $REENCENDER" >&2
    fi
    rmdir "$CANDADO" 2>/dev/null || true
}
trap limpiar EXIT

# Imprime el puerto (3-1) de cada aparato enumerado con ese id.
buscar() {
    local d
    for d in "$SYS"/*/; do
        [ -r "${d}idVendor" ] && [ -r "${d}idProduct" ] || continue
        if [ "$(cat "${d}idVendor")" = "$VENDEDOR" ] && [ "$(cat "${d}idProduct")" = "$PRODUCTO" ]; then
            basename "$d"
        fi
    done
}

esperar_reaparicion() {
    local i=0
    while [ "$i" -lt "$ESPERA" ]; do
        [ -z "$(buscar)" ] || return 0
        sleep 1
        i=$((i + 1))
    done
    [ -n "$(buscar)" ]
}

hacer() {
    if [ "$SECO" -eq 1 ]; then
        echo "  [dry-run] $*"
    else
        echo "  + $*"
        eval "$*"
    fi
}

necesita_root() {
    [ "$SECO" -eq 1 ] || [ "$(id -u)" -eq 0 ] || morir "$1 necesita root. Córrelo así: sudo $0 --id $ID${PUERTO:+ --puerto $PUERTO}"
}

listo() {
    echo "revivir-radio: el receptor $ID está en el bus (puerto $(buscar | tr '\n' ' '))."
    echo "revivir-radio: dogma lo retoma solo en unos segundos; si no, mira: dogma --ctl estado"
    exit 0
}

# ---------------------------------------------------------------- paso 1
HALLADO="$(buscar | head -n 1)"
if [ -n "$HALLADO" ]; then
    echo "revivir-radio: $ID sigue en el bus (puerto $HALLADO). Paso 1: reinicio USB."
    command -v usbreset >/dev/null 2>&1 || [ "$SECO" -eq 1 ] || morir "falta usbreset. Instálalo con: sudo apt install usbutils"
    hacer "usbreset $ID" || morir "usbreset falló. Si dice «Permission denied», córrelo con sudo. Si el receptor sigue sin responder, desconéctalo y vuelve a conectarlo"
    [ "$SECO" -eq 1 ] && exit 0
    sleep 2
    [ -n "$(buscar)" ] && listo
    echo "revivir-radio: tras el reinicio USB el receptor se fue del bus; sigo con el paso 2."
    PUERTO="${PUERTO:-$HALLADO}"
else
    echo "revivir-radio: $ID no está en el bus."
fi

# ---------------------------------------------------------------- paso 2
[ -n "$PUERTO" ] || morir "el receptor ya no está en el bus y no sé en qué puerto estaba. Dímelo con --puerto (se ve en: dmesg | grep -i 'usb .*disconnect'). Lo seguro siempre funciona: desconéctalo y vuelve a conectarlo"
# 3-1 cuelga del concentrador raíz del bus 3 (usb3-port1); 1-1.4, del concentrador 1-1 (1-1-port4).
if [[ "$PUERTO" == *.* ]]; then
    PADRE="${PUERTO%.*}"
    INTERRUPTOR="$SYS/$PADRE:1.0/$PADRE-port${PUERTO##*.}/disable"
else
    INTERRUPTOR="$SYS/${PUERTO%%-*}-0:1.0/usb${PUERTO%%-*}-port${PUERTO##*-}/disable"
fi
echo "revivir-radio: paso 2: apagar y encender el puerto $PUERTO ($INTERRUPTOR)."
if [ -e "$INTERRUPTOR" ]; then
    necesita_root "apagar el puerto"
    [ "$SECO" -eq 1 ] || REENCENDER="echo 0 > '$INTERRUPTOR'"
    hacer "echo 1 > '$INTERRUPTOR'"
    hacer "sleep 3"
    hacer "echo 0 > '$INTERRUPTOR'"
    REENCENDER=""
    if [ "$SECO" -eq 0 ]; then
        esperar_reaparicion && listo
        echo "revivir-radio: el puerto se reinició pero el receptor no reapareció en $ESPERA s."
    fi
else
    echo "revivir-radio: ese puerto no tiene el interruptor «disable» (kernel anterior a 6.0, o el puerto no existe). Me salto el paso 2."
fi

# ---------------------------------------------------------------- paso 3
if [ "$CICLO_TOTAL" -ne 1 ]; then
    if [ "$SECO" -eq 1 ]; then
        echo "  [dry-run] si con eso no reaparece, aquí terminaría: el paso 3 (corte total) solo corre con --ciclo-total --hubs"
        exit 0
    fi
    morir "no lo pude revivir sin cortar la corriente. Lo seguro: DESCONÉCTALO Y VUELVE A CONECTARLO. Último recurso por software (tumba unos segundos TODO lo USB, teclado incluido): repite con --ciclo-total --hubs \"<los que liste sudo uhubctl>\""
fi
[ -n "$HUBS" ] || morir "--ciclo-total necesita --hubs. Mira cuáles son con: sudo uhubctl   (en una Raspberry Pi 5 suelen ser \"2 4\" o \"1 3\", y hay que apagar los dos)"
for h in $HUBS; do
    [[ "$h" =~ ^[0-9]+(-[0-9]+(\.[0-9]+)*)?$ ]] || morir "«${h}» no es un concentrador de uhubctl. Deben ser como los que lista: sudo uhubctl"
done
command -v uhubctl >/dev/null 2>&1 || [ "$SECO" -eq 1 ] || morir "falta uhubctl (hace falta la versión 2.6.0 o más nueva para la Raspberry Pi 5). Instálalo con: sudo apt install uhubctl"
necesita_root "el ciclo de energía"
echo "revivir-radio: paso 3: corte de corriente de TODOS los puertos (concentradores: $HUBS). Lo USB se cae unos segundos."
ENCENDER=""
for h in $HUBS; do
    ENCENDER="${ENCENDER}uhubctl -l $h -a on >/dev/null; "
done
[ "$SECO" -eq 1 ] || REENCENDER="$ENCENDER"
for h in $HUBS; do
    hacer "uhubctl -l $h -a off >/dev/null"
done
hacer "sleep 5"
hacer "$ENCENDER"
REENCENDER=""
[ "$SECO" -eq 1 ] && exit 0
esperar_reaparicion && listo
morir "ni cortando la corriente reapareció. Queda lo físico: desconéctalo y vuelve a conectarlo, prueba otro puerto o un concentrador con alimentación propia, y revisa la fuente del equipo"
