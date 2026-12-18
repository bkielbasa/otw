#!/usr/bin/env bash
# Build FILEDLG.EXE (scripts/guests/filedlg.c), a 64-bit program whose
# hooks drive the common file dialogs and report what they get (#740):
# notifications, CDM_* answers, several files, FNERR_BUFFERTOOSMALL, the
# old-style hook and a template; OFN_NOREADONLYRETURN, sharing
# violations, CDM_GETFOLDERIDLIST, an old-style template and 8.3 names
# (#748); IFileOpenDialog's events while it is up (#749); and FILEDLG32.EXE, the same 32-bit,
# into ${1:-$ROOT/binaries/guests}: llvm-mingw's clang, no C library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
flags=(-O1 -fno-builtin -fno-stack-protector -Wall -nostdlib -Wl,-e,start
  -Wl,--subsystem,console -Wl,--image-base,0x400000)
libs=(-lkernel32 -luser32 -lcomdlg32 -lole32 -lshell32)
"$MINGW/bin/x86_64-w64-mingw32-clang" "${flags[@]}" -o "$OUT/FILEDLG.EXE" "$ROOT/scripts/guests/filedlg.c" "${libs[@]}"
"$MINGW/bin/i686-w64-mingw32-clang" "${flags[@]}" -o "$OUT/FILEDLG32.EXE" "$ROOT/scripts/guests/filedlg.c" "${libs[@]}"
ls -l "$OUT/FILEDLG.EXE" "$OUT/FILEDLG32.EXE"
