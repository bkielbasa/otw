//! What the tests of these functions share: a 32-bit and a 64-bit
//! process, a call as each program makes it (its import's way in), text
//! put in and read back, and Windows' answers (testdata/api1941-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use crate::win32::nt6::testing::Sparse;
use crate::{
    kernel::pe::ImportName,
    win32::{unicode, ApiContext, GuestMemory},
};

/// Windows' answers to `api1941.c` (the x86 run; the x64 run's are the
/// same but for the pointer size and the mask left in a failed call).
pub const WINDOWS: &str = include_str!("testdata/api1941-windows.txt");

/// Windows' answers to `gui2261.c` (the x64 run; where the x86 run's
/// differ the tests say so).
pub const GUI2261: &str = include_str!("testdata/gui2261-windows-x64.txt");

/// What `gui2261.c` printed after `case: `.
pub fn gui2261(case: &str) -> &'static str {
    let prefix = format!("{case}: ");
    GUI2261.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

/// The process's last error set to the probe's 0xBEEF (48879), `call`
/// made, and what the last error is then.
pub fn error_after<R>(ctx: &ApiContext, call: impl FnOnce() -> R) -> (R, u32) {
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let result = call();
    (result, ctx.shared.borrow().last_error)
}

/// A number as C's `%#x` prints it: 0 without the prefix.
pub fn c_hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

/// A 32-bit and a 64-bit process.
pub fn both() -> [(ApiContext, Sparse); 2] {
    [crate::win32::nt6::testing::x86(), crate::win32::nt6::testing::x64()]
}

/// `dll!name` called as the process's program calls it: what it gave
/// (the low half for a 64-bit one).
pub fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, m, dll, name, args) as u32
    }
}

/// `dll` imported by `ordinal`: its stack arguments (a 32-bit program's).
pub fn ordinal_count(dll: &str, ordinal: u16) -> Option<usize> {
    crate::win32::arg_count(dll, &ImportName::Ordinal(ordinal))
}

/// `text` at `va` as a W (or A) function takes it, with its terminator.
pub fn put(m: &mut Sparse, va: u32, text: &str, wide: bool) {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect() } else { ansi(text).into_iter().chain(Some(0)).collect() };
    let _ = m.write_bytes(va, &bytes);
}

/// `text` in the code page.
pub fn ansi(text: &str) -> Vec<u8> {
    unicode::wide_to_cp(unicode::ACP, &text.encode_utf16().collect::<Vec<_>>())
}

/// The text at `va`.
pub fn get(m: &mut Sparse, va: u32, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr(m, va))
    } else {
        String::from_utf16_lossy(&unicode::cp_to_wide(unicode::ACP, &crate::win32::read_cstr(m, va)))
    }
}

/// `count` characters at `va` as `api1941.c` shows a buffer: printable
/// ASCII as it is, a backslash doubled, others (the NUL too) `\uXXXX`.
pub fn shown(m: &mut Sparse, va: u32, count: usize, wide: bool) -> String {
    let size = if wide { 2 } else { 1 };
    let bytes = m.read_bytes(va, count * size).unwrap_or_default();
    let mut out = String::new();
    for i in 0..count {
        let c = if wide { u32::from(u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])) } else { u32::from(bytes[i]) };
        match c {
            0x5C => out.push_str("\\\\"),
            0x20..=0x7E if c != 0x22 => out.push(c as u8 as char),
            _ => out.push_str(&format!("\\u{c:04X}")),
        }
    }
    out
}

/// A buffer of `count` characters filled with '#', as `api1941.c` fills
/// its buffers first.
pub fn fill(m: &mut Sparse, va: u32, count: usize, wide: bool) {
    let bytes: Vec<u8> = if wide { (0..count).flat_map(|_| [b'#', 0]).collect() } else { vec![b'#'; count] };
    let _ = m.write_bytes(va, &bytes);
}

/// The lines of Windows' answers that start with `prefix`.
pub fn lines(prefix: &str) -> Vec<&'static str> {
    WINDOWS.lines().filter(|line| line.starts_with(prefix)).collect()
}

/// The value after `key=` in a line (up to the next space).
pub fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("{key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 1;
    line[at..].split(' ').next().unwrap()
}

/// The text a line shows in quotes after `key=` (out="...").
pub fn quoted<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("{key}=\"")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    let rest = &line[at..];
    &rest[..rest.rfind('"').unwrap()]
}

/// A text as `api1941.c` shows it, read back (`\uXXXX`, `\\`).
pub fn unshown(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('u') => {
                let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
            }
            other => panic!("{other:?} in {text}"),
        }
    }
    out
}
