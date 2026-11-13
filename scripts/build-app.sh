#!/bin/bash
# Builds a release copy of PalmLite.app into build/Release/.
#
#   scripts/build-app.sh [--version 1.2.3] [--debug]
#
# The app is signed ad-hoc with the hardened runtime and no entitlements; no
# keychain identity is ever used. macOS ties the Accessibility permission to
# the signature, and ad-hoc signatures change with every build, so after
# installing a new build turn PalmLite off and on again in System Settings →
# Privacy & Security → Accessibility.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
CONFIGURATION=Release
VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || { echo "error: --version needs a value, like 1.2.3" >&2; exit 2; }
      VERSION="${2#v}"; shift 2 ;;
    --debug) CONFIGURATION=Debug; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
fi
if [[ ! "$VERSION" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)$ ]]; then
  echo "error: use a version like 1.2.3 with minor and patch numbers below 100 (got '$VERSION')" >&2
  exit 2
fi
# A build number that always increases with the version.
BUILD=$(( BASH_REMATCH[1] * 10000 + BASH_REMATCH[2] * 100 + BASH_REMATCH[3] ))

# Only the pinned, hash-checked bun in .tools/bin (scripts/fetch-bun.sh); a
# missing or altered copy stops the build instead of falling back to the PATH.
BUN="$("$ROOT/scripts/fetch-bun.sh" --check)"
export PATH="$(dirname "$BUN"):$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
for tool in cargo bun xcodegen xcodebuild codesign; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required (see CONTRIBUTING.md)" >&2; exit 1; }
done

echo "==> Building PalmLite $VERSION ($BUILD), $CONFIGURATION"
"$ROOT/scripts/build-core.sh"
# --ignore-scripts: dependencies' install scripts never run on this Mac.
(cd "$ROOT/web" && "$BUN" install --frozen-lockfile --ignore-scripts && "$BUN" run build)
(cd "$ROOT/apple" && xcodegen generate --quiet)

DERIVED="$ROOT/build/DerivedData"
LOG="$ROOT/build/xcodebuild.log"
mkdir -p "$ROOT/build"
if ! CMDPALM_SKIP_WEB=1 xcodebuild \
  -project "$ROOT/apple/CmdPalm.xcodeproj" \
  -scheme CmdPalm \
  -configuration "$CONFIGURATION" \
  -derivedDataPath "$DERIVED" \
  -destination "platform=macOS,arch=arm64" \
  MARKETING_VERSION="$VERSION" \
  CURRENT_PROJECT_VERSION="$BUILD" \
  build >"$LOG" 2>&1; then
  grep -E "error:" "$LOG" | sort -u | head -40 >&2 || true
  echo "error: xcodebuild failed; full log in $LOG" >&2
  exit 1
fi
grep -E "\.swift:[0-9]+:[0-9]+: warning:" "$LOG" | sort -u || true

OUT="$ROOT/build/$CONFIGURATION"
APP="$OUT/PalmLite.app"
rm -rf "$APP"
mkdir -p "$OUT"
ditto "$DERIVED/Build/Products/$CONFIGURATION/PalmLite.app" "$APP"

# Ad-hoc only ("-"), with the hardened runtime and the (empty) entitlements.
codesign --force --timestamp=none --options runtime \
  --entitlements "$ROOT/apple/CmdPalm/CmdPalm.entitlements" \
  --sign - "$APP"
codesign --verify --deep --strict "$APP"

echo "==> $APP"
echo "    signed ad-hoc"
