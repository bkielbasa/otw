#!/usr/bin/env bash
# Build the GDI test programs in binaries/guests from scripts/guests:
#   GDIBLT.EXE, GDIBLT32.EXE  MaskBlt, PlgBlt, TransparentBlt, FrameRgn and
#                             round and elliptic regions on device
#                             contexts, checked pixel by pixel
#                             (gdiblt.c, #200); AlphaBlend, region data
#                             and window regions (#257-#259); alpha
#                             bytes through GDI (#264, #265);
#                             BI_BITFIELDS masks (#269); GradientFill
#                             (#267); 64- and 32-bit
# with clang, lld-link and llvm-dlltool (import libraries from the .def
# lists below; no Windows SDK), as build-gdiplus-guests.sh builds its
# programs. Run it on the build machine: tools come from nixpkgs.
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

# name@bytes of arguments (32-bit stdcall), per DLL.
def_kernel32="GetModuleHandleA@4 ExitProcess@4 GetLastError@0 SetLastError@4"
def_user32="RegisterClassA@4 CreateWindowExA@48 DefWindowProcA@16 GetDC@4 ReleaseDC@8 SetWindowRgn@12
  GetWindowRgn@8 GetWindowRgnBox@8 WindowFromPoint@8 DestroyWindow@4"
def_gdi32="CreateCompatibleDC@4 DeleteDC@4 CreateBitmap@20 CreateDIBSection@24 SelectObject@8 DeleteObject@4
  SetPixel@16 GetPixel@12 PatBlt@24 CreateSolidBrush@4 MaskBlt@48 PlgBlt@40 GdiTransparentBlt@44 CreateRectRgn@16
  CreateRoundRectRgn@24 CreateEllipticRgn@16 CreateEllipticRgnIndirect@4 GetRgnBox@8 PtInRegion@12 FrameRgn@20
  GdiAlphaBlend@44 GetRegionData@12 ExtCreateRegion@12 CombineRgn@16 BitBlt@36 StretchBlt@44 GetBitmapBits@12
  SetBitmapBits@12 GetObjectA@12 TextOutA@20 SetBkMode@8 SetTextColor@8 GetDIBits@28 SetDIBits@28 StretchDIBits@52
  GdiGradientFill@24 SetViewportOrgEx@16"
def_msimg32="TransparentBlt@44 AlphaBlend@44 GradientFill@24"

# Import libraries for machine $1 (i386 or i386:x86-64) into $2.
import_libs() {
  local machine="$1" dir="$2"
  mkdir -p "$dir"
  for dll in kernel32 user32 gdi32 msimg32; do
    local var="def_$dll"
    {
      echo "LIBRARY $dll.dll"
      echo "EXPORTS"
      for entry in ${!var}; do
        if [[ "$machine" == i386 ]]; then echo "$entry"; else echo "${entry%@*}"; fi
      done
    } > "$dir/$dll.def"
    llvm-dlltool -m "$machine" -k -d "$dir/$dll.def" -l "$dir/$dll.lib"
  done
}

import_libs i386 "$work/x86"
import_libs i386:x86-64 "$work/x64"

cflags=(-O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests)

# target machine output source
build() {
  local target="$1" machine="$2" output="$3" source="$4"
  local object="$work/$(basename "$source" .c)-$machine.o"
  clang --target="$target" "${cflags[@]}" -c "$source" -o "$object"
  # A 64-bit image low in memory, as OTW maps it (it may have no relocations).
  local base=()
  [[ "$machine" == x64 ]] && base=(/base:0x400000)
  lld-link /nologo /entry:start /subsystem:windows /nodefaultlib /machine:"$machine" ${base[@]+"${base[@]}"} /out:"$output" \
    "$object" "$work/$machine"/*.lib
}

build x86_64-pc-windows-msvc x64 "$out/GDIBLT.EXE" scripts/guests/gdiblt.c
build i686-pc-windows-msvc x86 "$out/GDIBLT32.EXE" scripts/guests/gdiblt.c
ls -l "$out"/GDIBLT*.EXE
