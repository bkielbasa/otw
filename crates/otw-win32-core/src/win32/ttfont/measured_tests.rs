//! Segoe UI, Tahoma and Arial measure as on Windows over their stand-ins
//! (#1377): `testdata/width1377-windows.txt` is what
//! scripts/windows-oracle/width1377.c printed on Windows Server 2025 (run
//! 51095670253; `dt`, DrawTextW's lines: 51096347012), trimmed: per face
//! asked for, TEXTMETRIC at lfHeight -6..-36, -40 and -48 and at cell
//! heights 6..60, GetCharWidth32W of the measured blocks at -11, -12, -16
//! and -20, and GetTextExtentPoint32W of seven strings at each height
//! against the sum of their widths. `testdata/width1432-windows.txt`: the
//! same for Courier New and Times New Roman (#1432, `width1377.exe 1432`,
//! run 51157945555) at lfHeight -6..-64.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::ttfont::{Font, State};
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const WINDOWS: &str = include_str!("testdata/width1377-windows.txt");
const WINDOWS1432: &str = include_str!("testdata/width1432-windows.txt");
/// Microsoft Sans Serif in its four styles and MS Shell Dlg (#1261, run
/// 52391317710), at lfHeight -6..-64, -72, -80, -96 and -128.
const WINDOWS1261: &str = include_str!("testdata/width1261-windows.txt");

/// The probe's strings (`x` lines, by number).
const TEXTS: [&str; 7] = [
    "Item 0",
    "Item 10",
    "Hello, World",
    "The quick brown fox jumps over the lazy dog",
    "AVATAR To Tw Yo",
    "\u{395}\u{3bb}\u{3bb}\u{3b7}\u{3bd}\u{3b9}\u{3ba}\u{3ac} \u{41a}\u{438}\u{440}\u{438}\u{43b}\u{43b}\u{438}\u{446}\u{430}",
    "\u{201c}Quoted\u{201d} \u{2013} \u{2026} \u{20ac}5",
];

