//! EnumFontFamiliesEx, EnumFontFamilies and EnumFonts callback by callback
//! (#1427): `testdata/enum1427-windows.txt` is what scripts/windows-oracle/
//! raster1290.c round `enum1427` printed on Windows Server 2025 (run
//! 51150451195), trimmed to the faces OTW has: for each name (`ex "FACE"
//! cs N`, EnumFontFamiliesExW at DEFAULT, ANSI, SYMBOL, OEM and RUSSIAN
//! charsets; `fam`, EnumFontFamiliesW; `fonts`, EnumFontsW) each
//! callback's font type, LOGFONTW, elfFullName, elfStyle, elfScript,
//! TEXTMETRICW, ntmFlags and fsCsb; what the callback's return value
//! does (`stop`); every family (`all cs N`, an empty name; `allfam` and
//! `allfonts`, a NULL one). Windows' FontSubstitutes names of other
//! charsets (Arial CE, Arial CYR...) that EnumFontFamilies gives with a
//! family, and the families OTW has no font for, are not kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::unicode;

const WINDOWS: &str = include_str!("testdata/enum1427-windows.txt");

/// A callback as the probe prints it, the parts its line has.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    kind: u32,
    /// lfWeight, lfItalic, lfCharSet, the precisions, quality, pitch and
    /// family (the cell and width apart: `Sizes`).
    lf: [i32; 8],
    face: String,
    full: Option<String>,
    style: Option<String>,
    script: Option<String>,
    /// ntmFlags but the font file's bits (`flag_mask`).
    flags: Option<u32>,
    /// fsCsb[0].
    csb: Option<u32>,
}

/// The ntmFlags compared: NTM_REGULAR, NTM_BOLD, NTM_ITALIC, and a
/// raster font's NTM_NONNEGATIVE_AC; not a TrueType file's own bits
/// (NTM_DSIG, NTM_TT_OPENTYPE, and NTM_NONNEGATIVE_AC: MingLiU has it).
fn flag_mask(kind: u32) -> u32 {
    if kind == 1 {
        0x1_00FF
    } else {
        0xFF
    }
}

/// lfHeight, lfWidth and tmHeight.
type Sizes = (i32, i32, i32);

fn quoted_after(line: &str, key: &str) -> Option<String> {
    let at = line.find(&format!(" {key} \""))? + key.len() + 3;
    Some(line[at..at + line[at..].find('"')?].to_string())
}

fn words_after<'a>(line: &'a str, key: &str) -> Option<Vec<&'a str>> {
    let at = line.find(&format!(" {key} "))? + key.len() + 2;
    Some(line[at..].split_whitespace().collect())
}

fn parse(line: &str) -> (Seen, Sizes) {
    let kind = line.split_whitespace().nth(2).unwrap().parse().unwrap();
    let lf_at = line.find(" lf ").unwrap() + 4;
    let quote = lf_at + line[lf_at..].find('"').unwrap();
    let lf: Vec<i32> = line[lf_at..quote].split_whitespace().map(|w| w.parse().unwrap()).collect();
    let face = line[quote + 1..quote + 1 + line[quote + 1..].find('"').unwrap()].to_string();
    let tm: Vec<i32> = words_after(line, "tm").unwrap()[..1].iter().map(|w| w.parse().unwrap()).collect();
    let hex = |w: &str| u32::from_str_radix(w, 16).unwrap();
    let seen = Seen {
        kind,
        lf: [lf[4], lf[5], lf[8], lf[9], lf[10], lf[11], lf[12], 0],
        face,
        full: quoted_after(line, "full"),
        style: quoted_after(line, "style"),
        script: quoted_after(line, "script"),
        flags: words_after(line, "ntm").map(|w| hex(w[0]) & flag_mask(kind)),
        csb: words_after(line, "csb").map(|w| hex(w[0])),
    };
    (seen, (lf[0], lf[1], tm[0]))
}

