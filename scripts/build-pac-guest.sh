#!/usr/bin/env bash
# Build PAC.EXE (scripts/guests/pac.c), a 64-bit program that asks
# WinHTTP which proxy a proxy auto-config script picks and fetches a page
# through WinINet with the user's settings (#42), finds it by WPAD
# (#528) and reads each card's DHCP options with DHCP's client API (#637),
# and PAC32.EXE, the same 32-bit, into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C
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
libs=(-lkernel32 -ladvapi32 -lwinhttp -lwininet -liphlpapi -ldhcpcsvc)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/PAC.EXE" "$ROOT/scripts/guests/pac.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/PAC32.EXE" "$ROOT/scripts/guests/pac.c" "${libs[@]}"
ls -l "$OUT/PAC.EXE" "$OUT/PAC32.EXE"
