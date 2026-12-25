//! QueryDosDeviceA and W (#1410, #1527), replayed against what Windows
//! printed for `scripts/windows-oracle/view1409.c`'s `dosdevices1527` round
//! (`testdata/dosdevices1527-windows-x64.txt` and `-x86.txt`, Server 2022).
//!
//! The runner's own list (its count, its drives, its serial ports and
//! disks) is not OTW's: the list is compared as what the probe printed of
//! it (which standard names and drives it has, how it ends, the buffers
//! that are too short and the ones that fit).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views as Memory;

const X64: &str = include_str!("../testdata/dosdevices1527-windows-x64.txt");
const X86: &str = include_str!("../testdata/dosdevices1527-windows-x86.txt");

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The kept line that starts `key`, its parts after the heading.
fn line<'a>(windows: &'a str, key: &str) -> Vec<&'a str> {
    let line = windows.lines().find(|l| l.starts_with(key)).unwrap_or_else(|| panic!("{key}"));
    line[key.len()..].split("; ").map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// The probe's `sizes` parts for the whole list asked with each of its
/// sizes, W or A (as OTW answers).
fn size_parts(wide: bool) -> Vec<String> {
    let full = dos_query(None, 65536, wide).0 as i64;
    let mut parts = Vec::new();
    for (index, size) in [0, 1, 2, 3, full - 3, full - 2, full - 1, full, full + 1, full + 100].into_iter().enumerate() {
        let (value, error, stored) = dos_query(None, size as u32, wide);
        let shown = if index < 4 { format!("{size}") } else { format!("full{}", size - full) };
        let ret = if value as i64 == full { "full0".to_string() } else { value.to_string() };
        let written = stored.len() as i64;
        // (Windows' `written full-N` of a short list depends on its last
        // names: those are compared as "less than the whole".)
        let written = if written == full { "full+0".to_string() } else if written == 0 { "0".into() } else { "partial".into() };
        parts.push(format!("size {shown} ret {ret} err {error} written {written} nuls-at-end {}", u8::from(stored.len() >= 2 && stored[stored.len() - 2..] == [0, 0])));
    }
    parts
}

/// A kept `sizes` part as `size_parts` shows it.
fn kept_size(part: &str) -> String {
    let words: Vec<&str> = part.split(' ').collect();
    let written = match words[7] {
        "0" | "full+0" => words[7],
        _ => "partial",
    };
    format!("{} {} {} {} {} {} {} {written} {} {}", words[0], words[1], words[2], words[3], words[4], words[5], words[6], words[8], words[9])
}

fn sizes(windows: &str, key: &str, wide: bool) {
    // (The A line's first parts are `full ok err 0` and `same-as-w 1`.)
    let kept: Vec<String> = line(windows, key).into_iter().filter(|p| p.starts_with("size ")).map(kept_size).collect();
    let ours = size_parts(wide);
    assert_eq!(kept.len(), ours.len());
    for (o, k) in ours.iter().zip(&kept) {
        assert_eq!(o, k);
    }
}

#[test]
fn the_list_of_every_name_is_cut_or_whole_as_on_windows() {
    for windows in [X64, X86] {
        sizes(windows, "dosdevices1527 sizes w:", true);
        sizes(windows, "dosdevices1527 sizes a:", false);
    }
}

/// The probe's `list` line: the names and the way the list ends.
#[test]
fn the_list_holds_the_standard_names_and_the_drives() {
    let (n, error, list) = dos_query(None, 65536, true);
    assert_eq!((error, list[list.len() - 2..].to_vec()), (0, vec![0, 0]));
    assert_eq!(n as usize, list.len());
    let names: Vec<String> = list.split(|&u| u == 0).take_while(|n| !n.is_empty()).map(String::from_utf16_lossy).collect();
    assert_eq!(names, dos_device_names());
    let kept = line(X64, "dosdevices1527 list:").join("; ");
    assert!(kept.contains("ends-double-nul 1"));
    // The standard names there are on the runner (it has no COM1, LPT1).
    for name in ["NUL", "CON", "PRN", "AUX", "PIPE", "MAILSLOT", "UNC", "GLOBALROOT", "PhysicalDrive0", "C:"] {
        assert!(kept.contains(&format!("{name} yes")), "{name} on Windows");
        assert!(names.iter().any(|n| n == name), "{name} here");
    }
    assert!(names.iter().all(|n| n != "COM1" && n != "LPT1"));
}

