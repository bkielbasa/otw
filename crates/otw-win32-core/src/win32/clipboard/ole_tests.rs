//! Tests of the clipboard through OLE, in 32-bit and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Bytes, ENUMERATOR, Guest, OBJECT, OffCpu, browser_and_viewer, data_object, ole, ole_process, paste, user32, wide, wide_at};

#[test]
fn a_64_bit_program_gets_and_gives_the_clipboard_through_ole() {
    use crate::kernel::pe::ImportName;
    // OleGetClipboard's data object, as a 64-bit program sees it:
    // 64-bit vtable entries, FORMATETC and STGMEDIUM laid out with
    // 64-bit pointers (Qt read 32-bit entries as one pointer and
    // crashed, #21).
    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 8);
    set_unicode_text(&ctx, &mut memory, 0, &"Zażółć 😀".encode_utf16().collect::<Vec<_>>());
    let ole = |memory: &mut Bytes, name: &str, args: &[u32]| {
        crate::win32::ole::dispatch(&ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value
    };
    assert_eq!(ole(&mut memory, "OleGetClipboard", &[0x100]), 0);
    let object = memory.read_ptr(0x100).unwrap() as u32;
    let vtable = memory.read_ptr(object).unwrap() as u32;
    assert_eq!(vtable, object + 8, "the vtable after its 64-bit pointer");
    let layout = OleLayout { x64: true };
    memory.write_bytes(0x200, &layout.formatetc(CF_UNICODETEXT, 1)).unwrap();
    assert_eq!(memory.read_u32(0x200 + 24), Some(1), "tymed at 24");
    assert_eq!(ole(&mut memory, "DataObj_GetData", &[object, 0x200, 0x300]), 0);
    assert_eq!(memory.read_u32(0x300), Some(1), "TYMED_HGLOBAL");
    let handle = memory.read_ptr(0x308).unwrap() as u32;
    assert_eq!(wide_at(&mut memory, handle), "Zażółć 😀");
    // Its formats, 32-byte FORMATETCs.
    assert_eq!(ole(&mut memory, "DataObj_EnumFormatEtc", &[object, 1, 0x400]), 0);
    let enumerator = memory.read_ptr(0x400).unwrap() as u32;
    assert_eq!(ole(&mut memory, "EnumFmt_Next", &[enumerator, 2, 0x500, 0x600]), 0);
    assert_eq!(memory.read_u32(0x600), Some(2));
    assert_eq!(layout.read_formatetc(&mut memory, 0x500), (CF_UNICODETEXT, 1));
    assert_eq!(layout.read_formatetc(&mut memory, 0x520), (CF_TEXT, 1));
}

