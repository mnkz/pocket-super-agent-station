"""Planche 03 : « psas● » avec traînée de cercles depuis le p, et icône hors cadre."""
import sys
from wm import text, font

OUT = sys.argv[1]
DARK, INK_D, LIGHT, INK_L, MUTED = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4"
STOPS = [(0, (0xFF, 0x2A, 0x00)), (.45, (0xFF, 0x7A, 0x00)), (1, (0xFF, 0xE4, 0x5C))]
uid = [0]


def nid(p):
    uid[0] += 1
    return f"{p}{uid[0]}"


def lerp_col(t):
    for (a, ca), (b, cb) in zip(STOPS, STOPS[1:]):
        if t <= b:
            u = (t - a) / (b - a)
            return "#%02X%02X%02X" % tuple(round(x + (y - x) * u) for x, y in zip(ca, cb))
    return "#FFE45C"


def p_bowl(fname, w, size=100):
    """Centre du rond du p : bord droit du glyphe moins une demi-hauteur d'x."""
    _, _, bb, xh = text(fname, w, "p", size, 0)
    return bb[2] - xh / 2, -xh / 2, xh / 2


# ---------- mot ----------
def wordmark(o, ink, bg):
    fname, w, tr = o.get("font", "jakarta"), o.get("w", 800), o.get("tr", -0.04)
    d, W, bb, xh = text(fname, w, "psas", 100, tr)
    px, py, R = p_bowl(fname, w)
    R *= o.get("rs", 1.0)
    gap = o.get("gap", 7)
    fx = W + gap + R
    n = o.get("n", 7)
    lo, hi = o.get("op", (0.10, 0.85))
    mode = o.get("mode", "solid")
    s = []
    for k in range(n):  # cercles intermédiaires (sans le dernier)
        t = k / n
        cx = px + (fx - px) * t
        op = lo + (hi - lo) * (t ** o.get("curve", 1.0))
        r = R * (o.get("grow", 1.0) + (1 - o.get("grow", 1.0)) * t)
        if mode == "solid":
            s.append(f'<circle cx="{cx:.1f}" cy="{-R:.1f}" r="{r:.1f}" fill="#FF6A00" opacity="{op:.2f}"/>')
        elif mode == "spectrum":
            s.append(f'<circle cx="{cx:.1f}" cy="{-R:.1f}" r="{r:.1f}" fill="{lerp_col(0.15 + 0.6 * t)}" opacity="{op:.2f}"/>')
        elif mode == "ring":
            s.append(f'<circle cx="{cx:.1f}" cy="{-R:.1f}" r="{r - 1.5:.1f}" fill="none" stroke="#FF7A00" stroke-width="3" opacity="{min(1, op + .1):.2f}"/>')
        elif mode == "ink":
            s.append(f'<circle cx="{cx:.1f}" cy="{-R:.1f}" r="{r:.1f}" fill="{ink}" opacity="{op * 0.35:.2f}"/>')
    final = f'<circle cx="{fx:.1f}" cy="{-R:.1f}" r="{R:.1f}" fill="url(#g)"/>'
    ko = o.get("ko", 0)
    word = (f'<path d="{d}" fill="{ink}" stroke="{bg}" stroke-width="{ko}" stroke-linejoin="round" paint-order="stroke"/>'
            if ko else f'<path d="{d}" fill="{ink}"/>')
    if o.get("over"):  # cercles au-dessus des lettres, en fusion
        body = word + f'<g style="mix-blend-mode:screen">{"".join(s)}</g>' + final
    else:
        body = "".join(s) + word + final
    tag = ""
    ext = 0
    if o.get("tag"):
        t, tw, _, _ = text("jakarta", 600, "POCKET SUPER AGENT STATION", 12.5, 0.2)
        tag = f'<path d="{t}" transform="translate(3,44)" fill="{ink}" opacity=".5"/>'
        ext = 48
    return body + tag, (min(bb[0], px - R), -2 * R - 2, fx + R, max(bb[3], ext))


def place(body_box, x, y, w, h):
    body, (a, b, c, d) = body_box
    s = min(w / (c - a), h / (d - b))
    ox = x + (w - (c - a) * s) / 2 - a * s
    oy = y + (h - (d - b) * s) / 2 - b * s
    return f'<g transform="translate({ox:.1f},{oy:.1f}) scale({s:.4f})">{body}</g>'


