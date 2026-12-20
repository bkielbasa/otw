//! Tests of hooks getting their structures in their own form (#793).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

// ── #793: hooks in their own form ──

/// A module a hook for every thread is in: a DLL (USER32's handle;
/// Windows refuses the program's own EXE and what is no module, #835).
pub(super) const MODULE: u32 = 0xBFF6_0000;
const CBT_A: u32 = 0x40_5000;
const CBT_W: u32 = 0x40_5100;
const CWP_A: u32 = 0x40_5200;
const CWP_W: u32 = 0x40_5300;
const RET_A: u32 = 0x40_5400;
const RET_W: u32 = 0x40_5500;
/// A Unicode window procedure (its text is read as UTF-16).
const WIDE_PROC: u32 = 0x40_5600;
const OTHER_THREADS: u32 = 0x40_5600;
/// The window procedure of the class `hooked_class` registers.
const WINDOW: u32 = 0x40_5700;

/// A class "OtwHooked" whose procedure is the program's (`WINDOW`).
fn hooked_class(ctx: &ApiContext) {
    ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "OtwHooked".into(), wndproc: WINDOW, ..Default::default() });
}

/// What a hook or window procedure was handed.
#[derive(Clone, Debug, PartialEq)]
struct Handed {
    to: u32,
    /// A hook's code or a procedure's message.
    code: u32,
    wparam: u32,
    /// The text it read: a CBT_CREATEWND's window name, a CWPSTRUCT's
    /// WM_SETTEXT text (UTF-16 for a W hook, else the bytes).
    text: Vec<u16>,
    /// HCBT_CREATEWND's class name; a CWP hook's message; a
    /// CWPRETSTRUCT's lResult; HCBT_ACTIVATE's window active now.
    more: Vec<u16>,
    lparam: u32,
}

/// Memory whose guest calls play hooks (a call with three arguments)
/// and window procedures (four): each notes what it was handed;
/// a hook refuses the CBT codes in `refuse`, unhooks `unhook` when it
/// is that hook, and hands on with CallNextHookEx(0, ...) (its handle
/// is ignored inside a hook).
struct Hooked {
    memory: crate::win32::nt6::testing::Sparse,
    ctx: ApiContext,
    handed: Vec<Handed>,
    refuse: Vec<u32>,
    unhook: Option<(u32, u32)>,
}

impl Hooked {
    pub(super) fn new(ctx: &ApiContext, x64: bool) -> Self {
        let memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
        Self { memory, ctx: ctx.clone(), handed: Vec::new(), refuse: Vec::new(), unhook: None }
    }

    pub(super) fn text(&mut self, wide: bool, va: u32) -> Vec<u16> {
        if va < 0x10000 {
            Vec::new()
        } else if wide {
            read_wstr(self, va)
        } else {
            read_cstr(self, va).iter().map(|&b| u16::from(b)).collect()
        }
    }

    pub(super) fn call(&mut self, name: &'static str, args: &[u32]) -> u32 {
        let ctx = self.ctx.clone();
        dispatch_with_memory(&ctx, self, "USER32.dll", ImportName::named(name), args, 0).map(|o| o.value).unwrap_or(0)
    }

