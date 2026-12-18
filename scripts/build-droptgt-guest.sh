#!/usr/bin/env bash
# Build binaries/guests/DROPTGT.EXE (64-bit) from scripts/guests/droptgt.c:
# an OLE drop target that reads each dragged file's FileContents by its
# index while a drag goes on and at the drop, makes the drag image helper,
# scrolls while a drag rests at its bottom edge (#666, #680), describes
# the drop ("Copy to DROPTGT", #710) and has its own cursor resource, a
# red cross in a green ring made here (#709). With
# llvm-mingw (scripts/toolchain.sh; OTW_NO_FETCH=1 to use only one already
# there).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/binaries/guests}"

# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"
ensure_llvm_mingw

mkdir -p "$OUT"
res="$(mktemp -d)"
# Its cursor: a .cur file, 32 x 32, 32 bits with alpha, hot spot in the
# middle.
python3 - "$res/droptgt.cur" <<'PY'
import struct, sys
w = h = 32
rows = []
for y in range(h - 1, -1, -1):  # bottom-up
    row = b''
    for x in range(w):
        dx, dy = x - 16, y - 16
        r2 = dx * dx + dy * dy
        if abs(dx) <= 1 and abs(dy) <= 9 or abs(dy) <= 1 and abs(dx) <= 9:
            row += bytes((0x20, 0x20, 0xE0, 0xFF))  # red (BGRA)
        elif 11 * 11 <= r2 <= 14 * 14:
            row += bytes((0x30, 0xC0, 0x30, 0xFF))  # green
        else:
            row += bytes(4)
    rows.append(row)
mask = bytes(4 * h)  # the alpha says what shows
dib = struct.pack('<IiiHHIIiiII', 40, w, 2 * h, 1, 32, 0, 0, 0, 0, 0, 0) + b''.join(rows) + mask
cur = struct.pack('<HHH', 0, 2, 1) + struct.pack('<BBBBHHII', w, h, 0, 0, 16, 16, len(dib), 22) + dib
open(sys.argv[1], 'wb').write(cur)
PY
printf '1 CURSOR "droptgt.cur"\n' > "$res/droptgt.rc"
(cd "$res" && "$MINGW/bin/x86_64-w64-mingw32-windres" droptgt.rc -O coff -o droptgt.res)
libs=(-lole32 -luuid -luser32 -lgdi32 -lshell32)
"$MINGW/bin/x86_64-w64-mingw32-clang" -O1 -s -Wall -Wl,--subsystem,windows \
  -o "$OUT/DROPTGT.EXE" "$ROOT/scripts/guests/droptgt.c" "$res/droptgt.res" "${libs[@]}"
rm -rf "$res"
ls -l "$OUT/DROPTGT.EXE"
