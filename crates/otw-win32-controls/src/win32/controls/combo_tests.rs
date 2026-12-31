//! #861: a combo box's `ComboLBox` and `Edit` windows, held against what
//! Windows does: the MIRROR guest's "combo boxes" probe
//! (scripts/guests/mirror.c, `probe_combos`) on Windows Server 2022,
//! windows-oracle run 50367855888, kept whole in
//! testdata/combo861-windows.txt. Each test does here what the probe did
//! there (a combo box 150 x 120 at 10,150 of a frameless window at
//! 100,100, in the System font, its list and edit subclassed) and
//! compares with the probe's lines. The pointer and the keys of a dropped
//! list are a second probe's, scripts/windows-oracle/combo861.c (run
//! 50479193008, testdata/combo861-drop-windows.txt), replayed step by
//! step by `Replay`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/combo861-windows.txt");

const COMBO_PROC: u32 = 0x7F00_0100;
const LISTBOX_PROC: u32 = 0x7F00_0200;
const EDIT_PROC: u32 = 0x7F00_0300;
const DEF_PROC: u32 = 0x7F00_0400;
/// The program's procedures: its window's, and the ones it subclassed
/// the combo's list and edit with.
const TOP_PROC: u32 = 0x40_9000;
const LIST_SUB: u32 = 0x40_9100;
const EDIT_SUB: u32 = 0x40_9200;
const COMBO_SUB: u32 = 0x40_9300;
/// (Not 0x10, the desktop's handle, whose client area is at the screen's
/// corner: the dropped list's place on the screen depends on it, #998.)
const TOP: u32 = 0x110;
const TEXT: u32 = 0x2_0000;
const BUFFER: u32 = 0x2_1000;

/// The probe's five kinds: its heading and the combo's style.
const KINDS: [(&str, u32); 5] =
    [("CBS_DROPDOWN", 2), ("CBS_DROPDOWNLIST", 3), ("CBS_SIMPLE", 1), ("CBS_DROPDOWN | WS_VSCROLL | CBS_AUTOHSCROLL", 2 | user::WS_VSCROLL | 0x40), ("CBS_DROPDOWNLIST | WS_VSCROLL | CBS_SORT", 3 | user::WS_VSCROLL | 0x100)];

/// The probe's name of a message its subclass procedures print (None:
/// one it leaves out).
fn message_name(msg: u32) -> Option<String> {
    let name = match msg {
        0x000C => "WM_SETTEXT",
        0x000D => "WM_GETTEXT",
        0x000E => "WM_GETTEXTLENGTH",
        0x0030 => "WM_SETFONT",
        0x0007 => "WM_SETFOCUS",
        0x0008 => "WM_KILLFOCUS",
        0x0102 => "WM_CHAR",
        0x0100 => "WM_KEYDOWN",
        0x0101 => "WM_KEYUP",
        0x0201 => "WM_LBUTTONDOWN",
        0x0202 => "WM_LBUTTONUP",
        0x0018 => "WM_SHOWWINDOW",
        0x0005 => "WM_SIZE",
        0x0003 => "WM_MOVE",
        0x000A => "WM_ENABLE",
        0x0215 => "WM_CAPTURECHANGED",
        0x00B1 => "EM_SETSEL",
        0x00B0 => "EM_GETSEL",
        0x00C5 => "EM_LIMITTEXT",
        0x00C2 => "EM_REPLACESEL",
        0x0180 => "LB_ADDSTRING",
        0x0181 => "LB_INSERTSTRING",
        0x0186 => "LB_SETCURSEL",
        0x0188 => "LB_GETCURSEL",
        0x0184 => "LB_RESETCONTENT",
        0x0182 => "LB_DELETESTRING",
        0x018F => "LB_FINDSTRING",
        0x01A2 => "LB_FINDSTRINGEXACT",
        0x018C => "LB_SELECTSTRING",
        0x0197 => "LB_SETTOPINDEX",
        0x0189 => "LB_GETTEXT",
        0x018A => "LB_GETTEXTLEN",
        0x018B => "LB_GETCOUNT",
        0x019A => "LB_SETITEMDATA",
        0x0199 => "LB_GETITEMDATA",
        0x019E => "LB_SETCARETINDEX",
        0x01A1 => "LB_GETITEMHEIGHT",
        0x018E => "LB_GETTOPINDEX",
        // Painting, the pointer, queries that differ by timing.
        0x000F | 0x0014 | 0x0085 | 0x0084 | 0x0020 | 0x0200 | 0x0087 | 0x0046 | 0x0047 | 0x0083 | 0x0113 | 0x0133 | 0x0281 | 0x0282 | 0x003D | 0x0021 | 0x00A0 | 0x02A3 | 0x02A2 | 0x0128 | 0x0129 | 0x0127 | 0x0318
        | 0x0134 | 0x0088 | 0x007C | 0x007D | 0x020A | 0x00AE | 0x0090 | 0x001F => return None,
        other => return Some(format!("{other:04x}")),
    };
    Some(name.into())
}

/// The program: its window's procedure prints the WM_COMMANDs it gets,
/// the procedures it put over the combo's list and edit every message,
/// as the probe's do, and each hands on to the control's own.
pub(super) struct Program<'a> {
    pub ctx: &'a ApiContext,
    pub memory: Sparse,
    pub log: Vec<String>,
    /// Whether the procedure over the combo box itself prints (the
    /// second probe's does: scripts/windows-oracle/combo861.c).
    pub combo_log: bool,
    /// What the window answers WM_MEASUREITEM (None: DefWindowProc's,
    /// the height it was given).
    pub measure: Option<u32>,
    /// user940.c's `vary` (#997): the window answers WM_MEASUREITEM 20
    /// for a field, 10 + 6 x the item's number for an item, and says so.
    pub vary: bool,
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
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx;
        Some(match func {
            TOP_PROC => {
                if msg == WM_COMMAND {
                    self.log.push(format!("the window: WM_COMMAND id {} code {}", wparam & 0xFFFF, wparam >> 16));
                }
                // WM_MEASUREITEM: CtlType, CtlID, itemID, itemWidth,
                // itemHeight (#941).
                if msg == 0x002C {
                    let field = |memory: &mut Sparse, at: u32| memory.read_u32(lparam + at).unwrap_or(0);
                    let fields = [0, 4, 8, 16].map(|at| field(&mut self.memory, at));
                    self.log.push(format!("the window: WM_MEASUREITEM type {} id {} item {}, height {}", fields[0], fields[1], fields[2] as i32, fields[3]));
                    if self.vary {
                        let item = fields[2] as i32;
                        let height = if item < 0 { 20 } else { 10 + 6 * item as u32 };
                        if let Some(line) = self.log.last_mut() {
                            line.push_str(&format!(", answered {height}"));
                        }
                        self.memory.write_u32(lparam + 16, height);
                        return Some(1);
                    }
                    if let Some(height) = self.measure {
                        self.memory.write_u32(lparam + 16, height);
                        return Some(1);
                    }
                }
                // WM_DRAWITEM: CtlType, CtlID, itemID, itemState, hwndItem.
                if msg == 0x002B {
                    let field = |memory: &mut Sparse, at: u32| memory.read_u32(lparam + at).unwrap_or(0);
                    let fields = [0, 4, 8, 16, 20].map(|at| field(&mut self.memory, at));
                    self.log.push(format!("the window: WM_DRAWITEM type {} id {} item {} state {:x} of {:#x}", fields[0], fields[1], fields[2], fields[3], fields[4]));
                }
                def_window_proc(ctx, self, hwnd, msg, wparam, lparam)
            }
            LIST_SUB | EDIT_SUB => {
                if let Some(name) = message_name(msg) {
                    self.log.push(format!("the {}: {name} {wparam:x}", if func == LIST_SUB { "list" } else { "edit" }));
                }
                if func == LIST_SUB {
                    listbox_proc(ctx, self, hwnd, msg, wparam, lparam)
                } else {
                    edit_proc(ctx, self, hwnd, msg, wparam, lparam)
                }
            }
            COMBO_SUB => {
                if self.combo_log {
                    let name = match msg {
                        0x0201 => "WM_LBUTTONDOWN",
                        0x0202 => "WM_LBUTTONUP",
                        0x0215 => "WM_CAPTURECHANGED",
                        0x0100 => "WM_KEYDOWN",
                        0x0102 => "WM_CHAR",
                        _ => "",
                    };
                    if msg == WM_COMMAND {
                        self.log.push(format!("the combo box: WM_COMMAND id {} code {}", wparam & 0xFFFF, wparam >> 16));
                    } else if !name.is_empty() {
                        self.log.push(format!("the combo box: {name} {wparam:x}"));
                    }
                }
                combo_proc(ctx, self, hwnd, msg, wparam, lparam)
            }
            other => panic!("a call to {other:#x}"),
        })
    }
}

/// A process with the controls' classes and the probe's window: frameless,
/// at 100,100, 400 x 300, active, with the focus.
pub(super) fn context() -> ApiContext {
    let procs = [(COMBO_PROC, "OTW_ComboBoxProc"), (LISTBOX_PROC, "OTW_ListBoxProc"), (EDIT_PROC, "OTW_EditProc"), (DEF_PROC, "DefWindowProcA")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    user::ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "MirrorProbe".into(), style: WS_POPUP | 0x0200_0000, wndproc: TOP_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        shared.gui.active_hwnd = TOP;
        shared.gui.focus_hwnd = TOP;
    }
    ctx
}

pub(super) fn program(ctx: &ApiContext) -> Program<'_> {
    Program { ctx, memory: Sparse::new(4), log: Vec::new(), combo_log: false, measure: None, vary: false }
}

/// The probe's combo box of `style`, its list and edit subclassed:
/// (the combo box, its edit or 0, its list).
pub(super) fn combo(program: &mut Program<'_>, style: u32) -> (u32, u32, u32) {
    combo_at(program, style, 40)
}

/// `combo` with the control id `id`.
pub(super) fn combo_at(program: &mut Program<'_>, style: u32, id: u32) -> (u32, u32, u32) {
    let ctx = program.ctx;
    let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 150, width: 150, height: 120, parent: TOP, menu: id, wide: true, ..Default::default() };
    let combo = user::create_window(ctx, program, params);
    assert_ne!(combo, 0);
    let (edit, list) = ctx.shared.borrow().gui.window(combo).map(|w| (w.control.combo_edit, w.control.combo_list)).unwrap();
    for (part, sub) in [(edit, EDIT_SUB), (list, LIST_SUB), (combo, COMBO_SUB)] {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(part) {
            w.wndproc = sub;
        }
    }
    program.log.clear();
    (combo, edit, list)
}

/// A message with `text` (ANSI) as its lParam.
pub(super) fn send_text(program: &mut Program<'_>, hwnd: u32, msg: u32, wparam: u32, text: &str) -> u32 {
    program.memory.write_bytes(TEXT, &[text.as_bytes(), b"\0"].concat());
    send(program.ctx, program, hwnd, msg, wparam, TEXT)
}

/// GetWindowText of `hwnd`, 32 characters as the probe asks.
pub(super) fn text_of(program: &mut Program<'_>, hwnd: u32) -> String {
    program.memory.write_bytes(BUFFER, &[0; 64]);
    send(program.ctx, program, hwnd, WM_GETTEXT, 32, BUFFER);
    String::from_utf8_lossy(&read_cstr(&mut program.memory, BUFFER)).into_owned()
}

/// The probe's lines for the combo box `kind`.
fn section(kind: &str) -> Vec<&'static str> {
    section_of(WINDOWS, kind)
}

