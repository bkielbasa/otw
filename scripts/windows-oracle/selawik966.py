"""Selawik (a font without instructions) at the sizes where OTW's black
boxes were a pixel off Windows' (#966 part 2): what GetGlyphOutlineW
gives of U+0021..U+007E at each height and quality.

    python selawik966.py FONTS OUT.txt

adds FONTS/selawk.ttf with AddFontResourceExW(FR_PRIVATE) and prints:

    font H Q HEIGHT ASCENT DESCENT INTERNAL  the font's TEXTMETRIC
    m H Q CODE X,Y,W,H                       GGO_METRICS' origin and box
    o H Q CODE X,Y X,Y ... q ...             GGO_NATIVE's points (65536ths
                                             of a pixel; `q` after a
                                             spline's, `;` between contours)
    b H Q CODE ROWS                          GGO_BITMAP's rows in hex
                                             (quality 3)
"""
import ctypes
import os
import sys
from ctypes import wintypes

HEIGHTS = [16, 20, -24, -10, -12, -9]


def main():
    fonts, out = sys.argv[1], open(sys.argv[2], "w")
    gdi = ctypes.WinDLL("gdi32", use_last_error=True)
    gdi.CreateFontW.restype = wintypes.HANDLE
    gdi.CreateFontW.argtypes = [ctypes.c_int] * 5 + [wintypes.DWORD] * 8 + [wintypes.LPCWSTR]
    gdi.CreateCompatibleDC.restype = wintypes.HANDLE
    gdi.SelectObject.restype = wintypes.HANDLE
    gdi.SelectObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    gdi.GetGlyphOutlineW.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    gdi.GetGlyphOutlineW.restype = wintypes.DWORD
    gdi.AddFontResourceExW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, ctypes.c_void_p]
    gdi.GetTextMetricsW.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
    added = gdi.AddFontResourceExW(os.path.join(os.path.abspath(fonts), "selawk.ttf"), 0x10, None)
    out.write(f"added {added}\n")
    dc = gdi.CreateCompatibleDC(None)

    class GLYPHMETRICS(ctypes.Structure):
        _fields_ = [("bx", wintypes.UINT), ("by", wintypes.UINT), ("ox", wintypes.LONG), ("oy", wintypes.LONG), ("cx", ctypes.c_short), ("cy", ctypes.c_short)]

    identity = (ctypes.c_int32 * 4)(0x10000, 0, 0, 0x10000)
    for height in HEIGHTS:
        for quality in (3, 4):
            font = gdi.CreateFontW(height, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, quality, 0, "Selawik")
            gdi.SelectObject(dc, font)
            tm = (ctypes.c_int32 * 16)()
            gdi.GetTextMetricsW(dc, tm)
            out.write(f"font {height} {quality} {tm[0]} {tm[1]} {tm[2]} {tm[3]}\n")
            for code in range(0x21, 0x7F):
                gm = GLYPHMETRICS()
                buf = ctypes.create_string_buffer(65536)
                size = gdi.GetGlyphOutlineW(dc, code, 0, ctypes.byref(gm), 0, None, identity)
                out.write(f"m {height} {quality} {code:04X} {gm.ox},{gm.oy},{gm.bx},{gm.by}\n")
                size = gdi.GetGlyphOutlineW(dc, code, 2, ctypes.byref(gm), 65536, buf, identity)
                if size not in (0, 0xFFFFFFFF):
                    out.write(f"o {height} {quality} {code:04X} {native(buf.raw[:size])}\n")
                if quality == 3:
                    size = gdi.GetGlyphOutlineW(dc, code, 1, ctypes.byref(gm), 65536, buf, identity)
                    if size not in (0, 0xFFFFFFFF):
                        pitch = (gm.bx + 31) // 32 * 4
                        rows = [buf.raw[r * pitch:r * pitch + (gm.bx + 7) // 8].hex() for r in range(gm.by)]
                        out.write(f"b {height} {quality} {code:04X} {'/'.join(rows)}\n")
            gdi.SelectObject(dc, None)
    out.close()


def native(raw):
    size, at, contours = len(raw), 0, []
    fixed = lambda o: int.from_bytes(raw[o:o + 4], "little", signed=True)
    while at + 24 <= size:
        cb = int.from_bytes(raw[at:at + 4], "little")
        if cb < 16:
            break
        end, values = at + cb, [f"{fixed(at + 8)},{fixed(at + 12)}"]
        at += 16
        while at + 4 <= end:
            kind = int.from_bytes(raw[at:at + 2], "little")
            count = int.from_bytes(raw[at + 2:at + 4], "little")
            if count == 0:
                break
            values += [f"{fixed(at + 4 + 8 * k)},{fixed(at + 8 + 8 * k)}" for k in range(count)]
            if kind != 1:
                values.append("q")
            at += 4 + 8 * count
        contours.append(" ".join(values))
        at = end
    return " ; ".join(contours)


if __name__ == "__main__":
    main()
