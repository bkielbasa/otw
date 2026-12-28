//! What the tree view tests share: a guest with a parent window, and reading what a tree painted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[derive(Default)]
pub(super) struct Sparse(pub(super) std::collections::BTreeMap<u32, u8>);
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

/// A program whose tree view sorts (#724): its memory in either
/// layout, and its comparison function at `COMPARE`, which records
/// its arguments, answers by `answer` and fails from call
/// `fails_at` on; at call `meanwhile_at` it does `meanwhile` to the
/// tree.
pub(super) struct Program<'a> {
    pub(super) memory: Sparse,
    pub(super) ptr_size: u32,
    pub(super) ctx: &'a ApiContext,
    pub(super) hwnd: u32,
    pub(super) calls: Vec<(u64, u64, u64)>,
    pub(super) answer: fn(u64, u64, u64) -> i32,
    pub(super) fails_at: usize,
    pub(super) meanwhile_at: usize,
    pub(super) meanwhile: Meanwhile,
    /// What a sort from inside the function answered.
    pub(super) inner: Option<u32>,
    /// The TVN_GETDISPINFOs its window (`PARENT`) was sent: the code,
    /// the item and the mask (#733).
    pub(super) asked: Vec<(u32, u32, u32)>,
    /// Its answers by item: the text, iImage, cChildren and whether
    /// to add TVIF_DI_SETITEM.
    pub(super) answers: HashMap<u32, (&'static str, i32, i32, bool)>,
    /// Every notification its window was sent: the code, and an
    /// NMTREEVIEW's action, old item and new item.
    pub(super) told: Vec<(i32, u32, u32, u32)>,
    /// The same with what each NMTREEVIEW item had (#2235): the code,
    /// the action, the old and the new item's handle, mask and state,
    /// and their lParams.
    pub(super) fields: Vec<(i32, u32, [u32; 3], [u32; 3], u64, u64)>,
    /// The same as tree984.c prints them (#984), the items by their
    /// place in `order`; and the codes answered with 1.
    pub(super) log: Vec<String>,
    pub(super) order: Vec<u32>,
    pub(super) refuse: Vec<i32>,
    /// NM_CUSTOMDRAW (#1007): each one written down as `tips1003.c`
    /// prints it (the items by their place in `order`); the answers
    /// at CDDS_PREPAINT and CDDS_ITEMPREPAINT, the item answered
    /// CDRF_SKIPDEFAULT and the colours given at CDDS_ITEMPREPAINT.
    pub(super) drawn: Vec<String>,
    pub(super) draw_answers: (u32, u32),
    pub(super) draw_skip: u32,
    pub(super) draw_colours: Option<(u32, u32)>,
    /// #1020: every NM_CUSTOMDRAW as `draw1013.c` prints it, and the
    /// font put in the DC for CDRF_NEWFONT.
    pub(super) drawn1020: Vec<String>,
    pub(super) draw_font: Option<u32>,
    /// #2305: how often the window was sent WM_CTLCOLOREDIT, and the
    /// brush it answers.
    pub(super) colour_asks: u32,
    pub(super) colour_brush: u32,
}

/// The program's window that holds the tree, and its procedure.
pub(super) const PARENT: u32 = 0x200;
const PARENT_PROC: u32 = 0x40_2000;

#[derive(Clone, Copy)]
pub(super) enum Meanwhile {
    Nothing,
    SortAgain(u32),
    Delete(u32),
    Insert(u32),
    Destroy,
}

const COMPARE: u32 = 0x40_1000;

