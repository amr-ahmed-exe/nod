#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/nod-computer.sh"

app=io.github.amrahmedexe.nod.preview
work=${WORK:?set WORK to a scratch folder}
shots=$work/screens
mkdir -p "$shots"

shot() { adb exec-out screencap -p > "$shots/$1.png"; }
screen() {
  adb shell uiautomator dump /sdcard/screen.xml > /dev/null 2>&1 || return 0
  adb shell cat /sdcard/screen.xml | tr '>' '\n'
}
on_screen() {
  echo "On the screen:"
  screen | grep -oE '(text|content-desc)="[^"]+"' || true
}
wait_for() {
  for _ in $(seq 1 "${2:-30}"); do
    case "$(screen)" in *"$1"*) return 0 ;; esac
    sleep 2
  done
  shot "missing"
  echo "The screen never showed: $1"
  on_screen
  cat "$work/nod.log"
  adb logcat -d | grep -iE 'nod\.preview|tauri|RustStdout|chromium|camera' | tail -40 || true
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
    on_screen
    return 1
  fi
  adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
}
field() {
  screen | sed -n '/class="android.widget.EditText"/{s/.* text="\([^"]*\)".*/\1/;s/&amp;/\&/g;p}'
}
holds() {
  for _ in $(seq 1 10); do
    held=$(field)
    if [ "$held" = "$1" ] || [[ -z "$1" && "$held" == 'nod://pair' ]]; then return 0; fi
    sleep 1
  done
  return 1
}
type_code() {
  local code=$1 typed part held
  for _ in 1 2 3; do
    tap 'class="android.widget.EditText"'
    sleep 2
    adb shell input keycombination KEYCODE_CTRL_LEFT KEYCODE_A
    adb shell input keyevent KEYCODE_DEL
    typed=
    while holds "$typed"; do
      if [ "$typed" = "$code" ]; then return 0; fi
      part=${code:${#typed}:16}
      if [[ "$part" == *%s* ]]; then part=${part%%\%s*}%; fi
      adb shell "input text '$part'"
      typed+=$part
    done
    echo "The field holds ${#held} characters where ${#typed} were expected."
  done
  echo "The code could not be typed in three tries."
  shot "not-typed"
  return 1
}

hide_keyboard() {
  if [[ "$(adb shell dumpsys input_method)" == *mInputShown=true* ]]; then
    adb shell input keyevent KEYCODE_BACK
    sleep 1
  fi
}
paired() {
  local count
  count=$(paired_phones)
  if [ "$count" != "$1" ]; then
    echo "The computer lists $count paired phones, not $1."
    shot "paired"
    on_screen
    return 1
  fi
}
open_chat() {
  tap 'content-desc="Nod Ask me anything"'
  wait_for '"Attach files"' 15
  wait_for 'class="android.widget.EditText"' 10
}

no_crash() {
  local log
  log=$(adb logcat -b main,crash -d)
  if [[ "$log" == *"Process: $app,"* || "$log" == *"panicked at"* ]]; then
    grep -A 25 -E "Process: $app,|panicked at" <<< "$log" || true
    shot "crashed"
    return 1
  fi
  if ! adb shell pidof "$app" > /dev/null; then
    echo "The app closed."
    shot "closed"
    return 1
  fi
}

adb shell settings put global hide_error_dialogs 1
adb install -r "$work/nod.apk"
adb logcat -b all -c
adb shell input keyevent KEYCODE_HOME
sleep 3
adb shell input swipe 540 1900 540 400 200
sleep 4
shot 0-icon
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Connect to your computer' 45
shot 1-pairing
adb shell pm grant "$app" android.permission.CAMERA

tap 'text="Connect to your computer"'
wait_for 'text="Scan the code"' 10
new_code
tap 'text="Scan the code"'
wait_for 'text="Cancel"' 10
no_crash
tap 'text="Cancel"'
wait_for 'text="Scan the code"' 10
no_crash

tap 'text="Scan the code"'
sleep 3
shot 2-scanning
wait_for 'text="New nod"' 45
sleep 5
shot 3-chats-after-scan
no_crash
paired 1

open_chat
sleep 3
shot 4-chat
tap '"Back to chats"'
wait_for 'text="New nod"' 10
open_chat
sleep 3
hide_keyboard
adb shell input keyevent KEYCODE_BACK
wait_for 'text="New nod"' 10
no_crash

adb shell am force-stop "$app"
adb shell am start -W -n "$app/.MainActivity"
wait_for 'text="New nod"' 45
sleep 3
shot 5-reopened
no_crash

for pause in 25 70 70; do
  adb shell input keyevent KEYCODE_HOME
  sleep 2
  adb shell am freeze --sticky "$app"
  sleep "$pause"
  adb shell am unfreeze --sticky "$app"
  adb shell am start -W -n "$app/.MainActivity" > /dev/null
  started=$SECONDS
  tap 'content-desc="Artifacts"'
  wait_for 'No artifacts yet' 15
  took=$((SECONDS - started))
  echo "Nod answered $took seconds after $pause seconds in the background."
  if [ "$took" -gt 12 ]; then
    echo "That is too slow."
    shot "slow"
    on_screen
    exit 1
  fi
  shot 6-after-background
  adb shell am force-stop "$app"
  adb shell am start -W -n "$app/.MainActivity" > /dev/null
  wait_for 'text="New nod"' 45
  sleep 8
done
no_crash

tap 'text="More"'
wait_for 'text="Settings"' 10
shot 7-more
tap 'text="Settings"'
wait_for 'Language, theme and time zone' 15
wait_for '"Close settings"' 5
shot 8-settings
tap 'Language, theme and time zone'
wait_for '"Back to settings"' 15
wait_for 'Region' 15
shot 9-general
no_crash

for _ in 1 2 3 4 5 6; do
  adb shell input swipe 540 1900 540 400 150
  sleep 1
done
wait_for 'Nod GitHub issues' 5
screen | grep 'GitHub issues' | grep -oE '(class|text|content-desc|clickable|bounds)="[^"]*"' | paste -sd' ' -
adb logcat -c
tap 'text="Nod GitHub issues"'
sleep 6
shot 10-link
front=$(adb shell dumpsys activity activities | grep -m 1 -E 'topResumedActivity|ResumedActivity' || true)
echo "In front: $front"
case "$front" in
  *"$app"*)
    echo "The link didn't leave the app."
    on_screen
    adb logcat -d | grep -iE 'ActivityTaskManager: START|opener|chromium|Tauri|nod\.preview' | tail -30 || true
    exit 1
    ;;
esac
no_crash
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Nod GitHub issues' 10
adb shell input keyevent KEYCODE_BACK
wait_for 'Language, theme and time zone' 10
no_crash

adb shell pm clear "$app"
adb shell am start -W -n "$app/.MainActivity"
wait_for 'Connect to your computer' 45
tap 'text="Connect to your computer"'
wait_for 'class="android.widget.EditText"' 10
new_code
type_code "$(cat "$work/code.txt")"
sleep 2
shot 11-keyboard
hide_keyboard
sleep 1
tap 'text="Connect"'
wait_for 'text="New nod"' 45
sleep 3
shot 12-chats-after-code
no_crash
paired 2
echo "The app paired by camera and by text, opened Nod, and opened it again by itself."
