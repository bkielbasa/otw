#!/usr/bin/env bash
# Build binaries/guests/OLEPIC.EXE (64-bit) and OLEPIC32.EXE (32-bit) from
# scripts/guests/olepic.c: an automation object's float and double results
# through IDispatch::Invoke (#623: ST0 on 32-bit) and OLE pictures loaded
# from streams and rendered (OleLoadPicture, #625). With llvm-mingw
# (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
libs=(-lole32 -loleaut32 -luser32 -lgdi32 -luuid)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/OLEPIC.EXE" "$ROOT/scripts/guests/olepic.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/OLEPIC32.EXE" "$ROOT/scripts/guests/olepic.c" "${libs[@]}"
ls -l "$OUT/OLEPIC.EXE" "$OUT/OLEPIC32.EXE"
