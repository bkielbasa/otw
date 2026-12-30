//! Tests of the controls shared by several kinds, and their helpers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

struct Flat(Vec<u8>);
impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0
            .get(va as usize..va as usize + len)
            .map(|s| s.to_vec())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0
            .get_mut(va as usize..va as usize + bytes.len())?
            .copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

/// Memory anywhere in the address space, made as it is written.
#[derive(Default)]
pub(super) struct Sparse(std::collections::BTreeMap<u32, u8>);
impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

/// A GDI font of this face and height (a LOGFONT's lfHeight).
pub(super) fn font_handle(ctx: &ApiContext, face: &str, height: i32) -> u32 {
    let lf = LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(lf))
}

/// Takes `edit_with_font`'s client edge off: an edit with no border,
/// its client area the same size.
pub(super) fn no_border(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let w = shared.gui.window_mut(hwnd).unwrap();
    (w.ex_style, w.width, w.height) = (w.ex_style & !0x200, w.width - 4, w.height - 4);
}

/// An edit control of this style and size, given `font` with WM_SETFONT.
pub(super) fn edit_with_font(ctx: &ApiContext, memory: &mut Sparse, style: u32, width: i32, height: i32, font: u32, text: &[u8]) -> u32 {
    let hwnd = 0x240 + 4 * ctx.shared.borrow().gui.windows.len() as u32;
    // (WS_EX_CLIENTEDGE, as the edits Windows was measured with: a
    // client area `width` by `height` inside the edge.)
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, ex_style: 0x200, width: width + 4, height: height + 4, ..Default::default() });
    if font != 0 {
        edit_proc(ctx, memory, hwnd, WM_SETFONT, font, 0);
    }
    let _ = memory.write_bytes(0x3000, &[text, b"\0"].concat());
    edit_proc(ctx, memory, hwnd, WM_SETTEXT, 0, 0x3000);
    hwnd
}

pub(super) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// An edit control whose messages reach the built-in procedure through
/// USER32 (SendMessageA/W, SetWindowTextW...).
pub(super) fn sent_edit(ctx: &ApiContext, style: u32) -> u32 {
    let hwnd = 0x240 + 4 * ctx.shared.borrow().gui.windows.len() as u32;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, width: 200, height: 60, wndproc: EDIT_PROC, ..Default::default() });
    hwnd
}

pub(super) fn call_w(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::unicode::dispatch(ctx, memory, "USER32.dll", name, args, 0).map_or(0, |o| o.value)
}

pub(super) fn write_wide(memory: &mut Sparse, va: u32, text: &str) {
    crate::win32::unicode::write_wide(memory, va, &units(text), true);
}

pub(super) fn read_wide(memory: &mut Sparse, va: u32) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
}

pub(super) fn kept(ctx: &ApiContext, hwnd: u32) -> String {
    String::from_utf16_lossy(&edit_units(ctx.shared.borrow().gui.window(hwnd).unwrap()))
}

/// ComboBoxEx32's procedure in [`classes_ctx`].
pub(super) const COMBO_EX_PROC: u32 = 0x7F00_0500;

/// A process with the built-in classes registered (ComboBoxEx32's too)
/// and their procedures there, so that a control makes the windows it
/// holds and they reach each other.
pub(super) fn classes_ctx() -> ApiContext {
    let procs = [(0x7F00_0100, "OTW_ComboBoxProc"), (0x7F00_0200, "OTW_ListBoxProc"), (0x7F00_0300, "OTW_EditProc"), (0x7F00_0400, "DefWindowProcA"), (0x7F00_0600, "OTW_StaticProc"), (COMBO_EX_PROC, "OTW_ComboBoxExProc")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    user::ensure_builtin_classes(&ctx);
    ctx
}

const LISTBOX_PROC: u32 = 0x7000_0220;
const COMBO_PROC: u32 = 0x7000_0224;
const DEF_PROC: u32 = 0x7000_0228;

/// The built-in controls' procedures and classes, so that windows are
/// made through CreateWindowExA/W and reached through USER32.
pub(super) fn unicode_ctx() -> ApiContext {
    let procs = [
        (BUTTON_PROC, "OTW_ButtonProc"),
        (STATIC_PROC, "OTW_StaticProc"),
        (EDIT_PROC, "OTW_EditProc"),
        (DEF_DLG_PROC, "DefDlgProcA"),
        (LISTBOX_PROC, "OTW_ListBoxProc"),
        (COMBO_PROC, "OTW_ComboBoxProc"),
        (DEF_PROC, "DefWindowProcA"),
    ];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        for (name, wndproc) in [("Button", BUTTON_PROC), ("Static", STATIC_PROC), ("Edit", EDIT_PROC), ("ListBox", LISTBOX_PROC), ("ComboBox", COMBO_PROC), ("Frame", DEF_PROC)] {
            shared.gui.classes.push(crate::win32::GuestClass { name: name.into(), wndproc, ..Default::default() });
        }
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, class: "Frame".into(), wndproc: DEF_PROC, visible: true, width: 300, height: 200, ..Default::default() });
    }
    ctx
}

/// A child of window 0x20 made by CreateWindowExW (`wide`) or
/// CreateWindowExA, its title `title` in that form.
pub(super) fn made(ctx: &ApiContext, memory: &mut Sparse, wide: bool, class: &str, title: &str, style: u32) -> u32 {
    let (class_va, title_va) = (0x2_8000, 0x2_8800);
    if wide {
        write_wide(memory, class_va, class);
        write_wide(memory, title_va, title);
    } else {
        memory.write_bytes(class_va, &[class.as_bytes(), b"\0"].concat()).unwrap();
        memory.write_bytes(title_va, &[crate::win32::unicode::string_to_ansi(title).as_slice(), b"\0"].concat()).unwrap();
    }
    let args = [0, class_va, title_va, WS_CHILD | WS_VISIBLE | style, 10, 10, 250, 40, 0x20, 0, 0, 0];
    if wide {
        call_w(ctx, memory, "CreateWindowExW", &args)
    } else {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named("CreateWindowExA"), &args, 0).map_or(0, |o| o.value)
    }
}

pub(super) fn get_text_w(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32) -> String {
    let _ = memory.write_bytes(0x2_9000, &[0; 256]);
    call_w(ctx, memory, "GetWindowTextW", &[hwnd, 0x2_9000, 64]);
    read_wide(memory, 0x2_9000)
}

pub(super) fn set_text_w(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, text: &str) {
    write_wide(memory, 0x2_3000, text);
    call_w(ctx, memory, "SetWindowTextW", &[hwnd, 0x2_3000]);
}

pub(super) fn dejavu(ctx: &ApiContext) -> Option<(u32, crate::win32::ttfont::Font)> {
    let handle = font_handle(ctx, "DejaVu Sans", -16);
    let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle)?;
    if font.face.win_family != "DejaVu Sans" {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return None;
    }
    Some((handle, font))
}

