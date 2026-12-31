//! The string calls that look into a text read it only as far as their
//! answer (#2196): GIMP 3's strspn over long texts read the whole text
//! each call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// A 32-bit program's memory that counts the bytes read from it.
struct Counted {
    memory: Sparse,
    read: usize,
}

impl GuestMemory for Counted {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read += len;
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
}

const TEXT: u32 = 0x7000_0000;
const SET: u32 = 0x6000_0000;
/// A long text: a megabyte.
const LONG: usize = 1 << 20;

fn memory() -> Counted {
    Counted { memory: Sparse::new(4), read: 0 }
}

fn put(m: &mut Counted, va: u32, text: &[u8]) {
    m.write_bytes(va, &[text, &[0]].concat()).unwrap();
}

fn put_wide(m: &mut Counted, va: u32, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(va, &bytes).unwrap();
}

fn run(m: &mut Counted, name: &str, args: &[u64]) -> u32 {
    let ctx = ApiContext::default();
    call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn the_span_calls_answer_as_before_across_a_page_end() {
    let mut m = memory();
    // Twenty letters, then digits, starting 16 bytes before a page ends.
    let at = TEXT + 0xFF0;
    put(&mut m, at, b"abcabcabcabcabcabcab0123456789");
    put(&mut m, SET, b"cba");
    assert_eq!(run(&mut m, "strspn", &[at.into(), SET.into()]), 20);
    assert_eq!(run(&mut m, "strcspn", &[at.into(), SET.into()]), 0);
    put(&mut m, SET, b"98");
    assert_eq!(run(&mut m, "strcspn", &[at.into(), SET.into()]), 28);
    assert_eq!(run(&mut m, "strpbrk", &[at.into(), SET.into()]), at + 28);
    put(&mut m, SET, b"xyz");
    assert_eq!(run(&mut m, "strcspn", &[at.into(), SET.into()]), 30);
    assert_eq!(run(&mut m, "strpbrk", &[at.into(), SET.into()]), 0);
    assert_eq!(run(&mut m, "strspn", &[at.into(), SET.into()]), 0);
    // An empty set: strspn 0, strcspn the length.
    put(&mut m, SET, b"");
    assert_eq!(run(&mut m, "strspn", &[at.into(), SET.into()]), 0);
    assert_eq!(run(&mut m, "strcspn", &[at.into(), SET.into()]), 30);

    // UTF-16, its units across the page end.
    let at = TEXT + 0x1FF4;
    put_wide(&mut m, at, "żółwżółw kot");
    put_wide(&mut m, SET, "wółż");
    assert_eq!(run(&mut m, "wcsspn", &[at.into(), SET.into()]), 8);
    put_wide(&mut m, SET, "t ");
    assert_eq!(run(&mut m, "wcscspn", &[at.into(), SET.into()]), 8);
    assert_eq!(run(&mut m, "wcspbrk", &[at.into(), SET.into()]), at + 16);
    put_wide(&mut m, SET, "q");
    assert_eq!(run(&mut m, "wcspbrk", &[at.into(), SET.into()]), 0);
    assert_eq!(run(&mut m, "wcscspn", &[at.into(), SET.into()]), 12);
}

#[test]
fn a_span_that_ends_early_reads_no_further_into_a_long_text() {
    let mut m = memory();
    let mut text = vec![b'x'; LONG];
    text[3] = b' ';
    put(&mut m, TEXT, &text);
    put(&mut m, SET, b"x");
    m.read = 0;
    assert_eq!(run(&mut m, "strspn", &[TEXT.into(), SET.into()]), 3);
    // (The set is read a page at a time.)
    assert!(m.read < 2 * 4096, "strspn read {} bytes", m.read);
    put(&mut m, SET, b" ");
    m.read = 0;
    assert_eq!(run(&mut m, "strcspn", &[TEXT.into(), SET.into()]), 3);
    assert_eq!(run(&mut m, "strpbrk", &[TEXT.into(), SET.into()]), TEXT + 3);
    assert!(m.read < 4 * 4096, "strcspn and strpbrk read {} bytes", m.read);
    // A span to the end still reads the whole text.
    put(&mut m, SET, b"x ");
    assert_eq!(run(&mut m, "strspn", &[TEXT.into(), SET.into()]), LONG as u32);
}

#[test]
fn strchr_reads_only_up_to_the_character_and_finds_the_terminator() {
    let mut m = memory();
    let mut text = vec![b'a'; LONG];
    text[10] = b'=';
    put(&mut m, TEXT, &text);
    m.read = 0;
    assert_eq!(run(&mut m, "strchr", &[TEXT.into(), u64::from(b'=')]), TEXT + 10);
    assert!(m.read < 4096, "strchr read {} bytes", m.read);
    assert_eq!(run(&mut m, "strchr", &[TEXT.into(), u64::from(b'#')]), 0);
    assert_eq!(run(&mut m, "strchr", &[TEXT.into(), 0]), TEXT + LONG as u32);
    // Only the low byte of the character counts.
    assert_eq!(run(&mut m, "strchr", &[TEXT.into(), 0x100 | u64::from(b'=')]), TEXT + 10);
    assert_eq!(run(&mut m, "strrchr", &[TEXT.into(), u64::from(b'a')]), TEXT + LONG as u32 - 1);
    put_wide(&mut m, SET, "ab=c");
    assert_eq!(run(&mut m, "wcschr", &[SET.into(), u64::from(b'=')]), SET + 4);
    assert_eq!(run(&mut m, "wcschr", &[SET.into(), 0]), SET + 8);
    assert_eq!(run(&mut m, "wcschr", &[SET.into(), 0x3D3D]), 0);
}

#[test]
fn the_counted_calls_read_no_further_than_their_count() {
    let mut m = memory();
    let mut text = vec![b'k'; LONG];
    text[..5].copy_from_slice(b"key=1");
    put(&mut m, TEXT, &text);
    put(&mut m, SET, b"key=2");
    m.read = 0;
    assert_eq!(run(&mut m, "strncmp", &[TEXT.into(), SET.into(), 4]), 0);
    assert_eq!(run(&mut m, "strncmp", &[TEXT.into(), SET.into(), 5]) as i32, -1);
    assert!(m.read < 4096, "strncmp read {} bytes", m.read);
    // A shorter string ends the comparison at its terminator.
    put(&mut m, SET, b"ke");
    assert_eq!(run(&mut m, "strncmp", &[TEXT.into(), SET.into(), 100]) as i32, 1);
    assert_eq!(run(&mut m, "_strnicmp", &[SET.into(), TEXT.into(), 2]), 0);
}