#[test]
fn a_64_bit_programs_data_object_is_read_with_64_bit_layouts() {
    // OleSetClipboard of a 64-bit program's IDataObject: its methods
    // through 64-bit vtable entries, its formats and media as 64-bit
    // FORMATETC and STGMEDIUM.
    let ctx = ole_process(crate::win32::tid::next_id());
    let text = wide("Zażółć 😀");
    // The program's HGLOBAL with its text.
    let handle = ctx.shared.borrow_mut().heap.alloc(text.len() as u32).unwrap();
    let layout = OleLayout { x64: true };
    let mut memory = Guest::new(8, move |bytes, func, args| match func {
        // IUnknown.
        0x9000..=0x9002 | 0x9100..=0x9102 => 1,
        // IDataObject::GetData(format, medium).
        0x9003 => {
            let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
            if cf != CF_UNICODETEXT || tymed & 1 == 0 {
                return 0x8004_0064;
            }
            layout.write_medium(bytes, args[2] as u32, 1, handle);
            0
        }
        // IDataObject::EnumFormatEtc(direction, &enumerator).
        0x9008 => {
            bytes.write_ptr(args[2] as u32, u64::from(ENUMERATOR));
            0
        }
        // IEnumFORMATETC::Next(count, formats, &fetched): one, then none.
        0x9103 => {
            let done = bytes.read_u32(0x3000).unwrap() != 0;
            bytes.write_u32(0x3000, 1);
            if done {
                bytes.write_u32(args[3] as u32, 0);
                return 1;
            }
            bytes.write_bytes(args[2] as u32, &layout.formatetc(CF_UNICODETEXT, 1));
            bytes.write_u32(args[3] as u32, 1);
            0
        }
        _ => 0x8000_4001,
    });
    memory.write_bytes(handle, &text).unwrap();
    for (object, base) in [(OBJECT, 0x9000u64), (ENUMERATOR, 0x9100)] {
        memory.write_ptr(object, u64::from(object + 0x80)).unwrap();
        for index in 0..18 {
            memory.write_ptr(object + 0x80 + 8 * index, base + u64::from(index)).unwrap();
        }
    }
    ole_set(&ctx, &mut memory, OBJECT);
    assert_eq!(get_unicode_text(&ctx, &mut memory), Some("Zażółć 😀".encode_utf16().collect()));
    assert_eq!(get_text(&ctx, &mut memory).map(|t| t.starts_with(b"Zaz\xF3lc")), Some(true));
    assert_eq!(ctx.shared.borrow().clipboard.ole_source, OBJECT);
}

/// A 2x2 CF_DIBV5 as Firefox's Copy Image gives it: 32 bits a pixel,
/// bit fields (alpha too), bottom-up; red at the top left, blue at the
/// bottom right, the rest white.
fn firefox_dibv5() -> Vec<u8> {
    let mut out = Vec::new();
    for value in [124u32, 2, 2] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    for value in [3u32, 16, 0, 0, 0, 0, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000, 0x7352_4742] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.resize(124, 0);
    // Bottom row first.
    for pixel in [0xFFFF_FFFFu32, 0xFF00_00FF, 0xFFFF_0000, 0xFFFF_FFFF] {
        out.extend_from_slice(&pixel.to_le_bytes());
    }
    out
}

#[test]
fn a_picture_and_text_copied_in_a_64_bit_browser_paste_into_a_32_bit_program() {
    // #521, as on bare metal: Firefox's Copy Image (OleSetClipboard of
    // a data object offering CF_DIBV5, PNG and HTML Format) pastes
    // into IrfanView (GetClipboardData(CF_DIB) in another, 32-bit
    // process) and into Paint (OleGetClipboard: a bitmap), still
    // after Firefox has ended; its copied text (CF_UNICODETEXT, Polish
    // letters and an emoji) into Notepad++ whole.
    // Since #669 the browser's OLE clipboard window promises them and
    // renders each as it is asked for.
    use crate::win32::kobj;
    let (browser, viewer) = browser_and_viewer();
    let png = id_of(&browser, &ClipFormat::Named("PNG".into()));
    let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
    let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
    let mut firefox = data_object(&browser, vec![(CF_DIBV5, firefox_dibv5()), (png, b"\x89PNG...".to_vec()), (html, b"Version:0.9\r\n<img>".to_vec())], asked.clone());
    ole_set(&browser, &mut firefox, OBJECT);

    let mut theirs = OffCpu(Bytes(Default::default(), 4));
    let (their_png, their_html) = (id_of(&viewer, &ClipFormat::Named("PNG".into())), id_of(&viewer, &ClipFormat::Named("HTML Format".into())));
    for cf in [CF_DIB, CF_BITMAP, CF_DIBV5, their_png, their_html] {
        assert_eq!(user32(&viewer, &mut theirs, "IsClipboardFormatAvailable", &[cf]), 1, "{cf:#x}");
    }
    let check = |surface: Surface| {
        assert_eq!((surface.width, surface.height), (2, 2));
        assert_eq!((surface.get(0, 0), surface.get(1, 0), surface.get(1, 1)), (Some(0xFF0000), Some(0xFFFFFF), Some(0x0000FF)));
    };
    user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
    let dib = paste(&viewer, &mut theirs, &browser, &mut firefox, CF_DIB);
    let bytes = theirs.read_bytes(dib, 40 + 12 + 16).unwrap();
    assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 40, "a BITMAPINFOHEADER, as IrfanView reads it");
    check(dib_to_surface(&bytes).unwrap());
    user32(&viewer, &mut theirs, "CloseClipboard", &[]);
    assert_eq!(asked.borrow().as_slice(), &[CF_DIBV5], "only the picture asked for");
    // Firefox flushes the clipboard as it ends; Paint pastes a bitmap.
    ole(&browser, &mut firefox, "OleFlushClipboard", &[]);
    kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
    let bitmap = render(&viewer, &mut theirs, CF_BITMAP).expect("a bitmap");
    check(viewer.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap());

    // Its text, into a 32-bit editor in another process.
    let (browser, viewer) = browser_and_viewer();
    let mut firefox = data_object(&browser, vec![(CF_UNICODETEXT, wide("Zażółć gęślą jaźń 😀 from Firefox"))], asked.clone());
    ole_set(&browser, &mut firefox, OBJECT);
    user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
    let text = paste(&viewer, &mut theirs, &browser, &mut firefox, CF_UNICODETEXT);
    assert_eq!(wide_at(&mut theirs, text), "Zażółć gęślą jaźń 😀 from Firefox");
    user32(&viewer, &mut theirs, "CloseClipboard", &[]);
    assert_eq!(get_unicode_text(&viewer, &mut theirs), Some("Zażółć gęślą jaźń 😀 from Firefox".encode_utf16().collect()), "the console's paste");
    kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
    kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
}

