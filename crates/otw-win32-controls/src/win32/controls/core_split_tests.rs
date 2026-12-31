//! Unit tests migrated from `otw-win32-core` that exercise built-in
//! USER32 controls, dialog procedures, message boxes and `RichEdit` (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, Calls, High, Sparse};
use crate::win32::user::{
    self, create_window, def_window_proc, deliver_sent, ensure_builtin_classes, fetch_message,
    make_long, messages_for, mdi_scroll, rtl, scroll_style, scrollinfo, send, send_callbacks,
    send_message_callback, set_window_pos, show_window, window_owner, window_screen_origin,
    CreateParams, ERROR_NO_SCROLLBARS, HTVSCROLL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN,
    WM_SETTEXT, WM_VSCROLL, WS_CHILD, WS_HSCROLL, WS_POPUP, WS_VISIBLE, WS_VSCROLL,
};
use crate::win32::{
    dpi, inputhook, kobj, ApiContext, GuestClass, GuestMemory, GuestMemoryAt, GuestMessage,
    GuestWindow, LaunchOptions, RawInput, SentMessage,
};

// ── From `dpi_tests.rs` (#1773) ───────────────────────────────────────────

const FONTS_1773: &str = include_str!("../testdata/dpi1773-windows.txt");

fn fonts_1773(start: &str) -> Vec<Vec<&'static str>> {
    FONTS_1773.lines().filter(|l| l.starts_with(start)).map(|l| l.split(' ').collect()).collect()
}

#[test]
fn an_aware_program_is_told_the_stock_fonts_at_the_scale() {
    let (ctx, mut memory) = x64();
    let nt = |memory: &mut dyn GuestMemory, name: &str, args: &[u64]| crate::win32::nt::call(&ctx, memory, name, args).unwrap().wide.unwrap();
    let user_call = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let logfont = |memory: &mut dyn GuestMemory, index: u32| {
        let font = user_call(memory, "GDI32.dll", "GetStockObject", &[index]);
        assert_eq!(user_call(memory, "GDI32.dll", "GetObjectA", &[font, 60, 0x3000]), 60);
        let bytes = memory.read_bytes(0x3000, 60).unwrap();
        let at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let face: String = bytes[28..].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
        (at(0), at(4), at(16), bytes[23], bytes[27], face)
    };
    let windows: Vec<(u32, (i32, i32, i32, u8, u8, String))> = fonts_1773("stock ")
        .iter()
        .map(|p| (p[1].parse().unwrap(), (p[2].parse().unwrap(), p[3].parse().unwrap(), p[4].parse().unwrap(), p[5].parse().unwrap(), p[6].parse().unwrap(), p[7].trim_matches('"').to_string())))
        .collect();
    let line_face = |index: u32| FONTS_1773.lines().find(|l| l.starts_with(&format!("stock {index} "))).unwrap().split('"').nth(1).unwrap().to_string();
    let base = u32::from_str_radix(fonts_1773("base ")[0][1], 16).unwrap();
    let at_96 = |memory: &mut dyn GuestMemory, what: &str| {
        for (index, w) in &windows {
            let ours = logfont(memory, *index);
            assert_eq!(ours, (w.0, w.1, w.2, w.3, w.4, line_face(*index)), "{what}: stock font {index}");
        }
        assert_eq!(user_call(memory, "USER32.dll", "GetDialogBaseUnits", &[]), base, "{what}");
    };
    dpi::set_system_dpi(96);
    at_96(&mut memory, "unaware at 96");
    dpi::set_system_dpi(144);
    at_96(&mut memory, "unaware at 144");
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-1i64 as u64]), 96);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-2i64 as u64]), 144);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-4i64 as u64]), 0);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[7]), 0, "no context");
    assert_eq!(nt(&mut memory, "SetProcessDPIAware", &[]), 1);
    let fon = |file: &str| {
        let p = fonts_1773(&format!("fon {file} "))[0].clone();
        let field = |name: &str| p[p.iter().position(|w| *w == name).unwrap() + 1].parse::<i32>().unwrap();
        (field("pixheight"), field("avg"), field("base"))
    };
    let (system, fixed, oem) = (fon("8514sys.fon"), fon("8514fix.fon"), fon("8514oem.fon"));
    assert_eq!(logfont(&mut memory, 17), (-16, 0, 400, 0, 0, "MS Shell Dlg".into()), "DEFAULT_GUI_FONT at 144");
    assert_eq!(logfont(&mut memory, 13), (system.0, system.1, 700, 0, 34, "System".into()));
    assert_eq!(logfont(&mut memory, 14), (system.0, system.1, 700, 0, 34, "System".into()));
    assert_eq!(logfont(&mut memory, 16), (fixed.0, fixed.1, 400, 0, 49, "Fixedsys".into()));
    assert_eq!(logfont(&mut memory, 10), (oem.0, oem.1, 400, 255, 49, "Terminal".into()));
    assert_eq!(logfont(&mut memory, 12), windows.iter().find(|w| w.0 == 12).map(|w| (w.1 .0, w.1 .1, w.1 .2, w.1 .3, w.1 .4, line_face(12))).unwrap(), "ANSI_VAR_FONT as at 96");
    assert_eq!(user_call(&mut memory, "USER32.dll", "GetDialogBaseUnits", &[]), (system.0 as u32) << 16 | system.2 as u32, "10 x 20");
    assert_eq!(nt(&mut memory, "SetThreadDpiAwarenessContext", &[-1i64 as u64]) as u32 as i32, dpi::SYSTEM_AWARE);
    assert_eq!(user_call(&mut memory, "USER32.dll", "GetDialogBaseUnits", &[]), base);
    dpi::set_system_dpi(96);
}

