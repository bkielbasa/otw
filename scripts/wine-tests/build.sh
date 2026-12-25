#!/usr/bin/env bash
# Build Wine's conformance test executables (PE, x86_64 and i386) from
# Wine's own sources, outside every OTW checkout (#2229). See
# docs/wine-tests.md: Wine's sources and the built tests never enter the
# OTW repository, an OTW image, CI or OTW's tests.
#
# usage: scripts/wine-tests/build.sh [DIR]     (default DIR: ~/wine-tests)
#   DIR/src         plain clone of gitlab.winehq.org/wine/wine at $WINE_TAG
#   DIR/COMMIT      the tag and the commit built
#   DIR/build       Wine's build tree (removed with --clean-build)
#   DIR/out/x64, DIR/out/x86   the *_test.exe files
#   DIR/logs        configure and make logs
# Env: WINE_TAG (default wine-11.0), JOBS (default 8, at most 8).
# Needs nix-shell (NixOS): flex, bison and the MinGW-w64 cross compilers
# come from a temporary `nix-shell -p`, nothing is installed.
set -euo pipefail
if [ "${1:-}" = --clean-build ]; then
  rm -rf "${2:-$HOME/wine-tests}/build"
  exit 0
fi
W=${1:-$HOME/wine-tests}
TAG=${WINE_TAG:-wine-11.0}
JOBS=${JOBS:-8}
[ "$JOBS" -le 8 ] || JOBS=8
mkdir -p "$W/logs" "$W/out/x64" "$W/out/x86"
if [ -z "${OTW_WINE_INNER:-}" ]; then
  exec env OTW_WINE_INNER=1 nix-shell \
    -p flex bison gnumake perl pkg-config gettext \
       pkgsCross.mingwW64.buildPackages.gcc pkgsCross.mingw32.buildPackages.gcc \
    --run "$(printf '%q ' bash "$0" "$W")"
fi
if [ ! -d "$W/src/.git" ]; then
  git clone --depth 1 --branch "$TAG" https://gitlab.winehq.org/wine/wine.git "$W/src"
fi
printf '%s %s\n' "$TAG" "$(git -C "$W/src" rev-parse HEAD)" > "$W/COMMIT"
mkdir -p "$W/build"
cd "$W/build"
if [ ! -f Makefile ]; then
  "$W/src/configure" --enable-archs=i386,x86_64 --disable-win16 \
    --without-x --without-freetype --without-wayland --without-vulkan \
    --without-gstreamer --without-pulse --without-alsa --without-oss \
    --without-cups --without-dbus --without-sane --without-krb5 \
    --without-gphoto --without-netapi --without-opencl --without-pcap \
    --without-sdl --without-udev --without-usb --without-v4l2 \
    --without-capi --without-unwind --without-gnutls \
    > "$W/logs/configure.log" 2>&1 || { tail -40 "$W/logs/configure.log"; exit 1; }
fi
grep -E "^(configure: (WARNING|error))" "$W/logs/configure.log" | head -40 || true
# Every test executable the Makefile knows, both architectures.
grep -oE '^dlls/[^ :]+/tests/(x86_64|i386)-windows/[^ :/]+_test\.exe' Makefile | sort -u > "$W/logs/targets"
if [ ! -s "$W/logs/targets" ]; then
  echo "no test targets found; lines naming _test:" >&2
  grep -m20 -n "_test" Makefile >&2 || true
  exit 1
fi
echo "$(wc -l < "$W/logs/targets") test targets"
# -k: one test that does not build keeps none of the others from building.
xargs -a "$W/logs/targets" make -k -j"$JOBS" > "$W/logs/make.log" 2>&1 || true
grep -E "^make: \*\*\*|error:" "$W/logs/make.log" | head -40 || true
n64=0; n86=0
while read -r t; do
  [ -f "$t" ] || continue
  case "$t" in
    */x86_64-windows/*) cp -f "$t" "$W/out/x64/"; n64=$((n64 + 1));;
    */i386-windows/*) cp -f "$t" "$W/out/x86/"; n86=$((n86 + 1));;
  esac
done < "$W/logs/targets"
echo "built: x64 $n64, x86 $n86 of $(wc -l < "$W/logs/targets")"
du -sh "$W/src" "$W/build" "$W/out" 2>/dev/null || true
