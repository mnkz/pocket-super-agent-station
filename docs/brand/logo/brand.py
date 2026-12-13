"""Génère tous les fichiers de marque : logo, icône, réseaux sociaux, médias du README.

    python brand.py            # écrit les SVG et la liste des rendus PNG (render-list.txt)
    ./export.sh                # fait brand.py + les PNG via Chrome
"""
import os
from psaslogo import (Ctx, HERO, FLAT, DARK, LIGHT, INK_D, INK_L, R0, body, mark, svg, tagline, wordmark_box)

HERE = os.path.dirname(os.path.abspath(__file__))
BRAND = os.path.dirname(HERE)
ROOT = os.path.dirname(os.path.dirname(BRAND))
EXPORT = os.path.join(BRAND, "export")
SOCIAL = os.path.join(BRAND, "social")
MEDIA = os.path.join(ROOT, "docs", "media")
renders = []  # (svg, png, w, h, scale, transparent)


def write(path, content, png=None, w=0, h=0, scale=1, transparent=False):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf8") as f:
        f.write(content)
    if png:
        renders.append((path, png, w, h, scale, transparent))


def wordmark_doc(p, ink, bg, R=60, tag=False, pad=None):
    ctx = Ctx("w")
    x0, y0, x1, y1 = wordmark_box(R)
    pad = pad if pad is not None else (R * .55 if p.get("glow") else R * .08)
    W = x1 - x0 + 2 * pad
    Hh = y1 - y0 + 2 * pad
    fx, fy = -x0 + pad, -y0 + pad
    c = body(ctx, p, fx, fy, R, ink, bg)
    if tag:
        size = R * .36
        t, tw = tagline(ctx, pad + R * .05, fy + R + R * 1.3, size, ink)
        c += t
        Hh += R * 1.1
    return svg(round(W), round(Hh), ctx, c), round(W), round(Hh)


def mark_doc(p, bg, size=1024, tile=True):
    ctx = Ctx("m")
    return svg(size, size, ctx, mark(ctx, p, bg, size, tile))


def banner_doc(w, h, ink=INK_D, bg=DARK, wm_h=.12, wm_x=.08, big=.42, big_x=.88, tag=True, tag_text="POCKET SUPER AGENT STATION"):
    """Mot à gauche, grand point à droite qui déborde du cadre, sa traînée floue vers la gauche."""
    ctx = Ctx("b")
    c = []
    Rb = h * big
    big_p = {**HERO, "blur": 14, "glow": .35, "hi": .2, "lo": .04, "cv": 1.4}
    c.append(body(ctx, big_p, w * big_x, h / 2, Rb, ink, bg, word=False, skip=3))
    R = h * wm_h
    x0, y0, x1, y1 = wordmark_box(R)
    fx = w * wm_x - x0
    fy = h / 2 - (R * .35 if tag else 0)
    # pastille de fond pour garder le mot lisible sur la traînée
    c.append(body(ctx, HERO, fx, fy, R, ink, bg))
    if tag:
        t, _ = tagline(ctx, w * wm_x + R * .04, fy + R + R * 1.25, R * .3, ink)
        c.append(t)
    return svg(w, h, ctx, "".join(c), bg)


def avatar_doc(size=1000):
    ctx = Ctx("a")
    return svg(size, size, ctx, mark(ctx, HERO, DARK, size, tile=False, R_ratio=.22))


# ---------- export ----------
for name, p in [("logo", HERO), ("logo-flat", FLAT)]:
    for theme, ink, bg in [("dark", INK_D, DARK), ("light", INK_L, LIGHT)]:
        doc, W, H = wordmark_doc(p, ink, bg)
        write(f"{EXPORT}/{name}-{theme}.svg", doc, f"{EXPORT}/{name}-{theme}.png", W, H, 4, True)
        doc, W, H = wordmark_doc(p, ink, bg, tag=True)
        write(f"{EXPORT}/{name}-tagline-{theme}.svg", doc, f"{EXPORT}/{name}-tagline-{theme}.png", W, H, 4, True)
write(f"{EXPORT}/mark.svg", mark_doc(HERO, DARK), f"{EXPORT}/mark-1024.png", 1024, 1024, 1, True)
write(f"{EXPORT}/mark-light.svg", mark_doc(HERO, LIGHT), f"{EXPORT}/mark-light-1024.png", 1024, 1024, 1, True)
write(f"{EXPORT}/mark-flat.svg", mark_doc(FLAT, DARK), f"{EXPORT}/mark-flat-1024.png", 1024, 1024, 1, True)
write(f"{EXPORT}/favicon.svg", mark_doc(FLAT, DARK, 64))
# icône d'app : source unique pour « pnpm tauri icon »
write(f"{EXPORT}/app-icon.svg", mark_doc(HERO, DARK), f"{EXPORT}/app-icon-1024.png", 1024, 1024, 1, True)

# ---------- réseaux sociaux ----------
write(f"{SOCIAL}/avatar.svg", avatar_doc(), f"{SOCIAL}/avatar-1000.png", 1000, 1000)
write(f"{SOCIAL}/avatar-400.svg", avatar_doc(400), f"{SOCIAL}/avatar-400.png", 400, 400)
for name, w, h, kw in [
    ("banner-x", 1500, 500, {"wm_x": .3}),            # la photo de profil couvre le coin bas gauche
    ("banner-linkedin", 1584, 396, {"wm_x": .3, "wm_h": .14}),
    ("banner-youtube", 2560, 1440, {"wm_h": .065, "wm_x": .24, "big": .2, "big_x": .7}),
    ("github-social", 1280, 640, {"wm_h": .12}),
    ("og-image", 1200, 630, {"wm_h": .12}),
    ("discord-banner", 960, 540, {"wm_h": .12}),
]:
    write(f"{SOCIAL}/{name}.svg", banner_doc(w, h, **kw), f"{SOCIAL}/{name}.png", w, h)
write(f"{SOCIAL}/banner-light.svg", banner_doc(1500, 500, INK_L, LIGHT), f"{SOCIAL}/banner-light.png", 1500, 500)

# ---------- médias du README et du banc ----------
write(f"{MEDIA}/logo.svg", mark_doc(HERO, DARK, 1024), f"{MEDIA}/logo-1024.png", 1024, 1024, 1, True)
write(f"{MEDIA}/wordmark-dark.svg", wordmark_doc(HERO, INK_D, DARK)[0])
write(f"{MEDIA}/wordmark-light.svg", wordmark_doc(HERO, INK_L, LIGHT)[0])
write(f"{MEDIA}/banner.svg", banner_doc(1600, 560), f"{MEDIA}/banner.png", 1600, 560, 2)

with open(os.path.join(HERE, "render-list.txt"), "w", encoding="utf8", newline="\n") as f:
    for r in renders:
        f.write("|".join(str(x) for x in r) + "\n")
print(len(renders), "rendus à faire")