/// The lines of `data` under its heading " kind:".
fn section_of(data: &'static str, kind: &str) -> Vec<&'static str> {
    let heading = format!(" {kind}:");
    data.lines().skip_while(|line| *line != heading).skip(1).take_while(|line| line.starts_with("  ")).collect()
}

/// What Windows' list, edit and window got in the probe's step `step` of
/// the combo box `kind` (the lines under "   step:"), the messages
/// `kept` names only, without the wParam of those in `bare` (a handle,
/// a pointer).
pub(super) fn windows_got(kind: &str, step: &str, kept: &[&str]) -> Vec<String> {
    windows_got_in(WINDOWS, kind, step, kept)
}

/// `windows_got` of the probe output `data`.
pub(super) fn windows_got_in(data: &'static str, kind: &str, step: &str, kept: &[&str]) -> Vec<String> {
    let heading = format!("   {step}:");
    let lines = section_of(data, kind);
    let at = lines.iter().position(|line| *line == heading).unwrap_or_else(|| panic!("no step {step:?} of {kind}"));
    let step_lines: Vec<String> = lines[at + 1..].iter().take_while(|line| line.starts_with("    the ") || line.starts_with("  the window: ")).map(|line| line.trim().to_string()).collect();
    filtered(&step_lines, kept)
}

/// `lines` (as the probe prints them) with the messages `kept` names
/// only; a focus or font message without its handle.
pub(super) fn filtered(lines: &[String], kept: &[&str]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| kept.iter().any(|name| line.split(": ").nth(1).is_some_and(|rest| rest.split(' ').next() == Some(name))))
        .map(|line| {
            let name = line.split(": ").nth(1).and_then(|rest| rest.split(' ').next()).unwrap_or("");
            if matches!(name, "WM_SETFOCUS" | "WM_KILLFOCUS" | "WM_SETFONT" | "EM_GETSEL") {
                line.rsplit_once(' ').map_or(line.clone(), |(head, _)| head.to_string())
            } else {
                line.clone()
            }
        })
        .collect()
}

/// What the program saw since the last call, the messages `kept` names.
pub(super) fn got(program: &mut Program<'_>, kept: &[&str]) -> Vec<String> {
    let lines = std::mem::take(&mut program.log);
    filtered(&lines, kept)
}

/// The probe's line `what` ("hwndList", "hwndItem", "hwndList, dropped",
/// "the combo box") of the combo box `kind`, the `nth` time it prints
/// it, without its name.
pub(super) fn windows_says(kind: &str, what: &str, nth: usize) -> &'static str {
    let prefix = format!("  {what}: ");
    section(kind).into_iter().filter_map(|line| line.strip_prefix(prefix.as_str())).nth(nth).unwrap_or_else(|| panic!("no line {what:?} {nth} of {kind}"))
}

/// A combo box's list or edit as the probe's `probe_child` prints it.
/// (Windows' list of a drop-down combo is a WS_CHILD of the desktop;
/// here it is a WS_POPUP window, said as Windows' style.)
pub(super) fn describe(ctx: &ApiContext, hwnd: u32, combo: u32) -> String {
    if hwnd == 0 {
        return "none".into();
    }
    let shared = ctx.shared.borrow();
    let w = shared.gui.window(hwnd).unwrap();
    let box_origin = user::window_screen_origin(&shared.gui, combo);
    let (x, y) = user::window_screen_origin(&shared.gui, hwnd);
    let (cw, ch) = client_size(w);
    let child = w.style & WS_CHILD != 0;
    let style = user::full_style(w);
    let style = if child { style } else { style & !WS_POPUP | WS_CHILD };
    let parent = if child { shared.gui.window(w.parent).map_or("none", |p| if is_combo_window(p) { "ComboBox" } else { "other" }) } else { "#32769" };
    let font = w.font == shared.gui.window(combo).map_or(0, |c| c.font);
    format!(
        "class {}, style {style:08x}, ex style {:08x}, id {}, at {} {} {} {} of the combo box's window, client {cw} x {ch}, GetParent is the combo box {}, GA_PARENT {parent} (the desktop {}), GW_OWNER is the combo box {}, visible {}, text \"{}\", font is the combo box's {}",
        w.class,
        w.ex_style,
        w.id,
        x - box_origin.0,
        y - box_origin.1,
        x - box_origin.0 + w.width,
        y - box_origin.1 + w.height,
        u32::from(child && w.parent == combo),
        u32::from(!child),
        u32::from(w.owner == combo),
        u32::from(w.visible),
        String::from_utf8_lossy(&w.text),
        u32::from(font),
    )
}

/// The list window is there from the combo's first message, as Windows
/// makes it: its class, style (LBS_SORT with CBS_SORT), id 1000, place
/// and size, hidden and no child of the combo's for a drop-down, a
/// visible child for CBS_SIMPLE; and again after MoveWindow to 120 x 100.
#[test]
fn a_combo_boxs_list_window_is_as_windows_makes_it() {
    for (kind, style) in KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, style);
        assert_eq!(describe(&ctx, list, combo), windows_says(kind, "hwndList", 0), "{kind}");
        // GetComboBoxInfo's hwndList (COMBOBOXINFO: 40 bytes, then
        // hwndCombo, hwndItem, hwndList).
        crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", crate::kernel::pe::ImportName::named("GetComboBoxInfo"), &[combo, BUFFER], 0);
        assert_eq!(program.memory.read_u32(BUFFER + 48), Some(list), "{kind}: hwndList");
    }
    // (The first three: the others have 30 more items by then, and a
    // scroll bar.)
    for (kind, style) in &KINDS[..3] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, *style);
        // MoveWindow: SWP_NOZORDER | SWP_NOACTIVATE.
        user::set_window_pos(&ctx, &mut program, combo, 0, 10, 150, 120, 100, 0x4 | 0x10);
        let windows = windows_says(kind, "hwndList", 1).replace("ex style 00000088", "ex style 00000080");
        assert_eq!(describe(&ctx, list, combo), windows, "{kind}: 120 x 100 (Windows' was dropped once: WS_EX_TOPMOST)");
    }
}

/// CB_ADDSTRING, CB_SETCURSEL and CB_GETCURSEL go on to the list as
/// LB_ messages, sent: a program that subclassed the list sees what
/// Windows' sees. The list is the state: LB_SETCURSEL sent straight to
/// it changes CB_GETCURSEL.
#[test]
fn a_combo_box_sends_its_list_the_list_box_messages() {
    let list_messages = ["LB_ADDSTRING", "LB_SETCURSEL", "LB_SETTOPINDEX", "LB_GETCURSEL", "LB_GETTEXTLEN", "LB_GETTEXT"];
    for (kind, style) in KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, style);
        for text in ["first", "second", "third"] {
            send_text(&mut program, combo, 0x0143, 0, text);
        }
        assert_eq!(got(&mut program, &list_messages), windows_got(kind, "CB_ADDSTRING \"first\", \"second\", \"third\"", &list_messages), "{kind}");
        assert_eq!(send(&ctx, &mut program, combo, 0x014E, 1, 0), 1);
        assert_eq!(got(&mut program, &list_messages), windows_got(kind, "CB_SETCURSEL 1", &list_messages), "{kind}");
        assert_eq!(send(&ctx, &mut program, combo, 0x0147, 0, 0), 1);
        assert_eq!(got(&mut program, &list_messages), windows_got(kind, "CB_GETCURSEL", &list_messages), "{kind}");
        // "so: CB_GETCURSEL 1, the combo box's text "second", ..., the
        // list's LB_GETCOUNT 3, LB_GETCURSEL 1" (CBS_SORT: the same,
        // "second" sorts second).
        assert_eq!(text_of(&mut program, combo), "second", "{kind}");
        assert_eq!((send(&ctx, &mut program, list, 0x018B, 0, 0), send(&ctx, &mut program, list, 0x0188, 0, 0)), (3, 1), "{kind}");
        // "LB_SETCURSEL 0 sent to the list: so: CB_GETCURSEL 0".
        send(&ctx, &mut program, list, 0x0186, 0, 0);
        assert_eq!(send(&ctx, &mut program, combo, 0x0147, 0, 0), 0, "{kind}");
    }
}

/// CBS_SORT is the list's LBS_SORT: its items are in order whoever adds
/// them; without it they stay as added.
#[test]
fn a_sorted_combo_boxs_list_sorts() {
    for (style, expected) in [(3 | 0x100, ["first", "second", "third"]), (3, ["third", "first", "second"])] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, style);
        send_text(&mut program, combo, 0x0143, 0, "third");
        send_text(&mut program, combo, 0x0143, 0, "first");
        send_text(&mut program, list, 0x0180, 0, "second");
        let items: Vec<String> = ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|item| String::from_utf8_lossy(&item.0).into_owned()).collect();
        assert_eq!(items, expected);
        assert_eq!(send(&ctx, &mut program, combo, 0x0146, 0, 0), 3, "CB_GETCOUNT");
    }
}

/// A CBS_SIMPLE combo's list is its child under the field: a click on
/// an item selects it, the field shows it, and the combo's parent gets
/// CBN_SELCHANGE (1), a double click CBN_DBLCLK (2) too; the focus goes
/// to the combo's edit (CBN_SETFOCUS, 3), never to the list.
#[test]
fn a_simple_combo_boxs_list_chooses_with_a_click() {
    let ctx = context();
    let mut program = program(&ctx);
    let (combo, edit, list) = combo(&mut program, 1);
    for text in ["first", "second", "third"] {
        send_text(&mut program, combo, 0x0143, 0, text);
    }
    program.log.clear();
    // The third row (rows of the System font's 16).
    send(&ctx, &mut program, list, WM_LBUTTONDOWN, 1, make_long(20, 2 * 16 + 4));
    assert_eq!(send(&ctx, &mut program, combo, 0x0147, 0, 0), 2);
    assert_eq!(text_of(&mut program, combo), "third");
    assert_eq!(got(&mut program, &["WM_COMMAND"]), ["the window: WM_COMMAND id 40 code 3", "the window: WM_COMMAND id 40 code 1"]);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit, "the list never has the focus");
    send(&ctx, &mut program, list, WM_LBUTTONDBLCLK, 1, make_long(20, 4));
    assert_eq!(got(&mut program, &["WM_COMMAND"]), ["the window: WM_COMMAND id 40 code 1", "the window: WM_COMMAND id 40 code 2"]);
    assert_eq!(text_of(&mut program, combo), "first");
}

/// DestroyWindow of the combo box destroys its list ("so: ... the list
/// is a window 0"), a drop-down's too, which is no child of its.
#[test]
fn a_combo_boxs_list_is_destroyed_with_it() {
    for (kind, style) in &KINDS[..3] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, *style);
        assert!(is_window(&ctx, list));
        user::destroy_window(&ctx, &mut program, combo);
        assert!(!is_window(&ctx, list), "{kind}");
        let windows = section(kind).into_iter().find(|line| line.contains("the list is a window")).unwrap();
        assert!(windows.ends_with("the list is a window 0"), "{windows}");
    }
}

/// The edit of a CBS_DROPDOWN or CBS_SIMPLE combo is a child window of
/// class Edit, id 1001, as Windows makes it (style 50000300, 50000380
/// with CBS_AUTOHSCROLL, at 3,3 left of the button, in the combo's
/// font); a CBS_DROPDOWNLIST has none. GetComboBoxInfo's hwndItem is it.
/// MoveWindow of the combo to 120 x 100 moves it.
#[test]
fn a_combo_boxs_edit_window_is_as_windows_makes_it() {
    for (kind, style) in KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, _) = combo(&mut program, style);
        assert_eq!(describe(&ctx, edit, combo), windows_says(kind, "hwndItem", 0), "{kind}");
        crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", crate::kernel::pe::ImportName::named("GetComboBoxInfo"), &[combo, BUFFER], 0);
        assert_eq!(program.memory.read_u32(BUFFER + 44), Some(edit), "{kind}: hwndItem");
        // (By then the probe's edit says "x".)
        if edit != 0 {
            send_text(&mut program, edit, WM_SETTEXT, 0, "x");
        }
        user::set_window_pos(&ctx, &mut program, combo, 0, 10, 150, 120, 100, 0x4 | 0x10);
        assert_eq!(describe(&ctx, edit, combo), windows_says(kind, "hwndItem", 1), "{kind}: 120 x 100");
    }
}

