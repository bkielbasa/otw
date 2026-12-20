//! What the rebar's tests share: bars, bands and a parent that records what it is told.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

// ── #731: headers ────────────────────────────────────────────────

/// A rebar 400 wide in a parent 400 wide.
pub(super) fn bar() -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
    let ctx = ApiContext::default();
    let memory = crate::win32::nt6::testing::Sparse::new(4);
    let (parent, hwnd) = (0x800, 0x801);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 400, height: 300, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, class: "ReBarWindow32".into(), width: 400, height: 30, visible: true, ..Default::default() });
    }
    (ctx, memory, hwnd)
}

/// RB_INSERTBANDW of a band: (style, label, child, cxMinChild,
/// cyMinChild); RBBS_CHILDEDGE besides `style` (#1008: `add`).
pub(super) fn insert(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32)) {
    let style = RBBS_CHILDEDGE | style;
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::win32::unicode::write_wide(memory, 0x2_2000, &units, true);
    let info = 0x2_1000;
    let _ = memory.write_bytes(info, &[0u8; 0x80]);
    let v = View::new(memory, &REBARBANDINFO, info);
    let mut mask = RBBIM_STYLE | RBBIM_CHILDSIZE;
    if !text.is_empty() {
        mask |= RBBIM_TEXT;
    }
    if child != 0 {
        mask |= RBBIM_CHILD;
    }
    for (field, value) in [(0, REBARBANDINFO.size(false)), (1, mask), (2, style), (5, 0x2_2000), (8, child), (9, min.0), (10, min.1)] {
        v.set(memory, field, value);
    }
    assert_eq!(rebar_proc(ctx, memory, hwnd, 0x040A, u32::MAX, info), 1);
}

/// cxHeader as RB_GETBANDINFOW gives it, and the style.
pub(super) fn header_of(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, band: u32) -> (i32, u32) {
    let info = 0x2_4000;
    let v = View::new(memory, &REBARBANDINFO, info);
    v.set(memory, 0, REBARBANDINFO.size(false));
    v.set(memory, 1, RBBIM_HEADERSIZE | RBBIM_STYLE);
    rebar_proc(ctx, memory, hwnd, 0x041C, band, info);
    (v.get32(memory, 19) as i32, v.get32(memory, 2))
}

pub(super) fn width_of(ctx: &ApiContext, text: &str) -> i32 {
    LabelFont::default().width(ctx, &text.encode_utf16().collect::<Vec<u16>>())
}

// ── #779: colours and bitmaps ────────────────────────────────────

/// RB_GETBANDINFOW's clrFore, clrBack and hbmBack for band `band`.
pub(super) fn colours_of(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, band: u32) -> (u32, u32, u32) {
    let info = 0x2_4000;
    let v = View::new(memory, &REBARBANDINFO, info);
    v.set(memory, 0, REBARBANDINFO.size(false));
    v.set(memory, 1, RBBIM_COLORS | RBBIM_BACKGROUND);
    assert_eq!(rebar_proc(ctx, memory, hwnd, 0x041C, band, info), 1);
    (v.get32(memory, 3), v.get32(memory, 4), v.get32(memory, 12))
}

// ── #790: rows and band borders ──────────────────────────────────

/// Fixed bands (no grippers) of the given minimum sizes and styles.
pub(super) fn bands(style: u32, sizes: &[(i32, i32, u32)]) -> Rebar {
    let mut rebar = Rebar { style, ..Rebar::default() };
    for &(min_cx, min_cy, band_style) in sizes {
        rebar.bands.push(Band { min_cx, min_cy, style: band_style | RBBS_FIXEDSIZE | RBBS_CHILDEDGE, ..Band::new() });
    }
    rebar
}

pub(super) fn rects(rebar: &Rebar, width: i32) -> Vec<(usize, Rect)> {
    place(rebar, width).iter().map(|p| (p.row, p.rect)).collect()
}

// ── #791, #792: dragging, toggling, hit tests; CCS_* and sizing ─────

const PARENT_PROC: u32 = 0x40_9000;
const WS_CHILD_VISIBLE: u32 = 0x5000_0000;

