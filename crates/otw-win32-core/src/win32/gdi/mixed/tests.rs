//! Wide text in the stock System font with characters it lacks (#708):
//! the IDLIST guest's TextOutW lines ("Żółw ąę.txt") were drawn whole in
//! DejaVu Sans, so a window's lines switched fonts line by line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{kernel::pe::ImportName, win32::nt6::testing::Sparse};

const W: i32 = 160;
const H: i32 = 40;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

/// A white 160 × 40 memory DC with the stock System font, the IDLIST
/// guest's window font.
fn system_dc(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W as u32, H as u32]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let font = gdi(ctx, memory, "GetStockObject", &[13]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    white(ctx, memory, hdc);
    hdc
}

fn white(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) {
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W as u32, H as u32, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
}

fn wide(memory: &mut Sparse, va: u32, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes: Vec<u8> = units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(va, &bytes);
    units.len() as u32
}

fn i32s(memory: &mut Sparse, va: u32, n: usize) -> Vec<i32> {
    memory.read_bytes(va, n * 4).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn shot(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    (0..W * H).map(|i| gdi(ctx, memory, "GetPixel", &[hdc, (i % W) as u32, (i / W) as u32])).collect()
}

/// The pixels of columns `x0..x1`.
fn columns(shot: &[u32], x0: i32, x1: i32) -> Vec<u32> {
    (0..H).flat_map(|y| (x0..x1).map(move |x| (y, x))).map(|(y, x)| shot[(y * W + x) as usize]).collect()
}

fn inked(pixels: &[u32]) -> usize {
    pixels.iter().filter(|&&p| p != 0xFFFFFF).count()
}

/// Whether the fonts GDI reads (`fonts::db`) are OTW's set, with the
/// linked fonts: OTW_FONT_DIRS may name a host's DejaVu and Liberation
/// alone.
fn linked_fonts_present() -> bool {
    let db = crate::win32::fonts::db();
    let ok = ["DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some());
    if !ok {
        eprintln!("skipping: the fonts folder lacks OTW's linked fonts");
    }
    ok
}

/// Whether DejaVu Sans, which the characters a bitmap face lacks come
/// from first, is there.
fn dejavu_present() -> bool {
    let ok = crate::win32::fonts::db().family_index(FIRST).is_some();
    if !ok {
        eprintln!("skipping: no DejaVu Sans");
    }
    ok
}

fn face() -> &'static FontFace {
    gfx::system_face()
}

#[test]
fn the_bitmap_faces_have_the_code_pages_characters_alone() {
    assert_eq!(bitmap_byte('A' as u32), Some(b'A'));
    assert_eq!(bitmap_byte(0xF3), Some(0xF3)); // ó
    assert_eq!(bitmap_byte(0x017D), Some(0x8E)); // Ž, Windows-1252's
    assert_eq!(bitmap_byte(0x017B), None); // Ż
    assert_eq!(bitmap_byte(0x0142), None); // ł
    assert_eq!(bitmap_byte(0x1F600), None); // 😀
    assert_eq!(bitmap_byte(0xFEFF), None);
    assert!(!lacks(&"Caf\u{E9} \u{2026}".encode_utf16().collect::<Vec<_>>()));
    assert!(lacks(&"\u{17B}\u{F3}\u{142}w".encode_utf16().collect::<Vec<_>>()));
}

#[test]
fn a_line_keeps_the_face_for_what_it_has_and_links_the_rest_character_by_character() {
    if !linked_fonts_present() {
        return;
    }
    let ctx = ApiContext::default();
    let face = face();
    let lf = LogFont::named(b"System", 16, 700);
    let units: Vec<u16> = "Żółw ąę 😀 漢字".encode_utf16().collect();
    let mixed = layout(&ctx, face, &lf, 0, &units);
    let family = |p: &Piece| match p {
        Piece::Bitmap(_) | Piece::Default => "bitmap".to_string(),
        Piece::Outline { font, .. } => mixed.fonts[*font].face.family.clone(),
        Piece::Nothing => "nothing".to_string(),
    };
    let families: Vec<String> = mixed.pieces.iter().map(family).collect();
    let expected = [
        "DejaVu Sans", "bitmap", "DejaVu Sans", "bitmap", "bitmap", // "Żółw "
        "DejaVu Sans", "DejaVu Sans", "bitmap", // "ąę "
        "Noto Emoji", "bitmap", // "😀 ": one piece for the pair
        "Droid Sans Fallback", "Droid Sans Fallback", // "漢字"
    ];
    assert_eq!(families, expected);
    assert_eq!(mixed.starts[8..10], [8, 10]);
    // The face's own advances for its characters; the TrueType ones in
    // the face's cell, at about its size.
    assert_eq!(mixed.advances[1], face.advance(0xF3));
    assert_eq!(mixed.advances[3], face.advance(b'w'));
    for k in [0, 2, 5, 6, 8, 10, 11] {
        let Piece::Outline { glyph, .. } = mixed.pieces[k] else { panic!() };
        assert_ne!(glyph, 0, "piece {k} has a glyph");
        assert!(mixed.advances[k] > 3 && mixed.advances[k] <= face.height + 2, "piece {k}: {}", mixed.advances[k]);
    }
    // DejaVu Sans bold, as the System face is bold, a cell of its height.
    let dejavu = &mixed.fonts[0];
    assert_eq!(dejavu.face.family, "DejaVu Sans");
    assert!(dejavu.face.weight >= 700 || dejavu.bold);
    assert_eq!(dejavu.text_metrics().height, face.height);
    // Per code unit: the pair's second unit adds nothing.
    let per_unit = mixed.unit_advances();
    assert_eq!(per_unit.len(), units.len());
    assert_eq!(per_unit[9], 0);
    assert_eq!(per_unit.iter().sum::<i32>(), mixed.width());
}

#[test]
fn text_out_w_draws_the_faces_letters_as_the_face_and_the_rest_between_them() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    // The face's own "w w", for its pixels.
    let _ = memory.write_bytes(0x680, b"w w");
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 2, 2, 0x680, 3]);
    let plain = shot(&ctx, &mut memory, hdc);
    let w = face().advance(b'w');
    let first_w = columns(&plain, 2, 2 + w);
    assert!(inked(&first_w) > 0);
    // "wŻw": the first 'w' as the face draws it, Ż after it, and the
    // second 'w' as the face draws it after Ż's advance. (A zero width
    // space, which makes GDI link the line: without it TextOutW draws Ż
    // as the face's default character, #1290.)
    white(&ctx, &mut memory, hdc);
    let n = wide(&mut memory, 0x600, "wŻw\u{200B}");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]), 1);
    let [width, height] = i32s(&mut memory, 0x700, 2)[..] else { panic!() };
    assert_eq!(height, face().height);
    let z = width - 2 * w;
    assert!(z > 4 && z < 16, "Ż is {z} wide");
    assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 2, 2, 0x600, n]), 1);
    let mixed = shot(&ctx, &mut memory, hdc);
    assert_eq!(columns(&mixed, 2, 2 + w), first_w, "the first w is the face's");
    assert_eq!(columns(&mixed, 2 + w + z, 2 + 2 * w + z), first_w, "the second w is the face's, after Ż");
    let zed = columns(&mixed, 2 + w, 2 + w + z);
    assert!(inked(&zed) > 8, "Ż is drawn");
    assert!(zed.iter().any(|&p| p != 0 && p != 0xFFFFFF), "smoothed");
    // Not past the measured width, nor above the cell.
    assert_eq!(inked(&columns(&mixed, 2 + width, W)), 0);
    // Ż's dot reaches above the face's 'w', its foot on the same baseline.
    let rows = |pixels: &[u32], cols: i32| -> (usize, usize) {
        let inked_rows: Vec<usize> = (0..H as usize).filter(|&y| pixels[y * cols as usize..(y + 1) * cols as usize].iter().any(|&p| p != 0xFFFFFF)).collect();
        (inked_rows[0], *inked_rows.last().unwrap())
    };
    let (w_top, w_bottom) = rows(&first_w, w);
    let (z_top, z_bottom) = rows(&zed, z);
    assert!(z_top < w_top, "Ż rises above w: {z_top} vs {w_top}");
    assert!(z_bottom.abs_diff(w_bottom) <= 1, "one baseline: {z_bottom} vs {w_bottom}");
    // ExtTextOutW draws it the same.
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 2, 2, 0, 0, 0x600, n, 0]);
    assert!(shot(&ctx, &mut memory, hdc) == mixed, "ExtTextOutW draws as TextOutW");
}

