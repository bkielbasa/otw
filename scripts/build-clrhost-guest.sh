#!/usr/bin/env bash
# Build CLRHOST.EXE (scripts/guests/clrhost.c), a native program that
# starts the .NET Framework 4 runtime through MSCOREE's hosting API, for
# x86 and x64, and its managed half Greeter.dll
# (scripts/guests/dotnet/clrhost, needs the .NET SDK: DOTNET, else
# `dotnet` on the PATH) into ${1:-$ROOT/binaries/guests/clrhost}/{x86,x64}
# (#444). Put each folder on a .NET Framework test drive as
# C:\apps\clrhost32 and C:\apps\clrhost64 and run CLRHOST.EXE by hand
# (`otw-vm C:\apps\clrhost64\CLRHOST.EXE --run`): it prints the runtime's
# version and exits with 7, what Greeter.Run returned. What OTW's MSCOREE
# does for it is pinned by the unit tests of
# crates/otw-win32-core/src/win32/mscoree.rs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests/clrhost}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT/x86" "$OUT/x64"
for target in i686:x86 x86_64:x64; do
  "$MINGW/bin/${target%%:*}-w64-mingw32-clang" -O1 -Wall -Wl,--subsystem,console \
    -o "$OUT/${target#*:}/CLRHOST.EXE" "$ROOT/scripts/guests/clrhost.c"
done

DOTNET="${DOTNET:-dotnet}"
BUILD="$(mktemp -d)"
trap 'rm -rf "$BUILD"' EXIT
cp "$ROOT"/scripts/guests/dotnet/clrhost/Greeter.{csproj,cs} "$BUILD/"
"$DOTNET" build "$BUILD/Greeter.csproj" -c Release -o "$BUILD/out" >/dev/null
cp "$BUILD/out/Greeter.dll" "$OUT/x86/"
cp "$BUILD/out/Greeter.dll" "$OUT/x64/"
ls -l "$OUT"/x86 "$OUT"/x64
