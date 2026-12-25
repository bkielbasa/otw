//! Tests of image lists and the icon functions they build on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn get_icon_info_gives_the_icons_own_bitmaps_where_the_process_looks() {
    // A 64-bit program: ICONINFO's bitmaps at 16 and 24 (they were
    // written at 12 and 16, and the colour bitmap read as none); the
    // large image's size, not the small one's (#523).
    use crate::win32::icon::{Icon, IconImage};
    let image = |side: i32| IconImage { width: side, height: side, pixels: vec![Some(0x123456); (side * side) as usize] };
    for ptr in [8u32, 4] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let icon = 0x0050_0123;
        ctx.shared.borrow_mut().gui.icons.insert(icon, Icon { large: image(32), small: image(16) });
        assert_eq!(dispatch(&ctx, &mut memory, "GetIconInfo", &[icon, 0x5000]).unwrap().value, 1);
        assert_eq!((memory.read_u32(0x5000), memory.read_u32(0x5004), memory.read_u32(0x5008)), (Some(1), Some(16), Some(16)));
        let (mask, colour) = if ptr == 8 { (0x5010, 0x5018) } else { (0x500C, 0x5010) };
        let colour = memory.read_u32(colour).unwrap();
        assert_ne!(memory.read_u32(mask), Some(0));
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(colour).expect("the colour bitmap");
        assert_eq!((surface.width, surface.height), (32, 32), "{ptr}-byte pointers");
    }
}

/// #845, the MIRROR guest's "leftovers" (run 50496433591, comctl32
/// 5): an image list made with ILC_MIRROR draws its images as they
/// are on a mirrored DC (RGBK at 186..189 of a DC 200 wide), one
/// without it reflected (KBGR); ILD_MIRROR changes neither.
#[test]
fn an_ilc_mirror_lists_images_are_not_reflected_on_a_mirrored_dc() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(&mut memory, "CreateBitmap", &[200, 60, 1, 32, 0]);
    gdi(&mut memory, "SelectObject", &[dc, bitmap]);
    let (r, g, b, k) = (0xFF_0000, 0x00_FF00, 0x00_00FF, 0);
    for (flags, ild, mirrored, want) in [
        (0x20u32, 0u32, false, [r, g, b, k]),
        (0x20, 0, true, [k, b, g, r]),
        (0x20, 0x2000, true, [k, b, g, r]),
        (0x20 | ILC_MIRROR, 0, false, [r, g, b, k]),
        (0x20 | ILC_MIRROR, 0, true, [r, g, b, k]),
        (0x20 | ILC_MIRROR, 0x2000, true, [r, g, b, k]),
    ] {
        let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[4, 1, flags, 1, 1]).unwrap().value;
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list).unwrap().push(vec![IconImage { width: 4, height: 1, pixels: vec![Some(r), Some(g), Some(b), Some(k)] }]);
        gdi(&mut memory, "PatBlt", &[dc, 0, 0, 200, 60, 0x00FF_0062]);
        gdi(&mut memory, "SetLayout", &[dc, u32::from(mirrored)]);
        assert_eq!(dispatch(&ctx, &mut memory, "ImageList_Draw", &[list, 0, dc, 10, 50, ild]).unwrap().value, 1);
        let x = if mirrored { 186 } else { 10 };
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        let got: Vec<u32> = (x..x + 4).map(|x| surface.get(x, 50).unwrap() & 0xFF_FFFF).collect();
        assert_eq!(got, want, "flags {flags:x}, ILD {ild:x}, mirrored {mirrored}");
    }
}