#[test]
fn extents_and_placement_are_the_drawn_advances() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let text = "Ab Ż😀漢";
    let units: Vec<u16> = text.encode_utf16().collect();
    let expected = layout(&ctx, face(), &LogFont::named(b"System", 16, 700), 0, &units).unit_advances();
    let n = wide(&mut memory, 0x600, text);
    // GetTextExtentExPointW: the running sums, and what fits.
    let max = expected[..4].iter().sum::<i32>();
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[hdc, 0x600, n, max as u32, 0x780, 0x800, 0x700]), 1);
    let mut sums = Vec::new();
    let mut at = 0;
    for a in &expected {
        at += a;
        sums.push(at);
    }
    assert_eq!(i32s(&mut memory, 0x800, 4), sums[..4]);
    assert_eq!(i32s(&mut memory, 0x780, 1), [4]);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[hdc, 0x600, n, 0, 0, 0x800, 0x700]), 1);
    assert_eq!(i32s(&mut memory, 0x800, units.len()), sums);
    assert_eq!(i32s(&mut memory, 0x700, 2), [at, face().height]);
    // GetCharacterPlacementW: lpDx per code unit and lpCaretPos of the
    // face's own characters; those it lacks are blank and have no width
    // (Windows, #852: `misc::raster_placement`), and the extent it
    // returns is without them.
    let own: Vec<i32> = units.iter().zip(&expected).map(|(&u, &a)| if bitmap_byte(u32::from(u)).is_some() { a } else { 0 }).collect();
    let at: i32 = own.iter().sum();
    assert!(at < sums[units.len() - 1]);
    let results = 0x900;
    let mut gcp = vec![0u8; 36];
    gcp[0..4].copy_from_slice(&36u32.to_le_bytes());
    gcp[12..16].copy_from_slice(&0xA00u32.to_le_bytes());
    gcp[16..20].copy_from_slice(&0xB00u32.to_le_bytes());
    gcp[28..32].copy_from_slice(&(n).to_le_bytes());
    let _ = memory.write_bytes(results, &gcp);
    let value = gdi(&ctx, &mut memory, "GetCharacterPlacementW", &[hdc, 0x600, n, 0, results, 0]);
    assert_eq!(value, ((face().height as u32) << 16) | at as u32);
    assert_eq!(i32s(&mut memory, 0xA00, units.len()), own);
    assert_eq!(i32s(&mut memory, 0xB00, units.len())[..2], [0, expected[0]]);
    assert_eq!(memory.read_u32(results + 32), Some(n));
}

