//! Tests of IPictureDisp.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use crate::win32::nt6::testing::{wide, Sparse};
use super::test_helpers::{DESC, IID, OUT, VALUE, call, create, pictdesc, setup, u32_at};

#[test]
fn ipicturedisp_is_the_same_picture_seen_through_idispatch() {
    for ptr in [4u32, 8] {
        let (ctx, mut m) = setup(ptr);
        let mut grey = Surface::new(96, 48, 24);
        for y in 0..48 {
            for x in 0..96 {
                grey.put(x, y, 0x808080);
            }
        }
        let bitmap = gdi::insert_bitmap(&ctx, grey);
        pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
        let (hr, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
        assert_eq!(hr, S_OK);
        // Its other interface: QueryInterface both ways, one object.
        m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
        assert_eq!(call(&ctx, &mut m, "PictureDisp_QueryInterface", &[disp, IID, OUT]), S_OK);
        let picture = m.read_ptr(OUT as u32).unwrap();
        assert_eq!(disp, picture + u64::from(ptr));
        m.write_bytes(IID as u32, &IID_IDISPATCH).unwrap();
        assert_eq!(call(&ctx, &mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
        assert_eq!(m.read_ptr(OUT as u32), Some(disp));
        assert_eq!(call(&ctx, &mut m, "PictureDisp_Release", &[disp]), 2);
        assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 1);
        // Names: stdole's DISPIDs, case aside; Render's parameters.
        let (names, ids) = (0x2000u64, 0x2100u64);
        let mut at = 0x2200u32;
        let mut ask = |m: &mut Sparse, list: &[&str]| {
            for (n, name) in list.iter().enumerate() {
                m.write_bytes(at, &wide(name)).unwrap();
                m.write_ptr(names as u32 + n as u32 * ptr, u64::from(at)).unwrap();
                at += 64;
            }
            call(&ctx, m, "PictureDisp_GetIDsOfNames", &[disp, 0, names, list.len() as u64, 0x409, ids])
        };
        assert_eq!(ask(&mut m, &["width"]), S_OK);
        assert_eq!(u32_at(&mut m, ids), DISPID_PICT_WIDTH as u32);
        assert_eq!(ask(&mut m, &["Render", "ySrc"]), S_OK);
        assert_eq!((u32_at(&mut m, ids), u32_at(&mut m, ids + 4)), (6, 6));
        assert_eq!(ask(&mut m, &["Picture"]), DISP_E_UNKNOWNNAME);
        assert_eq!(u32_at(&mut m, ids), u32::MAX);
        // Invoke: the properties, as VARIANTs (Type a VT_I2, the rest
        // VT_I4).
        let variant = if ptr == 8 { 24u64 } else { 16 };
        let (params, args, result) = (0x3000u64, 0x3100u64, 0x3800u64);
        let set_params = |m: &mut Sparse, values: &[i32]| {
            for (n, value) in values.iter().enumerate() {
                let at = (args + n as u64 * variant) as u32;
                m.write_bytes(at, &vec![0u8; variant as usize]).unwrap();
                m.write_bytes(at, &VT_I4.to_le_bytes()).unwrap();
                m.write_u32(at + 8, *value as u32).unwrap();
            }
            m.write_ptr(params as u32, args).unwrap();
            m.write_ptr(params as u32 + ptr, 0).unwrap();
            m.write_u32(params as u32 + 2 * ptr, values.len() as u32).unwrap();
            m.write_u32(params as u32 + 2 * ptr + 4, 0).unwrap();
        };
        let invoke = |m: &mut Sparse, id: i32, flags: u64, result: u64| call(&ctx, m, "PictureDisp_Invoke", &[disp, id as u32 as u64, 0, 0x409, flags, params, result, 0, 0]);
        let got = |m: &mut Sparse| {
            let b = m.read_bytes(result as u32, 16).unwrap();
            (u16::from_le_bytes([b[0], b[1]]), i64::from_le_bytes(b[8..16].try_into().unwrap()))
        };
        set_params(&mut m, &[]);
        assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 2, result), S_OK);
        assert_eq!(got(&mut m), (VT_I4, 2540));
        assert_eq!(invoke(&mut m, DISPID_PICT_HEIGHT, 2, result), S_OK);
        assert_eq!(got(&mut m), (VT_I4, 1270));
        assert_eq!(invoke(&mut m, DISPID_PICT_TYPE, 2, result), S_OK);
        assert_eq!(got(&mut m), (VT_I2, 1));
        assert_eq!(invoke(&mut m, DISPID_PICT_HANDLE, 2, result), S_OK);
        assert_eq!(got(&mut m), (VT_I4, i64::from(bitmap)));
        // No place for a property's value; a member it does not have;
        // an interface other than IID_NULL.
        assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 2, 0), DISP_E_PARAMNOTOPTIONAL);
        assert_eq!(invoke(&mut m, 99, 2, result), DISP_E_MEMBERNOTFOUND);
        assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 4, result), DISP_E_MEMBERNOTFOUND, "Width cannot be put");
        m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
        assert_eq!(call(&ctx, &mut m, "PictureDisp_Invoke", &[disp, 4, IID, 0x409, 2, params, result, 0, 0]), DISP_E_UNKNOWNINTERFACE);
        // hPal put: one argument.
        set_params(&mut m, &[0x55]);
        assert_eq!(invoke(&mut m, DISPID_PICT_HPAL, 4, 0), S_OK);
        assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[picture, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 0x55);
        // Render through Invoke: ten arguments, last to first (the
        // picture is all grey; the DC's bitmap black).
        let dc = gdi::dispatch(&ctx, &mut m, &ImportName::ByName("CreateCompatibleDC".into()), &[0]).unwrap().value;
        let target = gdi::insert_bitmap(&ctx, Surface::new(8, 8, 24));
        gdi::dispatch(&ctx, &mut m, &ImportName::ByName("SelectObject".into()), &[dc, target]).unwrap();
        set_params(&mut m, &[0, -1270, 2540, 1270, 0, 4, 4, 1, 1, dc as i32]);
        assert_eq!(invoke(&mut m, DISPID_PICT_RENDER, 1, 0), S_OK);
        {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            assert_eq!((s.get(0, 0), s.get(1, 1), s.get(4, 4), s.get(5, 5)), (Some(0), Some(0x808080), Some(0x808080), Some(0)));
        }
        set_params(&mut m, &[0, 0]);
        assert_eq!(invoke(&mut m, DISPID_PICT_RENDER, 1, 0), DISP_E_BADPARAMCOUNT);
        assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfoCount", &[disp, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 1, "stdole's description");
        assert_eq!(call(&ctx, &mut m, "PictureDisp_Release", &[disp]), 0);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_none(), "owned");
    }
}