/// The combo's text is its edit's: GetWindowText and SetWindowText of
/// the combo go on as WM_GETTEXT and WM_SETTEXT (the selection stays),
/// CB_SETEDITSEL as EM_SETSEL and CB_LIMITTEXT as EM_LIMITTEXT;
/// SetWindowText of the edit is the combo's text and tells its parent
/// nothing.
#[test]
fn a_combo_boxs_text_is_its_edits() {
    let kept = ["WM_SETTEXT", "WM_GETTEXT", "EM_SETSEL", "EM_LIMITTEXT", "WM_COMMAND"];
    for (kind, style) in [KINDS[0], KINDS[2], KINDS[3]] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, _) = combo(&mut program, style);
        for text in ["first", "second", "third"] {
            send_text(&mut program, combo, 0x0143, 0, text);
        }
        send(&ctx, &mut program, combo, 0x014E, 1, 0);
        // CB_SETCURSEL ended with WM_SETTEXT to the edit.
        assert_eq!(got(&mut program, &kept), windows_got(kind, "CB_SETCURSEL 1", &kept), "{kind}");
        assert_eq!(text_of(&mut program, combo), "second");
        assert_eq!(got(&mut program, &kept), windows_got(kind, "GetWindowText of the combo box", &kept), "{kind}");
        send_text(&mut program, edit, WM_SETTEXT, 0, "typed");
        assert_eq!(got(&mut program, &kept), windows_got(kind, "SetWindowText(the edit, \"typed\")", &kept), "{kind}");
        // "so: the combo box's text "typed", CB_GETCURSEL 1"
        assert_eq!((text_of(&mut program, combo), send(&ctx, &mut program, combo, 0x0147, 0, 0)), ("typed".into(), 1), "{kind}");
        program.log.clear();
        send_text(&mut program, combo, WM_SETTEXT, 0, "third");
        assert_eq!(got(&mut program, &kept), windows_got(kind, "SetWindowText(the combo box, \"third\")", &kept), "{kind}");
        // "so: the edit's text "third", CB_GETCURSEL 1"
        assert_eq!((text_of(&mut program, edit), send(&ctx, &mut program, combo, 0x0147, 0, 0)), ("third".into(), 1), "{kind}");
        program.log.clear();
        send(&ctx, &mut program, combo, 0x0142, 0, make_long(1, 3));
        assert_eq!(got(&mut program, &kept), windows_got(kind, "CB_SETEDITSEL 1..3", &kept), "{kind}");
        // "so: the edit's EM_GETSEL 1..3"
        assert_eq!(send(&ctx, &mut program, edit, 0x00B0, 0, 0), make_long(1, 3), "{kind}");
        program.log.clear();
        send(&ctx, &mut program, combo, 0x0141, 4, 0);
        assert_eq!(got(&mut program, &kept), windows_got(kind, "CB_LIMITTEXT 4", &kept), "{kind}");
    }
}

/// SetFocus of the combo gives its edit the focus, which selects its
/// text whole (EM_SETSEL), and the combo's parent CBN_SETFOCUS (3); a
/// CBS_DROPDOWNLIST keeps it. A character typed in the edit: the parent
/// gets CBN_EDITUPDATE (6) and CBN_EDITCHANGE (5), then the combo reads
/// the edit and the list looks for the item (LB_FINDSTRING) and loses
/// its selection (LB_SETCURSEL -1, LB_SETCARETINDEX, LB_SETTOPINDEX).
#[test]
fn a_combo_boxs_edit_has_the_focus_and_the_typing() {
    let focus = ["WM_SETFOCUS", "EM_SETSEL", "WM_COMMAND"];
    let typing = ["WM_CHAR", "WM_COMMAND", "WM_GETTEXT", "LB_FINDSTRING", "LB_SETCURSEL", "LB_SETCARETINDEX", "LB_SETTOPINDEX"];
    for (kind, style) in KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, _) = combo(&mut program, style);
        for text in ["first", "second", "third"] {
            send_text(&mut program, combo, 0x0143, 0, text);
        }
        send(&ctx, &mut program, combo, 0x014E, 1, 0);
        if edit != 0 {
            send_text(&mut program, combo, WM_SETTEXT, 0, "third");
            send(&ctx, &mut program, combo, 0x0141, 4, 0);
        }
        program.log.clear();
        set_focus(&ctx, &mut program, combo);
        assert_eq!(got(&mut program, &focus), windows_got(kind, "SetFocus(the combo box)", &focus), "{kind}");
        // "so: the focus is the edit 1, the combo box 0"
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, if edit != 0 { edit } else { combo }, "{kind}");
        if edit == 0 {
            continue;
        }
        send(&ctx, &mut program, edit, WM_CHAR, u32::from(b'x'), 0);
        assert_eq!(got(&mut program, &typing), windows_got(kind, "WM_CHAR 'x' sent to the edit", &typing), "{kind}");
        // "so: the combo box's text "x"", and no item is selected.
        assert_eq!(text_of(&mut program, combo), "x", "{kind}");
        assert_eq!(send(&ctx, &mut program, combo, 0x0147, 0, 0), u32::MAX, "{kind}: CB_GETCURSEL");
    }
}

/// The Down and Up keys in the edit are the combo's: the next item is
/// selected, the parent gets CBN_SELENDOK (9) and CBN_SELCHANGE (1), as
/// on Windows with the list closed (run 50479193008), and the edit
/// shows the item. Typing sent to the combo itself is its edit's.
#[test]
fn a_combo_boxs_edit_hands_the_combo_its_keys() {
    let ctx = context();
    let mut program = program(&ctx);
    let (combo, edit, _) = combo(&mut program, 2);
    for text in ["first", "second", "third"] {
        send_text(&mut program, combo, 0x0143, 0, text);
    }
    program.log.clear();
    send(&ctx, &mut program, edit, WM_KEYDOWN, 0x28, 0);
    send(&ctx, &mut program, edit, WM_KEYDOWN, 0x28, 0);
    assert_eq!((send(&ctx, &mut program, combo, 0x0147, 0, 0), text_of(&mut program, edit)), (1, "second".into()));
    let both = ["the window: WM_COMMAND id 40 code 9", "the window: WM_COMMAND id 40 code 1"];
    assert_eq!(got(&mut program, &["WM_COMMAND"]), [both, both].concat());
    send(&ctx, &mut program, edit, WM_KEYDOWN, 0x26, 0);
    assert_eq!(text_of(&mut program, combo), "first");
    send(&ctx, &mut program, edit, 0x00B1, 5, 5);
    send(&ctx, &mut program, combo, WM_CHAR, u32::from(b'!'), 0);
    assert_eq!(text_of(&mut program, edit), "first!");
}

/// EnableWindow of the combo disables its edit and its list (WM_ENABLE
/// to each), and DestroyWindow destroys both: the edit before a
/// drop-down's list, a CBS_SIMPLE combo's list first.
#[test]
fn a_combo_boxs_windows_are_enabled_and_destroyed_with_it() {
    for (kind, style) in &KINDS[..3] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, list) = combo(&mut program, *style);
        user::enable_window(&ctx, &mut program, combo, false);
        assert_eq!(got(&mut program, &["WM_ENABLE"]), windows_got(kind, "EnableWindow(the combo box, FALSE)", &["WM_ENABLE"]), "{kind}");
        let disabled = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.disabled);
        assert!((edit == 0 || disabled(edit)) && disabled(list), "{kind}: so: the edit enabled 0, the list enabled 0");
        user::destroy_window(&ctx, &mut program, combo);
        assert_eq!(got(&mut program, &["0002", "0082"]), windows_got(kind, "DestroyWindow of the combo box", &["0002", "0082"]), "{kind}");
        assert!(!is_window(&ctx, edit) && !is_window(&ctx, list), "{kind}");
    }
}

/// Tab in a dialog goes on from the combo whose edit has the focus
/// (WM_NEXTDLGCTL finds the control the focus is in).
#[test]
fn tab_leaves_a_combo_box_whose_edit_has_the_focus() {
    const WS_TABSTOP: u32 = 0x0001_0000;
    let ctx = context();
    let mut program = program(&ctx);
    let params = |class: &str, style: u32, y: i32, id: u32| CreateParams { class: class.into(), style: WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, x: 10, y, width: 150, height: 24, parent: TOP, menu: id, ..Default::default() };
    let first = user::create_window(&ctx, &mut program, params("ComboBox", 2, 10, 40));
    let second = user::create_window(&ctx, &mut program, params("ComboBox", 3, 50, 41));
    let edit = ctx.shared.borrow().gui.window(first).unwrap().control.combo_edit;
    set_focus(&ctx, &mut program, first);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit);
    def_dlg_proc(&ctx, &mut program, TOP, 0x0028, 0, 0);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, second);
    def_dlg_proc(&ctx, &mut program, TOP, 0x0028, 0, 0);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit, "round to the first, whose edit takes it");
}

/// The combo box of `style` as the probe has it before it drops it:
/// three items, the second selected, the focus in it and "x" typed in
/// its edit, LB_SETCURSEL 0 sent to its list, and 30 more items in one
/// with WS_VSCROLL.
fn before_the_drop(program: &mut Program<'_>, style: u32) -> (u32, u32, u32) {
    let ctx = program.ctx;
    let (combo, edit, list) = combo(program, style);
    for text in ["first", "second", "third"] {
        send_text(program, combo, 0x0143, 0, text);
    }
    send(ctx, program, combo, 0x014E, 1, 0);
    set_focus(ctx, program, combo);
    if edit != 0 {
        send(ctx, program, edit, WM_CHAR, u32::from(b'x'), 0);
    }
    send(ctx, program, list, 0x0186, 0, 0);
    if style & user::WS_VSCROLL != 0 {
        for _ in 0..30 {
            send_text(program, combo, 0x0143, 0, "more");
        }
    }
    program.log.clear();
    (combo, edit, list)
}

/// The probe's first "so:" line after its step `step` of the combo box
/// `kind`.
fn windows_so(kind: &str, step: &str) -> &'static str {
    let heading = format!("   {step}:");
    section(kind).into_iter().skip_while(|line| *line != heading).find(|line| line.starts_with("   so: ")).unwrap_or_else(|| panic!("no so: after {step:?} of {kind}"))
}

