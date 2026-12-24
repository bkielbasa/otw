//! A CONTEXT's x87, SSE and debug registers, replaying `ctx1108.c` round
//! 1105 (testdata/ctx1108-windows.txt for x64, ctx1108-x86-windows.txt
//! for x86, Windows Server 2025, #1106).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::{merged_context, write_context};
use crate::win32::GuestMemory;

const KEPT64: &str = include_str!("../testdata/ctx1108-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1108-x86-windows.txt");

fn line(file: &str, start: &str) -> String {
    file.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start}")).to_string()
}

fn word<'a>(line: &'a str, name: &str) -> &'a str {
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = words.iter().position(|w| *w == name).unwrap_or_else(|| panic!("no {name} in {line}"));
    words[at + 1]
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{text}"))
}

/// The bytes after `name` in `line`, as far as they are two hex digits.
fn bytes_after(line: &str, name: &str) -> Vec<u8> {
    line.split_whitespace().skip_while(|w| *w != name).skip(1).take_while(|w| w.len() == 2).map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
}

/// The x86 thread's x87 state the probe read ("x87: float ... area ..."
/// and "x87: ext ..."): the image's first 8 bytes from ExtendedRegisters,
/// ST0-ST2 from FloatSave's area.
fn measured_image(float: &str, ext: &str) -> [u8; 160] {
    let mut image = [0u8; 160];
    image[..8].copy_from_slice(&bytes_after(ext, "ext"));
    let area = bytes_after(float, "area");
    for st in 0..area.len() / 10 {
        image[32 + 16 * st..42 + 16 * st].copy_from_slice(&area[10 * st..10 * st + 10]);
    }
    image
}

fn u16_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()))
}

/// What a CONTEXT shows of `full`: FloatSave's words and area, and
/// ExtendedRegisters' first bytes and MXCSR (x86).
fn x86_views(full: &FullRegisters) -> (u64, u64, u64, Vec<u8>, Vec<u8>, u64) {
    let mut bytes = vec![0u8; 0x2CC];
    put_state(&mut bytes, full, false, false);
    (u32_at(&bytes, 0x1C), u32_at(&bytes, 0x20), u32_at(&bytes, 0x24), bytes[0x1C + 28..0x1C + 58].to_vec(), bytes[0xCC..0xCC + 8].to_vec(), u32_at(&bytes, 0xCC + 24))
}

#[test]
fn an_x86_thread_s_floatsave_is_its_x87_state_as_windows_lays_it_out() {
    // After `fninit; fld1; fldpi; fldz`: "float cw 0x37f sw 0x2800 tw
    // 0x7ff eoff ... esel 0x0 doff 0x0 dsel 0x0 cr0npx 0x0 area ...",
    // "ext 7f 03 00 28 e0 00 00 00 ...".
    let (float, ext) = (line(KEPT32, "x87: float"), line(KEPT32, "x87: ext"));
    let image = measured_image(&float, &ext);
    assert_eq!(u64::from(full_tag_word(&image)), hex(word(&float, "tw")));
    let area = float_save(&image);
    assert_eq!((u32_at(&area, 0), u32_at(&area, 4), u32_at(&area, 8)), (hex(word(&float, "cw")), hex(word(&float, "sw")), hex(word(&float, "tw"))));
    for (at, name) in [(16, "esel"), (20, "doff"), (24, "dsel"), (108, "cr0npx")] {
        assert_eq!(u32_at(&area, at), hex(word(&float, name)), "{name}");
    }
    assert_eq!(area[28..58], bytes_after(&float, "area")[..]);
    // The whole CONTEXT: both views, MXCSR in ExtendedRegisters.
    let mut full = FullRegisters { mxcsr: 0x1F80, ..FullRegisters::default() };
    full.set_x87_image(&image);
    let (_, _, tw, _, extended, mxcsr) = x86_views(&full);
    assert_eq!((tw, &extended[..], mxcsr), (0x7FF, &bytes_after(&ext, "ext")[..], 0x1F80));
}

#[test]
fn a_thread_that_has_not_used_the_x87_has_its_fresh_state() {
    // "x87 fresh: float cw 0x27f sw 0x0 tw 0xffff ...", "ext 7f 02 00 00
    // 00 00 00 00 ... 80 1f 00 00"; x64 "fcw 0x27f fsw 0x0 ftw 0x0".
    let float = line(KEPT32, "x87 fresh: float");
    let (cw, sw, tw, _, extended, mxcsr) = x86_views(&FullRegisters::default());
    assert_eq!((cw, sw, tw), (hex(word(&float, "cw")), hex(word(&float, "sw")), hex(word(&float, "tw"))));
    assert_eq!((extended, mxcsr), (bytes_after(&line(KEPT32, "x87 fresh: ext"), "ext"), 0x1F80));
    let fresh = line(KEPT64, "x87 fresh:");
    let mut bytes = crate::kernel::context64::encode(&FullRegisters { mxcsr: 0x1F80, ..FullRegisters::default() });
    put_state(&mut bytes, &FullRegisters::default(), true, false);
    assert_eq!((u16_at(&bytes, 0x100), u16_at(&bytes, 0x102), u64::from(bytes[0x104])), (hex(word(&fresh, "fcw")), hex(word(&fresh, "fsw")), hex(word(&fresh, "ftw"))));
}

