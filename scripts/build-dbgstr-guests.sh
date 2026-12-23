#!/usr/bin/env bash
# Build binaries/guests/DBGSTR.EXE (64-bit) and DBGSTR32.EXE (32-bit) from
# scripts/guests/dbgstr.c: OutputDebugString's DBG_PRINTEXCEPTION_C and
# DBG_PRINTEXCEPTION_WIDE_C as a vectored exception handler sees them
# (#263), faults round the vectored handlers and the top-level filter
# (#284), NTDLL's Rtl names of them (#311) and UnhandledExceptionFilter
# under an __except (#310), signal() handlers through _XcptFilter (#332). With clang, lld-link and llvm-dlltool (import libraries from the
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
  AddVectoredContinueHandler@8 RemoveVectoredContinueHandler@4 SetUnhandledExceptionFilter@4
  UnhandledExceptionFilter@4 SetErrorMode@4 GetErrorMode@0"
# NTDLL's names of the vectored handler functions (#311).
def_ntdll="RtlAddVectoredExceptionHandler@8 RtlRemoveVectoredExceptionHandler@4
  RtlAddVectoredContinueHandler@8 RtlRemoveVectoredContinueHandler@4"
# The C runtime's SEH frame handlers, for __try/__except (#310); signal(),
# raise() and _XcptFilter (#332).
def_msvcrt_x86="_except_handler3 signal raise __pxcptinfoptrs _XcptFilter"
def_msvcrt_x64="__C_specific_handler signal raise __pxcptinfoptrs _XcptFilter"

# The import library of DLL $3 (functions $4) for machine $1 (i386 or
# i386:x86-64) into $2.
import_lib() {
  local machine="$1" dir="$2" dll="$3" entries="$4"
  mkdir -p "$dir"
  {
    echo "LIBRARY $dll.dll"
    echo "EXPORTS"
    for entry in $entries; do
      if [[ "$machine" == i386 ]]; then echo "$entry"; else echo "${entry%@*}"; fi
    done
  } > "$dir/$dll.def"
  llvm-dlltool -m "$machine" -k -d "$dir/$dll.def" -l "$dir/$dll.lib"
}

import_lib i386 "$work/x86" kernel32 "$def_kernel32"
import_lib i386:x86-64 "$work/x64" kernel32 "$def_kernel32"
import_lib i386 "$work/x86" ntdll "$def_ntdll"
import_lib i386:x86-64 "$work/x64" ntdll "$def_ntdll"
import_lib i386 "$work/x86" msvcrt "$def_msvcrt_x86"
import_lib i386:x86-64 "$work/x64" msvcrt "$def_msvcrt_x64"

# Unwind tables for every function: an exception walks from the faulting
# one out to the __try (#310).
cflags=(-O1 -funwind-tables -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests)

# target machine output
build() {
  local target="$1" machine="$2" output="$3"
  local object="$work/dbgstr-$machine.o"
  clang --target="$target" "${cflags[@]}" -c scripts/guests/dbgstr.c -o "$object"
  # A 64-bit image low in memory, as OTW maps it (it may have no relocations).
  local base=()
  [[ "$machine" == x64 ]] && base=(/base:0x400000)
  # 32-bit: no SafeSEH. lld-link's default /SAFESEH, with no load
  # configuration (_load_config_used, the C runtime's) to hold the table,
  # marks the image IMAGE_DLLCHARACTERISTICS_NO_SEH, and Windows then calls
  # none of its frame handlers: the __try frames would not catch (#1593).
  [[ "$machine" == x86 ]] && base=(/safeseh:no)
  lld-link /nologo /entry:start /subsystem:console /nodefaultlib /machine:"$machine" ${base[@]+"${base[@]}"} /out:"$output" \
    "$object" "$work/$machine"/*.lib
}

build x86_64-pc-windows-msvc x64 "$out/DBGSTR.EXE"
build i686-pc-windows-msvc x86 "$out/DBGSTR32.EXE"
ls -l "$out"/DBGSTR*.EXE