/// Each name of the list answers when asked alone, W and A the same.
#[test]
fn every_name_of_the_list_answers_alone() {
    for name in dos_device_names() {
        let w = dos_query(Some(&wide(&name)), 300, true);
        assert_eq!(w.1, 0, "{name}");
        assert_eq!(w.0 as usize, w.2.len(), "{name}");
        assert_eq!(dos_query(Some(&wide(&name)), 300, false), w, "{name}");
        assert_eq!(dos_query(Some(&wide(&name.to_ascii_lowercase())), 300, true), w, "{name}");
    }
}

/// The probe's `named` line: a name asked alone, W and A, with short
/// buffers.
fn named_parts() -> Vec<String> {
    let mut parts = Vec::new();
    for asked in ["C:", "c:", "C:\\", "C", "Q:", "NUL", "nul", "PIPE"] {
        let w = dos_query(Some(&wide(asked)), 300, true);
        let a = dos_query(Some(&wide(asked)), 300, false);
        parts.push(format!("{asked} full w {} err {} a {} err {}", w.0, w.1, a.0, a.1));
        if w.0 == 0 {
            continue;
        }
        let full = i64::from(w.0);
        for (t, size) in [0, 1, full - 2, full - 1].into_iter().enumerate() {
            let w = dos_query(Some(&wide(asked)), size as u32, true);
            let a = dos_query(Some(&wide(asked)), size as u32, false);
            let (l, against) = if t < 2 { ("", 0) } else { ("full", full) };
            parts.push(format!(
                "{asked} size {l}{} w {} err {} written {} a {} err {} written {}",
                size - against,
                w.0,
                w.1,
                if t < 2 { w.2.len().to_string() } else { format!("full{}", w.2.len() as i64 - against) },
                a.0,
                a.1,
                if t < 2 { a.2.len().to_string() } else { format!("full{}", a.2.len() as i64 - against) },
            ));
        }
    }
    parts
}

#[test]
fn a_name_asked_alone_is_answered_as_on_windows() {
    for windows in [X64, X86] {
        let kept: Vec<String> = line(windows, "dosdevices1527 named:").into_iter().map(String::from).collect();
        assert_eq!(named_parts(), kept);
    }
}

/// The probe's `targets` line: what the standard names are.
#[test]
fn the_standard_names_are_the_devices_windows_names() {
    let drive = TestDir::drive("dos-devices-1527");
    let _ = &drive;
    let mut ours = Vec::new();
    for name in ["NUL", "CON", "PRN", "AUX", "COM1", "LPT1", "PIPE", "MAILSLOT", "UNC", "GLOBALROOT", "PhysicalDrive0", "C:", "CONIN$", "CONOUT$", "LPT2", "SystemRoot", "Global", "Local"] {
        let (value, error, stored) = dos_query(Some(&wide(name)), 1024, true);
        if value == 0 {
            ours.push(format!("{name} err {error}"));
            continue;
        }
        let device = String::from_utf16_lossy(&stored[..stored.len() - 2]);
        let shown = if device.starts_with("\\Device\\HarddiskVolume") {
            "\\Device\\HarddiskVolume<N>".to_string()
        } else if device.starts_with("\\Device\\Harddisk") {
            "\\Device\\Harddisk<N>\\DR<N>".to_string()
        } else {
            device.clone()
        };
        ours.push(format!("{name} {shown} targets {} len+{}", u8::from(!device.is_empty()), value as usize - device.len()));
    }
    for windows in [X64, X86] {
        // (COM2 is a serial port of the runner.)
        let kept: Vec<String> = line(windows, "dosdevices1527 targets:").into_iter().filter(|p| !p.starts_with("COM2") && !p.starts_with("Volume{")).map(String::from).collect();
        assert_eq!(ours, kept);
    }
}

