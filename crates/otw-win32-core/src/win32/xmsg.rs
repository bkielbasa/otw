//! Window messages between processes: `SendMessage`, `SendMessageTimeout`,
//! `SendNotifyMessage` and `PostMessage` to a window of another process.
//!
//! A window handle names its process (its slot, `kobj::window_process`).
//! A message for another process's window goes to that process's inbox in
//! [`kobj`]; the process takes it in whenever one of its threads looks for
//! messages (`take`), and the thread that owns the window delivers it
//! (`user::deliver_sent`), as Windows does: the window procedure runs on
//! the window's own thread while the sender waits. The sender waits for
//! the answer, delivering what is sent to its own windows meanwhile (two
//! processes sending to each other do not lock up), until the answer
//! comes (the procedure's result, or what it gave ReplyMessage: #847),
//! the other process ends, or its timeout passes (0: none); a message
//! given up on is not delivered if it was not begun (#846).
//!
//! Messages that carry a pointer have what it points to copied into the
//! receiving process (`marshal`): WM_COPYDATA's data, the texts of
//! WM_SETTEXT, WM_SETTINGCHANGE, WM_DEVMODECHANGE and EM_REPLACESEL (in
//! the receiving window's form, ANSI or Unicode), the structures of
//! WM_GETMINMAXINFO, WM_SIZING and WM_MOVING (copied back, as WM_GETTEXT's
//! buffer is). Others pass their values as they are. As measured on
//! Windows Server 2022 and 2025 (`scripts/windows-oracle/spi1226.c` round
//! r1522, testdata/spi1522-windows.txt, #1522): those, and WM_HELP's
//! HELPINFO, are copied for SendMessage and SendMessageTimeout; PostMessage
//! and SendNotifyMessage to another process's window refuse them
//! (ERROR_MESSAGE_SYNC_ONLY, whatever lParam is), but SendNotifyMessage to
//! HWND_BROADCAST takes WM_SETTINGCHANGE and every window gets the text;
//! WM_NOTIFY to another process's window is refused (ERROR_ACCESS_DENIED).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::kernel::memory::GuestMemory;
use crate::win32::{kobj, ApiContext};

pub const WM_SETTEXT: u32 = 0x000C;
pub const WM_GETTEXT: u32 = 0x000D;
/// WM_SETTINGCHANGE (WM_WININICHANGE): lParam a section's name.
pub const WM_SETTINGCHANGE: u32 = 0x001A;
/// WM_DEVMODECHANGE: lParam a device's name.
pub const WM_DEVMODECHANGE: u32 = 0x001B;
/// WM_GETMINMAXINFO: lParam a MINMAXINFO (five POINTs, 40 bytes).
pub const WM_GETMINMAXINFO: u32 = 0x0024;
/// WM_NOTIFY: lParam an NMHDR, which Windows does not copy.
pub const WM_NOTIFY: u32 = 0x004E;
/// WM_HELP: lParam a HELPINFO.
pub const WM_HELP: u32 = 0x0053;
/// EM_REPLACESEL: lParam the text.
pub const EM_REPLACESEL: u32 = 0x00C2;
/// LB_ADDSTRING: lParam the text (or, for an owner-drawn list without
/// LBS_HASSTRINGS, the item's data).
pub const LB_ADDSTRING: u32 = 0x0180;
/// WM_SIZING and WM_MOVING: lParam a RECT.
pub const WM_SIZING: u32 = 0x0214;
pub const WM_MOVING: u32 = 0x0216;
/// ERROR_ACCESS_DENIED.
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_RENDERFORMAT: u32 = 0x0305;
/// HWND_BROADCAST.
pub const BROADCAST: u32 = 0xFFFF;
/// ERROR_INVALID_WINDOW_HANDLE.
pub const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
/// ERROR_TIMEOUT.
pub const ERROR_TIMEOUT: u32 = 1460;
/// ERROR_MESSAGE_SYNC_ONLY: a message with a pointer cannot be posted.
pub const ERROR_MESSAGE_SYNC_ONLY: u32 = 1159;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// SendMessage: the sender waits for the answer.
    Sent,
    /// SendNotifyMessage (and broadcasts): delivered as sent, not waited for.
    Notify,
    /// SendMessageCallback (#857): delivered as sent, its answer taken
    /// by the sender when it next looks for messages.
    Callback,
    /// PostMessage: into the window's thread's queue.
    Posted,
    /// Not a message: another process's `SetForegroundWindow` of the
    /// window. `wparam` 1: it has the foreground now, its thread activates
    /// it; 0: the rules refused, its taskbar button flashes.
    Activate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    /// The sending process and thread.
    pub from: u32,
    pub thread: u32,
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
    /// The high halves of a 64-bit sender's wParam and lParam (#857).
    pub high: (u32, u32),
    pub wide: bool,
    pub kind: Kind,
    /// What `lparam` points to, copied (see [`marshal`]).
    pub data: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub result: u32,
    /// The high half of a 64-bit procedure's result (#857).
    pub high: u32,
    /// No answer: the window, or its thread, went with the message
    /// waiting or being carried out (#857).
    pub gone: bool,
    /// What the receiver left in a buffer the sender gave (WM_GETTEXT).
    pub data: Option<Vec<u8>>,
}

/// Messages waiting in inboxes (a cheap look before taking the lock).
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// Answers waiting to be taken by their senders.
static ANSWERS: AtomicUsize = AtomicUsize::new(0);

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_MSG").is_some() || std::env::var_os("OTW_TRACE_IPC").is_some()
}

