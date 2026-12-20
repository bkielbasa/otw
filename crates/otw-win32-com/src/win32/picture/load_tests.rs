//! Tests of pictures loaded from files and streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use crate::win32::nt6::testing::{wide, Sparse};
use super::test_helpers::{APM, GIF4, IID, OUT, VALUE, bmp, call, emf, icon_file, load, setup, value};

#[test]
fn a_bitmap_file_loads_as_a_picture_with_its_handle_and_size() {
    let drive = crate::win32::crt::TestDir::drive("picture").kept();
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::write(drive.join("wizard.bmp"), bmp()).unwrap();
    for ptr_size in [4, 8] {
        let (ctx, mut memory) = setup(ptr_size);
        let (path, iid, out) = (0x1000u64, 0x1200u64, 0x1300u64);
        memory.write_bytes(path as u32, &wide("C:\\wizard.bmp"));
        memory.write_bytes(iid as u32, &IID_IPICTURE);
        assert_eq!(call(&ctx, &mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), S_OK);
        let picture = memory.read_ptr(out as u32).unwrap();
        assert_ne!(picture, 0);
        // get_Handle: a bitmap GetObject and GetDIBits can read.
        let value = 0x1400;
        assert_eq!(call(&ctx, &mut memory, "Picture_get_Handle", &[picture, value]), S_OK);
        let handle = memory.read_u32(value as u32).unwrap();
        let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().expect("a bitmap");
        assert_eq!((surface.width, surface.height), (2, 1));
        assert_eq!((surface.get(0, 0), surface.get(1, 0)), (Some(0xFF0000), Some(0x00FF00)));
        if ptr_size == 4 {
            stretch_as_mozilla_does(&ctx, &mut memory, handle);
        }
        assert_eq!(call(&ctx, &mut memory, "Picture_get_Type", &[picture, value]), S_OK);
        assert_eq!(memory.read_bytes(value as u32, 2).unwrap(), [1, 0]);
        assert_eq!(call(&ctx, &mut memory, "Picture_get_Width", &[picture, value]), S_OK);
        assert_eq!(memory.read_u32(value as u32), Some(53)); // 2 pixels in HIMETRIC: MulDiv(2, 2540, 96)
        // The last Release frees the bitmap with the picture.
        assert_eq!(call(&ctx, &mut memory, "Picture_AddRef", &[picture]), 2);
        assert_eq!(call(&ctx, &mut memory, "Picture_Release", &[picture]), 1);
        assert_eq!(call(&ctx, &mut memory, "Picture_Release", &[picture]), 0);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none());
        // A file that is not there, or not a picture.
        memory.write_bytes(path as u32, &wide("C:\\none.bmp"));
        assert_eq!(call(&ctx, &mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), CTL_E_PATHFILEACCESSERROR);
        assert_eq!(memory.read_ptr(out as u32), Some(0));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&drive);
}

/// What Mozilla's `SetStretchedImageOLE` does with the picture's
/// bitmap: its size from GetObject, its pixels from GetDIBits (the
/// header first), stretched with StretchDIBits into a bitmap of the
/// control's size.
fn stretch_as_mozilla_does(ctx: &ApiContext, memory: &mut Sparse, picture: u32) {
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value;
    let (bitmap, info, bits) = (0x2000, 0x2100, 0x2200);
    assert_eq!(call(memory, "GetObjectA", &[picture, 24, bitmap]), 24);
    assert_eq!((memory.read_u32(bitmap + 4), memory.read_u32(bitmap + 8)), (Some(2), Some(1)));
    let dc = call(memory, "CreateCompatibleDC", &[0]);
    // A colour bitmap, as CreateCompatibleBitmap of the screen's DC makes.
    let control = gdi::insert_bitmap(ctx, Surface::new(4, 2, 24));
    let previous = call(memory, "SelectObject", &[dc, control]);
    memory.write_bytes(info, &[0u8; 44]);
    memory.write_u32(info, 40);
    call(memory, "GetDIBits", &[dc, picture, 0, 0, 0, info, 0]);
    assert_eq!((memory.read_u32(info + 4), memory.read_u32(info + 8)), (Some(2), Some(1)));
    assert_ne!(call(memory, "GetDIBits", &[dc, picture, 0, 1, bits, info, 0]), 0);
    assert_ne!(call(memory, "StretchDIBits", &[dc, 0, 0, 4, 2, 0, 0, 2, 1, bits, info, 0, 0x00CC_0020]), 0);
    call(memory, "SelectObject", &[dc, previous]);
    let shared = ctx.shared.borrow();
    let stretched = shared.gdi.bitmap_surface(control).unwrap();
    assert_eq!((stretched.get(0, 0), stretched.get(1, 1), stretched.get(3, 0)), (Some(0xFF0000), Some(0xFF0000), Some(0x00FF00)));
}

/// Wine's plain metafile (MF_TEXTOUT_ON_PATH_BITS): Windows does not
/// load one without the placeable header.
const WMF: [u8; 50] = [
    0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x19, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x32, 0x0a, 0x16, 0x00, 0x0b, 0x00, 0x04, 0x00, 0x00,
    0x00, 0x54, 0x65, 0x73, 0x74, 0x03, 0x00, 0x05, 0x00, 0x08, 0x00, 0x0c, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
];