/// #482: msiexec's progress window: put up with its text, a detail
/// line and a bar it keeps up to date, and Cancel ends it.
#[test]
fn a_progress_window_shows_how_far_it_is_and_can_be_cancelled() {
    struct Screen(Sparse);
    impl GuestMemory for Screen {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn has_host(&self) -> bool {
            true
        }
    }
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    assert!(ProgressWindow::open(&ctx, &mut Sparse::default(), "App", "Installing").is_none(), "no window without a screen");
    // The window as `open` makes it (its controls' procedures are the
    // process's, which a unit test has not got).
    let (dialog, detail, bar) = (0x500, 0x501, 0x502);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        let window = |hwnd: u32, parent: u32, class: &str| crate::win32::GuestWindow { hwnd, parent, class: class.into(), visible: true, width: 360, height: 18, extra: vec![0; 16], ..Default::default() };
        gui.windows.push(crate::win32::GuestWindow { props: vec![("otw_msgbox".into(), 1)], ..window(dialog, 0, "#32770") });
        gui.windows.push(window(detail, dialog, "Static"));
        gui.windows.push(window(bar, dialog, "msctls_progress32"));
    }
    let mut memory = Screen(Sparse::default());
    progress_proc(&ctx, &mut memory, bar, 0x0406, 0, 1000);
    let window = ProgressWindow { dialog, detail, bar };
    let title = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()).unwrap_or_default();
    assert!(!window.update(&ctx, &mut memory, "Copying new files: soffice.exe", 250));
    assert_eq!(title(detail), "Copying new files: soffice.exe");
    assert_eq!(progress_proc(&ctx, &mut memory, bar, 0x0408, 0, 0), 250); // PBM_GETPOS
    assert!(!window.update(&ctx, &mut memory, "Copying new files: Łódź — mergedlo.dll", 5000));
    assert_eq!(progress_proc(&ctx, &mut memory, bar, 0x0408, 0, 0), 1000, "no further than done");
    assert_eq!(title(detail), "Copying new files: Łódź — mergedlo.dll", "a Polish name whole (#714)");
    // Cancel: its button ends it with IDCANCEL, as a message box's do.
    end_dialog(&ctx, dialog, 2);
    assert!(window.cancelled(&ctx));
    assert!(window.update(&ctx, &mut memory, "", 1000));
}

#[test]
fn progress_bars_keep_range_and_position() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x300;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "msctls_progress32".into(),
        width: 200,
        height: 16,
        extra: vec![0; 16],
        ..Default::default()
    });
    let mut send = |msg: u32, wparam: u32, lparam: u32| progress_proc(&ctx, &mut memory, hwnd, msg, wparam, lparam);
    assert_eq!(send(0x0408, 0, 0), 0); // PBM_GETPOS: a new bar is at 0
    assert_eq!(send(0x0406, 0, 1000), 100 << 16); // PBM_SETRANGE32: the old range 0..100, packed
    assert_eq!(send(0x0402, 250, 0), 0); // PBM_SETPOS
    assert_eq!(send(0x0403, 50, 0), 250); // PBM_DELTAPOS
    assert_eq!(send(0x0408, 0, 0), 300);
    send(0x0404, 400, 0); // PBM_SETSTEP
    send(0x0405, 0, 0); // PBM_STEPIT
    assert_eq!(send(0x0408, 0, 0), 700);
    send(0x0402, 5000, 0); // beyond the range: clamped
    assert_eq!(send(0x0408, 0, 0), 1000);
    assert_eq!(send(0x0407, 0, 0), 1000); // PBM_GETRANGE: the maximum
    assert_eq!(send(0x0407, 1, 0), 0); // and the minimum
}

/// #488: a themed program's progress bar is the theme's PP_BAR with
/// PP_FILL inside its content margins (1 each side), as long as the
/// position says, in the colour of its PBM_SETSTATE state (normal,
/// error, paused); PBS_VERTICAL's PP_BARVERT fills from the bottom.
/// PBM_SETSTATE answers the state before. Unthemed: the classic
/// blocks in COLOR_HIGHLIGHT in a sunken bar.
#[test]
fn a_themed_progress_bar_draws_the_themes_bar_and_fill_in_its_state() {
    use crate::win32::uxtheme::look::{self, Class};
    let make = |themed: bool, style: u32, (width, height): (i32, i32)| {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, class: "msctls_progress32".into(), style, width, height, visible: true, extra: vec![0; 16], ..Default::default() });
        ctx
    };
    let at = |ctx: &ApiContext, x: i32, y: i32| ctx.shared.borrow().gdi.surfaces[&0x300].get(x, y).unwrap() & 0xFF_FFFF;
    let mut memory = Sparse::default();
    let ctx = make(true, 0, (200, 16));
    progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0); // PBM_SETPOS: half
    progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
    let bar = look::look(Class::Progress, 1, 1).unwrap();
    assert_eq!(at(&ctx, 0, 8), bar.border.unwrap(), "the bar's outline");
    assert_eq!(at(&ctx, 150, 8), bar.fill.unwrap(), "the track");
    assert_eq!(at(&ctx, 1, 8), look::look(Class::Progress, 5, 1).unwrap().fill.unwrap(), "the fill inside the outline");
    assert_eq!(at(&ctx, 98, 8), look::look(Class::Progress, 5, 1).unwrap().fill.unwrap(), "half of the 198 inside");
    assert_eq!(at(&ctx, 100, 8), bar.fill.unwrap());
    assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 1, "PBST_NORMAL");
    assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0410, 2, 0), 1, "PBM_SETSTATE error: the state before");
    assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 2);
    progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
    assert_eq!(at(&ctx, 50, 8), look::PROGRESS_ERROR, "an error's fill");
    progress_proc(&ctx, &mut memory, 0x300, 0x0410, 3, 0);
    progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
    assert_eq!(at(&ctx, 50, 8), look::PROGRESS_PAUSED, "paused");
    assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0410, 7, 0), 3, "no such state: kept");
    assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 3);
    // Vertical: from the bottom.
    let ctx = make(true, PBS_VERTICAL, (16, 102));
    progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0);
    progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
    let fill = look::look(Class::Progress, 6, 1).unwrap().fill.unwrap();
    assert_eq!((at(&ctx, 8, 100), at(&ctx, 8, 52), at(&ctx, 8, 49)), (fill, fill, look::look(Class::Progress, 2, 1).unwrap().fill.unwrap()));
    assert_eq!(progress_fill(Rect::new(1, 1, 199, 15), false, (0, 100, 150)), Rect::new(1, 1, 199, 15), "no further than full");
    // Unthemed: blocks in the highlight colour in a sunken bar.
    let ctx = make(false, 0, (200, 16));
    progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0);
    progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
    assert_eq!((at(&ctx, 0, 8), at(&ctx, 3, 8), at(&ctx, 150, 8)), (0x7A7A7A, sys_color(13), sys_color(15)));
}

