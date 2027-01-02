//! Controls of a program's class over a built-in one (#2798), against
//! Windows' answers to `heidi2804.c`'s `super` part
//! (testdata/heidi2804-super-windows.txt), for a 32- and a 64-bit
//! program: what the built-in control is, the superclassed one is too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const KEPT: &str = include_str!("../testdata/heidi2804-super-windows.txt");
const PROCS: [(u32, &str); 5] = [
    (0x7F00_0100, "OTW_ComboBoxProc"),
    (0x7F00_0200, "OTW_ListBoxProc"),
    (0x7F00_0300, "OTW_EditProc"),
    (0x7F00_0500, "OTW_ComboBoxExProc"),
    (0x7F00_0600, "OTW_ScrollBarProc"),
];
const TOP: u32 = 0x110;
/// The program's procedure, as the VCL's: it hands every message on.
const OVER_PROC: u32 = 0x40_9100;
const TOP_PROC: u32 = 0x40_9000;

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    /// The built-in procedure the class over it keeps.
    own: &'static str,
}

impl GuestMemory for Program<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let (ctx, own) = (self.ctx, self.own);
        Some(if func == OVER_PROC {
            // CallWindowProc.
            user::call_wndproc(ctx, self, ctx.builtin_proc(own), args[0], args[1], args[2], args[3])
        } else {
            // (The VCL's AdjustDropDown, SWP_NOMOVE | SWP_NOZORDER |
            // SWP_NOACTIVATE.)
            if func == TOP_PROC && args[1] == WM_COMMAND && args[2] >> 16 == CBN_DROPDOWN {
                user::set_window_pos(ctx, self, args[3], 0, 0, 0, 150, 242, 0x2 | 0x4 | 0x10);
            }
            user::def_window_proc(ctx, self, args[0], args[1], args[2], args[3])
        })
    }
}

/// A process with the controls' classes, one of its own over `base`
/// ("T" and its name), and a window.
fn context(ptr: u32, base: &str) -> ApiContext {
    let ctx = ApiContext {
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    user::ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(crate::win32::GuestClass { name: format!("T{base}"), id: 900, wndproc: OVER_PROC, atom: 0xC900, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "Probe".into(), style: WS_POPUP, wndproc: TOP_PROC, visible: true, width: 600, height: 500, ..Default::default() });
    }
    ctx
}

/// The kept lines under `title`.
fn kept(title: &str) -> Vec<&'static str> {
    let mut lines = KEPT.lines().skip_while(|line| *line != title);
    assert!(lines.next().is_some(), "{title}");
    lines.take_while(|line| line.starts_with("  ")).collect()
}

/// The probe's `look`: the control's line and its children's.
fn look(ctx: &ApiContext, what: &str, hwnd: u32) -> Vec<String> {
    let shared = ctx.shared.borrow();
    let style = |w: &crate::win32::GuestWindow| w.style | if w.visible { WS_VISIBLE } else { 0 };
    let w = shared.gui.window(hwnd).unwrap();
    let mut lines = vec![format!("  {what}: style {:08x} ex {:x} {}x{}", style(w), w.ex_style, w.width, w.height)];
    let mut parents = vec![hwnd];
    while let Some(parent) = parents.pop() {
        for w in shared.gui.windows.iter().filter(|w| w.parent == parent && w.style & WS_CHILD != 0) {
            lines.push(format!("    child {} id {} style {:08x} ex {:x} at {},{} {}x{}", w.class, w.id, style(w), w.ex_style, w.x, w.y, w.width, w.height));
            parents.push(w.hwnd);
        }
    }
    lines
}

/// HeidiSQL's Network type field: a VCL `TComboBoxEx`. Known by its
/// class's name alone, it had no ComboBox in it, and stayed as high as
/// its list.
#[test]
fn a_comboex_of_a_programs_class_is_one() {
    for ptr in [4, 8] {
        for style in [0x0020_0002u32, 0x0020_0003, 0x0020_0243] {
            for (kind, class) in [("plain", "ComboBoxEx32"), ("over", "TComboBoxEx32")] {
                let ctx = context(ptr, "ComboBoxEx32");
                let mut program = Program { ctx: &ctx, memory: Sparse::new(ptr), own: "OTW_ComboBoxExProc" };
                let params = CreateParams { class: class.into(), style: style | WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 231, height: 23, parent: TOP, menu: 77, wide: true, ..Default::default() };
                let hwnd = user::create_window(&ctx, &mut program, params);
                assert_ne!(hwnd, 0);
                let mut lines = look(&ctx, "made", hwnd);
                let font = shell_dialog_font(&ctx);
                send(&ctx, &mut program, hwnd, WM_SETFONT, font, 0);
                lines.extend(look(&ctx, "font", hwnd));
                assert_eq!(lines, kept(&format!("ComboBoxEx32 {style:08x} {kind}")), "{ptr} {style:x} {kind}");
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(hwnd).unwrap();
                assert!(window.is_control("ComboBoxEx32") && !window.is_control("ComboBox"), "{kind}");
            }
        }
    }
}

