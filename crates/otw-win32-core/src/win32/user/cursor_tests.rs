//! Tests of cursors, the wallpaper and wsprintf.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::Sparse;

#[test]
fn a_cursor_the_program_makes_shows_its_own_image() {
    // #666: Qt draws the dragged picture into the drag cursors it
    // makes (CreateIconIndirect of a 32-bit bitmap with alpha) and
    // sets them in GiveFeedback: the desktop draws that image.
    use crate::kernel::pe::ImportName;
    let ctx = ApiContext::default();
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let mut colour = gfx::Surface::new(2, 2, 32);
    colour.alpha = true;
    colour.pixels.copy_from_slice(&[0xFF11_2233, 0, 0x8040_2000, 0xFF00_0000]);
    let colour = crate::win32::gdi::insert_bitmap(&ctx, colour);
    let mask = crate::win32::gdi::insert_bitmap(&ctx, gfx::Surface::new(2, 2, 1));
    // ICONINFO { fIcon FALSE, hot spot (1, 0), mask, colour }.
    for (at, value) in [(0, 0), (4, 1), (8, 0), (12, mask), (16, colour)] {
        memory.write_u32(0x600 + at, value);
    }
    let cursor = call(&mut memory, "CreateIconIndirect", &[0x600]);
    assert_ne!(cursor, 0);
    call(&mut memory, "SetCursor", &[cursor]);
    let pointer = ctx.shared.borrow().gui.shown.pointer();
    let image = pointer.image.expect("its image");
    assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 0)));
    assert_eq!(image.pixels, [0xFF11_2233, 0, 0x807F_3F00, 0xFF00_0000]);
    // A system cursor set again: no image; destroyed, none to set.
    call(&mut memory, "SetCursor", &[crate::win32::cursor::Shape::Hand.handle()]);
    assert!(ctx.shared.borrow().gui.shown.pointer().image.is_none());
    call(&mut memory, "DestroyCursor", &[cursor]);
    call(&mut memory, "SetCursor", &[cursor]);
    assert!(ctx.shared.borrow().gui.shown.pointer().image.is_none());
}

#[test]
fn system_cursors_load_as_shared_handles_and_set_cursor_swaps_them() {
    use crate::kernel::pe::ImportName;
    use crate::win32::cursor::{Shape, IDC_ARROW, IDC_SIZENESW, IDC_SIZENS, IDC_SIZEWE};
    let ctx = ApiContext::default();
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let we = call(&mut memory, "LoadCursorA", &[0, IDC_SIZEWE]);
    assert_eq!(Shape::of_handle(we), Shape::SizeWe);
    assert_eq!(call(&mut memory, "LoadCursorA", &[0, IDC_SIZEWE]), we, "one handle each");
    assert_eq!(Shape::of_handle(call(&mut memory, "LoadCursorA", &[0, IDC_SIZENESW])), Shape::SizeNesw);
    // LoadImage(IMAGE_CURSOR, LR_SHARED) of an OCR_ number: the same.
    assert_eq!(call(&mut memory, "LoadImageA", &[0, IDC_SIZENS, 2, 0, 0, 0x8000]), Shape::SizeNs.handle());
    // SetCursor returns the cursor before; GetCursor the one now.
    assert_eq!(call(&mut memory, "GetCursor", &[]), call(&mut memory, "LoadCursorA", &[0, IDC_ARROW]));
    assert_eq!(call(&mut memory, "SetCursor", &[we]), Shape::Arrow.handle());
    assert_eq!(call(&mut memory, "GetCursor", &[]), we);
    assert_eq!(call(&mut memory, "SetCursor", &[0]), we);
    assert_eq!(crate::win32::cursor::program_shape(&ctx.shared.borrow()), Shape::Hidden);
    // GetCursorInfo: hidden, then showing, with the handle and where
    // the pointer is.
    ctx.shared.borrow_mut().gui.cursor = (12, 34);
    assert_eq!(call(&mut memory, "GetCursorInfo", &[0x500]), 1);
    assert_eq!(memory.read_u32(0x504), Some(0), "not showing");
    call(&mut memory, "SetCursor", &[we]);
    call(&mut memory, "GetCursorInfo", &[0x500]);
    assert_eq!([memory.read_u32(0x504), memory.read_u32(0x508), memory.read_u32(0x50C), memory.read_u32(0x510)], [Some(1), Some(we), Some(12), Some(34)]);
}