/// #488: a themed program's combo box draws the theme's frame
/// (CP_BORDER: the accent while focused) and drop-down button
/// (CP_DROPDOWNBUTTONRIGHT, pressed while its list is down); a
/// drop-down list's field is the CP_READONLY face. Unthemed: the
/// classic sunken field and raised button, in the same places.
#[test]
fn a_themed_combo_box_draws_the_themes_frame_and_button() {
    use crate::win32::uxtheme::look::{self, Class};
    assert_eq!(combo_theme_states(false, false, false), (1, 1, 1));
    assert_eq!(combo_theme_states(false, true, true), (3, 3, 3));
    assert_eq!(combo_theme_states(true, true, true), (4, 4, 4));
    let paint_with = |themed: bool, kind: u32, dropped: bool| {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut memory = Sparse::default();
        let mut window = crate::win32::GuestWindow { hwnd: 0x300, class: "ComboBox".into(), style: kind, width: 150, height: 21, visible: true, ..Default::default() };
        window.control.dropped = dropped;
        ctx.shared.borrow_mut().gui.windows.push(window);
        let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x300], 0).unwrap().value;
        combo_paint(&ctx, &mut memory, 0x300, hdc);
        let surface = ctx.shared.borrow().gdi.surfaces[&0x300].clone();
        surface
    };
    let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
    let button_x = 150 - 1 - crate::win32::user::SCROLL_SIZE + 3;
    let s = paint_with(true, 2, false);
    assert_eq!(at(&s, 0, 10), look::look(Class::ComboBox, 4, 1).unwrap().border.unwrap(), "CP_BORDER's outline");
    assert_eq!(at(&s, 10, 3), look::FIELD, "the field");
    assert_eq!(at(&s, button_x, 3), at(&s, 10, 3), "a normal drop-down button: flat on the field");
    let s = paint_with(true, 2, true);
    assert_eq!(at(&s, button_x, 3), look::look(Class::ComboBox, 6, 3).unwrap().fill.unwrap(), "pressed while dropped");
    let s = paint_with(true, 3, false);
    assert_eq!(at(&s, 10, 3), look::look(Class::ComboBox, 5, 1).unwrap().fill.unwrap(), "a drop-down list's face");
    let s = paint_with(false, 2, false);
    assert_eq!((at(&s, 0, 10), at(&s, button_x - 4, 10)), (0x7A7A7A, sys_color(16)), "unthemed: sunken field, the button's outline");
}

#[test]
fn extended_combo_boxes_take_items_and_text() {
    let ctx = classes_ctx();
    let mut memory = Sparse::default();
    let hwnd = 0x100;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "ComboBoxEx32".into(),
        wndproc: COMBO_EX_PROC,
        style: 0x0000_0042, // CBS_DROPDOWN | CBS_AUTOHSCROLL
        width: 200,
        height: 21,
        ..Default::default()
    });
    assert!(is_combo_class("comboboxex32"));
    // CBEM_GETCOMBOCONTROL: the ComboBox it holds (#2343).
    let inner = combo_ex_proc(&ctx, &mut memory, hwnd, 0x0406, 0, 0);
    assert_eq!(ctx.shared.borrow().gui.window(inner).map(|w| (w.class.clone(), w.parent)), Some(("ComboBox".into(), hwnd)), "CBEM_GETCOMBOCONTROL");
    // CBEM_GETEDITCONTROL: its edit (#861), the ComboBox's child with
    // the control's id.
    let edit = combo_ex_proc(&ctx, &mut memory, hwnd, 0x0407, 0, 0);
    assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| (w.class.clone(), w.parent, w.id)), Some(("Edit".into(), inner, 0)));
    // CBEM_INSERTITEMW with a COMBOBOXEXITEM (32-bit layout).
    let (item, text) = (0x2_1000, 0x2_1100);
    let units: Vec<u8> = "C:\\".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(text, &units);
    for (offset, value) in [(0, CBEIF_TEXT), (4, u32::MAX), (8, text)] {
        memory.write_u32(item + offset, value);
    }
    assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x040B, 0, item), 0);
    assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x0146, 0, 0), 1); // CB_GETCOUNT
    // CBEM_GETITEMW of item 0 into a buffer.
    let buffer = 0x2_1200;
    for (offset, value) in [(0, CBEIF_TEXT), (4, 0), (8, buffer), (12, 16)] {
        memory.write_u32(item + offset, value);
    }
    assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x040D, 0, item), 1);
    assert_eq!(crate::win32::unicode::read_wstr(&mut memory, buffer), "C:\\".encode_utf16().collect::<Vec<_>>());
    // The edit field's text.
    memory.write_bytes(0x2_1300, b"C:\\Program Files\\\0");
    combo_ex_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_1300);
    assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().text, b"C:\\Program Files\\");
    assert_eq!(combo_text(&ctx, hwnd), b"C:\\Program Files\\");
}

#[test]
fn bitmap_statics_show_the_image_they_are_given() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x400;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Static".into(),
        style: 0x5000_000E, // WS_CHILD | WS_VISIBLE | SS_BITMAP
        width: 4,
        height: 3,
        ..Default::default()
    });
    let mut picture = gfx::Surface::new(2, 2, 24);
    for (x, y, color) in [(0, 0, 0xFF0000), (1, 0, 0x00FF00), (0, 1, 0x0000FF), (1, 1, 0xFFFFFF)] {
        picture.put(x, y, color);
    }
    let bitmap = ctx
        .shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: picture, dib: None }));
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETIMAGE, 0, bitmap), 0);
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 0, 0), bitmap);
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETIMAGE, 2, 0x1234), 0); // cursors: not kept
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 0, 0), bitmap);

    // Painted into a 4x3 memory bitmap that starts black.
    let target = ctx
        .shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(4, 3, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
        gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
    };
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    let window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
    paint_static_bitmap(&ctx, &mut memory, &window, hdc);
    let pixels = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        [s.get(0, 0), s.get(1, 0), s.get(0, 1), s.get(1, 1), s.get(3, 2)]
    };
    assert_eq!(
        pixels(&ctx),
        [Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF), Some(0)]
    );
    // SS_REALSIZECONTROL stretches it over the whole control.
    // (Such a one keeps its size when given the bitmap, #2261.)
    let mut stretched = window.clone();
    stretched.style |= 0x40;
    (stretched.width, stretched.height) = (4, 3);
    paint_static_bitmap(&ctx, &mut memory, &stretched, hdc);
    assert_eq!(pixels(&ctx)[4], Some(0xFFFFFF));
    // A DIB section's picture is the bits the program wrote (#2986).
    memory.write_bytes(0x7000, &[0x12, 0x34, 0x56, 0].repeat(4));
    let section = gdi::DibSection { bits: 0x7000, bpp: 32, width: 2, height: 2, colors: Vec::new(), masks: None };
    let written = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(2, 2, 24), dib: Some(section) }));
    let mut window = window;
    window.control.check = written;
    paint_static_bitmap(&ctx, &mut memory, &window, hdc);
    assert_eq!(pixels(&ctx)[..4], [Some(0x563412); 4]);
}

#[test]
fn icon_statics_draw_their_icon_over_their_background() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x500;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Static".into(),
        style: 0x5000_0003, // WS_CHILD | WS_VISIBLE | SS_ICON
        width: 40,
        height: 40,
        ..Default::default()
    });
    // A 2x2 icon: red, a transparent pixel, then two blue ones.
    let image = crate::win32::icon::IconImage {
        width: 2,
        height: 2,
        pixels: vec![Some(0xFF0000), None, Some(0x0000FF), Some(0x0000FF)],
    };
    let icon = 0x0050_0123;
    ctx.shared.borrow_mut().gui.icons.insert(
        icon,
        crate::win32::icon::Icon { large: image.clone(), small: image },
    );
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETICON, icon, 0), 0);
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETICON, 0, 0), icon);
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 1, 0), icon);

    let target = ctx
        .shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(40, 40, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
        gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
    };
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    // (Resized by the program after it took the icon's size, #2261.)
    let mut window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
    (window.width, window.height) = (40, 40);
    paint_static_icon(&ctx, &mut memory, &window, hdc);
    let shared = ctx.shared.borrow();
    let s = shared.gdi.bitmap_surface(target).unwrap();
    let background = sys_color(15);
    // Scaled to the standard 32 pixels at the top left; its
    // transparent corner and the rest of the control show the background.
    assert_eq!(s.get(0, 0), Some(0xFF0000));
    assert_eq!(s.get(20, 0), Some(background));
    assert_eq!(s.get(0, 20), Some(0x0000FF));
    assert_eq!(s.get(31, 31), Some(0x0000FF));
    assert_eq!(s.get(35, 35), Some(background));
}