/// GetGlyphIndicesW on a bitmap face (#852): Windows' System font gives
/// "a zhe b" 97 65535 98 with GGI_MARK_NONEXISTING_GLYPHS (run
/// 50334625634), a character's byte or "none".
#[test]
fn glyph_indices_of_a_bitmap_face_are_its_bytes() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let n = wide(&mut memory, 0x600, "a\u{416}b\u{e9}\u{5e9}");
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x600, n, 0x700, 1]), n);
    let got: Vec<u16> = memory.read_bytes(0x700, n as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(got, [97, 0xFFFF, 98, 233, 0xFFFF]);
}

#[test]
fn character_placement_cuts_at_the_maximum_extent() {
    let all = crate::win32::misc::character_placement(&[5, 7, 0, 9], 0, 0);
    assert_eq!((all.dx.clone(), all.carets.clone(), all.fit, all.width), (vec![5, 7, 0, 9], vec![0, 5, 12, 12], 4, 21));
    let cut = crate::win32::misc::character_placement(&[5, 7, 0, 9], 13, 0x0010_0000);
    assert_eq!((cut.fit, cut.width), (3, 12));
}

#[test]
fn character_placement_fills_a_64_bit_process_gcp_results() {
    // MIXTEXT.EXE (64-bit) found its lpDx empty: GCP_RESULTS' pointers are
    // 8 bytes there, lpDx at 24 and lpCaretPos at 32.
    use crate::win32::misc::{character_placement, GCP_RESULTS};
    assert_eq!((GCP_RESULTS.size(false), GCP_RESULTS.size(true)), (36, 64));
    let mut memory = Sparse::new(8);
    let results = 0x900;
    let _ = memory.write_bytes(results + 24, &0xA00u64.to_le_bytes());
    let _ = memory.write_bytes(results + 32, &0xB00u64.to_le_bytes());
    character_placement(&[5, 7], 0, 0).write(&mut memory, u64::from(results));
    assert_eq!(i32s(&mut memory, 0xA00, 2), [5, 7]);
    assert_eq!(i32s(&mut memory, 0xB00, 2), [0, 5]);
    assert_eq!(i32s(&mut memory, results + 56, 2), [2, 2]);
}

