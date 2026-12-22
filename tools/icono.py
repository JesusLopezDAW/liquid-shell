"""Dibuja el icono de liquid-shell (assets/icono.ico) sin dependencias.

Un cuadrado redondeado de cristal oscuro con la Dynamic Island arriba y el dock con tres apps
abajo: lo que es liquid-shell, en pequeño. Varios tamaños para que se vea nítido en todas partes.

    python tools/icono.py
"""
import math
import os
import struct
import sys
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cursores import blend, cov, dib, sd_circle, sd_rrect  # noqa: E402

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "icono.ico")
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]


def mix(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def layers():
    # Diseño en una caja de 32×32 (como los cursores).
    def body(x, y, u):
        d = sd_rrect(x, y, 1.5, 1.5, 30.5, 30.5, 7.5)
        a = cov(d, u)
        if a <= 0:
            return (0, 0, 0, 0)
        # Cristal: degradado diagonal de grafito a azul noche, con un brillo arriba.
        t = max(0.0, min(1.0, (x + y) / 64.0))
        c = mix((0.20, 0.20, 0.26), (0.07, 0.08, 0.13), t)
        glow = max(0.0, 1.0 - math.hypot(x - 8, y - 4) / 18.0) * 0.18
        c = tuple(min(1.0, v + glow) for v in c)
        return (*c, a)

    def rim(x, y, u):
        d = abs(sd_rrect(x, y, 1.5, 1.5, 30.5, 30.5, 7.5)) - 0.35
        top = max(0.0, min(1.0, (20.0 - y) / 20.0))
        return (1, 1, 1, 0.35 * top * cov(d, u))

    def island(x, y, u):
        return (0.02, 0.02, 0.03, cov(sd_rrect(x, y, 10.0, 5.0, 22.0, 9.2, 2.1), u))

    def island_dot(x, y, u):
        return (0.37, 0.84, 0.54, cov(sd_circle(x, y, 19.8, 7.1, 0.85), u))

    def dock(x, y, u):
        d = sd_rrect(x, y, 5.0, 19.5, 27.0, 26.5, 3.5)
        return (1, 1, 1, 0.20 * cov(d, u))

    def dock_rim(x, y, u):
        d = abs(sd_rrect(x, y, 5.0, 19.5, 27.0, 26.5, 3.5)) - 0.25
        return (1, 1, 1, 0.30 * cov(d, u))

    apps = []
    for cx, col in ((10.5, (0.91, 0.51, 0.35)), (16.0, (0.48, 0.64, 0.97)), (21.5, (0.37, 0.84, 0.54))):
        apps.append(lambda x, y, u, cx=cx, col=col: (*col, cov(sd_rrect(x, y, cx - 2.3, 20.7, cx + 2.3, 25.3, 1.3), u)))
    return [body, rim, island, island_dot, dock, dock_rim] + apps


def render(size):
    u = 32.0 / size
    ls = layers()
    img = []
    for j in range(size):
        row = []
        for i in range(size):
            x, y = (i + 0.5) * u, (j + 0.5) * u
            c = (0.0, 0.0, 0.0, 0.0)
            for f in ls:
                c = blend(c, f(x, y, u))
            row.append(c)
        img.append(row)
    return img


def png(img):
    """La misma imagen en PNG: sin comprimir, la de 256 px ocupaba 264 KB y va dos veces en el instalador."""
    size = len(img)
    raw = bytearray()
    for row in img:
        raw.append(0)
        for r, g, b, a in row:
            raw += bytes(max(0, min(255, round(v * 255))) for v in (r, g, b, a))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def main():
    entries, blobs = b"", b""
    offset = 6 + 16 * len(SIZES)
    for s in SIZES:
        # Las pequeñas, sin comprimir: algunos programas no entienden un PNG por debajo de 256 px.
        data = png(render(s)) if s == 256 else dib(render(s))
        entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    with open(OUT, "wb") as fh:
        fh.write(struct.pack("<HHH", 0, 1, len(SIZES)) + entries + blobs)
    print("Icono:", os.path.normpath(OUT))


if __name__ == "__main__":
    main()