/// The process another process's window belongs to: None for this
/// process's own windows (and the desktop's).
pub fn other_process(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    if hwnd == 0 || hwnd == BROADCAST || hwnd == crate::win32::user::DESKTOP_HWND {
        return None;
    }
    let me = ctx.shared.borrow().pid;
    if ctx.shared.borrow().gui.window(hwnd).is_some() {
        return None;
    }
    kobj::window_process(hwnd).filter(|&pid| pid != me)
}

/// What a message's `lparam` points to, read from the sender's memory
/// (`read(address, length)`), to be copied into the receiver's. None
/// when the message carries no pointer (or a null one). `x64`: the
/// sender is a 64-bit process (its structures have 64-bit pointers).
pub fn marshal(message: u32, wparam: u32, lparam: u32, wide: bool, x64: bool, read: &mut dyn FnMut(u32, u32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    if lparam == 0 {
        return None;
    }
    match message {
        // COPYDATASTRUCT { ULONG_PTR dwData; DWORD cbData; PVOID lpData }:
        // 12 bytes in a 32-bit process, 24 in a 64-bit one (dwData and
        // lpData 8 bytes, cbData padded to 8). Copied as dwData (8 bytes),
        // cbData (4) and the data, whatever the layout, so that either
        // kind of process can receive it (#120).
        WM_COPYDATA => {
            let (size_at, pointer_at, header_len) = if x64 { (8, 16, 24) } else { (4, 8, 12) };
            let header = read(lparam, header_len)?;
            let word = |at: usize| header.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
            let dw_data = if x64 { u64::from_le_bytes(header.get(0..8)?.try_into().ok()?) } else { word(0)? as u64 };
            let size = word(size_at)?;
            // Guest pointers are below 4 GiB (the high half of a 64-bit
            // one is 0).
            let at = word(pointer_at)?;
            let mut out = dw_data.to_le_bytes().to_vec();
            out.extend_from_slice(&size.to_le_bytes());
            if size > 0 && at != 0 {
                out.extend(read(at, size.min(64 << 20))?);
            }
            Some(out)
        }
        // The text, with its terminating zero: WM_SETTINGCHANGE's section
        // ("Environment", "intl", "Policy", ...) and WM_DEVMODECHANGE's
        // device name too (#1522); the receiving window gets it in its own
        // form, ANSI or Unicode (`unicode::convert_message`).
        // (A value below 64 KiB is no pointer: it goes as it is.)
        WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL if lparam < 0x10000 => None,
        WM_SETTEXT | WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL => {
            let unit = if wide { 2 } else { 1 };
            let mut out = Vec::new();
            let mut at = lparam;
            loop {
                let chunk = read(at, unit)?;
                out.extend_from_slice(&chunk);
                if chunk.iter().all(|&b| b == 0) || out.len() > 1 << 20 {
                    break;
                }
                at += unit;
            }
            Some(out)
        }
        // A buffer of `wparam` characters for the answer.
        WM_GETTEXT => Some(vec![0; (wparam.min(1 << 20) * if wide { 2 } else { 1 }) as usize]),
        // MINMAXINFO and RECT, the same in either kind of process; what
        // the receiver leaves in them comes back (`copied_back`).
        WM_GETMINMAXINFO => read(lparam, 40),
        WM_SIZING | WM_MOVING => read(lparam, 16),
        _ => None,
    }
}

/// Lay out a marshalled `data` in the receiver at `at` (`x64`: a 64-bit
/// receiver): the bytes to write there and the `lparam` the window
/// procedure gets.
pub fn unmarshal(message: u32, data: &[u8], at: u32, x64: bool) -> (Vec<u8>, u32) {
    match message {
        WM_COPYDATA => {
            // The header in the receiver's layout, then the data, the
            // header's pointer to it fixed up.
            let field = |range: std::ops::Range<usize>| {
                let mut bytes = data.get(range.clone()).unwrap_or(&[]).to_vec();
                bytes.resize(range.len(), 0);
                bytes
            };
            let (dw_data, size, bytes) = (field(0..8), field(8..12), data.get(12..).unwrap_or(&[]));
            let header_len = if x64 { 24 } else { 12 };
            let pointer = if bytes.is_empty() { 0 } else { at + header_len };
            let mut out = Vec::with_capacity(header_len as usize + bytes.len());
            if x64 {
                out.extend_from_slice(&dw_data);
                out.extend_from_slice(&size);
                out.extend_from_slice(&[0; 4]);
                out.extend_from_slice(&(pointer as u64).to_le_bytes());
            } else {
                out.extend_from_slice(&dw_data[..4]);
                out.extend_from_slice(&size);
                out.extend_from_slice(&pointer.to_le_bytes());
            }
            out.extend_from_slice(bytes);
            (out, at)
        }
        _ => (data.to_vec(), at),
    }
}

/// Whether the sender gets the receiver's buffer back.
pub fn copied_back(message: u32) -> bool {
    matches!(message, WM_GETTEXT | WM_GETMINMAXINFO | WM_SIZING | WM_MOVING)
}

/// Whether PostMessage (and SendNotifyMessage to one window) of `message`
/// to another process is refused with ERROR_MESSAGE_SYNC_ONLY, whatever
/// its lParam (WM_SETTINGCHANGE with lParam 0 too), as measured on
/// Windows (#1522): the messages whose lParam points at something.
pub fn sync_only(message: u32) -> bool {
    matches!(
        message,
        WM_SETTEXT | WM_GETTEXT | WM_SETTINGCHANGE | WM_DEVMODECHANGE | WM_GETMINMAXINFO | WM_COPYDATA | WM_HELP | EM_REPLACESEL | LB_ADDSTRING | WM_SIZING | WM_MOVING
    )
}

/// Put a message in `target`'s inbox and wake its threads waiting for
/// messages. Its id.
pub fn deliver_to(target: u32, mut message: Message) -> u64 {
    let id = kobj::with(|k| {
        k.next_message += 1;
        message.id = k.next_message;
        let id = message.id;
        k.inbox.entry(target).or_default().push_back(message);
        WAITING.fetch_add(1, Ordering::SeqCst);
        id
    });
    kobj::wake(target, kobj::KEY_MESSAGES);
    id
}

/// Take what other processes sent and posted to this process's windows:
/// posted messages into the queue, sent ones among those its threads
/// deliver (`user::deliver_sent`). Returns whether there were any.
pub fn take(ctx: &ApiContext) -> bool {
    // Frames other processes drew for this one's windows, and its
    // windows' geometry for them (#206).
    crate::win32::embed::take(ctx);
    if WAITING.load(Ordering::SeqCst) == 0 {
        return false;
    }
    let me = ctx.shared.borrow().pid;
    let arrived: Vec<Message> = kobj::with(|k| {
        let list: Vec<Message> = k.inbox.remove(&me).map(Vec::from).unwrap_or_default();
        WAITING.fetch_sub(list.len(), Ordering::SeqCst);
        list
    });
    if arrived.is_empty() {
        return false;
    }
    // A 64-bit program's posted values wider than 32 bits (#857).
    let mut wide_posts: Vec<(u32, u32, u64, u64)> = Vec::new();
    let mut shared = ctx.shared.borrow_mut();
    let x64 = shared.x64;
    let now = shared.ticks();
    for mut message in arrived {
        let whole = if x64 { (u64::from(message.high.0) << 32 | u64::from(message.wparam), u64::from(message.high.1) << 32 | u64::from(message.lparam)) } else { (u64::from(message.wparam), u64::from(message.lparam)) };
        // The shell's ask (clipboard history, #670) for a format rendered
        // meanwhile (another process asked first): not rendered again.
        if message.message == WM_RENDERFORMAT && message.from == 0 && message.kind == Kind::Sent {
            use crate::win32::clipboard::ClipFormat;
            let format = match &message.data {
                Some(name) => ClipFormat::Named(String::from_utf8_lossy(name).into_owned()),
                None => ClipFormat::Standard(message.wparam),
            };
            if !shared.clipboard.system.with(|s| s.delayed.contains(&format)) {
                if trace() {
                    eprintln!("[xmsg {me:#x}] the shell's WM_RENDERFORMAT of {format:?}: rendered already");
                }
                answer(message.from, message.thread, message.id, Reply::default());
                continue;
            }
        }
        // A registered clipboard format to render, by name: this
        // process's number for it.
        if message.message == WM_RENDERFORMAT {
            if let Some(name) = message.data.take() {
                message.wparam = format_number(&mut shared.gui.atoms, &String::from_utf8_lossy(&name));
            }
        }
        if trace() {
            eprintln!(
                "[xmsg {me:#x}] {:?} {:#x} to {:#x} from process {:#x} (w={:#x} l={:#x})",
                message.kind, message.message, message.hwnd, message.from, message.wparam, message.lparam
            );
        }
        // The system's look changed (#552): the frames follow, whatever
        // the windows do with the message.
        if crate::win32::theme::is_change(&message) || crate::win32::access::is_look_change(&message) {
            crate::win32::theme::frames_follow(&mut shared.gui);
        }
        // A broadcast reaches each top-level window here (a posted one
        // those no window owns; none reaches a message-only one, #871).
        let targets: Vec<u32> = if message.hwnd == BROADCAST {
            crate::win32::user::broadcast_windows(&shared.gui, message.kind == Kind::Posted)
        } else {
            vec![message.hwnd]
        };
        match message.kind {
            // PostThreadMessage from another process: `thread` is the
            // thread it is for.
            Kind::Posted if message.hwnd == 0 => {
                let posted = crate::win32::GuestMessage { hwnd: 0, message: message.message, wparam: message.wparam, lparam: message.lparam };
                shared.gui.thread_posted.push_back((message.thread, posted));
            }
            Kind::Activate => {
                let Some(top) = shared.gui.top_level_for(message.hwnd) else { continue };
                if message.wparam != 0 {
                    // SetForegroundWindow activates a minimized window
                    // without restoring it (#698).
                    shared.gui.pending_activate = Some(top);
                    shared.gui.pending_restore = false;
                } else if !shared.gui.flashing.contains(&top) && shared.gui.active_hwnd != top {
                    shared.gui.flashing.push(top);
                }
                shared.gui.mark_dirty();
            }
            Kind::Posted => {
                // A window destroyed meanwhile takes its messages with it
                // (#445).
                let targets: Vec<u32> = targets.into_iter().filter(|&hwnd| shared.gui.window(hwnd).is_some()).collect();
                for hwnd in targets {
                    shared.gui.posted.push_back(crate::win32::GuestMessage { hwnd, message: message.message, wparam: message.wparam, lparam: message.lparam });
                    wide_posts.push((hwnd, message.message, whole.0, whole.1));
                }
            }
            Kind::Sent | Kind::Notify | Kind::Callback => {
                for (index, hwnd) in targets.into_iter().enumerate() {
                    // Only the first copy of a waited-for message answers.
                    let answers = message.kind != Kind::Notify && index == 0;
                    // (Each copy of a broadcast its own key: delivering one
                    // takes its copy of the data with it, #1522.)
                    let key = if index == 0 {
                        message.id
                    } else {
                        kobj::with(|k| {
                            k.next_message += 1;
                            k.next_message
                        })
                    };
                    shared.gui.remote.insert(key, Incoming { from: message.from, thread: message.thread, data: message.data.clone(), answers });
                    shared.gui.next_sent += 1;
                    let id = shared.gui.next_sent;
                    shared.gui.sent.push(crate::win32::SentMessage {
                        id,
                        notify: !answers,
                        to: 0,
                        from: 0,
                        hwnd,
                        message: message.message,
                        wparam: message.wparam,
                        lparam: message.lparam,
                        wide: message.wide,
                        taken: false,
                        result: None,
                        whole: (whole.0, whole.1, 0),
                        since: now,
                        remote: key,
                        // (A marker: InSendMessageEx says ISMEX_CALLBACK.)
                        callback: (message.kind == Kind::Callback).then_some((0, 0)),
                        destroys: false,
                    });
                }
            }
        }
    }
    drop(shared);
    for (hwnd, message, wparam, lparam) in wide_posts {
        crate::win32::x64::in_flight(ctx, hwnd, message, wparam, lparam);
    }
    true
}

/// This process's number of the registered clipboard format `name`
/// (registered now if it was not), as RegisterClipboardFormat gives it.
pub fn format_number(atoms: &mut Vec<String>, name: &str) -> u32 {
    let index = match atoms.iter().position(|a| a.eq_ignore_ascii_case(name)) {
        Some(index) => index,
        None => {
            atoms.push(name.to_string());
            atoms.len() - 1
        }
    };
    0xC000 + index as u32
}

/// What this process keeps about a message another process sent it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Incoming {
    pub from: u32,
    pub thread: u32,
    pub data: Option<Vec<u8>>,
    /// The sender waits for the answer.
    pub answers: bool,
}

