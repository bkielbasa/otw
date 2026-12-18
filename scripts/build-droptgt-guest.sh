#!/usr/bin/env bash
# Build binaries/guests/DROPTGT.EXE (64-bit) from scripts/guests/droptgt.c:
# an OLE drop target that reads each dragged file's FileContents by its
# index while a drag goes on and at the drop, makes the drag image helper,
# and scrolls while a drag rests at its bottom edge (#666, #680). With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already
# there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
libs=(-lole32 -luuid -luser32 -lgdi32 -lshell32)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -s -Wall -Wl,--subsystem,windows \
  -o "$OUT/DROPTGT.EXE" "$ROOT/scripts/guests/droptgt.c" "${libs[@]}"
ls -l "$OUT/DROPTGT.EXE"
