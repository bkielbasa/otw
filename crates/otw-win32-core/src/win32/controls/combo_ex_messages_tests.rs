//! A ComboBoxEx32, its ComboBox and its Edit against Windows' answers to
//! `scripts/windows-oracle/cbex2362.c` (#2362, run 51935443477, Server
//! 2025: testdata/cbex2362-windows.txt, comctl32 5.82, and
//! testdata/cbex2362v6-windows.txt, version 6). Each test does here what
//! the probe did there (a ComboBoxEx32 246 x 241 at 10,10 of the probe's
//! window, id 77, in MS Shell Dlg, a 16 x 16 image list, four items) step
//! by step, for a 32- and a 64-bit program, and compares the windows, the
//! answers, what the parent was told in each step (the kept "parent ..."
//! lines) and the state after it (the kept "after it" lines).
//!
//! Not compared here: the ComboBox's own WM_GETTEXT ("combo other": it
//! has no strings and answers its item's data, `combo_ex_owner_tests.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const V5: &str = include_str!("../testdata/cbex2362-windows.txt");
const V6: &str = include_str!("../testdata/cbex2362v6-windows.txt");

const PROCS: [(u32, &str); 5] =
    [(0x7F00_0100, "OTW_ComboBoxProc"), (0x7F00_0200, "OTW_ListBoxProc"), (0x7F00_0300, "OTW_EditProc"), (0x7F00_0400, "DefWindowProcA"), (0x7F00_0500, "OTW_ComboBoxExProc")];
/// The program's procedures: its window's, and the one it subclasses a
/// window with to swallow a message.
const TOP_PROC: u32 = 0x40_9000;
const SUB_PROC: u32 = 0x40_9100;
const TOP: u32 = 0x110;
const TEXT: u32 = 0x2_0000;
const BUFFER: u32 = 0x2_1000;
const ITEM: u32 = 0x2_2000;
const WIDE: u32 = 0x2_3000;
/// The image list's handle (its images 16 wide: `keep_image_list`).
const IMAGES: u32 = 0x5151;

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    /// What the parent was told, as the probe prints it.
    log: Vec<String>,
    /// The window whose subclass swallows a message, and the message.
    eats: Option<(u32, u32)>,
    ex: u32,
    /// The kept lines replayed.
    data: &'static str,
    round: &'static str,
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
                let from = |hwnd: u32, ex: u32| if hwnd == ex { "comboex" } else { "another" };
                if msg == WM_COMMAND {
                    self.log.push(format!("parent WM_COMMAND code {} id {} from {}: 0", wparam >> 16, wparam & 0xFFFF, from(lparam, self.ex)));
                }
                if msg == 0x004E {
                    let ptr = self.memory.ptr_size();
                    let header = 3 * ptr;
                    let mut at = |offset: u32| self.memory.read_u32(lparam + offset).unwrap_or(0) as i32;
                    let (sender, id, code) = (at(0) as u32, at(ptr), at(2 * ptr));
                    let what = match code {
                        -801 => {
                            // NMCOMBOBOXEX's COMBOBOXEXITEM: mask, iItem,
                            // pszText, cchTextMax, iImage, iSelectedImage,
                            // iOverlay, iIndent, lParam.
                            let images = header + 3 * ptr + 4;
                            format!(
                                "CBEN_INSERTITEM id {id} from {}: mask {:x} iItem {} iImage {} iSelectedImage {} iOverlay {} iIndent {} lParam {:x}",
                                from(sender, self.ex),
                                at(header),
                                at(header + ptr),
                                at(images),
                                at(images + 4),
                                at(images + 8),
                                at(images + 12),
                                at(if ptr == 8 { header + 48 } else { header + 32 })
                            )
                        }
                        -804 => format!("CBEN_BEGINEDIT id {id} from {}", from(sender, self.ex)),
                        -806 => {
                            let (changed, selection, why) = (at(header), at(header + 4), at(header + 8 + 520));
                            let text = crate::win32::unicode::read_wstr_at(&mut self.memory, u64::from(lparam + header + 8));
                            format!("CBEN_ENDEDITW id {id} from {}: fChanged {changed} iNewSelection {selection} text \"{}\" iWhy {why}", from(sender, self.ex), String::from_utf16_lossy(&text))
                        }
                        other => format!("code {other} id {id} from {}", from(sender, self.ex)),
                    };
                    self.log.push(format!("parent WM_NOTIFY {what}: 0"));
                }
                def_window_proc(ctx, self, hwnd, msg, wparam, lparam)
            }
            SUB_PROC => {
                if self.eats == Some((hwnd, msg)) {
                    return Some(0);
                }
                let class = ctx.shared.borrow().gui.window(hwnd).map(|w| w.class.to_ascii_lowercase()).unwrap_or_default();
                match class.as_str() {
                    "comboboxex32" => combo_ex_proc(ctx, self, hwnd, msg, wparam, lparam),
                    "combobox" => combo_proc(ctx, self, hwnd, msg, wparam, lparam),
                    "edit" => edit_proc(ctx, self, hwnd, msg, wparam, lparam),
                    other => panic!("a subclass of a {other}"),
                }
            }
            other => panic!("a call to {other:#x}"),
        })
    }
}

