//! DrawText's ellipses, DT_MODIFYSTRING and tab stops (#1496, #1497):
//! `testdata/dtell1496-windows.txt` is what
//! scripts/windows-oracle/dtell1496.c printed on Windows Server 2025
//! (run 51215738741, x64; Server 2022 the same but for Segoe UI's
//! widths, a newer font there), the `dt` lines without their ink. Each
//! line is DrawTextW (`dta`: DrawTextA) of one of 15 strings with
//! DT_MODIFYSTRING and an ellipsis in a rectangle of 12 widths, in
//! Tahoma -11, Segoe UI -12, MS Sans Serif -11 and its bold italic; the
//! `tab` lines DrawTextW of tabbed strings with DT_EXPANDTABS and
//! DT_TABSTOP.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::ellipsis::{kept_before_dots, Ellipsis, DOTS};
use super::test_support::*;
use super::*;
use std::collections::BTreeMap;

const WINDOWS_1496: &str = include_str!("testdata/dtell1496-windows.txt");

const LOGFONT: u32 = 0x200;
const RECT: u32 = 0x300;
const BUF: u32 = 0x1000;
const UNITS: usize = 160;
const BITS: u32 = 0x10_0000;

fn user(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The probe's quoted text: `\\` a backslash, `\uXXXX` a code unit.
fn unquote(quoted: &str) -> Vec<u16> {
    let inner = quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')).unwrap_or_else(|| panic!("not quoted: {quoted}"));
    let (mut out, mut chars) = (Vec::new(), inner.chars());
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c as u16);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push(u16::from(b'\\')),
            Some('u') => out.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap()),
            other => panic!("escape {other:?} in {quoted}"),
        }
    }
    out
}

/// A DC on a white 640 x 160 section with the probe's font `name`
/// selected, black text, transparent.
fn probe_dc(ctx: &ApiContext, memory: &mut Reads, name: &str) -> u32 {
    probe_dc_rows(ctx, memory, name, 160)
}

/// `probe_dc` on a section of `rows` rows: the replays compare strings and
/// rectangles, not ink, so they draw on a thin one (the ink is what
/// costs).
fn probe_dc_rows(ctx: &ApiContext, memory: &mut Reads, name: &str, rows: usize) -> u32 {
    let (face, height, weight, italic) = match name {
        "tahoma" => ("Tahoma", -11, 400, 0),
        "segoe" => ("Segoe UI", -12, 400, 0),
        "mssans" => ("MS Sans Serif", -11, 400, 0),
        "mssansbi" => ("MS Sans Serif", -11, 700, 1),
        _ => panic!("font {name}"),
    };
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(height as i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&(weight as i32).to_le_bytes());
    logfont[20] = italic;
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(LOGFONT, &logfont);
    let (dc, _) = section_dc(ctx, memory, 640, &vec![0x00FF_FFFF; 640 * rows], BITS);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[LOGFONT]);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    dc
}

fn rect(memory: &mut Reads, w: i32, h: i32) {
    let bytes: Vec<u8> = [10, 10, 10 + w, 10 + h].iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
    memory.write_bytes(RECT, &bytes);
}

fn rect_back(memory: &mut Reads) -> [i32; 4] {
    let b = memory.read_bytes(RECT, 16).unwrap();
    let v: Vec<i32> = b.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap()) - 10).collect();
    [v[0], v[1], v[2], v[3]]
}

/// The buffer after a call as the probe prints it: `out "TEXT" nul N w K`.
fn buffer_line(after: &[u16], before: &[u16]) -> String {
    let nul = after.iter().position(|&u| u == 0);
    let shown = &after[..nul.unwrap_or(after.len())];
    let mut text = String::new();
    for &u in shown {
        match u {
            0x5C => text.push_str("\\\\"),
            0x22 => text.push_str("\\u0022"),
            0x20..=0x7E => text.push(u as u8 as char),
            _ => text.push_str(&format!("\\u{u:04X}")),
        }
    }
    let changed = (0..after.len()).rev().find(|&i| after[i] != before[i]).map_or(0, |i| i + 1);
    format!("out \"{text}\" nul {} w {changed}", nul.map_or(-1, |n| n as i32))
}

