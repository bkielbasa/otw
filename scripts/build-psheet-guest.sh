#!/usr/bin/env bash
# Build PSHEET.EXE (scripts/guests/psheet.c), a 64-bit program showing a
# property sheet whose pages are titled in Unicode, with tabs to switch
# them, and a wizard (#732), with a string table read by LoadStringW
# (scripts/guests/psheet.rc, #767), and PSHEET32.EXE, the same 32-bit, into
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
libs=(-lkernel32 -luser32 -lcomctl32)
res="$(mktemp -d)"
trap 'rm -rf "$res"' EXIT
"$MINGW/bin/x86_64-w64-mingw32-windres" -c 65001 -I "$ROOT/scripts/guests" "$ROOT/scripts/guests/psheet.rc" -O coff -o "$res/psheet64.res"
"$MINGW/bin/i686-w64-mingw32-windres" -c 65001 -I "$ROOT/scripts/guests" "$ROOT/scripts/guests/psheet.rc" -O coff -o "$res/psheet32.res"
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/PSHEET.EXE" "$ROOT/scripts/guests/psheet.c" "$res/psheet64.res" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/PSHEET32.EXE" "$ROOT/scripts/guests/psheet.c" "$res/psheet32.res" "${libs[@]}"
ls -l "$OUT/PSHEET.EXE" "$OUT/PSHEET32.EXE"
