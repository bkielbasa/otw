#!/usr/bin/env bash
# Build ATTRIB.EXE (scripts/guests/attrib.c), a 64-bit program that sets
# and reads files' attributes (#773) and 8.3 names (#772), and
# ATTRIB32.EXE, the same 32-bit, into ${1:-$ROOT/binaries/guests}:
# llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
libs=(-lkernel32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/ATTRIB.EXE" "$ROOT/scripts/guests/attrib.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/ATTRIB32.EXE" "$ROOT/scripts/guests/attrib.c" "${libs[@]}"
ls -l "$OUT/ATTRIB.EXE" "$OUT/ATTRIB32.EXE"
