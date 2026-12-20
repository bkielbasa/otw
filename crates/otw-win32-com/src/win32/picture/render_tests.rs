//! Tests of IPicture::Render.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use crate::win32::nt6::testing::Sparse;
use super::test_helpers::{DESC, GIF4, call, create, load, pictdesc, setup, value};

#[test]
fn render_draws_the_part_asked_for_scaled_into_the_rectangle() {
    // As VLC's onDraw renders its logo: the whole picture,
    // Render(dc, x, y, cx, cy, 0, height, width, -height, bounds).
    for ptr in [4u32, 8] {
        let (ctx, mut m) = setup(ptr);
        let mut logo = Surface::new(2, 2, 24);
        logo.put(0, 0, 0xFF0000);
        logo.put(1, 0, 0x00FF00);
        logo.put(0, 1, 0x0000FF);
        logo.put(1, 1, 0xFFFFFF);
        let bitmap = gdi::insert_bitmap(&ctx, logo);
        pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
        let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
        let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
        let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
        let target = gdi::insert_bitmap(&ctx, Surface::new(8, 8, 24));
        gdi_call(&mut m, "SelectObject", &[dc, target]);
        let (w, h) = (i64::from(himetric(2)), i64::from(himetric(2)));
        let render = |m: &mut Sparse, x: i64, y: i64, cx: i64, cy: i64, src: [i64; 4]| {
            call(&ctx, m, "Picture_Render", &[picture, u64::from(dc), x as u64, y as u64, cx as u64, cy as u64, src[0] as u64, src[1] as u64, src[2] as u64, src[3] as u64, 0])
        };
        assert_eq!(render(&mut m, 2, 2, 4, 4, [0, h, w, -h]), S_OK);
        {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            assert_eq!((s.get(2, 2), s.get(5, 2), s.get(2, 5), s.get(5, 5)), (Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF)));
            assert_eq!((s.get(1, 1), s.get(6, 6)), (Some(0), Some(0)), "nothing outside the rectangle");
        }
        // The bottom half only (y counts up from the bottom): blue
        // and white, into one row.
        assert_eq!(render(&mut m, 0, 0, 2, 1, [0, h / 2, w, -h / 2]), S_OK);
        {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            assert_eq!((s.get(0, 0), s.get(1, 0)), (Some(0x0000FF), Some(0xFFFFFF)));
        }
        // An empty rectangle, either one: CTL_E_INVALIDPROPERTYVALUE.
        for (cx, cy, src) in [(0, 4, [0, h, w, -h]), (4, 0, [0, h, w, -h]), (4, 4, [0, h, 0, -h]), (4, 4, [0, h, w, 0])] {
            assert_eq!(render(&mut m, 0, 0, cx, cy, src), CTL_E_INVALIDPROPERTYVALUE);
        }
        call(&ctx, &mut m, "Picture_Release", &[picture]);
    }
}