/// A 2 x 2 cursor DIB, 32 bits with alpha: top row red and
/// see-through, bottom row blue and green (rows bottom-up).
fn cursor_dib() -> Vec<u8> {
    let mut dib = Vec::new();
    for value in [40u32, 2, 4] {
        dib.extend_from_slice(&value.to_le_bytes());
    }
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&[0; 24]);
    for bgra in [[0xFF, 0, 0, 0xFF], [0, 0xFF, 0, 0xFF], [0, 0, 0xFF, 0xFF], [0, 0, 0, 0]] {
        dib.extend_from_slice(&bgra);
    }
    dib.extend_from_slice(&[0; 8]);
    dib
}

#[test]
fn a_program_s_own_cursors_show_their_image() {
    // #709: cursors of a program's resources (LoadCursor, LoadImage
    // IMAGE_CURSOR) and CreateCursor's show their own image and hot
    // spot, set or as a window class's cursor, not the arrow.
    use crate::kernel::pe::ImportName;
    use crate::win32::cursor::Shape;
    use crate::win32::GuestClass;
    let ctx = ApiContext::default();
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    // RT_CURSOR 5: its hot spot (1, 0), then the DIB; RT_GROUP_CURSOR
    // 101 names it (width 2, height 4: twice, as the format has it).
    let mut cursor = vec![1, 0, 0, 0];
    cursor.extend(cursor_dib());
    let mut group = vec![0, 0, 2, 0, 1, 0];
    for value in [2u16, 4, 1, 32] {
        group.extend_from_slice(&value.to_le_bytes());
    }
    group.extend_from_slice(&(cursor.len() as u32).to_le_bytes());
    group.extend_from_slice(&5u16.to_le_bytes());
    let file = crate::kernel::resources::testing::image_with(false, &[(1, 5, cursor), (12, 101, group)]);
    // Mapped: the headers, then its one section at RVA 0x1000.
    const MODULE: u32 = 0x40_0000;
    memory.write_bytes(MODULE, &file[..0x200]);
    memory.write_bytes(MODULE + 0x1000, &file[0x200..]);
    let loaded = call(&mut memory, "LoadCursorA", &[MODULE, 101]);
    let image = cursor_image(&ctx, loaded).expect("its image");
    assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 0)));
    assert_eq!(image.pixels, [0xFFFF_0000, 0, 0xFF00_00FF, 0xFF00_FF00]);
    call(&mut memory, "SetCursor", &[loaded]);
    assert_eq!(ctx.shared.borrow().gui.shown.pointer().image.as_deref(), Some(&*image));
    // LoadImage(IMAGE_CURSOR) of the resource: the same image.
    let image_handle = call(&mut memory, "LoadImageA", &[MODULE, 101, 2, 0, 0, 0]);
    assert_eq!(cursor_image(&ctx, image_handle).as_deref(), Some(&*image));
    // A name the module has no cursor of: NULL, as on Windows
    // (ERROR_RESOURCE_TYPE_NOT_FOUND, `resuse2483.c`, #2483).
    assert_eq!(call(&mut memory, "LoadCursorA", &[MODULE, 102]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1813);
    // The system's cursors stay the shared handles.
    assert_eq!(call(&mut memory, "LoadCursorA", &[0, crate::win32::cursor::IDC_ARROW]), Shape::Arrow.handle());
    // CreateCursor: 16 x 2, monochrome planes of a WORD a row. Row 0:
    // pixel 0 black (AND 0, XOR 0), 1 white (0/1), the rest
    // see-through (1/0); row 1: pixel 0 inverts the screen (1/1: alpha
    // 0, white, #2081).
    memory.write_bytes(0x700, &[0x3F, 0xFF, 0xFF, 0xFF]);
    memory.write_bytes(0x710, &[0x40, 0x00, 0x80, 0x00]);
    let created = call(&mut memory, "CreateCursor", &[MODULE, 3, 1, 16, 2, 0x700, 0x710]);
    let image = cursor_image(&ctx, created).expect("CreateCursor's image");
    assert_eq!((image.width, image.height, image.hot), (16, 2, (3, 1)));
    assert_eq!(&image.pixels[..3], [0xFF00_0000, 0xFFFF_FFFF, 0]);
    assert_eq!(&image.pixels[16..18], [0x00FF_FFFF, 0]);
    assert_eq!(call(&mut memory, "CreateCursor", &[MODULE, 0, 0, 0, 2, 0x700, 0x710]), 0, "no size");
    // A window class's cursor shows its image over the client area.
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(GuestClass { name: "Pencil".into(), cursor: loaded, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x300, class: "Pencil".into(), width: 300, height: 200, ..Default::default() });
    }
    call(&mut memory, "SetCursor", &[Shape::Hand.handle()]);
    assert_eq!(def_window_proc(&ctx, &mut memory, 0x300, WM_SETCURSOR, 0x300, make_long(HTCLIENT, WM_MOUSEMOVE as i32)), 1);
    let pointer = ctx.shared.borrow().gui.shown.pointer();
    assert_eq!(pointer.image.map(|i| i.hot), Some((1, 0)));
}

