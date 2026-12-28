//! A ComboBoxEx32 and the owner-drawn ComboBox it holds against Windows'
//! answers to `scripts/windows-oracle/cbex2423.c` (#2423, run
//! 51942550719, Server 2025, comctl32 5.82: testdata/cbex2423-windows.txt).
//! Each test does here what the probe did there (a ComboBoxEx32 246 x 200
//! at 10,10 of the probe's window, id 77, CBS_DROPDOWNLIST, in MS Shell
//! Dlg, a 16 x 16 image list, five items of which the last is all
//! callbacks), for a 32- and a 64-bit program, and compares the answers
//! and what the control's subclass ("comboex"), its ComboBox's ("combo")
//! and the parent heard during each step: the kept lines under the
//! step's, without those that say what a subclass answered.
//!
//! Not compared: what the ComboBox answers an ANSI caller's CB_GETLBTEXT
//! and WM_GETTEXT (the "(A)" lines: Windows' answers the bytes of UTF-16
//! text and '?'), and the repainting between the steps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::combo_ex::COMBOBOXEXITEM;
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::View;

const KEPT: &str = include_str!("../testdata/cbex2423-windows.txt");

const PROCS: [(u32, &str); 5] =
    [(0x7F00_0100, "OTW_ComboBoxProc"), (0x7F00_0200, "OTW_ListBoxProc"), (0x7F00_0300, "OTW_EditProc"), (0x7F00_0400, "DefWindowProcA"), (0x7F00_0500, "OTW_ComboBoxExProc")];
const TOP_PROC: u32 = 0x40_9000;
const SUB_PROC: u32 = 0x40_9100;
const TOP: u32 = 0x110;
const TEXT: u32 = 0x2_0000;
const BUFFER: u32 = 0x2_1000;
const ITEM: u32 = 0x2_2000;
const WIDE: u32 = 0x2_3000;
const IMAGES: u32 = 0x5151;
const CBEIF_DI_SETITEM: u32 = 0x1000_0000;
/// The probe's items: text (None: LPSTR_TEXTCALLBACK), image, selected
/// image, indent (-1: callbacks) and lParam.
const ITEMS: [(Option<&str>, [i32; 3], u32); 5] =
    [(Some("a"), [0, 1, 0], 1111), (Some("bcd"), [1, 1, 1], 2222), (Some("gamma"), [2, 0, 2], 3333), (Some("nine char"), [0, 2, 0], 0), (None, [-1, -1, -1], 5555)];

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    /// What the subclasses and the parent heard, as the probe prints it.
    log: Vec<String>,
    ex: u32,
    /// The ComboBox's items' data when the step began.
    tokens: Vec<u64>,
    /// Whether the parent's CBEN_GETDISPINFO answers are to be kept.
    keeps: bool,
    /// The kept line the next step is looked for from.
    cursor: usize,
}

fn colour_name(msg: u32) -> &'static str {
    ["WM_CTLCOLORMSGBOX", "WM_CTLCOLOREDIT", "WM_CTLCOLORLISTBOX", "WM_CTLCOLORBTN", "WM_CTLCOLORDLG", "WM_CTLCOLORSCROLLBAR", "WM_CTLCOLORSTATIC"][(msg - 0x0132) as usize]
}

