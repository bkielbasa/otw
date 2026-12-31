//! Machine code for the character functions a 64-bit program calls for
//! every byte of a file it reads (#3007): `isspace` and the other classes
//! that are one bit of the table, `tolower`, `toupper` and `strpbrk`.
//!
//! LibreOffice loads its spelling, hyphenation and thesaurus dictionaries
//! on its main thread when the first word is typed: 1,355,047 `isspace`
//! and 456,399 `strpbrk` calls for the English ones, each a system call
//! with the process's lock, and Writer took no key for half a minute in
//! the headless runner and for seconds at a time on the real kernel.
//!
//! The class functions answer for ASCII alone, from a table in the code;
//! any other character (a byte above 0x7F, EOF, a value out of range)
//! goes on to the system call, which knows the locale. For ASCII the
//! classes here are the same in the "C" locale and in every code page's
//! (`chartypes::types`; the tests compare each). Not here, as their
//! answers for ASCII are not the same in both: `isalpha`, `isalnum` and
//! `isgraph` (a named locale's letters have 0x100 too), `isprint` and
//! `isblank` (the tab).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::wctype::{CONTROL, DIGIT, HEX, LOWER, PUNCT, SPACE, UPPER};

/// The classes of an ASCII character that are the same in every locale.
const fn ascii_classes(b: u8) -> u8 {
    let mut classes = 0;
    if b.is_ascii_uppercase() {
        classes |= UPPER;
    }
    if b.is_ascii_lowercase() {
        classes |= LOWER;
    }
    if b.is_ascii_digit() {
        classes |= DIGIT;
    }
    if b.is_ascii_hexdigit() {
        classes |= HEX;
    }
    if matches!(b, 9..=13 | 0x20) {
        classes |= SPACE;
    }
    if b.is_ascii_punctuation() {
        classes |= PUNCT;
    }
    if b.is_ascii_control() {
        classes |= CONTROL;
    }
    classes as u8
}

/// How long a class function's code is: 29 bytes of instructions, the
/// table of the 128 ASCII characters and the jump to the system call.
const CLASS_CODE: usize = 29 + 128 + 5;

/// `int is...(int c)`: the bits of `mask` that `c` has, for ASCII; the
/// system call for any other `c`.
const fn class_x64(mask: u16) -> [u8; CLASS_CODE] {
    let mut code = [0u8; CLASS_CODE];
    let head: [u8; 29] = [
        0x89, 0xC8, // mov eax, ecx
        0x83, 0xF8, 0x7F, // cmp eax, 0x7F
        0x0F, 0x87, 0x92, 0x00, 0x00, 0x00, // ja the system call (at 157)
        0x4C, 0x8D, 0x05, 0x0B, 0x00, 0x00, 0x00, // lea r8, [rip + 11] (the table, at 29)
        0x41, 0x0F, 0xB6, 0x04, 0x00, // movzx eax, byte [r8 + rax]
        0x25, mask as u8, 0x00, 0x00, 0x00, // and eax, mask
        0xC3, // ret
    ];
    let mut at = 0;
    while at < head.len() {
        code[at] = head[at];
        at += 1;
    }
    let mut c = 0;
    while c < 128 {
        code[29 + c] = ascii_classes(c as u8);
        c += 1;
    }
    // jmp rel32: the system call (`Native::slow`).
    code[157] = 0xE9;
    code
}

static ISSPACE: [u8; CLASS_CODE] = class_x64(SPACE);
static ISDIGIT: [u8; CLASS_CODE] = class_x64(DIGIT);
static ISUPPER: [u8; CLASS_CODE] = class_x64(UPPER);
static ISLOWER: [u8; CLASS_CODE] = class_x64(LOWER);
static ISXDIGIT: [u8; CLASS_CODE] = class_x64(HEX);
static ISPUNCT: [u8; CLASS_CODE] = class_x64(PUNCT);
static ISCNTRL: [u8; CLASS_CODE] = class_x64(CONTROL);

/// `int tolower(int c)`: A to Z plus 32, any other ASCII character as it
/// is; the system call for any other `c` (the locale's letters, and
/// MSVCRT's -1).
static TOLOWER: [u8; 24] = [
    0x89, 0xC8, // mov eax, ecx
    0x83, 0xF8, 0x7F, // cmp eax, 0x7F
    0x77, 0x0C, // ja the system call
    0x8D, 0x50, 0xBF, // lea edx, [rax - 'A']
    0x83, 0xFA, 0x19, // cmp edx, 25
    0x77, 0x03, // ja done
    0x83, 0xC0, 0x20, // add eax, 32
    0xC3, // done: ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the system call
];

/// `int toupper(int c)`: a to z less 32.
static TOUPPER: [u8; 24] = [
    0x89, 0xC8, // mov eax, ecx
    0x83, 0xF8, 0x7F, // cmp eax, 0x7F
    0x77, 0x0C, // ja the system call
    0x8D, 0x50, 0x9F, // lea edx, [rax - 'a']
    0x83, 0xFA, 0x19, // cmp edx, 25
    0x77, 0x03, // ja done
    0x83, 0xE8, 0x20, // sub eax, 32
    0xC3, // done: ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the system call
];

/// `char *strpbrk(const char *text, const char *set)`: the first byte of
/// `text` that is one of `set`'s, NULL when none is. Bytes, whatever the
/// locale, as Windows' is.
static STRPBRK: [u8; 39] = [
    0x0F, 0xB6, 0x01, // next: movzx eax, byte [rcx]
    0x84, 0xC0, // test al, al
    0x74, 0x1D, // jz none
    0x49, 0x89, 0xD0, // mov r8, rdx
    0x45, 0x0F, 0xB6, 0x08, // each: movzx r9d, byte [r8]
    0x45, 0x84, 0xC9, // test r9b, r9b
    0x74, 0x0C, // jz step
    0x49, 0xFF, 0xC0, // inc r8
    0x41, 0x38, 0xC1, // cmp r9b, al
    0x75, 0xEF, // jne each
    0x48, 0x89, 0xC8, // mov rax, rcx
    0xC3, // ret
    0x48, 0xFF, 0xC1, // step: inc rcx
    0xEB, 0xDC, // jmp next
    0x31, 0xC0, // none: xor eax, eax
    0xC3, // ret
];

/// The machine code of `name`, if it is one of these.
pub(super) fn native_x64(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "isspace" => &ISSPACE,
        "isdigit" => &ISDIGIT,
        "isupper" => &ISUPPER,
        "islower" => &ISLOWER,
        "isxdigit" => &ISXDIGIT,
        "ispunct" => &ISPUNCT,
        "iscntrl" => &ISCNTRL,
        "tolower" => &TOLOWER,
        "toupper" => &TOUPPER,
        "strpbrk" => &STRPBRK,
        _ => return None,
    })
}

/// Whether `name`'s code ends with the jump to its system call.
pub(super) fn slow(name: &str) -> bool {
    name != "strpbrk" && native_x64(name).is_some()
}

#[cfg(test)]
#[path = "native_ctype_tests.rs"]
mod tests;
