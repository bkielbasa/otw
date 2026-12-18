#!/usr/bin/env bash
# Build binaries/guests/MIXTEXT.EXE (64-bit) from scripts/guests/mixtext.c:
# lines mixing scripts drawn with TextOutW, ExtTextOutW and DrawTextW in
# a bitmap and a TrueType font, framed by their measures (#708). With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one
# already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/MIXTEXT.EXE" "$ROOT/scripts/guests/mixtext.c" -luser32 -lgdi32
ls -l "$OUT/MIXTEXT.EXE"