/// CB_SHOWDROPDOWN TRUE drops the list as Windows does: CBN_DROPDOWN
/// (7) to the combo's parent, the list set to what the edit says (a
/// CBS_DROPDOWNLIST's scrolled to its selection), asked its row height
/// and count, shown (WM_SHOWWINDOW) and told to follow the pointer
/// (0x01AE). Dropped it is under the field, as high as its items (five
/// rows of 33, with the scroll bar of a WS_VSCROLL combo), topmost and
/// visible; it has the mouse capture and the focus stays where it was;
/// CB_GETDROPPEDSTATE is 1. LB_SETCURSEL 2 sent to it then, and
/// CB_SHOWDROPDOWN FALSE: CBN_SELENDCANCEL (10), 0x01AF,
/// WM_CAPTURECHANGED, WM_SHOWWINDOW 0, CBN_CLOSEUP (8), and the
/// selection is what it was when the list dropped.
#[test]
fn a_combo_boxs_list_drops_and_closes_as_windows_does() {
    let drop = ["WM_COMMAND", "LB_SETCURSEL", "LB_SETCARETINDEX", "LB_SETTOPINDEX", "LB_GETITEMHEIGHT", "LB_GETCOUNT", "WM_SHOWWINDOW", "01ae"];
    let close = ["WM_COMMAND", "01af", "WM_CAPTURECHANGED", "WM_SHOWWINDOW", "LB_SETCURSEL"];
    for (kind, style) in KINDS.into_iter().filter(|(_, style)| style & 3 != 1) {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, list) = before_the_drop(&mut program, style);
        send(&ctx, &mut program, combo, 0x014F, 1, 0);
        assert_eq!(got(&mut program, &drop), windows_got(kind, "CB_SHOWDROPDOWN TRUE", &drop), "{kind}");
        assert_eq!(describe(&ctx, list, combo), windows_says(kind, "hwndList, dropped", 0), "{kind}");
        send(&ctx, &mut program, list, 0x0198, 0, BUFFER);
        let rect: Vec<String> = (0..4).map(|at| (program.memory.read_u32(BUFFER + at * 4).unwrap() as i32).to_string()).collect();
        let (capture, focus) = (ctx.shared.borrow().gui.capture, ctx.shared.borrow().gui.focus_hwnd);
        let is = |a: u32, b: u32| u32::from(a == b && a != 0);
        let state = format!(
            "   LB_GETITEMRECT 0: {}; CB_GETDROPPEDSTATE {}; the capture is the list {}, the combo box {}; the focus is the edit {}, the combo box {}, the list {}",
            rect.join(" "),
            send(&ctx, &mut program, combo, 0x0157, 0, 0),
            is(capture, list),
            is(capture, combo),
            is(focus, edit),
            is(focus, combo),
            is(focus, list),
        );
        assert!(section(kind).iter().any(|line| *line == state), "{kind}: {state}");
        program.log.clear();
        send(&ctx, &mut program, list, 0x0186, 2, 0);
        send(&ctx, &mut program, combo, 0x014F, 0, 0);
        let mut windows = windows_got(kind, "LB_SETCURSEL 2 sent to the list while dropped", &close);
        windows.extend(windows_got(kind, "CB_SHOWDROPDOWN FALSE", &close));
        assert_eq!(got(&mut program, &close), windows, "{kind}");
        let so = format!("   so: CB_GETCURSEL {}, the combo box's text \"{}\"", send(&ctx, &mut program, combo, 0x0147, 0, 0) as i32, text_of(&mut program, combo));
        assert_eq!(so, windows_so(kind, "CB_SHOWDROPDOWN FALSE"), "{kind}");
        let shared = ctx.shared.borrow();
        assert_eq!((shared.gui.capture, shared.gui.window(list).map(|w| w.visible), shared.gui.window(combo).map(|w| w.control.dropped)), (0, Some(false), Some(false)), "{kind}");
    }
}

/// A press outside a dropped list closes it with nothing chosen
/// (CBN_SELENDCANCEL, CBN_CLOSEUP): the selection is what it was, though
/// the pointer had been over another item. So does the focus going
/// elsewhere, with CBN_KILLFOCUS (4) after.
#[test]
fn a_press_outside_a_dropped_list_or_the_focus_gone_closes_it() {
    for outside in [true, false] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, 3);
        for text in ["first", "second", "third"] {
            send_text(&mut program, combo, 0x0143, 0, text);
        }
        send(&ctx, &mut program, combo, 0x014E, 0, 0);
        set_focus(&ctx, &mut program, combo);
        send(&ctx, &mut program, combo, 0x014F, 1, 0);
        send(&ctx, &mut program, list, user::WM_MOUSEMOVE, 0, make_long(20, 2 * 16 + 3));
        assert_eq!(send(&ctx, &mut program, list, 0x0188, 0, 0), 2);
        program.log.clear();
        if outside {
            send(&ctx, &mut program, list, WM_LBUTTONDOWN, 1, make_long(-60, -90));
            assert_eq!(got(&mut program, &["WM_COMMAND"]), ["the window: WM_COMMAND id 40 code 10", "the window: WM_COMMAND id 40 code 8"]);
        } else {
            set_focus(&ctx, &mut program, TOP);
            assert_eq!(got(&mut program, &["WM_COMMAND"]), ["the window: WM_COMMAND id 40 code 10", "the window: WM_COMMAND id 40 code 8", "the window: WM_COMMAND id 40 code 4"]);
        }
        assert_eq!((send(&ctx, &mut program, combo, 0x0147, 0, 0), text_of(&mut program, combo)), (0, "first".into()));
        assert_eq!((send(&ctx, &mut program, combo, 0x0157, 0, 0), ctx.shared.borrow().gui.capture), (0, 0));
        assert_eq!(ctx.shared.borrow().gui.window(list).map(|w| w.visible), Some(false));
    }
}

/// The dropped list of an owner-drawn combo box has its items drawn by
/// the combo's parent: WM_DRAWITEM of an ODT_COMBOBOX (3) with the
/// combo's id and window, the selected item ODS_SELECTED. Destroying a
/// dropped combo lets the mouse go.
#[test]
fn an_owner_drawn_combo_boxs_dropped_list_asks_the_combos_parent() {
    let ctx = context();
    let mut program = program(&ctx);
    // CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS
    let (combo, _, list) = combo(&mut program, 3 | 0x10 | 0x200);
    for text in ["first", "second"] {
        send_text(&mut program, combo, 0x0143, 0, text);
    }
    send(&ctx, &mut program, combo, 0x014E, 1, 0);
    send(&ctx, &mut program, combo, 0x014F, 1, 0);
    program.log.clear();
    send(&ctx, &mut program, list, WM_PAINT, 0, 0);
    assert_eq!(got(&mut program, &["WM_DRAWITEM"]), [format!("the window: WM_DRAWITEM type 3 id 40 item 0 state 0 of {combo:#x}"), format!("the window: WM_DRAWITEM type 3 id 40 item 1 state 1 of {combo:#x}")]);
    user::destroy_window(&ctx, &mut program, combo);
    assert_eq!(ctx.shared.borrow().gui.capture, 0);
    assert!(!is_window(&ctx, list));
}

/// What the second probe printed (scripts/windows-oracle/combo861.c on
/// Windows Server 2022, windows-oracle run 50479193008; Server 2025's
/// lines are the same).
const DROP: &str = include_str!("../testdata/combo861-drop-windows.txt");

/// The second probe's steps, done here one after another on a combo box
/// as it has it (three items, the first selected, the focus in it).
struct Replay<'a, 'b> {
    program: &'b mut Program<'a>,
    kind: &'static str,
    combo: u32,
    edit: u32,
    list: u32,
}

impl<'a, 'b> Replay<'a, 'b> {
    fn new(program: &'b mut Program<'a>, kind: &'static str, style: u32) -> Self {
        let ctx = program.ctx;
        let (combo, edit, list) = combo(program, style);
        for text in ["first", "second", "third"] {
            send_text(program, combo, 0x0143, 0, text);
        }
        send(ctx, program, combo, 0x014E, 0, 0);
        set_focus(ctx, program, combo);
        program.log.clear();
        program.combo_log = true;
        Replay { program, kind, combo, edit, list }
    }

    /// The window the keys go to.
    fn keys(&self) -> u32 {
        if self.edit != 0 { self.edit } else { self.combo }
    }

    /// A mouse message for `hwnd` at the point `x`,`y` of `from`'s client
    /// area.
    fn at(&mut self, hwnd: u32, msg: u32, wparam: u32, from: u32, (x, y): (i32, i32)) {
        let ctx = self.program.ctx;
        let origin = |hwnd: u32| {
            let shared = ctx.shared.borrow();
            let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
            let (left, top, _, _) = shared.gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
            (sx + left, sy + top)
        };
        let (from, to) = (origin(from), origin(hwnd));
        send(ctx, self.program, hwnd, msg, wparam, make_long(x + from.0 - to.0, y + from.1 - to.1));
    }

    /// The probe's `state` line, without the list's caret (which a combo's
    /// list keeps apart from its selection on Windows and not here).
    fn state(&mut self) -> String {
        let ctx = self.program.ctx;
        let kept = self.program.log.len();
        let logging = std::mem::take(&mut self.program.combo_log);
        let who = |hwnd: u32| match hwnd {
            0 => "none",
            h if h == self.combo => "the combo box",
            h if h == self.list => "the list",
            h if h == self.edit => "the edit",
            TOP => "the window",
            _ => "another",
        };
        let (capture, focus) = (who(ctx.shared.borrow().gui.capture), who(ctx.shared.borrow().gui.focus_hwnd));
        let dropped = send(ctx, self.program, self.combo, 0x0157, 0, 0);
        let selected = send(ctx, self.program, self.combo, 0x0147, 0, 0) as i32;
        let list_selected = send(ctx, self.program, self.list, 0x0188, 0, 0) as i32;
        let top = send(ctx, self.program, self.list, 0x018E, 0, 0) as i32;
        let text = text_of(self.program, self.combo);
        let shared = ctx.shared.borrow();
        let (bx, by) = user::window_screen_origin(&shared.gui, self.combo);
        let (lx, ly) = user::window_screen_origin(&shared.gui, self.list);
        let list = shared.gui.window(self.list).unwrap();
        let line = format!(
            "   so: dropped {dropped}, the capture is {capture}, the focus is {focus}, CB_GETCURSEL {selected}, LB_GETCURSEL {list_selected}, LB_GETTOPINDEX {top}, the text \"{text}\", the list visible {} at {} {} {} {} of the combo box",
            u32::from(list.visible),
            lx - bx,
            ly - by,
            lx - bx + list.width,
            ly - by + list.height,
        );
        drop(shared);
        self.program.log.truncate(kept);
        self.program.combo_log = logging;
        line
    }

    /// The probe's step `step` is done (by `action`): what the windows
    /// got, of the messages `kept` names, and the state after it are
    /// Windows'.
    fn step(&mut self, step: &str, kept: &[&str], action: impl FnOnce(&mut Self)) {
        self.program.log.clear();
        action(self);
        let kind = self.kind;
        let internal = |line: &String| line.starts_with("the combo box: WM_COMMAND") && !kept.contains(&"LBN");
        let mut windows = windows_got_in(DROP, kind, step, kept);
        windows.retain(|line| !internal(line));
        let mut here = got(self.program, kept);
        here.retain(|line| !internal(line));
        assert_eq!(here, windows, "{kind}: {step}");
        let heading = format!("   {step}:");
        let lines = section_of(DROP, kind);
        let so = lines.iter().skip_while(|line| **line != heading).find(|line| line.starts_with("   so: ")).unwrap_or_else(|| panic!("no so: after {step:?} of {kind}"));
        let (head, tail) = so.split_once(", LB_GETCARETINDEX ").unwrap();
        let so = format!("{head}{}", &tail[tail.find(", ").unwrap()..]);
        assert_eq!(self.state(), so, "{kind}: after {step}");
    }

    /// CB_SHOWDROPDOWN.
    fn show(&mut self, drop: bool) {
        send(self.program.ctx, self.program, self.combo, 0x014F, u32::from(drop), 0);
    }

    /// A key as a message loop gives it to the focus window: WM_KEYDOWN,
    /// then TranslateMessage's WM_CHAR for Enter and Escape.
    fn key(&mut self, vk: u32) {
        let (ctx, keys) = (self.program.ctx, self.keys());
        send(ctx, self.program, keys, WM_KEYDOWN, vk, 0);
        if matches!(vk, 0x0D | 0x1B) {
            send(ctx, self.program, keys, WM_CHAR, vk, 0);
        }
    }

