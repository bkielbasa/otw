//! The system clipboard behind USER32's clipboard API and OLE's
//! `OleSetClipboard`/`OleGetClipboard`.
//!
//! Data is kept as host bytes, so it outlives the process that put it there.
//! Every process of a session shares one [`System`] clipboard (a child
//! process gets its parent's, the desktop gives each program the session's):
//! a process keeps a copy of its contents and takes the system's again when
//! another process changed them (`sync`), and gives the system its own when
//! it changes them (`publish`), which tells the windows listening
//! (`AddClipboardFormatListener`: WM_CLIPBOARDUPDATE; `SetClipboardViewer`:
//! WM_DRAWCLIPBOARD).
//!
//! Formats Windows synthesises are made on demand: `CF_UNICODETEXT`,
//! `CF_OEMTEXT` and `CF_LOCALE` from `CF_TEXT` (and the other way round),
//! `CF_BITMAP` and `CF_DIBV5` from `CF_DIB`, `CF_DIB` from `CF_DIBV5`,
//! and either metafile format from the other (`CF_ENHMETAFILE` from
//! `CF_METAFILEPICT` and the other way round).
//! Delayed rendering (`SetClipboardData(format, NULL)`) asks the owner for
//! the data with WM_RENDERFORMAT only when someone wants it, as Windows
//! does: a process of its own calls its window procedure, another one
//! sends it the message and waits for the answer (`xmsg::send`; the call
//! is made again if the waiting thread comes off the CPU). The owner's
//! window gets WM_RENDERALLFORMATS as it is destroyed with formats still
//! promised; what it leaves unrendered then is gone, as are the promises
//! of an owner whose process ended.
//! While a host display is attached, `CF_TEXT` is mirrored to the host's
//! X11 clipboard through `xclip`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    win32::gdi::{self, Bitmap, DibInfo, GdiObject},
    win32::gfx::Surface,
    win32::{read_cstr, write_cstr_at, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod host;
mod data;
mod ole;
mod hdrop;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod data_tests;
#[cfg(test)]
mod notify_tests;
#[cfg(test)]
mod delayed_tests;
#[cfg(test)]
mod ole_tests;
#[cfg(test)]
mod hdrop_tests;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod high_tests;

pub use self::{data::*, ole::*, hdrop::*};
use self::{host::*};

pub const CF_TEXT: u32 = 1;
pub const CF_BITMAP: u32 = 2;
pub const CF_METAFILEPICT: u32 = 3;
pub const CF_OEMTEXT: u32 = 7;
pub const CF_DIB: u32 = 8;
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_ENHMETAFILE: u32 = 14;
pub const CF_HDROP: u32 = 15;
pub const CF_LOCALE: u32 = 16;
pub const CF_DIBV5: u32 = 17;

pub const WM_RENDERFORMAT: u32 = 0x0305;
pub const WM_RENDERALLFORMATS: u32 = 0x0306;
pub const WM_DESTROYCLIPBOARD: u32 = 0x0307;
pub const WM_DRAWCLIPBOARD: u32 = 0x0308;
pub const WM_CHANGECBCHAIN: u32 = 0x030D;
pub const WM_CLIPBOARDUPDATE: u32 = 0x031D;

const TYMED_HGLOBAL: u32 = 1;
const TYMED_GDI: u32 = 16;
const TYMED_MFPICT: u32 = 32;
const TYMED_ENHMF: u32 = 64;

/// The medium OLE's clipboard data object gives format `cf` in (and the
/// one it lists in EnumFormatEtc): a bitmap as a GDI object, a metafile
/// picture as a METAFILEPICT, an enhanced metafile as its handle, the
/// rest in global memory (#658).
pub fn tymed_of(cf: u32) -> u32 {
    match cf {
        CF_BITMAP => TYMED_GDI,
        CF_METAFILEPICT => TYMED_MFPICT,
        CF_ENHMETAFILE => TYMED_ENHMF,
        _ => TYMED_HGLOBAL,
    }
}

/// A clipboard format that keeps its meaning across processes.
#[derive(Clone, Debug)]
pub enum ClipFormat {
    Standard(u32),
    /// Registered formats are identified by name, since atom numbers are
    /// per process. Windows compares the names without case (`HTML Format`
    /// and `html format` are one format) but keeps the spelling first
    /// registered (#520).
    Named(String),
}

impl PartialEq for ClipFormat {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Standard(a), Self::Standard(b)) => a == b,
            (Self::Named(a), Self::Named(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }
}

impl Eq for ClipFormat {}

/// The clipboard every process of a session sees.
#[derive(Debug, Default)]
pub struct System {
    pub entries: Vec<(ClipFormat, Vec<u8>)>,
    /// Formats promised with `SetClipboardData(format, NULL)`, not yet
    /// rendered.
    pub delayed: Vec<ClipFormat>,
    /// GetClipboardSequenceNumber: one more on every change.
    pub sequence: u32,
    /// The window that owns the contents (its process's), 0 for none.
    pub owner: u32,
    /// AddClipboardFormatListener's windows.
    pub listeners: Vec<u32>,
    /// The first window of the clipboard viewer chain (SetClipboardViewer).
    pub viewer: u32,
    /// The sequence number of the last change the listeners heard of: a
    /// change is whole then (the clipboard closed, every format there,
    /// promised ones rendered), so clipboard history looks at the
    /// contents only when this moves, never half-way through a copy
    /// whose "keep it private" format has not arrived yet.
    pub notified: u32,
    /// The process that made that change (0: the shell's own).
    pub changed_by: u32,
}

impl System {
    /// Put `entries` there as one whole change by the shell itself (no
    /// program owns them): the clipboard history's paste, the launcher's
    /// Copy. Returns the change's sequence number.
    pub fn replace(&mut self, entries: Vec<(ClipFormat, Vec<u8>)>) -> u32 {
        self.entries = entries;
        self.delayed.clear();
        self.owner = 0;
        self.sequence = self.sequence.wrapping_add(1);
        self.notified = self.sequence;
        self.changed_by = 0;
        self.sequence
    }
}

/// A session's clipboard, shared by its processes.
#[derive(Clone, Debug, Default)]
pub struct SystemClipboard(pub std::sync::Arc<std::sync::Mutex<System>>);

impl SystemClipboard {
    pub fn with<R>(&self, f: impl FnOnce(&mut System) -> R) -> R {
        let mut system = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut system)
    }

    /// Whether two processes share this clipboard.
    pub fn same(&self, other: &SystemClipboard) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }

    /// The shell's own change (clipboard history's paste, the launcher's
    /// Copy, a screenshot): `entries` there as one whole change no program
    /// owns, and every program told as another program's EmptyClipboard
    /// and CloseClipboard would tell it (#614): the window that owned the
    /// contents gets WM_DESTROYCLIPBOARD, the first window of the viewer
    /// chain WM_DRAWCLIPBOARD (both sent, not waited for: the shell is no
    /// program to wait in), and AddClipboardFormatListener's windows
    /// WM_CLIPBOARDUPDATE (posted). Windows gone meanwhile are dropped.
    /// Returns the change's sequence number (GetClipboardSequenceNumber).
    pub fn replace_from_shell(&self, entries: Vec<(ClipFormat, Vec<u8>)>) -> u32 {
        let (sequence, previous, listeners, viewer) = self.with(|s| {
            let previous = s.owner;
            let sequence = s.replace(entries);
            (sequence, previous, s.listeners.clone(), s.viewer)
        });
        let messages = shell_messages(previous, &listeners, viewer, crate::win32::kobj::window_process);
        for &(pid, hwnd, message, kind) in &messages {
            use crate::win32::xmsg::{deliver_to, Message};
            deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam: 0, lparam: 0, wide: true, kind, data: None });
        }
        let told = |hwnd: u32| messages.iter().any(|m| m.1 == hwnd);
        self.with(|s| {
            s.listeners.retain(|&hwnd| !listeners.contains(&hwnd) || told(hwnd));
            if s.viewer == viewer && viewer != 0 && !told(viewer) {
                s.viewer = 0;
            }
        });
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] the shell changed it: told {messages:x?}");
        }
        sequence
    }
}

