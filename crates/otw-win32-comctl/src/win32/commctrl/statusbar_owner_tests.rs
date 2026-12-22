//! A status bar's SBT_OWNERDRAW part (#1302), replayed from Windows
//! Server 2025, comctl32 version 5 and 6, themed and with the theme taken
//! off (`scripts/windows-oracle/sb1302.c`, run 50906805641, kept as
//! `testdata/sb1302-windows.txt` and `sb1302v6-windows.txt`; Server 2022
//! the same but for the DRAWITEMSTRUCT fields the bar does not set).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const V5: &str = include_str!("../testdata/sb1302-windows.txt");
const V6: &str = include_str!("../testdata/sb1302v6-windows.txt");
const PRINT_V5: &str = include_str!("../testdata/sb1343-windows.txt");
const PRINT_V6: &str = include_str!("../testdata/sb1343v6-windows.txt");
const PARENT: u32 = 0x600;
const PARENT_PROC: u32 = 0x40_6100;
const BAR: u32 = 0x700;
const BAR_PROC: u32 = 0x7000_0410;
const ID: u32 = 103;
const SB_SETTEXTA: u32 = 0x401;
const SB_GETTEXTA: u32 = 0x402;
const SB_GETTEXTLENGTHA: u32 = 0x403;
const SB_SETPARTS: u32 = 0x404;
const SB_SIMPLE: u32 = 0x409;
const SB_GETRECT: u32 = 0x40A;
const SB_SETTEXTW: u32 = 0x40B;
const SB_GETTEXTLENGTHW: u32 = 0x40C;
const SB_GETTEXTW: u32 = 0x40D;
const SB_SETICON: u32 = 0x40F;
const ICON: u32 = 0x50_0016;
const RED: u32 = 0xFF_0000;
const GREEN: u32 = 0x00_FF00;
const TEXT_AT: u32 = 0x2_2000;
const BUFFER: u32 = 0x2_3000;

/// A WM_DRAWITEM the parent was sent, and its DC's state then.
#[derive(Debug)]
struct Seen {
    wparam: u32,
    /// The DRAWITEMSTRUCT's hDC.
    dc: u32,
    /// CtlType, CtlID, itemID, itemAction, itemState, hwndItem.
    fields: [u32; 6],
    rect: Rect,
    data: u64,
    font: u32,
    text: u32,
    bk: u32,
    bk_mode: u32,
    align: u32,
    clip: Option<Rect>,
}

/// The program: its window holds the bar and records WM_DRAWITEM; it may
/// fill rcItem green, or leave the DC with other colours and font.
struct Program {
    memory: crate::win32::nt6::testing::Sparse,
    ctx: ApiContext,
    drawn: Vec<Seen>,
    fill: bool,
    spoil: bool,
}

impl Program {
    fn parent_proc(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        if msg != 0x002B {
            return 0;
        }
        let view = crate::win32::x64::View::new(self, &crate::win32::x64::DRAWITEMSTRUCT, lparam);
        let fields = [0, 1, 2, 3, 4, 5].map(|f| view.get32(self, f));
        let hdc = view.get32(self, 6);
        let rect = gdi::read_rect(self, view.at(7)).unwrap();
        let data = view.get(self, 8);
        let ctx = self.ctx.clone();
        let (font, text, bk, bk_mode, align, clip) = {
            let shared = ctx.shared.borrow();
            let dc = &shared.gdi.dcs[&hdc].attrs;
            (dc.font, dc.text_color, dc.bk_color, dc.bk_mode, dc.text_align, dc.clip.as_ref().map(|c| c.bounds()))
        };
        self.drawn.push(Seen { wparam, dc: hdc, fields, rect, data, font, text, bk, bk_mode, align, clip });
        if self.fill {
            gdi::with_dc(&ctx, self, hdc, |target, dctx| {
                target.fill_rect(dctx.rect(rect.left, rect.top, rect.right, rect.bottom), &crate::win32::gfx::Fill::Solid(GREEN), crate::win32::gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
            });
        }
        if self.spoil {
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = 0x00_FF00;
                dc.attrs.bk_color = 0xFF_0000;
                dc.attrs.bk_mode = 1;
                dc.attrs.text_align = 6;
                dc.attrs.font = 0x1234;
                dc.attrs.clip = None;
            }
        }
        1
    }
}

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
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        Some(self.parent_proc(args[1], args[2], args[3]))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, u64::from(PARENT_PROC));
        Some(u64::from(self.parent_proc(args[1] as u32, args[2] as u32, args[3] as u32)))
    }
}