// ── From `inputhook.rs` (#802) ────────────────────────────────────────────

#[derive(Default)]
struct Hooks {
    bytes: BTreeMap<u32, u8>,
    answers: BTreeMap<u32, u32>,
    answer: Option<Box<dyn Fn(u32, &[u32], &[u8]) -> Option<u32>>>,
    calls: Vec<(u32, Vec<u32>, Vec<u8>)>,
    thread: u32,
}

impl GuestMemory for Hooks {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let structure = match args.get(2) {
            Some(&at) if at > 0x1000 => self.read_bytes(at, 24).unwrap_or_default(),
            _ => Vec::new(),
        };
        let answer = self.answer.as_ref().and_then(|answer| answer(func, args, &structure));
        self.calls.push((func, args.to_vec(), structure));
        Some(answer.unwrap_or_else(|| self.answers.get(&func).copied().unwrap_or(0)))
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

impl Hooks {
    fn calls_to(&self, func: u32) -> Vec<Vec<u32>> {
        self.calls.iter().filter(|c| c.0 == func).map(|c| c.1.clone()).collect()
    }
}

const FILTER: u32 = 0x5800_4000;
const MSG: u32 = 0x10_0000;

fn hook_call(ctx: &ApiContext, memory: &mut Hooks, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
}

fn set_hook(ctx: &ApiContext, memory: &mut Hooks, kind: i32, proc_va: u32, thread: u32) -> u32 {
    hook_call(ctx, memory, "SetWindowsHookExA", &[kind as u32, proc_va, 0xBFF6_0000, thread])
}

fn with_hook_window(thread: u32) -> ApiContext {
    let ctx = ApiContext::default();
    let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, thread, ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.push(window);
    ctx
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn takes_escape(func: u32, _args: &[u32], msg: &[u8]) -> Option<u32> {
    (func == FILTER && u32_at(msg, 4) == WM_KEYDOWN && u32_at(msg, 8) == 0x1B).then_some(1)
}

#[test]
fn is_dialog_message_asks_the_message_filter_first() {
    let thread = 4120;
    let ctx = with_hook_window(thread);
    let mut memory = Hooks { thread, ..Default::default() };
    set_hook(&ctx, &mut memory, inputhook::WH_MSGFILTER, FILTER, thread);
    user::write_message(&ctx, &mut memory, MSG, GuestMessage { hwnd: 0x99, message: 0x0400, wparam: 0, lparam: 0 });
    assert_eq!(hook_call(&ctx, &mut memory, "IsDialogMessageA", &[0x10, MSG]), 0, "not the dialog's");
    assert_eq!(memory.calls_to(FILTER), vec![vec![inputhook::MSGF_DIALOGBOX, 0, MSG]]);
    memory.answers.insert(FILTER, 1);
    assert_eq!(hook_call(&ctx, &mut memory, "IsDialogMessageA", &[0x10, MSG]), 1, "the hook took it");
    assert_eq!(hook_call(&ctx, &mut memory, "IsDialogMessageA", &[0x77, MSG]), 0, "no such dialog: not asked");
    assert_eq!(memory.calls_to(FILTER).len(), 2);
}

#[test]
fn a_dialog_loop_asks_the_message_filter_first() {
    const PROC: u32 = 0x5800_6000;
    let thread = 4120;
    for taken in [true, false] {
        let ctx = with_hook_window(thread);
        ctx.shared.borrow_mut().gui.windows[0].wndproc = PROC;
        let mut memory = Hooks { thread, answer: Some(Box::new(takes_escape)), ..Default::default() };
        set_hook(&ctx, &mut memory, inputhook::WH_MSGFILTER, FILTER, thread);
        let key = GuestMessage { hwnd: 0x10, message: WM_KEYDOWN, wparam: if taken { 0x1B } else { 0x41 }, lparam: 0x0001_0001 };
        ctx.shared.borrow_mut().gui.pending_chars.push_back(GuestMessage { message: user::WM_CHAR, ..key }.into());
        super::dialog_loop_message(&ctx, &mut memory, 0x10, key);
        assert_eq!(memory.calls[0].1[0], inputhook::MSGF_DIALOGBOX);
        assert_eq!(memory.calls.iter().any(|c| c.0 == PROC), !taken, "taken {taken}");
        if taken {
            assert!(ctx.shared.borrow().gui.pending_chars.is_empty());
        }
    }
}

// ── From `slice_high_tests.rs` & `user/high_tests.rs` (#2062) ─────────────

#[test]
fn the_dialog_directory_functions_use_their_buffer_above_4_gib() {
    const HEAP: u64 = 0x8_0000_0000;
    let (ctx, _) = x64();
    let mut m = High::new();
    let call = |m: &mut High, dll: &str, name: &str, args: &[u64]| -> u64 {
        let outcome = crate::win32::x64::call(&ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).expect(name);
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let buffer = HEAP + 0x40;
    m.write_bytes_at(buffer, &[0xAA; 32]).unwrap();
    assert_eq!(call(&mut m, "USER32.dll", "DlgDirSelectExA", &[0, buffer, 16, 5]), 0);
    assert_eq!(m.read_bytes_at(buffer, 2), Some(vec![0, 0xAA]), "emptied where it is");
    let wide: Vec<u8> = "*.nothing".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(buffer, &wide).unwrap();
    assert_eq!(call(&mut m, "USER32.dll", "DlgDirListW", &[0, buffer, 0, 0, 0]), 1);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, buffer)), "*.NOTHING");
    assert!(m.low.memory.0.is_empty(), "DlgDir touched low memory");
}

