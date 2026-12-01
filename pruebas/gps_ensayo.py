#!/usr/bin/env python3
"""Sonda de GPS de ENSAYO: imprime tramas NMEA inventadas, una ronda por segundo, como un
receptor u-blox de verdad (GSV por constelación, GSA, GGA, RMC y su TXT de arranque).

Sirve para ver las pantallas POSICIÓN del muro, GPS de la app y `GET /api/v1/gps` sin hardware:

    [[sonda]]
    nombre = "gps"
    titulo = "GPS de ensayo"
    protocolo = "gps"
    formato = "nmea"
    comando = "python3 pruebas/gps_ensayo.py con-fix"      # o sin-fix

y `dogma --sintetico … --sondas --bandas ese.toml`.

Modos: `con-fix` (3D, 11 satélites en uso) y `sin-fix` (arranque en frío: cree que es 1980, oye
pocos y débiles). La posición es inventada (`--lat`/`--lon`, de fábrica una plaza pública).
Termina cuando se le cierra la entrada estándar, como las sondas de verdad.
"""
import argparse
import math
import select
import sys
import time


def trama(cuerpo):
    suma = 0
    for c in cuerpo:
        suma ^= ord(c)
    return "$%s*%02X" % (cuerpo, suma)


def grados_nmea(valor, positivo, negativo, ancho):
    h = positivo if valor >= 0 else negativo
    v = abs(valor)
    g = int(v)
    m = (v - g) * 60
    return ("%0" + str(ancho) + "d%07.4f") % (g, m), h


# (emisor GSV, número, elevación, azimut, señal con fix, señal sin fix)
SATELITES = [
    ("GP", 2, 71, 41, 47, 0), ("GP", 5, 54, 112, 44, 18), ("GP", 12, 33, 203, 41, 0), ("GP", 13, 12, 288, 30, 0),
    ("GP", 15, 62, 330, 45, 21), ("GP", 18, 25, 160, 38, 0), ("GP", 20, 8, 75, 22, 0), ("GP", 25, 47, 251, 43, 15),
    ("GP", 29, 3, 12, 0, 0),
    ("GL", 65, 58, 300, 40, 0), ("GL", 66, 22, 21, 33, 0), ("GL", 72, 36, 96, 37, 0), ("GL", 81, 5, 185, 0, 0),
    ("GA", 3, 49, 135, 42, 0), ("GA", 8, 17, 226, 31, 0), ("GA", 27, 66, 9, 44, 0),
]
EN_USO = {"GP": [2, 5, 12, 15, 18, 25], "GL": [65, 66, 72], "GA": [3, 27]}
SISTEMA = {"GP": "1", "GL": "2", "GA": "3"}


def gsv(emisor, sats, con_fix):
    salida = []
    total = max(1, math.ceil(len(sats) / 4))
    for i in range(total):
        grupo = sats[i * 4:(i + 1) * 4]
        campos = [emisor + "GSV", str(total), str(i + 1), "%02d" % len(sats)]
        for (n, el, az, s_fix, s_sin) in grupo:
            s = s_fix if con_fix else s_sin
            campos += ["%02d" % n, "%02d" % el, "%03d" % az, ("%02d" % s) if s else ""]
        salida.append(trama(",".join(campos)))
    return salida


def ronda(t, modo, lat, lon):
    con_fix = modo == "con-fix"
    u = time.gmtime(t)
    hora = time.strftime("%H%M%S", u) + ".00"
    fecha = time.strftime("%d%m%y", u) if con_fix else "060180"
    lineas = []
    for emisor in ("GP", "GL", "GA"):
        sats = [s for s in SATELITES if s[0] == emisor]
        if not con_fix and emisor != "GP":
            continue
        lineas += gsv(emisor, [s[1:] for s in sats], con_fix)
    for emisor in ("GP", "GL", "GA"):
        usados = EN_USO[emisor] if con_fix else []
        campos = ["GNGSA", "A", "3" if con_fix else "1"] + ["%02d" % n for n in usados] + [""] * (12 - len(usados))
        campos += ["1.62", "0.94", "1.32", SISTEMA[emisor]] if con_fix else ["99.99", "99.99", "99.99", SISTEMA[emisor]]
        lineas.append(trama(",".join(campos)))
    # Un vaivén pequeño, como el de un GPS quieto.
    la = lat + 0.00002 * math.sin(t / 7)
    lo = lon + 0.00002 * math.cos(t / 9)
    (lat_t, ns), (lon_t, eo) = grados_nmea(la, "N", "S", 2), grados_nmea(lo, "E", "W", 3)
    if con_fix:
        lineas.append(trama("GNGGA,%s,%s,%s,%s,%s,1,11,0.94,2241.3,M,-7.2,M,," % (hora, lat_t, ns, lon_t, eo)))
        lineas.append(trama("GNRMC,%s,A,%s,%s,%s,%s,0.02,,%s,,,A,V" % (hora, lat_t, ns, lon_t, eo, fecha)))
    else:
        lineas.append(trama("GNGGA,%s,,,,,0,03,99.99,,,,,," % hora))
        lineas.append(trama("GNRMC,%s,V,,,,,,,%s,,,N,V" % (hora, fecha)))
    return lineas


def main():
    a = argparse.ArgumentParser(description="Sonda de GPS de ensayo (NMEA inventado).")
    a.add_argument("modo", nargs="?", default="con-fix", choices=["con-fix", "sin-fix"])
    a.add_argument("--lat", type=float, default=19.4326)
    a.add_argument("--lon", type=float, default=-99.1332)
    a.add_argument("--rondas", type=int, default=0, help="cuántas rondas (0 = hasta que cierren la entrada)")
    o = a.parse_args()
    for t in ("GNTXT,01,01,02,u-blox AG - www.u-blox.com", "GNTXT,01,01,02,FWVER=SPG 3.01", "GNTXT,01,01,02,MOD=NEO-M8N-0"):
        print(trama(t), flush=True)
    # Una línea mala de vez en cuando, como en un puerto serie de verdad.
    print("$GPGSV,3,1,11,02,71,041,4*00", flush=True)
    n = 0
    while o.rondas == 0 or n < o.rondas:
        for linea in ronda(time.time(), o.modo, o.lat, o.lon):
            print(linea, flush=True)
        n += 1
        # Espera un segundo, o se va si le cerraron la entrada (así la apaga dogma).
        listo, _, _ = select.select([sys.stdin], [], [], 1.0)
        if listo and not sys.stdin.read(1):
            return


if __name__ == "__main__":
    try:
        main()
    except (BrokenPipeError, KeyboardInterrupt):
        pass