#[test]
fn a_cursor_file_loads_with_its_image() {
    // #709: LoadCursorFromFile and LoadImage(IMAGE_CURSOR,
    // LR_LOADFROMFILE) of a .cur file.
    use crate::kernel::pe::ImportName;
    let root = crate::win32::crt::TestDir::drive("cursor-file");
    let ctx = ApiContext::default();
    let dib = cursor_dib();
    let mut file = vec![0, 0, 2, 0, 1, 0, 2, 2, 0, 0, 1, 0, 0, 0];
    file.extend_from_slice(&(dib.len() as u32).to_le_bytes());
    file.extend_from_slice(&22u32.to_le_bytes());
    file.extend(dib);
    std::fs::write(root.join("pen.cur"), &file).unwrap();
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    memory.write_bytes(0x800, b"C:\\pen.cur\0");
    let loaded = call(&mut memory, "LoadCursorFromFileA", &[0x800]);
    assert_eq!(cursor_image(&ctx, loaded).map(|i| (i.width, i.hot)), Some((2, (1, 0))));
    let image = call(&mut memory, "LoadImageA", &[0, 0x800, 2, 0, 0, 0x10]);
    assert_eq!(cursor_image(&ctx, image).map(|i| i.pixels.clone()), Some(vec![0xFFFF_0000, 0, 0xFF00_00FF, 0xFF00_FF00]));
    memory.write_bytes(0x900, b"C:\\none.cur\0");
    assert_eq!(call(&mut memory, "LoadCursorFromFileA", &[0x900]), 0);
}

#[test]
fn def_window_proc_sets_the_resize_cursor_a_border_hit_code_names() {
    use crate::win32::cursor::Shape;
    use crate::win32::GuestClass;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(GuestClass { name: "Frame".into(), cursor: Shape::Cross.handle(), ..Default::default() });
        shared.gui.classes.push(GuestClass { name: "Bare".into(), ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x300, class: "Frame".into(), style: WS_THICKFRAME, width: 300, height: 200, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x400, class: "Bare".into(), width: 300, height: 200, ..Default::default() });
    }
    let mut memory = Sparse(Default::default(), 1);
    let shape = || Shape::of_handle(ctx.shared.borrow().gui.shown.cursor_handle());
    for (hit, expected) in [
        (HTLEFT, Shape::SizeWe),
        (HTRIGHT, Shape::SizeWe),
        (HTTOP, Shape::SizeNs),
        (HTBOTTOM, Shape::SizeNs),
        (HTTOPLEFT, Shape::SizeNwse),
        (HTBOTTOMRIGHT, Shape::SizeNwse),
        (HTTOPRIGHT, Shape::SizeNesw),
        (HTBOTTOMLEFT, Shape::SizeNesw),
        (HTCAPTION, Shape::Arrow),
        (HTCLIENT, Shape::Cross),
    ] {
        let set = def_window_proc(&ctx, &mut memory, 0x300, WM_SETCURSOR, 0x300, make_long(hit, WM_MOUSEMOVE as i32));
        assert_eq!(set, 1, "{hit}");
        assert_eq!(shape(), expected, "{hit}");
    }
    // A class without a cursor leaves it to the program: unchanged,
    // and FALSE.
    assert_eq!(def_window_proc(&ctx, &mut memory, 0x400, WM_SETCURSOR, 0x400, make_long(HTCLIENT, WM_MOUSEMOVE as i32)), 0);
    assert_eq!(shape(), Shape::Cross);
}

#[test]
fn edit_controls_show_the_i_beam_and_other_controls_the_arrow() {
    use crate::win32::cursor::Shape;
    let ctx = ApiContext::default();
    ensure_builtin_classes(&ctx);
    let gui = &ctx.shared.borrow().gui;
    let cursor = |name: &str| Shape::of_handle(class_lookup::class_for_window(gui, name, 0).unwrap().cursor);
    assert_eq!(cursor("Edit"), Shape::IBeam);
    assert_eq!(cursor("Button"), Shape::Arrow);
}