/// A process with the controls' classes and the probe's window, which is
/// a Unicode one (its notifications the W kind); `v6`: with comctl32
/// version 6 (a manifest).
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
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "Probe".into(), style: WS_POPUP | 0x0200_0000, wndproc: TOP_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, wide_created: true, ..Default::default() });
        shared.gui.active_hwnd = TOP;
        shared.gui.focus_hwnd = TOP;
        shared.gui.unicode_procs.insert(TOP_PROC);
    }
    ctx
}

/// The lines of `data`'s round `round`.
fn round_lines(data: &'static str, round: &str) -> Vec<&'static str> {
    let heading = format!("round {round} ");
    data.lines().skip_while(|l| !l.starts_with(&heading)).skip(1).take_while(|l| !l.starts_with("round ")).collect()
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap_or_else(|| panic!("no {label:?} in {line:?}")) + label.len()..].split([' ', ',']).next().unwrap()
}

/// `x,y WxH` after `label` in `line`.
fn rect_after(line: &str, label: &str) -> (i32, i32, i32, i32) {
    let mut parts = line[line.find(label).unwrap() + label.len()..].split_whitespace();
    let (x, y) = parts.next().unwrap().split_once(',').unwrap();
    let (w, h) = parts.next().unwrap().split_once('x').unwrap();
    (x.parse().unwrap(), y.parse().unwrap(), w.parse().unwrap(), h.parse().unwrap())
}

