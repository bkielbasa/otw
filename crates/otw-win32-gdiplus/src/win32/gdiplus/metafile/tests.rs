//! Tests of metafiles: records played, recorded and read back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn an_image_object_larger_than_a_bitmap_is_not_read() {
    // #352: an EMF+ image of raw pixels, 2 x 1 at 32 bits, then the
    // same header saying 16384 x 16384 with the same 8 bytes.
    let raw = |w: u32, h: u32| {
        let mut b = Vec::new();
        for v in [PLUS_VERSION, 1, w, h, w * 4, image::FORMAT_32BPP_ARGB, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[1, 2, 3, 0xFF, 4, 5, 6, 0xFF]);
        b
    };
    assert_eq!(parse_image(&raw(2, 1)).expect("read").pixels, [0xFF03_0201, 0xFF06_0504]);
    assert!(parse_image(&raw(16384, 16384)).is_none());
}

fn record_scene() -> Bitmap {
    let mut b = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 30.0)));
    let mut g = Graphics::new(Target::Image(0));
    let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
    rec.clear(0xFFFF_FFFF);
    let mut path = Path::new(false);
    path.add_rectangle(RectF::new(5.0, 5.0, 10.0, 10.0));
    rec.fill(&g, &path, &Brush::Solid(0xFFFF_0000));
    g.state.world = Matrix::translate(20.0, 0.0);
    let mut line = Path::new(false);
    line.add_lines(&[(0.0, 20.0), (15.0, 20.0)]);
    let pen = Pen { stroke: Stroke { width: 4.0, ..Stroke::default() }, brush: Brush::Solid(0xFF00_00FF), unit: super::super::UNIT_PIXEL, transform: IDENTITY };
    rec.draw(&g, &line, &pen);
    finish(&b).unwrap().0
}

#[test]
fn a_recording_plays_back_at_its_size_and_scaled() {
    let image = record_scene();
    assert_eq!((image.width, image.height), (40, 30));
    let mf = image.metafile.as_ref().unwrap();
    assert!(is_emf(&mf.file));
    assert_eq!(mf.kind, TYPE_EMF_PLUS_ONLY);
    let at = |b: &Bitmap, x: i32, y: i32| b.get(x, y).unwrap();
    assert_eq!(at(&image, 10, 10), 0xFFFF_0000);
    assert_eq!(at(&image, 2, 2), 0xFFFF_FFFF);
    assert_eq!(at(&image, 25, 20), 0xFF00_00FF, "the line, moved by the world transform");
    assert_eq!(at(&image, 25, 24), 0xFFFF_FFFF);
    // Read back from its file and drawn twice as big.
    let again = decode(&mf.file).expect("our EMF reads");
    assert_eq!(again.metafile.as_ref().unwrap().bounds, RectF::new(0.0, 0.0, 40.0, 30.0));
    let mut big = Bitmap::blank(80, 60, image::FORMAT_32BPP_ARGB);
    let base = Render::of(&Graphics::new(Target::Image(0)));
    play(&mut super::super::BitmapCanvas(&mut big), &base, again.metafile.as_ref().unwrap(), [(0.0, 0.0), (80.0, 0.0), (0.0, 60.0)], RectF::new(0.0, 0.0, 40.0, 30.0), &ttfont::State::default());
    assert_eq!(at(&big, 20, 20), 0xFFFF_0000);
    assert_eq!(at(&big, 9, 9), 0xFFFF_FFFF);
    assert_eq!(at(&big, 11, 11), 0xFFFF_0000);
    assert_eq!(at(&big, 50, 37), 0xFF00_00FF, "4 px wide, scaled to 8");
    assert_eq!(at(&big, 50, 45), 0xFFFF_FFFF);
    let header = header_bytes(again.metafile.as_ref().unwrap());
    assert_eq!(header.len(), 140);
    assert_eq!(u32_at(&header, 0), TYPE_EMF_PLUS_ONLY);
    assert_eq!(f32_at(&header, 16), 96.0);
    assert_eq!(i32_at(&header, 32), 40);
}

#[test]
fn pens_and_brushes_survive_their_records() {
    let pen = Pen {
        stroke: Stroke { width: 3.0, start_cap: geom::CAP_ROUND, join: geom::JOIN_BEVEL, dash_style: geom::DASH_CUSTOM, dashes: vec![2.0, 1.0], alignment: 1, compound: vec![0.0, 0.25, 0.75, 1.0], ..Stroke::default() },
        brush: Brush::Hatch { style: 4, fore: 1, back: 2 },
        unit: 2,
        transform: Matrix::scale(1.0, 2.0),
    };
    let back = parse_pen(&pen_bytes(&pen)).unwrap();
    assert_eq!(back.stroke, pen.stroke);
    assert_eq!((back.unit, back.transform), (2, pen.transform));
    assert!(matches!(back.brush, Brush::Hatch { style: 4, fore: 1, back: 2 }));
    // A diagonal gradient keeps its colour at each point.
    let rect = RectF::new(0.0, 0.0, 100.0, 50.0);
    let l = Linear { rect, colors: [0xFF00_0000, 0xFFFF_FFFF], to_t: super::super::paint::t_at_angle(rect, 30.0, false), wrap: 0, transform: Matrix::translate(5.0, 0.0), blend: vec![], preset: vec![], gamma: false };
    let brush = Brush::Linear(l);
    let again = parse_brush(&brush_bytes(&brush)).unwrap();
    for (x, y) in [(10, 10), (60, 30), (90, 45)] {
        let (a, b) = (brush.sample(x, y, &IDENTITY), again.sample(x, y, &IDENTITY));
        assert!((a as i32 & 0xFF) - (b as i32 & 0xFF) <= 1 && (b as i32 & 0xFF) - (a as i32 & 0xFF) <= 1, "({x}, {y}): {a:08x} {b:08x}");
    }
}