/// OTW's callback in the form of a Windows line with these parts.
fn as_seen(entry: &EnumCallback, like: &Seen) -> Seen {
    let lf = &entry.logfont;
    Seen {
        kind: entry.kind,
        lf: [lf.weight, if lf.italic { 255 } else { 0 }, i32::from(lf.charset), i32::from(lf.out_precision), i32::from(lf.clip_precision), i32::from(lf.quality), i32::from(lf.pitch), 0],
        face: unicode::ansi_to_string(&lf.face),
        full: like.full.as_ref().map(|_| entry.full.clone()),
        style: like.style.as_ref().map(|_| entry.style.clone()),
        script: like.script.as_ref().map(|_| entry.script.to_string()),
        flags: like.flags.map(|_| entry.ntm[0] & flag_mask(entry.kind)),
        csb: like.csb.map(|_| entry.signature[4]),
    }
}

fn sizes_of(entry: &EnumCallback) -> Sizes {
    let tm = entry.ntm_bytes(true);
    (entry.logfont.height, entry.logfont.width, i32::from_le_bytes([tm[0], tm[1], tm[2], tm[3]]))
}

/// A block of lines: its header, its callbacks and `ret R calls N`.
struct Block<'a> {
    header: &'a str,
    lines: Vec<&'a str>,
    ret: i32,
    calls: usize,
}

fn blocks() -> Vec<Block<'static>> {
    let mut out: Vec<Block> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("ret ") {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let block = out.last_mut().unwrap();
            block.ret = words[0].parse().unwrap();
            block.calls = words[2].parse().unwrap();
        } else if line.starts_with("e type") || line.starts_with("f type") || line.starts_with("ea type") {
            out.last_mut().unwrap().lines.push(line);
        } else if !line.starts_with("cp ") {
            out.push(Block { header: line, lines: Vec::new(), ret: 0, calls: 0 });
        }
    }
    out
}

/// The request a block's header stands for.
fn request(header: &str) -> Option<EnumRequest> {
    let name = header.find('"').map(|at| header[at + 1..at + 1 + header[at + 1..].find('"').unwrap()].as_bytes().to_vec());
    let charset = header.rsplit(' ').next().and_then(|w| w.parse().ok());
    match header.split(' ').next()? {
        "ex" => Some(EnumRequest::new(EnumCall::Ex, name, charset?)),
        "fam" => Some(EnumRequest::new(EnumCall::Families, name, 1)),
        "fonts" => Some(EnumRequest::new(EnumCall::Fonts, name, 1)),
        "all" => Some(EnumRequest::new(EnumCall::Ex, None, charset?)),
        "allfam" => Some(EnumRequest::new(EnumCall::Families, None, 1)),
        "allfonts" => Some(EnumRequest::new(EnumCall::Fonts, None, 1)),
        _ => None,
    }
}

/// Each name's callbacks: the font type, the LOGFONT (but its cell),
/// elfFullName, elfStyle and elfScript, ntmFlags and fsCsb[0], in
/// Windows' order: the styles (Regular, Bold, Bold Italic, Italic as the
/// family has them) each at every charset it has at DEFAULT_CHARSET, at
/// the one asked for else (OEM_CHARSET where Windows' font has it);
/// EnumFontFamilies and EnumFonts each style once; a raster font each
/// size; a FontSubstitutes name (MS Shell Dlg, Helv) its font's under
/// that name; a name no font has none.
#[test]
fn each_name_is_enumerated_as_on_windows() {
    let ctx = ApiContext::default();
    let mut checked = 0;
    for block in blocks().iter().filter(|b| ["ex ", "fam ", "fonts "].iter().any(|p| b.header.starts_with(p))) {
        let request = request(block.header).unwrap();
        let got = enum_callbacks(&ctx, &request);
        let windows: Vec<Seen> = block.lines.iter().map(|l| parse(l).0).collect();
        let ours: Vec<Seen> = got.iter().zip(&windows).map(|(e, w)| as_seen(e, w)).collect();
        // (EnumFontFamilies' and EnumFonts' charset substitutes, Arial
        // CE and the rest, are not kept: `lines` is Windows' others.)
        assert!(block.lines.len() == block.calls || (!block.header.starts_with("ex ") && block.lines.len() < block.calls), "{}", block.header);
        assert_eq!(got.len(), block.lines.len(), "{}: {:?}", block.header, got.iter().map(|e| (&e.style, e.logfont.charset)).collect::<Vec<_>>());
        assert_eq!(ours, windows, "{}", block.header);
        checked += 1;
    }
    assert!(checked > 200, "{checked}");
}

