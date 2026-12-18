#!/usr/bin/env bash
# Build TVSORT.EXE (scripts/guests/tvsort.c), a 64-bit program whose tree
# views sort their items: TVM_SORTCHILDREN, TVM_SORTCHILDRENCB and TVI_SORT
# (#724), and TVSORT32.EXE, the same 32-bit, into
# ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
libs=(-lkernel32 -luser32 -lcomctl32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/TVSORT.EXE" "$ROOT/scripts/guests/tvsort.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/TVSORT32.EXE" "$ROOT/scripts/guests/tvsort.c" "${libs[@]}"
ls -l "$OUT/TVSORT.EXE" "$OUT/TVSORT32.EXE"
