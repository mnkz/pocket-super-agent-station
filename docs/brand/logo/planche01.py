import sys
OUT = sys.argv[1]

DARK, INK_D = "#0A0A0D", "#F5F6FA"
LIGHT, INK_L = "#F4F2EE", "#121217"

# symbol bodies, 100x100, neutral = currentColor, accent = url(#g)
S = {}
S["voyants"] = ("Voyants", """
<rect x="8" y="27" width="84" height="46" rx="23" fill="none" stroke="currentColor" stroke-width="6"/>
<circle cx="27" cy="50" r="6" fill="currentColor" opacity=".25"/>
<circle cx="42" cy="50" r="6" fill="currentColor" opacity=".5"/>
<circle cx="69" cy="50" r="12" fill="url(#g)"/>""")
S["dock"] = ("Dock", """
<path d="M14 48 A36 36 0 0 0 86 48" fill="none" stroke="currentColor" stroke-width="9" stroke-linecap="round"/>
<circle cx="50" cy="46" r="21" fill="url(#g)"/>
<circle cx="18" cy="16" r="5" fill="currentColor" opacity=".25"/>
<circle cx="29" cy="25" r="6" fill="currentColor" opacity=".5"/>""")
S["poche"] = ("Poche", """
<path d="M18 40 H82 V64 Q82 86 50 93 Q18 86 18 64 Z" fill="none" stroke="currentColor" stroke-width="6" stroke-linejoin="round"/>
<path d="M27 50 H73" stroke="currentColor" stroke-width="3" stroke-dasharray="4 5" opacity=".5"/>
<path d="M31 34 A19 19 0 0 1 69 34 Z" fill="url(#g)"/>""")
S["quatre"] = ("Quatre (P·S·A·S)", """
<rect x="9" y="9" width="82" height="82" rx="24" fill="none" stroke="currentColor" stroke-width="6"/>
<circle cx="36" cy="36" r="9" fill="currentColor" opacity=".3"/>
<circle cx="64" cy="36" r="9" fill="currentColor" opacity=".3"/>
<circle cx="36" cy="64" r="9" fill="currentColor" opacity=".3"/>
<circle cx="64" cy="64" r="12" fill="url(#g)"/>""")
S["p"] = ("P solaire", """
<rect x="16" y="12" width="18" height="78" rx="9" fill="currentColor"/>
<circle cx="58" cy="38" r="26" fill="url(#g)"/>""")
S["fente"] = ("Fente", """
<path d="M26 34 A24 24 0 0 1 74 34 Z" fill="url(#g)"/>
<rect x="12" y="40" width="76" height="48" rx="14" fill="currentColor"/>""")
S["colonne"] = ("Colonne", """
<rect x="29" y="5" width="42" height="90" rx="21" fill="none" stroke="currentColor" stroke-width="6"/>
<circle cx="50" cy="27" r="8" fill="currentColor" opacity=".25"/>
<circle cx="50" cy="46" r="8" fill="currentColor" opacity=".5"/>
<circle cx="50" cy="71" r="13" fill="url(#g)"/>""")
S["socle"] = ("Socle", """
<circle cx="50" cy="38" r="26" fill="url(#g)"/>
<path d="M20 88 H80 L71 72 H29 Z" fill="currentColor" stroke="currentColor" stroke-width="4" stroke-linejoin="round"/>""")
S["orbite"] = ("Arrimage", """
<path d="M80 34 A33 33 0 1 1 66 21" fill="none" stroke="currentColor" stroke-width="7" stroke-linecap="round"/>
<circle cx="50" cy="50" r="17" fill="url(#g)"/>
<circle cx="82" cy="17" r="6" fill="currentColor"/>""")
S["console"] = ("Boîtier", """
<mask id="mc"><rect width="100" height="100" fill="#fff"/><rect x="29" y="16" width="42" height="32" rx="6" fill="#000"/></mask>
<rect x="20" y="7" width="60" height="86" rx="15" fill="currentColor" mask="url(#mc)"/>
<circle cx="50" cy="70" r="11" fill="url(#g)"/>""")
S["duo"] = ("Duo (S)", """
<circle cx="40" cy="31" r="21" fill="currentColor"/>
<circle cx="60" cy="69" r="21" fill="url(#g)"/>""")
S["arrivee"] = ("Arrivée", """
<circle cx="18" cy="46" r="11" fill="currentColor" opacity=".18"/>
<circle cx="34" cy="46" r="11" fill="currentColor" opacity=".38"/>
<circle cx="50" cy="46" r="11" fill="currentColor" opacity=".65"/>
<circle cx="72" cy="46" r="17" fill="url(#g)"/>
<rect x="6" y="74" width="88" height="7" rx="3.5" fill="currentColor"/>""")

