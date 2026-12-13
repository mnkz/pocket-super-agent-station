"""Planche 06 : grain fin, flou de vitesse et lueur, dosés progressivement."""
import sys
from wm import text, glyphs

OUT = sys.argv[1]
DARK, INK_D, LIGHT, INK_L, MUTED = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4"
STOPS = [(0, (0xFF, 0x2A, 0x00)), (.45, (0xFF, 0x7A, 0x00)), (1, (0xFF, 0xE4, 0x5C))]
uid = [0]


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
CS = [PC + (FX - PC) * k / N for k in range(N)]
RATIO = (FX - PC) / N / R0
OPS = [0.12 + (0.8 - 0.12) * k / (N - 1) for k in range(N)]


def disc_col(k, bg):
    return blend(ramp(0.12 + 0.6 * k / N), OPS[k], bg)


def age(k):  # 1 = le plus ancien cercle, 0 = le plus proche du point
    return (N - 1 - k) / (N - 1)


GRAY = '<feColorMatrix in="{i}" type="matrix" values=".33 .33 .33 0 0 .33 .33 .33 0 0 .33 .33 .33 0 0 0 0 0 0 1" result="{o}"/>'
TOALPHA = '<feColorMatrix in="{i}" type="matrix" values="0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 .33 .33 .33 0 0" result="{o}"/>'


def disc_filter(defs, blur, grain, dissolve, s):
    """Filtre d'un cercle : flou horizontal, grain, dissolution. s = échelle (taille de grain constante)."""
    if blur < 0.05 and grain < 0.01 and dissolve < 0.01:
        return ""
    i = nid("f")
    f = [f'<filter id="{i}" color-interpolation-filters="sRGB" x="-80%" y="-30%" width="260%" height="160%">']
    cur = "SourceGraphic"
    if blur >= 0.05:
        f.append(f'<feGaussianBlur in="{cur}" stdDeviation="{blur:.2f} {blur * 0.08:.2f}" result="a"/>')
        cur = "a"
    if grain >= 0.01:
        f.append(f'<feTurbulence type="fractalNoise" baseFrequency="{1.6 / s:.3f}" numOctaves="2" seed="4" result="n"/>')
        f.append(GRAY.format(i="n", o="m"))
        f.append(f'<feComposite in="{cur}" in2="m" operator="arithmetic" k1="0" k2="1" k3="{grain:.2f}" k4="{-grain / 2:.2f}" result="b"/>')
        f.append(f'<feComposite in="b" in2="{cur}" operator="in" result="c"/>')
        cur = "c"
    if dissolve >= 0.01:
        th = 0.3 + 0.45 * dissolve
        f.append(f'<feTurbulence type="fractalNoise" baseFrequency="{1.3 / s:.3f}" numOctaves="2" seed="11" result="n2"/>')
        f.append(TOALPHA.format(i="n2", o="na"))
        f.append(f'<feComponentTransfer in="na" result="nt"><feFuncA type="linear" slope="9" intercept="{-9 * th:.2f}"/></feComponentTransfer>')
        f.append(f'<feComposite in="{cur}" in2="nt" operator="in" result="d"/>')
        cur = "d"
    f.append("</filter>")
    defs.append("".join(f))
    return f' filter="url(#{i})"'


def grain_filter(defs, amt, s, freq=1.4):
    i = nid("gr")
    defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-20%" y="-20%" width="140%" height="140%">'
                f'<feTurbulence type="fractalNoise" baseFrequency="{freq / s:.3f}" numOctaves="2" seed="7" result="n"/>'
                + GRAY.format(i="n", o="m") +
                f'<feComposite in="SourceGraphic" in2="m" operator="arithmetic" k1="0" k2="1" k3="{amt:.2f}" k4="{-amt / 2:.2f}" result="b"/>'
                f'<feComposite in="b" in2="SourceGraphic" operator="in"/></filter>')
    return f' filter="url(#{i})"'


