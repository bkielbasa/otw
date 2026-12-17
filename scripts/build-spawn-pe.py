#!/usr/bin/env python3
"""Build SPAWN.EXE, a tiny 32-bit program for tests of programs starting
programs (CreateProcess).

No cross-compiler is required: machine code, imports and headers are emitted
directly (as for HELLO.EXE). What it does depends on the last letter of its
command line:

- (none of these) starts `C:\\OTW\\SPAWN.EXE c` with its standard output on
  an inheritable pipe, reads the pipe until the child's end breaks it, waits
  for the child and exits with child's exit code * 1000 + the bytes read.
- `c` writes "hello from the child\\r\\n" to its standard output and exits
  with 7.
- `r` starts `C:\\OTW\\SPAWN.EXE w` and exits at once (0; 1 when it could not
  start it): the program it started runs on.
- `w` sleeps 3 seconds and exits with 0.
- `s` spins for good, calling GetTickCount again and again (with the
  bare-metal kernel's OTW_TEST_SPIN=GetTickCount, the first call itself
  loops for good inside OTW's code: #572).
- `t` starts `C:\\OTW\\SPAWN.EXE s`, lets it spin half a second, ends it
  with TerminateProcess(child, 42), waits for it and exits with its exit
  code (42; 1 when it could not start it).
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "SPAWN.EXE"

IMAGE_BASE = 0x40_0000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW = 0x200
SECTION_SIZE = 0x1000
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

CODE = 0x000
CHILD_LINE = 0x400
WAITER_LINE = 0x420
MESSAGE = 0x440
SPINNER_LINE = 0x460
SECURITY = 0x480    # SECURITY_ATTRIBUTES: inheritable
STARTUP = 0x490     # STARTUPINFO with standard handles
PLAIN = 0x4E0       # STARTUPINFO without
INFO = 0x530        # PROCESS_INFORMATION
READ_END = 0x540
WRITE_END = 0x544
READ = 0x548
TOTAL = 0x54C
EXIT = 0x550
BUFFER = 0x600
IMPORTS = 0x800

FUNCTIONS = [
    "GetCommandLineA", "GetStdHandle", "WriteFile", "ExitProcess", "CreatePipe", "SetHandleInformation",
    "CreateProcessA", "CloseHandle", "ReadFile", "WaitForSingleObject", "GetExitCodeProcess", "Sleep",
    "TerminateProcess", "GetTickCount",
]
TEXT = b"hello from the child\r\n"


def va(offset: int) -> int:
    return IMAGE_BASE + SECTION_RVA + offset


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


def iat(name: str) -> int:
    # The import address table follows the descriptors and the names table.
    return va(IMPORTS + 0x40 + 4 * (len(FUNCTIONS) + 1) + 4 * FUNCTIONS.index(name))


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
        """Call `name` with `args` (values) last to first; `at`: argument
        indexes whose value is read from that address instead."""
        for index in reversed(range(len(args))):
            if index in at:
                self.push_at(args[index])
            else:
                self.push(args[index])
        self.emit(b"\xff\x15" + u32(iat(name)))

    def finish(self) -> bytes:
        for position, label in self.fixups:
            self.bytes[position:position + 4] = u32(self.labels[label] - (position + 4))
        return bytes(self.bytes)


def build_code() -> bytes:
    c = Code()
    # The last letter of the command line chooses what to do.
    c.call("GetCommandLineA")
    c.emit(b"\x89\xc6")              # mov esi, eax
    c.label("scan")
    c.emit(b"\x80\x3e\x00")          # cmp byte [esi], 0
    c.emit(b"\x74\x03")              # je +3
    c.emit(b"\x46")                  # inc esi
    c.emit(b"\xeb\xf8")              # jmp scan
    c.emit(b"\x0f\xb6\x46\xff")      # movzx eax, byte [esi-1]
    c.emit(b"\x3c" + b"c")
    c.jump(b"\x0f\x84", "child")
    c.emit(b"\x3c" + b"r")
    c.jump(b"\x0f\x84", "runner")
    c.emit(b"\x3c" + b"w")
    c.jump(b"\x0f\x84", "waiter")
    c.emit(b"\x3c" + b"s")
    c.jump(b"\x0f\x84", "spinner")
    c.emit(b"\x3c" + b"t")
    c.jump(b"\x0f\x84", "terminator")

    # The parent: the child's output through a pipe.
    c.call("CreatePipe", va(READ_END), va(WRITE_END), va(SECURITY), 0)
    c.call("SetHandleInformation", va(READ_END), 1, 0, at=(0,))
    c.emit(b"\xa1" + u32(va(WRITE_END)))            # mov eax, [write end]
    c.emit(b"\xa3" + u32(va(STARTUP + 60)))         # hStdOutput
    c.emit(b"\xa3" + u32(va(STARTUP + 64)))         # hStdError
    c.call("CreateProcessA", 0, va(CHILD_LINE), 0, 0, 1, 0, 0, 0, va(STARTUP), va(INFO))
    c.call("CloseHandle", va(WRITE_END), at=(0,))
    c.label("read")
    c.call("ReadFile", va(READ_END), va(BUFFER), 0x40, va(READ), 0, at=(0,))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "read_all")
    c.emit(b"\xa1" + u32(va(READ)))                 # mov eax, [read]
    c.emit(b"\x01\x05" + u32(va(TOTAL)))            # add [total], eax
    c.jump(b"\xe9", "read")
    c.label("read_all")
    c.call("WaitForSingleObject", va(INFO), 0xFFFFFFFF, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.emit(b"\xa1" + u32(va(EXIT)))                 # mov eax, [exit]
    c.emit(b"\x69\xc0" + u32(1000))                 # imul eax, eax, 1000
    c.emit(b"\x03\x05" + u32(va(TOTAL)))            # add eax, [total]
    c.emit(b"\x50")                                 # push eax
    c.emit(b"\xff\x15" + u32(iat("ExitProcess")))

    # The child: a line on its standard output.
    c.label("child")
    c.call("GetStdHandle", 0xFFFFFFF5)
    c.emit(b"\x6a\x00")                             # push 0
    c.push(va(READ))
    c.push(len(TEXT))
    c.push(va(MESSAGE))
    c.emit(b"\x50")                                 # push eax (the handle)
    c.emit(b"\xff\x15" + u32(iat("WriteFile")))
    c.call("ExitProcess", 7)

    # Start a program and go.
    c.label("runner")
    c.call("CreateProcessA", 0, va(WAITER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.emit(b"\x0f\x94\xc0")                         # sete al
    c.emit(b"\x0f\xb6\xc0")                         # movzx eax, al
    c.emit(b"\x50")                                 # push eax
    c.emit(b"\xff\x15" + u32(iat("ExitProcess")))

    # A program that takes its time: 60 sleeps of 50 ms (a program alone
    # sleeps no longer than that at once).
    c.label("waiter")
    c.emit(b"\xbb" + u32(60))                       # mov ebx, 60
    c.label("sleep")
    c.call("Sleep", 50)
    c.emit(b"\x4b")                                 # dec ebx
    c.jump(b"\x0f\x85", "sleep")                    # jne sleep
    c.call("ExitProcess", 0)

    # A program that never ends of itself (#572).
    c.label("spinner")
    c.call("GetTickCount")
    c.jump(b"\xe9", "spinner")

    # End a spinning program from outside (#572).
    c.label("terminator")
    c.call("CreateProcessA", 0, va(SPINNER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.call("Sleep", 500)
    c.call("TerminateProcess", va(INFO), 42, at=(0,))
    c.call("WaitForSingleObject", va(INFO), 0xFFFFFFFF, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.call("ExitProcess", va(EXIT), at=(0,))
    c.label("no_child")
    c.call("ExitProcess", 1)
    return c.finish()


def build_section() -> bytes:
    s = bytearray(SECTION_SIZE)
    code = build_code()
    assert len(code) <= CHILD_LINE, len(code)
    s[CODE:CODE + len(code)] = code
    for offset, text in [(CHILD_LINE, b"C:\\OTW\\SPAWN.EXE c\0"), (WAITER_LINE, b"C:\\OTW\\SPAWN.EXE w\0"), (MESSAGE, TEXT), (SPINNER_LINE, b"C:\\OTW\\SPAWN.EXE s\0")]:
        s[offset:offset + len(text)] = text
    s[SECURITY:SECURITY + 12] = struct.pack("<III", 12, 0, 1)
    s[STARTUP:STARTUP + 4] = u32(68)
    s[STARTUP + 44:STARTUP + 48] = u32(0x100)  # STARTF_USESTDHANDLES
    s[PLAIN:PLAIN + 4] = u32(68)

    # Imports: one descriptor (and the null one), the names table, the
    # address table, then the hint/name entries and the DLL's name.
    names_table = IMPORTS + 0x40
    address_table = names_table + 4 * (len(FUNCTIONS) + 1)
    hints = address_table + 4 * (len(FUNCTIONS) + 1)
    at = hints
    for index, name in enumerate(FUNCTIONS):
        entry = SECTION_RVA + at
        s[names_table + 4 * index:names_table + 4 * index + 4] = u32(entry)
        s[address_table + 4 * index:address_table + 4 * index + 4] = u32(entry)
        blob = struct.pack("<H", index) + name.encode() + b"\0"
        blob += b"\0" * (len(blob) % 2)
        s[at:at + len(blob)] = blob
        at += len(blob)
    dll = at
    s[dll:dll + 13] = b"KERNEL32.dll\0"
    assert dll + 13 <= SECTION_SIZE
    s[IMPORTS:IMPORTS + 20] = struct.pack("<IIIII", SECTION_RVA + names_table, 0, 0, SECTION_RVA + dll, SECTION_RVA + address_table)
    return bytes(s)


def build_pe() -> bytes:
    header = bytearray(SIZE_OF_HEADERS)
    header[0:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, PE_OFFSET)
    at = PE_OFFSET
    header[at:at + 4] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", header, at + 4, 0x014C, 1, 0, 0, 0, 0xE0, 0x0102)
    optional = at + 24
    struct.pack_into("<H", header, optional, 0x010B)
    struct.pack_into("<I", header, optional + 16, SECTION_RVA + CODE)
    struct.pack_into("<I", header, optional + 20, SECTION_RVA)
    struct.pack_into("<I", header, optional + 28, IMAGE_BASE)
    struct.pack_into("<II", header, optional + 32, 0x1000, 0x200)
    struct.pack_into("<H", header, optional + 40, 4)
    struct.pack_into("<H", header, optional + 48, 4)
    struct.pack_into("<II", header, optional + 56, SIZE_OF_IMAGE, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, optional + 68, 3)  # console
    struct.pack_into("<IIII", header, optional + 72, 0x10_0000, 0x1000, 0x10_0000, 0x1000)
    struct.pack_into("<I", header, optional + 92, 16)
    struct.pack_into("<II", header, optional + 96 + 8, SECTION_RVA + IMPORTS, 40)
    section = optional + 0xE0
    struct.pack_into("<8sIIIIIIHHI", header, section, b".text\0\0\0", SECTION_SIZE, SECTION_RVA, SECTION_SIZE, SECTION_RAW, 0, 0, 0, 0, 0xE0000060)
    return bytes(header) + build_section()


def main() -> None:
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    pe = build_pe()
    OUTPUT.write_bytes(pe)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