#[test]
fn a_sizable_frame_reports_its_edges_and_corners() {
    let window = GuestWindow { style: WS_THICKFRAME | WS_CAPTION, width: 300, height: 200, ..Default::default() };
    let frame = frame_width(window.style, 0);
    assert_eq!(nc_hit_test(&window, 0, 100), HTLEFT);
    assert_eq!(nc_hit_test(&window, 299, 100), HTRIGHT);
    assert_eq!(nc_hit_test(&window, 150, 0), HTTOP);
    assert_eq!(nc_hit_test(&window, 150, 199), HTBOTTOM);
    assert_eq!(nc_hit_test(&window, 0, 0), HTTOPLEFT);
    assert_eq!(nc_hit_test(&window, 299, 0), HTTOPRIGHT);
    assert_eq!(nc_hit_test(&window, 0, 199), HTBOTTOMLEFT);
    assert_eq!(nc_hit_test(&window, 299, 199), HTBOTTOMRIGHT);
    assert_eq!(nc_hit_test(&window, 150, frame + 5), HTCAPTION);
    // Maximized: the caption takes its frame (#896: off the screen
    // there, at -8,-8).
    let maximized = GuestWindow { maximized: true, ..window };
    assert_eq!((nc_hit_test(&maximized, 0, 10), nc_hit_test(&maximized, 150, 0)), (HTCAPTION, HTCAPTION));
}

#[test]
fn programs_set_and_read_the_desktop_wallpaper() {
    use crate::kernel::pe::ImportName;
    use crate::win32::wallpaper::{self, Wallpaper};
    let root = crate::win32::crt::TestDir::drive("spi-wallpaper").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    let picture = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images/base420.jpg")).unwrap();
    std::fs::write(root.join("lake.jpg"), picture).unwrap();
    std::fs::write(root.join("notes.txt"), b"text").unwrap();
    let ctx = ApiContext::default();
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName("SystemParametersInfoA".into()), args, 0).map(|o| o.value).unwrap();
    let read = |memory: &mut Sparse| String::from_utf8(read_cstr(memory, 0x3000)).unwrap();
    // The shell shows the default; a program asks.
    wallpaper::publish(Some(Wallpaper::default()));
    memory.write_bytes(0x3000, &[0xAA; 8]);
    assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 260, 0x3000, 0]), 1);
    assert_eq!(read(&mut memory), "", "no picture");
    // SPI_SETDESKWALLPAPER with SPIF_UPDATEINIFILE | SPIF_SENDCHANGE.
    memory.write_bytes(0x2000, b"C:\\lake.jpg\0");
    assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 3]), 1);
    assert_eq!(read_cstr(&mut memory, 0x2000), b"C:\\lake.jpg", "the program's string is left as it is");
    let (asked, keep, _) = wallpaper::requested_since(0).expect("the shell is told");
    assert_eq!((asked.image.as_str(), keep), ("C:\\lake.jpg", true));
    assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 260, 0x3000, 0]), 1);
    assert_eq!(read(&mut memory), "C:\\lake.jpg");
    // A small buffer gets what fits.
    assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 4, 0x3000, 0]), 1);
    assert_eq!(read(&mut memory), "C:\\");
    // Kept in the user's registry.
    assert_eq!(registry_query_desktop("Wallpaper"), Some(b"C:\\lake.jpg".to_vec()));
    // Not there, or not a picture: FALSE, ERROR_FILE_NOT_FOUND.
    memory.write_bytes(0x2000, b"C:\\gone.jpg\0");
    assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 1]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 2);
    memory.write_bytes(0x2000, b"C:\\notes.txt\0");
    assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 1]), 0);
    // "" removes the picture; without SPIF_UPDATEINIFILE nothing is kept.
    memory.write_bytes(0x2000, b"\0");
    assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 0]), 1);
    assert_eq!(wallpaper::current().unwrap().image, "");
    assert_eq!(registry_query_desktop("Wallpaper"), Some(b"C:\\lake.jpg".to_vec()));
    // SETWALLPAPER_DEFAULT (-1): the user's kept one again.
    assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, u32::MAX, 0]), 1);
    assert_eq!(wallpaper::current().unwrap().image, "C:\\lake.jpg");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

fn registry_query_desktop(value: &str) -> Option<Vec<u8>> {
    crate::win32::registry::query("HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop", value).map(|(_, data)| data)
}

#[test]
fn wsprintf_reads_more_than_six_values() {
    use crate::kernel::pe::ImportName;
    let ctx = ApiContext::default();
    let mut memory = Sparse(Default::default(), 1);
    memory.write_bytes(0x2000, b"%d %d %d %d %d %d %d %dx%d\0");
    let mut args = vec![0x3000, 0x2000];
    args.extend(1..=9);
    args.resize(2 + WSPRINTF_VALUES, 0);
    let out = dispatch(&ctx, &mut memory, &ImportName::ByName("wsprintfA".into()), &args, 0).unwrap();
    assert_eq!(out.arg_count, 0, "the caller pops its arguments");
    assert_eq!(memory.read_bytes(0x3000, 18).unwrap(), b"1 2 3 4 5 6 7 8x9\0");
}