/// A WM_RENDERFORMAT the shell sent the clipboard's owner for a promised
/// format (clipboard history keeps what was copied, #670): sent as
/// another process's GetClipboardData sends it, but not waited for (the
/// shell is no program to wait in): the shell looks again later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellAsk {
    pub pid: u32,
    pub id: u64,
    pub format: ClipFormat,
    /// The owner answered (its answer taken).
    pub answered: bool,
}

impl ShellAsk {
    /// Send `owner` (a window of a running process) WM_RENDERFORMAT for
    /// `format`; None when it has no process that runs. A registered
    /// format goes by name (`xmsg::take` finds the owner's number).
    pub fn send(owner: u32, format: &ClipFormat) -> Option<ShellAsk> {
        use crate::win32::xmsg::{deliver_to, Kind, Message};
        let pid = crate::win32::kobj::window_process(owner)?;
        if !crate::win32::kobj::with(|k| k.answers(pid)) {
            return None;
        }
        let (wparam, data) = match format {
            ClipFormat::Standard(cf) => (*cf, None),
            ClipFormat::Named(name) => (0xC000, Some(name.as_bytes().to_vec())),
        };
        let id = deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd: owner, message: WM_RENDERFORMAT, wparam, lparam: 0, wide: true, kind: Kind::Sent, data });
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] the shell asks {owner:#x} of process {pid:#x} to render {format:?}");
        }
        Some(ShellAsk { pid, id, format: format.clone(), answered: false })
    }

    /// Whether the owner is done with it: it answered, or its process
    /// ended.
    pub fn done(&mut self) -> bool {
        if !self.answered && crate::win32::xmsg::take_answer(self.id).is_some() {
            self.answered = true;
        }
        self.answered || !crate::win32::kobj::with(|k| k.answers(self.pid))
    }

    /// The shell stops waiting: the message is not delivered if it still
    /// waits, and a late answer is dropped.
    pub fn give_up(&self) {
        if !self.answered {
            crate::win32::xmsg::abandon(self.pid, self.id);
        }
    }
}