ORDER = ["voyants","dock","poche","quatre","p","fente","colonne","socle","orbite","console","duo","arrivee"]

CW, CH, GAP, M, HEAD = 420, 330, 24, 48, 130
COLS = 4
ROWS = 3
W = M*2 + COLS*CW + (COLS-1)*GAP
WM_Y = HEAD + ROWS*CH + (ROWS-1)*GAP + 40
H = WM_Y + 300 + M

def use(key, x, y, size, color):
    return f'<svg x="{x}" y="{y}" width="{size}" height="{size}" viewBox="0 0 100 100" style="color:{color}" overflow="visible">{S[key][1].replace("id=\"mc\"", f"id=\"mc{key}{x}{y}\"").replace("url(#mc)", f"url(#mc{key}{x}{y})")}</svg>'

out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">',
"""<style>@import url('https://fonts.googleapis.com/css2?family=Plus+Jakarta+Sans:wght@500;600;700;800&amp;family=JetBrains+Mono:wght@500&amp;display=block');
text{font-family:'Plus Jakarta Sans',sans-serif}.mono{font-family:'JetBrains Mono',monospace}</style>
<defs><linearGradient id="g" x1=".1" y1=".95" x2=".85" y2=".05">
<stop offset="0" stop-color="#FF2A00"/><stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient>
<linearGradient id="gw" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#FF2A00"/><stop offset=".45" stop-color="#FF7A00"/><stop offset="1" stop-color="#FFE45C"/></linearGradient></defs>""",
f'<rect width="{W}" height="{H}" fill="#16161B"/>',
f'<text x="{M}" y="74" font-size="34" font-weight="700" fill="{INK_D}" letter-spacing="-1">Planche 01 — logo PSAS</text>',
f'<text x="{M}" y="104" class="mono" font-size="14" fill="#8E93A4">12 symboles · dégradé sur le symbole seul · haut : sombre · bas : clair, icône d’app, 48 / 32 / 16 px</text>']

for i, k in enumerate(ORDER):
    c, r = i % COLS, i // COLS
    x = M + c*(CW+GAP); y = HEAD + r*(CH+GAP)
    out.append(f'<g transform="translate({x},{y})">')
    out.append(f'<clipPath id="cl{i}"><rect width="{CW}" height="{CH}" rx="18"/></clipPath><g clip-path="url(#cl{i})">')
    out.append(f'<rect width="{CW}" height="190" fill="{DARK}"/><rect y="190" width="{CW}" height="{CH-190}" fill="{LIGHT}"/></g>')
    out.append(f'<text x="22" y="30" class="mono" font-size="12" fill="#8E93A4">{i+1:02d}  {S[k][0]}</text>')
    out.append(use(k, 30, 62, 92, INK_D))
    out.append(f'<text x="146" y="114" font-size="46" font-weight="800" fill="{INK_D}" letter-spacing="-1.6">PSAS</text>')
    out.append(f'<text x="148" y="138" font-size="12.5" font-weight="500" fill="{INK_D}" opacity=".55" letter-spacing=".3">Pocket Super Agent Station</text>')
    # light row
    out.append(f'<rect x="24" y="218" width="84" height="84" rx="20" fill="{DARK}"/>')
    out.append(use(k, 38, 232, 56, INK_D))
    out.append(use(k, 136, 232, 56, INK_L))
    out.append(use(k, 220, 244, 32, INK_L))
    out.append(use(k, 280, 252, 16, INK_L))
    out.append(f'<rect x="318" y="244" width="32" height="32" rx="8" fill="{DARK}"/>')
    out.append(use(k, 326, 252, 16, INK_D))
    out.append(f'<text x="372" y="266" font-size="15" font-weight="800" fill="{INK_L}" letter-spacing="-.4">PSAS</text>')
    out.append('</g>')