    pub(super) fn hook(&mut self, func: u32, code: u32, wparam: u32, lparam: u32) -> u64 {
        use crate::win32::x64::{View, CBTACTIVATESTRUCT, CBT_CREATEWND, CREATESTRUCT, CWPRETSTRUCT, CWPSTRUCT};
        let wide = matches!(func, CBT_W | CWP_W | RET_W);
        let (mut text, mut more) = (Vec::new(), Vec::new());
        match func {
            CBT_A | CBT_W if code == 3 => {
                let cs = View::new(self, &CBT_CREATEWND, lparam).get32(self, 0);
                let view = View::new(self, &CREATESTRUCT, cs);
                let (name, class) = (view.get32(self, 9), view.get32(self, 10));
                text = self.text(wide, name);
                more = self.text(wide, class);
            }
            CBT_A | CBT_W if code == 5 => more = vec![View::new(self, &CBTACTIVATESTRUCT, lparam).get32(self, 1) as u16],
            CWP_A | CWP_W => {
                let view = View::new(self, &CWPSTRUCT, lparam);
                let (l, msg) = (view.get32(self, 0), view.get32(self, 2));
                more = vec![msg as u16];
                if msg == WM_SETTEXT {
                    text = self.text(wide, l);
                }
            }
            RET_A | RET_W => {
                let view = View::new(self, &CWPRETSTRUCT, lparam);
                let (result, l, msg) = (view.get32(self, 0), view.get32(self, 1), view.get32(self, 3));
                more = vec![result as u16, msg as u16];
                if msg == WM_SETTEXT {
                    text = self.text(wide, l);
                }
            }
            _ => {}
        }
        self.handed.push(Handed { to: func, code, wparam, text, more, lparam });
        if let Some((hook, handle)) = self.unhook {
            if hook == func {
                assert_eq!(self.call("UnhookWindowsHookEx", &[handle]), 1);
            }
        }
        if matches!(func, CBT_A | CBT_W) && self.refuse.contains(&code) {
            return 1;
        }
        u64::from(self.call("CallNextHookEx", &[0, code, wparam, lparam]))
    }
}

impl GuestMemory for Hooked {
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        if args.len() == 3 {
            return Some(self.hook(func as u32, args[0], args[1], args[2]));
        }
        let text = if args[1] == WM_SETTEXT { self.text(func as u32 == WIDE_PROC, args[3]) } else { Vec::new() };
        self.handed.push(Handed { to: func as u32, code: args[1], wparam: args[2], text, more: Vec::new(), lparam: args[3] });
        if args[1] == 0x0112 {
            // WM_SYSCOMMAND: as DefWindowProc carries it out.
            return Some(u64::from(self.call("DefWindowProcA", &args)));
        }
        Some(1)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|value| value as u32)
    }
}

pub(super) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn bytes(text: &[u8]) -> Vec<u16> {
    text.iter().map(|&b| u16::from(b)).collect()
}

/// #793: a WH_CBT hook set with SetWindowsHookExW gets HCBT_CREATEWND's
/// CBT_CREATEWNDW: CreateWindowExW's names in UTF-16 whole,
/// CreateWindowExA's through the code page (Wine's call_hook_AtoW),
/// not the ANSI bytes OTW's CreateWindowExA works with; an ANSI hook it
/// hands on to (CallNextHookEx with the copy) gets the window's own
/// CREATESTRUCTA, the W name in its best fit (#788). In a 32-bit and a
/// 64-bit process.
#[test]
fn a_unicode_cbt_hook_gets_create_structw_names() {
    const CLASS_W: u32 = 0x2_0000;
    const TITLE_W: u32 = 0x2_1000;
    const CLASS_A: u32 = 0x2_2000;
    const TITLE_A: u32 = 0x2_3000;
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Hooked::new(&ctx, x64);
        hooked_class(&ctx);
        write_wide(&mut memory, CLASS_W, &units("OtwHooked"), true);
        write_wide(&mut memory, TITLE_W, &units("Żółw"), true);
        let _ = memory.write_bytes(CLASS_A, b"OtwHooked\0");
        let _ = memory.write_bytes(TITLE_A, b"caf\xE9\0");
        assert_ne!(memory.call("SetWindowsHookExA", &[5, CBT_A, MODULE, 0]), 0);
        assert_ne!(memory.call("SetWindowsHookExW", &[5, CBT_W, MODULE, 0]), 0);
        let hwnd = memory.call("CreateWindowExW", &[0, CLASS_W, TITLE_W, 0x8000_0000, 0, 0, 100, 20, 0, 0, 0, 0]);
        assert_ne!(hwnd, 0, "x64 {x64}: {:x?}", memory.handed);
        memory.handed.retain(|h| h.to != WINDOW);
        let seen: Vec<_> = memory.handed.iter().map(|h| (h.to, h.code, h.wparam, h.text.clone(), h.more.clone())).collect();
        assert_eq!(
            seen,
            [(CBT_W, 3, hwnd, units("Żółw"), units("OtwHooked")), (CBT_A, 3, hwnd, bytes(b"Z\xF3lw"), bytes(b"OtwHooked"))],
            "x64 {x64}: the W hook first, handing on to the ANSI one"
        );
        assert_ne!(memory.handed[0].lparam, memory.handed[1].lparam, "a CBT_CREATEWNDW copy");
        memory.handed.clear();
        let hwnd = memory.call("CreateWindowExA", &[0, CLASS_A, TITLE_A, 0x8000_0000, 0, 0, 100, 20, 0, 0, 0, 0]);
        assert_ne!(hwnd, 0);
        memory.handed.retain(|h| h.to != WINDOW);
        assert_eq!((memory.handed[0].text.clone(), memory.handed[0].more.clone()), (units("café"), units("OtwHooked")));
        assert_eq!(memory.handed[1].text, bytes(b"caf\xE9"));
        assert!(ctx.shared.borrow().gui.running_hooks.is_empty(), "none left running");
    }
}