#[test]
fn is_dialog_message_gives_msg_above_4_gib_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    const FILTER64: u64 = 0x40_2200;
    let (ctx, _) = x64();
    let mut m = High::new();
    m.low.result = 1;
    let user32 = |m: &mut High, name: &str, args: &[u64]| -> u64 {
        let outcome = crate::win32::x64::call(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).expect(name);
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, visible: true, width: 100, height: 100, ..Default::default() });
    let me = u64::from(m.current_thread());
    let msg = HEAP + 0x800;
    m.write_bytes_at(msg, &[0; 48]).unwrap();
    assert_ne!(user32(&mut m, "SetWindowsHookExA", &[u64::MAX, FILTER64, 0, me]), 0);
    assert_eq!(user32(&mut m, "IsDialogMessageA", &[0x20, msg]), 1);
    assert!(m.take_calls().contains(&(FILTER64, vec![0, 0, msg])));
    assert!(m.low.memory.0.is_empty());
}

// ── From `spawn_tests.rs` (#142) ──────────────────────────────────────────

#[test]
fn a_child_lent_an_empty_script_answers_its_message_box_at_once() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
    let mut memory = Sparse::new(4);
    ctx.shared.borrow_mut().gui.script = Some(VecDeque::new());
    let mut child = crate::win32::spawn::prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
    assert!(child_ctx.shared.borrow().gui.script_lent);
    assert!(!user::interactive(&child_ctx, &memory));
    assert!(!child_ctx.shared.borrow().gui.script_lent);
    assert_eq!(super::message_box(&child_ctx, &mut memory, 0, b"It looks like Firefox couldn't be installed.", b"Firefox Installer", 0x11), 1);
    let pid = ctx.shared.borrow().pid;
    kobj::with(|k| k.end(pid, 0));
}

// ── From `unicode/native_tests.rs` ────────────────────────────────────────

#[test]
fn every_dialog_wrapper_has_an_a_function() {
    for name in ["SetDlgItemTextW", "GetDlgItemTextW", "IsDialogMessageW"] {
        assert!(crate::win32::unicode::arg_count("USER32.dll", name).is_some(), "{name}");
    }
}

// ── From `x64.rs` (#1865) ─────────────────────────────────────────────────

#[test]
fn a_rich_edit_stream_callback_above_4_gib_is_called_whole_with_its_cookie() {
    const HIGH: u64 = 0x7FF6_0000_1000;
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, class: "RichEdit20W".into(), visible: true, width: 100, height: 100, ..Default::default() });
    let stream = 0x7000;
    memory.write_bytes(stream, &0x1_0000_0042u64.to_le_bytes()).unwrap();
    memory.write_bytes(stream + 12, &HIGH.to_le_bytes()).unwrap();
    memory.write_bytes(stream + 20, &0x4006_1900u32.to_le_bytes()).unwrap();
    memory.result = 1;
    super::rich_edit_proc(&ctx, &mut memory, 0x10, 0x449, 1, stream);
    let (called, args) = memory.calls.first().cloned().expect("the callback is called");
    assert_eq!(called, HIGH);
    assert_eq!((args[0], args[2]), (0x1_0000_0042, 4096));
}

