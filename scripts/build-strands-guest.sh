#!/usr/bin/env bash
# Build STRANDS.EXE (scripts/guests/strands.c: threads that wait inside a
# callback for another thread's work, #489, and threads that spin in
# their own code, #1107) for x64, STRANDS32.EXE for x86 and STRANDSA.EXE
# for ARM64, each with the DLL it loads (STRANDSD.DLL, STRANDSD32.DLL,
# STRANDSDA.DLL: the same file with -DSTRANDS_DLL), into
# ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
source="$ROOT/scripts/guests/strands.c"
flags=(-O1 -fno-omit-frame-pointer -fno-builtin -fno-stack-protector -Wall -nostdlib)
exe=(-Wl,-e,start -Wl,--subsystem,console -Wl,--image-base,0x400000)
dll=(-DSTRANDS_DLL -shared -Wl,--image-base,0x10000000)
build() { # triple, the EXE's name, the DLL's name, the DLL's entry
  "$MINGW/bin/$1-w64-mingw32-clang" "${flags[@]}" "${dll[@]}" "-Wl,-e,$4" -o "$OUT/$3" "$source" -lkernel32
  "$MINGW/bin/$1-w64-mingw32-clang" "${flags[@]}" "${exe[@]}" "-DSTRANDS_DLL_NAME=\"$3\"" -o "$OUT/$2" "$source" -lkernel32 -luser32
  rm -f "$OUT/${3%.DLL}.lib" "$OUT/lib${3%.DLL}.dll.a"
}
build x86_64 STRANDS.EXE STRANDSD.DLL DllMainCRTStartup
build i686 STRANDS32.EXE STRANDSD32.DLL _DllMainCRTStartup@12
build aarch64 STRANDSA.EXE STRANDSDA.DLL DllMainCRTStartup
ls -l "$OUT"/STRANDS*
