//! WH_KEYBOARD_LL and WH_MOUSE_LL for all of the desktop's input (#803).
//!
//! On Windows a low-level hook sees every key and mouse event of the
//! desktop, whichever program it goes to, before it goes anywhere: the
//! raw input thread sends it to the thread that set the hook (a message
//! that thread's message loop takes, as a sent message's), holds the
//! input until the hook answers, and passes it on (or, on a nonzero
//! answer, drops it for everyone). A hook that does not answer within
//! LowLevelHooksTimeout (HKCU\Control Panel\Desktop, milliseconds, at most
//! 1000) is passed over, and from Windows 7 on silently removed.
//!
//! Here the input's producer asks before the event is anyone's: the
//! bare-metal desktop before it routes an event to a program, the
//! headless runner's script before its events reach the program's input,
//! SendInput before its events are typed. It starts an [`Asking`] (None
//! without a hook of the event's kind: the input goes on at once), and
//! [`poll`]s it while the hook threads answer. The chain is one across
//! threads and processes, the most recently hooked thread first (#815):
//! the first thread gets a request its message loop takes ([`serve`],
//! from `user::deliver_sent`) and calls its own hook chain with; the
//! CallNextHookEx of its last hook asks the next thread the same way and
//! waits for its answer ([`hand_on`]), which comes back as
//! CallNextHookEx's. A hook that answers without calling it ends the
//! chain: the threads after it are not asked, and its answer is the
//! event's (nonzero: gone). Input behind a held event waits behind it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::win32::{ApiContext, GuestMemory, RawInput};

pub const WH_KEYBOARD_LL: i32 = 13;
pub const WH_MOUSE_LL: i32 = 14;

/// KBDLLHOOKSTRUCT's flags.
pub const LLKHF_EXTENDED: u32 = 0x01;
pub const LLKHF_INJECTED: u32 = 0x10;
pub const LLKHF_ALTDOWN: u32 = 0x20;
pub const LLKHF_UP: u32 = 0x80;
/// MSLLHOOKSTRUCT's.
pub const LLMHF_INJECTED: u32 = 0x01;

/// LowLevelHooksTimeout without a value, and the most Windows allows
/// (Windows 10 1709 on: a larger one is taken as 1000).
pub const DEFAULT_TIMEOUT_MS: u32 = 1000;

/// KBDLLHOOKSTRUCT (vkCode, scanCode, flags, time, dwExtraInfo).
const KBDLLHOOKSTRUCT: crate::win32::x64::Layout = {
    use crate::win32::x64::F::{D, P};
    crate::win32::x64::Layout::new(&[D, D, D, D, P])
};
/// MSLLHOOKSTRUCT (pt, mouseData, flags, time, dwExtraInfo).
const MSLLHOOKSTRUCT: crate::win32::x64::Layout = {
    use crate::win32::x64::F::{D, P};
    crate::win32::x64::Layout::new(&[D, D, D, D, D, P])
};

/// What an event carries besides itself: whether a program made it
/// (SendInput, keybd_event, mouse_event: the INJECTED flags), its time
/// (0: now) and dwExtraInfo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub injected: bool,
    pub time: u32,
    pub extra: u64,
    /// A key's scan code and whether it is of the extended set, where the
    /// producer knows them: the keyboard's keys, and what a program typed
    /// (SendInput's wScan, as it gave it, and KEYEVENTF_EXTENDEDKEY: a
    /// hook gets those, not the key's own, #840). None: those of the
    /// virtual key in the layout.
    pub key: Option<(u16, bool)>,
    /// A mouse move made relative to the pointer (SendInput's without
    /// MOUSEEVENTF_ABSOLUTE): how far. The event's own point is from the
    /// cursor as the program that made it last saw it; a desktop moves
    /// its pointer by this instead ([`place`], #831).
    pub by: Option<(i32, i32)>,
    /// GetAsyncKeyState knows the key already ([`told_ahead`]): who
    /// carries it out does not tell of it again.
    pub told: bool,
}

/// A low-level hook of a thread of some process.
#[derive(Clone, Copy, Debug)]
struct Hook {
    pid: u32,
    thread: u32,
    handle: u32,
    kind: i32,
    timeout_ms: u32,
    /// When it was set (later ones are asked first).
    order: u64,
}

/// A hook thread's call to make: its hooks of `kind` with `wparam` and
/// the structure `fields`.
#[derive(Clone, Debug)]
struct Request {
    id: u64,
    pid: u32,
    thread: u32,
    kind: i32,
    wparam: u32,
    fields: Vec<u64>,
    /// The threads after this one in the chain (#815): its last hook's
    /// CallNextHookEx asks them, in turn.
    rest: Vec<(u32, u32)>,
    /// The process asking (0: the desktop, which looks each step), woken
    /// when the answer comes, and its thread (0: the desktop's, or a
    /// thread polling from its message loop).
    asker: u32,
    asker_thread: u32,
    taken: bool,
    answer: Option<u32>,
    /// Its thread asks the threads after it (CallNextHookEx at the end
    /// of its own chain): its time is not up while it waits for them,
    /// and what it asks is kept here (a call made again after the
    /// thread came off the CPU goes on with it).
    onward: Option<Box<Asking>>,
}

#[derive(Debug, Default)]
struct Registry {
    hooks: Vec<Hook>,
    requests: Vec<Request>,
    next: u64,
    /// Alt and Ctrl as the keys asked about left them (LLKHF_ALTDOWN,
    /// WM_SYSKEYDOWN): bit 0 the left key, bit 1 the right one.
    alt: u8,
    ctrl: u8,
}

impl Registry {
    fn count(&self, kind: i32) -> usize {
        self.hooks.iter().filter(|h| h.kind == kind).count()
    }
}

static REGISTRY: std::sync::Mutex<Registry> =
    std::sync::Mutex::new(Registry { hooks: Vec::new(), requests: Vec::new(), next: 0, alt: 0, ctrl: 0 });
/// The hooks of each kind (keyboard, mouse) and the requests waiting: a
/// look without the lock (no hook: nothing to do, input goes at once).
static KEYBOARD: AtomicUsize = AtomicUsize::new(0);
static MOUSE: AtomicUsize = AtomicUsize::new(0);
static REQUESTS: AtomicUsize = AtomicUsize::new(0);
/// A desktop routes the input (bare metal): SendInput hands it its events.
static DESKTOP: AtomicBool = AtomicBool::new(false);
/// Events SendInput made for the desktop to route.
static INJECTED: std::sync::Mutex<Vec<(RawInput, Info)>> = std::sync::Mutex::new(Vec::new());

// Unit tests run side by side: each thread its own desktop.
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_REGISTRY: std::cell::RefCell<Registry> = std::cell::RefCell::new(Registry::default());
}

/// A unit test's desktop of its own, empty again when the test ends
/// (tests may share a thread).
#[cfg(test)]
pub struct TestDesktop;
#[cfg(test)]
impl TestDesktop {
    pub fn new() -> Self {
        TEST_REGISTRY.with(|r| *r.borrow_mut() = Registry::default());
        TestDesktop
    }
}
#[cfg(test)]
impl Drop for TestDesktop {
    fn drop(&mut self) {
        TEST_REGISTRY.with(|r| *r.borrow_mut() = Registry::default());
    }
}

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_REGISTRY.with(|r| f(&mut r.borrow_mut()));
    }
    let mut registry = REGISTRY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = f(&mut registry);
    KEYBOARD.store(registry.count(WH_KEYBOARD_LL), Ordering::Release);
    MOUSE.store(registry.count(WH_MOUSE_LL), Ordering::Release);
    REQUESTS.store(registry.requests.len(), Ordering::Release);
    result
}

/// Whether any thread anywhere has a low-level hook of `kind`.
pub fn active(kind: i32) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return with(|r| r.count(kind) > 0);
    }
    match kind {
        WH_KEYBOARD_LL => KEYBOARD.load(Ordering::Acquire) != 0,
        WH_MOUSE_LL => MOUSE.load(Ordering::Acquire) != 0,
        _ => false,
    }
}

/// Whether any low-level hook is set: the input's producers hold their
/// input only then (the hot path's one look).
pub fn any() -> bool {
    active(WH_KEYBOARD_LL) || active(WH_MOUSE_LL)
}

fn pending() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return with(|r| !r.requests.is_empty());
    }
    REQUESTS.load(Ordering::Acquire) != 0
}