#[test]
fn dialog_code_arguments_are_arguments_the_functions_have() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    for name in ["DialogBoxParamW", "CreateDialogParamW"] {
        let indices = crate::win32::x64::code_args(name, &[0; 8]);
        assert!(!indices.is_empty(), "{name}");
        let import = ImportName::ByName(name.into());
        let count = crate::win32::x64::arg_count(&ctx, "USER32.dll", &import).unwrap_or_else(|| panic!("{name} not implemented"));
        assert!(indices.iter().all(|&index| index < count), "{name}: {indices:?} of {count}");
    }
}

#[test]
fn create_dialog_parameters_reach_wm_initdialog_whole() {
    const DATA: u64 = 0x1_0000_0042;
    const DIALOG: u32 = 0x0040_9000;
    const WM_INITDIALOG: u64 = 0x110;
    let (ctx, sparse) = x64();
    let procs = [(0x7000, "OTW_SubclassProc"), (0x7100, "DefDlgProcA")];
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ctx
    };
    let mut memory = Calls::new(sparse);
    memory.result = 1;
    let template: u32 = 0x6000;
    memory.write_bytes(template, &[0u8; 32]).unwrap();
    let args = Args::new(vec![0, u64::from(template), 0, u64::from(DIALOG), DATA], true);
    crate::win32::x64::call(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("CreateDialogIndirectParamW".into()), &args, 0).unwrap();
    let got = memory.calls.iter().rev().find(|(at, a)| *at == u64::from(DIALOG) && a.get(1) == Some(&WM_INITDIALOG)).map(|(_, a)| a.clone()).expect("WM_INITDIALOG");
    assert_eq!(got[3], DATA);
}

// ── From `user/capture_tests.rs` (#940) ───────────────────────────────────

#[test]
fn a_held_scroll_bar_has_the_mouse() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/user940-windows.txt");
    const PROC: u32 = 0x0040_1000;
    const TOP: u32 = 0x110;
    struct Logged<'a> {
        ctx: &'a ApiContext,
        memory: Sparse,
        lines: Vec<String>,
    }
    fn who(hwnd: u32) -> String {
        match hwnd {
            0 => "none".into(),
            TOP => "the window".into(),
            other => format!("{other:#x}"),
        }
    }
    impl GuestMemory for Logged<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn has_host(&self) -> bool {
            true
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let me = who(hwnd);
            let capture = || who(self.ctx.shared.borrow().gui.capture);
            match msg {
                user::WM_CAPTURECHANGED => self.lines.push(format!("{me}: WM_CAPTURECHANGED, lParam {}, GetCapture {}", who(lparam), capture())),
                WM_VSCROLL => self.lines.push(format!("{me}: WM_VSCROLL {} from {}, GetCapture {}", wparam & 0xFFFF, if lparam != 0 { "the control" } else { "its bar" }, capture())),
                _ => {}
            }
            Some(def_window_proc(self.ctx, self, hwnd, msg, wparam, lparam))
        }
    }
    let windows_after = |heading: &str| -> Vec<String> {
        let depth = heading.len() - heading.trim_start().len();
        let mut lines = ORACLE.lines().skip_while(|line| *line != heading);
        assert!(lines.next().is_some(), "no {heading:?}");
        lines.take_while(|line| line.len() - line.trim_start().len() > depth).map(|line| line.trim().to_string()).collect()
    };
    let procs = [(0x7F00_0100, "OTW_ScrollBarProc")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: TOP, class: "Logged".into(), style: 0x00CF_0000 | WS_VSCROLL, visible: true, wndproc: PROC, x: 100, y: 100, width: 400, height: 300, scroll: [(0, 0, 0, 0), (0, 100, 0, 0)], ..Default::default() });
        shared.gui.active_hwnd = TOP;
    }
    let mut program = Logged { ctx: &ctx, memory: Sparse::new(4), lines: Vec::new() };
    let (x, y) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(TOP).unwrap();
        let (column, _, _) = rtl::scroll_bar_rects(window, scroll_style(window));
        let (wx, wy) = window_screen_origin(&shared.gui, TOP);
        let column = column.unwrap().offset(wx, wy);
        ((column.left + column.right) / 2, column.bottom - 3)
    };
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x, y, button: 0, down: false });
    def_window_proc(&ctx, &mut program, TOP, WM_NCLBUTTONDOWN, HTVSCROLL as u32, make_long(x, y));
    let windows: Vec<String> = windows_after("  (no capture) typed: a press on the bar's down arrow at 483,384, held, let go:").into_iter().filter(|line| line.contains("WM_VSCROLL") || line.contains("WM_CAPTURECHANGED")).collect();
    assert_eq!(program.lines, windows);
    let bar = create_window(&ctx, &mut program, CreateParams { class: "ScrollBar".into(), style: WS_CHILD | WS_VISIBLE | 1, x: 300, y: 120, width: 20, height: 120, parent: TOP, menu: 7, ..Default::default() });
    ctx.shared.borrow_mut().gui.window_mut(bar).unwrap().scroll[0] = (0, 100, 0, 0);
    program.lines.clear();
    send(&ctx, &mut program, bar, WM_LBUTTONDOWN, 1, make_long(10, 115));
    let control = |line: &String| line.replace(&format!("{bar:#x}"), "a ScrollBar window");
    let windows: Vec<String> = windows_after("  (no capture) typed: a press on a scroll bar control's down arrow at 418,366, held, let go:").into_iter().filter(|line| line.contains("WM_VSCROLL")).collect();
    assert_eq!(program.lines.iter().map(control).collect::<Vec<_>>(), windows);
}