    /// SetCapture(`to`) (0: ReleaseCapture): the window that had the
    /// mouse is told (#940).
    fn capture(&mut self, to: u32) {
        crate::win32::dispatch_with_memory(self.program.ctx, self.program, "USER32.dll", crate::kernel::pe::ImportName::named("SetCapture"), &[to], 0);
    }
}

/// The messages of the pointer and the list's opening and closing.
const POINTER: [&str; 12] =
    ["WM_COMMAND", "WM_LBUTTONDOWN", "WM_LBUTTONUP", "WM_CAPTURECHANGED", "WM_SHOWWINDOW", "01ae", "01af", "LB_SETCURSEL", "LB_SETCARETINDEX", "LB_SETTOPINDEX", "WM_SETTEXT", "EM_SETSEL"];
/// The same without WM_CAPTURECHANGED (Windows' list takes the capture
/// again at each press, and is told as it lets go to choose).
const CHOICE: [&str; 9] = ["WM_COMMAND", "LBN", "WM_LBUTTONDOWN", "WM_LBUTTONUP", "WM_SHOWWINDOW", "01ae", "01af", "WM_SETTEXT", "EM_SETSEL"];
/// A key's: what the parent hears, the list's opening and closing, the
/// edit's text (Windows' list has the key itself, with no LB_SETCURSEL).
const KEY: [&str; 6] = ["WM_COMMAND", "WM_SHOWWINDOW", "01ae", "01af", "WM_SETTEXT", "EM_SETSEL"];

const DROP_KINDS: [(&str, u32); 2] = [("CBS_DROPDOWNLIST", 3), ("CBS_DROPDOWN", 2)];

/// A press on the combo's button drops the list with the combo holding
/// the mouse; the button let go there, the list is told to follow the
/// pointer (0x01AE) and has the mouse. The item under the pointer is
/// the selection (a CBS_DROPDOWNLIST's field shows it; an edit keeps its
/// text), with nobody told. A press and a release on an item choose it:
/// CBN_SELENDOK, the list closes (0x01AF 1), CBN_CLOSEUP, CBN_SELCHANGE.
/// The capture taken from the combo while its button is down closes the
/// list (CBN_SELENDCANCEL). A release in the list with no press there is
/// nothing; a press outside it cancels, and the selection is what it
/// was; the capture taken from the list chooses its item.
#[test]
fn the_pointer_in_a_dropped_list_is_as_on_windows() {
    for (kind, style) in DROP_KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let mut r = Replay::new(&mut program, kind, style);
        let (combo, list) = (r.combo, r.list);
        r.step("WM_LBUTTONDOWN at 140,10 sent to the combo box", &POINTER, |r| r.at(combo, WM_LBUTTONDOWN, 1, combo, (140, 10)));
        r.step("WM_LBUTTONUP there sent to the window with the capture", &POINTER, |r| {
            let capture = ctx.shared.borrow().gui.capture;
            r.at(capture, user::WM_LBUTTONUP, 0, combo, (140, 10));
        });
        r.step("WM_MOUSEMOVE over the third item sent to the list", &POINTER, |r| r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 2 * 16 + 3)));
        r.step("WM_MOUSEMOVE over the second item sent to the list", &POINTER, |r| r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 16 + 3)));
        r.step("WM_LBUTTONDOWN on the second item sent to the list", &CHOICE, |r| r.at(list, WM_LBUTTONDOWN, 1, list, (20, 16 + 3)));
        r.step("WM_LBUTTONUP on the second item sent to the list", &CHOICE, |r| r.at(list, user::WM_LBUTTONUP, 0, list, (20, 16 + 3)));
        // (SetCapture of the window that has the mouse tells it too.)
        r.step("WM_LBUTTONDOWN at 140,10 sent to the combo box, then SetCapture(the combo box)", &POINTER, |r| {
            r.at(combo, WM_LBUTTONDOWN, 1, combo, (140, 10));
            r.capture(combo);
        });
        r.capture(0);
        r.step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONUP on the third item sent to the list (no press before it)", &POINTER, |r| {
            r.show(true);
            r.at(list, user::WM_LBUTTONUP, 0, list, (20, 2 * 16 + 3));
        });
        r.step("CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the first item, then WM_LBUTTONDOWN outside sent to the list", &POINTER, |r| {
            r.show(true);
            r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 3));
            r.at(list, WM_LBUTTONDOWN, 1, list, (-60, -90));
        });
        r.step("CB_SHOWDROPDOWN TRUE, then SetCapture(the window)", &[&POINTER[..], &["LBN"]].concat(), |r| {
            r.show(true);
            r.capture(TOP);
        });
        r.capture(0);
    }
}

/// The keys: F4 drops the list and closes it with its item chosen
/// (CBN_SELENDOK, CBN_CLOSEUP); Down and Up move the selection, the
/// parent hearing CBN_SELCHANGE (after CBN_SELENDOK with the list
/// closed), and the edit showing the item after that; Enter closes the
/// list as F4 does, Escape with CBN_SELENDCANCEL, and the item the keys
/// chose stays. A combo's edit hands on Enter and Escape as it gets
/// their WM_CHAR, not their WM_KEYDOWN. WM_GETDLGCODE wants every key
/// (DLGC_WANTALLKEYS) for Enter and Escape while the list is dropped.
/// The list drops on the item the edit's text starts, which the edit
/// then shows whole; an empty list drops as high as its room.
#[test]
fn the_keys_of_a_dropped_list_are_as_on_windows() {
    for (kind, style) in DROP_KINDS {
        let ctx = context();
        let mut program = program(&ctx);
        let mut r = Replay::new(&mut program, kind, style);
        let (combo, edit, keys) = (r.combo, r.edit, r.keys());
        // (The probe's combo has "second" chosen by then.)
        send(&ctx, r.program, combo, 0x014E, 1, 0);
        let down = |r: &mut Replay<'_, '_>, vk: u32| {
            send(&ctx, r.program, keys, WM_KEYDOWN, vk, 0);
        };
        let codes = |r: &mut Replay<'_, '_>, with: &[u32]| {
            let kept = r.program.log.len();
            // (Of the edit's code only the bits Windows' has: OTW's edit
            // says 0x8000 for DLGC_HASSETSEL, 8.)
            let mask = if keys == r.combo { u32::MAX } else { 0x85 };
            let had = if keys == r.combo { 0 } else { 0x8 };
            let codes: Vec<String> = std::iter::once(0).chain(with.iter().copied()).map(|vk| format!("{:x}", send(&ctx, r.program, keys, WM_GETDLGCODE, vk, 0) & mask | had)).collect();
            r.program.log.truncate(kept);
            codes
        };
        r.step("WM_KEYDOWN VK_F4 sent to the focus window", &KEY, |r| down(r, 0x73));
        r.step("WM_KEYDOWN VK_DOWN", &KEY, |r| down(r, 0x28));
        let dropped = codes(&mut r, &[0x1B, 0x0D]);
        let line = format!("   WM_GETDLGCODE of the focus window: {}; with a WM_KEYDOWN VK_ESCAPE message: {}; VK_RETURN: {}", dropped[0], dropped[1], dropped[2]);
        assert!(section_of(DROP, kind).iter().any(|l| *l == line), "{kind}: {line}");
        // (WM_KEYDOWN alone: the edit's WM_CHAR is what closes its
        // combo's list.)
        r.step("WM_KEYDOWN VK_ESCAPE", &KEY, |r| down(r, 0x1B));
        r.step("WM_KEYDOWN VK_F4, VK_DOWN", &KEY, |r| {
            down(r, 0x73);
            down(r, 0x28);
        });
        r.step("WM_KEYDOWN VK_RETURN", &KEY, |r| down(r, 0x0D));
        r.step("WM_KEYDOWN VK_F4, VK_UP", &KEY, |r| {
            down(r, 0x73);
            down(r, 0x26);
        });
        r.step("WM_KEYDOWN VK_F4 again", &KEY, |r| down(r, 0x73));
        r.step("WM_KEYDOWN VK_DOWN, the list not dropped", &KEY, |r| down(r, 0x28));
        let closed = codes(&mut r, &[0x1B, 0x0D]);
        let line = format!("   WM_GETDLGCODE of the focus window, not dropped, with a WM_KEYDOWN VK_ESCAPE message: {}; VK_RETURN: {}", closed[1], closed[2]);
        assert!(section_of(DROP, kind).iter().any(|l| *l == line), "{kind}: {line}");
        if edit != 0 {
            r.step("the edit's text \"se\", then CB_SHOWDROPDOWN TRUE", &POINTER, |r| {
                send_text(r.program, edit, WM_SETTEXT, 0, "se");
                r.show(true);
            });
            r.step("CB_SHOWDROPDOWN FALSE", &POINTER, |r| r.show(false));
            r.step("the edit's text \"\", then CB_SHOWDROPDOWN TRUE", &POINTER, |r| {
                send_text(r.program, edit, WM_SETTEXT, 0, "");
                r.show(true);
            });
            r.show(false);
        }
        set_focus(&ctx, r.program, TOP);
        r.step("CB_RESETCONTENT, then CB_SHOWDROPDOWN TRUE", &POINTER, |r| {
            send(&ctx, r.program, combo, 0x014B, 0, 0);
            r.show(true);
        });
    }
}