/// The kind of hook `event` goes past, if any.
pub fn kind_of(event: &RawInput) -> Option<i32> {
    match event {
        RawInput::Key { .. } => Some(WH_KEYBOARD_LL),
        RawInput::Move { .. } | RawInput::Button { .. } | RawInput::Wheel { .. } => Some(WH_MOUSE_LL),
        RawInput::Layout { .. } => None,
    }
}

/// Whether `event` must be asked about (a hook of its kind is set).
pub fn hooked(event: &RawInput) -> bool {
    kind_of(event).is_some_and(active)
}

/// LowLevelHooksTimeout from the user's `Control Panel\Desktop` (a REG_SZ
/// or REG_DWORD of milliseconds): 1000 without one, at most 1000.
pub fn timeout_of(data: Option<&[u8]>) -> u32 {
    let value = data.and_then(|data| {
        let text: String = data.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
        match text.trim().parse::<u32>() {
            Ok(ms) => Some(ms),
            // A REG_DWORD.
            Err(_) if data.len() == 4 => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
            Err(_) => None,
        }
    });
    match value {
        Some(0) | None => DEFAULT_TIMEOUT_MS,
        Some(ms) => ms.min(DEFAULT_TIMEOUT_MS),
    }
}

/// The user's LowLevelHooksTimeout.
pub fn user_timeout() -> u32 {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return DEFAULT_TIMEOUT_MS;
    }
    let data = crate::win32::registry::query("HKEY_CURRENT_USER\\Control Panel\\Desktop", "LowLevelHooksTimeout").map(|(_, data)| data);
    timeout_of(data.as_deref())
}

/// SetWindowsHookEx(WH_KEYBOARD_LL or WH_MOUSE_LL) by `thread` of `pid`.
pub fn register(pid: u32, thread: u32, handle: u32, kind: i32, timeout_ms: u32) {
    with(|r| {
        r.next += 1;
        let order = r.next;
        r.hooks.push(Hook { pid, thread, handle, kind, timeout_ms, order });
    });
}

/// UnhookWindowsHookEx.
pub fn unregister(pid: u32, handle: u32) {
    if !any() {
        return;
    }
    with(|r| r.hooks.retain(|h| !(h.pid == pid && h.handle == handle)));
}

/// A thread ended: its hooks go (Windows removes them).
pub fn thread_ended(pid: u32, thread: u32) {
    if !any() && !pending() {
        return;
    }
    with(|r| {
        r.hooks.retain(|h| !(h.pid == pid && h.thread == thread));
        // (And what it asked the threads after it, #815.)
        r.requests.retain(|q| !(q.pid == pid && q.thread == thread && q.answer.is_none()) && !(q.asker == pid && q.asker_thread == thread));
    });
}

/// A process ended: its hooks go, and nobody waits for its answers.
pub fn process_ended(pid: u32) {
    // (And its hot keys, the keyboard's other registrations: #2438.)
    crate::win32::hotkey::process_ended(pid);
    crate::win32::tell::session::process_ended(pid);
    if !any() && !pending() {
        return;
    }
    with(|r| {
        r.hooks.retain(|h| h.pid != pid);
        // (Nor does anyone wait for the answers it asked for.)
        r.requests.retain(|q| (q.pid != pid || q.answer.is_some()) && q.asker != pid);
    });
}

/// A desktop routes the input: SendInput's events go to it ([`inject`]).
pub fn set_desktop() {
    DESKTOP.store(true, Ordering::Release);
}

pub fn has_desktop() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return false;
    }
    DESKTOP.load(Ordering::Acquire)
}

/// SendInput's events for the desktop, which routes them as the
/// keyboard's and the mouse's (asking the hooks first).
pub fn inject(events: impl IntoIterator<Item = (RawInput, Info)>) {
    INJECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).extend(events);
    tell_desktop();
}

/// `info` of an event a program typed, on its way to the desktop: a key no
/// low-level hook is asked about is the keyboard's now
/// (`keystate::held::typed`, #2287), before the desktop looks.
pub fn told_ahead(event: &RawInput, info: Info) -> Info {
    let told = matches!(event, RawInput::Key { .. }) && !hooked(event);
    if told {
        crate::win32::keystate::held::typed(event);
    }
    Info { told, ..info }
}

/// `event` goes into the program's input, no hook to ask about it any
/// more: one a program typed is the keyboard's now.
fn let_go(gui: &mut crate::win32::GuiState, event: RawInput) {
    if matches!(event, RawInput::Key { given: Some(_), .. }) {
        crate::win32::keystate::held::typed(&event);
    }
    gui.push_input(event);
}

/// What input for the desktop calls ([`inject`], and a hook's answer it
/// waits for: `serve`), on the program's thread, perhaps with its lock
/// held (0: nothing): it must only wake the desktop (#2272).
static ON_INPUT: AtomicUsize = AtomicUsize::new(0);

/// The desktop's wake, set once by the kernel.
pub fn set_on_input(hook: fn()) {
    ON_INPUT.store(hook as usize, Ordering::Release);
}

fn tell_desktop() {
    let hook = ON_INPUT.load(Ordering::Acquire);
    if hook != 0 {
        // SAFETY: only `set_on_input` stores here, a `fn()`.
        (unsafe { core::mem::transmute::<usize, fn()>(hook) })();
    }
}

/// The events SendInput made since the desktop last looked.
pub fn take_injected() -> Vec<(RawInput, Info)> {
    let mut injected = INJECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if injected.is_empty() {
        return Vec::new();
    }
    core::mem::take(&mut *injected)
}

/// The hook's wParam and structure for `event` (its fields in order), the
/// keyboard's Alt and Ctrl following the keys asked about. A hook gets
/// Shift, Ctrl and Alt as their left or right key (VK_LSHIFT 0xA0 ...
/// VK_RMENU 0xA5, #830; the window messages keep VK_SHIFT, VK_CONTROL and
/// VK_MENU): one that came without its side is the left key's. The scan
/// code is the side's key's, and the right ones are LLKHF_EXTENDED: the
/// right Shift too, though its key message is not (Windows' layouts mark
/// it so for the hooks). Where the producer gave the scan code and the
/// extended flag (`Info::key`) the hook gets those as they are (#840:
/// SendInput's wScan, 0 too, and KEYEVENTF_EXTENDEDKEY; the right Shift
/// is extended whatever was given). The last Alt let go is WM_KEYUP for
/// a hook (LLKHF_ALTDOWN is off by then), though the window's message is
/// WM_SYSKEYUP. Measured on Windows Server 2025, windows-oracle run
/// 50322233212 (`HOOKS.EXE inject`).
fn describe(r: &mut Registry, event: &RawInput, info: Info, now_ms: u64) -> Option<(i32, u32, Vec<u64>)> {
    let time = u64::from(if info.time != 0 { info.time } else { now_ms as u32 });
    match *event {
        RawInput::Key { vk, down, .. } => {
            let vk = crate::win32::keystate::sided(vk & 0xFF, false);
            let side = |held: &mut u8, right: bool| {
                let bit = 1u8 << u8::from(right);
                *held = if down { *held | bit } else { *held & !bit };
            };
            match vk {
                0xA4 | 0xA5 => side(&mut r.alt, vk == 0xA5),
                0xA2 | 0xA3 => side(&mut r.ctrl, vk == 0xA3),
                _ => {}
            }
            let (scan, extended) = info.key.map_or_else(
                || {
                    let lparam = crate::win32::kbdapi::key_lparam_in(crate::win32::kbdlayout::current(), vk);
                    ((lparam >> 16) & 0xFF, lparam & 1 << 24 != 0)
                },
                |(scan, extended)| (u32::from(scan), extended),
            );
            let extended = extended || vk == 0xA1;
            let alt = r.alt != 0;
            let menu = matches!(vk, 0xA4 | 0xA5);
            let sys = (alt && r.ctrl == 0) || (menu && down) || vk == 0x79;
            let message = match (down, sys) {
                (true, false) => crate::win32::user::WM_KEYDOWN,
                (false, false) => crate::win32::user::WM_KEYUP,
                (true, true) => crate::win32::user::WM_SYSKEYDOWN,
                (false, true) => crate::win32::user::WM_SYSKEYUP,
            };
            let flags = if extended { LLKHF_EXTENDED } else { 0 }
                | if alt { LLKHF_ALTDOWN } else { 0 }
                | if down { 0 } else { LLKHF_UP }
                | if info.injected { LLKHF_INJECTED } else { 0 };
            Some((WH_KEYBOARD_LL, message, vec![u64::from(vk), u64::from(scan), u64::from(flags), time, info.extra]))
        }
        RawInput::Move { x, y } | RawInput::Button { x, y, .. } | RawInput::Wheel { x, y, .. } => {
            let (message, data) = match *event {
                RawInput::Move { .. } => (crate::win32::user::WM_MOUSEMOVE, 0),
                RawInput::Button { button, down, .. } => (
                    match (button, down) {
                        (0, true) => 0x0201,
                        (0, false) => 0x0202,
                        (1, true) => 0x0204,
                        (1, false) => 0x0205,
                        (_, true) => 0x0207,
                        (_, false) => 0x0208,
                    },
                    0,
                ),
                RawInput::Wheel { delta, horizontal, .. } => (
                    if horizontal { crate::win32::user::WM_MOUSEHWHEEL } else { crate::win32::user::WM_MOUSEWHEEL },
                    (delta.clamp(-32768, 32767) as i16 as u16 as u32) << 16,
                ),
                _ => unreachable!(),
            };
            let flags = if info.injected { LLMHF_INJECTED } else { 0 };
            Some((WH_MOUSE_LL, message, vec![u64::from(x as u32), u64::from(y as u32), u64::from(data), u64::from(flags), time, info.extra]))
        }
        RawInput::Layout { .. } => None,
    }
}

