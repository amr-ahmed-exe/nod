#!/usr/bin/env bash
set -euo pipefail

if [ $# -ne 1 ]; then
  echo "usage: sign-release-apk.sh <signed apk>" >&2
  exit 2
fi
: "${NOD_DESKTOP_VERSION:?The release version is not set.}"
: "${NOD_ANDROID_KEYSTORE_BASE64:?The signing key is not set.}"
: "${NOD_ANDROID_KEYSTORE_PASSWORD:?The signing key password is not set.}"
: "${NOD_ANDROID_CERT_SHA256:?The expected certificate fingerprint is not set.}"
keys=$(mktemp -d)
trap 'rm -rf "$keys"' EXIT
(umask 077 && printf '%s' "$NOD_ANDROID_KEYSTORE_BASE64" | base64 --decode > "$keys/release.p12")
mkdir -p "$(dirname "$1")"
bash "$(dirname "$0")/sign-apk.sh" arm64 "$1" "$keys/release.p12" nod
IFS=. read -r major minor patch <<< "$NOD_DESKTOP_VERSION"
expected="package: name='io.github.amrahmedexe.nod' versionCode='$((major * 1000000 + minor * 1000 + patch))' versionName='$NOD_DESKTOP_VERSION'"
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
badging=$("$tools/aapt2" dump badging "$1")
if ! grep -qF "$expected" <<< "$badging"; then
  echo "The APK is not $expected. It says: $(grep '^package:' <<< "$badging")" >&2
  exit 1
fi
