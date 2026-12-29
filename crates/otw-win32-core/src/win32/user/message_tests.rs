//! Tests of messages, hooks and calls between threads and processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::{GuestWindow, SentMessage};

#[test]
fn thread_messages_wait_for_their_thread() {
    let mut gui = crate::win32::GuiState::default();
    let message = crate::win32::GuestMessage { hwnd: 0, message: 0x9000, wparam: 1, lparam: 2 };
    gui.thread_posted.push_back((1, message));
    assert!(super::messages_for(&gui, 0, 1));
    assert!(!super::messages_for(&gui, 0, 4), "another thread's loop does not get it");
}

/// Memory of a thread (`thread`) that records the guest calls made.
#[derive(Default)]
pub(super) struct HookedThread {
    pub(super) bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) calls: Vec<(u32, Vec<u32>)>,
    pub(super) thread: u32,
}
impl GuestMemory for HookedThread {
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
        self.calls.push((func, args.to_vec()));
        Some(0)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// #621: the system caret shows once ShowCaret has undone CreateCaret's
/// hiding and every HideCaret since (the desktop opens clipboard
/// history by a caret that shows); ShowCaret and HideCaret of a window
/// without it fail; DestroyCaret ends it.
#[test]
fn the_caret_shows_after_as_many_show_carets_as_hides() {
    let ctx = ApiContext::default();
    let mut memory = HookedThread::default();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    assert_eq!(call("ShowCaret", &[0x10]), 0, "no caret yet");
    assert_eq!(call("CreateCaret", &[0x10, 0, 2, 14]), 1);
    call("SetCaretPos", &[5, 6]);
    assert_eq!(ctx.shared.borrow().gui.caret, (0x10, 5, 6, 2, 14, false), "hidden until shown");
    assert_eq!(call("ShowCaret", &[0x10]), 1);
    assert!(ctx.shared.borrow().gui.caret.5);
    assert_eq!(call("ShowCaret", &[0x20]), 0, "another window's");
    call("HideCaret", &[0]);
    call("HideCaret", &[0x10]);
    call("ShowCaret", &[0x10]);
    assert!(!ctx.shared.borrow().gui.caret.5, "hidden twice, shown once");
    call("ShowCaret", &[0]);
    assert!(ctx.shared.borrow().gui.caret.5);
    assert_eq!(call("DestroyCaret", &[]), 1);
    assert_eq!(ctx.shared.borrow().gui.caret.0, 0);
    assert_eq!(call("DestroyCaret", &[]), 0);
}

/// #126: Qt's event dispatcher sets a WH_GETMESSAGE hook on its thread
/// and is woken for posted events again only from there. Each message
/// PeekMessage or GetMessage returns goes to the thread's hooks first
/// (HC_ACTION, PM_REMOVE or not, the MSG); other threads' messages do
/// not.
#[test]
fn get_message_hooks_see_their_threads_messages() {
    const HOOK: u32 = 0x5800_0ed0;
    const MSG: u32 = 0x10_0000;
    let ctx = ApiContext::default();
    fn call(ctx: &ApiContext, memory: &mut HookedThread, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0)
    }
    let mut qt = HookedThread { thread: 4120, ..Default::default() };
    let hook = call(&ctx, &mut qt, "SetWindowsHookExA", &[3, HOOK, 0, 4120]).unwrap().value;
    assert_ne!(hook, 0);
    let post = |ctx: &ApiContext, message: u32| ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage { hwnd: 0, message, wparam: 0, lparam: 0 });

    post(&ctx, 0x401);
    assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 0]).unwrap().value, 1);
    assert_eq!(qt.calls, vec![(HOOK, vec![0, 0, MSG])], "PM_NOREMOVE");
    assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
    assert_eq!(qt.calls[1], (HOOK, vec![0, 1, MSG]), "PM_REMOVE");
    assert_eq!(qt.read_u32(MSG + 4), Some(0x401), "the hook is given the message");
    // Nothing to return: no call.
    assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 0);
    assert_eq!(qt.calls.len(), 2);

    // Another thread's PeekMessage: not this hook's.
    let mut other = HookedThread { thread: 4100, ..Default::default() };
    post(&ctx, 0x402);
    assert_eq!(call(&ctx, &mut other, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
    assert!(other.calls.is_empty());

    // Unhooked: no more calls.
    assert_eq!(call(&ctx, &mut qt, "UnhookWindowsHookEx", &[hook]).unwrap().value, 1);
    post(&ctx, 0x403);
    assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
    assert_eq!(qt.calls.len(), 2);
}

/// A message GetMessage or PeekMessage(PM_REMOVE) takes gives the
/// thread its extra information, as Windows 10.0.26100 does
/// (scripts/windows-oracle/wpfuser.cpp, #460): after
/// SetMessageExtraInfo(0x55), taking a posted WM_USER or WM_KEYDOWN
/// leaves GetMessageExtraInfo 0. PM_NOREMOVE takes nothing; another
/// thread's is its own.
#[test]
fn taking_a_message_gives_the_thread_its_extra_information() {
    const MSG: u32 = 0x10_0000;
    let ctx = ApiContext::default();
    // (A 32-bit program's calls: the extra information's through the
    // shared code's 32-bit path, as its imports go.)
    fn call(ctx: &ApiContext, memory: &mut HookedThread, name: &str, args: &[u32]) -> u32 {
        crate::win32::x86::call(ctx, memory, "USER32.dll", name, args)
            .or_else(|| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0))
            .unwrap()
            .value
    }
    let mut thread = HookedThread { thread: 4120, ..Default::default() };
    let mut other = HookedThread { thread: 4100, ..Default::default() };
    assert_eq!(call(&ctx, &mut other, "SetMessageExtraInfo", &[0x77]), 0);
    for message in [0x0400, WM_KEYDOWN] {
        assert_eq!(call(&ctx, &mut thread, "SetMessageExtraInfo", &[0x55]), 0);
        ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage { hwnd: 0, message, wparam: 0, lparam: 0 });
        assert_eq!(call(&ctx, &mut thread, "PeekMessageA", &[MSG, 0, 0, 0, 0]), 1);
        assert_eq!(call(&ctx, &mut thread, "GetMessageExtraInfo", &[]), 0x55, "PM_NOREMOVE");
        assert_eq!(call(&ctx, &mut thread, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
        assert_eq!(call(&ctx, &mut thread, "GetMessageExtraInfo", &[]), 0, "{message:#x} taken");
    }
    assert_eq!(call(&ctx, &mut other, "GetMessageExtraInfo", &[]), 0x77);
}

/// #137: the mouse over a window is made a message by the window's own
/// thread, since that calls its window procedure (WM_NCHITTEST,
/// WM_SETCURSOR): another thread looking for messages leaves it. VLC's
/// threads that looked first ran Qt's window procedure for Qt's
/// windows, and Qt took each for a thread of its own (an adopted
/// QThread) in the middle of the interface's work.
#[test]
fn the_mouse_over_a_window_is_routed_by_the_windows_thread() {
    const PROC: u32 = 0x5800_1000;
    const MSG: u32 = 0x10_0000;
    let (qt, other) = (crate::win32::tid::new_thread(0x2004), crate::win32::tid::new_thread(0x2004));
    let ctx = ApiContext::default();
    let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, wndproc: PROC, thread: qt, ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.push(window);
    ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 150, y: 160 });
    let peek = |ctx: &ApiContext, memory: &mut HookedThread| dispatch(ctx, memory, &ImportName::ByName("PeekMessageA".into()), &[MSG, 0, 0, 0, 1], 0).unwrap().value;

    let mut vlc = HookedThread { thread: other, ..Default::default() };
    assert_eq!(peek(&ctx, &mut vlc), 0, "not this thread's");
    assert!(vlc.calls.is_empty(), "no window procedure ran on it");
    assert_eq!(ctx.shared.borrow().gui.input.len(), 1, "the event waits");
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, other));
    assert!(messages_for(&ctx.shared.borrow().gui, 0, qt));

    let mut gui = HookedThread { thread: qt, ..Default::default() };
    // (The test's window procedure answers HTNOWHERE: the pointer's shape
    // is asked for, and there is no mouse message, #2710.)
    assert_eq!(peek(&ctx, &mut gui), 0);
    assert!(ctx.shared.borrow().gui.input.is_empty(), "the event is taken");
    assert!(gui.calls.iter().any(|(func, args)| *func == PROC && args[1] == WM_SETCURSOR));
    assert!(gui.calls.iter().any(|(func, args)| *func == PROC && args[1] == WM_NCHITTEST), "hit-tested on the window's thread");

    // Keys go to the focus's queue: any thread may.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None });
    assert_eq!(peek(&ctx, &mut vlc), 0, "the key's message is the window's");
    assert!(ctx.shared.borrow().gui.input.is_empty());
    // A window whose thread ended: whoever looks.
    let ended = crate::win32::tid::new_thread(0x2004);
    crate::win32::tid::thread_ended(ended);
    ctx.shared.borrow_mut().gui.windows[0].thread = ended;
    ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 151, y: 160 });
    assert!(take_input_for(&ctx, other).is_some());
}

