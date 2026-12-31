//! `malloc`, `free` and `calloc` of a small block in a 64-bit program's
//! own code (#3028): the thread's lists of the heap's pool (`heap_pool`,
//! which says what is where). Whatever the code cannot do alone is the
//! call, the jump at its end, with the arguments as they came: no list
//! yet, an empty or a full one, a size of 0 or over 512 bytes, a pointer
//! that is no block the program has from here.
//!
//! Leaves: no frame, no stack use, only registers a callee may change
//! (RAX, RCX, RDX, R8 to R11).

use crate::win32::{POOL_CAP, POOL_CLASSES_AT, POOL_CLASS_BYTES, POOL_SMALL_MAX, POOL_TEB_CACHE};

const TEB: [u8; 4] = POOL_TEB_CACHE.to_le_bytes();
const MOST: [u8; 4] = (POOL_SMALL_MAX - 1).to_le_bytes();
const CLASS: u8 = POOL_CLASS_BYTES as u8;
const LISTS: u8 = POOL_CLASSES_AT as u8;
const CAP: u8 = POOL_CAP as u8;

const _: () = assert!(POOL_CLASS_BYTES < 128 && POOL_CLASSES_AT < 128 && POOL_CAP < 128);

/// malloc(size): the last block of the list for the size's class; the
/// program's memory then says the program has it, of `size` bytes.
pub(super) const MALLOC_X64: [u8; 0x5B] = [
    0x65, 0x8B, 0x04, 0x25, TEB[0], TEB[1], TEB[2], TEB[3], // mov eax, gs:[the thread's page]
    0x85, 0xC0, // test eax, eax
    0x74, 0x4A, // jz slow
    0x48, 0x8D, 0x51, 0xFF, // lea rdx, [rcx-1]
    0x48, 0x81, 0xFA, MOST[0], MOST[1], MOST[2], MOST[3], // cmp rdx, 511
    0x77, 0x3D, // ja slow
    0xC1, 0xEA, 0x04, // shr edx, 4 (the class)
    0x6B, 0xD2, CLASS, // imul edx, edx, a class's bytes
    0x4C, 0x8D, 0x44, 0x10, LISTS, // lea r8, [rax+rdx+the lists]
    0x41, 0x8B, 0x10, // mov edx, [r8] (the count)
    0x85, 0xD2, // test edx, edx
    0x74, 0x2B, // jz slow
    0xFF, 0xCA, // dec edx
    0x45, 0x8B, 0x4C, 0x90, 0x04, // mov r9d, [r8+rdx*4+4] (the block)
    0x41, 0x89, 0x10, // mov [r8], edx
    0x8B, 0x00, // mov eax, [rax] (the directory)
    0x44, 0x89, 0xCA, // mov edx, r9d
    0xC1, 0xEA, 0x18, // shr edx, 24
    0x8B, 0x04, 0x90, // mov eax, [rax+rdx*4] (the table)
    0x44, 0x89, 0xCA, // mov edx, r9d
    0x81, 0xE2, 0xF0, 0xFF, 0xFF, 0x00, // and edx, 0x00FFFFF0
    0xC1, 0xEA, 0x03, // shr edx, 3
    0xFF, 0xC1, // inc ecx
    0x66, 0x89, 0x0C, 0x10, // mov [rax+rdx], cx (in use, size + 1)
    0x44, 0x89, 0xC8, // mov eax, r9d
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp the import's system call
];

/// free(block): what the program's memory says of the block changes
/// from "in use" to 0 in one step (a block freed twice finds 0), and the
/// block goes onto the list of its class.
pub(super) const FREE_X64: [u8; 0x81] = [
    0x48, 0x85, 0xC9, // test rcx, rcx
    0x74, 0x76, // jz done
    0x65, 0x8B, 0x04, 0x25, TEB[0], TEB[1], TEB[2], TEB[3], // mov eax, gs:[the thread's page]
    0x85, 0xC0, // test eax, eax
    0x74, 0x6B, // jz slow
    0x48, 0x89, 0xCA, // mov rdx, rcx
    0x48, 0xC1, 0xEA, 0x18, // shr rdx, 24
    0x48, 0x81, 0xFA, 0xFF, 0x00, 0x00, 0x00, // cmp rdx, 255
    0x77, 0x5B, // ja slow (above 4 GiB)
    0xF6, 0xC1, 0x0F, // test cl, 15
    0x75, 0x56, // jnz slow
    0x44, 0x8B, 0x00, // mov r8d, [rax] (the directory)
    0x45, 0x8B, 0x04, 0x90, // mov r8d, [r8+rdx*4] (the table)
    0x45, 0x85, 0xC0, // test r8d, r8d
    0x74, 0x4A, // jz slow
    0x89, 0xCA, // mov edx, ecx
    0x81, 0xE2, 0xF0, 0xFF, 0xFF, 0x00, // and edx, 0x00FFFFF0
    0xC1, 0xEA, 0x03, // shr edx, 3
    0x49, 0x01, 0xD0, // add r8, rdx (where the block's state is)
    0x45, 0x0F, 0xB7, 0x08, // movzx r9d, word [r8]
    0x41, 0x8D, 0x51, 0xFE, // lea edx, [r9-2] (the size - 1)
    0x81, 0xFA, MOST[0], MOST[1], MOST[2], MOST[3], // cmp edx, 511
    0x77, 0x2C, // ja slow (not in use)
    0xC1, 0xEA, 0x04, // shr edx, 4 (the class)
    0x6B, 0xD2, CLASS, // imul edx, edx, a class's bytes
    0x4C, 0x8D, 0x54, 0x10, LISTS, // lea r10, [rax+rdx+the lists]
    0x41, 0x8B, 0x12, // mov edx, [r10] (the count)
    0x83, 0xFA, CAP, // cmp edx, the most
    0x73, 0x19, // jae slow
    0x44, 0x89, 0xC8, // mov eax, r9d
    0x45, 0x31, 0xDB, // xor r11d, r11d
    0x66, 0xF0, 0x45, 0x0F, 0xB1, 0x18, // lock cmpxchg [r8], r11w
    0x75, 0x0B, // jnz slow
    0x41, 0x89, 0x4C, 0x92, 0x04, // mov [r10+rdx*4+4], ecx
    0xFF, 0xC2, // inc edx
    0x41, 0x89, 0x12, // mov [r10], edx
    0xC3, // done: ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp the import's system call
];