/// The program's window and in it a bar 784 wide and `height` high with
/// the grip, id 103, its font given, parts 200, 400 and the rest.
fn program(ptr_size: u32, height: i32, style: u32) -> (ApiContext, Program) {
    // The bar's messages (UpdateWindow's WM_PAINT) reach status_proc.
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_StatusProc".to_string(), BAR_PROC)].into_iter().collect()),
        procs: std::rc::Rc::new([(BAR_PROC, "OTW_StatusProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, class: "Program".into(), width: 800, height: 300, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: BAR, parent: PARENT, id: ID, wndproc: BAR_PROC, class: "msctls_statusbar32".into(), style: 0x5000_0000 | SBARS_SIZEGRIP | style, width: 784, height, visible: true, ..Default::default() });
        let image = crate::win32::icon::IconImage { width: 16, height: 16, pixels: vec![Some(RED); 256] };
        shared.gui.icons.insert(ICON, crate::win32::icon::Icon { large: image.clone(), small: image });
    }
    give_bar_font(&ctx, BAR);
    let mut program = Program { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), ctx: ctx.clone(), drawn: Vec::new(), fill: false, spoil: false };
    set_parts(&ctx, &mut program, &[200, 400, -1]);
    paint(&ctx, &mut program);
    (ctx, program)
}

fn set_parts(ctx: &ApiContext, program: &mut Program, edges: &[i32]) {
    for (i, edge) in edges.iter().enumerate() {
        program.write_u32(0x2_1000 + i as u32 * 4, *edge as u32).unwrap();
    }
    assert_eq!(status_proc(ctx, program, BAR, SB_SETPARTS, edges.len() as u32, 0x2_1000), 1);
}

fn set_text(ctx: &ApiContext, program: &mut Program, wparam: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(program, TEXT_AT, &units, true);
    assert_eq!(status_proc(ctx, program, BAR, SB_SETTEXTW, wparam, TEXT_AT), 1);
}

fn set_owner(ctx: &ApiContext, program: &mut Program, part: u32, data: u32) {
    assert_eq!(status_proc(ctx, program, BAR, SB_SETTEXTW, part | SBT_OWNERDRAW, data), 1);
}

/// UpdateWindow.
fn paint(ctx: &ApiContext, program: &mut Program) {
    user::update_window(ctx, program, BAR);
}

fn invalidate_rect(ctx: &ApiContext, rect: Option<Rect>) {
    user::invalidate(&mut ctx.shared.borrow_mut().gui, BAR, rect, true, false);
}

fn part_rect(ctx: &ApiContext, program: &mut Program, part: u32) -> Rect {
    assert_eq!(status_proc(ctx, program, BAR, SB_GETRECT, part, 0x2_8000), 1);
    gdi::read_rect(program, 0x2_8000).unwrap()
}

/// The (l, t, r, b) after `marker` in `line`.
fn rect_after(line: &str, marker: &str) -> Option<Rect> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let rest = rest.strip_prefix('(')?;
    let n: Vec<i32> = rest[..rest.find(')')?].split(", ").map(|n| n.parse().unwrap()).collect();
    Some(Rect::new(n[0], n[1], n[2], n[3]))
}

/// The word after `marker` in `line`, up to a comma, semicolon or space.
fn word_after<'a>(line: &'a str, marker: &str) -> &'a str {
    let rest = &line[line.find(marker).unwrap_or_else(|| panic!("{marker} in {line}")) + marker.len()..];
    rest.split([',', ';', ' ']).next().unwrap()
}

/// One look's lines of an oracle, read in order.
struct Oracle<'a> {
    lines: Vec<&'a str>,
    at: usize,
    look: &'a str,
}

impl<'a> Oracle<'a> {
    fn new(text: &'a str, look: &'a str) -> Self {
        let lines: Vec<&str> = text.lines().collect();
        let start = lines.iter().position(|l| *l == format!("{look}, round 2:")).unwrap_or_else(|| panic!("{look}"));
        let end = lines[start + 1..].iter().position(|l| l.ends_with(", round 2:") || *l == "done").map_or(lines.len(), |e| start + 1 + e);
        Self { lines: lines[start..end].to_vec(), at: 0, look }
    }