const DT_END_ELLIPSIS: u32 = 0x8000;
const DT_PATH_ELLIPSIS: u32 = 0x4000;
const DT_WORD_ELLIPSIS: u32 = 0x40000;
const DT_MODIFYSTRING: u32 = 0x10000;

fn mode_flag(mode: &str) -> u32 {
    match mode {
        "end" => DT_END_ELLIPSIS,
        "path" => DT_PATH_ELLIPSIS,
        "word" => DT_WORD_ELLIPSIS,
        _ => panic!("mode {mode}"),
    }
}

/// The probe's flag sets, and whether the rectangle is a line and a half
/// high.
fn combo(name: &str) -> (u32, bool) {
    match name {
        "0" => (0, false),
        "SL" => (0x20, false),
        "WB" => (0x10, false),
        "WBH" => (0x10, true),
        "WBEH" => (0x10 | 0x2000, true),
        "CR" => (0x400, false),
        "CRSL" => (0x400 | 0x20, false),
        "CRWB" => (0x400 | 0x10, false),
        "NP" => (0x800, false),
        "RSL" => (0x2 | 0x20, false),
        "CSL" => (0x1 | 0x20, false),
        "R" => (0x2, false),
        "ET" => (0x40, false),
        _ => panic!("combo {name}"),
    }
}

