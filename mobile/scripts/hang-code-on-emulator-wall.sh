#!/usr/bin/env bash
set -euo pipefail

scene=$ANDROID_HOME/emulator/resources
ls "$scene" | grep -i poster
qrencode -s 12 -m 4 -o "$scene/nod-code.png" "$(cat "$WORK/link/code.txt")"
cat >> "$scene/Toren1BD.posters" <<'POSTER'

poster nod
size 1.4 1.4
position 0 0 -1.8
rotation 0 0 0
default nod-code.png
POSTER