#[test]
fn lp_dx_places_the_characters_of_both_kinds() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let _ = memory.write_bytes(0x680, b"b");
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 60, 2, 0x680, 1]);
    let b = face().advance(b'b');
    let alone = columns(&shot(&ctx, &mut memory, hdc), 60, 60 + b);
    white(&ctx, &mut memory, hdc);
    // "Ż😀b" with lpDx 15, 30 and 0 (the pair's two make one step), 5:
    // 'b' at 15 + 15 + 30.
    let n = wide(&mut memory, 0x600, "Ż😀b");
    let dx: Vec<u8> = [15i32, 30, 0, 5].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x700, &dx);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 15, 2, 0, 0, 0x600, n, 0x700]);
    let drawn = shot(&ctx, &mut memory, hdc);
    assert_eq!(columns(&drawn, 60, 60 + b), alone, "b where lpDx puts it");
    assert!(inked(&columns(&drawn, 15, 30)) > 0 && inked(&columns(&drawn, 30, 60)) > 0, "Ż and 😀 in their cells");
    // Nothing past the b.
    assert_eq!(inked(&columns(&drawn, 60 + b, W)), 0);
}

#[test]
fn a_character_no_font_has_is_a_box_not_a_question_mark() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    // A private-use character: in no font.
    let units: Vec<u16> = "\u{E123}".encode_utf16().collect();
    let mixed = layout(&ctx, face(), &LogFont::named(b"System", 16, 700), 0, &units);
    assert_eq!(mixed.pieces, [Piece::Outline { font: 0, glyph: 0 }]);
    assert!(!mixed.fonts[0].data.outline(0).is_empty(), "DejaVu Sans' missing glyph is a box");
    let n = wide(&mut memory, 0x600, "\u{E123}");
    gdi(&ctx, &mut memory, "TextOutW", &[hdc, 2, 2, 0x600, n]);
    let boxed = shot(&ctx, &mut memory, hdc);
    let _ = memory.write_bytes(0x680, b"?");
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 2, 2, 0x680, 1]);
    let question = shot(&ctx, &mut memory, hdc);
    assert!(inked(&boxed) > 0 && boxed != question);
    // A box: as many rows inked at its left edge as at its right.
    let ink = |x: i32| (0..H).filter(|&y| boxed[(y * W + x) as usize] != 0xFFFFFF).count();
    let xs: Vec<i32> = (0..W).filter(|&x| ink(x) > 0).collect();
    let (left, right) = (xs[0], *xs.last().unwrap());
    assert!(ink(left) >= 6 && ink(left).abs_diff(ink(right)) <= 2, "edges {} and {}", ink(left), ink(right));
}

#[test]
fn draw_text_w_measures_and_draws_lines_with_the_rest_linked() {
    if !dejavu_present() {
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let user = |memory: &mut Sparse, name: &str, args: &[u32]| call(&ctx, memory, "USER32.dll", name, args);
    let rect = |memory: &mut Sparse, r: [i32; 4]| {
        let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x900, &bytes);
    };
    // DrawTextW links what the face lacks whatever the line; TextOutW and
    // GetTextExtentPoint32W of "żółw ąę" do not (the default character,
    // #1290), of the line with a zero width space after it they do.
    let n = wide(&mut memory, 0x600, "żółw ąę");
    gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]);
    let unlinked = i32s(&mut memory, 0x700, 1)[0];
    rect(&mut memory, [0, 0, W, H]);
    user(&mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x420]);
    let linked = i32s(&mut memory, 0x900, 4)[2];
    assert_ne!(linked, unlinked);
    let n = wide(&mut memory, 0x600, "żółw ąę\u{200B}");
    gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, n, 0x700]);
    let width = i32s(&mut memory, 0x700, 1)[0];
    assert_eq!(width, linked);
    rect(&mut memory, [0, 0, W, H]);
    assert_eq!(user(&mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x420]), face().height as u32); // DT_CALCRECT | DT_SINGLELINE
    assert_eq!(i32s(&mut memory, 0x900, 4), [0, 0, width, face().height]);
    // Drawn as TextOutW draws it at the rectangle's corner.
    rect(&mut memory, [3, 4, W, H]);
    user(&mut memory, "DrawTextW", &[hdc, 0x600, n, 0x900, 0x20]);
    let drawn = shot(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "TextOutW", &[hdc, 3, 4, 0x600, n]);
    assert!(shot(&ctx, &mut memory, hdc) == drawn, "DrawTextW draws as TextOutW");
    assert!(inked(&drawn) > 0);
}

