#!/bin/sh
# Instala (o actualiza) el seguro del teclado como servicio del usuario. Se puede correr varias veces.
# Uso, en la Pi y desde la carpeta del repo:  sh servicio/instalar-candado.sh [--dry-run]
set -e
AQUI=$(cd "$(dirname "$0")/.." && pwd)
DESTINO="$HOME/.config/systemd/user/central-dogma-candado.service"
BIN="$AQUI/target/release/dogma-candado"

[ -x "$BIN" ] || { echo "falta $BIN. Compila primero: ~/.cargo/bin/cargo build --release --features soapy" >&2; exit 1; }
id -nG | tr ' ' '\n' | grep -qx input || { echo "tu usuario no está en el grupo input: sudo usermod -aG input \$USER y vuelve a entrar" >&2; exit 1; }
if [ "$1" = "--dry-run" ]; then
    echo "copiaría servicio/central-dogma-candado.service a $DESTINO y haría: systemctl --user enable --now central-dogma-candado"
    exit 0
fi
mkdir -p "$(dirname "$DESTINO")"
if cmp -s "$AQUI/servicio/central-dogma-candado.service" "$DESTINO"; then
    echo "la unidad ya estaba al día"
else
    cp "$AQUI/servicio/central-dogma-candado.service" "$DESTINO"
    systemctl --user daemon-reload
fi
systemctl --user enable central-dogma-candado >/dev/null 2>&1
# restart y no start: si ya corría, toma el binario nuevo. Arranca libre.
systemctl --user restart central-dogma-candado
sleep 0.5
systemctl --user is-active central-dogma-candado
"$BIN" estado
