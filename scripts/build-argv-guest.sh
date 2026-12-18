#!/usr/bin/env bash
# Build binaries/guests/ARGV32.EXE from scripts/guests/argv.c: a 32-bit
# msvcrt.dll program's arguments from __getmainargs, __wgetmainargs,
# __argc, __argv and __wargv (#756); setlocale, wcstombs and printf's
# %ls (#782); _putenv, getenv and _wgetenv (#783); mbstowcs, swprintf,
# sprintf and _snprintf (#785, #786). With clang, lld-link and llvm-dlltool
# (import libraries from the .def lists below; no Windows SDK), as
# scripts/build-dbgstr-guests.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -d /opt/homebrew/opt/llvm/bin ] && PATH="/opt/homebrew/opt/llvm/bin:$PATH"
if ! command -v lld-link >/dev/null || ! command -v llvm-dlltool >/dev/null; then
  exec nix-shell -p llvmPackages.clang-unwrapped lld llvm --run "bash $0"
fi
out="$PWD/binaries/guests"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

printf 'LIBRARY kernel32.dll\nEXPORTS\nExitProcess@4\nGetEnvironmentVariableW@12\n' > "$work/kernel32.def"
printf 'LIBRARY msvcrt.dll\nEXPORTS\n__getmainargs\n__wgetmainargs\n__argc DATA\n__argv DATA\n__wargv DATA\nsetlocale\nwcstombs\nprintf\n_putenv\ngetenv\n_wgetenv\nmbstowcs\nswprintf\nsprintf\n_snprintf\n' > "$work/msvcrt.def"
for dll in kernel32 msvcrt; do
  llvm-dlltool -m i386 -k -d "$work/$dll.def" -l "$work/$dll.lib"
done
clang --target=i686-pc-windows-msvc -O1 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -Wall -Iscripts/guests \
  -c scripts/guests/argv.c -o "$work/argv.o"
lld-link /nologo /entry:start /subsystem:console /nodefaultlib /machine:x86 /out:"$out/ARGV32.EXE" \
  "$work/argv.o" "$work/kernel32.lib" "$work/msvcrt.lib"
ls -l "$out/ARGV32.EXE"