/// #1880 (scripts/windows-oracle/winscp1878.c's mask1880 lines, Server
/// 2025 and 2022, x86 and x64): ILD_MASK draws a list's mask as SRCAND
/// does, black where the image shows, the DC kept where it is
/// see-through, into a colour or a monochrome bitmap; a list without
/// ILC_MASK draws its image. The Delphi VCL copies an image so (an
/// ILD_NORMAL draw for its colours, an ILD_MASK one into a monochrome
/// bitmap for its mask, then ImageList_Add of the two): WinSCP's Login
/// button image, drawn whole into the monochrome bitmap, kept only its
/// darkest pixels, a green square's outline.
#[test]
fn ild_mask_draws_a_lists_mask_as_srcand() {
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
        let colour = gdi(&mut memory, "CreateBitmap", &[3, 1, 1, 32, 0]);
        let mono = gdi(&mut memory, "CreateBitmap", &[3, 1, 1, 1, 0]);
        const WHITENESS: u32 = 0x00FF_0062;
        const BLACKNESS: u32 = 0x0000_0042;
        const ILD_MASK: u32 = 0x10;
        // A see-through pixel, a green one, a white one.
        let pixels = vec![None, Some(0x00_FF00), Some(0xFF_FFFF)];
        for (flags, ex) in [(0x21u32, false), (0x21, true), (0x20, false)] {
            let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[3, 1, flags, 1, 1]).unwrap().value;
            ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list).unwrap().push(vec![IconImage { width: 3, height: 1, pixels: pixels.clone() }]);
            for (bitmap, fill, want) in [
                (colour, WHITENESS, if flags & 1 != 0 { [0xFF_FFFF, 0, 0] } else { [0xFF_FFFF, 0x00_FF00, 0xFF_FFFF] }),
                (colour, BLACKNESS, if flags & 1 != 0 { [0, 0, 0] } else { [0, 0x00_FF00, 0xFF_FFFF] }),
                (mono, WHITENESS, [0xFF_FFFF, 0, 0]),
            ] {
                // (A colour image into a monochrome bitmap is GDI's
                // conversion, not this.)
                if bitmap == mono && flags & 1 == 0 {
                    continue;
                }
                gdi(&mut memory, "SelectObject", &[dc, bitmap]);
                gdi(&mut memory, "PatBlt", &[dc, 0, 0, 3, 1, fill]);
                let drew = if ex {
                    dispatch(&ctx, &mut memory, "ImageList_DrawEx", &[list, 0, dc, 0, 0, 0, 0, CLR_NONE, CLR_DEFAULT, ILD_MASK])
                } else {
                    dispatch(&ctx, &mut memory, "ImageList_Draw", &[list, 0, dc, 0, 0, ILD_MASK])
                };
                assert_eq!(drew.unwrap().value, 1);
                let got: Vec<u32> = (0..3).map(|x| gdi(&mut memory, "GetPixel", &[dc, x, 0]) & 0xFF_FFFF).collect();
                // (GetPixel answers COLORREFs: white and black read the same.)
                let want: Vec<u32> = want.iter().map(|&rgb| crate::win32::gfx::rgb_to_colorref(rgb)).collect();
                assert_eq!(got, want, "{ptr}-byte pointers, flags {flags:#x}, DrawEx {ex}, bitmap {bitmap:#x}, fill {fill:#x}");
            }
        }
    }
}

#[test]
fn bitmaps_split_into_images() {
    let list = ImageList { width: 2, height: 1, ..ImageList::default() };
    let mut strip = Surface::new(4, 1, 24);
    strip.pixels = vec![0xC0C0C0, 0x112233, 0x445566, 0xC0C0C0];
    let images = split(&list, &strip, None, Some(0xC0C0C0));
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].pixels, vec![None, Some(0x112233)]);
    assert_eq!(images[1].pixels, vec![Some(0x445566), None]);
}

#[test]
fn image_lists_hold_no_more_than_their_budget() {
    // #350: ImageList_SetImageCount(4 Gi), and images of 64 Ki a side.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, name, args).unwrap().value;
    assert_eq!(call("ImageList_Create", &[0x1_0000, 0x1_0000, 0, 1, 1]), 0);
    let list = call("ImageList_Create", &[16, 16, 0, 1, 1]);
    assert_ne!(list, 0);
    assert_eq!(call("ImageList_SetImageCount", &[list, u32::MAX]), 0);
    assert_eq!(call("ImageList_GetImageCount", &[list]), 0);
    assert_eq!(call("ImageList_SetImageCount", &[list, 3]), 1);
    assert_eq!(call("ImageList_GetImageCount", &[list]), 3);
    assert!(images_fit(256, 256, 256) && !images_fit(256, 256, 257));
}

#[test]
fn image_list_load_image_cuts_a_bitmap_into_images_as_wide_as_asked() {
    // ImageList_LoadImageW's bitmap (WinSCP's toolbars, #1850): images
    // `cx` wide and as high as the bitmap; CLR_DEFAULT keys on the top
    // left pixel, CLR_NONE keeps every pixel, another colour keys on it.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let (key, a, b) = (0xFF00FFu32, 0x112233u32, 0x445566u32);
    let row = [key, a, b, key, a, b];
    let bits: Vec<u8> = row.iter().chain(row.iter()).flat_map(|p| p.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x1000, &bits);
    let bitmap = crate::win32::dispatch_with_memory(&ctx, &mut memory, "GDI32.dll", &ImportName::ByName("CreateBitmap".into()), &[6, 2, 1, 32, 0x1000], 0)
        .unwrap()
        .value;
    let pixel = gdi::bitmap_pixels(&ctx, &mut memory, bitmap).unwrap().get(0, 0).unwrap();
    let images = |list: u32| ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height, l.images.clone())).unwrap();
    let (w, h, made) = images(list_of_bitmap(&ctx, &mut memory, bitmap, 2, 4, CLR_DEFAULT));
    assert_eq!((w, h, made.len()), (2, 2, 3));
    assert_eq!(made[0].pixels[0], None, "the top left pixel's colour is see-through");
    assert!(made[0].pixels[1].is_some());
    assert_eq!(made[1].pixels[1], None);
    let (_, _, kept) = images(list_of_bitmap(&ctx, &mut memory, bitmap, 2, 4, CLR_NONE));
    assert_eq!(kept[0].pixels[0], Some(pixel), "CLR_NONE: no mask");
    let (_, _, third) = images(list_of_bitmap(&ctx, &mut memory, bitmap, 3, 4, CLR_NONE));
    assert_eq!(third.len(), 2, "6 pixels in images 3 wide");
    assert_eq!(list_of_bitmap(&ctx, &mut memory, 0x1234, 2, 4, CLR_NONE), 0, "no bitmap, no list");
    assert_eq!(arg_count("ImageList_LoadImageW"), Some(7));
    assert_eq!(arg_count("ImageList_LoadImageA"), Some(7));
}