// ── From `user/message_tests.rs` & `user/thread_tests.rs` ─────────────────

const PROGRESS_PROC: u32 = 0x7000_0100;
const PBM_SETPOS: u32 = 0x0402;
const PBM_GETPOS: u32 = 0x0408;
const SEND_CALLBACK: u32 = 0x0040_6000;

struct ThreadMem(BTreeMap<u32, u8>, u32, Vec<(u32, Vec<u32>)>);

impl ThreadMem {
    fn new(thread: u32) -> Self {
        Self(BTreeMap::new(), thread, Vec::new())
    }
}

impl GuestMemory for ThreadMem {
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
    fn current_thread(&self) -> u32 {
        self.1
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.2.push((func, args.to_vec()));
        Some(0)
    }
}

fn with_progress_bar(hwnd: u32, thread: u32) -> ApiContext {
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd,
        thread,
        class: "msctls_progress32".into(),
        wndproc: PROGRESS_PROC,
        width: 200,
        height: 16,
        extra: vec![0; 16],
        ..Default::default()
    });
    ctx
}

#[test]
fn send_message_callback_to_a_window_of_the_callers_thread_calls_back_at_once() {
    let hwnd = 0x2000;
    let ctx = with_progress_bar(hwnd, 1);
    let mut memory = ThreadMem::new(1);
    assert_eq!(send_message_callback(&ctx, &mut memory, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
    assert_eq!(memory.2, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0])]);
    send_message_callback(&ctx, &mut memory, true, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]);
    assert_eq!(memory.2[1], (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40]));
    assert!(ctx.shared.borrow().gui.sent.is_empty(), "nothing left to deliver");
    assert_eq!(send_message_callback(&ctx, &mut memory, false, &[0x5000, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1400);
    assert_eq!(memory.2.len(), 2);
}

#[test]
fn send_message_callback_to_another_threads_window_calls_back_on_the_senders_next_message_retrieval() {
    let hwnd = 0x2000;
    let ctx = with_progress_bar(hwnd, 2);
    let mut sender = ThreadMem::new(1);
    assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
    assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]), 1);
    assert!(sender.2.is_empty());
    assert!(!send_callbacks(&ctx, &mut sender), "not answered yet");
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 2));
    let mut receiver = ThreadMem::new(2);
    assert!(deliver_sent(&ctx, &mut receiver));
    assert!(receiver.2.is_empty());
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 1));
    assert!(send_callbacks(&ctx, &mut sender));
    assert_eq!(sender.2, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0]), (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40])]);
    assert!(ctx.shared.borrow().gui.sent.is_empty());
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 1));
}

#[test]
fn a_message_sent_from_another_process_runs_on_the_windows_thread_and_is_answered() {
    use crate::win32::xmsg::{self, Kind, Message};
    let (owner, other) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let hwnd = kobj::window_slot(owner) << kobj::HWND_SLOT_SHIFT | 0x1000;
    let receiver = with_progress_bar(hwnd, 2);
    receiver.shared.borrow_mut().pid = owner;
    kobj::with(|k| k.add_window(hwnd, owner));
    let sender = ApiContext::default();
    sender.shared.borrow_mut().pid = other;
    assert_eq!(xmsg::other_process(&sender, hwnd), Some(owner));
    assert_eq!(xmsg::other_process(&receiver, hwnd), None);
    assert_eq!(window_owner(&sender, hwnd), (owner, crate::win32::tid::first_thread(owner)));
    assert_eq!(window_owner(&receiver, hwnd), (owner, 2));
    let mk = |message, wparam| Message { id: 0, high: (0, 0), from: other, thread: 1, hwnd, message, wparam, lparam: 0, wide: false, kind: Kind::Sent, data: None };
    let id = xmsg::deliver_to(owner, mk(PBM_SETPOS, 40));
    let mut thread1 = ThreadMem::new(1);
    deliver_sent(&receiver, &mut thread1);
    assert_eq!(xmsg::take_answer(id), None);
    assert!(messages_for(&receiver.shared.borrow().gui, 0, 2));
    let mut thread2 = ThreadMem::new(2);
    assert!(deliver_sent(&receiver, &mut thread2));
    assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(0));
    let id = xmsg::deliver_to(owner, mk(PBM_GETPOS, 0));
    deliver_sent(&receiver, &mut thread2);
    assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(40));
    assert!(receiver.shared.borrow().gui.sent.is_empty() && receiver.shared.borrow().gui.remote.is_empty());
    kobj::with(|k| {
        k.end(owner, 0);
        k.end(other, 0);
    });
}

