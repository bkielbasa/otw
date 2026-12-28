//! CBEN_GETDISPINFO, CBEN_BEGINEDIT and CBEN_ENDEDIT of a ComboBoxEx32
//! in the A and the W form, as its parent answered WM_NOTIFYFORMAT,
//! against Windows' (`scripts/windows-oracle/nf2240.c`, part `cbex`,
//! #2243, testdata/nf2240cbex-windows.txt). Each test does what the
//! probe did, for a 32- and a 64-bit program, with comctl32 5.82 and 6.
//!
//! Not compared: the "mask 6" lines (Windows asks the images of an item
//! inserted without any as it draws it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, NMHDR};

const KEPT: &str = include_str!("../testdata/nf2240cbex-windows.txt");
const PROCS: [(u32, &str); 5] =
    [(0x7F00_0100, "OTW_ComboBoxProc"), (0x7F00_0200, "OTW_ListBoxProc"), (0x7F00_0300, "OTW_EditProc"), (0x7F00_0400, "DefWindowProcA"), (0x7F00_0500, "OTW_ComboBoxExProc")];
const TOP: u32 = 0x110;
const TOP_PROC: u32 = 0x40_9000;
const BUFFER: u32 = 0x2_1000;
const ITEM: u32 = 0x2_2000;
const WIDE: u32 = 0x2_3000;

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    /// WM_NOTIFYFORMAT's answer.
    answer: u32,
    /// What the probe would print.
    log: Vec<String>,
}

fn hex(units: &[u16], digits: usize) -> String {
    units.iter().map(|u| format!(" {u:0digits$x}")).collect()
}

impl Program<'_> {
    /// The probe's `combo_details`: the notification printed, a text
    /// asked for given in the form asked.
    fn notified(&mut self, lparam: u32) {
        let header = NMHDR.size(self.ptr_size() == 8);
        let code = View::new(&self.memory, &NMHDR, lparam).get32(self, 2) as i32;
        let wide = matches!(code, -807 | -806);
        let form = if wide { 'W' } else { 'A' };
        match code {
            -800 | -807 => {
                let item = View::new(&self.memory, &COMBOBOXEXITEM, lparam + header);
                let (mask, text) = (item.get32(self, 0), item.get32(self, 2));
                let (index, room, data) = (item.get32(self, 1) as i32, item.get32(self, 3), item.get32(self, 8));
                self.log.push(format!("    GETDISPINFO{form} mask {mask:x} iItem {index} cchTextMax {room} text {} lParam {data}", if text == 0 { "null" } else { "buffer" }));
                if mask & 1 != 0 {
                    let bytes = if wide { [0x77u16, 0x20AC, 0x20, 0x74, 0].iter().flat_map(|u| u.to_le_bytes()).collect() } else { b"a\x80 t\0".to_vec() };
                    self.memory.write_bytes(text, &bytes).unwrap();
                }
            }
            -805 | -806 => {
                let [changed, selection] = [0, 4].map(|at| self.memory.read_u32(lparam + header + at).unwrap() as i32);
                let text = lparam + header + 8;
                let units: Vec<u16> = if wide { crate::win32::unicode::read_wstr_at(self, u64::from(text)) } else { read_cstr(self, text).iter().map(|&b| u16::from(b)).collect() };
                let why = self.memory.read_u32(text + if wide { 520 } else { 260 }).unwrap();
                self.log.push(format!("    ENDEDIT{form} changed {changed} selection {selection} why {why} text{}", hex(&units, if wide { 4 } else { 2 })));
            }
            code => self.log.push(format!("    code {code}")),
        }
    }

    fn step(&mut self, name: &str) {
        self.log.push(format!("  {name}:"));
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        send(self.ctx, self, hwnd, msg, wparam, lparam)
    }

    fn insert(&mut self, ex: u32, mask: u32, text: Option<&str>) {
        self.memory.write_bytes(ITEM, &[0; 64]).unwrap();
        let view = View::new(&self.memory, &COMBOBOXEXITEM, ITEM);
        for (field, value) in [(0, mask), (2, WIDE), (8, 55)] {
            view.set(self, field, value);
        }
        view.set_wide(self, 1, u64::MAX);
        for field in [4, 5, 7] {
            view.set(self, field, u32::MAX);
        }
        match text {
            Some(text) => {
                let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                self.memory.write_bytes(WIDE, &units).unwrap();
            }
            None => view.set_wide(self, 2, u64::MAX),
        }
        self.send(ex, 0x040B, 0, ITEM);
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
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, TOP_PROC);
        match args[1] {
            WM_NOTIFYFORMAT => return Some(self.answer),
            0x004E => self.notified(args[3]),
            _ => {}
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, args[0], args[1], args[2], args[3]))
    }
}

/// The parent's window is an ANSI one, as the probe's: its answer alone
/// decides.
fn context(ptr: u32, v6: bool) -> ApiContext {
    let ctx = ApiContext {
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    user::ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.uxtheme.themed = v6;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "Probe".into(), style: WS_POPUP, wndproc: TOP_PROC, visible: true, width: 400, height: 300, ..Default::default() });
        shared.gui.active_hwnd = TOP;
        shared.gui.focus_hwnd = TOP;
    }
    ctx
}

fn made(p: &mut Program<'_>) -> u32 {
    let ctx = p.ctx;
    let params = CreateParams { class: "ComboBoxEx32".into(), style: WS_CHILD | WS_VISIBLE | 2, width: 200, height: 100, parent: TOP, menu: 7, ..Default::default() };
    let ex = user::create_window(ctx, p, params);
    assert_ne!(ex, 0);
    ex
}

