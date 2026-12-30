//! Split buttons as Windows draws them and answers (`split1867.c`, run
//! 51523662635 and its second round; the numbers below are its).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const PARENT: u32 = 0x20;
const BUTTON: u32 = 0x30;
const PARENT_PROC: u32 = 0x7000_1000;
const BLOCK: u32 = 0x3000;

/// The program: its window's procedure writes down the WM_NOTIFY and
/// WM_COMMAND it gets, with the button's state and the capture then.
struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    log: Vec<String>,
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
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        let state = self.ctx.shared.borrow().gui.window(BUTTON).map(|w| (w.control.button.dropdown, w.control.pressed)).unwrap();
        let capture = self.ctx.shared.borrow().gui.capture == BUTTON;
        match msg {
            0x004E => {
                let field = |m: &mut Sparse, at: u32| m.read_u32(lparam + at).unwrap_or(0) as i32;
                let (from, id, code) = (field(&mut self.memory, 0), field(&mut self.memory, 4), field(&mut self.memory, 8));
                let rect = [12, 16, 20, 24].map(|at| field(&mut self.memory, at));
                self.log.push(format!("notify {code} from {from:#x} id {id} w {wparam} rect {rect:?} dropdown {} capture {capture}", state.0));
            }
            0x0111 => self.log.push(format!("command {} code {}", wparam & 0xFFFF, wparam >> 16)),
            _ => {}
        }
        Some(0)
    }
}

fn program(ctx: &ApiContext, style: u32, themed: bool) -> Program<'_> {
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, visible: true, width: 300, height: 100, wndproc: PARENT_PROC, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: BUTTON,
        id: 100,
        parent: PARENT,
        class: "Button".into(),
        style: WS_CHILD | WS_VISIBLE | style,
        x: 10,
        y: 10,
        width: 108,
        height: 25,
        visible: true,
        ..Default::default()
    });
    Program { ctx, memory: Sparse::new(4), log: Vec::new() }
}

fn press(p: &mut Program<'_>, x: i32) {
    let ctx = p.ctx;
    button_proc(ctx, p, BUTTON, WM_LBUTTONDOWN, 1, make_long(x, 12));
    button_proc(ctx, p, BUTTON, WM_MOUSEMOVE, 1, make_long(x, 12));
    button_proc(ctx, p, BUTTON, WM_LBUTTONUP, 0, make_long(x, 12));
}

#[test]
fn a_press_on_the_drop_down_part_sends_bcn_dropdown_and_no_click() {
    for style in [0xC, 0xD] {
        let ctx = ApiContext::default();
        let mut p = program(&ctx, style, true);
        // 91 is the label's part, 92 (the separator) on the drop-down's.
        press(&mut p, 91);
        assert_eq!(p.log, ["command 100 code 0"], "style {style:#x}");
        p.log.clear();
        for x in [92, 100, 107] {
            press(&mut p, x);
        }
        let dropdown = format!("notify {} from {BUTTON:#x} id 100 w 100 rect [0, 0, 108, 25] dropdown true capture true", -1248);
        assert_eq!(p.log, [dropdown.clone(), dropdown.clone(), dropdown]);
        let after = ctx.shared.borrow().gui.window(BUTTON).map(|w| (w.control.button.dropdown, w.control.pressed)).unwrap();
        assert_eq!(after, (false, false), "the release ends BST_DROPDOWNPUSHED");
        assert_eq!(ctx.shared.borrow().gui.capture, 0);
    }
}

#[test]
fn vk_down_drops_the_part_down_and_bcss_nosplit_makes_it_a_click() {
    let ctx = ApiContext::default();
    let mut p = program(&ctx, 0xC, true);
    button_proc(&ctx, &mut p, BUTTON, WM_KEYDOWN, 0x28, 0x0050_0001);
    assert_eq!(p.log, [format!("notify {} from {BUTTON:#x} id 100 w 100 rect [0, 0, 108, 25] dropdown true capture false", -1248)]);
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, 0x00F2, 0, 0) & 0x400, 0, "BM_GETSTATE after: no BST_DROPDOWNPUSHED");
    p.log.clear();
    // BCM_SETSPLITINFO BCSIF_STYLE BCSS_NOSPLIT.
    p.memory.write_bytes(BLOCK, &[4, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, 0x1607, 0, BLOCK), 1);
    press(&mut p, 100);
    button_proc(&ctx, &mut p, BUTTON, WM_KEYDOWN, 0x28, 0x0050_0001);
    assert_eq!(p.log, ["command 100 code 0"]);
}