#[test]
fn gdi_records_play_through_the_mapping_mode() {
    // A 20x20-pixel EMF: a red brush, a null pen, Rectangle(2,2,10,10)
    // in a window of 0..10 mapped to a viewport of 0..20.
    let mut recs: Vec<Vec<u8>> = Vec::new();
    let rec = |kind: u32, words: &[u32]| {
        let mut r = kind.to_le_bytes().to_vec();
        r.extend_from_slice(&((8 + 4 * words.len()) as u32).to_le_bytes());
        for w in words {
            r.extend_from_slice(&w.to_le_bytes());
        }
        r
    };
    recs.push(rec(17, &[8]));
    recs.push(rec(9, &[10, 10]));
    recs.push(rec(11, &[20, 20]));
    recs.push(rec(39, &[1, 0, 0x0000_00FF, 0]));
    recs.push(rec(37, &[1]));
    recs.push(rec(37, &[0x8000_0008]));
    recs.push(rec(43, &[2, 2, 10, 10]));
    recs.push(rec(14, &[0, 16, 20]));
    let mut file = Vec::new();
    file.extend_from_slice(&1u32.to_le_bytes());
    file.extend_from_slice(&88u32.to_le_bytes());
    for v in [0i32, 0, 19, 19, 0, 0, 529, 529] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    for v in [emf::SIGNATURE, 0x10000, 0, 0] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(&[0; 16]);
    for v in [960i32, 960, 254, 254] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    for r in recs {
        file.extend(r);
    }
    let image = decode(&file).expect("an EMF");
    assert_eq!(image.metafile.as_ref().unwrap().kind, TYPE_EMF);
    assert_eq!((image.width, image.height), (20, 20));
    assert_eq!(image.get(10, 10), Some(0xFFFF_0000));
    assert_eq!(image.get(5, 5), Some(0xFFFF_0000));
    assert_eq!(image.get(3, 3), Some(0), "outside");
    assert_eq!(image.get(19, 19), Some(0xFFFF_0000), "to the frame's edge: (10, 10) is 20 px");
}

/// A `w`x`h`-pixel EMF (96-DPI reference device) of GDI records.
fn emf_of(w: i32, h: i32, records: &[Vec<u8>]) -> Vec<u8> {
    let mut file = Vec::new();
    file.extend_from_slice(&1u32.to_le_bytes());
    file.extend_from_slice(&88u32.to_le_bytes());
    let hmm = |v: i32| (v as f32 * 2540.0 / 96.0).round() as i32;
    for v in [0, 0, w - 1, h - 1, 0, 0, hmm(w), hmm(h)] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    for v in [emf::SIGNATURE, 0x10000, 0, 0] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(&[0; 16]);
    for v in [960i32, 960, 254, 254] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    for r in records {
        file.extend_from_slice(r);
    }
    file.extend(gdi(14, &[0, 16, 20]));
    file
}

/// A GDI record of 32-bit words, then raw bytes.
fn gdi(kind: u32, words: &[i32]) -> Vec<u8> {
    gdi_raw(kind, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>())
}

fn gdi_raw(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut r = kind.to_le_bytes().to_vec();
    r.extend_from_slice(&((8 + data.len()) as u32).to_le_bytes());
    r.extend_from_slice(data);
    r
}

/// Pixels in `area` darker than mid-grey and opaque.
fn ink(b: &Bitmap, area: (i32, i32, i32, i32)) -> usize {
    (area.1..area.3).flat_map(|y| (area.0..area.2).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y).is_some_and(|p| p >> 24 > 0x80 && (p >> 8 & 0xFF) < 0x80)).count()
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()
}

#[test]
fn emf_plus_text_plays_from_font_and_string_records() {
    let mut rec = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 120.0, 80.0))).metafile.unwrap().recording.unwrap();
    rec.clear(0xFFFF_FFFF);
    let font = FontObj { family: "Arial".into(), size: 20.0, style: 0, unit: super::super::UNIT_PIXEL };
    object(&mut rec.records, 5, 6, &font_bytes(&font));
    assert_eq!(parse_font(&font_bytes(&font)), Some(font));
    // A centred format.
    let format = StringFormat { align: text::CENTER, ..StringFormat::default() };
    object(&mut rec.records, 6, 7, &format_bytes(&format));
    assert_eq!(parse_format(&format_bytes(&format)).align, text::CENTER);
    // DrawString "IIII" in (0, 0, 120, 30), black, centred.
    let mut data = Vec::new();
    for v in [0xFF00_0000u32, 6, 4] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 120.0, 30.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend(utf16("IIII"));
    record(&mut rec.records, 0x401C, 0x8000 | 5, &data);
    // DrawDriverString "II" from (10, 70): characters, advanced by
    // the font.
    let mut data = Vec::new();
    for v in [0xFF00_0000u32, 1 | 4, 0, 2] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend(utf16("II"));
    for v in [10.0f32, 70.0, 0.0, 0.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    record(&mut rec.records, 0x4036, 0x8000 | 5, &data);
    let image = as_image(rec.finish());
    assert!(ink(&image, (40, 0, 80, 30)) > 20, "the string, centred");
    assert_eq!(ink(&image, (0, 0, 35, 30)) + ink(&image, (85, 0, 120, 30)), 0, "nothing far from the middle");
    assert!(ink(&image, (10, 50, 30, 72)) > 10, "the glyphs above their baseline");
    assert_eq!(ink(&image, (35, 40, 120, 80)), 0);
}

