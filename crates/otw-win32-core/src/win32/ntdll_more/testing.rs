//! What the tests of these functions share: a 32-bit and a 64-bit
//! process with Windows' answers for each (testdata/conf2255-windows-x86.txt
//! and -x64.txt), a call as each program makes it, counted strings put in
//! memory, and buffers shown as `conf2255.c` prints them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use crate::win32::nt6::testing::Sparse;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("../testdata/conf2255-windows-x64.txt");
const X86: &str = include_str!("../testdata/conf2255-windows-x86.txt");

/// Windows' answers to the second probe, `ntdll2255.c`: both widths'.
pub const ROUND2: &str = include_str!("../testdata/ntdll2255-windows.txt");

/// A 32-bit and a 64-bit process, each with Windows' answers to it.
pub fn both() -> [(ApiContext, Sparse, &'static str); 2] {
    let (ctx32, m32) = crate::win32::nt6::testing::x86();
    let (ctx64, m64) = crate::win32::nt6::testing::x64();
    [(ctx32, m32, X86), (ctx64, m64, X64)]
}

/// What Windows printed after `key: ` (the line that starts so).
pub fn answer<'a>(windows: &'a str, key: &str) -> &'a str {
    let start = format!("{key}: ");
    windows.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("no line {key:?}"))
}

/// The words of [`answer`].
pub fn words<'a>(windows: &'a str, key: &str) -> Vec<&'a str> {
    answer(windows, key).split(' ').collect()
}

pub fn hex(word: &str) -> u32 {
    u32::from_str_radix(word, 16).unwrap_or_else(|_| panic!("{word:?} is no hex number"))
}

/// `ntdll!name` called as the process's program calls it: its value (a
/// 32-bit program's 64-bit arguments in two stack slots).
pub fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    if m.1 == 8 {
        let outcome = crate::win32::x64::call(ctx, m, "ntdll.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name} (64-bit)"));
        return outcome.wide.unwrap_or(u64::from(outcome.value));
    }
    let mut slots = Vec::new();
    for (index, &value) in args.iter().enumerate() {
        slots.push(value as u32);
        if super::joined(name).contains(&index) {
            slots.push((value >> 32) as u32);
        }
    }
    let count = SystemCalls::arg_count(ctx, "ntdll.dll", &import).unwrap_or_else(|| panic!("{name}: no 32-bit implementation"));
    assert_eq!(count, slots.len(), "{name}'s stack slots");
    let outcome = SystemCalls::call(ctx, m, "ntdll.dll", &import, &Args::narrow(&slots), 0).unwrap_or_else(|| panic!("{name} (32-bit)"));
    assert_eq!(outcome.arg_count, slots.len(), "{name} takes its arguments off");
    u64::from(outcome.value)
}

/// [`call`]'s low half: a status, a count, a BOOLEAN's byte in it.
pub fn status(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    call(ctx, m, name, args) as u32
}

/// A STRING or UNICODE_STRING at `va` over `bytes` (its buffer right
/// after it, `maximum` bytes long, '#' or U+2323 past the text as
/// `conf2255.c` fills its buffers).
pub fn counted(m: &mut Sparse, va: u64, bytes: &[u8], maximum: u16) -> u64 {
    let buffer = va + 0x20;
    let _ = m.write_bytes_at(buffer, &vec![0x23; usize::from(maximum).max(bytes.len()) + 32]);
    let _ = m.write_bytes_at(buffer, bytes);
    let mut header = (bytes.len() as u16).to_le_bytes().to_vec();
    header.extend_from_slice(&maximum.to_le_bytes());
    let _ = m.write_bytes_at(va, &header);
    let ptr = u64::from(m.1);
    let _ = m.write_bytes_at(va + ptr, &buffer.to_le_bytes()[..ptr as usize]);
    buffer
}

/// [`counted`] over UTF-16 text, with room for its terminator.
pub fn unicode(m: &mut Sparse, va: u64, text: &str) -> u64 {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    counted(m, va, &bytes, bytes.len() as u16 + 2)
}

/// The string's Length, MaximumLength and Buffer.
pub fn header(m: &mut Sparse, va: u64) -> (u16, u16, u64) {
    let bytes = m.read_bytes_at(va, 4).unwrap();
    let ptr = u64::from(m.1);
    let mut buffer = [0u8; 8];
    buffer[..ptr as usize].copy_from_slice(&m.read_bytes_at(va + ptr, ptr as usize).unwrap());
    (u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]]), u64::from_le_bytes(buffer))
}

/// NUL-terminated text at `va`.
pub fn text(m: &mut Sparse, va: u64, text: &str, wide: bool) {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect() } else { text.chars().map(|c| c as u8).chain(Some(0)).collect() };
    let _ = m.write_bytes_at(va, &bytes);
}

/// `count` bytes at `va` as `conf2255.c` prints them.
pub fn bytes(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count).unwrap_or_default().iter().map(|&b| if (0x20..0x7F).contains(&b) && b != b'\\' { (b as char).to_string() } else { format!("\\x{b:02X}") }).collect()
}

/// `count` UTF-16 units at `va` as `conf2255.c` prints them.
pub fn wides(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count * 2)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .map(|u| if (0x20..0x7F).contains(&u) && u != 0x5C { (u as u8 as char).to_string() } else { format!("\\u{u:04X}") })
        .collect()
}

/// UTF-16 units as `conf2255.c` prints them.
pub fn shown(units: &[u16]) -> String {
    units.iter().map(|&u| if (0x20..0x7F).contains(&u) && u != 0x5C { (u as u8 as char).to_string() } else { format!("\\u{u:04X}") }).collect()
}