#[test]
fn split_info_starts_as_windows_and_keeps_what_is_set() {
    let ctx = ApiContext::default();
    let mut p = program(&ctx, 0, true);
    let get = |p: &mut Program<'_>| {
        p.memory.write_bytes(BLOCK, &[0xF, 0, 0, 0]);
        let ok = button_proc(p.ctx, p, BUTTON, 0x1608, 0, BLOCK);
        (ok, [8, 12, 16].map(|at| p.memory.read_u32(BLOCK + at).unwrap()))
    };
    // A push button too answers: BCSS_STRETCH, 15 x 0.
    assert_eq!(get(&mut p), (1, [2, 15, 0]));
    // BCSIF_SIZE alone changes the size alone.
    p.memory.write_bytes(BLOCK, &[8, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 30, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, 0x1607, 0, BLOCK), 1);
    assert_eq!(get(&mut p), (1, [2, 30, 0]));
    // WM_GETDLGCODE: a split button wants the arrows.
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, WM_GETDLGCODE, 0, 0), 0x2020, "push");
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().style |= 0xC;
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, WM_GETDLGCODE, 0, 0), 0x2021, "split");
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().style |= 0xD;
    assert_eq!(button_proc(&ctx, &mut p, BUTTON, WM_GETDLGCODE, 0, 0), 0x2011, "default split");
    // Command links (`eraseflag3004.c`, #3004).
    for (style, code) in [(0xE, 0x2020), (0xF, 0x2010)] {
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(BUTTON) {
            window.style = window.style & !0xF | style;
        }
        assert_eq!(button_proc(&ctx, &mut p, BUTTON, WM_GETDLGCODE, 0, 0), code, "command link {style:#x}");
    }
}

#[test]
fn the_parts_lie_where_windows_draws_them() {
    let window = |style: u32, size: i32, split: u32, width: i32| crate::win32::GuestWindow {
        style: WS_CHILD | style,
        width,
        height: 25,
        control: crate::win32::ControlState {
            button: crate::win32::ButtonExtras { split: Some(SplitInfo { glyph: 0, style: split, size: (size, 0) }), ..Default::default() },
            ..Default::default()
        },
        ..Default::default()
    };
    let full = Rect::new(0, 0, 108, 25);
    // Themed, 15 wide: the separator at 92, the arrow's point at 99 from
    // row 10, five rows; the label left of the separator.
    let themed = layout(&window(0xC, 15, 2, 108), true, full);
    assert_eq!((themed.separator, themed.arrow, themed.content), (92, (99, 10, 5), Rect::new(0, 0, 93, 25)));
    // 30 wide: at 77, the point at 91 from row 9, seven rows.
    let wide = layout(&window(0xC, 30, 2, 108), true, full);
    assert_eq!((wide.separator, wide.arrow), (77, (91, 9, 7)));
    // BCSS_ALIGNLEFT: at 14, the point at 7.
    let left = layout(&window(0xC, 15, 4, 108), true, full);
    assert_eq!((left.separator, left.arrow.0), (14, 7));
    // Classic: the shadow at 91 (90 inside the default's frame), the
    // point at 99 (98).
    let classic = layout(&window(0xC, 15, 2, 108), false, classic_face(108, 25, false));
    assert_eq!((classic.separator, classic.arrow.0), (91, 99));
    let framed = layout(&window(0xD, 15, 2, 108), false, classic_face(108, 25, true));
    assert_eq!((framed.separator, framed.arrow.0), (90, 98));
}

#[test]
fn a_centred_image_list_image_moves_by_half_its_margins() {
    // WinSCP's Login button: 20 x 20, BUTTON_IMAGELIST_ALIGN_CENTER, left
    // margins -35 and -42, top 1, in a default split button 108 x 25
    // (its label's part 93 wide) and a push button.
    let label = Rect::new(0, 0, 93, 25);
    assert_eq!(centered_image_at(label, (20, 20), [-35, 1, 0, 0]), (19, 3));
    assert_eq!(centered_image_at(label, (20, 20), [-42, 1, 0, 0]), (15, 3));
    assert_eq!(centered_image_at(label, (20, 20), [0, 0, 0, 0]), (36, 3));
    assert_eq!(centered_image_at(Rect::new(0, 0, 108, 25), (20, 20), [-35, 1, 0, 0]), (26, 3));
}

#[test]
fn a_split_button_is_drawn_with_its_separator_and_arrow() {
    // WinSCP's Login dialog drew no Login, Save or Advanced... button.
    for themed in [true, false] {
        let ctx = ApiContext::default();
        let mut p = program(&ctx, 0xC, themed);
        let hdc = crate::win32::user::dispatch(&ctx, &mut p, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[BUTTON], 0).unwrap().value;
        paint_button(&ctx, &mut p, BUTTON, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.surfaces.get(&PARENT).unwrap();
        let at = |x: i32, y: i32| s.get(10 + x, 10 + y);
        if themed {
            assert_eq!((at(92, 4), at(93, 4), at(92, 20)), (Some(SEPARATOR_DARK), Some(SEPARATOR_DARKER), Some(SEPARATOR_DARK)));
            assert_ne!(at(92, 3), Some(SEPARATOR_DARK), "from row 4");
            assert_ne!(at(92, 21), Some(SEPARATOR_DARK), "to row 20");
            assert_eq!(at(37, 11), Some(crate::win32::uxtheme::look::FACE), "the face");
        } else {
            assert_eq!((at(91, 1), at(92, 1), at(91, 22)), (Some(sys_color(16)), Some(sys_color(20)), Some(sys_color(16))));
        }
        // The arrow: 9 wide on row 10, its point at 99 on row 14.
        assert_eq!((at(95, 10), at(103, 10), at(99, 14)), (Some(0), Some(0), Some(0)));
        assert_ne!(at(94, 10), Some(0));
        assert_ne!(at(98, 14), Some(0));
    }
}
