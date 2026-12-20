#!/usr/bin/env bash
# Build SUSPEND.EXE (scripts/guests/suspend.c: SuspendThread, ResumeThread,
# GetThreadContext and SetThreadContext, #642) for x64, SUSPEND32.EXE for
# x86 and SUSPENDA.EXE for ARM64 into ${1:-$ROOT/binaries/guests}:
# llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-omit-frame-pointer -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/SUSPEND.EXE" "$ROOT/scripts/guests/suspend.c" -lkernel32
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/SUSPEND32.EXE" "$ROOT/scripts/guests/suspend.c" -lkernel32
"$MINGW/bin/aarch64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/SUSPENDA.EXE" "$ROOT/scripts/guests/suspend.c" -lkernel32
ls -l "$OUT/SUSPEND.EXE" "$OUT/SUSPEND32.EXE" "$OUT/SUSPENDA.EXE"
