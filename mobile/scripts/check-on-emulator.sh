#!/usr/bin/env bash
set -euo pipefail

app=io.github.amrahmedexe.nod.preview
work=${WORK:?set WORK to a scratch folder}
shots=$work/screens
mkdir -p "$shots"

shot() { adb exec-out screencap -p > "$shots/$1.png"; }
screen() {
  adb shell uiautomator dump /sdcard/screen.xml > /dev/null 2>&1 || return 0
  adb shell cat /sdcard/screen.xml | tr '>' '\n'
}
wait_for() {
  for _ in $(seq 1 "${2:-30}"); do
    case "$(screen)" in *"$1"*) return 0 ;; esac
    sleep 2
  done
  shot "missing"
  echo "The screen never showed: $1"
  screen | grep -oE '(text|content-desc)="[^"]+"' || true
  cat "$work/link/log.txt"
  adb logcat -d | grep -iE 'nod|tauri|rust|chromium|AndroidRuntime' | tail -60 || true
  return 1
}
tap() {
  local left top right bottom
  read -r left top right bottom <<< "$(screen | awk -v wanted="$1" '
    index($0, wanted) && !done && match($0, /bounds="[^"]+"/) {
      box = substr($0, RSTART, RLENGTH); gsub(/[^0-9]+/, " ", box); print box; done = 1
    }')"
  if [ -z "${bottom:-}" ]; then
    echo "There is nothing to tap: $1"
    shot "nothing-to-tap"
    return 1
  fi
  adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
}

no_crash() {
  local crashes
  crashes=$(adb logcat -b crash -d; adb logcat -d | grep 'panicked at' || true)
  if [ -n "$crashes" ] && ! [[ "$crashes" =~ ^-+\ beginning\ of\ crash$ ]]; then
    echo "$crashes"
    shot "crashed"
    return 1
  fi
  adb shell pidof "$app" > /dev/null || { echo "The app closed."; shot "closed"; return 1; }
}

adb install -r "$work/nod.apk"
adb logcat -b all -c
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Connect to your computer' 45
shot 1-pairing
adb shell pm grant "$app" android.permission.CAMERA
tap 'text="Scan the code"'
sleep 12
shot 1-scanning
no_crash
adb shell am force-stop "$app"
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Connect to your computer' 45
tap 'class="android.widget.EditText"'
sleep 2
adb shell "input text '$(cat "$work/link/code.txt")'"
sleep 2
shot 2-keyboard
adb shell input keyevent KEYCODE_BACK
sleep 2
tap 'text="Connect"'
wait_for 'Message Nod' 45
sleep 5
shot 3-chat
grep -q 'paired devices: 1' "$work/link/log.txt"

adb shell am force-stop "$app"
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Message Nod' 45
sleep 3
shot 4-reopened

no_crash
echo "The camera opened. The app paired, opened Nod and opened it again by itself."
