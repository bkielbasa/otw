#!/usr/bin/env bash
# Build VCRT32.EXE and VCRT64.EXE (scripts/guests/vcrt.c) into
# ${1:-$ROOT/binaries/guests}: a 32-bit and a 64-bit program that load the
# Visual C++ runtime by name and call into it (#37, #465), for
# checking by hand that each kind of program loads its own runtime once both
# redistributables are installed (the loader's rule is pinned by the unit test
# each_kind_of_program_loads_its_own_visual_cpp_runtime).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
for target in i686:VCRT32.EXE x86_64:VCRT64.EXE; do
  CC="$MINGW/bin/${target%%:*}-w64-mingw32-clang"
  if [[ ! -x "$CC" ]]; then
    echo "missing $CC" >&2
    exit 2
  fi
  "$CC" -O1 -Wall -Wl,--subsystem,console -static-libgcc -o "$OUT/${target##*:}" "$ROOT/scripts/guests/vcrt.c"
  ls -l "$OUT/${target##*:}"
done
