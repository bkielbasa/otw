#!/usr/bin/env python3
"""Build ENDSESS.EXE: a Win32 guest for the end of the session.

It shows a window ("Session test") and runs a message loop. To
WM_QUERYENDSESSION it answers TRUE, or FALSE when its command line has
"/refuse" (a program with unsaved work). On WM_ENDSESSION it appends a
line to C:\\Users\\Public\\ENDSESS.TXT (where anyone may write): "ended" when the session ends (wParam TRUE),
"goes on" when it does not -- what the tests and a VM run look for.
"""

from pathlib import Path
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "ENDSESS.EXE"
IMAGE_BASE = 0x400000
TEXT_VA = 0x401000

ASM = r"""
.intel_syntax noprefix
.set BASE, 0x400000
.text
.globl start
start:
    # Refuse when the command line has "/refuse" (a '/' then an 'r').
    call dword ptr [iat_GetCommandLineA]
scan:
    mov cl, [eax]
    test cl, cl
    jz scanned
    cmp cl, '/'
    jne next
    cmp byte ptr [eax+1], 'r'
    jne next
    mov dword ptr [refuse], 1
next:
    inc eax
    jmp scan
scanned:
    push 0
    call dword ptr [iat_GetModuleHandleA]
    mov [wc_instance], eax
    push offset wndclass
    call dword ptr [iat_RegisterClassA]
    push 0                          # lpParam
    push dword ptr [wc_instance]    # hInstance
    push 0                          # hMenu
    push 0                          # hWndParent
    push 120                        # height
    push 260                        # width
    push 80                         # y
    push 80                         # x
    push 0x10CF0000                 # WS_OVERLAPPEDWINDOW | WS_VISIBLE
    push offset title
    push offset class_name
    push 0                          # dwExStyle
    call dword ptr [iat_CreateWindowExA]
message_loop:
    push 0
    push 0
    push 0
    push offset msg
    call dword ptr [iat_GetMessageA]
    test eax, eax
    jz done
    push offset msg
    call dword ptr [iat_TranslateMessage]
    push offset msg
    call dword ptr [iat_DispatchMessageA]
    jmp message_loop
done:
    push 0
    call dword ptr [iat_ExitProcess]

# LRESULT WndProc(hwnd, msg, wparam, lparam)
wndproc:
    mov eax, [esp+8]
    cmp eax, 0x11                   # WM_QUERYENDSESSION
    je query
    cmp eax, 0x16                   # WM_ENDSESSION
    je end_session
    cmp eax, 0x02                   # WM_DESTROY
    je destroy
    jmp dword ptr [iat_DefWindowProcA]
query:
    mov eax, 1
    sub eax, [refuse]
    ret 16
end_session:
    mov ecx, offset ended
    mov edx, 7
    cmp dword ptr [esp+12], 0
    jne log
    mov ecx, offset goes_on
    mov edx, 9
log:
    mov [line], ecx
    mov [line_length], edx
    push 0                          # hTemplateFile
    push 0x80                       # FILE_ATTRIBUTE_NORMAL
    push 4                          # OPEN_ALWAYS
    push 0                          # security
    push 3                          # share read and write
    push 0x40000000                 # GENERIC_WRITE
    push offset file_name
    call dword ptr [iat_CreateFileA]
    cmp eax, -1
    je logged
    mov [file], eax
    push 2                          # FILE_END
    push 0
    push 0
    push eax
    call dword ptr [iat_SetFilePointer]
    push 0
    push offset written
    push dword ptr [line_length]
    push dword ptr [line]
    push dword ptr [file]
    call dword ptr [iat_WriteFile]
    push dword ptr [file]
    call dword ptr [iat_CloseHandle]
logged:
    xor eax, eax
    ret 16
destroy:
    push 0
    call dword ptr [iat_PostQuitMessage]
    xor eax, eax
    ret 16

.data
.align 4
wndclass:
    .long 3, wndproc, 0, 0          # CS_HREDRAW | CS_VREDRAW
wc_instance: .long 0
    .long 0, 0, 6, 0, class_name    # COLOR_WINDOW + 1
msg: .fill 28, 1, 0
refuse: .long 0
file: .long 0
written: .long 0
line: .long 0
line_length: .long 0
class_name: .asciz "OTWEndSession"
title: .asciz "Session test"
file_name: .asciz "C:\\Users\\Public\\ENDSESS.TXT"
ended: .ascii "ended\r\n"
goes_on: .ascii "goes on\r\n"

# ---- imports ----
.align 4
.globl idesc
idesc:
    .long kernel_int - BASE, 0, 0, kernel_name - BASE, kernel_iat - BASE
    .long user_int - BASE, 0, 0, user_name - BASE, user_iat - BASE
    .long 0, 0, 0, 0, 0
kernel_int: .long hn_module - BASE, hn_exit - BASE, hn_cmdline - BASE, hn_createfile - BASE, hn_pointer - BASE, hn_write - BASE, hn_close - BASE, 0
kernel_iat:
iat_GetModuleHandleA: .long hn_module - BASE
iat_ExitProcess: .long hn_exit - BASE
iat_GetCommandLineA: .long hn_cmdline - BASE
iat_CreateFileA: .long hn_createfile - BASE
iat_SetFilePointer: .long hn_pointer - BASE
iat_WriteFile: .long hn_write - BASE
iat_CloseHandle: .long hn_close - BASE
    .long 0
user_int: .long hn_register - BASE, hn_create - BASE, hn_get - BASE, hn_translate - BASE, hn_dispatch - BASE, hn_default - BASE, hn_quit - BASE, 0
user_iat:
iat_RegisterClassA: .long hn_register - BASE
iat_CreateWindowExA: .long hn_create - BASE
iat_GetMessageA: .long hn_get - BASE
iat_TranslateMessage: .long hn_translate - BASE
iat_DispatchMessageA: .long hn_dispatch - BASE
iat_DefWindowProcA: .long hn_default - BASE
iat_PostQuitMessage: .long hn_quit - BASE
    .long 0
.align 2
hn_module: .short 0
    .asciz "GetModuleHandleA"
.align 2
hn_exit: .short 0
    .asciz "ExitProcess"
.align 2
hn_cmdline: .short 0
    .asciz "GetCommandLineA"
.align 2
hn_createfile: .short 0
    .asciz "CreateFileA"
.align 2
hn_pointer: .short 0
    .asciz "SetFilePointer"
.align 2
hn_write: .short 0
    .asciz "WriteFile"
.align 2
hn_close: .short 0
    .asciz "CloseHandle"
.align 2
hn_register: .short 0
    .asciz "RegisterClassA"
.align 2
hn_create: .short 0
    .asciz "CreateWindowExA"
.align 2
hn_get: .short 0
    .asciz "GetMessageA"
.align 2
hn_translate: .short 0
    .asciz "TranslateMessage"
.align 2
hn_dispatch: .short 0
    .asciz "DispatchMessageA"
.align 2
hn_default: .short 0
    .asciz "DefWindowProcA"
.align 2
hn_quit: .short 0
    .asciz "PostQuitMessage"
kernel_name: .asciz "KERNEL32.dll"
user_name: .asciz "USER32.dll"
.globl image_end
image_end:
"""