    /// The next line that starts `  {label}: `, its rest, and the
    /// WM_DRAWITEM lines that follow it.
    fn step(&mut self, label: &str) -> (&'a str, Vec<&'a str>) {
        let prefix = format!("  {label}: ");
        let index = self.lines[self.at..].iter().position(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{}: {label}", self.look)) + self.at;
        self.at = index + 1;
        let records: Vec<&str> = self.lines[self.at..].iter().take_while(|l| l.starts_with("    WM_DRAWITEM")).copied().collect();
        self.at += records.len();
        (&self.lines[index][prefix.len()..], records)
    }

    /// The next `part P: ...` lines of SB_GETTEXT and SB_GETTEXTLENGTH.
    fn texts(&mut self, part: u32) -> (&'a str, &'a str) {
        let (all, _) = self.step(&format!("part {part}"));
        let (null, _) = self.step(&format!("part {part}"));
        (all, null)
    }
}

/// What the parent was sent, against Windows's lines: wParam and CtlID
/// the bar's id, itemID, hwndItem the bar, itemData, rcItem, and where
/// the line has it the DC's font (the bar's), colours, background mode,
/// alignment and clip box. CtlType, itemAction and itemState Windows
/// does not set (Server 2022 gives garbage): 0.
fn compare(look: &str, label: &str, windows: &[&str], seen: &[Seen], font: u32) {
    assert_eq!(seen.len(), windows.len(), "{look}: {label}: {seen:?}");
    for (line, seen) in windows.iter().zip(seen) {
        let context = format!("{look}: {label}: {line}");
        assert_eq!(seen.wparam.to_string(), word_after(line, "wParam ").trim_end_matches(':'), "{context}");
        assert_eq!(seen.fields[1].to_string(), word_after(line, "CtlID "), "{context}");
        assert_eq!(seen.fields[2].to_string(), word_after(line, "itemID "), "{context}");
        assert_eq!((seen.fields[0], seen.fields[3], seen.fields[4]), (0, 0, 0), "{context}");
        assert_eq!(word_after(line, "hwndItem "), "the");
        assert_eq!(seen.fields[5], BAR, "{context}");
        assert_eq!(format!("{:x}", seen.data), word_after(line, "itemData "), "{context}");
        // (The last part's, to the end, past its SB_GETRECT under the grip.)
        assert_eq!(Some(seen.rect), rect_after(line, "rcItem "), "{context}");
        if line.contains("; hDC ") {
            assert_eq!(word_after(line, "font "), "the", "{context}");
            assert_eq!(seen.font, font, "{context}");
            assert_eq!(format!("{:06x}", seen.text), word_after(line, "text "), "{context}");
            assert_eq!(seen.text, crate::win32::gfx::rgb_to_colorref(sys_color(18)), "COLOR_BTNTEXT: {context}");
            assert_eq!(format!("{:06x}", seen.bk), word_after(line, "bk "), "{context}");
            assert_eq!(seen.bk_mode.to_string(), word_after(line, "bk mode "), "{context}");
            assert_eq!(seen.align.to_string(), word_after(line, "align "), "{context}");
            assert_eq!(seen.clip, rect_after(line, "clip box 2 "), "{context}");
        }
    }
}

/// SB_GETTEXT(W/A), SB_GETTEXTLENGTH(W/A) and SB_GETTEXTW with no buffer
/// of `part`, in the probe's words (buffers 0xCC before).
fn texts(ctx: &ApiContext, program: &mut Program, part: u32) -> (String, String) {
    program.write_bytes(BUFFER, &[0xCC; 64]).unwrap();
    program.write_bytes(BUFFER + 0x100, &[0xCC; 64]).unwrap();
    let w = status_proc(ctx, program, BAR, SB_GETTEXTW, part, BUFFER);
    let a = status_proc(ctx, program, BAR, SB_GETTEXTA, part, BUFFER + 0x100);
    let wn = status_proc(ctx, program, BAR, SB_GETTEXTLENGTHW, part, 0);
    let an = status_proc(ctx, program, BAR, SB_GETTEXTLENGTHA, part, 0);
    let wbuf = program.read_bytes(BUFFER, 6).unwrap();
    let abuf = program.read_bytes(BUFFER + 0x100, 3).unwrap();
    let all = format!(
        "SB_GETTEXTW {w:x}, buffer {:04x} {:04x} {:04x}; SB_GETTEXTA {a:x}, buffer {:02x} {:02x} {:02x}; SB_GETTEXTLENGTHW {wn:x}; SB_GETTEXTLENGTHA {an:x}",
        u16::from_le_bytes([wbuf[0], wbuf[1]]),
        u16::from_le_bytes([wbuf[2], wbuf[3]]),
        u16::from_le_bytes([wbuf[4], wbuf[5]]),
        abuf[0],
        abuf[1],
        abuf[2]
    );
    let null = format!("SB_GETTEXTW NULL buffer {:x}", status_proc(ctx, program, BAR, SB_GETTEXTW, part, 0));
    (all, null)
}

fn check_texts(ctx: &ApiContext, program: &mut Program, oracle: &mut Oracle, part: u32) {
    let windows = oracle.texts(part);
    let otw = texts(ctx, program, part);
    assert_eq!((otw.0.as_str(), otw.1.as_str()), windows, "{}: part {part}", oracle.look);
}

/// The looks of both versions: the oracle, the look and whether OTW
/// draws it themed.
fn looks() -> [(&'static str, &'static str, bool); 3] {
    [(V5, "classic", false), (V6, "themed", true), (V6, "theme off", false)]
}

/// The bar's height in a look: rcItem's bottom and 1.
fn height_of(oracle: &str, look: &str) -> i32 {
    let o = Oracle::new(oracle, look);
    let line = o.lines.iter().find(|l| l.contains("rcItem (")).unwrap();
    rect_after(line, "rcItem ").unwrap().bottom + 1
}

/// When the parent is sent WM_DRAWITEM (round 2 of the probe): during
/// SB_SETTEXT, which paints the part at once (nothing left to paint) and
/// only it; not while the bar is hidden; when any pixel of the part's
/// SB_GETRECT is to be painted, its border too, and not for the 2
/// between parts nor for the other parts.
#[test]
fn an_owner_drawn_part_is_drawn_by_the_parent_when_windows_draws_it() {
    for ptr_size in [4, 8] {
        for (text, look, themed) in looks() {
            let (ctx, mut program) = program(ptr_size, height_of(text, look), 0);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let font = ctx.shared.borrow().gui.window(BAR).unwrap().font;
            let mut oracle = Oracle::new(text, look);
            let pending = |ctx: &ApiContext, program: &mut Program, oracle: &mut Oracle, label: &str, visible: bool| {
                let (rest, records) = oracle.step(label);
                assert_eq!(rest.split(' ').next().unwrap(), program.drawn.len().to_string(), "{look}: {label}");
                // (The probe counts, not prints, what SB_SETTEXT sent.)
                if !rest.contains("before any paint") {
                    compare(look, label, &records, &program.drawn, font);
                }
                program.drawn.clear();
                if visible && rest.contains("before any paint") {
                    assert!(rest.contains("update none"));
                    assert!(ctx.shared.borrow().gui.window(BAR).unwrap().update.is_empty(), "{look}: {label}: painted at once");
                }
            };
            set_text(&ctx, &mut program, 0, "Zero");
            pending(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 0 Zero", true);
            set_owner(&ctx, &mut program, 1, 0x11);
            pending(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 1 | SBT_OWNERDRAW", true);
            set_text(&ctx, &mut program, 2, "Two");
            pending(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 2 Two", true);
            ctx.shared.borrow_mut().gui.window_mut(BAR).unwrap().visible = false;
            set_owner(&ctx, &mut program, 1, 0x12);
            pending(&ctx, &mut program, &mut oracle, "hidden, SB_SETTEXTW 1 | SBT_OWNERDRAW", false);
            ctx.shared.borrow_mut().gui.window_mut(BAR).unwrap().visible = true;
            invalidate_rect(&ctx, None);
            paint(&ctx, &mut program);
            pending(&ctx, &mut program, &mut oracle, "shown", true);
            let p1 = part_rect(&ctx, &mut program, 1);
            let mid = (p1.top + p1.bottom) / 2;
            let spots = [
                ("part 1's left edge pixel", Rect::new(p1.left, mid, p1.left + 1, mid + 1)),
                ("part 1's right edge pixel", Rect::new(p1.right - 1, mid, p1.right, mid + 1)),
                ("part 1's top edge pixel", Rect::new(p1.left + 50, p1.top, p1.left + 51, p1.top + 1)),
                ("part 1's bottom edge pixel", Rect::new(p1.left + 50, p1.bottom - 1, p1.left + 51, p1.bottom)),
                ("rcItem's first pixel", Rect::new(p1.left + 1, p1.top + 1, p1.left + 2, p1.top + 2)),
                ("between parts 0 and 1", Rect::new(p1.left - 2, mid, p1.left, mid + 1)),
            ];
            for (label, rect) in spots {
                invalidate_rect(&ctx, Some(rect));
                paint(&ctx, &mut program);
                pending(&ctx, &mut program, &mut oracle, label, true);
            }
            let (p0, p2) = (part_rect(&ctx, &mut program, 0), part_rect(&ctx, &mut program, 2));
            invalidate_rect(&ctx, Some(p0));
            invalidate_rect(&ctx, Some(p2));
            paint(&ctx, &mut program);
            pending(&ctx, &mut program, &mut oracle, "parts 0 and 2", true);
        }
    }
}

/// Simple mode's texts and an owner-drawn 255 (round 2): SB_SETTEXT 255
/// with SBT_OWNERDRAW keeps nothing, in simple mode or not; SB_GETTEXT
/// 255 answers 0 and writes nothing; the simple text's flags are in the
/// high word of a part's answer in simple mode; SB_SETTEXT of a part in
/// simple mode sets that part, not the simple text.
#[test]
fn simple_mode_texts_and_an_owner_drawn_simple_part_are_as_windows() {
    for (text, look, themed) in looks() {
        let (ctx, mut program) = program(8, height_of(text, look), 0);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let font = ctx.shared.borrow().gui.window(BAR).unwrap().font;
        let mut oracle = Oracle::new(text, look);
        set_text(&ctx, &mut program, 0, "Zero");
        set_owner(&ctx, &mut program, 1, 0x12);
        set_text(&ctx, &mut program, 2, "Two");
        program.drawn.clear();
        let step = |_: &ApiContext, program: &mut Program, oracle: &mut Oracle, label: &str| {
            let (rest, records) = oracle.step(label);
            assert_eq!(rest.split(' ').next().unwrap(), program.drawn.len().to_string(), "{look}: {label}");
            compare(look, label, &records, &program.drawn, font);
            program.drawn.clear();
        };
        set_owner(&ctx, &mut program, 255, 0xAB);
        step(&ctx, &mut program, &mut oracle, "not simple, SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xAB");
        check_texts(&ctx, &mut program, &mut oracle, 255);
        status_proc(&ctx, &mut program, BAR, SB_SIMPLE, 1, 0);
        paint(&ctx, &mut program);
        step(&ctx, &mut program, &mut oracle, "SB_SIMPLE TRUE");
        check_texts(&ctx, &mut program, &mut oracle, 0);
        set_text(&ctx, &mut program, 255, "Simple");
        step(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 255 Simple");
        check_texts(&ctx, &mut program, &mut oracle, 0);
        set_owner(&ctx, &mut program, 255, 0xCD);
        step(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xCD");
        check_texts(&ctx, &mut program, &mut oracle, 0);
        check_texts(&ctx, &mut program, &mut oracle, 255);
        set_text(&ctx, &mut program, 255 | SBT_NOBORDERS, "Simple2");
        step(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 255 | SBT_NOBORDERS Simple2");
        check_texts(&ctx, &mut program, &mut oracle, 0);
        set_text(&ctx, &mut program, 2, "Two in simple mode");
        step(&ctx, &mut program, &mut oracle, "SB_SETTEXTW 2 Two in simple mode");
        check_texts(&ctx, &mut program, &mut oracle, 0);
        check_texts(&ctx, &mut program, &mut oracle, 2);
        status_proc(&ctx, &mut program, BAR, SB_SIMPLE, 0, 0);
        paint(&ctx, &mut program);
        step(&ctx, &mut program, &mut oracle, "SB_SIMPLE FALSE");
        check_texts(&ctx, &mut program, &mut oracle, 2);
        check_texts(&ctx, &mut program, &mut oracle, 1);
    }
}

/// The probe's first round, every look: each WM_DRAWITEM's fields and DC
/// (the bar's font, COLOR_BTNTEXT on white, OPAQUE, the clip rcItem and
/// what is invalid of it), SB_GETTEXT's answers (the value, an empty
/// text written; the length 0 and the flags), the same value set again
/// drawn again, two owner-drawn parts in their order, SBT_NOBORDERS,
/// SBT_POPOUT and SBT_RTLREADING with it, SB_SETTEXTA, simple mode (the
/// parts not drawn, a part set in it drawn after); the parent's changes
/// to the DC do not stay. (WM_PRINTCLIENT and WM_PAINT with a DC are
/// replayed as a whole paint; WM_SETFONT's DejaVu Sans as the height it
/// gives the bar; the 64-bit value OTW cannot pass.)
#[test]
fn an_owner_drawn_parts_wm_drawitem_and_texts_are_as_windows() {
    for ptr_size in [4, 8] {
        for (text, look, themed) in looks() {
            let (ctx, mut program) = program(ptr_size, height_of(text, look), 0);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let font = ctx.shared.borrow().gui.window(BAR).unwrap().font;
            let mut oracle = Oracle::new(text, look);
            let step = |program: &mut Program, oracle: &mut Oracle, label: &str| {
                let (rest, records) = oracle.step(label);
                assert_eq!(rest.split(' ').next().unwrap(), program.drawn.len().to_string(), "{look}: {label}: {:?}", program.drawn);
                compare(look, label, &records, &program.drawn, font);
                program.drawn.clear();
            };
            let whole = |ctx: &ApiContext, program: &mut Program| {
                invalidate_rect(ctx, None);
                paint(ctx, program);
            };
            set_text(&ctx, &mut program, 0, "Zero");
            set_text(&ctx, &mut program, 2, "Two");
            step(&mut program, &mut oracle, "texts 0 and 2");
            set_owner(&ctx, &mut program, 1, 0x1234_5678);
            step(&mut program, &mut oracle, "during SB_SETTEXTW");
            paint(&ctx, &mut program);
            step(&mut program, &mut oracle, "first paint");
            check_texts(&ctx, &mut program, &mut oracle, 1);
            let (p0, p1, p2) = (part_rect(&ctx, &mut program, 0), part_rect(&ctx, &mut program, 1), part_rect(&ctx, &mut program, 2));
            for (label, rect) in [
                ("part 0 invalid", Some(p0)),
                ("part 2 invalid", Some(p2)),
                ("part 1's right half invalid", Some(Rect::new(p1.left + 100, p1.top, p1.right, p1.bottom))),
                ("the pixel above part 1's left invalid", Some(Rect::new(p1.left, 0, p1.left + 1, 1))),
                ("all invalid", None),
            ] {
                invalidate_rect(&ctx, rect);
                paint(&ctx, &mut program);
                step(&mut program, &mut oracle, label);
            }
            set_text(&ctx, &mut program, 0, "Zero again");
            step(&mut program, &mut oracle, "SB_SETTEXTW 0 Zero again");
            set_owner(&ctx, &mut program, 1, 0x1234_5678);
            step(&mut program, &mut oracle, "SB_SETTEXTW 1 | SBT_OWNERDRAW, the same 0x12345678");
            set_owner(&ctx, &mut program, 1, 0x1234);
            step(&mut program, &mut oracle, "SB_SETTEXTW 1 | SBT_OWNERDRAW, 0x1234");
            set_owner(&ctx, &mut program, 1, 0);
            step(&mut program, &mut oracle, "SB_SETTEXTW 1 | SBT_OWNERDRAW, 0");
            check_texts(&ctx, &mut program, &mut oracle, 1);
            set_owner(&ctx, &mut program, 1, 0x1234_5678);
            step(&mut program, &mut oracle, "reset");
            whole(&ctx, &mut program);
            step(&mut program, &mut oracle, "WM_PRINTCLIENT");
            whole(&ctx, &mut program);
            step(&mut program, &mut oracle, "WM_PAINT with the DC");
            status_proc(&ctx, &mut program, BAR, SB_SETICON, 1, ICON);
            paint(&ctx, &mut program);
            step(&mut program, &mut oracle, "SB_SETICON 1");
            status_proc(&ctx, &mut program, BAR, SB_SETICON, 1, 0);
            paint(&ctx, &mut program);
            program.drawn.clear();
            // The parent leaves the DC changed: the next part's DC is the
            // bar's again.
            set_owner(&ctx, &mut program, 0, 0xA0);
            set_owner(&ctx, &mut program, 2, 0xA2);
            set_text(&ctx, &mut program, 1, "One");
            step(&mut program, &mut oracle, "set");
            program.spoil = true;
            whole(&ctx, &mut program);
            program.spoil = false;
            step(&mut program, &mut oracle, "all invalid");
            whole(&ctx, &mut program);
            step(&mut program, &mut oracle, "WM_PRINTCLIENT");
            set_text(&ctx, &mut program, 0, "Zero");
            set_text(&ctx, &mut program, 2, "Two");
            for (label, flags, data) in [("SBT_OWNERDRAW | SBT_NOBORDERS", SBT_NOBORDERS, 0x55), ("SBT_OWNERDRAW | SBT_POPOUT", 0x200, 0x56), ("SBT_OWNERDRAW | SBT_RTLREADING", 0x400, 0x57)] {
                set_owner(&ctx, &mut program, 1 | flags, data);
                step(&mut program, &mut oracle, label);
                check_texts(&ctx, &mut program, &mut oracle, 1);
            }
            set_text(&ctx, &mut program, 1, "Plain");
            step(&mut program, &mut oracle, "SB_SETTEXTW 1 Plain");
            check_texts(&ctx, &mut program, &mut oracle, 1);
            let answer = status_proc(&ctx, &mut program, BAR, SB_SETTEXTA, 1 | SBT_OWNERDRAW, 0x1234_5678);
            assert!(oracle.lines.contains(&format!("  SB_SETTEXTA 1 | SBT_OWNERDRAW, 0x12345678 -> {answer}").as_str()), "{look}");
            step(&mut program, &mut oracle, "SB_SETTEXTA");
            check_texts(&ctx, &mut program, &mut oracle, 1);
            // WM_SETFONT (DejaVu Sans): the bar as high as Windows made it.
            let (_, records) = oracle.step("WM_SETFONT DejaVu Sans");
            let height = rect_after(records[0], "rcItem ").unwrap().bottom + 1;
            ctx.shared.borrow_mut().gui.window_mut(BAR).unwrap().height = height;
            status_proc(&ctx, &mut program, BAR, SB_SIMPLE, 1, 0);
            paint(&ctx, &mut program);
            step(&mut program, &mut oracle, "SB_SIMPLE TRUE, part 1 owner-drawn");
            set_owner(&ctx, &mut program, 255, 0xABCD);
            step(&mut program, &mut oracle, "SB_SETTEXTW 255 | SBT_OWNERDRAW, 0xABCD");
            whole(&ctx, &mut program);
            step(&mut program, &mut oracle, "WM_PRINTCLIENT");
            for part in [255, 1, 0] {
                check_texts(&ctx, &mut program, &mut oracle, part);
            }
            set_owner(&ctx, &mut program, 1, 0xBEEF);
            step(&mut program, &mut oracle, "in simple mode SB_SETTEXTW 1 | SBT_OWNERDRAW, 0xBEEF");
            for part in [255, 1] {
                check_texts(&ctx, &mut program, &mut oracle, part);
            }
            status_proc(&ctx, &mut program, BAR, SB_SIMPLE, 0, 0);
            paint(&ctx, &mut program);
            step(&mut program, &mut oracle, "SB_SIMPLE FALSE");
            for part in [1, 255] {
                check_texts(&ctx, &mut program, &mut oracle, part);
            }
        }
    }
}

/// The bar draws an owner-drawn part's background, border and icon
/// before the parent is asked, and its grip after: a parent that fills
/// rcItem green covers the icon (Windows: the icon's pixel green
/// afterwards, the whole rcItem green) and not the grip, nor the part's
/// border (as `afterwards:` of the probe).
#[test]
fn the_parent_draws_over_the_icon_and_under_the_grip() {
    for (text, look, themed) in looks() {
        let (ctx, mut program) = program(8, height_of(text, look), 0);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let line = Oracle::new(text, look).lines.iter().find(|l| l.starts_with("    afterwards: icon")).copied().unwrap();
        status_proc(&ctx, &mut program, BAR, SB_SETICON, 1, ICON);
        set_owner(&ctx, &mut program, 1, 0x1234_5678);
        set_owner(&ctx, &mut program, 2, 0x22);
        program.fill = true;
        invalidate_rect(&ctx, None);
        paint(&ctx, &mut program);
        // (A child draws in its top-level window's surface; the bar is at
        // its (0, 0).)
        let surface = ctx.shared.borrow().gdi.surfaces[&PARENT].clone();
        let at = |x: i32, y: i32| surface.get(x, y).unwrap() & 0xFF_FFFF;
        // "icon (x, y) colour"
        let point: Vec<i32> = line.split("icon (").nth(1).unwrap().split(')').next().unwrap().split(", ").map(|n| n.parse().unwrap()).collect();
        assert_eq!(word_after(line, &format!("icon ({}, {}) ", point[0], point[1])), "00ff00", "{look}");
        assert_eq!(at(point[0], point[1]), GREEN, "{look}: the icon is under the parent's");
        let p1 = part_rect(&ctx, &mut program, 1);
        let green = (p1.top..p1.bottom).flat_map(|y| (p1.left..p1.right).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == GREEN).count();
        assert_eq!(green.to_string(), word_after(line, "green "), "{look}: rcItem whole");
        assert_ne!(at(p1.left, (p1.top + p1.bottom) / 2), GREEN, "{look}: not its border");
        // The grip, in part 2's rcItem, over the parent's green.
        let (width, height) = (784, height_of(text, look));
        let grip: Vec<u32> = (0..16).flat_map(|d| [(width - 2 - d, height - 2), (width - 3, height - 3 - d)]).map(|(x, y)| at(x, y)).collect();
        assert!(grip.iter().any(|&c| c != GREEN), "{look}: the grip is drawn after");
    }
}

/// The tooltip's "cut off" (#1267): an owner-drawn part has no text, so
/// a long lParam in a part 10 wide is not cut off; the text is.
#[test]
fn an_owner_drawn_part_is_never_cut_off() {
    for (text, look, themed) in looks() {
        let (ctx, mut program) = program(8, height_of(text, look), 0x800);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let lines = Oracle::new(text, look).lines;
        set_parts(&ctx, &mut program, &[10, -1]);
        let long: Vec<u16> = "A long text in a narrow part".encode_utf16().collect();
        unicode::write_wide(&mut program, TEXT_AT, &long, true);
        status_proc(&ctx, &mut program, BAR, SB_SETTEXTW, SBT_OWNERDRAW, TEXT_AT);
        let windows = lines.iter().find(|l| l.starts_with("  owner-drawn (lParam a long text), part 10 wide: ")).unwrap();
        assert_eq!(status_text_cut(&ctx, BAR, 0), windows.ends_with("asked (cut off)"), "{look}");
        assert_eq!(status_part_text(&ctx, BAR, 0), Vec::<u16>::new(), "the lParam is not read");
        status_proc(&ctx, &mut program, BAR, SB_SETTEXTW, 0, TEXT_AT);
        let windows = lines.iter().find(|l| l.starts_with("  the text, part 10 wide: ")).unwrap();
        assert_eq!(status_text_cut(&ctx, BAR, 0), windows.ends_with("asked (cut off)"), "{look}");
    }
}

const WIDE_V5: &str = include_str!("../testdata/sb1316-windows.txt");
const WIDE_V6: &str = include_str!("../testdata/sb1316v6-windows.txt");

/// #1316, replayed from Windows Server 2025 and 2022 (sb1303.c round 1316,
/// x64, run 50978914639, `testdata/sb1316-windows.txt` and
/// `sb1316v6-windows.txt`): a 64-bit program's SB_SETTEXT value keeps all
/// 64 bits: WM_DRAWITEM's itemData, SB_GETTEXT's answer (with an empty
/// text written, with or without a buffer) and, as SB_GETTEXTLENGTH's,
/// the flags 0x1000 in the high word; 0x80000000, 0xffffffff and -1 come
/// back as they were set (no sign extension of a half).
#[test]
fn a_64_bit_programs_owner_drawn_value_comes_back_whole() {
    let hex = |line: &str, marker: &str| u64::from_str_radix(word_after(line, marker), 16).unwrap();
    let mut checked = 0;
    for oracle in [WIDE_V5, WIDE_V6] {
        let (ctx, mut program) = program(8, 23, 0);
        let lines: Vec<&str> = oracle.lines().skip_while(|l| *l != "round data").take_while(|l| *l != "round hit").collect();
        for (at, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("    part ").filter(|r| r.contains(": value ")) else { continue };
            let part: u32 = rest[..1].parse().unwrap();
            let value = hex(line, "value ");
            let group = &lines[at + 1..at + 8];
            let find = |marker: &str| *group.iter().find(|l| l.trim_start().starts_with(marker)).unwrap_or_else(|| panic!("{marker} in {line}"));
            let whole = |ctx: &ApiContext, low: u32| crate::win32::x64::result_whole(ctx, low);
            program.drawn.clear();
            let wparam = part | SBT_OWNERDRAW;
            let low = crate::win32::x64::with_whole(&ctx, &[u64::from(SB_SETTEXTW), u64::from(wparam), value], || status_proc(&ctx, &mut program, BAR, SB_SETTEXTW, wparam, value as u32));
            assert_eq!(low, 1, "{line}");
            assert_eq!(program.drawn.len(), 1, "{line}");
            assert_eq!(program.drawn[0].data, hex(find("WM_DRAWITEM"), "itemData "), "{line}");
            assert_eq!(program.drawn[0].data, value, "{line}");
            program.write_bytes(BUFFER, &[0xAA; 16]).unwrap();
            let low = status_proc(&ctx, &mut program, BAR, SB_GETTEXTW, part, BUFFER);
            let expected = find("SB_GETTEXTW ->");
            assert_eq!(whole(&ctx, low), hex(expected, "-> "), "{expected}");
            let buffer = program.read_bytes(BUFFER, 6).unwrap();
            let units: Vec<String> = buffer.chunks(2).map(|c| format!("{:04x}", u16::from_le_bytes([c[0], c[1]]))).collect();
            assert_eq!(format!("buffer {}", units.join(" ")), expected[expected.find("buffer").unwrap()..], "{expected}");
            program.write_bytes(BUFFER, &[0xAA; 16]).unwrap();
            let low = status_proc(&ctx, &mut program, BAR, SB_GETTEXTA, part, BUFFER);
            let expected = find("SB_GETTEXTA ->");
            assert_eq!(whole(&ctx, low), hex(expected, "-> "), "{expected}");
            let buffer = program.read_bytes(BUFFER, 3).unwrap();
            let bytes: Vec<String> = buffer.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(format!("buffer {}", bytes.join(" ")), expected[expected.find("buffer").unwrap()..], "{expected}");
            let low = status_proc(&ctx, &mut program, BAR, SB_GETTEXTW, part, 0);
            assert_eq!(whole(&ctx, low), hex(find("SB_GETTEXTW (no buffer)"), "-> "), "{line}");
            for (message, marker) in [(SB_GETTEXTLENGTHW, "SB_GETTEXTLENGTHW"), (SB_GETTEXTLENGTHA, "SB_GETTEXTLENGTHA")] {
                let low = status_proc(&ctx, &mut program, BAR, message, part, 0);
                assert_eq!(whole(&ctx, low), hex(find(marker), "-> "), "{line}");
            }
            checked += 1;
        }
        // The other part kept its own; a plain text answers its length.
        let low = status_proc(&ctx, &mut program, BAR, SB_GETTEXTW, 1, 0);
        assert_eq!(crate::win32::x64::result_whole(&ctx, low), 0xAAAA_AAAA_BBBB_BBBB);
        set_text(&ctx, &mut program, 0, "Plain");
        assert_eq!(status_proc(&ctx, &mut program, BAR, SB_GETTEXTW, 0, 0), 5);
    }
    assert_eq!(checked, 2 * 9);
    // A 32-bit program: its 32 bits, as before.
    let (ctx, mut program) = program(4, 23, 0);
    set_owner(&ctx, &mut program, 0, 0x8000_0000);
    assert_eq!(program.drawn.last().unwrap().data, 0x8000_0000);
    assert_eq!(status_proc(&ctx, &mut program, BAR, SB_GETTEXTW, 0, 0), 0x8000_0000);
}

/// #1344, as Windows (sb1303.c round 1343, run 50987798704, Windows
/// Server 2025 and 2022, comctl32 5 and 6, `testdata/sb1343-windows.txt`
/// and `sb1343v6-windows.txt`): a bar painted by WM_PRINTCLIENT (with
/// PRF_CLIENT, with PRF_ERASEBKGND too, with no flag) or by WM_PAINT with
/// a DC in wParam answers 0 and sends one WM_DRAWITEM for its
/// owner-drawn part whose hDC is the caller's DC, rcItem the same as when
/// the bar paints itself, and what the parent draws is in the caller's
/// bitmap.
#[test]
fn an_owner_drawn_part_painted_for_a_print_carries_the_callers_dc() {
    use crate::win32::gdi::{Bitmap, GdiObject};
    for (text, themed) in [(PRINT_V5, false), (PRINT_V6, true)] {
        let lines: Vec<&str> = text.lines().skip_while(|l| *l != "round print").skip(1).collect();
        assert_eq!(lines.len(), 4, "{text}");
        for ptr_size in [4, 8] {
            for (line, (msg, flags)) in lines.iter().zip([(0x0318, 4), (0x0318, 0x24), (0x0318, 0), (0x000F, 0)]) {
                // (The probe's SetWindowPos made the themed bar 22 high, its
                // rcItem is of the 23 it measured itself.)
                let (ctx, mut program) = program(ptr_size, if themed { 23 } else { 22 }, 0);
                ctx.shared.borrow_mut().uxtheme.themed = themed;
                ctx.shared.borrow_mut().gui.window_mut(BAR).unwrap().width = 404;
                set_parts(&ctx, &mut program, &[100, 200, -1]);
                set_owner(&ctx, &mut program, 0, 0x1234);
                program.fill = true;
                program.drawn.clear();
                let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface: crate::win32::gfx::Surface::new(404, 60, 24), dib: None }));
                let call = |memory: &mut Program, name: &str, args: &[u32]| crate::win32::gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
                let hdc = call(&mut program, "CreateCompatibleDC", &[0]);
                call(&mut program, "SelectObject", &[hdc, target]);
                call(&mut program, "PatBlt", &[hdc, 0, 0, 404, 60, 0x00FF_0062]);
                let answer = user::send(&ctx, &mut program, BAR, msg, hdc, flags);
                let mut seen: Vec<&Seen> = program.drawn.iter().collect();
                let why = format!("{line}, {ptr_size}-bit, themed {themed}");
                assert_eq!(i64::from(answer), word_after(line, "-> ").parse::<i64>().unwrap(), "{why}");
                assert_eq!(seen.len(), word_after(line, "WM_DRAWITEM calls ").parse::<usize>().unwrap(), "{why}");
                let item = seen.remove(0);
                assert_eq!(item.dc == hdc, word_after(line, "the caller's ") == "1", "{why}");
                let n: Vec<i32> = line[line.find("rcItem ").unwrap() + 7..].split(',').next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
                assert_eq!(item.rect, Rect::new(n[0], n[1], n[2], n[3]), "{why}");
                let pixel = ctx.shared.borrow().gdi.bitmap_surface(target).unwrap().get(50, 10).unwrap() & 0xFF_FFFF;
                assert_eq!(pixel, GREEN, "what the parent filled is in the caller's bitmap: {why}");
            }
        }
    }
}
