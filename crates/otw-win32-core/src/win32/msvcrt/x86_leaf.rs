//! Machine code for the C library leaves a 32-bit MSVCRT program calls in
//! its hot loops, as `ucrt::native` has them for a 64-bit one (#2987).
//!
//! Each was a system call: GCC's `cc1plus`, `as` and `ld` compare and copy
//! names by the hundred thousand. They answer as the calls did
//! (`crt::text`): `memcmp` the difference of the first bytes that differ,
//! `strcmp` and `strncmp` -1, 0 or 1. A pointer that cannot be read or
//! written is an access violation in the program, as with Windows' own.
//!
//! All cdecl: the arguments at `[esp+4]`, the result in EAX; EBX, ESI, EDI
//! and EBP kept, the direction flag clear on return.

use crate::kernel::syscall::Native;
use crate::win32::ucrt::window;

/// memmove, and memcpy, the same code (MSVCRT's `memcpy` allows overlap):
/// `rep movsd` and the last bytes, or `rep movsb` from the end when the
/// destination is inside the source.
const MEMMOVE: &[u8] = &[
    0x57, // push edi
    0x56, // push esi
    0x8B, 0x7C, 0x24, 0x0C, // mov edi, [esp+12] (to)
    0x8B, 0x74, 0x24, 0x10, // mov esi, [esp+16] (from)
    0x8B, 0x4C, 0x24, 0x14, // mov ecx, [esp+20] (length)
    0x89, 0xF8, // mov eax, edi
    0x89, 0xFA, // mov edx, edi
    0x29, 0xF2, // sub edx, esi
    0x39, 0xCA, // cmp edx, ecx
    0x72, 0x11, // jb backwards
    0x89, 0xCA, // mov edx, ecx
    0xC1, 0xE9, 0x02, // shr ecx, 2
    0xF3, 0xA5, // rep movsd
    0x89, 0xD1, // mov ecx, edx
    0x83, 0xE1, 0x03, // and ecx, 3
    0xF3, 0xA4, // rep movsb
    0x5E, 0x5F, 0xC3, // done: pop esi; pop edi; ret
    0xFD, // backwards: std
    0x8D, 0x74, 0x0E, 0xFF, // lea esi, [esi+ecx-1]
    0x8D, 0x7C, 0x0F, 0xFF, // lea edi, [edi+ecx-1]
    0xF3, 0xA4, // rep movsb
    0xFC, // cld
    0x5E, 0x5F, 0xC3, // pop esi; pop edi; ret
];

/// memset: `rep stosd` with the byte four times, then the last bytes.
const MEMSET: &[u8] = &[
    0x57, // push edi
    0x8B, 0x7C, 0x24, 0x08, // mov edi, [esp+8] (to)
    0x0F, 0xB6, 0x44, 0x24, 0x0C, // movzx eax, byte [esp+12]
    0x69, 0xC0, 0x01, 0x01, 0x01, 0x01, // imul eax, eax, 0x01010101
    0x8B, 0x4C, 0x24, 0x10, // mov ecx, [esp+16] (length)
    0x89, 0xCA, // mov edx, ecx
    0xC1, 0xE9, 0x02, // shr ecx, 2
    0xF3, 0xAB, // rep stosd
    0x89, 0xD1, // mov ecx, edx
    0x83, 0xE1, 0x03, // and ecx, 3
    0xF3, 0xAA, // rep stosb
    0x8B, 0x44, 0x24, 0x08, // mov eax, [esp+8]
    0x5F, // pop edi
    0xC3,
];

/// memcmp: `repe cmpsb`; the difference of the first bytes that differ.
const MEMCMP: &[u8] = &[
    0x57, // push edi
    0x56, // push esi
    0x8B, 0x74, 0x24, 0x0C, // mov esi, [esp+12]
    0x8B, 0x7C, 0x24, 0x10, // mov edi, [esp+16]
    0x8B, 0x4C, 0x24, 0x14, // mov ecx, [esp+20]
    0x31, 0xC0, // xor eax, eax (ZF set: no bytes are alike)
    0xF3, 0xA6, // repe cmpsb
    0x74, 0x0A, // je done
    0x0F, 0xB6, 0x46, 0xFF, // movzx eax, byte [esi-1]
    0x0F, 0xB6, 0x57, 0xFF, // movzx edx, byte [edi-1]
    0x29, 0xD0, // sub eax, edx
    0x5E, 0x5F, 0xC3, // done: pop esi; pop edi; ret
];

const STRLEN: &[u8] = &[
    0x8B, 0x44, 0x24, 0x04, // mov eax, [esp+4]
    0x80, 0x38, 0x00, // loop: cmp byte [eax], 0
    0x74, 0x03, // je done
    0x40, // inc eax
    0xEB, 0xF8, // jmp loop
    0x2B, 0x44, 0x24, 0x04, // done: sub eax, [esp+4]
    0xC3,
];

