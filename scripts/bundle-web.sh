#!/bin/bash
# Builds the phone client and copies it into the app bundle. Xcode runs this
# after compiling; set PALMLITE_SKIP_WEB=1 (or the older CMDPALM_SKIP_WEB=1)
# to reuse an existing web/dist.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
WEB="$ROOT/web"

if [[ "${PALMLITE_SKIP_WEB:-${CMDPALM_SKIP_WEB:-0}}" != "1" || ! -f "$WEB/dist/index.html" ]]; then
  # Only the pinned, hash-checked bun in .tools/bin; never one from the PATH.
  BUN="$("$ROOT/scripts/fetch-bun.sh" --check)"
  export PATH="$(dirname "$BUN"):$PATH"
  cd "$WEB"
  # Quick when nothing changed. Dependencies come only from the lockfile, and
  # their install scripts never run.
  "$BUN" install --frozen-lockfile --ignore-scripts
  "$BUN" run build
fi

if [[ -n "${TARGET_BUILD_DIR:-}" && -n "${UNLOCALIZED_RESOURCES_FOLDER_PATH:-}" ]]; then
  DEST="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH/web"
  rm -rf "$DEST"
  mkdir -p "$DEST"
  cp -R "$WEB/dist/." "$DEST/"
fi