#[test]
fn ole_set_clipboard_promises_and_get_data_is_called_only_for_what_is_asked() {
    // #669: OleSetClipboard as Windows' ole32 does it: OLE's
    // clipboard window owns the clipboard and promises every format
    // the data object offers; another process's paste of one has
    // the object's GetData called for that one only, a registered
    // format by name (the two processes number it differently).
    let (browser, viewer) = browser_and_viewer();
    let png = id_of(&browser, &ClipFormat::Named("PNG".into()));
    let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
    let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
    let mut firefox = data_object(&browser, vec![(CF_DIBV5, firefox_dibv5()), (png, b"\x89PNG...".to_vec()), (html, b"Version:0.9\r\n<img>".to_vec())], asked.clone());
    assert_eq!(ole(&browser, &mut firefox, "OleSetClipboard", &[OBJECT]), 0);
    assert!(asked.borrow().is_empty(), "nothing rendered yet");
    let system = browser.shared.borrow().clipboard.system.clone();
    let window = browser.shared.borrow().clipboard.ole_window;
    assert_ne!(window, 0);
    let class = browser.shared.borrow().gui.window(window).map(|w| w.class.clone());
    assert_eq!(class.as_deref(), Some(OLE_WINDOW_CLASS));
    assert_eq!(system.with(|s| (s.owner, s.entries.len(), s.delayed.len())), (window, 0, 3));
    assert_eq!(ole(&browser, &mut firefox, "OleIsCurrentClipboard", &[OBJECT]), 0);
    let (sequence, notified) = system.with(|s| (s.sequence, s.notified));
    assert_eq!(sequence, notified, "whole at once");

    let mut theirs = OffCpu(Bytes(Default::default(), 4));
    let their_png = id_of(&viewer, &ClipFormat::Named("PNG".into()));
    assert_ne!(their_png, png);
    user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
    let data = paste(&viewer, &mut theirs, &browser, &mut firefox, their_png);
    assert_eq!(theirs.read_bytes(data, 7), Some(b"\x89PNG...".to_vec()[..7].to_vec()));
    user32(&viewer, &mut theirs, "CloseClipboard", &[]);
    assert_eq!(asked.borrow().as_slice(), &[png]);
    assert_eq!(system.with(|s| (s.sequence, s.notified, s.delayed.len())), (sequence, notified, 2), "data that arrived is no change");
    // The browser's own paste (OleGetClipboard, GetClipboardData) asks
    // its window in its own thread.
    let own = render(&browser, &mut firefox, html).expect("its HTML");
    assert_eq!(firefox.read_bytes(own, 11), Some(b"Version:0.9".to_vec()));
    assert_eq!(asked.borrow().as_slice(), &[png, html]);
    crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
    crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
}

