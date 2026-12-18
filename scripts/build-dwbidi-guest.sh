#!/usr/bin/env bash
# Build binaries/guests/DWBIDI.EXE (64-bit) and DWBIDI32.EXE (32-bit) from
# scripts/guests/dwbidi.c: DirectWrite's AnalyzeBidi on Hebrew, Arabic and
# Latin with the directional marks, embeddings, overrides, an isolate and
# paired brackets (#808, #813), drawn in their order against GDI's
# TextOutW. With llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use
# only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/DWBIDI.EXE" "$ROOT/scripts/guests/dwbidi.c" -ldwrite -lgdi32
"$MINGW/bin/i686-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/DWBIDI32.EXE" "$ROOT/scripts/guests/dwbidi.c" -ldwrite -lgdi32
ls -l "$OUT/DWBIDI.EXE" "$OUT/DWBIDI32.EXE"