/// What the shell's change of the clipboard tells which process, as
/// `(process, window, message, kind)`: the old owner first (its contents
/// went), then the viewer chain's head and the listeners (new contents).
/// `process_of` names a window's process (None: no such window).
pub fn shell_messages(previous: u32, listeners: &[u32], viewer: u32, process_of: impl Fn(u32) -> Option<u32>) -> Vec<(u32, u32, u32, crate::win32::xmsg::Kind)> {
    use crate::win32::xmsg::Kind;
    let mut out = Vec::new();
    let mut tell = |hwnd: u32, message: u32, kind: Kind| {
        if let Some(pid) = (hwnd != 0).then(|| process_of(hwnd)).flatten() {
            out.push((pid, hwnd, message, kind));
        }
    };
    tell(previous, WM_DESTROYCLIPBOARD, Kind::Notify);
    tell(viewer, WM_DRAWCLIPBOARD, Kind::Notify);
    for &hwnd in listeners {
        tell(hwnd, WM_CLIPBOARDUPDATE, Kind::Posted);
    }
    out
}

/// The clipboard of the desktop's session (bare metal: every program the
/// desktop starts shares it).
pub fn session() -> SystemClipboard {
    static SESSION: std::sync::OnceLock<SystemClipboard> = std::sync::OnceLock::new();
    SESSION.get_or_init(SystemClipboard::default).clone()
}

#[derive(Debug, Default)]
pub struct Clipboard {
    /// This process's copy of the system's contents.
    pub entries: Vec<(ClipFormat, Vec<u8>)>,
    /// Formats the owner promised (delayed rendering), as `entries`.
    pub delayed: Vec<ClipFormat>,
    /// The clipboard shared with the other processes, and the sequence
    /// number of its contents `entries` holds.
    pub system: SystemClipboard,
    pub synced: u32,
    /// Changed since OpenClipboard: the listeners hear of it on
    /// CloseClipboard.
    pub dirty: bool,
    /// The format the owner is rendering (WM_RENDERFORMAT), if any.
    pub rendering: Option<u32>,
    /// RegisterDragDrop's drop targets (IDropTarget), by window: the
    /// program's objects, whole (a 64-bit one may be above 4 GiB).
    pub drop_targets: std::collections::BTreeMap<u32, u64>,
    /// Per-process state: the window that opened the clipboard, handles
    /// handed out by GetClipboardData, and the OLE data object that owns
    /// the current contents.
    pub open: u32,
    pub owner: u32,
    pub handles: HashMap<u32, u32>,
    /// (Whole: a 64-bit program's data object may be above 4 GiB.)
    pub ole_source: u64,
    /// OLE's clipboard window (CLIPBRDWNDCLASS): it owns what
    /// OleSetClipboard put there and renders it from `ole_source` when
    /// asked. 0 until the first OleSetClipboard.
    pub ole_window: u32,
    /// The formats `ole_source` offers, as (format, medium) to ask it for.
    pub ole_formats: Vec<(u32, u32)>,
    /// OleInitialize calls not undone yet: the last OleUninitialize takes
    /// the clipboard window away.
    pub ole_inits: u32,
    /// Host clipboard text as last seen or written, and when it was polled.
    pub host_text: Option<Vec<u8>>,
    pub host_polled: Option<std::time::Instant>,
    /// Bumped whenever `entries` changes, so the desktop can share the
    /// contents between programs.
    pub generation: u64,
}

