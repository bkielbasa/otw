#!/usr/bin/env bash
# Build WCTOMB.EXE (scripts/guests/wctomb.c), a 64-bit program that
# reports what WideCharToMultiByte, GetWindowTextA and the clipboard's
# CF_TEXT give for characters the code page lacks (#707), and
# WCTOMB32.EXE, the same 32-bit, into ${1:-$ROOT/binaries/guests}:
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
libs=(-lkernel32 -luser32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/WCTOMB.EXE" "$ROOT/scripts/guests/wctomb.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/WCTOMB32.EXE" "$ROOT/scripts/guests/wctomb.c" "${libs[@]}"
ls -l "$OUT/WCTOMB.EXE" "$OUT/WCTOMB32.EXE"