#[test]
fn floatsave_and_extended_registers_each_set_both_views_and_floatsave_wins() {
    let (float, ext) = (line(KEPT32, "x87: float"), line(KEPT32, "x87: ext"));
    let mut registers = FullRegisters { mxcsr: 0x1F80, ..FullRegisters::default() };
    registers.set_x87_image(&measured_image(&float, &ext));
    let mut given = vec![0u8; 0x2CC];
    given[0..4].copy_from_slice(&0x1_0000u32.to_le_bytes());
    put_state(&mut given, &registers, false, false);
    let set = |given: &[u8], flags: u32| {
        let mut given = given.to_vec();
        given[0..4].copy_from_slice(&(0x1_0000 | flags).to_le_bytes());
        let parts = crate::win32::nt6::minidump::settable_parts(flags, false, false);
        merged_context(&registers, &given, &parts, false, false)
    };
    // "x87 after float: float cw 0xe7f ...", "ext 7f 0e ...".
    let mut floating = given.clone();
    floating[0x1C..0x1E].copy_from_slice(&0xE7Fu16.to_le_bytes());
    let merged = set(&floating, 0x8);
    let after = line(KEPT32, "x87 after float: ext");
    assert_eq!((x86_views(&merged).0, x86_views(&merged).4), (0xE7F, bytes_after(&after, "ext")));
    // "x87 after ext: float cw 0xc7f ...", ExtendedRegisters' MXCSR 0x1fc0.
    let mut extended = given.clone();
    extended[0xCC..0xCE].copy_from_slice(&0xC7Fu16.to_le_bytes());
    extended[0xCC + 24..0xCC + 28].copy_from_slice(&0x1FC0u32.to_le_bytes());
    let merged = set(&extended, 0x20);
    assert_eq!((x86_views(&merged).0, merged.mxcsr), (0xC7F, 0x1FC0));
    // Both, differing: FloatSave's ("x87 after both: float cw 0xa7f").
    let mut both = extended.clone();
    both[0x1C..0x1E].copy_from_slice(&0xA7Fu16.to_le_bytes());
    let merged = set(&both, 0x28);
    assert_eq!(x86_views(&merged).0, hex(word(&line(KEPT32, "x87 after both: float"), "cw")));
    // Neither: the thread's x87 as it was.
    assert_eq!(set(&both, 0x3).x87, registers.x87);
}

#[test]
fn floatsave_s_tag_word_empties_or_fills_and_reads_back_classified() {
    let (float, ext) = (line(KEPT32, "x87: float"), line(KEPT32, "x87: ext"));
    let mut image = measured_image(&float, &ext);
    // "x87 set tags": sw 1 (TOP 0), tw 0xffff, ST0's ten bytes 0x11.
    let mut area = float_save(&image);
    area[4..8].copy_from_slice(&1u32.to_le_bytes());
    area[8..12].copy_from_slice(&0xFFFFu32.to_le_bytes());
    area[28..38].fill(0x11);
    apply_float_save(&mut image, &area);
    // (The control word the probe's earlier sets left aside.)
    let after = line(KEPT32, "x87 after tags: ext");
    assert_eq!(image[2..8], bytes_after(&after, "ext")[2..8]);
    assert_eq!(u64::from(full_tag_word(&image)), hex(word(&line(KEPT32, "x87 after tags: float"), "tw")));
    // "x87 set tags valid": tw 0, every register full, read back as its
    // contents are (ST0 unnormal, ST1 pi, ST2 1.0, the others zero).
    area[8..12].copy_from_slice(&0u32.to_le_bytes());
    apply_float_save(&mut image, &area);
    let after = line(KEPT32, "x87 after tags valid: ext");
    assert_eq!(image[2..8], bytes_after(&after, "ext")[2..8]);
    assert_eq!(u64::from(full_tag_word(&image)), hex(word(&line(KEPT32, "x87 after tags valid: float"), "tw")));
}