impl Clipboard {
    /// Forget everything that refers to the current process.
    pub fn reset_process(&mut self) {
        self.open = 0;
        self.owner = 0;
        self.handles.clear();
        self.ole_source = 0;
        self.ole_window = 0;
        self.ole_formats.clear();
        self.ole_inits = 0;
        self.dirty = false;
        self.rendering = None;
        self.drop_targets.clear();
    }
}

// ── Sharing with the other processes ────────────────────────────────────

/// Take the system's contents if another process changed them since this
/// one last looked. What this process had (the handles GetClipboardData
/// gave, its OLE data object) is let go.
pub fn sync(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (handles, source) = {
        let mut shared = ctx.shared.borrow_mut();
        let local = &mut shared.clipboard;
        let system = local.system.clone();
        let changed = system.with(|s| {
            if s.sequence == local.synced {
                return false;
            }
            local.entries = s.entries.clone();
            local.delayed = s.delayed.clone();
            local.owner = s.owner;
            local.synced = s.sequence;
            true
        });
        if !changed {
            return;
        }
        local.generation += 1;
        let handles: Vec<(u32, u32)> = local.handles.drain().collect();
        (handles, std::mem::take(&mut local.ole_source))
    };
    for (cf, handle) in handles {
        free_handle(ctx, memory, cf, handle);
    }
    if source != 0 {
        com_call(memory, source, 2, &[]);
    }
}

/// This process changed the clipboard: give the system its contents, and
/// tell the listeners at once, or when it closes the clipboard if it has
/// it open.
pub fn publish(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let open = {
        let mut shared = ctx.shared.borrow_mut();
        let local = &mut shared.clipboard;
        local.generation += 1;
        let system = local.system.clone();
        let sequence = system.with(|s| {
            s.entries = local.entries.clone();
            s.delayed = local.delayed.clone();
            s.owner = local.owner;
            s.sequence = s.sequence.wrapping_add(1);
            s.sequence
        });
        local.synced = sequence;
        local.open != 0
    };
    if open {
        ctx.shared.borrow_mut().clipboard.dirty = true;
    } else {
        notify(ctx, memory);
    }
}

/// A message to `hwnd`, wherever it is: sent to this process's windows
/// (posted when `post`), handed to another process's otherwise. False
/// when there is no such window any more.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, message: u32, wparam: u32, lparam: u32, post: bool) -> bool {
    use crate::win32::xmsg::{self, Kind};
    if let Some(pid) = xmsg::other_process(ctx, hwnd) {
        let kind = if post { Kind::Posted } else { Kind::Notify };
        return xmsg::post(ctx, memory, Some(pid), kind, true, [hwnd, message, wparam, lparam]).is_ok();
    }
    if !crate::win32::user::is_window(ctx, hwnd) {
        return false;
    }
    if post {
        crate::win32::user::post(ctx, hwnd, message, wparam, lparam);
    } else {
        crate::win32::user::send(ctx, memory, hwnd, message, wparam, lparam);
    }
    true
}

/// Tell the clipboard's listeners (WM_CLIPBOARDUPDATE, posted) and the
/// first window of the viewer chain (WM_DRAWCLIPBOARD, sent: each viewer
/// passes it on to the next) that the contents changed.
pub fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (system, pid) = {
        let shared = ctx.shared.borrow();
        (shared.clipboard.system.clone(), shared.pid)
    };
    let (listeners, viewer) = system.with(|s| {
        // The change is whole now (clipboard history's cue).
        s.notified = s.sequence;
        s.changed_by = pid;
        (s.listeners.clone(), s.viewer)
    });
    if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
        eprintln!("[clipboard] changed: listeners {listeners:x?}, viewer {viewer:#x}");
    }
    let mut gone = Vec::new();
    for hwnd in listeners {
        if !tell(ctx, memory, hwnd, WM_CLIPBOARDUPDATE, 0, 0, true) {
            gone.push(hwnd);
        }
    }
    if viewer != 0 && !tell(ctx, memory, viewer, WM_DRAWCLIPBOARD, 0, 0, false) {
        system.with(|s| {
            if s.viewer == viewer {
                s.viewer = 0;
            }
        });
    }
    if !gone.is_empty() {
        system.with(|s| s.listeners.retain(|h| !gone.contains(h)));
    }
}

