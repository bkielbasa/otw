#!/usr/bin/env bash
# Build the GDI+ test programs in binaries/guests from scripts/guests:
#   GDIP.EXE, GDIP32.EXE  the flat GDI+ API as System.Drawing (WinForms)
#                         calls it: images, text, paths, regions,
#                         transforms, pens and brushes, checked pixel by
#                         pixel, then a scene in a window (gdip.c),
#                         64- and 32-bit
# with clang, lld-link and llvm-dlltool (import libraries from the .def
# lists below; no Windows SDK), as build-graphics-guests.sh builds its
# programs. The test pictures (gdip_images.py; the JPEG through
# ImageMagick) become a header of byte arrays. Run it on the build
# machine: tools come from nixpkgs. OTW's unit tests of the same checks
# (crates/otw-win32-gdiplus/src/win32/gdiplus/tests/guest.rs) read the
# pictures from testdata/gdip beside them: when gdip_images.py changes,
# copy its output (and quad.jpg, exif.jpg) there.
set -euo pipefail
cd "$(dirname "$0")/.."
# Homebrew's LLVM and macOS's sips do on a Mac.
[ -d /opt/homebrew/opt/llvm/bin ] && PATH="/opt/homebrew/opt/llvm/bin:$PATH"
if ! command -v lld-link >/dev/null || ! command -v llvm-dlltool >/dev/null \
  || { ! command -v magick >/dev/null && ! command -v sips >/dev/null; }; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm imagemagick python3 --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# name@bytes of arguments (32-bit stdcall), per DLL.
def_kernel32="GetModuleHandleA@4 ExitProcess@4 CreateFileW@28 WriteFile@20 ReadFile@20 CloseHandle@4 DeleteFileW@4
  GetTempPathW@8 GetProcessHeap@0 HeapAlloc@12 HeapReAlloc@16 HeapFree@12"
def_user32="RegisterClassA@4 CreateWindowExA@48 GetMessageA@16 TranslateMessage@4 DispatchMessageA@4 DefWindowProcA@16
  PostQuitMessage@4 GetDC@4 ReleaseDC@8 ValidateRect@8"
def_gdi32="AddFontResourceExW@12 RemoveFontResourceExW@12"
def_gdiplus="GdiplusStartup@12 GdiplusShutdown@4 GdipCreateBitmapFromScan0@24 GdipCreateBitmapFromFile@8
  GdipLoadImageFromFile@8 GdipCreateBitmapFromStream@8 GdipLoadImageFromStream@8 GdipDisposeImage@4
  GdipGetImageWidth@8 GdipGetImageHeight@8 GdipGetImagePixelFormat@8 GdipGetImageRawFormat@8 GdipBitmapGetPixel@16
  GdipBitmapSetPixel@16 GdipBitmapLockBits@20 GdipBitmapUnlockBits@8 GdipGetImageGraphicsContext@8
  GdipGetImageEncodersSize@8 GdipGetImageEncoders@12 GdipSaveImageToFile@16 GdipSaveImageToStream@16
  GdipDrawImageRectI@24 GdipDrawImageI@16 GdipDrawImageRectRectI@56 GdipCreateImageAttributes@4
  GdipSetImageAttributesColorKeys@20 GdipDisposeImageAttributes@4 GdipCreateFromHDC@8 GdipDeleteGraphics@4
  GdipGraphicsClear@8 GdipSetSmoothingMode@8 GdipSetInterpolationMode@8 GdipSetPixelOffsetMode@8
  GdipSetTextRenderingHint@8 GdipSetPageUnit@8 GdipSetPageScale@8 GdipTranslateWorldTransform@16
  GdipRotateWorldTransform@12 GdipScaleWorldTransform@16 GdipResetWorldTransform@4 GdipTransformPoints@20
  GdipSaveGraphics@8 GdipRestoreGraphics@8 GdipSetClipRectI@24 GdipSetClipRegion@12 GdipSetClipPath@12
  GdipResetClip@4 GdipGetClipBoundsI@8 GdipFillRectangleI@24 GdipFillRectangle@24 GdipFillEllipseI@24
  GdipFillPieI@32 GdipFillPolygonI@20 GdipFillPath@12 GdipFillRegion@12 GdipDrawLineI@24 GdipDrawLinesI@16
  GdipDrawRectangleI@24 GdipDrawEllipseI@24 GdipDrawArcI@32 GdipDrawBezierI@40 GdipDrawPath@12
  GdipCreateSolidFill@8 GdipCreateLineBrushFromRectI@24 GdipCreateLineBrushI@24 GdipCreateHatchBrush@16
  GdipCreateTexture@12 GdipDeleteBrush@4 GdipCreatePen1@16 GdipSetPenDashStyle@8 GdipSetPenLineJoin@8
  GdipSetPenLineCap197819@16 GdipDeletePen@4 GdipCreatePath@8 GdipDeletePath@4 GdipAddPathLineI@20
  GdipAddPathBezierI@36 GdipAddPathArcI@28 GdipAddPathEllipseI@20 GdipAddPathRectangleI@20 GdipClosePathFigure@4
  GdipGetPointCount@8 GdipWidenPath@16 GdipIsVisiblePathPointI@20 GdipGetPathWorldBoundsI@16
  GdipCreateRegionRectI@8 GdipCreateRegionPath@8 GdipCombineRegionRectI@12 GdipCombineRegionPath@12
  GdipIsVisibleRegionPointI@20 GdipGetRegionBoundsI@12 GdipDeleteRegion@4 GdipCreateMatrix2@28 GdipDeleteMatrix@4
  GdipCreateFontFamilyFromName@12 GdipDeleteFontFamily@4 GdipCreateFont@20 GdipDeleteFont@4 GdipGetFontHeight@12
  GdipCreateStringFormat@12 GdipStringFormatGetGenericTypographic@4 GdipSetStringFormatAlign@8
  GdipSetStringFormatLineAlign@8 GdipSetStringFormatMeasurableCharacterRanges@12 GdipDeleteStringFormat@4
  GdipDrawString@28 GdipMeasureString@36 GdipMeasureCharacterRanges@32 GdipCreateRegion@4 GdipGetRegionBounds@12
  GdipImageGetFrameDimensionsList@12 GdipImageGetFrameCount@12 GdipImageSelectActiveFrame@12 GdipGetPropertyCount@8
  GdipGetPropertyItemSize@12 GdipGetPropertyItem@16 GdipSetPropertyItem@8 GdipGetEncoderParameterListSize@12
  GdipGetEncoderParameterList@16 GdipSaveAdd@8 GdipSaveAddImage@12 GdipGetImageType@8 GdipCreateMetafileFromFile@8
  GdipCreateMetafileFromStream@8 GdipGetMetafileHeaderFromMetafile@8 GdipRecordMetafileFileName@28"
