//! 32-bit MSVCRT's string and block functions on texts longer than the
//! 4096 bytes they used to stop at (#2963): GNU ld measures its built-in
//! linker script with `strlen`, copies and parses it. Called by name as a
//! program's imports are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::memory::read_long_cstr;
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const TEXT: u32 = 0x0010_0000;
const OTHER: u32 = 0x0020_0000;
const SMALL: u32 = 0x0030_0000;
const LONG: usize = 10_000;

struct Runtime {
    ctx: ApiContext,
    memory: Sparse,
}

impl Runtime {
    /// `LONG` letters 'a' to 'j' in turn at TEXT.
    fn new() -> Self {
        let mut memory = Sparse::new(4);
        let mut text = letters();
        text.push(0);
        memory.write_bytes(TEXT, &text).unwrap();
        Self { ctx: ApiContext::default(), memory }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let outcome = crate::win32::msvcrt::call(&self.ctx, &mut self.memory, &ImportName::ByName(name.into()), args);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn put(&mut self, at: u32, text: &[u8]) -> u32 {
        self.memory.write_bytes(at, &[text, &[0]].concat()).unwrap();
        at
    }

    fn text(&mut self, at: u32) -> Vec<u8> {
        read_long_cstr(&mut self.memory, at)
    }
}

fn letters() -> Vec<u8> {
    (0..LONG).map(|i| b'a' + (i % 10) as u8).collect()
}

#[test]
fn a_long_string_is_measured_and_copied_whole() {
    let mut r = Runtime::new();
    assert_eq!(r.call("strlen", &[TEXT]), LONG as u32);
    assert_eq!(r.call("strcpy", &[OTHER, TEXT]), OTHER);
    assert_eq!(r.text(OTHER), letters());
    let copy = r.call("_strdup", &[TEXT]);
    assert_eq!(r.text(copy), letters());
    let end = r.put(SMALL, b"end!");
    assert_eq!(r.call("strcat", &[OTHER, end]), OTHER);
    assert_eq!(r.call("strncat", &[OTHER, end, 2]), OTHER);
    assert_eq!(r.text(OTHER), [letters().as_slice(), b"end!en"].concat());
}

#[test]
fn strncpy_copies_and_fills_up_to_its_count() {
    let mut r = Runtime::new();
    r.memory.write_bytes(OTHER, &vec![0xCC; LONG + 200]).unwrap();
    assert_eq!(r.call("strncpy", &[OTHER, TEXT, LONG as u32 + 100]), OTHER);
    let copied = r.memory.read_bytes(OTHER, LONG + 101).unwrap();
    assert_eq!(copied[..LONG], letters());
    assert!(copied[LONG..LONG + 100].iter().all(|&b| b == 0));
    assert_eq!(copied[LONG + 100], 0xCC);
    // No terminator where the text fills the count.
    assert_eq!(r.call("strncpy", &[OTHER, SMALL - 1, 0]), OTHER);
    r.put(SMALL, b"xyz");
    r.call("strncpy", &[OTHER, SMALL, 2]);
    assert_eq!(r.memory.read_bytes(OTHER, 3).unwrap(), b"xyc");
}

#[test]
fn what_is_looked_for_past_4096_bytes_is_found() {
    let mut r = Runtime::new();
    r.memory.write_bytes(TEXT + 9000, b"Zz").unwrap();
    r.memory.write_bytes(TEXT + 9500, b"Z").unwrap();
    let z = u32::from(b'Z');
    assert_eq!(r.call("strchr", &[TEXT, z]), TEXT + 9000);
    assert_eq!(r.call("strrchr", &[TEXT, z]), TEXT + 9500);
    assert_eq!(r.call("strchr", &[TEXT, 0]), TEXT + LONG as u32);
    assert_eq!(r.call("strrchr", &[TEXT, 0]), TEXT + LONG as u32);
    assert_eq!(r.call("strchr", &[TEXT, u32::from(b'Q')]), 0);
    assert_eq!(r.call("memchr", &[TEXT, z, LONG as u32]), TEXT + 9000);
    assert_eq!(r.call("memchr", &[TEXT, z, 9000]), 0);
    let part = r.put(SMALL, b"Zz");
    assert_eq!(r.call("strstr", &[TEXT, part]), TEXT + 9000);
    assert_eq!(r.call("strpbrk", &[TEXT, part]), TEXT + 9000);
    assert_eq!(r.call("strcspn", &[TEXT, part]), 9000);
    let set = r.put(SMALL, b"abcdefghij");
    assert_eq!(r.call("strspn", &[TEXT, set]), 9000);
    let none = r.put(SMALL, b"");
    assert_eq!(r.call("strstr", &[TEXT, none]), TEXT);
    assert_eq!(r.call("strpbrk", &[TEXT, none]), 0);
    assert_eq!(r.call("strcspn", &[TEXT, none]), LONG as u32);
}

#[test]
fn strings_alike_for_4096_bytes_are_told_apart() {
    let mut r = Runtime::new();
    r.call("strcpy", &[OTHER, TEXT]);
    assert_eq!(r.call("strcmp", &[TEXT, OTHER]), 0);
    // 'J' at a place of 'j'.
    r.memory.write_bytes(OTHER + 8009, b"J").unwrap();
    assert_eq!(r.call("strcmp", &[TEXT, OTHER]) as i32, 1);
    assert_eq!(r.call("strcmp", &[OTHER, TEXT]) as i32, -1);
    assert_eq!(r.call("_stricmp", &[TEXT, OTHER]), 0);
    assert_eq!(r.call("strncmp", &[TEXT, OTHER, 8009]), 0);
    assert_eq!(r.call("strncmp", &[TEXT, OTHER, 8010]) as i32, 1);
    assert_eq!(r.call("_strnicmp", &[TEXT, OTHER, u32::MAX]), 0);
    assert!(r.call("memcmp", &[TEXT, OTHER, LONG as u32]) as i32 > 0);
    assert_eq!(r.call("memcmp", &[TEXT, OTHER, 8009]), 0);
    // One the start of the other, its end where a piece ends.
    r.memory.write_bytes(OTHER + 64, &[0]).unwrap();
    assert_eq!(r.call("strcmp", &[TEXT, OTHER]) as i32, 1);
    assert_eq!(r.call("strcmp", &[OTHER, TEXT]) as i32, -1);
}

#[test]
fn case_is_changed_to_the_end() {
    let mut r = Runtime::new();
    assert_eq!(r.call("_strupr", &[TEXT]), TEXT);
    assert_eq!(r.text(TEXT), letters().to_ascii_uppercase());
    assert_eq!(r.call("_strlwr", &[TEXT]), TEXT);
    assert_eq!(r.text(TEXT), letters());
}

#[test]
fn strtok_gives_tokens_longer_than_4096_bytes() {
    let mut r = Runtime::new();
    r.memory.write_bytes(TEXT, b"  ").unwrap();
    r.memory.write_bytes(TEXT + 9000, b" ;").unwrap();
    let delimiters = r.put(SMALL, b" ;");
    assert_eq!(r.call("strtok", &[TEXT, delimiters]), TEXT + 2);
    assert_eq!(r.call("strlen", &[TEXT + 2]), 8998);
    assert_eq!(r.call("strtok", &[0, delimiters]), TEXT + 9002);
    assert_eq!(r.call("strlen", &[TEXT + 9002]), LONG as u32 - 9002);
    assert_eq!(r.call("strtok", &[0, delimiters]), 0);
    assert_eq!(r.call("strtok", &[0, delimiters]), 0);
}

/// `memcpy` and `memset` used to stop after 16 MiB, `memmove` after 64;
/// and a move onto itself goes from the right end, in pieces or not.
#[test]
fn blocks_are_moved_whole_and_over_themselves() {
    /// Memory that holds one block, at BASE.
    struct Block(Vec<u8>);
    const BASE: u32 = 0x0100_0000;
    impl GuestMemory for Block {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            let at = va.checked_sub(BASE)? as usize;
            self.0.get(at..at + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            let at = va.checked_sub(BASE)? as usize;
            self.0.get_mut(at..at + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn current_tib(&self) -> u32 {
            0
        }
    }
    let length = (17 << 20) + 3;
    let mut memory = Block(vec![0; length + 16]);
    let call = |memory: &mut Block, name: &str, args: &[u32]| crate::win32::crt::text::call(memory, name, &args.iter().map(|&a| u64::from(a)).collect::<Vec<_>>()).unwrap();
    assert_eq!(call(&mut memory, "memset", &[BASE, 7, length as u32]), u64::from(BASE));
    assert!(memory.0[..length].iter().all(|&b| b == 7) && memory.0[length] == 0);
    let pattern = |i: usize| (i % 251) as u8;
    for (i, byte) in memory.0.iter_mut().enumerate() {
        *byte = pattern(i);
    }
    call(&mut memory, "memmove", &[BASE + 9, BASE, length as u32]);
    assert!(memory.0[9..9 + length].iter().enumerate().all(|(i, &b)| b == pattern(i)));
    call(&mut memory, "memcpy", &[BASE, BASE + 9, length as u32]);
    assert!(memory.0[..length].iter().enumerate().all(|(i, &b)| b == pattern(i)));
}

#[test]
fn wide_strings_are_whole_too() {
    let mut r = Runtime::new();
    let long = 40_000usize;
    let mut units: Vec<u16> = vec![u16::from(b'w'); long];
    units[39_000] = u16::from(b'Z');
    crate::win32::unicode::write_wide(&mut r.memory, TEXT, &units, true);
    crate::win32::unicode::write_wide(&mut r.memory, SMALL, &[u16::from(b'Z')], true);
    let z = TEXT + 2 * 39_000;
    assert_eq!(r.call("wcslen", &[TEXT]), long as u32);
    assert_eq!(r.call("wcschr", &[TEXT, u32::from(b'Z')]), z);
    assert_eq!(r.call("wcsrchr", &[TEXT, u32::from(b'Z')]), z);
    assert_eq!(r.call("wcschr", &[TEXT, 0]), TEXT + 2 * long as u32);
    assert_eq!(r.call("wcsstr", &[TEXT, SMALL]), z);
    assert_eq!(r.call("wcscspn", &[TEXT, SMALL]), 39_000);
    assert_eq!(r.call("wcscat", &[TEXT, SMALL]), TEXT);
    assert_eq!(r.call("wcslen", &[TEXT]), long as u32 + 1);
}