/// #793: Windows asks a WH_CBT hook before a window is minimized or
/// maximized (HCBT_MINMAX: the window, the SW_ command), a system
/// command is carried out (HCBT_SYSCOMMAND: the SC_ command), the focus
/// moves (HCBT_SETFOCUS: the window gaining it, the one losing it),
/// a window is activated (HCBT_ACTIVATE: it, a CBTACTIVATESTRUCT with
/// the window active now) and destroyed (HCBT_DESTROYWND); a nonzero
/// answer keeps things as they are (Wine's win32u call sites).
#[test]
fn a_cbt_hook_is_asked_before_min_max_syscommand_focus_activation_and_destruction() {
    const CLASS: u32 = 0x2_2000;
    let ctx = ApiContext::default();
    let mut memory = Hooked::new(&ctx, false);
    hooked_class(&ctx);
    let _ = memory.write_bytes(CLASS, b"OtwHooked\0");
    let popup = |memory: &mut Hooked, style: u32, parent: u32| {
        memory.call("CreateWindowExA", &[0, CLASS, 0, style, 0, 0, 100, 50, parent, 0, 0, 0])
    };
    let frame = popup(&mut memory, 0x9000_0000, 0);
    let child = popup(&mut memory, 0x5000_0000, frame);
    let other = popup(&mut memory, 0x9000_0000, 0);
    assert_ne!(memory.call("SetWindowsHookExW", &[5, CBT_W, MODULE, 0]), 0);
    assert!([frame, child, other].iter().all(|&w| w != 0));
    let codes = |memory: &mut Hooked| -> Vec<(u32, u32, u32)> { memory.handed.drain(..).filter(|h| h.to == CBT_W).map(|h| (h.code, h.wparam, h.lparam)).collect() };

    // Activation, with the window active before it.
    assert_eq!(memory.call("GetActiveWindow", &[]), other);
    memory.call("SetActiveWindow", &[frame]);
    let asked = memory.handed.iter().find(|h| h.to == CBT_W && h.code == 5).cloned();
    let asked = asked.unwrap_or_else(|| panic!("HCBT_ACTIVATE: {:x?} active {:x}", memory.handed, ctx.shared.borrow().gui.active_hwnd));
    assert_eq!((asked.wparam, asked.more.clone()), (frame, vec![other as u16]));
    memory.handed.clear();
    memory.refuse = vec![5];
    memory.call("SetActiveWindow", &[other]);
    assert_eq!(memory.call("GetActiveWindow", &[]), frame, "refused");
    memory.refuse.clear();
    memory.handed.clear();

    // The focus: the window gaining it and the one losing it.
    let before = memory.call("GetFocus", &[]);
    memory.call("SetFocus", &[child]);
    assert_eq!(codes(&mut memory), [(9, child, before)]);
    memory.refuse = vec![9];
    assert_eq!(memory.call("SetFocus", &[frame]), 0);
    assert_eq!(memory.call("GetFocus", &[]), child, "refused");
    memory.refuse.clear();
    memory.handed.clear();

    // A system command, then the minimizing it asks for.
    memory.call("SendMessageA", &[frame, 0x0112, 0xF020, 0]);
    let asked: Vec<(u32, u32, u32)> = codes(&mut memory).into_iter().filter(|c| matches!(c.0, 1 | 8)).collect();
    assert_eq!(asked, [(8, 0xF020, 0), (1, frame, 6)]);
    assert_eq!(memory.call("IsIconic", &[frame]), 1);
    memory.call("ShowWindow", &[frame, 9]);
    assert_eq!(memory.call("IsIconic", &[frame]), 0);
    memory.refuse = vec![1];
    memory.call("ShowWindow", &[frame, 6]);
    assert_eq!(memory.call("IsIconic", &[frame]), 0, "HCBT_MINMAX refused");
    memory.refuse = vec![8];
    memory.call("SendMessageA", &[frame, 0x0112, 0xF020, 0]);
    assert_eq!(memory.call("IsIconic", &[frame]), 0, "HCBT_SYSCOMMAND refused");
    // Showing a window as it is asks nothing.
    memory.refuse.clear();
    memory.handed.clear();
    memory.call("ShowWindow", &[frame, 5]);
    assert!(codes(&mut memory).iter().all(|c| c.0 != 1));

    // Destruction: refused, the window stays; then for the window
    // alone, not its children.
    memory.refuse = vec![4];
    assert_eq!(memory.call("DestroyWindow", &[frame]), 0);
    assert_eq!(memory.call("IsWindow", &[frame]), 1);
    memory.refuse.clear();
    memory.handed.clear();
    assert_eq!(memory.call("DestroyWindow", &[frame]), 1);
    let destroyed: Vec<_> = codes(&mut memory).into_iter().filter(|c| c.0 == 4).collect();
    assert_eq!(destroyed, [(4, frame, 0)]);
    assert_eq!(memory.call("IsWindow", &[child]), 0);
    crate::win32::foreground::set_by_user(0, 0);
}

