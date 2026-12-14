"""Genera los cursores de liquid-shell (estilo macOS, dibujo propio) en assets/cursores.

Sin dependencias: cada forma se describe con funciones de distancia (SDF), lo que da bordes
suavizados a cualquier tamaño. Se crean varios tamaños por cursor (32 a 128 px) para que se vean
nítidos con cualquier escala de pantalla.

    python tools/cursores.py
"""
import math
import os
import struct

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "cursores")
SIZES = [32, 48, 64, 96, 128]

# ---------------------------------------------------------------------------------------------
# Distancias con signo (negativo = dentro). Unidades de diseño: caja de 32×32.
# ---------------------------------------------------------------------------------------------

def sd_polygon(px, py, pts):
    d = (px - pts[0][0]) ** 2 + (py - pts[0][1]) ** 2
    s = 1.0
    n = len(pts)
    j = n - 1
    for i in range(n):
        ex, ey = pts[j][0] - pts[i][0], pts[j][1] - pts[i][1]
        wx, wy = px - pts[i][0], py - pts[i][1]
        t = max(0.0, min(1.0, (wx * ex + wy * ey) / (ex * ex + ey * ey)))
        bx, by = wx - ex * t, wy - ey * t
        d = min(d, bx * bx + by * by)
        c1 = py >= pts[i][1]
        c2 = py < pts[j][1]
        c3 = ex * wy > ey * wx
        if (c1 and c2 and c3) or (not c1 and not c2 and not c3):
            s = -s
        j = i
    return s * math.sqrt(d)


def sd_rrect(px, py, x0, y0, x1, y1, r):
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    hx, hy = (x1 - x0) / 2 - r, (y1 - y0) / 2 - r
    qx, qy = abs(px - cx) - hx, abs(py - cy) - hy
    return math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r


def sd_circle(px, py, cx, cy, r):
    return math.hypot(px - cx, py - cy) - r


def cov(d, px_unit):
    """Cobertura de un píxel (borde suavizado) según la distancia en unidades de diseño."""
    return max(0.0, min(1.0, 0.5 - d / px_unit))


# ---------------------------------------------------------------------------------------------
# Composición
# ---------------------------------------------------------------------------------------------

def blend(dst, src):
    sr, sg, sb, sa = src
    dr, dg, db, da = dst
    a = sa + da * (1 - sa)
    if a <= 0:
        return (0.0, 0.0, 0.0, 0.0)
    return ((sr * sa + dr * da * (1 - sa)) / a, (sg * sa + dg * da * (1 - sa)) / a, (sb * sa + db * da * (1 - sa)) / a, a)


def render(size, layers):
    """layers: lista de funciones (x, y, u) -> (r, g, b, a) en unidades de diseño; u = tamaño de píxel."""
    u = 32.0 / size
    img = []
    for j in range(size):
        row = []
        for i in range(size):
            x, y = (i + 0.5) * u, (j + 0.5) * u
            c = (0.0, 0.0, 0.0, 0.0)
            for f in layers:
                c = blend(c, f(x, y, u))
            row.append(c)
        img.append(row)
    return img


def shape_layers(sdf, fill, outline, width, shadow=True):
    """Sombra suave + borde + relleno de una forma."""
    layers = []
    if shadow:
        layers.append(lambda x, y, u: (0, 0, 0, 0.28 * max(0.0, min(1.0, (2.2 - sdf(x - 0.6, y - 1.1)) / 2.6))))
    layers.append(lambda x, y, u: (*outline, cov(sdf(x, y) - width, u)))
    layers.append(lambda x, y, u: (*fill, cov(sdf(x, y), u)))
    return layers


# ---------------------------------------------------------------------------------------------
# Formas
# ---------------------------------------------------------------------------------------------

ARROW = [(2.2, 1.8), (2.2, 24.5), (7.4, 19.6), (10.9, 27.6), (14.3, 26.1), (10.9, 18.3), (17.6, 18.3)]


def arrow_sdf(x, y):
    return sd_polygon(x, y, ARROW)


def arrow_layers():
    return shape_layers(arrow_sdf, (0.02, 0.02, 0.02), (1, 1, 1), 1.55)


def hand_sdf(x, y):
    finger = sd_rrect(x, y, 9.2, 1.6, 13.6, 17.0, 2.2)
    fist = sd_rrect(x, y, 7.2, 12.0, 23.4, 28.0, 4.6)
    k1 = sd_rrect(x, y, 13.2, 10.6, 17.4, 17.0, 2.1)
    k2 = sd_rrect(x, y, 17.0, 11.6, 21.0, 17.6, 2.0)
    k3 = sd_rrect(x, y, 20.4, 13.0, 24.0, 18.8, 1.8)
    thumb = sd_rrect(x, y, 3.0, 15.0, 10.0, 21.0, 2.8)
    return min(finger, fist, k1, k2, k3, thumb)


def hand_layers():
    layers = shape_layers(hand_sdf, (1, 1, 1), (0.02, 0.02, 0.02), 1.25)
    # Separaciones de los dedos doblados.
    for x0 in (13.4, 17.2, 20.6):
        layers.append(lambda x, y, u, x0=x0: (0.02, 0.02, 0.02, 0.85 * cov(sd_rrect(x, y, x0 - 0.35, 14.0, x0 + 0.35, 18.2, 0.35), u)))
    return layers


