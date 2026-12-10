#!/usr/bin/env python3
"""Desenha a biblioteca de formas do OpenStitch em assets/formas/.

Todas as formas saem deste script: fórmulas (polígonos, estrelas, curvas
polares) e pontos escolhidos para o projeto, sem copiar desenho nenhum.
Rodar de novo recria os arquivos:  python3 tools/gerar_formas.py

Cada SVG tem viewBox 0 0 100 100, um <title> com o nome em português e um
<path> por peça. Furos usam fill-rule evenodd. Traços (stroke) viram linha.
"""
import math
import os

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "formas")

BLUE = "#1e88e5"
GOLD = "#fbc02d"
RED = "#e53935"
TEAL = "#00897b"
PURPLE = "#8e24aa"
PINK = "#d81b60"
LIGHTPINK = "#f48fb1"
YELLOW = "#fdd835"
GREEN = "#43a047"
DKGREEN = "#2e7d32"
LIGHTGREEN = "#9ccc65"
BROWN = "#8d6e63"
ORANGE = "#fb8c00"
BLACK = "#212121"
SKY = "#29b6f6"
GREY = "#78909c"

TAU = 2 * math.pi


# ------------------------------------------------------------------ helpers

def num(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def pt(p):
    return f"{num(p[0])} {num(p[1])}"


def poly(pts):
    """Closed outline with straight sides."""
    return "M" + " L".join(pt(p) for p in pts) + " Z"


def smooth(pts, closed=True, corners=()):
    """Smooth curve through the points (Catmull-Rom as Bézier). Points whose
    index is in `corners` stay sharp."""
    n = len(pts)
    d = "M" + pt(pts[0])
    for i in range(n if closed else n - 1):
        p1, p2 = pts[i], pts[(i + 1) % n]
        p0 = pts[(i - 1) % n] if (closed or i > 0) else p1
        p3 = pts[(i + 2) % n] if (closed or i + 2 < n) else p2
        c1 = (p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6)
        c2 = (p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6)
        if i in corners:
            c1 = p1
        if (i + 1) % n in corners:
            c2 = p2
        d += " C" + pt(c1) + " " + pt(c2) + " " + pt(p2)
    return d + (" Z" if closed else "")


def polar(r, n, c=(50, 50), a0=-math.pi / 2):
    out = []
    for k in range(n):
        t = a0 + TAU * k / n
        rr = r(t - a0)
        out.append((c[0] + rr * math.cos(t), c[1] + rr * math.sin(t)))
    return out


def circle(c, r, n=24):
    return smooth(polar(lambda t: r, n, c))


def ellipse_pts(c, rx, ry, ang=0.0, n=24):
    ca, sa = math.cos(math.radians(ang)), math.sin(math.radians(ang))
    out = []
    for k in range(n):
        t = TAU * k / n
        x, y = rx * math.cos(t), ry * math.sin(t)
        out.append((c[0] + x * ca - y * sa, c[1] + x * sa + y * ca))
    return out


def ellipse(c, rx, ry, ang=0.0):
    return smooth(ellipse_pts(c, rx, ry, ang))


def star(n, R, r, c=(50, 50), a0=-math.pi / 2):
    return [(c[0] + (R if k % 2 == 0 else r) * math.cos(a0 + math.pi * k / n),
             c[1] + (R if k % 2 == 0 else r) * math.sin(a0 + math.pi * k / n)) for k in range(2 * n)]


def ngon(n, R, c=(50, 50), a0=-math.pi / 2):
    return [(c[0] + R * math.cos(a0 + TAU * k / n), c[1] + R * math.sin(a0 + TAU * k / n)) for k in range(n)]


def move(pts, s=1.0, ang=0.0, c=(50, 50), to=None, sx=None, sy=None):
    """Scale and turn points about `c`, then put `c` at `to`."""
    sx = s if sx is None else sx
    sy = s if sy is None else sy
    to = c if to is None else to
    ca, sa = math.cos(math.radians(ang)), math.sin(math.radians(ang))
    out = []
    for x, y in pts:
        x, y = (x - c[0]) * sx, (y - c[1]) * sy
        out.append((to[0] + x * ca - y * sa, to[1] + x * sa + y * ca))
    return out


def mirror(pts):
    return [(100 - x, y) for x, y in reversed(pts)]


def rect(x0, y0, x1, y1):
    return poly([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])


def round_rect(x0, y0, x1, y1, r):
    return (f"M{num(x0 + r)} {num(y0)} L{num(x1 - r)} {num(y0)} A{r} {r} 0 0 1 {num(x1)} {num(y0 + r)} "
            f"L{num(x1)} {num(y1 - r)} A{r} {r} 0 0 1 {num(x1 - r)} {num(y1)} L{num(x0 + r)} {num(y1)} "
            f"A{r} {r} 0 0 1 {num(x0)} {num(y1 - r)} L{num(x0)} {num(y0 + r)} A{r} {r} 0 0 1 {num(x0 + r)} {num(y0)} Z")


def heart_pts(s=2.7, c=(50, 50), sx=None, sy=None, ang=0.0, n=40):
    sx = s if sx is None else sx
    sy = s if sy is None else sy
    raw = []
    for k in range(n):
        t = TAU * k / n
        x = 16 * math.sin(t) ** 3
        y = -(13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t))
        raw.append((x, y - 2.5))
    return move([(50 + x, 50 + y) for x, y in raw], ang=ang, sx=sx, sy=sy, to=c)