#[test]
fn a_picture_loads_from_a_stream_with_or_without_vb6_headers() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // A BMP, as it is and after one to three "lt\0\0" + length
        // headers (a VB6 form's .frx): a bitmap, 2 x 1.
        for headers in 0..4 {
            let mut bytes = Vec::new();
            for _ in 0..headers {
                bytes.extend(b"lt\0\0");
                bytes.extend((bmp().len() as u32).to_le_bytes());
            }
            bytes.extend(bmp());
            let (hr, picture) = load(&ctx, &mut m, &bytes, 0, true);
            assert_eq!(hr, S_OK, "{headers} headers");
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Width"), (S_OK, 53));
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Height"), (S_OK, 26));
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Attributes"), (S_OK, 0));
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_KeepOriginalFormat"), (S_OK, 0), "fRunmode TRUE");
            let (_, handle) = value(&ctx, &mut m, picture, "Picture_get_Handle");
            let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().unwrap();
            assert_eq!((surface.get(0, 0), surface.get(1, 0)), (Some(0xFF0000), Some(0x00FF00)));
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none(), "the picture owns it");
        }
        // VB6's empty picture: "lt\0\0" and 0, here 42 bytes into the
        // stream: PICTYPE_NONE, no handle.
        let mut bytes = vec![0u8; 42];
        bytes.extend(b"lt\0\0\0\0\0\0");
        bytes.resize(200, 0);
        let (hr, none) = load(&ctx, &mut m, &bytes, 42, false);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, none, "Picture_get_Type"), (S_OK, PICTYPE_NONE as u32));
        assert_eq!(value(&ctx, &mut m, none, "Picture_get_Handle"), (S_OK, 0));
        assert_eq!(value(&ctx, &mut m, none, "Picture_get_KeepOriginalFormat"), (S_OK, 1), "fRunmode FALSE");
        call(&ctx, &mut m, "Picture_Release", &[none]);
        // A GIF: its first frame, as a bitmap.
        let (hr, gif) = load(&ctx, &mut m, &GIF4, 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, gif, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
        let (_, handle) = value(&ctx, &mut m, gif, "Picture_get_Handle");
        let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().unwrap();
        assert_eq!(surface.pixels, [0xFF1AE5, 0, 0xFFFFFF, 0x3962FC]);
        call(&ctx, &mut m, "Picture_Release", &[gif]);
        // Not pictures Windows loads: a plain metafile, a PNG, nothing.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.resize(64, 0);
        for bytes in [&WMF[..], &png, b"BM"] {
            let (hr, picture) = load(&ctx, &mut m, bytes, 0, true);
            assert_eq!((hr, picture), (E_FAIL, 0), "{:x?}", &bytes[..2]);
        }
    }
}

#[test]
fn metafiles_and_icons_load_from_a_stream_as_windows_measures_them() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // Wine's test_apm: a Windows metafile, MulDiv(750, 2540, 1440)
        // x MulDiv(945, 2540, 1440) HIMETRIC; no palette.
        let (hr, apm) = load(&ctx, &mut m, &APM, 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Type"), (S_OK, PICTYPE_METAFILE as u32));
        assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Width"), (S_OK, 1323));
        assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Height"), (S_OK, 1667));
        assert_ne!(value(&ctx, &mut m, apm, "Picture_get_Handle").1, 0);
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[apm, VALUE]), E_FAIL);
        call(&ctx, &mut m, "Picture_Release", &[apm]);
        // Wine's test_enhmetafile: its frame's size, negative as it is.
        let (hr, emf) = load(&ctx, &mut m, &emf(), 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Type"), (S_OK, PICTYPE_ENHMETAFILE as u32));
        assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Width"), (S_OK, -25i32 as u32));
        assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Height"), (S_OK, -23i32 as u32));
        call(&ctx, &mut m, "Picture_Release", &[emf]);
        // An icon file: an icon of its image's size.
        let (hr, icon) = load(&ctx, &mut m, &icon_file(), 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Type"), (S_OK, PICTYPE_ICON as u32));
        assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Width"), (S_OK, 53));
        assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Attributes"), (S_OK, PICTURE_TRANSPARENT));
        // Its image: the four colours, top to bottom, all shown (DrawIconEx,
        // which renders it, is comctl32's, outside this crate:
        // an_icon_picture_renders_through_draw_icon_ex in the otw-vm
        // crate's src/leaves/tests.rs renders it).
        let (_, handle) = value(&ctx, &mut m, icon, "Picture_get_Handle");
        {
            let shared = ctx.shared.borrow();
            let image = &shared.gui.icons[&handle].large;
            assert_eq!((image.width, image.height), (2, 2));
            assert_eq!(image.pixels.iter().map(|p| p.map(|c| c & 0xFF_FFFF)).collect::<Vec<_>>(), [Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF)]);
        }
        call(&ctx, &mut m, "Picture_Release", &[icon]);
    }
}