impl<'a> Program<'a> {
    pub(super) fn new(ctx: &'a ApiContext, ptr_size: u32) -> Self {
        let hwnd = 0x300;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 300, ..Default::default() });
        Self { memory: Sparse::default(), ptr_size, ctx, hwnd, calls: Vec::new(), answer: |_, _, _| 0, fails_at: usize::MAX, meanwhile_at: usize::MAX, meanwhile: Meanwhile::Nothing, inner: None, asked: Vec::new(), answers: HashMap::new(), told: Vec::new(), fields: Vec::new(),log: Vec::new(), order: Vec::new(), refuse: Vec::new(), drawn: Vec::new(), draw_answers: (0, 0), draw_skip: 0, draw_colours: None, drawn1020: Vec::new(), draw_font: None, colour_asks: 0, colour_brush: 0 }
    }

    /// Put the tree in the program's window, whose procedure is a
    /// Unicode one or not (#733).
    pub(super) fn parented(&mut self, wide: bool) {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, class: "Program".into(), width: 400, height: 400, wide_created: wide, ..Default::default() });
        shared.gui.window_mut(self.hwnd).unwrap().parent = PARENT;
        if wide {
            shared.gui.unicode_procs.insert(PARENT_PROC);
        }
    }

    /// The program's window procedure: TVN_GETDISPINFO answered by
    /// `answers`, in the character set of its code.
    fn parent_proc(&mut self, msg: u32, lparam: u32) -> u32 {
        // WM_CTLCOLOREDIT
        if msg == 0x0133 {
            self.colour_asks += 1;
            return self.colour_brush;
        }
        // WM_NOTIFYFORMAT, as the probes print it.
        if msg == 0x0055 {
            self.log.push(format!("    WM_NOTIFYFORMAT from <SysTreeView32> {}", if lparam == 3 { "NF_QUERY" } else { "NF_REQUERY" }));
            return crate::win32::controls::default_answer(self.ctx, PARENT);
        }
        if msg != WM_NOTIFY {
            return 0;
        }
        let x64 = self.ptr_size == 8;
        let code = View::new(self, &NMHDR, lparam).get32(self, 2);
        if code == crate::win32::header::NM_CUSTOMDRAW {
            return self.custom_draw(lparam);
        }
        if code != TVN_GETDISPINFOA && code != TVN_GETDISPINFOW {
            let (action_at, old_at, new_at, _) = nmtreeview_offsets(self);
            let action = self.read_u32(lparam + action_at).unwrap_or(0);
            let (old, new) = (View::new(self, &TVITEM, lparam + old_at).get32(self, 1), View::new(self, &TVITEM, lparam + new_at).get32(self, 1));
            self.told.push((code as i32, action, old, new));
            let fields = |program: &mut Self, at: u32| {
                let item = View::new(program, &TVITEM, lparam + at);
                ([item.get32(program, 1), item.get32(program, 0), item.get32(program, 2)], item.get(program, 9))
            };
            let ((old, old_param), (new, new_param)) = (fields(self, old_at), fields(self, new_at));
            self.fields.push((code as i32, action, old, new, old_param, new_param));
            let line = self.logged(code as i32, lparam);
            self.log.push(line);
            return u32::from(self.refuse.contains(&(code as i32)));
        }
        let item = View::new(self, &TVITEM, lparam + NMHDR.size(x64));
        let (mask, handle) = (item.get32(self, 0), item.get32(self, 1));
        self.asked.push((code, handle, mask));
        let Some(&(text, image, children, keep)) = self.answers.get(&handle) else { return 0 };
        if mask & TVIF_TEXT != 0 {
            let (buffer, capacity) = (item.get32(self, 4), item.get32(self, 5));
            assert!(capacity as usize > text.len());
            let bytes = if code == TVN_GETDISPINFOW { crate::win32::nt6::testing::wide(text) } else { [text.as_bytes(), b"\0"].concat() };
            self.write_bytes(buffer, &bytes);
        }
        item.set(self, 6, image as u32);
        item.set(self, 8, children as u32);
        if keep {
            item.set(self, 0, mask | TVIF_DI_SETITEM);
        }
        0
    }

    /// NM_CUSTOMDRAW written down (stage, rectangle; a row's item,
    /// state, lParam, colours and, before it is drawn, its depth) and
    /// answered.
    fn custom_draw(&mut self, lparam: u32) -> u32 {
        use crate::win32::header::{CDDS_ITEM, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
        let view = View::new(self, &NMTVCUSTOMDRAW, lparam);
        let stage = view.get32(self, NMCD_STAGE);
        let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
        let mut line = format!("stage {stage:#x} rc {} {} {} {}", r.left, r.top, r.right, r.bottom);
        let mut answer = 0;
        if stage & CDDS_ITEM != 0 {
            let handle = view.get32(self, NMCD_ITEM);
            let index = self.order.iter().position(|&h| h == handle).map_or(-1, |i| i as i32);
            let (state, param, text, back) = (view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM), view.get32(self, NMTV_TEXT), view.get32(self, NMTV_TEXTBK));
            line += &format!(" item {index} state {state:#x} lParam {param} text {text:#x} back {back:#x}");
            if stage == CDDS_ITEMPREPAINT {
                line += &format!(" level {}", view.get32(self, NMTV_LEVEL) as i32);
                answer = if handle == self.draw_skip { CDRF_SKIPDEFAULT } else { self.draw_answers.1 };
                if let Some((text, back)) = self.draw_colours {
                    view.set(self, NMTV_TEXT, text);
                    view.set(self, NMTV_TEXTBK, back);
                }
            }
        } else if stage == CDDS_PREPAINT {
            answer = self.draw_answers.0;
        }
        // (The answer as C's %#lx prints it.)
        self.drawn.push(if answer == 0 { format!("{line} -> 0") } else { format!("{line} -> {answer:#x}") });
        // As `draw1013.c` prints it (#1020): every field, the stage by
        // its name; the font given for CDRF_NEWFONT put in the DC.
        {
            use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_STATE};
            let handle = view.get32(self, NMCD_ITEM);
            let index = self.order.iter().position(|&h| h == handle).map_or(-1, |i| i as i32);
            let name = match stage {
                CDDS_PREPAINT => "PREPAINT",
                CDDS_POSTPAINT => "POSTPAINT",
                CDDS_ITEMPREPAINT => "ITEMPREPAINT",
                CDDS_ITEMPOSTPAINT => "ITEMPOSTPAINT",
                _ => "?",
            };
            let level = if stage & CDDS_ITEM != 0 { view.get32(self, NMTV_LEVEL) as i32 } else { 0 };
            let (state, param, text, back) = (view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM), view.get32(self, NMTV_TEXT), view.get32(self, NMTV_TEXTBK));
            self.drawn1020.push(format!("NM_CUSTOMDRAW {name} rc {} {} {} {} item {index} state {state:#x} lParam {param} text {text:#x} back {back:#x} level {level} -> {answer:#x}", r.left, r.top, r.right, r.bottom));
            if let (true, Some(font)) = (stage == CDDS_ITEMPREPAINT && answer & 0x2 != 0, self.draw_font) {
                let hdc = view.get32(self, NMCD_HDC);
                if let Some(dc) = self.ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                    dc.attrs.font = font;
                }
            }
        }
        answer
    }

    /// A notification as tree984.c prints it.
    fn logged(&mut self, code: i32, lparam: u32) -> String {
        let x64 = self.ptr_size == 8;
        let at = NMHDR.size(x64);
        let index = |program: &Self, handle: u32| program.order.iter().position(|&h| h == handle).map_or(if handle == 0 { -1 } else { 9 }, |i| i as i32);
        match code {
            -419..=-416 => {
                let item = if x64 { at + 8 } else { at + 4 };
                let handle = self.read_u32(lparam + item).unwrap();
                let after = item + self.ptr_size;
                let (changed, new, old) = (self.read_u32(lparam + at).unwrap(), self.read_u32(lparam + after).unwrap(), self.read_u32(lparam + after + 4).unwrap());
                format!("WM_NOTIFY {code} item {} changed {changed:x} new {new:x} old {old:x}", index(self, handle))
            }
            -450 | -451 | -401 | -402 => {
                let (action_at, old_at, new_at, _) = nmtreeview_offsets(self);
                let action = self.read_u32(lparam + action_at).unwrap();
                let (old, new) = (View::new(self, &TVITEM, lparam + old_at).get32(self, 1), View::new(self, &TVITEM, lparam + new_at).get32(self, 1));
                let state = View::new(self, &TVITEM, lparam + new_at).get32(self, 2);
                format!("WM_NOTIFY {code} action {action} old {} new {} new state {state:x}", index(self, old), index(self, new))
            }
            -412 => format!("WM_NOTIFY {code} key {:x}", self.read_u32(lparam + at).unwrap() & 0xFFFF),
            -24 => {
                let handle = self.read_u32(lparam + at).unwrap();
                let after = at + self.ptr_size;
                let (old, new) = (self.read_u32(lparam + after).unwrap(), self.read_u32(lparam + after + 4).unwrap());
                format!("WM_NOTIFY {code} item {} old {old} new {new}", index(self, handle))
            }
            _ => format!("WM_NOTIFY {code}"),
        }
    }

    /// TVM_INSERTITEMA of an item whose text, image and children are
    /// the parent's to give (LPSTR_TEXTCALLBACK, I_IMAGECALLBACK,
    /// I_CHILDRENCALLBACK), under `parent` after `after`.
    pub(super) fn insert_callback(&mut self, parent: u32, after: u32) -> u32 {
        let block = 0x1_0000;
        let size = self.ptr_size;
        self.write_ptr(block, u64::from(parent));
        self.write_ptr(block + size, u64::from(after));
        let item = View::new(self, &TVITEM, block + 2 * size);
        item.set(self, 0, TVIF_TEXT | TVIF_IMAGE | TVIF_CHILDREN);
        item.set_wide(self, 4, u64::MAX >> (64 - 8 * size));
        item.set(self, 6, I_CALLBACK as u32);
        item.set(self, 8, I_CALLBACK as u32);
        self.send(0x1100, 0, block)
    }

    /// TVM_GETITEMA/W of `mask` of an item: its text, iImage and
    /// cChildren.
    pub(super) fn get(&mut self, handle: u32, mask: u32, wide: bool) -> (String, i32, i32) {
        let (block, buffer) = (0x1_2000, 0x1_3000);
        self.write_bytes(buffer, &[0; 64]);
        let item = View::new(self, &TVITEM, block);
        for (field, value) in [(0, mask), (1, handle), (4, buffer), (5, 32), (6, 0), (8, 0)] {
            item.set(self, field, value);
        }
        assert_eq!(self.send(if wide { 0x113E } else { 0x110C }, 0, block), 1);
        let text = if wide { String::from_utf16_lossy(&unicode::read_wstr(self, buffer)) } else { String::from_utf8_lossy(&crate::win32::read_cstr(self, buffer)).into_owned() };
        (text, item.get32(self, 6) as i32, item.get32(self, 8) as i32)
    }

    pub(super) fn send(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        let (ctx, hwnd) = (self.ctx, self.hwnd);
        treeview_proc(ctx, self, hwnd, msg, wparam, lparam)
    }

    /// TVM_INSERTITEMA of `text` with `lparam` under `parent` after
    /// `after`.
    pub(super) fn insert(&mut self, parent: u32, after: u32, text: &str, lparam: u64) -> u32 {
        let (block, label) = (0x1_0000, 0x2_0000);
        self.write_bytes(label, &[text.as_bytes(), b"\0"].concat());
        let size = self.ptr_size;
        self.write_ptr(block, u64::from(parent));
        self.write_ptr(block + size, u64::from(after));
        let item = View::new(self, &TVITEM, block + 2 * size);
        item.set(self, 0, TVIF_TEXT | TVIF_PARAM);
        item.set(self, 4, label);
        item.set_wide(self, 9, lparam);
        self.send(0x1100, 0, block)
    }

    /// TVM_SORTCHILDRENCB of `parent`'s children with lParamSort.
    pub(super) fn sort_cb(&mut self, parent: u32, lparam_sort: u64) -> u32 {
        let block = 0x1_1000;
        let size = self.ptr_size;
        self.write_ptr(block, u64::from(parent));
        self.write_ptr(block + size, u64::from(COMPARE));
        self.write_ptr(block + 2 * size, lparam_sort);
        self.send(0x1115, 0, block)
    }

    /// The texts of `parent`'s children (0: the top items), in order.
    pub(super) fn names(&self, parent: u32) -> Vec<String> {
        with_tree(self.ctx, self.hwnd, |tree| {
            let list = if parent == 0 { tree.roots.clone() } else { tree.items[&parent].children.clone() };
            list.iter().map(|h| String::from_utf16_lossy(&tree.items[h].text)).collect()
        })
    }

    fn called(&mut self, args: [u64; 3]) -> Option<u32> {
        if self.calls.len() >= self.fails_at {
            return None;
        }
        self.calls.push((args[0], args[1], args[2]));
        if self.calls.len() == self.meanwhile_at {
            match self.meanwhile {
                Meanwhile::Nothing => {}
                Meanwhile::SortAgain(parent) => {
                    let answer = self.send(0x1113, 0, parent);
                    self.inner = Some(answer);
                }
                Meanwhile::Delete(item) => {
                    self.send(0x1101, 0, item);
                }
                Meanwhile::Insert(parent) => {
                    self.insert(parent, TVI_LAST, "new", 0);
                }
                Meanwhile::Destroy => {
                    self.send(user::WM_DESTROY, 0, 0);
                    let hwnd = self.hwnd;
                    self.ctx.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != hwnd);
                }
            }
        }
        Some((self.answer)(args[0], args[1], args[2]) as u32)
    }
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
        self.ptr_size
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        if func == PARENT_PROC {
            return Some(self.parent_proc(args[1], args[3]));
        }
        assert_eq!(self.ptr_size, 4, "a 32-bit call");
        assert_eq!((func, args.len()), (COMPARE, 3), "compare(lParam1, lParam2, lParamSort)");
        self.called([args[0], args[1], args[2]].map(u64::from))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func == u64::from(PARENT_PROC) {
            return Some(u64::from(self.parent_proc(args[1] as u32, args[3] as u32)));
        }
        assert_eq!(self.ptr_size, 8, "a 64-bit call");
        assert_eq!((func, args.len()), (u64::from(COMPARE), 3), "compare(lParam1, lParam2, lParamSort)");
        self.called([args[0], args[1], args[2]]).map(u64::from)
    }
}

