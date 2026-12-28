//! DrawTextW kerns Segoe UI and Arial as Windows does over their stand-ins
//! (#1420): every DT_CALCRECT width of
//! `ttfont/testdata/width1377-windows.txt`'s `dt` lines (Windows Server
//! 2025, run 51096347012: seven strings per face asked for at lfHeight
//! -6..-36, -40 and -48) is OTW's where the stand-in has the string's
//! characters, the kerned lines (Segoe UI regular, bold and semibold,
//! Arial's four faces) and the lines Windows does not kern (Tahoma,
//! Segoe UI Italic, whose stand-ins kern by their own tables) alike.
//! `width1432-windows.txt`: the same for Courier New (not kerned) and
//! Times New Roman (kerned) at -6..-64 (#1432, run 51157945555).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::{gdi, put, user};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ttfont, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/ttfont/testdata/width1377-windows.txt");
const WINDOWS1432: &str = include_str!("../../../../otw-win32-core/src/win32/ttfont/testdata/width1432-windows.txt");
/// Microsoft Sans Serif's four styles and MS Shell Dlg, not kerned (#1261,
/// run 52391317710).
const WINDOWS1261: &str = include_str!("../../../../otw-win32-core/src/win32/ttfont/testdata/width1261-windows.txt");

/// The probe's strings, by number.
const TEXTS: [&str; 7] = [
    "Item 0",
    "Item 10",
    "Hello, World",
    "The quick brown fox jumps over the lazy dog",
    "AVATAR To Tw Yo",
    "\u{395}\u{3bb}\u{3bb}\u{3b7}\u{3bd}\u{3b9}\u{3ba}\u{3ac} \u{41a}\u{438}\u{440}\u{438}\u{43b}\u{43b}\u{438}\u{446}\u{430}",
    "\u{201c}Quoted\u{201d} \u{2013} \u{2026} \u{20ac}5",
];

/// Each `dt` face asked for: (face, weight, italic, per height the
/// DrawTextW and GetTextExtentPoint32W widths of each string).
type Drawn = (String, i32, bool, Vec<(i32, Vec<(i32, i32)>)>);

fn drawn() -> Vec<Drawn> {
    let mut faces: Vec<Drawn> = Vec::new();
    for line in WINDOWS.lines().chain(WINDOWS1432.lines()).chain(WINDOWS1261.lines()) {
        if let Some(rest) = line.strip_prefix("dt font \"") {
            let (face, rest) = rest.split_once('"').unwrap();
            let v: Vec<i32> = rest.replace("weight", "").replace("italic", "").split_whitespace().map(|n| n.parse().unwrap()).collect();
            faces.push((face.into(), v[0], v[1] != 0, Vec::new()));
        } else if let Some(rest) = line.strip_prefix("d ") {
            let (height, widths) = rest.split_once(':').unwrap();
            let widths = widths.split_whitespace().map(|p| p.split_once('/').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())).unwrap()).collect();
            faces.last_mut().unwrap().3.push((height.parse().unwrap(), widths));
        }
    }
    faces
}

/// A memory DC with the face asked for at `height`, where OTW realizes
/// its stand-in.
fn dc(ctx: &ApiContext, memory: &mut Sparse, face: &str, weight: i32, italic: bool, height: i32) -> Option<u32> {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let mut lf = vec![0u8; 60];
    lf[..4].copy_from_slice(&height.to_le_bytes());
    lf[16..20].copy_from_slice(&weight.to_le_bytes());
    lf[20] = italic as u8;
    lf[23] = 1;
    lf[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &lf);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    let stand_in = match face {
        "Tahoma" => "Tahoma",
        "Arial" | "Microsoft Sans Serif" | "MS Shell Dlg" => "Liberation Sans",
        "Courier New" => "Liberation Mono",
        "Times New Roman" => "Liberation Serif",
        _ => "Selawik",
    };
    let (realized, _) = ttfont::dc_font(ctx, hdc)?;
    (realized.face.family == stand_in && realized.measured.is_some()).then_some(hdc)
}

fn calc_width(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    let _ = memory.write_bytes(0x980, &[0u8; 16]);
    user(ctx, memory, "DrawTextW", &[hdc, 0x1000, len, 0x980, 0x400 | 0x20 | 0x800]);
    let r: Vec<i32> = (0..4).map(|i| memory.read_u32(0x980 + i * 4).unwrap() as i32).collect();
    r[2] - r[0]
}

#[test]
fn drawtextw_kerns_as_windows_over_the_stand_ins() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (mut compared, mut kerned) = (0, 0);
    let mut wrong = Vec::new();
    for (face, weight, italic, heights) in drawn() {
        for (height, widths) in &heights {
            let Some(hdc) = dc(&ctx, &mut memory, &face, weight, italic, *height) else { continue };
            let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
            for (text, &(width, extent)) in TEXTS.iter().zip(widths) {
                if text.chars().any(|c| font.glyph(c as u32) == 0) {
                    continue;
                }
                let len = put(&mut memory, 0x1000, text);
                let ours = calc_width(&ctx, &mut memory, hdc, len);
                compared += 1;
                kerned += usize::from(width != extent);
                if ours != width {
                    wrong.push(format!("{face} {weight} {italic} at {height}, {text:?}: {ours} for {width} (extent {extent})"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!((compared, kerned), (8458, 1126));
}

/// Segoe UI at 12 pixels: "AVATAR To Tw Yo" is 91 drawn where its extent
/// is 98 (Windows), the pairs Windows' and not Selawik's; in its italic
/// face, which Windows does not kern, the extent (94) where Selawik's own
/// pairs would kern it. GetTextExtentPoint32W does not kern.
#[test]
fn segoe_ui_kerns_by_windows_pairs_and_its_italic_not_at_all() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let text = "AVATAR To Tw Yo";
    for (italic, drawn, extent) in [(false, 91, 98), (true, 94, 94)] {
        let Some(hdc) = dc(&ctx, &mut memory, "Segoe UI", 400, italic, -12) else { return };
        let len = put(&mut memory, 0x1000, text);
        assert_eq!(calc_width(&ctx, &mut memory, hdc, len), drawn, "italic {italic}: DT_CALCRECT");
        gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x1000, len, 0x900]);
        assert_eq!(memory.read_u32(0x900).unwrap() as i32, extent, "italic {italic}: the extent");
    }
}
