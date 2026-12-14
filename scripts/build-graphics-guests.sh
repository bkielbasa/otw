#!/usr/bin/env bash
# Build the graphics test programs in binaries/guests from scripts/guests:
#   GLTRI.EXE, GLTRI32.EXE  OpenGL 1.1 (gltri.c), 64- and 32-bit
#   GLSL2.EXE, GLSL232.EXE  OpenGL 2.1 with GLSL shaders and buffers
#                           (glsl2.c), 64- and 32-bit
#   GL33.EXE, GL3332.EXE    OpenGL 3.3 core profile: vertex arrays,
#                           framebuffer objects, instancing, multiple
#                           render targets, cube/3D/array/float/integer
#                           textures, mip levels, samplers, queries, a
#                           shared context (gl33.c)
#   GLFIX.EXE, GLFIX32.EXE  the fixed function's stencil, fog, texgen,
#                           accumulation buffer, multitexturing,
#                           stipples, logic op, glCopyPixels (glfix.c)
#   GLPICK.EXE, GLPICK32.EXE  selection with gluPickMatrix and the name
#                           stack, feedback, glPixelMap's colour, index
#                           and stencil maps, user clip planes, edge
#                           flags, glGetPointerv, the 1.1 state getters
#                           (glpick.c)
#   FONTS.EXE               text in the fonts programs ask for by name
#                           (fonts.c), as TrueType glyphs, 64-bit
#   AUDIO.EXE               records the line in (waveIn) and plays it back
#                           through DirectSound (audio.c), 64-bit
#   D3D11TRI.EXE            Direct3D 11 (d3d11tri.c, with mingw-w64's
#                           d3d11.h; its shaders are
#                           crates/otw-shader/src/dxbc/testdata/tri_*.hlsl)
#   D3D11GS.EXE             Direct3D 11's geometry stage, block-compressed
#                           mipmapped textures (d3d11gs.c; shaders
#                           vs_point, gs_quad, ps_mip.hlsl)
#   D3D11TRI32.EXE,         both Direct3D programs, 32-bit
#   D3D11GS32.EXE
#   D3D11CS.EXE             Direct3D 11's compute stage: Dispatch, UAVs,
#                           group-shared memory, atomics (d3d11cs.c;
#                           shader cs_image.hlsl)
#   D3D11SO.EXE             stream output from two geometry streams, and
#                           DrawAuto (d3d11so.c; vs_colour, gs_streams,
#                           vs_clip, ps_colour.hlsl)
#   D3D11TS.EXE             hull and domain shaders, the tessellator
#                           (d3d11ts.c; vs_colour, hs_quad, ds_quad,
#                           ps_colour.hlsl; hs_odd, hs_even.hlsl for
#                           fractional partitioning)
#   D3D11TEX.EXE            BC6H textures, anisotropic filtering
#                           (d3d11tex.c; vs_point, gs_quad, ps_hdr.hlsl)
#   D3D11SM5.EXE            gathers, doubles and interfaces (d3d11sm5.c;
#                           cs_gather.hlsl, the others assembled there)
#   D3D11CS32.EXE, ...      those five, 32-bit too (D3D11SO32.EXE,
#                           D3D11TS32.EXE, D3D11TEX32.EXE, D3D11SM532.EXE)
#   ANGLE.EXE               OpenGL ES 2 through ANGLE (Firefox's libEGL.dll
#                           and libGLESv2.dll, next to it), which compiles
#                           its HLSL with D3DCompile (angle.c)
# with clang, lld-link and llvm-dlltool (import libraries from the .def
# lists below; no Windows SDK) and vkd3d-compiler for the HLSL. Run it on
# the build machine: tools come from nixpkgs. ONLY=NAME.EXE builds that
# program alone.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v lld-link >/dev/null || ! command -v vkd3d-compiler >/dev/null || ! command -v llvm-dlltool >/dev/null; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm vkd3d --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# name@bytes of arguments (32-bit stdcall), per DLL.
def_kernel32="GetModuleHandleA@4 ExitProcess@4 LoadLibraryA@4 GetProcAddress@8 Sleep@4 SetLastError@4"
def_user32="RegisterClassA@4 CreateWindowExA@48 GetMessageA@16 TranslateMessage@4 DispatchMessageA@4 DefWindowProcA@16
  PostQuitMessage@4 GetDC@4 GetClientRect@8 ValidateRect@8 FillRect@12 GetDesktopWindow@0 DestroyWindow@4 ReleaseDC@8"
def_gdi32="ChoosePixelFormat@8 SetPixelFormat@12 SwapBuffers@4 CreateFontW@56 SelectObject@8 DeleteObject@4
  GetGlyphIndicesW@20 ExtTextOutW@32 SetBkMode@8 SetTextColor@8 CreateSolidBrush@4"