/// Every family (an empty or NULL name): Windows' raster fonts, vector
/// fonts and TrueType families OTW has, in Windows' order, each once per
/// charset (its first style that has it) at DEFAULT_CHARSET, once at
/// ANSI, SYMBOL and OEM_CHARSET where a style has it, and once to
/// EnumFontFamilies and EnumFonts: font pickers list each family once.
#[test]
fn every_family_is_enumerated_in_windows_order() {
    let ctx = ApiContext::default();
    let short = |l: &str| {
        let words: Vec<&str> = l.split('"').collect();
        let numbers: Vec<&str> = words[2].split_whitespace().collect();
        // type, face, charset, weight, italic, style, script
        (l.split_whitespace().nth(2).unwrap().to_string(), words[1].to_string(), numbers[1].to_string(), numbers[3].to_string(), numbers[5].to_string(), quoted_after(l, "style"), quoted_after(l, "script"))
    };
    let mut checked = 0;
    for block in blocks().iter().filter(|b| b.header.starts_with("all")) {
        let mut got = enum_callbacks(&ctx, &request(block.header).unwrap());
        // OTW's own Source Sans 3, which Windows has not, comes last
        // (`source_sans_tests`).
        let own = got.iter().rev().take_while(|e| super::enum_fonts::SHIPPED.contains(&unicode::ansi_to_string(&e.logfont.face).as_str())).count();
        got.truncate(got.len() - own);
        let windows: Vec<_> = block.lines.iter().map(|l| short(l)).collect();
        let ours: Vec<_> = got
            .iter()
            .zip(windows.iter().chain(core::iter::repeat(&windows[0])))
            .map(|(e, w)| {
                let lf = &e.logfont;
                (
                    e.kind.to_string(),
                    unicode::ansi_to_string(&lf.face),
                    lf.charset.to_string(),
                    lf.weight.to_string(),
                    (if lf.italic { 255 } else { 0 }).to_string(),
                    w.5.as_ref().map(|_| e.style.clone()),
                    w.6.as_ref().map(|_| e.script.to_string()),
                )
            })
            .collect();
        assert_eq!(ours, windows, "{}", block.header);
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// Guest memory whose callback returns 0 on its `stop`th call and `ret`
/// on the others, counting them.
struct Callbacks {
    memory: Sparse,
    calls: usize,
    stop: usize,
    ret: i32,
    seen: Vec<Vec<u8>>,
}

impl crate::win32::GuestMemory for Callbacks {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest_wide(&mut self, _func: u32, args: &[u64]) -> Option<u64> {
        self.calls += 1;
        let elf = self.memory.read_bytes(args[0] as u32, 348)?;
        let ntm = self.memory.read_bytes(args[1] as u32, 100)?;
        self.seen.push([elf, ntm].concat());
        let value = if self.calls == self.stop { 0 } else { self.ret };
        Some(value as u32 as u64)
    }
}

/// A callback returning 0 stops the enumeration, which returns 0; else
/// it goes on to the end and returns the last callback's value (7, -1);
/// with no callback made it returns 1.
#[test]
fn the_callbacks_value_stops_it_and_is_returned() {
    let ctx = ApiContext::default();
    let mut checked = 0;
    for block in blocks().iter().filter(|b| b.header.starts_with("stop")) {
        let words: Vec<&str> = block.header.split_whitespace().collect();
        let (stop, ret): (usize, i32) = (words[1].parse().unwrap(), words[3].parse().unwrap());
        let call = if words[0] == "stop" { EnumCall::Ex } else { EnumCall::Families };
        let mut memory = Callbacks { memory: Sparse::new(4), calls: 0, stop, ret, seen: Vec::new() };
        let result = enum_font_families(&ctx, &mut memory, &EnumRequest::new(call, Some(b"Arial".to_vec()), 1), 0x1000, 0, true);
        // (Run to the end, EnumFontFamilies gives Arial's four styles:
        // Windows' 28 are those with its charset substitutes, Arial CE
        // and the rest, `each_name_is_enumerated_as_on_windows`.)
        let styles = blocks().iter().find(|b| b.header == "fam \"Arial\"").unwrap().lines.len();
        let calls = if words[0] == "stopfam" && block.calls > styles { styles } else { block.calls };
        assert_eq!((result as i32, memory.calls), (block.ret, calls), "{}", block.header);
        checked += 1;
    }
    assert_eq!(checked, 10);
    let mut memory = Callbacks { memory: Sparse::new(4), calls: 0, stop: 0, ret: 0, seen: Vec::new() };
    let none = EnumRequest::new(EnumCall::Ex, Some(b"No Such Face".to_vec()), 1);
    assert_eq!((enum_font_families(&ctx, &mut memory, &none, 0x1000, 0, true), memory.calls), (1, 0));
}

/// The structures the callback gets: ENUMLOGFONTEXW (LOGFONTW, then
/// elfFullName, elfStyle and elfScript) and NEWTEXTMETRICEXW
/// (TEXTMETRICW, ntmFlags, ntmSizeEM, ntmCellHeight, ntmAvgWidth, the
/// FONTSIGNATURE); EnumFontFamiliesExA's the same in ANSI (the `exa`
/// lines: Arial Bold's "Arial Bold", "Bold", "Western").
#[test]
fn the_structures_are_windows_layout() {
    let ctx = ApiContext::default();
    let mut memory = Callbacks { memory: Sparse::new(4), calls: 0, stop: 0, ret: 1, seen: Vec::new() };
    enum_font_families(&ctx, &mut memory, &EnumRequest::new(EnumCall::Ex, Some(b"Arial".to_vec()), 1), 0x1000, 0, true);
    let wide_at = |bytes: &[u8], at: usize, chars: usize| -> String {
        let units: Vec<u16> = bytes[at..at + chars * 2].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    };
    let bold_hebrew = &memory.seen[10];
    assert_eq!(wide_at(bold_hebrew, 28, 32), "Arial");
    assert_eq!(wide_at(bold_hebrew, 92, 64), "Arial Bold");
    assert_eq!(wide_at(bold_hebrew, 220, 32), "Bold");
    assert_eq!(wide_at(bold_hebrew, 284, 32), "Hebrew");
    assert_eq!((bold_hebrew[23], bold_hebrew[348 + 56]), (177, 177), "lfCharSet and tmCharSet");
    let ntm = |at: usize| u32::from_le_bytes(bold_hebrew[348 + at..348 + at + 4].try_into().unwrap());
    assert_eq!(ntm(60) & 0xFF, 0x20, "ntmFlags NTM_BOLD");
    assert_eq!(ntm(92), 0x400001ff, "fsCsb[0] the Windows font's");
    let entries = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Ex, Some(b"Arial".to_vec()), 1));
    for (entry, line) in entries.iter().zip(blocks().iter().find(|b| b.header.starts_with("exa ")).unwrap().lines.iter()) {
        let elf = entry.elf_bytes(false);
        let text = |at: usize, len: usize| String::from_utf8_lossy(&elf[at..at + len]).trim_end_matches('\0').to_string();
        assert_eq!(elf.len(), 188);
        assert_eq!(entry.ntm_bytes(false).len(), 96);
        assert_eq!(
            (text(28, 32), Some(text(60, 64)), Some(text(124, 32)), Some(text(156, 32))),
            (quoted_after(line, "type 4").unwrap_or_default(), quoted_after(line, "full"), quoted_after(line, "style"), quoted_after(line, "script")),
            "{line}"
        );
    }
}

