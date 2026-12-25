//! What the toolbar and status bar tests share: toolbars with labels, a program whose parent answers notifications, pixels and fonts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

pub(super) const NAME: &str = "Zażółć 😀 漢字";

/// A toolbar window of `style` (CCS_NORESIZE: it keeps its size).
pub(super) fn labelled_toolbar(ptr: u32, style: u32) -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
    let ctx = ApiContext::default();
    let memory = crate::win32::nt6::testing::Sparse::new(ptr);
    let hwnd = 0x700;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "ToolbarWindow32".into(),
        style: style | CCS_NORESIZE | CCS_NODIVIDER,
        width: 600,
        height: 40,
        visible: true,
        ..Default::default()
    });
    (ctx, memory, hwnd)
}

/// TB_ADDBUTTONSW of buttons (image, command, style, label).
pub(super) fn add_buttons(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, buttons: &[(i32, u32, u8, &str)]) {
    add_buttons_or(ctx, memory, hwnd, buttons, u32::MAX);
}

/// `add_buttons`, an empty label's iString `none` (-1, or a string's
/// number).
pub(super) fn add_buttons_or(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, buttons: &[(i32, u32, u8, &str)], none: u32) {
    let size = button_size(memory);
    for (n, (image, command, style, text)) in buttons.iter().enumerate() {
        let text_at = 0x3_0000 + n as u32 * 0x100;
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide(memory, text_at, &units, true);
        let string = if text.is_empty() { none } else { text_at };
        crate::win32::x64::write_struct(memory, &TBBUTTON, 0x2_2000 + n as u32 * size, &[*image as u32, *command, TBSTATE_ENABLED as u32, *style as u32, 0, 0, string]);
    }
    assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x444, buttons.len() as u32, 0x2_2000), 1, "TB_ADDBUTTONSW");
}

pub(super) fn item_rect(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, index: u32) -> Rect {
    assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x41D, index, 0x2_8000), 1, "TB_GETITEMRECT {index}");
    Rect::new(memory.read_u32(0x2_8000).unwrap() as i32, memory.read_u32(0x2_8004).unwrap() as i32, memory.read_u32(0x2_8008).unwrap() as i32, memory.read_u32(0x2_800C).unwrap() as i32)
}

pub(super) fn size_of_buttons(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32) -> (i32, i32) {
    let size = toolbar_proc(ctx, memory, hwnd, 0x43A, 0, 0);
    ((size & 0xFFFF) as i32, (size >> 16) as i32)
}

pub(super) fn width_of(ctx: &ApiContext, text: &str) -> i32 {
    label_width(ctx, &LabelFont::default(), &text.encode_utf16().collect::<Vec<u16>>(), false)
}

/// The program's window that holds the toolbar, and its procedure.
pub(super) const TB_PARENT: u32 = 0x600;
const TB_PARENT_PROC: u32 = 0x40_6000;
pub(super) const TB_HWND: u32 = 0x700;

/// What the program's window procedure saw: TBN_HOTITEMCHANGE's idOld,
/// idNew and dwFlags; NM_CUSTOMDRAW's stage, dwItemSpec, uItemState,
/// rectangle and lItemlParam, and at a button's CDDS_ITEMPREPAINT the
/// colours, text rectangle and background modes it was given.
pub(super) struct TbProgram {
    memory: crate::win32::nt6::testing::Sparse,
    ptr_size: u32,
    pub(super) hot: Vec<(u32, u32, u32)>,
    pub(super) refuse_hot: bool,
    pub(super) drawn: Vec<(u32, u32, u32, Rect, u32)>,
    pub(super) given: Vec<(ItemColours, Rect, u32, u32)>,
    /// NM_CUSTOMDRAW's answers by stage, and colours it sets at
    /// CDDS_ITEMPREPAINT: (field, COLORREF).
    pub(super) answers: HashMap<u32, u32>,
    pub(super) colours: Vec<(usize, u32)>,
    /// #769: the program's window paints its background in this
    /// colour on WM_ERASEBKGND (on the DC given, over its client
    /// area), and what it was sent: the message and the DC's window
    /// origin then.
    pub(super) background: Option<(ApiContext, Rgb)>,
    pub(super) erases: Vec<(u32, (i32, i32))>,
    /// #779: the program's window is a rebar: WM_ERASEBKGND goes to
    /// rebar_proc.
    pub(super) rebar: bool,
    /// #2222: every other WM_NOTIFY's code and the NMMOUSE (or
    /// NMTOOLBAR) fields after the header: dwItemSpec (iItem), pt.x,
    /// pt.y; WM_COMMAND as code 0x111 with its wParam.
    pub(super) told: Vec<(u32, u32, i32, i32)>,
    /// TBN_DELETINGBUTTON's iItem and tbButton's iBitmap, idCommand,
    /// fsState, fsStyle, dwData, and cchText.
    pub(super) deleting: Vec<[u64; 7]>,
}

