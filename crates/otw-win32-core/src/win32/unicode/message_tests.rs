//! Tests of characters and text reaching ANSI and Unicode window procedures.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::hook_tests::MODULE;

/// #676: a character message reaches an ANSI window procedure in the
/// code page and a Unicode one as UTF-16, whoever gave it: the
/// keyboard's UTF-16 WM_CHAR (dispatched or sent), an ANSI program's
/// byte (SendMessageA, PostMessageA), a W caller's unit (SendMessageW).
/// A character the code page lacks is '?' to the ANSI procedure. In a
/// 32-bit and a 64-bit process.
#[test]
fn a_character_reaches_an_ansi_procedure_in_its_code_page() {
    const ANSI: u32 = 0x40_1000;
    const WIDE: u32 = 0x40_2000;
    const WM_CHAR: u32 = 0x0102;
    const WM_SYSCHAR: u32 = 0x0106;
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
        // What the window procedure got as wParam, the message sent
        // inside OTW (TranslateMessage's WM_CHAR, a SendMessageA).
        let got = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, msg: u32, wparam: u32| {
            memory.calls.clear();
            crate::win32::user::send(&ctx, memory, hwnd, msg, wparam, 1);
            let (to, args) = memory.calls.pop().expect("the procedure is called");
            assert_eq!(to, u64::from(if hwnd == 0x10 { ANSI } else { WIDE }));
            args[2] as u32
        };
        // The keyboard's right single quotation mark.
        assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x2019), 0x92, "x64 {x64}");
        assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x2019), 0x2019);
        // A letter the code page lacks: its best fit (#707), else '?'.
        assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x017C), u32::from(b'z'));
        assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x4E2D), u32::from(b'?'));
        assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x017C), 0x017C);
        // Each half of an emoji.
        assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0xD83D), u32::from(b'?'));
        assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0xD83D), 0xD83D);
        // An ANSI program's byte: as it is to an ANSI procedure, as
        // UTF-16 to a Unicode one.
        assert_eq!(got(&mut memory, 0x10, WM_CHAR, 0x92), 0x92);
        assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x92), 0x2019);
        assert_eq!(got(&mut memory, 0x14, WM_CHAR, 0x80), 0x20AC, "Windows-1252's euro (#695)");
        // Latin-1 is itself either way; WM_SYSCHAR too.
        assert_eq!(got(&mut memory, 0x10, WM_SYSCHAR, 0xE9), 0xE9);
        assert_eq!(got(&mut memory, 0x14, WM_SYSCHAR, 0xE9), 0xE9);
        assert_eq!(got(&mut memory, 0x10, WM_SYSCHAR, 0x0105), u32::from(b'a'), "ą's best fit (#707)");
        // Other messages keep their wParam.
        assert_eq!(got(&mut memory, 0x10, 0x0100, 0x2019), 0x2019, "WM_KEYDOWN");
        // A W caller's SendMessageW to the ANSI window.
        memory.calls.clear();
        dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x10, WM_CHAR, 0x2019, 1], 0).unwrap();
        assert_eq!(memory.calls.pop().unwrap().1[2], 0x92);
        memory.calls.clear();
        dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x14, WM_CHAR, 0x017C, 1], 0).unwrap();
        assert_eq!(memory.calls.pop().unwrap().1[2], 0x017C);
    }
    // DispatchMessageW of a MSG the keyboard queued (32-bit).
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
    let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
    let msg = 0x2_0000;
    for (at, value) in [(0, 0x10), (4, WM_CHAR), (8, 0x2019), (12, 1)] {
        memory.write_u32(msg + at, value).unwrap();
    }
    dispatch(&ctx, &mut memory, "USER32.dll", "DispatchMessageW", &[msg], 0).unwrap();
    assert_eq!(memory.calls.pop().unwrap().1[2], 0x92);
}

