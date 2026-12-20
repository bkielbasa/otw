//! What the task dialog's tests share: a program with a callback, and Windows' measured texts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

pub(super) const CALLBACK: u64 = 0x40_9000;
pub(super) const DATA: u64 = 0x1_2345_6789;

/// A program whose callback records what it is told, (code, wParam),
/// and answers TDN_BUTTON_CLICKED with S_FALSE `refuse` times.
pub(super) struct Program {
    pub(super) memory: Sparse,
    pub(super) seen: Vec<(u32, u32)>,
    pub(super) refuse: u32,
    /// Answer TDN_TIMER with S_FALSE.
    pub(super) restart: bool,
    /// TDN_HYPERLINK_CLICKED's hrefs.
    pub(super) hrefs: Vec<String>,
    /// The process, for the dialog's procedure called as a
    /// program's would be (a control's WM_NOTIFY to it).
    pub(super) ctx: Option<ApiContext>,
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
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let ctx = self.ctx.clone()?;
        if ctx.procs.get(&func).map(String::as_str) != Some("OTW_TaskDialogProc") {
            return None;
        }
        Some(u64::from(task_proc(&ctx, self, args[0] as u32, args[1] as u32, args[2] as u32, args[3] as u32)))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func != CALLBACK {
            return self.call_guest_wide(func as u32, args);
        }
        assert_eq!(args.len(), 5, "callback(hwnd, code, wParam, lParam, data)");
        assert_eq!(args[4], DATA, "lpCallbackData whole");
        self.seen.push((args[1] as u32, args[2] as u32));
        if args[1] as u32 == TDN_HYPERLINK_CLICKED {
            let bytes = self.memory.read_bytes(args[3] as u32, 200).unwrap();
            let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            self.hrefs.push(String::from_utf16_lossy(&units));
        }
        if args[1] as u32 == TDN_BUTTON_CLICKED && self.refuse > 0 {
            self.refuse -= 1;
            return Some(1);
        }
        if args[1] as u32 == TDN_TIMER && self.restart {
            return Some(1);
        }
        Some(0)
    }
}

pub(super) fn program(ptr_size: u32) -> (ApiContext, Program) {
    // OTW's procedures at addresses of their own, as a process has them.
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
    }
    let program = Program { memory: Sparse::new(ptr_size), seen: Vec::new(), refuse: 0, restart: false, hrefs: Vec::new(), ctx: Some(ctx.clone()) };
    (ctx, program)
}

pub(super) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn result(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    ctx.shared.borrow().gui.window(dialog).and_then(|w| w.dlg_result)
}

/// The guest's dialog: two buttons of its own, two radio buttons, a
/// verification box and a callback.
pub(super) fn guests() -> Config {
    Config {
        title: units("LabelsTask"),
        main: units("The main instruction"),
        content: units("The content of the dialog."),
        icon: 0xFFFD,
        buttons: vec![(100, units("The first")), (101, units("The second"))],
        default_button: 101,
        radios: vec![(200, units("One")), (201, units("Two"))],
        default_radio: 201,
        verification: units("Do not ask again"),
        callback: CALLBACK,
        data: DATA,
        ..Config::default()
    }
}

/// A text's size as Windows measured it in the task dialog's fonts
/// (`taskdlg.c`, run 50482663237: Segoe UI, the main instruction's
/// lines 21 high, the others' 15; the labels' widths as the run
/// printed them), wrapped into `room`.
pub(super) fn windows_measure(text: &[u16], main: bool, room: i32) -> (i32, i32) {
    let text = String::from_utf16_lossy(text);
    let width = match text.as_str() {
        "The main instruction" => 142,
        "The content of the dialog." | "The footer of the dialog." => 137,
        "OK" | "No" => 16,
        "Yes" => 17,
        "Retry" => 27,
        "Cancel" => 36,
        "Close" => 29,
        "A" => 8,
        "The first" => 43,
        "The firsti" => 46,
        "The firstii" => 49,
        "The firstiii" => 52,
        "The firstiiii" => 55,
        "The firstiiiii" => 58,
        "The second" => 61,
        "The firstiiiiiiiiiiii" => 79,
        "A much longer label of a button" => 169,
        "Do not ask again" => 88,
        "See details" => 55,
        "Hide details" => 62,
        "Open it" => 39,
        "Shut it" => 34,
        "One" | "Two" => 22,
        // The probe's long texts: the content four lines in 330 and
        // in 288 pixels and three in 480, the main instruction two
        // in 330, the expanded information three in 330.
        long if long.starts_with("The content of the dialog, which") => 1100,
        long if long.starts_with("A main instruction that is long") => 600,
        long if long.starts_with("The expanded information") => 900,
        other => other.len() as i32 * 6,
    };
    let lines = if room == i32::MAX { 1 } else { (width + room - 1) / room.max(1) };
    (width.min(room), lines.max(1) * if main { 21 } else { 15 })
}

pub(super) const LONG: &str = "The content of the dialog, which goes on for a while";

pub(super) const EXPANDED: &str = "The expanded information, which is long too";

/// What a message of the dialog's answers (DWLP_MSGRESULT).
pub(super) fn sent(ctx: &ApiContext, p: &mut Program, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    assert_eq!(task_proc(ctx, p, dialog, msg, wparam, lparam), 1, "{msg:#x} is the dialog's");
    controls::msg_result(ctx, dialog)
}

/// #906, as `taskdlg.c` measured (run 50482663237): the dialog's
/// styles with TDF_CAN_BE_MINIMIZED (96CA0284) and TDF_RTL_LAYOUT
/// (extended 00410101); TDF_POSITION_RELATIVE_TO_WINDOW puts it over
/// its owner's window; WM_HELP tells the callback TDN_HELP and
/// answers 0; TDM_ENABLE_BUTTON, TDM_UPDATE_ICON,
/// TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE and TDM_SET_ELEMENT_TEXT
/// answer 0, of an element there is not too; a button turned off is
/// clicked by TDM_CLICK_BUTTON all the same; TDM_SET_ELEMENT_TEXT
/// with a longer text makes the dialog as high as it needs.
/// A text's size in the task dialog's fonts as Windows measured the
/// probe's texts (`taskdlg.c` round 959, run 50496667160: "n" 9
/// pixels at 16, 7 at 12; the blank 4 and 3; lines 21 and 15),
/// broken at blanks into `room` as DrawText breaks them.
pub(super) fn round959_measure(text: &[u16], main: bool, room: i32) -> (i32, i32) {
    let known = |text: &str| -> Option<i32> {
        Some(match (text, main) {
            ("The main instruction", true) => 142,
            ("The content of the dialog.", false) => 137,
            ("The first", true) => 56,
            ("The second", true) => 78,
            ("OK", false) => 16,
            ("See details", false) => 55,
            ("Hide details", false) => 62,
            _ => return None,
        })
    };
    let width = |piece: &[u16]| -> i32 {
        let piece = String::from_utf16_lossy(piece);
        known(&piece).unwrap_or_else(|| piece.chars().map(|c| match (c, main) { ('n', true) => 9, ('n', false) => 7, (' ', true) => 4, (' ', false) => 3, (_, true) => 9, (_, false) => 7 }).sum())
    };
    let (widest, lines) = controls::wrapped_extent(&width, text, room);
    (widest, lines * if main { 21 } else { 15 })
}