/// How long the owner in another process has to render a format: a hung
/// owner does not hang every paste for good.
const RENDER_TIMEOUT_MS: u32 = 30_000;

/// Ask the owner to render a promised format (WM_RENDERFORMAT): it puts
/// the data there with SetClipboardData. A window of this process is
/// called; another process's is sent the message, and the caller waits
/// for the answer. True when the waiting thread came off the CPU: the API
/// call is made again (and finds its message on its way, `xmsg::send`).
/// A promise the owner did not keep (or could not: its window or process
/// is gone) is dropped.
fn render_delayed(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> bool {
    let format = format_of(ctx, cf);
    let (owner, promised) = {
        let shared = ctx.shared.borrow();
        (shared.clipboard.owner, shared.clipboard.delayed.contains(&format))
    };
    if !promised || ctx.shared.borrow().clipboard.rendering.is_some() {
        return false;
    }
    if let Some(pid) = crate::win32::xmsg::other_process(ctx, owner) {
        use crate::win32::xmsg::Sent;
        // (A registered format by its name: the owner's number for it is
        // another.)
        let carried = match &format {
            ClipFormat::Named(name) => Some(name.as_bytes().to_vec()),
            ClipFormat::Standard(_) => None,
        };
        let sent = crate::win32::xmsg::send_carrying(ctx, memory, pid, true, [owner, WM_RENDERFORMAT, cf, 0], Some(RENDER_TIMEOUT_MS), carried);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] asked {owner:#x} of process {pid:#x} to render {cf:#x}: {sent:?}");
        }
        if sent == Sent::Again {
            return true;
        }
        // What it put there (the same contents, `publish_quietly`).
        let mut shared = ctx.shared.borrow_mut();
        let local = &mut shared.clipboard;
        let system = local.system.clone();
        system.with(|s| {
            if s.sequence == local.synced {
                local.entries = s.entries.clone();
                local.delayed = s.delayed.clone();
            }
        });
    } else if owner != 0 && crate::win32::user::is_window(ctx, owner) {
        ctx.shared.borrow_mut().clipboard.rendering = Some(cf);
        crate::win32::user::send(ctx, memory, owner, WM_RENDERFORMAT, cf, 0);
        ctx.shared.borrow_mut().clipboard.rendering = None;
    }
    // Rendered or not, it is not promised any more.
    let still = ctx.shared.borrow().clipboard.delayed.contains(&format);
    if still {
        ctx.shared.borrow_mut().clipboard.delayed.retain(|f| *f != format);
        publish_quietly(ctx);
    }
    false
}

/// The formats of `cf`'s family to ask the owner for, `cf` first: Windows
/// makes text and pictures from another form of them.
fn family(cf: u32) -> &'static [u32] {
    match cf {
        CF_TEXT => &[CF_TEXT, CF_UNICODETEXT, CF_OEMTEXT],
        CF_OEMTEXT => &[CF_OEMTEXT, CF_TEXT, CF_UNICODETEXT],
        CF_UNICODETEXT => &[CF_UNICODETEXT, CF_TEXT, CF_OEMTEXT],
        CF_LOCALE => &[CF_LOCALE, CF_UNICODETEXT, CF_TEXT, CF_OEMTEXT],
        CF_DIB => &[CF_DIB, CF_DIBV5, CF_BITMAP],
        CF_BITMAP => &[CF_BITMAP, CF_DIB, CF_DIBV5],
        CF_DIBV5 => &[CF_DIBV5, CF_DIB, CF_BITMAP],
        CF_METAFILEPICT => &[CF_METAFILEPICT, CF_ENHMETAFILE],
        CF_ENHMETAFILE => &[CF_ENHMETAFILE, CF_METAFILEPICT],
        _ => &[],
    }
}

