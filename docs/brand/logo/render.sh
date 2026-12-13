#!/bin/sh
# usage : ./render.sh planche02  (génère .svg puis .png)
set -e
cd "$(dirname "$0")"
# polices : ./fonts (Plus Jakarta Sans) ; PSAS_FONTS pour les planches 01-02 (autres polices)
WH=$(python "$1.py" "$1.svg")
W=${WH% *}; H=${WH#* }
P=$(cygpath -w "$PWD")
U="file:///$(cygpath -m "$PWD" | sed 's/ /%20/g')/$1.svg"
"/c/Program Files/Google/Chrome/Application/chrome.exe" --headless=new --disable-gpu --hide-scrollbars \
  --virtual-time-budget=4000 --window-size=$W,$H --screenshot="$P\\$1.png" "$U" 2>&1 | grep -o "written.*" || true