/// calloc(count, size): `malloc` of their product, and the whole block
/// (its class's size) zeroed.
pub(super) const CALLOC_X64: [u8; 0x8B] = [
    0x49, 0x89, 0xD2, // mov r10, rdx
    0x48, 0x89, 0xC8, // mov rax, rcx
    0x48, 0xF7, 0xE2, // mul rdx
    0x70, 0x78, // jo slow
    0x49, 0x89, 0xC3, // mov r11, rax (the bytes)
    0x65, 0x8B, 0x04, 0x25, TEB[0], TEB[1], TEB[2], TEB[3], // mov eax, gs:[the thread's page]
    0x85, 0xC0, // test eax, eax
    0x74, 0x69, // jz slow
    0x49, 0x8D, 0x53, 0xFF, // lea rdx, [r11-1]
    0x48, 0x81, 0xFA, MOST[0], MOST[1], MOST[2], MOST[3], // cmp rdx, 511
    0x77, 0x5C, // ja slow
    0xC1, 0xEA, 0x04, // shr edx, 4
    0x6B, 0xD2, CLASS, // imul edx, edx, a class's bytes
    0x4C, 0x8D, 0x44, 0x10, LISTS, // lea r8, [rax+rdx+the lists]
    0x41, 0x8B, 0x10, // mov edx, [r8]
    0x85, 0xD2, // test edx, edx
    0x74, 0x4A, // jz slow
    0xFF, 0xCA, // dec edx
    0x45, 0x8B, 0x4C, 0x90, 0x04, // mov r9d, [r8+rdx*4+4]
    0x41, 0x89, 0x10, // mov [r8], edx
    0x8B, 0x00, // mov eax, [rax]
    0x44, 0x89, 0xCA, // mov edx, r9d
    0xC1, 0xEA, 0x18, // shr edx, 24
    0x8B, 0x04, 0x90, // mov eax, [rax+rdx*4]
    0x44, 0x89, 0xCA, // mov edx, r9d
    0x81, 0xE2, 0xF0, 0xFF, 0xFF, 0x00, // and edx, 0x00FFFFF0
    0xC1, 0xEA, 0x03, // shr edx, 3
    0x41, 0x8D, 0x4B, 0x01, // lea ecx, [r11+1]
    0x66, 0x89, 0x0C, 0x10, // mov [rax+rdx], cx
    0x4D, 0x8D, 0x43, 0x0F, // lea r8, [r11+15]
    0x49, 0xC1, 0xE8, 0x04, // shr r8, 4 (16 bytes at a time)
    0x44, 0x89, 0xCA, // mov edx, r9d
    0x31, 0xC9, // xor ecx, ecx
    0x48, 0x89, 0x0A, // zero: mov [rdx], rcx
    0x48, 0x89, 0x4A, 0x08, // mov [rdx+8], rcx
    0x48, 0x83, 0xC2, 0x10, // add rdx, 16
    0x49, 0xFF, 0xC8, // dec r8
    0x75, 0xF0, // jnz zero
    0x44, 0x89, 0xC8, // mov eax, r9d
    0xC3, // ret
    0x4C, 0x89, 0xD2, // slow: mov rdx, r10
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the import's system call
];

/// The code for `name`, if it is one of them and programs get the pool.
pub(super) fn native_x64(name: &str) -> Option<&'static [u8]> {
    let code: &'static [u8] = match name {
        "malloc" | "_malloc_base" => &MALLOC_X64,
        "free" | "_free_base" => &FREE_X64,
        "calloc" | "_calloc_base" => &CALLOC_X64,
        _ => return None,
    };
    crate::win32::crt_pool::enabled().then_some(code)
}

#[cfg(all(test, feature = "emulator"))]
#[path = "heap_native_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "heap_native_emu_tests.rs"]
mod emu_tests;
