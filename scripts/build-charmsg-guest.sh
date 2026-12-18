#!/usr/bin/env bash
# Build CHARMSG.EXE (scripts/guests/charmsg.c), a 64-bit program that
# reports what GetMessageA/W and PeekMessageA/W give it for a typed or
# posted character and what its ANSI and Unicode window procedures get
# (#691), and CHARMSG32.EXE, the same 32-bit, into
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
libs=(-lkernel32 -luser32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/CHARMSG.EXE" "$ROOT/scripts/guests/charmsg.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/CHARMSG32.EXE" "$ROOT/scripts/guests/charmsg.c" "${libs[@]}"
ls -l "$OUT/CHARMSG.EXE" "$OUT/CHARMSG32.EXE"