impl Program<'_> {
    fn window_name(&self, hwnd: u32) -> &'static str {
        if hwnd == self.ex {
            "comboex"
        } else if hwnd == self.inner() {
            "combo"
        } else {
            "another"
        }
    }

    fn data_name(&self, data: u64) -> String {
        let none = if self.memory.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
        match self.tokens.iter().position(|&token| token == data) {
            _ if data == none => "-1".into(),
            Some(index) => format!("what CB_GETITEMDATA {index} of the combo was"),
            None => "another".into(),
        }
    }

    /// What a subclass prints of an owner-draw message it gets.
    fn heard(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
        let who = self.window_name(hwnd);
        match msg {
            0x0132..=0x0138 => self.log.push(format!("{who} {} for {}", colour_name(msg), self.window_name(lparam))),
            WM_DRAWITEM => {
                let view = View::new(&self.memory, &crate::win32::x64::DRAWITEMSTRUCT, lparam);
                let fields = [0, 1, 2, 3, 4, 5].map(|field| view.get32(&mut self.memory, field));
                let rect = gdi::read_rect_at(&mut self.memory, view.at_whole(7)).unwrap();
                let data = view.get(&mut self.memory, 8);
                self.log.push(format!(
                    "{who} WM_DRAWITEM wParam {wparam}: CtlType {} CtlID {} itemID {} itemAction {} itemState {:x} from {} rcItem {},{} {}x{} itemData {}",
                    fields[0],
                    fields[1],
                    fields[2] as i32,
                    fields[3],
                    fields[4],
                    self.window_name(fields[5]),
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    self.data_name(data)
                ));
            }
            WM_DELETEITEM => {
                let view = View::new(&self.memory, &DELETEITEMSTRUCT, lparam);
                let fields = [0, 1, 2, 3].map(|field| view.get32(&mut self.memory, field));
                let data = view.get(&mut self.memory, 4);
                self.log.push(format!(
                    "{who} WM_DELETEITEM wParam {wparam}: CtlType {} CtlID {} itemID {} from {} itemData {}",
                    fields[0],
                    fields[1],
                    fields[2] as i32,
                    self.window_name(fields[3]),
                    self.data_name(data)
                ));
            }
            _ => {}
        }
    }

    /// What the parent prints of a notification, and its answer to
    /// CBEN_GETDISPINFOW: "called", images 3 and 4, indent 1.
    fn notified(&mut self, lparam: u32) {
        let ptr = self.memory.ptr_size();
        let code = self.memory.read_u32(lparam + 2 * ptr).unwrap_or(0) as i32;
        let view = View::new(&self.memory, &COMBOBOXEXITEM, lparam + 3 * ptr);
        let (mask, index, room, data) = (view.get32(&mut self.memory, 0), view.get32(&mut self.memory, 1) as i32, view.get32(&mut self.memory, 3), view.get(&mut self.memory, 8));
        let (ctx, ex, inner) = (self.ctx, self.ex, self.inner());
        let count = send(ctx, self, ex, 0x0146, 0, 0);
        match code {
            -807 => {
                let text = view.get(&mut self.memory, 2);
                self.log.push(format!("parent CBEN_GETDISPINFOW from comboex: mask {mask:x} iItem {index} pszText {} cchTextMax {room} lParam {data}, the comboex's CB_GETCOUNT {count}", if text != 0 { "a buffer" } else { "none" }));
                if mask & 0x1 != 0 && text != 0 {
                    let units: Vec<u8> = "called".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
                    self.memory.write_bytes(text as u32, &units);
                }
                for (flag, field, value) in [(0x2, 4, 3), (0x4, 5, 4), (0x10, 7, 1)] {
                    if mask & flag != 0 {
                        view.set(&mut self.memory, field, value);
                    }
                }
                if self.keeps {
                    view.set(&mut self.memory, 0, mask | CBEIF_DI_SETITEM);
                }
            }
            -802 => {
                let combos = send(ctx, self, inner, 0x0146, 0, 0);
                self.log.push(format!("parent CBEN_DELETEITEM from comboex: mask {mask:x} iItem {index} lParam {data}, the comboex's CB_GETCOUNT {count} the combo's {combos}"));
            }
            _ => {}
        }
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
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx;
        Some(match func {
            TOP_PROC => {
                match msg {
                    0x004E => self.notified(lparam),
                    // (The parent hears none of these of the control's.)
                    0x002B..=0x002D | 0x0132..=0x0138 => self.log.push(format!("parent message {msg:#x}")),
                    _ => {}
                }
                def_window_proc(ctx, self, hwnd, msg, wparam, lparam)
            }
            SUB_PROC => {
                self.heard(hwnd, msg, wparam, lparam);
                if hwnd == self.ex {
                    combo_ex_proc(ctx, self, hwnd, msg, wparam, lparam)
                } else {
                    combo_proc(ctx, self, hwnd, msg, wparam, lparam)
                }
            }
            other => panic!("a call to {other:#x}"),
        })
    }
}

