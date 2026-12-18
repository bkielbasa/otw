#!/usr/bin/env bash
# Build binaries/guests/MIRROR.EXE (64-bit) and MIRROR32.EXE (32-bit) from
# scripts/guests/mirror.c: mirrored DCs (SetLayout(LAYOUT_RTL), a
# WS_EX_LAYOUTRTL window's DC) and Uniscribe's SSA_LAYOUTRTL (#805);
# mirrored windows, an RTL dialog and an MB_RTLREADING message box (#811). With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already
# there).
# Run on Windows by scripts/windows-oracle/guests.py; under OTW its checks
# are unit tests (the_mirror_guests_* in otw-win32-core's gdi/mirror/tests.rs
# and those its header names).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/MIRROR.EXE" "$ROOT/scripts/guests/mirror.c" -lusp10 -lcomctl32 -lgdi32 -luser32
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/MIRROR32.EXE" "$ROOT/scripts/guests/mirror.c" -lusp10 -lcomctl32 -lgdi32 -luser32
ls -l "$OUT/MIRROR.EXE" "$OUT/MIRROR32.EXE"
