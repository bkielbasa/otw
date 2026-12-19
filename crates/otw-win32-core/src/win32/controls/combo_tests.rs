//! #861: a combo box's `ComboLBox` and `Edit` windows, held against what
//! Windows does: the MIRROR guest's "combo boxes" probe
//! (scripts/guests/mirror.c, `probe_combos`) on Windows Server 2022,
//! windows-oracle run 50367855888, kept whole in
//! testdata/combo861-windows.txt. Each test does here what the probe did
//! there (a combo box 150 x 120 at 10,150 of a frameless window at
//! 100,100, in the System font, its list and edit subclassed) and
//! compares with the probe's lines.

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
const TOP: u32 = 0x10;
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
    Program { ctx, memory: Sparse::new(4), log: Vec::new() }
}

/// The probe's combo box of `style`, its list and edit subclassed:
/// (the combo box, its edit or 0, its list).
pub(super) fn combo(program: &mut Program<'_>, style: u32) -> (u32, u32, u32) {
    let ctx = program.ctx;
    let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 150, width: 150, height: 120, parent: TOP, menu: 40, wide: true, ..Default::default() };
    let combo = user::create_window(ctx, program, params);
    assert_ne!(combo, 0);
    let (edit, list) = ctx.shared.borrow().gui.window(combo).map(|w| (w.control.combo_edit, w.control.combo_list)).unwrap();
    for (part, sub) in [(edit, EDIT_SUB), (list, LIST_SUB)] {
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
    let heading = format!(" {kind}:");
    WINDOWS.lines().skip_while(|line| *line != heading).skip(1).take_while(|line| line.starts_with("  ")).collect()
}

/// What Windows' list, edit and window got in the probe's step `step` of
/// the combo box `kind` (the lines under "   step:"), the messages
/// `kept` names only, without the wParam of those in `bare` (a handle,
/// a pointer).
pub(super) fn windows_got(kind: &str, step: &str, kept: &[&str]) -> Vec<String> {
    let heading = format!("   {step}:");
    let lines = section(kind);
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
/// selected, the edit shows it and the parent gets CBN_SELCHANGE. Typing
/// sent to the combo itself is its edit's.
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
    assert_eq!(got(&mut program, &["WM_COMMAND"]), ["the window: WM_COMMAND id 40 code 1", "the window: WM_COMMAND id 40 code 1"]);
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
