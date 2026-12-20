//! Tests of pictures made from handles and of the method tables.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use super::test_helpers::{DESC, IID, VALUE, call, create, pictdesc, setup, u32_at};

#[test]
fn a_bitmap_picture_tells_its_handle_type_and_size_in_himetric() {
    // VLC's axvlc.dll: its logo bitmap, PICTYPE_BITMAP, owned (#612).
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        let bitmap = gdi::insert_bitmap(&ctx, Surface::new(32, 16, 24));
        pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0x77, (0, 0));
        let (hr, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        assert_eq!(hr, S_OK);
        assert_ne!(picture, 0);
        assert_eq!(call(&ctx, &mut m, "Picture_get_Handle", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), bitmap);
        m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
        assert_eq!(call(&ctx, &mut m, "Picture_get_Type", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0xFFFF_0001, "a SHORT: two bytes written");
        // 32 x 16 pixels at 96 dpi: MulDiv(32, 2540, 96) = 847, 423.
        assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 847);
        assert_eq!(call(&ctx, &mut m, "Picture_get_Height", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 423);
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0x77);
        assert_eq!(call(&ctx, &mut m, "Picture_get_Attributes", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0);
        assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[picture, 0]), E_POINTER);
        // Not owned: the bitmap stays when the picture goes.
        assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_some());
        // Owned: deleted with it.
        let (hr, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
        assert_eq!(hr, S_OK);
        assert_eq!(call(&ctx, &mut m, "Picture_AddRef", &[picture]), 2);
        assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 1);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_some());
        assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_none());
    }
}

#[test]
fn icons_metafiles_and_empty_pictures_as_windows_makes_them() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // An icon: its image's size, transparent.
        let image = |size: i32| crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
        ctx.shared.borrow_mut().gui.icons.insert(0x0050_0010, crate::win32::icon::Icon { large: image(32), small: image(16) });
        pictdesc(&mut m, PICTYPE_ICON, 0x0050_0010, 0, (0, 0));
        let (hr, icon) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        assert_eq!(hr, S_OK);
        for (method, value) in [("Picture_get_Type", PICTYPE_ICON as u32 | 0xFFFF_0000), ("Picture_get_Width", 847), ("Picture_get_Height", 847), ("Picture_get_Attributes", PICTURE_TRANSPARENT), ("Picture_get_Handle", 0x0050_0010)] {
            m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
            assert_eq!(call(&ctx, &mut m, method, &[icon, VALUE]), S_OK, "{method}");
            assert_eq!(u32_at(&mut m, VALUE), value, "{method}");
        }
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[icon, VALUE]), E_NOTIMPL);
        call(&ctx, &mut m, "Picture_Release", &[icon]);
        // A Windows metafile: the extents given, scalable.
        pictdesc(&mut m, PICTYPE_METAFILE, 0x99, 0, (2000, 1000));
        let (hr, meta) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        assert_eq!(hr, S_OK);
        for (method, value) in [("Picture_get_Width", 2000), ("Picture_get_Height", 1000), ("Picture_get_Attributes", PICTURE_SCALABLE | PICTURE_TRANSPARENT)] {
            assert_eq!(call(&ctx, &mut m, method, &[meta, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), value, "{method}");
        }
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[meta, VALUE]), E_FAIL);
        // PICTYPE_NONE: nothing, sized 0.
        pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
        let (hr, none) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        assert_eq!(hr, S_OK);
        assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[none, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0);
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[none, VALUE]), S_FALSE);
        // No description: an uninitialized picture.
        let (hr, empty) = create(&ctx, &mut m, 0, IID_IPICTURE, false);
        assert_eq!(hr, S_OK);
        m.write_u32(VALUE as u32, 0x1234).unwrap();
        assert_eq!(call(&ctx, &mut m, "Picture_get_Type", &[empty, VALUE]), S_OK);
        assert_eq!(m.read_bytes(VALUE as u32, 2).unwrap(), [0xFF, 0xFF], "PICTYPE_UNINITIALIZED");
        assert_eq!(call(&ctx, &mut m, "Picture_get_Handle", &[empty, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0);
        // PICTYPE_UNINITIALIZED given, or no such type: E_UNEXPECTED,
        // nothing made. No place for it: E_POINTER.
        for kind in [PICTYPE_UNINITIALIZED, 7] {
            pictdesc(&mut m, kind, 0x99, 0, (0, 0));
            assert_eq!(create(&ctx, &mut m, DESC, IID_IPICTURE, false), (E_UNEXPECTED, 0));
        }
        assert_eq!(call(&ctx, &mut m, "OleCreatePictureIndirect", &[0, IID, 0, 0]), E_POINTER);
        // An interface it does not have.
        pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
        assert_eq!(create(&ctx, &mut m, DESC, [0x42; 16], false), (E_NOINTERFACE, 0));
    }
}

#[test]
fn himetric_rounds_as_muldiv() {
    assert_eq!((himetric(1), himetric(2), himetric(16), himetric(32), himetric(96)), (26, 53, 423, 847, 2540));
    assert_eq!((mul_div(-5, 1, 2), mul_div(5, 1, -2), mul_div(1, 1, 0)), (-3, -3, -1));
}

#[test]
fn every_method_has_an_argument_count() {
    for name in METHODS.iter().chain(DISP_METHODS) {
        assert!(arg_count(name).is_some(), "{name}");
    }
    assert_eq!((METHODS.len(), DISP_METHODS.len()), (17, 7));
    assert_eq!((arg_count("Picture_Render"), arg_count("PictureDisp_Invoke"), arg_count("OleCreatePictureIndirect")), (Some(11), Some(9), Some(4)));
    assert_eq!((ordinal_name(419), ordinal_name(424)), (Some("OleCreatePictureIndirect"), Some("OleLoadPicturePath")));
    assert_eq!((ordinal_name(418), ordinal_name(401)), (Some("OleLoadPicture"), Some("OleLoadPictureEx")));
    assert_eq!((arg_count("OleLoadPicture"), arg_count("OleLoadPictureEx")), (Some(5), Some(8)));
}

#[test]
fn the_new_interfaces_methods_have_argument_counts() {
    for name in PERSIST_METHODS.iter().chain(CPC_METHODS).chain(CP_METHODS) {
        assert!(arg_count(name).is_some(), "{name}");
    }
    assert_eq!((arg_count("PicturePersist_Save"), arg_count("PicturePersist_IsDirty"), arg_count("PictureCP_Advise"), arg_count("PictureCP_Unadvise")), (Some(3), Some(1), Some(3), Some(2)));
    assert_eq!(arg_count("PictureCP_Bogus"), None);
}