/// The wake-up key of a thread waiting for an answer (`user`'s, for
/// threads of one process, too).
pub fn answer_key(thread: u32) -> u32 {
    0xFFFF_0000 | (thread & 0xFFFF)
}

/// Deliver a message another process sent to a window of this one, on
/// the window's thread: its data copied in, the window procedure called
/// (`call(lparam)`), the answer (and a buffer to copy back) handed to the
/// sender. `call` gives the window procedure's result, whole, or None
/// when the window is no more. Returns the result.
pub fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, message: u32, lparam: u32, call: &mut dyn FnMut(&ApiContext, &mut dyn GuestMemory, u32) -> Option<u64>) -> u64 {
    // (Kept while the procedure runs: ReplyMessage answers it early.)
    let incoming = ctx.shared.borrow().gui.remote.get(&id).cloned().unwrap_or_default();
    let mut block = 0;
    let mut out_len = 0;
    let lparam = match &incoming.data {
        Some(data) => {
            let size = (data.len() as u32 + 24).max(16);
            block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if block == 0 {
                lparam
            } else {
                let (bytes, at) = unmarshal(message, data, block, memory.ptr_size() == 8);
                out_len = data.len() as u32;
                let _ = memory.write_bytes(block, &bytes);
                at
            }
        }
        None => lparam,
    };
    let result = call(ctx, memory, lparam);
    let back = (block != 0 && copied_back(message)).then(|| memory.read_bytes(block, out_len as usize).unwrap_or_default());
    if block != 0 {
        ctx.shared.borrow_mut().heap.free(block);
    }
    // Not answered a second time after ReplyMessage (#847): the
    // procedure's own result is dropped.
    let unanswered = ctx.shared.borrow_mut().gui.remote.remove(&id).is_some_and(|i| i.answers);
    if unanswered {
        let reply = match result {
            Some(whole) => Reply { result: whole as u32, high: (whole >> 32) as u32, gone: false, data: back },
            None => Reply { gone: true, ..Reply::default() },
        };
        answer(incoming.from, incoming.thread, id, reply);
    }
    result.unwrap_or(0)
}