#[test]
fn image_list_draw_indirect_draws_as_draw_ex_does() {
    // IMAGELISTDRAWPARAMS as WinSCP passes it (#1850): himl and hdcDst
    // pointer-sized, of a 32-bit and of a 64-bit program.
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&mut memory, "CreateBitmap", &[40, 20, 1, 32, 0]);
        gdi(&mut memory, "SelectObject", &[dc, bitmap]);
        let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[2, 1, 0x20, 1, 1]).unwrap().value;
        let (r, g) = (0xFF_0000, 0x00_FF00);
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list).unwrap().push(vec![IconImage { width: 2, height: 1, pixels: vec![Some(r), Some(g)] }]);
        let at = 0x800;
        let _ = memory.write_bytes(at, &[0; 96]);
        let (list_at, index_at, dc_at) = if ptr == 8 { (8, 16, 24) } else { (4, 8, 12) };
        let rest = dc_at + ptr;
        memory.write_u32(at, if ptr == 8 { 72 } else { 60 }).unwrap();
        memory.write_u32(at + list_at, list).unwrap();
        memory.write_u32(at + index_at, 0).unwrap();
        memory.write_u32(at + dc_at, dc).unwrap();
        memory.write_u32(at + rest, 7).unwrap();
        memory.write_u32(at + rest + 4, 9).unwrap();
        memory.write_u32(at + rest + 24, CLR_NONE).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "ImageList_DrawIndirect", &[at]).unwrap().value, 1);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        assert_eq!((surface.get(7, 9).unwrap() & 0xFF_FFFF, surface.get(8, 9).unwrap() & 0xFF_FFFF), (r, g), "{ptr}");
        drop(shared);
        assert_eq!(dispatch(&ctx, &mut memory, "ImageList_DrawIndirect", &[0]).unwrap().value, 0, "no parameters");
        memory.write_u32(at + index_at, 5).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "ImageList_DrawIndirect", &[at]).unwrap().value, 0, "no such image");
    }
}

#[test]
fn image_list_draw_indirect_with_ils_alpha_mixes_the_image_with_the_dc_at_frames_opacity() {
    // fState ILS_ALPHA, Frame 128 (#1907: how a disabled button draws its
    // one image; split1867.c round 3: red over #F9F9F9 is #FC7C7C, over
    // #CCCCCC #E66666), in a 32-bit and a 64-bit program's
    // IMAGELISTDRAWPARAMS. Without ILS_ALPHA, or in the shorter (pre-6)
    // structure, the image as it is. (comctl32 6, as split1867.c has it;
    // comctl32 5 leaves ILS_ALPHA out, il2105.c.)
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&mut memory, "CreateBitmap", &[4, 1, 1, 32, 0]);
        gdi(&mut memory, "SelectObject", &[dc, bitmap]);
        for (x, under) in [0xF9_F9F9, 0xCC_CCCC, 0xF9_F9F9, 0xF9_F9F9].into_iter().enumerate() {
            // (Grey: the same as a COLORREF.)
            gdi(&mut memory, "SetPixel", &[dc, x as u32, 0, under]);
        }
        let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[1, 1, 0x20, 1, 1]).unwrap().value;
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list).unwrap().push(vec![IconImage { width: 1, height: 1, pixels: vec![Some(0xFF_0000)] }]);
        let at = 0x800;
        let dc_at = if ptr == 8 { 24 } else { 12 };
        let rest = dc_at + ptr;
        let draw = |memory: &mut crate::win32::nt6::testing::Sparse, size: u32, x: u32, state: u32| {
            let _ = memory.write_bytes(at, &[0; 96]);
            memory.write_u32(at, size).unwrap();
            memory.write_u32(at + ptr, list).unwrap();
            memory.write_u32(at + dc_at, dc).unwrap();
            memory.write_u32(at + rest, x).unwrap();
            memory.write_u32(at + rest + 40, state).unwrap();
            memory.write_u32(at + rest + 44, 128).unwrap();
            assert_eq!(dispatch(&ctx, memory, "ImageList_DrawIndirect", &[at]).unwrap().value, 1);
        };
        let full = (rest + 52).next_multiple_of(ptr);
        draw(&mut memory, full, 0, 0x8);
        draw(&mut memory, full, 1, 0x8);
        draw(&mut memory, full, 2, 0);
        draw(&mut memory, rest + 40, 3, 0x8);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        let got: Vec<u32> = (0..4).map(|x| surface.get(x, 0).unwrap() & 0xFF_FFFF).collect();
        assert_eq!(got, [0xFC_7C7C, 0xE6_6666, 0xFF_0000, 0xFF_0000], "{ptr}-byte pointers");
    }
}
