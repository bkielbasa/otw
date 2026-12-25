#!/usr/bin/env bash
# Run the #2222 common-control probes on OTW (threeway.py's runs 2 and 3):
# build each probe with llvm-mingw for x64 and x86, without a manifest
# and with ctl2222v6.rc, then run it under the headless release runner
# (`otw-vm PROBE.exe --run`), its standard output to OUT/NAME.txt and its
# standard error to OUT/NAME.err.
#
#   scripts/windows-oracle/ctl2222-otw.sh otw OUT [PROBE...]
#   scripts/windows-oracle/ctl2222-otw.sh native OUT [PROBE...]
#
# `native` is the local native DLL diagnosis (docs/native-dll-overrides.md):
# OTW_NATIVE_DLLS must name the folder; OTW_NATIVE defaults to comctl32v5,
# and only the probes built without a manifest run (version 6 of comctl32
# does not run on OTW, #2215). Never in CI or a test.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MODE="${1:?otw or native}"
OUT="$(mkdir -p "${2:?output folder}" && cd "$2" && pwd)"
shift 2
PROBES=("$@")
[ ${#PROBES[@]} -gt 0 ] || PROBES=(lv2222 tv2222 tb2222 sb2222 tab2222 hd2222 rb2222)

case "$MODE" in
  otw) ;;
  native) : "${OTW_NATIVE_DLLS:?OTW_NATIVE_DLLS names the native DLL folder}"; export OTW_NATIVE="${OTW_NATIVE:-comctl32v5}" ;;
  *) echo "mode: otw or native" >&2; exit 2 ;;
esac

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

BIN="$OUT/bin"
mkdir -p "$BIN"
SRC="$ROOT/scripts/windows-oracle"
(cd "$SRC" && "$MINGW/bin/x86_64-w64-mingw32-windres" ctl2222v6.rc -O coff -o "$BIN/v6-x64.res")
(cd "$SRC" && "$MINGW/bin/i686-w64-mingw32-windres" ctl2222v6.rc -O coff -o "$BIN/v6-x86.res")

"$ROOT/scripts/cargo.sh" build --release --bin otw-vm 2>&1 | grep -E "^(warning|error)" -A8 | head -40 || true
VM="$ROOT/target/release/otw-vm"
[ -x "$VM" ] || { echo "no $VM" >&2; exit 1; }

for p in "${PROBES[@]}"; do
  [ -f "$SRC/$p.c" ] || continue
  for arch in x64 x86; do
    cc="$MINGW/bin/x86_64-w64-mingw32-clang"; [ $arch = x86 ] && cc="$MINGW/bin/i686-w64-mingw32-clang"
    "$cc" -O1 -Wall -Wno-unused-function -Wl,--subsystem,console -o "$BIN/$p-$arch.exe" "$SRC/$p.c" -lcomctl32 -lgdi32 -luser32
    "$cc" -O1 -Wall -Wno-unused-function -Wl,--subsystem,console -DCP_V6 -o "$BIN/$p-$arch-v6.exe" "$SRC/$p.c" "$BIN/v6-$arch.res" -lcomctl32 -lgdi32 -luser32
    for v in "" -v6; do
      [ "$MODE" = native ] && [ "$v" = -v6 ] && continue
      name="$p-$arch$v"
      set +e
      (cd "$BIN" && timeout 180 "$VM" "$name.exe" --run >"$OUT/$name.raw" 2>"$OUT/$name.err")
      code=$?
      set -e
      # The runner's own lines (the image, its imports, how it ended)
      # go before and after the probe's.
      sed -n "/^$p sizeof/,\$p" "$OUT/$name.raw" | grep -v '^guest exited with status' >"$OUT/$name.txt" || true
      rm -f "$OUT/$name.raw"
      echo "exit=$code" >>"$OUT/$name.txt"
      echo "$name exited with $code ($(wc -l <"$OUT/$name.txt") lines)"
    done
  done
done
