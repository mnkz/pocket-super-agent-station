"""Planche 02 : itérations sur le mot « psas. »."""
import sys
from wm import text

OUT = sys.argv[1]
DARK, INK_D, LIGHT, INK_L, MUTED = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4"
G = "url(#g)"

uid = [0]


def nid(p):
    uid[0] += 1
    return f"{p}{uid[0]}"


def circ(cx, cy, r, fill=G, extra=""):
    return f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{fill}" {extra}/>'


# --- traitements : f(c) -> (derrière, devant, (minx,miny,maxx,maxy) en plus) ---
# c : W fin du texte, xh hauteur d'x, ink, bg, r rayon du point, dx centre x du point
def base(c):
    return "", circ(c["dx"], -c["r"], c["r"]), (0, 0, c["dx"] + c["r"], 0)


def big(c):
    r = c["xh"] * 0.36
    x = c["W"] + 6 + r
    return "", circ(x, -r, r), (0, 0, x + r, 0)


def huge(c):
    r = c["xh"] / 2
    x = c["W"] + 7 + r
    return "", circ(x, -r, r), (0, 0, x + r, 0)


def glow(c):
    i = nid("bl")
    b = (f'<filter id="{i}" x="-2" y="-2" width="5" height="5"><feGaussianBlur stdDeviation="{c["r"]*0.9:.1f}"/></filter>'
         + circ(c["dx"], -c["r"], c["r"] * 1.5, "#FF6A00", f'opacity=".75" filter="url(#{i})"'))
    return b, circ(c["dx"], -c["r"], c["r"]), (0, 0, c["dx"] + c["r"] * 2, 0)


def trail(c):
    r, y = c["r"], -c["r"]
    x0 = c["W"] + 6 + r
    s = "".join(circ(x0 + k * r * 0.9, y, r, c["ink"], f'opacity="{op}"') for k, op in enumerate([.18, .4]))
    x = x0 + 2 * r * 0.9 + r * 0.5
    return "", s + circ(x, y, r), (0, 0, x + r, 0)


def ring(c):
    r = c["r"] * 1.25
    x = c["W"] + 6 + r
    return "", (f'<circle cx="{x}" cy="{-r}" r="{r - 2.5}" fill="none" stroke="{c["ink"]}" stroke-width="5"/>'
                + circ(x, -r, r * 0.5)), (0, 0, x + r, 0)


def pulse(c):
    r = c["r"]; x = c["W"] + 6 + r * 2.4
    s = "".join(f'<circle cx="{x}" cy="{-r}" r="{r * k}" fill="none" stroke="#FF8A00" stroke-width="2.2" opacity="{op}"/>'
                for k, op in [(1.7, .55), (2.4, .25)])
    return s, circ(x, -r, r), (0, -r * 3.4, x + r * 2.4, r * 1.4)


def dock(c):
    r, x = c["r"], c["dx"]
    rail = f'<rect x="0" y="16" width="{x + r}" height="7" rx="3.5" fill="{c["ink"]}" opacity=".9"/>'
    return "", rail + circ(x, -r, r), (0, 0, x + r, 25)


def dock_g(c):
    r, x = c["r"], c["dx"]
    i = nid("gl")
    rail = (f'<linearGradient id="{i}"><stop offset="0" stop-color="{c["ink"]}" stop-opacity="0"/>'
            f'<stop offset=".7" stop-color="#FF4A00"/><stop offset="1" stop-color="#FFC23A"/></linearGradient>'
            f'<rect x="0" y="16" width="{x + r}" height="6" rx="3" fill="url(#{i})"/>')
    return "", rail + circ(x, -r, r), (0, 0, x + r, 24)


def exponent(c):
    r = c["r"] * 0.95
    x = c["W"] + 5 + r
    return "", circ(x, -c["xh"] + r - 2, r), (0, 0, x + r, 0)


def sunrise(c):
    r = c["xh"] * 0.42
    x = c["W"] + 6 + r
    return "", f'<path d="M{x - r} 0 A{r} {r} 0 0 1 {x + r} 0 Z" fill="{G}"/>', (0, 0, x + r, 0)


def square(c):
    r = c["r"]
    x = c["W"] + 6
    return "", f'<rect x="{x}" y="{-2 * r}" width="{2 * r}" height="{2 * r}" rx="{r * 0.45}" fill="{G}"/>', (0, 0, x + 2 * r, 0)


def colon(c):
    r = c["r"] * 0.9
    x = c["W"] + 6 + r
    return "", circ(x, -c["xh"] + r, r, c["ink"], 'opacity=".3"') + circ(x, -r, r), (0, 0, x + r, 0)


def ellipsis(c):
    r = c["r"] * 0.8
    x0 = c["W"] + 6 + r
    s = circ(x0, -r, r, c["ink"], 'opacity=".22"') + circ(x0 + r * 2.7, -r, r, c["ink"], 'opacity=".5"') + circ(x0 + r * 5.4, -r, r)
    return "", s, (0, 0, x0 + r * 6.4, 0)