/// A placeable metafile of a 100 x 100 window (box 0, 0 - 100, 100 at
/// 1440 a inch): a red square over its top-left quarter, no border.
fn red_quarter() -> Vec<u8> {
    let records: [(u16, &[u16]); 7] = [
        (0x020B, &[0, 0]),
        (0x020C, &[100, 100]),
        (0x02FC, &[0, 0x00FF, 0, 0]),
        (0x012D, &[0]),
        (0x02FA, &[5, 0, 0, 0, 0]),
        (0x012D, &[1]),
        (0x041B, &[50, 50, 0, 0]),
    ];
    let mut body = Vec::new();
    for (function, params) in records.iter().chain([(0u16, &[][..])].iter()) {
        body.extend(((3 + params.len()) as u32).to_le_bytes());
        body.extend(function.to_le_bytes());
        for word in params.iter() {
            body.extend(word.to_le_bytes());
        }
    }
    let mut file = vec![0xd7, 0xcd, 0xc6, 0x9a, 0, 0];
    for word in [0u16, 0, 100, 100, 1440, 0, 0, 0] {
        file.extend(word.to_le_bytes());
    }
    for word in [1u16, 9, 0x300] {
        file.extend(word.to_le_bytes());
    }
    file.extend(((18 + body.len()) as u32 / 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(8u32.to_le_bytes());
    file.extend(0u16.to_le_bytes());
    file.extend(body);
    file
}

#[test]
fn a_windows_metafile_renders_its_window_onto_the_rectangle() {
    // IPicture::Render of a placeable metafile (Windows' and Wine's
    // way): the DC mapped MM_ANISOTROPIC from the source rectangle in
    // HIMETRIC to the destination, the metafile's own window records
    // taking over the window; the DC's mapping put back after.
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        let (hr, picture) = load(&ctx, &mut m, &red_quarter(), 0, true);
        assert_eq!(hr, S_OK);
        let (_, w) = value(&ctx, &mut m, picture, "Picture_get_Width");
        let (_, h) = value(&ctx, &mut m, picture, "Picture_get_Height");
        assert_eq!((w, h), (176, 176), "100 units at 1440 a inch");
        let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
        let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
        let target = gdi::insert_bitmap(&ctx, Surface::new(48, 48, 24));
        gdi_call(&mut m, "SelectObject", &[dc, target]);
        let (w, h) = (i64::from(w), i64::from(h));
        let args = |x: i64, y: i64, cx: i64, cy: i64| [picture, u64::from(dc), x as u64, y as u64, cx as u64, cy as u64, 0, h as u64, w as u64, (-h) as u64, 0];
        assert_eq!(call(&ctx, &mut m, "Picture_Render", &args(4, 4, 40, 40)), S_OK);
        {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            assert_eq!((s.get(5, 5), s.get(22, 22), s.get(3, 3), s.get(26, 26), s.get(40, 10)), (Some(0xFF0000), Some(0xFF0000), Some(0), Some(0), Some(0)));
        }
        assert_eq!(gdi_call(&mut m, "GetMapMode", &[dc]), 1, "MM_TEXT again");
        assert_eq!(ctx.shared.borrow().gdi.dcs[&dc].attrs.viewport_org, (0, 0));
        // Through IPictureDisp too.
        call(&ctx, &mut m, "Picture_Release", &[picture]);
    }
}

/// Wine's 2 x 2 GIF with its black (index 0) transparent: a GIF89a
/// with a graphic control extension.
fn transparent_gif() -> Vec<u8> {
    let mut gif = GIF4.to_vec();
    gif[4] = b'9';
    let image = gif.split_off(25);
    gif.extend([0x21, 0xF9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00]);
    gif.extend(image);
    gif
}

#[test]
fn a_transparent_gif_renders_through_its_mask() {
    // Wine's test_himetric-era GIF: pixel (1, 0) black, transparent:
    // the background shows there; PICTURE_TRANSPARENT.
    for ptr in [4u32, 8] {
        let (ctx, mut m) = setup(ptr);
        let (hr, gif) = load(&ctx, &mut m, &transparent_gif(), 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, gif, "Picture_get_Attributes"), (S_OK, PICTURE_TRANSPARENT));
        let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
        let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
        let mut green = Surface::new(8, 8, 24);
        green.pixels.fill(0x00FF00);
        let target = gdi::insert_bitmap(&ctx, green);
        gdi_call(&mut m, "SelectObject", &[dc, target]);
        let (w, h) = (u64::from(himetric(2) as u32), himetric(2));
        let hr = call(&ctx, &mut m, "Picture_Render", &[gif, u64::from(dc), 0, 0, 8, 8, 0, h as u64, w, (-h) as u32 as u64, 0]);
        assert_eq!(hr, S_OK);
        {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            assert_eq!((s.get(1, 1), s.get(6, 1), s.get(1, 6), s.get(6, 6)), (Some(0xFF1AE5), Some(0x00FF00), Some(0xFFFFFF), Some(0x3962FC)));
        }
        // The handle is the picture as decoded; the masks go with it.
        let (_, handle) = value(&ctx, &mut m, gif, "Picture_get_Handle");
        let objects = ctx.shared.borrow().gdi.objects.len();
        call(&ctx, &mut m, "Picture_Release", &[gif]);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none());
        assert_eq!(ctx.shared.borrow().gdi.objects.len(), objects - 3, "the bitmap, its colours and mask");
        // No transparent colour: no mask, not transparent.
        let (_, plain) = load(&ctx, &mut m, &GIF4, 0, true);
        assert_eq!(value(&ctx, &mut m, plain, "Picture_get_Attributes"), (S_OK, 0));
        call(&ctx, &mut m, "Picture_Release", &[plain]);
    }
}
