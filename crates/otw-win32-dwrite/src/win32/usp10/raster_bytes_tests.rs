//! A bitmap face's glyphs are bytes (#1442), replayed from
//! `testdata/usp1442-windows.txt` (usp1289.exe 1442, run 51157603371,
//! Windows Server 2025; Server 2022's is the same line for line): the
//! runner's code pages (ANSI 1252, OEM 437), then nine faces at lfHeight
//! 0, -12 and -18, each with sixteen characters' ScriptGetCMap,
//! ScriptShape and GetGlyphIndicesW glyphs, nineteen glyphs' ScriptPlace
//! advance and ABC, ScriptGetGlyphABCWidth, GetCharWidthI and
//! GetCharABCWidthsI, and the ink of ScriptTextOut, of ExtTextOutW with
//! ETO_GLYPH_INDEX and of TextOutW of the glyph's byte read in 1252
//! (`wa`) and in 437 (`wo`) as hashes, then ScriptStringOut's and
//! TextOutW's of "A\u{2022}\u{e9}". OTW's bitmap faces are not Windows'
//! (#1395): what is replayed is the glyph numbers, and which drawings
//! and advances Windows' lines say are the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::raster_props_tests::font_dc;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1442-windows.txt");

struct Char {
    code: u16,
    cmap_hr: u32,
    cmap: u16,
    shape: u16,
    indices: (u16, u16),
}

struct Glyph {
    glyph: u16,
    place: i32,
    cwi: i32,
    st: String,
    eto: String,
    /// TextOutW of the byte read in 1252: the character and its ink.
    wa: Option<(u16, String)>,
}

struct Face {
    name: String,
    height: i32,
    chars: Vec<Char>,
    glyphs: Vec<Glyph>,
    sso: (String, String),
}

impl Face {
    fn glyph(&self, g: u16) -> &Glyph {
        self.glyphs.iter().find(|x| x.glyph == g).unwrap()
    }
}

fn faces() -> Vec<Face> {
    let mut out: Vec<Face> = Vec::new();
    for line in WINDOWS.lines().skip(1) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let at = |key: &str| w.iter().position(|&x| x == key).unwrap();
        match w[0] {
            "fp" => {
                let quoted: Vec<&str> = line.split('"').collect();
                let rest: Vec<&str> = quoted[2].split_whitespace().collect();
                out.push(Face { name: quoted[1].to_string(), height: rest[1].parse().unwrap(), chars: Vec::new(), glyphs: Vec::new(), sso: Default::default() });
            }
            "ch" => out.last_mut().unwrap().chars.push(Char {
                code: w[1].parse().unwrap(),
                cmap_hr: u32::from_str_radix(w[3], 16).unwrap(),
                cmap: w[4].parse().unwrap(),
                shape: w[7].parse().unwrap(),
                indices: (w[9].parse().unwrap(), w[10].parse().unwrap()),
            }),
            "g" => out.last_mut().unwrap().glyphs.push(Glyph {
                glyph: w[1].parse().unwrap(),
                place: w[4].parse().unwrap(),
                cwi: w[at("cwi") + 2].parse().unwrap(),
                st: w[at("st") + 1].to_string(),
                eto: w[at("eto") + 1].to_string(),
                wa: w.iter().position(|&x| x == "wa").map(|k| (w[k + 1].parse().unwrap(), w[k + 2].to_string())),
            }),
            "sso" => out.last_mut().unwrap().sso = (w[1].to_string(), w[3].to_string()),
            _ => panic!("{line}"),
        }
    }
    out
}

/// Windows' wgDefault and cmap default at Terminal's 12 and 18 pixel
/// strikes were 96 in this round, where #1423's (fresh faces in another
/// order) were 288 and 31, which OTW keeps (`raster_default`).
fn uniscribe_default_kept(face: &Face) -> bool {
    !(face.name == "Terminal" && face.height != 0)
}

#[test]
fn the_kept_lines_are_whole() {
    assert_eq!(WINDOWS.lines().next(), Some("cp acp 1252 oemcp 437"));
    let all = faces();
    assert_eq!(all.len(), 9 * 3);
    assert!(all.iter().all(|f| f.chars.len() == 16 && f.glyphs.len() == 19));
}