/// One face asked for: per em height, TEXTMETRIC's eight values, the
/// widths by character (where kept) and the extents (cx, sum).
struct Asked {
    face: String,
    weight: i32,
    italic: bool,
    heights: Vec<(i32, Vec<i32>, Vec<(u32, i32)>, Vec<(i32, i32)>)>,
    /// DrawTextW's DT_CALCRECT width and GetTextExtentPoint32W's, per
    /// height and string.
    drawn: Vec<(i32, Vec<(i32, i32)>)>,
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

/// The faces of the three files.
fn asked() -> Vec<Asked> {
    [WINDOWS, WINDOWS1432, WINDOWS1261].into_iter().flat_map(asked_in).collect()
}

fn asked_in(windows: &str) -> Vec<Asked> {
    let mut faces: Vec<Asked> = Vec::new();
    let mut dt = 0;
    for line in windows.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once('"').unwrap();
            let (asked, _) = rest.split_once(':').unwrap();
            let values = numbers(&asked.replace("weight", "").replace("italic", ""));
            faces.push(Asked { face: face.into(), weight: values[0], italic: values[1] != 0, heights: Vec::new(), drawn: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("h ") {
            let (height, tm) = rest.split_once(" q 0 tm ").unwrap();
            faces.last_mut().unwrap().heights.push((height.parse().unwrap(), numbers(tm), Vec::new(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("w ") {
            let (start, widths) = rest.split_once(':').unwrap();
            let start = u32::from_str_radix(start, 16).unwrap();
            let kept = &mut faces.last_mut().unwrap().heights.last_mut().unwrap().2;
            for (i, w) in widths.split_whitespace().enumerate() {
                if w != "-" {
                    kept.push((start + i as u32, w.parse().unwrap()));
                }
            }
        } else if let Some(rest) = line.strip_prefix("x ") {
            let v = numbers(rest);
            faces.last_mut().unwrap().heights.last_mut().unwrap().3.push((v[1], v[3]));
        } else if line.starts_with("dt font ") {
            dt += 1;
        } else if let Some(rest) = line.strip_prefix("d ") {
            let (height, pairs) = rest.split_once(':').unwrap();
            let pairs = pairs.split_whitespace().map(|p| p.split_once('/').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())).unwrap()).collect();
            faces[dt - 1].drawn.push((height.parse().unwrap(), pairs));
        }
    }
    faces
}

fn logfont(face: &str, height: i32, weight: i32, italic: bool) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

/// The font a face asked for realizes, where OTW's stand-in for it does
/// (not a host's other font).
fn realized(face: &Asked, height: i32) -> Option<Font> {
    let font = Font::realize(&State::default(), &logfont(&face.face, height, face.weight, face.italic))?;
    let want = match face.face.as_str() {
        "Tahoma" => "Tahoma",
        "Arial" | "Microsoft Sans Serif" | "MS Shell Dlg" => "Liberation Sans",
        "Courier New" => "Liberation Mono",
        "Times New Roman" => "Liberation Serif",
        _ => "Selawik",
    };
    (font.face.family == want).then_some(font)
}

#[test]
fn the_measurements_are_all_there() {
    let faces = asked_in(WINDOWS);
    assert_eq!(faces.len(), 12);
    for face in &faces {
        assert_eq!(face.heights.len(), 33, "{}", face.face);
        assert_eq!(face.drawn.len(), 33, "{}", face.face);
        for (height, tm, widths, extents) in &face.heights {
            assert_eq!(tm.len(), 8);
            assert_eq!(extents.len(), TEXTS.len());
            // GetTextExtentPoint32W is the widths' sum.
            assert!(extents.iter().all(|(cx, sum)| cx == sum), "{} {height}", face.face);
            assert_eq!(widths.is_empty(), ![-11, -12, -16, -20].contains(height));
        }
    }
    let regular = &faces[0];
    let at = |h: i32| regular.heights.iter().find(|x| x.0 == h).unwrap();
    assert_eq!(at(-12).3[0], (33, 33), "\"Item 0\" in Segoe UI 9");
    let arial = faces.iter().find(|f| f.face == "Arial" && f.weight == 400 && !f.italic).unwrap();
    let tm = &arial.heights.iter().find(|x| x.0 == -20).unwrap().1;
    assert_eq!((tm[0], tm[5]), (23, 9), "Arial -20: a cell of 23, an average width of 9");
}

/// #1432: Courier New's and Times New Roman's four faces at every em from
/// 6 to 64; Courier New's widths are its design advances scaled and
/// rounded at every size, and the issue's cells are there.
#[test]
fn the_courier_new_and_times_new_roman_measurements_are_all_there() {
    let faces = asked_in(WINDOWS1432);
    assert_eq!(faces.len(), 8);
    for face in &faces {
        assert_eq!(face.heights.len(), 59, "{}", face.face);
        assert_eq!(face.drawn.len(), 59, "{}", face.face);
        for (height, tm, widths, extents) in &face.heights {
            assert_eq!(tm.len(), 8);
            assert!(extents.iter().all(|(cx, sum)| cx == sum), "{} {height}", face.face);
            assert_eq!(widths.is_empty(), ![-11, -12, -16, -20].contains(height));
        }
    }
    let courier: Vec<_> = super::GROUPS[1].iter().flat_map(|f| f.sizes).collect();
    assert_eq!(courier.len(), 4 * 59);
    assert!(courier.iter().all(|s| s.widths.is_empty()), "Courier New's widths are its design advances scaled");
    let height = |face: &str, h: i32| faces.iter().find(|f| f.face == face && f.weight == 400 && !f.italic).unwrap().heights.iter().find(|x| x.0 == h).unwrap().1[0];
    assert_eq!([height("Courier New", -11), height("Courier New", -13), height("Times New Roman", -11), height("Times New Roman", -13)], [14, 16, 14, 15]);
}

/// Every width Windows gives each face at the kept heights is OTW's for
/// the characters the stand-in has, and TEXTMETRIC's height, ascent,
/// descent, leadings and widths at every em height.
#[test]
fn widths_and_cells_are_windows_over_the_stand_ins() {
    let (mut widths, mut cells) = (0, 0);
    let mut wrong = Vec::new();
    for face in asked() {
        for (height, tm, kept, _) in &face.heights {
            let Some(font) = realized(&face, *height) else { continue };
            let what = format!("{} {} {} at {height}", face.face, face.weight, face.italic);
            let ours = font.text_metrics();
            let theirs = [ours.height, ours.ascent, ours.descent, ours.internal_leading, ours.external_leading, ours.average_width, ours.max_width];
            if theirs[..] != tm[..7] {
                wrong.push(format!("{what}: TEXTMETRIC {theirs:?} for {:?}", &tm[..7]));
            }
            cells += 1;
            let mut seen = std::collections::HashSet::new();
            for &(c, w) in kept {
                let glyph = font.glyph(c);
                // (A glyph two characters share has the first's width.)
                if glyph == 0 || !seen.insert(glyph) {
                    continue;
                }
                widths += 1;
                if font.advance(glyph) != w {
                    wrong.push(format!("{what}: U+{c:04X} {} for {w}", font.advance(glyph)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Every face at every em height: 12 faces, 33 heights; 8, 59; 6, 63.)
    assert_eq!((widths, cells), (110268, 1246));
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn i32s(memory: &mut Sparse, va: u32, n: usize) -> Vec<i32> {
    memory.read_bytes(va, n * 4).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// A memory DC with the face's font at `height`.
fn dc(ctx: &ApiContext, memory: &mut Sparse, face: &Asked, height: i32) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let mut lf = vec![0u8; 60];
    lf[..4].copy_from_slice(&height.to_le_bytes());
    lf[16..20].copy_from_slice(&face.weight.to_le_bytes());
    lf[20] = face.italic as u8;
    lf[23] = 1;
    lf[28..28 + face.face.len()].copy_from_slice(face.face.as_bytes());
    let _ = memory.write_bytes(0x200, &lf);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

/// GetTextExtentPoint32W, GetCharWidth32W's and GetCharABCWidthsW's sums
/// of the strings whose characters the stand-in has are Windows' extents
/// at every height: one source for every width.
#[test]
fn extents_widths_and_abc_sums_agree_with_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (mut compared, mut drawn, mut kerned) = (0, 0, 0);
    let mut wrong = Vec::new();
    for face in asked() {
        for (height, _, _, extents) in &face.heights {
            let Some(font) = realized(&face, *height) else { continue };
            let hdc = dc(&ctx, &mut memory, &face, *height);
            for (text, &(cx, _)) in TEXTS.iter().zip(extents) {
                if text.chars().any(|c| font.glyph(c as u32) == 0) {
                    continue;
                }
                let units: Vec<u16> = text.encode_utf16().collect();
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes(0x600, &bytes);
                gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, units.len() as u32, 0x700]);
                let extent = i32s(&mut memory, 0x700, 1)[0];
                let (mut widths, mut abc) = (0, 0);
                for &u in &units {
                    gdi(&ctx, &mut memory, "GetCharWidth32W", &[hdc, u32::from(u), u32::from(u), 0x780]);
                    widths += i32s(&mut memory, 0x780, 1)[0];
                    gdi(&ctx, &mut memory, "GetCharABCWidthsW", &[hdc, u32::from(u), u32::from(u), 0x790]);
                    let v = i32s(&mut memory, 0x790, 3);
                    abc += v[0] + v[1] + v[2];
                }
                compared += 1;
                if (extent, widths, abc) != (cx, cx, cx) {
                    wrong.push(format!("{} {} {} at {height}, {text:?}: extent {extent}, widths {widths}, ABC {abc} for {cx}", face.face, face.weight, face.italic));
                }
            }
            // DrawTextW's DT_CALCRECT (DT_SINGLELINE | DT_NOPREFIX).
            let (_, theirs) = face.drawn.iter().find(|d| d.0 == *height).unwrap();
            for (text, &(width, measured)) in TEXTS.iter().zip(theirs) {
                if text.chars().any(|c| font.glyph(c as u32) == 0) {
                    continue;
                }
                let units: Vec<u16> = text.encode_utf16().collect();
                let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes(0x600, &bytes);
                let _ = memory.write_bytes(0x900, &[0u8; 16]);
                user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x600, units.len() as u32, 0x900, 0x400 | 0x20 | 0x800]);
                let r = i32s(&mut memory, 0x900, 4);
                // The extent with Windows' kerning of each adjacent pair
                // (#1420) is DrawTextW's width, kerned or not.
                let kerning = font.measured_kerning().expect("measured");
                let glyphs: Vec<u16> = text.chars().map(|c| font.glyph(c as u32)).collect();
                let pairs: i32 = glyphs.windows(2).map(|g| kerning.kerning(g[0], g[1])).sum();
                if measured + pairs != width {
                    wrong.push(format!("{} {} {} at {height}, {text:?}: kerned {} for {width}", face.face, face.weight, face.italic, measured + pairs));
                }
                // (Kerned, DrawTextW's line is Uniscribe's, which this crate
                // has not: replayed in otw-win32-dwrite, usp10/measured_kern_tests.rs.)
                if width != measured {
                    kerned += 1;
                    continue;
                }
                drawn += 1;
                if r[2] - r[0] != width {
                    wrong.push(format!("{} {} {} at {height}, {text:?}: DrawTextW {} for {width}", face.face, face.weight, face.italic, r[2] - r[0]));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!((compared, drawn, kerned), (8458, 7332, 1126));
}
