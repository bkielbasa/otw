//! A raster font's name at a charset the font lacks (#1394):
//! `testdata/map1394-windows.txt` is what scripts/windows-oracle/
//! raster1290.c round `map1394` printed on Windows Server 2025 (run
//! 51097611059; Server 2022 the same but for THAI_CHARSET, where no name
//! is Gulim there and Leelawadee UI on 2025): for MS Sans Serif, System,
//! Courier, MS Serif, Fixedsys, Terminal, Small Fonts, Helv, Tms Rmn, a
//! name no font has and no name, at nineteen charsets and lfHeight 0,
//! -11, -13 and -16, then at five charsets bold, italic, with four output
//! precisions and four qualities: the face GetTextFaceW answers,
//! TEXTMETRICW (charset, pitch and family, default character, height,
//! ascent, internal leading, average and greatest width, weight, italic)
//! and GetTextCharsetInfo.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/map1394-windows.txt");

const TRUETYPE: u8 = 4;
const OUT_TT_ONLY_PRECIS: u8 = 7;

/// A line: what was asked (name, charset, height, weight, italic, output
/// precision, quality) and what Windows gave.
struct Line {
    name: String,
    charset: u8,
    height: i32,
    weight: i32,
    italic: bool,
    precision: u8,
    quality: u8,
    face: String,
    tm_charset: u8,
    pitch: u8,
    default_char: u32,
    /// tmHeight, tmAscent, tmInternalLeading, tmAveCharWidth,
    /// tmMaxCharWidth.
    tm: [i32; 5],
    info: u32,
}

fn field<'a>(words: &[&'a str], key: &str) -> &'a str {
    let at = words.iter().position(|w| *w == key).unwrap_or_else(|| panic!("{key}"));
    words[at + 1]
}

fn measured() -> Vec<Line> {
    WINDOWS
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.strip_prefix("map \"")?.split_once('"')?;
            let (asked, rest) = rest.split_once(" got \"")?;
            let (face, got) = rest.split_once('"')?;
            let asked: Vec<&str> = asked.split_whitespace().collect();
            let got: Vec<&str> = got.split_whitespace().collect();
            let n = |words: &[&str], key| field(words, key).parse::<i32>().unwrap();
            let at = got.iter().position(|w| *w == "tm").unwrap();
            let tm: Vec<i32> = got[at + 1..at + 6].iter().map(|v| v.parse().unwrap()).collect();
            Some(Line {
                name: name.to_string(),
                charset: n(&asked, "cs") as u8,
                height: n(&asked, "h"),
                weight: n(&asked, "w"),
                italic: n(&asked, "i") != 0,
                precision: n(&asked, "prec") as u8,
                quality: n(&asked, "q") as u8,
                face: face.to_string(),
                tm_charset: n(&got, "tmcs") as u8,
                pitch: n(&got, "ptf") as u8,
                default_char: n(&got, "def") as u32,
                tm: tm.try_into().unwrap(),
                info: n(&got, "info") as u32,
            })
        })
        .collect()
}