# wordmark row
out.append(f'<text x="{M}" y="{WM_Y-8}" class="mono" font-size="14" fill="#8E93A4">Pistes de mot seul : la lettre cachée</text>')
WW = (W - 2*M - 2*GAP)//3
for j in range(3):
    x = M + j*(WW+GAP); y = WM_Y + 10
    bg, ink = (DARK, INK_D) if j != 1 else (LIGHT, INK_L)
    out.append(f'<rect x="{x}" y="{y}" width="{WW}" height="270" rx="18" fill="{bg}"/>')
    cx, cy = x + 60, y + 165
    if j == 0:   # psas. — the full stop is the station
        out.append(f'<text x="{cx}" y="{cy}" font-size="110" font-weight="800" fill="{ink}" letter-spacing="-5">psas</text>')
        out.append(f'<circle cx="{cx+252}" cy="{cy-14}" r="15" fill="url(#gw)"/>')
        out.append(f'<text x="{x+22}" y="{y+30}" class="mono" font-size="12" fill="#8E93A4">W1  le point = la station</text>')
    if j == 1:   # PSAS with the A's counter lit
        out.append(f'<text x="{cx}" y="{cy}" font-size="110" font-weight="800" fill="{ink}" letter-spacing="-4">PS</text>')
        ax = cx + 150
        out.append(f'<path d="M{ax} {cy} L{ax+38} {cy-80} H{ax+56} L{ax+94} {cy} H{ax+72} L{ax+47} {cy-56} L{ax+22} {cy} Z" fill="{ink}"/>')
        out.append(f'<circle cx="{ax+47}" cy="{cy-18}" r="13" fill="url(#gw)"/>')
        out.append(f'<text x="{ax+100}" y="{cy}" font-size="110" font-weight="800" fill="{ink}" letter-spacing="-4">S</text>')
        out.append(f'<text x="{x+22}" y="{y+30}" class="mono" font-size="12" fill="#8E93A4">W2  le A en dock, la barre devient voyant</text>')
    if j == 2:   # pocket with o = lit dot and trail
        out.append(f'<text x="{cx}" y="{cy}" font-size="96" font-weight="800" fill="{ink}" letter-spacing="-3.5">p</text>')
        ox = cx + 56
        for t, op in enumerate([.15, .3, .5]):
            out.append(f'<circle cx="{ox+8+t*8}" cy="{cy-26}" r="25" fill="{ink}" opacity="{op}"/>' if False else '')
        out.append(f'<circle cx="{ox+30}" cy="{cy-26}" r="26" fill="url(#gw)"/>')
        out.append(f'<text x="{ox+62}" y="{cy}" font-size="96" font-weight="800" fill="{ink}" letter-spacing="-3.5">cket</text>')
        out.append(f'<text x="{cx+2}" y="{cy+40}" font-size="15" font-weight="600" fill="{ink}" opacity=".5" letter-spacing="3">SUPER AGENT STATION</text>')
        out.append(f'<text x="{x+22}" y="{y+30}" class="mono" font-size="12" fill="#8E93A4">W3  « pocket », le o allumé</text>')

out.append('</svg>')
open(OUT, "w", encoding="utf8").write("\n".join(out))
print(W, H)
