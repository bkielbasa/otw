#!/usr/bin/env bash
# Build the .NET 8 test programs from scripts/guests/dotnet, self-contained
# for win-x64 (each folder carries its own runtime, so the program runs
# without an installed .NET):
#   target/dotnet/OtwForms/OtwForms.exe  WinForms: images, an ImageList, an
#                                        owner-drawn ListBox, OnPaint (#171)
#   target/dotnet/OtwWpf/OtwWpf.exe      WPF: text, shapes, a button (#58)
#   target/dotnet/OtwEh/OtwEh.exe        console: exceptions thrown in finally
#                                        blocks while another unwinds (#437)
#   target/dotnet/OtwGcStress/OtwGcStress.exe console: threads allocating and
#                                        checking their objects while the GC
#                                        runs (#468)
# The published folders hold Microsoft's runtime: they are build output,
# never committed. The pre-release test tests/dotnet_winforms.rs looks for
# OtwForms there or in OTW_DOTNET_GUESTS; the others are run by hand
# (otw-vm --run): unit tests hold what they needed (#893).
# Needs the .NET 8 SDK: `dotnet` on PATH or in ~/.dotnet (Microsoft's
# dotnet-install.sh --channel 8.0 --install-dir ~/.dotnet installs it for
# one user, no root). Publishing for Windows works on Linux and macOS
# (EnableWindowsTargeting).
set -euo pipefail
cd "$(dirname "$0")/.."
DOTNET=$(command -v dotnet || echo "$HOME/.dotnet/dotnet")
[ -x "$DOTNET" ] || { echo "build-dotnet-guests.sh: no .NET SDK (dotnet on PATH or ~/.dotnet)" >&2; exit 1; }
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1
# No compiler server or MSBuild node left running afterwards: one outlives
# the build by minutes and keeps the build host's job slot (its lock file
# descriptor) held.
export MSBUILDDISABLENODEREUSE=1 DOTNET_CLI_USE_MSBUILD_SERVER=0
out="$PWD/target/dotnet"
for app in winforms:OtwForms wpf:OtwWpf eh:OtwEh gcstress:OtwGcStress; do
  dir=${app%%:*} name=${app##*:}
  "$DOTNET" publish "scripts/guests/dotnet/$dir/$name.csproj" -c Release -r win-x64 --self-contained \
    -o "$out/$name" -p:BaseIntermediateOutputPath="$out/obj/$name/" -p:BaseOutputPath="$out/bin/$name/" --nologo -v quiet \
    -p:UseSharedCompilation=false -nodeReuse:false
  echo "built $out/$name/$name.exe"
done
