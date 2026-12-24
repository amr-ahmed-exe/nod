nod() {
  curl -sS --fail-with-body -H "x-nod-desktop-token: $(cat "$WORK/token")" -H 'content-type: application/json' \
    "${@:2}" "http://127.0.0.1:4310$1"
}
paired_phones() {
  nod /api/devices | jq '.devices | length'
}
new_code() {
  nod /api/devices/pairing -X POST -d '{"name":"Emulator"}' | jq -er .code > "$WORK/code.txt"
  qrencode -s 12 -m 4 -o "$ANDROID_HOME/emulator/resources/nod-code.png" "$(cat "$WORK/code.txt")"
}
