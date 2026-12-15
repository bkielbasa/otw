#!/usr/bin/env bash
# Build COLLIDED.EXE (scripts/guests/collided.c), a 64-bit program whose
# __finally blocks raise while an earlier exception unwinds through them
# (a collided unwind, #437), into ${1:-$ROOT/binaries/guests}: llvm-mingw's
# clang, __try/__finally through ntdll's __C_specific_handler, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

CC="$MINGW/bin/x86_64-w64-mingw32-clang"
if [[ ! -x "$CC" ]]; then
  echo "missing $CC" >&2
  exit 2
fi
mkdir -p "$OUT"
"$CC" -O1 -fms-extensions -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start \
  -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  -o "$OUT/COLLIDED.EXE" "$ROOT/scripts/guests/collided.c" -lkernel32 -lntdll
ls -l "$OUT/COLLIDED.EXE"
