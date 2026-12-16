#!/usr/bin/env bash
# Build binaries/guests/LEFTCB.EXE (64-bit) and LEFTCB32.EXE (32-bit) from
# scripts/guests/leftcb.c: a thread that leaves a callback by a jump (out
# of a vectored exception handler, out of its window procedure), then
# waits for the thread under it (#459). With clang, lld-link and
# llvm-dlltool (import libraries from the lists below; no Windows SDK).
# Run it on the build machine: tools come from nixpkgs (or Homebrew's LLVM
# on a Mac).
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
def_kernel32="CreateThread@24 CreateEventA@16 SetEvent@4 WaitForSingleObject@8 GetExitCodeThread@8
  CloseHandle@4 AddVectoredExceptionHandler@8 RemoveVectoredExceptionHandler@4 RaiseException@16
  ExitProcess@4"
def_user32="RegisterClassA@4 CreateWindowExA@48 SendMessageA@16 DefWindowProcA@16 DestroyWindow@4"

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

cflags=(-O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests)

# target machine output
build() {
  local target="$1" machine="$2" output="$3"
  local object="$work/leftcb-$machine.o"
  clang --target="$target" "${cflags[@]}" -c scripts/guests/leftcb.c -o "$object"
  # A 64-bit image low in memory, as OTW maps it (it may have no relocations).
  local base=()
  [[ "$machine" == x64 ]] && base=(/base:0x400000)
  lld-link /nologo /entry:start /subsystem:windows /nodefaultlib /machine:"$machine" ${base[@]+"${base[@]}"} /out:"$output" \
    "$object" "$work/$machine"/*.lib
}

build x86_64-pc-windows-msvc x64 "$out/LEFTCB.EXE"
build i686-pc-windows-msvc x86 "$out/LEFTCB32.EXE"
ls -l "$out"/LEFTCB*.EXE