impl TbProgram {
    fn parent_proc(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        if msg == WM_COMMAND {
            self.told.push((WM_COMMAND, wparam, 0, 0));
            return 0;
        }
        if matches!(msg, 0x0014 | 0x0318) {
            let Some((ctx, colour)) = self.background.clone() else { return 0 };
            let origin = ctx.shared.borrow().gdi.dcs.get(&wparam).map(|dc| dc.attrs.window_org).unwrap();
            self.erases.push((msg, origin));
            if msg == 0x0014 && self.rebar {
                crate::win32::rebar::rebar_proc(&ctx, self, TB_PARENT, msg, wparam, lparam);
            } else if msg == 0x0014 {
                gdi::with_dc(&ctx, self, wparam, |target, dctx| {
                    target.fill_rect(dctx.rect(0, 0, 640, 200), &crate::win32::gfx::Fill::Solid(colour), crate::win32::gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
                });
            }
            return 1;
        }
        if msg != WM_NOTIFY {
            return 0;
        }
        use crate::win32::header::{NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
        let code = crate::win32::x64::View::new(self, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
        if code == TBN_HOTITEMCHANGE {
            let view = crate::win32::x64::View::new(self, &NMTBHOTITEM, lparam);
            let seen = (view.get32(self, 4), view.get32(self, 5), view.get32(self, 6));
            self.hot.push(seen);
            return u32::from(self.refuse_hot);
        }
        if code == super::toolbar_mouse::TBN_DELETINGBUTTON {
            let view = crate::win32::x64::View::new(self, &crate::win32::x64::NMTOOLBAR, lparam);
            let seen = [4, 6, 7, 8, 9, 10, 12].map(|field| view.get(self, field));
            self.deleting.push(seen);
        }
        if code != crate::win32::header::NM_CUSTOMDRAW {
            let view = crate::win32::x64::View::new(self, &super::toolbar_mouse::NMMOUSE, lparam);
            let seen = (code, view.get32(self, 4), view.get32(self, 6) as i32, view.get32(self, 7) as i32);
            self.told.push(seen);
            return 0;
        }
        let view = crate::win32::x64::View::new(self, &NMTBCUSTOMDRAW, lparam);
        let stage = view.get32(self, NMCD_STAGE);
        let rect = gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
        let seen = (stage, view.get32(self, NMCD_ITEM), view.get32(self, NMCD_STATE), rect, view.get32(self, NMCD_LPARAM));
        self.drawn.push(seen);
        if stage == crate::win32::header::CDDS_ITEMPREPAINT {
            let colours = ItemColours {
                text: view.get32(self, TBCD_TEXT),
                mark: view.get32(self, TBCD_MARK),
                text_highlight: view.get32(self, TBCD_TEXT_HIGHLIGHT),
                face: view.get32(self, TBCD_BTNFACE),
                highlight: view.get32(self, TBCD_BTNHIGHLIGHT),
                hot_track: view.get32(self, TBCD_HOTTRACK),
            };
            let text_rect = gdi::read_rect(self, view.at(TBCD_RCTEXT)).unwrap();
            let modes = (view.get32(self, TBCD_STRINGBKMODE), view.get32(self, TBCD_HLSTRINGBKMODE));
            self.given.push((colours, text_rect, modes.0, modes.1));
            for (field, value) in self.colours.clone() {
                view.set(self, field, value);
            }
        }
        self.answers.get(&stage).copied().unwrap_or(0)
    }

    pub(super) fn send(&mut self, ctx: &ApiContext, msg: u32, wparam: u32, lparam: u32) -> u32 {
        toolbar_proc(ctx, self, TB_HWND, msg, wparam, lparam)
    }

    /// WM_MOUSEMOVE to (x, y) of the toolbar.
    pub(super) fn move_to(&mut self, ctx: &ApiContext, x: i32, y: i32) {
        self.send(ctx, 0x0200, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16));
    }

    pub(super) fn hot_item(&mut self, ctx: &ApiContext) -> i32 {
        self.send(ctx, 0x447, 0, 0) as i32
    }

    /// The toolbar painted: its window's surface.
    pub(super) fn paint(&mut self, ctx: &ApiContext) -> Surface {
        self.send(ctx, 0x000F, 0, 0);
        ctx.shared.borrow().gdi.surfaces[&TB_PARENT].clone()
    }

    pub(super) fn rect_of(&mut self, ctx: &ApiContext, index: u32) -> Rect {
        assert_eq!(self.send(ctx, 0x41D, index, 0x2_8000), 1, "TB_GETITEMRECT {index}");
        gdi::read_rect(self, 0x2_8000).unwrap()
    }
}

impl GuestMemory for TbProgram {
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
        self.ptr_size
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, TB_PARENT_PROC);
        Some(self.parent_proc(args[1], args[2], args[3]))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, u64::from(TB_PARENT_PROC));
        Some(u64::from(self.parent_proc(args[1] as u32, args[2] as u32, args[3] as u32)))
    }
}