impl Program<'_> {
    fn lines(&self) -> Vec<&'static str> {
        round_lines(self.data, self.round)
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        send(self.ctx, self, hwnd, msg, wparam, lparam)
    }

    /// A message with `text` as its lParam, as SendMessageW sends it.
    fn send_text(&mut self, hwnd: u32, msg: u32, wparam: u32, text: &str) -> u32 {
        self.memory.write_bytes(TEXT, &[text.as_bytes(), b"\0"].concat());
        let units: Vec<u16> = text.encode_utf16().collect();
        let ctx = self.ctx;
        crate::win32::unicode::with_text(ctx, text.as_bytes(), &units, || send(ctx, self, hwnd, msg, wparam, TEXT))
    }

    /// The text `msg` (WM_GETTEXT, CB_GETLBTEXT) puts in a buffer, and
    /// its answer.
    fn text(&mut self, hwnd: u32, msg: u32, wparam: u32) -> (u32, String) {
        self.memory.write_bytes(BUFFER, &[0; 128]);
        let answer = self.send(hwnd, msg, wparam, BUFFER);
        (answer, String::from_utf8_lossy(&read_cstr(&mut self.memory, BUFFER)).into_owned())
    }

    fn inner(&self) -> u32 {
        super::super::combo_ex_inner::inner_of(self.ctx, self.ex)
    }

    fn edit(&self) -> u32 {
        edit_of(self.ctx, self.ex)
    }

    fn focus(&self) -> u32 {
        self.ctx.shared.borrow().gui.focus_hwnd
    }

    fn set_focus(&mut self, hwnd: u32) {
        user::set_focus(self.ctx, self, hwnd);
    }

    /// The probe's `insert`: CBEM_INSERTITEMW of `text` at `index` with
    /// its images, indent and lParam.
    fn insert(&mut self, index: i32, text: &str, images: [u32; 4], data: u32) -> u32 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        self.memory.write_bytes(WIDE, &units);
        self.memory.write_bytes(ITEM, &[0; 64]);
        let view = crate::win32::x64::View::new(&self.memory, &COMBOBOXEXITEM, ITEM);
        let mask = 0x1 | 0x2 | 0x4 | 0x10 | 0x20 | if images[2] != 0 { 0x8 } else { 0 };
        for (field, value) in [(0, mask), (1, index as u32), (2, WIDE), (4, images[0]), (5, images[1]), (6, images[2]), (7, images[3]), (8, data)] {
            view.set(&mut self.memory, field, value);
        }
        if index < 0 {
            view.set_wide(&mut self.memory, 1, u64::MAX);
        }
        self.send(self.ex, 0x040B, 0, ITEM)
    }

    /// The window a kept window line is about, and whether its place is
    /// compared (the dropped list's, a window of the desktop, is not).
    fn window_of(&self, line: &str) -> (u32, &'static str, bool) {
        let inner = self.inner();
        let child = |class: &str| self.ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == inner && w.class.eq_ignore_ascii_case(class)).map_or(0, |w| w.hwnd);
        if line.contains(": ComboBoxEx32 id") {
            (self.ex, "ComboBoxEx32", true)
        } else if line.contains("child depth 1 ComboBox id") {
            (inner, "ComboBox", true)
        } else if line.contains("child depth 2 Edit id") {
            (child("Edit"), "Edit", true)
        } else if line.contains("child depth 2 ComboLBox id") {
            (child("ComboLBox"), "ComboLBox", true)
        } else if line.contains("the list ComboLBox id") {
            (list_of(self.ctx, inner), "ComboLBox", false)
        } else {
            panic!("a window line of no window known: {line}")
        }
    }

    /// OTW's windows against the kept window lines of `step`: each one's
    /// class, id, place in the control, size and styles, and that the
    /// control has as many child windows as Windows'.
    fn windows(&mut self, step: &str, what: &str) {
        let prefix = format!("  {step}: ");
        let kept: Vec<&str> = self.lines().into_iter().filter(|l| l.starts_with(&prefix) && l.contains(" id ") && l.contains(" at ")).collect();
        assert!(!kept.is_empty(), "{what}: no kept window lines of {step:?}");
        for line in &kept {
            let (hwnd, class, placed) = self.window_of(line);
            let shared = self.ctx.shared.borrow();
            let window = shared.gui.window(hwnd).unwrap_or_else(|| panic!("{what}: OTW has no window for {line:?}"));
            assert!(window.class.eq_ignore_ascii_case(class), "{what}: {line:?} is a {}", window.class);
            // (In the control: a child of the ComboBox, which is at 0,0.
            // Where the hidden list of a drop-down is on the screen is
            // not compared: its size, id and styles are.)
            let kept = rect_after(line, " at ");
            let place = if placed { (window.x, window.y) } else { (kept.0, kept.1) };
            assert_eq!((window.id, (place.0, place.1, window.width, window.height)), (word(line, " id ").parse().unwrap(), kept), "{what}: {line:?}");
            // (The dropped list is a popup here that says WS_CHILD, as
            // `combo_tests` has it.)
            let style = user::full_style(window);
            let style = if placed { style } else { style & !WS_POPUP | WS_CHILD };
            assert_eq!(format!("{style:08x} {:08x}", window.ex_style), format!("{} {}", word(line, " style "), word(line, " exstyle ")), "{what}: the styles of {line:?}");
        }
        let children = kept.iter().filter(|l| l.contains("child depth")).count();
        let (ex, inner) = (self.ex, self.inner());
        let ours = self.ctx.shared.borrow().gui.windows.iter().filter(|w| (w.parent == ex || w.parent == inner) && w.style & WS_CHILD != 0).count();
        assert_eq!(ours, children, "{what}: the control's child windows");
        if let Some(line) = self.lines().into_iter().find(|l| l.starts_with(&prefix) && l.contains("CB_GETITEMHEIGHT -1 comboex")) {
            let heights = [(ex, u32::MAX), (inner, u32::MAX), (ex, 0), (inner, 0)].map(|(hwnd, which)| self.send(hwnd, 0x0154, which, 0));
            assert_eq!(format!("CB_GETITEMHEIGHT -1 comboex {} combo {}, 0 comboex {} combo {}", heights[0], heights[1], heights[2], heights[3]), line[prefix.len()..], "{what}");
        }
    }

    /// GetComboBoxInfo of `hwnd` as the probe prints it.
    fn info(&mut self, hwnd: u32) -> String {
        let ptr = self.memory.ptr_size();
        let (info, size) = (BUFFER + 0x400, if ptr == 8 { 64 } else { 52 });
        self.memory.write_bytes(info, &[0; 64]);
        self.memory.write_u32(info, size);
        let name = crate::kernel::pe::ImportName::ByName("GetComboBoxInfo".into());
        let ctx = self.ctx;
        let ok = crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &name, &[hwnd, info], 0).map_or(0, |o| o.value);
        if ok == 0 {
            return "fails, error 0".into();
        }
        let mut at = |offset: u32| self.memory.read_u32(info + offset).unwrap_or(0);
        let mut rect = |offset: u32| {
            let r = [0, 4, 8, 12].map(|o| at(offset + o) as i32);
            format!("{},{} {}x{}", r[0], r[1], r[2] - r[0], r[3] - r[1])
        };
        let (item, button) = (rect(4), rect(20));
        let handles = if ptr == 8 { [40, 48, 56] } else { [40, 44, 48] }.map(|o| self.memory.read_u32(info + o).unwrap_or(0));
        let state = self.memory.read_u32(info + 36).unwrap_or(0);
        let (inner, list) = (self.inner(), list_of(self.ctx, self.inner()));
        let role = |hwnd: u32| {
            if hwnd == 0 {
                "none"
            } else if hwnd == inner {
                "combo"
            } else if hwnd == list {
                "list"
            } else if self.ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.class.eq_ignore_ascii_case("Edit")) {
                "edit"
            } else {
                "another"
            }
        };
        format!("item {item} button {button} stateButton {state:x} hwndCombo {} hwndItem {} hwndList {}", role(handles[0]), role(handles[1]), role(handles[2]))
    }

    /// The kept GetComboBoxInfo lines of `step` against OTW's.
    fn infos(&mut self, step: &str, what: &str) {
        let (ex, inner, edit) = (self.ex, self.inner(), self.edit());
        for (label, hwnd) in [("GetComboBoxInfo of the comboex: ", ex), ("GetComboBoxInfo of the combo: ", inner), ("GetComboBoxInfo of the edit: ", edit)] {
            let prefix = format!("  {step}: {label}");
            if let Some(line) = self.lines().into_iter().find(|l| l.starts_with(&prefix)) {
                assert_eq!(self.info(hwnd), line[prefix.len()..], "{what}: {label}");
            }
        }
    }

    /// The probe's `state` line, without the ComboBox's own text.
    fn state(&mut self) -> String {
        let (ex, inner, edit) = (self.ex, self.inner(), self.edit());
        let text = self.text(ex, WM_GETTEXT, 60).1;
        let edits = if edit == 0 {
            "none"
        } else {
            match self.text(edit, WM_GETTEXT, 60).1 {
                own if own.is_empty() => "empty",
                own if own == text => "the same",
                _ => "other",
            }
        };
        let focus = match self.focus() {
            TOP => "parent",
            0 => "none",
            hwnd if hwnd == ex => "comboex",
            hwnd if hwnd == inner => "combo",
            hwnd if hwnd == edit => "edit",
            _ => "another",
        };
        let pair = |p: &mut Self, msg: u32| format!("comboex {} combo {}", p.send(ex, msg, 0, 0) as i32, p.send(inner, msg, 0, 0) as i32);
        let (selected, count, dropped) = (pair(self, 0x0147), pair(self, 0x0146), pair(self, 0x0157));
        let changed = self.send(ex, 0x040A, 0, 0) as i32;
        format!("CB_GETCURSEL {selected}, CB_GETCOUNT {count}, text comboex \"{text}\" edit {edits}, dropped {dropped}, focus {focus}, CBEM_HASEDITCHANGED {changed}")
    }

    /// A kept state line without the ComboBox's own text.
    fn kept_state(line: &str) -> String {
        let line = &line[line.find("CB_GETCURSEL").unwrap()..];
        let (head, rest) = line.split_once("\" combo ").unwrap();
        format!("{head}\" {}", rest.split_once(' ').unwrap().1)
    }

    /// The step `name` done: the parent was told what Windows' was, in
    /// that order, and the state after it is Windows'.
    fn check(&mut self, name: &str, what: &str) {
        let lines = self.lines();
        let heading = format!("  {name}:");
        let start = lines.iter().position(|l| l.starts_with(&heading)).unwrap_or_else(|| panic!("no kept step {name:?}"));
        let mut told = Vec::new();
        let mut after = None;
        for line in &lines[start + 1..] {
            if line.starts_with("   ") {
                told.push(line.trim_start().to_string());
            } else if line.starts_with("  after it: CB_GETCURSEL") {
                after = Some(Self::kept_state(line));
                break;
            } else {
                break;
            }
        }
        assert_eq!(self.log, told, "{what}: what the parent was told in {name:?}");
        if let Some(after) = after {
            assert_eq!(self.state(), after, "{what}: after {name:?}");
        }
        self.log.clear();
    }

    /// The word after "comboex " of the `nth` kept line "  name: comboex".
    fn answer(&self, name: &str, nth: usize) -> &'static str {
        let prefix = format!("  {name}: comboex ");
        let line = self.lines().into_iter().filter(|l| l.starts_with(&prefix)).nth(nth).unwrap_or_else(|| panic!("no kept answer {name:?}"));
        word(line, ": comboex ")
    }

    /// The kept "its answer" lines' values, in their order.
    fn answers(&self) -> Vec<i32> {
        self.lines().into_iter().filter_map(|l| l.strip_prefix("  its answer: ")).map(|v| v.parse().unwrap()).collect()
    }

    /// The kept line "  name: edit at" against the Edit's place.
    fn edit_place(&mut self, name: &str, what: &str) {
        let prefix = format!("  {name}: edit at ");
        let line = self.lines().into_iter().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("no kept edit line {name:?}"));
        let edit = self.edit();
        let place = self.ctx.shared.borrow().gui.window(edit).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        assert_eq!(place, rect_after(line, " edit at "), "{what}: the Edit, {name}");
    }
}

