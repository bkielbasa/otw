//! CryptBinaryToString as Windows answers (#2841; `b2s2841.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{call32, last_error, x86, High};

const WINDOWS: &str = include_str!("testdata/b2s2841-windows.txt");

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    line.split(' ').find_map(|f| f.strip_prefix(name)?.strip_prefix('=')).unwrap_or_else(|| panic!("{name} in {line}"))
}

fn number(line: &str, name: &str) -> u32 {
    field(line, name).parse().unwrap()
}

/// The bytes the probe turned into text.
fn data(len: u32) -> Vec<u8> {
    (0..len).map(|i| (0x15 * i + 0x07) as u8).collect()
}

fn escaped(text: &[u8]) -> String {
    text.iter()
        .map(|&b| match b {
            b'\r' => "\\r".to_string(),
            b'\n' => "\\n".to_string(),
            b'\t' => "\\t".to_string(),
            b'\\' => "\\\\".to_string(),
            32..=126 => char::from(b).to_string(),
            _ => format!("\\x{b:02x}"),
        })
        .collect()
}

fn fnv(text: &[u8]) -> u32 {
    text.iter().fold(2_166_136_261, |h, &b| (h ^ u32::from(b)).wrapping_mul(16_777_619))
}

/// Every format and line end over the lengths measured, the refused ones
/// too, for a 32-bit program's A and W calls.
#[test]
fn every_format_makes_windows_text() {
    let (ctx, mut m) = x86();
    let (bytes_at, length, out) = (0x1000, 0x100, 0x1_0000);
    let mut seen = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("text ")) {
        let (len, flags) = (number(line, "bytes"), u32::from_str_radix(field(line, "flags"), 16).unwrap());
        let bytes = data(len);
        m.write_bytes(bytes_at, &bytes).unwrap();
        m.write_u32(length, 0).unwrap();
        let ask = call32(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringA", &[bytes_at, len, flags, 0, length]);
        assert_eq!(ask, u64::from(number(line, "ask")), "{line}");
        assert_eq!(m.read_u32(length), Some(number(line, "need")), "{line}");
        seen += 1;
        if ask == 0 {
            assert_eq!(last_error(&ctx), number(line, "error"), "{line}");
            continue;
        }
        m.write_u32(length, 0x8000).unwrap();
        m.write_bytes(out, &[b'Z'; 0x8000]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringA", &[bytes_at, len, flags, out, length]), 1);
        let size = number(line, "size");
        assert_eq!(m.read_u32(length), Some(size), "{line}");
        let text = m.read_bytes(out, size as usize).unwrap();
        assert_eq!(format!("{:08x}", fnv(&text)), field(line, "hash"), "{line}\n{}", escaped(&text));
        assert_eq!(u32::from(m.read_bytes(out + size, 1).unwrap()[0]), number(line, "end"), "{line}");
        let printed = line.split_once("hash=").unwrap().1.split_once(' ').unwrap().1;
        assert!(printed == "..." || printed == escaped(&text), "{line}");
        if field(line, "wide") == "1" {
            m.write_u32(length, 0x8000).unwrap();
            assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringW", &[bytes_at, len, flags, out, length]), 1);
            assert_eq!(m.read_u32(length), Some(size), "{line}");
            let wide: Vec<u8> = text.iter().chain(&[0]).flat_map(|&b| [b, 0]).collect();
            assert_eq!(m.read_bytes(out, wide.len()).unwrap(), wide, "{line}");
        }
    }
    assert_eq!(seen, 172, "texts measured");
}

/// Buffers with too little room, and what is missing or unknown: the size
/// left, the bytes touched and the error.
#[test]
fn a_short_buffer_is_left_as_windows_leaves_it() {
    let cases: [(&str, u32, u32, u32, bool, bool); 13] = [
        // (the probe's name, bytes there, bytes, flags, a buffer, a size)
        ("fits", 1, 3, 1, true, true),
        ("one short", 1, 3, 1, true, true),
        ("no room", 1, 3, 1, true, true),
        ("header short", 1, 3, 0, true, true),
        ("binary fits", 1, 3, 2, true, true),
        ("binary short", 1, 3, 2, true, true),
        ("no length", 1, 3, 1, true, false),
        ("no bytes", 0, 3, 1, true, true),
        ("no bytes none", 0, 0, 1, true, true),
        ("none", 1, 0, 1, true, true),
        ("bad format", 1, 3, 0x20, true, true),
        ("bad format ask", 1, 3, 0x20, false, true),
        ("any", 1, 3, 7, true, true),
    ];
    for (name, there, len, flags, buffer, length) in cases {
        let line = WINDOWS.lines().find(|l| l.starts_with(&format!("edge {name} size="))).unwrap();
        let (ctx, mut m) = x86();
        ctx.shared.borrow_mut().last_error = 12345;
        m.write_bytes(0x1000, &data(3)).unwrap();
        m.write_bytes(0x2000, &[b'Z'; 256]).unwrap();
        m.write_u32(0x100, number(line, "size")).unwrap();
        let args = [there * 0x1000, len, flags, u32::from(buffer) * 0x2000, u32::from(length) * 0x100];
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringA", &args), u64::from(number(line, "ok")), "{line}");
        assert_eq!(last_error(&ctx), number(line, "error"), "{line}");
        assert_eq!(m.read_u32(0x100), Some(number(line, "n")), "{line}");
        let touched = m.read_bytes(0x2000, 256).unwrap().iter().rposition(|&b| b != b'Z').map_or(0, |at| at as u32 + 1);
        assert_eq!(touched, number(line, "touched"), "{line}");
    }
}

/// A certificate in PEM form for a 64-bit program, everything above 4 GiB,
/// as Godot asks for it.
#[test]
fn a_64_bit_program_gets_pem_text() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let at = 0x8_0000_0000u64;
    m.write_bytes_at(at, &data(17)).unwrap();
    let mut call = |m: &mut High, out: u64| {
        let args = Args::new(vec![at, 17, u64::from(NOCR), out, at + 0x100], true);
        SystemCalls::call(&ctx, m, "CRYPT32.dll", &ImportName::ByName("CryptBinaryToStringA".into()), &args, 0).unwrap().value
    };
    m.write_u32_at(at + 0x100, 0).unwrap();
    assert_eq!(call(&mut m, 0), 1);
    assert_eq!(m.read_u32_at(at + 0x100), Some(80));
    assert_eq!(call(&mut m, at + 0x200), 1);
    let text = b"-----BEGIN CERTIFICATE-----\nBxwxRltwhZqvxNnuAxgtQlc=\n-----END CERTIFICATE-----\n\0";
    assert_eq!(m.read_bytes_at(at + 0x200, 80), Some(text.to_vec()));
}
