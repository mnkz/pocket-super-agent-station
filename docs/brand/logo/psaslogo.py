"""Logo PSAS final : « psas● », traînée en couleurs pleines, flou dégressif, grain + lueur sur le point.

Géométrie et effets validés sur la planche 07 (proposition finale).
"""
from wm import text, glyphs

DARK, INK_D, LIGHT, INK_L, MUTED = "#0A0A0D", "#F5F6FA", "#F4F2EE", "#121217", "#8E93A4"
STOPS = [(0, (0xFF, 0x2A, 0x00)), (.45, (0xFF, 0x7A, 0x00)), (1, (0xFF, 0xE4, 0x5C))]

HERO = {"cv": 1.6, "hi": .55, "lo": .12, "shrink": .12, "blur": 6, "bc": 1.4, "grain": .2, "glow": .4}
FLAT = {"cv": 1.6, "hi": .55, "lo": .12, "shrink": .12}

D, WW, BB, XH = text("jakarta", 800, "psas", 100, -0.04)
R0 = XH / 2
_GB = glyphs("jakarta", 800, "psas", 100, -0.04)
PC = _GB[0][2] - R0          # centre du rond du p
FX = WW + 14 + R0            # centre du point final
N = 7
STEP = (FX - PC) / N
GRAY = ('<feColorMatrix in="n" type="matrix" values=".33 .33 .33 0 0 .33 .33 .33 0 0 '
        '.33 .33 .33 0 0 0 0 0 0 1" result="m"/>')
GRAD = ('<linearGradient id="psas-g" x1=".1" y1=".95" x2=".85" y2=".05"><stop offset="0" stop-color="#FF2A00"/>'
        '<stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient>')


def _hx(c):
    return tuple(int(c[i:i + 2], 16) for i in (1, 3, 5))


def _ramp(t):
    for (a, ca), (b, cb) in zip(STOPS, STOPS[1:]):
        if t <= b:
            u = (t - a) / (b - a)
            return tuple(x + (y - x) * u for x, y in zip(ca, cb))
    return STOPS[-1][1]


def _blend(rgb, a, bg):
    b = _hx(bg)
    return "#%02X%02X%02X" % tuple(round(c * a + d * (1 - a)) for c, d in zip(rgb, b))


class Ctx:
    """Accumule les <defs> d'un document SVG."""

    def __init__(self, prefix="p"):
        self.defs = [GRAD]
        self.n = 0
        self.prefix = prefix

    def id(self, k):
        self.n += 1
        return f"{self.prefix}{k}{self.n}"

    def blur(self, sd):
        i = self.id("b")
        self.defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-80%" y="-20%" width="260%" height="140%">'
                         f'<feGaussianBlur stdDeviation="{sd:.2f} {sd * 0.06:.2f}"/></filter>')
        return f' filter="url(#{i})"'

    def glow(self, sd):
        i = self.id("l")
        self.defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="-2" y="-2" width="5" height="5">'
                         f'<feGaussianBlur stdDeviation="{sd:.2f}"/></filter>')
        return f' filter="url(#{i})"'

    def grain(self, amt, s):
        i = self.id("g")
        self.defs.append(f'<filter id="{i}" color-interpolation-filters="sRGB" x="0" y="0" width="100%" height="100%">'
                         f'<feTurbulence type="fractalNoise" baseFrequency="{1.7 / s:.3f}" numOctaves="2" seed="5" result="n"/>{GRAY}'
                         f'<feComposite in="SourceGraphic" in2="m" operator="arithmetic" k1="0" k2="1" k3="{amt:.2f}" k4="{-amt / 2:.2f}" result="b"/>'
                         f'<feComposite in="b" in2="SourceGraphic" operator="in"/></filter>')
        return f' filter="url(#{i})"'

    def defs_xml(self):
        return "<defs>" + "".join(self.defs) + "</defs>"


def _trail(p):
    lo, hi, cv = p.get("lo", .12), p.get("hi", .8), p.get("cv", 1.0)
    out = []
    for k in range(N):
        u = k / (N - 1)
        out.append((PC + STEP * k, lo + (hi - lo) * u ** cv, 0.12 + 0.6 * k / N, 1 - p.get("shrink", 0) * u ** 2))
    return out


def body(ctx, p, fx, fy, R, ink, bg, word=True, extra=0, skip=0):
    """Traînée (+ mot) + point. Le point est centré en (fx, fy), de rayon R.
    extra : nombre de cercles supplémentaires derrière (pour les bannières qui sortent du cadre)."""
    s = R / R0
    out = []
    if p.get("glow"):
        out.append(f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R * 1.15:.1f}" fill="#FF6A00" opacity="{p["glow"]:.2f}"{ctx.glow(R * .35)}/>')
    tr = _trail(p)
    if extra:
        first = tr[0]
        tr = [(first[0] - STEP * j, first[1] * (1 - j / (extra + 1)), first[2], first[3]) for j in range(extra, 0, -1)] + tr
    n = len(tr)
    for k, (x, op, t, rr) in enumerate(tr):
        if k < skip:
            continue
        age = (n - 1 - k) / (n - 1)
        sd = p.get("blur", 0) * s * age ** p.get("bc", 1.4)
        cx = (x - FX) * s + fx
        f = ctx.blur(sd) if sd > 0.05 else ""
        out.append(f'<circle cx="{cx:.1f}" cy="{fy:.1f}" r="{R * rr:.1f}" fill="{_blend(_ramp(t), op, bg)}"{f}/>')
    if word:
        out.append(f'<path d="{D}" fill="{ink}" transform="translate({fx - FX * s:.2f},{fy + R0 * s:.2f}) scale({s:.4f})"/>')
    dot = f'<circle cx="{fx:.1f}" cy="{fy:.1f}" r="{R:.1f}" fill="url(#psas-g)"/>'
    if p.get("grain"):
        dot = f'<g{ctx.grain(p["grain"], s)}>{dot}</g>'
    out.append(dot)
    return "".join(out)


def wordmark_box(R=R0):
    """Boîte (x0, y0, x1, y1) du mot quand le point est en (0, 0) de rayon R."""
    s = R / R0
    return ((min(BB[0], PC - R0) - FX) * s, -R, R, (BB[3] + R0) * s)


def tagline(ctx, x, y, size, ink, label="POCKET SUPER AGENT STATION", w=600, track=0.22, op=.6):
    d, width, _, _ = text("jakarta", w, label, size, track)
    return f'<path d="{d}" transform="translate({x:.1f},{y:.1f})" fill="{ink}" opacity="{op}"/>', width


def svg(w, h, ctx, content, bg=None):
    b = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            f"{ctx.defs_xml()}{b}{content}</svg>")


def mark(ctx, p, bg, size=100, tile=True, R_ratio=.19, radius=.225):
    """Icône : point centré, traînée qui entre par la gauche et sort du cadre."""
    R = size * R_ratio
    inner = body(ctx, p, size / 2, size / 2, R, INK_D, bg, word=False)
    if not tile:
        return f'<rect width="{size}" height="{size}" fill="{bg}"/>{inner}'
    i = ctx.id("c")
    rx = size * radius
    return (f'<clipPath id="{i}"><rect width="{size}" height="{size}" rx="{rx:.1f}"/></clipPath>'
            f'<g clip-path="url(#{i})"><rect width="{size}" height="{size}" fill="{bg}"/>{inner}</g>')
