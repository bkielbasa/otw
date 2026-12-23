//! Characters a raster font lacks, call by call (#1290), replaying what
//! scripts/windows-oracle/raster1290.c printed on Windows Server 2025
//! (runs 51070809830, 51071462571 and 51071833975; Server 2022 the same
//! but for the TrueType fonts' antialiasing and a few code points its
//! fonts have, see `links`):
//! - `../testdata/raster1290-windows.txt`: for System, MS Sans Serif,
//!   Courier, MS Serif, Fixedsys and Terminal at six charsets and
//!   lfHeight 0 and -11, the font the mapper gives (a charset the raster
//!   font lacks gives Arial: those blocks keep their `font` line alone),
//!   then for each string the extents, GetCharWidth32W, GetGlyphIndicesW
//!   and GetCharacterPlacementW, and what TextOutW, ExtTextOutW (plain,
//!   ETO_IGNORELANGUAGE, ETO_GLYPH_INDEX), DrawTextW and TabbedTextOutW
//!   draw for each code unit: D the default character, G an antialiased
//!   (linked TrueType) glyph, O other black pixels, E nothing.
//! - `../testdata/raster1290-chars-windows.txt`: 72 sample code points,
//!   each alone and whether it makes the alpha before it linked.
//! - `../testdata/raster1290-scan-windows.txt`: every code point that
//!   does (`links::LINKING`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::links::{links, LINKING};
use super::*;
use crate::win32::gdi::test_support::*;
use crate::win32::ImportName;

const WINDOWS: &str = include_str!("../testdata/raster1290-windows.txt");
const CHARS: &str = include_str!("../testdata/raster1290-chars-windows.txt");
const SCAN: &str = include_str!("../testdata/raster1290-scan-windows.txt");

/// The probe's wide strings.
const STRINGS: [(&str, &str); 18] = [
    ("latin", "Ab cd"),
    ("latin1", "A\u{E9} \u{F1}\u{FC}\u{FF}"),
    ("greek", "Ab \u{3B1}\u{3B2}\u{3B3} cd"),
    ("cyrillic", "Ab \u{436}\u{438}\u{43B} cd"),
    ("cjk", "Ab \u{6F22}\u{5B57} cd"),
    ("bullet", "Ab \u{2022}\u{20AC} cd"),
    ("star", "Ab \u{2605}\u{2192} cd"),
    ("fffd", "Ab \u{FFFD} cd"),
    ("onlygreek", "\u{3B1}\u{3B2}\u{3B3}"),
    ("onlycyr", "\u{436}\u{438}\u{43B}"),
    ("only", "\u{3B1}\u{436}\u{6F22}\u{2605}"),
    ("greekcjk", "Ab \u{3B1} \u{6F22} cd"),
    ("cjkgreek", "Ab \u{6F22} \u{3B1} cd"),
    ("greekstar", "Ab \u{3B1} \u{2605} cd"),
    ("greekadjcjk", "Ab \u{3B1}\u{6F22} cd"),
    ("cjkadjgreek", "\u{6F22}\u{3B1} cd"),
    ("greekfirst", "\u{3B1} cd"),
    ("greekfffd", "Ab \u{3B1}\u{FFFD} cd"),
];

fn text_of(name: &str) -> &'static str {
    STRINGS.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("{name}")).1
}

/// A string's lines: its measures and each call's cells.
#[derive(Default, Debug)]
struct Measured {
    exex: Vec<i32>,
    cw: Vec<i32>,
    /// (call, its width or -1, its box, its cell classes or "same").
    calls: Vec<(String, i32, Option<[i32; 4]>, String)>,
}

impl Measured {
    fn call(&self, name: &str) -> &(String, i32, Option<[i32; 4]>, String) {
        self.calls.iter().find(|c| c.0 == name).unwrap_or_else(|| panic!("{name}"))
    }

    /// Each code unit's advance.
    fn advances(&self) -> Vec<i32> {
        self.exex.iter().scan(0, |at, &e| Some(e - core::mem::replace(at, e))).collect()
    }
}