#[test]
fn a_hidden_window_placed_and_shown_is_visible_when_sized() {
    for show in [1, 5, 9, 10] {
        assert!(placement_shows_first(true, show));
        // Already shown: placed as it is.
        assert!(!placement_shows_first(false, show));
    }
    // Hidden, minimized or maximized: placed first (a maximized
    // window's size is not the placement's).
    for show in [0, 2, 3, 6, 7] {
        assert!(!placement_shows_first(true, show));
    }
}

/// Memory anywhere in the address space, as thread `.1` sees it.
#[derive(Default)]
pub(super) struct Sparse(pub(super) std::collections::BTreeMap<u32, u8>, pub(super) u32);
impl GuestMemory for Sparse {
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
}

pub(super) const PROGRESS_PROC: u32 = 0x7000_0100;
pub(super) const PBM_SETPOS: u32 = 0x0402;
pub(super) const PBM_GETPOS: u32 = 0x0408;

/// A context with a progress bar `hwnd` made by thread `thread`.
pub(super) fn with_progress_bar(hwnd: u32, thread: u32) -> ApiContext {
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

/// Thread `.1`'s memory, noting the calls into the program.
struct Calling(Sparse, Vec<(u32, Vec<u32>)>);
impl Calling {
    pub(super) fn new(thread: u32) -> Self {
        Self(Sparse(Default::default(), thread), Vec::new())
    }
}
impl GuestMemory for Calling {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn current_thread(&self) -> u32 {
        self.0.1
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.1.push((func, args.to_vec()));
        Some(0)
    }
}

pub(super) const SEND_CALLBACK: u32 = 0x0040_6000;

#[test]
fn send_message_callback_to_a_window_of_the_callers_thread_calls_back_at_once() {
    let hwnd = 0x2000;
    let ctx = with_progress_bar(hwnd, 1);
    let mut memory = Calling::new(1);
    assert_eq!(send_message_callback(&ctx, &mut memory, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
    // (hwnd, message, data, result): PBM_SETPOS answers the old position.
    assert_eq!(memory.1, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0])]);
    send_message_callback(&ctx, &mut memory, true, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]);
    assert_eq!(memory.1[1], (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40]));
    assert!(ctx.shared.borrow().gui.sent.is_empty(), "nothing left to deliver");
    // No such window: nothing sent, nothing called.
    assert_eq!(send_message_callback(&ctx, &mut memory, false, &[0x5000, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1400);
    assert_eq!(memory.1.len(), 2);
}

#[test]
fn send_message_callback_to_another_threads_window_calls_back_on_the_senders_next_message_retrieval() {
    // #309: SendMessageCallback was a stub; its callback never ran.
    let hwnd = 0x2000;
    let ctx = with_progress_bar(hwnd, 2);
    let mut sender = Calling::new(1);
    // Not waited for: the call returns before the window has it.
    assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
    assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]), 1);
    assert!(sender.1.is_empty());
    assert!(!send_callbacks(&ctx, &mut sender), "not answered yet");
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 2), "the window's thread has messages");
    // The window's thread delivers them, in order, and calls nothing.
    let mut receiver = Calling::new(2);
    assert!(deliver_sent(&ctx, &mut receiver));
    assert!(receiver.1.is_empty());
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 1), "the sender is woken for its callbacks");
    // The sender's next look for messages calls back with the results.
    assert!(send_callbacks(&ctx, &mut sender));
    assert_eq!(sender.1, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0]), (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40])]);
    assert!(ctx.shared.borrow().gui.sent.is_empty());
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 1));
}