/// The probe's round `round` begun: a ComboBoxEx32 of `style` and
/// `height` in its window, then WM_SETFONT of MS Shell Dlg.
fn begun<'a>(ctx: &'a ApiContext, ptr: u32, data: &'static str, round: &'static str) -> Program<'a> {
    let mut p = made(ctx, ptr, data, round);
    let font = shell_dialog_font(ctx);
    p.send(p.ex, WM_SETFONT, font, 1);
    p.log.clear();
    p
}

/// The round's control as it is made: no font yet.
fn made<'a>(ctx: &'a ApiContext, ptr: u32, data: &'static str, round: &'static str) -> Program<'a> {
    let mut p = Program { ctx, memory: Sparse::new(ptr), log: Vec::new(), eats: None, ex: 0, data, round };
    let heading = data.lines().find(|l| l.starts_with(&format!("round {round} "))).unwrap();
    let (style, height) = (u32::from_str_radix(word(heading, ": style "), 16).unwrap(), word(heading, " height ").parse().unwrap());
    let params = CreateParams { class: "ComboBoxEx32".into(), style: style & !WS_VISIBLE | WS_VISIBLE, x: 10, y: 10, width: 246, height, parent: TOP, menu: 77, wide: true, ..Default::default() };
    p.ex = user::create_window(ctx, &mut p, params);
    assert_ne!(p.ex, 0);
    p
}

