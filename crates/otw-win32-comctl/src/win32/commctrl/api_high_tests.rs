//! COMCTL32's functions a 64-bit program passes its structures and outs
//! to (#2028): ImageList_GetIconSize, ImageList_GetImageInfo,
//! ImageList_DrawIndirect, GetWindowSubclass and CreateToolbarEx (its
//! TBBUTTONs, and HINST_COMMCTRL's standard bitmaps: -1 in all 64 bits)
//! read and write them where the program has them, above 4 GiB as
//! below; nothing lands in the low 64 KiB.
//!
//! x64 layouts relied on: IMAGEINFO (hbmImage 0, hbmMask 8, two ints,
//! rcImage 24; 40 bytes), IMAGELISTDRAWPARAMS (cbSize 0, himl 8, i 16,
//! hdcDst 24, x 32 ...), TBBUTTON (iBitmap 0, idCommand 4, fsState 8,
//! fsStyle 9, dwData 16, iString 24; 32 bytes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::bars_high_tests::{ints, low_and_high, structure};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemoryAt};

/// `name` as a 64-bit program calls it: the cut arguments, the whole ones
/// beside them.
fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let cut: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::with_whole(ctx, args, || super::dispatch(ctx, m, name, &cut).unwrap().value)
}

/// IImageList's methods hand the function that does their work the
/// program's own pointers (#2246): GetImageInfo's IMAGEINFO, Draw's
/// IMAGELISTDRAWPARAMS (one of no list: E_INVALIDARG).
#[test]
fn image_list_methods_take_their_structures_above_4_gib_whole() {
    let answers = low_and_high("Static", 0x5000_0000, (10, 10), |ctx, m, _, base| {
        let list = u64::from(call(ctx, m, "ImageList_Create", &[16, 16, 0x20, 1, 1]));
        let mut out = vec![i64::from(call(ctx, m, "OTW_IL_SetImageCount", &[list, 2]))];
        let info = structure(m, base, 40, &[(0, u64::MAX, 8)]);
        out.push(i64::from(call(ctx, m, "OTW_IL_GetImageInfo", &[list, 1, info])));
        out.push(i64::from(m.read_u64_at(info).unwrap() == u64::MAX));
        out.extend(ints(m, info + 24, 4).into_iter().map(i64::from));
        let params = structure(m, base + 0x100, 88, &[(0, 88, 4), (8, 0x1234, 8), (16, 0, 4)]);
        out.push(i64::from(call(ctx, m, "OTW_IL_Draw", &[list, params])));
        out
    });
    assert_eq!(answers[..3], [0, 0, 0], "S_OK twice, the bitmap written");
    assert_eq!((answers[5] - answers[3], answers[6] - answers[4]), (16, 16), "rcImage: {answers:?}");
}

#[test]
fn image_list_outs_and_draw_parameters_above_4_gib_are_whole() {
    let answers = low_and_high("Static", 0x5000_0000, (10, 10), |ctx, m, _, base| {
        let list = call(ctx, m, "ImageList_Create", &[16, 16, 0x20, 1, 1]);
        assert_ne!(list, 0);
        let mut out = vec![i64::from(call(ctx, m, "ImageList_SetImageCount", &[u64::from(list), 2]))];
        let (cx, cy) = (structure(m, base, 4, &[]), structure(m, base + 8, 4, &[]));
        out.push(i64::from(call(ctx, m, "ImageList_GetIconSize", &[u64::from(list), cx, cy])));
        out.extend([ints(m, cx, 1)[0], ints(m, cy, 1)[0]].map(i64::from));
        let info = structure(m, base + 0x20, 40, &[(0, u64::MAX, 8)]);
        out.push(i64::from(call(ctx, m, "ImageList_GetImageInfo", &[u64::from(list), 1, info])));
        out.push(m.read_u64_at(info).unwrap() as i64);
        out.extend(ints(m, info + 24, 4).into_iter().map(i64::from));
        // IMAGELISTDRAWPARAMS of no list: read whole, nothing drawn.
        let params = structure(m, base + 0x100, 88, &[(0, 88, 4), (8, 0x1234, 8), (16, 0, 4)]);
        out.push(i64::from(call(ctx, m, "ImageList_DrawIndirect", &[params])));
        out
    });
    assert_eq!(answers, [1, 1, 16, 16, 1, 0, 0, 16, 16, 32, 0], "SetImageCount, GetIconSize, GetImageInfo of image 1, DrawIndirect");
}

