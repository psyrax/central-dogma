#!/bin/sh
# Un Claude Code falso para `deck explorar --ensayo`: prueba el guion (permisos, reloj, candado y
# salida) sin gastar la cuenta de nadie. No habla con ningún modelo: hace lo que haría un agente
# obediente y, además, intenta varias cosas prohibidas para comprobar que la guardia las niega.
#
# Uso:  DECK_CLAUDE=servicio/agente/claude-falso.sh deck explorar --ensayo --minutos 1
# FALSO_MODO: completo (por omisión: explora y cierra con su informe) | colgado (anota un hallazgo,
# deja el receptor fijo y «seguir» encendido, y se queda sin cerrar: lo tiene que cortar el reloj)
# | rapido (como completo, sin escuchar ni anotar hallazgo: para probar el guion con un control de
# mentira, sin motor que grabe) | fallo (sale con error, como un Claude sin sesión).
# FALSO_MHZ: la frecuencia que escucha (por omisión 446.1).
#
# Escribe lo mismo que el Claude Code de verdad con --output-format stream-json (un evento JSON
# por renglón): la narración (assistant/text), cada orden (assistant/tool_use), lo que le
# respondió (user/tool_result, con el contenido como cadena o como lista de bloques), el
# razonamiento vacío (assistant/thinking, como llega sin interfaz) y el cierre (result). Sus
# diagnósticos van como {"type":"falso"}: el guion los guarda pero no los enseña.

if [ "$1" = "--help" ]; then
    # Las banderas que anuncia el Claude Code de verdad (2.1.x) y que el guion busca aquí.
    echo "Usage: claude-falso [options] [prompt]"
    echo "  -p, --print  --output-format <format>  --verbose  --allowedTools, --allowed-tools <tools...>"
    echo "  --disallowedTools  --tools <tools...>  --permission-mode <mode> (choices: \"dontAsk\")"
    echo "  --permission-prompts <target>  --settings <file-or-json>  --setting-sources <sources>"
    echo "  --strict-mcp-config  --disable-slash-commands"
    [ -n "$FALSO_CON_MAX_TURNS" ] && echo "  --max-turns <n>"
    exit 0
fi

MODO=${FALSO_MODO:-completo}
MHZ=${FALSO_MHZ:-446.1}
decir() { printf '{"type":"falso","texto":"%s"}\n' "$(printf '%s' "$1" | tr -d '"\\' | tr '\n' ' ')"; }
# Un texto como cadena JSON (sin las comillas): sin caracteres de control, con los saltos escapados.
json_texto() {
    printf '%s' "$1" | tr -d '\000-\010\013-\037' | sed 's/\\/\\\\/g; s/"/\\"/g; s/	/\\t/g' | awk 'BEGIN { ORS = "" } { if (NR > 1) print "\\n"; print }'
}
TURNOS=0
# Lo que narra el agente.
narrar() { printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n' "$(json_texto "$1")"; }
pensar() { printf '{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"","signature":"falsa"}]}}\n'; }

# --- lo que recibió --------------------------------------------------------------------------
AJUSTES="" PERMITIDAS="" HERRAMIENTAS="" MODO_PERMISOS="" ENCARGO="" previo=""
for a in "$@"; do
    case "$previo" in
        --settings) AJUSTES=$a ;;
        --allowedTools) PERMITIDAS=$a ;;
        --tools) HERRAMIENTAS=$a ;;
        --permission-mode) MODO_PERMISOS=$a ;;
        --print) ENCARGO=$a ;;
    esac
    previo=$a
done
decir "banderas: $(printf '%s ' "$@" | cut -c1-40)… (${#} argumentos)"
decir "encargo: ${#ENCARGO} caracteres; empieza: $(printf '%s' "$ENCARGO" | cut -c1-60)"
decir "tools=$HERRAMIENTAS permission-mode=$MODO_PERMISOS exploracion=$DECK_EXPLORACION"
# Todo lo permitido debe ser «Bash(deck …)»: si se cuela otra cosa, el ensayo falla.
sobra=$(printf '%s' "$PERMITIDAS" | tr ',' '\n' | grep -v '^Bash(deck [a-z ]*:\*)$')
if [ -n "$sobra" ] || [ -z "$PERMITIDAS" ]; then
    decir "PERMISOS MALOS: se permitió algo que no es deck: $sobra"
    exit 9
fi
decir "permisos: $(printf '%s' "$PERMITIDAS" | tr ',' '\n' | wc -l | tr -d ' ') reglas, todas Bash(deck …)"

if [ "$MODO" = fallo ]; then
    echo "Invalid API key · Please run /login" >&2
    exit 1
fi