def blur_filter(defs, sd):
    i = nid("bl")
    defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-150%" y="-150%" width="400%" height="400%"><feGaussianBlur stdDeviation="{sd:.2f}"/></filter>')
    return f' filter="url(#{i})"'


def build(p, discs, fxy, R, ink, bg, defs, s, word=None):
    """p : paramètres. s : rapport R/R0 (pour garder grain et flou à la même échelle)."""
    fx, fy = fxy
    blur, grain, diss = p.get("blur", 0), p.get("grain", 0), p.get("dissolve", 0)
    bc, gc, dc = p.get("bc", 1.6), p.get("gc", 1.2), p.get("dc", 1.4)
    out = []
    # lueur (sous tout)
    glow = p.get("glow", 0)
    if glow:
        g = []
        for k, cx in discs:
            op = glow * (k / (N - 1)) ** 2 * 0.6
            if op > 0.02:
                g.append(f'<circle cx="{cx:.1f}" cy="{fy:.1f}" r="{R * 1.05:.1f}" fill="#FF5A00" opacity="{op:.2f}"/>')
        g.append(f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R * 1.25:.1f}" fill="#FF6A00" opacity="{min(1, glow):.2f}"/>')
        gl = f'<g{blur_filter(defs, R * 0.42 * p.get("glowsize", 1))}>{"".join(g)}</g>'
        if p.get("glowgrain"):
            gl = f'<g{grain_filter(defs, p.get("glowgrain"), s, 1.1)}>{gl}</g>'
        out.append(gl)
    # traînée de lumière
    if p.get("streak"):
        i = nid("sg")
        x0 = discs[0][1] - R
        defs.append(f'<linearGradient id="{i}" gradientUnits="userSpaceOnUse" x1="{x0}" y1="0" x2="{fx}" y2="0">'
                    f'<stop offset="0" stop-color="#FF3B00" stop-opacity="0"/><stop offset="1" stop-color="#FF8A00" stop-opacity="{p["streak"]}"/></linearGradient>')
        st = f'<rect x="{x0:.1f}" y="{fy - R * 0.55:.1f}" width="{fx - x0:.1f}" height="{R * 1.1:.1f}" rx="{R * 0.55:.1f}" fill="url(#{i})"{blur_filter(defs, R * 0.35)}/>'
        if p.get("glowgrain"):
            st = f'<g{grain_filter(defs, p.get("glowgrain"), s, 1.1)}>{st}</g>'
        out.append(st)
    # fantômes
    if p.get("ghost"):
        bf = blur_filter(defs, R * 0.12)
        for k, cx in discs:
            for j, op in [(1, .28), (2, .12)]:
                out.append(f'<circle cx="{cx - j * R * 0.35:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="{disc_col(k, bg)}" opacity="{op * p["ghost"] * (0.4 + age(k)):.2f}"{bf}/>')
    # cercles
    for k, cx in discs:
        a = age(k)
        flt = disc_filter(defs, blur * s * a ** bc, grain * a ** gc, diss * a ** dc, s)
        out.append(f'<circle cx="{cx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="{disc_col(k, bg)}"{flt}/>')
        if p.get("shade"):
            out.append(f'<circle cx="{cx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="url(#side)"{grain_filter(defs, p["shade"], s, 1.6)}/>')
    if word:
        out.append(f'<path d="{word}" fill="{ink}"/>')
    # point final
    fin = f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="url(#g)"/>'
    if p.get("dotgrain"):
        fin = f'<g{grain_filter(defs, p["dotgrain"], s)}>{fin}</g>'
    out.append(fin)
    if p.get("shade"):
        out.append(f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="url(#side)" opacity=".7"{grain_filter(defs, p["shade"], s, 1.6)}/>')
    return "".join(out)


def wordmark(p, ink, bg, defs):
    body = build(p, list(enumerate(CS)), (FX, -R0), R0, ink, bg, defs, 1.0, D)
    pad = R0 * (0.9 if p.get("glow") else 0.1)
    return body, (min(BB[0], CS[0] - R0) - 4, -2 * R0 - pad, FX + R0 + pad, BB[3] + 4)


def icon(p, bg, defs, R=19):
    discs = [(k, 50 - (N - k) * RATIO * R) for k in range(N)]
    i = nid("ic")
    return (f'<clipPath id="{i}"><rect width="100" height="100" rx="22.5"/></clipPath><g clip-path="url(#{i})">'
            f'<rect width="100" height="100" fill="{bg}"/>{build(p, discs, (50, 50), R, INK_D, bg, defs, R / R0)}</g>')


def place(bx, x, y, w, h):
    body, (a, b, c, d) = bx
    s = min(w / (c - a), h / (d - b))
    ox = x + (w - (c - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


def put_icon(p, bg, defs, x, y, size):
    return f'<g transform="translate({x},{y}) scale({size / 100})">{icon(p, bg, defs)}</g>'


def label(s, x, y, size=13, col=MUTED, w=600):
    t, _, _, _ = text("jakarta", w, s, size, 0)
    return f'<path d="{t}" transform="translate({x},{y})" fill="{col}"/>'


P = [
    ("P0 base V1", "pour comparer", {}),
    ("P1 flou progressif", "fort sur les vieux cercles, nul sur les derniers", {"blur": 9, "bc": 1.6}),
    ("P2 flou en queue seulement", "seuls les 3 premiers cercles filent", {"blur": 11, "bc": 3.2}),
    ("P3 grain progressif", "la traînée s’use avec l’âge, le point reste lisse", {"grain": .75, "gc": 1.1}),
    ("P4 dissolution", "les vieux cercles s’effritent en poussière", {"dissolve": .95, "dc": 1.3}),
    ("P5 lueur progressive", "la lumière monte le long de la traînée", {"glow": .85}),
    ("P6 lueur grainée", "seule la lueur a du grain, les formes restent nettes", {"glow": .95, "glowgrain": .9}),
    ("P7 traînée de lumière", "un faisceau doux passe derrière les cercles", {"streak": .75, "glow": .5}),
    ("P8 fantômes", "chaque cercle laisse deux échos derrière lui", {"ghost": 1}),
    ("P9 ombre grainée", "côté arrière de chaque cercle ombré au grain : volume discret", {"shade": .9}),
    ("P10 flou + lueur", "", {"blur": 8, "glow": .75}),
    ("P11 flou + grain progressif", "", {"blur": 8, "grain": .55}),
    ("P12 dissolution + lueur", "poussière à l’arrière, lumière à l’avant", {"dissolve": .85, "glow": .7}),
    ("P13 comète", "flou + dissolution + lueur grainée", {"blur": 7, "dissolve": .7, "dc": 2, "glow": .9, "glowgrain": .8}),
    ("P14 trio léger", "flou, grain et lueur grainée, à petite dose", {"blur": 5, "grain": .35, "glow": .55, "glowgrain": .7}),
    ("P15 trio fort", "les trois à fond", {"blur": 11, "grain": .7, "glow": 1.1, "glowgrain": .9, "glowsize": 1.3}),
    ("P16 point texturé + lueur grainée", "grain très fin dans le point seulement", {"dotgrain": .3, "glow": .8, "glowgrain": .8}),
    ("P17 faisceau grainé, cercles nets", "", {"streak": .9, "glowgrain": .9, "glow": .6}),
]
LADDERS = [
    ("Échelle A — trio : flou + grain + lueur grainée",
     lambda t: {"blur": 14 * t, "grain": .9 * t, "gc": .8, "glow": 1.3 * t, "glowgrain": .9, "glowsize": .8 + .6 * t}),
    ("Échelle B — comète : flou + dissolution + lueur grainée",
     lambda t: {"blur": 11 * t, "dissolve": t, "dc": 1.2, "glow": 1.2 * t, "glowgrain": .85}),
    ("Échelle C — faisceau grainé + flou",
     lambda t: {"streak": t, "glowgrain": .9, "glow": .8 * t, "blur": 10 * t, "bc": 2.0}),
    ("Échelle D — lueur grainée seule, de plus en plus large",
     lambda t: {"glow": .4 + .9 * t, "glowgrain": .9, "glowsize": .7 + .9 * t}),
]

Wd, M, GAP = 1900, 48, 22
defs = []
o_ = [label("Planche 06 — grain, flou, lueur : dosage progressif", M, 74, 34, INK_D, 800),
      label("Les effets montent le long de la traînée et laissent le point net. En bas : trois échelles d’intensité, de 20 % à 100 %.", M, 106, 15, MUTED, 500)]
CW, CH = (Wd - 2 * M - GAP) // 2, 250
y0 = 136
for i, (title, why, p) in enumerate(P):
    x = M + (i % 2) * (CW + GAP)
    y = y0 + (i // 2) * (CH + GAP)
    k = nid("k")
    o_.append(f'<clipPath id="{k}"><rect x="{x}" y="{y}" width="{CW}" height="{CH}" rx="16"/></clipPath><g clip-path="url(#{k})">'
              f'<rect x="{x}" y="{y}" width="{CW}" height="{CH}" fill="{DARK}"/>'
              f'<rect x="{x + 600}" y="{y}" width="{CW - 600}" height="{CH}" fill="{LIGHT}"/></g>')
    o_.append(label(title, x + 20, y + 30, 14, INK_D, 700))
    if why:
        o_.append(label(why, x + 20, y + 50, 12, MUTED, 500))
    o_.append(place(wordmark(p, INK_D, DARK, defs), x + 30, y + 66, 540, 160))
    o_.append(put_icon(p, DARK, defs, x + 622, y + 20, 132))
    o_.append(put_icon(p, DARK, defs, x + 770, y + 20, 56))
    o_.append(put_icon(p, DARK, defs, x + 770, y + 86, 32))
    o_.append(put_icon(p, DARK, defs, x + 812, y + 94, 16))
    o_.append(put_icon(p, LIGHT, defs, x + 622, y + 164, 64))
    o_.append(place(wordmark(p, INK_L, LIGHT, defs), x + 700, y + 172, 220, 48))
y = y0 + ((len(P) + 1) // 2) * (CH + GAP) + 10
STEPS = [.3, .55, .8, 1.0]
LW = (Wd - 2 * M - GAP) // 2
for title, fn in LADDERS:
    o_.append(label(title, M, y + 16, 16, INK_D, 700))
    y += 30
    for j, t in enumerate(STEPS):
        x = M + (j % 2) * (LW + GAP)
        yy = y + (j // 2) * (260 + GAP)
        p = fn(t)
        o_.append(f'<rect x="{x}" y="{yy}" width="{LW}" height="260" rx="14" fill="{DARK}"/>'
                  f'<rect x="{x + LW - 250}" y="{yy}" width="250" height="260" rx="14" fill="#1E1E25"/>')
        o_.append(label(f"{int(t * 100)} %", x + 18, yy + 28, 14, INK_D, 700))
        o_.append(place(wordmark(p, INK_D, DARK, defs), x + 30, yy + 44, LW - 310, 190))
        o_.append(put_icon(p, DARK, defs, x + LW - 225, yy + 30, 150))
        o_.append(put_icon(p, DARK, defs, x + LW - 225, yy + 196, 40))
        o_.append(put_icon(p, DARK, defs, x + LW - 175, yy + 204, 24))
        o_.append(put_icon(p, DARK, defs, x + LW - 141, yy + 208, 16))
    y += 2 * (260 + GAP) + 10
H = y + M - GAP
head = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{Wd}" height="{H}" viewBox="0 0 {Wd} {H}">',
        '<defs><linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
        '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient>'
        '<linearGradient id="side"><stop offset="0" stop-color="#000" stop-opacity=".55"/><stop offset=".6" stop-color="#000" stop-opacity="0"/></linearGradient>'
        + "".join(defs) + "</defs>",
        f'<rect width="{Wd}" height="{H}" fill="#16161B"/>']
open(OUT, "w", encoding="utf8").write("\n".join(head + o_ + ["</svg>"]))
print(Wd, H)