/// What the hooks get for a key (wParam, vkCode, scanCode, flags), for
/// the tests of what makes the events (`inputhook`): the test's own
/// keyboard, which follows the keys as they come.
#[cfg(test)]
pub fn describe_for_tests(event: &RawInput, info: Info) -> (u32, u32, u32, u32) {
    let (_, wparam, fields) = with(|r| describe(r, event, info, 1)).expect("a key");
    (wparam, fields[0] as u32, fields[1] as u32, fields[2] as u32)
}

/// An event held while the hooks are asked about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asking {
    kind: i32,
    wparam: u32,
    fields: Vec<u64>,
    /// The threads to ask (pid, thread), in turn.
    steps: Vec<(u32, u32)>,
    at: usize,
    /// The request out now, and when its time is up.
    current: Option<(u64, u64)>,
    asker: u32,
    asker_thread: u32,
}

/// How the hooks answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A hook thread has not answered yet.
    Pending,
    /// Every hook let it go (or was passed over): it goes on.
    Pass,
    /// A hook answered nonzero: it is gone, for everyone.
    Refused,
}

/// Start asking the hooks about `event` (`asker`: the process to wake as
/// answers come, 0 for the desktop). None: no hook of its kind, it goes
/// on at once.
pub fn ask(event: &RawInput, info: Info, asker: u32, now_ms: u64) -> Option<Asking> {
    if !hooked(event) {
        return None;
    }
    with(|r| {
        let (kind, wparam, fields) = describe(r, event, info, now_ms)?;
        let mut hooks: Vec<&Hook> = r.hooks.iter().filter(|h| h.kind == kind).collect();
        hooks.sort_by(|a, b| b.order.cmp(&a.order));
        let mut steps: Vec<(u32, u32)> = Vec::new();
        for h in hooks {
            if !steps.contains(&(h.pid, h.thread)) {
                steps.push((h.pid, h.thread));
            }
        }
        (!steps.is_empty()).then_some(Asking { kind, wparam, fields, steps, at: 0, current: None, asker, asker_thread: 0 })
    })
}

/// Go on asking: the chain's answer once the thread asked now gave it
/// (its own hooks', and through its CallNextHookEx the later threads',
/// #815), or the next thread's request out when it let its time pass:
/// a late thread is passed over and its hooks of the kind removed, as
/// Windows 7 on does. Its time is not up while it waits in
/// CallNextHookEx for the threads after it (they have their own).
pub fn poll(asking: &mut Asking, now_ms: u64) -> Verdict {
    match answer(asking, now_ms) {
        None => Verdict::Pending,
        Some(0) => Verdict::Pass,
        Some(_) => {
            if asking.kind == WH_KEYBOARD_LL && matches!(asking.wparam, crate::win32::user::WM_KEYDOWN | crate::win32::user::WM_SYSKEYDOWN) {
                crate::win32::hotkey::swallowed(asking.fields[0] as u32);
            }
            Verdict::Refused
        }
    }
}

/// [`poll`]'s answer itself: None while it waits, 0 once no thread was
/// left to ask.
fn answer(asking: &mut Asking, now_ms: u64) -> Option<u32> {
    loop {
        if let Some((id, deadline)) = asking.current {
            enum Now {
                Answer(u32),
                Late,
                Wait,
            }
            let (pid, thread) = asking.steps[asking.at];
            let kind = asking.kind;
            let now = with(|r| {
                let Some(at) = r.requests.iter().position(|q| q.id == id) else { return Now::Late };
                if let Some(answer) = r.requests[at].answer {
                    r.requests.remove(at);
                    return Now::Answer(answer);
                }
                if r.requests[at].onward.is_some() {
                    // Waiting for the threads after it: its own time
                    // starts again once they answered.
                    let timeout = r.hooks.iter().filter(|h| h.pid == pid && h.thread == thread && h.kind == kind).map(|h| h.timeout_ms).min();
                    asking.current = Some((id, now_ms + u64::from(timeout.unwrap_or(DEFAULT_TIMEOUT_MS))));
                    return Now::Wait;
                }
                if now_ms >= deadline {
                    r.requests.remove(at);
                    r.hooks.retain(|h| !(h.pid == pid && h.thread == thread && h.kind == kind));
                    return Now::Late;
                }
                Now::Wait
            });
            match now {
                Now::Answer(answer) => {
                    asking.current = None;
                    return Some(answer);
                }
                Now::Late => {
                    if trace() {
                        eprintln!("[hook] low-level {kind} on thread {thread} of {pid} late: passed over, removed");
                    }
                    asking.current = None;
                    asking.at += 1;
                }
                Now::Wait => return None,
            }
            continue;
        }
        let Some(&(pid, thread)) = asking.steps.get(asking.at) else {
            // No thread left: the chain's end answers 0.
            return Some(0);
        };
        let started = with(|r| {
            let timeout = r.hooks.iter().filter(|h| h.pid == pid && h.thread == thread && h.kind == asking.kind).map(|h| h.timeout_ms).min()?;
            r.next += 1;
            let id = r.next;
            r.requests.push(Request {
                id,
                pid,
                thread,
                kind: asking.kind,
                wparam: asking.wparam,
                fields: asking.fields.clone(),
                rest: asking.steps[asking.at + 1..].to_vec(),
                asker: asking.asker,
                asker_thread: asking.asker_thread,
                taken: false,
                answer: None,
                onward: None,
            });
            Some((id, now_ms + u64::from(timeout)))
        });
        match started {
            Some(current) => {
                asking.current = Some(current);
                // Its thread waiting for messages takes the request.
                crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_MESSAGES);
                return None;
            }
            // Unhooked (or gone) since: passed over.
            None => asking.at += 1,
        }
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_HOOKS").is_some()
}

/// The asking was given up (its process ends): its request goes.
pub fn abandon(asking: &Asking) {
    if let Some((id, _)) = asking.current {
        with(|r| drop_request(r, id));
    }
}

/// Request `id` goes, and what its thread asks the threads after it.
fn drop_request(r: &mut Registry, id: u64) {
    let mut ids = vec![id];
    while let Some(id) = ids.pop() {
        let Some(at) = r.requests.iter().position(|q| q.id == id) else { continue };
        let request = r.requests.remove(at);
        if let Some((onward, _)) = request.onward.and_then(|a| a.current) {
            ids.push(onward);
        }
    }
}

/// Whether `thread` of `pid` has a request to take (it is to run: its
/// message loop answers it).
pub fn waits_for(pid: u32, thread: u32) -> bool {
    pending() && with(|r| r.requests.iter().any(|q| q.pid == pid && q.thread == thread && !q.taken))
}