#[test]
fn rich_edits_take_unicode_and_rtf_streams() {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    assert_eq!(streamed_text(1, b"plain".to_vec()), b"plain");
    assert_eq!(streamed_text(0x11, wide("COPYING\r\n")), b"COPYING\r\n");
    let mut with_bom = vec![0xFF, 0xFE];
    with_bom.extend(wide("Hi"));
    assert_eq!(streamed_text(1, with_bom), b"Hi");
    assert_eq!(streamed_text(2, b"{\\rtf1 Hello\\par}".to_vec()), b"Hello\r\n");
    assert_eq!(streamed_text(0x11, wide("{\\rtf1 Hi}")), b"Hi");
}

#[test]
fn printf_formats_common_specifiers() {
    let mut memory = Flat(vec![0; 64]);
    memory.write_bytes(16, b"Paint\0");
    let out = format_printf(
        &mut memory,
        b"%s %d%% %04x %-3c|",
        &[16, (-5i32) as u32, 0xAB, b'z' as u32],
        None,
    );
    assert_eq!(out, b"Paint -5% 00ab z  |");
}

#[test]
fn printf_widths_a_program_got_wrong_make_no_text_of_gigabytes() {
    // #348: wsprintf("%*d", -3, 7) is "7  " (a negative width is the
    // '-' flag), not 2^64 spaces; a width of 2^31 and a precision of
    // 2^31 make a million characters at most; %.*f past 65535 digits
    // does not panic.
    let mut memory = Flat(vec![0; 64]);
    assert_eq!(format_printf(&mut memory, b"%*d|", &[(-3i32) as u32, 7], None), b"7  |");
    assert_eq!(format_printf(&mut memory, b"%*d", &[0x7FFF_FFFF, 7], None).len(), PRINTF_LARGEST);
    assert_eq!(format_printf(&mut memory, b"%99999999999999999999999d", &[7], None).len(), PRINTF_LARGEST);
    let bits = 1.5f64.to_bits();
    let out = format_printf(&mut memory, b"%.*f", &[0x7FFF_FFFF, bits as u32, (bits >> 32) as u32], None);
    assert_eq!(out.len(), 2 + u16::MAX as usize);
}

/// A program's memory: its procedures (at [`PROGRAM_PROC`]) note every
/// message they are sent and answer 0 (a dialog procedure: not
/// handled).
#[derive(Default)]
pub(super) struct Program {
    pub(super) memory: Sparse,
    pub(super) sent: Vec<(u32, u32, u32, u32)>,
}

pub(super) const PROGRAM_PROC: u32 = 0x40_9000;
pub(super) const BUTTON_PROC: u32 = 0x7000_0200;
pub(super) const STATIC_PROC: u32 = 0x7000_0204;
pub(super) const EDIT_PROC: u32 = 0x7000_0208;
pub(super) const DEF_DLG_PROC: u32 = 0x7000_020C;

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        self.sent.push((args[0], args[1], args[2], args[3]));
        Some(0)
    }
}

impl Program {
    /// The buttons pressed: the WM_COMMAND BN_CLICKEDs the program's
    /// procedures were sent (and forget all it was sent): (window, id,
    /// notification, control). Focus notifications (EN_SETFOCUS) are
    /// left out.
    pub(super) fn commands(&mut self) -> Vec<(u32, u32, u32, u32)> {
        let commands = self.sent.iter().filter(|m| m.1 == WM_COMMAND && m.2 >> 16 == BN_CLICKED).map(|m| (m.0, m.2 & 0xFFFF, m.2 >> 16, m.3)).collect();
        self.sent.clear();
        commands
    }
}

pub(super) fn with_controls() -> ApiContext {
    ApiContext {
        procs: std::rc::Rc::new(
            [(BUTTON_PROC, "OTW_ButtonProc"), (STATIC_PROC, "OTW_StaticProc"), (EDIT_PROC, "OTW_EditProc"), (DEF_DLG_PROC, "DefDlgProcA")]
                .into_iter()
                .map(|(va, name)| (va, name.to_string()))
                .collect(),
        ),
        ..ApiContext::default()
    }
}

/// Children of `parent`, given in creation (tab) order.
pub(super) fn add_children(ctx: &ApiContext, parent: u32, children: &[(u32, &str, u32, &str, u32, bool)]) {
    // The newest child is first among its siblings (as CreateWindow
    // leaves them).
    for &(hwnd, class, style, title, id, visible) in children.iter().rev() {
        let wndproc = match class {
            "Button" => BUTTON_PROC,
            "Static" => STATIC_PROC,
            _ => EDIT_PROC,
        };
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            parent,
            class: class.into(),
            style: WS_CHILD | style,
            title: title.into(),
            id,
            visible,
            wndproc,
            width: 80,
            height: 20,
            ..Default::default()
        });
    }
}

/// A program whose window procedure keeps the DRAWITEMSTRUCTs it is
/// sent (WM_DRAWITEM): CtlType, CtlID, itemID, itemAction, itemState,
/// rcItem and itemData.
#[derive(Default)]
pub(super) struct DrawItems {
    pub(super) memory: Sparse,
    pub(super) drawn: Vec<([u32; 5], (i32, i32, i32, i32), u32)>,
    /// Each WM_MEASUREITEM: wParam and the MEASUREITEMSTRUCT's six
    /// fields; `answer` its itemHeight (0: left alone).
    pub(super) measured: Vec<(u32, [u32; 6])>,
    pub(super) answer: u32,
}

impl GuestMemory for DrawItems {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        if args[1] == 0x002B {
            let d = self.memory.read_bytes(args[3], 48).unwrap();
            let at = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
            self.drawn.push(([at(0), at(1), at(2), at(3), at(4)], (at(7) as i32, at(8) as i32, at(9) as i32, at(10) as i32), at(11)));
        }
        if args[1] == WM_MEASUREITEM {
            let d = self.memory.read_bytes(args[3], 24).unwrap();
            let at = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
            self.measured.push((args[2], [at(0), at(1), at(2), at(3), at(4), at(5)]));
            if self.answer != 0 {
                self.memory.write_u32(args[3] + 16, self.answer).unwrap();
            }
            return Some(1);
        }
        Some(0)
    }
}