def heart(s=2.7, c=(50, 50), sx=None, sy=None, ang=0.0):
    # index 0 is the dip at the top, n/2 the tip
    return smooth(heart_pts(s, c, sx, sy, ang), corners={0, 20})


def flower(n, R, a, p, c=(50, 50), pointy=False, steps=12):
    def r(t):
        if pointy:
            return R * (a + (1 - a) * (1 - abs(math.sin(n * t / 2))) ** p)
        return R * (a + (1 - a) * abs(math.cos(n * t / 2)) ** p)
    pts = polar(r, n * steps, c)
    sharp = {k for k in range(n * steps) if k % steps == (0 if pointy else steps // 2)}
    return smooth(pts, corners=sharp)


def leaf_pts(c=(50, 50), L=90, W=22, ang=-40, n=12, wide_base=0.0):
    """A leaf along its length, tip first, then turned by `ang` degrees."""
    right, left = [], []
    for k in range(1, n):
        u = k / n
        w = W * math.sin(math.pi * u) ** 0.8 * (1 + wide_base * (u - 0.5))
        y = -L / 2 + L * u
        right.append((w, y))
        left.append((-w, y))
    pts = [(0, -L / 2)] + right + [(0, L / 2)] + list(reversed(left))
    return move([(50 + x, 50 + y) for x, y in pts], ang=ang, to=c)


def leaf(c=(50, 50), L=90, W=22, ang=-40, wide_base=0.0):
    pts = leaf_pts(c, L, W, ang, wide_base=wide_base)
    return smooth(pts, corners={0, len(pts) // 2})


def arc_arrow(c, rin, rout, a0, a1, head=10, tip=24):
    """A curved band from angle a0 to a1 (degrees, clockwise on screen) with an
    arrow head at a1."""
    def at(a, r):
        return (c[0] + r * math.cos(math.radians(a)), c[1] + r * math.sin(math.radians(a)))
    steps = max(3, int(abs(a1 - a0) / 15))
    outer = [at(a0 + (a1 - a0) * k / steps, rout) for k in range(steps + 1)]
    inner = [at(a1 - (a1 - a0) * k / steps, rin) for k in range(steps + 1)]
    mid = (rin + rout) / 2
    sign = 1 if a1 > a0 else -1
    headpts = [at(a1, rout + head), at(a1 + sign * tip, mid), at(a1, rin - head)]
    pts = outer + headpts + inner
    n_out = len(outer)
    corners = {0, n_out - 1, n_out, n_out + 1, n_out + 2, n_out + 3, len(pts) - 1}
    return smooth(pts, corners=corners)


def snowflake(c=(50, 50), L=46, w=3.0, d=24, bl=12, bw=2.2):
    out = []
    s = math.sqrt(0.5)
    for k in range(6):
        a = -math.pi / 2 + TAU * k / 6
        U = (math.cos(a), math.sin(a))
        V = (-math.sin(a), math.cos(a))

        def g(u, v):
            return (c[0] + u * U[0] + v * V[0], c[1] + u * U[1] + v * V[1])
        # junction with the previous arm
        jb = a - math.pi / 6
        out.append((c[0] + 2 * w * math.cos(jb), c[1] + 2 * w * math.sin(jb)))
        for side in (-1, 1):
            # the branch on this side: from (d, 0) outwards and to the side
            dirv = (s, side * s)
            perp = (s, -side * s)
            E = (d + dirv[0] * bl, dirv[1] * bl)
            near = (d + w - bw * math.sqrt(2), side * w)
            far = (d + w + bw * math.sqrt(2), side * w)
            lo = (E[0] - perp[0] * bw, E[1] - perp[1] * bw)
            hi = (E[0] + perp[0] * bw, E[1] + perp[1] * bw)
            seq = [near, lo, hi, far]
            if side == -1:
                out += [g(*q) for q in seq]
                out += [g(L, -w), g(L + 4, 0)]
            else:
                out += [g(L, w)]
                out += [g(*q) for q in reversed(seq)]
    return poly(out)


# ------------------------------------------------------------------ shapes

def basicas():
    return {
        "circulo": ("Círculo", [(circle((50, 50), 45), BLUE)]),
        "oval": ("Oval", [(ellipse((50, 50), 45, 30), BLUE)]),
        "quadrado": ("Quadrado", [(rect(10, 10, 90, 90), BLUE)]),
        "retangulo": ("Retângulo", [(rect(5, 22, 95, 78), BLUE)]),
        "quadrado-arredondado": ("Quadrado arredondado", [(round_rect(8, 8, 92, 92, 16), BLUE)]),
        "triangulo": ("Triângulo", [(poly(ngon(3, 50, (50, 60))), BLUE)]),
        "triangulo-retangulo": ("Triângulo retângulo", [(poly([(10, 90), (10, 10), (90, 90)]), BLUE)]),
        "losango": ("Losango", [(poly([(50, 5), (85, 50), (50, 95), (15, 50)]), BLUE)]),
        "pentagono": ("Pentágono", [(poly(ngon(5, 47, (50, 53))), BLUE)]),
        "hexagono": ("Hexágono", [(poly(ngon(6, 46)), BLUE)]),
        "octogono": ("Octógono", [(poly(ngon(8, 46, a0=-math.pi / 2 + math.pi / 8)), BLUE)]),
        "semicirculo": ("Semicírculo", [("M5 70 A45 45 0 0 1 95 70 Z", BLUE)]),
        "meia-lua": ("Meia-lua", [("M50 5 A45 45 0 1 0 50 95 A60 60 0 0 1 50 5 Z", BLUE)]),
        "gota": ("Gota", [(smooth([(50, 4), (72, 40), (82, 62), (72, 85), (50, 94), (28, 85), (18, 62), (28, 40)], corners={0}), BLUE)]),
        "anel": ("Anel", [(circle((50, 50), 45) + " " + circle((50, 50), 25), BLUE)]),
        "trapezio": ("Trapézio", [(poly([(25, 20), (75, 20), (95, 80), (5, 80)]), BLUE)]),
        "paralelogramo": ("Paralelogramo", [(poly([(25, 20), (95, 20), (75, 80), (5, 80)]), BLUE)]),
        "cruz": ("Cruz", [(poly([(35, 5), (65, 5), (65, 35), (95, 35), (95, 65), (65, 65), (65, 95), (35, 95), (35, 65), (5, 65), (5, 35), (35, 35)]), BLUE)]),
    }


def estrelas():
    def streak(k):
        dv = (-math.sqrt(0.5), math.sqrt(0.5))
        nv = (math.sqrt(0.5), math.sqrt(0.5))
        s = (50 + nv[0] * (k - 1) * 9, 50 + nv[1] * (k - 1) * 9)
        length = 46 - 10 * abs(k - 1)
        tip = (s[0] + dv[0] * length, s[1] + dv[1] * length)
        return poly([(s[0] - nv[0] * 2.5, s[1] - nv[1] * 2.5), (s[0] + nv[0] * 2.5, s[1] + nv[1] * 2.5), tip])
    burst = [(50 + (48 - 6 * ((k * 7) % 3) if k % 2 == 0 else 31) * math.cos(-math.pi / 2 + math.pi * k / 16),
              50 + (48 - 6 * ((k * 7) % 3) if k % 2 == 0 else 31) * math.sin(-math.pi / 2 + math.pi * k / 16)) for k in range(32)]
    return {
        "estrela-4": ("Estrela de 4 pontas", [(poly(star(4, 47, 16)), GOLD)]),
        "estrela-5": ("Estrela de 5 pontas", [(poly(star(5, 48, 19, (50, 53))), GOLD)]),
        "estrela-6": ("Estrela de 6 pontas", [(poly(star(6, 47, 26)), GOLD)]),
        "estrela-8": ("Estrela de 8 pontas", [(poly(star(8, 47, 22)), GOLD)]),
        "estrela-12": ("Estrela de 12 pontas", [(poly(star(12, 47, 32)), GOLD)]),
        "estrela-fina": ("Estrela fina", [(poly(star(5, 48, 10, (50, 53))), GOLD)]),
        "estrela-gorda": ("Estrela gorda", [(poly(star(5, 48, 28, (50, 53))), GOLD)]),
        "estrela-arredondada": ("Estrela arredondada", [(smooth(star(5, 48, 24, (50, 53))), GOLD)]),
        "explosao": ("Explosão", [(poly(burst), ORANGE)]),
        "estrela-vazada": ("Estrela vazada", [(poly(star(5, 48, 20, (50, 53))) + " " + poly(star(5, 24, 10, (50, 53))), GOLD)]),
        "estrela-cadente": ("Estrela cadente", [(poly(star(5, 22, 9, (72, 28))), GOLD)] + [(streak(k), YELLOW) for k in range(3)]),
    }


def coracoes():
    def broken():
        pts = heart_pts(n=40)
        right, left = pts[0:21], pts[20:40] + [pts[0]]
        zig = [(50 + (1.5 if j % 2 else -1.5), pts[20][1] + (pts[0][1] - pts[20][1]) * j / 6) for j in range(1, 6)]
        # right half: dip → tip down the right side, then up the crack
        r = [(x + 3, y) for x, y in right + zig]
        # left half: tip → dip up the left side, then down the crack
        l = [(x - 3, y) for x, y in left + list(reversed(zig))]
        return [(smooth(r, corners={0, 20} | set(range(20, len(r)))), RED),
                (smooth(l, corners={0, len(left) - 1} | set(range(len(left) - 1, len(l)))), RED)]
    wing = [(22, 42), (14, 30), (2, 28), (8, 38), (0, 44), (8, 50), (2, 58), (12, 62), (22, 56)]
    return {
        "coracao": ("Coração", [(heart(), RED)]),
        "coracao-largo": ("Coração largo", [(heart(sx=3.0, sy=2.4), RED)]),
        "coracao-alto": ("Coração alto", [(heart(sx=2.35, sy=3.0), RED)]),
        "coracao-vazado": ("Coração vazado", [(heart() + " " + heart(1.55, c=(50, 47)), RED)]),
        "coracao-inclinado": ("Coração inclinado", [(heart(2.5, ang=20), RED)]),
        "dois-coracoes": ("Dois corações", [(heart(1.7, c=(32, 42)), RED), (heart(1.15, c=(77, 66), ang=15), PINK)]),
        "coracao-partido": ("Coração partido", broken()),
        "coracao-com-asas": ("Coração com asas", [(heart(1.6, c=(50, 52)), RED),
                                                  (smooth(wing, corners={0, 2, 4, 6, 8}), GOLD),
                                                  (smooth(mirror(wing), corners={0, 2, 4, 6, 8}), GOLD)]),
    }


def setas():
    def chevron(dx=0.0, s=1.0):
        return poly([(10 * s + dx, 20), (45 * s + dx, 20), (80 * s + dx, 50), (45 * s + dx, 80), (10 * s + dx, 80), (45 * s + dx, 50)])
    return {
        "seta": ("Seta", [(poly([(5, 40), (55, 40), (55, 18), (95, 50), (55, 82), (55, 60), (5, 60)]), TEAL)]),
        "seta-dupla": ("Seta dupla", [(poly([(5, 50), (30, 22), (30, 40), (70, 40), (70, 22), (95, 50), (70, 78), (70, 60), (30, 60), (30, 78)]), TEAL)]),
        "seta-grossa": ("Seta grossa", [(poly([(8, 30), (50, 30), (50, 8), (94, 50), (50, 92), (50, 70), (8, 70)]), TEAL)]),
        "seta-fina": ("Seta fina", [(poly([(4, 47), (72, 47), (72, 36), (96, 50), (72, 64), (72, 53), (4, 53)]), TEAL)]),
        "seta-de-canto": ("Seta de canto", [(poly([(12, 92), (12, 30), (64, 30), (64, 10), (94, 40), (64, 70), (64, 50), (32, 50), (32, 92)]), TEAL)]),
        "seta-curva": ("Seta curva", [(arc_arrow((50, 84), 30, 46, 190, 315), TEAL)]),
        "seta-circular": ("Seta circular", [(arc_arrow((50, 52), 28, 42, 120, 380, head=9, tip=26), TEAL)]),
        "divisa": ("Divisa", [(chevron(), TEAL)]),
        "divisa-dupla": ("Divisa dupla", [(chevron(-4, 0.6), TEAL), (chevron(38, 0.6), TEAL)]),
        "placa-seta": ("Placa em seta", [(poly([(5, 25), (70, 25), (95, 50), (70, 75), (5, 75)]), TEAL)]),
    }


def molduras():
    corner = [(5, 5), (35, 5), (35, 13), (13, 13), (13, 35), (5, 35)]

    def flip(pts, fx, fy):
        return [((100 - x) if fx else x, (100 - y) if fy else y) for x, y in pts]
    shield = [(10, 10), (90, 10), (90, 45), (80, 70), (50, 94), (20, 70), (10, 45)]
    tail = [(4, 42), (18, 42), (18, 74), (4, 74), (12, 58)]
    ticket = ("M17 15 L83 15 A12 12 0 0 0 95 27 L95 73 A12 12 0 0 0 83 85 L17 85 A12 12 0 0 0 5 73 "
              "L5 27 A12 12 0 0 0 17 15 Z")
    return {
        "moldura-quadrada": ("Moldura quadrada", [(rect(5, 5, 95, 95) + " " + rect(20, 20, 80, 80), PURPLE)]),
        "moldura-arredondada": ("Moldura arredondada", [(round_rect(5, 5, 95, 95, 16) + " " + round_rect(18, 18, 82, 82, 8), PURPLE)]),
        "moldura-oval": ("Moldura oval", [(ellipse((50, 50), 45, 36) + " " + ellipse((50, 50), 33, 24), PURPLE)]),
        "moldura-redonda": ("Moldura redonda", [(circle((50, 50), 46) + " " + circle((50, 50), 35), PURPLE)]),
        "moldura-recortada": ("Moldura recortada", [(ticket + " " + rect(19, 28, 81, 72), PURPLE)]),
        "moldura-ondulada": ("Moldura ondulada", [(smooth(polar(lambda t: 43 + 3 * math.cos(12 * t), 96)) + " " + circle((50, 50), 30), PURPLE)]),
        "escudo": ("Escudo", [(smooth(shield, corners={0, 1, 4}) + " " + smooth(move(shield, 0.72, c=(50, 46)), corners={0, 1, 4}), PURPLE)]),
        "faixa": ("Faixa", [(poly(tail), PINK), (poly(mirror(tail)), PINK), (rect(20, 30, 80, 62), PURPLE)]),
        "etiqueta": ("Etiqueta", [(poly([(30, 15), (92, 15), (92, 85), (30, 85), (6, 50)]) + " " + circle((24, 50), 6, 16), PURPLE)]),
        "cantoneiras": ("Cantoneiras", [(poly(flip(corner, fx, fy)), PURPLE) for fx in (False, True) for fy in (False, True)]),
    }


def flores():
    tulip = [(22, 14), (36, 32), (50, 10), (64, 32), (78, 14), (82, 38), (72, 56), (50, 62), (28, 56), (18, 38)]
    return {
        "flor-4": ("Flor de 4 pétalas", [(flower(4, 46, 0.25, 0.8), PINK)]),
        "flor-5": ("Flor de 5 pétalas", [(flower(5, 46, 0.3, 0.8), PINK)]),
        "flor-6": ("Flor de 6 pétalas", [(flower(6, 46, 0.35, 0.9), PINK)]),
        "flor-8": ("Flor de 8 pétalas", [(flower(8, 46, 0.45, 1.2), PINK)]),
        "margarida": ("Margarida", [(flower(16, 46, 0.3, 2.0, steps=8), PINK)]),
        "flor-pontuda": ("Flor pontuda", [(flower(6, 46, 0.4, 1.6, pointy=True), PINK)]),
        "flor-redonda": ("Flor redonda", [(flower(5, 46, 0.55, 0.35), PINK)]),
        "flor-com-miolo": ("Flor com miolo", [(flower(6, 46, 0.4, 0.9) + " " + circle((50, 50), 14), PINK), (circle((50, 50), 11), YELLOW)]),
        "flor-dupla": ("Flor dupla", [(flower(8, 46, 0.6, 1.0) + " " + circle((50, 50), 27), PINK), (flower(5, 24, 0.35, 0.8), LIGHTPINK)]),
        "tulipa": ("Tulipa", [(rect(48, 60, 52, 96), DKGREEN), (leaf(c=(64, 78), L=34, W=8, ang=50), GREEN), (smooth(tulip, corners={0, 2, 4}), RED)]),
    }


def folhas():
    serr = leaf_pts(L=90, W=26, n=22)
    for k in range(1, len(serr)):
        if k % 2 == 0 and k != len(serr) // 2:
            x, y = serr[k]
            serr[k] = (50 + (x - 50) * 0.86, 50 + (y - 50) * 0.86)
    stem_curve = [(18, 94), (40, 62), (62, 34), (84, 8)]
    twigs = []
    for j, (u, side) in enumerate([(0.3, 1), (0.42, -1), (0.55, 1), (0.67, -1), (0.8, 1)]):
        x, y = 18 + 66 * u, 94 - 86 * u
        twigs.append((leaf(c=(x + side * 9, y + side * 4), L=22, W=6, ang=(70 if side > 0 else -20)), GREEN))
    return {
        "folha": ("Folha", [(leaf(), GREEN)]),
        "folha-larga": ("Folha larga", [(leaf(W=32, wide_base=0.5), GREEN)]),
        "folha-fina": ("Folha fina", [(leaf(L=94, W=10), GREEN)]),
        "folha-com-nervura": ("Folha com nervura", [(leaf(W=26) + " " + leaf(L=60, W=1.6), GREEN)]),
        "trevo-3": ("Trevo de 3 folhas", [(flower(3, 40, 0.08, 0.5, c=(50, 44)), GREEN), (poly([(49, 60), (52, 60), (58, 96), (55, 96)]), DKGREEN)]),
        "trevo-4": ("Trevo de 4 folhas", [(flower(4, 40, 0.08, 0.5, c=(50, 44)), GREEN), (poly([(49, 62), (52, 62), (58, 96), (55, 96)]), DKGREEN)]),
        "folha-serrilhada": ("Folha serrilhada", [(poly(serr), GREEN)]),
        "ramo": ("Ramo", [(smooth(stem_curve + [(85, 10)] + [(x + 2.2, y + 1.6) for x, y in reversed(stem_curve)], corners={3, 4}), DKGREEN)] + twigs),
    }


def animais():
    fish = [(92, 50), (80, 34), (60, 26), (40, 30), (26, 42), (8, 26), (14, 50), (8, 74), (26, 58), (40, 70), (60, 74), (80, 66)]
    bird = [(6, 40), (22, 50), (30, 36), (48, 30), (58, 22), (70, 18), (82, 24), (86, 32), (96, 38), (84, 42), (78, 52),
            (72, 70), (58, 84), (40, 88), (24, 80), (16, 64), (4, 56)]
    up = [(46, 40), (36, 18), (20, 8), (6, 12), (4, 28), (14, 42), (30, 48)]
    low = [(46, 52), (30, 52), (14, 62), (12, 80), (24, 90), (38, 82), (46, 64)]
    cat = [(30, 6), (40, 22), (60, 22), (70, 6), (74, 26), (72, 40), (64, 48), (74, 60), (80, 78), (80, 94), (20, 94), (20, 78), (26, 60), (36, 48), (28, 40), (26, 26)]
    rabbit = [(38, 46), (30, 30), (28, 10), (34, 2), (40, 8), (44, 30), (46, 42), (54, 42), (56, 30), (60, 8), (66, 2), (72, 10),
              (70, 30), (62, 46), (72, 56), (76, 70), (70, 84), (50, 92), (30, 84), (24, 70), (28, 56)]
    snail = [(6, 86), (30, 80), (66, 80), (80, 70), (82, 52), (90, 46), (96, 52), (92, 64), (88, 80), (70, 90), (30, 92)]
    spiral = []
    for k in range(25):
        t = k * TAU / 9
        r = 2 + 22 * k / 24
        spiral.append((44 + r * math.cos(t), 50 + r * math.sin(t)))
    pad = [(50, 48), (66, 54), (74, 72), (64, 86), (50, 82), (36, 86), (26, 72), (34, 54)]
    bug_spots = [(36, 48), (64, 48), (32, 70), (68, 70), (50, 84), (50, 60)]
    return {
        "peixe": ("Peixe", [(smooth(fish, corners={4, 5, 6, 7, 8}) + " " + circle((76, 44), 3.5, 12), ORANGE)]),
        "passaro": ("Pássaro", [(smooth(bird, corners={0, 7, 8, 9, 16}) + " " + circle((72, 30), 3, 12), SKY)]),
        "borboleta": ("Borboleta", [(smooth(up, corners={0}), ORANGE), (smooth(low, corners={0}), ORANGE),
                                    (smooth(mirror(up), corners={len(up) - 1}), ORANGE), (smooth(mirror(low), corners={len(low) - 1}), ORANGE),
                                    (ellipse((50, 52), 3.5, 30), BLACK),
                                    ("M48 24 Q42 10 34 6", BLACK, 1.2), ("M52 24 Q58 10 66 6", BLACK, 1.2)]),
        "gato": ("Gato", [(smooth(cat, corners={0, 3, 9, 10}) + " " + ellipse((42, 32), 3, 4) + " " + ellipse((58, 32), 3, 4), BLACK),
                          ("M80 90 C96 86 98 70 90 62", BLACK, 7)]),
        "coelho": ("Coelho", [(smooth(rabbit, corners={6, 7}) + " " + circle((42, 62), 3, 12) + " " + circle((58, 62), 3, 12), GREY)]),
        "tartaruga": ("Tartaruga", [(circle((50, 12), 9, 16), GREEN)]
                      + [(ellipse((50 + dx * 28, 52 + dy * 26), 7, 11, ang=dx * dy * 35), GREEN) for dx in (-1, 1) for dy in (-1, 1)]
                      + [(poly([(46, 84), (54, 84), (50, 96)]), GREEN),
                         (ellipse((50, 52), 28, 33) + " " + poly(ngon(6, 12, (50, 52), 0)), DKGREEN),
                         (poly(ngon(6, 9.5, (50, 52), 0)), LIGHTGREEN)]),
        "caracol": ("Caracol", [(smooth(snail, corners={0}), BROWN), (circle((44, 50), 30), ORANGE),
                                (smooth(spiral, closed=False), BROWN, 4),
                                ("M86 48 L84 36", BROWN, 1.2), ("M92 48 L96 38", BROWN, 1.2)]),
        "pata": ("Pata", [(smooth(pad), BROWN)] + [(ellipse(c, 8, 11, a), BROWN) for c, a in [((24, 40), -20), ((40, 24), -8), ((60, 24), 8), ((76, 40), 20)]]),
        "joaninha": ("Joaninha", [(ellipse((50, 20), 18, 12), BLACK),
                                  (circle((50, 60), 36) + " " + " ".join(circle(c, 6, 12) for c in bug_spots), RED)]),
    }


def enfeites():
    cloud = [(14, 70), (8, 58), (16, 46), (28, 44), (34, 30), (50, 24), (64, 30), (70, 40), (84, 40), (94, 52), (90, 66), (80, 72)]
    bow = [(46, 46), (20, 24), (6, 36), (8, 60), (20, 72), (46, 56)]
    btail = [(46, 58), (30, 90), (38, 88), (44, 96), (50, 60)]
    bell = [(50, 8), (64, 16), (70, 36), (74, 60), (86, 76), (86, 82), (14, 82), (14, 76), (26, 60), (30, 36), (36, 16)]
    balloon = [(50, 6), (76, 16), (84, 40), (74, 64), (54, 78), (58, 84), (42, 84), (46, 78), (26, 64), (16, 40), (24, 16)]
    note = [(44, 76), (44, 14), (48, 14), (62, 26), (74, 40), (72, 58), (64, 66), (68, 52), (64, 40), (48, 32), (48, 76)]

    def band(ro, ri):
        return (f"M{num(50 - ro)} 82 A{ro} {ro} 0 0 1 {num(50 + ro)} 82 L{num(50 + ri)} 82 "
                f"A{ri} {ri} 0 0 0 {num(50 - ri)} 82 Z")
    spiral = []
    for k in range(37):
        t = k * TAU / 12
        r = 3 + 40 * k / 36
        spiral.append((50 + r * math.cos(t), 50 + r * math.sin(t)))
    return {
        "nuvem": ("Nuvem", [(smooth(cloud, corners={3, 7}), SKY)]),
        "raio": ("Raio", [(poly([(58, 4), (22, 54), (46, 54), (36, 96), (80, 40), (54, 40), (70, 4)]), GOLD)]),
        "lua-e-estrela": ("Lua e estrela", [("M42 8 A42 42 0 1 0 42 92 A56 56 0 0 1 42 8 Z", GOLD), (poly(star(5, 14, 6, (80, 26))), YELLOW)]),
        "sol": ("Sol", [(poly(star(12, 47, 31)) + " " + circle((50, 50), 25), ORANGE), (circle((50, 50), 22), YELLOW)]),
        "floco-de-neve": ("Floco de neve", [(snowflake(), SKY)]),
        "laco": ("Laço", [(smooth(bow, corners={0, 5}), PINK), (smooth(mirror(bow), corners={0, 5}), PINK),
                          (poly(btail), PINK), (poly(mirror(btail)), PINK), (ellipse((50, 51), 7, 9), RED)]),
        "coroa": ("Coroa", [(poly([(8, 80), (8, 30), (28, 52), (50, 14), (72, 52), (92, 30), (92, 80)]), GOLD), (rect(8, 84, 92, 94), GOLD)]
                  + [(circle(c, 5, 12), RED) for c in [(8, 22), (50, 7), (92, 22)]]),
        "sino": ("Sino", [(smooth(bell, corners={5, 6}), GOLD), (circle((50, 90), 6, 12), GOLD)]),
        "balao": ("Balão", [(smooth(balloon, corners={5, 6}), RED), ("M50 84 C40 90 60 94 50 99", GREY, 1.0)]),
        "nota-musical": ("Nota musical", [(smooth(note, corners={0, 1, 2, 6, 10}), BLACK), (ellipse((34, 78), 14, 10, -20), BLACK)]),
        "diamante": ("Diamante", [(poly([(25, 20), (75, 20), (95, 42), (50, 92), (5, 42)]), SKY)]),
        "arco-iris": ("Arco-íris", [(band(46, 37), RED), (band(35, 26), YELLOW), (band(24, 15), BLUE)]),
        "espiral": ("Espiral", [(smooth(spiral, closed=False), PURPLE, 6)]),
    }


CATEGORIES = [
    ("basicas", basicas),
    ("estrelas", estrelas),
    ("coracoes", coracoes),
    ("setas", setas),
    ("molduras", molduras),
    ("flores", flores),
    ("folhas", folhas),
    ("animais", animais),
    ("enfeites", enfeites),
]


def svg(title, parts):
    body = []
    for part in parts:
        if len(part) == 3:
            d, colour, width = part
            body.append(f'  <path fill="none" stroke="{colour}" stroke-width="{num(width)}" stroke-linecap="round" d="{d}"/>')
        else:
            d, colour = part
            body.append(f'  <path fill="{colour}" fill-rule="evenodd" d="{d}"/>')
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">\n'
            f"  <title>{title}</title>\n" + "\n".join(body) + "\n</svg>\n")


def main():
    total = 0
    for cat, make in CATEGORIES:
        folder = os.path.join(OUT, cat)
        os.makedirs(folder, exist_ok=True)
        for key, (title, parts) in make().items():
            with open(os.path.join(folder, key + ".svg"), "w", encoding="utf-8") as fh:
                fh.write(svg(title, parts))
            total += 1
    print(f"{total} formas em {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
