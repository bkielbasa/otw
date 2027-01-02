//! A ComboBoxEx32's item -1 (the field's own) and items inserted without
//! images (#2855).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::View;

const ITEM: u32 = 0x2_0000;
const TEXT: u32 = 0x2_0100;

fn make_combo_ex(ptr: u32, style: u32) -> (ApiContext, Sparse, u32) {
    let ctx = super::super::tests::classes_ctx();
    let mut memory = Sparse::new(ptr);
    ctx.shared.borrow_mut().x64 = ptr == 8;
    let params = CreateParams { class: "ComboBoxEx32".into(), style: WS_VISIBLE | style, width: 220, height: 180, wide: true, ..Default::default() };
    let hwnd = user::create_window(&ctx, &mut memory, params);
    assert_ne!(hwnd, 0);
    (ctx, memory, hwnd)
}

fn get_fields(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, wide: bool, mask: u32, index: i32, seed: &str) -> (i32, String, [i32; 4], u64) {
    memory.write_bytes(TEXT, &[0; 80]);
    if wide {
        crate::win32::unicode::write_wide(memory, TEXT, &seed.encode_utf16().collect::<Vec<_>>(), true);
    } else {
        let _ = write_cstr(memory, TEXT, seed.as_bytes());
    }
    memory.write_bytes(ITEM, &[0; 64]);
    let ptr = memory.ptr_size();
    let view = View::new(memory, &COMBOBOXEXITEM, ITEM);
    for (field, value) in [mask, 0, TEXT, 40, 7, 7, 7, 7].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    view.set_wide(memory, 1, index as i64 as u64);
    view.set_wide(memory, 8, 0x7777_7777_7777_7777u64 & if ptr == 8 { u64::MAX } else { u64::from(u32::MAX) });
    let answer = send(ctx, memory, hwnd, if wide { 0x040D } else { 0x0404 }, 0, ITEM) as i32;
    let text = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, TEXT))
    } else {
        String::from_utf8_lossy(&read_cstr(memory, TEXT)).into_owned()
    };
    let images = [4, 5, 6, 7].map(|f| view.get32(memory, f) as i32);
    let data = view.get(memory, 8);
    (answer, text, images, data)
}

#[test]
fn item_minus_one_fields_and_lparam_before_and_after_set() {
    for ptr in [4, 8] {
        for style in [1u32, 2, 3] {
            let (ctx, mut memory, hwnd) = make_combo_ex(ptr, style);
            // Before any CBEM_SETITEM(-1): images, overlay, indent and lParam are all 0.
            let (got, _, images, data) = get_fields(&ctx, &mut memory, hwnd, true, 0x3E, -1, "zz");
            assert_eq!((got, images, data), (1, [0, 0, 0, 0], 0), "{ptr} {style}: before set");

            // CBEM_SETITEM of item -2 fails with 0 and does not touch item -1.
            memory.write_bytes(ITEM, &[0; 64]);
            let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
            view.set(&mut memory, 0, 0x3E);
            view.set_wide(&mut memory, 1, (-2i64) as u64);
            for (field, value) in [(4, 5), (5, 6), (6, 2), (7, 3)] {
                view.set(&mut memory, field, value);
            }
            view.set_wide(&mut memory, 8, 99);
            assert_eq!(send(&ctx, &mut memory, hwnd, 0x040C, 0, ITEM), 0, "{ptr} {style}: set -2");
            let (got, _, images, data) = get_fields(&ctx, &mut memory, hwnd, false, 0x3E, -1, "zz");
            assert_eq!((got, images, data), (1, [0, 0, 0, 0], 0), "{ptr} {style}: after set -2");

            // CBEM_SETITEM of item -1 with CBEIF_IMAGE alone: that image, -1 for selected, 0 for rest.
            memory.write_bytes(ITEM, &[0; 64]);
            let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
            view.set(&mut memory, 0, 0x2);
            view.set_wide(&mut memory, 1, u64::MAX);
            view.set(&mut memory, 4, 4);
            let set_answer = send(&ctx, &mut memory, hwnd, 0x040C, 0, ITEM) as i32;
            assert_eq!(set_answer, if style == 2 { 1 } else { -1 }, "{ptr} {style}: set -1 image");
            let (got, _, images, data) = get_fields(&ctx, &mut memory, hwnd, true, 0x3E, -1, "zz");
            assert_eq!((got, images, data), (1, [4, -1, 0, 0], 0), "{ptr} {style}: after image set");

            // Subsequent CBEM_SETITEMA of item -1 with CBEIF_SELECTEDIMAGE | CBEIF_OVERLAY | CBEIF_INDENT | CBEIF_LPARAM.
            let wanted_data = if ptr == 8 { 0x1234_5678_9ABC_DEF0 } else { 0x9ABC_DEF0 };
            memory.write_bytes(ITEM, &[0; 64]);
            let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
            view.set(&mut memory, 0, 0x3C);
            view.set_wide(&mut memory, 1, u64::MAX);
            for (field, value) in [(5, 9), (6, 2), (7, 3)] {
                view.set(&mut memory, field, value);
            }
            view.set_wide(&mut memory, 8, wanted_data);
            let set_answer = send(&ctx, &mut memory, hwnd, 0x0405, 0, ITEM) as i32;
            assert_eq!(set_answer, if style == 2 { 1 } else { -1 }, "{ptr} {style}: set -1 rest");
            let (got, _, images, data) = get_fields(&ctx, &mut memory, hwnd, false, 0x3E, -1, "zz");
            assert_eq!((got, images, data), (1, [4, 9, 2, 3], wanted_data), "{ptr} {style}: merged");
        }
    }
}