/// The rows of the program's tree drawn by `draw_lines` (rows 16
/// high) on a white surface 120 x 100.
pub(super) fn drawn(program: &Program, style: u32, themed: bool) -> crate::win32::gfx::Surface {
    let tree = with_tree(program.ctx, program.hwnd, |tree| tree.clone());
    let mut surface = crate::win32::gfx::Surface::new(120, 100, 32);
    let mut p = user::Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 120, 100)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.fill(Rect::new(0, 0, 120, 100), 0xFFFFFF);
    for (row, &shown) in rows(&tree).iter().enumerate() {
        draw_lines(&mut p, &tree, style, shown, row as i32 * 16, 16, themed);
    }
    surface
}

pub(super) fn at(surface: &crate::win32::gfx::Surface, x: i32, y: i32) -> u32 {
    surface.get(x, y).unwrap() & 0xFF_FFFF
}

/// "A" (expanded: "A1", "A2" with a child, collapsed) and "B".
pub(super) fn lines_tree(program: &mut Program) -> (u32, u32, u32, u32) {
    let a = program.insert(TVI_ROOT, TVI_LAST, "A", 0);
    let a1 = program.insert(a, TVI_LAST, "A1", 0);
    let a2 = program.insert(a, TVI_LAST, "A2", 0);
    program.insert(a2, TVI_LAST, "A2a", 0);
    let b = program.insert(TVI_ROOT, TVI_LAST, "B", 0);
    program.send(0x1102, 2, a);
    (a, a1, a2, b)
}

