"""Planche 07 : grain + lueur légers sur le point, flou dégressif sur la traînée, cercle d'avant adouci."""
import sys
from wm import text, glyphs

OUT = sys.argv[1]
DARK, INK_D, LIGHT, INK_L, MUTED, CARD = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4", "#1E1E25"
STOPS = [(0, (0xFF, 0x2A, 0x00)), (.45, (0xFF, 0x7A, 0x00)), (1, (0xFF, 0xE4, 0x5C))]
uid = [0]
defs = []


def nid(p):
    uid[0] += 1
    return f"{p}{uid[0]}"


def hx(c):
    return tuple(int(c[i:i + 2], 16) for i in (1, 3, 5))


def ramp(t):
    for (a, ca), (b, cb) in zip(STOPS, STOPS[1:]):
        if t <= b:
            u = (t - a) / (b - a)
            return tuple(x + (y - x) * u for x, y in zip(ca, cb))
    return STOPS[-1][1]


def blend(rgb, a, bg):
    b = hx(bg)
    return "#%02X%02X%02X" % tuple(round(c * a + d * (1 - a)) for c, d in zip(rgb, b))


D, WW, BB, XH = text("jakarta", 800, "psas", 100, -0.04)
R0 = XH / 2
GB = glyphs("jakarta", 800, "psas", 100, -0.04)
PC = GB[0][2] - R0
FX = WW + 14 + R0
N = 7
STEP = (FX - PC) / N
GRAY = '<feColorMatrix in="n" type="matrix" values=".33 .33 .33 0 0 .33 .33 .33 0 0 .33 .33 .33 0 0 0 0 0 0 1" result="m"/>'


def trail(p):
    """Liste (x, opacité, couleur t, rayon relatif) des cercles de traînée."""
    n = p.get("n", N)
    lo, hi, cv = p.get("lo", .12), p.get("hi", .8), p.get("cv", 1.0)
    out = []
    for k in range(n):
        u = k / max(1, n - 1)
        if p.get("bell"):  # pic au milieu, retombe avant le point
            op = lo + (hi - lo) * max(0.0, 1 - abs(u - 0.55) / 0.55) ** 1.2
        else:
            op = lo + (hi - lo) * u ** cv
        x = PC + STEP * k * (N / n) if not p.get("keep_pitch") else PC + STEP * k
        rr = 1 - p.get("shrink", 0) * u ** 2
        out.append((x, op, 0.12 + 0.6 * k / n * p.get("hue", 1), rr))
    if p.get("pen_op") is not None:  # forcer le cercle juste avant le point
        x, _, t, rr = out[-1]
        out[-1] = (x, p["pen_op"], t, rr)
    return out


def flt_blur(sd):
    i = nid("b")
    defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-80%" y="-20%" width="260%" height="140%">'
                f'<feGaussianBlur stdDeviation="{sd:.2f} {sd * 0.06:.2f}"/></filter>')
    return f' filter="url(#{i})"'


def flt_grain(amt, s):
    i = nid("g")
    defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="0" y="0" width="100%" height="100%">'
                f'<feTurbulence type="fractalNoise" baseFrequency="{1.7 / s:.3f}" numOctaves="2" seed="5" result="n"/>{GRAY}'
                f'<feComposite in="SourceGraphic" in2="m" operator="arithmetic" k1="0" k2="1" k3="{amt:.2f}" k4="{-amt / 2:.2f}" result="b"/>'
                f'<feComposite in="b" in2="SourceGraphic" operator="in"/></filter>')
    return f' filter="url(#{i})"'


def flt_glow(sd):
    i = nid("l")
    defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-2" y="-2" width="5" height="5"><feGaussianBlur stdDeviation="{sd:.2f}"/></filter>')
    return f' filter="url(#{i})"'


def build(p, fx, fy, R, s, ink, bg, word=None, dx=0):
    """s : R/R0 ; dx : décalage horizontal de toute la traînée (icône)."""
    out = []
    glow = p.get("glow", 0)
    if glow:
        out.append(f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R * p.get("glowr", 1.15):.1f}" fill="#FF6A00" opacity="{glow:.2f}"{flt_glow(R * p.get("glows", .35))}/>')
    tr = trail(p)
    n = len(tr)
    for k, (x, op, t, rr) in enumerate(tr):
        age = (n - 1 - k) / max(1, n - 1)
        sd = p.get("blur", 0) * s * age ** p.get("bc", 1.4)
        if p.get("blur_last") is not None and k == n - 1:
            sd = p["blur_last"] * s
        cx = (x - FX) * s + fx + dx
        f = flt_blur(sd) if sd > 0.05 else ""
        out.append(f'<circle cx="{cx:.1f}" cy="{fy:.1f}" r="{R * rr:.1f}" fill="{blend(ramp(t), op, bg)}"{f}/>')
    if word:
        out.append(f'<path d="{word}" fill="{ink}"/>')
    dot = f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="url(#gd)"/>'
    if p.get("grain"):
        dot = f'<g{flt_grain(p["grain"], s)}>{dot}</g>'
    out.append(dot)
    return "".join(out)