/// A TrueType face is enumerated at the em of 32 pixels: lfHeight its
/// cell there, lfWidth its average width, tmHeight the cell (Arial 36
/// and 14, Tahoma 39 and 14): pinned for the regular faces whose OTW
/// font has Windows' metrics there (Tahoma itself; Arial by
/// `ttfont::measured`, #1377). The other stand-ins' cells at that em are
/// their own (Liberation Sans Bold 37, Selawik 45 for Segoe UI's 43, the
/// CJK fonts' Droid Sans Fallback 42 x 32): they are what GetTextMetrics
/// gives for them, not this call's. A raster font's sizes and the vector
/// fonts' cell are Windows' own (`RASTER`, `VECTOR`).
#[test]
fn a_face_is_enumerated_at_the_em_of_32() {
    let ctx = ApiContext::default();
    let mut checked = 0;
    for block in blocks().iter().filter(|b| b.header.starts_with("ex ") && b.header.ends_with(" cs 1")) {
        let face = &block.header[4..block.header.rfind('"').unwrap()];
        let truetype = SIZED_TRUETYPE.contains(&face);
        if !truetype && !SIZED_RASTER.contains(&face) {
            continue;
        }
        let got = enum_callbacks(&ctx, &request(block.header).unwrap());
        let regular = |(e, _): &(&EnumCallback, &&str)| !truetype || (e.logfont.weight == 400 && !e.logfont.italic);
        let pairs: Vec<(&EnumCallback, &&str)> = got.iter().zip(block.lines.iter()).filter(regular).collect();
        let ours: Vec<Sizes> = pairs.iter().map(|(e, _)| sizes_of(e)).map(|(h, w, tm)| (h, w, if truetype { tm } else { h })).collect();
        let windows: Vec<Sizes> = pairs.iter().map(|(_, l)| parse(l).1).collect();
        assert!(!ours.is_empty(), "{face}");
        assert_eq!(ours, windows, "{face}");
        checked += 1;
    }
    assert_eq!(checked, SIZED_TRUETYPE.len() + SIZED_RASTER.len());
}

