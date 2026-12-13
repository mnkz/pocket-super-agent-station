"""Planche 05 : base V1 (couleurs pleines) + icône centrée, avec des effets."""
import sys
from wm import text, glyphs

OUT = sys.argv[1]
DARK, INK_D, LIGHT, INK_L, MUTED, CARD = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4", "#1E1E25"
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


def lighten(col, a):
    return blend(hx(col), 1 - a, "#FFFFFF")


# ---------- géométrie de base (V1) ----------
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


# ---------- effets ----------
# chaque effet : dict de fonctions optionnelles
#  disc(cx,cy,r,col,k,c) ; final(cx,cy,r,c) ; word(d,c) ; trail(s,c) ; all(s,c) ; under(c) (fond d'icône)
def plain_disc(cx, cy, r, col, k, c):
    return f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{col}"/>'


def plain_final(cx, cy, r, c):
    return f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#g)"/>'


def plain_word(d, c):
    return f'<path d="{d}" fill="{c["ink"]}"/>'


def ident(s, c):
    return s


E = {}


def eff(key, title, why, **fns):
    E[key] = (title, why, fns)


eff("base", "E0 base V1", "aucun effet, pour comparer")
eff("grain", "E1 grain fin", "bruit de pellicule sur les cercles, les lettres restent nettes",
    trail=lambda s, c: f'<g filter="url(#grain)">{s}</g>',
    final=lambda cx, cy, r, c: f'<g filter="url(#grain)">{plain_final(cx, cy, r, c)}</g>')
eff("grain2", "E2 gros grain risographie", "grain marqué, aspect imprimé",
    trail=lambda s, c: f'<g filter="url(#grain2)">{s}</g>',
    final=lambda cx, cy, r, c: f'<g filter="url(#grain2)">{plain_final(cx, cy, r, c)}</g>')
eff("grainall", "E3 grain partout", "lettres comprises : tout le logo a une texture",
    all=lambda s, c: f'<g filter="url(#grain)">{s}</g>')
eff("motion", "E4 flou de vitesse", "les cercles les plus anciens sont les plus flous : ça file vers le point",
    disc=lambda cx, cy, r, col, k, c: f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{col}" filter="url(#mb{N - k})"/>')
eff("bloom", "E5 lueur sur le point", "le point final irradie, comme un voyant allumé",
    final=lambda cx, cy, r, c: (f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r * 1.25:.1f}" fill="#FF6A00" opacity=".8" filter="url(#bloom)"/>'
                                + plain_final(cx, cy, r, c)))
eff("bloomall", "E6 lueur sur toute la traînée", "tout le dégradé rayonne, effet néon doux",
    trail=lambda s, c: f'<g filter="url(#bloomt)">{s}</g>',
    final=lambda cx, cy, r, c: (f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r * 1.2:.1f}" fill="#FF6A00" opacity=".7" filter="url(#bloom)"/>'
                                + plain_final(cx, cy, r, c)))
eff("soft", "E7 traînée floue, point net", "les cercles derrière sont doux, seul le point est net",
    trail=lambda s, c: f'<g filter="url(#soft)">{s}</g>')
eff("frost", "E8 verre dépoli", "flou fort derrière, lettres nettes posées dessus",
    trail=lambda s, c: f'<g filter="url(#frost)">{s}</g>')