/// The image list set, and the probe's four items inserted (in the
/// order its compiler made the calls: alpha, then delta at 0, gamma and
/// beta at the end): delta, alpha, gamma, beta.
fn filled(p: &mut Program<'_>, what: &str) {
    let (ctx, ex) = (p.ctx, p.ex);
    super::super::combo_ex_images::keep_image_list(ctx, p, ex, IMAGES, 16);
    p.log.clear();
    assert_eq!(p.insert(-1, "alpha", [0, 1, 0, 0], 0), 0);
    if p.round == "d" && p.data == V5 {
        p.check("CBEM_INSERTITEMW alpha, image 0, selected image 1", what);
    }
    let rest = [p.insert(0, "delta", [0, 0, 0, 0], 0x55), p.insert(-1, "gamma", [2, 2, 1, 2], 0x1234), p.insert(-1, "beta", [1, 1, 0, 1], 0)];
    assert_eq!(rest, [0, 2, 3], "{what}: where the items went");
    p.log.clear();
}

/// The windows of the three kinds of control, in version 5.82 and in
/// version 6, as made, with the font and with the image list (a
/// CBS_SIMPLE one's heights among them, #2422): the ComboBoxEx32,
/// the ComboBox in it, the Edit in that (a CBS_SIMPLE one's ComboBox has
/// its own Edit and list), and what GetComboBoxInfo says of each.
#[test]
fn the_windows_of_a_comboex_are_windows_ones() {
    for (data, v6) in [(V5, false), (V6, true)] {
        for round in ["d", "l", "s"] {
            for ptr in [4, 8] {
                let what = format!("round {round}, ptr {ptr}, v6 {v6}");
                let ctx = context(ptr, v6);
                // (As it is made, with no font yet: #2422.)
                let mut p = made(&ctx, ptr, data, round);
                p.windows("made", &what);
                let font = shell_dialog_font(&ctx);
                p.send(p.ex, WM_SETFONT, font, 1);
                p.windows("with the font", &what);
                p.infos("with the font", &what);
                if round != "s" {
                    filled(&mut p, &what);
                    p.windows("with the images", &what);
                }
            }
        }
    }
}