/// CBEM_GETITEMA/W and CBEM_SETITEMW of items there are, there are not,
/// and -1 (the field's own, #2855): the VCL asks CBEM_GETITEMW whether
/// to put an item in or to set it (#2798). Every line of the probe's
/// `items`, in order.
#[test]
fn a_comboex_has_no_item_it_was_not_given() {
    const ITEMS: &str = include_str!("../testdata/heidi2804-items-windows.txt");
    const ITEM: u32 = 0x2_0000;
    const TEXT: u32 = 0x2_0100;
    const AT: [i32; 5] = [-2, -1, 0, 2, 3];
    let kept: Vec<&str> = ITEMS.lines().filter(|line| !line.starts_with('#')).collect();
    for ptr in [4, 8] {
        let mut said = Vec::new();
        for style in [2u32, 3] {
            for (kind, class) in [("plain", "ComboBoxEx32"), ("over", "TComboBoxEx32")] {
                let ctx = context(ptr, "ComboBoxEx32");
                let mut program = Program { ctx: &ctx, memory: Sparse::new(ptr), own: "OTW_ComboBoxExProc" };
                let params = CreateParams { class: class.into(), style: style | WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 231, height: 200, parent: TOP, menu: 77, wide: true, ..Default::default() };
                let hwnd = user::create_window(&ctx, &mut program, params);
                said.push(format!("ComboBoxEx32 {style:08x} {kind}"));
                said.push("  empty".into());
                let items_ask = |program: &mut Program<'_>, said: &mut Vec<String>, wide: bool| {
                    for index in AT {
                        let got = [0u32, 1, 0x3F].map(|mask| {
                            program.memory.write_bytes(TEXT, &[0; 80]);
                            if wide {
                                crate::win32::unicode::write_wide(program, TEXT, &"zz".encode_utf16().collect::<Vec<_>>(), true);
                            } else {
                                let _ = write_cstr(program, TEXT, b"zz");
                            }
                            program.memory.write_bytes(ITEM, &[0; 64]);
                            let item = crate::win32::x64::View::new(program, &combo_ex::COMBOBOXEXITEM, ITEM);
                            for (field, value) in [mask, 0, TEXT, 40, 7, 7, 7, 7].into_iter().enumerate() {
                                item.set(program, field, value);
                            }
                            item.set_wide(program, 1, index as i64 as u64);
                            item.set_wide(program, 8, 7);
                            let msg = if wide { 0x040D } else { 0x0404 };
                            let answer = send(&ctx, program, hwnd, msg, 0, ITEM) as i32;
                            let text = if wide {
                                String::from_utf16_lossy(&crate::win32::unicode::read_wstr(program, TEXT))
                            } else {
                                String::from_utf8_lossy(&read_cstr(program, TEXT)).into_owned()
                            };
                            let numbers: Vec<String> = (4..9).map(|field| (item.get(program, field) as i32).to_string()).collect();
                            format!(" mask {mask:x} get {answer} \"{text}\" {};", numbers.join(" "))
                        });
                        said.push(format!("    item {index}:{}", got.concat()));
                    }
                };
                let items_set = |program: &mut Program<'_>, said: &mut Vec<String>| {
                    for index in AT {
                        crate::win32::unicode::write_wide(program, TEXT, &"set".encode_utf16().collect::<Vec<_>>(), true);
                        program.memory.write_bytes(ITEM, &[0; 64]);
                        let item = crate::win32::x64::View::new(program, &combo_ex::COMBOBOXEXITEM, ITEM);
                        item.set(program, 0, 0x3);
                        item.set_wide(program, 1, index as i64 as u64);
                        item.set(program, 2, TEXT);
                        item.set(program, 4, 1);
                        let answer = send(&ctx, program, hwnd, 0x040C, 0, ITEM) as i32;
                        let count = send(&ctx, program, hwnd, 0x0146, 0, 0) as i32;
                        said.push(format!("    item {index}: set {answer} count {count}"));
                    }
                };
                items_ask(&mut program, &mut said, true);
                items_ask(&mut program, &mut said, false);
                items_set(&mut program, &mut said);
                for n in 0..3i32 {
                    let units: Vec<u16> = format!("one {n}").encode_utf16().collect();
                    crate::win32::unicode::write_wide(&mut program, TEXT, &units, true);
                    program.memory.write_bytes(ITEM, &[0; 64]);
                    let item = crate::win32::x64::View::new(&mut program, &combo_ex::COMBOBOXEXITEM, ITEM);
                    item.set(&mut program, 0, 0x21);
                    item.set_wide(&mut program, 1, n as u64);
                    item.set(&mut program, 2, TEXT);
                    item.set_wide(&mut program, 8, 100 + n as u64);
                    let at = send(&ctx, &mut program, hwnd, 0x040B, 0, ITEM) as i32;
                    said.push(format!("  insert {at}"));
                }
                items_ask(&mut program, &mut said, true);
                items_ask(&mut program, &mut said, false);
                items_set(&mut program, &mut said);
                user::destroy_window(&ctx, &mut program, hwnd);
            }
        }
        said.push("done".into());
        assert_eq!(said, kept, "ptr {ptr}");
    }
}

