#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/nod-computer.sh"

scene=$ANDROID_HOME/emulator/resources
ls "$scene" | grep -i poster
new_code
cat >> "$scene/Toren1BD.posters" <<'POSTER'

poster nod
size 1.4 1.4
position 0 0 -1.8
rotation 0 0 0
default nod-code.png
POSTER