/// An icon file of images (width, bits, colour 0xRRGGBB), square,
/// 32-bit or 4-bit (its colour the palette's second entry).
fn icons(images: &[(u8, u16, u32)]) -> Vec<u8> {
    let mut dibs = Vec::new();
    for &(size, bits, colour) in images {
        let n = u32::from(size);
        let mut dib = Vec::new();
        for v in [40, n, 2 * n] {
            dib.extend(v.to_le_bytes());
        }
        dib.extend(1u16.to_le_bytes());
        dib.extend(bits.to_le_bytes());
        dib.extend([0u8; 24]);
        let bgr = [colour as u8, (colour >> 8) as u8, (colour >> 16) as u8];
        let stride = (n * u32::from(bits)).div_ceil(32) * 4;
        if bits == 4 {
            dib.extend([0u8; 4]);
            dib.extend([bgr[0], bgr[1], bgr[2], 0]);
            dib.extend([0u8; 14 * 4]);
            for _ in 0..n {
                let mut row = vec![0x11u8; (n as usize).div_ceil(2)];
                row.resize(stride as usize, 0);
                dib.extend(row);
            }
        } else {
            for _ in 0..n * n {
                dib.extend([bgr[0], bgr[1], bgr[2], 0xFF]);
            }
        }
        dib.extend(vec![0u8; (n.div_ceil(32) * 4 * n) as usize]);
        dibs.push((size, bits, dib));
    }
    let mut file = vec![0, 0, 1, 0, images.len() as u8, 0];
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, bits, dib) in &dibs {
        file.extend([*size, *size, if *bits == 4 { 16 } else { 0 }, 0, 1, 0]);
        file.extend(bits.to_le_bytes());
        file.extend((dib.len() as u32).to_le_bytes());
        file.extend(offset.to_le_bytes());
        offset += dib.len() as u32;
    }
    for (_, _, dib) in dibs {
        file.extend(dib);
    }
    file
}

/// OleLoadPictureEx(stream, size, FALSE, IID_IPicture, cx, cy,
/// flags): the picture's size in pixels and its icon's first pixel.
fn load_ex(ctx: &ApiContext, m: &mut Sparse, bytes: &[u8], cx: u32, cy: u32, flags: u32) -> ((u32, u32), u32) {
    let stream = crate::win32::storage::stream_on_bytes(ctx, m, bytes.to_vec());
    m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
    let hr = call(ctx, m, "OleLoadPictureEx", &[u64::from(stream), bytes.len() as u64, 0, IID, u64::from(cx), u64::from(cy), u64::from(flags), OUT]);
    assert_eq!(hr, S_OK);
    let picture = m.read_ptr(OUT as u32).unwrap();
    let (_, handle) = value(ctx, m, picture, "Picture_get_Handle");
    let (_, width) = value(ctx, m, picture, "Picture_get_Width");
    let (_, height) = value(ctx, m, picture, "Picture_get_Height");
    let image = ctx.shared.borrow().gui.icons.get(&handle).unwrap().large.clone();
    call(ctx, m, "Picture_Release", &[picture]);
    assert_eq!((width, height), (himetric(image.width) as u32, himetric(image.height) as u32), "HIMETRIC of the size made");
    ((image.width as u32, image.height as u32), image.pixels[0].unwrap_or(0xDEAD) & 0xFF_FFFF)
}

#[test]
fn ole_load_picture_ex_makes_the_icon_of_the_size_and_colours_asked_for() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // 2 x 2 red; 4 x 4 green (32-bit); 4 x 4 blue (16 colours).
        let file = icons(&[(2, 32, 0xFF0000), (4, 32, 0x00FF00), (4, 4, 0x0000FF)]);
        assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, 0), ((4, 4), 0x00FF00), "LP_DEFAULT: the most colours");
        assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, 4), ((4, 4), 0x00FF00), "LP_COLOR");
        assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, LP_VGACOLOR), ((4, 4), 0x0000FF), "LP_VGACOLOR: the 16-colour one");
        assert_eq!(load_ex(&ctx, &mut m, &file, 2, 2, 0), ((2, 2), 0xFF0000), "the size nearest");
        assert_eq!(load_ex(&ctx, &mut m, &file, 3, 3, 0).0, (3, 3), "made the size asked for");
        assert_eq!(load_ex(&ctx, &mut m, &file, 0, 0, 0), ((32, 32), 0x00FF00), "no size: 32 x 32");
        assert_eq!(load_ex(&ctx, &mut m, &file, 2, 2, LP_MONOCHROME), ((2, 2), 0), "LP_MONOCHROME: red is nearer black");
        // Colours reduced to the 16 of the VGA palette.
        let odd = icons(&[(2, 32, 0x7F1010)]);
        assert_eq!(load_ex(&ctx, &mut m, &odd, 2, 2, LP_VGACOLOR).1, 0x800000);
        assert_eq!(load_ex(&ctx, &mut m, &odd, 2, 2, 0).1, 0x7F1010);
        // OleLoadPicture: the 32-wide image, else the first, as it is.
        let (hr, picture) = load(&ctx, &mut m, &file, 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Width"), (S_OK, himetric(2) as u32));
        call(&ctx, &mut m, "Picture_Release", &[picture]);
    }
}
