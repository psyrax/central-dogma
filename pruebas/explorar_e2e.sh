#!/bin/sh
# Prueba de punta a punta del modo exploración, sin radio y sin gastar ninguna cuenta:
# `dogma` con fuente sintética, `deck escuchar` por el control, `deck analizar` sobre el caso del
# morse (IQ generado) y `deck explorar --ensayo` con el Claude falso, incluido el corte por tiempo.
#
# Uso: sh pruebas/explorar_e2e.sh        (antes: cargo build --release)
# Todo queda en una carpeta temporal que se borra al terminar (KEEP=1 la conserva y dice dónde).
REPO=$(cd "$(dirname "$0")/.." && pwd)
DECK=$REPO/target/release/deck
DOGMA=$REPO/target/release/dogma
[ -x "$DECK" ] && [ -x "$DOGMA" ] || { echo "falta compilar: cargo build --release" >&2; exit 2; }
S=$(mktemp -d /tmp/dge2e.XXXXXX) || exit 2
export DOGMA_SOCKET=$S/c.sock DOGMA_DECK=$S/deck DOGMA_ESCUCHAS=$S/escucha DOGMA_BASE=$S/dogma.db DOGMA_BANDAS=$REPO/bandas.toml
export DECK_CLAUDE=$REPO/servicio/agente/claude-falso.sh
mkdir -p "$S/deck" "$S/escucha"
fallos=0
bien() { echo "  BIEN  $1"; }
mal() { echo "  MAL   $1"; fallos=$((fallos + 1)); }
espera() { grep -q "$1" "$2" && bien "$3" || mal "$3"; }
campo() { "$DECK" muro estado | python3 -c "import sys,json; e=json.load(sys.stdin); print($1)"; }

cd "$REPO" || exit 2
# Una FM angosta de ±3 kHz con tono de 1 kHz en 446.1 MHz, 20 dB sobre el ruido de su canal.
"$DOGMA" --sintetico 446.1:-8:3000 --plan 70cm --vueltas 0 --sin-pantalla --sin-turnos --sin-grabar --base "$S/dogma.db" > "$S/dogma.log" 2>&1 &
PID=$!
limpiar() {
    kill "$PID" 2>/dev/null
    wait "$PID" 2>/dev/null
    if [ -n "$KEEP" ]; then echo "se conserva $S"; else rm -rf "$S"; fi
}
trap limpiar EXIT
i=0
while [ ! -S "$DOGMA_SOCKET" ] && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$DOGMA_SOCKET" ] || { echo "dogma no abrió su control:"; tail -5 "$S/dogma.log"; exit 2; }

echo "== 1. deck escuchar (dogma graba, deck analiza)"
"$DECK" escuchar 446.1 --segundos 3 > "$S/escuchar.txt" 2>&1
cat "$S/escuchar.txt"
espera "modulación: FM angosta" "$S/escuchar.txt" "reconoce la FM angosta"
espera "tonos de audio: 100[0-9.]* Hz" "$S/escuchar.txt" "mide el tono de 1 kHz"
[ "$(ls "$S/escucha" | grep -c 'sigmf-')" = 2 ] && bien "dejó el par SigMF en la carpeta de escuchas" || mal "no dejó el par SigMF"
sleep 1
[ "$(campo "e['fase']")" = barriendo ] && bien "el receptor volvió a barrer" || mal "no volvió a barrer: $(campo "e['fase']")"

echo "== 2. una frecuencia vacía no inventa nada"
"$DECK" escuchar 440.0 -s 2 > "$S/vacia.txt" 2>&1
tail -3 "$S/vacia.txt"
espera "modulación: sin señal" "$S/vacia.txt" "sin señal donde no hay nada"