/// #691: a message loop gets a character message as Windows gives it
/// when the message is fetched: GetMessageA and PeekMessageA in the
/// code page (the keyboard's U+2019 as 0x92, a letter the code page
/// lacks as '?'), GetMessageW and PeekMessageW as UTF-16 (an ANSI
/// program's posted 0x92 as U+2019); PostMessageA's and PostMessageW's
/// characters reach either side so. Other messages keep their wParam.
/// DispatchMessageA of what GetMessageA gave still reaches an ANSI
/// procedure in the code page and a Unicode one as UTF-16. In a 32-bit
/// and a 64-bit process (their MSG layouts).
#[test]
fn a_message_loop_gets_a_character_in_the_form_of_its_get_message() {
    const ANSI: u32 = 0x40_1000;
    const WIDE: u32 = 0x40_2000;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_CHAR: u32 = 0x0102;
    const WM_DEADCHAR: u32 = 0x0103;
    const WM_SYSCHAR: u32 = 0x0106;
    const WM_SYSDEADCHAR: u32 = 0x0107;
    const MSG: u32 = 0x2_0000;
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
        let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
        };
        // A message queued (as the keyboard's TranslateMessage does),
        // then fetched: (message, wParam) as the loop got them.
        let fetch = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, msg: u32, wparam: u32, how: &str| {
            ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd, message: msg, wparam, lparam: 1 });
            let got = match how {
                "GetMessageA" | "GetMessageW" => api(memory, how, &[MSG, 0, 0, 0]),
                _ => api(memory, how, &[MSG, 0, 0, 0, 1]),
            };
            assert_eq!(got, 1, "{how}");
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
            assert_eq!(view.get32(memory, 1), msg, "{how}");
            view.get32(memory, 2)
        };
        for a in ["GetMessageA", "PeekMessageA"] {
            // The keyboard's right single quotation mark, é, ż, half an emoji.
            assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x2019, a), 0x92, "{a}, x64 {x64}");
            assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0xE9, a), 0xE9, "{a}");
            assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x017C, a), u32::from(b'z'), "{a}: ż's best fit (#707)");
            assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0xD83D, a), u32::from(b'?'), "{a}");
            // To a Unicode window's message too: the loop decides.
            assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x2019, a), 0x92, "{a}");
            for msg in [WM_DEADCHAR, WM_SYSCHAR, WM_SYSDEADCHAR] {
                assert_eq!(fetch(&mut memory, 0x10, msg, 0x2019, a), 0x92, "{a} {msg:#x}");
            }
            assert_eq!(fetch(&mut memory, 0x10, WM_KEYDOWN, 0x2019, a), 0x2019, "{a}: no character");
        }
        for w in ["GetMessageW", "PeekMessageW"] {
            assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x2019, w), 0x2019, "{w}, x64 {x64}");
            assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0x017C, w), 0x017C, "{w}");
            assert_eq!(fetch(&mut memory, 0x14, WM_CHAR, 0xD83D, w), 0xD83D, "{w}");
            // An ANSI program's byte, as UTF-16.
            assert_eq!(fetch(&mut memory, 0x10, WM_CHAR, 0x92, w), 0x2019, "{w}");
            assert_eq!(fetch(&mut memory, 0x10, WM_SYSCHAR, 0x80, w), 0x20AC, "{w}: the euro (#695)");
            assert_eq!(fetch(&mut memory, 0x10, WM_KEYDOWN, 0x92, w), 0x92, "{w}: no character");
        }
        // Posted: PostMessageA's byte to a GetMessageW loop, PostMessageW's
        // unit to a GetMessageA one; PeekMessage without PM_REMOVE
        // converts it too and leaves it as it was.
        let posted = |memory: &mut crate::win32::nt6::testing::Calls, post: &str, wparam: u32, peek: &str, get: &str| {
            assert_ne!(api(memory, post, &[0x10, WM_CHAR, wparam, 1]), 0);
            assert_eq!(api(memory, peek, &[MSG, 0, 0, 0, 0]), 1);
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
            let peeked = view.get32(memory, 2);
            assert_ne!(api(memory, get, &[MSG, 0, 0, 0]), 0);
            (peeked, view.get32(memory, 2))
        };
        assert_eq!(posted(&mut memory, "PostMessageA", 0x92, "PeekMessageW", "GetMessageW"), (0x2019, 0x2019));
        assert_eq!(posted(&mut memory, "PostMessageW", 0x2019, "PeekMessageA", "GetMessageA"), (0x92, 0x92));
        assert_eq!(posted(&mut memory, "PostMessageW", 0x017C, "PeekMessageW", "GetMessageA"), (0x017C, u32::from(b'z')));
        assert_eq!(posted(&mut memory, "PostMessageA", 0x92, "PeekMessageA", "GetMessageA"), (0x92, 0x92));
        assert!(!ctx.shared.borrow().gui.fetching_wide, "the mark does not outlive the call");
        // DispatchMessageA of what GetMessageA gave: in the code page to
        // the ANSI procedure, as UTF-16 to the Unicode one.
        for (hwnd, proc_va, expected) in [(0x10, ANSI, 0x92), (0x14, WIDE, 0x2019)] {
            fetch(&mut memory, hwnd, WM_CHAR, 0x2019, "GetMessageA");
            memory.calls.clear();
            api(&mut memory, "DispatchMessageA", &[MSG]);
            let (to, args) = memory.calls.pop().expect("the procedure is called");
            assert_eq!((to, args[2] as u32), (u64::from(proc_va), expected), "x64 {x64}");
        }
        // And DispatchMessageW of what GetMessageW gave.
        for (hwnd, proc_va, expected) in [(0x10, ANSI, 0x92), (0x14, WIDE, 0x2019)] {
            fetch(&mut memory, hwnd, WM_CHAR, 0x92, "GetMessageW");
            memory.calls.clear();
            api(&mut memory, "DispatchMessageW", &[MSG]);
            let (to, args) = memory.calls.pop().expect("the procedure is called");
            assert_eq!((to, args[2] as u32), (u64::from(proc_va), expected), "x64 {x64}");
        }
    }
}

