#!/usr/bin/env bash
# Run binaries/guests/ANGLE.EXE in the headless runner next to Firefox's
# ANGLE (libEGL.dll, libGLESv2.dll, the mozglue.dll both import and the
# C runtime they use), keeping
# the HLSL ANGLE hands D3DCompile (OTW_DUMP_HLSL) and the runner's log.
# OTW_FIREFOX_DIR names Firefox's program folder (default:
# ~/otw-assets/C/Program Files/Mozilla Firefox).
# usage: scripts/webgl/run-angle.sh [OUT_DIR]
set -euo pipefail
cd "$(dirname "$0")/../.."
ff="${OTW_FIREFOX_DIR:-$HOME/otw-assets/C/Program Files/Mozilla Firefox}"
out="$(realpath -m "${1:-target/angle-run}")"
cargo build -q --bin otw-vm
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
rm -rf "$out"
mkdir -p "$out"
cp binaries/guests/ANGLE.EXE "$dir/"
for dll in libEGL.dll libGLESv2.dll mozglue.dll vcruntime140.dll vcruntime140_1.dll msvcp140.dll; do
  cp "$ff/$dll" "$dir/"
done
set +e
OTW_HOST_CLIPBOARD=0 OTW_STUB_MISSING=1 OTW_DUMP_HLSL="$out" OTW_TRACE_D3DCOMPILER=1 OTW_TRACE_MODULES=1 \
  env ${RUN_ENV:-} timeout "${SECS:-600}" target/debug/otw-vm --run "$dir/ANGLE.EXE" > "$out/stdout.txt" 2> "$out/log.txt"
echo "otw-vm ended: $?"
set -e
grep -a "guest exited" "$out/stdout.txt" || true
ls "$out" | head -40
grep -a "d3dcompiler\]" "$out/log.txt" | head -20 || true
