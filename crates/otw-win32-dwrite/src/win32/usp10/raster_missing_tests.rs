//! The glyph a bitmap face gives a character it lacks (#1423), replayed
//! from `testdata/usp1423-windows.txt` (usp1289.exe 1423, run
//! 51143884624, Windows Server 2025; Server 2022's and the x86 build's
//! are the same line for line): nine faces (Helv and Tms Rmn are
//! aliases of MS Sans Serif and MS Serif) at lfHeight 0, -8, -12 and -18,
//! U+0041, U+2022 and U+4E00. Lines: `fp "NAME" h HEIGHT face "GOT" tm
//! first F L DEFAULT BREAK charset CS height H`, `props hr HR def D`,
//! then per character `ch CODE cmap hr HR G shape hr HR n N g G..
//! fNoGlyphIndex F`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::raster_props_tests::font_dc;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1423-windows.txt");

struct Char {
    code: u16,
    cmap_hr: u32,
    cmap: u16,
    shape_hr: u32,
    shape: Vec<u16>,
}

struct Face {
    name: String,
    height: i32,
    props_default: u16,
    chars: Vec<Char>,
}

fn faces() -> Vec<Face> {
    WINDOWS
        .lines()
        .collect::<Vec<_>>()
        .chunks(5)
        .map(|c| {
            let a: Vec<&str> = c[0].split('"').collect();
            let props: Vec<&str> = c[1].split_whitespace().collect();
            Face {
                name: a[1].to_string(),
                height: a[2].split_whitespace().nth(1).unwrap().parse().unwrap(),
                props_default: props[4].parse().unwrap(),
                chars: c[2..]
                    .iter()
                    .map(|l| {
                        let w: Vec<&str> = l.split_whitespace().collect();
                        let n: usize = w[10].parse().unwrap();
                        Char {
                            code: w[1].parse().unwrap(),
                            cmap_hr: u32::from_str_radix(w[4], 16).unwrap(),
                            cmap: w[5].parse().unwrap(),
                            shape_hr: u32::from_str_radix(w[8], 16).unwrap(),
                            shape: w[12..12 + n].iter().map(|g| g.parse().unwrap()).collect(),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

#[test]
fn the_kept_lines_are_whole() {
    let all = faces();
    assert_eq!(all.len(), 9 * 4);
    assert!(all.iter().all(|f| f.chars.len() == 3));
}

/// A character the face has is a glyph in the call; one it lacks is the
/// face's default glyph, ScriptShape's as ScriptGetCMap's and
/// ScriptGetFontProperties' wgDefault, whatever the face. (A character
/// the face has: Windows' glyph is its byte, U+2022's 149, where OTW's is
/// the character's code, which its drawing takes as the character.)
#[test]
fn a_missing_character_is_the_faces_default_glyph_in_shape_and_cmap() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    for face in faces() {
        let hdc = font_dc(&ctx, &mut memory, &face.name, face.height);
        for ch in &face.chars {
            let what = format!("{} at {} U+{:04X}", face.name, face.height, ch.code);
            let _ = memory.write_bytes(0x1000, &ch.code.to_le_bytes());
            let missing = ch.cmap_hr == 1;
            if missing {
                assert_eq!(ch.cmap, face.props_default, "{what}: kept lines");
                assert_eq!(ch.shape, [ch.cmap], "{what}: kept lines");
            }
            // ScriptGetCMap, on a cache of its own.
            let _ = memory.write_u32(0x2200, 0);
            let hr = usp(&ctx, &mut memory, "ScriptGetCMap", &[hdc, 0x2200, 0x1000, 1, 0, 0x2700]);
            assert_eq!(hr, ch.cmap_hr, "{what}: ScriptGetCMap hr");
            if missing || ch.code < 0x80 {
                assert_eq!(u16s(&mut memory, 0x2700, 1), [ch.cmap], "{what}: ScriptGetCMap glyph");
            }
            usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
            // ScriptShape of the item ScriptItemize makes of it.
            assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, 1, 8, 0, 0, 0x2000, 0x2100]), S_OK);
            let _ = memory.write_u32(0x2200, 0);
            let hr = usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, 1, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]);
            assert_eq!(hr, ch.shape_hr, "{what}: ScriptShape hr");
            assert_eq!(memory.read_u32(0x2600).unwrap() as usize, ch.shape.len(), "{what}: glyph count");
            if missing || ch.code < 0x80 {
                assert_eq!(u16s(&mut memory, 0x2300, ch.shape.len()), ch.shape, "{what}: ScriptShape glyph");
            }
            usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
        }
    }
}