/// A toolbar of `style` in the program's window, both visible, with
/// buttons (image, command, state, style, label, dwData).
pub(super) fn hot_toolbar(ptr_size: u32, style: u32, buttons: &[(i32, u32, u8, u8, &str, u32)]) -> (ApiContext, TbProgram) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        gui.windows.push(crate::win32::GuestWindow { hwnd: TB_PARENT, wndproc: TB_PARENT_PROC, class: "Program".into(), width: 640, height: 200, visible: true, ..Default::default() });
        gui.windows.push(crate::win32::GuestWindow {
            hwnd: TB_HWND,
            parent: TB_PARENT,
            class: "ToolbarWindow32".into(),
            style: 0x5000_0000 | style | CCS_NORESIZE | CCS_NODIVIDER,
            width: 600,
            height: 40,
            visible: true,
            ..Default::default()
        });
    }
    let mut program = TbProgram {
        memory: crate::win32::nt6::testing::Sparse::new(ptr_size),
        ptr_size,
        hot: Vec::new(),
        refuse_hot: false,
        drawn: Vec::new(),
        given: Vec::new(),
        answers: HashMap::new(),
        colours: Vec::new(),
        background: None,
        erases: Vec::new(),
        rebar: false,
        told: Vec::new(),
        deleting: Vec::new(),
    };
    let size = button_size(&program);
    for (n, (image, command, state, style, text, data)) in buttons.iter().enumerate() {
        let text_at = 0x3_0000 + n as u32 * 0x100;
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide(&mut program, text_at, &units, true);
        let string = if text.is_empty() { u32::MAX } else { text_at };
        crate::win32::x64::write_struct(&mut program, &TBBUTTON, 0x2_2000 + n as u32 * size, &[*image as u32, *command, *state as u32, *style as u32, 0, *data, string]);
    }
    assert_eq!(program.send(&ctx, 0x444, buttons.len() as u32, 0x2_2000), 1, "TB_ADDBUTTONSW");
    (ctx, program)
}

pub(super) const HOT_BUTTONS: [(i32, u32, u8, u8, &str, u32); 4] = [
    (0, 101, TBSTATE_ENABLED, 0, "", 0x11),
    (0, 0, 0, BTNS_SEP, "", 0),
    (1, 103, 0, 0, "", 0x33),
    (2, 104, TBSTATE_ENABLED, 0, "", 0x44),
];

pub(super) fn centre(r: Rect) -> (i32, i32) {
    (r.left + r.width() / 2, r.top + r.height() / 2)
}

pub(super) fn pixel(s: &Surface, x: i32, y: i32) -> u32 {
    s.get(x, y).unwrap() & 0xFF_FFFF
}

pub(super) fn count(s: &Surface, r: Rect, colour: u32) -> usize {
    (r.left..r.right).flat_map(|x| (r.top..r.bottom).map(move |y| (x, y))).filter(|&(x, y)| pixel(s, x, y) == colour).count()
}

/// An image list of `colours.len()` 16 x 15 images, each one colour.
pub(super) fn solid_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, colours: &[u32]) -> u32 {
    let mut list = ImageList::new(16, 15, 0, 4, 4);
    list.push(colours.iter().map(|&c| IconImage { width: 16, height: 15, pixels: vec![Some(c); 16 * 15] }).collect());
    add_image_list(ctx, memory, list)
}

/// The toolbar invalidated and painted (its images go through the
/// paint DC, clipped to what is invalid).
pub(super) fn repaint(ctx: &ApiContext, program: &mut TbProgram) -> Surface {
    invalidate(ctx, TB_HWND);
    program.paint(ctx)
}

pub(super) fn font(ctx: &ApiContext, face: &str, height: i32) -> u32 {
    let lf = gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
    ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf))
}

/// Whether "Segoe UI" is Selawik here (the fonts folder).
pub(super) fn has_selawik(ctx: &ApiContext, handle: u32) -> bool {
    crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "Selawik")
}