/// A process with the controls' classes and the probe's window, a
/// Unicode one.
fn context(ptr: u32) -> ApiContext {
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
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "Probe".into(), style: WS_POPUP | 0x0200_0000, wndproc: TOP_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, wide_created: true, ..Default::default() });
        shared.gui.active_hwnd = TOP;
        shared.gui.focus_hwnd = TOP;
        shared.gui.unicode_procs.insert(TOP_PROC);
    }
    ctx
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap_or_else(|| panic!("no {label:?} in {line:?}")) + label.len()..].split([' ', ',', ';']).next().unwrap()
}

/// The kept line that begins (after its indent) with `start`: the 32-bit
/// build's where it differs.
fn line(ptr: u32, start: &str) -> &'static str {
    let (x64, x86) = KEPT.split_once("\nx86:\n").unwrap();
    let find = |lines: &'static str| lines.lines().find(|l| l.trim_start().starts_with(start));
    Some(x86).filter(|_| ptr == 4).and_then(find).or_else(|| find(x64)).unwrap_or_else(|| panic!("no kept line {start:?}"))
}

impl<'a> Program<'a> {
    /// The probe's control made (in the System font, no items).
    fn made(ctx: &'a ApiContext, ptr: u32) -> Self {
        let mut p = Program { ctx, memory: Sparse::new(ptr), log: Vec::new(), ex: 0, tokens: Vec::new(), keeps: false, cursor: 0 };
        let params = CreateParams { class: "ComboBoxEx32".into(), style: WS_CHILD | WS_VISIBLE | 0x3, x: 10, y: 10, width: 246, height: 200, parent: TOP, menu: 77, wide: true, ..Default::default() };
        p.ex = user::create_window(ctx, &mut p, params);
        assert_ne!(p.ex, 0);
        p
    }

    /// And with its font, its image list and its five items.
    fn filled(ctx: &'a ApiContext, ptr: u32) -> Self {
        let mut p = Self::made(ctx, ptr);
        let font = shell_dialog_font(ctx);
        p.send(p.ex, WM_SETFONT, font, 1);
        let ex = p.ex;
        items::keep_image_list(ctx, &mut p, ex, IMAGES, 16);
        for (index, (text, images, data)) in ITEMS.into_iter().enumerate() {
            assert_eq!(p.insert(-1, text, images, data), index as u32);
        }
        p.log.clear();
        p
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        send(self.ctx, self, hwnd, msg, wparam, lparam)
    }

    fn send_text(&mut self, hwnd: u32, msg: u32, wparam: u32, text: &str) -> u32 {
        self.memory.write_bytes(TEXT, &[text.as_bytes(), b"\0"].concat());
        let units: Vec<u16> = text.encode_utf16().collect();
        let ctx = self.ctx;
        crate::win32::unicode::with_text(ctx, text.as_bytes(), &units, || send(ctx, self, hwnd, msg, wparam, TEXT))
    }

    /// The text `msg` (CB_GETLBTEXT) puts in a buffer, and its answer.
    fn text(&mut self, hwnd: u32, msg: u32, wparam: u32) -> (i32, String) {
        self.memory.write_bytes(BUFFER, &[0; 128]);
        let answer = self.send(hwnd, msg, wparam, BUFFER);
        (answer as i32, String::from_utf8_lossy(&read_cstr(&mut self.memory, BUFFER)).into_owned())
    }

    fn inner(&self) -> u32 {
        super::super::combo_ex_inner::inner_of(self.ctx, self.ex)
    }