#[test]
fn x64_fltsave_is_the_fxsave_image_and_floating_point_sets_it() {
    // "x87: fcw 0x37f fsw 0x2800 ftw 0xe0 ... st1 35 c2 ...".
    let read = line(KEPT64, "x87: fcw");
    let mut image = [0u8; 160];
    image[0..2].copy_from_slice(&(hex(word(&read, "fcw")) as u16).to_le_bytes());
    image[2..4].copy_from_slice(&(hex(word(&read, "fsw")) as u16).to_le_bytes());
    image[4] = hex(word(&read, "ftw")) as u8;
    image[48..58].copy_from_slice(&bytes_after(&read, "st1"));
    let mut registers = FullRegisters { mxcsr: 0x1F80, ..FullRegisters::default() };
    registers.set_x87_image(&image);
    let mut given = crate::kernel::context64::encode(&registers);
    put_state(&mut given, &registers, true, false);
    assert_eq!((u16_at(&given, 0x100), u16_at(&given, 0x102), u64::from(given[0x104])), (0x37F, 0x2800, 0xE0));
    assert_eq!(given[0x130..0x13A], bytes_after(&read, "st1")[..]);
    // "x87 after float: fcw 0xe7f ... mxcsr 0x1f81 ... ctx-mxcsr 0x1f81":
    // FltSave's x87 taken, MXCSR from the CONTEXT's own MxCsr.
    given[0x100..0x102].copy_from_slice(&0xE7Fu16.to_le_bytes());
    given[0x34..0x38].copy_from_slice(&0x1F81u32.to_le_bytes());
    given[0x118..0x11C].copy_from_slice(&0x1F82u32.to_le_bytes());
    let parts = crate::win32::nt6::minidump::settable_parts(0x8, true, false);
    let merged = merged_context(&registers, &given, &parts, true, false);
    let after = line(KEPT64, "x87 after float:");
    assert_eq!((u16_at(&merged.x87_image(), 0), u64::from(merged.mxcsr)), (hex(word(&after, "fcw")), hex(word(&after, "ctx-mxcsr"))));
    // Without CONTEXT_FLOATING_POINT the x87 stays.
    let parts = crate::win32::nt6::minidump::settable_parts(0x1, true, false);
    assert_eq!(merged_context(&registers, &given, &parts, true, false).x87, registers.x87);
}

#[test]
fn debug_registers_set_are_kept_by_thread_and_read_back_as_windows_reads_them() {
    // (Ids far from other tests': the table is the whole system's.)
    for (x64, size, flags_at, dr_at, step, file, id) in [(true, 0x4D0usize, 0x30usize, 0x48usize, 8usize, KEPT64, 0x6520_0001u32), (false, 0x2CC, 0, 0x4, 4, KEPT32, 0x6520_0002)] {
        let mut given = vec![0u8; size];
        let mut put = |i: usize, value: u64| given[dr_at + step * i..dr_at + step * i + step].copy_from_slice(&value.to_le_bytes()[..step]);
        put(0, 0x1000);
        put(3, 0x4000);
        put(4, 0xF);
        put(5, 0x55);
        // Set on a thread suspended: as kept, Dr6 0.
        store_debug(id, &given, x64, false);
        let mut memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
        let at = 0x2_0000;
        let _ = memory.write_bytes(at, &vec![0xEE; size]);
        let _ = memory.write_u32(at + flags_at as u32, CONTEXT_DEBUG_REGISTERS);
        let mut full = FullRegisters::default();
        load_debug(&mut full, id, x64, false);
        assert!(write_context(&mut memory, &full, u64::from(at), x64, false, false));
        let read = |memory: &mut crate::win32::nt6::testing::Sparse, i: usize| {
            let bytes = memory.read_bytes(at + (dr_at + step * i) as u32, step).unwrap();
            bytes.iter().rev().fold(0u64, |value, &b| value << 8 | u64::from(b))
        };
        assert_eq!((read(&mut memory, 0), read(&mut memory, 3), read(&mut memory, 4), read(&mut memory, 5)), (0x1000, 0x4000, 0, 0x55));
        // Once it has run: "dr after running: ... dr6 0xffff0ff0 dr7 0x455"
        // (x86 0x55).
        crate::kernel::suspend::suspend(id);
        crate::kernel::suspend::resume(id);
        let ran = line(file, "dr after running");
        load_debug(&mut full, id, x64, false);
        assert_eq!((full.dr[4], full.dr[5]), (hex(word(&ran, "dr6")), hex(word(&ran, "dr7"))), "{ran}");
        // Not part of the registers a set merges (the runners do not take
        // them): the thread's stay.
        let parts = crate::win32::nt6::minidump::settable_parts(0x1F, x64, false);
        assert_eq!(merged_context(&FullRegisters::default(), &given, &parts, x64, false).dr, [0; 6]);
        crate::kernel::suspend::forget(id);
        assert_eq!(crate::kernel::debugregs::get(id).0, Default::default());
    }
}
