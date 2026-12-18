#!/usr/bin/env bash
# Build binaries/guests/LVDRAG.EXE (64-bit) from scripts/guests/lvdrag.c:
# a program that drags files from its list view with the drag image
# helper's InitializeFromWindow on the list (#722, #723); "X Y exit" ends
# it three seconds into a drag. With llvm-mingw (scripts/toolchain.sh;
# OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
libs=(-lole32 -luuid -luser32 -lgdi32 -lshell32 -lcomctl32)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -s -Wall -Wl,--subsystem,windows \
  -o "$OUT/LVDRAG.EXE" "$ROOT/scripts/guests/lvdrag.c" "${libs[@]}"
ls -l "$OUT/LVDRAG.EXE"