# ---------- icône (repère 100x100) ----------
def icon(o, bg):
    R = o.get("R", 24)
    cx, cy = o.get("cx", 50), o.get("cy", 50)
    step = o.get("step", 0.55) * R
    dx, dy = o.get("dir", (1, 0))
    n = o.get("n", 5)
    i = nid("ic")
    trail = []
    for k in range(n, 0, -1):
        op = o.get("op0", 0.75) * (1 - (k - 1) / n) ** 1.3
        x, y = cx + dx * step * k, cy + dy * step * k
        col = lerp_col(max(0, 0.5 - 0.08 * k)) if o.get("spectrum") else "#FF6A00"
        trail.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{R}" fill="{col}" opacity="{op:.2f}"/>')
    return (f'<clipPath id="{i}"><rect width="100" height="100" rx="22.5"/></clipPath>'
            f'<g clip-path="url(#{i})"><rect width="100" height="100" fill="{bg}"/>{"".join(trail)}'
            f'<circle cx="{cx}" cy="{cy}" r="{R}" fill="url(#g)"/></g>')


def put_icon(o, bg, x, y, size):
    return f'<g transform="translate({x},{y}) scale({size / 100})">{icon(o, bg)}</g>'


def label(s, x, y, size=13, col=MUTED, w=600):
    t, _, _, _ = text("jakarta", w, s, size, 0)
    return f'<path d="{t}" transform="translate({x},{y})" fill="{col}"/>'


WORDS = [
    ("T1 ta version : 7 cercles, opacité qui monte", {}),
    ("T2 couleurs du dégradé le long de la traînée", {"mode": "spectrum"}),
    ("T3 lettres détourées (un liseré sépare lettres et cercles)", {"ko": 7, "mode": "spectrum"}),
    ("T4 moins de cercles (4), plus espacés", {"n": 4, "ko": 7, "mode": "spectrum", "op": (0.14, 0.7)}),
    ("T5 beaucoup de cercles (12), traînée continue", {"n": 12, "ko": 7, "mode": "spectrum", "op": (0.05, 0.6), "curve": 1.6}),
    ("T6 cercles qui grossissent jusqu’au point", {"grow": 0.35, "ko": 6, "mode": "spectrum", "op": (0.15, 0.8)}),
    ("T7 anneaux au lieu de pastilles", {"mode": "ring", "ko": 0, "op": (0.1, 0.8)}),
    ("T8 traînée discrète, couleur de l’encre", {"mode": "ink", "op": (0.15, 1.0)}),
    ("T9 cercles par-dessus les lettres (fusion écran)", {"over": True, "mode": "spectrum", "op": (0.08, 0.55)}),
    ("T10 Jakarta 700 + nom complet", {"w": 700, "ko": 6, "mode": "spectrum", "tag": True}),
]
ICONS = [
    ("I1 ta version : traînée qui sort à droite", {}),
    ("I2 traînée qui entre par la gauche", {"dir": (-1, 0)}),
    ("I3 en diagonale, vers le haut à droite", {"dir": (0.707, -0.707)}),
    ("I4 point décentré, traînée depuis la gauche", {"dir": (-1, 0), "cx": 60}),
    ("I5 couleurs du dégradé dans la traînée", {"spectrum": True, "op0": 0.85}),
    ("I6 gros plan : le point déborde", {"R": 34, "cx": 42, "step": 0.5}),
    ("I7 traînée serrée (8 cercles)", {"n": 8, "step": 0.3, "op0": 0.6}),
    ("I8 traînée vers le bas à droite", {"dir": (0.707, 0.707), "cx": 44, "cy": 44}),
]