/// The calling thread's part, from its message loop (and wherever it
/// delivers sent messages): each request for it, its low-level hooks of
/// the kind called with the event's structure, the answer handed back.
/// Whether it called any.
pub fn serve(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if !pending() {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let mut served = false;
    loop {
        let request = with(|r| {
            let request = r.requests.iter_mut().find(|q| q.pid == pid && q.thread == thread && !q.taken)?;
            request.taken = true;
            Some(request.clone())
        });
        let Some(request) = request else { return served };
        served = true;
        let answer = call(ctx, memory, &request);
        with(|r| {
            if let Some(q) = r.requests.iter_mut().find(|q| q.id == request.id) {
                q.answer = Some(answer);
            }
        });
        if request.asker != 0 {
            crate::win32::kobj::wake(request.asker, crate::win32::kobj::KEY_MESSAGES);
        } else {
            // (The desktop asked: the event it holds goes on.)
            tell_desktop();
        }
    }
}

/// The calling thread's hooks of the request's kind, with its structure:
/// their answer.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> u32 {
    let layout = if request.kind == WH_KEYBOARD_LL { KBDLLHOOKSTRUCT } else { MSLLHOOKSTRUCT };
    let at = crate::win32::user::scratch(ctx, 40);
    if at == 0 {
        return 0;
    }
    let view = crate::win32::x64::View::new(memory, &layout, at);
    let last = request.fields.len() - 1;
    for (index, &value) in request.fields.iter().enumerate() {
        if index == last {
            view.set_wide(memory, index, value);
        } else {
            view.set(memory, index, value as u32);
        }
    }
    if std::env::var_os("OTW_TRACE_HOOKS").is_some() {
        eprintln!("[hook] low-level {} w={:#x} {:?} on thread {}", request.kind, request.wparam, request.fields, request.thread);
    }
    // (No hook of the kind left here: the threads after it, #815. The
    // structure is in OTW's scratch memory, below 4 GiB.)
    let answer = crate::win32::user::call_hooks(ctx, memory, request.kind, 0, request.wparam, u64::from(at))
        .or_else(|| hand_on(ctx, memory, request.kind, request.wparam, u64::from(at)))
        .unwrap_or(0);
    crate::win32::user::free_scratch(ctx, at);
    answer
}

/// The wake-up key of a thread waiting in CallNextHookEx for the threads
/// after it (above every user-mode address).
fn hand_on_key(thread: u32) -> u32 {
    0xFFFE_0000 | (thread & 0xFFFF)
}

/// How long a thread waiting for the threads after it naps between looks
/// (their answers come from other processes, which cannot wake it).
const HAND_ON_NAP_MS: u32 = 2;

/// CallNextHookEx past the calling thread's last low-level hook of
/// `kind` (#815): when the thread answers a request ([`serve`]), the
/// threads after it in the chain are asked in turn, as the desktop asks
/// the first (each within its own LowLevelHooksTimeout, a late one passed
/// over and its hooks removed), with the structure at `lparam` as the
/// hook handed it on, and the calling thread waits for their answer,
/// which CallNextHookEx returns. None outside such a request, or with no
/// thread after it: the chain ends here (CallNextHookEx returns 0).
/// `lparam` whole: a 64-bit hook may hand on a copy of its own above
/// 4 GiB (#2062).
pub fn hand_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, wparam: u32, lparam: u64) -> Option<u32> {
    if !pending() {
        return None;
    }
    let pid = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let fields = match lparam {
        0 => None,
        at => {
            let layout = if kind == WH_KEYBOARD_LL { KBDLLHOOKSTRUCT } else { MSLLHOOKSTRUCT };
            let view = crate::win32::x64::View::new_at(memory, &layout, at);
            let count = if kind == WH_KEYBOARD_LL { 5 } else { 6 };
            Some((0..count).map(|index| if index == count - 1 { view.get(memory, index) } else { u64::from(view.get32(memory, index)) }).collect::<Vec<u64>>())
        }
    };
    loop {
        match onward(pid, thread, kind, wparam, fields.as_deref(), crate::win32::clock::uptime_ms()) {
            Onward::Alone => return None,
            Onward::Answer(answer) => {
                if trace() {
                    eprintln!("[hook] low-level {kind} on thread {thread}: the threads after it answered {answer:#x}");
                }
                return Some(answer);
            }
            Onward::Wait => {}
        }
        if let crate::win32::sync::Nap::OffCpu = crate::win32::sync::nap(ctx, memory, hand_on_key(thread), HAND_ON_NAP_MS) {
            // The call is made again when the thread is back on the CPU,
            // and goes on with what `onward` keeps.
            return Some(0);
        }
    }
}

/// Where [`hand_on`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Onward {
    /// Not answering a request, or no thread after it: the chain ends.
    Alone,
    /// The threads after it answered this (0 when none was left to ask,
    /// or nobody waits for the calling thread's answer any more).
    Answer(u32),
    Wait,
}

/// One look of [`hand_on`]'s for `thread` of `pid`: the request it
/// answers now (the latest, should one have come while it was in a hook)
/// asks the threads after it, kept in the request (`onward`: its time is
/// not up meanwhile, and a call made again goes on with it).
fn onward(pid: u32, thread: u32, kind: i32, wparam: u32, fields: Option<&[u64]>, now_ms: u64) -> Onward {
    let started = with(|r| {
        let q = r
            .requests
            .iter_mut()
            .filter(|q| q.pid == pid && q.thread == thread && q.kind == kind && q.taken && q.answer.is_none() && !q.rest.is_empty())
            .max_by_key(|q| q.id)?;
        let fields = fields.map_or_else(|| q.fields.clone(), <[u64]>::to_vec);
        let steps = q.rest.clone();
        let asking = q.onward.get_or_insert_with(|| Box::new(Asking { kind, wparam, fields, steps, at: 0, current: None, asker: pid, asker_thread: thread }));
        Some((q.id, (**asking).clone()))
    });
    let Some((parent, mut asking)) = started else { return Onward::Alone };
    let result = answer(&mut asking, now_ms);
    let waited_for = with(|r| match r.requests.iter_mut().find(|q| q.id == parent) {
        Some(q) => {
            q.onward = if result.is_some() { None } else { Some(Box::new(asking.clone())) };
            true
        }
        None => false,
    });
    match result {
        Some(answer) => Onward::Answer(answer),
        None if waited_for => Onward::Wait,
        None => {
            // Nobody waits for this thread's answer any more (its asker
            // gone): neither for theirs.
            abandon(&asking);
            Onward::Answer(0)
        }
    }
}