/// #793, #825: WH_CALLWNDPROC and WH_CALLWNDPROCRET hooks are called
/// around every message sent to a window (not one dispatched from the
/// queue), the latest first, each handing on with CallNextHookEx: a
/// CWPSTRUCT and a CWPRETSTRUCT with the result. A hook set for
/// another thread sees none. In a 32-bit and a 64-bit process. As
/// WCTOMB.EXE measured on Windows Server 2025 (10.0.26100.34034,
/// windows-oracle run 50307884638; cwp-w-settext and cwp-sent-here
/// the same on Server 2022, run 50303745427):
/// - the text is converted along the chain: a Unicode hook called
///   first gets SendMessageW's Żółw whole and the ANSI one after it
///   the best fit "Zólw" (cwp-w-first-*); an ANSI hook called first
///   gets "Zólw" and the Unicode one after it "Zólw" too, in UTF-16
///   (cwp-a-first-*); the window gets its text whole either way
///   (cwp-a-first-title);
/// - wParam is 0 for the thread's own SendMessage and 1 for a message
///   another thread sent (cwp-a-first-wparam, cwp-other-thread-wparam),
///   the opposite of Microsoft's documentation.
#[test]
fn call_wnd_proc_hooks_see_sent_messages_converted_along_the_chain() {
    const WIDE: u32 = WIDE_PROC;
    const TEXT: u32 = 0x2_0000;
    const WM_USER: u32 = 0x0400;
    for (x64, ansi_first) in [(false, true), (true, true), (false, false), (true, false)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: WIDE, ..Default::default() });
        mark_unicode(&ctx, WIDE);
        let mut memory = Hooked::new(&ctx, x64);
        let me = memory.current_thread();
        write_wide(&mut memory, TEXT, &units("Żółw"), true);
        // (The hook set last is called first.)
        let ansi = [("SetWindowsHookExA", 4, CWP_A, me), ("SetWindowsHookExA", 12, RET_A, me)];
        let wide = [("SetWindowsHookExW", 4, CWP_W, 0), ("SetWindowsHookExW", 12, RET_W, 0)];
        let (first, second) = if ansi_first { (wide, ansi) } else { (ansi, wide) };
        for (name, kind, hook, thread) in first.into_iter().chain(second) {
            assert_ne!(memory.call(name, &[kind, hook, MODULE, thread]), 0);
        }
        // A thread there is not: no hook (ERROR_INVALID_PARAMETER).
        assert_eq!(memory.call("SetWindowsHookExA", &[4, OTHER_THREADS, MODULE, 0x7FFF_FFF0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
        memory.call("SendMessageW", &[0x10, WM_SETTEXT, 0, TEXT]);
        let seen: Vec<_> = memory.handed.iter().map(|h| (h.to, h.code, h.wparam, h.text.clone(), h.more.clone())).collect();
        let (whole, fit, fit_wide) = (units("Żółw"), bytes(b"Z\xF3lw"), units("Zólw"));
        let expected = if ansi_first {
            [
                (CWP_A, 0, 0, fit.clone(), vec![WM_SETTEXT as u16]),
                (CWP_W, 0, 0, fit_wide.clone(), vec![WM_SETTEXT as u16]),
                (WIDE, WM_SETTEXT, 0, whole.clone(), vec![]),
                (RET_A, 0, 0, fit.clone(), vec![1, WM_SETTEXT as u16]),
                (RET_W, 0, 0, fit_wide.clone(), vec![1, WM_SETTEXT as u16]),
            ]
        } else {
            [
                (CWP_W, 0, 0, whole.clone(), vec![WM_SETTEXT as u16]),
                (CWP_A, 0, 0, fit.clone(), vec![WM_SETTEXT as u16]),
                (WIDE, WM_SETTEXT, 0, whole.clone(), vec![]),
                (RET_W, 0, 0, whole.clone(), vec![1, WM_SETTEXT as u16]),
                (RET_A, 0, 0, fit.clone(), vec![1, WM_SETTEXT as u16]),
            ]
        };
        assert_eq!(seen, expected, "x64 {x64}, the ANSI hooks first {ansi_first}");
        assert!(ctx.shared.borrow().gui.wide_arg.is_none(), "nothing left offered");
        // SendMessageA's text, in the code page: café to each
        // (cwp-a-first-a-sent-a, cwp-a-first-w-sent-a).
        memory.handed.clear();
        let _ = memory.write_bytes(TEXT + 0x100, b"caf\xE9\0");
        memory.call("SendMessageA", &[0x10, WM_SETTEXT, 0, TEXT + 0x100]);
        let texts: Vec<_> = memory.handed.iter().filter(|h| matches!(h.to, CWP_A | CWP_W)).map(|h| (h.to, h.text.clone())).collect();
        let (a, w) = ((CWP_A, bytes(b"caf\xE9")), (CWP_W, units("café")));
        assert_eq!(texts, if ansi_first { [a, w] } else { [w, a] }, "x64 {x64}");
        // Dispatched from the queue: the procedure alone.
        memory.handed.clear();
        let msg = 0x2_1000;
        crate::win32::x64::write_struct(&mut memory, &crate::win32::x64::MSG, msg, &[0x10, WM_USER, 0, 0]);
        memory.call("DispatchMessageA", &[msg]);
        assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [WIDE]);
        // Another thread's message being delivered: wParam 1, in
        // both hooks; the thread's own after it 0 again.
        memory.handed.clear();
        ctx.shared.borrow_mut().gui.foreign_send = me;
        memory.call("SendMessageA", &[0x10, WM_USER, 0, 0]);
        memory.call("SendMessageA", &[0x10, WM_USER + 1, 0, 0]);
        let cwp: Vec<_> = memory.handed.iter().filter(|h| matches!(h.to, CWP_A | RET_A)).map(|h| (h.to, *h.more.last().unwrap() as u32, h.wparam)).collect();
        assert_eq!(cwp, [(CWP_A, WM_USER, 1), (RET_A, WM_USER, 1), (CWP_A, WM_USER + 1, 0), (RET_A, WM_USER + 1, 0)]);
    }
}

