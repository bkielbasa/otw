#!/usr/bin/env bash
# Build HEADERS.EXE (scripts/guests/headers.c), a 64-bit program with a
# header control's filter row and checkboxes and a list view whose header
# has a checkbox (#608), and HEADERS32.EXE, the same 32-bit, into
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
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/HEADERS.EXE" "$ROOT/scripts/guests/headers.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/HEADERS32.EXE" "$ROOT/scripts/guests/headers.c" "${libs[@]}"
ls -l "$OUT/HEADERS.EXE" "$OUT/HEADERS32.EXE"