pub(super) fn sent(from: u32, hwnd: u32, message: u32, wparam: u32) -> SentMessage {
    SentMessage { from, hwnd, message, wparam, whole: (u64::from(wparam), 0, 0), ..Default::default() }
}

/// Two processes: one with a progress bar made by its thread 2, in
/// its own range of window handles, and one that talks to it.
pub(super) fn two_processes() -> (ApiContext, ApiContext, u32) {
    let (owner, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let hwnd = crate::win32::kobj::window_slot(owner) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x1000;
    let receiver = with_progress_bar(hwnd, 2);
    receiver.shared.borrow_mut().pid = owner;
    crate::win32::kobj::with(|k| k.add_window(hwnd, owner));
    let sender = ApiContext::default();
    sender.shared.borrow_mut().pid = other;
    (receiver, sender, hwnd)
}

#[test]
fn a_message_sent_from_another_process_runs_on_the_windows_thread_and_is_answered() {
    use crate::win32::xmsg::{self, Kind, Message};
    let (receiver, sender, hwnd) = two_processes();
    let (owner, other) = (receiver.shared.borrow().pid, sender.shared.borrow().pid);
    assert_eq!(xmsg::other_process(&sender, hwnd), Some(owner));
    assert_eq!(xmsg::other_process(&receiver, hwnd), None, "its own window");
    assert_eq!(window_owner(&sender, hwnd), (owner, crate::win32::tid::first_thread(owner)), "its thread not noted: the first thread");
    assert_eq!(window_owner(&receiver, hwnd), (owner, 2));
    let send = |message, wparam| Message { id: 0, high: (0, 0), from: other, thread: 1, hwnd, message, wparam, lparam: 0, wide: false, kind: Kind::Sent, data: None };
    let id = xmsg::deliver_to(owner, send(PBM_SETPOS, 40));
    // The receiving process's thread 1 does not deliver it: the
    // window is thread 2's, which is told it has a message.
    let mut thread1 = Sparse(Default::default(), 1);
    deliver_sent(&receiver, &mut thread1);
    assert_eq!(xmsg::take_answer(id), None);
    assert!(messages_for(&receiver.shared.borrow().gui, 0, 2));
    let mut thread2 = Sparse(Default::default(), 2);
    assert!(deliver_sent(&receiver, &mut thread2));
    assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(0), "PBM_SETPOS answers the old position");
    let id = xmsg::deliver_to(owner, send(PBM_GETPOS, 0));
    deliver_sent(&receiver, &mut thread2);
    assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(40));
    assert!(receiver.shared.borrow().gui.sent.is_empty() && receiver.shared.borrow().gui.remote.is_empty());
}

