#!/usr/bin/env bash
# Build HEAPBENCH.EXE (scripts/guests/heapbench.c: malloc and free calls a
# second, #3028) for x64 into ${1:-$ROOT/binaries/guests}: llvm-mingw's
# clang, with its C library (the Universal C Runtime's malloc and free).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O2 -Wall -o "$OUT/HEAPBENCH.EXE" "$ROOT/scripts/guests/heapbench.c"
ls -l "$OUT/HEAPBENCH.EXE"