#[test]
fn dropdownlist_and_simple_item_minus_one_text_ignores_selected_item() {
    for ptr in [4, 8] {
        for style in [1u32, 3] {
            let (ctx, mut memory, hwnd) = make_combo_ex(ptr, style);
            // Insert an item and select it.
            crate::win32::unicode::write_wide(&mut memory, TEXT, &"chosen".encode_utf16().collect::<Vec<_>>(), true);
            memory.write_bytes(ITEM, &[0; 64]);
            let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
            view.set(&mut memory, 0, 0x1);
            view.set(&mut memory, 2, TEXT);
            assert_eq!(send(&ctx, &mut memory, hwnd, 0x040B, 0, ITEM), 0);
            assert_eq!(send(&ctx, &mut memory, hwnd, 0x014E, 0, 0), 0);

            // CBEM_GETITEMW of item -1 leaves the caller's buffer untouched;
            // CBEM_GETITEMA writes an empty string.
            let (got_w, text_w, _, _) = get_fields(&ctx, &mut memory, hwnd, true, 0x1, -1, "zz");
            let (got_a, text_a, _, _) = get_fields(&ctx, &mut memory, hwnd, false, 0x1, -1, "zz");
            assert_eq!((got_w, text_w.as_str()), (1, "zz"), "{ptr} {style}: W");
            assert_eq!((got_a, text_a.as_str()), (1, ""), "{ptr} {style}: A");
        }
    }
}

#[test]
fn dropdown_item_minus_one_sets_and_keeps_edit_text() {
    for ptr in [4, 8] {
        let (ctx, mut memory, hwnd) = make_combo_ex(ptr, 2);
        // CBEM_SETITEMA sets the Edit's text.
        let _ = write_cstr(&mut memory, TEXT, b"ansi");
        memory.write_bytes(ITEM, &[0; 64]);
        let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
        view.set(&mut memory, 0, 0x1);
        view.set_wide(&mut memory, 1, u64::MAX);
        view.set(&mut memory, 2, TEXT);
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0405, 0, ITEM), 1);
        let (got, text, _, _) = get_fields(&ctx, &mut memory, hwnd, true, 0x1, -1, "zz");
        assert_eq!((got, text.as_str()), (1, "ansi"), "{ptr}: after A");

        // CBEM_SETITEMW with CBEIF_IMAGE alone preserves the Edit's text (7-Zip's address bar).
        memory.write_bytes(ITEM, &[0; 64]);
        let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
        view.set(&mut memory, 0, 0x2);
        view.set_wide(&mut memory, 1, u64::MAX);
        view.set(&mut memory, 4, 2);
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x040C, 0, ITEM), 1);
        let (got, text, images, _) = get_fields(&ctx, &mut memory, hwnd, true, 0x7, -1, "zz");
        assert_eq!((got, text.as_str(), images[0], images[1]), (1, "ansi", 2, -1), "{ptr}: image only");

        // CBEM_SETITEMW preserves non-ASCII UTF-16 in the Edit.
        crate::win32::unicode::write_wide(&mut memory, TEXT, &"a\u{0142}b".encode_utf16().collect::<Vec<_>>(), true);
        memory.write_bytes(ITEM, &[0; 64]);
        let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
        view.set(&mut memory, 0, 0x1);
        view.set_wide(&mut memory, 1, u64::MAX);
        view.set(&mut memory, 2, TEXT);
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x040C, 0, ITEM), 1);
        let (got, text, _, _) = get_fields(&ctx, &mut memory, hwnd, true, 0x1, -1, "zz");
        assert_eq!((got, text.as_str()), (1, "a\u{0142}b"), "{ptr}: wide");
    }
}

