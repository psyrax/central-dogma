#!/usr/bin/python3
"""Indicador del seguro del teclado con las luces de la Pi 500+.

    luces_candado.py bloqueado   → todo apagado salvo Esc y los dos Shift en rojo: las teclas que desbloquean
    luces_candado.py libre       → las luces vuelven a lo que el teclado tenga guardado

Lo llama dogma-candado al cambiar de estado. No guarda nada en la memoria del teclado ni toca
su firmware: usa el modo «directo», que es temporal. Si falla, el seguro funciona igual.
"""
import sys

# Posición en la matriz del teclado (fila, columna): Esc, Shift izquierdo, Shift derecho.
# Sale de `rpi-keyboard-config key get-all`; es igual en las variantes ISO y ANSI para estas tres.
TECLAS = ([0, 0], [4, 0], [4, 13])
ROJO = (0, 255, 255)  # tono, saturación, brillo

if len(sys.argv) != 2 or sys.argv[1] not in ("bloqueado", "libre"):
    sys.exit("uso: luces_candado.py bloqueado|libre")
try:
    from RPiKeyboardConfig import RPiKeyboardConfig
except ImportError:
    sys.exit("luces: falta la biblioteca del teclado. Instala: sudo apt-get install rpi-keyboard-config")
try:
    teclado = RPiKeyboardConfig()
except Exception as e:  # no es una Pi 500+, o sin permiso sobre el hidraw del teclado
    sys.exit(f"luces: no se pudo hablar con el teclado ({e}). Prueba: rpi-keyboard-config info")
try:
    if sys.argv[1] == "bloqueado":
        teclado.set_led_direct_effect()
        teclado.rgb_clear()
        for tecla in TECLAS:
            teclado.set_led_by_matrix(matrix=tecla, colour=ROJO)
        teclado.send_leds()
    else:
        teclado.load_direct_leds()
        teclado.revert_to_saved_preset()
finally:
    teclado.close()
