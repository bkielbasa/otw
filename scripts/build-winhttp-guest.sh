#!/usr/bin/env bash
# Build WINHTTP.EXE (scripts/guests/winhttp.c), a 64-bit WinHTTP client
# that fetches pages synchronously and asynchronously, over HTTP and
# HTTPS, directly and through proxies (#527), and WINHTTP32.EXE, the same
# 32-bit, into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C
# library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
libs=(-lkernel32 -lwinhttp)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/WINHTTP.EXE" "$ROOT/scripts/guests/winhttp.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/WINHTTP32.EXE" "$ROOT/scripts/guests/winhttp.c" "${libs[@]}"
ls -l "$OUT/WINHTTP.EXE" "$OUT/WINHTTP32.EXE"