/// The messages of a combo box sent to the control: which it answers
/// from its items, which are its ComboBox's or its Edit's, and which it
/// leaves (CB_FINDSTRING: 0).
#[test]
fn the_comboex_answers_the_combo_boxs_messages_as_windows_does() {
    for ptr in [4, 8] {
        let what = format!("ptr {ptr}");
        let ctx = context(ptr, false);
        let mut p = begun(&ctx, ptr, V5, "d");
        filled(&mut p, &what);
        let (ex, edit) = (p.ex, p.edit());
        assert_eq!(p.state(), Program::kept_state(p.lines().into_iter().find(|l| l.starts_with("  with four items: ")).unwrap()), "{what}: with four items");
        assert_eq!((p.send(ex, 0x0149, 2, 0) as i32).to_string(), p.answer("CB_GETLBTEXTLEN 2", 0), "{what}");
        let (length, text) = p.text(ex, 0x0148, 2);
        assert_eq!(format!("  CB_GETLBTEXT 2: comboex {length} \"{text}\", combo 4 other"), p.lines().into_iter().find(|l| l.starts_with("  CB_GETLBTEXT 2: ")).unwrap(), "{what}");
        assert_eq!((p.send(ex, 0x0150, 1, 0) as i32).to_string(), p.answer("CB_GETITEMDATA 1", 0), "{what}");
        assert_eq!((p.send_text(ex, 0x0158, u32::MAX, "BETA") as i32).to_string(), p.answer("CB_FINDSTRINGEXACT BETA", 0), "{what}");
        assert_eq!((p.send_text(ex, 0x014C, u32::MAX, "ga") as i32).to_string(), p.answer("CB_FINDSTRING ga", 0), "{what}");
        assert_eq!((p.send(ex, 0x0140, 0, 0) as i32).to_string(), p.answer("CB_GETEDITSEL", 0), "{what}");
        assert_eq!((p.send(ex, 0x0141, 5, 0) as i32).to_string(), p.answer("CB_LIMITTEXT 5", 0), "{what}");
        let limit = p.lines().into_iter().find_map(|l| l.strip_prefix("  the edit's EM_GETLIMITTEXT: ")).unwrap();
        assert_eq!(p.send(edit, 0x00D5, 0, 0).to_string(), limit, "{what}: CB_LIMITTEXT is the Edit's");
        // (And of its ComboBox, the "combo" answers: no strings there.)
        let inner = p.inner();
        assert_eq!(p.send_text(inner, 0x0158, u32::MAX, "BETA") as i32, -1, "{what}: CB_FINDSTRINGEXACT of the ComboBox");
        assert_eq!(p.send_text(inner, 0x014C, u32::MAX, "ga") as i32, -1, "{what}: CB_FINDSTRING of the ComboBox");
        assert_eq!(p.send(inner, 0x0141, 5, 0) as i32, -1, "{what}: CB_LIMITTEXT of the ComboBox");
        assert!(p.log.is_empty(), "{what}: the parent heard {:?}", p.log);
        // CB_SETITEMDATA through the control, read back through it.
        let last = *p.answers().last().unwrap();
        assert_eq!(p.send(ex, 0x0151, 1, 77) as i32, last, "{what}: CB_SETITEMDATA");
        assert_eq!(p.send(ex, 0x0150, 1, 0).to_string(), p.answer("CB_GETITEMDATA 1", 1), "{what}");
        // A CBS_DROPDOWNLIST control has no text, a selection or none.
        let ctx = context(ptr, false);
        let mut p = begun(&ctx, ptr, V5, "l");
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        filled(&mut p, &what);
        assert_eq!(p.state(), Program::kept_state(p.lines().into_iter().find(|l| l.starts_with("  with four items: ")).unwrap()), "{what}: a list, with four items");
        let ex = p.ex;
        p.send(ex, 0x014E, 2, 0);
        p.check("CB_SETCURSEL 2 to the comboex", &format!("{what}, a list"));
        assert_eq!(p.send_text(ex, WM_SETTEXT, 0, "typed") as i32, -1, "{what}: WM_SETTEXT to a list");
    }
}