def wordmark(p, ink, bg):
    body = build(p, FX, -R0, R0, 1.0, ink, bg, D)
    pad = R0 * 0.5 if p.get("glow") else 2
    return body, (min(BB[0], PC - R0) - 4, -2 * R0 - pad, FX + R0 + pad, BB[3] + 4)


def icon(p, bg, R=19):
    i = nid("ic")
    return (f'<clipPath id="{i}"><rect width="100" height="100" rx="22.5"/></clipPath><g clip-path="url(#{i})">'
            f'<rect width="100" height="100" fill="{bg}"/>{build(p, 50, 50, R, R / R0, INK_D, bg)}</g>')


def place(bx, x, y, w, h):
    body, (a, b, c, d) = bx
    s = min(w / (c - a), h / (d - b))
    ox = x + (w - (c - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


def put_icon(p, bg, x, y, size):
    return f'<g transform="translate({x},{y}) scale({size / 100})">{icon(p, bg)}</g>'


def label(s, x, y, size=13, col=MUTED, w=600):
    t, _, _, _ = text("jakarta", w, s, size, 0)
    return f'<path d="{t}" transform="translate({x},{y})" fill="{col}"/>'


FX_BASE = {"grain": .22, "glow": .45, "blur": 7}   # ta recette, dose moyenne

PEN = [
    ("C0 actuel", "rampe linéaire jusqu’à 80 %", {}),
    ("C1 rampe plafonnée à 60 %", "toute la traînée un cran plus sombre", {"hi": .6}),
    ("C2 plafonnée à 45 %", "le point ressort seul", {"hi": .45}),
    ("C3 rampe en courbe, plafond 55 %", "monte lentement puis vite, sans dépasser 55 %", {"cv": 2.0, "hi": .55}),
    ("C4 avant-dernier forcé à 40 %", "le reste ne bouge pas", {"pen_op": .4}),
    ("C5 en cloche", "la traînée culmine au milieu et retombe avant le point", {"bell": True, "hi": .65}),
    ("C6 6 cercles, même pas", "on retire l’avant-dernier : un vide avant le point", {"n": 6, "keep_pitch": True}),
    ("C7 cercles qui rétrécissent", "les derniers cercles sont plus petits que le point", {"shrink": .22}),
    ("C8 avant-dernier très flou", "il devient une lueur plutôt qu’une forme", {"blur_last": 5}),
    ("C9 couleurs plus froides", "la traînée reste rouge sombre, seul le point est jaune-orange", {"hue": .45, "hi": .7}),
    ("C10 C3 + C9", "courbe + couleurs sombres", {"cv": 2.0, "hi": .55, "hue": .45}),
    ("C11 C1 + C7", "plafond 60 % + rétrécissement", {"hi": .6, "shrink": .2}),
]

# grille de dosage : lignes = flou, colonnes = grain/lueur du point
BLURS = [(0, "sans flou"), (4, "flou léger"), (7, "flou moyen"), (11, "flou fort")]
DOTS = [((.12, .25), "point : grain 12 %, lueur 25 %"), ((.22, .45), "point : grain 22 %, lueur 45 %"),
        ((.35, .65), "point : grain 35 %, lueur 65 %")]
GRID_BASE = {"cv": 2.0, "hi": .55}

Wd, M, GAP = 1900, 48, 20
o_ = [label("Planche 07 — ta recette : grain + lueur sur le point, flou dégressif sur le reste", M, 74, 32, INK_D, 800),
      label("1) le cercle juste avant le point, avec ta recette à dose moyenne · 2) grille de dosage · 3) la proposition finale", M, 106, 15, MUTED, 500)]
y = 140
o_.append(label("1 — Le cercle d’avant : comment l’adoucir", M, y + 16, 18, INK_D, 700))
y += 34
CW, CH = (Wd - 2 * M - 2 * GAP) // 3, 300
for i, (t, why, p) in enumerate(PEN):
    pp = {**FX_BASE, **p}
    x = M + (i % 3) * (CW + GAP)
    yy = y + (i // 3) * (CH + GAP)
    o_.append(f'<rect x="{x}" y="{yy}" width="{CW}" height="{CH}" rx="16" fill="{DARK}"/>'
              f'<rect x="{x}" y="{yy + 210}" width="{CW}" height="90" fill="{CARD}"/>'
              f'<rect x="{x}" y="{yy + 280}" width="{CW}" height="20" rx="0" fill="{CARD}"/>')
    o_.append(label(t, x + 18, yy + 28, 14, INK_D, 700))
    o_.append(label(why, x + 18, yy + 47, 12, MUTED, 500))
    o_.append(place(wordmark(pp, INK_D, DARK), x + 24, yy + 62, CW - 48, 140))
    o_.append(put_icon(pp, DARK, x + 18, yy + 222, 64))
    o_.append(put_icon(pp, LIGHT, x + 92, yy + 222, 64))
    o_.append(put_icon(pp, DARK, x + 166, yy + 238, 32))
    o_.append(place(wordmark(pp, INK_L, LIGHT), x + 214, yy + 226, CW - 232, 56) if False else "")
    o_.append(f'<rect x="{x + 214}" y="{yy + 222}" width="{CW - 232}" height="64" rx="10" fill="{LIGHT}"/>')
    o_.append(place(wordmark(pp, INK_L, LIGHT), x + 226, yy + 230, CW - 256, 48))
y += 4 * (CH + GAP) + 10
o_.append(label("2 — Dosage : flou de la traînée (lignes) × grain et lueur du point (colonnes)", M, y + 16, 18, INK_D, 700))
o_.append(label("traînée en courbe, plafond 55 % (C3)", M + 820, y + 16, 14, MUTED, 500))
y += 34
GH = 230
for r, (b, bl) in enumerate(BLURS):
    for c, ((g, l), dl) in enumerate(DOTS):
        pp = {**GRID_BASE, "blur": b, "grain": g, "glow": l}
        x = M + c * (CW + GAP)
        yy = y + r * (GH + GAP)
        o_.append(f'<rect x="{x}" y="{yy}" width="{CW}" height="{GH}" rx="16" fill="{DARK}"/>')
        o_.append(label(f"{bl} · {dl}", x + 18, yy + 28, 12.5, MUTED, 600))
        o_.append(place(wordmark(pp, INK_D, DARK), x + 20, yy + 44, CW - 170, 170))
        o_.append(put_icon(pp, DARK, x + CW - 140, yy + 56, 120))
        o_.append(f'<rect x="{x + CW - 140}" y="{yy + 56}" width="120" height="120" rx="27" fill="none" stroke="#ffffff1a"/>')
y += 4 * (GH + GAP) + 10
# proposition finale
FINAL = {"cv": 1.6, "hi": .55, "blur": 6, "bc": 1.4, "grain": .2, "glow": .4, "shrink": .12}
o_.append(label("3 — Ma proposition : courbe plafonnée à 55 % + léger rétrécissement, flou 6, grain 20 %, lueur 40 %", M, y + 16, 18, INK_D, 700))
y += 34
o_.append(f'<rect x="{M}" y="{y}" width="1100" height="420" rx="18" fill="{DARK}"/>')
o_.append(place(wordmark(FINAL, INK_D, DARK), M + 80, y + 90, 940, 240))
o_.append(f'<rect x="{M + 1120}" y="{y}" width="{Wd - 2 * M - 1120}" height="200" rx="18" fill="{LIGHT}"/>')
o_.append(place(wordmark(FINAL, INK_L, LIGHT), M + 1170, y + 40, Wd - 2 * M - 1220, 120))
o_.append(f'<rect x="{M + 1120}" y="{y + 220}" width="{Wd - 2 * M - 1120}" height="200" rx="18" fill="{CARD}"/>')
ix = M + 1144
for sz, dy in [(160, 240), (96, 272), (64, 288), (32, 304), (16, 312)]:
    o_.append(put_icon(FINAL, DARK, ix, y + dy, sz))
    ix += sz + 22
o_.append(put_icon(FINAL, LIGHT, ix, y + 272, 96))
y += 420 + M
H = y
head = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{Wd}" height="{H}" viewBox="0 0 {Wd} {H}">',
        '<defs><linearGradient id="gd" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
        '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient>' + "".join(defs) + "</defs>",
        f'<rect width="{Wd}" height="{H}" fill="#16161B"/>']
open(OUT, "w", encoding="utf8").write("\n".join(head + o_ + ["</svg>"]))
print(Wd, H)