/// A list drops as high as the program makes its combo box while it hears
/// CBN_DROPDOWN, as the VCL does (AdjustDropDown): HeidiSQL's Network type
/// dropped a list of no height. (With CBS_NOINTEGRALHEIGHT, a
/// ComboBoxEx32's ComboBox: the room is what counts.)
#[test]
fn a_list_drops_as_high_as_cbn_dropdown_leaves_room_for() {
    for ptr in [4, 8] {
        let ctx = context(ptr, "ComboBox");
        let mut program = Program { ctx: &ctx, memory: Sparse::new(ptr), own: "OTW_ComboBoxProc" };
        // CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT | CBS_HASSTRINGS, no
        // higher than its field.
        let params = CreateParams { class: "TComboBox".into(), style: 0x0603 | WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 150, height: 21, parent: TOP, menu: 77, wide: true, ..Default::default() };
        let combo = user::create_window(&ctx, &mut program, params);
        const TEXT: u32 = 0x2_0000;
        program.write_bytes(TEXT, b"item\0").unwrap();
        for _ in 0..40 {
            send(&ctx, &mut program, combo, 0x0143, 0, TEXT);
        }
        // CB_SHOWDROPDOWN.
        send(&ctx, &mut program, combo, 0x014F, 1, 0);
        let shared = ctx.shared.borrow();
        let list = shared.gui.window(list_of(&ctx, combo)).unwrap();
        let closed = shared.gui.window(combo).unwrap().height;
        assert!(list.visible && list.width == 150, "{ptr}: {}", list.width);
        assert_eq!(list.height, 242 - closed, "{ptr}");
    }
}

/// GetScrollBarInfo(OBJID_CLIENT) of a scroll bar of a program's class.
#[test]
fn a_scroll_bar_of_a_programs_class_is_one() {
    for ptr in [4, 8] {
        for (kind, class) in [("plain", "ScrollBar"), ("over", "TScrollBar")] {
            let ctx = context(ptr, "ScrollBar");
            let mut program = Program { ctx: &ctx, memory: Sparse::new(ptr), own: "OTW_ScrollBarProc" };
            let params = CreateParams { class: class.into(), style: WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 200, height: 17, parent: TOP, menu: 77, wide: true, ..Default::default() };
            let hwnd = user::create_window(&ctx, &mut program, params);
            assert_ne!(hwnd, 0);
            const INFO: u32 = 0x2_0000;
            program.memory.write_u32(INFO, 60);
            // SCROLLBARINFO's dxyLineButton is at 20; OBJID_CLIENT.
            let answer = user::scrollinfo::get_scroll_bar_info(&ctx, &mut program.memory, hwnd, 0xFFFF_FFFC, INFO.into());
            let line = program.memory.read_u32(INFO + 20).unwrap();
            let told = format!("GetScrollBarInfo(client) {answer} line {line} ");
            assert!(kept(&format!("others {kind}"))[1].contains(&told), "{ptr} {kind}: {told}");
        }
    }
}