/// The thread carrying out (or due to carry out) another process's
/// message `id` ended, its windows with it (#857): the sender is told
/// that nothing answers.
pub fn receiver_gone(ctx: &ApiContext, id: u64) {
    let incoming = ctx.shared.borrow_mut().gui.remote.remove(&id);
    if let Some(incoming) = incoming.filter(|i| i.answers) {
        answer(incoming.from, incoming.thread, id, Reply { gone: true, ..Reply::default() });
    }
}

/// Whether the sender of the message `id` this process is carrying out
/// stopped waiting for it (#857): InSendMessageEx says ISMEX_REPLIED
/// then, and ReplyMessage is refused.
pub fn sender_gave_up(id: u64) -> bool {
    kobj::with(|k| k.abandoned.contains(&id))
}

/// ReplyMessage inside another process's message `id` (#847): its sender
/// has `result` now, while the procedure goes on. Whether it was waiting
/// for one still.
pub fn reply_now(ctx: &ApiContext, id: u64, result: u64) -> bool {
    let waiting = {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.remote.get_mut(&id).filter(|i| i.answers).map(|incoming| {
            incoming.answers = false;
            (incoming.from, incoming.thread)
        })
    };
    let Some((from, thread)) = waiting else { return false };
    if sender_gave_up(id) {
        return false;
    }
    answer(from, thread, id, Reply { result: result as u32, high: (result >> 32) as u32, gone: false, data: None });
    true
}

/// Whether the sender of message `id` gave up on it (SendMessageTimeout's
/// time passed, #846) before this process carried it out: it is not
/// delivered then, as Windows takes such a message back.
pub fn given_up(ctx: &ApiContext, id: u64) -> bool {
    let gone = kobj::with(|k| k.abandoned.remove(&id));
    if gone {
        ctx.shared.borrow_mut().gui.remote.remove(&id);
    }
    gone
}

/// Hand the sender its answer and wake it (unless it stopped waiting).
fn answer(from: u32, thread: u32, id: u64, reply: Reply) {
    kobj::with(|k| {
        if !k.abandoned.remove(&id) {
            k.replies.insert(id, reply);
            ANSWERS.fetch_add(1, Ordering::SeqCst);
        }
    });
    kobj::wake(from, kobj::KEY_WAKE | answer_key(thread) as u64);
    // (A SendMessageCallback sender takes it when it looks for messages.)
    kobj::wake(from, kobj::KEY_MESSAGES);
}

