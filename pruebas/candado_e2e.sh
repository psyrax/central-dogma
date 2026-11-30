#!/bin/sh
# Prueba de punta a punta de dogma-candado con un teclado virtual (no toca el teclado real).
# Uso, en la Pi y desde la carpeta del repo:  sh pruebas/candado_e2e.sh
# Necesita sudo sin contraseña (para /dev/uinput). Sale con 0 si todo pasó.
NOMBRE="Teclado virtual de prueba"
BIN=./target/release/dogma-candado
T=$(mktemp -d)
FALLAS=0
F24=194   # una tecla que el escritorio no usa: es lo único que se «teclea» de verdad

limpiar() {
    exec 7>&- 2>/dev/null
    [ -n "$CANDADO" ] && kill "$CANDADO" 2>/dev/null
    sudo pkill -f "teclado_virtual.py $NOMBRE" 2>/dev/null
    rm -rf "$T"
}
trap limpiar EXIT

comprobar() { # comprobar <descripción> <obtenido> <esperado>
    if [ "$2" = "$3" ]; then echo "  ok    $1"; else echo "  FALLA $1: salió «$2», se esperaba «$3»"; FALLAS=$((FALLAS + 1)); fi
}
manda() { echo "$*" >&7; }
toques_vistos() { # cuántas pulsaciones le llegan a otro lector mientras se dan 3 toques
    python3 pruebas/lector.py "$NODO" 1.2 > "$T/vistas" &
    L=$!
    sleep 0.3; manda "toque $F24"; manda "toque $F24"; manda "toque $F24"
    wait $L; cat "$T/vistas"
}
combinacion() { # sostiene Shift+Shift+Esc los segundos dados y suelta
    manda "baja 42"; manda "baja 54"; manda "baja 1"; sleep "$1"; manda "sube 1"; manda "sube 54"; manda "sube 42"; sleep 0.4
}

mkfifo "$T/entrada"
sudo python3 pruebas/teclado_virtual.py "$NOMBRE" < "$T/entrada" > "$T/tv.out" 2>&1 &
exec 7> "$T/entrada"
for i in 1 2 3 4 5 6 7 8 9 10; do grep -q listo "$T/tv.out" 2>/dev/null && break; sleep 0.3; done
NODO=
for d in /sys/class/input/event*; do [ "$(cat "$d/device/name")" = "$NOMBRE" ] && NODO=/dev/input/${d##*/}; done
[ -n "$NODO" ] || { echo "no se creó el teclado virtual: $(cat "$T/tv.out")"; exit 2; }
echo "teclado virtual en $NODO"

$BIN correr --dispositivo "$NOMBRE" --al-bloquear "echo B >> $T/avisos" --al-desbloquear "echo L >> $T/avisos" 2> "$T/candado.err" &
CANDADO=$!
sleep 0.5

comprobar "arranca libre" "$($BIN estado)" "libre"
comprobar "libre: las teclas llegan a otro lector" "$(toques_vistos)" "3"
combinacion 1.0
comprobar "combinación soltada antes de tiempo no bloquea" "$($BIN estado)" "libre"
combinacion 1.8
comprobar "combinación sostenida 1.8 s bloquea" "$($BIN estado)" "bloqueado"
comprobar "bloqueado: a otro lector no le llega nada" "$(toques_vistos)" "0"
manda "baja 42"; manda "baja 1"; sleep 2.2; manda "sube 1"; manda "sube 42"; sleep 0.3
comprobar "dos de las tres teclas no desbloquean" "$($BIN estado)" "bloqueado"
manda "baja 42"; manda "baja 54"; manda "baja 1"; manda "baja 30"; sleep 2.2; manda "sube 30"; manda "sube 1"; manda "sube 54"; manda "sube 42"; sleep 0.3
comprobar "la combinación con una tecla de más no desbloquea" "$($BIN estado)" "bloqueado"
combinacion 1.8
comprobar "la combinación desbloquea" "$($BIN estado)" "libre"
comprobar "libre otra vez: las teclas llegan" "$(toques_vistos)" "3"
comprobar "el indicador: libre al arrancar, luego bloqueado y libre" "$(tr -d '\n' < "$T/avisos")" "LBL"

comprobar "bloquear por comando" "$($BIN bloquear)" "bloqueado"
$BIN estado > /dev/null; comprobar "estado bloqueado da código 10" "$?" "10"
comprobar "desbloquear por comando" "$($BIN desbloquear)" "libre"
manda "baja $F24"; $BIN bloquear > "$T/b.out" 2> "$T/b.err"
comprobar "con una tecla apretada, bloquear espera (código 1)" "$?" "1"
comprobar "y mientras tanto sigue libre" "$($BIN estado)" "libre"
manda "sube $F24"; sleep 0.4
comprobar "se bloquea al soltarla" "$($BIN estado)" "bloqueado"

$BIN correr --dispositivo "$NOMBRE" 2> "$T/otro.err"
comprobar "un segundo seguro se niega" "$(grep -c 'ya hay otro' "$T/otro.err")" "1"

kill -9 "$CANDADO"; sleep 0.3
comprobar "si el seguro muere bloqueado, el kernel suelta el teclado" "$(toques_vistos)" "3"
$BIN estado > "$T/e.out" 2>/dev/null; comprobar "sin servicio: código 3" "$?" "3"
comprobar "sin servicio: dice libre" "$(cat "$T/e.out")" "libre (sin servicio)"
$BIN bloquear 2> "$T/s.err"; comprobar "bloquear sin servicio dice cómo arrancarlo" "$(grep -c 'systemctl --user start' "$T/s.err")" "1"
CANDADO=

$BIN correr --dispositivo "Teclado que no existe" 2> "$T/n.err"
comprobar "dispositivo inexistente: lista los que hay" "$(grep -c "$NOMBRE" "$T/n.err")" "1"
$BIN correr --combinacion ESC 2> "$T/c.err"
comprobar "combinación de una tecla se rechaza" "$(grep -c 'al menos dos' "$T/c.err")" "1"

# Al terminar con SIGTERM estando bloqueado, corre el indicador de «libre».
rm -f "$T/avisos"
$BIN correr --dispositivo "$NOMBRE" --bloqueado --al-bloquear "echo B >> $T/avisos" --al-desbloquear "echo L >> $T/avisos" 2>> "$T/candado.err" &
CANDADO=$!
sleep 0.6
comprobar "--bloqueado arranca bloqueado" "$($BIN estado)" "bloqueado"
kill -TERM "$CANDADO"; wait "$CANDADO"; comprobar "SIGTERM sale limpio" "$?" "0"
CANDADO=
comprobar "al salir bloqueado deja el indicador en libre" "$(tr -d '\n' < "$T/avisos")" "BL"
comprobar "y el teclado libre" "$(toques_vistos)" "3"

echo; [ "$FALLAS" = 0 ] && echo "TODO PASÓ" || { echo "$FALLAS FALLAS"; echo "--- candado.err"; cat "$T/candado.err"; }
exit "$FALLAS"