#[test]
fn wide_text_the_face_has_is_drawn_as_its_ansi_text() {
    // "Café…": past Latin-1 (the ellipsis) but all the face's own.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let n = wide(&mut memory, 0x600, "Caf\u{E9}\u{2026}");
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 2, 2, 0, 0, 0x600, n, 0]);
    let drawn = shot(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory, hdc);
    let bytes = unicode::wide_to_ansi(&"Caf\u{E9}\u{2026}".encode_utf16().collect::<Vec<_>>());
    let _ = memory.write_bytes(0x680, &bytes);
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 2, 2, 0x680, bytes.len() as u32]);
    assert!(shot(&ctx, &mut memory, hdc) == drawn);
}

/// #717: a control's text laid out before it paints
/// (`ttfont::FaceLine`) and drawn through its painter: what the face
/// has stays bytes, text past it is laid out as TextOutW lays it out
/// (as wide as GetTextExtentPoint32W measures it in a DC with the same
/// face) and inks its own glyphs, not the face's '?'.
#[test]
fn a_controls_line_past_the_face_is_drawn_as_textoutw_draws_it() {
    use crate::win32::{gfx::{Region, Surface}, ttfont::FaceLine, user::Painter};
    if !linked_fonts_present() {
        return;
    }
    let ctx = ApiContext::default();
    let face = crate::win32::gfx::pick_face(13, false);
    let plain: Vec<u16> = "Okno".encode_utf16().collect();
    assert!(matches!(FaceLine::new(&ctx, face, &plain), FaceLine::Bytes(ref b) if b == b"Okno"));
    let units: Vec<u16> = "Zażółć 😀 漢字".encode_utf16().collect();
    let line = FaceLine::new(&ctx, face, &units);
    let FaceLine::Mixed(mixed) = &line else { panic!("laid out with linked fonts") };
    let lf = LogFont { height: face.height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: Vec::new() };
    assert_eq!(line.width(face), layout(&ctx, face, &lf, 0, &units).width());
    assert_eq!(mixed.pieces.len(), "Zażółć 😀 漢字".chars().count());
    // Drawn: the CJK characters ink their own glyphs, unlike '?'.
    let draw = |line: &FaceLine| {
        let mut surface = Surface::new(W, H, 24);
        surface.pixels.iter_mut().for_each(|p| *p = 0xFFFFFF);
        let mut p = Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, W, H)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        let advance = p.line_in(face, 0, 0, line, 0x000000);
        (advance, surface.pixels.clone())
    };
    let (advance, pixels) = draw(&line);
    assert_eq!(advance, line.width(face));
    let question = FaceLine::new(&ctx, face, &unicode::ansi_to_wide(&unicode::wide_to_ansi(&units)));
    assert!(matches!(question, FaceLine::Bytes(_)), "the code page's form is the face's");
    let (_, code_page) = draw(&question);
    assert_ne!(pixels, code_page, "drawn whole, not through the code page");
    // The CJK pair's columns have ink.
    let start: i32 = mixed.advances[..mixed.advances.len() - 2].iter().sum();
    let cjk: Vec<u32> = (0..H).flat_map(|y| (start..start + mixed.advances[mixed.advances.len() - 2]).map(move |x| (y, x))).map(|(y, x)| pixels[(y * W + x) as usize]).collect();
    assert!(inked(&cjk) > 10, "漢 is drawn");
}