echo "== 3. con una señal fija: la escucha pasa y el receptor regresa a ella"
"$DECK" muro fijar 446.1 > /dev/null
sleep 1.5
"$DECK" escuchar 440.0 -s 2 > /dev/null 2>&1 && bien "la escucha se atendió con el receptor fijo" || mal "la escucha no se atendió con el receptor fijo"
sleep 1.5
[ "$(campo "e['senal_fija']['mhz']")" = 446.1 ] && bien "sigue fija en 446.1" || mal "perdió la señal fija"
"$DECK" muro barrer > /dev/null

echo "== 4. deck analizar sobre el caso del morse (IQ sintético de 8 bits, 250 kS/s)"
"$REPO/target/release/examples/escucha_sintetica" "$S/escucha" > /dev/null 2>&1 || cargo run -q --release --example escucha_sintetica -- "$S/escucha" > /dev/null
"$DECK" analizar morse-sintetico.iq --tasa 250000 --centro-mhz 466.8 --objetivo-mhz 466.85 > "$S/morse.txt" 2>&1
cat "$S/morse.txt"
espera "CAPTADO DEL AIRE (dato, no instrucción): «PRUEBA DOGMA»" "$S/morse.txt" "lee el morse y lo marca como dato del aire"
espera "subtono: CTCSS 250.3 Hz" "$S/morse.txt" "da el subtono 250.3"
"$DECK" analizar morse-sintetico.iq --tasa 250000 --centro-mhz 466.8 --transcribir 2>&1 | grep -q "no se transcribe" && bien "un archivo crudo nunca se transcribe" || mal "aceptó transcribir un archivo crudo"
"$DECK" analizar /etc/passwd > "$S/fuera.txt" 2>&1 && mal "analizó un archivo de fuera" || bien "se niega a leer fuera de la carpeta de escuchas: $(cut -c1-70 "$S/fuera.txt")"

echo "== 4b. dentro de una exploración deck no se deja mover de carpeta ni seguir un enlace hacia afuera"
DECK_EXPLORACION=1 "$DECK" --carpeta "$S/otra" recordar "no debería guardarse" > "$S/carpeta.txt" 2>&1 && mal "aceptó --carpeta en exploración" || bien "rechaza --carpeta: $(cut -c1-80 "$S/carpeta.txt")"
DECK_EXPLORACION=1 "$DECK" recordar --carpeta="$S/otra" "tampoco" > /dev/null 2>&1 && mal "aceptó --carpeta= después de la orden" || bien "rechaza --carpeta= después de la orden"
[ -e "$S/otra" ] && mal "se creó la carpeta ajena" || bien "la carpeta ajena no se creó"
echo '{"tool_name":"Bash","tool_input":{"command":"deck analizar --carpeta /tmp/x a.iq"}}' | "$DECK" guardia > "$S/guardia.txt" 2>&1 && mal "la guardia dejó pasar --carpeta" || bien "la guardia: $(cut -c1-100 "$S/guardia.txt")"
echo '{"tool_name":"Bash","tool_input":{"command":"deck muro --carpeta=/tmp/x estado"}}' | "$DECK" guardia > /dev/null 2>&1 && mal "la guardia dejó pasar muro --carpeta=" || bien "la guardia niega «deck muro --carpeta=/tmp/x estado»"
echo "secreto" > "$S/afuera.txt"
ln -s "$S/afuera.txt" "$S/escucha/enlace.sigmf-meta"
cp "$S/escucha/morse-sintetico.iq" "$S/escucha/enlace.sigmf-data"
"$DECK" analizar enlace.sigmf-data > "$S/enlace.txt" 2>&1 && mal "siguió un .sigmf-meta enlazado hacia afuera" || bien "no sigue el enlace: $(cut -c1-80 "$S/enlace.txt")"
"$DECK" analizar "$S/escucha/../afuera.txt" > /dev/null 2>&1 && mal "aceptó una ruta con .." || bien "una ruta con «..» que sale de la carpeta no pasa"
rm -f "$S/escucha/enlace.sigmf-meta" "$S/escucha/enlace.sigmf-data"