eff("sphere", "E9 point en sphère", "reflet et ombre : le point devient une bille",
    final=lambda cx, cy, r, c: (plain_final(cx, cy, r, c)
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#shade)"/>'
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#spec)"/>'))
eff("planets", "E10 toutes en sphères", "chaque cercle est une bille, la traînée prend du volume",
    disc=lambda cx, cy, r, col, k, c: (plain_disc(cx, cy, r, col, k, c) + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#shade)"/>'),
    final=lambda cx, cy, r, c: (plain_final(cx, cy, r, c)
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#shade)"/>'
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#spec)"/>'))
eff("coins", "E11 ombres portées", "chaque cercle projette une ombre sur le précédent : pile de jetons",
    disc=lambda cx, cy, r, col, k, c: f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{col}" filter="url(#coin)"/>',
    final=lambda cx, cy, r, c: f'<g filter="url(#coin)">{plain_final(cx, cy, r, c)}</g>')
eff("rim", "E12 liseré de lumière", "le bord avant de chaque cercle s’éclaire",
    disc=lambda cx, cy, r, col, k, c: (f'<circle cx="{cx + r * 0.07:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{lighten(col, 0.45)}"/>'
                                       + plain_disc(cx, cy, r, col, k, c)))
eff("halftone", "E13 trame de points", "la traînée en trame d’imprimerie, le point plein",
    trail=lambda s, c: f'<g mask="url(#htm)">{s}</g>')
eff("scan", "E14 lignes d’écran", "fines lignes horizontales dans la traînée, esprit écran de contrôle",
    trail=lambda s, c: f'<g mask="url(#scm)">{s}</g>')
eff("chroma", "E15 aberration chromatique", "décalage rouge et bleu sur les lettres, effet signal",
    word=lambda d, c: (f'<path d="{d}" fill="#FF2A55" opacity=".85" transform="translate(-1.6,0)"/>'
                       f'<path d="{d}" fill="#2AD4FF" opacity=".85" transform="translate(1.6,0)"/>'
                       f'<path d="{d}" fill="{c["ink"]}"/>'))
eff("glowbg", "E16 halo grainé dans le fond", "une lueur orange texturée derrière le point",
    under=lambda c: (f'<circle cx="{c["fx"]:.1f}" cy="{c["fy"]:.1f}" r="{c["r"] * 3:.1f}" fill="url(#halo)" filter="url(#grain2)"/>'))
eff("outline", "E17 traînée en contours", "les cercles en traits fins, le point plein",
    disc=lambda cx, cy, r, col, k, c: f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r - 1.2:.1f}" fill="none" stroke="{col}" stroke-width="2.4"/>')
eff("glass", "E18 point en verre", "point translucide avec reflet, on devine la traînée à travers",
    final=lambda cx, cy, r, c: (f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#g)" opacity=".78"/>'
                                f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r - 1:.1f}" fill="none" stroke="#FFFFFF" stroke-opacity=".55" stroke-width="2"/>'
                                f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#spec)"/>'))
eff("combo1", "E19 combo : grain + lueur + flou de vitesse", "les trois effets les plus vivants ensemble",
    disc=lambda cx, cy, r, col, k, c: f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{col}" filter="url(#mb{N - k})"/>',
    trail=lambda s, c: f'<g filter="url(#grain)">{s}</g>',
    final=lambda cx, cy, r, c: (f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r * 1.25:.1f}" fill="#FF6A00" opacity=".8" filter="url(#bloom)"/>'
                                f'<g filter="url(#grain)">{plain_final(cx, cy, r, c)}</g>'))
eff("combo2", "E20 combo : sphère + ombres + grain", "volume, profondeur et texture",
    disc=lambda cx, cy, r, col, k, c: f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{col}" filter="url(#coin)"/>',
    trail=lambda s, c: f'<g filter="url(#grain)">{s}</g>',
    final=lambda cx, cy, r, c: (f'<g filter="url(#coin)">{plain_final(cx, cy, r, c)}</g>'
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#shade)"/>'
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#spec)"/>'))
eff("combo3", "E21 combo : halo grainé + point en sphère", "fond qui vibre, point en relief",
    under=lambda c: (f'<circle cx="{c["fx"]:.1f}" cy="{c["fy"]:.1f}" r="{c["r"] * 3:.1f}" fill="url(#halo)" filter="url(#grain2)"/>'),
    final=lambda cx, cy, r, c: (plain_final(cx, cy, r, c)
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#shade)"/>'
                                + f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="url(#spec)"/>'))
eff("combo4", "E22 combo : verre dépoli + lueur + grain", "doux, lumineux, texturé",
    trail=lambda s, c: f'<g filter="url(#frost)"><g filter="url(#grain)">{s}</g></g>',
    final=lambda cx, cy, r, c: (f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r * 1.25:.1f}" fill="#FF6A00" opacity=".8" filter="url(#bloom)"/>'
                                f'<g filter="url(#grain)">{plain_final(cx, cy, r, c)}</g>'))


def build(fns, discs, final_xy, r, ink, bg, word_d=None):
    c = {"ink": ink, "bg": bg, "fx": final_xy[0], "fy": final_xy[1], "r": r}
    disc = fns.get("disc", plain_disc)
    fin = fns.get("final", plain_final)
    trail = "".join(disc(cx, final_xy[1], r, disc_col(k, bg), k, c) for k, cx in discs)
    trail = fns.get("trail", ident)(trail, c)
    under = fns["under"](c) if "under" in fns else ""
    word = fns.get("word", plain_word)(word_d, c) if word_d else ""
    s = under + trail + word + fin(final_xy[0], final_xy[1], r, c)
    return fns.get("all", ident)(s, c)


def wordmark(fns, ink, bg):
    body = build(fns, list(enumerate(CS)), (FX, -R0), R0, ink, bg, D)
    pad = R0 * 2.2 if "under" in fns else 4
    return body, (min(BB[0], CS[0] - R0) - 4, -2 * R0 - pad, FX + R0 + pad, BB[3] + 4)


def icon(fns, bg, R=19):
    discs = [(k, 50 - (N - k) * RATIO * R) for k in range(N)]
    i = nid("ic")
    return (f'<clipPath id="{i}"><rect width="100" height="100" rx="22.5"/></clipPath><g clip-path="url(#{i})">'
            f'<rect width="100" height="100" fill="{bg}"/>{build(fns, discs, (50, 50), R, INK_D, bg)}</g>')


def place(bx, x, y, w, h):
    body, (a, b, c, d) = bx
    s = min(w / (c - a), h / (d - b))
    ox = x + (w - (c - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


def put_icon(fns, bg, x, y, size):
    return f'<g transform="translate({x},{y}) scale({size / 100})">{icon(fns, bg)}</g>'


def label(s, x, y, size=13, col=MUTED, w=600):
    t, _, _, _ = text("jakarta", w, s, size, 0)
    return f'<path d="{t}" transform="translate({x},{y})" fill="{col}"/>'


DEFS = """
<linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/><stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient>
<radialGradient id="spec" cx=".34" cy=".28" r=".42"><stop offset="0" stop-color="#fff" stop-opacity=".75"/><stop offset=".35" stop-color="#fff" stop-opacity=".25"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>
<radialGradient id="shade" cx=".42" cy=".38" r=".66"><stop offset=".55" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#3A0A00" stop-opacity=".55"/></radialGradient>
<radialGradient id="halo"><stop offset="0" stop-color="#FF6A00" stop-opacity=".75"/><stop offset=".5" stop-color="#FF3B00" stop-opacity=".3"/><stop offset="1" stop-color="#FF3B00" stop-opacity="0"/></radialGradient>
<filter color-interpolation-filters="sRGB" id="grain" x="-5%" y="-5%" width="110%" height="110%"><feTurbulence type="fractalNoise" baseFrequency="1.1" numOctaves="2" seed="3" result="n"/><feColorMatrix in="n" type="matrix" values=".33 .33 .33 0 0 .33 .33 .33 0 0 .33 .33 .33 0 0 0 0 0 0 1" result="m"/><feComposite in="SourceGraphic" in2="m" operator="arithmetic" k1="0" k2="1" k3=".38" k4="-.19" result="a"/><feComposite in="a" in2="SourceGraphic" operator="in"/></filter>
<filter color-interpolation-filters="sRGB" id="grain2" x="-5%" y="-5%" width="110%" height="110%"><feTurbulence type="fractalNoise" baseFrequency=".55" numOctaves="1" seed="8" result="n"/><feColorMatrix in="n" type="matrix" values=".33 .33 .33 0 0 .33 .33 .33 0 0 .33 .33 .33 0 0 0 0 0 0 1" result="m"/><feComposite in="SourceGraphic" in2="m" operator="arithmetic" k1="0" k2="1" k3=".8" k4="-.4" result="a"/><feComposite in="a" in2="SourceGraphic" operator="in"/></filter>
<filter color-interpolation-filters="sRGB" id="bloom" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="9"/></filter>
<filter color-interpolation-filters="sRGB" id="bloomt" x="-50%" y="-100%" width="200%" height="300%"><feGaussianBlur in="SourceGraphic" stdDeviation="7" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>
<filter color-interpolation-filters="sRGB" id="soft" x="-30%" y="-60%" width="160%" height="220%"><feGaussianBlur stdDeviation="2.6"/></filter>
<filter color-interpolation-filters="sRGB" id="frost" x="-30%" y="-60%" width="160%" height="220%"><feGaussianBlur stdDeviation="6"/></filter>
<filter color-interpolation-filters="sRGB" id="coin" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="-2.5" dy="1" stdDeviation="2.2" flood-color="#000" flood-opacity=".6"/></filter>
<pattern id="htp" width="3.4" height="3.4" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><circle cx="1.7" cy="1.7" r="1.25" fill="#fff"/></pattern>
<mask id="htm" maskUnits="userSpaceOnUse" x="-500" y="-500" width="2000" height="1000"><rect x="-500" y="-500" width="2000" height="1000" fill="url(#htp)"/></mask>
<pattern id="scp" width="4" height="2.6" patternUnits="userSpaceOnUse"><rect width="4" height="1.6" fill="#fff"/></pattern>
<mask id="scm" maskUnits="userSpaceOnUse" x="-500" y="-500" width="2000" height="1000"><rect x="-500" y="-500" width="2000" height="1000" fill="url(#scp)"/></mask>
""" + "".join(f'<filter color-interpolation-filters="sRGB" id="mb{k}" x="-60%" y="-10%" width="220%" height="120%"><feGaussianBlur stdDeviation="{k * 1.3:.1f} 0"/></filter>' for k in range(1, N + 1))

Wd, M = 1900, 48
COLS, GAP = 2, 22
CW = (Wd - 2 * M - GAP) // 2
CH = 270
o_ = [label("Planche 05 — effets sur la base V1", M, 74, 34, INK_D, 800),
      label("Base : couleurs pleines, 7 cercles, icône centrée. Chaque carte : le mot en sombre, puis l’icône en sombre et en clair, et le mot en clair.", M, 106, 15, MUTED, 500)]
y0 = 136
keys = list(E)
for i, key in enumerate(keys):
    title, why, fns = E[key]
    x = M + (i % COLS) * (CW + GAP)
    y = y0 + (i // COLS) * (CH + GAP)
    k = nid("k")
    o_.append(f'<clipPath id="{k}"><rect x="{x}" y="{y}" width="{CW}" height="{CH}" rx="16"/></clipPath><g clip-path="url(#{k})">'
              f'<rect x="{x}" y="{y}" width="{CW}" height="{CH}" fill="{DARK}"/>'
              f'<rect x="{x + 560}" y="{y}" width="{CW - 560}" height="{CH}" fill="{LIGHT}"/></g>')
    o_.append(label(title, x + 20, y + 30, 14, INK_D, 700))
    o_.append(label(why, x + 20, y + 50, 12, MUTED, 500))
    o_.append(place(wordmark(fns, INK_D, DARK), x + 34, y + 78, 500, 160))
    o_.append(put_icon(fns, DARK, x + 584, y + 22, 128))
    o_.append(put_icon(fns, LIGHT, x + 728, y + 22, 128))
    o_.append(f'<rect x="{x + 728}" y="{y + 22}" width="128" height="128" rx="28.8" fill="none" stroke="#00000014"/>')
    o_.append(put_icon(fns, DARK, x + 584, y + 168, 40))
    o_.append(put_icon(fns, DARK, x + 634, y + 176, 24))
    o_.append(put_icon(fns, DARK, x + 668, y + 180, 16))
    o_.append(place(wordmark(fns, INK_L, LIGHT), x + 700, y + 170, 150, 40))
H = y0 + ((len(keys) + 1) // 2) * (CH + GAP) - GAP + M
head = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{Wd}" height="{H}" viewBox="0 0 {Wd} {H}">',
        f"<defs>{DEFS}</defs>", f'<rect width="{Wd}" height="{H}" fill="#16161B"/>']
open(OUT, "w", encoding="utf8").write("\n".join(head + o_ + ["</svg>"]))
print(Wd, H)