const STRCMP: &[u8] = &[
    0x8B, 0x4C, 0x24, 0x04, // mov ecx, [esp+4]
    0x8B, 0x54, 0x24, 0x08, // mov edx, [esp+8]
    0x8A, 0x01, // loop: mov al, [ecx]
    0x3A, 0x02, // cmp al, [edx]
    0x75, 0x09, // jne differ
    0x41, // inc ecx
    0x42, // inc edx
    0x84, 0xC0, // test al, al
    0x75, 0xF4, // jnz loop
    0x31, 0xC0, // xor eax, eax
    0xC3, //
    0x19, 0xC0, // differ: sbb eax, eax (-1 when below, else 0)
    0x83, 0xC8, 0x01, // or eax, 1
    0xC3,
];

const STRNCMP: &[u8] = &[
    0x53, // push ebx
    0x8B, 0x4C, 0x24, 0x08, // mov ecx, [esp+8]
    0x8B, 0x54, 0x24, 0x0C, // mov edx, [esp+12]
    0x8B, 0x5C, 0x24, 0x10, // mov ebx, [esp+16]
    0x85, 0xDB, // loop: test ebx, ebx
    0x74, 0x0D, // je alike
    0x8A, 0x01, // mov al, [ecx]
    0x3A, 0x02, // cmp al, [edx]
    0x75, 0x0B, // jne differ
    0x41, // inc ecx
    0x42, // inc edx
    0x4B, // dec ebx
    0x84, 0xC0, // test al, al
    0x75, 0xEF, // jnz loop
    0x31, 0xC0, // alike: xor eax, eax
    0x5B, 0xC3, // pop ebx; ret
    0x19, 0xC0, // differ: sbb eax, eax
    0x83, 0xC8, 0x01, // or eax, 1
    0x5B, 0xC3, // pop ebx; ret
];

/// strchr: the terminator is part of the string (looking for 0 finds it).
const STRCHR: &[u8] = &[
    0x8B, 0x44, 0x24, 0x04, // mov eax, [esp+4]
    0x8A, 0x54, 0x24, 0x08, // mov dl, [esp+8]
    0x8A, 0x08, // loop: mov cl, [eax]
    0x38, 0xD1, // cmp cl, dl
    0x74, 0x09, // je done
    0x84, 0xC9, // test cl, cl
    0x74, 0x03, // jz none
    0x40, // inc eax
    0xEB, 0xF3, // jmp loop
    0x31, 0xC0, // none: xor eax, eax
    0xC3, // done: ret
];

/// fread from the buffer the `FILE` shows (`ucrt::window`): this thread's
/// to take from, a buffer, and as many bytes there as are asked for.
/// Anything else is the call (the jump at the end).
const FREAD: &[u8] = &[
    0x8B, 0x4C, 0x24, 0x10, // mov ecx, [esp+16] (stream)
    0x85, 0xC9, // test ecx, ecx
    0x74, 0x3D, // jz slow
    0x64, 0xA1, 0x18, 0x00, 0x00, 0x00, // mov eax, fs:[0x18] (thread's block)
    0x39, 0x41, window::OWNER as u8, // cmp [ecx+OWNER], eax
    0x75, 0x32, // jne slow
    0x8B, 0x44, 0x24, 0x08, // mov eax, [esp+8] (size)
    0xF7, 0x64, 0x24, 0x0C, // mul dword [esp+12] (count)
    0x70, 0x28, // jo slow
    0x85, 0xC0, // test eax, eax
    0x7E, 0x24, // jle slow
    0x39, 0x41, 0x04, // cmp [ecx+4], eax (_cnt)
    0x7C, 0x1F, // jl slow
    0x83, 0x7C, 0x24, 0x04, 0x00, // cmp dword [esp+4], 0 (buffer)
    0x74, 0x18, // je slow
    0x56, // push esi
    0x57, // push edi
    0x8B, 0x31, // mov esi, [ecx] (_ptr)
    0x01, 0x01, // add [ecx], eax
    0x29, 0x41, 0x04, // sub [ecx+4], eax
    0x8B, 0x7C, 0x24, 0x0C, // mov edi, [esp+12] (buffer)
    0x89, 0xC1, // mov ecx, eax
    0xF3, 0xA4, // rep movsb
    0x5F, // pop edi
    0x5E, // pop esi
    0x8B, 0x44, 0x24, 0x0C, // mov eax, [esp+12] (count)
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp the import's system call
];

/// The machine code a 32-bit program's import of MSVCRT's `name` runs as,
/// for the memory and string functions and `fread`.
pub fn leaf_native(dll: &str, name: &str) -> Option<Native> {
    if !super::is_msvcrt(dll) {
        return None;
    }
    let code = match name {
        "fread" => return Some(Native { code: FREAD, slow: true }),
        "memcpy" | "memmove" => MEMMOVE,
        "memset" => MEMSET,
        "memcmp" => MEMCMP,
        "strlen" => STRLEN,
        "strcmp" => STRCMP,
        "strncmp" => STRNCMP,
        "strchr" => STRCHR,
        _ => return None,
    };
    Some(Native { code, slow: false })
}

#[cfg(test)]
#[path = "x86_leaf_tests.rs"]
mod tests;
