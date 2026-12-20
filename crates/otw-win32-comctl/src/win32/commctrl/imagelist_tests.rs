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
