#!/bin/sh
# Régénère tous les fichiers de marque (SVG + PNG). Usage : ./export.sh
# PNG transparents : rendu sur noir et sur blanc, puis alpha déduit (matte.py).
set -e
cd "$(dirname "$0")"
python brand.py
CHROME="/c/Program Files/Google/Chrome/Application/chrome.exe"
shot() { # html png w h scale bg
  printf '<html><body style="margin:0;background:%s"><img src="%s" width="%s" height="%s" style="display:block"></body></html>' "$6" "$(basename "$src")" "$3" "$4" > "$1"
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor="$5" \
    --virtual-time-budget=3000 --window-size="$3,$4" --screenshot="$(cygpath -w "$2")" \
    "file:///$(cygpath -m "$1" | sed 's/ /%20/g')" >/dev/null 2>&1
  rm -f "$1"
}
while IFS='|' read -r src png w h scale transp; do
  html="${src%.svg}.render.html"
  if [ "$transp" = "True" ]; then
    shot "$html" "$png.b.png" "$w" "$h" "$scale" "#000"
    shot "$html" "$png.w.png" "$w" "$h" "$scale" "#fff"
    python matte.py "$png.b.png" "$png.w.png" "$png" && rm -f "$png.b.png" "$png.w.png"
  else
    shot "$html" "$png" "$w" "$h" "$scale" "transparent"
  fi
  echo "ok $(basename "$png")"
done < render-list.txt
