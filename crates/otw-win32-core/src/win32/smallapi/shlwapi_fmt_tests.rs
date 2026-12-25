//! SHLWAPI's wnsprintfA/W and wvnsprintfA/W against Windows' answers to
//! `scripts/windows-oracle/wns2188.c` (#2188): every call the probe made,
//! with its arguments as the probe passed them, in a 32-bit and a 64-bit
//! process, replayed from testdata/wns2188-x86-windows.txt and
//! wns2188-x64-windows.txt.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{both, Sparse};
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/wns2188-x64-windows.txt");
const X86: &str = include_str!("testdata/wns2188-x86-windows.txt");

const BUF: u32 = 0x4000;
const FMT: u32 = 0x1000;
const TEXT: u32 = 0x1800;
const WTEXT: u32 = 0x1900;
const N: u32 = 0x1A00;
const VA: u32 = 0x2000;

/// An argument as the probe passed it.
#[derive(Clone, Copy)]
enum Arg {
    /// An int (its slot's upper half sign-filled, as a 64-bit program's
    /// may be).
    Int(i32),
    /// A LONGLONG: one slot, two of a 32-bit program.
    Long(i64),
    /// A pointer-sized value (an INT_PTR, a void *).
    Ptr(i64),
    /// A double: one slot, two of a 32-bit program.
    Double(f64),
    /// "abc", L"wide", the int `n`'s address, NULL.
    Text,
    Wide,
    NAt,
    Null,
}

/// `(format, the A functions' argument, the W functions')`, then 777, in
/// the probe's order (each made of the four functions).
fn calls() -> Vec<(&'static str, Arg, Option<Arg>)> {
    use Arg::*;
    let big = Long(0x12_3456_789A);
    let same = |format: &'static str, arg: Arg| (format, arg, Some(arg));
    vec![
        same("%d|%d", Int(42)),
        same("%d|%d", big),
        same("%u|%d", Int(-1)),
        same("%x|%d", Int(0xBEEF)),
        same("%ld|%d", Int(42)),
        same("%lx|%d", Int(0xBEEF)),
        same("%hd|%d", Int(0x12345)),
        same("%hu|%d", Int(0x12345)),
        same("%p|%d", Ptr(0x1234_5678)),
        same("%p|%d", Ptr(0x1234)),
        same("%p|%d", Ptr(-2)),
        same("%Id|%d", Ptr(-2)),
        same("%Iu|%d", Ptr(-2)),
        same("%Ix|%d", Ptr(-2)),
        same("%I32d|%d", Int(42)),
        same("%I32x|%d", Int(0xBEEF)),
        same("%I64d|%d", big),
        same("%I64u|%d", big),
        same("%I64x|%d", big),
        same("%I64X|%d", big),
        same("%lld|%d", big),
        same("%llx|%d", big),
        ("%s|%d", Text, Some(Wide)),
        same("%hs|%d", Text),
        same("%ls|%d", Wide),
        ("%S|%d", Wide, Some(Text)),
        same("%c|%d", Int(i32::from(b'q'))),
        same("%lc|%d", Int(i32::from(b'w'))),
        ("%5.2s|%d", Text, Some(Wide)),
        same("%-6d|%d", Int(5)),
        same("%#x|%d", Int(255)),
        same("%08lX|%d", Int(0xABCD)),
        same("%f|%d", Double(1.5)),
        same("%e|%d", Double(1.5)),
        same("%g|%d", Double(1.5)),
        same("%Lf|%d", Double(1.5)),
        same("%o|%d", Int(8)),
        same("%i|%d", Int(7)),
        same("%X|%d", Int(0xBEEF)),
        same("%.3d|%d", Int(7)),
        same("%.0d|%d", Int(0)),
        same("%+d|%d", Int(7)),
        same("% d|%d", Int(7)),
        same("%05d|%d", Int(-7)),
        same("%-05d|%d", Int(7)),
        same("%#o|%d", Int(8)),
        same("%#X|%d", Int(255)),
        same("%#x|%d", Int(0)),
        same("%.3x|%d", Int(0xA)),
        same("%5c|%d", Int(i32::from(b'q'))),
        same("%-3c|%d", Int(i32::from(b'q'))),
        // (The probe gave the W function the narrow text: not replayed.)
        ("%05s|%d", Text, None),
        same("%hc|%d", Int(i32::from(b'q'))),
        same("%wc|%d", Int(i32::from(b'w'))),
        same("%ws|%d", Wide),
        ("%C|%d", Int(i32::from(b'W')), Some(Int(i32::from(b'n')))),
        same("%E|%d", Double(1.5)),
        same("%G|%d", Double(1.5)),
        same("%b|%d", Int(5)),
        same("%Ld|%d", Int(5)),
        same("%qd|%d", big),
        same("%hhd|%d", Int(0x1234)),
        same("%I|%d", Int(5)),
        same("%Ip|%d", Ptr(0x1234_5678)),
        same("%lp|%d", Ptr(0x1234_5678)),
        same("%10p|%d", Ptr(0x1234_5678)),
        same("%-20p|%d", Ptr(0x1234_5678)),
        same("%#p|%d", Ptr(0x1234_5678)),
        same("%*d|%d", Int(5)),
        same("%.*d|%d", Int(5)),
        same("%%|%d", Int(5)),
        same("%I64|%d", Int(5)),
        same("%-+5d|%d", Int(7)),
        same("%u|%d", Int(-7)),
    ]
}