#[test]
fn the_parent_is_asked_for_texts_and_told_of_the_edit_in_the_form_it_answered() {
    for (ptr, v6) in [(4, false), (4, true), (8, false), (8, true)] {
        for answer in [NFR_ANSI, NFR_UNICODE] {
            let what = format!("pointers of {ptr}, version 6 {v6}, the parent answers {answer}");
            let ctx = &context(ptr, v6);
            let mut program = Program { ctx, memory: Sparse::new(ptr), answer, log: Vec::new() };
            let p = &mut program;
            let ex = made(p);
            let edit = p.send(ex, 0x0407, 0, 0);
            p.log.clear();
            p.step("insert a callback item");
            p.insert(ex, 0x37, None);
            p.step("insert a text");
            p.insert(ex, 0x1, Some("abc\u{20ac}"));
            p.step("CB_GETLBTEXTLEN 0");
            let length = p.send(ex, 0x0149, 0, 0);
            p.log.push(format!("    -> {length}"));
            p.step("CB_GETLBTEXT 0");
            // (The text in the code page here; the UTF-16 a W caller
            // gets is `unicode::wide_reply`'s.)
            let length = p.send(ex, 0x0148, 0, BUFFER);
            let units = crate::win32::unicode::ansi_to_wide(&read_cstr(p, BUFFER));
            p.log.push(format!("    -> {length}:{}", hex(&units, 4)));
            for (name, msg, wide) in [("CBEM_GETITEMA 0", 0x0404, false), ("CBEM_GETITEMW 0", 0x040D, true)] {
                p.step(name);
                p.memory.write_bytes(BUFFER, &[0; 64]).unwrap();
                p.memory.write_bytes(ITEM, &[0; 64]).unwrap();
                let view = View::new(&p.memory, &COMBOBOXEXITEM, ITEM);
                for (field, value) in [(0, 1), (2, BUFFER), (3, 20)] {
                    view.set(p, field, value);
                }
                let answer = p.send(ex, msg, 0, ITEM);
                let units: Vec<u16> = if wide { crate::win32::unicode::read_wstr_at(p, u64::from(BUFFER)) } else { read_cstr(p, BUFFER).iter().map(|&b| u16::from(b)).collect() };
                p.log.push(format!("    -> {answer}:{}", hex(&units, if wide { 4 } else { 2 })));
            }
            p.step("CB_SETCURSEL 1");
            p.send(ex, 0x014E, 1, 0);
            p.step("the focus");
            user::set_focus(ctx, p, ex);
            p.step("a text typed");
            // EM_REPLACESEL, as SendMessageW sends it.
            let (ansi, units) = (b"xyz\x80", [0x78u16, 0x79, 0x7A, 0x20AC]);
            p.memory.write_bytes(BUFFER, b"xyz\x80\0").unwrap();
            crate::win32::unicode::with_text(ctx, ansi, &units, || send(ctx, p, edit, 0x00C2, 0, BUFFER));
            p.step("Return");
            p.send(edit, WM_KEYDOWN, 0x0D, 1);
            p.step("the focus again");
            user::set_focus(ctx, p, TOP);
            user::set_focus(ctx, p, ex);
            p.step("the focus gone");
            user::set_focus(ctx, p, TOP);
            p.step("destroyed");
            user::destroy_window(ctx, p, ex);
            let heading = format!("a ComboBoxEx32, the parent answers {answer}:");
            let kept: Vec<&str> = KEPT.lines().skip_while(|l| *l != heading).skip(1).take_while(|l| l.starts_with(' ')).filter(|l| !l.contains(" mask 6 ")).collect();
            assert!(kept.len() > 30, "{what}");
            let log: Vec<&str> = p.log.iter().map(String::as_str).filter(|l| !l.contains(" mask 6 ")).collect();
            assert_eq!(log, kept, "{what}");
        }
    }
}

/// CBEN_ENDEDITW has the letters the code page lacks.
#[test]
fn cben_endeditw_has_the_whole_text_of_the_edit() {
    let ctx = &context(4, false);
    let mut program = Program { ctx, memory: Sparse::new(4), answer: NFR_UNICODE, log: Vec::new() };
    let p = &mut program;
    let ex = made(p);
    let edit = p.send(ex, 0x0407, 0, 0);
    user::set_focus(ctx, p, ex);
    p.memory.write_bytes(BUFFER, b"?\0").unwrap();
    crate::win32::unicode::with_text(ctx, b"?", &[0x4E2D], || send(ctx, p, edit, 0x00C2, 0, BUFFER));
    p.log.clear();
    p.send(edit, WM_KEYDOWN, 0x0D, 1);
    assert_eq!(p.log, ["    ENDEDITW changed -1 selection -1 why 2 text 4e2d"]);
}

/// The parent's answer changed: NF_REQUERY and CCM_SETUNICODEFORMAT
/// change the form, a rebar's program is told in the rebar's.
#[test]
fn nf_requery_changes_the_form_of_cben_getdispinfo() {
    let ctx = &context(4, false);
    let mut program = Program { ctx, memory: Sparse::new(4), answer: NFR_ANSI, log: Vec::new() };
    let p = &mut program;
    let ex = made(p);
    p.insert(ex, 0x1, None);
    let mut asked = |p: &mut Program<'_>| {
        p.log.clear();
        p.send(ex, 0x0149, 0, 0);
        p.log.concat().contains("GETDISPINFOW")
    };
    assert!(!asked(p));
    p.answer = NFR_UNICODE;
    assert!(!asked(p), "not asked again");
    assert_eq!(p.send(ex, WM_NOTIFYFORMAT, TOP, NF_REQUERY), NFR_UNICODE);
    assert!(asked(p));
    assert_eq!(p.send(ex, 0x2005, 0, 0), 1);
    assert!(!asked(p));
    assert_eq!(p.send(ex, 0x2006, 0, 0), 0);
}
