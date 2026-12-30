//! Tests of the character functions' machine code, run on the host's CPU.
#![cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{chars, locinfo, wctype};
use super::*;

/// What a call gives when its code went on to the system call.
const SYSTEM_CALL: u64 = 0xDEAD_BEEF;

/// Run `name`'s code on this CPU (x64 calling convention). The jump to
/// the system call, its displacement not filled in, lands right behind
/// the code: on `mov eax, SYSTEM_CALL; ret`.
fn call(name: &str, a: u64, b: u64) -> u64 {
    let code = super::super::native_x64(name).unwrap_or_else(|| panic!("{name} has no machine code"));
    let after = [0xB8, 0xEF, 0xBE, 0xAD, 0xDE, 0xC3];
    // SAFETY: a fresh page, written then made executable, called with
    // the x64 Windows convention the code is written for.
    unsafe {
        let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        assert_ne!(page, libc::MAP_FAILED);
        core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        core::ptr::copy_nonoverlapping(after.as_ptr(), (page as *mut u8).add(code.len()), after.len());
        assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
        let function: extern "win64" fn(u64, u64) -> u64 = core::mem::transmute(page);
        let result = function(a, b);
        libc::munmap(page, 4096);
        result
    }
}

const CLASSES: [(&str, u16); 7] = [
    ("isspace", wctype::SPACE),
    ("isdigit", wctype::DIGIT),
    ("isupper", wctype::UPPER),
    ("islower", wctype::LOWER),
    ("isxdigit", wctype::HEX),
    ("ispunct", wctype::PUNCT),
    ("iscntrl", wctype::CONTROL),
];

/// The code pages a locale may name: single-byte, double-byte and UTF-8.
const PAGES: [u32; 12] = [437, 850, 1250, 1251, 1252, 1253, 1254, 932, 936, 949, 950, 65001];

/// Each class function answers an ASCII character itself, with the bits
/// the system call gives in the "C" locale and in every code page's; any
/// other character is the system call's.
#[test]
fn the_class_functions_answer_ascii_as_every_locale_does() {
    for (name, mask) in CLASSES {
        for c in 0..128u32 {
            let got = call(name, u64::from(c), 0);
            assert_eq!(got, u64::from(chars::isctype(c, mask.into())), "{name}({c:#x}) in the C locale");
            for page in PAGES {
                assert_eq!(got, u64::from(locinfo::type_of(page, c as u8) & mask), "{name}({c:#x}) in code page {page}");
            }
            // (An int: what is above its 32 bits is not looked at.)
            assert_eq!(call(name, 0xABCD_0000_0000 | u64::from(c), 0), got, "{name}({c:#x})");
        }
        for c in [0x80u64, 0xA0, 0xFF, 0x100, 0xFFFF, 0xFFFF_FFFF, 0x8000_0020] {
            assert_eq!(call(name, c, 0), SYSTEM_CALL, "{name}({c:#x}) is the system call's");
        }
        assert!(slow(name) && super::super::native_x64_slow(name), "{name}");
        let code = native_x64(name).unwrap();
        assert_eq!(code[code.len() - 5..], [0xE9, 0, 0, 0, 0], "{name}: the jump whose displacement is filled in");
    }
    // What LibreOffice's dictionaries are read with.
    assert_eq!(call("isspace", u64::from(b' '), 0), 8);
    assert_eq!(call("isspace", u64::from(b'\n'), 0), 8);
    assert_eq!(call("isspace", u64::from(b'a'), 0), 0);
    assert_eq!(call("isdigit", u64::from(b'7'), 0), 4);
    assert_eq!(call("isxdigit", u64::from(b'f'), 0), 0x80);
}