/// Terminal is OEM_CHARSET and the runner's OEM code page was 437, but
/// every glyph of every face that draws as a character draws as its byte
/// read in 1252, none as in 437 where they differ.
#[test]
fn the_bytes_are_the_ansi_code_pages_in_terminal_too() {
    for face in faces() {
        for g in &face.glyphs {
            if let Some((code, ink)) = &g.wa {
                if *ink == g.st && ink != "none" {
                    assert_eq!(crate::win32::unicode::ansi_to_wide(&[g.glyph as u8]), [*code], "{} {}", face.name, g.glyph);
                }
            }
        }
    }
}

/// ScriptGetCMap's and ScriptShape's glyph of each character, and
/// GetGlyphIndicesW's without and with GGI_MARK_NONEXISTING_GLYPHS:
/// U+2022 is 149 in every face, U+0192 131, U+20AC 128.
#[test]
fn a_characters_glyph_is_its_byte_in_cmap_shape_and_glyph_indices() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    for face in faces() {
        let hdc = font_dc(&ctx, &mut memory, &face.name, face.height);
        for ch in &face.chars {
            let what = format!("{} at {} U+{:04X}", face.name, face.height, ch.code);
            let _ = memory.write_bytes(0x1000, &ch.code.to_le_bytes());
            let defaulted = ch.cmap_hr == 1 && !uniscribe_default_kept(&face);
            let _ = memory.write_u32(0x2200, 0);
            assert_eq!(usp(&ctx, &mut memory, "ScriptGetCMap", &[hdc, 0x2200, 0x1000, 1, 0, 0x2700]), ch.cmap_hr, "{what}: ScriptGetCMap hr");
            if !defaulted {
                assert_eq!(u16s(&mut memory, 0x2700, 1), [ch.cmap], "{what}: ScriptGetCMap glyph");
            }
            usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
            assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, 1, 8, 0, 0, 0x2000, 0x2100]), S_OK);
            let _ = memory.write_u32(0x2200, 0);
            assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, 1, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK, "{what}");
            if !defaulted {
                assert_eq!(u16s(&mut memory, 0x2300, 1), [ch.shape], "{what}: ScriptShape glyph");
            }
            usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
            gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x1000, 1, 0x2700, 0]);
            gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x1000, 1, 0x2702, 1]);
            assert_eq!(u16s(&mut memory, 0x2700, 2), [ch.indices.0, ch.indices.1], "{what}: GetGlyphIndicesW");
        }
    }
}

/// What OTW measures and draws of one glyph alone.
struct Measured {
    place: i32,
    place_abc: Vec<i32>,
    glyph_abc: Vec<i32>,
    cwi: i32,
    abci: Vec<i32>,
    st: Vec<u32>,
    eto: Vec<u32>,
}

fn clear(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) {
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
}

fn measure(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, glyph: u16) -> Measured {
    let _ = memory.write_bytes(0x3600, &glyph.to_le_bytes());
    let _ = memory.write_u32(0x2200, 0);
    assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x3600, 1, 0x2500, 0x2004, 0x3000, 0x3100, 0x3200]), S_OK);
    assert_eq!(usp(ctx, memory, "ScriptGetGlyphABCWidth", &[hdc, 0x2200, u32::from(glyph), 0x3300]), S_OK);
    gdi(ctx, memory, "GetCharWidthI", &[hdc, 0, 1, 0x3600, 0x3400]);
    gdi(ctx, memory, "GetCharABCWidthsI", &[hdc, 0, 1, 0x3600, 0x3500]);
    let _ = memory.write_u32(0x3700, 20);
    clear(ctx, memory, hdc);
    assert_eq!(usp(ctx, memory, "ScriptTextOut", &[hdc, 0x2200, 8, 8, 0, 0, 0x2004, 0, 0, 0x3600, 1, 0x3700, 0, 0x3100]), S_OK, "glyph {glyph}");
    let st = pixels(ctx, memory, hdc);
    usp(ctx, memory, "ScriptFreeCache", &[0x2200]);
    clear(ctx, memory, hdc);
    gdi(ctx, memory, "ExtTextOutW", &[hdc, 8, 8, 0x10, 0, 0x3600, 1, 0]);
    let eto = pixels(ctx, memory, hdc);
    Measured {
        place: i32s(memory, 0x3000, 1)[0],
        place_abc: i32s(memory, 0x3200, 3),
        glyph_abc: i32s(memory, 0x3300, 3),
        cwi: i32s(memory, 0x3400, 1)[0],
        abci: i32s(memory, 0x3500, 3),
        st,
        eto,
    }
}

