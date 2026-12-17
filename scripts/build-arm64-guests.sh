#!/usr/bin/env bash
# Build all 17 native 64-bit ARM64 Windows (0xAA64 PE32+) guest programs
# for C:\OTW into ${1:-$ROOT/target/os/guests-aarch64}:
#   HELLO.EXE, HELLO64.EXE, SEH64.EXE, THREADS64.EXE, DISPLAY.EXE,
#   ENDSESS.EXE, HANG.EXE, SOUND.EXE, SPAWN.EXE, TRAYTEST.EXE,
#   WINSOCK.EXE, DEPNX.EXE, DEPOLD.EXE, FONTS.EXE, GLTRI.EXE, D3D11TRI.EXE,
#   NULLCB.EXE.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/target/os/guests-aarch64}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

CC="$MINGW/bin/aarch64-w64-mingw32-clang"
if [[ ! -x "$CC" ]]; then
  echo "missing $CC" >&2
  exit 2
fi

mkdir -p "$OUT"

COMMON_FLAGS=(
  -O1
  -fno-builtin
  -fno-stack-protector
  -Wall
  -Wno-ignored-attributes
  -Wno-unused-variable
  -I"$ROOT/scripts/guests"
  -nostdlib
  -Wl,-e,start
)

SUITE="$ROOT/scripts/guests/arm64_suite.c"

build_exe() {
  local name="$1"
  shift
  "$CC" "${COMMON_FLAGS[@]}" "$@" -o "$OUT/$name"
}

# Graphics guests from their shared C sources.
build_exe FONTS.EXE -ffreestanding -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$ROOT/scripts/guests/fonts.c" -lkernel32 -luser32 -lgdi32

build_exe GLTRI.EXE -ffreestanding -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$ROOT/scripts/guests/gltri.c" -lkernel32 -luser32 -lgdi32 -lopengl32

build_exe D3D11TRI.EXE -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$ROOT/scripts/guests/d3d11tri.c" -lkernel32 -luser32 -ld3d11

# The system calling back through a function pointer of 0 under the
# program's handlers (#543, #560): scripts/guests/nullcb.c, as the x86 ones.
build_exe NULLCB.EXE -ffreestanding -fms-extensions -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$ROOT/scripts/guests/nullcb.c" -lkernel32 -luser32 -lntdllcrt

# Console and window guests from scripts/guests/arm64_suite.c.
build_exe HELLO.EXE -DGUEST_HELLO -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32

build_exe HELLO64.EXE -DGUEST_HELLO64 -Wl,--subsystem,console -Wl,--image-base,0x140000000 -Wl,--dynamicbase \
  "$SUITE" -lkernel32 -luser32

build_exe SEH64.EXE -DGUEST_SEH64 -fms-extensions -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -lntdllcrt

build_exe THREADS64.EXE -DGUEST_THREADS64 -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -lsynchronization

build_exe DEPNX.EXE -DGUEST_DEPNX -Wl,--subsystem,console -Wl,--image-base,0x400000 -Wl,--nxcompat \
  "$SUITE" -lkernel32

build_exe DEPOLD.EXE -DGUEST_DEPOLD -Wl,--subsystem,console -Wl,--image-base,0x400000 -Wl,--disable-nxcompat \
  "$SUITE" -lkernel32

build_exe SPAWN.EXE -DGUEST_SPAWN -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32

build_exe WINSOCK.EXE -DGUEST_WINSOCK -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lwsock32 -lkernel32

build_exe SOUND.EXE -DGUEST_SOUND -Wl,--subsystem,console -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -lwinmm

build_exe DISPLAY.EXE -DGUEST_DISPLAY -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -luser32

build_exe ENDSESS.EXE -DGUEST_ENDSESS -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -luser32

build_exe HANG.EXE -DGUEST_HANG -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -luser32

build_exe TRAYTEST.EXE -DGUEST_TRAYTEST -Wl,--subsystem,windows -Wl,--image-base,0x400000 \
  "$SUITE" -lkernel32 -luser32 -lshell32