/// #719: TabbedTextOutW and GetTabbedTextExtentW lay out each piece
/// between tabs as TextOutW and GetTextExtentPoint32W do (the face for
/// what it has, the rest linked), not through the code page; the A
/// forms keep the code page's text. 32- and 64-bit processes alike.
#[test]
fn tabbed_text_w_measures_and_draws_its_pieces_as_text_out_w() {
    if !linked_fonts_present() {
        return;
    }
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr_size);
        let hdc = system_dc(&ctx, &mut memory);
        let user = |memory: &mut Sparse, name: &str, args: &[u32]| call(&ctx, memory, "USER32.dll", name, args);
        // (A zero width space after the Polish letters, which makes
        // TextOutW link them as TabbedTextOutW does any line, #1290.)
        let line = "Za\u{17C}\u{F3}\u{142}\u{107}\u{200B}\t\u{1F600} \u{6F22}\u{5B57}\tx";
        let n = wide(&mut memory, 0x600, line);
        // Each piece measured alone; pieces after a tab at the next
        // multiple of 64 (no tab stops given).
        let widths: Vec<i32> = line
            .split('\t')
            .map(|piece| {
                let k = wide(&mut memory, 0x800, piece);
                gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, 0x800, k, 0x700]);
                i32s(&mut memory, 0x700, 1)[0]
            })
            .collect();
        let (offsets, width) = crate::win32::user::tab_offsets(&widths, &[], 64);
        assert_eq!(offsets, [0, 64, 128], "{widths:?}");
        let height = face().height;
        let extent = user(&mut memory, "GetTabbedTextExtentW", &[hdc, 0x600, n, 0, 0]);
        assert_eq!((extent & 0xFFFF, extent >> 16), (width as u32, height as u32));
        // Through the code page 😀 and 漢字 are '?'s, of another width.
        let bytes = unicode::wide_to_ansi(&line.encode_utf16().collect::<Vec<_>>());
        let _ = memory.write_bytes(0x680, &bytes);
        let ansi = user(&mut memory, "GetTabbedTextExtentA", &[hdc, 0x680, bytes.len() as u32, 0, 0]);
        let ansi_widths: Vec<i32> = bytes.split(|&b| b == b'\t').map(|piece| face().text_width(piece)).collect();
        assert_eq!(ansi & 0xFFFF, crate::win32::user::tab_offsets(&ansi_widths, &[], 64).1 as u32, "the A form keeps the code page's text");
        assert_ne!(ansi_widths[1], widths[1]);
        // Drawn: each piece where TextOutW draws it alone.
        assert_eq!(user(&mut memory, "TabbedTextOutW", &[hdc, 2, 4, 0x600, n, 0, 0, 0]), extent);
        let drawn = shot(&ctx, &mut memory, hdc);
        white(&ctx, &mut memory, hdc);
        for (piece, offset) in line.split('\t').zip(&offsets) {
            let k = wide(&mut memory, 0x800, piece);
            gdi(&ctx, &mut memory, "TextOutW", &[hdc, (2 + offset) as u32, 4, 0x800, k]);
        }
        assert!(shot(&ctx, &mut memory, hdc) == drawn, "{ptr_size}: TabbedTextOutW draws as TextOutW");
        // 漢 is drawn, not '?': its columns differ from the A form's.
        white(&ctx, &mut memory, hdc);
        user(&mut memory, "TabbedTextOutA", &[hdc, 2, 4, 0x680, bytes.len() as u32, 0, 0, 0]);
        assert!(shot(&ctx, &mut memory, hdc) != drawn);
    }
}

/// ExtTextOutW(ETO_PDY) on the System font (#820): lpDx's pairs place
/// the characters (x) and lift the pen after each (y up): a rise of 5
/// after 'b' draws "cd" 5 rows higher, as ExtTextOutW of the pieces
/// there does; pairs without rises draw as lpDx of their x's. (The USP
/// guest checks text past the face, "abЖЖ", the same way.)
#[test]
fn eto_pdy_rises_lift_a_bitmap_faces_text() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = system_dc(&ctx, &mut memory);
    let n = wide(&mut memory, 0x600, "abcd");
    let xs: Vec<i32> = b"abcd".iter().map(|&c| face().advance(c) + 1).collect();
    let put = |memory: &mut Sparse, at: u32, values: &[i32]| {
        let _ = memory.write_bytes(at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    };
    let pairs: Vec<i32> = (0..4).flat_map(|i| [xs[i], if i == 1 { 5 } else { 0 }]).collect();
    put(&mut memory, 0x800, &pairs);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 4, 10, crate::win32::ttfont::ETO_PDY, 0, 0x600, n, 0x800]);
    let drawn = shot(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory, hdc);
    put(&mut memory, 0x900, &xs);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 4, 10, 0, 0, 0x600, 2, 0x900]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, (4 + xs[0] + xs[1]) as u32, 5, 0, 0, 0x604, 2, 0x908]);
    let pieces = shot(&ctx, &mut memory, hdc);
    assert!(inked(&drawn) > 0);
    assert!(drawn == pieces, "ETO_PDY's rise lifts the rest");
    // Pairs of (x, 0) draw as lpDx of the x's.
    white(&ctx, &mut memory, hdc);
    let flat: Vec<i32> = xs.iter().flat_map(|&x| [x, 0]).collect();
    put(&mut memory, 0x800, &flat);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 4, 10, crate::win32::ttfont::ETO_PDY, 0, 0x600, n, 0x800]);
    let level = shot(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory, hdc);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[hdc, 4, 10, 0, 0, 0x600, n, 0x900]);
    assert!(level == shot(&ctx, &mut memory, hdc), "pairs without rises draw as lpDx");
}