/// CHARMSG.EXE and CHARMSG32.EXE (charmsg.c until #1048, #691) line
/// by line, without the program: "’éż" typed four times, fetched with
/// GetMessageA, GetMessageW, GetMessageA and PeekMessageW in turn and
/// dispatched with the same letter's DispatchMessage, into an ANSI
/// window (rounds 1 and 2) and a Unicode one (3 and 4); then a
/// character posted with PostMessageA fetched by GetMessageW and one
/// posted with PostMessageW fetched by PeekMessageA and dispatched to
/// the ANSI window. What the loop got in its MSG and what the window
/// procedure got, as Windows (code page 1252): ż, which the code page
/// lacks, is its best fit 'z' (#707) to the A functions and stays so
/// for a Unicode procedure reached through them.
#[test]
fn charmsg_guest_lines_typed_and_posted_characters() {
    const ANSI: u32 = 0x40_1000;
    const WIDE: u32 = 0x40_2000;
    const WM_CHAR: u32 = 0x0102;
    const MSG: u32 = 0x2_0000;
    let expected = [
        // GetMessageA, DispatchMessageA to the ANSI window.
        "1 get 92", "1 procA 92", "1 get e9", "1 procA e9", "1 get 7a", "1 procA 7a",
        // GetMessageW, DispatchMessageW to the ANSI window.
        "2 get 2019", "2 procA 92", "2 get e9", "2 procA e9", "2 get 17c", "2 procA 7a",
        // GetMessageA, DispatchMessageA to the Unicode window: what the
        // code page lacks stays its best fit.
        "3 get 92", "3 procW 2019", "3 get e9", "3 procW e9", "3 get 7a", "3 procW 7a",
        // PeekMessageW, DispatchMessageW to the Unicode window.
        "4 get 2019", "4 procW 2019", "4 get e9", "4 procW e9", "4 get 17c", "4 procW 17c",
        // Posted: PostMessageA's 0x92 to GetMessageW, PostMessageW's ż
        // to PeekMessageA (then dispatched to the ANSI window).
        "p postA-getW 2019", "p postW-peekA 7a", "p procA 7a",
    ];
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }));
        let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
        };
        let wparam = |memory: &mut crate::win32::nt6::testing::Calls| {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG);
            assert_eq!(view.get32(memory, 1), WM_CHAR);
            view.get32(memory, 2)
        };
        // DispatchMessage `letter`: what the procedure got, as the guest says it.
        let dispatched = |memory: &mut crate::win32::nt6::testing::Calls, round: &str, letter: &str| {
            memory.calls.clear();
            api(memory, &format!("DispatchMessage{letter}"), &[MSG]);
            let (to, args) = memory.calls.pop().expect("the procedure is called");
            format!("{round} proc{} {:x}", if to == u64::from(ANSI) { "A" } else { "W" }, args[2] as u32)
        };
        let mut lines = Vec::new();
        for (round, focus, get, letter) in [("1", 0x10, "GetMessageA", "A"), ("2", 0x10, "GetMessageW", "W"), ("3", 0x14, "GetMessageA", "A"), ("4", 0x14, "PeekMessageW", "W")] {
            for typed in [0x2019, 0xE9, 0x017C] {
                // As the keyboard's TranslateMessage queues it.
                ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd: focus, message: WM_CHAR, wparam: typed, lparam: 1 });
                let got = if get == "PeekMessageW" { api(&mut memory, get, &[MSG, 0, 0, 0, 1]) } else { api(&mut memory, get, &[MSG, 0, 0, 0]) };
                assert_eq!(got, 1, "{get}");
                lines.push(format!("{round} get {:x}", wparam(&mut memory)));
                lines.push(dispatched(&mut memory, round, letter));
            }
        }
        assert_ne!(api(&mut memory, "PostMessageA", &[0x14, WM_CHAR, 0x92, 0]), 0);
        assert_eq!(api(&mut memory, "GetMessageW", &[MSG, 0, 0, 0]), 1);
        lines.push(format!("p postA-getW {:x}", wparam(&mut memory)));
        assert_ne!(api(&mut memory, "PostMessageW", &[0x10, WM_CHAR, 0x17C, 0]), 0);
        assert_eq!(api(&mut memory, "PeekMessageA", &[MSG, 0, WM_CHAR, WM_CHAR, 1]), 1);
        lines.push(format!("p postW-peekA {:x}", wparam(&mut memory)));
        lines.push(dispatched(&mut memory, "p", "A"));
        assert_eq!(lines, expected, "x64 {x64}");
    }
}

