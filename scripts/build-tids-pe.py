#!/usr/bin/env python3
"""Build TIDS.EXE: a 32-bit program for Windows 2000 and later that reads
its process and thread id from its thread block, as NT's own
GetCurrentThreadId and MSVC's runtimes do (`mov eax, fs:[0x24]`), on its
first thread and on a second one (issue #112).

Exit code: 0 when fs:[0x20]/fs:[0x24] match GetCurrentProcessId and
GetCurrentThreadId on both threads; 1 the first thread's id is wrong, 2 its
process id; 3 the second thread's id, 4 the second thread has the first
thread's id there, 5 the second thread's process id.

No cross-compiler is required: the machine code, PE headers and import
table are emitted directly.
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "TIDS.EXE"

IMAGE_BASE = 0x00400000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFFSET = 0x200
SECTION_RAW_SIZE = 0x400
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

# Offsets relative to the .text section.
CODE_OFF = 0x000
THREAD_OFF = 0x0C0
DATA_OFF = 0x180
MAIN_TID_OFF = DATA_OFF
MAIN_PID_OFF = DATA_OFF + 4
EXIT_CODE_OFF = DATA_OFF + 8
IMPORT_DESC_OFF = 0x200
INT_OFF = 0x240
DLL_NAME_OFF = 0x260
HINT_NAMES_OFF = 0x280
IAT_OFF = 0x340

IMPORT_NAMES = [
    "GetCurrentThreadId",
    "GetCurrentProcessId",
    "CreateThread",
    "WaitForSingleObject",
    "GetExitCodeThread",
    "ExitProcess",
]


def rva(section_offset: int) -> int:
    return SECTION_RVA + section_offset


def va(section_offset: int) -> int:
    return IMAGE_BASE + rva(section_offset)


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


class Asm:
    """A few x86 instructions, with forward jumps patched at the end."""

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

    def call_import(self, name: str) -> None:
        self.code += b"\xff\x15" + u32(va(IAT_OFF + 4 * IMPORT_NAMES.index(name)))

    def done(self) -> bytes:
        for at, target in self.fixups:
            self.code[at:at + 4] = u32(self.labels[target] - (at + 4))
        return bytes(self.code)


JNE = 0x85
JE = 0x84


def build_main() -> bytes:
    a = Asm()
    a.call_import("GetCurrentThreadId")
    a.emit(b"\xa3" + u32(va(MAIN_TID_OFF)))           # mov [main_tid], eax
    a.emit(b"\x64\x3b\x05" + u32(0x24))               # cmp eax, fs:[0x24]
    a.jcc(JNE, "bad_tid")
    a.call_import("GetCurrentProcessId")
    a.emit(b"\xa3" + u32(va(MAIN_PID_OFF)))           # mov [main_pid], eax
    a.emit(b"\x64\x3b\x05" + u32(0x20))               # cmp eax, fs:[0x20]
    a.jcc(JNE, "bad_pid")
    # CreateThread(NULL, 0, thread, NULL, 0, NULL)
    a.emit(b"\x6a\x00" * 3)
    a.emit(b"\x68" + u32(va(THREAD_OFF)))
    a.emit(b"\x6a\x00" * 2)
    a.call_import("CreateThread")
    a.emit(b"\x89\xc6")                               # mov esi, eax
    a.emit(b"\x6a\xff\x56")                           # push INFINITE; push esi
    a.call_import("WaitForSingleObject")
    a.emit(b"\x68" + u32(va(EXIT_CODE_OFF)) + b"\x56")  # push &code; push esi
    a.call_import("GetExitCodeThread")
    a.emit(b"\xff\x35" + u32(va(EXIT_CODE_OFF)))      # push [code]
    a.call_import("ExitProcess")
    a.label("bad_tid")
    a.emit(b"\x6a\x01")
    a.call_import("ExitProcess")
    a.label("bad_pid")
    a.emit(b"\x6a\x02")
    a.call_import("ExitProcess")
    return a.done()


def build_thread() -> bytes:
    a = Asm()
    a.call_import("GetCurrentThreadId")
    a.emit(b"\x64\x3b\x05" + u32(0x24))               # cmp eax, fs:[0x24]
    a.jcc(JNE, "bad_tid")
    a.emit(b"\x3b\x05" + u32(va(MAIN_TID_OFF)))        # cmp eax, [main_tid]
    a.jcc(JE, "same_tid")
    a.emit(b"\x64\x8b\x0d" + u32(0x20))               # mov ecx, fs:[0x20]
    a.emit(b"\x3b\x0d" + u32(va(MAIN_PID_OFF)))        # cmp ecx, [main_pid]
    a.jcc(JNE, "bad_pid")
    a.emit(b"\x31\xc0\xc2\x04\x00")                   # xor eax, eax; ret 4
    for name, code in (("bad_tid", 3), ("same_tid", 4), ("bad_pid", 5)):
        a.label(name)
        a.emit(b"\xb8" + u32(code) + b"\xc2\x04\x00")    # mov eax, code; ret 4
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
    main = build_main()
    thread = build_thread()
    assert len(main) <= THREAD_OFF - CODE_OFF and len(thread) <= DATA_OFF - THREAD_OFF
    section[CODE_OFF:CODE_OFF + len(main)] = main
    section[THREAD_OFF:THREAD_OFF + len(thread)] = thread

    hint_names, hint_name_rvas = build_hint_names()
    assert HINT_NAMES_OFF + len(hint_names) <= IAT_OFF and INT_OFF + 4 * len(IMPORT_NAMES) + 4 <= DLL_NAME_OFF
    section[HINT_NAMES_OFF:HINT_NAMES_OFF + len(hint_names)] = hint_names

    # IMAGE_IMPORT_DESCRIPTOR for KERNEL32.dll, followed by a null descriptor.
    descriptor = struct.pack(
        "<IIIII",
        rva(INT_OFF),
        0,
        0,
        rva(DLL_NAME_OFF),
        rva(IAT_OFF),
    )
    section[IMPORT_DESC_OFF:IMPORT_DESC_OFF + 20] = descriptor
    section[IMPORT_DESC_OFF + 20:IMPORT_DESC_OFF + 40] = b"\0" * 20

    section[DLL_NAME_OFF:DLL_NAME_OFF + len(b"KERNEL32.dll\0")] = b"KERNEL32.dll\0"

    for index, hint_rva in enumerate(hint_name_rvas):
        offset = INT_OFF + index * 4
        section[offset:offset + 4] = u32(hint_rva)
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
    struct.pack_into("<H", header, 40, 5)                  # OS major
    struct.pack_into("<H", header, 48, 5)                  # subsystem major: Windows 2000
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

    coff = struct.pack(
        "<HHIIIHH",
        0x014C,          # i386
        1,               # one section
        0,               # timestamp
        0,               # symbol table
        0,               # symbol count
        0x00E0,          # optional header size
        0x0102,          # executable + 32-bit machine
    )

    section_header = struct.pack(
        "<8sIIIIIIHHI",
        b".text\0\0\0",
        SECTION_RAW_SIZE,
        SECTION_RVA,
        SECTION_RAW_SIZE,
        SECTION_RAW_OFFSET,
        0, 0, 0, 0,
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
