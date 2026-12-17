#!/usr/bin/env bash
# Build CLIPWATCH.EXE (scripts/guests/clipwatch.c), a 64-bit clipboard
# viewer and listener that logs every clipboard message it gets (#614),
# into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,windows -Wl,--image-base,0x400000)
libs=(-lkernel32 -luser32 -lgdi32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/CLIPWATCH.EXE" "$ROOT/scripts/guests/clipwatch.c" "${libs[@]}"
ls -l "$OUT/CLIPWATCH.EXE"
