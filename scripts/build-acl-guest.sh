#!/usr/bin/env bash
# Build ACLTEST.EXE (scripts/guests/acl.c), a 64-bit program that makes a
# folder only administrators may change and tries what a user's program
# may do with it (#536), and ACLADMIN.EXE, the same with a manifest that
# asks to run elevated (scripts/guests/acladmin.rc), into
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
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/ACLTEST.EXE" "$ROOT/scripts/guests/acl.c" -lkernel32 -ladvapi32 -lntdll
res="$(mktemp -d)"
(cd "$ROOT/scripts/guests" && "$MINGW/bin/x86_64-w64-mingw32-windres" acladmin.rc -O coff -o "$res/acladmin.res")
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/ACLADMIN.EXE" "$ROOT/scripts/guests/acl.c" "$res/acladmin.res" -lkernel32 -ladvapi32 -lntdll
rm -rf "$res"
ls -l "$OUT/ACLTEST.EXE" "$OUT/ACLADMIN.EXE"