/// The probe's calls after those: (function, format as printed, format,
/// arguments).
fn singles() -> Vec<(&'static str, &'static str, &'static str, Vec<Arg>)> {
    use Arg::*;
    vec![
        ("wnsprintfA", "ab%ncd|%d", "ab%ncd|%d", vec![NAt, Int(777)]),
        ("wnsprintfW", "ab%ncd|%d", "ab%ncd|%d", vec![NAt, Int(777)]),
        ("wnsprintfA", "%*d(5, 42)|%d", "%*d|%d", vec![Int(5), Int(42), Int(777)]),
        ("wnsprintfA", "%.*d(4, 42)|%d", "%.*d|%d", vec![Int(4), Int(42), Int(777)]),
    ]
}

/// The NULL strings, last.
fn nulls() -> Vec<(&'static str, Arg, Option<Arg>)> {
    vec![("%.2s|%d", Arg::Null, Some(Arg::Null)), ("%s|%d", Arg::Null, Some(Arg::Null)), ("%ls|%d", Arg::Null, Some(Arg::Null))]
}

/// The slots `args` take in a process of `x64`.
fn slots(args: &[Arg], x64: bool) -> Vec<u64> {
    let mut out = Vec::new();
    for &arg in args {
        let mut two = |value: u64| {
            if x64 {
                out.push(value);
            } else {
                out.extend([value & 0xFFFF_FFFF, value >> 32]);
            }
        };
        match arg {
            Arg::Int(value) => {
                if x64 {
                    out.push(value as i64 as u64);
                } else {
                    out.push(u64::from(value as u32));
                }
            }
            Arg::Long(value) => two(value as u64),
            Arg::Double(value) => two(value.to_bits()),
            Arg::Ptr(value) => out.push(if x64 { value as u64 } else { u64::from(value as u32) }),
            Arg::Text => out.push(u64::from(TEXT)),
            Arg::Wide => out.push(u64::from(WTEXT)),
            Arg::NAt => out.push(u64::from(N)),
            Arg::Null => out.push(0),
        }
    }
    out
}

/// `name` called as the process's program calls it, its arguments whole.
fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> i32 {
    if m.1 == 8 {
        let wide = Args::new(args.to_vec(), true);
        crate::win32::x64::call(ctx, m, "SHLWAPI.dll", &ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name}")).value as i32
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        crate::win32::nt6::testing::call32(ctx, m, "SHLWAPI.dll", name, &narrow) as i32
    }
}