#[test]
fn call_window_proc_w_passes_text_as_it_is_but_to_ansi_procedures() {
    // #461: WPF's HwndWrapper window procedure passes each message on
    // with CallWindowProcW to its managed DefWndProc stub, a procedure
    // OTW never saw installed, which passes it to DefWindowProcW's
    // address the same way. Windows calls a procedure's address with
    // the message as it is (scripts/windows-oracle/wpfuser.cpp: a
    // Unicode subclass's CallWindowProcW to DefWindowProcW's address
    // keeps "OTW WPF"); OTW gave both the text in ANSI, which the
    // second read as UTF-16, and the title became "???".
    const UNKNOWN: u32 = 0x7000;
    const ANSI_CLASS: u32 = 0x7100;
    const ANSI_WINDOW: u32 = 0x7200;
    const WIDE: u32 = 0x7300;
    // (Text above the first 64 KiB: below, lParam is no pointer.)
    const TEXT: u32 = 0x2_0000;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "AnsiClass".into(), wndproc: ANSI_CLASS, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI_WINDOW, ..Default::default() });
    }
    mark_unicode(&ctx, WIDE);
    let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
    write_wide(&mut memory, TEXT, &"OTW WPF".encode_utf16().collect::<Vec<_>>(), true);
    let mut call = |procedure: u32| {
        memory.calls.clear();
        dispatch(&ctx, &mut memory, "USER32.dll", "CallWindowProcW", &[procedure, 0x10, WM_SETTEXT, 0, TEXT], 0).unwrap();
        let (to, args) = memory.calls.pop().expect("the procedure is called");
        assert_eq!(to, u64::from(procedure));
        let lparam = args[3] as u32;
        (lparam, read_cstr(&mut memory, lparam), read_wstr(&mut memory, lparam))
    };
    for procedure in [UNKNOWN, WIDE] {
        let (lparam, _, wide) = call(procedure);
        assert_eq!(lparam, TEXT, "{procedure:#x}: the caller's text");
        assert_eq!(String::from_utf16_lossy(&wide), "OTW WPF");
    }
    for procedure in [ANSI_CLASS, ANSI_WINDOW] {
        let (lparam, ansi, _) = call(procedure);
        assert_ne!(lparam, TEXT, "{procedure:#x}: an ANSI copy");
        assert_eq!(ansi, b"OTW WPF");
    }
}

