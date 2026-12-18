#!/usr/bin/env bash
# Build LVSORT.EXE (scripts/guests/lvsort.c), a 64-bit program whose list
# views sort their items: LVS_SORTASCENDING, LVS_SORTDESCENDING, LVM_SORTITEMS
# and LVM_SORTITEMSEX on a column click (#712), and LVSORT32.EXE, the same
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
libs=(-lkernel32 -luser32 -lcomctl32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/LVSORT.EXE" "$ROOT/scripts/guests/lvsort.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/LVSORT32.EXE" "$ROOT/scripts/guests/lvsort.c" "${libs[@]}"
ls -l "$OUT/LVSORT.EXE" "$OUT/LVSORT32.EXE"
