#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export NDK_HOME=$ANDROID_NDK_LATEST_HOME

(cd src-tauri && cargo fmt --check)
npm ci
npm run tauri -- android init --ci
node scripts/prepare-android.mjs
npm run tauri -- android build --ci --apk --split-per-abi --target "$@"
