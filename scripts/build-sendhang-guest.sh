#!/usr/bin/env bash
# Build SENDHANG.EXE (scripts/guests/sendhang.c), a 64-bit program whose
# first thread stands still in SendMessage to a window of a thread that
# never looks for messages (#858), into ${1:-$ROOT/binaries/guests}:
# llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,windows -Wl,--image-base,0x400000)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/SENDHANG.EXE" "$ROOT/scripts/guests/sendhang.c" -lkernel32 -luser32
ls -l "$OUT/SENDHANG.EXE"
