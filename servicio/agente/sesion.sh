#!/bin/sh
# Lo que corre dentro de la terminal del agente. Si falta Claude Code o su sesión, lo dice aquí
# mismo en vez de cerrar la ventana sin explicación.
PATH=$HOME/.local/bin:$PATH
if ! command -v claude >/dev/null; then
    printf '\n  CENTRAL DOGMA · AGENTE\n\n'
    printf '  Falta instalar Claude Code en este equipo. Con red, una sola vez:\n\n'
    printf '      curl -fsSL https://claude.ai/install.sh | bash\n\n'
    printf '  Después abre el agente otra vez (tecla T) e inicia sesión con /login.\n\n'
    printf '  Enter para volver al muro. '
    read _
    exit 0
fi
claude
rc=$?
if [ $rc -ne 0 ]; then
    printf '\n  Claude Code terminó con código %s. Enter para volver al muro. ' "$rc"
    read _
fi
