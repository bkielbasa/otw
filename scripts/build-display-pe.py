#!/usr/bin/env python3
"""Build DISPLAY.EXE: a Win32 guest that looks at and changes the screen
mode, for trying EnumDisplaySettings, ChangeDisplaySettings,
GetSystemMetrics and WM_DISPLAYCHANGE on a real display.

It counts the modes EnumDisplaySettingsA lists and opens a window whose
title says: the number of modes, GetSystemMetrics(SM_CXSCREEN/CYSCREEN),
the last ChangeDisplaySettingsA answer, and how many WM_DISPLAYCHANGE
messages came (with the size the last one gave). Keys: 1 asks for
1024x768, 2 for 1280x1024, 3 for 640x400 (no such mode: -2,
DISP_CHANGE_BADMODE), 0 goes back to the registry's mode (NULL).
"""

from pathlib import Path
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "DISPLAY.EXE"
IMAGE_BASE = 0x400000
TEXT_VA = 0x401000

ASM = r"""
.intel_syntax noprefix
.set BASE, 0x400000
.text
.globl start
start:
    push 0
    call dword ptr [iat_GetModuleHandleA]
    mov [wc_instance], eax
    push offset wndclass
    call dword ptr [iat_RegisterClassA]
    xor ebx, ebx
count_modes:
    mov word ptr [dm + 36], 156
    push offset dm
    push ebx
    push 0
    call dword ptr [iat_EnumDisplaySettingsA]
    test eax, eax
    jz counted
    inc ebx
    jmp count_modes
counted:
    mov [modes], ebx
    push 0                          # lpParam
    push dword ptr [wc_instance]
    push 0                          # hMenu
    push 0                          # parent
    push 200                        # height
    push 720                        # width
    push 120                        # y
    push 120                        # x
    push 0x10CF0000                 # WS_OVERLAPPEDWINDOW | WS_VISIBLE
    push offset title
    push offset class_name
    push 0
    call dword ptr [iat_CreateWindowExA]
    mov [hwnd], eax
    call update_title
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

# The title: modes, screen size, last answer, WM_DISPLAYCHANGE count and size.
update_title:
    push dword ptr [dc_h]
    push dword ptr [dc_w]
    push dword ptr [dc_count]
    push dword ptr [result]
    push 1                          # SM_CYSCREEN
    call dword ptr [iat_GetSystemMetrics]
    push eax
    push 0                          # SM_CXSCREEN
    call dword ptr [iat_GetSystemMetrics]
    push eax
    push dword ptr [modes]
    push offset fmt
    push offset buf
    call dword ptr [iat_wsprintfA]
    add esp, 36
    push offset buf
    push dword ptr [hwnd]
    call dword ptr [iat_SetWindowTextA]
    ret

# eax: width, edx: height
set_mode:
    mov word ptr [dm + 36], 156
    mov dword ptr [dm + 40], 0x180000   # DM_PELSWIDTH | DM_PELSHEIGHT
    mov [dm + 108], eax
    mov [dm + 112], edx
    push 0
    push offset dm
    call dword ptr [iat_ChangeDisplaySettingsA]
    mov [result], eax
    call update_title
    ret

# LRESULT WndProc(hwnd, msg, wparam, lparam)
wndproc:
    mov eax, [esp + 8]
    cmp eax, 0x7E                   # WM_DISPLAYCHANGE
    je on_display
    cmp eax, 0x102                  # WM_CHAR
    je on_char
    cmp eax, 2                      # WM_DESTROY
    je on_destroy
    jmp dword ptr [iat_DefWindowProcA]
on_display:
    inc dword ptr [dc_count]
    mov eax, [esp + 16]
    movzx edx, ax
    mov [dc_w], edx
    shr eax, 16
    mov [dc_h], eax
    call update_title
    xor eax, eax
    ret 16
on_char:
    mov eax, [esp + 12]
    cmp eax, 0x31
    jne not_one
    mov eax, 1024
    mov edx, 768
    call set_mode
    jmp handled
not_one:
    cmp eax, 0x32
    jne not_two
    mov eax, 1280
    mov edx, 1024
    call set_mode
    jmp handled
not_two:
    cmp eax, 0x33
    jne not_three
    mov eax, 640
    mov edx, 400
    call set_mode
    jmp handled
not_three:
    cmp eax, 0x30
    jne handled
    push 0
    push 0
    call dword ptr [iat_ChangeDisplaySettingsA]
    mov [result], eax
    call update_title
handled:
    xor eax, eax
    ret 16
on_destroy:
    push 0
    call dword ptr [iat_PostQuitMessage]
    xor eax, eax
    ret 16

.data
.align 4
wndclass:
    .long 3, wndproc, 0, 0          # CS_HREDRAW | CS_VREDRAW
wc_instance: .long 0
    .long 0, 0, 6, 0, class_name     # COLOR_WINDOW + 1
msg: .fill 28, 1, 0
hwnd: .long 0
modes: .long 0
result: .long 0
dc_count: .long 0
dc_w: .long 0
dc_h: .long 0
dm: .fill 160, 1, 0
buf: .fill 160, 1, 0
fmt: .asciz "modes %d screen %dx%d change %d displaychange %d (%dx%d)"
class_name: .asciz "OTWDisplay"
title: .asciz "Display test"

# ---- imports ----
.align 4
.globl idesc
idesc:
    .long kernel_int - BASE, 0, 0, kernel_name - BASE, kernel_iat - BASE
    .long user_int - BASE, 0, 0, user_name - BASE, user_iat - BASE
    .long 0, 0, 0, 0, 0
kernel_int: .long hn_module - BASE, hn_exit - BASE, 0
kernel_iat:
iat_GetModuleHandleA: .long hn_module - BASE
iat_ExitProcess: .long hn_exit - BASE
    .long 0
user_int: .long hn_register - BASE, hn_create - BASE, hn_get - BASE, hn_translate - BASE, hn_dispatch - BASE, hn_default - BASE, hn_quit - BASE, hn_enum - BASE, hn_change - BASE, hn_metrics - BASE, hn_sprintf - BASE, hn_settext - BASE, 0
user_iat:
iat_RegisterClassA: .long hn_register - BASE
iat_CreateWindowExA: .long hn_create - BASE
iat_GetMessageA: .long hn_get - BASE
iat_TranslateMessage: .long hn_translate - BASE
iat_DispatchMessageA: .long hn_dispatch - BASE
iat_DefWindowProcA: .long hn_default - BASE
iat_PostQuitMessage: .long hn_quit - BASE
iat_EnumDisplaySettingsA: .long hn_enum - BASE
iat_ChangeDisplaySettingsA: .long hn_change - BASE
iat_GetSystemMetrics: .long hn_metrics - BASE
iat_wsprintfA: .long hn_sprintf - BASE
iat_SetWindowTextA: .long hn_settext - BASE
    .long 0
.align 2
hn_module: .short 0
    .asciz "GetModuleHandleA"
.align 2
hn_exit: .short 0
    .asciz "ExitProcess"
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
.align 2
hn_enum: .short 0
    .asciz "EnumDisplaySettingsA"
.align 2
hn_change: .short 0
    .asciz "ChangeDisplaySettingsA"
.align 2
hn_metrics: .short 0
    .asciz "GetSystemMetrics"
.align 2
hn_sprintf: .short 0
    .asciz "wsprintfA"
.align 2
hn_settext: .short 0
    .asciz "SetWindowTextA"
kernel_name: .asciz "KERNEL32.dll"
user_name: .asciz "USER32.dll"
.globl image_end
image_end:
"""


def assemble():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "display.s").write_text(ASM)
        subprocess.run(["as", "--32", "-o", tmp / "display.o", tmp / "display.s"], check=True)
        script = tmp / "link.ld"
        script.write_text(
            "SECTIONS { . = 0x%x; .text : { *(.text) *(.data) } /DISCARD/ : { *(*) } }\n" % TEXT_VA
        )
        subprocess.run(["ld", "-m", "elf_i386", "-T", script, "-e", "start", "-o", tmp / "display.elf", tmp / "display.o"], check=True)
        subprocess.run(["objcopy", "-O", "binary", "-j", ".text", tmp / "display.elf", tmp / "display.bin"], check=True)
        symbols = {}
        for line in subprocess.run(["nm", tmp / "display.elf"], capture_output=True, text=True, check=True).stdout.splitlines():
            parts = line.split()
            if len(parts) == 3:
                symbols[parts[2]] = int(parts[0], 16)
        return (tmp / "display.bin").read_bytes(), symbols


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
