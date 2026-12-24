set -eu

commit=abefa6dbdb57fd2971c0d24ec563f24de57477ca
here=$(dirname "$0")
source=/tmp/career-ops-source
target=/opt/career-ops
curl -fsSL --retry 3 "https://github.com/career-ops-hq/career-ops/archive/$commit.tar.gz" -o /tmp/career-ops.tar.gz
printf '%s\n' '9efa7573f248ca3b986ad4a01e14c8d65b068b01ab7296314ba280ab8133adf5  /tmp/career-ops.tar.gz' | sha256sum -c -
mkdir "$source" "$target" "$target/examples"
tar -xzf /tmp/career-ops.tar.gz -C "$source" --strip-components=1
test "$(node -p "require('$source/package.json').version")" = 1.39.0
cd "$source"
cp -R ./*.mjs lib providers plugins seeds templates modes data-static package.json tracker-aliases.json LICENSE "$target/"
cp examples/cv-example.md "$target/examples/"
cd "$target"
rm providers/local-parser.mjs update-system.mjs updater-migration-tests.mjs upgrade-tests.mjs test-all.mjs
install -m 444 "$here/career-ops-lock.json" package-lock.json
npm ci --omit=dev --ignore-scripts --no-audit --no-fund
rm -rf node_modules/.bin node_modules/playwright node_modules/playwright-core node_modules/@google
mkdir /tmp/career-ops-check
printf '%s\n' '{"tracked_companies":[],"job_boards":[]}' >/tmp/career-ops-check/portals.yml
CAREER_OPS_DATA_DIR=/tmp/career-ops-check node scan.mjs --dry-run >/tmp/career-ops-check/scan.log 2>&1 && CAREER_OPS_DATA_DIR=/tmp/career-ops-check node scan-ats-full.mjs --help >>/tmp/career-ops-check/scan.log 2>&1 && ! grep -q 'failed to load' /tmp/career-ops-check/scan.log || {
  cat /tmp/career-ops-check/scan.log >&2
  exit 1
}
rm -rf "$source" /tmp/career-ops.tar.gz /tmp/career-ops-check
chmod -R a+rX,go-w "$target"