def_opengl32="wglCreateContext@4 wglMakeCurrent@8 glViewport@16 glClearColor@16 glClear@4 glEnable@4 glMatrixMode@4
  glLoadIdentity@0 glOrtho@48 glBegin@4 glEnd@0 glColor3f@12 glColor3ub@12 glVertex2f@8 glVertex3d@24
  glEnableClientState@4 glVertexPointer@16 glDrawArrays@12 glPushMatrix@0 glPopMatrix@0 glTranslatef@12
  glRotatef@16 glRectf@16 glGenLists@4 glNewList@8 glEndList@0 glCallList@4 glReadPixels@28 glGetString@4
  glGetError@0 wglDeleteContext@4 wglGetProcAddress@4 glDisable@4 glTexCoord2f@8 glGetIntegerv@8
  glGenTextures@8 glBindTexture@8 glTexParameteri@12 glTexImage2D@36 glDrawElements@16
  glFogf@8 glFogi@8 glFogfv@8 glClearStencil@4 glStencilFunc@12 glStencilOp@12 glTexGeni@12 glTexGenfv@12
  glTexEnvi@12 glAccum@8 glLineStipple@8 glPolygonStipple@4 glLogicOp@4 glPixelZoom@8 glPixelTransferf@8
  glCopyPixels@20 glRasterPos2i@8 glScissor@16 glVertex3f@12
  glRenderMode@4 glSelectBuffer@8 glFeedbackBuffer@12 glInitNames@0 glPushName@4 glLoadName@4 glPassThrough@4
  glPixelMapfv@12 glPixelTransferi@8 glDrawPixels@20 glGetTexLevelParameteriv@16
  glClipPlane@8 glGetClipPlane@8 glEdgeFlag@4 glEdgeFlagPointer@8 glGetPointerv@8 glPolygonMode@8
  glDisableClientState@4 glColorMask@16 glPolygonOffset@8 glLightModeli@8 glLightModelfv@8 glMaterialfv@12
  glDepthFunc@4 glIsEnabled@4 glGetMaterialfv@12 glGetMaterialiv@12 glGetFloatv@8 glShadeModel@4
  glLightfv@12 glGetLightfv@12 glGetLightiv@12 glGetTexEnviv@12 glGetTexGenfv@12 glGetTexParameteriv@12
  glMap1f@24 glGetMapiv@12 glGetMapfv@12 glGetPolygonStipple@4 glMap2f@40 glMapGrid2f@24 glEvalMesh2@20
  glEvalCoord1f@4"
def_glu32="gluPickMatrix@36"
def_d3d11="D3D11CreateDeviceAndSwapChain@48"
def_winmm="waveInOpen@24 waveInPrepareHeader@12 waveInUnprepareHeader@12 waveInAddBuffer@12 waveInStart@4 waveInClose@4"
def_dsound="DirectSoundCreate8@12"