/// Take the answer to message `id`, if it came.
pub fn take_answer(id: u64) -> Option<Reply> {
    if ANSWERS.load(Ordering::SeqCst) == 0 {
        return None;
    }
    kobj::with(|k| {
        let reply = k.replies.remove(&id);
        if reply.is_some() {
            ANSWERS.fetch_sub(1, Ordering::SeqCst);
        }
        reply
    })
}

/// The sender gave up on message `id`: it is not delivered if it still
/// waits, and its answer is dropped if it comes.
pub fn abandon(target: u32, id: u64) {
    kobj::with(|k| {
        let mut removed = false;
        if let Some(inbox) = k.inbox.get_mut(&target) {
            let before = inbox.len();
            inbox.retain(|m| m.id != id);
            removed = inbox.len() != before;
        }
        if removed {
            WAITING.fetch_sub(1, Ordering::SeqCst);
        } else if k.replies.remove(&id).is_some() {
            ANSWERS.fetch_sub(1, Ordering::SeqCst);
        } else {
            k.abandoned.insert(id);
        }
    });
}

/// A process ended: what was sent to it is answered with nothing.
pub fn process_ended(k: &mut kobj::Kernel, pid: u32) {
    if let Some(inbox) = k.inbox.remove(&pid) {
        WAITING.fetch_sub(inbox.len(), Ordering::SeqCst);
    }
}

/// How a send to another process ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The procedure's result (or what it gave ReplyMessage), whole.
    Answered(u64),
    /// The window's process is gone (or never was).
    NoWindow,
    /// The window, its thread or its process went while the sender
    /// waited (#857).
    Gone,
    TimedOut,
    /// SMTO_ABORTIFHUNG, and the window's thread is not responding: not
    /// sent at all (#871).
    Hung,
    /// The thread came off the CPU: the call is made again later (and
    /// finds its message on its way).
    Again,
}

/// SendMessage (`timeout` None) or SendMessageTimeout to a window of
/// process `target`: wait for the answer.
pub fn send(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, wide: bool, args: [u32; 4], timeout: Option<u32>) -> Sent {
    send_carrying(ctx, memory, target, wide, args, timeout, None)
}

/// `send`, with `carried` (when given) as what the message carries in
/// place of what `marshal` would copy: WM_RENDERFORMAT of a registered
/// clipboard format carries its name, since atom numbers are each
/// process's own, and the receiver finds its own number for it (`take`).
pub fn send_carrying(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, wide: bool, args: [u32; 4], timeout: Option<u32>, carried: Option<Vec<u8>>) -> Sent {
    send_with(ctx, memory, target, wide, args, 0, timeout, carried)
}

/// SendMessageTimeout's flags, as `user` has them.
const SMTO_BLOCK: u32 = 0x0001;
const SMTO_ABORTIFHUNG: u32 = 0x0002;
const SMTO_NOTIMEOUTIFNOTHUNG: u32 = 0x0008;