/// Whether the clipboard holds `cf` (or what Windows makes it from).
fn holds(ctx: &ApiContext, cf: u32) -> bool {
    match cf {
        CF_BITMAP => convert(CF_DIB, &|id| stored(ctx, &ClipFormat::Standard(id))).is_some(),
        CF_METAFILEPICT | CF_ENHMETAFILE => [CF_METAFILEPICT, CF_ENHMETAFILE].iter().any(|&id| stored(ctx, &ClipFormat::Standard(id)).is_some()),
        _ if cf >= 0xC000 => stored(ctx, &format_of(ctx, cf)).is_some(),
        _ => convert(cf, &|id| stored(ctx, &ClipFormat::Standard(id))).is_some(),
    }
}

/// Have the owner render what `cf` is made from, if it only promised it:
/// `cf` itself, else another form of it. True: the call is made again
/// (`render_delayed`).
fn ask_owner(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> bool {
    // The format itself, when it was promised, whatever else is there.
    if render_delayed(ctx, memory, cf) {
        return true;
    }
    for &id in family(cf).iter().skip(1) {
        if holds(ctx, cf) {
            break;
        }
        if render_delayed(ctx, memory, id) {
            return true;
        }
    }
    false
}

/// Whether the window that owns the clipboard is gone (its process too,
/// perhaps): what it promised can't be rendered any more.
fn owner_gone(ctx: &ApiContext, owner: u32) -> bool {
    if owner == 0 || crate::win32::user::is_window(ctx, owner) {
        return false;
    }
    match crate::win32::kobj::window_process(owner) {
        Some(pid) => !crate::win32::kobj::with(|k| k.answers(pid)),
        None => true,
    }
}

/// DestroyWindow of `hwnd`, before its WM_DESTROY: if it owns the
/// clipboard it gets WM_RENDERALLFORMATS while formats are still promised
/// (it puts them there with SetClipboardData, opening the clipboard or
/// not), and nobody owns the clipboard from then; what it did not render
/// is gone, as on Windows.
pub fn window_destroyed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let system = ctx.shared.borrow().clipboard.system.clone();
    let (owns, promised) = system.with(|s| (hwnd != 0 && s.owner == hwnd, !s.delayed.is_empty()));
    if !owns {
        return;
    }
    if promised {
        sync(ctx, memory);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] {hwnd:#x} goes: WM_RENDERALLFORMATS");
        }
        crate::win32::user::send(ctx, memory, hwnd, WM_RENDERALLFORMATS, 0, 0);
    }
    drop(system);
    owner_window_gone(ctx, hwnd);
}

/// The window `hwnd` is gone without a word (its thread ended, #856): if
/// it owned the clipboard nobody does now, and what it promised and did
/// not render is gone.
pub fn owner_window_gone(ctx: &ApiContext, hwnd: u32) {
    let system = ctx.shared.borrow().clipboard.system.clone();
    let mut shared = ctx.shared.borrow_mut();
    let local = &mut shared.clipboard;
    system.with(|s| {
        if hwnd == 0 || s.owner != hwnd {
            return;
        }
        s.owner = 0;
        s.delayed.clear();
        if s.sequence == local.synced {
            local.owner = 0;
            local.delayed.clear();
        }
    });
}

/// Give the system what a render added, without telling the listeners
/// again (the contents did not change, they arrived).
fn publish_quietly(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    let local = &mut shared.clipboard;
    let system = local.system.clone();
    system.with(|s| {
        if s.sequence == local.synced {
            s.entries = local.entries.clone();
            s.delayed = local.delayed.clone();
        }
    });
}

// ── Format names ─────────────────────────────────────────────────────────

pub(crate) fn format_of(ctx: &ApiContext, cf: u32) -> ClipFormat {
    if cf >= 0xC000 {
        if let Some(name) = ctx.shared.borrow().gui.atoms.get((cf - 0xC000) as usize) {
            return ClipFormat::Named(name.clone());
        }
    }
    ClipFormat::Standard(cf)
}

pub(crate) fn id_of(ctx: &ApiContext, format: &ClipFormat) -> u32 {
    match format {
        ClipFormat::Standard(cf) => *cf,
        ClipFormat::Named(name) => crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, name),
    }
}

fn stored(ctx: &ApiContext, format: &ClipFormat) -> Option<Vec<u8>> {
    ctx.shared
        .borrow()
        .clipboard
        .entries
        .iter()
        .find(|(f, _)| f == format)
        .map(|(_, b)| b.clone())
}