# Import libraries for machine $1 (i386 or i386:x86-64) into $2.
import_libs() {
  local machine="$1" dir="$2"
  mkdir -p "$dir"
  for dll in kernel32 user32 gdi32 opengl32 glu32 d3d11 winmm dsound; do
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

# exe target machine libdir output sources...
build() {
  local target="$1" machine="$2" libs="$3" output="$4"
  shift 4
  if [[ -n "${ONLY:-}" && "$(basename "$output")" != "$ONLY" ]]; then return; fi
  local objects=()
  for source in "$@"; do
    local object="$work/$(basename "$source" .c)-$machine.o"
    clang --target="$target" "${cflags[@]}" -c "$source" -o "$object"
    objects+=("$object")
  done
  # A 64-bit image low in memory, as OTW maps it (it may have no relocations).
  local base=()
  [[ "$machine" == x64 ]] && base=(/base:0x400000)
  lld-link /nologo /entry:start /subsystem:windows /nodefaultlib /machine:"$machine" "${base[@]}" /out:"$output" \
    "${objects[@]}" "$libs"/*.lib
}

build x86_64-pc-windows-msvc x64 "$work/x64" "$out/GLTRI.EXE" scripts/guests/gltri.c
build i686-pc-windows-msvc x86 "$work/x86" "$out/GLTRI32.EXE" scripts/guests/gltri.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/FONTS.EXE" scripts/guests/fonts.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/AUDIO.EXE" scripts/guests/audio.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/GLSL2.EXE" scripts/guests/glsl2.c
build i686-pc-windows-msvc x86 "$work/x86" "$out/GLSL232.EXE" scripts/guests/glsl2.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/GL33.EXE" scripts/guests/gl33.c
build i686-pc-windows-msvc x86 "$work/x86" "$out/GL3332.EXE" scripts/guests/gl33.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/ANGLE.EXE" scripts/guests/angle.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/GLFIX.EXE" scripts/guests/glfix.c
build i686-pc-windows-msvc x86 "$work/x86" "$out/GLFIX32.EXE" scripts/guests/glfix.c
build x86_64-pc-windows-msvc x64 "$work/x64" "$out/GLPICK.EXE" scripts/guests/glpick.c
build i686-pc-windows-msvc x86 "$work/x86" "$out/GLPICK32.EXE" scripts/guests/glpick.c

# The shaders as DXBC (shader model 4.0), into a header of byte arrays.
header="$work/d3d11tri_shaders.h"
: > "$header"
for stage in vs ps; do
  vkd3d-compiler -x hlsl -b dxbc-tpf -p "${stage}_4_0" -e main -o "$work/$stage.dxbc" "crates/otw-shader/src/dxbc/testdata/tri_$stage.hlsl"
  {
    echo "static const unsigned char ${stage}_dxbc[] = {"
    od -An -v -tx1 "$work/$stage.dxbc" | sed 's/ \([0-9a-f][0-9a-f]\)/0x\1,/g'
    echo "};"
  } >> "$header"
done
# d3d11.h and windows.h of mingw-w64 (the mingw target: its headers).
mingw="$(nix-build '<nixpkgs>' -A pkgsCross.mingwW64.windows.mingw_w64_headers --no-out-link)/include"
cflags=(-O1 -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Wno-unused-variable -I"$work" -isystem "$mingw")
build x86_64-w64-windows-gnu x64 "$work/x64" "$out/D3D11TRI.EXE" scripts/guests/d3d11tri.c

# Direct3D 11's geometry stage and block-compressed textures, and both
# Direct3D programs as 32-bit ones too (#66).
gs_header="$work/d3d11gs_shaders.h"
: > "$gs_header"
for pair in vs:vs_point gs:gs_quad ps:ps_mip; do
  stage="${pair%%:*}"
  source="${pair#*:}"
  vkd3d-compiler -x hlsl -b dxbc-tpf -p "${stage}_4_0" -e main -o "$work/$source.dxbc" "crates/otw-shader/src/dxbc/testdata/$source.hlsl"
  {
    echo "static const unsigned char ${stage}_dxbc[] = {"
    od -An -v -tx1 "$work/$source.dxbc" | sed 's/ \([0-9a-f][0-9a-f]\)/0x\1,/g'
    echo "};"
  } >> "$gs_header"
done
build x86_64-w64-windows-gnu x64 "$work/x64" "$out/D3D11GS.EXE" scripts/guests/d3d11gs.c
build i686-w64-windows-gnu x86 "$work/x86" "$out/D3D11GS32.EXE" scripts/guests/d3d11gs.c
build i686-w64-windows-gnu x86 "$work/x86" "$out/D3D11TRI32.EXE" scripts/guests/d3d11tri.c

# #149's programs (their shared code in d3d11common.h): a header of
# shaders each (name:source:profile makes the array NAME_dxbc), 64- and
# 32-bit.
shaders() {
  local header="$work/$1_shaders.h"
  shift
  : > "$header"
  for triple in "$@"; do
    IFS=: read -r name source profile <<< "$triple"
    vkd3d-compiler -x hlsl -b dxbc-tpf -p "$profile" -e main -o "$work/$name.dxbc" "crates/otw-shader/src/dxbc/testdata/$source.hlsl"
    {
      echo "static const unsigned char ${name}_dxbc[] = {"
      od -An -v -tx1 "$work/$name.dxbc" | sed 's/ \([0-9a-f][0-9a-f]\)/0x\1,/g'
      echo "};"
    } >> "$header"
  done
}
shaders d3d11cs cs:cs_image:cs_5_0
shaders d3d11so vs:vs_colour:vs_4_0 gs:gs_streams:gs_5_0 vs_clip:vs_clip:vs_4_0 ps:ps_colour:ps_4_0
shaders d3d11ts vs:vs_colour:vs_4_0 hs:hs_quad:hs_5_0 ds:ds_quad:ds_5_0 ps:ps_colour:ps_4_0 hs_odd:hs_odd:hs_5_0 hs_even:hs_even:hs_5_0
shaders d3d11tex vs:vs_point:vs_4_0 gs:gs_quad:gs_4_0 ps:ps_hdr:ps_4_0
shaders d3d11sm5 cs_gather:cs_gather:cs_5_0
for program in cs so ts tex sm5; do
  upper="$(echo "$program" | tr a-z A-Z)"
  build x86_64-w64-windows-gnu x64 "$work/x64" "$out/D3D11$upper.EXE" "scripts/guests/d3d11$program.c"
  build i686-w64-windows-gnu x86 "$work/x86" "$out/D3D11${upper}32.EXE" "scripts/guests/d3d11$program.c"
done
ls -l "$out"/GLTRI*.EXE "$out"/GLSL2*.EXE "$out"/GL33*.EXE "$out"/GLFIX*.EXE "$out"/GLPICK*.EXE "$out"/FONTS.EXE "$out"/AUDIO.EXE "$out"/D3D11*.EXE 2>/dev/null
