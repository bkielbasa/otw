#!/usr/bin/env bash
# Build UCRT32.EXE (scripts/guests/ucrt32.c), a 32-bit program on the
# universal C runtime, into ${1:-$ROOT/binaries/guests}: llvm-mingw's i686
# C library imports ucrtbase through the api-ms-win-crt-* API sets, as
# 32-bit programs built with Visual Studio 2015 and later do (#153).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

CC="$MINGW/bin/i686-w64-mingw32-clang"
if [[ ! -x "$CC" ]]; then
  echo "missing $CC" >&2
  exit 2
fi
mkdir -p "$OUT"
# -fno-builtin: every C library function a call into the runtime, none
# worked out by the compiler. llvm-mingw's ucrt build links the universal C
# runtime by default.
"$CC" -O1 -fno-builtin -Wall -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  -static-libgcc -o "$OUT/UCRT32.EXE" "$ROOT/scripts/guests/ucrt32.c"
ls -l "$OUT/UCRT32.EXE"