/// A raster font's block: face, charset, height, and its strings.
struct Block {
    face: String,
    charset: u8,
    height: i32,
    strings: Vec<(String, Measured)>,
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

/// The blocks of the raster fonts the mapper gives as themselves.
fn blocks() -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut raster = false;
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once('"').unwrap();
            let words: Vec<&str> = rest.split_whitespace().collect();
            raster = !rest.contains("got \"Arial\"");
            if raster {
                out.push(Block { face: face.into(), charset: words[1].parse().unwrap(), height: words[3].parse().unwrap(), strings: Vec::new() });
            }
            continue;
        }
        let Some(block) = out.last_mut().filter(|_| raster) else { continue };
        if let Some(rest) = line.strip_prefix("s ") {
            let (name, rest) = rest.split_once(" ext ").unwrap();
            let exex = rest.split_once(" exex ").unwrap().1.split_once(" cw ").unwrap();
            let cw = exex.1.split_once(" gi ").unwrap().0;
            block.strings.push((name.into(), Measured { exex: numbers(exex.0), cw: numbers(cw), calls: Vec::new() }));
        } else if let Some(rest) = line.strip_prefix("c ") {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let (call, name) = (words[0], words[1]);
            let width = if words[3] == "-" { -1 } else { words[3].parse().unwrap() };
            let ink = (words[5] != "none").then(|| [5, 6, 7, 8].map(|k| words[k].parse::<i32>().unwrap()));
            let cells = if rest.ends_with(" same") { "same".into() } else { rest.split_once(" cells ").unwrap().1.split(':').next().unwrap().to_string() };
            // (TextOutA's lines are of the A strings.)
            if let Some((_, measured)) = block.strings.iter_mut().find(|(n, _)| n == name) {
                measured.calls.push((call.into(), width, ink, cells));
            }
        }
    }
    out
}

/// Whether Windows' TextOutW linked a string: a character the font lacks
/// is an antialiased glyph, or as wide as no default character
/// (GetCharWidth32W gives each the default character's width).
fn windows_linked(units: &[u16], measured: &Measured) -> bool {
    let cells = &measured.call("tow").3;
    let advances = measured.advances();
    units.iter().enumerate().any(|(k, &u)| bitmap_byte(u32::from(u)).is_none() && (cells.as_bytes()[k] == b'G' || advances[k] != measured.cw[k]))
}