/// The program's tree in its window (`PARENT`), visible, in `style`
/// (WS_CHILD added), with `lines_tree`'s items.
pub(super) fn painted_tree(ctx: &ApiContext, style: u32) -> (Program<'_>, (u32, u32, u32, u32)) {
    let mut program = Program::new(ctx, 4);
    program.parented(false);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        let tree = gui.window_mut(program.hwnd).unwrap();
        (tree.style, tree.visible) = (0x4000_0000 | style, true);
        gui.window_mut(PARENT).unwrap().visible = true;
    }
    let items = lines_tree(&mut program);
    (program, items)
}

/// The tree painted: its window's surface.
pub(super) fn paint_of(program: &mut Program) -> crate::win32::gfx::Surface {
    program.send(user::WM_PAINT, 0, 0);
    program.ctx.shared.borrow().gdi.surfaces[&PARENT].clone()
}

pub(super) fn count_in(s: &crate::win32::gfx::Surface, (x0, y0, x1, y1): (i32, i32, i32, i32), color: u32) -> usize {
    (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(s, x, y) == color).count()
}

/// "NAME(CHILD CHILD(...)) NAME": the items from `first` on, depth
/// first, read as TVSORT.EXE reads them (TVM_GETNEXTITEM and
/// TVM_GETITEMA's texts, a callback's asked of the parent).
fn shape(program: &mut Program, first: u32) -> String {
    let mut out = String::new();
    let mut item = first;
    while item != 0 {
        if item != first {
            out.push(' ');
        }
        out.push_str(&program.get(item, TVIF_TEXT, false).0);
        let child = program.send(0x110A, 4, item);
        if child != 0 {
            out.push_str(&format!("({})", shape(program, child)));
        }
        item = program.send(0x110A, 1, item);
    }
    out
}

pub(super) fn whole(program: &mut Program) -> String {
    let root = program.send(0x110A, 0, 0);
    shape(program, root)
}
