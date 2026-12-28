//! FormatMessage with FORMAT_MESSAGE_FROM_SYSTEM (#2501), against what
//! Windows printed (`testdata/fmtsys2501-windows.txt`, the probe
//! `scripts/windows-oracle/fmtsys2501.c`): every kept line is replayed in
//! 64- and 32-bit processes, each "seq" line in a process of its own, on
//! files built here with the probe's resources.
//!
//! Left out: the length of the message 2401, which OTW words otherwise
//! (#2521).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::resources2450::{dll, file, Res, K};
use super::Proc;
use crate::kernel::memory::GuestMemory;
use crate::win32::sysmsg;

const WINDOWS: &str = include_str!("testdata/fmtsys2501-windows.txt");

/// Where the tests keep a call's text and its allocated buffer's pointer.
const BUFFER: u32 = 0x11_4000;
const POINTER: u32 = 0x11_5000;
const LIST: u32 = 0x11_6000;
/// What the probe has in the pointer before a call.
const KEPT: u32 = 0x1234;

/// The kept lines that start with `kind`, without it.
fn lines(kind: &'static str) -> impl Iterator<Item = &'static str> {
    WINDOWS.lines().filter_map(move |line| line.strip_prefix(kind))
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("{text:?}"))
}

/// A message table with the message 1 alone.
fn table(text: &str) -> Vec<u8> {
    let units: Vec<u8> = text.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
    let mut table: Vec<u8> = [1u32, 1, 1, 16].into_iter().flat_map(u32::to_le_bytes).collect();
    table.extend((4 + units.len() as u16).to_le_bytes());
    table.extend(1u16.to_le_bytes());
    table.extend(units);
    table
}

/// The probe's files 0 to 4.
fn files(wide: bool) {
    let message = |name: u32, lang: u16, text: &str| -> Res { (K::I(11), K::I(name), lang, table(text)) };
    let sets: [Vec<Res>; 5] = [
        vec![],
        vec![(K::I(10), K::I(1), 0x409, table("en"))],
        vec![message(2, 0x409, "en")],
        vec![message(1, 0x409, "en"), message(1, 0x415, "pl")],
        vec![message(1, 0x415, "pl")],
    ];
    for (n, set) in sets.iter().enumerate() {
        file(&format!("C:\\w\\{n}.dll"), &dll(wide, set));
    }
}

/// The probe's `one_call`: `call` ("w3s:2:415") and what it gave.
fn one_call(p: &mut Proc, files: &mut [u64; 5], call: &str) -> String {
    let (form, module, system) = (&call[..1], &call[1..2], &call[2..3]);
    let (id, lang) = call[4..].split_once(':').unwrap();
    let (is_wide, allocate) = (form.eq_ignore_ascii_case("w"), form == "W" || form == "A");
    // FORMAT_MESSAGE_IGNORE_INSERTS.
    let mut flags = 0x200u64;
    let mut source = 0;
    if module != "-" {
        flags |= 0x800;
        let n: usize = module.parse().unwrap();
        if files[n] == 0 {
            let path = p.text(&format!("C:\\w\\{n}.dll"));
            files[n] = p.k32("LoadLibraryExA", &[path, 0, 2]);
            assert_ne!(files[n], 0, "{call}");
        }
        source = files[n];
    }
    if system == "s" {
        flags |= 0x1000;
    }
    if allocate {
        flags |= 0x100;
    }
    p.m.write_bytes(BUFFER, b"?\0?\0").unwrap();
    p.m.write_bytes(POINTER, &u64::from(KEPT).to_le_bytes()).unwrap();
    let (at, size) = if allocate { (POINTER, 0) } else { (BUFFER, 512) };
    let name = if is_wide { "FormatMessageW" } else { "FormatMessageA" };
    let (length, error) = p.call("kernel32.dll", name, &[flags, source, u64::from(hex(id)), u64::from(hex(lang)), u64::from(at), size, 0]);
    let pointer = p.word(POINTER);
    if length == 0 {
        let after = match (allocate, pointer) {
            (true, 0) => "/null",
            (true, _) => "/kept",
            (false, _) => if p.m.read_bytes(BUFFER, 4).unwrap() == *b"?\0?\0" { "" } else { "/written" },
        };
        return format!("err{error}{after}");
    }
    assert_eq!(error, super::UNTOUCHED, "{call}: a call that succeeds leaves the last error");
    let text = if allocate { pointer } else { u64::from(BUFFER) };
    let text = if is_wide {
        String::from_utf16(&crate::win32::unicode::read_wstr_at(&mut p.m, text)).unwrap()
    } else {
        String::from_utf8(crate::win32::read_cstr_at(&mut p.m, text)).unwrap()
    };
    assert_eq!(text.len() as u64, length, "{call}: {text:?}");
    if text == "en" || text == "pl" { text } else { format!("sys{length}") }
}

