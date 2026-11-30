#!/usr/bin/env python3
"""Cuenta las teclas que le llegan a un lector cualquiera (como el escritorio) de un dispositivo.
Uso: python3 pruebas/lector.py /dev/input/eventN <segundos>   → imprime cuántas pulsaciones vio.
"""
import os, select, struct, sys, time

fd = os.open(sys.argv[1], os.O_RDONLY | os.O_NONBLOCK)
hasta = time.time() + float(sys.argv[2])
vistas = 0
while time.time() < hasta:
    if select.select([fd], [], [], 0.1)[0]:
        try:
            datos = os.read(fd, 24 * 64)
        except BlockingIOError:
            continue
        for i in range(0, len(datos) - 23, 24):
            _, _, tipo, _, valor = struct.unpack("llHHi", datos[i:i + 24])
            vistas += tipo == 1 and valor == 1
print(vistas)
