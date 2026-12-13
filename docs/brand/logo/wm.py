"""Outils communs : texte -> tracés SVG (fontTools), pour les planches de logo."""
import os
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.boundsPen import BoundsPen

FONT_DIR = os.environ.get("PSAS_FONTS") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "fonts")
FILES = {
    "jakarta": ("PlusJakartaSans.ttf", 200, 800),
    "manrope": ("Manrope.ttf", 200, 800),
    "sora": ("Sora.ttf", 100, 800),
    "outfit": ("Outfit.ttf", 100, 900),
    "geist": ("Geist.ttf", 100, 900),
    "intertight": ("InterTight.ttf", 100, 900),
    "unbounded": ("Unbounded.ttf", 200, 900),
    "grotesk": ("SpaceGrotesk.ttf", 300, 700),
}
_cache = {}


def font(name, w):
    fn, lo, hi = FILES[name]
    w = max(lo, min(hi, w))
    k = (name, w)
    if k not in _cache:
        f = TTFont(os.path.join(FONT_DIR, fn))
        instantiateVariableFont(f, {"wght": w}, inplace=True)
        _cache[k] = f
    return _cache[k]


def text(name, w, s, size=100, track=-0.04):
    """Retourne (d, largeur, bounds, x_height) ; ligne de base en y=0."""
    f = font(name, w)
    gs = f.getGlyphSet()
    cmap = f.getBestCmap()
    sc = size / f["head"].unitsPerEm
    pen = SVGPathPen(gs)
    bp = BoundsPen(gs)
    x = 0.0
    for ch in s:
        g = cmap[ord(ch)]
        t = (sc, 0, 0, -sc, x, 0)
        gs[g].draw(TransformPen(pen, t))
        gs[g].draw(TransformPen(bp, t))
        x += gs[g].width * sc + track * size
    x -= track * size
    xh = f["OS/2"].sxHeight * sc
    return pen.getCommands(), x, bp.bounds, xh


def glyphs(name, w, s, size=100, track=-0.04):
    """Boîtes de chaque glyphe : liste de (xmin, ymin, xmax, ymax)."""
    f = font(name, w)
    gs = f.getGlyphSet()
    cmap = f.getBestCmap()
    sc = size / f["head"].unitsPerEm
    out, x = [], 0.0
    for ch in s:
        g = cmap[ord(ch)]
        bp = BoundsPen(gs)
        gs[g].draw(TransformPen(bp, (sc, 0, 0, -sc, x, 0)))
        out.append(bp.bounds)
        x += gs[g].width * sc + track * size
    return out