    /// CBEM_INSERTITEMW (CBEM_SETITEMW: `msg` 0x040C) of an item.
    fn item(&mut self, msg: u32, mask: u32, index: i32, text: Option<&str>, images: [i32; 3], data: u32) -> u32 {
        let units: Vec<u8> = text.unwrap_or("").encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        self.memory.write_bytes(WIDE, &units);
        self.memory.write_bytes(ITEM, &[0; 64]);
        let view = View::new(&self.memory, &COMBOBOXEXITEM, ITEM);
        for (field, value) in [(0, mask), (1, index as u32), (2, WIDE), (3, 40), (4, images[0] as u32), (5, images[1] as u32), (7, images[2] as u32), (8, data)] {
            view.set(&mut self.memory, field, value);
        }
        if index < 0 {
            view.set_wide(&mut self.memory, 1, u64::MAX);
        }
        if text.is_none() && mask & 0x1 != 0 && msg != 0x040D {
            view.set_wide(&mut self.memory, 2, u64::MAX);
        }
        self.send(self.ex, msg, 0, ITEM)
    }

    fn insert(&mut self, index: i32, text: Option<&str>, images: [i32; 3], data: u32) -> u32 {
        self.item(0x040B, 0x37, index, text, images, data)
    }

    /// CB_GETITEMDATA of `hwnd`'s item, whole.
    fn data(&mut self, hwnd: u32, index: u32) -> u64 {
        let low = self.send(hwnd, 0x0150, index, 0);
        if self.memory.ptr_size() == 8 {
            crate::win32::x64::result_whole(self.ctx, low)
        } else {
            u64::from(low)
        }
    }

    /// The ComboBox's items' data noted, and the control and its ComboBox
    /// subclassed from here on.
    fn watched(&mut self) {
        let inner = self.inner();
        let count = self.send(inner, 0x0146, 0, 0);
        self.tokens = (0..count).map(|index| self.data(inner, index)).collect();
        for hwnd in [self.ex, inner] {
            self.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().wndproc = SUB_PROC;
        }
        self.log.clear();
    }

    /// The kept lines under the next step that begins with `heading`,
    /// without what the subclasses answered.
    fn kept(&mut self, heading: &str) -> Vec<String> {
        let lines: Vec<&str> = KEPT.lines().collect();
        let start = (self.cursor..lines.len()).find(|&at| lines[at].trim_start().starts_with(heading)).unwrap_or_else(|| panic!("no kept step {heading:?}"));
        self.cursor = start + 1;
        lines[start + 1..].iter().take_while(|l| indent(l) > indent(lines[start])).map(|l| l.trim_start().to_string()).filter(|l| !l.contains(" answered ")).collect()
    }

    /// What was heard since the last step against the kept lines of
    /// `heading`'s, `answer` its "its answer:" line (None: it has none).
    fn check(&mut self, heading: &str, answer: Option<String>, what: &str) {
        let kept = self.kept(heading);
        let mut heard: Vec<String> = core::mem::take(&mut self.log);
        heard.extend(answer.map(|answer| format!("its answer: {answer}")));
        assert_eq!(heard, kept, "{what}: {heading}");
    }

    /// WM_MEASUREITEM of `item` to the control, itemWidth 55 and
    /// itemHeight 99: its answer and what the two are after it.
    fn measured(&mut self, item: i32) -> (u32, u32, u32) {
        self.memory.write_bytes(BUFFER, &[0; 64]);
        let view = View::new(&self.memory, &crate::win32::x64::MEASUREITEMSTRUCT, BUFFER);
        for (field, value) in [3, 77, item as u32, 55, 99].into_iter().enumerate() {
            view.set(&mut self.memory, field, value);
        }
        let answer = self.send(self.ex, 0x002C, 77, BUFFER);
        (answer, view.get32(&mut self.memory, 3), view.get32(&mut self.memory, 4))
    }