#[test]
fn the_window_thread_delivers_what_others_send() {
    let ctx = with_progress_bar(0x300, 2);
    ctx.shared.borrow_mut().gui.sent.push(SentMessage { from: 3, hwnd: 0x300, message: PBM_SETPOS, wparam: 40, whole: (40, 0, 0), ..Default::default() });
    {
        let shared = ctx.shared.borrow();
        assert!(messages_for(&shared.gui, 0, 2));
        assert!(!messages_for(&shared.gui, 0, 3));
    }
    let mut memory = ThreadMem::new(3);
    assert!(!deliver_sent(&ctx, &mut memory));
    memory.1 = 2;
    assert!(deliver_sent(&ctx, &mut memory));
    assert_eq!(super::progress_proc(&ctx, &mut memory, 0x300, PBM_GETPOS, 0, 0), 40);
    let entry = ctx.shared.borrow().gui.sent[0];
    assert!(entry.taken);
    assert_eq!(entry.result, Some(0));
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
    assert!(!deliver_sent(&ctx, &mut memory));
}

// ── From `user/modal_script_tests.rs` (#2976) ─────────────────────────────

#[test]
fn a_message_box_on_a_second_thread_is_answered_by_the_script() {
    const ENOUGH: u32 = 200;
    struct Second {
        memory: Sparse,
        turns: u32,
    }
    impl GuestMemory for Second {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn stopping(&self) -> bool {
            self.turns >= ENOUGH
        }
        fn park_thread(&mut self) -> bool {
            self.turns += 1;
            true
        }
    }
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.script = Some(["w 2", "k 13", "w 1000"].into_iter().map(String::from).collect());
    }
    let mut memory = Second { memory: Sparse::new(4), turns: 0 };
    let answer = crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("MessageBoxA".into()), &[0, 0, 0, 0], 0).unwrap().value;
    assert_eq!(answer, 1, "IDOK");
    assert!(memory.turns < ENOUGH, "answered, not stopped");
}

// ── From `user/scroll_tests.rs` (#2012) ───────────────────────────────────

const WINDOWS_BARS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bars2012-windows.txt");
const SCROLL_CLASS: &str = "OtwScrollTest";
const SCROLL_INFO: u64 = 0x5000;
const SCROLL_HIGH_INFO: u64 = 0x9_0000_5000;
const SCROLL_MARK: u32 = 0x1234;
const SCROLL_UNTOUCHED: u32 = 0x5a5a_5a5a;

struct ScrollProg<'a> {
    ctx: &'a ApiContext,
    m: High,
    ptr_size: u32,
}

impl GuestMemory for ScrollProg<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.ptr_size
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let ctx = self.ctx;
        if func != 0x40_9000 {
            Some(crate::win32::user::call_wndproc(ctx, self, func, args[0], args[1], args[2], args[3]))
        } else {
            Some(def_window_proc(ctx, self, args[0], args[1], args[2], args[3]))
        }
    }
}

impl<'a> ScrollProg<'a> {
    fn new(ctx: &'a ApiContext, ptr_size: u32) -> Self {
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        Self { ctx, m: High::new(), ptr_size }
    }