fn logfont(face: &str, charset: u8, height: i32) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The linking runs are Windows' scan, in System and in MS Sans Serif
/// alike, and the sample code points of the `chars` round agree: each
/// leaves the alpha before it the default character (4 wide) or links
/// it (9).
#[test]
fn the_linking_runs_are_what_windows_links() {
    let mut faces: Vec<(String, Vec<(u32, u32)>)> = Vec::new();
    for line in SCAN.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            assert!(rest.ends_with("alpha 4"), "{line}");
            faces.push((rest.split('"').next().unwrap().into(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("t ") {
            let (first, last) = rest.split_once(' ').unwrap();
            faces.last_mut().unwrap().1.push((u32::from_str_radix(first, 16).unwrap(), u32::from_str_radix(last, 16).unwrap()));
        }
    }
    assert_eq!(faces.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["System", "MS Sans Serif"]);
    for (face, runs) in &faces {
        assert_eq!(runs.as_slice(), LINKING.as_slice(), "{face}");
    }
    assert!(LINKING.windows(2).all(|w| w[0].1 < w[1].0 && w[0].0 <= w[0].1));
    let mut checked = 0;
    for line in CHARS.lines().filter(|l| l.starts_with("x ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let code = u32::from_str_radix(words[1], 16).unwrap();
        let alpha = (words[7], words[8]);
        assert!(alpha == ("D", "4") || alpha == ("O", "4") || alpha == ("G", "9"), "{line}");
        // (A combining acute after a space links "Ab α ́ cd"; after the
        // alpha itself, the scan's "ά", it does not.)
        if code == 0x301 {
            assert!(!links(code) && alpha.0 == "G");
            continue;
        }
        assert_eq!(links(code), alpha.0 == "G", "{line}");
        checked += 1;
    }
    assert_eq!(checked, 2 * 71);
    assert!(links(0x6F22) && links(0x2605) && links(0x2021) && links(0x1F600) && links(0x9));
    assert!(!links(0x3B1) && !links(0x436) && !links(0x141) && !links(0xFFFD) && !links(0xC) && !links(0x41));
}

/// For each raster font Windows gives as itself, each string: TextOutW
/// links it where `gdi_links` says (a character of `LINKING`, and never
/// in Terminal), ETO_IGNORELANGUAGE never does (its ink no wider than
/// the default characters make it), and DrawTextW and TabbedTextOutW
/// always link a string the font lacks characters of (their width not
/// the default characters').
#[test]
fn gdi_links_a_line_where_windows_does() {
    let mut checked = 0;
    let mut linked = 0;
    for block in blocks() {
        assert!(matches!(block.charset, 0 | 1 | 255), "{}", block.face);
        let lf = logfont(&block.face, block.charset, block.height);
        for (name, measured) in &block.strings {
            let units = wide(text_of(name));
            let at = format!("{} cs {} h {} {name}", block.face, block.charset, block.height);
            if !lacks(&units) {
                continue;
            }
            let windows = windows_linked(&units, measured);
            assert_eq!(gdi_links(&lf, &units, 0), windows, "{at}");
            assert!(!gdi_links(&lf, &units, lpk::ETO_IGNORELANGUAGE), "{at}");
            let unlinked: i32 = measured.cw.iter().sum();
            let ignoring = measured.call("etowil");
            assert!(ignoring.2.is_some_and(|ink| ink[2] <= unlinked), "{at}: {ignoring:?}");
            assert_eq!(ignoring.3 == "same", !windows, "{at}");
            for call in ["dtw", "ttow"] {
                let (_, width, _, cells) = measured.call(call);
                let terminal = block.face == "Terminal";
                // (Linked or not, a fixed pitch font's line may be as
                // wide: Courier's "α cd" 36 either way.)
                assert!(!terminal || *width == unlinked, "{at} {call} {width}");
                assert_eq!(cells == "same", windows || terminal, "{at} {call}");
            }
            linked += usize::from(windows);
            checked += 1;
        }
    }
    assert_eq!((checked, linked), (24 * 15, 20 * 8));
}

/// (At 0x10000 or past it: a W call's string below is taken for no
/// pointer.)
const TEXT: u32 = 0x2_0000;
const W: i32 = 300;
const H: i32 = 40;

fn select(ctx: &ApiContext, memory: &mut Reads, dc: u32, face: &str, height: i32) {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
}

fn dc_with(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32) -> (u32, u32) {
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
    select(ctx, memory, dc, face, height);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    (dc, bits)
}

fn put(memory: &mut Reads, text: &str) -> u32 {
    let units = wide(text);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(TEXT, &bytes);
    units.len() as u32
}

fn extents(ctx: &ApiContext, memory: &mut Reads, dc: u32, text: &str) -> (Vec<i32>, i32) {
    let n = put(memory, text);
    assert_eq!(gdi(ctx, memory, "GetTextExtentExPointW", &[dc, TEXT, n, 0, 0, 0xC00, 0xB08]), 1);
    let exex = words(memory, 0xC00, n as usize).iter().map(|&v| v as i32).collect();
    assert_eq!(gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, TEXT, n, 0xB00]), 1);
    (exex, words(memory, 0xB00, 1)[0] as i32)
}

fn char_widths(ctx: &ApiContext, memory: &mut Reads, dc: u32, text: &str) -> Vec<i32> {
    wide(text)
        .iter()
        .map(|&u| {
            assert_eq!(gdi(ctx, memory, "GetCharWidth32W", &[dc, u32::from(u), u32::from(u), 0xB10]), 1);
            words(memory, 0xB10, 1)[0] as i32
        })
        .collect()
}

/// Where OTW's face has Windows' widths (System's cell of 16, at
/// lfHeight 0 and -11, and MS Sans Serif's cells of 16 and 13; their
/// default character 4, 4 and 3 pixels wide as Windows', #1395): each string
/// Windows does not link measures as Windows measures it, the default
/// character's advance for each character the font lacks, and
/// GetCharWidth32W of every code unit is Windows' (the default
/// character's for one the face lacks, linked or not). Of a linked
/// string, the characters the face has keep Windows' advances and those
/// it lacks are not the default character's.
#[test]
fn unlinked_lines_measure_as_windows_measures_them() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let (ctx, mut memory) = setup();
    let mut checked = 0;
    for block in blocks().into_iter().filter(|b| b.charset == 0 && (b.face == "System" || b.face == "MS Sans Serif")) {
        let (dc, _) = dc_with(&ctx, &mut memory, &block.face, block.height);
        for (name, measured) in &block.strings {
            let text = text_of(name);
            let units = wide(text);
            let at = format!("{} h {} {name}", block.face, block.height);
            // (The bullet, 0x95, and the euro, 0x80, too: the System
            // font's both its default character, MS Sans Serif's bullet
            // its, 3 wide in the cell of 13, #1395.)
            assert_eq!(char_widths(&ctx, &mut memory, dc, text), measured.cw, "{at}");
            let (exex, ext) = extents(&ctx, &mut memory, dc, text);
            let advances: Vec<i32> = exex.iter().scan(0, |at, &e| Some(e - core::mem::replace(at, e))).collect();
            if windows_linked(&units, measured) {
                for (k, &u) in units.iter().enumerate() {
                    if bitmap_byte(u32::from(u)).is_some() {
                        assert_eq!(advances[k], measured.advances()[k], "{at} {k}");
                    } else {
                        assert_ne!(advances[k], measured.cw[k], "{at} {k}");
                    }
                }
            } else {
                assert_eq!(exex, measured.exex, "{at}");
                assert_eq!(ext, *measured.exex.last().unwrap(), "{at}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 4 * 18);
}

fn ink(memory: &mut Reads, bits: u32) -> Vec<u32> {
    words(memory, bits, (W * H) as usize)
}

/// The line drawn by an A call of these bytes on a fresh DC.
fn drawn_bytes(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32, bytes: &[u8], dx: Option<&[i32]>) -> Vec<u32> {
    let (dc, bits) = dc_with(ctx, memory, face, height);
    memory.write_bytes(0xA00, bytes);
    match dx {
        Some(dx) => {
            let dx: Vec<u8> = dx.iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0xE00, &dx);
            gdi(ctx, memory, "ExtTextOutA", &[dc, 2, 3, 0, 0, 0xA00, bytes.len() as u32, 0xE00]);
        }
        None => {
            gdi(ctx, memory, "TextOutA", &[dc, 2, 3, 0xA00, bytes.len() as u32]);
        }
    }
    ink(memory, bits)
}

/// The line drawn by ExtTextOutW with these options (and lpDx).
fn drawn_wide(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32, text: &str, options: u32, dx: Option<&[i32]>) -> Vec<u32> {
    let (dc, bits) = dc_with(ctx, memory, face, height);
    let n = put(memory, text);
    let at = match dx {
        Some(dx) => {
            let dx: Vec<u8> = dx.iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0xE00, &dx);
            0xE00
        }
        None => 0,
    };
    gdi(ctx, memory, "ExtTextOutW", &[dc, 2, 3, options, 0, TEXT, n, at]);
    ink(memory, bits)
}

/// TextOutW and ExtTextOutW draw a line GDI does not link with the face's
/// default character for each character it lacks: "Ab αβγ cd" in System
/// is the pixels of "Ab \x80\x80\x80 cd" (Windows: the cells D, the
/// default character's pixels; the System font's 0x80, for its 0x81 draws
/// nothing, #1513); ETO_IGNORELANGUAGE does so to a line it
/// would link ("Ab 漢字 cd"), and lpDx places the default characters;
/// without it that line links, and "Ab α 漢 cd" links its alpha too.
#[test]
fn an_unlinked_line_is_drawn_with_the_default_character() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let (ctx, mut memory) = setup();
    let default = drawn_bytes(&ctx, &mut memory, "System", 0, b"Ab \x80\x80\x80 cd", None);
    assert_eq!(drawn_wide(&ctx, &mut memory, "System", 0, "Ab \u{3B1}\u{3B2}\u{3B3} cd", 0, None), default);
    let (dc, bits) = dc_with(&ctx, &mut memory, "System", 0);
    let n = put(&mut memory, "Ab \u{3B1}\u{3B2}\u{3B3} cd");
    gdi(&ctx, &mut memory, "TextOutW", &[dc, 2, 3, TEXT, n]);
    assert_eq!(ink(&mut memory, bits), default);

    let cjk = "Ab \u{6F22}\u{5B57} cd";
    let both = drawn_bytes(&ctx, &mut memory, "System", 0, b"Ab \x80\x80 cd", None);
    assert_eq!(drawn_wide(&ctx, &mut memory, "System", 0, cjk, lpk::ETO_IGNORELANGUAGE, None), both);
    assert_ne!(drawn_wide(&ctx, &mut memory, "System", 0, cjk, 0, None), both);
    let dx = [9, 9, 5, 12, 12, 5, 9, 9];
    assert_eq!(drawn_wide(&ctx, &mut memory, "System", 0, cjk, lpk::ETO_IGNORELANGUAGE, Some(&dx)), drawn_bytes(&ctx, &mut memory, "System", 0, b"Ab \x80\x80 cd", Some(&dx)));

    let (dc, _) = dc_with(&ctx, &mut memory, "System", 0);
    let default_width = char_widths(&ctx, &mut memory, dc, "\u{3B1}")[0];
    assert_eq!(default_width, 4);
    let (exex, _) = extents(&ctx, &mut memory, dc, "Ab \u{3B1} \u{6F22} cd");
    assert_ne!(exex[3] - exex[2], default_width, "the alpha linked");
    let (exex, _) = extents(&ctx, &mut memory, dc, "Ab \u{3B1}\u{FFFD} cd");
    assert_eq!((exex[3] - exex[2], exex[4] - exex[3]), (4, 4));
}

/// The five bytes Windows-1252 leaves undefined (0x81, 0x8D, 0x8F, 0x90,
/// 0x9D) draw nothing in a raster font, at the default character's
/// width, whichever A call draws them (TextOutA, ExtTextOutA with and
/// without lpDx), while a character the face lacks is drawn as the
/// default glyph (#1513; raster1290.c round def1395: TextOutA of them
/// draws nothing, the default width).
#[test]
fn the_undefined_bytes_draw_nothing_at_the_default_width() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let (ctx, mut memory) = setup();
    let mut checked = 0;
    for (face, height) in [("System", 0), ("MS Sans Serif", 0), ("MS Sans Serif", -11), ("MS Serif", 0), ("Courier", 0), ("Fixedsys", 0), ("Small Fonts", 0)] {
        let blank = drawn_bytes(&ctx, &mut memory, face, height, b"", None);
        let (dc, _) = dc_with(&ctx, &mut memory, face, height);
        let default_width = char_widths(&ctx, &mut memory, dc, "\u{3B1}")[0];
        let lacking = drawn_wide(&ctx, &mut memory, face, height, "\u{3B1}", 0, None);
        for byte in [0x81u8, 0x8D, 0x8F, 0x90, 0x9D] {
            let at = format!("{face} h {height} {byte:#x}");
            assert_eq!(drawn_bytes(&ctx, &mut memory, face, height, &[byte], None), blank, "{at}");
            assert_eq!(drawn_bytes(&ctx, &mut memory, face, height, &[byte], Some(&[7])), blank, "{at}");
            let widths = char_widths(&ctx, &mut memory, dc, &char::from(byte).to_string());
            assert_eq!(widths, [default_width], "{at}");
            let (a, _) = extents(&ctx, &mut memory, dc, "aa");
            memory.write_bytes(0xA00, &[b'a', byte, b'a']);
            assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[dc, 0xA00, 3, 0xB00]), 1);
            assert_eq!(words(&mut memory, 0xB00, 1)[0] as i32, a[1] + default_width, "{at}");
            checked += 1;
        }
        assert_ne!(lacking, blank, "{face}: a lacking character is drawn");
    }
    assert_eq!(checked, 35);
}