/// The TrueType faces whose cell at the em of 32 OTW's font gives as
/// Windows', and the raster and vector fonts (and Helv and Tms Rmn, MS
/// Sans Serif's and MS Serif's sizes).
const SIZED_TRUETYPE: [&str; 3] = ["Arial", "Tahoma", "MS Shell Dlg 2"];
const SIZED_RASTER: [&str; 12] = ["MS Sans Serif", "MS Serif", "Small Fonts", "Courier", "System", "Fixedsys", "Terminal", "Helv", "Tms Rmn", "Modern", "Roman", "Script"];

/// A font OTW has that Windows' list does not (Liberation Sans, a family
/// of OTW's own fonts; Meiryo, a name OTW's FontSubstitutes gives a font
/// for) is enumerated by its name with the styles its faces have, each
/// at the charsets of its own code page bits, its regular Western one
/// first; never in the list of every family.
#[test]
fn a_font_of_otws_own_is_enumerated_by_its_name() {
    let ctx = ApiContext::default();
    let liberation = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, Some(b"Liberation Sans".to_vec()), 1));
    let styles: Vec<(&str, i32, bool, u8)> = liberation.iter().map(|e| (e.style.as_str(), e.logfont.weight, e.logfont.italic, e.logfont.charset)).collect();
    assert_eq!(styles, [("Regular", 400, false, 0), ("Bold", 700, false, 0), ("Bold Italic", 700, true, 0), ("Italic", 400, true, 0)]);
    assert_eq!(liberation[0].full, "Liberation Sans");
    let ex = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Ex, Some(b"Liberation Sans".to_vec()), 1));
    let regular: Vec<u8> = ex.iter().filter(|e| e.style == "Regular").map(|e| e.logfont.charset).collect();
    assert_eq!(regular, charsets_of(ex[0].signature[4]));
    assert!(regular.len() > 1 && regular[0] == 0, "{regular:?}");
    let meiryo = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, Some(b"Meiryo".to_vec()), 1));
    assert!(!meiryo.is_empty() && meiryo.iter().all(|e| e.logfont.face == b"Meiryo"));
    let all = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, None, 1));
    assert!(!all.iter().any(|e| e.logfont.face == b"Liberation Sans" || e.logfont.face == b"Meiryo"));
}