#[test]
fn another_process_is_told_the_thread_that_made_a_window() {
    // Issue #111: a window made by a second thread of process B (an
    // installer's progress window, Firefox's windows): process A's
    // GetWindowThreadProcessId named B's first thread.
    let (b, a) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let maker = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    maker.shared.borrow_mut().pid = b;
    let asker = ApiContext::default();
    asker.shared.borrow_mut().pid = a;
    let first = crate::win32::tid::first_thread(b);
    let second = crate::win32::tid::new_thread(b);
    let params = |class: &str| CreateParams { class: class.into(), title: b"Progress".to_vec(), style: WS_POPUP, width: 100, height: 20, ..CreateParams::default() };
    let mut on_second = Sparse(Default::default(), second);
    let hwnd = create_window(&maker, &mut on_second, params("msctls_progress32"));
    assert_ne!(hwnd, 0);
    assert_eq!(window_owner(&asker, hwnd), (b, second), "the thread that made it");
    assert_eq!(window_owner(&maker, hwnd), (b, second), "its own process agrees");
    let mut on_first = Sparse(Default::default(), first);
    let main = create_window(&maker, &mut on_first, params("msctls_progress32"));
    assert_eq!(window_owner(&asker, main), (b, first));
    // A window whose thread was not noted: the process's first thread.
    let unnoted = crate::win32::kobj::window_slot(b) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x7FF0;
    crate::win32::kobj::with(|k| k.add_window(unnoted, b));
    assert_eq!(window_owner(&asker, unnoted), (b, first));
    crate::win32::kobj::with(|k| k.end(b, 0));
}