/// Round d step by step: selecting, the text, the focus, typing, Return
/// and Escape, a subclass that swallows a message, the list dropped and
/// an item clicked; what the parent hears in each (CBN_* forwarded with
/// the control's id, CBEN_BEGINEDIT, CBEN_ENDEDIT) and the state after.
#[test]
fn the_parent_hears_what_windows_parent_hears() {
    for ptr in [4, 8] {
        let what = format!("ptr {ptr}");
        let ctx = context(ptr, false);
        let mut p = begun(&ctx, ptr, V5, "d");
        filled(&mut p, &what);
        let (ex, inner, edit) = (p.ex, p.inner(), p.edit());
        let answers = p.answers();
        p.send(ex, 0x014E, 2, 0);
        p.check("CB_SETCURSEL 2 to the comboex", &what);
        p.send(inner, 0x014E, 3, 0);
        p.check("CB_SETCURSEL 3 to the combo", &what);
        assert_eq!(p.send_text(ex, WM_SETTEXT, 0, "typed") as i32, answers[0], "{what}: WM_SETTEXT to the control");
        p.check("WM_SETTEXT typed to the comboex", &what);
        assert_eq!(p.send_text(inner, WM_SETTEXT, 0, "direct") as i32, answers[1], "{what}: WM_SETTEXT to the ComboBox");
        p.check("WM_SETTEXT direct to the combo", &what);
        assert_eq!(p.send_text(ex, 0x014D, u32::MAX, "gamma") as i32, answers[2], "{what}: CB_SELECTSTRING");
        p.check("CB_SELECTSTRING gamma to the comboex", &what);
        // The focus.
        p.set_focus(ex);
        p.check("SetFocus(comboex)", &what);
        p.set_focus(TOP);
        p.check("SetFocus(parent)", &what);
        p.set_focus(inner);
        p.check("SetFocus(combo)", &what);
        p.set_focus(edit);
        p.check("SetFocus(edit, or the combo without one)", &what);
        // Typing.
        for (key, name) in [('b', "WM_CHAR b to the focus"), ('e', "WM_CHAR e to the focus")] {
            let focus = p.focus();
            p.send(focus, WM_CHAR, key as u32, 0);
            p.check(name, &what);
        }
        let key = |p: &mut Program<'_>, vk: u32, name: &str| {
            let focus = p.focus();
            p.send(focus, WM_KEYDOWN, vk, 0);
            p.check(name, &what);
        };
        key(&mut p, 0x0D, "WM_KEYDOWN VK_RETURN to the focus");
        p.send_text(edit, WM_SETTEXT, 0, "beta");
        p.check("WM_SETTEXT beta to the edit", &what);
        key(&mut p, 0x0D, "WM_KEYDOWN VK_RETURN to the focus again");
        key(&mut p, 0x28, "WM_KEYDOWN VK_DOWN to the focus");
        let focus = p.focus();
        p.send(focus, WM_CHAR, 'x' as u32, 0);
        p.check("WM_CHAR x to the focus", &what);
        key(&mut p, 0x1B, "WM_KEYDOWN VK_ESCAPE to the focus");
        let focus = p.focus();
        p.send(focus, WM_CHAR, 'y' as u32, 0);
        p.set_focus(TOP);
        p.check("WM_CHAR y to the focus, then SetFocus(parent)", &what);
        // A subclass that swallows a message: of the Edit (Return), of
        // the ComboBox (the Edit's WM_COMMAND: the control hears none),
        // of the control (it hears it all the same).
        p.set_focus(edit);
        p.send(edit, WM_CHAR, 'q' as u32, 0);
        p.log.clear();
        let swallowing = |p: &mut Program<'_>, hwnd: u32, msg: u32, sent: (u32, u32), name: &str| {
            let own = ctx.shared.borrow_mut().gui.window_mut(hwnd).map(|w| core::mem::replace(&mut w.wndproc, SUB_PROC)).unwrap();
            p.eats = Some((hwnd, msg));
            p.send(edit, sent.0, sent.1, 0);
            p.eats = None;
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().wndproc = own;
            p.check(name, &what);
        };
        swallowing(&mut p, edit, WM_KEYDOWN, (WM_KEYDOWN, 0x0D), "VK_RETURN to the edit whose subclass swallows it");
        swallowing(&mut p, inner, WM_COMMAND, (WM_CHAR, 'z' as u32), "WM_CHAR z to the edit, the combo's subclass swallowing WM_COMMAND");
        swallowing(&mut p, ex, WM_COMMAND, (WM_CHAR, 'z' as u32), "WM_CHAR z to the edit, the comboex's subclass swallowing WM_COMMAND");
        p.send(edit, WM_KEYDOWN, 0x0D, 0);
        p.set_focus(edit);
        p.log.clear();
        // The list.
        p.send(ex, 0x014F, 1, 0);
        p.check("CB_SHOWDROPDOWN 1 to the comboex", &what);
        let list = list_of(&ctx, inner);
        // (The middle of its item 1, rows 16 high.)
        p.send(list, 0x0201, 1, 24 << 16 | 122);
        p.send(list, 0x0202, 0, 24 << 16 | 122);
        p.check("a click on the list's item 1", &what);
        p.send(inner, 0x014F, 1, 0);
        p.check("CB_SHOWDROPDOWN 1 to the combo", &what);
        key(&mut p, 0x28, "WM_KEYDOWN VK_DOWN to the focus, the list dropped");
        p.send(inner, 0x014F, 0, 0);
        p.check("CB_SHOWDROPDOWN 0 to the combo", &what);
    }
}