def ibeam_sdf(x, y):
    stem = sd_rrect(x, y, 15.1, 5.0, 16.9, 27.0, 0.7)
    top = sd_rrect(x, y, 12.2, 3.6, 19.8, 5.2, 0.8)
    bot = sd_rrect(x, y, 12.2, 26.8, 19.8, 28.4, 0.8)
    return min(stem, top, bot)


def ibeam_layers():
    # Borde blanco ancho y sombra: con 1 px casi no se veía sobre fondos oscuros (VS Code).
    return shape_layers(ibeam_sdf, (0.02, 0.02, 0.02), (1, 1, 1), 1.7, shadow=True)


def hsv(h, s, v):
    i = int(h * 6) % 6
    f = h * 6 - int(h * 6)
    p, q, t = v * (1 - s), v * (1 - f * s), v * (1 - (1 - f) * s)
    return [(v, t, p), (q, v, p), (p, v, t), (p, q, v), (t, p, v), (v, p, q)][i]


def wheel_layers(cx, cy, r, phase):
    """Rueda de colores giratoria (cursor de espera)."""
    def disc(x, y, u):
        d = sd_circle(x, y, cx, cy, r)
        a = cov(d, u)
        if a <= 0:
            return (0, 0, 0, 0)
        ang = (math.atan2(y - cy, x - cx) / (2 * math.pi) + phase) % 1.0
        col = hsv(ang, 0.78, 0.98)
        # Relieve: más claro arriba a la izquierda, más oscuro en el borde.
        rr = math.hypot(x - cx, y - cy) / r
        light = 1.0 + 0.18 * (1 - rr) - 0.10 * ((y - cy) / r)
        col = tuple(max(0.0, min(1.0, c * light)) for c in col)
        return (*col, a)

    def rim(x, y, u):
        return (0.0, 0.0, 0.0, 0.45 * cov(abs(sd_circle(x, y, cx, cy, r)) - 0.45, u))

    def gloss(x, y, u):
        d = sd_circle(x, y, cx - r * 0.25, cy - r * 0.35, r * 0.55)
        return (1, 1, 1, 0.22 * cov(d, u * 3))

    shadow = lambda x, y, u: (0, 0, 0, 0.25 * max(0.0, min(1.0, (2.0 - sd_circle(x - 0.5, y - 1.0, cx, cy, r)) / 2.4)))
    return [shadow, disc, rim, gloss]


# ---------------------------------------------------------------------------------------------
# Archivos .cur y .ani
# ---------------------------------------------------------------------------------------------

def dib(img):
    """Imagen RGBA -> DIB de 32 bits (BGRA, de abajo arriba) con máscara AND vacía."""
    n = len(img)
    head = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    px = bytearray()
    for row in reversed(img):
        for r, g, b, a in row:
            px += bytes((int(b * 255 + 0.5), int(g * 255 + 0.5), int(r * 255 + 0.5), int(a * 255 + 0.5)))
    mask_row = ((n + 31) // 32) * 4
    return head + bytes(px) + bytes(mask_row * n)


def cur(images, hot):
    """images: [(size, img)]; hot: punto activo en unidades de diseño."""
    entries, blobs = b"", b""
    offset = 6 + 16 * len(images)
    for size, img in images:
        data = dib(img)
        hx, hy = int(round(hot[0] * size / 32)), int(round(hot[1] * size / 32))
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, hx, hy, len(data), offset)
        blobs += data
        offset += len(data)
    return struct.pack("<HHH", 0, 2, len(images)) + entries + blobs


def ani(frames, rate_jiffies):
    """frames: lista de archivos .cur (bytes)."""
    def chunk(tag, data):
        pad = b"\0" if len(data) % 2 else b""
        return tag + struct.pack("<I", len(data)) + data + pad

    anih = struct.pack("<IIIIIIIII", 36, len(frames), len(frames), 0, 0, 0, 0, rate_jiffies, 1)
    fram = b"fram" + b"".join(chunk(b"icon", f) for f in frames)
    body = b"ACON" + chunk(b"anih", anih) + chunk(b"LIST", fram)
    return b"RIFF" + struct.pack("<I", len(body)) + body


def build(name, layers_fn, hot, sizes=SIZES):
    images = [(s, render(s, layers_fn())) for s in sizes]
    with open(os.path.join(OUT, name), "wb") as fh:
        fh.write(cur(images, hot))
    print("  ", name)


def main():
    os.makedirs(OUT, exist_ok=True)
    print("Generando cursores en", os.path.normpath(OUT))
    build("flecha.cur", arrow_layers, (2.2, 1.8))
    build("mano.cur", hand_layers, (11.4, 1.8))
    build("texto.cur", ibeam_layers, (16.0, 16.0))
    # Espera: rueda girando (12 fotogramas). "Trabajando en segundo plano": flecha + rueda pequeña.
    frames_wait, frames_bg = [], []
    anim_sizes = [32, 48, 64]
    for k in range(12):
        ph = k / 12
        frames_wait.append(cur([(s, render(s, wheel_layers(16, 16, 11.0, ph))) for s in anim_sizes], (16, 16)))
        frames_bg.append(cur([(s, render(s, arrow_layers() + wheel_layers(23.5, 24.0, 5.2, ph))) for s in anim_sizes], (2.2, 1.8)))
    for name, frames in (("espera.ani", frames_wait), ("segundo-plano.ani", frames_bg)):
        with open(os.path.join(OUT, name), "wb") as fh:
            fh.write(ani(frames, 4))
        print("  ", name)


if __name__ == "__main__":
    main()