/// The classes whose answer for an ASCII character is not the same in
/// the "C" locale and a named one stay system calls.
#[test]
fn the_classes_a_locale_changes_for_ascii_have_no_machine_code() {
    for name in ["isalpha", "isalnum", "isgraph", "isprint", "isblank", "_isctype", "iswspace", "_isspace_l", "_tolower_l", "towlower"] {
        assert_eq!(native_x64(name), None, "{name}");
        assert!(!slow(name), "{name}");
    }
    let letter = u32::from(b'a');
    let alpha = wctype::wctype(b"alpha");
    assert_ne!(chars::isctype(letter, alpha.into()), u32::from(locinfo::type_of(1252, b'a') & alpha), "isalpha('a') is not the same in both");
    let print = wctype::wctype(b"print");
    assert_ne!(chars::isctype(9, print.into()), u32::from(locinfo::type_of(1252, 9) & print), "isprint of a tab is not the same in both");
}

/// tolower and toupper change the ASCII letters themselves, as every
/// code page's table does; any other character is the system call's.
#[test]
fn the_case_functions_change_ascii_letters_as_every_locale_does() {
    for c in 0..128u8 {
        let (lower, upper) = (call("tolower", u64::from(c), 0), call("toupper", u64::from(c), 0));
        assert_eq!((lower, upper), (u64::from(c.to_ascii_lowercase()), u64::from(c.to_ascii_uppercase())), "{c:#x}");
        for page in PAGES.into_iter().chain([0]) {
            let (small, large) = locinfo::case_of(page, c);
            assert_eq!((lower, upper), (u64::from(small), u64::from(large)), "{c:#x} in code page {page}");
        }
        assert_eq!(call("tolower", 0x7_0000_0000 | u64::from(c), 0), lower);
    }
    for name in ["tolower", "toupper"] {
        for c in [0x80u64, 0xC9, 0xFF, 0x100, 0xFFFF_FFFF] {
            assert_eq!(call(name, c, 0), SYSTEM_CALL, "{name}({c:#x})");
        }
        assert!(slow(name) && super::super::native_x64_slow(name));
    }
    assert_eq!((call("tolower", u64::from(b'Q'), 0), call("toupper", u64::from(b'q'), 0)), (u64::from(b'q'), u64::from(b'Q')));
    assert_eq!((call("tolower", u64::from(b'@'), 0), call("toupper", u64::from(b'{'), 0)), (u64::from(b'@'), u64::from(b'{')));
}

/// strpbrk: the first byte of the text that is in the set, the bytes
/// above 0x7F too; NULL when there is none, for an empty text or set.
#[test]
fn strpbrk_finds_the_first_byte_of_the_set() {
    let find = |text: &[u8], set: &[u8]| {
        let (text, set) = ([text, b"\0zzz"].concat(), [set, b"\0zzz"].concat());
        let at = call("strpbrk", text.as_ptr() as u64, set.as_ptr() as u64);
        (at != 0).then(|| (at - text.as_ptr() as u64) as usize)
    };
    assert_eq!(find(b"word/FLAGS", b"/"), Some(4));
    assert_eq!(find(b"a b\tc", b"\t "), Some(1), "the first in the text, whichever of the set");
    assert_eq!(find(b"abc", b"cba"), Some(0));
    assert_eq!(find(b"abc", b"xyz"), None);
    assert_eq!(find(b"abc", b""), None);
    assert_eq!(find(b"", b"abc"), None);
    assert_eq!(find(b"", b""), None);
    assert_eq!(find(b"abc", b"z"), None, "nothing behind either terminator is looked at");
    assert_eq!(find(b"caf\xE9 au lait", b"\xE9"), Some(3), "bytes, whatever the locale");
    assert_eq!(find(b"last!", b"!"), Some(4));
    assert!(!slow("strpbrk") && !super::super::native_x64_slow("strpbrk"), "all of it is machine code");
    // As the system call's.
    for (text, set) in [(&b"hello world"[..], &b"ow"[..]), (b"x", b"x"), (b"key=value;next", b";=")] {
        let expected = text.iter().position(|b| set.contains(b));
        assert_eq!(find(text, set), expected);
    }
}
