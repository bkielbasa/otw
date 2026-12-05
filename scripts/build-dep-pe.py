#!/usr/bin/env python3
"""Build the guests that check data execution prevention (DEP).

Each one VirtualAllocs a page with PAGE_EXECUTE_READWRITE, writes
`mov eax, 0x1234; ret` there and calls it (code in executable memory runs),
then pushes a `ret` on its stack and calls that (data). DEPNX.EXE is marked
NX_COMPAT, so DEP stops it there: it ends with an access violation
(0xC0000005). DEPOLD.EXE is not marked, so it runs on and exits with
0x11234. DEPSET.EXE is not marked either but first calls
SetProcessDEPPolicy(PROCESS_DEP_ENABLE), so DEP comes on mid-run and stops
it at its stack like DEPNX.EXE (#132).
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
GUESTS = Path(__file__).resolve().parents[1] / "binaries" / "guests"
NX = 0
# DEPSET.EXE: turn DEP on first (SetProcessDEPPolicy(1)).
SET_POLICY = False

IMAGE_BASE = 0x00400000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFFSET = 0x200
SECTION_RAW_SIZE = 0x400
SIZE_OF_IMAGE = 0x2000
SIZE_OF_HEADERS = 0x200

# Offsets relative to the .text section.
CODE_OFF = 0x000
MESSAGE_OFF = 0x100
IMPORT_DESC_OFF = 0x200
INT_OFF = 0x240
DLL_NAME_OFF = 0x250
HINT_NAMES_OFF = 0x260
IAT_OFF = 0x2A0
BYTES_WRITTEN_OFF = 0x300

MESSAGE = b"Hello from the OTW Win95 VM!\r\n\0"
MESSAGE_LEN = len(MESSAGE) - 1

IMPORT_NAMES = ["VirtualAlloc", "WriteFile", "ExitProcess"]


def import_names() -> list[str]:
    return IMPORT_NAMES + (["SetProcessDEPPolicy"] if SET_POLICY else [])


def dll_name_off() -> int:
    # Four imports' name table runs past 0x250: the DLL name goes after
    # the address table (the first two guests keep their layout).
    return 0x2E0 if SET_POLICY else DLL_NAME_OFF


def rva(section_offset: int) -> int:
    return SECTION_RVA + section_offset


def va(section_offset: int) -> int:
    return IMAGE_BASE + rva(section_offset)


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


def build_code() -> bytes:
    virtual_alloc_iat = va(IAT_OFF)
    write_file_iat = va(IAT_OFF + 4)
    exit_process_iat = va(IAT_OFF + 8)
    message_va = va(MESSAGE_OFF)
    bytes_written_va = va(BYTES_WRITTEN_OFF)

    code = bytearray()
    if SET_POLICY:
        code += b"\x6a\x01\xff\x15" + u32(va(IAT_OFF + 12))  # SetProcessDEPPolicy(1)
    valloc = virtual_alloc_iat
    code += b"\x6a\x40\x68\x00\x30\x00\x00\x68\x00\x10\x00\x00\x6a\x00"
    code += b"\xff\x15" + u32(valloc)            # VirtualAlloc(0, 4096, commit|reserve, RWX)
    code += b"\xc7\x00\xb8\x34\x12\x00"         # mov dword [eax], mov-eax opcode..
    code += b"\xc6\x40\x04\x00\xc6\x40\x05\xc3" # .. imm hi, ret
    code += b"\xff\xd0"                         # call eax  -> 0x1234
    code += b"\x89\xc3"                         # mov ebx, eax
    code += b"\x68\xc3\xc3\xc3\xc3\x89\xe0\xff\xd0"  # push ret; call esp (stack)
    code += b"\x58"                              # pop eax
    code += b"\x81\xc3\x00\x00\x01\x00"         # add ebx, 0x10000
    code += b"\x53\xff\x15" + u32(exit_process_iat)
    code += b"\xf4"
    return bytes(code)


def build_hint_names() -> tuple[bytes, list[int]]:
    blob = bytearray()
    entries: list[int] = []
    for name in import_names():
        entries.append(rva(HINT_NAMES_OFF + len(blob)))
        blob += struct.pack("<H", len(entries))
        blob += name.encode("ascii") + b"\0"
        while len(blob) % 2:
            blob += b"\0"
    return bytes(blob), entries


def build_section() -> bytes:
    section = bytearray(SECTION_RAW_SIZE)
    code = build_code()
    section[CODE_OFF:CODE_OFF + len(code)] = code
    section[MESSAGE_OFF:MESSAGE_OFF + len(MESSAGE)] = MESSAGE

    hint_names, hint_name_rvas = build_hint_names()
    section[HINT_NAMES_OFF:HINT_NAMES_OFF + len(hint_names)] = hint_names

    # IMAGE_IMPORT_DESCRIPTOR for KERNEL32.dll, followed by a null descriptor.
    descriptor = struct.pack(
        "<IIIII",
        rva(INT_OFF),
        0,
        0,
        rva(dll_name_off()),
        rva(IAT_OFF),
    )
    section[IMPORT_DESC_OFF:IMPORT_DESC_OFF + 20] = descriptor
    section[IMPORT_DESC_OFF + 20:IMPORT_DESC_OFF + 40] = b"\0" * 20

    section[dll_name_off():dll_name_off() + len(b"KERNEL32.dll\0")] = b"KERNEL32.dll\0"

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
    struct.pack_into("<I", header, 24, rva(MESSAGE_OFF))   # BaseOfData
    struct.pack_into("<I", header, 28, IMAGE_BASE)
    struct.pack_into("<I", header, 32, 0x1000)             # SectionAlignment
    struct.pack_into("<I", header, 36, 0x200)              # FileAlignment
    struct.pack_into("<H", header, 40, 4)                  # OS major
    struct.pack_into("<H", header, 48, 4)                  # Image major
    struct.pack_into("<I", header, 56, SIZE_OF_IMAGE)
    struct.pack_into("<I", header, 60, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, 68, 3)                  # console subsystem
    struct.pack_into("<H", header, 70, NX)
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
        0x60000020,      # code + execute + read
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
    global NX, SET_POLICY
    GUESTS.mkdir(parents=True, exist_ok=True)
    for name, flags, set_policy in (("DEPNX.EXE", 0x0100, False), ("DEPOLD.EXE", 0, False), ("DEPSET.EXE", 0, True)):
        NX = flags
        SET_POLICY = set_policy
        pe = build_pe()
        (GUESTS / name).write_bytes(pe)
        print(f"wrote binaries/guests/{name} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
