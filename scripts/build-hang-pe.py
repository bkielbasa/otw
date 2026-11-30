#!/usr/bin/env python3
"""Build HANG.EXE, a tiny 32-bit window program that stops responding,
for tests of "(Not responding)", IsHungAppWindow and Task Manager.

No cross-compiler is required: machine code, imports and headers are emitted
directly (as for SPAWN.EXE). It shows a window, "Hang test", and pumps its
messages until it is clicked (WM_LBUTTONDOWN), or, when its command line
ends in `h`, until three seconds have passed (WM_TIMER): then its window
procedure spins for ever, never looking at a message again. Closing the
window (WM_DESTROY) ends it with 0.
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "HANG.EXE"

IMAGE_BASE = 0x40_0000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW = 0x200
SECTION_SIZE = 0x1000
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

CODE = 0x000
CLASS_NAME = 0x380
TITLE = 0x3A0
WNDCLASS = 0x3C0      # WNDCLASSA, 40 bytes
MSG = 0x400           # MSG, 28 bytes
HWND = 0x420
IMPORTS = 0x600

IMPORTED = [
    ("KERNEL32.dll", ["GetModuleHandleA", "GetCommandLineA", "ExitProcess"]),
    ("USER32.dll", ["RegisterClassA", "CreateWindowExA", "GetMessageA", "TranslateMessage", "DispatchMessageA",
                    "DefWindowProcA", "PostQuitMessage", "SetTimer", "ShowWindow", "UpdateWindow"]),
]

WM_DESTROY = 0x0002
WM_TIMER = 0x0113
WM_LBUTTONDOWN = 0x0201


def va(offset: int) -> int:
    return IMAGE_BASE + SECTION_RVA + offset


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


def layout_imports():
    """Where each DLL's tables go: descriptors, then for each DLL its
    names table and address table, then the hint/name entries."""
    descriptors = IMPORTS
    at = descriptors + 20 * (len(IMPORTED) + 1)
    tables = []
    for dll, functions in IMPORTED:
        names = at
        at += 4 * (len(functions) + 1)
        addresses = at
        at += 4 * (len(functions) + 1)
        tables.append((dll, functions, names, addresses))
    return tables, at


TABLES, HINTS = layout_imports()


def iat(name: str) -> int:
    for _, functions, _, addresses in TABLES:
        if name in functions:
            return va(addresses + 4 * functions.index(name))
    raise KeyError(name)


class Code:
    def __init__(self):
        self.bytes = bytearray()
        self.labels = {}
        self.fixups = []  # (position of rel32, label)

    def emit(self, data: bytes) -> None:
        self.bytes += data

    def label(self, name: str) -> None:
        self.labels[name] = len(self.bytes)

    def jump(self, opcode: bytes, label: str) -> None:
        self.emit(opcode)
        self.fixups.append((len(self.bytes), label))
        self.emit(b"\0\0\0\0")

    def push(self, value: int) -> None:
        self.emit(b"\x68" + u32(value))

    def push_at(self, address: int) -> None:
        self.emit(b"\xff\x35" + u32(address))  # push dword [address]

    def call(self, name: str, *args: int, at: tuple = ()) -> None:
        for index in reversed(range(len(args))):
            if index in at:
                self.push_at(args[index])
            else:
                self.push(args[index])
        self.emit(b"\xff\x15" + u32(iat(name)))

    def address(self, label: str) -> int:
        return va(CODE + self.labels[label])

    def finish(self) -> bytes:
        for position, label in self.fixups:
            self.bytes[position:position + 4] = u32(self.labels[label] - (position + 4))
        return bytes(self.bytes)


def build_code():
    c = Code()
    # The window procedure first (its address goes in the class).
    c.label("wndproc")
    c.emit(b"\x8b\x44\x24\x08")                       # mov eax, [esp+8] (message)
    c.emit(b"\x3d" + u32(WM_LBUTTONDOWN))             # cmp eax, WM_LBUTTONDOWN
    c.jump(b"\x0f\x84", "hang")
    c.emit(b"\x3d" + u32(WM_TIMER))                   # cmp eax, WM_TIMER
    c.jump(b"\x0f\x84", "hang")
    c.emit(b"\x3d" + u32(WM_DESTROY))                 # cmp eax, WM_DESTROY
    c.jump(b"\x0f\x84", "destroy")
    c.emit(b"\xff\x25" + u32(iat("DefWindowProcA")))  # jmp [DefWindowProcA]
    c.label("destroy")
    c.call("PostQuitMessage", 0)
    c.emit(b"\x31\xc0")                               # xor eax, eax
    c.emit(b"\xc2\x10\x00")                           # ret 16
    # Not responding: no message is looked at again.
    c.label("hang")
    c.emit(b"\xeb\xfe")                               # jmp $

    c.label("start")
    c.call("GetModuleHandleA", 0)
    c.emit(b"\xa3" + u32(va(WNDCLASS + 16)))          # wc.hInstance = eax
    c.call("RegisterClassA", va(WNDCLASS))
    # WS_OVERLAPPEDWINDOW | WS_VISIBLE
    c.push(0)
    c.push_at(va(WNDCLASS + 16))
    for value in [0, 0, 240, 360, 120, 120, 0x10CF0000, va(TITLE), va(CLASS_NAME), 0]:
        c.push(value)
    c.emit(b"\xff\x15" + u32(iat("CreateWindowExA")))
    c.emit(b"\xa3" + u32(va(HWND)))                   # mov [hwnd], eax
    c.call("ShowWindow", va(HWND), 1, at=(0,))
    c.call("UpdateWindow", va(HWND), at=(0,))
    # A command line ending in `h`: stop answering after three seconds.
    c.call("GetCommandLineA")
    c.emit(b"\x89\xc6")                               # mov esi, eax
    c.label("scan")
    c.emit(b"\x80\x3e\x00")                           # cmp byte [esi], 0
    c.emit(b"\x74\x03")                               # je +3
    c.emit(b"\x46")                                   # inc esi
    c.emit(b"\xeb\xf8")                               # jmp scan
    c.emit(b"\x80\x7e\xff" + b"h")                    # cmp byte [esi-1], 'h'
    c.jump(b"\x0f\x85", "loop")
    c.call("SetTimer", va(HWND), 1, 3000, 0, at=(0,))
    c.label("loop")
    c.call("GetMessageA", va(MSG), 0, 0, 0)
    c.emit(b"\x85\xc0")                               # test eax, eax
    c.jump(b"\x0f\x84", "quit")
    c.call("TranslateMessage", va(MSG))
    c.call("DispatchMessageA", va(MSG))
    c.jump(b"\xe9", "loop")
    c.label("quit")
    c.call("ExitProcess", 0)
    code = c.finish()
    return code, c.address("wndproc"), c.labels["start"]


def build_section():
    s = bytearray(SECTION_SIZE)
    code, wndproc, start = build_code()
    assert len(code) <= CLASS_NAME, len(code)
    s[CODE:CODE + len(code)] = code
    for offset, text in [(CLASS_NAME, b"OtwHangTest\0"), (TITLE, b"Hang test\0")]:
        s[offset:offset + len(text)] = text
    # WNDCLASSA: style, proc, extras, instance (set at run time), icon,
    # cursor, background (COLOR_WINDOW + 1), menu, class name.
    struct.pack_into("<IIIIIIIII", s, WNDCLASS, 0, wndproc, 0, 0, 0, 0, 0, 6, 0)
    struct.pack_into("<I", s, WNDCLASS + 36, va(CLASS_NAME))

    at = HINTS
    for index, (dll, functions, names, addresses) in enumerate(TABLES):
        for n, name in enumerate(functions):
            entry = SECTION_RVA + at
            struct.pack_into("<I", s, names + 4 * n, entry)
            struct.pack_into("<I", s, addresses + 4 * n, entry)
            blob = struct.pack("<H", n) + name.encode() + b"\0"
            blob += b"\0" * (len(blob) % 2)
            s[at:at + len(blob)] = blob
            at += len(blob)
        dll_at = at
        s[dll_at:dll_at + len(dll) + 1] = dll.encode() + b"\0"
        at += len(dll) + 1 + (len(dll) + 1) % 2
        struct.pack_into("<IIIII", s, IMPORTS + 20 * index, SECTION_RVA + names, 0, 0, SECTION_RVA + dll_at, SECTION_RVA + addresses)
    assert at <= SECTION_SIZE
    return bytes(s), start


def build_pe() -> bytes:
    section, start = build_section()
    header = bytearray(SIZE_OF_HEADERS)
    header[0:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, PE_OFFSET)
    at = PE_OFFSET
    header[at:at + 4] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", header, at + 4, 0x014C, 1, 0, 0, 0, 0xE0, 0x0102)
    optional = at + 24
    struct.pack_into("<H", header, optional, 0x010B)
    struct.pack_into("<I", header, optional + 16, SECTION_RVA + CODE + start)
    struct.pack_into("<I", header, optional + 20, SECTION_RVA)
    struct.pack_into("<I", header, optional + 28, IMAGE_BASE)
    struct.pack_into("<II", header, optional + 32, 0x1000, 0x200)
    struct.pack_into("<H", header, optional + 40, 4)
    struct.pack_into("<H", header, optional + 48, 4)
    struct.pack_into("<II", header, optional + 56, SIZE_OF_IMAGE, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, optional + 68, 2)  # windows GUI
    struct.pack_into("<IIII", header, optional + 72, 0x10_0000, 0x1000, 0x10_0000, 0x1000)
    struct.pack_into("<I", header, optional + 92, 16)
    struct.pack_into("<II", header, optional + 96 + 8, SECTION_RVA + IMPORTS, 20 * (len(IMPORTED) + 1))
    section_header = optional + 0xE0
    struct.pack_into("<8sIIIIIIHHI", header, section_header, b".text\0\0\0", SECTION_SIZE, SECTION_RVA, SECTION_SIZE, SECTION_RAW, 0, 0, 0, 0, 0xE0000060)
    return bytes(header) + section


def main() -> None:
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    pe = build_pe()
    OUTPUT.write_bytes(pe)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