#[test]
fn ole_flush_clipboard_renders_the_rest_and_the_data_outlives_the_program() {
    // #669: OleFlushClipboard renders what is still promised and lets
    // the object go; OleIsCurrentClipboard is S_FALSE then, and the
    // data stays after the program ended.
    let (browser, viewer) = browser_and_viewer();
    let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
    let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
    let mut firefox = data_object(&browser, vec![(CF_UNICODETEXT, wide("Zażółć gęślą jaźń 😀")), (html, b"Version:0.9".to_vec())], asked.clone());
    ole(&browser, &mut firefox, "OleSetClipboard", &[OBJECT]);
    assert!(asked.borrow().is_empty());
    assert_eq!(ole(&browser, &mut firefox, "OleFlushClipboard", &[]), 0);
    assert_eq!(asked.borrow().as_slice(), &[CF_UNICODETEXT, html]);
    assert_eq!(ole(&browser, &mut firefox, "OleIsCurrentClipboard", &[OBJECT]), 1, "S_FALSE");
    assert_eq!(browser.shared.borrow().clipboard.ole_source, 0);
    crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
    let mut theirs = OffCpu(Bytes(Default::default(), 4));
    user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
    let text = user32(&viewer, &mut theirs, "GetClipboardData", &[CF_UNICODETEXT]);
    assert_eq!(wide_at(&mut theirs, text), "Zażółć gęślą jaźń 😀");
    let their_html = id_of(&viewer, &ClipFormat::Named("HTML Format".into()));
    assert_ne!(user32(&viewer, &mut theirs, "GetClipboardData", &[their_html]), 0);
    user32(&viewer, &mut theirs, "CloseClipboard", &[]);
    assert_eq!(asked.borrow().len(), 2, "nothing asked again");
    crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
}

#[test]
fn ole_window_renders_what_is_promised_as_ole_ends_or_the_program_exits() {
    // #669: without OleFlushClipboard, the last OleUninitialize takes
    // the clipboard window away (WM_RENDERALLFORMATS renders the
    // rest), as does the program's ExitProcess.
    for exits in [false, true] {
        let (browser, viewer) = browser_and_viewer();
        let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
        let mut program = data_object(&browser, vec![(CF_UNICODETEXT, wide("left behind ż"))], asked.clone());
        ole(&browser, &mut program, "OleInitialize", &[0]);
        ole(&browser, &mut program, "OleInitialize", &[0]);
        ole(&browser, &mut program, "OleSetClipboard", &[OBJECT]);
        ole(&browser, &mut program, "OleUninitialize", &[]);
        assert!(asked.borrow().is_empty(), "OLE is still in use");
        if exits {
            process_exiting(&browser, &mut program);
        } else {
            ole(&browser, &mut program, "OleUninitialize", &[]);
        }
        assert_eq!(asked.borrow().as_slice(), &[CF_UNICODETEXT]);
        let system = browser.shared.borrow().clipboard.system.clone();
        assert_eq!(system.with(|s| (s.owner, s.delayed.len())), (0, 0));
        assert_eq!(browser.shared.borrow().clipboard.ole_source, 0);
        crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
        let mut theirs = OffCpu(Bytes(Default::default(), 4));
        assert_eq!(get_unicode_text(&viewer, &mut theirs), Some("left behind ż".encode_utf16().collect()));
        crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
    }
}
