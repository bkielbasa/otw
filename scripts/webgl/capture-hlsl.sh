#!/usr/bin/env bash
# Run Firefox in the headless runner (otw-vm --run) on scripts/webgl/cube.html
# and keep the HLSL that ANGLE hands D3DCompile (OTW_DUMP_HLSL), with the
# runner's log. Firefox is not distributed with OTW: OTW_FIREFOX_DIR names
# its program folder (default: ~/otw-assets/C/Program Files/Mozilla Firefox).
# usage: scripts/webgl/capture-hlsl.sh [OUT_DIR] [SECONDS] [PAGE]
set -euo pipefail
cd "$(dirname "$0")/../.."
ff="${OTW_FIREFOX_DIR:-$HOME/otw-assets/C/Program Files/Mozilla Firefox}"
out="${1:-target/hlsl-capture}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
secs="${2:-240}"
page="${3:-scripts/webgl/cube.html}"
scripts/cargo.sh build -q --bin otw-vm
drive="$(mktemp -d)"
# Logs Firefox writes on drive C: (MOZ_LOG_FILE=C:\moz.log) are kept in OUT_DIR.
trap 'cp "$drive"/*.log* "$out"/ 2>/dev/null; rm -rf "$drive"' EXIT
rm -rf "$out"
mkdir -p "$out" "$drive/Program Files" "$drive/profile"
cp -r "$ff" "$drive/Program Files/Mozilla Firefox"
# A file is opened from drive C:, a URL (about:support) as it is.
url="file:///C:/page.html"
if [ -f "$page" ]; then cp "$page" "$drive/page.html"; else url="$page"; fi
# Firefox as a user has it (#2966): without OTW's old prefs, in the copy
# only, and with a profile that just keeps it offline and quiet. It draws
# its own window in software then (#1799): the HLSL is the page's.
# CAPTURE_PREFS adds prefs, user_pref("NAME", VALUE); lines.
rm -f "$drive/Program Files/Mozilla Firefox/defaults/pref/otw.js"
cp tests/firefox/user.js "$drive/profile/user.js"
if [ -n "${CAPTURE_PREFS:-}" ]; then printf '%s\n' "$CAPTURE_PREFS" >> "$drive/profile/user.js"; fi
set +e
OTW_DRIVE_C="$drive" OTW_HOST_CLIPBOARD=0 OTW_STUB_MISSING=1 \
  OTW_ENV_MOZ_CRASHREPORTER_DISABLE=1 OTW_DUMP_HLSL="$out" OTW_TRACE_D3DCOMPILER=1 OTW_TRACE_TITLES=1 \
  env ${CAPTURE_ENV:-} timeout "$secs" target/debug/otw-vm --run "$drive/Program Files/Mozilla Firefox/firefox.exe" \
  --args "-no-remote -profile C:\\profile $url" > "$out/stdout.txt" 2> "$out/log.txt"
echo "otw-vm ended: $?"
set -e
ls -la "$out"
grep -a "d3dcompiler\|\[webgl\]\|title" "$out/log.txt" | tail -40 || true
