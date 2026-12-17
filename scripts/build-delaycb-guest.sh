#!/usr/bin/env bash
# Build binaries/guests/DELAYCB.EXE (64-bit) and DELAYCB32.EXE (32-bit) from
# scripts/guests/delaycb.c: clipboard delayed rendering between processes
# (#519): WM_RENDERFORMAT sent to the owner by another process's
# GetClipboardData, WM_RENDERALLFORMATS as the owner's window goes. With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already
# there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
libs=(-luser32 -lkernel32)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/DELAYCB.EXE" "$ROOT/scripts/guests/delaycb.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/DELAYCB32.EXE" "$ROOT/scripts/guests/delaycb.c" "${libs[@]}"
ls -l "$OUT/DELAYCB.EXE" "$OUT/DELAYCB32.EXE"
