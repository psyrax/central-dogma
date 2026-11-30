#!/usr/bin/env python3
"""Teclado virtual (uinput) para probar dogma-candado de punta a punta sin tocar el teclado real.

Uso (necesita root por /dev/uinput):
    sudo python3 pruebas/teclado_virtual.py "Teclado virtual de prueba"
Crea el dispositivo y obedece líneas por la entrada estándar:
    baja <código>      sube <código>      espera <segundos>      toque <código>
Imprime «listo» cuando el dispositivo ya existe. Termina al cerrarse la entrada.
"""
import fcntl, struct, sys, time

UI_SET_EVBIT, UI_SET_KEYBIT, UI_DEV_CREATE, UI_DEV_DESTROY = 0x40045564, 0x40045565, 0x5501, 0x5502
EV_SYN, EV_KEY = 0, 1

nombre = sys.argv[1] if len(sys.argv) > 1 else "Teclado virtual de prueba"
f = open("/dev/uinput", "wb", buffering=0)
fcntl.ioctl(f, UI_SET_EVBIT, EV_KEY)
for codigo in range(1, 256):
    fcntl.ioctl(f, UI_SET_KEYBIT, codigo)
# struct uinput_user_dev: nombre[80], input_id (4 × u16), ff_effects_max, y 4 tablas de 64 enteros.
f.write(struct.pack("80sHHHHi", nombre.encode(), 0x06, 0x1234, 0x5678, 1, 0) + bytes(4 * 64 * 4))
fcntl.ioctl(f, UI_DEV_CREATE)
time.sleep(0.6)  # que udev cree el nodo y le ponga permisos


def evento(tipo, codigo, valor):
    ahora = time.time()
    f.write(struct.pack("llHHi", int(ahora), int(ahora % 1 * 1e6), tipo, codigo, valor))


def tecla(codigo, valor):
    evento(EV_KEY, codigo, valor)
    evento(EV_SYN, 0, 0)


print("listo", flush=True)
try:
    for linea in sys.stdin:
        p = linea.split()
        if not p:
            continue
        if p[0] == "baja":
            tecla(int(p[1]), 1)
        elif p[0] == "sube":
            tecla(int(p[1]), 0)
        elif p[0] == "toque":
            tecla(int(p[1]), 1)
            time.sleep(0.03)
            tecla(int(p[1]), 0)
        elif p[0] == "espera":
            time.sleep(float(p[1]))
        print("ok", flush=True)
finally:
    fcntl.ioctl(f, UI_DEV_DESTROY)