/// Input held while the low-level hooks are asked about it, in order
/// (the bare-metal desktop's, #803, #814): each item with the event the
/// hooks see (None: one they are not asked about, which waits only for
/// the input before it). The desktop holds the hardware's events here
/// before it decides anything about them, the shell's own shortcuts
/// included, as Windows' raw input thread asks the hooks before its hot
/// keys, Alt+Tab or the Win key are looked at: a refused event is gone
/// for the shell too. A hung hook holds it no longer than its
/// LowLevelHooksTimeout ([`poll`]).
#[derive(Debug)]
pub struct Held<T> {
    queue: alloc::collections::VecDeque<(T, Option<(RawInput, Info)>)>,
    asking: Option<Asking>,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Held<T> {
    pub const fn new() -> Self {
        Held { queue: alloc::collections::VecDeque::new(), asking: None }
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Whether input with `event` must wait here: input is held before
    /// it, or a hook is to be asked about it.
    pub fn must_hold(&self, event: Option<&RawInput>) -> bool {
        !self.queue.is_empty() || event.is_some_and(hooked)
    }

    pub fn push(&mut self, item: T, event: Option<(RawInput, Info)>) {
        self.queue.push_back((item, event));
    }

    /// The first item, once the hooks answered for it (or it needed no
    /// asking): Pass, it goes on; Refused, it is gone. None: it still
    /// waits (and the rest behind it), or nothing is held.
    pub fn next(&mut self, now_ms: u64) -> Option<(T, Verdict)> {
        self.next_placed(now_ms, |_, _| {})
    }

    /// [`Held::next`], with `place` called once for each item when its
    /// turn comes, before the hooks are asked about it: everything held
    /// before it was carried out or dropped by then, so what depends on
    /// that is settled here, in the item and in the event the hooks see
    /// (a mouse event's point, [`place`], #832).
    pub fn next_placed(&mut self, now_ms: u64, place: impl FnOnce(&mut T, Option<&mut RawInput>)) -> Option<(T, Verdict)> {
        // (No asking under way: the first look at this item.)
        if self.asking.is_none() {
            let (item, event) = self.queue.front_mut()?;
            place(item, event.as_mut().map(|(event, _)| event));
        }
        let &(_, event) = self.queue.front()?;
        let asking = self.asking.take().or_else(|| event.and_then(|(event, info)| ask(&event, info, 0, now_ms)));
        let verdict = match asking {
            None => Verdict::Pass,
            Some(mut asking) => match poll(&mut asking, now_ms) {
                Verdict::Pending => {
                    self.asking = Some(asking);
                    return None;
                }
                verdict => verdict,
            },
        };
        let (item, _) = self.queue.pop_front()?;
        Some((item, verdict))
    }
}

/// What the hooks see of a mouse report (the pointer moved from `from`
/// to `to`, the buttons from `before` to `flags`: bit 0 left, 1 right,
/// 2 middle; the wheel turned `wheel` notches, `pan` to the right): one
/// event each, the move first, as Windows' mouse input makes them.
pub fn pointer_events(from: (i32, i32), before: u8, to: (i32, i32), flags: u8, wheel: i32, pan: i32) -> Vec<RawInput> {
    report_events(to, to != from, flags ^ before, flags, wheel, pan)
}

/// A mouse report's events at `at`: the move if it `moved`, the buttons
/// that `changed` (as `flags` has them now), the wheel.
pub fn report_events(at: (i32, i32), moved: bool, changed: u8, flags: u8, wheel: i32, pan: i32) -> Vec<RawInput> {
    let (x, y) = at;
    let mut events = Vec::new();
    if moved {
        events.push(RawInput::Move { x, y });
    }
    for (bit, button) in [(1u8, 0u8), (2, 1), (4, 2)] {
        if changed & bit != 0 {
            events.push(RawInput::Button { x, y, button, down: flags & bit != 0 });
        }
    }
    for (notches, horizontal) in [(wheel, false), (pan, true)] {
        if notches != 0 {
            events.push(RawInput::Wheel { x, y, delta: notches * crate::win32::user::WHEEL_DELTA, horizontal });
        }
    }
    events
}

/// A held mouse event's point, settled when its turn comes (#832): with
/// the pointer at `pointer` then, on a screen of `screen`'s size. A
/// relative move goes `by` from where the pointer is (kept on the
/// screen), not from where the moves held before it would have taken it:
/// one of those a hook refused never happened, as on Windows, where the
/// mouse's next report moves on from the pointer. A button or the wheel
/// happens where the pointer is. A move to a point (a tablet's,
/// SendInput's: `by` None) keeps it.
pub fn place(event: &mut RawInput, by: Option<(i32, i32)>, pointer: (i32, i32), screen: (i32, i32)) {
    match event {
        RawInput::Move { x, y } => {
            if let Some((dx, dy)) = by {
                *x = (pointer.0 + dx).clamp(0, (screen.0 - 1).max(0));
                *y = (pointer.1 + dy).clamp(0, (screen.1 - 1).max(0));
            }
        }
        RawInput::Button { x, y, .. } | RawInput::Wheel { x, y, .. } => (*x, *y) = pointer,
        RawInput::Key { .. } | RawInput::Layout { .. } => {}
    }
}

/// The process's input held while the hooks are asked (the headless
/// runner's script, SendInput without a desktop): asked about in order,
/// one at a time as the program's input runs out, each into the input
/// once let go (gone when refused). The calling
/// thread answers its own requests here. Whether any was let go or
/// dropped.
pub fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if ctx.shared.borrow().gui.held.is_empty() {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let mut moved = false;
    loop {
        let (front, asking) = {
            let mut shared = ctx.shared.borrow_mut();
            // One event at a time, as the program takes its input.
            if !shared.gui.input.is_empty() {
                return moved;
            }
            let Some(&front) = shared.gui.held.front() else { return moved };
            (front, shared.gui.held_asking.take())
        };
        let now = crate::win32::clock::uptime_ms();
        let mut asking = match asking {
            Some(asking) => asking,
            None => match ask(&front.0, front.1, pid, now) {
                Some(asking) => asking,
                None => {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.gui.held.pop_front();
                    let_go(&mut shared.gui, front.0);
                    moved = true;
                    continue;
                }
            },
        };
        let mut verdict = poll(&mut asking, now);
        // Its own hooks: called here and now.
        if verdict == Verdict::Pending && serve(ctx, memory) {
            verdict = poll(&mut asking, crate::win32::clock::uptime_ms());
        }
        let mut shared = ctx.shared.borrow_mut();
        match verdict {
            Verdict::Pending => {
                shared.gui.held_asking = Some(asking);
                return moved;
            }
            Verdict::Pass => {
                shared.gui.held.pop_front();
                let_go(&mut shared.gui, front.0);
            }
            Verdict::Refused => {
                shared.gui.held.pop_front();
            }
        }
        moved = true;
    }
}

/// Input for this process (the script's, SendInput's): held while a hook
/// is to be asked about it (or input is held before it), else straight
/// into its input.
pub fn hold_or_push(gui: &mut crate::win32::GuiState, event: RawInput, info: Info) {
    if gui.held.is_empty() && !hooked(&event) {
        let_go(gui, event);
    } else {
        gui.held.push_back((event, info));
    }
}

#[cfg(test)]
#[path = "llhook_wake_tests.rs"]
mod wake_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn key(vk: u32, down: bool) -> RawInput {
        RawInput::Key { vk, down, ch: None, origin: None, given: None }
    }

    #[test]
    fn without_hooks_nothing_is_asked() {
        let _desktop = TestDesktop::new();
        assert!(!any());
        assert_eq!(ask(&key(0x41, true), Info::default(), 1, 0), None);
        assert_eq!(ask(&RawInput::Move { x: 1, y: 2 }, Info::default(), 1, 0), None);
    }

    /// The thread hooked last is asked first, its request carrying the
    /// threads after it (#815); its answer is the event's: a hook that
    /// answers 0 without CallNextHookEx lets it go without the threads
    /// after it hearing of it, a nonzero one drops it.
    #[test]
    fn the_newest_thread_is_asked_and_its_answer_is_the_chains() {
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_KEYBOARD_LL, 1000);
        register(8, 80, 0x200, WH_KEYBOARD_LL, 1000);
        register(8, 81, 0x204, WH_MOUSE_LL, 1000);
        assert!(ask(&RawInput::Layout { hkl: 0x409, flags: 0, from: 0 }, Info::default(), 0, 0).is_none());
        let mut asking = ask(&key(0x41, true), Info::default(), 0, 5).expect("hooked");
        assert_eq!(asking.steps, vec![(8, 80), (7, 70)]);
        assert_eq!(poll(&mut asking, 5), Verdict::Pending);
        // The request waits for thread 80 of process 8, thread 70 after it.
        let first = with(|r| r.requests.clone());
        assert_eq!((first.len(), first[0].pid, first[0].thread, first[0].wparam), (1, 8, 80, crate::win32::user::WM_KEYDOWN));
        assert_eq!(first[0].rest, vec![(7, 70)]);
        assert_eq!(poll(&mut asking, 6), Verdict::Pending);
        with(|r| r.requests[0].answer = Some(0));
        assert_eq!(poll(&mut asking, 7), Verdict::Pass, "0 without CallNextHookEx: thread 70 is not asked");
        assert!(with(|r| r.requests.is_empty()));

        let mut asking = ask(&key(0x41, false), Info::default(), 0, 9).unwrap();
        assert_eq!(poll(&mut asking, 9), Verdict::Pending);
        with(|r| r.requests[0].answer = Some(1));
        assert_eq!(poll(&mut asking, 10), Verdict::Refused);
        assert!(with(|r| r.requests.is_empty()));
    }