/// A program whose window (0x800, its client 400 x 300 at the
/// screen's corner) holds the rebar (0x801) and records the rebar's
/// notifications: (code, uBand of NMREBAR or NMREBARCHEVRON, else
/// -1); RBN_CHEVRONPUSHED's rectangle and RBN_AUTOSIZE's
/// (fChanged, rcTarget, rcActual). It answers `answers`' codes.
/// #800: RBN_CHILDSIZE's (uBand, wID, rcChild, rcBand), its rcChild
/// changed to `child_rect` when given; RBN_AUTOBREAK's (uBand, wID,
/// uMsg, fStyleCurrent, fAutoBreak), fAutoBreak cleared for the wIDs
/// in `refuse`; whose chevron the bar drew pushed during
/// RBN_CHEVRONPUSHED (read from `shared`).
pub(super) struct Recorder {
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    pub(super) seen: Vec<(u32, i32)>,
    pub(super) chevron: Option<Rect>,
    pub(super) autosize: Option<(u32, Rect, Rect)>,
    pub(super) answers: Vec<(u32, u32)>,
    pub(super) child_sizes: Vec<(u32, u32, Rect, Rect)>,
    pub(super) child_rect: Option<Rect>,
    pub(super) breaks: Vec<(u32, u32, u32, u32, u32)>,
    pub(super) refuse: Vec<u32>,
    pub(super) shared: Option<std::rc::Rc<core::cell::RefCell<crate::win32::SharedState>>>,
    pub(super) pushed: Option<Option<usize>>,
}

impl Recorder {
    pub(super) fn codes(&self) -> Vec<u32> {
        self.seen.iter().map(|s| s.0).collect()
    }
}

impl GuestMemory for Recorder {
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
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        let (msg, lparam) = (args[1], args[3]);
        if msg != WM_NOTIFY {
            return Some(0);
        }
        let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
        let band = match code {
            RBN_BEGINDRAG | RBN_ENDDRAG => View::new(&self.memory, &NMREBAR, lparam).get32(self, 5) as i32,
            RBN_CHEVRONPUSHED => {
                let v = View::new(&self.memory, &NMREBARCHEVRON, lparam);
                self.chevron = crate::win32::gdi::read_rect(self, v.at(7));
                if let Some(shared) = &self.shared {
                    self.pushed = shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().rebars.get(&0x801).map(|r| r.chevron_pushed);
                }
                v.get32(self, 4) as i32
            }
            RBN_CHILDSIZE => {
                let v = View::new(&self.memory, &NMREBARCHILDSIZE, lparam);
                let (band, id) = (v.get32(self, 4), v.get32(self, 5));
                let (child, rect) = (crate::win32::gdi::read_rect(self, v.at(6)).unwrap(), crate::win32::gdi::read_rect(self, v.at(7)).unwrap());
                self.child_sizes.push((band, id, child, rect));
                if let Some(new) = self.child_rect {
                    let _ = crate::win32::gdi::write_rect(self, v.at(6), new);
                }
                // Kept out of `seen`, which the drag tests compare whole.
                return Some(0);
            }
            RBN_AUTOBREAK => {
                let v = View::new(&self.memory, &NMREBARAUTOBREAK, lparam);
                let values = (v.get32(self, 4), v.get32(self, 5), v.get32(self, 7), v.get32(self, 8), v.get32(self, 9));
                self.breaks.push(values);
                if self.refuse.contains(&values.1) {
                    v.set(self, 9, 0);
                }
                return Some(0);
            }
            RBN_AUTOSIZE => {
                let v = View::new(&self.memory, &NMRBAUTOSIZE, lparam);
                let changed = v.get32(self, 4);
                let (target, actual) = (crate::win32::gdi::read_rect(self, v.at(5)).unwrap(), crate::win32::gdi::read_rect(self, v.at(6)).unwrap());
                self.autosize = Some((changed, target, actual));
                -1
            }
            _ => -1,
        };
        self.seen.push((code, band));
        Some(self.answers.iter().find(|a| a.0 == code).map_or(0, |a| a.1))
    }
}