    /// The kept WM_MEASUREITEM lines of `step` against the control's.
    fn check_measured(&mut self, step: &str, what: &str) {
        for item in [-1, 0] {
            let kept = line(self.memory.ptr_size(), &format!("{step}: WM_MEASUREITEM itemID {item},"));
            let (_, after) = kept.split_once("answers ").unwrap();
            let want: Vec<u32> = [("", ":"), ("itemWidth ", " "), ("itemHeight ", ";"), ("is ", "\n")].iter().map(|(label, _)| word(after, label).trim_end_matches(':').parse().unwrap()).collect();
            let (answer, width, height) = self.measured(item);
            let rows = self.send(self.ex, 0x0154, item as u32, 0);
            assert_eq!(vec![answer, width, height, rows], want, "{what}: {kept}");
        }
    }
}

#[test]
fn the_control_measures_its_field_and_rows_by_its_font() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::made(&ctx, ptr);
        let what = format!("{ptr}");
        p.check_measured("made", &what);
        let font = shell_dialog_font(&ctx);
        p.send(p.ex, WM_SETFONT, font, 1);
        p.check_measured("with the font", &what);
        let ex = p.ex;
        items::keep_image_list(&ctx, &mut p, ex, IMAGES, 16);
        p.check_measured("with the images", &what);
        let large = super::super::tests::font_handle(&ctx, "MS Shell Dlg", -27);
        p.send(p.ex, WM_SETFONT, large, 1);
        p.check_measured("with a font of 27 pixels", &what);
        assert_eq!(p.log, Vec::<String>::new(), "{what}: the parent hears nothing");
    }
}

#[test]
fn its_combo_box_keeps_a_record_for_each_item_and_answers_with_the_controls_texts() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::filled(&ctx, ptr);
        let (ex, inner) = (p.ex, p.inner());
        let counts = line(ptr, "with five items:");
        assert_eq!((p.send(inner, 0x0146, 0, 0), p.send(ex, 0x0146, 0, 0)), (word(counts, "CB_GETCOUNT ").parse().unwrap(), word(counts, "the comboex's ").parse().unwrap()), "{ptr}");
        let mut tokens = Vec::new();
        for index in 0..5u32 {
            // "a pointer to private memory it can read, like 0 of the
            // items before it; the comboex's 1111".
            let kept = line(ptr, &format!("item {index}: the combo's CB_GETITEMDATA"));
            let token = p.data(inner, index);
            assert!(token != 0 && p.memory.read_bytes(token as u32, 1).is_some() && !tokens.contains(&token), "{ptr}: item {index}'s data {token:#x} of {tokens:x?}");
            tokens.push(token);
            assert_eq!(p.data(ex, index), word(kept, "the comboex's ").parse::<u64>().unwrap(), "{ptr}: {kept}");
            // "CB_GETLBTEXTLEN (W) 3, CB_GETLBTEXT (W) 3, 8 bytes: 62 00 ..."
            let kept = line(ptr, &format!("item {index}: the combo's CB_GETLBTEXTLEN (W)"));
            let bytes: Vec<u8> = kept.rsplit_once(": ").unwrap().1.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
            let text = String::from_utf16_lossy(&bytes.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|&u| u != 0).collect::<Vec<u16>>());
            let length: i32 = word(kept, "CB_GETLBTEXTLEN (W) ").parse().unwrap();
            p.log.clear();
            assert_eq!((p.send(inner, 0x0149, index, 0) as i32, p.text(inner, 0x0148, index)), (length, (length, text)), "{ptr}: {kept}");
            // (A callback's text: the parent is asked each time.)
            let asked = if index == 4 { vec![line(ptr, "parent CBEN_GETDISPINFOW from comboex: mask 1 iItem 4 pszText a buffer cchTextMax 260").trim_start().to_string(); 2] } else { Vec::new() };
            assert_eq!(core::mem::take(&mut p.log), asked, "{ptr}: item {index}");
            let kept = line(ptr, &format!("item {index}: the comboex's CB_GETLBTEXTLEN"));
            assert_eq!(p.send(ex, 0x0149, index, 0) as i32, word(kept, "CB_GETLBTEXTLEN ").parse::<i32>().unwrap(), "{ptr}: {kept}");
        }
        // No such item: CB_ERR, of both.
        assert_eq!((p.send(inner, 0x0149, 5, 0), p.send(ex, 0x0149, 5, 0), p.send(inner, 0x0150, 5, 0)), (u32::MAX, u32::MAX, u32::MAX), "{ptr}");
        // "an item inserted at 0: item 1's CB_GETITEMDATA of the combo is
        // what item 0's was, the last one's what item 4's was".
        line(ptr, "an item inserted at 0: item 1's CB_GETITEMDATA of the combo is what item 0's was, the last one's what item 4's was");
        assert_eq!(p.insert(0, Some("new"), [0, 0, 0], 7777), 0);
        assert_eq!((p.data(inner, 1), p.data(inner, 5)), (tokens[0], tokens[4]), "{ptr}");
        // "CBEM_SETITEMW of item 1's text and lParam: its CB_GETITEMDATA
        // of the combo is what it was, its CB_GETLBTEXTLEN of the combo 30".
        let kept = line(ptr, "CBEM_SETITEMW of item 1's text and lParam:");
        assert!(kept.contains("is what it was"));
        let long = "x".repeat(word(kept, "CB_GETLBTEXTLEN of the combo ").parse().unwrap());
        assert_eq!(p.item(0x040C, 0x21, 1, Some(&long), [0, 0, 0], 4444), 1);
        assert_eq!((p.data(inner, 1), p.send(inner, 0x0149, 1, 0), p.data(ex, 1)), (tokens[0], long.len() as u32, 4444), "{ptr}");
    }
}