/// CBEM_SETEXTENDEDSTYLE: the style whole with no mask (the one before
/// answered), the mask's bits with one; CBES_EX_NOEDITIMAGEINDENT alone
/// moves the Edit, back to the field's left; in version 6 too.
#[test]
fn the_extended_styles_are_kept_and_move_the_edit() {
    const STYLES: [(&str, u32); 5] = [("CBES_EX_NOEDITIMAGE", 1), ("CBES_EX_NOEDITIMAGEINDENT", 2), ("CBES_EX_PATHWORDBREAKPROC", 4), ("CBES_EX_NOSIZELIMIT", 8), ("CBES_EX_CASESENSITIVE", 0x10)];
    for (data, v6) in [(V5, false), (V6, true)] {
        for ptr in [4, 8] {
            let what = format!("ptr {ptr}, v6 {v6}");
            let ctx = context(ptr, v6);
            let mut p = begun(&ctx, ptr, data, "d");
            filled(&mut p, &what);
            let ex = p.ex;
            for (name, style) in STYLES {
                let before = p.send(ex, 0x040E, 0, style);
                let said = format!("  CBEM_SETEXTENDEDSTYLE 0 {name}: answers {before:x}, CBEM_GETEXTENDEDSTYLE {:x}", p.send(ex, 0x0409, 0, 0));
                // (Version 6's kept lines: the Edit's two places alone.)
                if !v6 {
                    assert!(p.lines().contains(&said.as_str()), "{what}: {said}");
                    p.edit_place(name, &what);
                } else if style == 2 {
                    p.edit_place(name, &what);
                }
            }
            let before = p.send(ex, 0x040E, 1, 0);
            if !v6 {
                let said = format!("  CBEM_SETEXTENDEDSTYLE mask CBES_EX_NOEDITIMAGE, 0: answers {before:x}, CBEM_GETEXTENDEDSTYLE {:x}", p.send(ex, 0x0409, 0, 0));
                assert!(p.lines().contains(&said.as_str()), "{what}: {said}");
            }
            p.send(ex, 0x040E, 0, 0);
            p.edit_place("no extended style", &what);
        }
    }
}