/// A rebar of style `style` (and WS_CHILD | WS_VISIBLE) at (x, y),
/// `size` big, in a parent whose client is 400 x 300.
pub(super) fn recorded(style: u32, at: (i32, i32), size: (i32, i32)) -> (ApiContext, Recorder, u32) {
    let ctx = ApiContext::default();
    let (parent, hwnd) = (0x800, 0x801);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: WS_CHILD_VISIBLE | style, x: at.0, y: at.1, width: size.0, height: size.1, visible: true, class: "ReBarWindow32".into(), ..Default::default() });
    }
    let memory = Recorder {
        memory: crate::win32::nt6::testing::Sparse::new(4),
        seen: Vec::new(),
        chevron: None,
        autosize: None,
        answers: Vec::new(),
        child_sizes: Vec::new(),
        child_rect: None,
        breaks: Vec::new(),
        refuse: Vec::new(),
        shared: Some(ctx.shared.clone()),
        pushed: None,
    };
    (ctx, memory, hwnd)
}

/// RB_INSERTBANDW of a band: its style, label, child, cxMinChild and
/// cyMinChild, cx, cxIdeal, wID; the full REBARBANDINFO.
#[allow(clippy::too_many_arguments)]
/// RB_INSERTBANDW of a band with RBBS_CHILDEDGE and `style`, as most
/// programs make them (#1008: without it a band is only as high as
/// its child; `add_styled` for that).
pub(super) fn add(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32), cx: u32, ideal: u32, id: u32) {
    add_styled(ctx, p, hwnd, RBBS_CHILDEDGE | style, text, child, min, cx, ideal, id);
}

/// RB_INSERTBANDW of a band of `style` alone.
pub(super) fn add_styled(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, style: u32, text: &str, child: u32, min: (u32, u32), cx: u32, ideal: u32, id: u32) {
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::win32::unicode::write_wide(p, 0x2_2000, &units, true);
    let info = 0x2_1000;
    let _ = p.write_bytes(info, &[0u8; 0x80]);
    let v = View::new(p, &REBARBANDINFO, info);
    let mut mask = RBBIM_STYLE | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_IDEALSIZE | RBBIM_ID;
    if !text.is_empty() {
        mask |= RBBIM_TEXT;
    }
    if child != 0 {
        mask |= RBBIM_CHILD;
    }
    for (field, value) in [(0, REBARBANDINFO.size(false)), (1, mask), (2, style), (5, 0x2_2000), (8, child), (9, min.0), (10, min.1), (11, cx), (13, id), (14, min.1), (17, ideal)] {
        v.set(p, field, value);
    }
    assert_eq!(rebar_proc(ctx, p, hwnd, 0x040A, u32::MAX, info), 1);
}

/// Three movable bands without labels, cxMinChild 50 (63 with the
/// gripper's header and the 4 after the child), the first `cx` wide.
pub(super) fn three(style: u32, cx: u32) -> (ApiContext, Recorder, u32) {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | style, (0, 0), (400, 30));
    for (i, (cx, band_style)) in [(cx, 0), (0, 0), (0, 0)].into_iter().enumerate() {
        add(&ctx, &mut p, hwnd, band_style, "", 0, (50, 20), cx, 0, 0x41 + i as u32);
    }
    p.seen.clear();
    (ctx, p, hwnd)
}

pub(super) fn mouse(ctx: &ApiContext, p: &mut Recorder, hwnd: u32, msg: u32, (x, y): (i32, i32)) {
    rebar_proc(ctx, p, hwnd, msg, 0, ((y as u32) << 16) | (x as u32 & 0xFFFF));
}

/// The bands' (left, right) and wIDs in order.
pub(super) fn spans(ctx: &ApiContext, hwnd: u32) -> Vec<(i32, i32, u32)> {
    with_rebar(ctx, hwnd, |r| r.visible().into_iter().map(|i| (r.bands[i].rect.left, r.bands[i].rect.right, r.bands[i].id)).collect())
}

pub(super) fn window_rect(ctx: &ApiContext, hwnd: u32) -> Rect {
    ctx.shared.borrow().gui.window(hwnd).map(|w| Rect::new(w.x, w.y, w.x + w.width, w.y + w.height)).unwrap()
}

pub(super) fn placed_of(rebar: &Rebar) -> Vec<Placed> {
    placed(rebar)
}

// ── #800: RBN_CHILDSIZE, RBN_AUTOBREAK, the chevron's states, the frame ──

pub(super) fn child_window(ctx: &ApiContext, hwnd: u32, class: &str, height: i32) {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x800, style: 0x4000_0000, width: 10, height, visible: true, class: class.into(), ..Default::default() });
}

pub(super) fn window_of(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap()
}