/// UTF-16 of `text` and its terminator.
pub(super) fn wide_z(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A dialog template of `style`, 100 x 60 dialog units, naming `font`
/// (points, weight, italic, charset, face; DLGTEMPLATE keeps the
/// points and face only) when given, with one push button, id 1,
/// "OK", at (7, 7), 50 x 14. A DLGTEMPLATEEX when `extended`.
pub(super) fn dialog_template(style: u32, extended: bool, font: Option<(u16, u16, u8, u8, &str)>) -> Vec<u8> {
    let mut t = Vec::new();
    let style = if font.is_some() { style | DS_SETFONT } else { style };
    if extended {
        t.extend_from_slice(&1u16.to_le_bytes());
        t.extend_from_slice(&0xFFFFu16.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes()); // helpID
        t.extend_from_slice(&0u32.to_le_bytes()); // exStyle
        t.extend_from_slice(&style.to_le_bytes());
    } else {
        t.extend_from_slice(&style.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
    }
    for value in [1u16, 0, 0, 100, 60, 0, 0] {
        t.extend_from_slice(&value.to_le_bytes()); // items, x, y, cx, cy, menu, class
    }
    t.extend(wide_z("Setup"));
    if let Some((points, weight, italic, charset, face)) = font {
        t.extend_from_slice(&points.to_le_bytes());
        if extended {
            t.extend_from_slice(&weight.to_le_bytes());
            t.extend_from_slice(&[italic, charset]);
        }
        t.extend(wide_z(face));
    }
    while t.len() % 4 != 0 {
        t.push(0);
    }
    if extended {
        t.extend_from_slice(&0u32.to_le_bytes()); // helpID
        t.extend_from_slice(&0u32.to_le_bytes()); // exStyle
        t.extend_from_slice(&0x5001_0001u32.to_le_bytes()); // BS_DEFPUSHBUTTON
    } else {
        t.extend_from_slice(&0x5001_0001u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
    }
    for value in [7u16, 7, 50, 14] {
        t.extend_from_slice(&value.to_le_bytes());
    }
    if extended {
        t.extend_from_slice(&1u32.to_le_bytes());
    } else {
        t.extend_from_slice(&1u16.to_le_bytes());
    }
    t.extend_from_slice(&0xFFFFu16.to_le_bytes());
    t.extend_from_slice(&0x0080u16.to_le_bytes()); // Button
    t.extend(wide_z("OK"));
    t.extend_from_slice(&0u16.to_le_bytes()); // no creation data
    t
}

pub(super) fn parsed(bytes: &[u8]) -> DialogTemplate {
    let mut memory = Sparse::default();
    memory.write_bytes(0x1000, bytes).unwrap();
    parse_template(&mut memory, 0x1000).unwrap()
}

/// #510: a check box's and a group box's labels, and a list box's
/// items, are drawn in the control's TrueType font (a dialog in
/// Tahoma gives them theirs), as wide as GDI measures them in it; in a
/// raster font (MS Sans Serif) they keep the bitmap face.
#[test]
fn check_boxes_group_boxes_and_list_boxes_draw_in_their_truetype_font() {
    let label = "WWWWWWWWWW";
    for face in ["MS Shell Dlg 2", "MS Sans Serif"] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let font = font_handle(&ctx, face, -11);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 300, height: 200, ..Default::default() });
        for (hwnd, class, style, y, height) in [(0x31, "Button", 3, 10, 15), (0x32, "Button", 7, 40, 40), (0x33, "ListBox", 0x40, 100, 60)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: class.into(),
                title: label.into(),
                style: WS_CHILD | WS_VISIBLE | style,
                x: 10,
                y,
                width: 250,
                height,
                font,
                visible: true,
                ..Default::default()
            });
        }
        listbox_proc(&ctx, &mut memory, 0x33, WM_CREATE, 0, 0);
        memory.write_bytes(0x1000, &[label.as_bytes(), b"\0"].concat()).unwrap();
        listbox_proc(&ctx, &mut memory, 0x33, 0x0180, 0, 0x1000); // LB_ADDSTRING
        let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
        let (hdc, list_dc) = (get_dc(&mut memory, 0x31), get_dc(&mut memory, 0x33));
        paint_button(&ctx, &mut memory, 0x31, hdc);
        let group_dc = get_dc(&mut memory, 0x32);
        paint_button(&ctx, &mut memory, 0x32, group_dc);
        listbox_paint(&ctx, &mut memory, 0x33, list_dc);
        // How wide the label is in the font (TrueType) or in the bitmap face.
        let truetype = control_truetype(&ctx, 0x31);
        assert_eq!(truetype, face == "MS Shell Dlg 2");
        let width = if truetype { gdi::text_extent(&ctx, hdc, label.as_bytes()).0 } else { user::text_width(label.as_bytes()) };
        if truetype {
            assert!((width - user::text_width(label.as_bytes())).abs() > 6, "{width}: the faces differ in width");
        }
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        // The rightmost dark (text) pixel in rows top..bottom, right of `from`.
        let right = |from: i32, top: i32, bottom: i32| {
            (from..300).rev().find(|&x| (top..bottom).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300)))
        };
        // The check box's label starts 13 + width("0") / 2 + 2 = 18 pixels in; the group box's 9; the list's items 2.
        for (name, left, top, bottom) in [("check box", 10 + 18, 10, 25), ("group box", 10 + 9, 40, 40 + 12), ("list box", 10 + 2, 100, 100 + 14)] {
            let end = right(left + 1, top, bottom).unwrap_or(0);
            assert!((left + width - 4..=left + width).contains(&end), "{face}: {name}'s text ends at {end}, {width} pixels from {left}");
        }
    }
}

/// #557, #558: WinForms' ComboBox is a window of its own class
/// (`WindowsForms10.COMBOBOX.app...`, a managed procedure passing on
/// to the combo's through CallWindowProc) in CBS_DROPDOWNLIST (3),
/// whose bit 2 is LBS_SORT's: taken for a list box, its CB_ADDSTRINGs
/// were sorted, and its WS_VSCROLL drew a bar beside its field. The
/// combo's procedure makes it a combo: it keeps the order items come
/// in unless CBS_SORT (0x100), CB_SETCURSEL shows the item its list
/// highlights, and it has no scroll bar of its own.
#[test]
fn a_superclassed_drop_down_list_combo_keeps_its_items_in_order() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    for (hwnd, sort) in [(0x31, 0), (0x32, 0x100)] {
        // WS_VSCROLL | CBS_HASSTRINGS | CBS_AUTOHSCROLL | CBS_DROPDOWNLIST.
        let style = WS_CHILD | user::WS_VSCROLL | 0x200 | 0x40 | 3 | sort;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "WindowsForms10.COMBOBOX.app.0.141b42a_r8_ad1".into(), style, width: 220, height: 21, visible: true, ..Default::default() });
        assert_eq!(combo_proc(&ctx, &mut memory, hwnd, 0x0146, 0, 0), 0); // CB_GETCOUNT: its first message
        for (at, text) in [(0x1000, "Wil mm\0"), (0x1100, "Second item\0"), (0x1200, "Third\0")] {
            memory.write_bytes(at, text.as_bytes()).unwrap();
            combo_proc(&ctx, &mut memory, hwnd, 0x0143, 0, at); // CB_ADDSTRING
        }
        assert_eq!(combo_proc(&ctx, &mut memory, hwnd, 0x014E, 0, 0), 0); // CB_SETCURSEL
    }
    let state = |hwnd: u32| {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(hwnd).unwrap();
        // (Its items and selection are its list window's, #861.)
        let list = shared.gui.window(w.control.combo_list).unwrap();
        let items: Vec<String> = list.control.items.iter().map(|(t, _, _)| String::from_utf8_lossy(t).into_owned()).collect();
        (items, list.control.selected, String::from_utf8_lossy(&w.text).into_owned())
    };
    assert_eq!(state(0x31), (vec!["Wil mm".into(), "Second item".into(), "Third".into()], 0, "Wil mm".into()), "in the order added");
    assert_eq!(state(0x32), (vec!["Second item".into(), "Third".into(), "Wil mm".into()], 0, "Second item".into()), "CBS_SORT");
    let window = ctx.shared.borrow().gui.window(0x31).cloned().unwrap();
    assert_eq!(user::nc_insets(&window).2, 0, "no scroll bar beside the field");
}