    fn make(&mut self, class: &str, style: u32, parent: u32) -> u32 {
        create_window(self.ctx, self, CreateParams { class: class.into(), style, x: 10, y: 10, width: 200, height: 150, parent, ..Default::default() })
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (i32, u32) {
        let wide = self.ptr_size == 8;
        self.ctx.set_thread_error(self, wide, SCROLL_MARK);
        let outcome = SystemCalls::call(self.ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap();
        (outcome.value as i32, self.ctx.shared.borrow().last_error)
    }

    fn write_info(&mut self, at: u64, fields: [u32; 7]) {
        for (i, v) in fields.into_iter().enumerate() {
            self.write_u32_at(at + 4 * i as u64, v).unwrap();
        }
    }

    fn read_outs(&mut self, at: u64) -> [i32; 5] {
        core::array::from_fn(|i| self.read_u32_at(at + 8 + 4 * i as u64).unwrap() as i32)
    }

    fn bars(&mut self, info: u64, hwnd: u32) -> String {
        let window = self.ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        let shown = |style: u32, letter: char| if window.style & style != 0 { letter } else { '-' };
        let mut line = format!("style {}{}", shown(WS_HSCROLL, 'H'), shown(WS_VSCROLL, 'V'));
        for (bar, name) in [(0u64, "horz"), (1, "vert")] {
            self.write_info(info, [28, 0x17, 0, 0, 0, 0, 0]);
            line += &match self.call("GetScrollInfo", &[u64::from(hwnd), bar, info]) {
                (0, error) => format!(" | {name} none {error}"),
                _ => {
                    let [min, max, page, pos, track] = self.read_outs(info);
                    format!(" | {name} {min}..{max} page {page} pos {pos} track {track}")
                }
            };
            let states = scrollinfo::bar_info(&window, (0, 0), if bar == 0 { 0xFFFF_FFFA } else { 0xFFFF_FFFB }).unwrap().states;
            line += &format!(" states {}", states.map(|state| format!("{state:x}")).join(" "));
        }
        line
    }

    fn text(&mut self, text: &str) -> u32 {
        self.write_bytes(0x7000, format!("{text}\0").as_bytes()).unwrap();
        0x7000
    }
}

fn scroll_context() -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7F00_0000 + i as u32 * 0x100, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    ctx.shared.borrow_mut().gui.classes.push(GuestClass { name: SCROLL_CLASS.into(), wndproc: 0x40_9000, ..Default::default() });
    ctx
}

fn bar_sections(kind: &str) -> Vec<(&'static str, Vec<&'static str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut on = false;
    for line in WINDOWS_BARS.lines() {
        if let Some(line) = line.strip_prefix("  ") {
            if on {
                found.last_mut().unwrap().1.push(line);
            }
            continue;
        }
        on = line.starts_with(kind);
        if on {
            found.push((&line[kind.len()..], Vec::new()));
        }
    }
    found
}

#[test]
fn a_horizontal_bar_with_nothing_to_scroll_is_not_live() {
    let mut compared = 0;
    for (ptr_size, info) in [(4, SCROLL_INFO), (8, SCROLL_HIGH_INFO)] {
        for (class, kind) in [("Edit", "edit "), ("ListBox", "list ")] {
            for (title, lines) in bar_sections(kind) {
                let ctx = scroll_context();
                let mut p = ScrollProg::new(&ctx, ptr_size);
                let top = p.make(SCROLL_CLASS, WS_POPUP, 0);
                let mut style = WS_CHILD | WS_VISIBLE | WS_HSCROLL;
                style |= if title.starts_with("HV") { WS_VSCROLL } else { 0 };
                style |= if class == "Edit" { 0x4 } else { 0 };
                style |= if title.ends_with("auto") { 0xC0 } else { 0 };
                style |= if title.ends_with("always") { 0x1000 } else { 0 };
                let hwnd = p.make(class, style, top);
                for line in lines {
                    let (what, wanted) = line.split_once(": ").unwrap();
                    match what {
                        "two short lines" => {
                            let text = p.text("one\r\ntwo");
                            send(&ctx, &mut p, hwnd, WM_SETTEXT, 0, text);
                        }
                        "one item" | "41 items" => {
                            for _ in 0..if what == "one item" { 1 } else { 40 } {
                                let text = p.text("one");
                                send(&ctx, &mut p, hwnd, 0x0180, 0, text);
                            }
                        }
                        _ => {}
                    }
                    let ours = p.bars(info, hwnd);
                    let states = |line: &str| -> Vec<String> { line.split(" | ").map(|bar| bar.split_once("states").map_or(bar, |b| b.1).to_owned()).collect() };
                    assert_eq!(states(&ours), states(wanted), "{kind}{title}, {what}, {ptr_size}: {ours}");
                    if wanted.contains("horz 0..0 ") {
                        assert!(ours.contains("| horz 0..0 page 1 pos 0 track 0 "), "{kind}{title}, {what}, {ptr_size}: {ours}");
                    }
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 36);
}

#[test]
fn a_scrollbar_control_answers_sb_ctl_and_lacks_standard_scrollbars() {
    let ctx = scroll_context();
    let mut p = ScrollProg::new(&ctx, 8);
    let top = p.make(SCROLL_CLASS, WS_POPUP, 0);
    let bar = u64::from(p.make("ScrollBar", WS_CHILD | 1, top));
    p.write_info(SCROLL_HIGH_INFO, [28, 0x7, 0, 60, 10, 20, 0]);
    assert_eq!(p.call("SetScrollInfo", &[bar, 2, SCROLL_HIGH_INFO, 0]).0, 20);
    p.write_info(SCROLL_HIGH_INFO, [28, 0x17, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[bar, 2, SCROLL_HIGH_INFO]), (1, SCROLL_MARK));
    assert_eq!(p.read_outs(SCROLL_HIGH_INFO), [0, 60, 10, 20, 20]);
    for which in [0u64, 1] {
        p.write_info(SCROLL_HIGH_INFO, [28, 0x17, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[bar, which, SCROLL_HIGH_INFO]), (0, ERROR_NO_SCROLLBARS));
        assert_eq!(p.read_outs(SCROLL_HIGH_INFO), [SCROLL_UNTOUCHED as i32; 5]);
    }
}

#[test]
fn an_mdiclient_has_scroll_information_only_while_a_bar_is_needed() {
    let ctx = super::mdi_tests::context();
    let mut p = super::mdi_tests::program_with(&ctx, WS_HSCROLL | WS_VSCROLL);
    let (frame, client) = (p.frame, p.client);
    show_window(&ctx, &mut p, frame, 5);
    assert_eq!(ctx.shared.borrow().gui.window(client).unwrap().style & (WS_HSCROLL | WS_VSCROLL), 0, "styles stripped at creation");

    let ask = |p: &mut super::mdi_tests::Program, bar: u32| -> (u32, u32, [i32; 5]) {
        let info = 0x5_9000u32;
        for (i, v) in [28u32, 0x17, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED, SCROLL_UNTOUCHED].into_iter().enumerate() {
            p.write_u32(info + 4 * i as u32, v).unwrap();
        }
        p.ctx.shared.borrow_mut().last_error = 0;
        let r = crate::win32::dispatch_with_memory(p.ctx, p, "USER32.dll", &ImportName::ByName("GetScrollInfo".into()), &[client, bar, info], 0)
            .unwrap()
            .value;
        let outs = core::array::from_fn(|i| p.read_u32(info + 8 + 4 * i as u32).unwrap() as i32);
        (r, p.ctx.shared.borrow().last_error, outs)
    };
    let pump = |p: &mut super::mdi_tests::Program| {
        while let Some(m) = fetch_message(p.ctx, p, 0, mdi_scroll::WM_MDICALCCHILDSCROLL, mdi_scroll::WM_MDICALCCHILDSCROLL, true, false) {
            send(p.ctx, p, m.hwnd, m.message, m.wparam, m.lparam);
        }
    };

    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [SCROLL_UNTOUCHED as i32; 5]));
    assert_eq!(ask(&mut p, 1), (0, ERROR_NO_SCROLLBARS, [SCROLL_UNTOUCHED as i32; 5]));

    let child = p.mdi_create("A", 10, 10, 200, 150, 0, 0);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [SCROLL_UNTOUCHED as i32; 5]), "child fits: still no scroll info");

