#!/usr/bin/env bash
# Build NETSTAT.EXE (scripts/guests/netstat.c), a 64-bit program that asks
# the Network List Manager, IP Helper's connectivity hint, SENSAPI and
# WinINet whether there is a network, the internet and a metered
# connection, and listens for their changes (#577, #574), and
# NETSTAT32.EXE, the same 32-bit, into ${1:-$ROOT/binaries/guests}:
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
libs=(-lkernel32 -ladvapi32 -lole32 -liphlpapi -lsensapi -lwininet)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/NETSTAT.EXE" "$ROOT/scripts/guests/netstat.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/NETSTAT32.EXE" "$ROOT/scripts/guests/netstat.c" "${libs[@]}"
ls -l "$OUT/NETSTAT.EXE" "$OUT/NETSTAT32.EXE"
