#!/usr/bin/env bash
# Build HOOKS.EXE (scripts/guests/hooks.c), a 64-bit program that
# reports which keyboard, mouse, CBT and message filter hooks typed keys,
# clicks and the system's modal loops go past (#801, #802), and
# HOOKS32.EXE, the same 32-bit ("HOOKS.EXE two" and its "watch" process:
# other threads' and programs' low-level hooks, #803), into ${1:-$ROOT/binaries/guests}:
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
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/HOOKS.EXE" "$ROOT/scripts/guests/hooks.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/HOOKS32.EXE" "$ROOT/scripts/guests/hooks.c" "${libs[@]}"
ls -l "$OUT/HOOKS.EXE" "$OUT/HOOKS32.EXE"
