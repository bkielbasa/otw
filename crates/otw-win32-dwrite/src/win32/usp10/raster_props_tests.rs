//! A bitmap face's SCRIPT_FONTPROPERTIES (#1397), replayed from
//! `testdata/usp1397-windows.txt` (usp1289.exe 1397, run 51117631924,
//! Windows Server 2025; Server 2022's is the same line for line): each of
//! seven faces at lfHeight 0, -8, -10, -11, -13, -16, -19, -24 and -32.
//! Lines: `fp "NAME" h HEIGHT face "GOT" tm first F L DEFAULT BREAK
//! charset CS height H`, then `props hr HR cb CB blank B def D inv I
//! kash K kw W` and `cmap def hr HR G brk hr HR G`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1397-windows.txt");

struct Line {
    name: String,
    height: i32,
    default_char: u32,
    first: u32,
    props: Vec<i64>,
    cmap_default: u32,
}

fn num(word: &str) -> i64 {
    i64::from_str_radix(word, if word.len() == 8 && word.chars().all(|c| c.is_ascii_hexdigit()) && word.starts_with('0') { 16 } else { 10 }).unwrap()
}

fn lines() -> Vec<Line> {
    let all: Vec<&str> = WINDOWS.lines().collect();
    all.chunks(3)
        .map(|c| {
            let a: Vec<&str> = c[0].split('"').collect();
            let height: i32 = a[2].split_whitespace().nth(1).unwrap().parse().unwrap();
            // after the face: tm first F L DEFAULT BREAK charset ...
            let tm = a[4].split_whitespace().skip(2).collect::<Vec<_>>();
            let props: Vec<&str> = c[1].split_whitespace().collect();
            let cmap: Vec<&str> = c[2].split_whitespace().collect();
            Line {
                name: a[1].to_string(),
                height,
                first: tm[0].parse().unwrap(),
                default_char: tm[2].parse().unwrap(),
                // hr cb blank def inv kash kw
                props: [2, 4, 6, 8, 10, 12, 14].iter().map(|&i| num(props[i])).collect(),
                cmap_default: cmap[4].parse().unwrap(),
            }
        })
        .collect()
}

pub(super) fn font_dc(ctx: &ApiContext, memory: &mut Sparse, face: &str, height: i32) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

#[test]
fn every_bitmap_face_at_every_height_has_windows_font_properties() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let all = lines();
    assert_eq!(all.len(), 7 * 9);
    for line in &all {
        let what = format!("{} at {}", line.name, line.height);
        let hdc = font_dc(&ctx, &mut memory, &line.name, line.height);
        let _ = memory.write_u32(0x2C00, 16);
        let hr = usp(&ctx, &mut memory, "ScriptGetFontProperties", &[hdc, 0x2200, 0x2C00]);
        let words = u16s(&mut memory, 0x2C04, 4);
        let kashida_width = memory.read_u32(0x2C0C).unwrap();
        let (hr_w, cb, blank, default, invalid, kashida, width) = (line.props[0], line.props[1], line.props[2], line.props[3], line.props[4], line.props[5], line.props[6]);
        assert_eq!(i64::from(hr), hr_w, "{what}");
        assert_eq!(i64::from(memory.read_u32(0x2C00).unwrap()), cb, "{what}");
        assert_eq!(
            [i64::from(words[0]), i64::from(words[1]), i64::from(words[2]), i64::from(words[3])],
            [blank, default, invalid, kashida],
            "{what}"
        );
        assert_eq!(i64::from(kashida_width), width, "{what}");
        usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
    }
}

/// The rule: wgDefault is the glyph the face's default character has,
/// which is its tmDefaultChar's byte when that is below 256 (MS Sans
/// Serif's 129, Terminal's 96 and 31), the byte of the euro sign
/// Windows' TEXTMETRICW gives the others (128), and for Terminal's 12
/// and 24 pixel strikes, whose tmFirstChar is 1, the space and 256.
#[test]
fn the_default_glyph_follows_the_faces_default_character() {
    for line in lines() {
        let want = line.props[3] as u32;
        let what = format!("{} at {}", line.name, line.height);
        let char_glyph = match line.default_char {
            0x20AC => 128,
            c => c,
        };
        if line.first == 1 {
            assert_eq!((want, line.cmap_default), (char_glyph + 256, char_glyph), "{what}");
        } else {
            assert_eq!(want, char_glyph, "{what}");
            assert_eq!(line.cmap_default, char_glyph, "{what}");
        }
    }
}