/// `send_carrying` with SendMessageTimeout's `flags` (#857), as measured
/// on Windows from another process (sendmsg.c `process`, testdata/
/// sendmsg-process-windows.txt): SMTO_BLOCK keeps what is sent to the
/// waiting thread from it meanwhile; SMTO_NOTIMEOUTIFNOTHUNG keeps no
/// time at all (an answer that comes after the time leaves ERROR_TIMEOUT
/// behind). A thread that is not responding (it has not looked for
/// messages for 5 s: IsHungAppWindow TRUE) is one for both hung flags as
/// it is for a window of the sender's own process (#871, `sendmsg.exe
/// process 513`, testdata/sendmsg-process-started-windows.txt):
/// SMTO_ABORTIFHUNG gives up at once, without an error code, and
/// SMTO_NOTIMEOUTIFNOTHUNG keeps the time limit. Not so while the
/// receiving process is still starting (#880, `procs::Heartbeat::
/// starting`: no window of it was activated yet and it began less than
/// 31 s ago), which is how sendmsg.c's receiver was when #857 measured
/// this: Windows then takes the thread for responding however long it
/// has not looked, though IsHungAppWindow says TRUE, so SMTO_ABORTIFHUNG
/// waits its whole time and SMTO_NOTIMEOUTIFNOTHUNG until the thread
/// looks again (testdata/sendmsg-process-windows.txt).
#[allow(clippy::too_many_arguments)]
pub fn send_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, wide: bool, args: [u32; 4], flags: u32, timeout: Option<u32>, carried: Option<Vec<u8>>) -> Sent {
    let [hwnd, message, wparam, lparam] = args;
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    // The call made again after the thread came off the CPU finds its
    // message already sent.
    let pending = ctx.shared.borrow().gui.remote_sends.iter().find(|p| p.thread == thread && p.hwnd == hwnd && p.message == message).copied();
    // (Not responding, and past its start: a process that is still
    // starting is not taken for hung by another process's send, #880.)
    let hung = || {
        let now = crate::win32::procs::now();
        crate::win32::procs::window_hung(target, hwnd, now) && !crate::win32::procs::starting(target, now)
    };
    let pending = match pending {
        Some(pending) => pending,
        None => {
            if !kobj::with(|k| k.answers(target)) {
                return Sent::NoWindow;
            }
            if flags & SMTO_ABORTIFHUNG != 0 && hung() {
                return Sent::Hung;
            }
            let x64 = memory.ptr_size() == 8;
            let data = match carried {
                Some(carried) => Some(carried),
                None => marshal(message, wparam, lparam, wide, x64, &mut |at, len| memory.read_bytes(at, len as usize)),
            };
            let id = deliver_to(target, Message { id: 0, high: high_halves(ctx, message, wparam, lparam), from: me, thread, hwnd, message, wparam, lparam, wide, kind: Kind::Sent, data });
            if trace() {
                eprintln!("[xmsg {me:#x}] thread {thread} sends {message:#x} to {hwnd:#x} of process {target:#x} (id {id})");
            }
            let since = ctx.shared.borrow().ticks();
            let pending = Pending { target, thread, hwnd, message, id, since };
            ctx.shared.borrow_mut().gui.remote_sends.push(pending);
            pending
        }
    };
    let finish = |ctx: &ApiContext| ctx.shared.borrow_mut().gui.remote_sends.retain(|p| p.id != pending.id);
    loop {
        // What is sent to this thread's windows meanwhile (perhaps by the
        // very window it waits for) is delivered, but not with SMTO_BLOCK.
        if flags & SMTO_BLOCK == 0 {
            crate::win32::user::deliver_sent(ctx, memory);
        }
        let waited = ctx.shared.borrow().ticks().saturating_sub(pending.since);
        if let Some(reply) = take_answer(pending.id) {
            finish(ctx);
            if reply.gone {
                return Sent::Gone;
            }
            if let Some(data) = reply.data.filter(|_| lparam != 0) {
                let _ = memory.write_bytes(lparam, &data);
            }
            if flags & SMTO_NOTIMEOUTIFNOTHUNG != 0 && timeout.is_some_and(|limit| waited >= limit as u64) {
                ctx.shared.borrow_mut().last_error = ERROR_TIMEOUT;
            }
            return Sent::Answered(u64::from(reply.high) << 32 | u64::from(reply.result));
        }
        // Its process ended, or its window went (its thread ended) with
        // the message still waiting for the process to take it in.
        let gone = kobj::with(|k| !k.answers(target) || (k.window_process(hwnd) != Some(target) && k.inbox.get(&target).is_some_and(|inbox| inbox.iter().any(|m| m.id == pending.id))));
        if gone {
            finish(ctx);
            abandon(target, pending.id);
            return Sent::Gone;
        }
        if timeout.is_some_and(|limit| waited >= limit as u64) && (flags & SMTO_NOTIMEOUTIFNOTHUNG == 0 || hung()) {
            finish(ctx);
            abandon(target, pending.id);
            return Sent::TimedOut;
        }
        if memory.stopping() {
            finish(ctx);
            abandon(target, pending.id);
            return Sent::NoWindow;
        }
        let nap = timeout.map_or(20, |limit| (limit as u64).saturating_sub(waited).clamp(1, 20) as u32);
        if crate::win32::sync::nap(ctx, memory, answer_key(thread), nap) == crate::win32::sync::Nap::OffCpu {
            return Sent::Again;
        }
    }
}

/// The high halves of the wParam and lParam of the 64-bit program's call
/// in progress (0 for a 32-bit one).
fn high_halves(ctx: &ApiContext, message: u32, wparam: u32, lparam: u32) -> (u32, u32) {
    let (w, l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    ((w >> 32) as u32, (l >> 32) as u32)
}

/// SendMessageCallback to the window `hwnd` of process `target` (#857):
/// the message goes as a sent one that nobody waits for; its id, for the
/// sender to take the answer by when it next looks for messages
/// (`user::send_callbacks`). None: the process is gone.
pub fn send_callback(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, wide: bool, args: [u32; 4]) -> Option<u64> {
    let [hwnd, message, wparam, lparam] = args;
    if !kobj::with(|k| k.answers(target)) {
        return None;
    }
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let x64 = memory.ptr_size() == 8;
    let data = marshal(message, wparam, lparam, wide, x64, &mut |at, len| memory.read_bytes(at, len as usize));
    Some(deliver_to(target, Message { id: 0, high: high_halves(ctx, message, wparam, lparam), from: me, thread, hwnd, message, wparam, lparam, wide, kind: Kind::Callback, data }))
}

#[cfg(test)]
std::thread_local! {
    /// The unit tests run side by side in one process and share the
    /// system's registry of windows: a test's sent broadcasts reach other
    /// processes only where the test says which (or one test would wait
    /// for the windows another left behind); what a test that names its
    /// processes broadcasts without waiting stays among them too.
    pub static TEST_REACH: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The windows of other processes a broadcast `me` sends goes to, each
/// with its process, the newest first (#871): `kobj::broadcast_targets`
/// of the processes it may use the windows of (its desktop's, its
/// job's: `sandbox`).
pub fn broadcast_reach(me: u32) -> Vec<(u32, u32)> {
    let mut targets = kobj::with(|k| k.broadcast_targets(me, false));
    targets.retain(|&(_, pid)| crate::win32::sandbox::may_reach(me, pid));
    #[cfg(test)]
    TEST_REACH.with(|reach| targets.retain(|(_, pid)| reach.borrow().contains(pid)));
    targets
}

/// The process `thread` waits for an answer from to `message` for
/// `hwnd`, if it does.
pub fn waited_for(ctx: &ApiContext, thread: u32, hwnd: u32, message: u32) -> Option<u32> {
    ctx.shared.borrow().gui.remote_sends.iter().find(|p| p.thread == thread && p.hwnd == hwnd && p.message == message).map(|p| p.target)
}

/// Whether process `pid` still runs (its windows can answer).
pub fn answers(pid: u32) -> bool {
    kobj::with(|k| k.answers(pid))
}

/// A message this process's thread sent to another process and waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The process it went to.
    pub target: u32,
    pub thread: u32,
    pub hwnd: u32,
    pub message: u32,
    pub id: u64,
    pub since: u64,
}

/// `SetForegroundWindow` of `hwnd`, a window of process `target`: its
/// thread activates it (`taken`: the caller could give it the
/// foreground) or flashes its taskbar button.
pub fn activate_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, hwnd: u32, taken: bool) {
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    deliver_to(target, Message { id: 0, high: (0, 0), from: me, thread, hwnd, message: 0, wparam: taken as u32, lparam: 0, wide: false, kind: Kind::Activate, data: None });
}

