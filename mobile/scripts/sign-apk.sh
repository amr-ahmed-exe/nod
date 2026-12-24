#!/usr/bin/env bash
set -euo pipefail

if [ $# -ne 4 ]; then
  echo "usage: sign-apk.sh <abi> <signed apk> <keystore> <key alias>" >&2
  exit 2
fi
built=$(find "$(dirname "$0")/../src-tauri/gen/android/app/build/outputs/apk" -name "*$1*release*unsigned.apk")
if [ -z "$built" ] || [ "$(echo "$built" | wc -l)" != 1 ]; then
  echo "Expected one unsigned $1 APK, found: ${built:-none}" >&2
  exit 1
fi
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
"$tools/zipalign" -P 16 -f 4 "$built" "$2"
"$tools/apksigner" sign --ks "$3" --ks-key-alias "$4" --ks-pass env:NOD_ANDROID_KEYSTORE_PASSWORD "$2"
report=$("$tools/apksigner" verify --verbose --print-certs "$2")
echo "$report"
if [ -n "${NOD_ANDROID_CERT_SHA256:-}" ]; then
  wanted=$(printf '%s' "$NOD_ANDROID_CERT_SHA256" | tr -d ':[:space:]' | tr 'A-F' 'a-f')
  found=$(sed -n 's/.*certificate SHA-256 digest: *//p' <<< "$report" | sort -u)
  if [ "$found" != "$wanted" ]; then
    rm -f "$2"
    echo "The APK is signed by certificate ${found:-unknown}, not the expected $wanted." >&2
    exit 1
  fi
fi