fn both(name: &str, test: impl Fn(bool)) {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("{name}-{}", if wide { 64 } else { 32 }));
        test(wide);
    }
}

#[test]
fn a_systems_message_is_there_by_language_and_number_as_on_windows() {
    both("fmtsys2501", |wide| {
        files(wide);
        let mut seen = 0;
        for windows in lines("seq: ") {
            let mut p = Proc::new(wide);
            let mut loaded = [0; 5];
            let mut ours = Vec::new();
            for part in windows.split(' ') {
                let (call, _) = part.rsplit_once('=').unwrap();
                let answer = if let Some(name) = call.strip_prefix("ui=") {
                    let list: Vec<u8> = name.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
                    p.m.write_bytes(LIST, &list).unwrap();
                    p.k32("SetThreadPreferredUILanguages", &[8, u64::from(LIST), 0]).to_string()
                } else if let Some(lcid) = call.strip_prefix("loc=") {
                    p.k32("SetThreadLocale", &[u64::from(hex(lcid))]).to_string()
                } else if call == "thread" {
                    p.m.thread += 1;
                    "1".to_string()
                } else {
                    one_call(&mut p, &mut loaded, call)
                };
                ours.push(format!("{call}={answer}"));
            }
            assert_eq!(ours.join(" "), windows, "{} bits", if wide { 64 } else { 32 });
            p.end();
            seen += 1;
        }
        assert_eq!(seen, 62, "the kept lines");
    });
}

#[test]
fn otws_texts_are_as_long_as_windows() {
    both("fmtsys2501-lengths", |wide| {
        let mut p = Proc::new(wide);
        let mut seen = 0;
        for part in lines("lengths: ").next().unwrap().split(' ') {
            let (code, length) = part.split_once('=').unwrap();
            let code: u32 = code.parse().unwrap();
            assert!(crate::win32::misc::system_message(code).is_some(), "{code}: OTW has a text of its own");
            seen += 1;
            if code == 2401 {
                continue;
            }
            assert_eq!(one_call(&mut p, &mut [0; 5], &format!("w-s:{code:X}:0")), format!("sys{length}"), "{code}");
        }
        assert_eq!(seen, 52);
        p.end();
    });
}

#[test]
fn each_language_id_gives_a_new_process_what_it_gives_on_windows() {
    let mut seen = 0;
    for line in lines("langs ") {
        let (what, rest) = line.split_once(" err").unwrap();
        let (error, ranges) = rest.split_once(": ").unwrap();
        let step = if what.starts_with("sub-of-") { 0x400 } else { 1 };
        for range in ranges.split(' ') {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            for lang in (hex(first)..=hex(last)).step_by(step) {
                let ctx = crate::win32::ApiContext::default();
                let ours = sysmsg::message(&ctx, 2, lang as u16).err().unwrap_or(0);
                assert_eq!(ours, error.parse::<u32>().unwrap(), "{what}: 0x{lang:X}");
                seen += 1;
            }
        }
    }
    assert_eq!(seen, 2 * 0x400 + 4 * 0x40, "every ID the probe asked for");
}

#[test]
fn a_number_is_there_where_windows_has_a_message_of_it() {
    // The ends of ranges, a gap, and a high word that is not listed.
    for (id, there) in [(0, true), (0x22, true), (0x23, false), (0x24, true), (0x25, false), (0x3DF8, true), (0x3DF9, false), (12345, false)] {
        assert_eq!(sysmsg::exists(id), there, "{id:#X}");
        assert_eq!(sysmsg::exists(0x8007_0000 | id), there, "{id:#X} as an HRESULT");
    }
    for (id, there) in [(0x8000_4005, true), (0x8000_FFFF, true), (0x887A_0005, true), (0xC007_0002, false), (0x7_0002, false), (0x2482_0003, false), (u32::MAX, false)] {
        assert_eq!(sysmsg::exists(id), there, "{id:#X}");
    }
    let ctx = crate::win32::ApiContext::default();
    // An HRESULT's text is its Win32 error's; a message Windows has and
    // OTW has no text of is told by the number asked for.
    assert_eq!(sysmsg::message(&ctx, 0x8007_0005, 0).unwrap(), "Access is denied.\r\n");
    assert_eq!(sysmsg::message(&ctx, 7, 0x409).unwrap(), "Error 7.\r\n");
    assert_eq!(sysmsg::message(&ctx, 0x8007_0007, 0).unwrap(), "Error 2147942407.\r\n");
}
