"""Planche 04 : T2 nettoyé + icône I2 au même écartement."""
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


def disc(cx, cy, r, t, op, bg, opaque):
    rgb = ramp(0.12 + 0.6 * t)
    if opaque:
        return f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{blend(rgb, op, bg)}"/>'
    return f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{blend(rgb, 1, bg)}" opacity="{op:.2f}"/>'


def layout(o):
    """Centres des cercles de traînée, centre du point final, R, données du mot."""
    fname, w, tr = o.get("font", "jakarta"), o.get("w", 800), o.get("tr", -0.04)
    d, W, bb, xh = text(fname, w, "psas", 100, tr)
    R = xh / 2
    gb = glyphs(fname, w, "psas", 100, tr)
    p_c = gb[0][2] - R
    letters = [p_c] + [(g[0] + g[2]) / 2 for g in gb[1:]]
    kind = o.get("kind", "even")
    if kind == "letters":
        step = (letters[-1] - letters[0]) / 3
        fx = letters[-1] + step * o.get("last", 1.0)
        cs = letters[:]
        if o.get("half"):
            cs = [letters[0] + step * k / 2 for k in range(7)]
    else:
        fx = W + o.get("gap", 14) + R
        n = o.get("n", 7)
        cs = [p_c + (fx - p_c) * k / n for k in range(n)]
    return d, bb, R, cs, fx


def wordmark(o, ink, bg):
    d, bb, R, cs, fx = layout(o)
    lo, hi = o.get("op", (0.12, 0.8))
    opaque = o.get("opaque", True)
    n = len(cs)
    s = "".join(disc(cx, -R, R, k / n, lo + (hi - lo) * (k / max(1, n - 1)) ** o.get("curve", 1), bg, opaque)
                for k, cx in enumerate(cs))
    ko = o.get("ko", 0)
    word = (f'<path d="{d}" fill="{ink}" stroke="{bg}" stroke-width="{ko}" stroke-linejoin="round" paint-order="stroke"/>'
            if ko else f'<path d="{d}" fill="{ink}"/>')
    body = s + word + f'<circle cx="{fx:.1f}" cy="{-R:.1f}" r="{R:.1f}" fill="url(#g)"/>'
    return body, (min(bb[0], cs[0] - R), -2 * R - 1, fx + R, bb[3])


def icon(o, bg):
    """I2 : point + traînée venant de la gauche, même écartement relatif que le mot."""
    _, _, R0, cs, fx = layout(o)
    pts = cs + [fx]
    steps = [b - a for a, b in zip(pts, pts[1:])]
    ratio = sum(steps) / len(steps) / R0
    R = o.get("iR", 19)
    cx = o.get("icx", 50)
    lo, hi = o.get("op", (0.12, 0.8))
    opaque = o.get("opaque", True)
    n = len(cs)
    s = []
    for k in range(n):  # k=0 le plus loin
        x = cx - (n - k) * ratio * R
        s.append(disc(x, 50, R, k / n, lo + (hi - lo) * (k / max(1, n - 1)) ** o.get("curve", 1), bg, opaque))
    i = nid("ic")
    return (f'<clipPath id="{i}"><rect width="100" height="100" rx="22.5"/></clipPath><g clip-path="url(#{i})">'
            f'<rect width="100" height="100" fill="{bg}"/>{"".join(s)}<circle cx="{cx}" cy="50" r="{R}" fill="url(#g)"/></g>')


