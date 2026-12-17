#!/usr/bin/env bash
# Build TRAYW.EXE (scripts/guests/tray.c), a 64-bit program with a
# notification-area icon made with Shell_NotifyIconW, version 4, a balloon
# and a context menu (#556), and TRAYW32.EXE, the same 32-bit, into
# ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,windows -Wl,--image-base,0x400000)
libs=(-lkernel32 -luser32 -lgdi32 -lshell32 -ladvapi32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/TRAYW.EXE" "$ROOT/scripts/guests/tray.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/TRAYW32.EXE" "$ROOT/scripts/guests/tray.c" "${libs[@]}"
ls -l "$OUT/TRAYW.EXE" "$OUT/TRAYW32.EXE"