#[test]
fn its_combo_boxs_text_is_its_selected_items_data() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::filled(&ctx, ptr);
        let (ex, inner) = (p.ex, p.inner());
        // "selected -1: the combo's WM_GETTEXTLENGTH (W) 0, WM_GETTEXT (W)
        // 30 answers 0, 2 bytes: 00 00".
        let kept = line(ptr, "selected -1: the combo's WM_GETTEXTLENGTH (W)");
        p.memory.write_bytes(BUFFER, &[0x55; 16]);
        let got = (p.send(inner, WM_GETTEXTLENGTH, 0, 0), p.send(inner, WM_GETTEXT, 30, BUFFER), p.memory.read_bytes(BUFFER, 1));
        assert_eq!(got, (word(kept, "WM_GETTEXTLENGTH (W) ").parse().unwrap(), word(kept, "answers ").parse().unwrap(), Some(vec![0])), "{ptr}: {kept}");
        // Item 2 selected, and the ComboBox painted: the control draws
        // the field.
        p.watched();
        p.send(ex, 0x014E, 2, 0);
        user::invalidate(&mut ctx.shared.borrow_mut().gui, inner, None, true, false);
        p.send(inner, 0x000F, 0, 0);
        let drawn: Vec<String> = core::mem::take(&mut p.log).into_iter().filter(|l| l.contains("WM_DRAWITEM")).collect();
        assert_eq!(drawn, vec![line(ptr, "comboex WM_DRAWITEM wParam 77: CtlType 3 CtlID 77 itemID 2 ").trim_start().to_string()], "{ptr}");
        // "selected 2: the combo's WM_GETTEXTLENGTH (W) 8, WM_GETTEXT (W)
        // 30 answers 8, the item's data, pointer-sized" (4 in x86).
        let kept = line(ptr, "selected 2: the combo's WM_GETTEXTLENGTH (W)");
        let size: u32 = word(kept, "WM_GETTEXTLENGTH (W) ").parse().unwrap();
        assert_eq!((size, word(kept, "answers ")), (ptr, size.to_string().as_str()), "{ptr}: {kept}");
        p.memory.write_bytes(BUFFER, &[0x55; 16]);
        let got = (p.send(inner, WM_GETTEXTLENGTH, 0, 0), p.send(inner, WM_GETTEXT, 30, BUFFER), p.memory.read_bytes(BUFFER, size as usize + 1));
        let token = p.tokens[2];
        assert_eq!(got, (size, size, Some([&token.to_le_bytes()[..size as usize], &[0x55]].concat())), "{ptr}: {kept}");
        // "selected 2: the combo's WM_GETTEXT (W) 2 answers 2".
        let kept = line(ptr, "selected 2: the combo's WM_GETTEXT (W) 2 answers");
        p.memory.write_bytes(BUFFER, &[0x55; 16]);
        let got = (p.send(inner, WM_GETTEXT, 2, BUFFER), p.memory.read_bytes(BUFFER, 3));
        assert_eq!(got, (word(kept, "answers ").parse().unwrap(), Some([&token.to_le_bytes()[..2], &[0x55]].concat())), "{ptr}: {kept}");
        // WM_SETTEXT: CB_ERR (cbex2362.c).
        assert_eq!(p.send_text(inner, WM_SETTEXT, 0, "no"), u32::MAX, "{ptr}");
    }
}

