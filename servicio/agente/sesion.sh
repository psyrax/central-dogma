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
if [ "$DOGMA_AGENTE_MODO" = explorar ]; then
    # Tecla E del muro: una exploración con el tiempo por omisión. Gasta uso de la cuenta de
    # Claude, así que se confirma aquí: un dedazo en el muro no arranca nada.
    printf '\n  CENTRAL DOGMA · EXPLORAR\n\n'
    printf '  El agente buscará señales por su cuenta, las grabará y dejará un informe en\n'
    printf '  ~/deck/informes. Solo recepción. Usa la cuenta de Claude de este equipo.\n\n'
    printf '  Minutos [Enter = los de bandas.toml, 20; n = cancelar]: '
    read minutos
    case "$minutos" in
        n|N|no) exit 0 ;;
        "") deck explorar ;;
        *[!0-9]*) printf '  Eso no es un número de minutos. No se arrancó nada.\n' ;;
        *) deck explorar --minutos "$minutos" ;;
    esac
    printf '\n  Enter para volver al muro. '
    read _
    exit 0
fi
claude
rc=$?
if [ $rc -ne 0 ]; then
    printf '\n  Claude Code terminó con código %s. Enter para volver al muro. ' "$rc"
    read _
fi