#[test]
fn regions_clips_and_layout_clips_record_and_play() {
    let mut b = recording(TYPE_EMF_PLUS_DUAL, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 40.0)));
    let mut g = Graphics::new(Target::Image(0));
    let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
    // A region of two rectangles; a fill clipped to an ellipse; a
    // fill clipped to a layout rectangle.
    let two = Region::Rect(RectF::new(0.0, 0.0, 10.0, 10.0)).combine(region::UNION, Region::Rect(RectF::new(30.0, 0.0, 10.0, 10.0))).unwrap();
    rec.fill_region(&g, &two, &Brush::Solid(0xFFFF_0000));
    let mut ellipse = Path::new(false);
    ellipse.add_ellipse(RectF::new(0.0, 10.0, 20.0, 20.0));
    g.state.clip = Region::Path(ellipse);
    let mut square = Path::new(false);
    square.add_rectangle(RectF::new(0.0, 10.0, 20.0, 20.0));
    rec.fill(&g, &square, &Brush::Solid(0xFF00_00FF));
    g.state.clip = Region::Infinite;
    let mut wide = Path::new(false);
    wide.add_rectangle(RectF::new(20.0, 30.0, 20.0, 10.0));
    rec.fill_within(&g, &wide, &Brush::Solid(0xFF00_FF00), Some(RectF::new(25.0, 30.0, 5.0, 10.0)));
    let image = finish(&b).unwrap().0;
    let at = |x, y| image.get(x, y).unwrap();
    assert_eq!((at(5, 5), at(35, 5), at(20, 5)), (0xFFFF_0000, 0xFFFF_0000, 0), "two rectangles, nothing between");
    assert_eq!(at(10, 20), 0xFF00_00FF, "inside the ellipse");
    assert_eq!(at(1, 11), 0, "the square's corner, outside it");
    assert_eq!((at(27, 35), at(22, 35), at(35, 35)), (0xFF00_FF00, 0, 0), "only within the layout rectangle");
    // As records: FillRegion, a region object and SetClipRegion, a
    // saved state around the layout clip.
    let mf = image.metafile.as_ref().unwrap();
    let kinds: Vec<u16> = records(&mf.file).iter().filter(|r| r.0 == 70).flat_map(|r| plus_records(r.1)).map(|p| p.0).collect();
    for k in [0x4013, 0x4034, 0x4025, 0x4026] {
        assert!(kinds.contains(&k), "{k:x} in {kinds:x?}");
    }
    let back = parse_region(&region_bytes(&two)).unwrap();
    assert_eq!(back, two);
}

#[test]
fn custom_caps_survive_pen_records() {
    let mut fill = Path::new(false);
    fill.add_polygon(&[(-1.0, 0.0), (0.0, 1.0), (1.0, 0.0)]);
    let mut start = geom::CustomCap::new(Some(fill.clone()), None, geom::CAP_ROUND, 0.5);
    start.width_scale = 2.0;
    let mut arrow = geom::CustomCap::arrow(4.0, 3.0, true);
    if let Some(a) = arrow.arrow.as_mut() {
        a.middle_inset = 1.0;
    }
    arrow.update_arrow();
    let pen = Pen {
        stroke: Stroke { width: 2.0, start_cap: geom::CAP_CUSTOM, end_cap: geom::CAP_CUSTOM, custom_start: Some(start.clone()), custom_end: Some(arrow.clone()), ..Stroke::default() },
        brush: Brush::Solid(0xFF00_0000),
        unit: 2,
        transform: IDENTITY,
    };
    let back = parse_pen(&pen_bytes(&pen)).unwrap();
    assert_eq!((back.stroke.start_cap, back.stroke.end_cap), (geom::CAP_CUSTOM, geom::CAP_CUSTOM));
    let s = back.stroke.custom_start.unwrap();
    assert_eq!((s.base_cap, s.base_inset, s.width_scale, s.arrow), (geom::CAP_ROUND, 0.5, 2.0, None));
    assert_eq!(s.fill.as_ref().map(|p| (&p.points, &p.types)), Some((&fill.points, &fill.types)));
    let e = back.stroke.custom_end.unwrap();
    assert_eq!(e.arrow, arrow.arrow);
    assert_eq!(e.base_inset, arrow.base_inset);
    assert_eq!(e.fill.map(|p| p.points), arrow.fill.map(|p| p.points));
    // Played, the arrow is drawn: ink beyond the line's end.
    let mut b = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 20.0)));
    let g = Graphics::new(Target::Image(0));
    let mut line = Path::new(false);
    line.add_lines(&[(5.0, 10.0), (30.0, 10.0)]);
    b.metafile.as_mut().unwrap().recording.as_mut().unwrap().draw(&g, &line, &pen);
    let image = finish(&b).unwrap().0;
    assert_eq!(image.get(24, 11).map(|p| p >> 24), Some(0xFF), "the arrow, wider than the line");
    assert_eq!(image.get(31, 10), Some(0), "nothing past its tip");
}