#[test]
fn what_its_combo_box_asks_for_colours_the_control_answers_as_defwindowproc_and_the_parent_hears_none() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::filled(&ctx, ptr);
        let (ex, inner) = (p.ex, p.inner());
        p.watched();
        for (to, name, messages) in [(ex, "comboex", vec![0x0132, 0x0133, 0x0134, 0x0135, 0x0136, 0x0137, 0x0138]), (inner, "combo", vec![0x0133, 0x0135, 0x0137])] {
            for msg in messages {
                let own = def_window_proc(&ctx, &mut p, TOP, msg, 0, inner);
                p.log.clear();
                let answer = p.send(to, msg, 0, inner);
                assert_eq!(answer, own, "{ptr}: {} to the {name}", colour_name(msg));
                p.check(&format!("{} to the {name} for the combo:", colour_name(msg)), None, &format!("{ptr}"));
            }
        }
    }
}

#[test]
fn a_callback_items_text_and_images_are_the_parents_until_it_says_to_keep_them() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::filled(&ctx, ptr);
        let (ex, inner) = (p.ex, p.inner());
        let token = p.data(inner, 4);
        for (pass, keeps) in [("the parent's answers not kept:", false), ("the parent's answers with CBEIF_DI_SETITEM:", true), ("after that:", false)] {
            let what = format!("{ptr}: {pass}");
            p.kept(pass);
            p.keeps = keeps;
            let length = p.send(ex, 0x0149, 4, 0);
            p.check("CB_GETLBTEXTLEN 4 to the comboex:", Some(length.to_string()), &what);
            let (length, text) = p.text(ex, 0x0148, 4);
            p.check("CB_GETLBTEXT 4 to the comboex:", Some(format!("{length} \"{text}\"")), &what);
            // CBEM_GETITEMW, CBEIF_TEXT, a buffer of 40 characters.
            let answer = p.item(0x040D, 0x1, 4, None, [0, 0, 0], 0);
            let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut p.memory, u64::from(WIDE)));
            p.check("CBEM_GETITEMW 4, CBEIF_TEXT:", Some(format!("{answer} \"{text}\"")), &what);
            let found = p.send_text(ex, 0x0158, u32::MAX, "called");
            p.check("CB_FINDSTRINGEXACT called to the comboex:", Some(found.to_string()), &what);
            // WM_DRAWITEM of the row, as its ComboBox sends it.
            p.memory.write_bytes(BUFFER, &[0; 64]);
            let view = View::new(&p.memory, &crate::win32::x64::DRAWITEMSTRUCT, BUFFER);
            for (field, value) in [3, 77, 4, 1, 0, inner, 0].into_iter().enumerate() {
                view.set(&mut p.memory, field, value);
            }
            let rect: Vec<u8> = [0i32, 16, 244, 32].iter().flat_map(|v| v.to_le_bytes()).collect();
            p.memory.write_bytes(view.at(7), &rect);
            view.set_wide(&mut p.memory, 8, token);
            assert_eq!(p.send(ex, WM_DRAWITEM, 77, BUFFER), 0, "{what}");
            p.check("WM_DRAWITEM itemID 4 itemAction 1 itemState 0 rcItem 0,16 244x16, the selection -1:", None, &what);
        }
    }
}