def toggle(c):
    r = c["r"] * 0.85
    h = 2 * r + 12
    x = c["W"] + 8
    w = h * 1.75
    return "", (f'<rect x="{x}" y="{-h}" width="{w}" height="{h}" rx="{h / 2}" fill="none" stroke="{c["ink"]}" stroke-width="5"/>'
                + circ(x + w - h / 2, -h / 2, r)), (0, 0, x + w, 0)


def cursor(c):
    x = c["W"] + 7
    return "", f'<rect x="{x}" y="-10" width="{c["xh"] * 0.62}" height="10" rx="2" fill="{G}"/>', (0, 0, x + c["xh"] * 0.62, 0)


def satellite(c):
    r = c["r"]; x = c["W"] + 6 + r * 2.1
    s = (f'<circle cx="{x}" cy="{-r}" r="{r * 2}" fill="none" stroke="{c["ink"]}" stroke-width="1.6" opacity=".35"/>'
         + circ(x + r * 1.41, -r - r * 1.41, r * 0.32, c["ink"]))
    return "", s + circ(x, -r, r), (0, -r * 3.2, x + r * 2.1, r)


def behind(c):
    R = c["xh"] * 0.95
    x = c["W"] - R * 0.15
    i = nid("bl")
    b = (f'<filter id="{i}" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="14"/></filter>'
         + circ(x, -c["xh"] / 2, R, G, f'filter="url(#{i})" opacity=".85"'))
    return b, "", (0, -R - 10, x + R, 10)


def sun_back(c):
    R = c["xh"] * 0.8
    x = c["W"] + 6
    return circ(x, -c["xh"] / 2 - 4, R), "", (0, 0, x + R, 0)


def beam(c):
    r, x = c["r"], c["dx"]
    i = nid("gb")
    s = (f'<linearGradient id="{i}"><stop offset="0" stop-color="#FFD84A"/><stop offset="1" stop-color="#FF3B0A" stop-opacity="0"/></linearGradient>'
         f'<rect x="{x}" y="{-r - 2.5}" width="{r * 7}" height="5" rx="2.5" fill="url(#{i})"/>')
    return s, circ(x, -r, r), (0, 0, x + r * 7, 0)


def split(c):
    r, x = c["r"] * 1.1, c["W"] + 6 + c["r"] * 1.1
    s = (f'<path d="M{x - r} {-r} A{r} {r} 0 0 1 {x + r} {-r} Z" fill="{G}"/>'
         f'<path d="M{x - r} {-r + 4} A{r} {r} 0 0 0 {x + r} {-r + 4} Z" fill="{c["ink"]}"/>')
    return "", s, (0, 0, x + r, 0)


def double(c):
    r = c["r"]
    x = c["W"] + 6 + r
    s = circ(x + r * 0.9, -r, r, c["ink"], 'opacity=".9"') + circ(x, -r, r)
    return "", s, (0, 0, x + r * 1.9, 0)


def stack_tag(c):
    r, x = c["r"], c["dx"]
    t, w, _, _ = text("jakarta", 600, "POCKET SUPER AGENT STATION", 11.5, 0.16)
    tag = f'<path d="{t}" transform="translate(4,{40})" fill="{c["ink"]}" opacity=".55"/>'
    return "", circ(x, -r, r) + tag, (0, 0, max(x + r, w), 44)


def bracket(c):
    r, x = c["r"], c["dx"]
    h = c["xh"] + 26
    s = (f'<path d="M-14 {-c["xh"] - 13} h-6 v{h} h6" fill="none" stroke="{c["ink"]}" stroke-width="5" opacity=".5"/>'
         f'<path d="M{x + r + 14} {-c["xh"] - 13} h6 v{h} h-6" fill="none" stroke="{c["ink"]}" stroke-width="5" opacity=".5"/>')
    return s, circ(x, -r, r), (-22, -c["xh"] - 16, x + r + 22, 16)


def outline_word(c):
    return "", circ(c["dx"], -c["r"], c["r"]), (0, 0, c["dx"] + c["r"], 0)