/// The press that dropped the list, held and moved into it: the combo
/// lets the mouse go and gives the list the press (WM_LBUTTONDOWN),
/// which follows the pointer; the button let go on an item chooses it.
/// A press outside a dropped list, on the program's own window or on
/// the combo's button, closes the list (CBN_SELENDCANCEL, CBN_CLOSEUP)
/// and goes no further: the combo gets no press. A second press the
/// combo itself gets closes the list with CBN_SELENDOK. The keys as a
/// message loop gives them: Enter chooses the item under the pointer
/// (CBN_SELCHANGE after CBN_CLOSEUP), Escape leaves the selection the
/// keys made and takes back the pointer's. ReleaseCapture with the list
/// dropped chooses its item.
#[test]
fn a_held_press_presses_outside_and_translated_keys_are_as_on_windows() {
    for (kind, style) in DROP_KINDS {
        let more: &'static str = if style == 3 { "CBS_DROPDOWNLIST, more" } else { "CBS_DROPDOWN, more" };
        let _ = kind;
        let ctx = context();
        let mut program = program(&ctx);
        let mut r = Replay::new(&mut program, more, style);
        let (combo, list) = (r.combo, r.list);
        let held = ["WM_COMMAND", "WM_LBUTTONDOWN", "WM_CAPTURECHANGED", "WM_SHOWWINDOW", "01ae", "01af"];
        let captured = |r: &Replay<'_, '_>| ctx.shared.borrow().gui.window(ctx.shared.borrow().gui.capture).map_or(r.combo, |w| w.hwnd);
        r.step("WM_LBUTTONDOWN at 140,10 sent to the combo box, then WM_MOUSEMOVE at 140,20 with the button", &POINTER, |r| {
            r.at(combo, WM_LBUTTONDOWN, 1, combo, (140, 10));
            r.at(combo, user::WM_MOUSEMOVE, 1, combo, (140, 20));
        });
        r.step("WM_MOUSEMOVE over the third item sent to the combo box, with the button", &held, |r| r.at(combo, user::WM_MOUSEMOVE, 1, list, (20, 2 * 16 + 3)));
        r.step("WM_MOUSEMOVE over the second item sent to the window with the capture, with the button", &held, |r| {
            let to = captured(r);
            r.at(to, user::WM_MOUSEMOVE, 1, list, (20, 16 + 3));
        });
        r.step("WM_LBUTTONUP there sent to the window with the capture", &CHOICE, |r| {
            let to = captured(r);
            r.at(to, user::WM_LBUTTONUP, 0, list, (20, 16 + 3));
        });
        r.step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONDOWN at 300,100 of the window sent to the list", &POINTER, |r| {
            r.show(true);
            r.at(list, WM_LBUTTONDOWN, 1, TOP, (300, 100));
        });
        r.step("CB_SHOWDROPDOWN TRUE, then WM_LBUTTONDOWN at 140,10 of the combo box sent to the list", &POINTER, |r| {
            r.show(true);
            r.at(list, WM_LBUTTONDOWN, 1, combo, (140, 10));
        });
        r.step("WM_LBUTTONUP there sent to the window with the capture, else the combo box", &POINTER, |r| r.at(combo, user::WM_LBUTTONUP, 0, combo, (140, 10)));
        r.step("WM_LBUTTONDOWN at 140,10 sent to the combo box, WM_LBUTTONUP, then WM_LBUTTONDOWN there sent to the combo box again", &POINTER, |r| {
            r.at(combo, WM_LBUTTONDOWN, 1, combo, (140, 10));
            let to = captured(r);
            r.at(to, user::WM_LBUTTONUP, 0, combo, (140, 10));
            r.at(combo, WM_LBUTTONDOWN, 1, combo, (140, 10));
        });
        // (Windows' combo closes the list twice over here, hearing its
        // list as it does: CBN_SELENDOK and 0x01AF come twice. Once
        // here; what follows is the same.)
        r.program.log.clear();
        r.show(true);
        r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 2 * 16 + 3));
        r.key(0x0D);
        let step = "CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the third item, then WM_KEYDOWN VK_RETURN posted to the focus window, translated and dispatched";
        let mut windows = windows_got_in(DROP, more, step, &["WM_COMMAND", "01af", "WM_SHOWWINDOW"]);
        windows.retain(|line| !line.starts_with("the combo box:"));
        let twice = windows.iter().position(|line| line.ends_with("code 9")).unwrap();
        assert_eq!(windows[twice..twice + 4], ["the window: WM_COMMAND id 40 code 9", "the list: 01af 1", "the window: WM_COMMAND id 40 code 9", "the list: 01af 1"]);
        windows.drain(twice..twice + 2);
        let mut here = got(r.program, &["WM_COMMAND", "01af", "WM_SHOWWINDOW"]);
        here.retain(|line| !line.starts_with("the combo box:"));
        assert_eq!(here, windows, "{more}: {step}");
        assert!(r.state().contains("dropped 0, the capture is none") && r.state().contains("CB_GETCURSEL 2, LB_GETCURSEL 2") && r.state().contains("the text \"third\""), "{more}: {}", r.state());
        r.step("CB_SHOWDROPDOWN TRUE, then WM_KEYDOWN VK_UP posted", &KEY, |r| {
            r.show(true);
            r.key(0x26);
        });
        r.step("WM_KEYDOWN VK_ESCAPE posted", &KEY, |r| r.key(0x1B));
        r.step("CB_SHOWDROPDOWN TRUE, then WM_CHAR 0x1b sent to the focus window", &KEY, |r| {
            r.show(true);
            let keys = r.keys();
            send(&ctx, r.program, keys, WM_CHAR, 0x1B, 0);
        });
        r.step("CB_SHOWDROPDOWN TRUE, then WM_CHAR 0x0d sent to the focus window", &KEY, |r| {
            r.show(true);
            let keys = r.keys();
            send(&ctx, r.program, keys, WM_CHAR, 0x0D, 0);
        });
        r.step("CB_SHOWDROPDOWN TRUE, WM_MOUSEMOVE over the first item, then WM_KEYDOWN VK_ESCAPE posted", &KEY, |r| {
            r.show(true);
            r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 3));
            r.key(0x1B);
        });
        r.step("CB_SHOWDROPDOWN TRUE, then ReleaseCapture", &[&CHOICE[..], &["WM_CAPTURECHANGED"]].concat(), |r| {
            r.show(true);
            r.at(list, user::WM_MOUSEMOVE, 0, list, (20, 2 * 16 + 3));
            r.capture(0);
        });
    }
}

/// Where the list drops and how high, as the second probe's "where the
/// list drops" lines say: under the field, as high as its items, at
/// most the rows the combo was made with room for (all the room with
/// CBS_NOINTEGRALHEIGHT, which its list has as LBS_NOINTEGRALHEIGHT),
/// that room's rows when it is empty; over the field, its bottom at the
/// combo's top, when the screen has no room below; no row for a combo
/// made no higher than its field (#938).
#[test]
fn a_list_drops_where_and_as_high_as_on_windows() {
    let line = |ctx: &ApiContext, program: &mut Program<'_>, what: &str, style: u32, made: i32, count: usize| {
        let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 150, width: 150, height: made, parent: TOP, menu: 41, wide: true, ..Default::default() };
        let combo = user::create_window(ctx, program, params);
        let list = ctx.shared.borrow().gui.window(combo).unwrap().control.combo_list;
        for _ in 0..count {
            send_text(program, combo, 0x0143, 0, "item");
        }
        send(ctx, program, combo, 0x014F, 1, 0);
        let said = describe(ctx, list, combo);
        let field = |name: &str| said.split(", ").find_map(|part| part.strip_prefix(name)).unwrap().to_string();
        let top = user::window_screen_origin(&ctx.shared.borrow().gui, combo).1;
        let line = format!(
            "  {what}, made {made} high (24 now), {count} items: the list at {}, client {}, style {}, rows of 16, the combo box's top at {top} of a screen 768 high",
            field("at ").replace(" of the combo box's window", " of the combo box"),
            field("client "),
            field("style "),
        );
        user::destroy_window(ctx, program, combo);
        line
    };
    let ctx = context();
    let mut program = program(&ctx);
    let lines = section_of(DROP, "where the list drops");
    let (plain, whole) = ("CBS_DROPDOWNLIST", "CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT");
    for (what, style, made, count) in [(plain, 3, 120, 3), (plain, 3, 45, 3), (plain, 3, 120, 40), (plain, 3, 120, 0), (whole, 3 | 0x400, 120, 3), (whole, 3 | 0x400, 120, 40), (plain, 3, 24, 3), (plain, 3, 24, 40), (plain, 3, 30, 3)] {
        let here = line(&ctx, &mut program, what, style, made, count);
        assert!(lines.iter().any(|line| *line == here), "{here}");
    }
    // The window at the foot of the screen.
    ctx.shared.borrow_mut().gui.window_mut(TOP).unwrap().y = 768 - 200;
    let lines = section_of(DROP, "the window at 100,568");
    for count in [3, 40] {
        let here = line(&ctx, &mut program, plain, 3, 120, count);
        assert!(lines.iter().any(|line| *line == here), "{here}");
    }
    assert_eq!([combo_drop_height(0, 3, 16, true, None), combo_drop_height(6, 40, 16, true, None), combo_drop_height(21, 3, 16, true, None), combo_drop_height(96, 40, 16, false, None)], [2, 2, 18, 96]);
    assert_eq!([combo_drop_height(0, 3, 16, true, Some(30)), combo_drop_height(0, 40, 16, true, Some(30)), combo_drop_height(96, 0, 16, true, Some(30)), combo_drop_height(96, 40, 16, false, Some(30))], [50, 482, 82, 96]);
}

/// #938: how high the list drops without comctl32 6 and with it (a
/// themed program), as user940.c's "how high the list drops" lines say
/// for four kinds of combo made 24, 30, 45 and 120 high with 0, 3 and 40
/// items: CB_GETMINVISIBLE, CB_GETDROPPEDCONTROLRECT, where the list is
/// and its client area; then CB_SETMINVISIBLE 1, 5 and 50 (a list too
/// high for either side of the combo starts at the top of the screen).
#[test]
fn a_list_drops_as_high_as_with_comctl32_5_and_6() {
    const V6: &str = include_str!("../testdata/user940-v6-windows.txt");
    for (data, themed) in [(USER940, false), (V6, true)] {
        let lines: Vec<&str> = data.lines().skip_while(|line| *line != " how high the list drops:").skip(1).take_while(|line| line.starts_with("  ")).collect();
        let ctx = context();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut program = program(&ctx);
        let rect = |program: &mut Program<'_>, combo: u32| {
            send(&ctx, program, combo, 0x0152, 0, BUFFER);
            let r: Vec<i32> = (0..4).map(|i| program.memory.read_u32(BUFFER + 4 * i).unwrap() as i32).collect();
            let (x, y) = user::window_screen_origin(&ctx.shared.borrow().gui, combo);
            (r[0] - x, r[1] - y, r[2] - x, r[3] - y)
        };
        let list_at = |combo: u32, list: u32| {
            let shared = ctx.shared.borrow();
            let (cx, cy) = user::window_screen_origin(&shared.gui, combo);
            let (lx, ly) = user::window_screen_origin(&shared.gui, list);
            let w = shared.gui.window(list).unwrap();
            let (cw, ch) = client_size(w);
            (format!("{} {} {} {}", lx - cx, ly - cy, lx - cx + w.width, ly - cy + w.height), format!("{cw} x {ch}"))
        };
        let mut checked = 0;
        for (kind, style) in [("CBS_DROPDOWNLIST", 3), ("CBS_DROPDOWN", 2), ("CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT", 3 | 0x400), ("CBS_DROPDOWNLIST | WS_VSCROLL", 3 | user::WS_VSCROLL)] {
            for made in [24, 30, 45, 120] {
                for count in [0, 3, 40] {
                    if style != 3 && made != 24 && made != 120 {
                        continue;
                    }
                    let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 150, width: 150, height: made, parent: TOP, menu: 40, wide: true, ..Default::default() };
                    let combo = user::create_window(&ctx, &mut program, params);
                    let list = ctx.shared.borrow().gui.window(combo).unwrap().control.combo_list;
                    for i in 0..count {
                        send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
                    }
                    let min_visible = send(&ctx, &mut program, combo, 0x1702, 0, 0);
                    let dropped = rect(&mut program, combo);
                    send(&ctx, &mut program, combo, 0x014F, 1, 0);
                    let (at, client) = list_at(combo, list);
                    let here = format!(
                        "  {kind}, made {made} high, {count} items: CB_GETMINVISIBLE {min_visible}, CB_GETDROPPEDCONTROLRECT {} {} {} {}; the list at {at} of the combo box, client {client}, rows of 16",
                        dropped.0, dropped.1, dropped.2, dropped.3
                    );
                    assert!(lines.contains(&here.as_str()), "themed {themed}: {here}");
                    checked += 1;
                    send(&ctx, &mut program, combo, 0x014F, 0, 0);
                    user::destroy_window(&ctx, &mut program, combo);
                }
            }
        }
        for made in [24, 120] {
            for rows in [1, 5, 50] {
                let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, x: 10, y: 150, width: 150, height: made, parent: TOP, menu: 40, wide: true, ..Default::default() };
                let combo = user::create_window(&ctx, &mut program, params);
                let list = ctx.shared.borrow().gui.window(combo).unwrap().control.combo_list;
                for i in 0..40 {
                    send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
                }
                let set = send(&ctx, &mut program, combo, 0x1701, rows, 0);
                send(&ctx, &mut program, combo, 0x014F, 1, 0);
                let (at, _) = list_at(combo, list);
                let here = format!("  CBS_DROPDOWNLIST, made {made} high, 40 items, CB_SETMINVISIBLE {rows} returned {set}, CB_GETMINVISIBLE {}: the list at {at} of the combo box", send(&ctx, &mut program, combo, 0x1702, 0, 0));
                assert!(lines.contains(&here.as_str()), "themed {themed}: {here}");
                checked += 1;
                send(&ctx, &mut program, combo, 0x014F, 0, 0);
                user::destroy_window(&ctx, &mut program, combo);
            }
        }
        assert_eq!(checked, lines.len(), "every line");
    }
}