    /// A key-down a hook keeps under Ctrl and Alt is one pressed under Alt
    /// (hotkey2438.c); under Alt alone, let go by the hook, or a key-up,
    /// it is not told of.
    #[test]
    fn a_key_kept_by_a_hook_counts_as_pressed_under_ctrl_and_alt() {
        use crate::win32::hotkey;
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_KEYBOARD_LL, 1000);
        for (ctrl, down, answer, told) in [(true, true, 1, true), (true, true, 0, false), (true, false, 1, false), (false, true, 1, false)] {
            if ctrl {
                hotkey::key(0xA2, true);
            }
            hotkey::key(0xA4, true);
            let mut asking = ask(&key(0x4B, down), Info::default(), 0, 0).unwrap();
            assert_eq!(poll(&mut asking, 0), Verdict::Pending);
            with(|r| r.requests[0].answer = Some(answer));
            assert_eq!(poll(&mut asking, 1), if answer == 0 { Verdict::Pass } else { Verdict::Refused });
            assert_eq!(hotkey::alt_had_hot_key(), told, "ctrl {ctrl}, down {down}, answer {answer}");
            hotkey::key(0xA4, false);
            hotkey::key(0xA2, false);
        }
    }

    /// The thread answering a request takes it (as `serve` does).
    fn take(pid: u32, thread: u32) {
        with(|r| r.requests.iter_mut().filter(|q| q.pid == pid && q.thread == thread).for_each(|q| q.taken = true));
    }

    fn answer_for(thread: u32, answer: u32) {
        with(|r| r.requests.iter_mut().filter(|q| q.thread == thread).for_each(|q| q.answer = Some(answer)));
    }

    /// CallNextHookEx past the last hook of a thread asks the next
    /// thread (with the structure as the hook handed it on) and returns
    /// its answer, which the hook may keep or change (#815).
    #[test]
    fn call_next_hook_at_a_threads_end_asks_the_next_thread_and_returns_its_answer() {
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_KEYBOARD_LL, 1000);
        register(8, 80, 0x200, WH_KEYBOARD_LL, 1000);
        let mut asking = ask(&key(0x58, true), Info::default(), 0, 0).unwrap();
        assert_eq!(poll(&mut asking, 0), Verdict::Pending);
        // Outside a request (or with no thread after it): the chain ends.
        assert_eq!(onward(7, 70, WH_KEYBOARD_LL, 0x100, None, 0), Onward::Alone);
        take(8, 80);
        let handed: Vec<u64> = vec![0x58, 0x2D, 0, 1, 0x1234];
        assert_eq!(onward(8, 80, WH_KEYBOARD_LL, 0x100, Some(&handed), 1), Onward::Wait);
        let second = with(|r| r.requests.iter().find(|q| q.thread == 70).cloned()).expect("thread 70 asked");
        assert_eq!((second.pid, second.fields.clone(), second.rest.clone(), second.asker, second.asker_thread), (7, handed, vec![], 8, 80));
        assert!(waits_for(7, 70));
        // Thread 80 waits in CallNextHookEx: its time is not up, past it.
        assert_eq!(poll(&mut asking, 1000), Verdict::Pending);
        assert!(active(WH_KEYBOARD_LL) && with(|r| r.hooks.len()) == 2, "nobody removed");
        assert_eq!(onward(8, 80, WH_KEYBOARD_LL, 0x100, None, 1000), Onward::Wait, "the call made again goes on");
        assert_eq!(with(|r| r.requests.len()), 2, "thread 70 is not asked twice");
        take(7, 70);
        // Thread 70 has nobody after it.
        assert_eq!(onward(7, 70, WH_KEYBOARD_LL, 0x100, None, 1000), Onward::Alone);
        answer_for(70, 1);
        assert_eq!(onward(8, 80, WH_KEYBOARD_LL, 0x100, None, 1000), Onward::Answer(1));
        // Thread 80's hook changes the answer: the key goes on.
        assert_eq!(poll(&mut asking, 1001), Verdict::Pending);
        answer_for(80, 0);
        assert_eq!(poll(&mut asking, 1002), Verdict::Pass);
        assert!(with(|r| r.requests.is_empty()));
        // Its own time starts again once the threads after it answered.
        let mut asking = ask(&key(0x59, true), Info::default(), 0, 6000).unwrap();
        assert_eq!(poll(&mut asking, 6000), Verdict::Pending);
        take(8, 80);
        assert_eq!(onward(8, 80, WH_KEYBOARD_LL, 0x100, None, 6000), Onward::Wait);
        assert_eq!(poll(&mut asking, 6900), Verdict::Pending);
        take(7, 70);
        answer_for(70, 0);
        assert_eq!(onward(8, 80, WH_KEYBOARD_LL, 0x100, None, 6950), Onward::Answer(0));
        assert_eq!(poll(&mut asking, 7899), Verdict::Pending);
        assert_eq!(poll(&mut asking, 7900), Verdict::Pending, "late: passed over for thread 70");
        assert!(with(|r| r.hooks.iter().all(|h| h.thread != 80)), "and removed");
        answer_for(70, 0);
        assert_eq!(poll(&mut asking, 7901), Verdict::Pass);
    }

    /// A thread after it that lets its time pass is passed over (and its
    /// hooks removed) for the one after that; with none left the answer
    /// is 0. A thread ending while it waits takes its requests along.
    #[test]
    fn a_late_thread_down_the_chain_is_passed_over_for_the_next() {
        let _desktop = TestDesktop::new();
        register(6, 60, 0x10, WH_MOUSE_LL, 1000);
        register(7, 70, 0x100, WH_MOUSE_LL, 300);
        register(8, 80, 0x200, WH_MOUSE_LL, 1000);
        let mut asking = ask(&RawInput::Button { x: 1, y: 2, button: 0, down: true }, Info::default(), 0, 0).unwrap();
        assert_eq!(asking.steps, vec![(8, 80), (7, 70), (6, 60)]);
        assert_eq!(poll(&mut asking, 0), Verdict::Pending);
        take(8, 80);
        assert_eq!(onward(8, 80, WH_MOUSE_LL, 0x201, None, 0), Onward::Wait);
        assert_eq!(onward(8, 80, WH_MOUSE_LL, 0x201, None, 299), Onward::Wait);
        assert_eq!(onward(8, 80, WH_MOUSE_LL, 0x201, None, 300), Onward::Wait, "70 late: 60 asked");
        assert!(with(|r| r.hooks.iter().all(|h| h.thread != 70)));
        let third = with(|r| r.requests.iter().find(|q| q.thread == 60).cloned()).expect("thread 60 asked");
        assert_eq!(third.rest, vec![]);
        assert_eq!(onward(8, 80, WH_MOUSE_LL, 0x201, None, 1300), Onward::Answer(0), "60 late too: none left");
        assert!(with(|r| r.requests.len()) == 1 && !active_thread(60));

        answer_for(80, 0);
        assert_eq!(poll(&mut asking, 1301), Verdict::Pass);
        // Thread 80 ends while it waits: what it asked goes too.
        thread_ended(8, 80);
        register(6, 60, 0x10, WH_MOUSE_LL, 1000);
        register(8, 80, 0x200, WH_MOUSE_LL, 1000);
        let mut asking = ask(&RawInput::Move { x: 1, y: 2 }, Info::default(), 0, 2000).unwrap();
        assert_eq!(poll(&mut asking, 2000), Verdict::Pending);
        take(8, 80);
        assert_eq!(onward(8, 80, WH_MOUSE_LL, 0x200, None, 2000), Onward::Wait);
        assert_eq!(with(|r| r.requests.len()), 2);
        thread_ended(8, 80);
        assert!(with(|r| r.requests.is_empty()));
        assert_eq!(poll(&mut asking, 2001), Verdict::Pending, "on to thread 60");
        // The desktop giving up drops the requests down the chain too.
        take(6, 60);
        abandon(&asking);
        assert!(with(|r| r.requests.is_empty()));
    }

    fn active_thread(thread: u32) -> bool {
        with(|r| r.hooks.iter().any(|h| h.thread == thread))
    }

    /// LowLevelHooksTimeout: a thread that does not answer in time is
    /// passed over (the event goes on) and its hooks of the kind are
    /// removed; its late answer is dropped.
    #[test]
    fn a_hook_that_lets_its_time_pass_is_passed_over_and_removed() {
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_KEYBOARD_LL, 300);
        register(7, 70, 0x104, WH_MOUSE_LL, 300);
        let mut asking = ask(&key(0x53, true), Info::default(), 0, 1000).unwrap();
        assert_eq!(poll(&mut asking, 1000), Verdict::Pending);
        assert_eq!(poll(&mut asking, 1299), Verdict::Pending);
        assert_eq!(poll(&mut asking, 1300), Verdict::Pass);
        assert!(!active(WH_KEYBOARD_LL), "removed");
        assert!(active(WH_MOUSE_LL), "its other kind stays");
        assert!(with(|r| r.requests.is_empty()));
        assert_eq!(ask(&key(0x53, false), Info::default(), 0, 1400), None);
    }

    #[test]
    fn a_hook_unhooked_or_its_process_gone_is_not_waited_for() {
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_MOUSE_LL, 1000);
        register(9, 90, 0x300, WH_MOUSE_LL, 1000);
        let mut asking = ask(&RawInput::Move { x: 3, y: 4 }, Info::default(), 0, 0).unwrap();
        assert_eq!(poll(&mut asking, 0), Verdict::Pending);
        process_ended(9);
        unregister(7, 0x100);
        assert_eq!(poll(&mut asking, 1), Verdict::Pass);
        assert!(!any());
        register(7, 70, 0x100, WH_MOUSE_LL, 1000);
        thread_ended(7, 70);
        assert!(!any());

        // The asking process ended: nobody waits for its request.
        register(9, 90, 0x300, WH_MOUSE_LL, 1000);
        let mut asking = ask(&RawInput::Move { x: 3, y: 4 }, Info::default(), 5, 0).unwrap();
        assert_eq!(poll(&mut asking, 0), Verdict::Pending);
        assert!(waits_for(9, 90) && !waits_for(9, 91));
        process_ended(5);
        assert!(!pending() && !waits_for(9, 90));
    }

    /// The structures: KBDLLHOOKSTRUCT's vkCode, scanCode, flags (UP,
    /// ALTDOWN, EXTENDED, INJECTED), time, dwExtraInfo; MSLLHOOKSTRUCT's
    /// point, mouseData (the wheel's delta), flags (INJECTED).
    #[test]
    fn the_structures_carry_flags_time_and_extra_info() {
        let _desktop = TestDesktop::new();
        let mut r = Registry::default();
        let injected = Info { injected: true, time: 0, extra: 0x1234_5678_9ABC, ..Info::default() };
        let (kind, wparam, fields) = describe(&mut r, &key(0x41, false), injected, 777).unwrap();
        assert_eq!((kind, wparam), (WH_KEYBOARD_LL, crate::win32::user::WM_KEYUP));
        assert_eq!(fields, vec![0x41, 0x1E, u64::from(LLKHF_UP | LLKHF_INJECTED), 777, 0x1234_5678_9ABC]);
        // Alt down: WM_SYSKEYDOWN with LLKHF_ALTDOWN for it and the key after.
        let (_, wparam, fields) = describe(&mut r, &key(0x12, true), Info { time: 5, ..Info::default() }, 777).unwrap();
        assert_eq!((wparam, fields[2], fields[3]), (crate::win32::user::WM_SYSKEYDOWN, u64::from(LLKHF_ALTDOWN), 5));
        let (_, wparam, fields) = describe(&mut r, &key(0x25, true), Info::default(), 1).unwrap();
        assert_eq!((wparam, fields[2]), (crate::win32::user::WM_SYSKEYDOWN, u64::from(LLKHF_ALTDOWN | LLKHF_EXTENDED)));
        describe(&mut r, &key(0x12, false), Info::default(), 1);
        let (_, wparam, fields) = describe(&mut r, &key(0x25, true), Info::default(), 1).unwrap();
        assert_eq!((wparam, fields[2]), (crate::win32::user::WM_KEYDOWN, u64::from(LLKHF_EXTENDED)));

        let wheel = RawInput::Wheel { x: 50, y: 60, delta: -120, horizontal: false };
        let (kind, wparam, fields) = describe(&mut r, &wheel, injected, 9).unwrap();
        assert_eq!((kind, wparam), (WH_MOUSE_LL, crate::win32::user::WM_MOUSEWHEEL));
        assert_eq!(fields, vec![50, 60, 0xFF88_0000, u64::from(LLMHF_INJECTED), 9, 0x1234_5678_9ABC]);
        let (_, wparam, fields) = describe(&mut r, &RawInput::Button { x: 1, y: 2, button: 1, down: true }, Info::default(), 9).unwrap();
        assert_eq!((wparam, fields[3]), (0x0204, 0));
    }

    /// #830: a hook gets Shift, Ctrl and Alt as the left or right key
    /// (one that came without a side: the left), with that key's scan
    /// code and LLKHF_EXTENDED for the right ones; the keyboard's own scan
    /// code and extended bit where the producer gave them (the keypad's
    /// Enter, the right logo key).
    #[test]
    fn a_hook_gets_the_left_or_right_shift_ctrl_and_alt() {
        let _desktop = TestDesktop::new();
        let mut r = Registry::default();
        let hook = |r: &mut Registry, vk: u32, down: bool, info: Info| {
            let (_, wparam, fields) = describe(r, &key(vk, down), info, 1).unwrap();
            (wparam, fields[0], fields[1], fields[2])
        };
        let plain = Info::default();
        let (down, up, sysdown, sysup) = (0x100, 0x101, 0x104, 0x105);
        let (ext, alt, released) = (u64::from(LLKHF_EXTENDED), u64::from(LLKHF_ALTDOWN), u64::from(LLKHF_UP));
        assert_eq!(hook(&mut r, 0x10, true, plain), (down, 0xA0, 0x2A, 0), "VK_SHIFT: the left key");
        assert_eq!(hook(&mut r, 0xA0, false, plain), (up, 0xA0, 0x2A, released));
        assert_eq!(hook(&mut r, 0xA1, true, plain), (down, 0xA1, 0x36, ext), "the right Shift: extended for hooks");
        assert_eq!(hook(&mut r, 0xA1, false, Info { key: Some((0x36, false)), ..plain }), (up, 0xA1, 0x36, ext | released), "as the keyboard gives it too");
        assert_eq!(hook(&mut r, 0x11, true, plain), (down, 0xA2, 0x1D, 0));
        assert_eq!(hook(&mut r, 0xA3, true, plain), (down, 0xA3, 0x1D, ext));
        // Alt with a Ctrl held is no system key; the right Ctrl still is.
        assert_eq!(hook(&mut r, 0x11, false, plain), (up, 0xA2, 0x1D, released));
        assert_eq!(hook(&mut r, 0xA5, true, plain), (sysdown, 0xA5, 0x38, ext | alt), "Alt's own key is a system key");
        assert_eq!(hook(&mut r, 0xA3, false, plain), (sysup, 0xA3, 0x1D, ext | alt | released));
        assert_eq!(hook(&mut r, 0x12, true, plain), (sysdown, 0xA4, 0x38, alt), "VK_MENU: the left key");
        assert_eq!(hook(&mut r, 0xA5, false, plain), (sysup, 0xA5, 0x38, ext | alt | released), "the left Alt still held");
        assert_eq!(hook(&mut r, 0x41, true, plain), (sysdown, 0x41, 0x1E, alt));
        assert_eq!(hook(&mut r, 0xA4, false, plain), (up, 0xA4, 0x38, released), "the last Alt let go: WM_KEYUP for a hook (#840)");
        assert_eq!(hook(&mut r, 0x41, false, plain), (up, 0x41, 0x1E, released));
        // The keyboard's own scan code and extended bit.
        assert_eq!(hook(&mut r, 0x0D, true, Info { key: Some((0x1C, true)), ..plain }), (down, 0x0D, 0x1C, ext), "the keypad's Enter");
        assert_eq!(hook(&mut r, 0x5C, true, Info { key: Some((0x5C, true)), ..plain }), (down, 0x5C, 0x5C, ext), "the right logo key");
        assert_eq!(hook(&mut r, 0x5B, true, plain), (down, 0x5B, 0x5B, ext));
    }

    /// The desktop's held input (#814): without hooks it goes at once;
    /// with one, the keyboard's event waits for the hook's answer and the
    /// input behind it (a move no hook is asked about) waits behind it; a
    /// refused one is gone, for the shell too.
    #[test]
    fn held_input_waits_for_the_hooks_in_order() {
        let _desktop = TestDesktop::new();
        let mut held: Held<&str> = Held::new();
        let win = key(0x5B, true);
        assert!(!held.must_hold(Some(&win)) && !held.must_hold(None));
        held.push("start", Some((win, Info::default())));
        assert_eq!(held.next(0), Some(("start", Verdict::Pass)));
        assert_eq!(held.next(0), None);

        register(7, 70, 0x100, WH_KEYBOARD_LL, 1000);
        assert!(held.must_hold(Some(&win)));
        let click = RawInput::Button { x: 10, y: 760, button: 0, down: true };
        assert!(!held.must_hold(Some(&click)), "no mouse hook");
        held.push("win down", Some((win, Info::default())));
        assert!(held.must_hold(Some(&click)) && held.must_hold(None), "behind held input");
        held.push("taskbar click", Some((click, Info::default())));
        held.push("unasked", None);
        assert_eq!(held.next(0), None, "the hook is asked");
        assert_eq!(held.next(1), None);
        let request = with(|r| r.requests.clone());
        assert_eq!((request.len(), request[0].fields[0]), (1, 0x5B));
        // The hook swallows the Win key: the shell never sees it.
        with(|r| r.requests[0].answer = Some(1));
        assert_eq!(held.next(2), Some(("win down", Verdict::Refused)));
        assert_eq!(held.next(2), Some(("taskbar click", Verdict::Pass)));
        assert_eq!(held.next(2), Some(("unasked", Verdict::Pass)));
        assert!(held.is_empty());

        // A hung hook holds the input no longer than its timeout.
        held.push("win up", Some((key(0x5B, false), Info::default())));
        assert_eq!(held.next(10), None);
        assert_eq!(held.next(1009), None);
        assert_eq!(held.next(1010), Some(("win up", Verdict::Pass)));
        assert!(!any(), "the late hook is removed");
    }

    /// #832: a hook that refuses some of the mouse's moves (one that
    /// keeps the pointer out of a region). The moves held behind a
    /// refused one go on from where the pointer is when their turn
    /// comes, as if the refused one never happened; the hook is asked
    /// about that point; a click behind it happens where the pointer is.
    #[test]
    fn held_moves_behind_a_refused_one_go_on_from_where_the_pointer_is() {
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_MOUSE_LL, 1000);
        let screen = (800, 600);
        let mut pointer = (100, 100);
        let mut held: Held<(RawInput, Option<(i32, i32)>)> = Held::new();
        // Three reports while the hook is asked about the first: 10 right
        // each, as the desktop holds them (the point is the pointer's
        // then, moved by the report; settled later), the last with a
        // press of the left button.
        for (by, pressed) in [((10, 0), false), ((10, 0), false), ((10, 5), true)] {
            for event in report_events((pointer.0 + by.0, pointer.1 + by.1), true, u8::from(pressed), u8::from(pressed), 0, 0) {
                held.push((event, matches!(event, RawInput::Move { .. }).then_some(by)), Some((event, Info::default())));
            }
        }
        // The desktop's look: each item placed when its turn comes, the
        // hook asked about it there; `answers` by the point it is asked
        // about (nonzero: refused).
        let mut asked = Vec::new();
        let mut done = Vec::new();
        let mut now = 0;
        while !held.is_empty() {
            now += 1;
            let next = held.next_placed(now, |item, event| {
                place(&mut item.0, item.1, pointer, screen);
                *event.expect("the hook is asked") = item.0;
            });
            match next {
                Some(((event, _), verdict)) => {
                    if verdict == Verdict::Pass {
                        if let RawInput::Move { x, y } | RawInput::Button { x, y, .. } = event {
                            pointer = (x, y);
                        }
                    }
                    done.push((event, verdict));
                }
                None => with(|r| {
                    for q in r.requests.iter_mut().filter(|q| q.answer.is_none()) {
                        let (x, y) = (q.fields[0] as i32, q.fields[1] as i32);
                        if !asked.contains(&(q.id, x, y)) {
                            asked.push((q.id, x, y));
                        }
                        // The hook keeps the pointer left of x = 115.
                        q.answer = Some(u32::from(q.wparam == crate::win32::user::WM_MOUSEMOVE && x > 115));
                    }
                }),
            }
        }
        let points: Vec<(i32, i32)> = asked.iter().map(|&(_, x, y)| (x, y)).collect();
        assert_eq!(points, [(110, 100), (120, 100), (120, 105), (110, 100)], "each asked about where it would take the pointer from where it is");
        assert_eq!(
            done,
            [
                (RawInput::Move { x: 110, y: 100 }, Verdict::Pass),
                (RawInput::Move { x: 120, y: 100 }, Verdict::Refused),
                (RawInput::Move { x: 120, y: 105 }, Verdict::Refused),
                (RawInput::Button { x: 110, y: 100, button: 0, down: true }, Verdict::Pass),
            ]
        );
        assert_eq!(pointer, (110, 100), "the pointer never jumped");
    }

    /// A refused move in the middle: the one after it is let go and
    /// moves the pointer by its own delta only (it used to land where
    /// both would have taken it, #832). Moves are kept on the screen; a
    /// move to a point (a tablet's, SendInput's) keeps its point, and
    /// the wheel turns where the pointer is.
    #[test]
    fn a_held_event_is_placed_when_its_turn_comes() {
        let screen = (800, 600);
        let mut event = RawInput::Move { x: 130, y: 100 };
        place(&mut event, Some((10, -3)), (110, 100), screen);
        assert_eq!(event, RawInput::Move { x: 120, y: 97 }, "by its own delta from the pointer");
        place(&mut event, Some((-500, 900)), (110, 100), screen);
        assert_eq!(event, RawInput::Move { x: 0, y: 599 }, "kept on the screen");
        let mut to = RawInput::Move { x: 400, y: 300 };
        place(&mut to, None, (110, 100), screen);
        assert_eq!(to, RawInput::Move { x: 400, y: 300 });
        let mut wheel = RawInput::Wheel { x: 400, y: 300, delta: 120, horizontal: false };
        place(&mut wheel, None, (110, 100), screen);
        assert_eq!(wheel, RawInput::Wheel { x: 110, y: 100, delta: 120, horizontal: false });
        let mut typed = key(0x41, true);
        place(&mut typed, Some((1, 1)), (110, 100), screen);
        assert_eq!(typed, key(0x41, true));

        // `next_placed` places an item once, on its first look.
        let _desktop = TestDesktop::new();
        register(7, 70, 0x100, WH_MOUSE_LL, 1000);
        let mut held: Held<u32> = Held::new();
        held.push(0, Some((RawInput::Move { x: 1, y: 1 }, Info::default())));
        held.push(0, None);
        for now in 0..3 {
            assert_eq!(held.next_placed(now, |looks, _| *looks += 1), None);
        }
        with(|r| r.requests[0].answer = Some(0));
        assert_eq!(held.next_placed(3, |looks, _| *looks += 1), Some((1, Verdict::Pass)));
        assert_eq!(held.next_placed(3, |looks, event| *looks += 1 + u32::from(event.is_none())), Some((2, Verdict::Pass)), "one no hook is asked about");
    }

    #[test]
    fn a_mouse_report_is_one_event_each_for_the_hooks() {
        let _desktop = TestDesktop::new();
        assert_eq!(pointer_events((5, 5), 0, (5, 5), 0, 0, 0), vec![]);
        assert_eq!(report_events((5, 5), true, 0b010, 0, 0, 0), vec![RawInput::Move { x: 5, y: 5 }, RawInput::Button { x: 5, y: 5, button: 1, down: false }]);
        assert_eq!(
            pointer_events((5, 5), 0b001, (7, 9), 0b110, -1, 2),
            vec![
                RawInput::Move { x: 7, y: 9 },
                RawInput::Button { x: 7, y: 9, button: 0, down: false },
                RawInput::Button { x: 7, y: 9, button: 1, down: true },
                RawInput::Button { x: 7, y: 9, button: 2, down: true },
                RawInput::Wheel { x: 7, y: 9, delta: -120, horizontal: false },
                RawInput::Wheel { x: 7, y: 9, delta: 240, horizontal: true },
            ]
        );
    }

    #[test]
    fn the_timeout_follows_the_registry_up_to_a_second() {
        let _desktop = TestDesktop::new();
        assert_eq!(timeout_of(None), 1000);
        assert_eq!(timeout_of(Some(b"300\0")), 300);
        assert_eq!(timeout_of(Some(b"5000\0")), 1000);
        assert_eq!(timeout_of(Some(&200u32.to_le_bytes())), 200);
        assert_eq!(timeout_of(Some(b"0\0")), 1000);
    }

    #[test]
    fn sendinput_hands_the_desktop_its_events() {
        let _desktop = TestDesktop::new();
        inject([(key(0x41, true), Info { injected: true, ..Info::default() })]);
        let taken = take_injected();
        assert!(taken.iter().any(|(e, i)| *e == key(0x41, true) && i.injected));
        assert!(!take_injected().iter().any(|(e, _)| *e == key(0x41, true)));
    }
}
