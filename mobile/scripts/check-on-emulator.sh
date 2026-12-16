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
    if screen | grep -q "$1"; then return 0; fi
    sleep 2
  done
  shot "missing"
  echo "The screen never showed: $1"
  screen | grep -oE '(text|content-desc)="[^"]+"' | head -40
  adb logcat -d | grep -iE 'nod|tauri|rust|chromium|AndroidRuntime' | tail -60
  return 1
}
tap() {
  bounds=$(screen | grep "$1" | grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | head -1)
  read -r left top right bottom < <(echo "$bounds" | grep -oE '[0-9]+' | tr '\n' ' ')
  adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
}

adb install -r "$work/nod.apk"
adb logcat -c
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Connect to your computer' 45
shot 1-pairing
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

if adb logcat -d | grep -E "FATAL EXCEPTION|panicked at"; then
  echo "The app crashed."
  exit 1
fi
echo "The app paired, opened Nod and opened it again by itself."
