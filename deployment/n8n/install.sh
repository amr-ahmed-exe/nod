#!/bin/sh
set -eu

REPOSITORY="${NOD_UPDATE_REPO:-amr-ahmed-exe/nod}"
VERSION="${NOD_VERSION:-}"
INSTALL_DIR="${NOD_INSTALL_DIR:-$HOME/.local/bin}"
ASSET="nod-linux-x86_64.tar.gz"
SUMS="SHA256SUMS-linux-x64"

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'nod install: %s\n' "$*" >&2
  exit 1
}

find_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    printf '%s\n' sha256sum
  elif command -v shasum >/dev/null 2>&1; then
    printf '%s\n' 'shasum -a 256'
  else
    fail 'sha256sum or shasum is required.'
  fi
}

case "$(uname -s)" in
  Linux) ;;
  *) fail "This installer supports Linux only. Use the Windows installer on Windows." ;;
esac

case "$(uname -m)" in
  x86_64 | amd64) ;;
  *) fail "Nod publishes x86_64 Linux builds only. This computer is $(uname -m)." ;;
esac

if [ -n "$VERSION" ]; then
  case "$VERSION" in
    nod-v*) TAG="$VERSION" ;;
    v*) TAG="nod-$VERSION" ;;
    *) TAG="nod-v$VERSION" ;;
  esac
else
  TAG=$(curl -fsSL --retry 2 "https://api.github.com/repos/$REPOSITORY/releases/latest" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
  [ -n "$TAG" ] || fail "Could not find the latest Nod release in $REPOSITORY."
fi

BASE="https://github.com/$REPOSITORY/releases/download/$TAG"
WORK=$(mktemp -d)
cleanup() {
  rm -rf "$WORK"
}
trap cleanup EXIT INT TERM

say "Downloading Nod $TAG."
curl -fsSL --retry 2 -o "$WORK/$ASSET" "$BASE/$ASSET" || fail "Could not download $BASE/$ASSET."
curl -fsSL --retry 2 -o "$WORK/$SUMS" "$BASE/$SUMS" || fail "Could not download $BASE/$SUMS."

LINE=$(grep "  $ASSET$" "$WORK/$SUMS" | head -n 1 || true)
[ -n "$LINE" ] || fail "The Nod $TAG checksums do not list $ASSET."
EXPECTED=$(printf '%s' "$LINE" | awk '{print $1}')
printf '%s' "$EXPECTED" | grep -Eq '^[a-fA-F0-9]{64}$' || fail "The Nod $TAG checksum for $ASSET is invalid."
SHA_COMMAND=$(find_sha256)
ACTUAL=$($SHA_COMMAND "$WORK/$ASSET" | awk '{print $1}')
[ "$ACTUAL" = "$EXPECTED" ] || fail "Nod $TAG failed the SHA-256 check. Expected $EXPECTED, got $ACTUAL."

tar -tzf "$WORK/$ASSET" | while IFS= read -r name; do
  case "$name" in
    /* | .. | ../* | */../* | */..) fail "The Nod $TAG archive contains an unsafe path: $name." ;;
  esac
done

tar -xzf "$WORK/$ASSET" -C "$WORK"
[ -f "$WORK/nod" ] || fail "The Nod $TAG archive does not contain nod."
[ -d "$WORK/postgres" ] || fail "The Nod $TAG archive does not contain its database files."
mkdir -p "$INSTALL_DIR" "$INSTALL_DIR/../lib/nod"
DATABASE_DIR="$INSTALL_DIR/../lib/nod/postgres"
rm -rf "$DATABASE_DIR.new"
cp -R "$WORK/postgres" "$DATABASE_DIR.new" || fail "Could not install the database files to $DATABASE_DIR."
rm -rf "$DATABASE_DIR"
mv "$DATABASE_DIR.new" "$DATABASE_DIR" || fail "Could not install the database files to $DATABASE_DIR."
cp "$WORK/nod" "$INSTALL_DIR/nod" || fail "Could not install Nod to $INSTALL_DIR."
chmod 0755 "$INSTALL_DIR/nod" || fail "Could not make $INSTALL_DIR/nod executable."

mkdir -p "$INSTALL_DIR/../share/nod"
cp "$WORK/README.md" "$INSTALL_DIR/../share/nod/README.md" 2>/dev/null || true
cp "$WORK/LICENSE" "$INSTALL_DIR/../share/nod/LICENSE" 2>/dev/null || true
cp "$WORK/NOTICE" "$INSTALL_DIR/../share/nod/NOTICE" 2>/dev/null || true

say "Nod $TAG is installed at $INSTALL_DIR/nod."
say "Linux is a preview: connect Nod to a server. The local private computer needs the Linux runtime port."
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) say "Add $INSTALL_DIR to PATH to run nod from a terminal." ;;
esac
