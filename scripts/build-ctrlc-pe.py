#!/usr/bin/env python3
"""Build CTRLC.EXE: a 32-bit console program exercising Ctrl+C and Ctrl+Break
delivery on a separate thread and interruption of pure CPU busy loops (#48).

Mode is selected by the last non-whitespace character of GetCommandLineA():
  default / '0': writes "READY\\n" to stdout, then spins forever in `jmp $`
                 with zero API calls (expects termination with 0xC000013A).
  '1':           records main thread/process IDs, registers two handlers H1
                 then H2, writes "READY\\n", and spins in a pure memory loop
                 `while (done == 0) {}` with zero API calls. H2 (called first)
                 checks CtrlRoutine thread != main thread and fs:[0x24]/fs:[0x20],
                 sets order=1 and returns FALSE; H1 (called second) checks
                 same CtrlRoutine thread and order==1, sets done=1 and returns
                 TRUE; main loop wakes and exits with 0 (or diagnostic code).
  '2':           registers a handler that verifies thread != main thread,
                 writes "RAN\\n" to stdout, and returns FALSE; main thread
                 writes "READY\\n" and spins in `jmp $` (expects 0xC000013A).
  '3':           calls SetConsoleCtrlHandler(NULL, TRUE) to ignore Ctrl+C,
                 writes "READY\\n", and spins in `jmp $` (Ctrl+C must be
                 ignored; Ctrl+Break must terminate with 0xC000013A).
  '4':           registers a handler H4 that sets order=1 and then waits
                 (WaitForSingleObject, INFINITE) for an event the main
                 thread sets once it sees order=1; main writes "READY\\n"
                 and polls with Sleep(1), so the event arrives inside one of
                 its calls. H4 checks the event was really set (main sets
                 signalled=1 first: exit code 43 if not), sets done=1 and
                 returns TRUE; main exits with 0. The handler waits for the thread it interrupted: it
                 must come off the CPU in its wait (#245).

No cross-compiler is required: machine code, PE headers, and imports are
emitted directly.
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "CTRLC.EXE"

IMAGE_BASE = 0x00400000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFFSET = 0x200
SECTION_RAW_SIZE = 0xA00
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

CODE_OFF = 0x000
H2_OFF = 0x180
H1_OFF = 0x2A0
HFALSE_OFF = 0x3C0
MODE4_OFF = 0x700
H4_OFF = 0x800

DATA_OFF = 0x480
MAIN_TID_OFF = DATA_OFF + 0x00
MAIN_PID_OFF = DATA_OFF + 0x04
H2_TID_OFF = DATA_OFF + 0x08
ORDER_OFF = DATA_OFF + 0x0C
DONE_OFF = DATA_OFF + 0x10
ERR_OFF = DATA_OFF + 0x14
WRITTEN_OFF = DATA_OFF + 0x18
READY_MSG_OFF = DATA_OFF + 0x20
RAN_MSG_OFF = DATA_OFF + 0x28
EVENT_OFF = DATA_OFF + 0x30
SIGNALLED_OFF = DATA_OFF + 0x34

IMPORT_DESC_OFF = 0x500
INT_OFF = 0x530
DLL_NAME_OFF = 0x560
HINT_NAMES_OFF = 0x580
IAT_OFF = 0x680

IMPORT_NAMES = [
    "GetCommandLineA",
    "GetStdHandle",
    "WriteFile",
    "GetCurrentThreadId",
    "GetCurrentProcessId",
    "SetConsoleCtrlHandler",
    "ExitProcess",
    "CreateEventA",
    "SetEvent",
    "WaitForSingleObject",
    "Sleep",
]

JE = 0x84
JNE = 0x85
JBE = 0x86


def rva(section_offset: int) -> int:
    return SECTION_RVA + section_offset


def va(section_offset: int) -> int:
    return IMAGE_BASE + rva(section_offset)


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


class Asm:
    def __init__(self) -> None:
        self.code = bytearray()
        self.labels: dict[str, int] = {}
        self.fixups: list[tuple[int, str]] = []

    def emit(self, data: bytes) -> None:
        self.code += data

    def label(self, name: str) -> None:
        self.labels[name] = len(self.code)

    def jcc(self, opcode: int, target: str) -> None:
        self.code += bytes([0x0F, opcode])
        self.fixups.append((len(self.code), target))
        self.code += b"\0\0\0\0"

    def jmp(self, target: str) -> None:
        self.code += b"\xe9"
        self.fixups.append((len(self.code), target))
        self.code += b"\0\0\0\0"

    def call_import(self, name: str) -> None:
        self.code += b"\xff\x15" + u32(va(IAT_OFF + 4 * IMPORT_NAMES.index(name)))

    def done(self) -> bytes:
        for at, target in self.fixups:
            self.code[at : at + 4] = u32(self.labels[target] - (at + 4))
        return bytes(self.code)


def emit_write_stdout(a: Asm, buf_va: int, length: int) -> None:
    a.emit(b"\x6a\xf5")  # push -11 (STD_OUTPUT_HANDLE)
    a.call_import("GetStdHandle")
    a.emit(b"\x6a\x00")  # lpOverlapped = NULL
    a.emit(b"\x68" + u32(va(WRITTEN_OFF)))  # &written
    a.emit(b"\x6a" + bytes([length]))  # len
    a.emit(b"\x68" + u32(buf_va))  # buf
    a.emit(b"\x50")  # hStdOut
    a.call_import("WriteFile")


def build_main() -> bytes:
    a = Asm()
    a.call_import("GetCurrentThreadId")
    a.emit(b"\xa3" + u32(va(MAIN_TID_OFF)))  # mov [main_tid], eax
    a.call_import("GetCurrentProcessId")
    a.emit(b"\xa3" + u32(va(MAIN_PID_OFF)))  # mov [main_pid], eax

    # Find last non-whitespace byte of GetCommandLineA() in bl.
    a.call_import("GetCommandLineA")
    a.emit(b"\xb3\x30")  # mov bl, '0'
    a.label("scan")
    a.emit(b"\x8a\x08")  # mov cl, [eax]
    a.emit(b"\x84\xc9")  # test cl, cl
    a.jcc(JE, "scanned")
    a.emit(b"\x80\xf9\x20")  # cmp cl, 0x20
    a.jcc(JBE, "next")
    a.emit(b"\x88\xcb")  # mov bl, cl
    a.label("next")
    a.emit(b"\x40")  # inc eax
    a.jmp("scan")

    a.label("scanned")
    a.emit(b"\x80\xfb\x31")  # cmp bl, '1'
    a.jcc(JE, "mode1")
    a.emit(b"\x80\xfb\x32")  # cmp bl, '2'
    a.jcc(JE, "mode2")
    a.emit(b"\x80\xfb\x33")  # cmp bl, '3'
    a.jcc(JE, "mode3")
    a.emit(b"\x80\xfb\x34")  # cmp bl, '4'
    a.jcc(JE, "mode4")

    # Mode '0': ready + infinite spin with zero API calls.
    emit_write_stdout(a, va(READY_MSG_OFF), 6)
    a.label("spin0")
    a.jmp("spin0")

    # Mode '1': register H1 then H2, ready, spin on [done], exit([err]).
    a.label("mode1")
    a.emit(b"\x6a\x01\x68" + u32(va(H1_OFF)))  # push TRUE; push H1
    a.call_import("SetConsoleCtrlHandler")
    a.emit(b"\x6a\x01\x68" + u32(va(H2_OFF)))  # push TRUE; push H2
    a.call_import("SetConsoleCtrlHandler")
    emit_write_stdout(a, va(READY_MSG_OFF), 6)
    a.label("spin1")
    a.emit(b"\x83\x3d" + u32(va(DONE_OFF)) + b"\x00")  # cmp dword ptr [done], 0
    a.jcc(JE, "spin1")
    a.emit(b"\xff\x35" + u32(va(ERR_OFF)))  # push dword ptr [err]
    a.call_import("ExitProcess")

    # Mode '2': register HFALSE, ready, infinite spin.
    a.label("mode2")
    a.emit(b"\x6a\x01\x68" + u32(va(HFALSE_OFF)))  # push TRUE; push HFALSE
    a.call_import("SetConsoleCtrlHandler")
    emit_write_stdout(a, va(READY_MSG_OFF), 6)
    a.label("spin2")
    a.jmp("spin2")

    # Mode '3': SetConsoleCtrlHandler(NULL, TRUE), ready, infinite spin.
    a.label("mode3")
    a.emit(b"\x6a\x01\x6a\x00")  # push TRUE; push NULL
    a.call_import("SetConsoleCtrlHandler")
    emit_write_stdout(a, va(READY_MSG_OFF), 6)
    a.label("spin3")
    a.jmp("spin3")

    # Mode '4': in its own block (build_mode4).
    a.label("mode4")
    a.emit(b"\xb8" + u32(va(MODE4_OFF)) + b"\xff\xe0")  # mov eax, mode4; jmp eax

    return a.done()


def build_mode4() -> bytes:
    a = Asm()
    # event = CreateEventA(NULL, TRUE, FALSE, NULL)
    a.emit(b"\x6a\x00\x6a\x00\x6a\x01\x6a\x00")
    a.call_import("CreateEventA")
    a.emit(b"\xa3" + u32(va(EVENT_OFF)))  # mov [event], eax
    a.emit(b"\x6a\x01\x68" + u32(va(H4_OFF)))  # push TRUE; push H4
    a.call_import("SetConsoleCtrlHandler")
    emit_write_stdout(a, va(READY_MSG_OFF), 6)
    # Until the handler runs: Sleep(1) (the event comes in such a call).
    a.label("wait_order")
    a.emit(b"\x6a\x01")
    a.call_import("Sleep")
    a.emit(b"\x83\x3d" + u32(va(ORDER_OFF)) + b"\x00")  # cmp dword ptr [order], 0
    a.jcc(JE, "wait_order")
    # The handler waits for this.
    a.emit(b"\xc7\x05" + u32(va(SIGNALLED_OFF)) + u32(1))  # mov dword ptr [signalled], 1
    a.emit(b"\xff\x35" + u32(va(EVENT_OFF)))  # push dword ptr [event]
    a.call_import("SetEvent")
    a.label("wait_done")
    a.emit(b"\x6a\x01")
    a.call_import("Sleep")
    a.emit(b"\x83\x3d" + u32(va(DONE_OFF)) + b"\x00")  # cmp dword ptr [done], 0
    a.jcc(JE, "wait_done")
    a.emit(b"\xff\x35" + u32(va(ERR_OFF)))  # push dword ptr [err]
    a.call_import("ExitProcess")
    return a.done()


def build_h4() -> bytes:
    a = Asm()
    a.call_import("GetCurrentThreadId")
    a.emit(b"\x3b\x05" + u32(va(MAIN_TID_OFF)))  # cmp eax, [main_tid]
    a.jcc(JE, "fail_same_tid")
    a.emit(b"\xc7\x05" + u32(va(ORDER_OFF)) + u32(1))  # mov dword ptr [order], 1
    # WaitForSingleObject(event, INFINITE): set by the main thread.
    a.emit(b"\x6a\xff\xff\x35" + u32(va(EVENT_OFF)))  # push -1; push dword ptr [event]
    a.call_import("WaitForSingleObject")
    a.emit(b"\x85\xc0")  # test eax, eax (WAIT_OBJECT_0)
    a.jcc(JNE, "fail_wait")
    # Really set: a wait that "succeeded" because nothing else could run
    # (the main thread under this one) ends before it.
    a.emit(b"\x83\x3d" + u32(va(SIGNALLED_OFF)) + b"\x00")  # cmp dword ptr [signalled], 0
    a.jcc(JE, "fail_early")
    a.emit(b"\xc7\x05" + u32(va(DONE_OFF)) + u32(1))  # mov dword ptr [done], 1
    a.emit(b"\xb8" + u32(1) + b"\xc2\x04\x00")  # mov eax, 1 (TRUE); ret 4
    for name, code in (("fail_same_tid", 41), ("fail_wait", 42), ("fail_early", 43)):
        a.label(name)
        a.emit(b"\xc7\x05" + u32(va(ERR_OFF)) + u32(code))
        a.emit(b"\xc7\x05" + u32(va(ORDER_OFF)) + u32(1))
        a.emit(b"\xc7\x05" + u32(va(DONE_OFF)) + u32(1))
        a.emit(b"\xb8" + u32(1) + b"\xc2\x04\x00")
    return a.done()


def build_h2() -> bytes:
    a = Asm()
    a.emit(b"\x83\x7c\x24\x04\x00")  # cmp dword ptr [esp+4], 0 (CTRL_C_EVENT)
    a.jcc(JNE, "fail_type")
    a.call_import("GetCurrentThreadId")
    a.emit(b"\x64\x3b\x05" + u32(0x24))  # cmp eax, fs:[0x24]
    a.jcc(JNE, "fail_teb_tid")
    a.emit(b"\x3b\x05" + u32(va(MAIN_TID_OFF)))  # cmp eax, [main_tid]
    a.jcc(JE, "fail_same_tid")
    a.emit(b"\xa3" + u32(va(H2_TID_OFF)))  # mov [h2_tid], eax
    a.emit(b"\x64\x8b\x0d" + u32(0x20))  # mov ecx, fs:[0x20]
    a.emit(b"\x3b\x0d" + u32(va(MAIN_PID_OFF)))  # cmp ecx, [main_pid]
    a.jcc(JNE, "fail_pid")
    a.emit(b"\x83\x3d" + u32(va(ORDER_OFF)) + b"\x00")  # cmp dword ptr [order], 0
    a.jcc(JNE, "fail_order")
    a.emit(b"\xc7\x05" + u32(va(ORDER_OFF)) + u32(1))  # mov dword ptr [order], 1
    a.emit(b"\x31\xc0\xc2\x04\x00")  # xor eax, eax (FALSE); ret 4
    for name, code in (
        ("fail_type", 11),
        ("fail_teb_tid", 12),
        ("fail_same_tid", 13),
        ("fail_pid", 14),
        ("fail_order", 15),
    ):
        a.label(name)
        a.emit(b"\xc7\x05" + u32(va(ERR_OFF)) + u32(code))
        a.emit(b"\xc7\x05" + u32(va(DONE_OFF)) + u32(1))
        a.emit(b"\xb8" + u32(1) + b"\xc2\x04\x00")
    return a.done()


def build_h1() -> bytes:
    a = Asm()
    a.emit(b"\x83\x7c\x24\x04\x00")  # cmp dword ptr [esp+4], 0 (CTRL_C_EVENT)
    a.jcc(JNE, "fail_type")
    a.call_import("GetCurrentThreadId")
    a.emit(b"\x64\x3b\x05" + u32(0x24))  # cmp eax, fs:[0x24]
    a.jcc(JNE, "fail_teb_tid")
    a.emit(b"\x3b\x05" + u32(va(MAIN_TID_OFF)))  # cmp eax, [main_tid]
    a.jcc(JE, "fail_same_tid")
    a.emit(b"\x3b\x05" + u32(va(H2_TID_OFF)))  # cmp eax, [h2_tid]
    a.jcc(JNE, "fail_diff_ctrl_tid")
    a.emit(b"\x83\x3d" + u32(va(ORDER_OFF)) + b"\x01")  # cmp dword ptr [order], 1
    a.jcc(JNE, "fail_order")
    a.emit(b"\xc7\x05" + u32(va(DONE_OFF)) + u32(1))  # mov dword ptr [done], 1
    a.emit(b"\xb8" + u32(1) + b"\xc2\x04\x00")  # mov eax, 1 (TRUE); ret 4
    for name, code in (
        ("fail_type", 21),
        ("fail_teb_tid", 22),
        ("fail_same_tid", 23),
        ("fail_diff_ctrl_tid", 24),
        ("fail_order", 25),
    ):
        a.label(name)
        a.emit(b"\xc7\x05" + u32(va(ERR_OFF)) + u32(code))
        a.emit(b"\xc7\x05" + u32(va(DONE_OFF)) + u32(1))
        a.emit(b"\xb8" + u32(1) + b"\xc2\x04\x00")
    return a.done()


def build_hfalse() -> bytes:
    a = Asm()
    a.call_import("GetCurrentThreadId")
    a.emit(b"\x3b\x05" + u32(va(MAIN_TID_OFF)))  # cmp eax, [main_tid]
    a.jcc(JE, "same_tid")
    emit_write_stdout(a, va(RAN_MSG_OFF), 4)
    a.emit(b"\x31\xc0\xc2\x04\x00")  # xor eax, eax (FALSE); ret 4
    a.label("same_tid")
    a.emit(b"\x6a\x63")  # push 99
    a.call_import("ExitProcess")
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
    h2 = build_h2()
    h1 = build_h1()
    hfalse = build_hfalse()
    mode4 = build_mode4()
    h4 = build_h4()
    assert len(main) <= H2_OFF - CODE_OFF, len(main)
    assert len(h2) <= H1_OFF - H2_OFF, len(h2)
    assert len(h1) <= HFALSE_OFF - H1_OFF, len(h1)
    assert len(hfalse) <= DATA_OFF - HFALSE_OFF, len(hfalse)
    assert IAT_OFF + 4 * len(IMPORT_NAMES) + 4 <= MODE4_OFF
    assert len(mode4) <= H4_OFF - MODE4_OFF, len(mode4)
    assert H4_OFF + len(h4) <= SECTION_RAW_SIZE, len(h4)

    section[CODE_OFF : CODE_OFF + len(main)] = main
    section[H2_OFF : H2_OFF + len(h2)] = h2
    section[H1_OFF : H1_OFF + len(h1)] = h1
    section[HFALSE_OFF : HFALSE_OFF + len(hfalse)] = hfalse
    section[MODE4_OFF : MODE4_OFF + len(mode4)] = mode4
    section[H4_OFF : H4_OFF + len(h4)] = h4

    section[READY_MSG_OFF : READY_MSG_OFF + 6] = b"READY\n"
    section[RAN_MSG_OFF : RAN_MSG_OFF + 4] = b"RAN\n"

    hint_names, hint_name_rvas = build_hint_names()
    assert HINT_NAMES_OFF + len(hint_names) <= IAT_OFF
    assert INT_OFF + 4 * len(IMPORT_NAMES) + 4 <= DLL_NAME_OFF
    section[HINT_NAMES_OFF : HINT_NAMES_OFF + len(hint_names)] = hint_names

    descriptor = struct.pack(
        "<IIIII",
        rva(INT_OFF),
        0,
        0,
        rva(DLL_NAME_OFF),
        rva(IAT_OFF),
    )
    section[IMPORT_DESC_OFF : IMPORT_DESC_OFF + 20] = descriptor
    section[IMPORT_DESC_OFF + 20 : IMPORT_DESC_OFF + 40] = b"\0" * 20
    section[DLL_NAME_OFF : DLL_NAME_OFF + len(b"KERNEL32.dll\0")] = b"KERNEL32.dll\0"

    for index, hint_rva in enumerate(hint_name_rvas):
        offset = INT_OFF + index * 4
        section[offset : offset + 4] = u32(hint_rva)
        section[IAT_OFF + index * 4 : IAT_OFF + index * 4 + 4] = u32(hint_rva)

    return bytes(section)


def build_optional_header() -> bytes:
    header = bytearray(0xE0)
    struct.pack_into("<H", header, 0, 0x010B)  # PE32
    struct.pack_into("<I", header, 16, rva(CODE_OFF))  # AddressOfEntryPoint
    struct.pack_into("<I", header, 20, rva(CODE_OFF))  # BaseOfCode
    struct.pack_into("<I", header, 24, rva(DATA_OFF))  # BaseOfData
    struct.pack_into("<I", header, 28, IMAGE_BASE)
    struct.pack_into("<I", header, 32, 0x1000)  # SectionAlignment
    struct.pack_into("<I", header, 36, 0x200)  # FileAlignment
    struct.pack_into("<H", header, 40, 5)  # OS major
    struct.pack_into("<H", header, 48, 5)  # Subsystem major (Win2k+)
    struct.pack_into("<I", header, 56, SIZE_OF_IMAGE)
    struct.pack_into("<I", header, 60, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, 68, 3)  # IMAGE_SUBSYSTEM_WINDOWS_CUI
    struct.pack_into("<I", header, 72, 0x00100000)  # StackReserve
    struct.pack_into("<I", header, 76, 0x00001000)  # StackCommit
    struct.pack_into("<I", header, 80, 0x00100000)  # HeapReserve
    struct.pack_into("<I", header, 84, 0x00001000)  # HeapCommit
    struct.pack_into("<I", header, 92, 16)  # NumberOfRvaAndSizes
    struct.pack_into("<II", header, 96 + 8, rva(IMPORT_DESC_OFF), 40)
    return bytes(header)


def build_pe() -> bytes:
    dos = bytearray(PE_OFFSET)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, PE_OFFSET)

    coff = struct.pack(
        "<HHIIIHH",
        0x014C,  # i386
        1,  # NumberOfSections
        0,
        0,
        0,
        0x00E0,  # SizeOfOptionalHeader
        0x0102,  # EXECUTABLE_IMAGE | 32BIT_MACHINE
    )

    section_header = struct.pack(
        "<8sIIIIIIHHI",
        b".text\0\0\0",
        SECTION_RAW_SIZE,
        SECTION_RVA,
        SECTION_RAW_SIZE,
        SECTION_RAW_OFFSET,
        0,
        0,
        0,
        0,
        0xE0000020,  # CNT_CODE | MEM_EXECUTE | MEM_READ | MEM_WRITE
    )

    headers = bytearray(SIZE_OF_HEADERS)
    headers[: len(dos)] = dos
    offset = PE_OFFSET
    headers[offset : offset + 4] = b"PE\0\0"
    offset += 4
    headers[offset : offset + len(coff)] = coff
    offset += len(coff)
    optional = build_optional_header()
    headers[offset : offset + len(optional)] = optional
    offset += len(optional)
    headers[offset : offset + len(section_header)] = section_header

    return bytes(headers) + build_section()


def main() -> None:
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    pe = build_pe()
    OUTPUT.write_bytes(pe)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