def assemble():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "endsess.s").write_text(ASM)
        subprocess.run(["as", "--32", "-o", tmp / "endsess.o", tmp / "endsess.s"], check=True)
        script = tmp / "link.ld"
        script.write_text(
            "SECTIONS { . = 0x%x; .text : { *(.text) *(.data) } /DISCARD/ : { *(*) } }\n" % TEXT_VA
        )
        subprocess.run(["ld", "-m", "elf_i386", "-T", script, "-e", "start", "-o", tmp / "endsess.elf", tmp / "endsess.o"], check=True)
        subprocess.run(["objcopy", "-O", "binary", "-j", ".text", tmp / "endsess.elf", tmp / "endsess.bin"], check=True)
        symbols = {}
        for line in subprocess.run(["nm", tmp / "endsess.elf"], capture_output=True, text=True, check=True).stdout.splitlines():
            parts = line.split()
            if len(parts) == 3:
                symbols[parts[2]] = int(parts[0], 16)
        return (tmp / "endsess.bin").read_bytes(), symbols


def build():
    code, symbols = assemble()
    raw_size = (len(code) + 0x1FF) & ~0x1FF
    virtual_size = (len(code) + 0xFFF) & ~0xFFF
    size_of_image = 0x1000 + virtual_size
    pe_offset = 0x80
    headers = bytearray(0x200)
    headers[0:2] = b"MZ"
    struct.pack_into("<I", headers, 0x3C, pe_offset)
    struct.pack_into("<4sHHIIIHH", headers, pe_offset, b"PE\0\0", 0x14C, 1, 0, 0, 0, 0xE0, 0x0103)
    opt = pe_offset + 24
    struct.pack_into(
        "<HBBIIIIIIIIIHHHHHHIIIIHHIIIIII",
        headers,
        opt,
        0x10B, 1, 0,
        raw_size, 0, 0,
        symbols["start"] - IMAGE_BASE,
        0x1000, 0x1000,
        IMAGE_BASE, 0x1000, 0x200,
        4, 0, 0, 0, 4, 0,
        0,
        size_of_image, 0x200, 0,
        2, 0,
        0x100000, 0x1000, 0x100000, 0x1000, 0, 16,
    )
    directories = opt + 96
    struct.pack_into("<II", headers, directories + 8, symbols["idesc"] - IMAGE_BASE, 40)
    section = opt + 0xE0
    struct.pack_into("<8sIIIIIIHHI", headers, section, b".text", virtual_size, 0x1000, raw_size, 0x200, 0, 0, 0, 0, 0xE0000060)
    image = bytes(headers) + code + b"\0" * (raw_size - len(code))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_bytes(image)
    print(f"wrote {OUTPUT} ({len(image)} bytes)")


if __name__ == "__main__":
    build()