/// Memory whose guest calls note, as they happen, the ANSI text the
/// program's code is handed: a window procedure's lParam (WM_SETTEXT,
/// LB_ADDSTRING) or its CREATESTRUCT's name (WM_NCCREATE, WM_CREATE), a
/// WH_CBT hook's CBT_CREATEWND's; and answer WM_GETTEXT with `answer`.
pub(super) struct Program {
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    /// (procedure, message or hook code, text).
    pub(super) seen: Vec<(u32, u32, Vec<u8>)>,
    /// What the procedure had as `wide_arg` while it ran.
    pub(super) offered: Vec<Option<(Vec<u8>, Vec<u16>)>>,
    pub(super) answer: Vec<u8>,
    pub(super) shared: std::rc::Rc<core::cell::RefCell<crate::win32::SharedState>>,
}

impl Program {
    pub(super) fn new(ctx: &ApiContext, x64: bool) -> Self {
        let memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
        Self { memory, seen: Vec::new(), offered: Vec::new(), answer: Vec::new(), shared: ctx.shared.clone() }
    }

    pub(super) fn name(&mut self, cs: u32) -> Vec<u8> {
        let va = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CREATESTRUCT, cs).get32(&mut self.memory, 9);
        read_cstr(&mut self.memory, va)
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let func = func as u32;
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        self.offered.push(self.shared.borrow().gui.wide_arg.clone());
        if args.len() == 3 {
            // A hook: HCBT_CREATEWND's CBT_CREATEWND; let it be made.
            let cs = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CBT_CREATEWND, args[2]).get32(&mut self.memory, 0);
            let name = self.name(cs);
            self.seen.push((func, args[0], name));
            return Some(0);
        }
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        match msg {
            WM_SETTEXT | 0x0180 => {
                let text = read_cstr(&mut self.memory, lparam);
                self.seen.push((func, msg, text));
            }
            WM_NCCREATE | WM_CREATE => {
                let name = self.name(lparam);
                self.seen.push((func, msg, name));
            }
            WM_GETTEXT => {
                let mut answer = self.answer.clone();
                answer.truncate(wparam as usize - 1);
                answer.push(0);
                let _ = self.memory.write_bytes(lparam, &answer);
                return Some(answer.len() as u64 - 1);
            }
            _ => {}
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

/// #788: text a W caller gives reaches an ANSI program's window
/// procedure (a W window subclassed with SetWindowLongA, a listbox's)
/// in its best-fit form, as Windows' RtlUnicodeToMultiByteN gives it
/// (ż as 'z', ó as itself), not OTW's own '?': SetWindowTextW,
/// SendMessageW and CallWindowProcW, WM_SETTEXT and LB_ADDSTRING. What
/// it hands on unchanged still says all the W caller's text did
/// (`wide_arg`). A Unicode procedure gets the text whole. In a 32-bit
/// and a 64-bit process.
#[test]
fn a_w_callers_text_reaches_an_ansi_procedure_in_its_best_fit() {
    const ANSI: u32 = 0x40_1000;
    const WIDE: u32 = 0x40_2000;
    const LB_ADDSTRING: u32 = 0x0180;
    const TEXT: u32 = 0x2_0000;
    let zolw: Vec<u16> = "Żółw".encode_utf16().collect();
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
        }
        mark_unicode(&ctx, WIDE);
        let mut memory = Program::new(&ctx, x64);
        write_wide(&mut memory, TEXT, &zolw, true);
        dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x10, TEXT], 0).unwrap();
        assert_eq!(memory.seen.pop(), Some((ANSI, WM_SETTEXT, b"Z\xF3lw".to_vec())), "x64 {x64}");
        // What it hands on unchanged is the W caller's text whole.
        let offered = memory.offered.pop().unwrap();
        assert_eq!(offered, Some((b"Z\xF3lw".to_vec(), zolw.clone())));
        assert_eq!(ctx.shared.borrow().gui.wide_arg, None, "put back");
        for (name, args) in [
            ("SendMessageW", vec![0x10, WM_SETTEXT, 0, TEXT]),
            ("SendMessageW", vec![0x10, LB_ADDSTRING, 0, TEXT]),
            ("CallWindowProcW", vec![ANSI, 0x10, WM_SETTEXT, 0, TEXT]),
        ] {
            dispatch(&ctx, &mut memory, "USER32.dll", name, &args, 0).unwrap();
            let (to, _, text) = memory.seen.pop().expect(name);
            assert_eq!((to, text), (ANSI, b"Z\xF3lw".to_vec()), "{name} {args:x?}");
        }
        // A character neither the code page nor a best fit has: '?'.
        write_wide(&mut memory, TEXT, &"中ż".encode_utf16().collect::<Vec<_>>(), true);
        dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x10, TEXT], 0).unwrap();
        assert_eq!(memory.seen.pop().unwrap().2, b"?z");
        // A Unicode procedure: UTF-16 whole.
        write_wide(&mut memory, TEXT, &zolw, true);
        memory.seen.clear();
        dispatch(&ctx, &mut memory, "USER32.dll", "SetWindowTextW", &[0x14, TEXT], 0).unwrap();
        assert!(memory.seen.pop().is_some_and(|(to, _, _)| to == WIDE));
        // An ANSI program's own text is as it gave it.
        let _ = memory.write_bytes(TEXT, b"?\xF3lw\0");
        dispatch_with_memory(&ctx, &mut memory, "USER32.dll", ImportName::named("SetWindowTextA"), &[0x10, TEXT], 0).unwrap();
        assert_eq!(memory.seen.pop().unwrap().2, b"?\xF3lw");
    }
}