#[test]
fn ipicturedisp_describes_itself_with_stdoles_picture() {
    // GetTypeInfo(0): stdole2's dispinterface Picture (IPictureDisp's
    // IID), its five properties and Render; another index:
    // DISP_E_BADINDEX.
    for ptr in [4u32, 8] {
        let (ctx, mut m) = setup(ptr);
        pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
        let (_, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
        assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 1, 0, OUT]), DISP_E_BADINDEX);
        assert_eq!(m.read_ptr(OUT as u32), Some(0));
        assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 0, 0x409, OUT]), S_OK);
        let info = m.read_ptr(OUT as u32).unwrap();
        assert_ne!(info, 0);
        let typeinfo = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::nt6::typeinfo::call(&ctx, m, name, args).unwrap();
        assert_eq!(typeinfo(&mut m, "TypeInfo_GetTypeAttr", &[info, VALUE]), S_OK);
        let attr = m.read_ptr(VALUE as u32).unwrap() as u32;
        assert_eq!(m.read_bytes(attr, 16).unwrap(), IID_IPICTUREDISP);
        let kind_at = if ptr == 8 { 44 } else { 40 };
        assert_eq!(m.read_u32(attr + kind_at), Some(4), "TKIND_DISPATCH");
        assert_eq!(m.read_bytes(attr + kind_at + 4, 4).unwrap(), [1, 0, 5, 0], "one function, five properties");
        // Names to DISPIDs, as a script host asks.
        m.write_bytes(0x5100, &wide("Height")).unwrap();
        m.write_ptr(0x5200, 0x5100).unwrap();
        assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
        assert_eq!(m.read_u32(0x5300), Some(5));
        m.write_bytes(0x5100, &wide("render")).unwrap();
        assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
        assert_eq!(m.read_u32(0x5300), Some(6));
        typeinfo(&mut m, "TypeInfo_ReleaseTypeAttr", &[info, u64::from(attr)]);
        typeinfo(&mut m, "TypeInfo_Release", &[info]);
        call(&ctx, &mut m, "PictureDisp_Release", &[disp]);
    }
}

/// What OLEPIC.EXE printed of IPictureDisp's type (#625, #893):
/// "Picture, kind 4, 1 functions, 5 properties, Width 4,
/// IID_IPictureDisp yes" (the kind, counts and IID are
/// ipicturedisp_describes_itself_with_stdoles_picture's).
#[test]
fn stdoles_picture_is_named_picture_and_its_width_is_dispid_4() {
    for ptr in [4u32, 8] {
        let (ctx, mut m) = setup(ptr);
        pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
        let (_, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
        m.write_u32(VALUE as u32, 7).unwrap();
        assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfoCount", &[disp, VALUE]), S_OK);
        assert_eq!(u32_at(&mut m, VALUE), 1);
        assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 0, 0x400, OUT]), S_OK);
        let info = m.read_ptr(OUT as u32).unwrap();
        let typeinfo = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::nt6::typeinfo::call(&ctx, m, name, args).unwrap();
        // MEMBERID_NIL: the type's own name.
        assert_eq!(typeinfo(&mut m, "TypeInfo_GetDocumentation", &[info, u64::from(u32::MAX), 0x5400, 0, 0, 0]), S_OK);
        let name = m.read_ptr(0x5400).unwrap() as u32;
        assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, name), "Picture");
        m.write_bytes(0x5100, &wide("Width")).unwrap();
        m.write_ptr(0x5200, 0x5100).unwrap();
        assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
        assert_eq!(m.read_u32(0x5300), Some(4), "DISPID_PICT_WIDTH");
        typeinfo(&mut m, "TypeInfo_Release", &[info]);
        call(&ctx, &mut m, "PictureDisp_Release", &[disp]);
    }
}
