#!/usr/bin/env bash
# Build binaries/guests/IDLIST.EXE (64-bit) and IDLIST32.EXE (32-bit) from
# scripts/guests/idlist.c: the shell's items taken by their ID lists
# (Shell IDList Array, SHBindToParent, #663). With llvm-mingw
# (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
libs=(-lole32 -lshell32 -luser32 -lgdi32 -luuid -ladvapi32)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/IDLIST.EXE" "$ROOT/scripts/guests/idlist.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/IDLIST32.EXE" "$ROOT/scripts/guests/idlist.c" "${libs[@]}"
ls -l "$OUT/IDLIST.EXE" "$OUT/IDLIST32.EXE"