/// Both functions through the call table, 32- and 64-bit callers: the
/// whole list, a short buffer (A nothing, W the names that fit), a name.
#[test]
fn query_dos_device_a_and_w_write_the_list_to_the_guest() {
    const NAME: u32 = 0x2200;
    const BUFFER: u32 = 0x4000;
    for is_wide in [false, true] {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = is_wide;
        let mut m = Memory::new(if is_wide { 8 } else { 4 });
        let ask = |m: &mut Memory, function: &str, name: u32, room: u64| -> (u64, u32) {
            // (A 64-bit program's last error is its TEB's.)
            let reset = ImportName::ByName("SetLastError".into());
            let _ = SystemCalls::call(&ctx, m, "kernel32.dll", &reset, &Args::from_wide(&[0], is_wide), 0);
            ctx.shared.borrow_mut().last_error = 0;
            let outcome = SystemCalls::call(&ctx, m, "kernel32.dll", &ImportName::ByName(function.into()), &Args::from_wide(&[u64::from(name), u64::from(BUFFER), room], is_wide), 0).unwrap();
            (if is_wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }, ctx.shared.borrow().last_error)
        };
        let expected: Vec<u8> = dos_device_names().iter().flat_map(|n| n.bytes().chain([0])).chain([0]).collect();
        let full = expected.len() as u64;
        m.write_bytes(BUFFER, &[0x2A; 0x400]).unwrap();
        assert_eq!(ask(&mut m, "QueryDosDeviceA", 0, 0x400), (full, 0));
        assert_eq!(m.read_bytes(BUFFER, expected.len()).unwrap(), expected);
        m.write_bytes(BUFFER, &[0x2A; 0x400]).unwrap();
        assert_eq!(ask(&mut m, "QueryDosDeviceA", 0, full - 1), (0, 122));
        assert_eq!(m.read_bytes(BUFFER, 4).unwrap(), [0x2A; 4], "a short A buffer is left alone");
        m.write_bytes(BUFFER, &[0x2A; 0x400]).unwrap();
        assert_eq!(ask(&mut m, "QueryDosDeviceW", 0, full), (full, 0));
        let units: Vec<u16> = m.read_bytes(BUFFER, 2 * expected.len()).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(units, expected.iter().map(|&b| u16::from(b)).collect::<Vec<_>>());
        m.write_bytes(BUFFER, &[0x2A; 0x400]).unwrap();
        assert_eq!(ask(&mut m, "QueryDosDeviceW", 0, full - 1), (0, 122));
        assert_eq!(m.read_bytes(BUFFER, 8).unwrap(), [b'N', 0, b'U', 0, b'L', 0, 0, 0]);
        m.write_bytes(NAME, b"NUL\0").unwrap();
        m.write_bytes(BUFFER, &[0x2A; 0x400]).unwrap();
        assert_eq!(ask(&mut m, "QueryDosDeviceA", NAME, 100), (14, 0));
        assert_eq!(m.read_bytes(BUFFER, 14).unwrap(), b"\\Device\\Null\0\0");
    }
}

const SIZES64: &str = include_str!("../testdata/dos1535-windows-x64.txt");
const SIZES32: &str = include_str!("../testdata/dos1535-windows-x86.txt");