/// #569: a drop-down combo box's field is as high as its font's cell
/// and two pixels (CB_GETITEMHEIGHT -1), its window the field and a
/// 3-pixel frame above and below: 21 pixels for MS Sans Serif or
/// Tahoma 8, taller for a larger font or the System font. WM_SETFONT
/// closes it to the new field, and CB_SETITEMHEIGHT -1 sets the field.
#[test]
fn a_combo_boxs_field_is_as_high_as_its_font() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let combo = 0x31;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "Dialog".into(), width: 400, height: 300, visible: true, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, parent: 0x30, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 200, visible: true, ..Default::default() });
    let height = |ctx: &ApiContext| ctx.shared.borrow().gui.window(combo).unwrap().height;
    // No WM_SETFONT: the System font (as before a dialog's font comes).
    let system = gfx::system_face().height;
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), (system + 2) as u32, "CB_GETITEMHEIGHT -1");
    assert_eq!(combo_closed_height(&ctx, 0), system + 8, "a combo being made");
    for (face, size) in [("MS Sans Serif", -11), ("MS Shell Dlg 2", -11)] {
        let font = font_handle(&ctx, face, size);
        combo_proc(&ctx, &mut memory, combo, WM_SETFONT, font, 0);
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), 15, "{face}: CB_GETITEMHEIGHT -1");
        assert_eq!(height(&ctx), 21, "{face}: closed to its field");
    }
    let large = font_handle(&ctx, "MS Shell Dlg 2", -20);
    let cell = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), large).unwrap().text_metrics().height;
    assert!(cell > 13);
    combo_proc(&ctx, &mut memory, combo, WM_SETFONT, large, 0);
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), (cell + 2) as u32);
    assert_eq!(height(&ctx), cell + 8, "a larger font, a taller field");
    // CB_SETITEMHEIGHT -1: the field's height, the combo closes to it.
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0153, u32::MAX, 30), 0);
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), 30);
    assert_eq!(height(&ctx), 36);
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0153, u32::MAX, 0), u32::MAX, "CB_ERR");
    assert_eq!(height(&ctx), 36);
}

/// The list window of the combo box `combo`, given `items`, its second
/// selected, dropped (CB_SHOWDROPDOWN) and painted.
fn drop_list_of(ctx: &ApiContext, memory: &mut Sparse, combo: u32, items: &[&str]) -> u32 {
    let popup = list_of(ctx, combo);
    assert_ne!(popup, combo, "the combo has a list window");
    if let Some(list) = ctx.shared.borrow_mut().gui.window_mut(popup) {
        list.control.items = items.iter().map(|t| (t.as_bytes().to_vec(), 0, Vec::new())).collect();
    }
    combo_proc(ctx, memory, combo, 0x014E, 1, 0);
    combo_proc(ctx, memory, combo, 0x014F, 1, 0);
    assert_eq!(combo_proc(ctx, memory, combo, 0x0157, 0, 0), 1, "CB_GETDROPPEDSTATE");
    assert_eq!(ctx.shared.borrow().gui.capture, popup, "the dropped list has the mouse");
    listbox_proc(ctx, memory, popup, WM_PAINT, 0, 0);
    popup
}

/// #546: a combo box's drop-down list draws its items in the combo's
/// TrueType font (a dialog's Tahoma), as wide as GDI measures them,
/// in rows as high as the font's cell (CB_GETITEMHEIGHT), and a point
/// picks the row under it; a raster font keeps the bitmap face and
/// the list box's 14-pixel rows.
#[test]
fn a_combo_boxs_drop_down_list_draws_in_its_truetype_font() {
    let label = "WWWWWWWWWW";
    for face in ["MS Shell Dlg 2", "MS Sans Serif"] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let font = font_handle(&ctx, face, -11);
        let combo = 0x31;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 21, font, visible: true, control: crate::win32::ControlState { drop_height: 120, ..Default::default() }, ..Default::default() });
        let truetype = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font);
        assert_eq!(truetype.is_some(), face == "MS Shell Dlg 2");
        let height = combo_list_item_height(&ctx, combo);
        match &truetype {
            Some(font) => assert_eq!(height, font.text_metrics().height, "{face}: the font's cell"),
            None => assert_eq!(height, LB_ITEM_HEIGHT),
        }
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, 0, 0), height as u32, "CB_GETITEMHEIGHT");
        let popup = drop_list_of(&ctx, &mut memory, combo, &[label, "Two", "Three"]);
        {
            let shared = ctx.shared.borrow();
            let list = shared.gui.window(popup).unwrap();
            assert_eq!((list.width, list.height, list.visible), (250, 3 * height + 2, true), "{face}: three rows in its border");
            assert_eq!([lb_row_at(list, 0), lb_row_at(list, height - 1), lb_row_at(list, height), lb_row_at(list, 3 * height)], [0, 0, 1, -1]);
        }
        let width = match &truetype {
            Some(font) => font.ansi_width(label.as_bytes()),
            None => user::text_width(label.as_bytes()),
        };
        if truetype.is_some() {
            assert!((width - user::text_width(label.as_bytes())).abs() > 6, "{width}: the faces differ in width");
        }
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&popup).unwrap();
        // The second row is highlighted from 1 + height for height rows.
        let highlight = sys_color(13);
        assert_eq!(surface.get(200, 1 + height), Some(highlight), "{face}");
        assert_eq!(surface.get(200, height + height), Some(highlight), "{face}");
        assert_ne!(surface.get(200, height), Some(highlight), "{face}");
        assert_ne!(surface.get(200, 1 + 2 * height), Some(highlight), "{face}");
        // The first item's text ends where its width in the font says.
        let end = (4..249).rev().find(|&x| (1..1 + height).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300))).unwrap_or(0);
        assert!((3 + width - 4..=3 + width).contains(&end), "{face}: the item ends at {end}, {width} pixels from 3");
    }
}