/// Each glyph alone, any number: ScriptTextOut and ExtTextOutW with
/// ETO_GLYPH_INDEX draw the same; a glyph under 256 that Windows draws
/// as its byte's character is drawn as TextOutW draws that character
/// (149 as U+2022), and one it draws as something else (under the
/// face's first byte, a byte 1252 leaves undefined, 256 and more) is the
/// face's default character, drawn and given GetCharWidthI's width as
/// that glyph is; ScriptPlace advances one of 256 or more by the
/// space's width and the others as GetCharWidthI does; no overhangs.
#[test]
fn a_glyph_draws_and_advances_as_its_byte_or_the_default_character() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    for face in faces() {
        let hdc = font_dc(&ctx, &mut memory, &face.name, face.height);
        gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 1]);
        let _ = memory.write_bytes(0x1000, &[b'A', 0]);
        assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, 1, 8, 0, 0, 0x2000, 0x2100]), S_OK);
        let _ = memory.write_u32(0x2200, 0);
        assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, 1, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
        usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]);
        let default_byte = (raster_default(&gdi::mixed::raster_on_dc(&ctx, hdc).unwrap().font) & 0xFF) as u16;
        let (win_default, win_space) = (face.glyph(default_byte), face.glyph(32));
        let (default, space) = (measure(&ctx, &mut memory, hdc, default_byte), measure(&ctx, &mut memory, hdc, 32));
        for g in &face.glyphs {
            let what = format!("{} at {} glyph {}", face.name, face.height, g.glyph);
            let m = measure(&ctx, &mut memory, hdc, g.glyph);
            assert_eq!(g.eto, g.st, "{what}: kept lines");
            assert_eq!(m.eto, m.st, "{what}: ExtTextOutW(ETO_GLYPH_INDEX) draws as ScriptTextOut");
            assert_eq!(m.place_abc, [0, m.place, 0], "{what}: ScriptPlace's ABC");
            assert_eq!(m.glyph_abc, [0, m.place, 0], "{what}: ScriptGetGlyphABCWidth");
            assert_eq!(m.abci, [0, m.cwi, 0], "{what}: GetCharABCWidthsI");
            match &g.wa {
                // (A blank one that the default character's blank too
                // draws as, Terminal's glyph 0 at 12 pixels, is that.)
                Some((code, ink)) if *ink == g.st && !(ink == "none" && g.st == win_default.st) => {
                    assert_eq!(g.cwi, g.place, "{what}: kept lines");
                    assert_eq!(m.cwi, m.place, "{what}: GetCharWidthI");
                    clear(&ctx, &mut memory, hdc);
                    let _ = memory.write_bytes(0x3800, &code.to_le_bytes());
                    gdi(&ctx, &mut memory, "TextOutW", &[hdc, 8, 8, 0x3800, 1]);
                    assert_eq!(m.st, pixels(&ctx, &mut memory, hdc), "{what}: drawn as U+{code:04X}");
                }
                _ => {
                    assert_eq!(g.st, win_default.st, "{what}: kept lines");
                    assert_eq!(g.cwi, win_default.cwi, "{what}: kept lines");
                    assert_eq!(m.st, default.st, "{what}: drawn as the default character");
                    assert_eq!(m.cwi, default.cwi, "{what}: GetCharWidthI");
                    if g.glyph >= 256 {
                        assert_eq!(g.place, win_space.place, "{what}: kept lines");
                        assert_eq!(m.place, space.place, "{what}: ScriptPlace advances the space's width");
                    } else {
                        assert_eq!(g.place, win_default.place, "{what}: kept lines");
                        assert_eq!(m.place, default.place, "{what}: ScriptPlace");
                    }
                }
            }
        }
        // ScriptStringOut's line is TextOutW's.
        assert_eq!(face.sso.0, face.sso.1, "kept lines");
        let len = put(&mut memory, 0x1000, "A\u{2022}\u{e9}");
        clear(&ctx, &mut memory, hdc);
        let ssa = analysed(&ctx, &mut memory, hdc, len, 0);
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 8, 8, 0, 0, 0, 0, 0]), S_OK);
        let sso = pixels(&ctx, &mut memory, hdc);
        usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]);
        clear(&ctx, &mut memory, hdc);
        gdi(&ctx, &mut memory, "TextOutW", &[hdc, 8, 8, 0x1000, len]);
        assert_eq!(sso, pixels(&ctx, &mut memory, hdc), "{} at {}: ScriptStringOut", face.name, face.height);
    }
}