/// PostMessage (`kind` Posted) or SendNotifyMessage to a window of process
/// `target`; a broadcast (`target` None) reaches every other process's
/// top-level windows. Whether it went.
pub fn post(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: Option<u32>, kind: Kind, wide: bool, args: [u32; 4]) -> Result<(), u32> {
    let [hwnd, message, wparam, lparam] = args;
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let data = match kind {
        Kind::Posted => None,
        _ => {
            let x64 = memory.ptr_size() == 8;
            marshal(message, wparam, lparam, wide, x64, &mut |at, len| memory.read_bytes(at, len as usize))
        }
    };
    // An NMHDR is not copied: refused (#1522).
    if target.is_some() && message == WM_NOTIFY && kind != Kind::Activate {
        return Err(ERROR_ACCESS_DENIED);
    }
    // A pointer means nothing in another process's queue; nor is it
    // copied for SendNotifyMessage to one window, though it is for one
    // to HWND_BROADCAST (#1522).
    if sync_only(message) && (kind == Kind::Posted || (kind == Kind::Notify && target.is_some())) {
        return Err(ERROR_MESSAGE_SYNC_ONLY);
    }
    let mut targets: Vec<u32> = match target {
        Some(pid) => {
            if !kobj::with(|k| k.running(pid)) {
                return Err(ERROR_INVALID_WINDOW_HANDLE);
            }
            vec![pid]
        }
        None => kobj::with(|k| {
            // Every other running process that has windows.
            let mut pids = k.window_owners();
            pids.retain(|&pid| pid != me && k.running(pid));
            pids
        }),
    };
    // Only the windows it may use (its desktop's, its job's: `sandbox`).
    if target.is_none() {
        targets.retain(|&pid| crate::win32::sandbox::may_reach(me, pid));
        // (A test that names its processes: those alone.)
        #[cfg(test)]
        TEST_REACH.with(|reach| targets.retain(|pid| reach.borrow().is_empty() || reach.borrow().contains(pid)));
    }
    for pid in targets {
        if trace() {
            eprintln!("[xmsg {me:#x}] {kind:?} {message:#x} to {hwnd:#x} of process {pid:#x}");
        }
        deliver_to(pid, Message { id: 0, high: high_halves(ctx, message, wparam, lparam), from: me, thread, hwnd, message, wparam, lparam, wide, kind, data: data.clone() });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_reader(memory: &std::collections::HashMap<u32, u8>) -> impl FnMut(u32, u32) -> Option<Vec<u8>> + '_ {
        move |at, len| (0..len).map(|i| memory.get(&(at + i)).copied()).collect()
    }

    fn put(memory: &mut std::collections::HashMap<u32, u8>, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            memory.insert(at + i as u32, b);
        }
    }

    #[test]
    fn copydata_is_copied_with_its_header() {
        let mut memory = std::collections::HashMap::new();
        // COPYDATASTRUCT { dwData 7, cbData 3, lpData 0x2000 } at 0x1000.
        put(&mut memory, 0x1000, &[7, 0, 0, 0, 3, 0, 0, 0, 0x00, 0x20, 0, 0]);
        put(&mut memory, 0x2000, b"abc");
        let data = marshal(WM_COPYDATA, 0, 0x1000, false, false, &mut memory_reader(&memory)).unwrap();
        // dwData (8 bytes), cbData, the data.
        assert_eq!(data, [7, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, b'a', b'b', b'c']);
        // In the receiver at 0x9000: the header points at the data after it.
        let (bytes, lparam) = unmarshal(WM_COPYDATA, &data, 0x9000, false);
        assert_eq!(lparam, 0x9000);
        assert_eq!(bytes, [7, 0, 0, 0, 3, 0, 0, 0, 0x0C, 0x90, 0, 0, b'a', b'b', b'c']);
    }

    #[test]
    fn copydata_without_data_has_a_null_pointer() {
        let mut memory = std::collections::HashMap::new();
        put(&mut memory, 0x1000, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let data = marshal(WM_COPYDATA, 0, 0x1000, false, false, &mut memory_reader(&memory)).unwrap();
        let (bytes, _) = unmarshal(WM_COPYDATA, &data, 0x9000, false);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let (bytes, _) = unmarshal(WM_COPYDATA, &data, 0x9000, true);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    /// A 64-bit COPYDATASTRUCT { dwData, cbData, (padding), lpData }.
    fn copydata64(dw_data: u64, size: u32, at: u64) -> Vec<u8> {
        let mut header = dw_data.to_le_bytes().to_vec();
        header.extend_from_slice(&size.to_le_bytes());
        header.extend_from_slice(&[0xCC; 4]);
        header.extend_from_slice(&at.to_le_bytes());
        header
    }

    #[test]
    fn a_64_bit_programs_copydata_keeps_its_data() {
        // Issue #120: a second (64-bit) firefox.exe sends its command line
        // in a WM_COPYDATA whose COPYDATASTRUCT has 64-bit fields. It was
        // read as the 32-bit one: cbData came from dwData's high half (0),
        // so the running Firefox got no command line, and lpData from
        // cbData.
        let mut memory = std::collections::HashMap::new();
        put(&mut memory, 0x1000, &copydata64(2, 5, 0x2000));
        put(&mut memory, 0x2000, b"-url\0");
        let data = marshal(WM_COPYDATA, 0, 0x1000, false, true, &mut memory_reader(&memory)).unwrap();
        assert_eq!(data, [2, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, b'-', b'u', b'r', b'l', 0]);
        // A 64-bit receiver at 0x9000 gets the 64-bit layout, its pointer
        // to the data that follows the 24-byte header.
        let (bytes, lparam) = unmarshal(WM_COPYDATA, &data, 0x9000, true);
        assert_eq!(lparam, 0x9000);
        let mut expected = copydata64(2, 5, 0x9018);
        expected[12..16].copy_from_slice(&[0; 4]);
        expected.extend_from_slice(b"-url\0");
        assert_eq!(bytes, expected);
        // A 32-bit receiver gets the 32-bit one.
        let (bytes, _) = unmarshal(WM_COPYDATA, &data, 0x9000, false);
        assert_eq!(bytes, [2, 0, 0, 0, 5, 0, 0, 0, 0x0C, 0x90, 0, 0, b'-', b'u', b'r', b'l', 0]);
    }

    #[test]
    fn a_32_bit_programs_copydata_reaches_a_64_bit_window() {
        let mut memory = std::collections::HashMap::new();
        put(&mut memory, 0x1000, &[9, 0, 0, 0, 2, 0, 0, 0, 0x00, 0x20, 0, 0]);
        put(&mut memory, 0x2000, b"ok");
        let data = marshal(WM_COPYDATA, 0, 0x1000, false, false, &mut memory_reader(&memory)).unwrap();
        let (bytes, _) = unmarshal(WM_COPYDATA, &data, 0x9000, true);
        let mut expected = copydata64(9, 2, 0x9018);
        expected[12..16].copy_from_slice(&[0; 4]);
        expected.extend_from_slice(b"ok");
        assert_eq!(bytes, expected);
    }

    #[test]
    fn settext_copies_the_text_and_its_end() {
        let mut memory = std::collections::HashMap::new();
        put(&mut memory, 0x1000, b"hi\0junk");
        assert_eq!(marshal(WM_SETTEXT, 0, 0x1000, false, false, &mut memory_reader(&memory)).unwrap(), b"hi\0");
        put(&mut memory, 0x3000, &[b'h', 0, b'i', 0, 0, 0, b'x', 0]);
        assert_eq!(marshal(WM_SETTEXT, 0, 0x3000, true, false, &mut memory_reader(&memory)).unwrap(), [b'h', 0, b'i', 0, 0, 0]);
    }

    /// #1522: WM_SETTINGCHANGE's section and WM_DEVMODECHANGE's device
    /// name are texts copied as WM_SETTEXT's is, ANSI or Unicode as the
    /// sender gave them, and laid out in the receiver as they are; a value
    /// below 64 KiB is no pointer.
    #[test]
    fn a_setting_change_carries_its_section_and_a_devmode_change_its_device() {
        let mut memory = std::collections::HashMap::new();
        let wide: Vec<u8> = "Environment\0junk".encode_utf16().flat_map(u16::to_le_bytes).collect();
        put(&mut memory, 0x1_0000, &wide);
        put(&mut memory, 0x2_0000, b"Env\xe9\0junk");
        for message in [WM_SETTINGCHANGE, WM_DEVMODECHANGE] {
            let data = marshal(message, 0, 0x1_0000, true, true, &mut memory_reader(&memory)).unwrap();
            assert_eq!(data, wide[..24], "{message:#x}: the Unicode text and its end");
            assert_eq!(unmarshal(message, &data, 0x9000, false), (data.clone(), 0x9000));
            assert_eq!(marshal(message, 0, 0x2_0000, false, false, &mut memory_reader(&memory)).unwrap(), b"Env\xe9\0");
            assert_eq!(marshal(message, 0x2F, 0x1234, true, false, &mut memory_reader(&memory)), None);
            assert_eq!(marshal(message, 0x2F, 0, true, false, &mut memory_reader(&memory)), None);
            assert!(!copied_back(message));
        }
    }

    #[test]
    fn gettext_gets_a_buffer_that_comes_back() {
        let memory = std::collections::HashMap::new();
        let mut read = memory_reader(&memory);
        assert_eq!(marshal(WM_GETTEXT, 5, 0x1000, true, false, &mut read).unwrap().len(), 10);
        assert_eq!(marshal(WM_GETTEXT, 5, 0x1000, false, false, &mut read).unwrap().len(), 5);
        assert!(copied_back(WM_GETTEXT) && !copied_back(WM_SETTEXT) && !copied_back(WM_COPYDATA));
    }

    #[test]
    fn values_pass_as_they_are() {
        let memory = std::collections::HashMap::new();
        assert_eq!(marshal(0x8004, 0x539, 0x1234, false, false, &mut memory_reader(&memory)), None);
        assert_eq!(marshal(WM_COPYDATA, 0, 0, false, false, &mut memory_reader(&memory)), None);
    }

    #[test]
    fn an_answer_reaches_its_sender_once() {
        answer(0x7001, 1, 0xABC0_0001, Reply { result: 0x666, ..Reply::default() });
        assert_eq!(take_answer(0xABC0_0001), Some(Reply { result: 0x666, ..Reply::default() }));
        assert_eq!(take_answer(0xABC0_0001), None);
    }

    #[test]
    fn an_answer_to_an_abandoned_send_is_dropped() {
        kobj::with(|k| {
            k.abandoned.insert(0xABC0_0002);
        });
        answer(0x7001, 1, 0xABC0_0002, Reply { result: 1, ..Reply::default() });
        assert_eq!(take_answer(0xABC0_0002), None);
    }
}
