#!/usr/bin/env python3
"""Build SOUND.EXE: a Win32 guest that plays sound through WINMM.

It plays a quarter of a second of a 441 Hz square wave (22050 Hz, 16-bit
mono) twice: first through waveOut (opened with CALLBACK_EVENT, one
buffer, waiting on the event until the buffer is done, then checking the
position), then through PlaySound from memory (SND_MEMORY, synchronous).
It exits with 0 when every step worked, else with the number of the step
that failed -- what the tests and a VM run look for. The sound itself is
what a VM's sound card (or OTW_AUDIO_WAV on Linux) records.
"""

from pathlib import Path
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "SOUND.EXE"
IMAGE_BASE = 0x400000
TEXT_VA = 0x401000

ASM = r"""
.intel_syntax noprefix
.set BASE, 0x400000
.set COUNT, 5500
.text
.globl start
start:
    # The square wave: 25 samples up, 25 down (441 Hz at 22050 Hz).
    xor ecx, ecx
fill:
    mov eax, ecx
    xor edx, edx
    mov ebx, 50
    div ebx
    mov ax, 8000
    cmp edx, 25
    jb high
    mov ax, -8000
high:
    mov [samples + ecx*2], ax
    inc ecx
    cmp ecx, COUNT
    jb fill

    mov dword ptr [step], 1
    push 0
    push 0
    push 0
    push 0
    call dword ptr [iat_CreateEventA]
    mov [event], eax
    test eax, eax
    jz fail

    # waveOutOpen(&device, WAVE_MAPPER, &format, event, 0, CALLBACK_EVENT)
    mov dword ptr [step], 2
    push 0x50000
    push 0
    push dword ptr [event]
    push offset format
    push -1
    push offset device
    call dword ptr [iat_waveOutOpen]
    test eax, eax
    jnz fail

    mov dword ptr [step], 3
    push 32
    push offset header
    push dword ptr [device]
    call dword ptr [iat_waveOutPrepareHeader]
    test eax, eax
    jnz fail

    mov dword ptr [step], 4
    push 32
    push offset header
    push dword ptr [device]
    call dword ptr [iat_waveOutWrite]
    test eax, eax
    jnz fail

    # Until the buffer is done (WHDR_DONE), on the event.
    mov dword ptr [step], 5
wait:
    test dword ptr [header_flags], 1
    jnz played
    push 3000
    push dword ptr [event]
    call dword ptr [iat_WaitForSingleObject]
    test eax, eax
    jnz fail
    jmp wait
played:

    # The position, in bytes: all of it.
    mov dword ptr [step], 6
    mov dword ptr [mmtime], 4
    push 12
    push offset mmtime
    push dword ptr [device]
    call dword ptr [iat_waveOutGetPosition]
    test eax, eax
    jnz fail
    cmp dword ptr [mmtime + 4], COUNT * 2
    jne fail

    mov dword ptr [step], 7
    push 32
    push offset header
    push dword ptr [device]
    call dword ptr [iat_waveOutUnprepareHeader]
    test eax, eax
    jnz fail
    push dword ptr [device]
    call dword ptr [iat_waveOutClose]
    test eax, eax
    jnz fail

    # PlaySound(wav, NULL, SND_MEMORY): to its end.
    mov dword ptr [step], 8
    push 4
    push 0
    push offset wav
    call dword ptr [iat_PlaySoundA]
    cmp eax, 1
    jne fail

    push 0
    call dword ptr [iat_ExitProcess]
fail:
    push dword ptr [step]
    call dword ptr [iat_ExitProcess]

.data
.align 4
step: .long 0
event: .long 0
device: .long 0
mmtime: .fill 12, 1, 0
format:
    .short 1, 1
    .long 22050, 44100
    .short 2, 16, 0
.align 4
header:
    .long samples, COUNT * 2, 0, 0
header_flags:
    .long 0, 0, 0, 0
.align 4
wav:
    .ascii "RIFF"
    .long 36 + COUNT * 2
    .ascii "WAVEfmt "
    .long 16
    .short 1, 1
    .long 22050, 44100
    .short 2, 16
    .ascii "data"
    .long COUNT * 2
samples: .fill COUNT * 2, 1, 0

# ---- imports ----
.align 4
.globl idesc
idesc:
    .long kernel_int - BASE, 0, 0, kernel_name - BASE, kernel_iat - BASE
    .long winmm_int - BASE, 0, 0, winmm_name - BASE, winmm_iat - BASE
    .long 0, 0, 0, 0, 0
kernel_int: .long hn_event - BASE, hn_wait - BASE, hn_exit - BASE, 0
kernel_iat:
iat_CreateEventA: .long hn_event - BASE
iat_WaitForSingleObject: .long hn_wait - BASE
iat_ExitProcess: .long hn_exit - BASE
    .long 0
winmm_int: .long hn_open - BASE, hn_prepare - BASE, hn_write - BASE, hn_position - BASE, hn_unprepare - BASE, hn_close - BASE, hn_play - BASE, 0
winmm_iat:
iat_waveOutOpen: .long hn_open - BASE
iat_waveOutPrepareHeader: .long hn_prepare - BASE
iat_waveOutWrite: .long hn_write - BASE
iat_waveOutGetPosition: .long hn_position - BASE
iat_waveOutUnprepareHeader: .long hn_unprepare - BASE
iat_waveOutClose: .long hn_close - BASE
iat_PlaySoundA: .long hn_play - BASE
    .long 0
.align 2
hn_event: .short 0
    .asciz "CreateEventA"
.align 2
hn_wait: .short 0
    .asciz "WaitForSingleObject"
.align 2
hn_exit: .short 0
    .asciz "ExitProcess"
.align 2
hn_open: .short 0
    .asciz "waveOutOpen"
.align 2
hn_prepare: .short 0
    .asciz "waveOutPrepareHeader"
.align 2
hn_write: .short 0
    .asciz "waveOutWrite"
.align 2
hn_position: .short 0
    .asciz "waveOutGetPosition"
.align 2
hn_unprepare: .short 0
    .asciz "waveOutUnprepareHeader"
.align 2
hn_close: .short 0
    .asciz "waveOutClose"
.align 2
hn_play: .short 0
    .asciz "PlaySoundA"
kernel_name: .asciz "KERNEL32.dll"
winmm_name: .asciz "WINMM.dll"
.globl image_end
image_end:
"""


def assemble():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "sound.s").write_text(ASM)
        subprocess.run(["as", "--32", "-o", tmp / "sound.o", tmp / "sound.s"], check=True)
        script = tmp / "link.ld"
        script.write_text(
            "SECTIONS { . = 0x%x; .text : { *(.text) *(.data) } /DISCARD/ : { *(*) } }\n" % TEXT_VA
        )
        subprocess.run(["ld", "-m", "elf_i386", "-T", script, "-e", "start", "-o", tmp / "sound.elf", tmp / "sound.o"], check=True)
        subprocess.run(["objcopy", "-O", "binary", "-j", ".text", tmp / "sound.elf", tmp / "sound.bin"], check=True)
        symbols = {}
        for line in subprocess.run(["nm", tmp / "sound.elf"], capture_output=True, text=True, check=True).stdout.splitlines():
            parts = line.split()
            if len(parts) == 3:
                symbols[parts[2]] = int(parts[0], 16)
        return (tmp / "sound.bin").read_bytes(), symbols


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
        3, 0,  # a console program: no window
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