/// ETO_PDY's lpDx split into the x's and the rises.
#[test]
fn pdy_pairs_split_into_widths_and_rises() {
    assert_eq!(gdi::split_pdy(Some(vec![5, 1, 6, 0]), true), (Some(vec![5, 6]), vec![1, 0]));
    assert_eq!(gdi::split_pdy(Some(vec![5, 6]), false), (Some(vec![5, 6]), vec![]));
    assert_eq!(gdi::split_pdy(None, true), (None, vec![]));
}

/// The brackets of the bitmap faces that a right-to-left run mirrors.
#[test]
fn a_mirrored_bracket_is_the_faces_other_bracket() {
    assert_eq!((mirror_of(0x28), mirror_of(0x29), mirror_of(0x5B), mirror_of(0x7D), mirror_of(0xBB)), (Some(0x29), Some(0x28), Some(0x5D), Some(0x7B), Some(0xAB)));
    assert_eq!((mirror_of(0x61), mirror_of(0x2E)), (None, None));
}

/// A bitmap face's glyphs are its bytes in 1252, Terminal's too, both
/// ways (usp1289.exe 1442, #1442; replayed whole by usp10's
/// `raster_bytes_tests`).
#[test]
fn a_bitmap_faces_glyphs_are_its_bytes_both_ways() {
    let sans = LogFont::named(b"MS Sans Serif", 0, 400);
    let system = LogFont::named(b"System", 0, 400);
    let terminal = LogFont::named(b"Terminal", 0, 400);
    let terminal12 = LogFont::named(b"Terminal", -12, 400);
    assert_eq!([sans.clone(), system.clone(), terminal.clone(), terminal12.clone()].map(|f| bitmap_glyph(&f, 0x2022)), [Some(149); 4]);
    assert_eq!(bitmap_glyph(&sans, 0x192), Some(131));
    // U+0007 is under the ANSI faces' first byte, Terminal's own.
    assert_eq!(bitmap_glyph(&sans, 7), None);
    assert_eq!(bitmap_glyph(&terminal, 7), Some(7));
    assert_eq!(bitmap_glyph(&sans, 0x4E00), None);
    assert_eq!([&sans, &system, &terminal, &terminal12].map(bitmap_default), [129, 128, 96, 288]);
    // Back: the byte's character, the default character where the face
    // has no glyph for the byte, none from 256 on.
    assert_eq!(bitmap_glyph_char(&sans, 149), Some(0x2022));
    assert_eq!(bitmap_glyph_char(&terminal, 149), Some(0x2022));
    assert_eq!(bitmap_glyph_char(&system, 7), Some(0x20AC));
    assert_eq!(bitmap_glyph_char(&system, 0x8D), Some(0x20AC));
    assert_eq!(bitmap_glyph_char(&terminal, 0x8D), Some(0x8D));
    assert_eq!(bitmap_glyph_char(&terminal12, 0), Some(0x20));
    assert_eq!(bitmap_glyph_char(&terminal12, 255), Some(0x20));
    assert_eq!(bitmap_glyph_char(&system, 256), None);
    assert_eq!([0x100, 288, 8226, 0xFFFF].map(|g| bitmap_drawn_char(&system, g)), [0x20AC; 4]);
    assert_eq!(bitmap_drawn_char(&terminal, 0xFFFF), 0x60);
    assert_eq!(bitmap_drawn_char(&terminal12, 0xFFFF), 0x20);
}
