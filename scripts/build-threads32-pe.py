#!/usr/bin/env python3
"""Build THREADS32.EXE: a 32-bit program whose threads must run at the same
time, on CPUs of their own (issue #373).

1. Ping-pong without system calls: the first thread starts a second one,
   sets a flag and spins (up to SPIN rounds of `pause`) until the second
   thread, spinning on that flag, answers with another. Threads that take
   turns on one CPU never get there: the second thread runs only once the
   first waits. Then (or after the spin, if no answer came) the first
   thread waits for the second.
2. WORKERS threads each add 1 to a shared counter ITERATIONS times with
   `lock inc` and ITERATIONS times with kernel32!InterlockedIncrement (a
   call into OTW, which must not lose the other CPUs' increments).

Exit code: 0 when both held; bit 0 (1) the counter lost increments, bit 1
(2) the first thread got no answer while it spun (its threads took turns).

No cross-compiler is required: the machine code, PE headers and import
table are emitted directly.
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "THREADS32.EXE"

WORKERS = 4
ITERATIONS = 20000
SPIN = 1 << 24

IMAGE_BASE = 0x00400000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFFSET = 0x200
SECTION_RAW_SIZE = 0x600
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

# Offsets relative to the .text section.
CODE_OFF = 0x000
DATA_OFF = 0x300
FLAG_OFF = DATA_OFF          # set by the first thread
ANSWER_OFF = DATA_OFF + 4    # set by the second
COUNTER_OFF = DATA_OFF + 8
PONG_OFF = DATA_OFF + 12     # the second thread's handle
HANDLES_OFF = DATA_OFF + 16  # the workers' handles
IMPORT_DESC_OFF = 0x380
INT_OFF = 0x3C0
DLL_NAME_OFF = 0x3F0
HINT_NAMES_OFF = 0x400
IAT_OFF = 0x500

IMPORT_NAMES = [
    "CreateThread",
    "WaitForSingleObject",
    "WaitForMultipleObjects",
    "InterlockedIncrement",
    "ExitProcess",
]


def rva(section_offset: int) -> int:
    return SECTION_RVA + section_offset


def va(section_offset: int) -> int:
    return IMAGE_BASE + rva(section_offset)


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


class Asm:
    """A few x86 instructions, with jumps patched at the end."""

    def __init__(self) -> None:
        self.code = bytearray()
        self.labels: dict[str, int] = {}
        self.fixups: list[tuple[int, str]] = []

    def emit(self, data: bytes) -> None:
        self.code += data

    def label(self, name: str) -> None:
        self.labels[name] = len(self.code)

    def jcc(self, opcode: int, target: str) -> None:
        # Near conditional jump (0F 8x rel32).
        self.code += bytes([0x0F, opcode])
        self.fixups.append((len(self.code), target))
        self.code += b"\0\0\0\0"

    def push_label(self, target: str) -> None:
        # push imm32: the label's address (patched as absolute).
        self.code += b"\x68"
        self.fixups.append((len(self.code), "@" + target))
        self.code += b"\0\0\0\0"

    def call_import(self, name: str) -> None:
        self.code += b"\xff\x15" + u32(va(IAT_OFF + 4 * IMPORT_NAMES.index(name)))

    def done(self) -> bytes:
        for at, target in self.fixups:
            if target.startswith("@"):
                self.code[at:at + 4] = u32(va(CODE_OFF + self.labels[target[1:]]))
            else:
                self.code[at:at + 4] = u32(self.labels[target] - (at + 4))
        return bytes(self.code)


JNE = 0x85
JE = 0x84


def create_thread(a: Asm, routine: str) -> None:
    # CreateThread(NULL, 0, routine, NULL, 0, NULL): pushed last first.
    a.emit(b"\x6a\x00" * 3)
    a.push_label(routine)
    a.emit(b"\x6a\x00" * 2)
    a.call_import("CreateThread")


def build_code() -> bytes:
    a = Asm()
    # ── the first thread ──
    a.emit(b"\x31\xdb")                                   # xor ebx, ebx: the exit code
    create_thread(a, "pong")
    a.emit(b"\xa3" + u32(va(PONG_OFF)))                   # mov [pong], eax
    a.emit(b"\xc7\x05" + u32(va(FLAG_OFF)) + u32(1))      # mov dword [flag], 1
    a.emit(b"\xb9" + u32(SPIN))                           # mov ecx, SPIN
    a.label("spin")
    a.emit(b"\x83\x3d" + u32(va(ANSWER_OFF)) + b"\x00")   # cmp dword [answer], 0
    a.jcc(JNE, "answered")
    a.emit(b"\xf3\x90")                                   # pause
    a.emit(b"\x49")                                       # dec ecx
    a.jcc(JNE, "spin")
    a.emit(b"\x83\xcb\x02")                               # or ebx, 2: no answer
    a.label("answered")
    a.emit(b"\x6a\xff")                                   # push INFINITE
    a.emit(b"\xff\x35" + u32(va(PONG_OFF)))               # push [pong]
    a.call_import("WaitForSingleObject")
    for index in range(WORKERS):
        create_thread(a, "worker")
        a.emit(b"\xa3" + u32(va(HANDLES_OFF + 4 * index)))  # mov [handle], eax
    # WaitForMultipleObjects(WORKERS, handles, TRUE, INFINITE)
    a.emit(b"\x6a\xff\x6a\x01")
    a.emit(b"\x68" + u32(va(HANDLES_OFF)))
    a.emit(b"\x6a" + bytes([WORKERS]))
    a.call_import("WaitForMultipleObjects")
    a.emit(b"\x81\x3d" + u32(va(COUNTER_OFF)) + u32(2 * WORKERS * ITERATIONS))  # cmp [counter], expected
    a.jcc(JE, "counted")
    a.emit(b"\x83\xcb\x01")                               # or ebx, 1: increments lost
    a.label("counted")
    a.emit(b"\x53")                                       # push ebx
    a.call_import("ExitProcess")
    a.emit(b"\xcc")

    # ── pong: waits for the flag, answers ──
    a.label("pong")
    a.emit(b"\x83\x3d" + u32(va(FLAG_OFF)) + b"\x00")     # cmp dword [flag], 0
    a.jcc(JNE, "flagged")
    a.emit(b"\xf3\x90")                                   # pause
    a.emit(b"\xe9")                                       # jmp pong
    a.fixups.append((len(a.code), "pong"))
    a.emit(b"\0\0\0\0")
    a.label("flagged")
    a.emit(b"\xc7\x05" + u32(va(ANSWER_OFF)) + u32(1))    # mov dword [answer], 1
    a.emit(b"\x31\xc0\xc2\x04\x00")                       # xor eax, eax; ret 4

    # ── worker: ITERATIONS rounds of `lock inc` and InterlockedIncrement ──
    a.label("worker")
    a.emit(b"\x56")                                       # push esi
    a.emit(b"\xbe" + u32(ITERATIONS))                     # mov esi, ITERATIONS
    a.label("loop")
    a.emit(b"\xf0\xff\x05" + u32(va(COUNTER_OFF)))        # lock inc dword [counter]
    a.emit(b"\x68" + u32(va(COUNTER_OFF)))                # push &counter
    a.call_import("InterlockedIncrement")
    a.emit(b"\x4e")                                       # dec esi
    a.jcc(JNE, "loop")
    a.emit(b"\x5e")                                       # pop esi
    a.emit(b"\x31\xc0\xc2\x04\x00")                       # xor eax, eax; ret 4
    return a.done()


def build_hint_names() -> tuple[bytes, list[int]]:
    blob = bytearray()
    entries: list[int] = []
    for name in IMPORT_NAMES:
        entries.append(rva(HINT_NAMES_OFF + len(blob)))
        blob += struct.pack("<H", len(entries))
        blob += name.encode("ascii") + b"\0"
        while len(blob) % 2:
            blob += b"\0"
    return bytes(blob), entries


def build_section() -> bytes:
    section = bytearray(SECTION_RAW_SIZE)
    code = build_code()
    assert len(code) <= DATA_OFF - CODE_OFF, len(code)
    section[CODE_OFF:CODE_OFF + len(code)] = code

    hint_names, hint_name_rvas = build_hint_names()
    assert HINT_NAMES_OFF + len(hint_names) <= IAT_OFF and INT_OFF + 4 * len(IMPORT_NAMES) + 4 <= DLL_NAME_OFF
    assert HANDLES_OFF + 4 * WORKERS <= IMPORT_DESC_OFF
    section[HINT_NAMES_OFF:HINT_NAMES_OFF + len(hint_names)] = hint_names

    # IMAGE_IMPORT_DESCRIPTOR for KERNEL32.dll, followed by a null descriptor.
    section[IMPORT_DESC_OFF:IMPORT_DESC_OFF + 20] = struct.pack(
        "<IIIII", rva(INT_OFF), 0, 0, rva(DLL_NAME_OFF), rva(IAT_OFF))
    section[DLL_NAME_OFF:DLL_NAME_OFF + len(b"KERNEL32.dll\0")] = b"KERNEL32.dll\0"
    for index, hint_rva in enumerate(hint_name_rvas):
        section[INT_OFF + index * 4:INT_OFF + index * 4 + 4] = u32(hint_rva)
        section[IAT_OFF + index * 4:IAT_OFF + index * 4 + 4] = u32(hint_rva)
    return bytes(section)


def build_optional_header() -> bytes:
    header = bytearray(0xE0)
    struct.pack_into("<H", header, 0, 0x010B)              # PE32
    struct.pack_into("<I", header, 16, rva(CODE_OFF))      # AddressOfEntryPoint
    struct.pack_into("<I", header, 20, rva(CODE_OFF))      # BaseOfCode
    struct.pack_into("<I", header, 24, rva(DATA_OFF))      # BaseOfData
    struct.pack_into("<I", header, 28, IMAGE_BASE)
    struct.pack_into("<I", header, 32, 0x1000)             # SectionAlignment
    struct.pack_into("<I", header, 36, 0x200)              # FileAlignment
    struct.pack_into("<H", header, 40, 6)                  # OS major
    struct.pack_into("<H", header, 48, 6)                  # subsystem major: Vista
    struct.pack_into("<I", header, 56, SIZE_OF_IMAGE)
    struct.pack_into("<I", header, 60, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, 68, 3)                  # console subsystem
    struct.pack_into("<I", header, 72, 0x00100000)         # stack reserve
    struct.pack_into("<I", header, 76, 0x00001000)         # stack commit
    struct.pack_into("<I", header, 80, 0x00100000)         # heap reserve
    struct.pack_into("<I", header, 84, 0x00001000)         # heap commit
    struct.pack_into("<I", header, 92, 16)                 # data directory count
    struct.pack_into("<II", header, 96 + 8, rva(IMPORT_DESC_OFF), 40)
    return bytes(header)


def build_pe() -> bytes:
    dos = bytearray(PE_OFFSET)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, PE_OFFSET)
    coff = struct.pack("<HHIIIHH", 0x014C, 1, 0, 0, 0, 0x00E0, 0x0102)
    section_header = struct.pack(
        "<8sIIIIIIHHI", b".text\0\0\0", SECTION_RAW_SIZE, SECTION_RVA, SECTION_RAW_SIZE,
        SECTION_RAW_OFFSET, 0, 0, 0, 0,
        0xE0000020,      # code + execute + read + write (its data)
    )
    headers = bytearray(SIZE_OF_HEADERS)
    headers[: len(dos)] = dos
    offset = PE_OFFSET
    headers[offset:offset + 4] = b"PE\0\0"
    offset += 4
    headers[offset:offset + len(coff)] = coff
    offset += len(coff)
    optional = build_optional_header()
    headers[offset:offset + len(optional)] = optional
    offset += len(optional)
    headers[offset:offset + len(section_header)] = section_header
    return bytes(headers) + build_section()


def main() -> None:
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    pe = build_pe()
    OUTPUT.write_bytes(pe)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