/// An owner-drawn combo's list is an owner-drawn list box of the same
/// kind, with LBS_HASSTRINGS as the combo has CBS_HASSTRINGS, as the
/// second probe's "the list's style" lines say.
#[test]
fn an_owner_drawn_combo_boxs_list_is_owner_drawn_too() {
    for (kind, style) in [
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 3 | 0x10 | 0x200),
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED", 3 | 0x10),
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS", 3 | 0x20 | 0x200),
        ("CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 2 | 0x10 | 0x200),
    ] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, _, list) = combo(&mut program, style);
        let said = describe(&ctx, list, combo);
        let list_style = said.split(", ").find_map(|part| part.strip_prefix("style ")).unwrap();
        let combo_style = user::full_style(ctx.shared.borrow().gui.window(combo).unwrap());
        let line = format!("  the list's style {list_style}, the combo box's {combo_style:08x}");
        assert!(section_of(DROP, kind).iter().any(|l| *l == line), "{kind}: {line}");
    }
}

/// scripts/windows-oracle/user940.c's output (Windows Server 2025, run
/// 50496517569): #938, #939, #941 and the rest of #940's probe.
pub(super) const USER940: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/user940-windows.txt");

/// #939: a list box's caret, as user940.c's "the caret" lines say. A
/// single-selection list moves its caret with LB_SETCARETINDEX only
/// while nothing is selected, and LB_SETCURSEL -1 leaves it where the
/// selection was; LB_SETSEL answers LB_ERR there. A list of several
/// selected moves its caret (LB_GETCURSEL says it), and answers
/// LB_SETCURSEL with LB_ERR. A combo box's list is a single-selection
/// list: its LB_SETCARETINDEX moves the caret once its edit was typed
/// in (LB_SETCURSEL -1).
#[test]
fn a_list_boxs_caret_is_as_on_windows() {
    let lines: Vec<&str> = USER940.lines().skip_while(|line| *line != " the caret (#939):").skip(1).take_while(|line| line.starts_with("  ")).collect();
    let ctx = context();
    let mut program = program(&ctx);
    for (name, style) in [("LBS_NOTIFY", 1), ("LBS_NOTIFY | LBS_EXTENDEDSEL", 1 | 0x800), ("LBS_NOTIFY | LBS_MULTIPLESEL", 1 | 0x8)] {
        let params = CreateParams { class: "ListBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 200, y: 10, width: 150, height: 100, parent: TOP, menu: 41, wide: true, ..Default::default() };
        let list = user::create_window(&ctx, &mut program, params);
        for _ in 0..5 {
            send_text(&mut program, list, 0x0180, 0, "x");
        }
        let mut lb = |msg: u32, wparam: u32, lparam: u32| send(&ctx, &mut program, list, msg, wparam, lparam) as i32;
        let mut here = vec![format!("  a list box ({name}), 5 items:")];
        let (cur, caret) = (lb(0x0188, 0, 0), lb(0x019F, 0, 0));
        here.push(format!("   at first: LB_GETCURSEL {cur}, LB_GETCARETINDEX {caret}"));
        let r = lb(0x019E, 2, 0);
        let (cur, caret, sel) = (lb(0x0188, 0, 0), lb(0x019F, 0, 0), lb(0x0187, 2, 0));
        here.push(format!("   LB_SETCARETINDEX 2 returns {r}: LB_GETCURSEL {cur}, LB_GETCARETINDEX {caret}, LB_GETSEL 2 {sel}"));
        for (what, msg, wparam, lparam) in [("LB_SETCURSEL 1", 0x0186, 1, 0), ("LB_SETSEL TRUE 3", 0x0185, 1, 3), ("LB_SETCARETINDEX 4", 0x019E, 4, 0)] {
            let r = lb(msg, wparam, lparam);
            let (cur, caret) = (lb(0x0188, 0, 0), lb(0x019F, 0, 0));
            here.push(format!("   {what} returns {r}: LB_GETCURSEL {cur}, LB_GETCARETINDEX {caret}"));
        }
        let r = lb(0x019E, 9, 0);
        let caret = lb(0x019F, 0, 0);
        here.push(format!("   LB_SETCARETINDEX 9 returns {r}: LB_GETCARETINDEX {caret}"));
        let r = lb(0x0186, u32::MAX, 0);
        let (cur, caret) = (lb(0x0188, 0, 0), lb(0x019F, 0, 0));
        here.push(format!("   LB_SETCURSEL -1 returns {r}: LB_GETCURSEL {cur}, LB_GETCARETINDEX {caret}"));
        let at = lines.iter().position(|line| *line == here[0]).unwrap();
        assert_eq!(here, lines[at..at + here.len()], "{name}");
    }
    // The combo box's list, its edit typed in.
    let (combo, edit, list) = combo(&mut program, 2);
    for item in ["first", "second", "third"] {
        send_text(&mut program, combo, 0x0143, 0, item);
    }
    send(&ctx, &mut program, combo, 0x014E, 1, 0);
    send(&ctx, &mut program, edit, WM_CHAR, u32::from(b'z'), 1);
    let state = |program: &mut Program<'_>| (send(&ctx, program, combo, 0x0147, 0, 0) as i32, send(&ctx, program, list, 0x019F, 0, 0) as i32);
    assert_eq!(state(&mut program), (-1, 0));
    assert!(lines.contains(&"   so: dropped 0, CB_GETCURSEL -1, LB_GETCARETINDEX 0, LB_GETTOPINDEX 0, the list visible 0 at -110 -226 40 -144 of the combo box, client 148 x 80, GetCapture none, focus none"));
    assert_eq!(send(&ctx, &mut program, list, 0x019E, 2, 0), 0);
    assert!(lines.contains(&"   LB_GETCURSEL -1; LB_SETCARETINDEX 2 to the list returns 0:"));
    assert_eq!(state(&mut program), (-1, 2), "CB_GETCURSEL -1, LB_GETCARETINDEX 2");
}

/// #941: an owner-drawn combo box asks its parent WM_MEASUREITEM as it
/// is made: its field (item -1, 18 high in the System font), then a
/// fixed one its rows (16), a variable one each item as it is added; it
/// is as high as the parent says. user940.c's lines (the parent leaves
/// what it is given).
#[test]
fn an_owner_drawn_combo_box_asks_its_parent_how_high_it_is() {
    let lines: Vec<&str> = USER940.lines().skip_while(|line| *line != " owner-drawn (the parent leaves the height it is given):").skip(1).take_while(|line| line.starts_with("  ")).collect();
    let ctx = context();
    let mut program = program(&ctx);
    let mut here = Vec::new();
    for (name, style, items) in [("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS made:", 3 | 0x10 | 0x200, 0), ("CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS made, two items added:", 3 | 0x20 | 0x200, 2)] {
        here.push(format!("  {name}"));
        program.log.clear();
        let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 150, width: 150, height: 120, parent: TOP, menu: 40, wide: true, ..Default::default() };
        let combo = user::create_window(&ctx, &mut program, params);
        for i in 0..items {
            send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
        }
        here.extend(program.log.drain(..).filter(|line| line.contains("WM_MEASUREITEM")).map(|line| format!("  {line}")));
        let (field, rows) = (send(&ctx, &mut program, combo, 0x0154, u32::MAX, 0), send(&ctx, &mut program, combo, 0x0154, 0, 0));
        here.push(format!("   CB_GETITEMHEIGHT -1 {field}, 0 {rows}"));
    }
    assert_eq!(here, lines);
}

/// #941: the wheel, as user940.c's "the wheel" lines say: over a closed
/// combo each notch is its Down key (sent to its edit, or to itself),
/// which chooses the next item; a dropped combo hands the wheel to its
/// list, which neither scrolls nor chooses.
#[test]
fn the_wheel_over_a_combo_box_is_as_on_windows() {
    let lines: Vec<&str> = USER940.lines().skip_while(|line| *line != " the wheel (WM_MOUSEWHEEL -120 sent):").skip(1).take_while(|line| line.starts_with("  ")).collect();
    for (kind, style) in [("CBS_DROPDOWNLIST", 3), ("CBS_DROPDOWN", 2)] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, list) = combo(&mut program, style);
        for i in 0..40 {
            send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
        }
        send(&ctx, &mut program, combo, 0x014E, 0, 0);
        set_focus(&ctx, &mut program, combo);
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        let state = |program: &mut Program<'_>| (send(&ctx, program, combo, 0x0157, 0, 0), send(&ctx, program, combo, 0x0147, 0, 0) as i32, send(&ctx, program, list, 0x018E, 0, 0) as i32);
        let windows = |step: &str| {
            let at = lines.iter().position(|line| *line == format!("  {kind}, made 120 high, 40 items, CB_SETCURSEL 0:")).unwrap();
            let rest = &lines[at + 1..];
            let at = rest.iter().position(|line| line.starts_with(&format!("   {step}"))).unwrap_or_else(|| panic!("{kind}: {step}"));
            let so = rest[at + 1..].iter().find(|line| line.starts_with("   so: ")).unwrap();
            let number = |name: &str| so.split(name).nth(1).unwrap().split(',').next().unwrap().trim().parse::<i32>().unwrap();
            (number("dropped ") as u32, number("CB_GETCURSEL "), number("LB_GETTOPINDEX "))
        };
        let wheel = |program: &mut Program<'_>, to: u32, delta: i16| {
            send(&ctx, program, to, 0x020A, u32::from(delta as u16) << 16, 0);
        };
        let _ = edit;
        for (step, to, delta, times) in [
            ("closed, to the focus window", focus, -120, 1),
            ("closed, to the combo box", combo, -120, 1),
            ("CB_SHOWDROPDOWN TRUE", 0, 0, 0),
            ("dropped, to the focus window (", focus, -120, 1),
            ("dropped, to the focus window, +120", focus, 120, 1),
            ("dropped, to the combo box", combo, -120, 1),
            ("dropped, to the list:", list, -120, 1),
            ("dropped, to the list, three times", list, -120, 3),
        ] {
            if times == 0 {
                send(&ctx, &mut program, combo, 0x014F, 1, 0);
            }
            for _ in 0..times {
                wheel(&mut program, to, delta);
            }
            assert_eq!(state(&mut program), windows(step), "{kind}: {step}");
        }
    }
}

