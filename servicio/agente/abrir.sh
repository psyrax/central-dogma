#!/bin/sh
# Abre el agente del deck: una terminal con los colores del muro corriendo Claude Code en su propia
# carpeta (~/deck). La lanza dogma con la tecla T; al salir de Claude (/exit o Ctrl-D) se cierra.
#
# Con DOGMA_AGENTE_GEOM="x y ancho alto" (píxeles; lo pone dogma en modo panel) la terminal queda
# dentro del marco que el muro le deja, sin decoración y siempre encima. Para eso hace falta una
# regla de ventana del compositor (labwc); si no se puede poner, abre a pantalla completa.
#
# Uso: sh servicio/agente/abrir.sh [--probar]     (--probar: prepara todo y dice cómo quedó, sin abrir)
AQUI=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$AQUI/../.." && pwd)
DECK=${DOGMA_DECK:-$HOME/deck}
PATH=$HOME/.local/bin:$PATH
RC=${XDG_CONFIG_HOME:-$HOME/.config}/labwc/rc.xml
MARCA="dogma-agente: lo escribe servicio/agente/abrir.sh"

# --- la carpeta del agente -----------------------------------------------------------------
# CLAUDE.md y los permisos se ponen al día con los del repo; la memoria y lo demás no se tocan.
mkdir -p "$DECK/memoria" "$DECK/docs" "$DECK/.claude" "$HOME/.local/bin" || { echo "agente: no se pudo preparar $DECK" >&2; exit 2; }
cp "$AQUI/CLAUDE.md" "$DECK/CLAUDE.md" || { echo "agente: no se pudo escribir $DECK/CLAUDE.md" >&2; exit 2; }
cp "$AQUI/settings.json" "$DECK/.claude/settings.json" || { echo "agente: no se pudo escribir $DECK/.claude/settings.json" >&2; exit 2; }
ln -sfn "$REPO" "$DECK/dogma"
# La herramienta del agente, a la mano en el PATH.
[ -x "$REPO/target/release/deck" ] && ln -sfn "$REPO/target/release/deck" "$HOME/.local/bin/deck"

# --- la regla de ventana para el modo panel ------------------------------------------------
# Devuelve 0 si la regla quedó puesta para la posición pedida.
regla() {
    pgrep -x labwc >/dev/null || return 1
    # Un rc.xml que no escribimos nosotros no se toca.
    if [ -e "$RC" ] && ! grep -q "$MARCA" "$RC"; then
        echo "agente: $RC no es nuestro; no lo modifico y abro a pantalla completa" >&2
        return 1
    fi
    nuevo=$(printf '%s\n' '<?xml version="1.0"?>' "<!-- $MARCA; no editar -->" '<labwc_config>' '  <windowRules>' \
        '    <windowRule identifier="dogma-agente" serverDecoration="no" skipTaskbar="yes" skipWindowSwitcher="no">' \
        "      <action name=\"MoveTo\" x=\"$1\" y=\"$2\"/>" '      <action name="ToggleAlwaysOnTop"/>' '    </windowRule>' '  </windowRules>' '</labwc_config>')
    if [ "$(cat "$RC" 2>/dev/null)" != "$nuevo" ]; then
        mkdir -p "$(dirname "$RC")" && printf '%s\n' "$nuevo" > "$RC.tmp" && mv "$RC.tmp" "$RC" || return 1
        # Que labwc relea su configuración.
        pkill -HUP -x -u "$(id -u)" labwc || return 1
        sleep 0.4
    fi
    return 0
}

if [ "$1" = "--probar" ]; then
    command -v foot >/dev/null && echo "terminal: foot $(foot --version | cut -d' ' -f3)" || echo "terminal: FALTA foot (sudo apt-get install foot)"
    command -v claude >/dev/null && echo "claude: $(claude --version 2>/dev/null)" || echo "claude: FALTA (curl -fsSL https://claude.ai/install.sh | bash, y luego /login)"
    command -v deck >/dev/null && echo "deck: $(command -v deck)" || echo "deck: FALTA (compila: cargo build --release --features soapy,pantalla)"
    if [ -e "$RC" ] && ! grep -q "$MARCA" "$RC"; then echo "panel: no (hay un $RC ajeno) -> pantalla completa"; else echo "panel: sí"; fi
    echo "carpeta: $DECK ($(ls "$DECK/memoria" 2>/dev/null | wc -l | tr -d ' ') meses de memoria, $(find -L "$DECK/docs" -name '*.md' 2>/dev/null | wc -l | tr -d ' ') documentos)"
    exit 0
fi

command -v foot >/dev/null || { echo "agente: falta la terminal foot. Instálala: sudo apt-get install foot" >&2; exit 2; }
if [ -z "$WAYLAND_DISPLAY" ]; then
    echo "agente: no hay WAYLAND_DISPLAY: el agente se abre en la pantalla del deck, no por ssh. Por ssh usa: cd $DECK && claude" >&2
    exit 2
fi

# Una sola terminal del agente a la vez.
exec 9>"$DECK/.candado"
flock -n 9 || { echo "agente: ya está abierto" >&2; exit 0; }

set -- $DOGMA_AGENTE_GEOM
if [ $# -eq 4 ] && regla "$1" "$2"; then
    exec foot --config "$AQUI/foot.ini" --font=monospace:size=12 --window-size-pixels="${3}x${4}" \
        --title "CENTRAL DOGMA · AGENTE" --app-id dogma-agente --working-directory "$DECK" sh "$AQUI/sesion.sh"
fi
exec foot --fullscreen --config "$AQUI/foot.ini" --title "CENTRAL DOGMA · AGENTE" --app-id dogma-agente-completa \
    --working-directory "$DECK" sh "$AQUI/sesion.sh"