/// #549 with #546: a combo box never sent WM_SETFONT drops down its
/// list in the System font, as Windows' does: no TrueType face, rows
/// of the System face's 16 pixels (CB_GETITEMHEIGHT), its items as
/// wide as that face measures them.
#[test]
fn a_combo_box_with_no_font_drops_down_its_list_in_the_system_font() {
    let label = "Mmmmmmmmmm";
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let combo = 0x31;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 21, visible: true, control: crate::win32::ControlState { drop_height: 120, ..Default::default() }, ..Default::default() });
    let system = gfx::system_face();
    assert!(combo_list_font(&ctx, combo).is_none(), "the System font is raster");
    let height = combo_list_item_height(&ctx, combo);
    assert_eq!(height, system.height.max(LB_ITEM_HEIGHT));
    assert_eq!(height, 16);
    assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, 0, 0), 16, "CB_GETITEMHEIGHT");
    let popup = drop_list_of(&ctx, &mut memory, combo, &[label, "Two"]);
    assert_eq!(ctx.shared.borrow().gui.window(popup).map(|w| (w.width, w.height)), Some((250, 2 * height + 2)));
    let width = user::text_width_in(system, label.as_bytes());
    assert!(width > user::text_width(label.as_bytes()) + 10, "{width}: wider than MS Sans Serif 8");
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.surfaces.get(&popup).unwrap();
    assert_eq!(surface.get(200, 1 + height), Some(sys_color(13)), "the second row highlighted from 1 + 16");
    assert_ne!(surface.get(200, height), Some(sys_color(13)));
    let end = (4..249).rev().find(|&x| (1..1 + height).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300))).unwrap_or(0);
    assert!((3 + width - 4..=3 + width).contains(&end), "the item ends at {end}, {width} pixels from 3");
}

/// #549: a control never sent WM_SETFONT draws in the System font, as
/// Windows' controls do (a font-less dialog's, #545, or one made with
/// CreateWindow): its DC gets SYSTEM_FONT, a check box's and group
/// box's labels and a list box's items are in the System face (16
/// pixels, bold, 8 x 16 base units), a list box's rows and an edit
/// control's lines are its 16 pixels, while WM_GETFONT stays 0; a
/// control given a font (MS Sans Serif 8) keeps it.
#[test]
fn a_control_with_no_font_draws_in_the_system_font() {
    let label = "Mmmmmmmmmm";
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let raster = font_handle(&ctx, "MS Sans Serif", -11);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 300, height: 200, ..Default::default() });
    for (hwnd, class, style, y, height, font) in [(0x31, "Button", 3, 10, 20, 0), (0x32, "Button", 7, 40, 40, 0), (0x33, "ListBox", 0x40, 100, 60, 0), (0x34, "Button", 3, 170, 20, raster)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            parent: 0x20,
            class: class.into(),
            title: label.into(),
            style: WS_CHILD | WS_VISIBLE | style,
            x: 10,
            y,
            width: 250,
            height,
            font,
            visible: true,
            ..Default::default()
        });
    }
    let system = gfx::system_face();
    assert!(core::ptr::eq(control_face(&ctx, 0x31), system));
    assert!(!control_truetype(&ctx, 0x31));
    assert_eq!(control_face(&ctx, 0x34).height, 13, "MS Sans Serif 8 keeps its face");
    assert_eq!(button_proc(&ctx, &mut memory, 0x31, WM_GETFONT, 0, 0), 0, "WM_GETFONT stays 0");
    listbox_proc(&ctx, &mut memory, 0x33, WM_CREATE, 0, 0);
    memory.write_bytes(0x1000, &[label.as_bytes(), b"\0"].concat()).unwrap();
    listbox_proc(&ctx, &mut memory, 0x33, 0x0180, 0, 0x1000); // LB_ADDSTRING
    assert_eq!(listbox_proc(&ctx, &mut memory, 0x33, 0x01A1, 0, 0), 16, "LB_GETITEMHEIGHT: the System font's cell");
    let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
    let hdc = get_dc(&mut memory, 0x31);
    paint_button(&ctx, &mut memory, 0x31, hdc);
    assert_eq!(ctx.shared.borrow().gdi.dcs.get(&hdc).unwrap().attrs.font, SYSTEM_FONT, "the DC's font");
    let group_dc = get_dc(&mut memory, 0x32);
    paint_button(&ctx, &mut memory, 0x32, group_dc);
    let list_dc = get_dc(&mut memory, 0x33);
    listbox_paint(&ctx, &mut memory, 0x33, list_dc);
    let width = user::text_width_in(system, label.as_bytes());
    assert!(width > user::text_width(label.as_bytes()) + 10, "{width}: the System face is wider than MS Sans Serif 8");
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.surfaces.get(&0x20).unwrap();
    let dark = |x: i32, y: i32| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300);
    let right = |from: i32, top: i32, bottom: i32| (from..300).rev().find(|&x| (top..bottom).any(|y| dark(x, y)));
    // The check box's label starts 13 + width("0") / 2 + 2 = 19 pixels in, the group box's 9, the list's items 2.
    for (name, left, top, bottom) in [("check box", 10 + 19, 10, 30), ("group box", 10 + 9, 40, 40 + 14), ("list box", 10 + 2, 100, 100 + 16)] {
        let end = right(left + 1, top, bottom).unwrap_or(0);
        assert!((left + width - 4..=left + width).contains(&end), "{name}'s text ends at {end}, {width} pixels from {left}");
    }
    drop(shared);
    // An edit control with no font: lines of 16 pixels, measured in the face.
    let font = EditFont::of(&ctx.shared.borrow(), 0);
    assert!(!font.truetype);
    assert_eq!((font.height, font.average, font.width(b"Wil")), (16, 8, system.text_width(b"Wil")));
}

