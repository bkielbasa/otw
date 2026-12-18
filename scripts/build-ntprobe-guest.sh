#!/usr/bin/env bash
# Build NTPROBE.DLL (scripts/guests/ntprobe.c), a 32-bit DLL built for
# Windows NT (subsystem version 6.0) whose rundll32 entry `Probe` reports
# the Windows version, WOW64, environment and registry view it runs with
# (#689), and whose entry `TypeLibs` asks QueryPathOfRegTypeLib for
# versions of a library (#688), into ${1:-$ROOT/binaries/guests}:
# llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -shared
  -Wl,-e,_DllMainCRTStartup@12 -Wl,--kill-at -Wl,--image-base,0x10000000
  -Wl,--major-subsystem-version,6 -Wl,--minor-subsystem-version,0
  -Wl,--major-os-version,6 -Wl,--minor-os-version,0)
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/NTPROBE.DLL" "$ROOT/scripts/guests/ntprobe.c" -lkernel32 -ladvapi32 -loleaut32
ls -l "$OUT/NTPROBE.DLL"
