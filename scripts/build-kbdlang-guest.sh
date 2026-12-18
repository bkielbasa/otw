#!/usr/bin/env bash
# Build KBDLANG.EXE (scripts/guests/kbdlang.c), a 64-bit window that
# checks the keyboard-layout functions and logs the user's switches (#505),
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
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/KBDLANG.EXE" "$ROOT/scripts/guests/kbdlang.c" "${libs[@]}"
ls -l "$OUT/KBDLANG.EXE"
