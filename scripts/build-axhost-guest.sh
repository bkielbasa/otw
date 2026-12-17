#!/usr/bin/env bash
# Build binaries/guests/AXHOST.EXE (scripts/guests/axhost.c, 64-bit): a
# script host's IDispatch calls into VLC's ActiveX control, which answers
# them through its type library (DispGetIDsOfNames, DispInvoke: #603),
# and ExtractIconExW of a program file not loaded (#523). With llvm-mingw
# (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
  -o "$OUT/AXHOST.EXE" "$ROOT/scripts/guests/axhost.c" -lole32 -loleaut32 -lshell32 -luser32 -lgdi32 -luuid
ls -l "$OUT/AXHOST.EXE"