/// The text at BUF as the probe prints it: printable ASCII as it is, a
/// W function's other units `\uXXXX`, an A function's bytes `\xNN`.
fn printed(m: &mut Sparse, wide: bool) -> String {
    let units: Vec<u32> = if wide {
        crate::win32::unicode::read_wstr(m, BUF).into_iter().map(u32::from).collect()
    } else {
        crate::win32::read_cstr(m, BUF).into_iter().map(u32::from).collect()
    };
    units
        .into_iter()
        .map(|c| match c {
            0x20..=0x7E if c != 0x22 && c != 0x5C => (c as u8 as char).to_string(),
            _ if wide => format!("\\u{c:04X}"),
            _ => format!("\\x{c:02X}"),
        })
        .collect()
}

/// `name` of `format` and `args` (then nothing else): its line as the
/// probe prints it.
fn line(ctx: &ApiContext, m: &mut Sparse, name: &str, printed_format: &str, format: &str, args: &[Arg]) -> String {
    let wide = name.ends_with('W');
    let x64 = m.1 == 8;
    let units: Vec<u8> = if wide { format.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [format.as_bytes(), &[0]].concat() };
    m.write_bytes(FMT, &units).unwrap();
    m.write_bytes(BUF, &[0; 256]).unwrap();
    let _ = m.write_u32(N, u32::MAX);
    let values = slots(args, x64);
    // (A slot past the arguments reads 0, as the probe's did.)
    m.write_bytes(VA, &[0; 256]).unwrap();
    let ret = if name.starts_with("wv") {
        let size = if x64 { 8 } else { 4 };
        for (i, &value) in values.iter().enumerate() {
            let at = VA + (i as u32) * size;
            if x64 {
                m.write_bytes(at, &value.to_le_bytes()).unwrap();
            } else {
                m.write_u32(at, value as u32).unwrap();
            }
        }
        call(ctx, m, name, &[u64::from(BUF), 100, u64::from(FMT), u64::from(VA)])
    } else {
        let mut all = vec![u64::from(BUF), 100, u64::from(FMT)];
        all.extend(values);
        all.resize(19, 0);
        call(ctx, m, name, &all)
    };
    format!("{name} {printed_format} -> ret={ret} out=\"{}\"", printed(m, wide))
}

#[test]
fn wnsprintf_formats_each_conversion_as_windows_does() {
    let mut checked = 0;
    for ((ctx, mut m), windows) in both().into_iter().zip([X86, X64]) {
        m.write_bytes(TEXT, b"abc\0").unwrap();
        m.write_bytes(WTEXT, &"wide\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
        let mut ours = Vec::new();
        let four = |ctx: &ApiContext, m: &mut Sparse, ours: &mut Vec<Option<String>>, (format, a, w): (&str, Arg, Option<Arg>)| {
            for name in ["wnsprintfA", "wvnsprintfA"] {
                ours.push(Some(line(ctx, m, name, format, format, &[a, Arg::Int(777)])));
            }
            for name in ["wnsprintfW", "wvnsprintfW"] {
                ours.push(w.map(|w| line(ctx, m, name, format, format, &[w, Arg::Int(777)])));
            }
        };
        for entry in calls() {
            four(&ctx, &mut m, &mut ours, entry);
        }
        for (name, printed_format, format, args) in singles() {
            ours.push(Some(line(&ctx, &mut m, name, printed_format, format, &args)));
            if format.contains("%n") {
                // (No %n: the int is left as it was.)
                assert_eq!(m.read_u32(N), Some(u32::MAX), "{name} %n");
            }
        }
        for entry in nulls() {
            four(&ctx, &mut m, &mut ours, entry);
        }
        let theirs: Vec<&str> = windows.lines().filter(|l| l.starts_with("wnsprintf") || l.starts_with("wvnsprintf")).collect();
        assert_eq!(theirs.len(), ours.len(), "{} lines", m.1);
        for (theirs, ours) in theirs.iter().zip(ours) {
            // (The probe's `ab%ncd|%d`'s 777 is after an argument %n did
            // not take: the next slot's value, the int's address, shows.)
            let Some(ours) = ours else { continue };
            if theirs.contains("%ncd") {
                let text = |line: &str| line.split("out=\"").nth(1).and_then(|out| out.split('|').next()).map(String::from);
                assert_eq!(text(&ours), text(theirs), "{theirs}");
                continue;
            }
            assert_eq!(&ours, theirs);
            checked += 1;
        }
    }
    assert!(checked > 600, "{checked}");
}