/// A kept run's name lengths and its (size, characters stored) steps of
/// the W function and of the A function.
fn size_steps(kept: &str) -> (Vec<usize>, Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let lengths = kept.lines().find(|l| l.starts_with("dos names=")).and_then(|l| l.split("lengths:").nth(1)).unwrap();
    let lengths: Vec<usize> = lengths.split_whitespace().map(|n| n.parse().unwrap()).collect();
    let steps = |prefix: &str| -> Vec<(usize, usize)> {
        kept.lines()
            .filter_map(|l| l.strip_prefix(prefix))
            .filter_map(|l| l.split_whitespace().next())
            .map(|step| {
                let (size, written) = step.split_once('=').unwrap();
                (size.parse().unwrap(), written.parse().unwrap())
            })
            .collect()
    };
    (lengths, steps("  w "), steps("  a "))
}

fn names_of(lengths: &[usize]) -> Vec<Vec<u16>> {
    lengths.iter().map(|&n| vec![u16::from(b'a'); n]).collect()
}

/// QueryDosDevice(NULL, buffer, size) of a list of 148 names on Windows
/// Server 2022 (64- and 32-bit processes): nothing below the first name
/// (6 characters) with its NUL and 6 more (29 more in a 32-bit process),
/// then that name, up to the size where Windows' first block of the
/// directory fits, which OTW's one block of names does not have; the whole
/// list from its length (#1535). The A function: nothing until the whole.
#[test]
fn a_short_buffer_gets_the_first_name_as_on_windows() {
    for (kept, x64) in [(SIZES64, true), (SIZES32, false)] {
        let (lengths, w, a) = size_steps(kept);
        let names = names_of(&lengths);
        let whole = lengths.iter().map(|n| n + 1).sum::<usize>() + 1;
        let first_block = w.iter().find(|(_, written)| *written > lengths[0] + 1).map(|(size, _)| *size).unwrap();
        assert!(first_block > 1000, "the first name stays alone for a buffer of 1000");
        for size in (0..first_block).chain([whole, whole + 1, whole + 100]) {
            let at = w.iter().rev().find(|(from, _)| *from <= size).map_or(0, |(_, written)| *written);
            let (stored, is_whole) = dos_list_stored(&names, size, true, x64);
            let expected = if size >= whole { whole } else { at };
            assert_eq!(stored.len(), expected, "W size {size}, 64-bit {x64}");
            assert_eq!(is_whole, size >= whole);
        }
        assert_eq!(w.last().copied(), Some((whole, whole)));
        for size in [0, 1, 7, 13, 36, 100, 1000, whole - 1, whole, whole + 1] {
            let at = a.iter().rev().find(|(from, _)| *from <= size).map_or(0, |(_, written)| *written);
            assert_eq!(dos_list_stored(&names, size, false, x64).0.len(), at, "A size {size}");
        }
    }
}

/// OTW's own list: a W buffer of 10 characters gets the first name in a
/// 64-bit process (a 32-bit one needs 33: the buffer of 20 that stored
/// nothing there on Windows, #1535), anything short of the list the first
/// name only, the whole list the list.
#[test]
fn the_first_name_comes_with_6_characters_to_spare_and_32_bit_with_29() {
    let names = dos_device_names().len();
    let full = dos_query(None, 65536, true).0 as usize;
    assert!(names > 3 && full > 40);
    for (x64, small, room) in [(true, 9usize, 10usize), (false, 32, 33)] {
        assert_eq!(dos_query_in(None, small as u32, true, x64), (0, 122, Vec::new()));
        assert_eq!(dos_query_in(None, room as u32, true, x64), (0, 122, vec![u16::from(b'N'), u16::from(b'U'), u16::from(b'L'), 0]));
        assert_eq!(dos_query_in(None, (full - 1) as u32, true, x64).2.len(), 4);
        assert_eq!(dos_query_in(None, full as u32, true, x64).0 as usize, full);
        assert_eq!(dos_query_in(None, (full - 1) as u32, false, x64), (0, 122, Vec::new()));
    }
}