#[test]
fn items_inserted_without_images_answer_minus_one() {
    for ptr in [4, 8] {
        let (ctx, mut memory, hwnd) = make_combo_ex(ptr, 3);
        let _ = write_cstr(&mut memory, TEXT, b"first");
        memory.write_bytes(ITEM, &[0; 64]);
        let view = View::new(&memory, &COMBOBOXEXITEM, ITEM);
        view.set(&mut memory, 0, 0x1);
        view.set_wide(&mut memory, 1, u64::MAX);
        view.set(&mut memory, 2, TEXT);
        view.set(&mut memory, 4, 9);
        view.set(&mut memory, 5, 9);
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0401, 0, ITEM), 0);

        let (got, text, images, data) = get_fields(&ctx, &mut memory, hwnd, false, 0x3F, 0, "zz");
        assert_eq!((got, text.as_str(), images, data), (1, "first", [-1, -1, 0, 0], 0), "{ptr}");
    }
}

#[test]
fn item_minus_one_above_4_gib_reads_and_writes_whole_pointers() {
    use crate::win32::nt6::testing::High;
    const HEAP: u64 = 0x8_0000_0000;
    const DATA: u64 = 0xCAFE_BABE_1234_5678;
    let ctx = super::super::tests::classes_ctx();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let hwnd = 0x100;
    let wndproc = super::super::tests::COMBO_EX_PROC;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "ComboBoxEx32".into(), wndproc, style: 0x3, width: 200, height: 21, ..Default::default() });
    let call = |m: &mut High, msg: u32, lparam: u64| {
        crate::win32::x64::with_whole(&ctx, &[u64::from(msg), 0, lparam], || super::combo_ex_proc(&ctx, m, hwnd, msg, 0, lparam as u32))
    };
    let (item, buf) = (HEAP, HEAP + 0x100);
    // CBEM_SETITEMW on CBS_DROPDOWNLIST at > 4 GiB: answers -1, sets iImage and 64-bit lParam.
    m.write_bytes_at(item, &[0; 56]).unwrap();
    let view = View::new_at(&m, &COMBOBOXEXITEM, item);
    view.set(&mut m, 0, 0x22);
    view.set_wide(&mut m, 1, u64::MAX);
    view.set(&mut m, 4, 5);
    view.set_wide(&mut m, 8, DATA);
    assert_eq!(call(&mut m, 0x040C, item) as i32, -1);

    // CBEM_GETITEMA at > 4 GiB: writes "" into high buffer, 5, -1, 0, 0 and full 64-bit lParam.
    m.write_bytes_at(buf, b"zz\0").unwrap();
    m.write_bytes_at(item, &[0; 56]).unwrap();
    let view = View::new_at(&m, &COMBOBOXEXITEM, item);
    view.set(&mut m, 0, 0x3F);
    view.set_wide(&mut m, 1, u64::MAX);
    view.set_wide(&mut m, 2, buf);
    view.set(&mut m, 3, 16);
    assert_eq!(call(&mut m, 0x0404, item), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, buf), b"");
    assert_eq!([4, 5, 6, 7].map(|f| view.get32(&mut m, f) as i32), [5, -1, 0, 0]);
    assert_eq!(view.get(&mut m, 8), DATA);
}
