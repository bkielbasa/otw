#!/usr/bin/env bash
# Build binaries/guests/LABELS.EXE and LABELS6.EXE (64-bit) from
# scripts/guests/labels.c: which controls draw and measure their labels as
# DrawTextW does and which as TextOutW does (#866). LABELS6.EXE has a
# manifest asking for comctl32 version 6 (scripts/guests/labels6.rc). With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already
# there).
# Run on Windows by scripts/windows-oracle/guests.py; under OTW its checks
# are unit tests (the_labels_guests_checks_hold_* in otw-win32-comctl).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
res="$(mktemp -d)"
trap 'rm -rf "$res"' EXIT
(cd "$ROOT/scripts/guests" && "$MINGW/bin/x86_64-w64-mingw32-windres" labels6.rc -O coff -o "$res/labels6.res")
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/LABELS.EXE" "$ROOT/scripts/guests/labels.c" -lcomctl32 -lgdi32 -luser32
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -DLABELS_V6 -o "$OUT/LABELS6.EXE" "$ROOT/scripts/guests/labels.c" "$res/labels6.res" -lcomctl32 -lgdi32 -luser32
ls -l "$OUT/LABELS.EXE" "$OUT/LABELS6.EXE"
