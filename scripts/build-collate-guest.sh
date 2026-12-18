#!/usr/bin/env bash
# Build binaries/guests/COLLATE.EXE (64-bit) and COLLATE32.EXE (32-bit)
# from scripts/guests/collate.c: CompareString, lstrcmp, sort keys and
# FindNLSString in Windows' linguistic order, with their flags, and the C
# runtime's collation in the "C" locale (#700). With llvm-mingw
# (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/COLLATE.EXE" "$ROOT/scripts/guests/collate.c"
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/COLLATE32.EXE" "$ROOT/scripts/guests/collate.c"
ls -l "$OUT/COLLATE.EXE" "$OUT/COLLATE32.EXE"