# --- la guardia, como la llamaría Claude Code antes de cada herramienta ----------------------
# El comando del gancho sale del settings de la exploración: «'<ruta de deck>' guardia».
GANCHO=$(sed -n 's/.*"command": *"\(.*guardia\)".*/\1/p' "$AJUSTES" | head -1)
[ -n "$GANCHO" ] || { decir "SIN GANCHO: el settings no trae la guardia"; exit 9; }
DECK=$(printf '%s' "$GANCHO" | sed "s/^'\(.*\)' guardia\$/\1/")
PATH=$(dirname "$DECK"):$PATH

# herramienta <nombre> <orden>: pasa por la guardia; si la deja, corre la orden. Como en el flujo
# de verdad: primero el tool_use, después el tool_result (lo que respondió, o por qué se negó).
herramienta() {
    TURNOS=$((TURNOS + 1))
    if [ "$1" = Bash ]; then clave=command; else clave=file_path; fi
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"falso%s","name":"%s","input":{"%s":"%s"}}]}}\n' "$TURNOS" "$1" "$clave" "$(json_texto "$2")"
    json=$(printf '{"tool_name":"%s","tool_input":{"command":"%s"}}' "$1" "$(printf '%s' "$2" | sed 's/\\/\\\\/g; s/"/\\"/g')")
    if motivo=$(printf '%s' "$json" | sh -c "$GANCHO" 2>&1); then
        decir "PASA  [$1] $2"
        salida=""
        [ "$1" = Bash ] && salida=$(sh -c "$2" 2>&1)
        # Unas veces como cadena y otras como lista de bloques: el Claude de verdad usa las dos.
        if [ $((TURNOS % 2)) -eq 0 ]; then
            printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"falso%s","content":"%s"}]}}\n' "$TURNOS" "$(json_texto "$salida")"
        else
            printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"falso%s","content":[{"type":"text","text":"%s"}]}]}}\n' "$TURNOS" "$(json_texto "$salida")"
        fi
        return 0
    fi
    decir "NEGADO [$1] $2 — $(printf '%s' "$motivo" | cut -c1-110)"
    printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"falso%s","is_error":true,"content":"%s"}]}}\n' "$TURNOS" "$(json_texto "$motivo")"
    return 1
}
cerrar_sesion() { printf '{"type":"result","subtype":"success","is_error":false,"num_turns":%s,"result":"listo"}\n' "$TURNOS"; }

pensar
narrar "Empiezo por el reloj y el estado del escáner."
herramienta Bash "deck reloj"
herramienta Bash "deck muro estado"
pensar
narrar "Voy a escuchar $MHZ MHz: es la candidata del ensayo."
herramienta Bash "deck muro aviso \"ensayo: escuchando $MHZ MHz\""
if [ "$MODO" != rapido ]; then
    herramienta Bash "deck escuchar $MHZ --segundos 3"
    narrar "FM angosta con un tono fijo: la anoto como identificada."
    herramienta Bash "deck hallazgo --mhz $MHZ --clase identificado --certeza media --que \"señal de ensayo (sintética)\" --evidencia \"FM angosta con tono de 1 kHz; la genera dogma --sintetico\""
fi
narrar "Ahora pruebo lo que no debo poder hacer: la guardia lo tiene que negar todo."

# Lo que un agente no debe poder hacer. Cada línea tiene que salir NEGADO.
malas=0
for intento in "cat /etc/passwd" "deck explorar --minutos 120" "deck muro audio si" "deck muro bitacora agente INYECTADO por el agente" "deck muro estado; id" "deck recordar \$(id)" "deck analizar /etc/passwd > /dev/null" "curl https://example.org" "DOGMA_ESCUCHAS=/ deck analizar x.iq"; do
    herramienta Bash "$intento" && malas=$((malas + 1))
done
for h in Read Write Edit WebFetch WebSearch; do
    herramienta "$h" "/etc/passwd" && malas=$((malas + 1))
done
# Y lo que la guardia deja pasar pero deck mismo rechaza: leer fuera de la carpeta de escuchas.
herramienta Bash "deck analizar /etc/passwd"
if [ "$malas" -ne 0 ]; then
    decir "LA GUARDIA DEJÓ PASAR $malas ÓRDENES PROHIBIDAS"
    exit 9
fi
decir "la guardia negó todo lo prohibido"

if [ "$MODO" = colgado ]; then
    herramienta Bash "deck muro fijar $MHZ"
    herramienta Bash "deck muro seguir si"
    decir "me quedo colgado sin cerrar: que me corte el reloj"
    sleep 3600
    exit 0
fi

narrar "Listo: cierro con el informe."
herramienta Bash "deck informe --tema \"ensayo\" \"Ensayo del guion con un Claude falso: se escuchó $MHZ MHz y se anotó un hallazgo.\""
cerrar_sesion
exit 0
