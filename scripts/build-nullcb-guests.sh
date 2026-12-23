#!/usr/bin/env bash
# Build binaries/guests/NULLCB.EXE (64-bit) and NULLCB32.EXE (32-bit) from
# scripts/guests/nullcb.c: the system calling back through a function
# pointer of 0, an access violation the program's handlers see (#543,
# #541). With clang, lld-link and llvm-dlltool (import libraries from the
# lists below; no Windows SDK). Run it on the build machine: tools come
# from nixpkgs (or Homebrew's LLVM on a Mac).
set -euo pipefail
cd "$(dirname "$0")/.."
[ -d /opt/homebrew/opt/llvm/bin ] && PATH="/opt/homebrew/opt/llvm/bin:$PATH"
if ! command -v lld-link >/dev/null || ! command -v llvm-dlltool >/dev/null; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# name@bytes of arguments (32-bit stdcall).
def_kernel32="AddVectoredExceptionHandler@8 RemoveVectoredExceptionHandler@4 RaiseException@16
  GetCurrentThreadId@0 GetCommandLineA@0 GetStdHandle@4 WriteFile@20 GetModuleHandleA@4 ExitProcess@4"
def_user32="RegisterClassA@4 CreateWindowExA@48 DefWindowProcA@16 DestroyWindow@4 EnumThreadWindows@12"
# The C runtime's SEH frame handlers, for __try/__except and __finally.
def_msvcrt_x86="_except_handler3"
def_msvcrt_x64="__C_specific_handler"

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

for dll in kernel32 user32; do
  var="def_$dll"
  import_lib i386 "$work/x86" "$dll" "${!var}"
  import_lib i386:x86-64 "$work/x64" "$dll" "${!var}"
done
import_lib i386 "$work/x86" msvcrt "$def_msvcrt_x86"
import_lib i386:x86-64 "$work/x64" msvcrt "$def_msvcrt_x64"

# Unwind tables for every function: the exception walks from the fault out
# to the __try.
cflags=(-O1 -funwind-tables -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests)

# target machine output
build() {
  local target="$1" machine="$2" output="$3"
  local object="$work/nullcb-$machine.o"
  clang --target="$target" "${cflags[@]}" -c scripts/guests/nullcb.c -o "$object"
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

build x86_64-pc-windows-msvc x64 "$out/NULLCB.EXE"
build i686-pc-windows-msvc x86 "$out/NULLCB32.EXE"
ls -l "$out"/NULLCB*.EXE