/// OTW's `dt` line (without the ink) for its key.
fn ours_dt(ctx: &ApiContext, memory: &mut Reads, dc: u32, line_height: i32, text: &[u16], key: &str) -> String {
    let parts: Vec<&str> = key.split(' ').collect();
    let (mode, name, w) = (parts[3], parts[4], parts[5].parse::<i32>().unwrap());
    let (flags, high) = combo(name);
    let h = if high { line_height * 3 / 2 } else { 100 };
    let mut before = vec![0xAAAAu16; UNITS];
    before[..text.len()].copy_from_slice(text);
    before[text.len()] = 0;
    memory.write_bytes(BUF, &before.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    rect(memory, w, h);
    let ret = user(ctx, memory, "DrawTextW", &[dc, BUF, u32::MAX, RECT, mode_flag(mode) | flags | DT_MODIFYSTRING]) as i32;
    let after: Vec<u16> = memory.read_bytes(BUF, UNITS * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let r = rect_back(memory);
    format!("{key}: ret {ret} rect {} {} {} {} {}", r[0], r[1], r[2], r[3], buffer_line(&after, &before))
}

/// OTW's `dta` line for its key.
fn ours_dta(ctx: &ApiContext, memory: &mut Reads, dc: u32, text: &[u16], key: &str) -> String {
    let parts: Vec<&str> = key.split(' ').collect();
    let (mode, w) = (parts[3], parts[4].parse::<i32>().unwrap());
    let ansi = crate::win32::unicode::wide_to_ansi(text);
    let mut before = vec![0xAAu8; UNITS];
    before[..ansi.len()].copy_from_slice(&ansi);
    before[ansi.len()] = 0;
    memory.write_bytes(BUF, &before);
    rect(memory, w, 100);
    let ret = user(ctx, memory, "DrawTextA", &[dc, BUF, u32::MAX, RECT, mode_flag(mode) | 0x20 | DT_MODIFYSTRING]) as i32;
    let after = memory.read_bytes(BUF, UNITS).unwrap();
    let wide = |b: &[u8]| b.iter().map(|&u| u16::from(u)).collect::<Vec<u16>>();
    format!("{key}: ret {ret} {}", buffer_line(&wide(&after), &wide(&before)))
}

/// Which lines OTW does not give as Windows does, by flag set; the
/// first few of each. The four fonts' sections replay on a thread each,
/// every one with a context of its own.
fn replay(only: impl Fn(&str) -> bool + Sync) -> (usize, BTreeMap<String, Vec<String>>) {
    let mut sections: Vec<&str> = Vec::new();
    let mut start = None;
    let mut at = 0;
    for line in WINDOWS_1496.split_inclusive('\n') {
        if line.starts_with("font ") {
            sections.extend(start.map(|s| &WINDOWS_1496[s..at]));
            start = Some(at);
        }
        at += line.len();
    }
    sections.extend(start.map(|s| &WINDOWS_1496[s..]));
    let only = &only;
    let results: Vec<_> = ::std::thread::scope(|scope| {
        let handles: Vec<_> = sections.iter().map(|&section| scope.spawn(move || replay_section(section, only))).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut matched = 0;
    let mut misses: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (m, found) in results {
        matched += m;
        for (group, lines) in found {
            misses.entry(group).or_default().extend(lines);
        }
    }
    (matched, misses)
}

/// One font's lines of the replay.
fn replay_section(section: &str, only: &dyn Fn(&str) -> bool) -> (usize, BTreeMap<String, Vec<String>>) {
    let (ctx, mut memory) = setup();
    let mut strings: Vec<Vec<u16>> = Vec::new();
    let (mut dc, mut line_height, mut matched) = (0, 0, 0);
    let mut misses: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in section.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[0] {
            "font" => {
                dc = probe_dc_rows(&ctx, &mut memory, parts[1], 20);
                line_height = parts[3].parse().unwrap();
                strings.clear();
            }
            "str" => strings.push(unquote(line.splitn(4, ' ').nth(3).unwrap())),
            "dt" | "dta" if only(line) => {
                let (key, _) = line.split_once(": ").unwrap();
                let text = &strings[parts[2].parse::<usize>().unwrap()];
                let ours = if parts[0] == "dt" { ours_dt(&ctx, &mut memory, dc, line_height, text, key) } else { ours_dta(&ctx, &mut memory, dc, text, key) };
                if ours == line {
                    matched += 1;
                } else {
                    let group = if parts[0] == "dt" { format!("dt {}", parts[4]) } else { "dta".into() };
                    misses.entry(group).or_default().push(format!("windows {line}\n   otw {ours}"));
                }
            }
            _ => {}
        }
    }
    (matched, misses)
}

fn report(misses: &BTreeMap<String, Vec<String>>) -> String {
    misses.iter().map(|(group, lines)| format!("{group}: {} missed\n{}", lines.len(), lines.iter().take(6).cloned().collect::<Vec<_>>().join("\n"))).collect::<Vec<_>>().join("\n")
}

/// The lines OTW does not yet give as Windows does (#1505): Segoe UI's
/// tab a pixel off (string 7), DT_PATH_ELLIPSIS of string 7's tab and
/// colon, and the bytes multi-line DT_CALCRECT writes past its NUL
/// (string 8); and "&File &Open && Save" cut inside its "&&", which
/// Windows keeps in Tahoma's 65 ("&File &Open &...") but not in MS Sans
/// Serif's 57, the dots no wider (string 6).
fn known_single(line: &str) -> bool {
    let parts: Vec<&str> = line.split(' ').collect();
    let (font, string, mode) = (parts[1], parts[2], parts[3]);
    let combo = parts.get(4).copied().unwrap_or("");
    (font == "segoe" && string == "7") || (string == "7" && mode == "path") || (string == "8" && combo == "CR") || line.contains("Open &...")
}

/// Every `dt` line on one line (no word breaks) and every `dta` line:
/// the string DT_MODIFYSTRING leaves, the return and the rectangle
/// (DT_CALCRECT's is the cut line's), as Windows; 16,561 of 16,740 lines,
/// the 179 others `known_single`.
#[test]
fn single_lines_are_cut_as_windows_cuts_them() {
    let single = |line: &str| !line.contains(" WB") && !line.contains(" CRWB ");
    let (matched, misses) = replay(|line| single(line) && !known_single(line));
    assert!(misses.is_empty(), "{matched} matched\n{}", report(&misses));
    let (known_matched, known_misses) = replay(|line| single(line) && known_single(line));
    let missed: usize = known_misses.values().map(Vec::len).sum();
    assert_eq!((matched + known_matched, missed), (KNOWN_SINGLE.0, KNOWN_SINGLE.1), "{}", report(&known_misses));
}

/// (Lines matched, lines in `known_single` missed.)
const KNOWN_SINGLE: (usize, usize) = (16_561, 179);

/// The `dt` lines broken at words (DT_WORDBREAK): OTW cuts the last line
/// that does not fit, which is Windows' in 4,913 of 6,480 lines; the rest
/// is #1505.
#[test]
fn word_broken_lines_are_cut_as_windows_cuts_them() {
    let (matched, misses) = replay(|line| line.contains(" WB") || line.contains(" CRWB "));
    let missed: usize = misses.values().map(Vec::len).sum();
    assert_eq!((matched, missed), (4913, 1567), "{}", report(&misses));
}

/// The `tab` lines: the rectangle and return of each, and where the 'X'
/// after the tabs ends, from where an 'X' alone ends (OTW's glyphs are
/// not Windows' pixel for pixel, their advances are).
#[test]
fn tabs_stop_at_multiples_of_the_average_width() {
    let (ctx, mut memory) = setup();
    let mut dc = 0;
    let (mut matched, mut misses) = (0, Vec::new());
    let mut alone: BTreeMap<String, i32> = BTreeMap::new();
    let strings = ["X", "\tX", "\t\tX", "ab\tX", "ab\t\tX", "abcdefghijklmnop\tX", "a\tb\tc", "ab\tHello"];
    for line in WINDOWS_1496.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[0] {
            "font" => dc = probe_dc(&ctx, &mut memory, parts[1]),
            "tab" => {
                let index: usize = parts[2].parse().unwrap();
                let name = parts[3].trim_end_matches(':');
                let flags = match name {
                    "ET" => 0x40 | 0x20 | 0x800,
                    "none" => 0x20 | 0x800,
                    "ETmulti" => 0x40,
                    "ETCR" => 0x40 | 0x20 | 0x800 | 0x400,
                    "ETCRmulti" => 0x40 | 0x400,
                    "TS0" => 0x40 | 0x20 | 0x80,
                    "TS4noET" => 0x20 | 0x80 | (4 << 8),
                    "TS16multi" => 0x40 | 0x80 | (16 << 8),
                    n => 0x40 | 0x20 | 0x80 | (n.trim_start_matches("TS").parse::<u32>().unwrap() << 8),
                };
                // (DrawTextA: the strings are ASCII, and a bare context
                // has no heap for DrawTextW's ANSI copy on a bitmap face.)
                let ansi: Vec<u8> = strings[index].bytes().chain([0]).collect();
                memory.write_bytes(BUF, &ansi);
                rect(&mut memory, 400, 100);
                let bits = section_bits(&mut memory);
                clear(&mut memory, bits);
                let ret = user(&ctx, &mut memory, "DrawTextA", &[dc, BUF, u32::MAX, RECT, flags]) as i32;
                let r = rect_back(&mut memory);
                let right = ink_right(&mut memory, bits);
                let windows_right = parts.get(14).and_then(|v| v.parse::<i32>().ok());
                let key = format!("{} {index} {name}", parts[1]);
                if index == 0 {
                    alone.insert(format!("{} {name}", parts[1]), right.unwrap_or(0) - windows_right.unwrap_or(0));
                }
                let shift = alone.get(&format!("{} {name}", parts[1])).copied().unwrap_or(0);
                let ours = format!("ret {ret} rect {} {} {} {}", r[0], r[1], r[2], r[3]);
                let theirs = line.split_once(": ").unwrap().1.split(" ink").next().unwrap().to_string();
                // (The ink's right end checked where the line ends in an X.)
                let ends_in_x = strings[index].ends_with('X') && windows_right.is_some();
                let ink_ok = !ends_in_x || right.map(|r| r - shift) == windows_right;
                if ours == theirs && ink_ok {
                    matched += 1;
                } else {
                    misses.push(format!("{key}: windows {theirs} ink right {windows_right:?}, otw {ours} ink right {:?} (less {shift})", right));
                }
            }
            _ => {}
        }
    }
    assert!(misses.is_empty(), "{matched} matched, {} missed:\n{}", misses.len(), misses.join("\n"));
}

/// The section `probe_dc` draws on.
fn section_bits(memory: &mut Reads) -> u32 {
    memory.read_bytes(BITS + 0x100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap()
}

fn clear(memory: &mut Reads, bits: u32) {
    memory.write_bytes(bits, &vec![0xFF; 640 * 160 * 4]);
}

/// One past the rightmost drawn pixel, from the rectangle's left (10).
fn ink_right(memory: &mut Reads, bits: u32) -> Option<i32> {
    let pixels = words(memory, bits, 640 * 160);
    (0..640).rev().find(|&x| (0..160).any(|y| pixels[y * 640 + x] & 0xFF_FFFF != 0xFF_FFFF)).map(|x| x as i32 + 1 - 10)
}

/// The shared rule: the longest start that fits before the dots, at
/// least the characters asked, never half a surrogate pair.
#[test]
fn the_dots_follow_the_longest_start_that_fits() {
    let width = |t: &[u16]| t.len() as i32 * 5;
    assert_eq!(Ellipsis::End.cut(&units("abcdef"), 30, width), None, "it fits");
    assert_eq!(Ellipsis::End.cut(&units("abcdef"), 29, width), Some(units("ab...")));
    assert_eq!(Ellipsis::End.cut(&units("abcdef"), 0, width), Some(units("a...")), "DrawText keeps the first character");
    assert_eq!(Ellipsis::Word.cut(&units("ab cdef"), 29, width), Some(units("ab...")));
    let pair = [u16::from(b'a'), 0xD83D, 0xDE00, u16::from(b'b')];
    assert_eq!(kept_before_dots(&pair, 0, |n| n <= 2), 1, "not between a pair's halves");
    assert_eq!(kept_before_dots(&pair[1..], 1, |_| false), 2, "the first character whole");
    assert_eq!(DOTS, [46; 3]);
}

/// DT_PATH_ELLIPSIS: a backslash or a colon parts the path; the last part
/// stays; a path that ends in one, or whose shortest form is no
/// narrower, is left whole.
#[test]
fn a_path_keeps_its_last_part() {
    let width = |t: &[u16]| t.len() as i32 * 5;
    assert_eq!(Ellipsis::Path.cut(&units(r"C:\ab\cd\file"), 60, width), Some(units(r"C:\a...\file")));
    assert_eq!(Ellipsis::Path.cut(&units(r"C:\ab\cd\file"), 0, width), Some(units(r"...\file")));
    assert_eq!(Ellipsis::Path.cut(&units("C:/ab/cd/file"), 0, width), None, "'/' parts nothing");
    assert_eq!(Ellipsis::Path.cut(&units("Name:Value"), 0, width), Some(units("...:Value")), "a colon parts it");
    assert_eq!(Ellipsis::Path.cut(&units(r"a\b"), 0, width), None, r#""...\b" is wider"#);
    assert_eq!(Ellipsis::Path.cut(&units(r"Hello World\"), 0, width), None);
}

/// Text that fits is drawn as before: the same pixels with an ellipsis
/// flag as without, and DT_MODIFYSTRING leaves the string.
#[test]
fn text_that_fits_is_drawn_as_without_an_ellipsis() {
    let (ctx, mut memory) = setup();
    let dc = probe_dc(&ctx, &mut memory, "tahoma");
    let bits = section_bits(&mut memory);
    let text: Vec<u8> = units("Hello &World").iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
    let mut drawn = Vec::new();
    for flags in [0x20, 0x20 | DT_END_ELLIPSIS | DT_MODIFYSTRING, 0x20 | DT_PATH_ELLIPSIS, 0x20 | DT_WORD_ELLIPSIS | DT_MODIFYSTRING] {
        memory.write_bytes(BUF, &text);
        rect(&mut memory, 200, 20);
        clear(&mut memory, bits);
        user(&ctx, &mut memory, "DrawTextW", &[dc, BUF, u32::MAX, RECT, flags]);
        assert_eq!(memory.read_bytes(BUF, text.len()).unwrap(), text);
        drawn.push(words(&mut memory, bits, 640 * 40));
    }
    assert!(drawn.iter().all(|d| *d == drawn[0]));
}

/// A cut line is placed by DT_RIGHT and DT_CENTER as the cut text alone
/// is (Windows: "W..." right in 5 shows its dots, the 'W' left of the
/// rectangle).
#[test]
fn a_cut_line_is_placed_by_its_own_width() {
    let (ctx, mut memory) = setup();
    let dc = probe_dc(&ctx, &mut memory, "tahoma");
    let bits = section_bits(&mut memory);
    for align in [0x1, 0x2] {
        let mut drawn = Vec::new();
        for (text, flags) in [("Hello World", DT_END_ELLIPSIS), ("Hello W...", 0)] {
            let wide: Vec<u8> = units(text).iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
            memory.write_bytes(BUF, &wide);
            rect(&mut memory, 48, 20);
            clear(&mut memory, bits);
            user(&ctx, &mut memory, "DrawTextW", &[dc, BUF, u32::MAX, RECT, 0x20 | align | flags]);
            drawn.push(words(&mut memory, bits, 640 * 40));
        }
        assert_eq!(drawn[0], drawn[1], "align {align}");
    }
}

