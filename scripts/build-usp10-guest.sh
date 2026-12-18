#!/usr/bin/env bash
# Build binaries/guests/USP.EXE (64-bit) and USP32.EXE (32-bit) from
# scripts/guests/usp10.c: Polish, Japanese and emoji through Uniscribe's
# ScriptStringAnalyse/Out and ScriptItemize/Shape/Place/TextOut (#718), and
# OpenType shaping: Arabic, ligatures, kerning, marks (#794). With llvm-mingw
# (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/USP.EXE" "$ROOT/scripts/guests/usp10.c" -lusp10 -lgdi32
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/USP32.EXE" "$ROOT/scripts/guests/usp10.c" -lusp10 -lgdi32
ls -l "$OUT/USP.EXE" "$OUT/USP32.EXE"