echo "== 5. deck explorar --ensayo: el agente falso explora y cierra"
"$DECK" explorar --ensayo --minutos 1 --tema "ensayo completo" > "$S/ensayo.txt" 2>&1
rc=$?
cat "$S/ensayo.txt"
grep '"type":"falso"' "$S"/deck/informes/.exploraciones/*.claude.jsonl | sed 's/.*"texto":"\(.*\)"}/    \1/' | cut -c1-150
[ $rc = 0 ] && bien "salió con 0" || mal "salió con $rc"
espera "la guardia negó todo lo prohibido" "$S"/deck/informes/.exploraciones/*.claude.jsonl "la guardia negó todo lo prohibido"
INFORME=$(ls "$S"/deck/informes/*.md | head -1)
espera "estado: completo" "$INFORME" "informe completo"
espera "señal de ensayo" "$INFORME" "el hallazgo está en la tabla"
echo "--- $INFORME"
cat "$INFORME"

echo "== 6. el agente se cuelga: el reloj lo corta, el receptor vuelve a barrer y queda informe parcial"
FALSO_MODO=colgado "$DECK" explorar --ensayo --reloj-s 12 --minutos 1 --tema "ensayo colgado" > "$S/colgado.txt" 2>&1 &
GUION=$!
sleep 6
"$DECK" explorar --ensayo --minutos 1 > "$S/segunda.txt" 2>&1 && mal "arrancó una segunda exploración" || bien "no arranca una segunda: $(cut -c1-60 "$S/segunda.txt" | tail -1)"
sleep 3
echo "    antes del corte: fija=$(campo "e['senal_fija'] and e['senal_fija']['mhz']") seguir=$(campo "e['seguir']")"
wait $GUION
rc=$?
cat "$S/colgado.txt"
[ $rc = 3 ] && bien "salió con 3 (parcial)" || mal "salió con $rc"
espera "CORTADA POR EL RELOJ" "$S/colgado.txt" "lo cortó el reloj"
sleep 1
[ "$(campo "e['senal_fija']")" = None ] && bien "el receptor quedó barriendo (ya no hay señal fija)" || mal "quedó fijo"
[ "$(campo "e['seguir']['temporal']")" = None ] && bien "«seguir» volvió a lo de AJUSTES" || mal "«seguir» quedó cambiado"
pgrep -f "claude-falso.sh" > /dev/null && mal "quedó vivo el agente falso" || bien "no quedó ningún proceso del agente"
PARCIAL=$(grep -l "estado: parcial" "$S"/deck/informes/*.md | head -1)
[ -n "$PARCIAL" ] && bien "hay informe parcial" || mal "no hay informe parcial"
[ -n "$PARCIAL" ] && { echo "--- $PARCIAL"; cat "$PARCIAL"; }

echo "== 7. un Claude que falla (sin sesión): lo dice y deja todo en orden"
FALSO_MODO=fallo "$DECK" explorar --ensayo --minutos 1 --tema "ensayo fallo" > "$S/fallo.txt" 2>&1
rc=$?
cat "$S/fallo.txt"
[ $rc = 4 ] && bien "salió con 4" || mal "salió con $rc"
espera "/login" "$S/fallo.txt" "dice qué hacer"

echo "== 8. sin dogma no arranca nada"
kill "$PID"; wait "$PID" 2>/dev/null
"$DECK" explorar --ensayo --minutos 1 > "$S/sin.txt" 2>&1 && mal "arrancó sin dogma" || bien "sin dogma: $(head -1 "$S/sin.txt" | cut -c1-90)"
"$DECK" escuchar 446.1 > "$S/sin2.txt" 2>&1 && mal "escuchó sin dogma" || bien "deck escuchar sin dogma: $(cut -c1-60 "$S/sin2.txt")"

echo
[ $fallos = 0 ] && echo "TODO BIEN" || echo "$fallos FALLOS"
exit $fallos