/// Formats currently available, including synthesised ones and the ones
/// promised for delayed rendering, in the order a program should prefer
/// them.
pub fn available_formats(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u32> {
    sync(ctx, memory);
    poll_host(ctx, memory);
    let (owner, promised) = {
        let shared = ctx.shared.borrow();
        (shared.clipboard.owner, !shared.clipboard.delayed.is_empty())
    };
    if promised && owner_gone(ctx, owner) {
        ctx.shared.borrow_mut().clipboard.delayed.clear();
        publish_quietly(ctx);
    }
    let entries: Vec<ClipFormat> = {
        let shared = ctx.shared.borrow();
        let clipboard = &shared.clipboard;
        clipboard.entries.iter().map(|(f, _)| f.clone()).chain(clipboard.delayed.iter().cloned()).collect()
    };
    let ids: Vec<u32> = entries.iter().map(|format| id_of(ctx, format)).collect();
    synthesized(&ids)
}

/// The formats a clipboard holding `ids` offers: those, then the ones
/// Windows makes from them (text in its three forms and its locale, a
/// DIB as a bitmap and the other DIB header).
pub fn synthesized(ids: &[u32]) -> Vec<u32> {
    let mut formats: Vec<u32> = Vec::new();
    let add = |formats: &mut Vec<u32>, cf: u32| {
        if !formats.contains(&cf) {
            formats.push(cf);
        }
    };
    for &id in ids {
        add(&mut formats, id);
    }
    for &id in ids {
        match id {
            CF_TEXT | CF_OEMTEXT | CF_UNICODETEXT => {
                for cf in [CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE] {
                    add(&mut formats, cf);
                }
            }
            CF_DIB | CF_DIBV5 | CF_BITMAP => {
                for cf in [CF_DIB, CF_BITMAP, CF_DIBV5] {
                    add(&mut formats, cf);
                }
            }
            // Either metafile makes the other, nothing else (no DIB, no
            // bitmap, no palette: measured on Windows, #658).
            CF_METAFILEPICT => add(&mut formats, CF_ENHMETAFILE),
            CF_ENHMETAFILE => add(&mut formats, CF_METAFILEPICT),
            _ => {}
        }
    }
    formats
}

pub fn is_available(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> bool {
    available_formats(ctx, memory).contains(&cf)
}

// ── Host clipboard (X11 via xclip) ───────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseClipboard"
        | "EmptyClipboard"
        | "CountClipboardFormats"
        | "GetClipboardOwner"
        | "GetOpenClipboardWindow" => 0,
        "OpenClipboard"
        | "GetClipboardData"
        | "IsClipboardFormatAvailable"
        | "EnumClipboardFormats" => 1,
        "SetClipboardData" | "GetPriorityClipboardFormat" => 2,
        "GetClipboardFormatNameA" | "GetClipboardFormatNameW" | "GetUpdatedClipboardFormats" => 3,
        "GetClipboardSequenceNumber" | "GetClipboardViewer" => 0,
        "AddClipboardFormatListener" | "RemoveClipboardFormatListener" | "SetClipboardViewer" => 1,
        "ChangeClipboardChain" => 2,
        _ => return None,
    })
}