#[test]
fn get_window_subclass_writes_its_reference_data_above_4_gib_whole() {
    let answers = low_and_high("Static", 0x5000_0000, (10, 10), |ctx, m, hwnd, base| {
        let (proc, data) = (0x7000_1000u64, 0xDEAD_BEEF_0000_1234u64);
        let mut out = vec![i64::from(call(ctx, m, "SetWindowSubclass", &[u64::from(hwnd), proc, 5, data]))];
        let at = structure(m, base, 8, &[]);
        out.push(i64::from(call(ctx, m, "GetWindowSubclass", &[u64::from(hwnd), proc, 5, at])));
        out.push(m.read_u64_at(at).unwrap() as i64);
        out
    });
    assert_eq!(answers, [1, 1, 0xDEAD_BEEF_0000_1234u64 as i64]);
}

/// #2365: (window, procedure, id, reference data), the id and the data
/// each by its place: an id that is the low half of the data (a small id
/// beside a pointer) was the data, and the subclass was not found again
/// under its id.
#[test]
fn a_subclass_id_is_not_its_reference_data_4_gib_above_it() {
    let answers = low_and_high("Static", 0x5000_0000, (10, 10), |ctx, m, hwnd, base| {
        let (proc, data) = (0x7000_1000u64, 0x1_0000_0005u64);
        let mut out = vec![i64::from(call(ctx, m, "SetWindowSubclass", &[u64::from(hwnd), proc, 5, data]))];
        let at = structure(m, base, 8, &[]);
        out.push(i64::from(call(ctx, m, "GetWindowSubclass", &[u64::from(hwnd), proc, 5, at])));
        out.push(m.read_u64_at(at).unwrap() as i64);
        out.push(i64::from(call(ctx, m, "RemoveWindowSubclass", &[u64::from(hwnd), proc, data])));
        out.push(i64::from(call(ctx, m, "RemoveWindowSubclass", &[u64::from(hwnd), proc, 5])));
        out
    });
    assert_eq!(answers, [1, 1, 0x1_0000_0005, 0, 1], "set, got with its data, not removed under the data, removed under its id");
}

/// A 64-bit process whose OTW procedures are at addresses of their own
/// (so CreateWindowExA finds ToolbarWindow32's), with a parent window.
fn process() -> (ApiContext, High) {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x100, class: "Frame".into(), wndproc: 0x0040_1000, width: 400, height: 300, visible: true, ..Default::default() });
    }
    (ctx, High::new())
}

#[test]
fn create_toolbar_ex_takes_its_buttons_and_hinst_commctrl_whole() {
    let run = |base: u64| {
        let (ctx, mut m) = process();
        let (ctx, m) = (&ctx, &mut m);
        // Two TBBUTTONs (commands 7 and 8, TBSTATE_ENABLED, dwData whole).
        let buttons = structure(m, base, 64, &[(4, 7, 4), (8, 4, 1), (16, 0x1111_2222_3333_4444, 8), (32, 1, 4), (36, 8, 4), (40, 4, 1)]);
        // CreateToolbarEx(parent, WS_CHILD | WS_VISIBLE, id 3, 15 bitmaps,
        // HINST_COMMCTRL, IDB_STD_LARGE_COLOR, the buttons, 2, no button
        // or bitmap size, sizeof(TBBUTTON)).
        let toolbar = call(ctx, m, "CreateToolbarEx", &[0x100, 0x5000_0000, 3, 15, u64::MAX, 1, buttons, 2, 0, 0, 0, 0, 32]);
        assert_ne!(toolbar, 0);
        let send = |m: &mut High, msg: u32, wparam: u64, lparam: u64| super::bars_high_tests::send(ctx, m, super::toolbar_proc, toolbar, msg, wparam, lparam);
        let mut out = vec![i64::from(send(m, 0x418, 0, 0))];
        // TB_GETBUTTON 1, TB_GETBUTTONSIZE: the large standard images'.
        let got = structure(m, base + 0x100, 32, &[]);
        out.push(i64::from(send(m, 0x417, 0, got)));
        out.extend(ints(m, got, 2).into_iter().map(i64::from));
        out.push(m.read_u64_at(got + 16).unwrap() as i64);
        let size = send(m, 0x43A, 0, 0);
        out.extend([size & 0xFFFF, size >> 16].map(i64::from));
        if base >= super::bars_high_tests::HEAP {
            super::bars_high_tests::nothing_low(m);
        }
        out
    };
    let answers = run(super::bars_high_tests::HEAP);
    assert_eq!(answers, run(super::bars_high_tests::LOW), "above 4 GiB as below");
    assert_eq!(answers[..5], [2, 1, 0, 7, 0x1111_2222_3333_4444], "TB_BUTTONCOUNT, TB_GETBUTTON 0: iBitmap, idCommand, dwData");
    assert_eq!(answers[5..], [31, 30], "HINST_COMMCTRL's large images: buttons 31 x 30");
}