# (titre, police, graisse, interlettrage, traitement, options)
V = [
    ("A1 base : Jakarta 800", "jakarta", 800, -0.04, base, {}),
    ("A2 Jakarta 600, plus fin", "jakarta", 600, -0.04, base, {}),
    ("A3 Geist 800", "geist", 800, -0.05, base, {}),
    ("A4 Sora 700", "sora", 700, -0.05, base, {}),
    ("A5 Outfit 700, rond", "outfit", 700, -0.03, base, {}),
    ("A6 Unbounded 700, large", "unbounded", 700, -0.04, base, {}),
    ("A7 Space Grotesk 700", "grotesk", 700, -0.05, base, {}),
    ("A8 Inter Tight 900", "intertight", 900, -0.05, base, {}),
    ("B1 gros point", "jakarta", 800, -0.04, big, {}),
    ("B2 point = hauteur d’x", "jakarta", 800, -0.04, huge, {}),
    ("B3 point en lueur", "jakarta", 800, -0.04, glow, {}),
    ("B4 traînée (pluriel)", "jakarta", 800, -0.04, trail, {}),
    ("B5 voyant : anneau + cœur", "jakarta", 800, -0.04, ring, {}),
    ("B6 émetteur : ondes", "jakarta", 800, -0.04, pulse, {}),
    ("B7 dock : rail sous le mot", "jakarta", 800, -0.04, dock, {}),
    ("B8 rail en dégradé", "jakarta", 800, -0.04, dock_g, {}),
    ("B9 point en exposant", "jakarta", 800, -0.04, exponent, {}),
    ("B10 soleil levant", "jakarta", 800, -0.04, sunrise, {}),
    ("B11 point carré (LED)", "jakarta", 800, -0.04, square, {}),
    ("B12 deux-points : un dort, un bosse", "jakarta", 800, -0.04, colon, {}),
    ("B13 « … » qui s’allume", "jakarta", 800, -0.04, ellipsis, {}),
    ("B14 interrupteur ON", "jakarta", 800, -0.04, toggle, {}),
    ("B15 curseur", "jakarta", 800, -0.04, cursor, {}),
    ("B16 satellite en orbite", "jakarta", 800, -0.04, satellite, {}),
    ("C1 halo derrière le mot", "jakarta", 800, -0.04, behind, {}),
    ("C2 soleil derrière le s", "jakarta", 800, -0.04, sun_back, {}),
    ("C3 faisceau", "jakarta", 800, -0.04, beam, {}),
    ("C4 point coupé : couvercle", "jakarta", 800, -0.04, split, {}),
    ("C5 deux points superposés", "jakarta", 800, -0.04, double, {}),
    ("C6 bloc avec nom complet", "jakarta", 800, -0.04, stack_tag, {}),
    ("C7 entre crochets", "jakarta", 800, -0.04, bracket, {}),
    ("C8 mot en contour", "jakarta", 800, -0.04, outline_word, {"outline": True}),
]


def wordmark(v, ink, bg):
    title, fname, w, tr, fn, opt = v
    d, W, bb, xh = text(fname, w, "psas", 100, tr)
    r = 13
    c = dict(W=W, xh=xh, ink=ink, bg=bg, r=r, dx=W + 6 + r)
    back, front, ext = fn(c)
    minx = min(bb[0], ext[0]); maxx = max(bb[2], ext[2])
    miny = min(bb[1], ext[1], -xh); maxy = max(bb[3], ext[3])
    if opt.get("outline"):
        word = f'<path d="{d}" fill="none" stroke="{ink}" stroke-width="3.5"/>'
    else:
        word = f'<path d="{d}" fill="{ink}"/>'
    return back + word + front, (minx, miny, maxx, maxy)


def place(v, ink, bg, x, y, w, h):
    body, (a, b, c2, d) = wordmark(v, ink, bg)
    s = min(w / (c2 - a), h / (d - b))
    ox = x + (w - (c2 - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


COLS, CW, CH, GAP, M, HEAD = 4, 420, 270, 22, 48, 130
ROWS = (len(V) + COLS - 1) // COLS
W = M * 2 + COLS * CW + (COLS - 1) * GAP
H = HEAD + ROWS * CH + (ROWS - 1) * GAP + M
o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">',
     '<defs><linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
     '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient></defs>',
     f'<rect width="{W}" height="{H}" fill="#16161B"/>']
t, tw, _, _ = text("jakarta", 800, "Planche 02 — psas.", 34, -0.03)
o.append(f'<path d="{t}" transform="translate({M},74)" fill="{INK_D}"/>')
t, _, _, _ = text("jakarta", 500, f"{len(V)} variantes du mot · A : la typo · B : le point · C : un élément en plus · bande claire : petit format", 15, 0)
o.append(f'<path d="{t}" transform="translate({M},106)" fill="{MUTED}"/>')
for i, v in enumerate(V):
    cx, cy = M + (i % COLS) * (CW + GAP), HEAD + (i // COLS) * (CH + GAP)
    o.append(f'<g transform="translate({cx},{cy})"><clipPath id="k{i}"><rect width="{CW}" height="{CH}" rx="16"/></clipPath>'
             f'<g clip-path="url(#k{i})"><rect width="{CW}" height="{CH}" fill="{DARK}"/><rect y="196" width="{CW}" height="74" fill="{LIGHT}"/></g>')
    lab, _, _, _ = text("jakarta", 600, v[0], 12.5, 0)
    o.append(f'<path d="{lab}" transform="translate(20,28)" fill="{MUTED}"/></g>')
    o.append(place(v, INK_D, DARK, cx + 40, cy + 52, CW - 80, 120))
    o.append(place(v, INK_L, LIGHT, cx + 22, cy + 214, 150, 38))
    o.append(place(v, INK_L, LIGHT, cx + 200, cy + 222, 70, 22))
    # icône d'app : tuile sombre + le point traité seul
    o.append(f'<rect x="{cx + CW - 76}" y="{cy + 208}" width="52" height="52" rx="13" fill="{DARK}"/>')
    o.append(circ(cx + CW - 50, cy + 234, 13))
o.append("</svg>")
open(OUT, "w", encoding="utf8").write("\n".join(o))
print(W, H)