/// A font a user installed is enumerated at once, among all families
/// and by its name, and no longer once removed (#2445).
#[test]
fn an_installed_font_is_enumerated_without_a_restart() {
    use crate::win32::fonts::installed::{self, testing, Scope, User};
    let _drive = crate::win32::crt::TestDir::drive("fonts-enumerated");
    let ctx = ApiContext::default();
    let user = User { hkcu: "HKEY_USERS\\S-1-5-21-2445-1001".into(), local: "C:\\Users\\Alice\\AppData\\Local".into() };
    let all = |ctx: &ApiContext| enum_callbacks(ctx, &EnumRequest::new(EnumCall::Families, None, 1)).iter().filter(|e| e.logfont.face == b"Probe Sans").count();
    assert_eq!(all(&ctx), 0);
    let regular = installed::install("ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    installed::install("ProbeSans-Bold.ttf", &testing::font("Probe Sans", "Bold", false, &[]), Scope::Machine, &user, false).unwrap();
    assert_eq!(all(&ctx), 1, "one callback for the family");
    let named = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, Some(b"Probe Sans".to_vec()), 1));
    let styles: Vec<(&str, i32, u32)> = named.iter().map(|e| (e.style.as_str(), e.logfont.weight, e.kind)).collect();
    assert_eq!(styles, [("Regular", 400, 4), ("Bold", 700, 4)], "its faces, TrueType");
    assert_eq!(named[0].full, "Probe Sans");
    installed::remove(&regular.path, &user).unwrap();
    let named = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, Some(b"Probe Sans".to_vec()), 1));
    assert_eq!(named.iter().map(|e| e.style.as_str()).collect::<Vec<_>>(), ["Bold"]);
}

/// The charsets of code page bits in Windows' order (Malgun Gothic
/// Semilight's: Western, Japanese, Hangul, Johab, GB2312, Big5, Hebrew,
/// Greek, Turkish, Baltic, Cyrillic, Vietnamese); Western where none;
/// Symbol for a symbol font.
#[test]
fn charsets_follow_the_code_page_bits_in_windows_order() {
    assert_eq!(charsets_of(0x003e_01bd), [0, 128, 129, 130, 134, 136, 177, 161, 162, 186, 204, 163]);
    assert_eq!(charsets_of(0), [0]);
    assert_eq!(charsets_of(0x8000_0000), [2]);
    assert_eq!((script_name(255), script_name(134), script_name(238)), ("OEM/DOS", "CHINESE_GB2312", "Central European"));
}

/// A font with CFF outlines a program added from a file (#2443;
/// scripts/windows-oracle/cff2443.c, run 52295464975, the sample font of
/// `fonts::cff::build`: "enumface 2 00020040 50 59 32 400 0"): a
/// DEVICE_FONTTYPE with NTM_PS_OPENTYPE | NTM_REGULAR, FF_MODERN and
/// variable pitch, its cell at the em of 32.
#[test]
fn a_cff_face_is_enumerated_as_a_device_font_with_ps_opentype() {
    let ctx = ApiContext::default();
    let faces = crate::win32::ttfont::parse_faces(crate::win32::fonts::cff::build::sample());
    ctx.shared.borrow_mut().ttfont.add_file_faces("cff2443.otf", true, faces);
    let request = super::enum_fonts::EnumRequest::new(super::enum_fonts::EnumCall::Ex, Some(b"OTW Cff Sample".to_vec()), 1);
    let callbacks = super::enum_fonts::enum_callbacks(&ctx, &request);
    assert_eq!(callbacks.len(), 1);
    let c = &callbacks[0];
    let seen = (c.kind, c.ntm[0], c.logfont.pitch, c.ntm_bytes(true)[55], c.logfont.height, c.logfont.weight, c.logfont.charset);
    assert_eq!(seen, (2, 0x0002_0040, 50, 59, 32, 400, 0));
}