/// #780: WM_PRINTCLIENT(PRF_CLIENT) to a built-in control that has a
/// child (a toolbar in a rebar) gives the control as it paints
/// itself, under its child too: not the child's pixels, which the
/// screen keeps, nor its own update region lost. With PRF_CHILDREN the
/// child is in the picture, as before.
#[test]
fn a_controls_printed_client_area_leaves_out_its_children() {
    use crate::win32::gfx::{Region, Surface};
    const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let gdi_call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
    let control = made(&ctx, &mut memory, true, "Static", "", WS_CLIPCHILDREN);
    let child = 0x990;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: control, style: WS_CHILD | WS_VISIBLE, x: 5, y: 5, width: 20, height: 10, visible: true, ..Default::default() });
        let shared = &mut *shared;
        user::ensure_surface(shared, 0x20);
        let surface = shared.gdi.surfaces.get_mut(&0x20).unwrap();
        // The child's pixels on the screen: the static at (10, 10).
        for y in 15..25 {
            for x in 15..35 {
                surface.put(x, y, 0x123456);
            }
        }
        shared.gui.window_mut(control).unwrap().update = Region::from_rect(Rect::new(0, 0, 3, 3));
    }
    let print = |memory: &mut Sparse, flags: u32| {
        let dc = gdi_call(memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi_call(memory, "CreateBitmap", &[250, 40, 1, 32, 0]);
        gdi_call(memory, "SelectObject", &[dc, bitmap]);
        send(&ctx, memory, control, 0x0318, dc, flags);
        let picture = ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap();
        gdi_call(memory, "DeleteDC", &[dc]);
        picture
    };
    let at = |s: &Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
    let picture = print(&mut memory, 0x4);
    let face = at(&picture, 100, 30);
    assert_ne!(face, 0x123456);
    assert_eq!((at(&picture, 6, 6), at(&picture, 24, 14)), (face, face), "the control's own background under its child");
    let shared = ctx.shared.borrow();
    let screen = shared.gdi.surfaces.get(&0x20).unwrap();
    assert_eq!(screen.get(20, 20).map(|p| p & 0xFF_FFFF), Some(0x123456), "the child's pixels kept on the screen");
    let window = shared.gui.window(control).unwrap();
    assert_eq!((window.update.bounds(), window.style & WS_CLIPCHILDREN), (Rect::new(0, 0, 3, 3), WS_CLIPCHILDREN), "its update region and style as they were");
    drop(shared);
    let picture = print(&mut memory, 0x4 | 0x10);
    assert_eq!(at(&picture, 10, 8), 0x123456, "PRF_CHILDREN: the child in it");
}
/// #890 (Windows, run 50469340782, scripts/windows-oracle/labels890.c:
/// "AVATAR &To office" in DejaVu Sans 16): an SS_SIMPLE static is
/// TextOut's line with the "&" drawn as a character (147 pixels of
/// ink on Windows) in comctl32 version 6, with SS_NOPREFIX or
/// without, and in version 5 with SS_NOPREFIX; version 5 without it
/// takes the prefix out and underlines the T, as DrawText does (127
/// pixels there, the kerned line; TextOut's of "AVATAR To office" is
/// 135).
#[test]
fn an_ss_simple_static_draws_its_prefix_as_text_out_but_in_version_5_without_ss_noprefix() {
    use crate::win32::gfx::Surface;
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let gdi_call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
    let lf = gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let font = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x20);
    // The columns with dark pixels (the text is black on the button
    // face).
    let ink = |picture: &Surface| {
        let dark = |x: i32| (0..40).any(|y| {
            let pixel = picture.get(x, y).unwrap();
            (pixel & 0xFF) + (pixel >> 8 & 0xFF) + (pixel >> 16 & 0xFF) < 0x180
        });
        let columns: Vec<i32> = (0..250).filter(|&x| dark(x)).collect();
        columns.last().map_or(0, |last| last - columns[0] + 1)
    };
    let memory_dc = |memory: &mut Sparse| {
        let dc = gdi_call(memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi_call(memory, "CreateBitmap", &[250, 40, 1, 32, 0]);
        gdi_call(memory, "SelectObject", &[dc, bitmap]);
        (dc, bitmap)
    };
    // A static's, printed (WM_PRINTCLIENT, PRF_CLIENT).
    let printed = |memory: &mut Sparse, themed: bool, style: u32| {
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let control = made(&ctx, memory, true, "Static", "AVATAR &To office", style);
        send(&ctx, memory, control, 0x0030, font, 0);
        let (dc, bitmap) = memory_dc(memory);
        send(&ctx, memory, control, 0x0318, dc, 0x4);
        ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap()
    };
    // TextOutW's line of a text, on the static's background.
    let paper = printed(&mut memory, false, 0).get(249, 39).unwrap() & 0xFF_FFFF;
    let text_out = |memory: &mut Sparse, text: &str| {
        let (dc, bitmap) = memory_dc(memory);
        let brush = gdi_call(memory, "CreateSolidBrush", &[gfx::rgb_to_colorref(paper)]);
        gdi_call(memory, "SelectObject", &[dc, brush]);
        gdi_call(memory, "PatBlt", &[dc, 0, 0, 250, 40, 0x00F0_0021]);
        gdi_call(memory, "SelectObject", &[dc, font]);
        gdi_call(memory, "SetBkMode", &[dc, 1]);
        write_wide(memory, 0x2_3000, text);
        gdi_call(memory, "TextOutW", &[dc, 0, 0, 0x2_3000, text.encode_utf16().count() as u32]);
        ink(&ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap())
    };
    let (with_prefix, plain) = (text_out(&mut memory, "AVATAR &To office"), text_out(&mut memory, "AVATAR To office"));
    assert!(plain > 100 && with_prefix > plain + 5, "{with_prefix} {plain}");
    let printed = |memory: &mut Sparse, themed: bool, style: u32| ink(&printed(memory, themed, style));
    const SS_SIMPLE: u32 = 0xB;
    const SS_NOPREFIX: u32 = 0x80;
    assert_eq!(printed(&mut memory, true, SS_SIMPLE), with_prefix, "version 6");
    assert_eq!(printed(&mut memory, true, SS_SIMPLE | SS_NOPREFIX), with_prefix, "version 6, SS_NOPREFIX");
    assert_eq!(printed(&mut memory, false, SS_SIMPLE | SS_NOPREFIX), with_prefix, "version 5, SS_NOPREFIX");
    let underlined = printed(&mut memory, false, SS_SIMPLE);
    assert!(underlined <= plain && underlined > 100, "version 5: the prefix taken out, {underlined} of {plain}");
    // (SS_LEFT takes it out in both.)
    assert!(printed(&mut memory, true, 0) <= plain);
}

/// The MIRROR guest's "a scroll bar control in a mirrored window
/// runs right to left" (#821, #901; Windows Server 2022 and 2025,
/// run 50310332519): an SBS_HORZ scroll bar at 10,90, 150 x 17, of a
/// mirrored window at 100,100, 400 wide (0..100, page 10, at 50), is
/// the screen's 340..490. A click 8 from its right edge is the
/// parent's WM_HSCROLL SB_LINELEFT, 8 from its left SB_LINERIGHT, on
/// its shaft 30 from the right SB_PAGELEFT, each followed by
/// SB_ENDSCROLL with the bar in lParam: six in all. (The click's
/// lParam is the bar's mirrored client point, as its message has
/// it.) Left to right: the other way round.
#[test]
fn a_scroll_bar_control_in_a_mirrored_window_scrolls_from_its_right() {
    const PARENT: u32 = 0x10;
    const BAR: u32 = 0x20;
    let codes = |ex_style: u32| {
        let ctx = ApiContext::default();
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "MirrorCtl".into(), style: user::WS_POPUP | WS_VISIBLE, ex_style, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
            gui.windows.push(crate::win32::GuestWindow {
                hwnd: BAR,
                parent: PARENT,
                class: "ScrollBar".into(),
                style: WS_CHILD | WS_VISIBLE,
                ex_style,
                visible: true,
                x: 10,
                y: 90,
                width: 150,
                height: 17,
                scroll: [(0, 100, 50, 10), (0, 0, 0, 0)],
                ..Default::default()
            });
        }
        let on_screen = user::window_screen_rect(&ctx.shared.borrow().gui, BAR);
        let mut program = Program::default();
        for x in [on_screen.right - 8, on_screen.left + 8, on_screen.right - 30] {
            let click = crate::win32::RawInput::Button { x, y: (on_screen.top + on_screen.bottom) / 2, button: 0, down: true };
            let message = crate::win32::inputhook::raw_message(&ctx.shared.borrow().gui, BAR, &click).unwrap();
            scrollbar_proc(&ctx, &mut program, BAR, message.message, message.wparam, message.lparam);
        }
        (on_screen.left, program.sent.iter().map(|m| (m.0, m.1, m.2, m.3)).collect::<Vec<_>>())
    };
    let scroll = |code: u32| (PARENT, user::WM_HSCROLL, code, BAR);
    // SB_LINELEFT 0, SB_LINERIGHT 1, SB_PAGELEFT 2, SB_PAGERIGHT 3,
    // SB_ENDSCROLL 8.
    assert_eq!(codes(crate::win32::user::rtl::WS_EX_LAYOUTRTL), (340, vec![scroll(0), scroll(8), scroll(1), scroll(8), scroll(2), scroll(8)]));
    assert_eq!(codes(0), (110, vec![scroll(1), scroll(8), scroll(0), scroll(8), scroll(3), scroll(8)]));
}
