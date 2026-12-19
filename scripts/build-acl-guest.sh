#!/usr/bin/env bash
# Build ACLTEST.EXE (scripts/guests/acl.c), a 64-bit program that makes a
# folder only administrators may change and tries what a user's program
# may do with it (#536), into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/ACLTEST.EXE" "$ROOT/scripts/guests/acl.c" -lkernel32 -ladvapi32 -lntdll
ls -l "$OUT/ACLTEST.EXE"