M, Wd = 48, 1900
o_ = []
y = 60
o_.append(label("Planche 03 — psas● et sa traînée", M, y + 14, 34, INK_D, 800))
o_.append(label("Le rond final fait la hauteur des lettres. La traînée part du rond du p et s’allume jusqu’au point. L’icône reprend la traînée, qui sort du cadre.", M, y + 48, 15, MUTED, 500))
y += 90
# mots : 2 colonnes
CW, CH, GAP = (Wd - 2 * M - 24) // 2, 250, 24
for i, (name, opt) in enumerate(WORDS):
    x = M + (i % 2) * (CW + GAP)
    yy = y + (i // 2) * (CH + GAP)
    k = nid("k")
    o_.append(f'<clipPath id="{k}"><rect x="{x}" y="{yy}" width="{CW}" height="{CH}" rx="16"/></clipPath>'
              f'<g clip-path="url(#{k})"><rect x="{x}" y="{yy}" width="{CW}" height="{CH}" fill="{DARK}"/>'
              f'<rect x="{x + CW - 300}" y="{yy}" width="300" height="{CH}" fill="{LIGHT}"/></g>')
    o_.append(label(name, x + 20, yy + 28))
    o_.append(place(wordmark(opt, INK_D, DARK), x + 40, yy + 60, CW - 380, 150))
    o_.append(place(wordmark(opt, INK_L, LIGHT), x + CW - 280, yy + 90, 260, 70))
y += ((len(WORDS) + 1) // 2) * (CH + GAP) + 20
o_.append(label("Icônes d’app : sombre et clair, en 160 / 64 / 32 / 16 px", M, y + 14, 15, MUTED, 600))
y += 34
IW, IH = (Wd - 2 * M - 3 * 24) // 4, 300
for i, (name, opt) in enumerate(ICONS):
    x = M + (i % 4) * (IW + 24)
    yy = y + (i // 4) * (IH + 24)
    o_.append(f'<rect x="{x}" y="{yy}" width="{IW}" height="{IH}" rx="16" fill="#1E1E25"/>')
    o_.append(label(name, x + 18, yy + 28))
    o_.append(put_icon(opt, DARK, x + 18, yy + 48, 160))
    o_.append(put_icon(opt, LIGHT, x + 196, yy + 48, 96))
    o_.append(put_icon(opt, DARK, x + 196, yy + 160, 48))
    o_.append(put_icon(opt, LIGHT, x + 256, yy + 160, 48))
    o_.append(put_icon(opt, DARK, x + 318, yy + 168, 32))
    o_.append(put_icon(opt, DARK, x + 360, yy + 176, 16))
    o_.append(put_icon(opt, LIGHT, x + 384, yy + 176, 16))
    o_.append(put_icon(opt, DARK, x + 18, yy + 228, 56))
    o_.append(place(wordmark({"ko": 6, "mode": "spectrum"}, INK_D, "#1E1E25"), x + 86, yy + 232, 190, 48))
y += 2 * (IH + 24) + 10
# bannière : la traînée sort du cadre
o_.append(label("En situation : en-tête où la traînée du point file hors cadre à droite", M, y + 14, 15, MUTED, 600))
y += 34
BH = 260
k = nid("k")
o_.append(f'<clipPath id="{k}"><rect x="{M}" y="{y}" width="{Wd - 2 * M}" height="{BH}" rx="18"/></clipPath><g clip-path="url(#{k})">'
          f'<rect x="{M}" y="{y}" width="{Wd - 2 * M}" height="{BH}" fill="{DARK}"/>')
cx0, R = M + 1240, 150
for kk in range(9, 0, -1):
    op = 0.7 * (1 - (kk - 1) / 9) ** 1.4
    o_.append(f'<circle cx="{cx0 + kk * 70}" cy="{y + BH / 2}" r="{R}" fill="{lerp_col(max(0, .45 - .05 * kk))}" opacity="{op:.2f}"/>')
o_.append(f'<g transform="translate({cx0 - R},{y + BH / 2 - R}) scale({2 * R / 100})"><circle cx="50" cy="50" r="50" fill="url(#g)"/></g>')
o_.append(place(wordmark({"ko": 6, "mode": "spectrum", "w": 800}, INK_D, DARK), M + 60, y + 60, 560, 110))
o_.append(label("Pilote tous tes agents depuis une seule station.", M + 64, y + 210, 22, INK_D, 600))
o_.append("</g>")
y += BH + M
H = y
head = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{Wd}" height="{H}" viewBox="0 0 {Wd} {H}">',
        '<defs><linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
        '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient></defs>',
        f'<rect width="{Wd}" height="{H}" fill="#16161B"/>']
open(OUT, "w", encoding="utf8").write("\n".join(head + o_ + ["</svg>"]))
print(Wd, H)