/// Where Windows links whatever the line: DrawTextW (USER's) of
/// "Ab αβγ cd" in System is not the default characters' width
/// (Windows: 64 for GetTextExtentPoint32W's 51), and MS Shell Dlg, a
/// TrueType font on Windows that OTW draws in its bitmap face, links
/// Greek; Terminal never links ("Ab 漢 cd": the han character the
/// default character).
#[test]
fn draw_text_and_truetype_stand_ins_link_and_terminal_never() {
    if crate::win32::fonts::db().family_index(FIRST).is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let (ctx, mut memory) = setup();
    let greek = "Ab \u{3B1}\u{3B2}\u{3B3} cd";
    let (dc, _) = dc_with(&ctx, &mut memory, "System", 0);
    let (_, unlinked) = extents(&ctx, &mut memory, dc, greek);
    assert_eq!(unlinked, 51);
    let n = put(&mut memory, greek);
    memory.write_bytes(0xD00, &[0u8; 16]);
    crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("DrawTextW".into()), &[dc, TEXT, n, 0xD00, 0x400 | 0x20 | 0x800], 0).unwrap();
    let rect = words(&mut memory, 0xD00, 4);
    assert_ne!(rect[2] as i32, unlinked);

    let (dc, _) = dc_with(&ctx, &mut memory, "MS Shell Dlg", 0);
    let widths = char_widths(&ctx, &mut memory, dc, "\u{3B1}");
    let (exex, _) = extents(&ctx, &mut memory, dc, "\u{3B1}\u{3B2}");
    let face = gdi::LogFont { face: b"MS Shell Dlg".to_vec(), ..logfont("", 1, 0) }.face();
    assert_eq!(exex[0], widths[0]);
    assert_ne!(widths[0], face.advance(DEFAULT_BYTE));
    assert!(gdi_links(&logfont("MS Shell Dlg", 1, 0), &wide(greek), 0));

    let (dc, _) = dc_with(&ctx, &mut memory, "Terminal", 0);
    let (exex, _) = extents(&ctx, &mut memory, dc, "Ab \u{6F22} cd");
    let default_width = char_widths(&ctx, &mut memory, dc, "\u{6F22}")[0];
    assert_eq!(exex[3] - exex[2], default_width);
}

/// GetCharWidth32W in a bitmap face: a character the face has is its
/// byte's advance (U+2022, byte 0x95), any other the default character's
/// (Windows' MS Sans Serif at -11: Greek, Cyrillic, CJK, U+2605, U+FFFD
/// all 3, linked or not).
#[test]
fn get_char_width_w_gives_a_lacking_character_the_default_width() {
    let (ctx, mut memory) = setup();
    let (dc, _) = dc_with(&ctx, &mut memory, "MS Sans Serif", -11);
    let face = {
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&dc).unwrap().attrs.clone();
        shared.gdi.dc_raster(&attrs)
    };
    let widths = char_widths(&ctx, &mut memory, dc, "\u{3B1}\u{436}\u{6F22}\u{2605}\u{FFFD}\u{2022}A");
    assert_eq!(widths, [3, 3, 3, 3, 3, face.advance(0x95), face.advance(b'A')]);
    memory.write_bytes(0xB10, &[0u8; 12]);
    assert_eq!(gdi(&ctx, &mut memory, "GetCharWidth32W", &[dc, 0x3B1, 0x3B3, 0xB10]), 1);
    assert_eq!(words(&mut memory, 0xB10, 3), [3, 3, 3]);
}