def place(bx, x, y, w, h):
    body, (a, b, c, d) = bx
    s = min(w / (c - a), h / (d - b))
    ox = x + (w - (c - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


def put_icon(o, bg, x, y, size):
    return f'<g transform="translate({x},{y}) scale({size / 100})">{icon(o, bg)}</g>'


def label(s, x, y, size=13, col=MUTED, w=600):
    t, _, _, _ = text("jakarta", w, s, size, 0)
    return f'<path d="{t}" transform="translate({x},{y})" fill="{col}"/>'


V = [
    ("V0 T2 d’origine (pour comparer)", "transparences qui s’additionnent, cercle dans le p, point collé au s",
     {"opaque": False, "gap": 7}),
    ("V1 couleurs pleines", "chaque cercle couvre le précédent : bords nets, plus de taches ; point décollé",
     {}),
    ("V2 couleurs pleines + lettres détourées", "un liseré de fond sépare les lettres des cercles",
     {"ko": 7}),
    ("V3 un cercle par lettre", "les cercles tombent pile sur p, s, a, s : le rythme suit le mot",
     {"kind": "letters", "ko": 7}),
    ("V4 un cercle par lettre, sans liseré", "même rythme, lettres posées directement",
     {"kind": "letters"}),
    ("V5 rythme des lettres + demi-pas", "7 cercles, deux par lettre : traînée plus fluide",
     {"kind": "letters", "half": True, "ko": 6}),
    ("V6 un cercle par lettre, départ plus doux", "le p et le premier s presque éteints, ça s’allume en fin de mot",
     {"kind": "letters", "ko": 7, "op": (0.06, 0.75), "curve": 1.8}),
    ("V7 5 cercles réguliers", "moins de cercles, pas régulier du p au point",
     {"n": 5, "ko": 7}),
]

Wd, M = 1900, 48
o_ = [label("Planche 04 — T2 nettoyé, icône I2 au même écartement", M, 74, 34, INK_D, 800),
      label("Chaque ligne : le mot (sombre, clair) et son icône dont la traînée garde le même écart entre cercles, rapporté à leur taille.", M, 106, 15, MUTED, 500)]
y, RH, GAP = 136, 250, 22
for name, why, opt in V:
    k = nid("k")
    o_.append(f'<clipPath id="{k}"><rect x="{M}" y="{y}" width="{Wd - 2 * M}" height="{RH}" rx="16"/></clipPath><g clip-path="url(#{k})">'
              f'<rect x="{M}" y="{y}" width="{Wd - 2 * M}" height="{RH}" fill="{DARK}"/>'
              f'<rect x="{M + 820}" y="{y}" width="420" height="{RH}" fill="{LIGHT}"/>'
              f'<rect x="{M + 1240}" y="{y}" width="{Wd - 2 * M - 1240}" height="{RH}" fill="{CARD}"/></g>')
    o_.append(label(name, M + 22, y + 30, 14, INK_D, 700))
    o_.append(label(why, M + 22, y + 50, 12.5, MUTED, 500))
    o_.append(place(wordmark(opt, INK_D, DARK), M + 50, y + 78, 720, 140))
    o_.append(place(wordmark(opt, INK_L, LIGHT), M + 850, y + 100, 360, 90))
    ix = M + 1266
    o_.append(put_icon({**opt, "iR": 19}, DARK, ix, y + 30, 150))
    o_.append(put_icon({**opt, "iR": 16, "icx": 66}, DARK, ix + 170, y + 30, 150))
    o_.append(label("centré", ix + 50, y + 196, 11))
    o_.append(label("décalé", ix + 220, y + 196, 11))
    o_.append(put_icon(opt, DARK, ix + 340, y + 30, 64))
    o_.append(put_icon(opt, LIGHT, ix + 340, y + 112, 64))
    o_.append(put_icon(opt, DARK, ix + 420, y + 30, 32))
    o_.append(put_icon(opt, LIGHT, ix + 420, y + 72, 32))
    o_.append(put_icon(opt, DARK, ix + 464, y + 30, 16))
    o_.append(put_icon(opt, LIGHT, ix + 464, y + 56, 16))
    o_.append(put_icon({**opt, "iR": 16, "icx": 66}, LIGHT, ix + 170, y + 204, 36))
    o_.append(place(wordmark(opt, INK_D, CARD), ix + 214, y + 206, 120, 30))
    y += RH + GAP
H = y + M - GAP
head = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{Wd}" height="{H}" viewBox="0 0 {Wd} {H}">',
        '<defs><linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
        '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient></defs>',
        f'<rect width="{Wd}" height="{H}" fill="#16161B"/>']
open(OUT, "w", encoding="utf8").write("\n".join(head + o_ + ["</svg>"]))
print(Wd, H)