#[test]
fn emf_only_recordings_are_gdi_records() {
    let mut b = recording(TYPE_EMF, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 30.0)));
    let mut g = Graphics::new(Target::Image(0));
    let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
    rec.clear(0xFFFF_FFFF);
    let mut path = Path::new(false);
    path.add_rectangle(RectF::new(2.5, 2.5, 10.0, 10.0));
    rec.fill(&g, &path, &Brush::Solid(0xFFFF_0000));
    // A gradient, and a picture with a transparent pixel, turned.
    let rect = RectF::new(20.0, 0.0, 20.0, 10.0);
    let l = Linear { rect, colors: [0xFF00_0000, 0xFF00_00FF], to_t: super::super::paint::t_at_angle(rect, 0.0, false), wrap: 0, transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
    let mut band = Path::new(false);
    band.add_rectangle(rect);
    rec.fill(&g, &band, &Brush::Linear(l));
    let picture = Bitmap::new(2, 1, image::FORMAT_32BPP_ARGB, vec![0xFF00_FF00, 0]);
    g.state.world = Matrix::translate(30.0, 20.0);
    rec.image(&g, &picture, RectF::new(0.0, 0.0, 2.0, 1.0), [(0.0, 0.0), (0.0, 8.0), (-8.0, 0.0)]);
    // A line through a clip.
    g.state.world = IDENTITY;
    g.state.clip = Region::Rect(RectF::new(0.0, 20.0, 10.0, 10.0));
    let mut line = Path::new(false);
    line.add_lines(&[(0.0, 25.0), (20.0, 25.0)]);
    let pen = Pen { stroke: Stroke { width: 4.0, ..Stroke::default() }, brush: Brush::Solid(0xFF00_0000), unit: 2, transform: IDENTITY };
    rec.draw(&g, &line, &pen);
    let (image, _, file) = finish(&b).unwrap();
    let mf = header(&file).unwrap();
    assert_eq!(mf.kind, TYPE_EMF, "no EMF+ header");
    let kinds: Vec<u32> = records(&file).iter().map(|r| r.0).collect();
    assert!(!kinds.contains(&70), "no GDI comments: {kinds:?}");
    for k in [8, 21, 75, 81, 114] {
        assert!(kinds.contains(&k), "record {k} in {kinds:?}");
    }
    let at = |x, y| image.get(x, y).unwrap();
    assert_eq!((at(3, 3), at(11, 11), at(1, 1), at(13, 13)), (0xFFFF_0000, 0xFFFF_0000, 0xFFFF_FFFF, 0xFFFF_FFFF));
    let (left, right) = (at(21, 5), at(38, 5));
    assert!(left & 0xFF < 0x30 && right & 0xFF > 0xD0, "the gradient: {left:08x} {right:08x}");
    // Turned a quarter: the green pixel above the transparent one
    // (smoothed into each other across the middle, as GDI+ would).
    assert_eq!(at(25, 21), 0xFF00_FF00);
    assert_eq!(at(25, 26), 0xFFFF_FFFF, "transparent: the white below");
    assert_eq!((at(5, 25), at(15, 25)), (0xFF00_0000, 0xFFFF_FFFF), "clipped");
}