    set_window_pos(&ctx, &mut p, child, 0, 450, 10, 0, 0, 0x15);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (1, 0, [0, 82, 73, 0, 0]));
    assert_eq!(ask(&mut p, 1), (1, 0, [0, 39, 40, 0, 0]));

    set_window_pos(&ctx, &mut p, child, 0, 10, 10, 0, 0, 0x15);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [SCROLL_UNTOUCHED as i32; 5]), "neither bar needed: fails again");
    assert_eq!(ask(&mut p, 1), (0, ERROR_NO_SCROLLBARS, [SCROLL_UNTOUCHED as i32; 5]));
}

// ── From `user/text_high_tests.rs` (#2063) ────────────────────────────────

#[test]
fn message_box_indirect_reads_its_params_and_strings_above_4_gib() {
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let user32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| -> u64 {
        let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0)
            .unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let put = |m: &mut High, at: u64, bytes: &[u8]| -> u64 {
        m.write_bytes_at(at, bytes).unwrap();
        at
    };
    let params = |m: &mut High, at: u64, text: u64, caption: u64, style: u32| {
        m.write_bytes_at(at, &[0; 80]).unwrap();
        m.write_u32_at(at, 80).unwrap();
        m.write_u64_at(at + 24, text).unwrap();
        m.write_u64_at(at + 32, caption).unwrap();
        m.write_u32_at(at + 40, style).unwrap();
        at
    };
    let text = put(&mut m, HEAP + 0x100, b"Text up there\0");
    let caption = put(&mut m, HEAP + 0x200, b"Caption\0");
    let at = params(&mut m, HEAP + 0x300, text, caption, 0x84);
    let read = crate::win32::misc::message_box_params(&mut m, at, false);
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(read, (0, units("Text up there"), units("Caption"), 0x04), "MB_USERICON off");
    assert_eq!(user32(&ctx, &mut m, "MessageBoxIndirectA", &[at]), 6);
    let wide = put(&mut m, HEAP + 0x400, &[b'W', 0, 0x7C, 0x01, 0, 0]);
    let at = params(&mut m, HEAP + 0x500, wide, 0, 0x01);
    assert_eq!(crate::win32::misc::message_box_params(&mut m, at, true), (0, vec![u16::from(b'W'), 0x017C], Vec::new(), 0x01));
    assert_eq!(user32(&ctx, &mut m, "MessageBoxIndirectW", &[at]), 1);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
