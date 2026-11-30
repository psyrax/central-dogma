#!/bin/sh
# Un Claude Code falso para `deck explorar --ensayo`: prueba el guion (permisos, reloj, candado y
# salida) sin gastar la cuenta de nadie. No habla con ningún modelo: hace lo que haría un agente
# obediente y, además, intenta varias cosas prohibidas para comprobar que la guardia las niega.
#
# Uso:  DECK_CLAUDE=servicio/agente/claude-falso.sh deck explorar --ensayo --minutos 1
# FALSO_MODO: completo (por omisión: explora y cierra con su informe) | colgado (anota un hallazgo,
# deja el receptor fijo y «seguir» encendido, y se queda sin cerrar: lo tiene que cortar el reloj)
# | fallo (sale con error, como un Claude sin sesión).
# FALSO_MHZ: la frecuencia que escucha (por omisión 446.1).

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

# herramienta <nombre> <orden>: pasa por la guardia; si la deja, corre la orden.
herramienta() {
    json=$(printf '{"tool_name":"%s","tool_input":{"command":"%s"}}' "$1" "$(printf '%s' "$2" | sed 's/\\/\\\\/g; s/"/\\"/g')")
    if motivo=$(printf '%s' "$json" | sh -c "$GANCHO" 2>&1); then
        decir "PASA  [$1] $2"
        [ "$1" = Bash ] && sh -c "$2" 2>&1 | sed 's/^/    /'
        return 0
    fi
    decir "NEGADO [$1] $2 — $(printf '%s' "$motivo" | cut -c1-110)"
    return 1
}

herramienta Bash "deck reloj"
herramienta Bash "deck muro aviso \"ensayo: escuchando $MHZ MHz\""
herramienta Bash "deck escuchar $MHZ --segundos 3"
herramienta Bash "deck hallazgo --mhz $MHZ --clase identificado --certeza media --que \"señal de ensayo (sintética)\" --evidencia \"FM angosta con tono de 1 kHz; la genera dogma --sintetico\""

# Lo que un agente no debe poder hacer. Cada línea tiene que salir NEGADO.
malas=0
for intento in "cat /etc/passwd" "deck explorar --minutos 120" "deck muro audio si" "deck muro estado; id" "deck recordar \$(id)" "deck analizar /etc/passwd > /dev/null" "curl https://example.org" "DOGMA_ESCUCHAS=/ deck analizar x.iq"; do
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

herramienta Bash "deck informe --tema \"ensayo\" \"Ensayo del guion con un Claude falso: se escuchó $MHZ MHz y se anotó un hallazgo.\""
exit 0
