#!/usr/bin/env bash
# Build binaries/guests/SVCTEST.EXE from scripts/guests/svctest.c: a small
# 64-bit Windows service (StartServiceCtrlDispatcher, a HandlerEx that takes
# STOP and SHUTDOWN), for checking services at boot and shutdown (#143).
# With clang, lld-link and llvm-dlltool (import libraries from the .def
# lists below; no Windows SDK). Run it on the build machine: tools come
# from nixpkgs.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v lld-link >/dev/null || ! command -v llvm-dlltool >/dev/null; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

declare -A exports=(
  [kernel32]="CreateEventA SetEvent WaitForSingleObject CreateFileA SetFilePointer WriteFile CloseHandle GetLastError ExitProcess"
  [advapi32]="StartServiceCtrlDispatcherA RegisterServiceCtrlHandlerExA SetServiceStatus"
)
for dll in "${!exports[@]}"; do
  { echo "LIBRARY $dll.dll"; echo "EXPORTS"; for entry in ${exports[$dll]}; do echo "$entry"; done; } > "$work/$dll.def"
  llvm-dlltool -m i386:x86-64 -k -d "$work/$dll.def" -l "$work/$dll.lib"
done

clang --target=x86_64-pc-windows-msvc -O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall \
  -Wno-unused-parameter -Iscripts/guests -c scripts/guests/svctest.c -o "$work/svctest.o"
# Low in memory, as OTW maps a 64-bit image (it may have no relocations).
lld-link /nologo /entry:start /subsystem:windows /nodefaultlib /machine:x64 /base:0x400000 /out:"$out/SVCTEST.EXE" \
  "$work/svctest.o" "$work"/*.lib
ls -l "$out/SVCTEST.EXE"