fn logfont(line: &Line) -> LogFont {
    LogFont {
        height: line.height,
        width: 0,
        escapement: 0,
        weight: line.weight,
        italic: line.italic,
        underline: false,
        strike: false,
        charset: line.charset,
        pitch: 0,
        quality: line.quality,
        orientation: 0,
        out_precision: line.precision,
        clip_precision: 0,
        face: line.name.as_bytes().to_vec(),
    }
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// A memory DC with the line's LOGFONT selected.
fn dc(ctx: &ApiContext, memory: &mut Sparse, line: &Line) -> u32 {
    let hdc = call(ctx, memory, "CreateCompatibleDC", &[0]);
    let mut bytes = vec![0u8; 60];
    bytes[..4].copy_from_slice(&line.height.to_le_bytes());
    bytes[16..20].copy_from_slice(&line.weight.to_le_bytes());
    bytes[20] = u8::from(line.italic);
    bytes[23] = line.charset;
    bytes[24] = line.precision;
    bytes[26] = line.quality;
    bytes[28..28 + line.name.len()].copy_from_slice(line.name.as_bytes());
    let _ = memory.write_bytes(0x200, &bytes);
    let font = call(ctx, memory, "CreateFontIndirectA", &[0x200]);
    call(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

fn text_face(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> String {
    let length = call(ctx, memory, "GetTextFaceA", &[hdc, 64, 0x700]);
    String::from_utf8(memory.read_bytes(0x700, length.saturating_sub(1) as usize).unwrap()).unwrap()
}

/// TEXTMETRICW: the charset, pitch and family, default character and the
/// five sizes of `Line::tm`.
fn metrics(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> (u8, u8, u32, [i32; 5]) {
    assert_eq!(call(ctx, memory, "GetTextMetricsW", &[hdc, 0xA00]), 1);
    let tm = memory.read_bytes(0xA00, 60).unwrap();
    let i = |at: usize| i32::from_le_bytes(tm[at..at + 4].try_into().unwrap());
    let default_char = u32::from(u16::from_le_bytes([tm[48], tm[49]]));
    (tm[56], tm[55], default_char, [i(0), i(4), i(12), i(20), i(24)])
}

/// The raster names (all but the control rows).
fn raster(line: &Line) -> bool {
    crate::win32::gdi::RASTER_FACES.iter().any(|r| r.eq_ignore_ascii_case(&line.name))
}

/// The charsets whose mapped font `mapped_family` does not follow
/// (`mapping_tests::followed`): JOHAB_CHARSET and THAI_CHARSET.
fn followed(line: &Line) -> bool {
    !matches!(line.charset, 130 | 222)
}

#[test]
fn the_measurements_are_all_there_and_a_raster_name_elsewhere_is_a_name_no_font_has() {
    let lines = measured();
    assert_eq!(WINDOWS.lines().next(), Some("cp 1252 437"));
    assert_eq!(lines.len(), 11 * (19 * 4 + 5 * 10));
    let mut elsewhere = 0;
    for line in lines.iter().filter(|l| raster(l) && l.face != l.name) {
        let control = lines
            .iter()
            .find(|c| {
                c.name == "No Such Face" && (c.charset, c.height, c.weight, c.italic, c.precision, c.quality) == (line.charset, line.height, line.weight, line.italic, line.precision, line.quality)
            })
            .unwrap();
        elsewhere += 1;
        if line.name == "Tms Rmn" && control.face == "Arial" && !(line.precision == OUT_TT_ONLY_PRECIS && line.charset < 2) {
            // Times New Roman where a name no font has is Arial (but
            // where OUT_TT_ONLY_PRECIS overrides the raster font itself).
            assert_eq!((line.face.as_str(), line.tm_charset), ("Times New Roman", control.tm_charset), "Windows");
            continue;
        }
        if line.name == "Tms Rmn" && !followed(line) {
            // Segoe UI Variable Small (Light) at THAI_CHARSET and
            // JOHAB_CHARSET, where `mapped_family` is not followed.
            assert!(line.face.starts_with("Segoe UI Variable Small"), "Windows: {}", line.face);
            continue;
        }
        let got = |l: &Line| (l.face.clone(), l.tm_charset, l.pitch, l.default_char, l.tm, l.info);
        assert_eq!(got(line), got(control), "Windows: {:?} at {} is a name no font has", line.name, line.charset);
    }
    // Of 9 * 126 lines, 246 are the raster font itself.
    assert_eq!(elsewhere, 888);
}

/// Windows gives a raster font only at its charsets (`gdi::raster_charsets`),
/// whatever the height, weight, italic and quality and every output
/// precision but OUT_TT_ONLY_PRECIS, under which it never does (#1415).
#[test]
fn a_raster_font_is_itself_only_at_its_charsets() {
    let mut checked = 0;
    for line in measured().iter().filter(|l| raster(l)) {
        let lf = logfont(line);
        assert!(lf.raster_name());
        assert_eq!(lf.raster(), line.face == line.name, "{:?} at {} precision {}", line.name, line.charset, line.precision);
        if line.precision == OUT_TT_ONLY_PRECIS {
            assert_ne!(line.face, line.name, "Windows: OUT_TT_ONLY_PRECIS is never a raster font");
        }
        checked += 1;
    }
    assert_eq!(checked, 9 * (19 * 4 + 5 * 10));
}

/// Elsewhere it is the TrueType font Windows maps a name no font has to:
/// GetTextFace answers it, TEXTMETRIC's charset is the one asked for and
/// TMPF_TRUETYPE is set; where it is itself it keeps its name and is no
/// TrueType font. Under OUT_TT_ONLY_PRECIS it is that font at every
/// charset (#1415).
#[test]
fn elsewhere_it_is_the_mapped_truetype_font() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let truetype = !fonts::db().faces.is_empty();
    let mut checked = 0;
    let mut differ = Vec::new();
    for line in measured().iter().filter(|l| raster(l) && followed(l)) {
        let hdc = dc(&ctx, &mut memory, line);
        let what = format!("{:?} cs {} h {} w {} i {} q {}", line.name, line.charset, line.height, line.weight, line.italic, line.quality);
        assert_eq!(text_face(&ctx, &mut memory, hdc), line.face, "{what}");
        let (tm_charset, pitch, default_char, tm) = metrics(&ctx, &mut memory, hdc);
        if line.face != line.name {
            assert_eq!(is_truetype(&ctx, hdc), truetype, "{what}");
            if truetype {
                assert_eq!(pitch & TRUETYPE, line.pitch & TRUETYPE, "{what}");
                // (At MAC_CHARSET Windows' tmCharSet is ANSI_CHARSET's, a
                // TrueType font's at it whatever its name: not followed.)
                if line.charset != 77 {
                    assert_eq!(tm_charset, line.tm_charset, "{what}");
                }
                if line.face == "Arial" && line.weight == 400 && !line.italic {
                    assert_eq!(default_char, line.default_char, "{what}");
                    if tm != line.tm {
                        differ.push(format!("h {}: {tm:?} for {:?}", line.height, line.tm));
                    }
                }
            }
        } else {
            assert!(!is_truetype(&ctx, hdc), "{what}");
            assert_eq!(pitch & TRUETYPE, 0, "{what}");
        }
        call(&ctx, &mut memory, "DeleteDC", &[hdc]);
        checked += 1;
    }
    assert_eq!(checked, 9 * (17 * 4 + 5 * 10));
    // (Arial's sizes are its stand-in's, not followed here: #1377.)
    let count = differ.len();
    differ.sort();
    differ.dedup();
    std::eprintln!("{count} Arial lines whose sizes differ (#1377):\n{}", differ.join("\n"));
}

/// In the TrueType font a line links as TrueType text does: Greek at
/// GREEK_CHARSET is Greek, not MS Sans Serif's default character
/// (`gdi::mixed::gdi_links`, #1290).
#[test]
fn elsewhere_a_line_links_as_truetype_text() {
    let greek: Vec<u16> = "Ab \u{3b1}\u{3b2}\u{3b3} cd".encode_utf16().collect();
    let lf = |name: &str, charset| LogFont { charset, ..logfont(&measured().into_iter().find(|l| l.name == name).unwrap()) };
    for name in ["MS Sans Serif", "System", "Courier", "MS Serif", "Fixedsys"] {
        assert!(!crate::win32::gdi::mixed::gdi_links(&lf(name, 0), &greek, 0), "{name}");
        assert!(!crate::win32::gdi::mixed::gdi_links(&lf(name, 1), &greek, 0), "{name}");
        for charset in [161, 204, 238, 255] {
            assert!(crate::win32::gdi::mixed::gdi_links(&lf(name, charset), &greek, 0), "{name} at {charset}");
        }
    }
    assert!(crate::win32::gdi::mixed::gdi_links(&lf("Terminal", 0), &greek, 0));
    assert!(!crate::win32::gdi::mixed::gdi_links(&lf("Terminal", 255), &greek, 0));
}

/// OEM_FIXED_FONT is Terminal at OEM_CHARSET (hfont1181.c), so it stays
/// Terminal; the other stock raster fonts are at ANSI_CHARSET.
#[test]
fn the_stock_raster_fonts_are_at_their_charsets() {
    let gdi = crate::win32::gdi::GdiState::default();
    for (stock, charset) in [(10, 255), (11, 0), (12, 0), (13, 0), (14, 0), (16, 0)] {
        let lf = gdi.font(crate::win32::gdi::STOCK_BASE + stock * 4);
        assert_eq!(lf.charset, charset, "{stock}");
        assert!(lf.raster(), "{stock}");
    }
}