/// #825: which hooks SetWindowsHookEx refuses, as WCTOMB.EXE measured
/// on Windows Server 2025 (10.0.26100.34034, windows-oracle runs
/// 50307884638 and 50309333321: hook-global-nomodule,
/// hooks-global-nomodule, hooks-thread-nomodule, hooks-thread-module,
/// hooks-no-such-thread) for WH_MSGFILTER, WH_KEYBOARD, WH_GETMESSAGE,
/// WH_CALLWNDPROC, WH_CBT, WH_SYSMSGFILTER, WH_MOUSE, WH_DEBUG,
/// WH_SHELL, WH_FOREGROUNDIDLE, WH_CALLWNDPROCRET, WH_KEYBOARD_LL and
/// WH_MOUSE_LL. The first run's ANSI WH_CALLWNDPROCRET hook for every
/// thread with no module was refused so (cwpret-a-settext never
/// called, on Server 2022 too).
#[test]
fn set_windows_hook_ex_refuses_what_windows_refuses() {
    const KINDS: [i32; 13] = [-1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14];
    const HOOK_NEEDS_HMOD: u32 = 1428;
    const GLOBAL_ONLY_HOOK: u32 = 1429;
    let ctx = ApiContext::default();
    let mut memory = Hooked::new(&ctx, false);
    let me = memory.current_thread();
    // Each kind's error, 0 for a hook made (and unhooked again).
    let mut errors = |module: u32, thread: u32| -> Vec<u32> {
        KINDS
            .iter()
            .map(|&kind| {
                ctx.shared.borrow_mut().last_error = 0;
                let hook = memory.call("SetWindowsHookExA", &[kind as u32, CWP_A, module, thread]);
                if hook == 0 {
                    return ctx.shared.borrow().last_error;
                }
                assert_eq!(memory.call("UnhookWindowsHookEx", &[hook]), 1, "kind {kind}");
                0
            })
            .collect()
    };
    // Every thread, no module: only the low-level ones.
    let low_level_only = [[HOOK_NEEDS_HMOD; 11].as_slice(), &[0, 0]].concat();
    assert_eq!(errors(0, 0), low_level_only);
    // This thread, with a module or none: all but the ones that are
    // for every thread only (WH_SYSMSGFILTER, the low-level ones).
    let thread_only = [0, 0, 0, 0, 0, GLOBAL_ONLY_HOOK, 0, 0, 0, 0, 0, GLOBAL_ONLY_HOOK, GLOBAL_ONLY_HOOK];
    assert_eq!(errors(0, me), thread_only);
    assert_eq!(errors(MODULE, me), thread_only);
    // A thread there is not: ERROR_INVALID_PARAMETER for each.
    assert_eq!(errors(0, 0x7FFF_FFF0), [87; 13]);
    // Every thread with a DLL's module: each (the program's own EXE
    // and other handles: `user`'s tests, #835).
    assert_eq!(errors(MODULE, 0), [0; 13]);
    assert!(ctx.shared.borrow().gui.hooks.is_empty());
    // The W function the same.
    assert_eq!(memory.call("SetWindowsHookExW", &[12, RET_W, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, HOOK_NEEDS_HMOD);
}

/// #793: a hook that unhooks itself while it runs still hands on
/// (CallNextHookEx goes on from the thread's running hook, as Windows'
/// does whatever handle it is given) and is gone once it returns;
/// unhooking it again fails. No hook: SendMessage makes no structure.
#[test]
fn a_hook_unhooked_while_it_runs_hands_on_and_is_gone_after() {
    const ANSI: u32 = 0x40_1000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
    let mut memory = Hooked::new(&ctx, false);
    assert!(!crate::win32::user::hooked(&ctx, &memory, 4));
    let wide = memory.call("SetWindowsHookExW", &[4, CWP_W, MODULE, 0]);
    let ansi = memory.call("SetWindowsHookExA", &[4, CWP_A, MODULE, 0]);
    assert!(crate::win32::user::hooked(&ctx, &memory, 4));
    memory.unhook = Some((CWP_A, ansi));
    memory.call("SendMessageA", &[0x10, 0x0400, 0, 0]);
    assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [CWP_A, CWP_W, ANSI]);
    assert!(ctx.shared.borrow().gui.hooks.iter().all(|h| h.handle != ansi), "gone");
    memory.handed.clear();
    memory.unhook = None;
    memory.call("SendMessageA", &[0x10, 0x0400, 0, 0]);
    assert_eq!(memory.handed.iter().map(|h| h.to).collect::<Vec<_>>(), [CWP_W, ANSI]);
    assert_eq!(memory.call("UnhookWindowsHookEx", &[ansi]), 0);
    assert_eq!(memory.call("UnhookWindowsHookEx", &[wide]), 1);
    assert!(!crate::win32::user::hooked(&ctx, &memory, 4));
    assert!(ctx.shared.borrow().gui.running_hooks.is_empty());
}