#[test]
fn an_item_going_is_told_to_the_combo_box_the_control_and_the_parent_while_it_still_counts() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::filled(&ctx, ptr);
        let (ex, inner) = (p.ex, p.inner());
        let what = format!("{ptr}");
        p.watched();
        let answer = p.send(ex, 0x0144, 1, 0);
        p.check("CBEM_DELETEITEM 1:", Some(answer.to_string()), &what);
        let after = line(ptr, "after it: the combo's CB_GETCOUNT");
        assert_eq!((p.send(inner, 0x0146, 0, 0), p.send(ex, 0x0146, 0, 0)), (word(after, "CB_GETCOUNT ").parse().unwrap(), word(after, "the comboex's ").parse().unwrap()), "{what}");
        p.watched();
        let answer = p.send(inner, 0x0144, 0, 0);
        p.check("CB_DELETESTRING 0 to the combo:", Some(answer.to_string()), &what);
        let after = line(ptr, "after it: the comboex's CB_GETCOUNT");
        assert_eq!((p.send(ex, 0x0146, 0, 0), p.data(ex, 0)), (word(after, "CB_GETCOUNT ").parse().unwrap(), word(after, "lParam ").parse().unwrap()), "{what}");
        p.watched();
        let answer = p.send(ex, 0x0144, 9, 0) as i32;
        p.check("CB_DELETESTRING 9 to the comboex:", Some(answer.to_string()), &what);
        let answer = p.send(ex, 0x014B, 0, 0);
        p.check("CB_RESETCONTENT to the comboex:", Some(answer.to_string()), &what);
        assert_eq!((p.send(inner, 0x0146, 0, 0), p.send(ex, 0x0146, 0, 0)), (0, 0), "{what}");
        // The control destroyed: its ComboBox's items go, the last first.
        let mut p = Program::filled(&ctx, ptr);
        let ex = p.ex;
        p.send(ex, 0x014E, 1, 0);
        p.watched();
        assert!(user::destroy_window(&ctx, &mut p, ex), "{what}");
        p.log.retain(|l| l.contains("DELETEITEM"));
        p.check("DestroyWindow(comboex), five items, item 1 selected:", None, &what);
        assert!(ctx.shared.borrow().gui.window(ex).is_none(), "{what}");
    }
}

#[test]
fn where_an_items_image_and_text_go() {
    // 5.82: the middle of rcItem rounded down; version 6: half the room
    // left, the image's rounded down, the text's up (cbex2423.c's rows 16
    // and 21 high with images 16 and a cell of 13).
    let row = |top: i32, height: i32| Rect::new(0, top, 244, top + height);
    assert_eq!(places(row(16, 16), false, 2, 20, (16, 16), 13, false), ((23, 16), (43, 18)));
    assert_eq!(places(row(0, 21), false, 0, 20, (16, 16), 13, false), ((3, 3), (23, 5)));
    assert_eq!(places(row(0, 21), false, 1, 20, (16, 16), 13, true), ((13, 2), (33, 4)));
    assert_eq!(places(row(16, 16), false, 0, 0, (0, 0), 13, true), ((3, 24), (3, 18)));
    // The field: at rcItem's left, whatever the indent.
    assert_eq!(places(Rect::new(3, 3, 226, 19), true, 2, 20, (16, 16), 13, false), ((3, 3), (23, 5)));
}