#[test]
fn gdi_text_and_bitmaps_play() {
    // A font 20 px high, black, transparent background: "II" at
    // (4, 2), top-aligned.
    // (handle, LOGFONTW: height, width, escapement, orientation,
    // weight, eight bytes, face name).
    let mut lf: Vec<u8> = [1i32, -20, 0, 0, 0, 400].iter().flat_map(|w| w.to_le_bytes()).collect();
    lf.extend_from_slice(&[0; 8]);
    lf.extend(utf16("Arial"));
    lf.resize(4 + 92, 0);
    let mut text = Vec::new();
    for v in [0i32, 0, 30, 30, 1, 0, 0, 4, 2, 2, 76, 0, 0, 0, 30, 30, 0] {
        text.extend_from_slice(&v.to_le_bytes());
    }
    text.extend(utf16("II"));
    // A 2x2 bottom-up 24-bit DIB (bottom row blue, top row red),
    // stretched over (20, 0, 10, 10).
    let mut bmi = Vec::new();
    for v in [40i32, 2, 2] {
        bmi.extend_from_slice(&v.to_le_bytes());
    }
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend_from_slice(&24u16.to_le_bytes());
    bmi.extend_from_slice(&[0; 24]);
    let bits = [255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0];
    let mut dib = Vec::new();
    for v in [0i32, 0, 30, 10, 20, 0, 0, 0, 2, 2, 80, 40, 120, 16, 0, 0x00CC_0020, 10, 10] {
        dib.extend_from_slice(&v.to_le_bytes());
    }
    dib.extend(bmi);
    dib.extend(bits);
    let records = [
        gdi(24, &[0]),
        gdi(18, &[1]),
        gdi_raw(82, &lf),
        gdi(37, &[1]),
        gdi_raw(84, &text),
        gdi_raw(81, &dib),
        // A green brush, PATCOPY with no source over (0, 25, 10, 5).
        gdi(39, &[2, 0, 0x00_FF00, 0]),
        gdi(37, &[2]),
        gdi(76, &[0, 0, 0, 0, 0, 25, 10, 5, 0x00F0_0021, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ];
    let image = decode(&emf_of(40, 30, &records)).unwrap();
    assert!(ink(&image, (4, 2, 18, 24)) > 15, "the text, below its top");
    assert_eq!(ink(&image, (0, 0, 4, 30)), 0);
    assert_eq!(image.get(24, 2), Some(0xFFFF_0000), "the top row");
    assert_eq!(image.get(24, 8), Some(0xFF00_00FF), "the bottom row, first in the DIB");
    assert_eq!(image.get(5, 27), Some(0xFF00_FF00), "the brush");
}

#[test]
fn gdi_stretches_by_whole_pixels_unless_halftone() {
    // A 2x1 DIB (red, blue) stretched over (0, 0, 20, 10).
    let mut bmi = Vec::new();
    for v in [40i32, 2, 1] {
        bmi.extend_from_slice(&v.to_le_bytes());
    }
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend_from_slice(&24u16.to_le_bytes());
    bmi.extend_from_slice(&[0; 24]);
    let bits = [0, 0, 255, 255, 0, 0, 0, 0];
    let mut dib = Vec::new();
    for v in [0i32, 0, 19, 9, 0, 0, 0, 0, 2, 1, 80, 40, 120, 8, 0, 0x00CC_0020, 20, 10] {
        dib.extend_from_slice(&v.to_le_bytes());
    }
    dib.extend(bmi);
    dib.extend(bits);
    // By default (BLACKONWHITE), and COLORONCOLOR: whole pixels.
    for mode in [None, Some(3)] {
        let mut records: Vec<Vec<u8>> = mode.map(|m| gdi(21, &[m])).into_iter().collect();
        records.push(gdi_raw(81, &dib));
        let image = decode(&emf_of(20, 10, &records)).unwrap();
        assert_eq!((image.get(8, 5), image.get(11, 5)), (Some(0xFFFF_0000), Some(0xFF00_00FF)), "{mode:?}");
    }
    // HALFTONE: smoothed across the middle.
    let image = decode(&emf_of(20, 10, &[gdi(21, &[4]), gdi_raw(81, &dib)])).unwrap();
    let p = image.get(9, 5).unwrap();
    assert!(p >> 16 & 0xFF > 0x20 && p & 0xFF > 0x20, "a mix of both: {p:08x}");
}

// ── #187: the rest of GDI's records ──

/// 32-bit words as bytes.
fn words(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A top-down 32-bit DIB (BITMAPINFO, bits) of 0xRRGGBB pixels.
fn dib32(w: i32, h: i32, px: &[u32]) -> (Vec<u8>, Vec<u8>) {
    let mut bmi = words(&[40, w, -h]);
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend_from_slice(&32u16.to_le_bytes());
    bmi.extend(words(&[0, w * h * 4, 0, 0, 0, 0]));
    (bmi, px.iter().flat_map(|p| (p | 0xFF00_0000).to_le_bytes()).collect())
}

/// A top-down 1-bit DIB, black and white: a row's bits from the top
/// bit of a word (at most 32 wide).
fn dib1(w: i32, rows: &[u32]) -> (Vec<u8>, Vec<u8>) {
    let mut bmi = words(&[40, w, -(rows.len() as i32)]);
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend(words(&[0, 4 * rows.len() as i32, 0, 0, 2, 0, 0, 0xFF_FFFF]));
    (bmi, rows.iter().flat_map(|r| r.to_be_bytes()).collect())
}

/// A record of words from offset 8, then bitmaps: each puts its
/// BITMAPINFO and bits offsets and sizes at its byte offset.
fn with_bitmaps(kind: u32, mut w: Vec<i32>, bitmaps: &[(usize, (Vec<u8>, Vec<u8>))]) -> Vec<u8> {
    let fixed = 8 + 4 * w.len();
    let mut tail = Vec::new();
    for (slot, (bmi, bits)) in bitmaps {
        let i = (slot - 8) / 4;
        w[i] = (fixed + tail.len()) as i32;
        w[i + 1] = bmi.len() as i32;
        tail.extend_from_slice(bmi);
        w[i + 2] = (fixed + tail.len()) as i32;
        w[i + 3] = bits.len() as i32;
        tail.extend_from_slice(bits);
    }
    let mut data = words(&w);
    data.extend(tail);
    gdi_raw(kind, &data)
}

/// RGNDATA of rectangles (l, t, r, b).
fn rgn(rects: &[[i32; 4]]) -> Vec<i32> {
    let mut v = vec![32, 1, rects.len() as i32, 16 * rects.len() as i32, 0, 0, 0, 0];
    for r in rects {
        v.extend_from_slice(r);
    }
    v
}

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;
const CYAN: u32 = 0xFF00_FFFF;

/// A red brush (handle 1) and the null pen selected.
fn red_fill() -> Vec<Vec<u8>> {
    vec![gdi(39, &[1, 0, 0x0000_00FF, 0]), gdi(37, &[1]), gdi(37, &[0x8000_0008u32 as i32])]
}

/// A black geometric pen `width` wide (handle 2) and the null brush
/// selected.
fn black_pen(width: i32, style: i32) -> Vec<Vec<u8>> {
    vec![gdi(95, &[2, 0, 0, 0, 0, 0x1_0000 | style, width, 0, 0, 0, 0]), gdi(37, &[2]), gdi(37, &[0x8000_0005u32 as i32])]
}

fn play_gdi(w: i32, h: i32, records: Vec<Vec<u8>>) -> Bitmap {
    decode(&emf_of(w, h, &records)).expect("an EMF")
}

#[test]
fn arcs_go_counterclockwise_unless_the_dc_says_clockwise() {
    // The quarter from the right (40, 20) to the top (20, 0).
    let arc = gdi(45, &[0, 0, 40, 40, 40, 20, 20, 0]);
    let image = play_gdi(40, 40, [black_pen(3, 0), vec![arc.clone()]].concat());
    assert!(ink(&image, (30, 3, 37, 10)) > 3, "the top right quarter");
    assert_eq!(ink(&image, (30, 30, 37, 37)) + ink(&image, (3, 3, 10, 10)), 0, "and no more");
    // AD_CLOCKWISE: the other three quarters.
    let image = play_gdi(40, 40, [black_pen(3, 0), vec![gdi(57, &[2]), arc]].concat());
    assert_eq!(ink(&image, (30, 3, 37, 10)), 0);
    assert!(ink(&image, (30, 30, 37, 37)) > 3 && ink(&image, (3, 3, 10, 10)) > 3);
}

#[test]
fn pies_chords_and_round_rectangles_fill() {
    let image = play_gdi(40, 40, [red_fill(), vec![gdi(47, &[0, 0, 40, 40, 40, 20, 20, 0])]].concat());
    assert_eq!((image.get(28, 12), image.get(24, 16)), (Some(RED), Some(RED)), "the pie's quarter");
    assert_eq!((image.get(12, 28), image.get(12, 12)), (Some(0), Some(0)));
    // A chord: only beyond the line between the ends.
    let image = play_gdi(40, 40, [red_fill(), vec![gdi(46, &[0, 0, 40, 40, 40, 20, 20, 0])]].concat());
    assert_eq!((image.get(33, 7), image.get(24, 16)), (Some(RED), Some(0)));
    // Corners of ellipses 20 wide.
    let image = play_gdi(40, 40, [red_fill(), vec![gdi(44, &[0, 0, 40, 40, 20, 20])]].concat());
    assert_eq!((image.get(1, 1), image.get(38, 38)), (Some(0), Some(0)), "the corners cut");
    assert_eq!((image.get(20, 1), image.get(1, 20), image.get(20, 20), image.get(38, 20)), (Some(RED), Some(RED), Some(RED), Some(RED)));
}

#[test]
fn arc_to_and_angle_arc_draw_from_and_move_the_current_position() {
    // From (0, 20) to the arc's start, the arc to the top, then on to
    // (0, 0).
    let image = play_gdi(40, 40, [black_pen(3, 0), vec![gdi(27, &[0, 20]), gdi(55, &[0, 0, 40, 40, 40, 20, 20, 0]), gdi(54, &[0, 0])]].concat());
    assert!(ink(&image, (5, 18, 15, 22)) > 5, "the line to the arc");
    assert!(ink(&image, (5, 0, 15, 2)) > 5, "the line from its end");
    assert_eq!(ink(&image, (5, 28, 15, 38)), 0);
    // A line from (0, 0) to the circle about (20, 20) 10 across at 0
    // degrees, a quarter up from there, then on to (39, 0).
    let mut angle = words(&[20, 20, 10]);
    angle.extend(0f32.to_le_bytes());
    angle.extend(90f32.to_le_bytes());
    let image = play_gdi(40, 40, [black_pen(3, 0), vec![gdi(27, &[0, 0]), gdi_raw(41, &angle), gdi(54, &[39, 0])]].concat());
    assert!(ink(&image, (26, 12, 29, 14)) > 0, "the arc, above the centre");
    assert_eq!(ink(&image, (25, 25, 30, 30)), 0, "not below it");
    assert!(ink(&image, (14, 9, 17, 12)) > 0, "the line to the arc");
    assert!(ink(&image, (28, 4, 31, 7)) > 0, "the line from its end");
}

#[test]
fn poly_draw_moves_draws_curves_and_closes_figures() {
    let pts = [(2, 5), (37, 5), (2, 20), (12, 10), (27, 30), (37, 20), (2, 30), (37, 30), (37, 38)];
    let types = [6u8, 2, 6, 4, 4, 4, 6, 2, 3];
    let mut w = vec![0, 0, 40, 40, pts.len() as i32];
    for (x, y) in pts {
        w.extend([x, y]);
    }
    let mut data = words(&w);
    data.extend(types);
    data.resize(data.len().div_ceil(4) * 4, 0);
    let image = play_gdi(40, 40, [black_pen(3, 0), vec![gdi_raw(56, &data)]].concat());
    assert!(ink(&image, (15, 4, 25, 7)) > 5, "a line");
    assert_eq!(ink(&image, (15, 11, 25, 14)), 0, "moved, not drawn to");
    assert!(ink(&image, (18, 18, 22, 22)) > 0, "the curve");
    assert!(ink(&image, (17, 33, 22, 36)) > 0, "the figure closed");
}

#[test]
fn the_mix_mode_combines_pens_and_brushes_with_the_page() {
    let mut records = red_fill();
    records.push(gdi(43, &[0, 0, 20, 10]));
    // XOR white over the left half, NOT over its left quarter, NOP
    // over the right half.
    records.extend([gdi(37, &[0x8000_0000u32 as i32]), gdi(20, &[7]), gdi(43, &[0, 0, 10, 10]), gdi(20, &[6]), gdi(43, &[0, 0, 5, 10]), gdi(20, &[11]), gdi(43, &[10, 0, 20, 10])]);
    let image = play_gdi(20, 10, records);
    assert_eq!((image.get(2, 5), image.get(7, 5), image.get(12, 5)), (Some(RED), Some(CYAN), Some(RED)));
}

#[test]
fn the_miter_limit_cuts_sharp_joins() {
    let line = gdi(4, &[0, 0, 40, 40, 3, 5, 35, 20, 10, 35, 35]);
    // PS_JOIN_MITER, 6 wide: the join's point reaches above y = 5.
    let image = play_gdi(40, 40, [black_pen(6, 0x2000), vec![line.clone()]].concat());
    assert!(ink(&image, (18, 4, 22, 7)) > 0, "mitered");
    // A limit of 1 (as Windows writes it, a float; and as MS-EMF says,
    // an integer): bevelled.
    for limit in [1f32.to_bits() as i32, 1] {
        let image = play_gdi(40, 40, [black_pen(6, 0x2000), vec![gdi(58, &[limit]), line.clone()]].concat());
        assert_eq!(ink(&image, (18, 4, 22, 7)), 0, "{limit:x}");
        assert!(ink(&image, (18, 8, 22, 12)) > 0);
    }
}

#[test]
fn regions_fill_frame_invert_and_paint() {
    let mut records = vec![gdi(39, &[1, 0, 0x0000_00FF, 0]), gdi(39, &[2, 0, 0x00FF_0000, 0]), gdi(37, &[2])];
    let region = |kind: u32, head: &[i32], rects: &[[i32; 4]]| {
        let data = rgn(rects);
        let mut w = vec![0, 0, 40, 20, 4 * data.len() as i32];
        w.extend_from_slice(head);
        w.extend(data);
        gdi(kind, &w)
    };
    records.push(region(71, &[1], &[[0, 0, 10, 10], [30, 0, 40, 10]]));
    records.push(region(72, &[1, 2, 2], &[[10, 0, 20, 10]]));
    records.push(region(74, &[], &[[20, 0, 30, 10]]));
    records.push(region(73, &[], &[[30, 0, 35, 10], [0, 12, 10, 20]]));
    let image = play_gdi(40, 20, records);
    assert_eq!(image.get(5, 5), Some(RED), "filled");
    assert_eq!((image.get(10, 5), image.get(11, 5), image.get(19, 5), image.get(15, 1), image.get(15, 5)), (Some(RED), Some(RED), Some(RED), Some(RED), Some(0)), "a frame 2 wide");
    assert_eq!(image.get(25, 5), Some(BLUE), "painted with the selected brush");
    assert_eq!((image.get(32, 5), image.get(37, 5), image.get(5, 15)), (Some(CYAN), Some(RED), Some(0xFFFF_FFFF)), "inverted");
}

#[test]
fn pattern_brushes_and_pens_with_brushes() {
    // A monochrome checker: 1 bits the background colour (blue), 0
    // bits the text colour (red).
    let checker = dib1(8, &[0xAA00_0000, 0x5500_0000, 0xAA00_0000, 0x5500_0000, 0xAA00_0000, 0x5500_0000, 0xAA00_0000, 0x5500_0000]);
    let pattern = dib32(2, 2, &[0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FFFF]);
    let records = vec![
        gdi(24, &[0x0000_00FF]),
        gdi(25, &[0x00FF_0000]),
        gdi(37, &[0x8000_0008u32 as i32]),
        with_bitmaps(93, vec![1, 0, 0, 0, 0, 0], &[(16, checker)]),
        gdi(37, &[1]),
        gdi(43, &[0, 0, 8, 8]),
        with_bitmaps(94, vec![2, 0, 0, 0, 0, 0], &[(16, pattern)]),
        gdi(37, &[2]),
        gdi(43, &[8, 0, 16, 8]),
        // A 6-wide pen of black cross hatching on a transparent
        // background.
        gdi(18, &[1]),
        gdi(95, &[3, 0, 0, 0, 0, 0x1_0000, 6, 2, 0, 4, 0]),
        gdi(37, &[3]),
        gdi(27, &[0, 20]),
        gdi(54, &[30, 20]),
    ];
    let image = play_gdi(32, 32, records);
    assert_eq!((image.get(0, 0), image.get(1, 0), image.get(0, 1)), (Some(BLUE), Some(RED), Some(RED)));
    assert_eq!((image.get(8, 0), image.get(9, 0), image.get(8, 1), image.get(9, 1)), (Some(RED), Some(GREEN), Some(BLUE), Some(0xFFFF_FFFF)), "tiled from the origin");
    let line: Vec<u32> = (18..22).flat_map(|y| (2..28).map(move |x| (x, y))).map(|(x, y)| image.get(x, y).unwrap()).collect();
    assert!(line.contains(&0xFF00_0000) && line.contains(&0), "hatched: black lines, gaps between");
}

#[test]
fn bit_blts_go_through_their_raster_operation() {
    let mut records = red_fill();
    records.push(gdi(43, &[0, 0, 30, 10]));
    records.extend([gdi(39, &[3, 0, 0x00FF_0000, 0]), gdi(37, &[3])]);
    let blt = |x: i32, rop: u32, source: bool| {
        let w = vec![0, 0, 30, 10, x, 0, 10, 10, rop as i32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        if source {
            with_bitmaps(76, w, &[(84, dib32(10, 10, &[0xFF_FFFF; 100]))])
        } else {
            gdi(76, &w)
        }
    };
    // SRCINVERT, DSTINVERT, PATINVERT.
    records.extend([blt(0, 0x0066_0046, true), blt(10, 0x0055_0009, false), blt(20, 0x005A_0049, false)]);
    let image = play_gdi(30, 10, records);
    assert_eq!((image.get(5, 5), image.get(15, 5), image.get(25, 5)), (Some(CYAN), Some(CYAN), Some(0xFFFF_00FF)));
}

#[test]
fn mask_blts_pick_the_operation_by_the_mask() {
    let mut records = red_fill();
    records.push(gdi(43, &[0, 0, 20, 10]));
    // SRCCOPY where the mask is 1 (its left half), DSTCOPY where 0.
    let mut w = vec![0, 0, 8, 8, 0, 0, 8, 8, 0xAACC_0020u32 as i32, 0, 0];
    w.extend([0; 6]);
    w.extend([0, 0, 0, 0, 0, 0]);
    w.extend([0, 0, 0, 0, 0, 0, 0]);
    let mask = dib1(8, &[0xF000_0000; 8]);
    records.push(with_bitmaps(78, w, &[(84, dib32(8, 8, &[0x00_FF00; 64])), (112, mask)]));
    let image = play_gdi(20, 10, records);
    assert_eq!((image.get(2, 4), image.get(6, 4), image.get(12, 4)), (Some(GREEN), Some(RED), Some(RED)));
}

#[test]
fn plg_blts_draw_onto_a_parallelogram_through_their_mask() {
    let source = dib32(2, 2, &[0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FFFF]);
    let plg = |mask: Option<(Vec<u8>, Vec<u8>)>| {
        let mut w = vec![0, 0, 20, 20, 10, 0, 20, 10, 0, 10, 0, 0, 2, 2];
        w.extend([0; 6]);
        w.extend([0; 6]);
        w.extend([0; 7]);
        let mut bitmaps = vec![(96, source.clone())];
        bitmaps.extend(mask.map(|m| (124, m)));
        with_bitmaps(79, w, &bitmaps)
    };
    let image = play_gdi(20, 20, vec![plg(None)]);
    assert_eq!((image.get(10, 5), image.get(15, 10), image.get(5, 10), image.get(1, 1)), (Some(RED), Some(GREEN), Some(BLUE), Some(0)));
    // Masked to the top-left pixel.
    let image = play_gdi(20, 20, vec![plg(Some(dib1(2, &[0x8000_0000, 0])))]);
    assert_eq!((image.get(10, 5), image.get(15, 10), image.get(5, 10)), (Some(RED), Some(0), Some(0)));
}

#[test]
fn transparent_blts_leave_out_their_colour() {
    let mut w = vec![0, 0, 20, 10, 0, 0, 20, 10, 0x00_FF00, 0, 0];
    w.extend([0; 6]);
    w.extend([0, 0, 0, 0, 0, 0, 2, 1]);
    let image = play_gdi(20, 10, vec![with_bitmaps(116, w, &[(84, dib32(2, 1, &[0xFF_0000, 0x00_FF00]))])]);
    assert_eq!((image.get(5, 5), image.get(15, 5)), (Some(RED), Some(0)));
}

// ── #188: fonts the program added ──

/// A TrueType font of one glyph, "I": a box the whole advance wide
/// from the baseline to the ascent, so its text is unmistakable.
fn box_font(family: &str) -> Vec<u8> {
    let be16 = |v: &[i32]| v.iter().flat_map(|&x| (x as u16).to_be_bytes()).collect::<Vec<u8>>();
    let mut head = vec![0u8; 54];
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = be16(&[1, 0, 800, -200, 0]);
    hhea.resize(34, 0);
    hhea.extend(be16(&[2]));
    let maxp = [be16(&[0, 0x5000]), be16(&[2])].concat();
    let mut os2 = vec![0u8; 96];
    os2[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    os2[62..64].copy_from_slice(&0x40u16.to_be_bytes());
    os2[74..76].copy_from_slice(&800u16.to_be_bytes());
    os2[76..78].copy_from_slice(&200u16.to_be_bytes());
    // One contour of four points on the curve.
    let mut glyf = be16(&[1, 0, 0, 1000, 800, 3, 0]);
    glyf.extend([1u8; 4]);
    glyf.extend(be16(&[0, 0, 1000, 0, 0, 800, 0, -800]));
    let loca = be16(&[0, 0, glyf.len() as i32 / 2]);
    let hmtx = be16(&[500, 0, 1000, 0]);
    // Format 4: 'I' to glyph 1.
    let cmap = [be16(&[0, 1, 3, 1, 0, 12]), be16(&[4, 32, 0, 4, 4, 1, 0, 0x49, 0xFFFF, 0, 0x49, 0xFFFF, 1 - 0x49, 1, 0, 0])].concat();
    let text: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let name = [be16(&[0, 1, 18, 3, 1, 0x409, 1, text.len() as i32, 0]), text].concat();
    let tables: [(&[u8; 4], Vec<u8>); 9] = [(b"OS/2", os2), (b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp), (b"name", name)];
    let mut out = vec![0, 1, 0, 0];
    out.extend(be16(&[tables.len() as i32, 0, 0, 0]));
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        out.extend([0; 4]);
        out.extend(((12 + 16 * tables.len() + body.len()) as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    out.extend(body);
    out
}

#[test]
fn playback_finds_fonts_the_program_added() {
    // DrawString "I" in a 20-pixel "OTW Box", black on white.
    let mut rec = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 30.0))).metafile.unwrap().recording.unwrap();
    rec.clear(0xFFFF_FFFF);
    let font = FontObj { family: "OTW Box".into(), size: 20.0, style: 0, unit: super::super::UNIT_PIXEL };
    object(&mut rec.records, 5, 6, &font_bytes(&font));
    let mut data = words(&[0xFF00_0000u32 as i32, 0x7FFF_FFFF, 1]);
    for v in [0.0f32, 0.0, 40.0, 30.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend(utf16("I"));
    record(&mut rec.records, 0x401C, 0x8000 | 5, &data);
    let mf = rec.finish();
    // And as GDI: ExtTextOutW "I" in a 20-pixel "OTW Box", opaque
    // white behind.
    let mut lf: Vec<u8> = words(&[1, -20, 0, 0, 0, 400]);
    lf.extend_from_slice(&[0; 8]);
    lf.extend(utf16("OTW Box"));
    lf.resize(4 + 92, 0);
    let mut text = words(&[0, 0, 40, 30, 1, 0, 0, 2, 2, 1, 76, 0, 0, 0, 40, 30, 0]);
    text.extend(utf16("I"));
    text.resize(text.len().div_ceil(4) * 4, 0);
    let gdi_mf = header(&emf_of(40, 30, &[gdi_raw(82, &lf), gdi(37, &[1]), gdi_raw(84, &text)])).unwrap();
    let mut added = ttfont::State::default();
    added.add_file_faces("box.ttf", false, ttfont::parse_faces(box_font("OTW Box")));
    let base = Render::of(&Graphics::new(Target::Image(0)));
    for mf in [&mf, &gdi_mf] {
        let draw = |fonts: &ttfont::State| {
            let mut b = Bitmap::blank(40, 30, image::FORMAT_32BPP_ARGB);
            play(&mut super::super::BitmapCanvas(&mut b), &base, mf, [(0.0, 0.0), (40.0, 0.0), (0.0, 30.0)], RectF::new(0.0, 0.0, 40.0, 30.0), fonts);
            b
        };
        // The box is 20 wide and 16 high: nearly all of it inked.
        let with = draw(&added);
        assert!(ink(&with, (0, 0, 40, 30)) > 250, "{} pixels of the box", ink(&with, (0, 0, 40, 30)));
        // Without the font: a fallback's thin "I", or nothing.
        let without = draw(&ttfont::State::default());
        assert!(ink(&without, (0, 0, 40, 30)) < 150, "{} pixels without it", ink(&without, (0, 0, 40, 30)));
    }
}