# Pens' compound bands, alignment, transforms and custom caps; path
# gradients from paths (#170).
def_gdiplus+=" GdipSetPenCompoundArray@12 GdipSetPenMode@8 GdipSetPenStartCap@8 GdipSetPenEndCap@8
  GdipScalePenTransform@16 GdipSetPenCustomStartCap@8 GdipSetPenCustomEndCap@8 GdipCreateAdjustableArrowCap@16
  GdipSetAdjustableArrowCapMiddleInset@8 GdipCreateCustomLineCap@20 GdipSetCustomLineCapWidthScale@8
  GdipGetCustomLineCapBaseInset@8 GdipDeleteCustomLineCap@4 GdipCreatePathGradientFromPath@8
  GdipGetPathGradientCenterPoint@8 GdipSetPathGradientSurroundColorsWithCount@12"
# Private font collections (#188).
def_gdiplus+=" GdipNewPrivateFontCollection@4 GdipDeletePrivateFontCollection@4 GdipPrivateAddFontFile@8"

# Import libraries for machine $1 (i386 or i386:x86-64) into $2.
import_libs() {
  local machine="$1" dir="$2"
  mkdir -p "$dir"
  for dll in kernel32 user32 gdi32 gdiplus; do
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

# The pictures: PNG, BMP, JPEG (4:4:4, so the quadrants stay apart; with
# an EXIF block too), GIF, TIFF and EMF (GDI and EMF+ records, shapes,
# text and bitmaps; the rest of GDI's records), and a font of one glyph
# with the metafiles that name it.
python3 scripts/guests/gdip_images.py "$work"
if command -v magick >/dev/null; then
  magick "$work/quad.ppm" -sampling-factor 1x1 -quality 95 "$work/quad.jpg"
else
  sips -s format jpeg -s formatOptions 95 "$work/quad-rgb.png" --out "$work/quad.jpg" >/dev/null
fi
python3 scripts/guests/gdip_images.py "$work" exif
for pair in png:quad.png bmp:quad.bmp jpeg:quad.jpg exif:exif.jpg gif:quad.gif tif:quad.tif emf:quad.emf \
  emfplus:quadplus.emf textplus:textplus.emf gditext:gditext.emf gdimore:gdimore.emf textbox:textbox.emf \
  gdibox:gdibox.emf boxfont:boxfont.ttf; do
  {
    echo "static const unsigned char ${pair%%:*}_data[] = {"
    od -An -v -tx1 "$work/${pair#*:}" | sed 's/ \([0-9a-f][0-9a-f]\)/0x\1,/g'
    echo "};"
  } >> "$work/gdip_images.h"
done

cflags=(-O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests -I"$work")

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

build x86_64-pc-windows-msvc x64 "$out/GDIP.EXE" scripts/guests/gdip.c
build i686-pc-windows-msvc x86 "$out/GDIP32.EXE" scripts/guests/gdip.c
ls -l "$out"/GDIP*.EXE
