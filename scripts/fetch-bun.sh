#!/bin/bash
# Installs the pinned Bun used to build the phone client into .tools/bin,
# without touching any Bun installed elsewhere, and prints its path.
#
#   scripts/fetch-bun.sh          # install if missing, then verify
#   scripts/fetch-bun.sh --check  # verify only; fail if missing or altered
#
# Both the download and the installed binary are checked against SHA-256
# hashes pinned here, so neither a changed release nor a binary swapped in
# .tools/ afterwards can slip into a build. Messages go to stderr; stdout is
# only the verified path.
set -euo pipefail

VERSION="1.4.4"
ASSET="bun-darwin-aarch64.zip"
ZIP_SHA256="c240d7f0ccb90c263a849fcdb09b7ee62630d921348ed6aafda86b9d577bc510"
BIN_SHA256="0a2237cdcfa0d16ef501d9acca9f0026309ef348bea7393a64e8d1e3609565cc"

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
TOOLS="$ROOT/.tools"
BIN="$TOOLS/bin/bun"

verified() {
  [[ -f "$BIN" ]] && [[ "$(shasum -a 256 "$BIN" | cut -d' ' -f1)" == "$BIN_SHA256" ]]
}

if [[ "${1:-}" == "--check" ]]; then
  verified || { echo "error: $BIN is missing or doesn't match the pinned bun $VERSION. Run scripts/fetch-bun.sh" >&2; exit 1; }
  echo "$BIN"
  exit 0
fi

if ! verified; then
  WORK="$(mktemp -d)"
  trap 'rm -rf "$WORK"' EXIT
  curl --fail --location --proto '=https' --tlsv1.2 --silent --show-error \
    --output "$WORK/$ASSET" "https://github.com/oven-sh/bun/releases/download/bun-v$VERSION/$ASSET"
  echo "$ZIP_SHA256  $WORK/$ASSET" | shasum -a 256 -c - >&2
  ditto -x -k "$WORK/$ASSET" "$WORK/x"
  mkdir -p "$TOOLS/bin"
  mv "$WORK/x/bun-darwin-aarch64/bun" "$BIN"
  chmod 755 "$BIN"
  verified || { echo "error: the installed bun doesn't match its pinned hash" >&2; exit 1; }
  echo "bun $VERSION installed and verified" >&2
fi
echo "$BIN"
