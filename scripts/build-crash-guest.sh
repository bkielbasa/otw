#!/usr/bin/env bash
# Build CRASH.EXE (scripts/guests/crash.c), a 64-bit program that crashes,
# and CRASH32.EXE, the same 32-bit,
# with an access violation nobody handles (#28: the crash dialog and the
# minidump), into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C
# library.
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
flags=(-O1 -fno-omit-frame-pointer -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000 -Wl,--build-id)
"$CC" "${flags[@]}" -o "$OUT/CRASH.EXE" "$ROOT/scripts/guests/crash.c" -lkernel32
# The same, 32-bit (#487: an x86 dump).
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/CRASH32.EXE" "$ROOT/scripts/guests/crash.c" -lkernel32
ls -l "$OUT/CRASH.EXE" "$OUT/CRASH32.EXE"