/// #998: the wheel turned with a combo's list dropped (the list has the
/// mouse captured) goes to the window under the pointer, as user940.c's
/// "dropped, typed" lines say: over the list the list's, over the field
/// the combo's (a CBS_DROPDOWN's edit's, which passes it on), over the
/// dialog elsewhere the dialog's; the list stays dropped.
#[test]
fn the_wheel_typed_over_a_dropped_combo_goes_under_the_pointer() {
    let lines: Vec<&str> = USER940.lines().skip_while(|line| *line != " the wheel (WM_MOUSEWHEEL -120 sent):").skip(1).take_while(|line| line.starts_with("  ")).collect();
    for (kind, style) in [("CBS_DROPDOWNLIST", 3), ("CBS_DROPDOWN", 2)] {
        let ctx = context();
        let mut program = program(&ctx);
        let (combo, edit, list) = combo(&mut program, style);
        for i in 0..40 {
            send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
        }
        send(&ctx, &mut program, combo, 0x014F, 1, 0);
        assert_eq!(ctx.shared.borrow().gui.capture, list, "{kind}: the dropped list has the mouse");
        let at = lines.iter().position(|line| *line == format!("  {kind}, made 120 high, 40 items, CB_SETCURSEL 0:")).unwrap();
        let section = &lines[at + 1..];
        for (step, x, y) in [("over the list at 130,294", 130, 294), ("over the field at 130,260", 130, 260), ("over the window at 450,120", 450, 120)] {
            let heading = section.iter().position(|line| *line == format!("   dropped, typed: the wheel -120 with the pointer {step}:")).unwrap_or_else(|| panic!("{kind}: {step}"));
            // The first window Windows names is the one the wheel went to.
            let first = section[heading + 1].trim().split(':').next().unwrap();
            let expected = match first {
                "the list" => list,
                "the combo box" => combo,
                "the edit" => edit,
                "the window" => TOP,
                other => panic!("{other}"),
            };
            ctx.shared.borrow_mut().gui.queue.clear();
            assert!(user::route_input(&ctx, &mut program, crate::win32::RawInput::Wheel { x, y, delta: -120, horizontal: false }), "{kind}: {step}");
            let to = ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| (m.hwnd, m.message));
            assert_eq!(to, Some((expected, 0x020A)), "{kind}: {step}: {first}");
            assert_eq!(send(&ctx, &mut program, combo, 0x0157, 0, 0), 1, "{kind}: still dropped");
        }
    }
}

/// user940.c's `994` run (Windows Server 2025, run 50504955567), and its
/// `995` run in a program with comctl32 6 (the same lines).
const USER994: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/user940-994-windows.txt");
const USER995_V6: &str = include_str!("../testdata/user940-995-v6-windows.txt");

/// #995: what a program asks of a combo box's list, as user940.c's "995
/// the list window" lines say: a drop-down's is a WS_CHILD of the
/// desktop, owned by nothing, its own root, topmost while dropped; a
/// CBS_SIMPLE one's a child of the combo box. (The lines' WindowFromPoint
/// and the window above it are the desktop's.)
#[test]
fn a_combo_boxs_list_is_a_child_of_the_desktop() {
    for oracle in [USER994, USER995_V6] {
        let lines: Vec<&str> = oracle.lines().skip_while(|line| !line.starts_with("995 the list window")).skip(1).take_while(|line| line.starts_with("  ")).collect();
        assert!(!lines.is_empty());
        for (kind, style) in [("CBS_DROPDOWNLIST", 3), ("CBS_DROPDOWN", 2), ("CBS_SIMPLE", 1)] {
            let ctx = context();
            let mut program = program(&ctx);
            let (combo, _, list) = combo(&mut program, style);
            let at = lines.iter().position(|line| *line == format!("  {kind}:")).unwrap();
            for line in lines[at + 1..].iter().take_while(|line| line.starts_with("   ")) {
                let state = line.trim().split(':').next().unwrap();
                if state == "dropped" {
                    send(&ctx, &mut program, combo, 0x014F, 1, 0);
                }
                let mut call = |name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
                let named = |hwnd: u32| match hwnd {
                    0 => "none".to_string(),
                    user::DESKTOP_HWND => "the desktop".into(),
                    TOP => "the window".into(),
                    h if h == combo => "the combo box".into(),
                    h if h == list => "the list".into(),
                    h => format!("{h:#x}"),
                };
                let parent = named(call("GetParent", &[list]));
                let (ga_parent, ga_root, ga_rootowner) = (named(call("GetAncestor", &[list, 1])), named(call("GetAncestor", &[list, 2])), named(call("GetAncestor", &[list, 3])));
                let owner = named(call("GetWindow", &[list, 4]));
                let hwnd_parent = named(call("GetWindowLongA", &[list, (-8i32) as u32]));
                let (in_top, in_combo) = (call("IsChild", &[TOP, list]), call("IsChild", &[combo, list]));
                let (style, ex) = (call("GetWindowLongA", &[list, (-16i32) as u32]), call("GetWindowLongA", &[list, (-20i32) as u32]));
                let visible = call("IsWindowVisible", &[list]);
                let ours = format!("{state}: GetParent {parent}, GetAncestor GA_PARENT {ga_parent}, GA_ROOT {ga_root}, GA_ROOTOWNER {ga_rootowner}, GW_OWNER {owner}, GWLP_HWNDPARENT {hwnd_parent}, IsChild(the window) {in_top}, IsChild(the combo box) {in_combo}, style {style:08x} ex {ex:08x}, visible {visible}");
                assert_eq!(ours, line.trim().split(';').next().unwrap(), "{kind}");
                // EnumWindows finds a drop-down's, EnumChildWindows(the
                // window) a CBS_SIMPLE one's; GetLastActivePopup(the
                // window) is not the dropped list.
                let (top_level, child) = {
                    let gui = &ctx.shared.borrow().gui;
                    let top_level = gui.window(list).is_some_and(|w| w.style & WS_CHILD == 0);
                    (top_level, user::is_descendant(gui, list, TOP))
                };
                if line.contains("EnumWindows finds it") {
                    assert!(top_level && !child, "{kind}: {state}");
                } else {
                    assert!(line.contains("EnumChildWindows(the window) finds it") && child, "{kind}: {state}");
                }
                assert_eq!(call("GetLastActivePopup", &[TOP]), TOP, "{kind}: {state}");
            }
        }
    }
}

/// #997: a variable owner-drawn combo box and list box keep each item's
/// height, as user940.c's "997" lines say: each item added is measured
/// (by its place: an item inserted at 1 is item 1), CB_GETITEMHEIGHT and
/// LB_GETITEMHEIGHT give each item's (LB_ERR past them), the rows stack
/// from the top item (above it, negative), LB_ITEMFROMPOINT walks them,
/// CB_SETITEMHEIGHT sets one item's; the dropped list is as high as the
/// items would be at the first one's height.
#[test]
fn a_variable_owner_drawn_list_keeps_each_items_height() {
    let lines: Vec<&str> = USER994.lines().skip_while(|line| !line.starts_with("997 ")).skip(1).take_while(|line| line.starts_with("  ")).collect();
    let ctx = context();
    let mut program = program(&ctx);
    program.vary = true;
    let mut here = Vec::new();
    let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3 | 0x20 | 0x200, x: 10, y: 150, width: 150, height: 120, parent: TOP, menu: 40, wide: true, ..Default::default() };
    let combo = user::create_window(&ctx, &mut program, params);
    let list = ctx.shared.borrow().gui.window(combo).map(|w| w.control.combo_list).unwrap();
    for i in 0..4 {
        send_text(&mut program, combo, 0x0143, 0, &format!("item {i:02}"));
    }
    here.extend(program.log.drain(..).filter(|line| line.contains("WM_MEASUREITEM")).map(|line| format!("  {line}")));
    here.push("  CB_INSERTSTRING 1:".into());
    send_text(&mut program, combo, 0x014A, 1, "inserted");
    here.extend(program.log.drain(..).filter(|line| line.contains("WM_MEASUREITEM")).map(|line| format!("  {line}")));
    program.vary = false;
    let mut line = format!("   CB_GETITEMHEIGHT -1 {}", send(&ctx, &mut program, combo, 0x0154, u32::MAX, 0) as i32);
    for i in 0..6 {
        line += &format!(", {i} {}", send(&ctx, &mut program, combo, 0x0154, i, 0) as i32);
    }
    here.push(line);
    let mut line = "   LB_GETITEMHEIGHT of the list".to_string();
    for i in 0..6 {
        line += &format!(", {i} {}", send(&ctx, &mut program, list, 0x01A1, i, 0) as i32);
    }
    here.push(line);
    let rect = |program: &mut Program<'_>, i: u32| {
        let got = send(&ctx, program, list, 0x0198, i, BUFFER) as i32;
        if got == -1 {
            return (true, "0 0 0 0".to_string());
        }
        let r: Vec<i32> = (0..4).map(|k| program.memory.read_u32(BUFFER + 4 * k).unwrap() as i32).collect();
        (false, format!("{} {} {} {}", r[0], r[1], r[2], r[3]))
    };
    for pass in 0..2 {
        if pass == 1 {
            let returned = send(&ctx, &mut program, combo, 0x0153, 2, 30) as i32;
            // (The probe's printf asked CB_GETITEMHEIGHT before
            // CB_SETITEMHEIGHT: its arguments right to left.)
            here.push(format!("  CB_SETITEMHEIGHT 2 to 30 returned {returned}, then CB_GETITEMHEIGHT 2 16, 3 22"));
            assert_eq!(send(&ctx, &mut program, combo, 0x0154, 2, 0), 30);
        }
        send(&ctx, &mut program, combo, 0x014F, 1, 0);
        let (lr, cr, (cw, ch)) = {
            let gui = &ctx.shared.borrow().gui;
            (user::window_screen_rect(gui, list), user::window_screen_rect(gui, combo), gui.window(list).map(user::client_size).unwrap())
        };
        let top = send(&ctx, &mut program, list, 0x018E, 0, 0) as i32;
        let mut line = format!("   dropped: the list at {} {} {} {} of the combo box, client {cw} x {ch}, LB_GETTOPINDEX {top}; LB_GETITEMRECT", lr.left - cr.left, lr.top - cr.top, lr.right - cr.left, lr.bottom - cr.top);
        for i in 0..6 {
            let (err, r) = rect(&mut program, i);
            line += &format!(" {i}:{}{r}", if err { " (LB_ERR) " } else { " " });
        }
        here.push(line);
        let mut line = "   LB_ITEMFROMPOINT".to_string();
        for y in [5, 15, 25, 40, 60, 75, 90] {
            line += &format!(" y {y}: {:08x}", send(&ctx, &mut program, list, 0x01A9, 0, (y << 16) | 10));
        }
        here.push(line);
        send(&ctx, &mut program, list, 0x0197, 3, 0);
        let top = send(&ctx, &mut program, list, 0x018E, 0, 0) as i32;
        let (_, three) = rect(&mut program, 3);
        let (_, one) = rect(&mut program, 1);
        here.push(format!("   LB_SETTOPINDEX 3: LB_GETTOPINDEX {top}, LB_GETITEMRECT 3 {three}, 1 {one}"));
        send(&ctx, &mut program, combo, 0x014F, 0, 0);
    }
    // A list box of its own.
    here.push("  a LISTBOX, LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT, 150 x 100, four items:".into());
    program.vary = true;
    program.log.clear();
    let params = CreateParams { class: "ListBox".into(), style: WS_CHILD | WS_VISIBLE | 0x20 | 0x40 | 0x100, x: 200, y: 10, width: 150, height: 100, parent: TOP, menu: 41, wide: true, ..Default::default() };
    let lb = user::create_window(&ctx, &mut program, params);
    for _ in 0..4 {
        send_text(&mut program, lb, 0x0180, 0, "x");
    }
    here.extend(program.log.drain(..).filter(|line| line.contains("WM_MEASUREITEM")).map(|line| format!("  {line}")));
    let mut line = "   LB_GETITEMHEIGHT".to_string();
    for i in 0..4 {
        line += &format!(" {i} {}", send(&ctx, &mut program, lb, 0x01A1, i, 0) as i32);
    }
    line += "; LB_GETITEMRECT";
    for i in 0..4 {
        send(&ctx, &mut program, lb, 0x0198, i, BUFFER);
        let r: Vec<i32> = (0..4).map(|k| program.memory.read_u32(BUFFER + 4 * k).unwrap() as i32).collect();
        line += &format!(" {i}: {} {} {} {}", r[0], r[1], r[2], r[3]);
    }
    here.push(line);
    assert_eq!(here, lines);
}
