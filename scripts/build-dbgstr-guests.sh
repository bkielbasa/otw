#!/usr/bin/env bash
# Build binaries/guests/DBGSTR.EXE (64-bit) and DBGSTR32.EXE (32-bit) from
# scripts/guests/dbgstr.c: OutputDebugString's DBG_PRINTEXCEPTION_C and
# DBG_PRINTEXCEPTION_WIDE_C as a vectored exception handler sees them
# (#263). With clang, lld-link and llvm-dlltool (import libraries from the
# .def list below; no Windows SDK). Run it on the build machine: tools come
# from nixpkgs.
set -euo pipefail
cd "$(dirname "$0")/.."
# Homebrew's LLVM does on a Mac.
[ -d /opt/homebrew/opt/llvm/bin ] && PATH="/opt/homebrew/opt/llvm/bin:$PATH"
if ! command -v lld-link >/dev/null || ! command -v llvm-dlltool >/dev/null; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# name@bytes of arguments (32-bit stdcall).
def_kernel32="AddVectoredExceptionHandler@8 RemoveVectoredExceptionHandler@4 OutputDebugStringA@4
  OutputDebugStringW@4 SetLastError@4 GetLastError@0 ExitProcess@4
  AddVectoredContinueHandler@8 RemoveVectoredContinueHandler@4 SetUnhandledExceptionFilter@4"

# The import library for machine $1 (i386 or i386:x86-64) into $2.
import_lib() {
  local machine="$1" dir="$2"
  mkdir -p "$dir"
  {
    echo "LIBRARY kernel32.dll"
    echo "EXPORTS"
    for entry in $def_kernel32; do
      if [[ "$machine" == i386 ]]; then echo "$entry"; else echo "${entry%@*}"; fi
    done
  } > "$dir/kernel32.def"
  llvm-dlltool -m "$machine" -k -d "$dir/kernel32.def" -l "$dir/kernel32.lib"
}

import_lib i386 "$work/x86"
import_lib i386:x86-64 "$work/x64"

cflags=(-O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests)

# target machine output
build() {
  local target="$1" machine="$2" output="$3"
  local object="$work/dbgstr-$machine.o"
  clang --target="$target" "${cflags[@]}" -c scripts/guests/dbgstr.c -o "$object"
  # A 64-bit image low in memory, as OTW maps it (it may have no relocations).
  local base=()
  [[ "$machine" == x64 ]] && base=(/base:0x400000)
  lld-link /nologo /entry:start /subsystem:console /nodefaultlib /machine:"$machine" ${base[@]+"${base[@]}"} /out:"$output" \
    "$object" "$work/$machine"/*.lib
}

build x86_64-pc-windows-msvc x64 "$out/DBGSTR.EXE"
build i686-pc-windows-msvc x86 "$out/DBGSTR32.EXE"
ls -l "$out"/DBGSTR*.EXE