/// CloseClipboard: the listeners hear of what changed while it was open.
/// What the owner promised stays promised until someone asks for it.
pub fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let dirty = {
        let mut shared = ctx.shared.borrow_mut();
        shared.clipboard.open = 0;
        std::mem::take(&mut shared.clipboard.dirty)
    };
    if dirty {
        notify(ctx, memory);
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "OpenClipboard" => {
            let mut shared = ctx.shared.borrow_mut();
            if shared.clipboard.open != 0 && shared.clipboard.open != args[0].max(1) {
                return ok(0);
            }
            shared.clipboard.open = args[0].max(1);
            ok(1)
        }
        "CloseClipboard" => {
            if ctx.shared.borrow().clipboard.open == 0 {
                ctx.shared.borrow_mut().last_error = 1418; // ERROR_CLIPBOARD_NOT_OPEN
                return ok(0);
            }
            close(ctx, memory);
            ok(1)
        }
        "GetOpenClipboardWindow" => ok(ctx.shared.borrow().clipboard.open),
        "EmptyClipboard" => {
            let opener = ctx.shared.borrow().clipboard.open;
            if opener == 0 {
                return ok(0);
            }
            // (OpenClipboard(NULL) leaves it without an owner.)
            empty_as(ctx, memory, if opener == u32::MAX || opener == 1 { 0 } else { opener });
            ok(1)
        }
        "SetClipboardData" => ok(if set_data(ctx, memory, args[0], args[1]) {
            args[1]
        } else {
            0
        }),
        "GetClipboardData" => ok(get_data(ctx, memory, args[0])),
        "IsClipboardFormatAvailable" => ok(is_available(ctx, memory, args[0]) as u32),
        "CountClipboardFormats" => ok(available_formats(ctx, memory).len() as u32),
        "EnumClipboardFormats" => {
            let formats = available_formats(ctx, memory);
            let next = if args[0] == 0 {
                formats.first().copied()
            } else {
                formats
                    .iter()
                    .position(|f| *f == args[0])
                    .and_then(|p| formats.get(p + 1))
                    .copied()
            };
            ok(next.unwrap_or(0))
        }
        "GetClipboardOwner" => {
            sync(ctx, memory);
            ok(ctx.shared.borrow().clipboard.owner)
        }
        "GetClipboardSequenceNumber" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            ok(system.with(|s| s.sequence))
        }
        "AddClipboardFormatListener" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            system.with(|s| {
                if !s.listeners.contains(&args[0]) {
                    s.listeners.push(args[0]);
                }
            });
            ok(1)
        }
        "RemoveClipboardFormatListener" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            let found = system.with(|s| {
                let before = s.listeners.len();
                s.listeners.retain(|h| *h != args[0]);
                s.listeners.len() != before
            });
            ok(found as u32)
        }
        // SetClipboardViewer(window): it heads the chain, and is told of
        // the contents at once; the one it displaced is the next.
        "SetClipboardViewer" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            let next = system.with(|s| std::mem::replace(&mut s.viewer, args[0]));
            if args[0] != 0 {
                tell(ctx, memory, args[0], WM_DRAWCLIPBOARD, 0, 0, false);
            }
            ok(next)
        }
        "GetClipboardViewer" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            ok(system.with(|s| s.viewer))
        }
        // ChangeClipboardChain(remove, next): the head is replaced at once;
        // otherwise the chain hears of it from its head and each passes it
        // on.
        "ChangeClipboardChain" => {
            let system = ctx.shared.borrow().clipboard.system.clone();
            let viewer = system.with(|s| {
                if s.viewer == args[0] {
                    s.viewer = args[1];
                    0
                } else {
                    s.viewer
                }
            });
            if viewer != 0 {
                tell(ctx, memory, viewer, WM_CHANGECBCHAIN, args[0], args[1], false);
            }
            ok(0)
        }
        // (array, its size, &count): every format there is, as
        // EnumClipboardFormats lists them.
        // (The array and the count's out whole, #2028.)
        "GetUpdatedClipboardFormats" => {
            let (array, count) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 2));
            let formats = available_formats(ctx, memory);
            if count != 0 {
                let _ = memory.write_u32_at(count, formats.len() as u32);
            }
            if formats.len() > args[1] as usize {
                ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            for (i, cf) in formats.iter().enumerate() {
                let _ = memory.write_u32_at(array + 4 * i as u64, *cf);
            }
            ok(1)
        }
        "GetPriorityClipboardFormat" => {
            let list = crate::win32::x64::whole_arg(ctx, args, 0);
            let formats = available_formats(ctx, memory);
            if formats.is_empty() {
                return ok(0);
            }
            for index in 0..args[1].min(64) {
                let cf = memory.read_u32_at(list + u64::from(index) * 4).unwrap_or(0);
                if formats.contains(&cf) {
                    return ok(cf);
                }
            }
            ok(u32::MAX)
        }
        "GetClipboardFormatNameA" => match format_of(ctx, args[0]) {
            ClipFormat::Named(name) => {
                let mut bytes = name.into_bytes();
                bytes.truncate((args[2] as usize).saturating_sub(1));
                let _ = write_cstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 1), &bytes);
                ok(bytes.len() as u32)
            }
            ClipFormat::Standard(_) => ok(0),
        },
        "GetClipboardFormatNameW" => match format_of(ctx, args[0]) {
            ClipFormat::Named(name) => {
                let mut units: Vec<u16> = name.encode_utf16().collect();
                if args[2] == 0 {
                    return ok(0);
                }
                units.truncate(args[2] as usize - 1);
                crate::win32::unicode::write_wide_at(memory, crate::win32::x64::whole_arg(ctx, args, 1), &units, true);
                ok(units.len() as u32)
            }
            ClipFormat::Standard(_) => ok(0),
        },
        _ => {
            let _ = read_cstr;
            None
        }
    }
}
