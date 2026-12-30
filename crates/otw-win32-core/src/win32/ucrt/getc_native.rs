//! `fgetc`, `getc` and `ungetc` in a 64-bit program's own code (#3030),
//! over the part of the stream's buffer its `FILE` shows (`getc_window`,
//! which says what is where and when it is shown).
//!
//! Visual C++'s `std::ifstream` reads a file with `fgetc`, `ungetc` of
//! that character and `fgetc` again for every character: 1.6 million
//! system calls, six seconds, for the dictionaries LibreOffice Writer
//! loads at the first word typed.
//!
//! The code takes no lock and writes one thing: the word that holds the
//! window's generation and the place of the next character, which it
//! exchanges for the one a character on (or back) with `lock cmpxchg`.
//! The character counts only if the exchange succeeds, so two threads
//! never take the same one, and a thread that stopped in the middle has
//! done nothing. Whatever it cannot do alone is the call, the jump at its
//! end, with the arguments as they came: no window (the buffer's end, a
//! stream that is not a disk file's, one OTW works on), a stream another
//! thread has locked (`_lock_file`), a word that changed meanwhile; for
//! `ungetc` also the buffer's start, a character other than the one
//! before the place, and a value that is no character (EOF).
//!
//! Leaves: no frame, no stack use, only registers a callee may change
//! (RAX, RCX, RDX, R8 to R11).

use super::getc_window::{BUFFER, END, WORD};
use crate::win32::native::CS_OWNER;

/// Where the thread that has the stream's lock is named: the critical
/// section behind a 64-bit `FILE` (`stream_lock::behind`).
const OWNER: u8 = 48 + CS_OWNER as u8;
const BUF: u8 = BUFFER as u8;
const FILL: u8 = END as u8;
const AT: u8 = WORD as u8;

const _: () = assert!(WORD < 128 && BUFFER < 128 && END < 128 && CS_OWNER < 80);

/// fgetc(stream): the character at the place, and the place one on.
pub(super) const FGETC_X64: [u8; 0x42] = [
    0x48, 0x85, 0xC9, // test rcx, rcx
    0x74, 0x38, // jz slow
    0x48, 0x8B, 0x41, AT, // mov rax, [rcx+WORD] (generation, place)
    0x89, 0xC2, // mov edx, eax (the place)
    0x3B, 0x51, FILL, // cmp edx, [rcx+END]
    0x73, 0x2D, // jae slow (the fill's end; no window)
    0x44, 0x8B, 0x41, OWNER, // mov r8d, [rcx+the lock's owner]
    0x45, 0x85, 0xC0, // test r8d, r8d
    0x74, 0x0B, // jz free
    0x65, 0x44, 0x3B, 0x04, 0x25, 0x48, 0x00, 0x00, 0x00, // cmp r8d, gs:[0x48] (this thread)
    0x75, 0x19, // jne slow
    0x44, 0x8B, 0x41, BUF, // free: mov r8d, [rcx+BUFFER]
    0x45, 0x0F, 0xB6, 0x04, 0x10, // movzx r8d, byte [r8+rdx]
    0x4C, 0x8D, 0x48, 0x01, // lea r9, [rax+1]
    0xF0, 0x4C, 0x0F, 0xB1, 0x49, AT, // lock cmpxchg [rcx+WORD], r9
    0x75, 0x04, // jnz slow
    0x44, 0x89, 0xC0, // mov eax, r8d
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp the import's system call
];

/// ungetc(character, stream): the place one back, when the character
/// there is that one.
pub(super) const UNGETC_X64: [u8; 0x53] = [
    0x48, 0x85, 0xD2, // test rdx, rdx
    0x74, 0x49, // jz slow
    0x81, 0xF9, 0xFF, 0x00, 0x00, 0x00, // cmp ecx, 255
    0x77, 0x41, // ja slow (EOF; no character)
    0x48, 0x8B, 0x42, AT, // mov rax, [rdx+WORD]
    0x41, 0x89, 0xC0, // mov r8d, eax (the place)
    0x45, 0x85, 0xC0, // test r8d, r8d
    0x74, 0x35, // jz slow (the buffer's start)
    0x44, 0x3B, 0x42, FILL, // cmp r8d, [rdx+END]
    0x77, 0x2F, // ja slow (no window)
    0x44, 0x8B, 0x4A, OWNER, // mov r9d, [rdx+the lock's owner]
    0x45, 0x85, 0xC9, // test r9d, r9d
    0x74, 0x0B, // jz free
    0x65, 0x44, 0x3B, 0x0C, 0x25, 0x48, 0x00, 0x00, 0x00, // cmp r9d, gs:[0x48] (this thread)
    0x75, 0x1B, // jne slow
    0x44, 0x8B, 0x4A, BUF, // free: mov r9d, [rdx+BUFFER]
    0x43, 0x3A, 0x4C, 0x01, 0xFF, // cmp cl, [r9+r8-1]
    0x75, 0x10, // jne slow (another character)
    0x4C, 0x8D, 0x48, 0xFF, // lea r9, [rax-1]
    0xF0, 0x4C, 0x0F, 0xB1, 0x4A, AT, // lock cmpxchg [rdx+WORD], r9
    0x75, 0x04, // jnz slow
    0x0F, 0xB6, 0xC1, // movzx eax, cl
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp the import's system call
];

/// Whether `name` is one of them.
pub(crate) fn is(name: &str) -> bool {
    matches!(name, "fgetc" | "getc" | "ungetc")
}

/// The code for `name`, if it is one of them.
pub(super) fn native_x64(name: &str) -> Option<&'static [u8]> {
    match name {
        "fgetc" | "getc" => Some(&FGETC_X64),
        "ungetc" => Some(&UNGETC_X64),
        _ => None,
    }
}