/// #788: an ANSI program's WH_CBT hook (SetWindowsHookExA) and window
/// procedure get CreateWindowExW's window name in CREATESTRUCTA in its
/// best fit (HCBT_CREATEWND, WM_NCCREATE, WM_CREATE); the window keeps
/// the name whole. In a 32-bit and a 64-bit process.
#[test]
fn an_ansi_hook_and_procedure_get_create_window_ex_ws_name_in_its_best_fit() {
    const ANSI: u32 = 0x40_1000;
    const HOOK: u32 = 0x40_3000;
    const CLASS: u32 = 0x2_0000;
    const TITLE: u32 = 0x2_1000;
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "AnsiClass".into(), wndproc: ANSI, ..Default::default() });
        let mut memory = Program::new(&ctx, x64);
        write_wide(&mut memory, CLASS, &"AnsiClass".encode_utf16().collect::<Vec<_>>(), true);
        write_wide(&mut memory, TITLE, &"Żółw".encode_utf16().collect::<Vec<_>>(), true);
        let hook = dispatch_with_memory(&ctx, &mut memory, "USER32.dll", ImportName::named("SetWindowsHookExA"), &[5, HOOK, MODULE, 0], 0).unwrap().value;
        assert_ne!(hook, 0);
        let args = [0, CLASS, TITLE, 0, 0, 0, 100, 100, 0, 0, 0, 0];
        let hwnd = dispatch(&ctx, &mut memory, "USER32.dll", "CreateWindowExW", &args, 0).unwrap().value;
        assert_ne!(hwnd, 0, "x64 {x64}");
        let seen: Vec<_> = memory.seen.iter().map(|(to, msg, text)| (*to, *msg, text.clone())).collect();
        assert_eq!(
            seen[..3],
            [(HOOK, 3, b"Z\xF3lw".to_vec()), (ANSI, WM_NCCREATE, b"Z\xF3lw".to_vec()), (ANSI, WM_CREATE, b"Z\xF3lw".to_vec())],
            "x64 {x64}"
        );
        let title = ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone());
        assert_eq!(title.as_deref(), Some("Żółw"), "kept whole");
    }
}

/// #788: an ANSI program's procedure answers WM_GETTEXT in its code
/// page: a W caller (GetWindowTextW) gets its bytes through the code
/// page, not as OTW's own text (its symbols' bytes, 0x0E-0x19).
#[test]
fn an_ansi_procedures_answer_reaches_a_w_caller_through_the_code_page() {
    const ANSI: u32 = 0x40_1000;
    const BUFFER: u32 = 0x2_0000;
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
        let mut memory = Program::new(&ctx, x64);
        memory.answer = b"Z\xF3lw \x0E".to_vec();
        let copied = dispatch(&ctx, &mut memory, "USER32.dll", "GetWindowTextW", &[0x10, BUFFER, 64], 0).unwrap().value;
        assert_eq!(copied, 6, "x64 {x64}");
        assert_eq!(String::from_utf16_lossy(&read_wstr(&mut memory, BUFFER)), "Zólw \u{0E}");
        memory.answer = b"\x92ok".to_vec();
        dispatch(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[0x10, WM_GETTEXT, 64, BUFFER], 0).unwrap();
        assert_eq!(String::from_utf16_lossy(&read_wstr(&mut memory, BUFFER)), "\u{2019}ok");
    }
}
