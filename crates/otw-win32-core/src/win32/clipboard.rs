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
    win32::{read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory},
};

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
    /// RegisterDragDrop's drop targets (IDropTarget), by window.
    pub drop_targets: std::collections::BTreeMap<u32, u32>,
    /// Per-process state: the window that opened the clipboard, handles
    /// handed out by GetClipboardData, and the OLE data object that owns
    /// the current contents.
    pub open: u32,
    pub owner: u32,
    pub handles: HashMap<u32, u32>,
    pub ole_source: u32,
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

fn host_enabled(memory: &dyn GuestMemory) -> bool {
    memory.has_host()
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var("OTW_HOST_CLIPBOARD")
            .map(|v| v != "0")
            .unwrap_or(true)
}

/// Windows text (Latin-1, CRLF) to host UTF-8 with LF.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
fn to_host_text(text: &[u8]) -> String {
    text.iter()
        .filter(|b| **b != b'\r')
        .map(|b| *b as char)
        .collect()
}

fn from_host_text(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\n' {
            out.extend_from_slice(b"\r\n");
        } else if ch == '\r' {
            continue;
        } else {
            out.push(if (ch as u32) < 0x100 { ch as u8 } else { b'?' });
        }
    }
    out
}

#[cfg(not(feature = "std"))]
fn push_host(_ctx: &ApiContext, _text: &[u8]) {}

#[cfg(feature = "std")]
fn push_host(ctx: &ApiContext, text: &[u8]) {
    use std::io::Write;
    let host = to_host_text(text);
    let child = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-i"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(host.as_bytes());
        }
        // xclip forks to serve the selection; reap the foreground process.
        let _ = child.wait();
        ctx.shared.borrow_mut().clipboard.host_text = Some(host.into_bytes());
    }
}

/// Adopt host clipboard text that changed since we last looked.
fn poll_host(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !host_enabled(memory) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        if clipboard
            .host_polled
            .map(|t| t.elapsed() < std::time::Duration::from_millis(500))
            .unwrap_or(false)
        {
            return;
        }
        clipboard.host_polled = Some(std::time::Instant::now());
    }
    let Ok(output) = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-o"])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return;
    };
    if !output.status.success() || output.stdout.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    if shared.clipboard.host_text.as_deref() == Some(output.stdout.as_slice()) {
        return;
    }
    let text = from_host_text(&String::from_utf8_lossy(&output.stdout));
    shared.clipboard.host_text = Some(output.stdout);
    shared.clipboard.entries = vec![(ClipFormat::Standard(CF_TEXT), text)];
    shared.clipboard.delayed.clear();
    shared.clipboard.handles.clear();
    shared.clipboard.owner = 0;
    shared.clipboard.ole_source = 0;
    drop(shared);
    publish(ctx, memory);
}

// ── Storing data ─────────────────────────────────────────────────────────

/// Pack a surface as a 24-bit bottom-up DIB (BITMAPINFOHEADER + bits).
pub fn surface_to_dib(surface: &Surface) -> Vec<u8> {
    let info = DibInfo {
        width: surface.width,
        height: surface.height,
        bpp: 24,
        compression: 0,
        size_image: 0,
        header_size: 40,
        colors: Vec::new(),
        color_count: 0,
        masks: None,
        table_va: 0,
    };
    let bits = gdi::encode_dib(&info, surface, 0, surface.height.max(0) as usize);
    let mut out = Vec::with_capacity(40 + bits.len());
    for value in [40u32, surface.width as u32, surface.height as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for value in [0u32, bits.len() as u32, 3780, 3780, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&bits);
    out
}

/// Decode a packed DIB held in host memory.
pub fn dib_to_surface(bytes: &[u8]) -> Option<Surface> {
    let u32_at = |i: usize| {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u16_at = |i: usize| {
        bytes
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let header_size = u32_at(0)?;
    let (width, height, bpp, compression, clr_used, quad) = if header_size == 12 {
        (
            u16_at(4)? as i16 as i32,
            u16_at(6)? as i16 as i32,
            u16_at(10)?,
            0,
            0,
            false,
        )
    } else {
        (
            u32_at(4)? as i32,
            u32_at(8)? as i32,
            u16_at(14)?,
            u32_at(16)?,
            u32_at(32)?,
            true,
        )
    };
    if width <= 0 || height == 0 || width > 16384 || height.abs() > 16384 {
        return None;
    }
    let mut offset = header_size as usize;
    let mut masks = None;
    if compression == 3 && (bpp == 16 || bpp == 32) {
        // At a BITMAPINFO's colours even in a CF_DIBV5's header, which
        // has them as its own fields (#269).
        masks = Some((u32_at(40)?, u32_at(44)?, u32_at(48)?));
        offset = offset.max(52);
    }
    let count = if bpp <= 8 {
        if clr_used == 0 {
            1usize << bpp
        } else {
            clr_used as usize
        }
    } else {
        clr_used as usize
    };
    let entry = if quad { 4 } else { 3 };
    let mut colors = Vec::new();
    if bpp <= 8 {
        for index in 0..count {
            let c = bytes.get(offset + index * entry..offset + index * entry + 3)?;
            colors.push((c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32);
        }
    }
    offset += if bpp <= 8 { count * entry } else { count * 4 };
    let info = DibInfo {
        width,
        height,
        bpp,
        compression,
        size_image: bytes.len().saturating_sub(offset) as u32,
        header_size,
        colors: colors.clone(),
        color_count: colors.len(),
        masks,
        table_va: 0,
    };
    let mut surface = Surface::new(width, height.abs(), 24);
    gdi::decode_dib(
        &info,
        bytes.get(offset..)?,
        &mut surface,
        0,
        height.unsigned_abs() as usize,
    );
    Some(surface)
}

fn bitmap_surface(ctx: &ApiContext, handle: u32) -> Option<Surface> {
    ctx.shared.borrow().gdi.bitmap_surface(handle).cloned()
}

/// Bytes of a global memory block: a fixed one's own, a moveable one's
/// (GMEM_MOVEABLE, as programs give SetClipboardData) where its handle
/// says (#661).
pub(crate) fn global_bytes(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    handle: u32,
) -> Option<Vec<u8>> {
    let (data, size) = ctx.shared.borrow().heap.global_data(handle)?;
    memory.read_bytes(data, size as usize)
}

fn text_of(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    bytes[..end].to_vec()
}

/// Remember the host clipboard's current text without adopting it, so only
/// later host changes replace what the guest is about to store.
fn snapshot_host(ctx: &ApiContext, memory: &dyn GuestMemory) {
    if !host_enabled(memory) {
        return;
    }
    let output = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-o"])
        .stderr(std::process::Stdio::null())
        .output();
    let mut shared = ctx.shared.borrow_mut();
    shared.clipboard.host_text = output.ok().filter(|o| o.status.success()).map(|o| o.stdout);
    shared.clipboard.host_polled = Some(std::time::Instant::now());
}

/// Remove all data (EmptyClipboard).
pub fn empty(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    empty_as(ctx, memory, 0);
}

/// Remove all data, `owner` owning the clipboard from now.
fn empty_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) {
    sync(ctx, memory);
    snapshot_host(ctx, memory);
    let (handles, source) = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        clipboard.entries.clear();
        clipboard.delayed.clear();
        let handles: Vec<(u32, u32)> = clipboard.handles.drain().collect();
        let source = std::mem::take(&mut clipboard.ole_source);
        (handles, source)
    };
    // The owner (of any process) hears that its contents went.
    let previous = ctx.shared.borrow().clipboard.system.with(|s| s.owner);
    if previous != 0 {
        tell(ctx, memory, previous, WM_DESTROYCLIPBOARD, 0, 0, false);
    }
    for (cf, handle) in handles {
        free_handle(ctx, memory, cf, handle);
    }
    if source != 0 {
        com_call(memory, source, 2, &[]);
    }
    ctx.shared.borrow_mut().clipboard.owner = owner;
    publish(ctx, memory);
}

fn free_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32, handle: u32) {
    if cf == CF_METAFILEPICT {
        // The METAFILEPICT's metafile goes with it.
        if let Some((_, _, _, metafile)) = read_picture(ctx, memory, handle) {
            ctx.shared.borrow_mut().gdi.objects.remove(&metafile);
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if cf == CF_BITMAP || cf == CF_ENHMETAFILE {
        shared.gdi.objects.remove(&handle);
    } else {
        shared.heap.global_free(handle);
    }
}

/// Store data for `cf` given a guest handle (SetClipboardData).
pub fn set_data(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    cf: u32,
    handle: u32,
) -> bool {
    if handle == 0 {
        // Delayed rendering: the owner promises the format, and renders it
        // when asked (WM_RENDERFORMAT). Only while it has the clipboard
        // open.
        if ctx.shared.borrow().clipboard.open == 0 {
            return false;
        }
        // (As promised: the owner is asked for that very format.)
        let format = format_of(ctx, cf);
        {
            let mut shared = ctx.shared.borrow_mut();
            let clipboard = &mut shared.clipboard;
            clipboard.entries.retain(|(f, _)| *f != format);
            if !clipboard.delayed.contains(&format) {
                clipboard.delayed.push(format);
            }
        }
        publish(ctx, memory);
        return true;
    }
    let (format, bytes) = match cf {
        CF_BITMAP => match bitmap_surface(ctx, handle) {
            Some(surface) => (ClipFormat::Standard(CF_DIB), surface_to_dib(&surface)),
            None => return false,
        },
        // The metafile's file is kept.
        CF_ENHMETAFILE => match crate::win32::emfdc::clipboard_bytes(ctx, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_ENHMETAFILE), bytes),
            None => return false,
        },
        // A METAFILEPICT: its mapping mode and extents, and its
        // metafile's bytes.
        CF_METAFILEPICT => match picture_bytes(ctx, memory, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_METAFILEPICT), bytes),
            None => return false,
        },
        CF_TEXT | CF_OEMTEXT => match global_bytes(ctx, memory, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_TEXT), text_of(&bytes)),
            None => return false,
        },
        CF_UNICODETEXT => match global_bytes(ctx, memory, handle) {
            Some(bytes) => {
                // Kept as Unicode too: readers of CF_UNICODETEXT get the
                // characters outside the ANSI code page.
                let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
                let wide: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                ctx.shared.borrow_mut().clipboard.entries.retain(|(f, _)| *f != ClipFormat::Standard(CF_UNICODETEXT));
                ctx.shared.borrow_mut().clipboard.entries.push((ClipFormat::Standard(CF_UNICODETEXT), wide));
                let code_page = locale_code_page(&text_locale(ctx));
                (ClipFormat::Standard(CF_TEXT), crate::win32::unicode::wide_to_cp(code_page, &units))
            }
            None => return false,
        },
        _ => match global_bytes(ctx, memory, handle) {
            Some(bytes) => (format_of(ctx, cf), bytes),
            None => return false,
        },
    };
    let is_text = format == ClipFormat::Standard(CF_TEXT);
    let asked = format_of(ctx, cf);
    let rendering = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        // A promise kept: WM_RENDERFORMAT's or WM_RENDERALLFORMATS's
        // answer, from whichever process asked.
        let kept = clipboard.delayed.contains(&format) || clipboard.delayed.contains(&asked);
        clipboard.entries.retain(|(f, _)| *f != format);
        clipboard.delayed.retain(|f| *f != format && *f != asked);
        if format == ClipFormat::Standard(CF_TEXT) {
            // The text's Unicode form is what was promised, if it was.
            clipboard.delayed.retain(|f| *f != ClipFormat::Standard(CF_UNICODETEXT));
        }
        clipboard.entries.push((format, bytes.clone()));
        // The caller's handle now belongs to the clipboard.
        clipboard.handles.insert(cf, handle);
        clipboard.rendering.is_some() || kept
    };
    if is_text {
        // (Text has a locale, #696.)
        keep_locale(ctx);
    }
    if rendering {
        // Data the owner promised: the contents did not change, they
        // arrived.
        publish_quietly(ctx);
    } else {
        publish(ctx, memory);
    }
    if is_text && host_enabled(memory) {
        push_host(ctx, &bytes);
    }
    true
}

/// The locale of the clipboard's text (CF_LOCALE): the one stored, else
/// the program's input language's, which is stored, as Windows stores it
/// when the clipboard closes with text but no locale (#696). Returns it.
fn text_locale(ctx: &ApiContext) -> Vec<u8> {
    stored(ctx, &ClipFormat::Standard(CF_LOCALE)).unwrap_or_else(|| (crate::win32::kbdapi::layout(ctx) & 0xFFFF).to_le_bytes().to_vec())
}

/// Store the text's locale (`text_locale`) if none is: after the text.
fn keep_locale(ctx: &ApiContext) {
    let locale = text_locale(ctx);
    let mut shared = ctx.shared.borrow_mut();
    let entries = &mut shared.clipboard.entries;
    if !entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_LOCALE)) {
        entries.push((ClipFormat::Standard(CF_LOCALE), locale));
    }
}

/// The ANSI code page of a CF_LOCALE (an LCID): what text on the
/// clipboard converts between CF_TEXT and CF_UNICODETEXT in, as Windows
/// converts it (Windows-1250 for Polish's 0x0415, #696).
pub fn locale_code_page(locale: &[u8]) -> u32 {
    match locale.get(..4) {
        Some(b) => crate::win32::unicode::code_page_of_language(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0xFFFF),
        None => crate::win32::unicode::ACP,
    }
}

/// Put text on the clipboard directly (used by the EDIT control).
pub fn set_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    text: &[u8],
) {
    set_texts(ctx, memory, owner, text, None);
}

/// Empty the clipboard and put text there, its Unicode form too if given;
/// the listeners hear of it once.
fn set_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u8], wide: Option<&[u16]>) {
    // (As one change: not as an empty clipboard first.)
    let open = std::mem::replace(&mut ctx.shared.borrow_mut().clipboard.open, owner.max(1));
    empty(ctx, memory);
    // (The text's locale: the input language's, #696.)
    let locale = text_locale(ctx);
    let converted;
    let text = match wide {
        Some(units) => {
            converted = crate::win32::unicode::wide_to_cp(locale_code_page(&locale), units);
            &converted[..]
        }
        None => text,
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        // (The Unicode form first: what a reader should prefer.)
        if let Some(units) = wide {
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            clipboard.entries.push((ClipFormat::Standard(CF_UNICODETEXT), bytes));
        }
        clipboard.entries.push((ClipFormat::Standard(CF_TEXT), text.to_vec()));
        clipboard.entries.push((ClipFormat::Standard(CF_LOCALE), locale));
        clipboard.owner = owner;
        clipboard.open = open;
        clipboard.dirty = false;
    }
    publish(ctx, memory);
    if host_enabled(memory) {
        push_host(ctx, text);
    }
}

/// Clipboard text, if any (used by the EDIT control): the ANSI form.
pub fn get_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Vec<u8>> {
    available_formats(ctx, memory);
    if ask_owner(ctx, memory, CF_TEXT) {
        return None;
    }
    if let Some(text) = stored(ctx, &ClipFormat::Standard(CF_TEXT)) {
        return Some(text);
    }
    let code_page = stored(ctx, &ClipFormat::Standard(CF_LOCALE)).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    stored(ctx, &ClipFormat::Standard(CF_UNICODETEXT)).map(|wide| crate::win32::unicode::wide_to_cp(code_page, &units_of(&wide)))
}

/// UTF-16 code units of stored bytes, up to the first NUL.
fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect()
}

/// Put Unicode text on the clipboard (the console's copy): its UTF-16 form
/// and the ANSI form for programs that ask for CF_TEXT.
pub fn set_unicode_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    units: &[u16],
) {
    // (CF_TEXT in the code page of the input language, `set_texts`.)
    set_texts(ctx, memory, owner, &[], Some(units));
}

/// Clipboard text as UTF-16 (the console's paste): the Unicode form when
/// there is one, else the ANSI text.
pub fn get_unicode_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Vec<u16>> {
    available_formats(ctx, memory);
    if ask_owner(ctx, memory, CF_UNICODETEXT) {
        return None;
    }
    if let Some(wide) = stored(ctx, &ClipFormat::Standard(CF_UNICODETEXT)) {
        return Some(units_of(&wide));
    }
    let code_page = stored(ctx, &ClipFormat::Standard(CF_LOCALE)).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    stored(ctx, &ClipFormat::Standard(CF_TEXT)).map(|text| crate::win32::unicode::cp_to_wide(code_page, &text))
}

/// The bytes of memory format `cf` given what the clipboard stores
/// (`stored`), made from another format when Windows would synthesise
/// it: text with its terminating NUL in the code page or UTF-16 asked
/// for, the locale of text, either DIB from the other.
pub fn convert(cf: u32, stored: &dyn Fn(u32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    use crate::win32::unicode::{cp_to_wide, wide_to_cp};
    // (Text converts in its locale's code page, #696.)
    let code_page = || stored(CF_LOCALE).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    Some(match cf {
        CF_UNICODETEXT => {
            let units = match stored(CF_UNICODETEXT) {
                Some(wide) => units_of(&wide),
                None => cp_to_wide(code_page(), &text_of(&stored(CF_TEXT)?)),
            };
            units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect()
        }
        CF_TEXT | CF_OEMTEXT => {
            let text = match stored(CF_TEXT) {
                Some(text) => text_of(&text),
                None => wide_to_cp(code_page(), &units_of(&stored(CF_UNICODETEXT)?)),
            };
            text.into_iter().chain([0]).collect()
        }
        CF_LOCALE => match stored(CF_LOCALE) {
            Some(locale) => locale,
            None if stored(CF_TEXT).is_some() || stored(CF_UNICODETEXT).is_some() => 0x0409u32.to_le_bytes().to_vec(),
            None => return None,
        },
        CF_DIB => match stored(CF_DIB) {
            Some(dib) => dib,
            None => dibv5_to_dib(&stored(CF_DIBV5)?)?,
        },
        CF_DIBV5 => match stored(CF_DIBV5) {
            Some(dib) => dib,
            None => dib_to_dibv5(&stored(CF_DIB)?)?,
        },
        _ => stored(cf)?,
    })
}

/// Where a packed DIB's colour table (or a BITMAPINFOHEADER's bit-field
/// masks) and its pixels start, and its header's fields: header size,
/// bits per pixel, compression, colours used.
fn dib_layout(bytes: &[u8]) -> Option<(usize, usize, u32, u16, u32, u32)> {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = u32_at(0)?;
    if header < 40 {
        return None;
    }
    let bpp = bytes.get(14..16).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    let colors = if bpp <= 8 { if used == 0 { 1usize << bpp } else { used as usize } } else { used as usize };
    // A BITMAPINFOHEADER's masks follow it; a V4/V5 header holds them.
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let table = header as usize;
    let bits = table + masks + colors * 4;
    (bits <= bytes.len()).then_some((table, bits, header, bpp, compression, used))
}

/// A CF_DIBV5 (BITMAPV5HEADER) as a CF_DIB (BITMAPINFOHEADER): the same
/// pixels, bit-field masks after the header.
pub fn dibv5_to_dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let (table, _, header, _, compression, _) = dib_layout(bytes)?;
    if header == 40 {
        return Some(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&bytes[4..40]);
    if compression == 3 {
        out.extend_from_slice(&bytes[40..52]);
    }
    out.extend_from_slice(&bytes[table..]);
    Some(out)
}

/// A CF_DIB as a CF_DIBV5: a BITMAPV5HEADER (sRGB, its masks inside it),
/// the same colour table and pixels.
pub fn dib_to_dibv5(bytes: &[u8]) -> Option<Vec<u8>> {
    let (table, bits, header, bpp, compression, _) = dib_layout(bytes)?;
    if header >= 124 {
        return Some(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(bytes.len() + 124);
    out.extend_from_slice(&124u32.to_le_bytes());
    out.extend_from_slice(&bytes[4..40]);
    let masks: [u32; 4] = if compression == 3 && header == 40 {
        let m = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        [m(40), m(44), m(48), 0]
    } else if compression == 3 {
        let m = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        [m(40), m(44), m(48), if header >= 56 { m(52) } else { 0 }]
    } else if bpp == 32 {
        [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0]
    } else {
        [0; 4]
    };
    for mask in masks {
        out.extend_from_slice(&mask.to_le_bytes());
    }
    out.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
    out.extend_from_slice(&[0u8; 36]); // endpoints
    out.extend_from_slice(&[0u8; 12]); // gamma
    out.extend_from_slice(&4u32.to_le_bytes()); // LCS_GM_IMAGES
    out.extend_from_slice(&[0u8; 12]); // profile data, size, reserved
    let colors = bits - table - if header == 40 && compression == 3 { 12 } else { 0 };
    out.extend_from_slice(&bytes[bits - colors..]);
    Some(out)
}

// ── Metafile pictures (CF_METAFILEPICT, #658) ───────────────────────────

/// A METAFILEPICT { mm, xExt, yExt, hMF } in global memory, as a 32-bit
/// (16 bytes) or 64-bit process (24: the handle 8-aligned) lays it out:
/// (mm, xExt, yExt, hMF).
fn read_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<(i32, i32, i32, u32)> {
    let bytes = global_bytes(ctx, memory, handle)?;
    let at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let metafile = if memory.ptr_size() == 8 { at(16)? } else { at(12)? };
    Some((at(0)? as i32, at(4)? as i32, at(8)? as i32, metafile))
}

/// What the clipboard keeps of a METAFILEPICT: its mode and extents,
/// then its metafile's bytes.
fn picture_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Vec<u8>> {
    let (mode, x, y, metafile) = read_picture(ctx, memory, handle)?;
    let bits = crate::win32::wmf::clipboard_bytes(ctx, metafile)?;
    Some(join_picture(mode, x, y, &bits))
}

fn join_picture(mode: i32, x: i32, y: i32, bits: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + bits.len());
    for v in [mode, x, y] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(bits);
    out
}

/// (mode, x extent, y extent, metafile bytes) of a kept picture.
fn split_picture(bytes: &[u8]) -> Option<(i32, i32, i32, &[u8])> {
    let at = |i: usize| bytes.get(i..i + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    Some((at(0)?, at(4)?, at(8)?, bytes.get(12..)?))
}

/// A new METAFILEPICT in global memory for a kept picture, with a new
/// metafile handle.
fn picture_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, picture: &[u8]) -> Option<u32> {
    let (mode, x, y, bits) = split_picture(picture)?;
    let metafile = crate::win32::wmf::from_bits(ctx, bits)?;
    let mut out = Vec::with_capacity(24);
    for v in [mode, x, y] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    if memory.ptr_size() == 8 {
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&u64::from(metafile).to_le_bytes());
    } else {
        out.extend_from_slice(&metafile.to_le_bytes());
    }
    let handle = ctx.shared.borrow_mut().heap.alloc(out.len() as u32)?;
    memory.write_bytes(handle, &out)?;
    Some(handle)
}

/// Allocate a fresh guest handle holding the data for `cf`.
pub fn render(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> Option<u32> {
    poll_host(ctx, memory);
    // A promised text or DIB may come in another form.
    if ask_owner(ctx, memory, cf) {
        return None;
    }
    match cf {
        CF_BITMAP => {
            let bytes = convert(CF_DIB, &|id| stored(ctx, &ClipFormat::Standard(id)))?;
            let surface = dib_to_surface(&bytes)?;
            Some(
                ctx.shared
                    .borrow_mut()
                    .gdi
                    .insert(GdiObject::Bitmap(Bitmap { surface, dib: None })),
            )
        }
        CF_ENHMETAFILE => match stored(ctx, &ClipFormat::Standard(CF_ENHMETAFILE)) {
            Some(bytes) => crate::win32::emfdc::clipboard_handle(ctx, &bytes),
            // Made from the METAFILEPICT, as SetWinMetaFileBits makes it.
            None => {
                let picture = stored(ctx, &ClipFormat::Standard(CF_METAFILEPICT))?;
                let (mode, x, y, bits) = split_picture(&picture)?;
                crate::win32::wmf::clipboard_to_enhanced(ctx, memory, bits, (mode, x, y))
            }
        },
        CF_METAFILEPICT => {
            let picture = match stored(ctx, &ClipFormat::Standard(CF_METAFILEPICT)) {
                Some(picture) => picture,
                // Made from the enhanced metafile: MM_ANISOTROPIC, its
                // frame's size, GetWinMetaFileBits' metafile.
                None => {
                    let bytes = stored(ctx, &ClipFormat::Standard(CF_ENHMETAFILE))?;
                    let emf = crate::win32::emfdc::clipboard_handle(ctx, &bytes)?;
                    let made = crate::win32::wmf::clipboard_from_enhanced(ctx, memory, emf);
                    ctx.shared.borrow_mut().gdi.objects.remove(&emf);
                    let (mode, x, y, bits) = made?;
                    join_picture(mode, x, y, &bits)
                }
            };
            picture_handle(ctx, memory, &picture)
        }
        _ => {
            let bytes = if cf >= 0xC000 {
                stored(ctx, &format_of(ctx, cf))?
            } else {
                convert(cf, &|id| stored(ctx, &ClipFormat::Standard(id)))?
            };
            let handle = ctx
                .shared
                .borrow_mut()
                .heap
                .alloc(bytes.len().max(1) as u32)?;
            memory.write_bytes(handle, &bytes)?;
            Some(handle)
        }
    }
}

/// GetClipboardData: the handle stays owned by the clipboard.
pub fn get_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> u32 {
    if !is_available(ctx, memory, cf) {
        return 0;
    }
    // A promised format: rendered by its owner first. (The thread came
    // off the CPU waiting for another process's owner: the call is made
    // again, its result unused.)
    if ask_owner(ctx, memory, cf) {
        return 0;
    }
    if let Some(handle) = ctx.shared.borrow().clipboard.handles.get(&cf).copied() {
        return handle;
    }
    match render(ctx, memory, cf) {
        Some(handle) => {
            ctx.shared.borrow_mut().clipboard.handles.insert(cf, handle);
            handle
        }
        None => 0,
    }
}

// ── OLE data objects ─────────────────────────────────────────────────────

/// Call method `index` of a COM interface (stdcall, `this` first; in a
/// 64-bit process its vtable holds 64-bit pointers).
pub fn com_call(
    memory: &mut dyn GuestMemory,
    object: u32,
    index: u32,
    args: &[u32],
) -> Option<u32> {
    if memory.ptr_size() == 8 {
        let vtable = memory.read_ptr(object)?;
        let method = memory.read_ptr(u32::try_from(vtable).ok()? + index * 8)?;
        let call_args: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).map(u64::from).collect();
        return memory.call_guest_at(method, &call_args).map(|value| value as u32);
    }
    let vtable = memory.read_u32(object)?;
    let method = memory.read_u32(vtable + index * 4)?;
    let mut call_args = Vec::with_capacity(args.len() + 1);
    call_args.push(object);
    call_args.extend_from_slice(args);
    memory.call_guest(method, &call_args)
}

/// FORMATETC { cfFormat, ptd, dwAspect, lindex, tymed } and STGMEDIUM
/// { tymed, handle, pUnkForRelease } as a 32- or 64-bit process lays
/// them out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OleLayout {
    pub x64: bool,
}

impl OleLayout {
    pub fn of(memory: &dyn GuestMemory) -> Self {
        OleLayout { x64: memory.ptr_size() == 8 }
    }
    pub fn formatetc_size(self) -> u32 {
        if self.x64 { 32 } else { 20 }
    }
    pub fn medium_size(self) -> u32 {
        if self.x64 { 24 } else { 12 }
    }
    /// A FORMATETC asking for `cf` in `tymed` (any device, the content).
    pub fn formatetc(self, cf: u32, tymed: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(32);
        out.extend_from_slice(&(cf as u16).to_le_bytes());
        out.extend_from_slice(if self.x64 { &[0u8; 14] } else { &[0u8; 6] });
        for value in [1u32, u32::MAX, tymed] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        if self.x64 {
            out.extend_from_slice(&[0; 4]);
        }
        out
    }
    /// (cfFormat, tymed) of a FORMATETC.
    pub fn read_formatetc(self, memory: &mut dyn GuestMemory, at: u32) -> (u32, u32) {
        let cf = memory.read_bytes(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0);
        let tymed = memory.read_u32(at + if self.x64 { 24 } else { 16 }).unwrap_or(0);
        (cf, tymed)
    }
    /// (tymed, handle, pUnkForRelease) of a STGMEDIUM.
    pub fn read_medium(self, memory: &mut dyn GuestMemory, at: u32) -> (u32, u32, u32) {
        let tymed = memory.read_u32(at).unwrap_or(0);
        if self.x64 {
            (tymed, memory.read_ptr(at + 8).unwrap_or(0) as u32, memory.read_ptr(at + 16).unwrap_or(0) as u32)
        } else {
            (tymed, memory.read_u32(at + 4).unwrap_or(0), memory.read_u32(at + 8).unwrap_or(0))
        }
    }
    pub fn write_medium(self, memory: &mut dyn GuestMemory, at: u32, tymed: u32, handle: u32) {
        let mut out = vec![0u8; self.medium_size() as usize];
        out[..4].copy_from_slice(&tymed.to_le_bytes());
        let at_handle = if self.x64 { 8 } else { 4 };
        out[at_handle..at_handle + 4].copy_from_slice(&handle.to_le_bytes());
        let _ = memory.write_bytes(at, &out);
    }
}

/// Release a STGMEDIUM (ReleaseStgMedium).
pub fn release_medium(ctx: &ApiContext, memory: &mut dyn GuestMemory, medium: u32) {
    let layout = OleLayout::of(memory);
    let (tymed, handle, release) = layout.read_medium(memory, medium);
    if release != 0 {
        com_call(memory, release, 2, &[]);
    } else if handle != 0 {
        match tymed {
            TYMED_HGLOBAL => {
                ctx.shared.borrow_mut().heap.global_free(handle);
            }
            TYMED_GDI | TYMED_ENHMF => {
                ctx.shared.borrow_mut().gdi.objects.remove(&handle);
            }
            // The METAFILEPICT and its metafile.
            TYMED_MFPICT => free_handle(ctx, memory, CF_METAFILEPICT, handle),
            _ => {}
        }
    }
    let _ = memory.write_bytes(medium, &vec![0u8; layout.medium_size() as usize]);
}

/// The formats a guest IDataObject offers (EnumFormatEtc), as (format,
/// medium) to ask it for: memory, and a GDI bitmap for CF_BITMAP; what
/// QueryGetData accepts of the usual ones when it lists none.
fn offered_formats(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) -> Vec<(u32, u32)> {
    let layout = OleLayout::of(memory);
    let scratch = ctx.shared.borrow_mut().heap.alloc(96).unwrap_or(0);
    if scratch == 0 {
        return Vec::new();
    }
    let (fmt, enum_out, fetched) = (scratch, scratch + 64, scratch + 72);
    let mut offered: Vec<(u32, u32)> = Vec::new();
    let _ = memory.write_ptr(enum_out, 0);
    if com_call(memory, object, 8, &[1, enum_out]) == Some(0) {
        let enumerator = memory.read_ptr(enum_out).unwrap_or(0) as u32;
        if enumerator != 0 {
            for _ in 0..32 {
                let _ = memory.write_u32(fetched, 0);
                let result = com_call(memory, enumerator, 3, &[1, fmt, fetched]);
                if result != Some(0) || memory.read_u32(fetched) != Some(1) {
                    break;
                }
                offered.push(layout.read_formatetc(memory, fmt));
            }
            com_call(memory, enumerator, 2, &[]);
        }
    }
    if offered.is_empty() {
        for (cf, tymed) in [(CF_DIB, TYMED_HGLOBAL), (CF_BITMAP, TYMED_GDI), (CF_TEXT, TYMED_HGLOBAL)] {
            let _ = memory.write_bytes(fmt, &layout.formatetc(cf, tymed));
            if com_call(memory, object, 5, &[fmt]) == Some(0) {
                offered.push((cf, tymed));
            }
        }
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (cf, tymed) in offered {
        let want = tymed_of(cf);
        if cf != 0 && tymed & want != 0 && !out.iter().any(|(c, _)| *c == cf) {
            out.push((cf, want));
        }
    }
    out
}

/// What a guest IDataObject offers, read into host bytes: each format it
/// offers that comes in global memory or as a bitmap (made a DIB). A drag
/// into another process carries this there.
pub fn read_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) -> Vec<(ClipFormat, Vec<u8>)> {
    offered_formats(ctx, memory, object)
        .into_iter()
        .filter_map(|(cf, tymed)| ole_get(ctx, memory, object, cf, tymed))
        .collect()
}

/// Ask a guest IDataObject for `cf` in medium `tymed` (GetData): the
/// format and bytes the clipboard keeps of it.
fn ole_get(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, cf: u32, tymed: u32) -> Option<(ClipFormat, Vec<u8>)> {
    let layout = OleLayout::of(memory);
    let scratch = ctx.shared.borrow_mut().heap.alloc(64)?;
    let (fmt, medium) = (scratch, scratch + 32);
    let _ = memory.write_bytes(fmt, &layout.formatetc(cf, tymed));
    layout.write_medium(memory, medium, 0, 0);
    let mut entry = None;
    if com_call(memory, object, 3, &[fmt, medium]) == Some(0) {
        let (got, handle, _) = layout.read_medium(memory, medium);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] GetData cf={cf} tymed={got} handle={handle:#x}");
        }
        entry = match (cf, got) {
            (CF_BITMAP, TYMED_GDI) => bitmap_surface(ctx, handle).map(|s| (ClipFormat::Standard(CF_DIB), surface_to_dib(&s))),
            (CF_METAFILEPICT, TYMED_MFPICT) => picture_bytes(ctx, memory, handle).map(|b| (ClipFormat::Standard(CF_METAFILEPICT), b)),
            (CF_ENHMETAFILE, TYMED_ENHMF) => crate::win32::emfdc::clipboard_bytes(ctx, handle).map(|b| (ClipFormat::Standard(CF_ENHMETAFILE), b)),
            (CF_TEXT | CF_OEMTEXT, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle).map(|b| (ClipFormat::Standard(CF_TEXT), text_of(&b))),
            (CF_UNICODETEXT, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle)
                .map(|b| (ClipFormat::Standard(CF_UNICODETEXT), units_of(&b).iter().flat_map(|u| u.to_le_bytes()).collect())),
            (_, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle).map(|b| (format_of(ctx, cf), b)),
            _ => None,
        };
        release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    entry
}

/// OleSetClipboard(object): the clipboard emptied, and what the data
/// object offers promised there by OLE's clipboard window of this
/// process, as on Windows: each format is asked of the object
/// (IDataObject::GetData) only when someone wants it (WM_RENDERFORMAT),
/// the rest by OleFlushClipboard or as the window goes
/// (WM_RENDERALLFORMATS). NULL: only emptied. The listeners are told
/// once.
pub fn ole_set(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) {
    sync(ctx, memory);
    let window = if object != 0 { ole_window(ctx, memory) } else { 0 };
    // OLE's clipboard window opens the clipboard for it.
    let open = std::mem::replace(&mut ctx.shared.borrow_mut().clipboard.open, if window != 0 { window } else { u32::MAX });
    empty_as(ctx, memory, window);
    if object != 0 {
        com_call(memory, object, 1, &[]);
        let offered = offered_formats(ctx, memory, object);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] OleSetClipboard: {window:#x} promises {offered:?}");
        }
        let promised: Vec<ClipFormat> = offered.iter().map(|&(cf, _)| format_of(ctx, cf)).collect();
        {
            let mut shared = ctx.shared.borrow_mut();
            let clipboard = &mut shared.clipboard;
            clipboard.entries.clear();
            clipboard.delayed.clear();
            for format in promised {
                if !clipboard.delayed.contains(&format) {
                    clipboard.delayed.push(format);
                }
            }
            clipboard.ole_formats = offered.clone();
            clipboard.ole_source = object;
            clipboard.owner = window;
        }
        publish(ctx, memory);
        // The host's clipboard is given the text at once.
        if host_enabled(memory) && offered.iter().any(|&(cf, _)| matches!(cf, CF_TEXT | CF_UNICODETEXT | CF_OEMTEXT)) {
            ask_owner(ctx, memory, CF_TEXT);
            if let Some(text) = stored(ctx, &ClipFormat::Standard(CF_TEXT)) {
                push_host(ctx, &text);
            }
        }
    }
    let dirty = {
        let mut shared = ctx.shared.borrow_mut();
        shared.clipboard.open = open;
        std::mem::take(&mut shared.clipboard.dirty)
    };
    if dirty {
        notify(ctx, memory);
    }
}

/// The class of OLE's clipboard window.
pub const OLE_WINDOW_CLASS: &str = "CLIPBRDWNDCLASS";

/// This process's OLE clipboard window, made (message-only, on the
/// calling thread) the first time.
fn ole_window(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let existing = ctx.shared.borrow().clipboard.ole_window;
    if existing != 0 && crate::win32::user::is_window(ctx, existing) {
        return existing;
    }
    crate::win32::user::ensure_builtin_classes(ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(OLE_WINDOW_CLASS)) {
            let atom = 0xC000 + shared.gui.classes.len() as u32;
            shared.gui.classes.push(crate::win32::GuestClass {
                name: OLE_WINDOW_CLASS.to_owned(),
                wndproc: ctx.builtin_proc("OTW_OleClipboardProc"),
                atom,
                ..crate::win32::GuestClass::default()
            });
        }
    }
    let hwnd = crate::win32::user::create_window(
        ctx,
        memory,
        crate::win32::user::CreateParams {
            class: OLE_WINDOW_CLASS.to_owned(),
            title: b"ClipboardWindow".to_vec(),
            style: 0x8000_0000 | 0x0400_0000, // WS_POPUP | WS_CLIPSIBLINGS
            parent: crate::win32::user::HWND_MESSAGE,
            ..Default::default()
        },
    );
    ctx.shared.borrow_mut().clipboard.ole_window = hwnd;
    hwnd
}

/// OLE's clipboard window's procedure: it renders a format of the data
/// object it put there when asked (WM_RENDERFORMAT), all of the ones still
/// promised as it goes (WM_RENDERALLFORMATS), and lets the object go when
/// the contents are replaced (WM_DESTROYCLIPBOARD) or it is destroyed.
pub fn ole_window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        WM_RENDERFORMAT => {
            ole_render(ctx, memory, wparam);
            0
        }
        WM_RENDERALLFORMATS => {
            let owns = ctx.shared.borrow().clipboard.system.with(|s| s.owner == hwnd);
            if owns {
                ole_render_all(ctx, memory);
            }
            0
        }
        WM_DESTROYCLIPBOARD => {
            ole_release(ctx, memory);
            0
        }
        0x0002 => {
            // WM_DESTROY
            ole_release(ctx, memory);
            let mut shared = ctx.shared.borrow_mut();
            if shared.clipboard.ole_window == hwnd {
                shared.clipboard.ole_window = 0;
            }
            0
        }
        _ => crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// Let the data object OleSetClipboard was given go.
fn ole_release(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let source = {
        let mut shared = ctx.shared.borrow_mut();
        shared.clipboard.ole_formats.clear();
        std::mem::take(&mut shared.clipboard.ole_source)
    };
    if source != 0 {
        com_call(memory, source, 2, &[]);
    }
}

/// Render promised format `cf` from the data object (GetData): there,
/// or not promised any more if the object would not give it.
fn ole_render(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) {
    let (source, tymed) = {
        let shared = ctx.shared.borrow();
        let clipboard = &shared.clipboard;
        (clipboard.ole_source, clipboard.ole_formats.iter().find(|(c, _)| *c == cf).map(|&(_, t)| t))
    };
    let entry = match (source, tymed) {
        (0, _) | (_, None) => None,
        (source, Some(tymed)) => ole_get(ctx, memory, source, cf, tymed),
    };
    let asked = format_of(ctx, cf);
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        clipboard.delayed.retain(|f| *f != asked);
        if let Some((format, bytes)) = entry {
            clipboard.delayed.retain(|f| *f != format);
            clipboard.entries.retain(|(f, _)| *f != format);
            clipboard.entries.push((format, bytes));
        }
        clipboard.generation += 1;
    }
    // (The contents did not change, they arrived.)
    publish_quietly(ctx);
}

/// Render every format the data object still has promised.
fn ole_render_all(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let formats = ctx.shared.borrow().clipboard.ole_formats.clone();
    for (cf, _) in formats {
        let format = format_of(ctx, cf);
        if ctx.shared.borrow().clipboard.delayed.contains(&format) {
            ole_render(ctx, memory, cf);
        }
    }
}

/// OleFlushClipboard: what the data object put there is rendered (each
/// format still promised) and the object let go; the data stays after
/// the program ends, and OleIsCurrentClipboard is S_FALSE from then.
pub fn ole_flush(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    sync(ctx, memory);
    let (source, window) = {
        let shared = ctx.shared.borrow();
        (shared.clipboard.ole_source, shared.clipboard.ole_window)
    };
    if source == 0 {
        return;
    }
    let owns = window != 0 && ctx.shared.borrow().clipboard.system.with(|s| s.owner == window);
    if owns {
        ole_render_all(ctx, memory);
    }
    ole_release(ctx, memory);
}

/// OleInitialize: one more use of OLE in this process.
pub fn ole_initialized(ctx: &ApiContext) {
    ctx.shared.borrow_mut().clipboard.ole_inits += 1;
}

/// OleUninitialize: the last one takes OLE's clipboard window away (what
/// it still promised is rendered as it goes, WM_RENDERALLFORMATS).
pub fn ole_uninitialized(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let last = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        if clipboard.ole_inits == 0 {
            return;
        }
        clipboard.ole_inits -= 1;
        clipboard.ole_inits == 0
    };
    if last {
        ole_window_goes(ctx, memory);
    }
}

/// The process ends (ExitProcess): its OLE clipboard window goes as its
/// thread's windows do on Windows, rendering what it still promised.
pub fn process_exiting(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    ole_window_goes(ctx, memory);
}

fn ole_window_goes(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let window = ctx.shared.borrow().clipboard.ole_window;
    if window != 0 && crate::win32::user::is_window(ctx, window) {
        crate::win32::user::destroy_window(ctx, memory, window);
    }
    ctx.shared.borrow_mut().clipboard.ole_window = 0;
}

// ── Dropped files (WM_DROPFILES, CF_HDROP) ───────────────────────────────

pub const WM_DROPFILES: u32 = 0x0233;
pub const WS_EX_ACCEPTFILES: u32 = 0x0000_0010;

/// A DROPFILES block (CF_HDROP's data, WM_DROPFILES's handle): the
/// header { pFiles, pt, fNC, fWide }, then each name NUL-terminated and
/// one more NUL; UTF-16 names when `wide`.
pub fn dropfiles(paths: &[&str], point: (i32, i32), wide: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [20u32, point.0 as u32, point.1 as u32, 0, wide as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for path in paths {
        if wide {
            out.extend(path.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()));
        } else {
            let units: Vec<u16> = path.encode_utf16().collect();
            out.extend(crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units).into_iter().chain([0]));
        }
    }
    out.extend_from_slice(if wide { &[0, 0] } else { &[0] });
    out
}

/// The file names in a DROPFILES block, as UTF-16, and where it was
/// dropped.
pub fn dropped_files(bytes: &[u8]) -> (Vec<Vec<u16>>, (i32, i32)) {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let (offset, x, y, wide) = (u32_at(0) as usize, u32_at(4) as i32, u32_at(8) as i32, u32_at(16) != 0);
    let mut names = Vec::new();
    let mut at = offset;
    while at < bytes.len() {
        let name: Vec<u16> = if wide {
            bytes[at..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect()
        } else {
            crate::win32::unicode::ansi_to_wide(&text_of(&bytes[at..]))
        };
        if name.is_empty() {
            break;
        }
        at += if wide { 2 * (name.len() + 1) } else { text_of(&bytes[at..]).len() + 1 };
        names.push(name);
    }
    (names, (x, y))
}

/// DragQueryFile(drop, index, buffer, size): with index 0xFFFFFFFF the
/// number of files; with no buffer the length of name `index`; else that
/// name copied (cut to fit), and its length. DragQueryFileA gives it in
/// the ANSI code page, a character it lacks as its best fit (ż as 'z' in
/// 1252) or '?', as Windows converts it (#716).
pub fn drag_query_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, index: u32, buffer: u32, size: u32, wide: bool) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let (names, _) = dropped_files(&bytes);
    if index == u32::MAX {
        return names.len() as u32;
    }
    let Some(name) = names.get(index as usize) else { return 0 };
    let text: Vec<u8> = if wide { Vec::new() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, name) };
    let length = if wide { name.len() } else { text.len() };
    if buffer == 0 {
        return length as u32;
    }
    if size == 0 {
        return 0;
    }
    let copied = length.min(size as usize - 1);
    if wide {
        crate::win32::unicode::write_wide(memory, buffer, &name[..copied], true);
    } else {
        let _ = write_cstr(memory, buffer, &text[..copied]);
    }
    copied as u32
}

/// DragQueryPoint(drop, &point): where the files were dropped, in the
/// window's client area; whether that was in it.
pub fn drag_query_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, point: u32) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let (_, (x, y)) = dropped_files(&bytes);
    let _ = memory.write_u32(point, x as u32);
    let _ = memory.write_u32(point + 4, y as u32);
    (bytes.get(12..16) == Some(&[0, 0, 0, 0])) as u32
}

/// DragAcceptFiles(window, accept): its WS_EX_ACCEPTFILES.
pub fn drag_accept_files(ctx: &ApiContext, hwnd: u32, accept: bool) {
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        if accept {
            window.ex_style |= WS_EX_ACCEPTFILES;
        } else {
            window.ex_style &= !WS_EX_ACCEPTFILES;
        }
    }
}

/// The window of this process that takes files dropped on `hwnd`: it,
/// or the nearest window it is inside that accepts files
/// (DragAcceptFiles).
pub fn drop_target(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let mut at = hwnd;
    for _ in 0..64 {
        let window = shared.gui.window(at)?;
        if window.ex_style & WS_EX_ACCEPTFILES != 0 {
            return Some(at);
        }
        at = window.parent;
    }
    None
}

/// Files dropped on `hwnd` at `point` (its client coordinates), as the
/// shell does for a program that takes them the old way: WM_DROPFILES
/// posted to the window that accepts them, with a DROPFILES block it
/// gives back with DragFinish. False when no window there takes files.
pub fn drop_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, paths: &[&str], point: (i32, i32)) -> bool {
    let Some(target) = drop_target(ctx, hwnd) else { return false };
    let bytes = dropfiles(paths, point, true);
    let Some(handle) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else { return false };
    if memory.write_bytes(handle, &bytes).is_none() {
        return false;
    }
    crate::win32::user::post(ctx, target, WM_DROPFILES, handle, 0);
    true
}

// ── USER32 API ───────────────────────────────────────────────────────────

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
        "GetUpdatedClipboardFormats" => {
            let formats = available_formats(ctx, memory);
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], formats.len() as u32);
            }
            if formats.len() > args[1] as usize {
                ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            for (i, cf) in formats.iter().enumerate() {
                let _ = memory.write_u32(args[0] + 4 * i as u32, *cf);
            }
            ok(1)
        }
        "GetPriorityClipboardFormat" => {
            let formats = available_formats(ctx, memory);
            if formats.is_empty() {
                return ok(0);
            }
            for index in 0..args[1].min(64) {
                let cf = memory.read_u32(args[0] + index * 4).unwrap_or(0);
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
                let _ = write_cstr(memory, args[1], &bytes);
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
                crate::win32::unicode::write_wide(memory, args[1], &units, true);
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn dib_round_trip() {
        let mut surface = Surface::new(5, 3, 24);
        surface.put(0, 0, 0xFF0000);
        surface.put(4, 2, 0x00FF00);
        let dib = surface_to_dib(&surface);
        let back = dib_to_surface(&dib).unwrap();
        assert_eq!(back.get(0, 0), Some(0xFF0000));
        assert_eq!(back.get(4, 2), Some(0x00FF00));
    }

    #[test]
    fn unicode_text_keeps_the_characters_outside_the_ansi_page() {
        use crate::win32::nt6::testing::x64;
        let (ctx, mut memory) = x64();
        let units: Vec<u16> = "Zażółć".encode_utf16().collect();
        set_unicode_text(&ctx, &mut memory, 0, &units);
        // Unicode readers get every character back.
        assert_eq!(get_unicode_text(&ctx, &mut memory), Some(units.clone()));
        let handle = render(&ctx, &mut memory, CF_UNICODETEXT).unwrap();
        let bytes = memory.read_bytes(handle, units.len() * 2 + 2).unwrap();
        let back: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
        assert_eq!(back, units);
        // ANSI readers get the code page's form: ó is in Windows-1252,
        // ż ł ć are not: their best fits, as Windows synthesises CF_TEXT
        // with WideCharToMultiByte (#707).
        assert_eq!(get_text(&ctx, &mut memory), Some(b"Zaz\xF3lc".to_vec()));
    }

    #[test]
    fn host_text_conversion_uses_crlf() {
        assert_eq!(from_host_text("a\nb"), b"a\r\nb");
        assert_eq!(to_host_text(b"a\r\nb"), "a\nb");
    }
    // ── Several processes, windows and guest code ───────────────────────

    /// A process's memory, as bytes.
    #[derive(Default)]
    struct Bytes(std::collections::BTreeMap<u32, u8>, u32);

    impl GuestMemory for Bytes {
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
        fn ptr_size(&self) -> u32 {
            self.1
        }
    }

    type Code = Box<dyn FnMut(&mut Bytes, u64, &[u64]) -> u64>;

    /// A process's memory whose guest code is `code`: called with the
    /// function's address and arguments (a window procedure, a COM
    /// method).
    struct Guest {
        bytes: Bytes,
        code: Code,
    }

    impl Guest {
        fn new(ptr_size: u32, code: impl FnMut(&mut Bytes, u64, &[u64]) -> u64 + 'static) -> Self {
            Guest { bytes: Bytes(Default::default(), ptr_size), code: Box::new(code) }
        }
    }

    impl GuestMemory for Guest {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.bytes.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.bytes.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.bytes.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.bytes.1
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            Some((self.code)(&mut self.bytes, u64::from(func), &wide) as u32)
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            Some((self.code)(&mut self.bytes, func, args))
        }
    }

    /// A window procedure's address in these tests.
    const PROC: u32 = 0x7000;

    /// A 32-bit process with a window `hwnd` whose procedure is `PROC`.
    fn process_with(hwnd: u32) -> ApiContext {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PROC, ..Default::default() });
        ctx
    }

    fn user32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        let count = arg_count(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(count, args.len(), "{name}'s arguments");
        dispatch(ctx, memory, name, args, count).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// A global memory block holding `bytes`.
    fn global(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let handle = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap();
        memory.write_bytes(handle, bytes).unwrap();
        handle
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
    }

    fn wide_at(memory: &mut dyn GuestMemory, handle: u32) -> String {
        let mut units = Vec::new();
        while let Some(unit) = memory.read_bytes(handle + 2 * units.len() as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]])) {
            if unit == 0 || units.len() > 4096 {
                break;
            }
            units.push(unit);
        }
        String::from_utf16_lossy(&units)
    }

    /// What window `hwnd` of `ctx` was posted, by message number.
    fn posted(ctx: &ApiContext, hwnd: u32, message: u32) -> usize {
        ctx.shared.borrow().gui.posted.iter().filter(|m| m.hwnd == hwnd && m.message == message).count()
    }

    #[test]
    fn windows_synthesises_text_and_dib_formats() {
        assert_eq!(synthesized(&[CF_UNICODETEXT]), vec![CF_UNICODETEXT, CF_TEXT, CF_OEMTEXT, CF_LOCALE]);
        assert_eq!(synthesized(&[CF_TEXT]), vec![CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE]);
        assert_eq!(synthesized(&[CF_DIBV5]), vec![CF_DIBV5, CF_DIB, CF_BITMAP]);
        assert_eq!(synthesized(&[CF_DIB, CF_HDROP]), vec![CF_DIB, CF_HDROP, CF_BITMAP, CF_DIBV5]);
        assert_eq!(synthesized(&[0xC001]), vec![0xC001]);
    }

    #[test]
    fn text_converts_between_the_code_page_and_unicode() {
        let unicode = |id: u32| (id == CF_UNICODETEXT).then(|| wide("Zażółć 😀"));
        let wide_back = convert(CF_UNICODETEXT, &unicode).unwrap();
        assert_eq!(wide_back, wide("Zażółć 😀"), "kept whole, emoji and all");
        let ansi = convert(CF_TEXT, &unicode).unwrap();
        assert_eq!(ansi, b"Zaz\xF3lc ??\0", "best fits (#707), the emoji's halves '?'");
        assert_eq!(convert(CF_OEMTEXT, &unicode), Some(ansi));
        assert_eq!(convert(CF_LOCALE, &unicode), Some(0x0409u32.to_le_bytes().to_vec()));
        let text = |id: u32| (id == CF_TEXT).then(|| b"caf\xE9".to_vec());
        assert_eq!(convert(CF_UNICODETEXT, &text), Some(wide("café")));
        assert_eq!(convert(CF_TEXT, &text), Some(b"caf\xE9\0".to_vec()));
        let nothing = |_: u32| None;
        assert_eq!(convert(CF_LOCALE, &nothing), None);
        assert_eq!(convert(CF_UNICODETEXT, &nothing), None);
    }

    #[test]
    fn a_dib_and_a_dibv5_convert_both_ways() {
        // 24-bit: the same pixels behind either header.
        let mut surface = Surface::new(3, 2, 24);
        surface.put(0, 0, 0xFF0000);
        surface.put(2, 1, 0x0000FF);
        let dib = surface_to_dib(&surface);
        let v5 = dib_to_dibv5(&dib).unwrap();
        assert_eq!(u32::from_le_bytes(v5[..4].try_into().unwrap()), 124);
        assert_eq!(&v5[56..60], &0x7352_4742u32.to_le_bytes(), "sRGB");
        assert_eq!(v5.len(), dib.len() - 40 + 124);
        let back = dib_to_surface(&v5).unwrap();
        assert_eq!((back.get(0, 0), back.get(2, 1)), (Some(0xFF0000), Some(0x0000FF)));
        assert_eq!(dibv5_to_dib(&v5), Some(dib.clone()));
        // 32-bit with bit fields: the masks after a BITMAPINFOHEADER, in a
        // BITMAPV5HEADER.
        let mut fields = Vec::new();
        for value in [40u32, 1, 1] {
            fields.extend_from_slice(&value.to_le_bytes());
        }
        fields.extend_from_slice(&1u16.to_le_bytes());
        fields.extend_from_slice(&32u16.to_le_bytes());
        for value in [3u32, 4, 0, 0, 0, 0, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0x8040_2010] {
            fields.extend_from_slice(&value.to_le_bytes());
        }
        let v5 = dib_to_dibv5(&fields).unwrap();
        assert_eq!(&v5[40..52], &fields[40..52], "the masks, inside the header");
        assert_eq!(&v5[124..], &0x8040_2010u32.to_le_bytes(), "the pixel");
        assert_eq!(dibv5_to_dib(&v5), Some(fields.clone()));
        // Through the clipboard: a DIB put there is there as a DIBV5.
        let stored = |id: u32| (id == CF_DIB).then(|| fields.clone());
        assert_eq!(convert(CF_DIBV5, &stored), Some(v5));
    }

    #[test]
    fn processes_that_share_a_clipboard_see_each_others_text() {
        let (one, two) = (process_with(0x10), process_with(0x20));
        two.shared.borrow_mut().clipboard.system = one.shared.borrow().clipboard.system.clone();
        let (mut m1, mut m2) = (Bytes(Default::default(), 4), Bytes(Default::default(), 4));
        let before = user32(&two, &mut m2, "GetClipboardSequenceNumber", &[]);
        assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
        assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
        let handle = global(&one, &mut m1, &wide("Zażółć 😀"));
        assert_eq!(user32(&one, &mut m1, "SetClipboardData", &[CF_UNICODETEXT, handle]), handle);
        assert_eq!(user32(&one, &mut m1, "CloseClipboard", &[]), 1);
        assert!(user32(&two, &mut m2, "GetClipboardSequenceNumber", &[]) > before);
        assert_eq!(user32(&two, &mut m2, "GetClipboardOwner", &[]), 0x10);
        assert_eq!(user32(&two, &mut m2, "IsClipboardFormatAvailable", &[CF_TEXT]), 1);
        assert_eq!(user32(&two, &mut m2, "OpenClipboard", &[0x20]), 1);
        let got = user32(&two, &mut m2, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_ne!(got, 0);
        assert_eq!(wide_at(&mut m2, got), "Zażółć 😀");
        user32(&two, &mut m2, "CloseClipboard", &[]);
        // And back: the second's copy replaces the first's.
        set_unicode_text(&two, &mut m2, 0x20, &"ąę".encode_utf16().collect::<Vec<_>>());
        assert_eq!(get_unicode_text(&one, &mut m1), Some("ąę".encode_utf16().collect()));
        assert_eq!(user32(&one, &mut m1, "GetClipboardOwner", &[]), 0x20);
        // A process of its own session sees none of it.
        let other = process_with(0x30);
        assert_eq!(user32(&other, &mut Bytes(Default::default(), 4), "CountClipboardFormats", &[]), 0);
    }

    #[test]
    fn a_moveable_hglobal_is_read_through_its_handle_and_freed_with_it() {
        // #661: programs give SetClipboardData GMEM_MOVEABLE blocks, whose
        // handle is not their data; the other process gets the text, and
        // EmptyClipboard frees the block and its handle.
        let (one, two) = (process_with(0x10), process_with(0x20));
        two.shared.borrow_mut().clipboard.system = one.shared.borrow().clipboard.system.clone();
        let (mut m1, mut m2) = (Bytes(Default::default(), 4), Bytes(Default::default(), 4));
        let handle = crate::win32::kernel32::global_alloc(&one, &mut m1, true, 0x2002, 6);
        let (data, size) = one.shared.borrow().heap.global_data(handle).unwrap();
        assert_ne!(data, handle);
        assert_eq!(size, 6);
        m1.write_bytes(data, b"moved\0").unwrap();
        assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
        assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
        assert_eq!(user32(&one, &mut m1, "SetClipboardData", &[CF_TEXT, handle]), handle);
        assert_eq!(user32(&one, &mut m1, "CloseClipboard", &[]), 1);
        assert_eq!(get_text(&two, &mut m2), Some(b"moved".to_vec()));
        assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
        assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
        user32(&one, &mut m1, "CloseClipboard", &[]);
        assert_eq!(one.shared.borrow().heap.global_data(handle), None, "freed");
        assert_eq!(one.shared.borrow().heap.size_of(data), None, "its data too");
    }

    #[test]
    fn listeners_hear_of_a_change_once_the_clipboard_is_closed() {
        let ctx = process_with(0x10);
        let mut memory = Bytes(Default::default(), 4);
        assert_eq!(user32(&ctx, &mut memory, "AddClipboardFormatListener", &[0x10]), 1);
        user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
        user32(&ctx, &mut memory, "EmptyClipboard", &[]);
        let handle = global(&ctx, &mut memory, b"one\0");
        user32(&ctx, &mut memory, "SetClipboardData", &[CF_TEXT, handle]);
        let handle = global(&ctx, &mut memory, &wide("one"));
        user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, handle]);
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 0, "not while it is open");
        user32(&ctx, &mut memory, "CloseClipboard", &[]);
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 1, "once, on CloseClipboard");
        // An EDIT control's copy, OLE's: once each.
        set_text(&ctx, &mut memory, 0x10, b"two");
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 2);
        ole_set(&ctx, &mut memory, 0);
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
        // Reading it changes nothing.
        get_text(&ctx, &mut memory);
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
        assert_eq!(user32(&ctx, &mut memory, "RemoveClipboardFormatListener", &[0x10]), 1);
        assert_eq!(user32(&ctx, &mut memory, "RemoveClipboardFormatListener", &[0x10]), 0);
        set_text(&ctx, &mut memory, 0x10, b"three");
        assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
    }

    #[test]
    fn a_change_is_whole_for_clipboard_history_only_once_the_clipboard_closes() {
        // A password manager copies the password and then its "keep it
        // out of the history" format: whoever watches must see both or
        // neither (#503).
        let ctx = process_with(0x10);
        ctx.shared.borrow_mut().pid = 42;
        let mut memory = Bytes(Default::default(), 4);
        let system = ctx.shared.borrow().clipboard.system.clone();
        let notified = || system.with(|s| (s.notified, s.changed_by, s.entries.len()));
        assert_eq!(notified(), (0, 0, 0));
        user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
        user32(&ctx, &mut memory, "EmptyClipboard", &[]);
        let handle = global(&ctx, &mut memory, &wide("hunter2"));
        user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, handle]);
        assert_eq!(notified().0, 0, "half-way: not yet");
        let exclude = ctx.shared.borrow_mut().gui.atoms.len() as u32 + 0xC000;
        ctx.shared.borrow_mut().gui.atoms.push("ExcludeClipboardContentFromMonitorProcessing".into());
        let marker = global(&ctx, &mut memory, &[0]);
        user32(&ctx, &mut memory, "SetClipboardData", &[exclude, marker]);
        assert_eq!(notified().0, 0);
        user32(&ctx, &mut memory, "CloseClipboard", &[]);
        let (sequence, by, formats) = notified();
        assert_eq!((sequence, by), (system.with(|s| s.sequence), 42), "whole, and whose");
        assert!(formats >= 2);
        assert!(system.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Named("excludeclipboardcontentfrommonitorprocessing".into()))));
        // An EDIT control's copy is whole at once.
        set_text(&ctx, &mut memory, 0x10, b"two");
        assert_eq!(notified().0, system.with(|s| s.sequence));
        // The shell's own change: whole, nobody's.
        let sequence = system.with(|s| s.replace(vec![(ClipFormat::Standard(CF_TEXT), b"x\0".to_vec())]));
        assert_eq!(notified(), (sequence, 0, 1));
        assert_eq!(get_text(&ctx, &mut memory).as_deref(), Some(&b"x\0"[..]));
    }

    #[test]
    fn a_listener_in_another_process_hears_of_a_change() {
        use crate::win32::kobj;
        let (owner, other) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let hwnd = kobj::window_slot(owner) << kobj::HWND_SLOT_SHIFT | 0x1000;
        let listener = process_with(hwnd);
        listener.shared.borrow_mut().pid = owner;
        kobj::with(|k| k.add_window(hwnd, owner));
        let changer = ApiContext::default();
        changer.shared.borrow_mut().pid = other;
        changer.shared.borrow_mut().clipboard.system = listener.shared.borrow().clipboard.system.clone();
        let mut memory = Bytes(Default::default(), 4);
        user32(&listener, &mut memory, "AddClipboardFormatListener", &[hwnd]);
        set_text(&changer, &mut Bytes(Default::default(), 4), 0, b"from the other process");
        assert!(crate::win32::xmsg::take(&listener), "a message came");
        assert_eq!(posted(&listener, hwnd, WM_CLIPBOARDUPDATE), 1);
        assert_eq!(get_text(&listener, &mut memory), Some(b"from the other process".to_vec()));
        kobj::with(|k| {
            k.end(owner, 0);
            k.end(other, 0);
        });
        // Its window gone, it is told nothing more, and dropped.
        listener.shared.borrow_mut().gui.windows.clear();
        set_text(&changer, &mut Bytes(Default::default(), 4), 0, b"again");
        assert!(listener.shared.borrow().clipboard.system.with(|s| s.listeners.is_empty()));
    }

    #[test]
    fn the_shells_change_tells_the_old_owner_the_viewer_chain_and_the_listeners() {
        use crate::win32::xmsg::Kind;
        // 0x10 owned it (process 1), 0x20 heads the viewer chain
        // (process 2), 0x30 and 0x40 listen (processes 2 and 3); 0x50's
        // window is gone.
        let process_of = |hwnd: u32| match hwnd {
            0x10 => Some(1),
            0x20 | 0x30 => Some(2),
            0x40 => Some(3),
            _ => None,
        };
        let told = shell_messages(0x10, &[0x30, 0x40, 0x50], 0x20, process_of);
        assert_eq!(
            told,
            vec![
                (1, 0x10, WM_DESTROYCLIPBOARD, Kind::Notify),
                (2, 0x20, WM_DRAWCLIPBOARD, Kind::Notify),
                (2, 0x30, WM_CLIPBOARDUPDATE, Kind::Posted),
                (3, 0x40, WM_CLIPBOARDUPDATE, Kind::Posted),
            ]
        );
        // Nobody owning it, no chain: the listeners only.
        assert_eq!(shell_messages(0, &[0x40], 0, process_of), vec![(3, 0x40, WM_CLIPBOARDUPDATE, Kind::Posted)]);
    }

    #[test]
    fn a_program_hears_of_the_shells_own_copy() {
        // #614: a screenshot, a clipboard history paste or the launcher's
        // Copy reach a program as another program's copy would.
        use crate::win32::kobj;
        let (pid, gone) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let slot = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT;
        let (listener, viewer, owner) = (slot | 0x1000, slot | 0x1004, slot | 0x1008);
        let stale = kobj::window_slot(gone) << kobj::HWND_SLOT_SHIFT | 0x1000;
        let program = process_with(listener);
        program.shared.borrow_mut().pid = pid;
        for hwnd in [viewer, owner] {
            program.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PROC, ..Default::default() });
        }
        kobj::with(|k| {
            for hwnd in [listener, viewer, owner] {
                k.add_window(hwnd, pid);
            }
        });
        let mut memory = Bytes(Default::default(), 4);
        user32(&program, &mut memory, "AddClipboardFormatListener", &[listener]);
        set_text(&program, &mut memory, owner, b"the program's");
        program.shared.borrow_mut().gui.posted.clear();
        program.shared.borrow_mut().gui.sent.clear();
        let system = program.shared.borrow().clipboard.system.clone();
        system.with(|s| {
            s.viewer = viewer;
            s.listeners.push(stale);
        });
        let before = user32(&program, &mut memory, "GetClipboardSequenceNumber", &[]);

        let sequence = system.replace_from_shell(vec![(ClipFormat::Standard(CF_TEXT), b"C:\\shot.png\0".to_vec())]);

        assert_eq!(user32(&program, &mut memory, "GetClipboardSequenceNumber", &[]), sequence);
        assert_ne!(sequence, before);
        assert!(crate::win32::xmsg::take(&program), "messages came");
        assert_eq!(posted(&program, listener, WM_CLIPBOARDUPDATE), 1);
        let sent: Vec<(u32, u32)> = program.shared.borrow().gui.sent.iter().map(|m| (m.hwnd, m.message)).collect();
        assert_eq!(sent, vec![(owner, WM_DESTROYCLIPBOARD), (viewer, WM_DRAWCLIPBOARD)]);
        assert_eq!(get_text(&program, &mut memory).as_deref(), Some(&b"C:\\shot.png\0"[..]));
        assert_eq!(user32(&program, &mut memory, "GetClipboardOwner", &[]), 0, "nobody owns the shell's copy");
        // The window that is gone is no longer a listener.
        assert_eq!(system.with(|s| s.listeners.clone()), vec![listener]);
        kobj::with(|k| {
            k.end(pid, 0);
            k.end(gone, 0);
        });
    }

    #[test]
    fn the_viewer_chain_hears_of_changes_from_its_head() {
        use std::{cell::RefCell, rc::Rc};
        let ctx = process_with(0x10);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROC, ..Default::default() });
        let seen: Rc<RefCell<Vec<(u64, u64, u64, u64)>>> = Rc::default();
        let log = seen.clone();
        let mut memory = Guest::new(4, move |_, func, args| {
            assert_eq!(func, u64::from(PROC));
            log.borrow_mut().push((args[0], args[1], args[2], args[3]));
            0
        });
        let draw = |hwnd: u32| (u64::from(hwnd), u64::from(WM_DRAWCLIPBOARD), 0, 0);
        assert_eq!(user32(&ctx, &mut memory, "SetClipboardViewer", &[0x10]), 0);
        assert_eq!(seen.borrow().as_slice(), &[draw(0x10)], "told at once");
        assert_eq!(user32(&ctx, &mut memory, "SetClipboardViewer", &[0x20]), 0x10, "the next in the chain");
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardViewer", &[]), 0x20);
        seen.borrow_mut().clear();
        set_text(&ctx, &mut memory, 0x10, b"x");
        assert_eq!(seen.borrow().as_slice(), &[draw(0x20)], "the head only: it passes it on");
        // The second leaves: the head hears of it... it is the head, so
        // the next one heads the chain.
        seen.borrow_mut().clear();
        user32(&ctx, &mut memory, "ChangeClipboardChain", &[0x20, 0x10]);
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardViewer", &[]), 0x10);
        assert!(seen.borrow().is_empty());
        // One further down leaving: the head is told.
        user32(&ctx, &mut memory, "ChangeClipboardChain", &[0x30, 0]);
        assert_eq!(seen.borrow().as_slice(), &[(0x10, u64::from(WM_CHANGECBCHAIN), 0x30, 0)]);
    }

    #[test]
    fn a_promised_format_is_rendered_by_its_owner_when_asked_for() {
        use std::{cell::RefCell, rc::Rc};
        let ctx = process_with(0x10);
        let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (log, owner) = (asked.clone(), ctx.clone());
        // The owner's window procedure: WM_RENDERFORMAT puts the format
        // there (SetClipboardData without opening the clipboard).
        let mut memory = Guest::new(4, move |bytes, _, args| {
            if args[1] == u64::from(WM_RENDERFORMAT) {
                log.borrow_mut().push(args[2]);
                let data = if args[2] == u64::from(CF_UNICODETEXT) { wide("rendered ż") } else { b"custom".to_vec() };
                let handle = global(&owner, bytes, &data);
                user32(&owner, bytes, "SetClipboardData", &[args[2] as u32, handle]);
            }
            0
        });
        let custom = id_of(&ctx, &ClipFormat::Named("otw custom".into()));
        user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
        user32(&ctx, &mut memory, "EmptyClipboard", &[]);
        assert_eq!(user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]), 0);
        user32(&ctx, &mut memory, "SetClipboardData", &[custom, 0]);
        assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
        assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[CF_TEXT]), 1, "synthesised from the promise");
        assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[custom]), 1);
        assert!(asked.borrow().is_empty(), "nothing rendered yet");
        // Asked for its ANSI form: the owner renders the Unicode text.
        let text = user32(&ctx, &mut memory, "GetClipboardData", &[CF_TEXT]);
        assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT)]);
        assert_eq!(memory.read_bytes(text, 11), Some(b"rendered z\0".to_vec()));
        // What is still promised stays promised as it closes the
        // clipboard (#519): rendered only when someone asks.
        user32(&ctx, &mut memory, "CloseClipboard", &[]);
        assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT)]);
        let system = ctx.shared.borrow().clipboard.system.clone();
        assert_eq!(system.with(|s| s.delayed.clone()), vec![ClipFormat::Named("otw custom".into())]);
        let custom_data = user32(&ctx, &mut memory, "GetClipboardData", &[custom]);
        assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT), u64::from(custom)]);
        assert_eq!(memory.read_bytes(custom_data, 6), Some(b"custom".to_vec()));
        system.with(|s| {
            assert!(s.delayed.is_empty());
            // (The block as the heap gave it: rounded up.)
            assert!(s.entries.iter().any(|(f, b)| *f == ClipFormat::Named("otw custom".into()) && b.starts_with(b"custom")));
        });
        // Promising without the clipboard open fails.
        assert_eq!(user32(&ctx, &mut memory, "SetClipboardData", &[CF_TEXT, 0]), 0);
        assert!(ctx.shared.borrow().clipboard.delayed.is_empty());
    }

    /// A process's memory whose thread comes off the CPU when it waits
    /// (another thread is under it): the call is made again.
    struct OffCpu(Bytes);

    impl GuestMemory for OffCpu {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0 .1
        }
        fn suspend_thread(&mut self) -> bool {
            true
        }
    }

    /// Two processes of one session: the owner (its window `hwnd`, known
    /// to the kernel) and another.
    fn owner_and_other() -> (ApiContext, ApiContext, u32) {
        use crate::win32::kobj;
        let (owner_pid, other_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let hwnd = kobj::window_slot(owner_pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
        let owner = process_with(hwnd);
        owner.shared.borrow_mut().pid = owner_pid;
        // (Its first thread's window: that thread delivers what is sent.)
        owner.shared.borrow_mut().gui.windows[0].thread = 1;
        kobj::with(|k| k.add_window(hwnd, owner_pid));
        let other = ApiContext::default();
        other.shared.borrow_mut().pid = other_pid;
        other.shared.borrow_mut().clipboard.system = owner.shared.borrow().clipboard.system.clone();
        (owner, other, hwnd)
    }

    fn end(ctx: &ApiContext) {
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.end(pid, 0));
    }

    /// The owner promises Unicode text and a format of its own, and
    /// renders what it is asked for (`log`) from its window procedure.
    fn promising_owner(owner: &ApiContext, hwnd: u32, log: std::rc::Rc<std::cell::RefCell<Vec<u64>>>) -> (Guest, u32) {
        let me = owner.clone();
        let mut memory = Guest::new(4, move |bytes, _, args| {
            if args[1] == u64::from(WM_RENDERFORMAT) || args[1] == u64::from(WM_RENDERALLFORMATS) {
                log.borrow_mut().push(args[1] << 16 | args[2]);
            }
            if args[1] == u64::from(WM_RENDERFORMAT) && args[2] == u64::from(CF_UNICODETEXT) {
                let handle = global(&me, bytes, &wide("from the owner ż"));
                user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
            }
            0
        });
        let custom = id_of(owner, &ClipFormat::Named("otw custom".into()));
        user32(owner, &mut memory, "OpenClipboard", &[hwnd]);
        user32(owner, &mut memory, "EmptyClipboard", &[]);
        user32(owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
        user32(owner, &mut memory, "SetClipboardData", &[custom, 0]);
        user32(owner, &mut memory, "CloseClipboard", &[]);
        (memory, custom)
    }

    #[test]
    fn another_processs_paste_asks_the_owner_and_waits_for_its_answer() {
        // #519: GetClipboardData of a promised format in another process
        // sends the owner WM_RENDERFORMAT and waits for it.
        use std::{cell::RefCell, rc::Rc};
        let (owner, other, hwnd) = owner_and_other();
        let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (mut owner_memory, _) = promising_owner(&owner, hwnd, asked.clone());
        let system = owner.shared.borrow().clipboard.system.clone();
        let (sequence, notified) = system.with(|s| (s.sequence, s.notified));
        let mut waiting = OffCpu(Bytes(Default::default(), 4));
        assert_eq!(user32(&other, &mut waiting, "IsClipboardFormatAvailable", &[CF_TEXT]), 1, "synthesised from the promise");
        assert_eq!(user32(&other, &mut waiting, "GetClipboardOwner", &[]), hwnd);
        user32(&other, &mut waiting, "OpenClipboard", &[0]);
        // Asked: the message is on its way, the thread off the CPU.
        assert_eq!(user32(&other, &mut waiting, "GetClipboardData", &[CF_UNICODETEXT]), 0);
        assert!(asked.borrow().is_empty());
        // The owner's thread looks for messages: its window renders.
        assert!(crate::win32::user::deliver_sent(&owner, &mut owner_memory));
        assert_eq!(asked.borrow().as_slice(), &[u64::from(WM_RENDERFORMAT) << 16 | u64::from(CF_UNICODETEXT)]);
        // The call made again takes the answer and the data, once.
        let handle = user32(&other, &mut waiting, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_ne!(handle, 0);
        assert_eq!(wide_at(&mut waiting, handle), "from the owner ż");
        let text = user32(&other, &mut waiting, "GetClipboardData", &[CF_TEXT]);
        assert_eq!(waiting.read_bytes(text, 17), Some(b"from the owner z\0".to_vec()), "its ANSI form");
        assert_eq!(asked.borrow().len(), 1, "rendered once");
        user32(&other, &mut waiting, "CloseClipboard", &[]);
        // The contents did not change, they arrived: nobody is told again.
        assert_eq!(system.with(|s| (s.sequence, s.notified)), (sequence, notified));
        assert_eq!(system.with(|s| s.delayed.clone()), vec![ClipFormat::Named("otw custom".into())]);
        end(&owner);
        end(&other);
    }

    #[test]
    fn the_shells_ask_is_rendered_by_the_owner_once_unless_rendered_meanwhile() {
        // #670: clipboard history's WM_RENDERFORMAT reaches the owner as
        // another process's does (a registered format by name, in the
        // owner's numbering), is not waited for, and is dropped if the
        // format was rendered before the owner took it.
        use std::{cell::RefCell, rc::Rc};
        let (owner, other, hwnd) = owner_and_other();
        let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (mut owner_memory, custom) = promising_owner(&owner, hwnd, asked.clone());
        let system = owner.shared.borrow().clipboard.system.clone();
        let mut ask = ShellAsk::send(hwnd, &ClipFormat::Standard(CF_UNICODETEXT)).expect("the owner runs");
        assert!(!ask.done());
        assert!(crate::win32::user::deliver_sent(&owner, &mut owner_memory));
        assert_eq!(asked.borrow().as_slice(), &[u64::from(WM_RENDERFORMAT) << 16 | u64::from(CF_UNICODETEXT)]);
        assert!(ask.done(), "answered");
        assert!(system.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_UNICODETEXT))));
        // The custom format, by name: the owner's number for it arrives.
        let named = ShellAsk::send(hwnd, &ClipFormat::Named("otw custom".into())).unwrap();
        crate::win32::user::deliver_sent(&owner, &mut owner_memory);
        assert_eq!(asked.borrow().last().copied(), Some(u64::from(WM_RENDERFORMAT) << 16 | u64::from(custom)));
        named.give_up();
        // Asked again for the text, rendered meanwhile: dropped.
        let mut again = ShellAsk::send(hwnd, &ClipFormat::Standard(CF_UNICODETEXT)).unwrap();
        crate::win32::user::deliver_sent(&owner, &mut owner_memory);
        assert_eq!(asked.borrow().len(), 2, "not rendered twice");
        assert!(again.done(), "answered all the same");
        end(&owner);
        end(&other);
    }

    #[test]
    fn a_promise_of_an_owner_that_ended_is_gone() {
        use std::{cell::RefCell, rc::Rc};
        let (owner, other, hwnd) = owner_and_other();
        let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (_owner_memory, custom) = promising_owner(&owner, hwnd, asked.clone());
        let mut memory = OffCpu(Bytes(Default::default(), 4));
        assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
        // Its process ends without destroying its window.
        end(&owner);
        assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 0);
        assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[custom]), 0);
        assert_eq!(user32(&other, &mut memory, "GetClipboardData", &[CF_UNICODETEXT]), 0, "and no wait for it");
        assert!(asked.borrow().is_empty());
        end(&other);
    }

    #[test]
    fn the_owner_renders_everything_as_its_window_is_destroyed() {
        // #519: DestroyWindow of the owner sends WM_RENDERALLFORMATS before
        // WM_DESTROY; what it renders stays for the other processes, the
        // rest is gone, and nobody owns the clipboard any more.
        use std::{cell::RefCell, rc::Rc};
        let (owner, other, hwnd) = owner_and_other();
        let seen: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (log, me) = (seen.clone(), owner.clone());
        let mut memory = Guest::new(4, move |bytes, _, args| {
            log.borrow_mut().push(args[1]);
            if args[1] == u64::from(WM_RENDERALLFORMATS) {
                // As Microsoft's sample does it: open, check, render, close.
                assert_eq!(user32(&me, bytes, "OpenClipboard", &[args[0] as u32]), 1);
                assert_eq!(user32(&me, bytes, "GetClipboardOwner", &[]), args[0] as u32);
                let handle = global(&me, bytes, &wide("kept"));
                user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
                user32(&me, bytes, "CloseClipboard", &[]);
            }
            0
        });
        let custom = id_of(&owner, &ClipFormat::Named("otw custom".into()));
        user32(&owner, &mut memory, "AddClipboardFormatListener", &[hwnd]);
        user32(&owner, &mut memory, "OpenClipboard", &[hwnd]);
        user32(&owner, &mut memory, "EmptyClipboard", &[]);
        user32(&owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
        user32(&owner, &mut memory, "SetClipboardData", &[custom, 0]);
        user32(&owner, &mut memory, "CloseClipboard", &[]);
        let system = owner.shared.borrow().clipboard.system.clone();
        let sequence = system.with(|s| s.sequence);
        seen.borrow_mut().clear();
        assert!(crate::win32::user::destroy_window(&owner, &mut memory, hwnd));
        let messages = seen.borrow().clone();
        let at = |m: u32| messages.iter().position(|&x| x == u64::from(m));
        assert!(at(WM_RENDERALLFORMATS).is_some() && at(WM_RENDERALLFORMATS) < at(crate::win32::user::WM_DESTROY), "{messages:x?}");
        assert_eq!(messages.iter().filter(|&&m| m == u64::from(WM_RENDERFORMAT)).count(), 0);
        assert_eq!(system.with(|s| (s.sequence, s.owner, s.delayed.is_empty())), (sequence, 0, true));
        let mut theirs = Bytes(Default::default(), 4);
        assert_eq!(user32(&other, &mut theirs, "GetClipboardOwner", &[]), 0);
        assert_eq!(user32(&other, &mut theirs, "IsClipboardFormatAvailable", &[custom]), 0, "not rendered: gone");
        user32(&other, &mut theirs, "OpenClipboard", &[0]);
        let handle = user32(&other, &mut theirs, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_eq!(wide_at(&mut theirs, handle), "kept");
        // An owner with nothing promised is told nothing.
        let (owner2, other2, hwnd2) = owner_and_other();
        let seen2: Rc<RefCell<Vec<u64>>> = Rc::default();
        let log2 = seen2.clone();
        let mut memory2 = Guest::new(4, move |_, _, args| {
            log2.borrow_mut().push(args[1]);
            0
        });
        set_text(&owner2, &mut memory2, hwnd2, b"plain");
        crate::win32::user::destroy_window(&owner2, &mut memory2, hwnd2);
        assert!(!seen2.borrow().contains(&u64::from(WM_RENDERALLFORMATS)));
        assert_eq!(get_text(&owner2, &mut memory2).as_deref(), Some(&b"plain"[..]));
        end(&owner);
        end(&other);
        end(&owner2);
        end(&other2);
    }

    /// DELAYCB.EXE and DELAYCB32.EXE (delaycb.c until #1048, #519) step
    /// by step, without the program or its two child processes: the owner
    /// promises Unicode text and a format of its own; a second process
    /// finds both (and CF_TEXT) there and its GetClipboardData asks the
    /// owner for the text alone, once; the owner destroys its window and
    /// renders its own format on WM_RENDERALLFORMATS, which comes once and
    /// before WM_DESTROY; a third process finds both there and nobody
    /// owning the clipboard. In a 32- and a 64-bit process.
    #[test]
    fn delaycb_guest_steps_promise_paste_elsewhere_and_the_owner_going() {
        use std::{cell::RefCell, rc::Rc};
        const TEXT: &str = "Za\u{17C}\u{F3}\u{142}\u{107} \u{1F600} delayed";
        const AT_THE_END: &[u8] = b"rendered at the end\0";
        for ptr_size in [4, 8] {
            let (owner, other, hwnd) = owner_and_other();
            owner.shared.borrow_mut().x64 = ptr_size == 8;
            other.shared.borrow_mut().x64 = ptr_size == 8;
            let custom = id_of(&owner, &ClipFormat::Named("DELAYCB custom".into()));
            // (asked for the text, the custom format, others, WM_RENDERALLFORMATS)
            let asked: Rc<RefCell<[u32; 4]>> = Rc::default();
            let messages: Rc<RefCell<Vec<u64>>> = Rc::default();
            let (counts, log, me) = (asked.clone(), messages.clone(), owner.clone());
            let mut memory = Guest::new(ptr_size, move |bytes, _, args| {
                log.borrow_mut().push(args[1]);
                if args[1] == u64::from(WM_RENDERFORMAT) {
                    if args[2] == u64::from(CF_UNICODETEXT) {
                        counts.borrow_mut()[0] += 1;
                        let handle = global(&me, bytes, &wide(TEXT));
                        user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
                    } else if args[2] == u64::from(custom) {
                        counts.borrow_mut()[1] += 1;
                        let handle = global(&me, bytes, b"custom data\0");
                        user32(&me, bytes, "SetClipboardData", &[custom, handle]);
                    } else {
                        counts.borrow_mut()[2] += 1;
                    }
                } else if args[1] == u64::from(WM_RENDERALLFORMATS) {
                    counts.borrow_mut()[3] += 1;
                    if user32(&me, bytes, "OpenClipboard", &[args[0] as u32]) != 0 {
                        if user32(&me, bytes, "GetClipboardOwner", &[]) == args[0] as u32 {
                            let handle = global(&me, bytes, AT_THE_END);
                            user32(&me, bytes, "SetClipboardData", &[custom, handle]);
                        }
                        user32(&me, bytes, "CloseClipboard", &[]);
                    }
                }
                0
            });
            assert_eq!(user32(&owner, &mut memory, "OpenClipboard", &[hwnd]), 1);
            user32(&owner, &mut memory, "EmptyClipboard", &[]);
            user32(&owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
            user32(&owner, &mut memory, "SetClipboardData", &[custom, 0]);
            user32(&owner, &mut memory, "CloseClipboard", &[]);
            // "promised: 1 1, owner mine: yes, rendered so far: 0"
            assert_eq!(user32(&owner, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
            assert_eq!(user32(&owner, &mut memory, "IsClipboardFormatAvailable", &[custom]), 1);
            assert_eq!(user32(&owner, &mut memory, "GetClipboardOwner", &[]), hwnd);
            assert_eq!(*asked.borrow(), [0, 0, 0, 0], "rendered before anyone asked");

            // "paste": the second process.
            let their_custom = id_of(&other, &ClipFormat::Named("DELAYCB custom".into()));
            let mut paste = OffCpu(Bytes(Default::default(), ptr_size));
            assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
            assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[CF_TEXT]), 1);
            assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[their_custom]), 1);
            assert_eq!(user32(&other, &mut paste, "OpenClipboard", &[0]), 1);
            // (Its thread waits; the owner, looking for messages, renders.)
            assert_eq!(user32(&other, &mut paste, "GetClipboardData", &[CF_UNICODETEXT]), 0);
            assert!(crate::win32::user::deliver_sent(&owner, &mut memory));
            let handle = user32(&other, &mut paste, "GetClipboardData", &[CF_UNICODETEXT]);
            assert_eq!(wide_at(&mut paste, handle), TEXT, "pointer size {ptr_size}");
            let handle = user32(&other, &mut paste, "GetClipboardData", &[CF_TEXT]);
            let ansi = paste.read_bytes(handle, 32).unwrap();
            let ansi = &ansi[..ansi.iter().position(|&b| b == 0).unwrap()];
            assert!(ansi.starts_with(b"Za") && ansi.ends_with(b" delayed"), "{ansi:x?}");
            user32(&other, &mut paste, "CloseClipboard", &[]);
            // "asked for the text 1 time(s), the custom format 0, others 0"
            assert_eq!(*asked.borrow(), [1, 0, 0, 0]);

            // DestroyWindow: "WM_DESTROY: WM_RENDERALLFORMATS came first:
            // yes", "WM_RENDERALLFORMATS: 1".
            messages.borrow_mut().clear();
            assert!(crate::win32::user::destroy_window(&owner, &mut memory, hwnd));
            let seen = messages.borrow().clone();
            let at = |m: u32| seen.iter().position(|&x| x == u64::from(m));
            assert!(at(WM_RENDERALLFORMATS).is_some() && at(WM_RENDERALLFORMATS) < at(crate::win32::user::WM_DESTROY), "{seen:x?}");
            assert_eq!(*asked.borrow(), [1, 0, 0, 1]);

            // "after": a third process. Nobody owns the clipboard; what the
            // owner rendered as it went and what it rendered when asked
            // are there.
            let third = ApiContext::default();
            third.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
            third.shared.borrow_mut().x64 = ptr_size == 8;
            third.shared.borrow_mut().clipboard.system = owner.shared.borrow().clipboard.system.clone();
            let third_custom = id_of(&third, &ClipFormat::Named("DELAYCB custom".into()));
            let mut after = Bytes(Default::default(), ptr_size);
            assert_eq!(user32(&third, &mut after, "GetClipboardOwner", &[]), 0);
            assert_eq!(user32(&third, &mut after, "OpenClipboard", &[0]), 1);
            let handle = user32(&third, &mut after, "GetClipboardData", &[third_custom]);
            assert_ne!(handle, 0);
            assert_eq!(after.read_bytes(handle, AT_THE_END.len()).unwrap(), AT_THE_END);
            let handle = user32(&third, &mut after, "GetClipboardData", &[CF_UNICODETEXT]);
            assert_eq!(wide_at(&mut after, handle), TEXT);
            user32(&third, &mut after, "CloseClipboard", &[]);
            end(&owner);
            end(&other);
            end(&third);
        }
    }

    #[test]
    fn a_promised_bitmap_is_asked_for_as_a_bitmap_and_read_as_a_dib() {
        // A program that promises CF_BITMAP (Paint) is asked for CF_BITMAP
        // when CF_DIB is wanted, and its bitmap is there as a DIB.
        use std::{cell::RefCell, rc::Rc};
        let ctx = process_with(0x10);
        let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (log, me) = (asked.clone(), ctx.clone());
        let mut memory = Guest::new(4, move |_, _, args| {
            if args[1] == u64::from(WM_RENDERFORMAT) {
                log.borrow_mut().push(args[2]);
                let mut surface = Surface::new(2, 2, 24);
                surface.put(1, 1, 0x00FF00);
                let bitmap = me.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
                set_data(&me, &mut Bytes(Default::default(), 4), CF_BITMAP, bitmap);
            }
            0
        });
        user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
        user32(&ctx, &mut memory, "EmptyClipboard", &[]);
        user32(&ctx, &mut memory, "SetClipboardData", &[CF_BITMAP, 0]);
        user32(&ctx, &mut memory, "CloseClipboard", &[]);
        assert_eq!(available_formats(&ctx, &mut memory), vec![CF_BITMAP, CF_DIB, CF_DIBV5]);
        let dib = user32(&ctx, &mut memory, "GetClipboardData", &[CF_DIB]);
        assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_BITMAP)]);
        let bytes = memory.read_bytes(dib, 40 + 16).unwrap();
        assert_eq!(dib_to_surface(&bytes).and_then(|s| s.get(1, 1)), Some(0x00FF00));
        assert!(ctx.shared.borrow().clipboard.delayed.is_empty());
    }

    #[test]
    fn the_owner_hears_that_its_contents_went() {
        use std::{cell::RefCell, rc::Rc};
        let ctx = process_with(0x10);
        let seen: Rc<RefCell<Vec<u64>>> = Rc::default();
        let log = seen.clone();
        let mut memory = Guest::new(4, move |_, _, args| {
            log.borrow_mut().push(args[1]);
            0
        });
        set_text(&ctx, &mut memory, 0x10, b"mine");
        assert!(seen.borrow().is_empty());
        set_text(&ctx, &mut memory, 0, b"someone else's");
        assert_eq!(seen.borrow().as_slice(), &[u64::from(WM_DESTROYCLIPBOARD)]);
    }

    /// #696: text on the clipboard converts between CF_TEXT and
    /// CF_UNICODETEXT in its locale's code page (Wine's
    /// `get_format_codepage`); a program's text without a locale gets its
    /// input language, as Windows sets CF_LOCALE when the clipboard
    /// closes: Polish's CF_TEXT is Windows-1250.
    #[test]
    fn clipboard_text_converts_in_its_locales_code_page() {
        let polish = 0x0415u32.to_le_bytes().to_vec();
        let text = |id: u32| match id {
            CF_TEXT => Some(b"\xB9\xBF\x80".to_vec()),
            CF_LOCALE => Some(polish.clone()),
            _ => None,
        };
        assert_eq!(convert(CF_UNICODETEXT, &text), Some(wide("ąż€")));
        let unicode = |id: u32| match id {
            CF_UNICODETEXT => Some(wide("ąż€")),
            CF_LOCALE => Some(0x0419u32.to_le_bytes().to_vec()),
            _ => None,
        };
        assert_eq!(convert(CF_TEXT, &unicode), Some(b"az\x88\0".to_vec()), "1251's euro is 0x88, ą and ż their best fits (#707)");
        assert_eq!(locale_code_page(&polish), 1250);
        assert_eq!(locale_code_page(&[]), 1252);
        // Set by a program under the Polish layout.
        let ctx = ApiContext::default();
        let mut memory = Bytes(Default::default(), 4);
        ctx.shared.borrow_mut().gui.keyboard_layout = 0x0415_0415;
        set_unicode_text(&ctx, &mut memory, 0, &"zażółć".encode_utf16().collect::<Vec<_>>());
        assert_eq!(stored(&ctx, &ClipFormat::Standard(CF_TEXT)), Some(b"za\xBF\xF3\xB3\xE6".to_vec()));
        assert_eq!(stored(&ctx, &ClipFormat::Standard(CF_LOCALE)), Some(polish.clone()));
        set_text(&ctx, &mut memory, 0, b"\xB9");
        assert_eq!(get_unicode_text(&ctx, &mut memory), Some(vec![0x0105]), "ą");
        // Under US, Windows-1252.
        ctx.shared.borrow_mut().gui.keyboard_layout = 0x0409_0409;
        set_text(&ctx, &mut memory, 0, b"\xB9\x80");
        assert_eq!(get_unicode_text(&ctx, &mut memory), Some(vec![0x00B9, 0x20AC]));
    }

    #[test]
    fn format_names_come_back_in_either_character_set() {
        let ctx = ApiContext::default();
        let mut memory = Bytes(Default::default(), 4);
        let id = id_of(&ctx, &ClipFormat::Named("html format".into()));
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[id, 0x100, 64]), 11);
        assert_eq!(wide_at(&mut memory, 0x100), "html format");
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[id, 0x200, 5]), 4, "cut to fit");
        assert_eq!(wide_at(&mut memory, 0x200), "html");
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[CF_TEXT, 0x300, 64]), 0, "a standard format has none");
        // GetUpdatedClipboardFormats: all of them, or how many there are.
        set_text(&ctx, &mut memory, 0, b"x");
        assert_eq!(user32(&ctx, &mut memory, "GetUpdatedClipboardFormats", &[0x400, 2, 0x500]), 0);
        assert_eq!(memory.read_u32(0x500), Some(4));
        assert_eq!(user32(&ctx, &mut memory, "GetUpdatedClipboardFormats", &[0x400, 8, 0x500]), 1);
        // (The text's locale is stored with it, before the formats made
        // from it, as Wine's server adds it when the clipboard closes, #696.)
        assert_eq!(memory.read_bytes(0x400, 16).unwrap(), [1u32, 16, 7, 13].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    }

    #[test]
    fn a_registered_name_keeps_its_first_spelling_and_matches_without_case() {
        // #520: Windows compares the names without case and gives back the
        // spelling first registered; Qt reads every name back.
        let ctx = ApiContext::default();
        let mut memory = Bytes(Default::default(), 4);
        let register = |memory: &mut Bytes, name: &str, text: &str| {
            crate::win32::dispatch_with_memory(
                &ctx,
                memory,
                "USER32.dll",
                &crate::kernel::pe::ImportName::ByName(name.into()),
                &[0x100],
                0,
            )
            .map(|o| o.value)
            .unwrap_or_else(|| panic!("{name} for {text}"))
        };
        memory.write_bytes(0x100, b"HTML Format\0").unwrap();
        let first = register(&mut memory, "RegisterClipboardFormatA", "HTML Format");
        assert!(first >= 0xC000);
        memory.write_bytes(0x100, b"html format\0").unwrap();
        assert_eq!(register(&mut memory, "RegisterClipboardFormatA", "html format"), first);
        memory.write_bytes(0x100, &wide("Html FORMAT")).unwrap();
        assert_eq!(register(&mut memory, "RegisterClipboardFormatW", "Html FORMAT"), first);
        // Read back, A and W: the first spelling.
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameA", &[first, 0x200, 64]), 11);
        assert_eq!(memory.read_bytes(0x200, 12).unwrap(), b"HTML Format\0");
        assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[first, 0x300, 64]), 11);
        assert_eq!(wide_at(&mut memory, 0x300), "HTML Format");
        // Another name is another format.
        memory.write_bytes(0x100, b"HTML Format 2\0").unwrap();
        assert_ne!(register(&mut memory, "RegisterClipboardFormatA", "HTML Format 2"), first);
        // A format another process put there under another spelling is
        // the same one.
        assert_eq!(id_of(&ctx, &ClipFormat::Named("hTmL fOrMaT".into())), first);
        assert_eq!(ClipFormat::Named("HTML Format".into()), ClipFormat::Named("html format".into()));
        assert_ne!(ClipFormat::Named("HTML Format".into()), ClipFormat::Standard(first));
    }

    #[test]
    fn a_64_bit_program_gets_and_gives_the_clipboard_through_ole() {
        use crate::kernel::pe::ImportName;
        // OleGetClipboard's data object, as a 64-bit program sees it:
        // 64-bit vtable entries, FORMATETC and STGMEDIUM laid out with
        // 64-bit pointers (Qt read 32-bit entries as one pointer and
        // crashed, #21).
        let ctx = ApiContext::default();
        let mut memory = Bytes(Default::default(), 8);
        set_unicode_text(&ctx, &mut memory, 0, &"Zażółć 😀".encode_utf16().collect::<Vec<_>>());
        let ole = |memory: &mut Bytes, name: &str, args: &[u32]| {
            crate::win32::ole::dispatch(&ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value
        };
        assert_eq!(ole(&mut memory, "OleGetClipboard", &[0x100]), 0);
        let object = memory.read_ptr(0x100).unwrap() as u32;
        let vtable = memory.read_ptr(object).unwrap() as u32;
        assert_eq!(vtable, object + 8, "the vtable after its 64-bit pointer");
        let layout = OleLayout { x64: true };
        memory.write_bytes(0x200, &layout.formatetc(CF_UNICODETEXT, 1)).unwrap();
        assert_eq!(memory.read_u32(0x200 + 24), Some(1), "tymed at 24");
        assert_eq!(ole(&mut memory, "DataObj_GetData", &[object, 0x200, 0x300]), 0);
        assert_eq!(memory.read_u32(0x300), Some(1), "TYMED_HGLOBAL");
        let handle = memory.read_ptr(0x308).unwrap() as u32;
        assert_eq!(wide_at(&mut memory, handle), "Zażółć 😀");
        // Its formats, 32-byte FORMATETCs.
        assert_eq!(ole(&mut memory, "DataObj_EnumFormatEtc", &[object, 1, 0x400]), 0);
        let enumerator = memory.read_ptr(0x400).unwrap() as u32;
        assert_eq!(ole(&mut memory, "EnumFmt_Next", &[enumerator, 2, 0x500, 0x600]), 0);
        assert_eq!(memory.read_u32(0x600), Some(2));
        assert_eq!(layout.read_formatetc(&mut memory, 0x500), (CF_UNICODETEXT, 1));
        assert_eq!(layout.read_formatetc(&mut memory, 0x520), (CF_TEXT, 1));
    }

    #[test]
    fn a_64_bit_programs_data_object_is_read_with_64_bit_layouts() {
        // OleSetClipboard of a 64-bit program's IDataObject: its methods
        // through 64-bit vtable entries, its formats and media as 64-bit
        // FORMATETC and STGMEDIUM.
        let ctx = ole_process(0);
        let text = wide("Zażółć 😀");
        // The program's HGLOBAL with its text.
        let handle = ctx.shared.borrow_mut().heap.alloc(text.len() as u32).unwrap();
        let layout = OleLayout { x64: true };
        let mut memory = Guest::new(8, move |bytes, func, args| match func {
            // IUnknown.
            0x9000..=0x9002 | 0x9100..=0x9102 => 1,
            // IDataObject::GetData(format, medium).
            0x9003 => {
                let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
                if cf != CF_UNICODETEXT || tymed & 1 == 0 {
                    return 0x8004_0064;
                }
                layout.write_medium(bytes, args[2] as u32, 1, handle);
                0
            }
            // IDataObject::EnumFormatEtc(direction, &enumerator).
            0x9008 => {
                bytes.write_ptr(args[2] as u32, u64::from(ENUMERATOR));
                0
            }
            // IEnumFORMATETC::Next(count, formats, &fetched): one, then none.
            0x9103 => {
                let done = bytes.read_u32(0x3000).unwrap() != 0;
                bytes.write_u32(0x3000, 1);
                if done {
                    bytes.write_u32(args[3] as u32, 0);
                    return 1;
                }
                bytes.write_bytes(args[2] as u32, &layout.formatetc(CF_UNICODETEXT, 1));
                bytes.write_u32(args[3] as u32, 1);
                0
            }
            _ => 0x8000_4001,
        });
        memory.write_bytes(handle, &text).unwrap();
        for (object, base) in [(OBJECT, 0x9000u64), (ENUMERATOR, 0x9100)] {
            memory.write_ptr(object, u64::from(object + 0x80)).unwrap();
            for index in 0..18 {
                memory.write_ptr(object + 0x80 + 8 * index, base + u64::from(index)).unwrap();
            }
        }
        ole_set(&ctx, &mut memory, OBJECT);
        assert_eq!(get_unicode_text(&ctx, &mut memory), Some("Zażółć 😀".encode_utf16().collect()));
        assert_eq!(get_text(&ctx, &mut memory).map(|t| t.starts_with(b"Zaz\xF3lc")), Some(true));
        assert_eq!(ctx.shared.borrow().clipboard.ole_source, OBJECT);
    }

    /// A 2x2 CF_DIBV5 as Firefox's Copy Image gives it: 32 bits a pixel,
    /// bit fields (alpha too), bottom-up; red at the top left, blue at the
    /// bottom right, the rest white.
    fn firefox_dibv5() -> Vec<u8> {
        let mut out = Vec::new();
        for value in [124u32, 2, 2] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        for value in [3u32, 16, 0, 0, 0, 0, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000, 0x7352_4742] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.resize(124, 0);
        // Bottom row first.
        for pixel in [0xFFFF_FFFFu32, 0xFF00_00FF, 0xFFFF_0000, 0xFFFF_FFFF] {
            out.extend_from_slice(&pixel.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_picture_and_text_copied_in_a_64_bit_browser_paste_into_a_32_bit_program() {
        // #521, as on bare metal: Firefox's Copy Image (OleSetClipboard of
        // a data object offering CF_DIBV5, PNG and HTML Format) pastes
        // into IrfanView (GetClipboardData(CF_DIB) in another, 32-bit
        // process) and into Paint (OleGetClipboard: a bitmap), still
        // after Firefox has ended; its copied text (CF_UNICODETEXT, Polish
        // letters and an emoji) into Notepad++ whole.
        // Since #669 the browser's OLE clipboard window promises them and
        // renders each as it is asked for.
        use crate::win32::kobj;
        let (browser, viewer) = browser_and_viewer();
        let png = id_of(&browser, &ClipFormat::Named("PNG".into()));
        let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
        let mut firefox = data_object(&browser, vec![(CF_DIBV5, firefox_dibv5()), (png, b"\x89PNG...".to_vec()), (html, b"Version:0.9\r\n<img>".to_vec())], asked.clone());
        ole_set(&browser, &mut firefox, OBJECT);

        let mut theirs = OffCpu(Bytes(Default::default(), 4));
        let (their_png, their_html) = (id_of(&viewer, &ClipFormat::Named("PNG".into())), id_of(&viewer, &ClipFormat::Named("HTML Format".into())));
        for cf in [CF_DIB, CF_BITMAP, CF_DIBV5, their_png, their_html] {
            assert_eq!(user32(&viewer, &mut theirs, "IsClipboardFormatAvailable", &[cf]), 1, "{cf:#x}");
        }
        let check = |surface: Surface| {
            assert_eq!((surface.width, surface.height), (2, 2));
            assert_eq!((surface.get(0, 0), surface.get(1, 0), surface.get(1, 1)), (Some(0xFF0000), Some(0xFFFFFF), Some(0x0000FF)));
        };
        user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
        let dib = paste(&viewer, &mut theirs, &browser, &mut firefox, CF_DIB);
        let bytes = theirs.read_bytes(dib, 40 + 12 + 16).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 40, "a BITMAPINFOHEADER, as IrfanView reads it");
        check(dib_to_surface(&bytes).unwrap());
        user32(&viewer, &mut theirs, "CloseClipboard", &[]);
        assert_eq!(asked.borrow().as_slice(), &[CF_DIBV5], "only the picture asked for");
        // Firefox flushes the clipboard as it ends; Paint pastes a bitmap.
        ole(&browser, &mut firefox, "OleFlushClipboard", &[]);
        kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
        let bitmap = render(&viewer, &mut theirs, CF_BITMAP).expect("a bitmap");
        check(viewer.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap());

        // Its text, into a 32-bit editor in another process.
        let (browser, viewer) = browser_and_viewer();
        let mut firefox = data_object(&browser, vec![(CF_UNICODETEXT, wide("Zażółć gęślą jaźń 😀 from Firefox"))], asked.clone());
        ole_set(&browser, &mut firefox, OBJECT);
        user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
        let text = paste(&viewer, &mut theirs, &browser, &mut firefox, CF_UNICODETEXT);
        assert_eq!(wide_at(&mut theirs, text), "Zażółć gęślą jaźń 😀 from Firefox");
        user32(&viewer, &mut theirs, "CloseClipboard", &[]);
        assert_eq!(get_unicode_text(&viewer, &mut theirs), Some("Zażółć gęślą jaźń 😀 from Firefox".encode_utf16().collect()), "the console's paste");
        kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
        kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
    }

    /// The data object of the tests' 64-bit programs.
    const OBJECT: u32 = 0x1000;
    const ENUMERATOR: u32 = 0x1100;
    /// OLE's clipboard window's procedure in these tests.
    const OLE_PROC: u32 = 0x7F00;

    /// A process (`pid`) whose OLE clipboard window's procedure is known.
    fn ole_process(pid: u32) -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.procs = std::rc::Rc::new([(OLE_PROC, "OTW_OleClipboardProc".to_string())].into_iter().collect());
        ctx.builtin = std::rc::Rc::new([("OTW_OleClipboardProc".to_string(), OLE_PROC)].into_iter().collect());
        ctx.shared.borrow_mut().pid = pid;
        ctx
    }

    /// A browser (64-bit, OLE) and a viewer process sharing a clipboard.
    fn browser_and_viewer() -> (ApiContext, ApiContext) {
        use crate::win32::kobj;
        let (browser_pid, viewer_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let browser = ole_process(browser_pid);
        let viewer = ApiContext::default();
        viewer.shared.borrow_mut().pid = viewer_pid;
        // (Its numbers for registered formats are not the browser's.)
        id_of(&viewer, &ClipFormat::Named("the viewer's own".into()));
        viewer.shared.borrow_mut().clipboard.system = browser.shared.borrow().clipboard.system.clone();
        (browser, viewer)
    }

    /// A 64-bit program's IDataObject at OBJECT offering `offered`
    /// (format, bytes) in memory; `asked` gets each format GetData gives.
    fn data_object(ctx: &ApiContext, offered: Vec<(u32, Vec<u8>)>, asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>>) -> Guest {
        let layout = OleLayout { x64: true };
        let handles: Vec<(u32, u32)> = offered.iter().map(|(cf, bytes)| (*cf, ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap())).collect();
        let served = handles.clone();
        let mut memory = Guest::new(8, move |bytes, func, args| match func {
            0x9000..=0x9002 | 0x9100..=0x9102 => 1,
            0x9003 => {
                let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
                match served.iter().find(|(c, _)| *c == cf) {
                    Some(&(_, handle)) if tymed & 1 != 0 => {
                        asked.borrow_mut().push(cf);
                        layout.write_medium(bytes, args[2] as u32, 1, handle);
                        0
                    }
                    _ => 0x8004_0064,
                }
            }
            0x9008 => {
                bytes.write_ptr(args[2] as u32, u64::from(ENUMERATOR));
                bytes.write_u32(0x3000, 0);
                0
            }
            0x9103 => {
                let next = bytes.read_u32(0x3000).unwrap();
                bytes.write_u32(0x3000, next + 1);
                let Some(&(cf, _)) = served.get(next as usize) else {
                    bytes.write_u32(args[3] as u32, 0);
                    return 1;
                };
                bytes.write_bytes(args[2] as u32, &layout.formatetc(cf, 1));
                bytes.write_u32(args[3] as u32, 1);
                0
            }
            _ => 0x8000_4001,
        });
        for ((_, bytes), (_, handle)) in offered.iter().zip(&handles) {
            memory.write_bytes(*handle, bytes).unwrap();
        }
        for (object, base) in [(OBJECT, 0x9000u64), (ENUMERATOR, 0x9100)] {
            memory.write_ptr(object, u64::from(object + 0x80)).unwrap();
            for index in 0..18 {
                memory.write_ptr(object + 0x80 + 8 * index, base + u64::from(index)).unwrap();
            }
        }
        memory
    }

    fn ole(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::pe::ImportName;
        crate::win32::ole::dispatch(ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value
    }

    /// GetClipboardData of a format the owner (another process) only
    /// promised: asked, the owner's thread renders it as it looks for
    /// messages, the call made again gets it.
    fn paste(viewer: &ApiContext, theirs: &mut OffCpu, owner: &ApiContext, owner_memory: &mut Guest, cf: u32) -> u32 {
        assert_eq!(user32(viewer, theirs, "GetClipboardData", &[cf]), 0, "asked, the thread off the CPU");
        assert!(crate::win32::user::deliver_sent(owner, owner_memory));
        user32(viewer, theirs, "GetClipboardData", &[cf])
    }

    #[test]
    fn ole_set_clipboard_promises_and_get_data_is_called_only_for_what_is_asked() {
        // #669: OleSetClipboard as Windows' ole32 does it: OLE's
        // clipboard window owns the clipboard and promises every format
        // the data object offers; another process's paste of one has
        // the object's GetData called for that one only, a registered
        // format by name (the two processes number it differently).
        let (browser, viewer) = browser_and_viewer();
        let png = id_of(&browser, &ClipFormat::Named("PNG".into()));
        let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
        let mut firefox = data_object(&browser, vec![(CF_DIBV5, firefox_dibv5()), (png, b"\x89PNG...".to_vec()), (html, b"Version:0.9\r\n<img>".to_vec())], asked.clone());
        assert_eq!(ole(&browser, &mut firefox, "OleSetClipboard", &[OBJECT]), 0);
        assert!(asked.borrow().is_empty(), "nothing rendered yet");
        let system = browser.shared.borrow().clipboard.system.clone();
        let window = browser.shared.borrow().clipboard.ole_window;
        assert_ne!(window, 0);
        let class = browser.shared.borrow().gui.window(window).map(|w| w.class.clone());
        assert_eq!(class.as_deref(), Some(OLE_WINDOW_CLASS));
        assert_eq!(system.with(|s| (s.owner, s.entries.len(), s.delayed.len())), (window, 0, 3));
        assert_eq!(ole(&browser, &mut firefox, "OleIsCurrentClipboard", &[OBJECT]), 0);
        let (sequence, notified) = system.with(|s| (s.sequence, s.notified));
        assert_eq!(sequence, notified, "whole at once");

        let mut theirs = OffCpu(Bytes(Default::default(), 4));
        let their_png = id_of(&viewer, &ClipFormat::Named("PNG".into()));
        assert_ne!(their_png, png);
        user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
        let data = paste(&viewer, &mut theirs, &browser, &mut firefox, their_png);
        assert_eq!(theirs.read_bytes(data, 7), Some(b"\x89PNG...".to_vec()[..7].to_vec()));
        user32(&viewer, &mut theirs, "CloseClipboard", &[]);
        assert_eq!(asked.borrow().as_slice(), &[png]);
        assert_eq!(system.with(|s| (s.sequence, s.notified, s.delayed.len())), (sequence, notified, 2), "data that arrived is no change");
        // The browser's own paste (OleGetClipboard, GetClipboardData) asks
        // its window in its own thread.
        let own = render(&browser, &mut firefox, html).expect("its HTML");
        assert_eq!(firefox.read_bytes(own, 11), Some(b"Version:0.9".to_vec()));
        assert_eq!(asked.borrow().as_slice(), &[png, html]);
        crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
        crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
    }

    #[test]
    fn ole_flush_clipboard_renders_the_rest_and_the_data_outlives_the_program() {
        // #669: OleFlushClipboard renders what is still promised and lets
        // the object go; OleIsCurrentClipboard is S_FALSE then, and the
        // data stays after the program ended.
        let (browser, viewer) = browser_and_viewer();
        let html = id_of(&browser, &ClipFormat::Named("HTML Format".into()));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
        let mut firefox = data_object(&browser, vec![(CF_UNICODETEXT, wide("Zażółć gęślą jaźń 😀")), (html, b"Version:0.9".to_vec())], asked.clone());
        ole(&browser, &mut firefox, "OleSetClipboard", &[OBJECT]);
        assert!(asked.borrow().is_empty());
        assert_eq!(ole(&browser, &mut firefox, "OleFlushClipboard", &[]), 0);
        assert_eq!(asked.borrow().as_slice(), &[CF_UNICODETEXT, html]);
        assert_eq!(ole(&browser, &mut firefox, "OleIsCurrentClipboard", &[OBJECT]), 1, "S_FALSE");
        assert_eq!(browser.shared.borrow().clipboard.ole_source, 0);
        crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
        let mut theirs = OffCpu(Bytes(Default::default(), 4));
        user32(&viewer, &mut theirs, "OpenClipboard", &[0]);
        let text = user32(&viewer, &mut theirs, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_eq!(wide_at(&mut theirs, text), "Zażółć gęślą jaźń 😀");
        let their_html = id_of(&viewer, &ClipFormat::Named("HTML Format".into()));
        assert_ne!(user32(&viewer, &mut theirs, "GetClipboardData", &[their_html]), 0);
        user32(&viewer, &mut theirs, "CloseClipboard", &[]);
        assert_eq!(asked.borrow().len(), 2, "nothing asked again");
        crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
    }

    #[test]
    fn ole_window_renders_what_is_promised_as_ole_ends_or_the_program_exits() {
        // #669: without OleFlushClipboard, the last OleUninitialize takes
        // the clipboard window away (WM_RENDERALLFORMATS renders the
        // rest), as does the program's ExitProcess.
        for exits in [false, true] {
            let (browser, viewer) = browser_and_viewer();
            let asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
            let mut program = data_object(&browser, vec![(CF_UNICODETEXT, wide("left behind ż"))], asked.clone());
            ole(&browser, &mut program, "OleInitialize", &[0]);
            ole(&browser, &mut program, "OleInitialize", &[0]);
            ole(&browser, &mut program, "OleSetClipboard", &[OBJECT]);
            ole(&browser, &mut program, "OleUninitialize", &[]);
            assert!(asked.borrow().is_empty(), "OLE is still in use");
            if exits {
                process_exiting(&browser, &mut program);
            } else {
                ole(&browser, &mut program, "OleUninitialize", &[]);
            }
            assert_eq!(asked.borrow().as_slice(), &[CF_UNICODETEXT]);
            let system = browser.shared.borrow().clipboard.system.clone();
            assert_eq!(system.with(|s| (s.owner, s.delayed.len())), (0, 0));
            assert_eq!(browser.shared.borrow().clipboard.ole_source, 0);
            crate::win32::kobj::with(|k| k.end(browser.shared.borrow().pid, 0));
            let mut theirs = OffCpu(Bytes(Default::default(), 4));
            assert_eq!(get_unicode_text(&viewer, &mut theirs), Some("left behind ż".encode_utf16().collect()));
            crate::win32::kobj::with(|k| k.end(viewer.shared.borrow().pid, 0));
        }
    }

    #[test]
    fn dropped_files_are_read_back_as_windows_gives_them() {
        let paths = ["C:\\Users\\admin\\Zażółć.txt", "C:\\b.txt"];
        let block = dropfiles(&paths, (5, 7), true);
        assert_eq!(&block[..20], &[20, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        let (names, point) = dropped_files(&block);
        assert_eq!(names.iter().map(|n| String::from_utf16_lossy(n)).collect::<Vec<_>>(), paths);
        assert_eq!(point, (5, 7));
        // An ANSI block, as older programs make for CF_HDROP.
        let (names, _) = dropped_files(&dropfiles(&["C:\\a.txt", "C:\\b"], (0, 0), false));
        assert_eq!(names, vec!["C:\\a.txt".encode_utf16().collect::<Vec<_>>(), "C:\\b".encode_utf16().collect()]);

        let ctx = ApiContext::default();
        let mut memory = Bytes(Default::default(), 4);
        let drop = global(&ctx, &mut memory, &block);
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, true), 2);
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0, 0, true), 25, "its length");
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x100, 64, true), 25);
        assert_eq!(wide_at(&mut memory, 0x100), paths[0]);
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 1, 0x200, 5, true), 4, "cut to fit");
        assert_eq!(wide_at(&mut memory, 0x200), "C:\\b");
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x300, 64, false), 25);
        // DragQueryFileA: the code page's form, best fits (#777).
        assert_eq!(memory.read_bytes(0x300, 26).unwrap(), b"C:\\Users\\admin\\Zaz\xF3lc.txt\0");
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 2, 0x300, 64, true), 0, "no third file");
        assert_eq!(drag_query_point(&ctx, &mut memory, drop, 0x400), 1, "in the client area");
        assert_eq!(memory.read_bytes(0x400, 8).unwrap(), [5, 0, 0, 0, 7, 0, 0, 0]);
    }

    #[test]
    fn files_dropped_go_to_the_window_that_accepts_them() {
        let ctx = process_with(0x10);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, parent: 0x10, ..Default::default() });
        let mut memory = Bytes(Default::default(), 4);
        assert!(!drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)), "nobody takes files");
        drag_accept_files(&ctx, 0x10, true);
        assert!(drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)));
        let message = ctx.shared.borrow().gui.posted.back().map(|m| (m.hwnd, m.message, m.wparam));
        let (hwnd, msg, drop) = message.unwrap();
        assert_eq!((hwnd, msg), (0x10, WM_DROPFILES), "its parent, which accepts them");
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x100, 64, true), 8);
        assert_eq!(wide_at(&mut memory, 0x100), "C:\\a.txt");
        drag_accept_files(&ctx, 0x10, false);
        assert!(!drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)));
    }

    // ── Metafile pictures (#658) ────────────────────────────────────────
    //
    // Windows 95 Paint's Copy puts a picture on the clipboard as a
    // CF_METAFILEPICT (a metafile it records, MM_ANISOTROPIC, extents in
    // HIMETRIC); WordPad's Paste reads it through OLE (OleGetClipboard,
    // GetData with TYMED_MFPICT) and draws it at the size it wants. What
    // Windows does at each step was measured with
    // scripts/windows-oracle/clip658.c (Windows Server 2025, 10.0.26100,
    // a 1024 x 768 screen); its output is testdata/clip658-windows.txt.

    const WINDOWS_658: &str = include_str!("testdata/clip658-windows.txt");

    /// A pixel grid of the measurement: `section` its "== N." part,
    /// `label` the line before it (up to the canvas size).
    fn windows_grid(section: u32, label: &str) -> Vec<String> {
        let start = WINDOWS_658.find(&format!("== {section}.")).unwrap_or_else(|| panic!("section {section}"));
        let text = &WINDOWS_658[start..];
        let end = text[3..].find("\n== ").map_or(text.len(), |e| e + 3);
        let mut lines = text[..end].lines().skip_while(|l| l.trim() != format!("{label} 64x48"));
        assert!(lines.next().is_some(), "{label} in section {section}");
        lines.take(48).map(|l| l.trim().to_owned()).collect()
    }

    fn gdi658(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::pe::ImportName;
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn ole658(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::pe::ImportName;
        crate::win32::ole::dispatch(ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// A process of a 32- or 64-bit program on the measured screen.
    fn paint_process(ptr_size: u32) -> (ApiContext, crate::win32::nt6::testing::Sparse) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        (ctx, crate::win32::nt6::testing::Sparse::new(ptr_size))
    }

    /// The probe's picture, drawn into `dc` (a metafile DC with its own
    /// 32 x 24 window when `window`): white, a red rectangle with no
    /// outline, a blue line, and a 4 x 2 DIB stretched over the bottom
    /// right quarter.
    fn draw_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32, window: bool) {
        let g = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| gdi658(ctx, memory, name, args);
        if window {
            g(memory, "SetMapMode", &[dc, 8]);
            g(memory, "SetWindowOrgEx", &[dc, 0, 0, 0]);
            g(memory, "SetWindowExtEx", &[dc, 32, 24, 0]);
        }
        let mut dib = Vec::new();
        for v in [40u32, 4, 2] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.resize(40, 0);
        // Bottom-up: green, green, yellow, yellow; black, black, white, white.
        let pixels: Vec<u8> = [0x00FF00u32, 0x00FF00, 0xFFFF00, 0xFFFF00, 0, 0, 0xFFFFFF, 0xFFFFFF].iter().flat_map(|p| p.to_le_bytes()).collect();
        memory.write_bytes(0x00E0_0000, &dib).unwrap();
        memory.write_bytes(0x00E0_0100, &pixels).unwrap();
        g(memory, "PatBlt", &[dc, 0, 0, 32, 24, 0x00FF_0062]);
        let red = g(memory, "CreateSolidBrush", &[0x0000_00FF]);
        let blue = g(memory, "CreatePen", &[0, 1, 0x00FF_0000]);
        let old_brush = g(memory, "SelectObject", &[dc, red]);
        let null_pen = g(memory, "GetStockObject", &[8]);
        let old_pen = g(memory, "SelectObject", &[dc, null_pen]);
        g(memory, "Rectangle", &[dc, 2, 2, 15, 11]);
        g(memory, "SelectObject", &[dc, blue]);
        g(memory, "MoveToEx", &[dc, 0, 20, 0]);
        g(memory, "LineTo", &[dc, 16, 20]);
        g(memory, "StretchDIBits", &[dc, 16, 12, 16, 12, 0, 0, 4, 2, 0x00E0_0100, 0x00E0_0000, 0, 0x00CC_0020]);
        g(memory, "SelectObject", &[dc, old_brush]);
        g(memory, "SelectObject", &[dc, old_pen]);
        g(memory, "DeleteObject", &[red]);
        g(memory, "DeleteObject", &[blue]);
    }

    /// Paint's Copy: the picture recorded into a metafile DC, given the
    /// clipboard as a METAFILEPICT (MM_ANISOTROPIC, its 32 x 24 pixels
    /// in HIMETRIC at 96 dpi, or no extents). Returns the METAFILEPICT
    /// and its metafile.
    fn paint_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, extents: (i32, i32)) -> (u32, u32) {
        let dc = gdi658(ctx, memory, "CreateMetaFileA", &[0]);
        draw_picture(ctx, memory, dc, true);
        let metafile = gdi658(ctx, memory, "CloseMetaFile", &[dc]);
        assert_ne!(metafile, 0);
        let mut picture = Vec::new();
        for v in [8, extents.0, extents.1] {
            picture.extend_from_slice(&v.to_le_bytes());
        }
        if memory.ptr_size() == 8 {
            picture.extend_from_slice(&[0; 4]);
            picture.extend_from_slice(&u64::from(metafile).to_le_bytes());
        } else {
            picture.extend_from_slice(&metafile.to_le_bytes());
        }
        let handle = global(ctx, memory, &picture);
        user32(ctx, memory, "OpenClipboard", &[0x10]);
        user32(ctx, memory, "EmptyClipboard", &[]);
        assert_eq!(user32(ctx, memory, "SetClipboardData", &[CF_METAFILEPICT, handle]), handle);
        user32(ctx, memory, "CloseClipboard", &[]);
        (handle, metafile)
    }

    /// A METAFILEPICT's fields, as the program's bitness lays them out.
    fn picture_at(memory: &mut dyn GuestMemory, handle: u32) -> (i32, i32, i32, u32) {
        let x64 = memory.ptr_size() == 8;
        let b = memory.read_bytes(handle, if x64 { 24 } else { 16 }).unwrap();
        let at = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        (at(0), at(4), at(8), at(if x64 { 16 } else { 12 }) as u32)
    }

    /// The formats EnumClipboardFormats lists, in its order.
    fn listed(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u32> {
        let mut out = Vec::new();
        let mut cf = 0;
        loop {
            cf = user32(ctx, memory, "EnumClipboardFormats", &[cf]);
            if cf == 0 {
                return out;
            }
            out.push(cf);
        }
    }

    /// A white 64 x 48 DIB section in a memory DC.
    fn canvas658(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
        let dc = gdi658(ctx, memory, "CreateCompatibleDC", &[0]);
        let mut bmi = Vec::new();
        for v in [40u32, 64, (-48i32) as u32] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        bmi.extend_from_slice(&1u16.to_le_bytes());
        bmi.extend_from_slice(&32u16.to_le_bytes());
        bmi.resize(40, 0);
        memory.write_bytes(0x00F0_0000, &bmi).unwrap();
        let bitmap = gdi658(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
        gdi658(ctx, memory, "SelectObject", &[dc, bitmap]);
        gdi658(ctx, memory, "PatBlt", &[dc, 0, 0, 64, 48, 0x00FF_0062]);
        dc
    }

    /// Compare a grid with Windows', showing both where they differ. One
    /// pixel OTW is known to paint otherwise, not through the clipboard,
    /// is taken as Windows has it: the start of the 2-pixel round-capped
    /// line the 1-unit pen becomes at twice the size, whose upper row
    /// Windows starts a pixel later (#1032).
    fn same_grid(mut ours: Vec<String>, windows: Vec<String>, what: &str) {
        let first = |rows: &[String], y: usize, x: usize| rows.get(y).and_then(|r| r.as_bytes().get(x).copied());
        for y in 0..ours.len() {
            let upper_start = first(&windows, y, 0) == Some(b'.') && first(&windows, y, 1) == Some(b'B') && first(&windows, y + 1, 0) == Some(b'B');
            if upper_start && first(&ours, y, 0) == Some(b'B') {
                ours[y].replace_range(0..1, ".");
            }
        }
        if ours != windows {
            let rows: Vec<String> = ours.iter().zip(&windows).enumerate().map(|(y, (a, b))| format!("{y:2} {a} {b}{}", if a != b { " <" } else { "" })).collect();
            panic!("{what}: OTW (left) and Windows (right) differ\n{}", rows.join("\n"));
        }
    }

    /// The canvas as the probe prints it (its pixels, whatever mapping
    /// a metafile left the DC in), a letter a pixel.
    fn grid(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32) -> Vec<String> {
        gdi658(ctx, memory, "SaveDC", &[dc]);
        gdi658(ctx, memory, "SetMapMode", &[dc, 1]);
        gdi658(ctx, memory, "SetWindowOrgEx", &[dc, 0, 0, 0]);
        gdi658(ctx, memory, "SetViewportOrgEx", &[dc, 0, 0, 0]);
        let rows = (0..48)
            .map(|y| {
                (0..64)
                    .map(|x| match gdi658(ctx, memory, "GetPixel", &[dc, x, y]) {
                        0xFFFFFF => '.',
                        0x0000FF => 'R',
                        0xFF0000 => 'B',
                        0x00FF00 => 'G',
                        0x000000 => 'K',
                        0x00FFFF => 'Y',
                        _ => '?',
                    })
                    .collect()
            })
            .collect();
        gdi658(ctx, memory, "RestoreDC", &[dc, (-1i32) as u32]);
        rows
    }

    /// A METAFILEPICT drawn as an OLE container draws it in a box of the
    /// canvas: MM_ANISOTROPIC, the viewport the box, the metafile's own
    /// window.
    fn play_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, picture: (i32, i32, i32, u32), at: (u32, u32), size: (u32, u32)) -> Vec<String> {
        let dc = canvas658(ctx, memory);
        gdi658(ctx, memory, "SaveDC", &[dc]);
        gdi658(ctx, memory, "SetMapMode", &[dc, picture.0 as u32]);
        gdi658(ctx, memory, "SetViewportOrgEx", &[dc, at.0, at.1, 0]);
        gdi658(ctx, memory, "SetViewportExtEx", &[dc, size.0, size.1, 0]);
        assert_eq!(gdi658(ctx, memory, "PlayMetaFile", &[dc, picture.3]), 1);
        gdi658(ctx, memory, "RestoreDC", &[dc, (-1i32) as u32]);
        grid(ctx, memory, dc)
    }

    fn play_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf: u32, at: (i32, i32), size: (i32, i32)) -> Vec<String> {
        let dc = canvas658(ctx, memory);
        let rect: Vec<u8> = [at.0, at.1, at.0 + size.0, at.1 + size.1].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x00E1_0000, &rect).unwrap();
        assert_eq!(gdi658(ctx, memory, "PlayEnhMetaFile", &[dc, emf, 0x00E1_0000]), 1);
        grid(ctx, memory, dc)
    }

    /// An enhanced metafile's frame (HIMETRIC).
    fn frame_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf: u32) -> [i32; 4] {
        assert_eq!(gdi658(ctx, memory, "GetEnhMetaFileHeader", &[emf, 108, 0x00E2_0000]), 108);
        let b = memory.read_bytes(0x00E2_0000 + 24, 16).unwrap();
        core::array::from_fn(|i| i32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]))
    }

    #[test]
    fn a_metafile_picture_on_the_clipboard_is_read_back_as_given_and_draws_at_any_size() {
        for ptr_size in [4, 8] {
            let (ctx, mut memory) = paint_process(ptr_size);
            let m = &mut memory;
            let (handle, metafile) = paint_copy(&ctx, m, (847, 635));
            user32(&ctx, m, "OpenClipboard", &[0x10]);
            // The picture, and the enhanced metafile Windows makes of it;
            // no DIB, bitmap, DIBV5 or palette.
            assert_eq!(listed(&ctx, m), [CF_METAFILEPICT, CF_ENHMETAFILE], "{ptr_size}");
            for cf in [CF_DIB, CF_BITMAP, CF_DIBV5, 9] {
                assert_eq!(user32(&ctx, m, "IsClipboardFormatAvailable", &[cf]), 0, "{cf}");
                assert_eq!(user32(&ctx, m, "GetClipboardData", &[cf]), 0, "{cf}");
            }
            // GetClipboardData gives the METAFILEPICT and metafile given.
            assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]), handle);
            let picture = picture_at(m, handle);
            assert_eq!(picture, (8, 847, 635, metafile));
            for (at, size) in [((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] {
                let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
                same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(1, &label), &format!("{label}, {ptr_size}-byte pointers"));
            }
            // The enhanced metafile: its frame the extents, drawn the same.
            let emf = user32(&ctx, m, "GetClipboardData", &[CF_ENHMETAFILE]);
            assert_eq!(gdi658(&ctx, m, "GetObjectType", &[emf]), 13, "OBJ_ENHMETAFILE");
            assert_eq!(frame_of(&ctx, m, emf), [0, 0, 847, 635]);
            // At half its size, below its rectangle: its line and DIB.
            // (Its null-pen rectangle comes out a pixel smaller here and a
            // pixel bigger at twice the size, and its pen a pixel thinner
            // there, than on Windows: a scaling world transform, #1036.)
            for (at, size) in [((8, 6), (16, 12))] {
                let label = format!("CF_ENHMETAFILE at {},{} {}x{}", at.0, at.1, size.0, size.1);
                same_grid(play_enhanced(&ctx, m, emf, at, size)[12..].to_vec(), windows_grid(1, &label)[12..].to_vec(), &format!("{label}, from row 12"));
            }
            // Emptying the clipboard deletes the metafile with its picture.
            user32(&ctx, m, "EmptyClipboard", &[]);
            assert_eq!(gdi658(&ctx, m, "GetObjectType", &[metafile]), 0, "the metafile went with the picture");
            user32(&ctx, m, "CloseClipboard", &[]);
        }
    }

    #[test]
    fn a_metafile_picture_without_extents_still_draws_where_it_is_asked_to() {
        let (ctx, mut memory) = paint_process(4);
        let m = &mut memory;
        let (handle, metafile) = paint_copy(&ctx, m, (0, 0));
        user32(&ctx, m, "OpenClipboard", &[0x10]);
        assert_eq!(listed(&ctx, m), [CF_METAFILEPICT, CF_ENHMETAFILE]);
        assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]), handle);
        let picture = picture_at(m, handle);
        assert_eq!(picture, (8, 0, 0, metafile));
        for (at, size) in [((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] {
            let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
            same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(2, &label), &format!("{label}"));
        }
        user32(&ctx, m, "CloseClipboard", &[]);
    }

    #[test]
    fn wordpads_paste_reads_the_picture_through_ole_as_a_metafilepict() {
        for ptr_size in [4, 8] {
            let (ctx, mut memory) = paint_process(ptr_size);
            let m = &mut memory;
            paint_copy(&ctx, m, (847, 635));
            let layout = OleLayout { x64: ptr_size == 8 };
            assert_eq!(ole658(&ctx, m, "OleGetClipboard", &[0x100]), 0);
            let object = m.read_ptr(0x100).unwrap() as u32;
            // Each format listed in its own medium.
            assert_eq!(ole658(&ctx, m, "DataObj_EnumFormatEtc", &[object, 1, 0x110]), 0);
            let enumerator = m.read_ptr(0x110).unwrap() as u32;
            assert_eq!(ole658(&ctx, m, "EnumFmt_Next", &[enumerator, 3, 0x200, 0x120]), 1, "S_FALSE: two of three");
            assert_eq!(m.read_u32(0x120), Some(2));
            let size = layout.formatetc_size();
            assert_eq!(layout.read_formatetc(m, 0x200), (CF_METAFILEPICT, TYMED_MFPICT));
            assert_eq!(layout.read_formatetc(m, 0x200 + size), (CF_ENHMETAFILE, TYMED_ENHMF));
            // (format, medium asked for, QueryGetData, GetData, medium
            // given), as Windows answers.
            let asked = [
                (CF_METAFILEPICT, TYMED_MFPICT, 0, 0, TYMED_MFPICT),
                (CF_METAFILEPICT, TYMED_HGLOBAL, 0, 0x8004_0069, 0),
                (CF_METAFILEPICT, TYMED_ENHMF, 0, 0x8004_0069, 0),
                (CF_ENHMETAFILE, TYMED_ENHMF, 0, 0, TYMED_ENHMF),
                (CF_ENHMETAFILE, TYMED_HGLOBAL, 0, 0x8004_0069, 0),
                (CF_ENHMETAFILE, TYMED_MFPICT, 0, 0x8004_0069, 0),
                (CF_DIB, TYMED_HGLOBAL, 0x8004_006A, 0x8004_0064, 0),
                (CF_BITMAP, TYMED_GDI, 0x8004_006A, 0x8004_0064, 0),
                (CF_METAFILEPICT, TYMED_MFPICT | TYMED_HGLOBAL | TYMED_ENHMF, 0, 0, TYMED_MFPICT),
            ];
            for (cf, tymed, query, get, given) in asked {
                m.write_bytes(0x300, &layout.formatetc(cf, tymed)).unwrap();
                layout.write_medium(m, 0x400, 0, 0);
                assert_eq!(ole658(&ctx, m, "DataObj_QueryGetData", &[object, 0x300]), query, "QueryGetData {cf} {tymed}");
                assert_eq!(ole658(&ctx, m, "DataObj_GetData", &[object, 0x300, 0x400]), get, "GetData {cf} {tymed}");
                let (medium, handle, release) = layout.read_medium(m, 0x400);
                assert_eq!((medium, release), (given, 0), "{cf} {tymed}");
                if medium == TYMED_MFPICT {
                    let picture = picture_at(m, handle);
                    assert_eq!((picture.0, picture.1, picture.2), (8, 847, 635));
                    if tymed == TYMED_MFPICT {
                        // WordPad draws it at its own size.
                        same_grid(play_picture(&ctx, m, picture, (8, 6), (32, 24)), windows_grid(1, "OLE MFPICT at 8,6 32x24"), &format!("{ptr_size}"));
                    }
                    ole658(&ctx, m, "ReleaseStgMedium", &[0x400]);
                    assert_eq!(gdi658(&ctx, m, "GetObjectType", &[picture.3]), 0, "ReleaseStgMedium deletes the metafile");
                } else if medium == TYMED_ENHMF {
                    assert_eq!(frame_of(&ctx, m, handle), [0, 0, 847, 635]);
                    ole658(&ctx, m, "ReleaseStgMedium", &[0x400]);
                    assert_eq!(gdi658(&ctx, m, "GetObjectType", &[handle]), 0, "and the enhanced metafile");
                }
            }
        }
    }

    #[test]
    fn an_enhanced_metafile_on_the_clipboard_is_also_a_metafilepict_of_its_frame() {
        // (frame given, extents and the metafile window Windows makes)
        for (section, frame) in [(3, Some([0, 0, 847, 635])), (4, None)] {
            let (ctx, mut memory) = paint_process(4);
            let m = &mut memory;
            let rect = frame.map_or(0, |f: [i32; 4]| {
                let bytes: Vec<u8> = f.iter().flat_map(|v| v.to_le_bytes()).collect();
                m.write_bytes(0x00E3_0000, &bytes).unwrap();
                0x00E3_0000
            });
            let dc = gdi658(&ctx, m, "CreateEnhMetaFileA", &[0, 0, rect, 0]);
            draw_picture(&ctx, m, dc, false);
            let emf = gdi658(&ctx, m, "CloseEnhMetaFile", &[dc]);
            // (Without one, Windows' frame is (0,0,820,608), OTW's
            // (0,0,817,608), #1039: the METAFILEPICT takes its size either
            // way.)
            let expected_frame = frame_of(&ctx, m, emf);
            if section == 3 {
                assert_eq!(expected_frame, [0, 0, 847, 635]);
            }
            user32(&ctx, m, "OpenClipboard", &[0x10]);
            user32(&ctx, m, "EmptyClipboard", &[]);
            assert_eq!(user32(&ctx, m, "SetClipboardData", &[CF_ENHMETAFILE, emf]), emf);
            assert_eq!(listed(&ctx, m), [CF_ENHMETAFILE, CF_METAFILEPICT]);
            for cf in [CF_DIB, CF_BITMAP] {
                assert_eq!(user32(&ctx, m, "GetClipboardData", &[cf]), 0, "{cf}");
            }
            let handle = user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]);
            let picture = picture_at(m, handle);
            assert_eq!((picture.0, picture.1, picture.2), (8, expected_frame[2], expected_frame[3]), "section {section}");
            assert_eq!(gdi658(&ctx, m, "GetObjectType", &[picture.3]), 9, "OBJ_METAFILE");
            // (Section 4's window is 31 x 23: at 48 x 24 its rectangle's
            // bottom falls between pixels, where OTW's comes a row short
            // of Windows', #1036.)
            let sizes: &[((u32, u32), (u32, u32))] = if section == 3 { &[((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] } else { &[((0, 0), (64, 48)), ((8, 6), (16, 12))] };
            for &(at, size) in sizes {
                let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
                same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(section, &label), &format!("{label}, section {section}"));
            }
            // The enhanced metafile itself, as given.
            assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_ENHMETAFILE]), emf);
            // At half its size, below its rectangle: its line and DIB.
            // (Its null-pen rectangle comes out a pixel smaller here and a
            // pixel bigger at twice the size, and its pen a pixel thinner
            // there, than on Windows: a scaling world transform, #1036.)
            for (at, size) in [((8, 6), (16, 12))] {
                let label = format!("CF_ENHMETAFILE at {},{} {}x{}", at.0, at.1, size.0, size.1);
                same_grid(play_enhanced(&ctx, m, emf, at, size)[12..].to_vec(), windows_grid(section, &label)[12..].to_vec(), &format!("{label}, section {section}, from row 12"));
            }
            user32(&ctx, m, "CloseClipboard", &[]);
        }
    }

    #[test]
    fn query_get_data_asks_only_for_the_format_not_the_medium() {
        // Section 6 of the measurement: text and a DIB put there with
        // SetClipboardData; QueryGetData says S_OK for a medium GetData
        // refuses (DV_E_TYMED), DV_E_CLIPFORMAT for a format not there.
        let (ctx, mut memory) = paint_process(4);
        let m = &mut memory;
        let text = global(&ctx, m, &wide("abc"));
        user32(&ctx, m, "OpenClipboard", &[0x10]);
        user32(&ctx, m, "EmptyClipboard", &[]);
        user32(&ctx, m, "SetClipboardData", &[CF_UNICODETEXT, text]);
        user32(&ctx, m, "CloseClipboard", &[]);
        let layout = OleLayout { x64: false };
        assert_eq!(ole658(&ctx, m, "OleGetClipboard", &[0x100]), 0);
        let object = m.read_u32(0x100).unwrap();
        for (cf, tymed, query, get) in [(CF_UNICODETEXT, TYMED_HGLOBAL, 0, 0), (CF_UNICODETEXT, TYMED_GDI, 0, 0x8004_0069), (CF_METAFILEPICT, TYMED_MFPICT, 0x8004_006A, 0x8004_0064)] {
            m.write_bytes(0x300, &layout.formatetc(cf, tymed)).unwrap();
            layout.write_medium(m, 0x400, 0, 0);
            assert_eq!(ole658(&ctx, m, "DataObj_QueryGetData", &[object, 0x300]), query, "QueryGetData {cf} {tymed}");
            assert_eq!(ole658(&ctx, m, "DataObj_GetData", &[object, 0x300, 0x400]), get, "GetData {cf} {tymed}");
        }
    }

    #[test]
    fn a_recorded_picture_played_with_no_mapping_draws_at_its_window_size() {
        let (ctx, mut memory) = paint_process(4);
        let m = &mut memory;
        let dc = gdi658(&ctx, m, "CreateMetaFileA", &[0]);
        draw_picture(&ctx, m, dc, true);
        let metafile = gdi658(&ctx, m, "CloseMetaFile", &[dc]);
        let canvas = canvas658(&ctx, m);
        assert_eq!(gdi658(&ctx, m, "PlayMetaFile", &[canvas, metafile]), 1);
        same_grid(grid(&ctx, m, canvas), windows_grid(5, "MM_TEXT"), "MM_TEXT");
    }

    #[test]
    fn a_kept_picture_comes_back_as_a_new_metafilepict_and_each_metafile_has_its_medium() {
        // What the clipboard keeps of a METAFILEPICT (its mode, extents
        // and metafile bytes) makes a METAFILEPICT and metafile of the
        // same; the media OLE gives the formats in.
        let (ctx, mut memory) = paint_process(4);
        let m = &mut memory;
        let (handle, _) = paint_copy(&ctx, m, (847, 635));
        let kept = stored(&ctx, &ClipFormat::Standard(CF_METAFILEPICT)).unwrap();
        assert_eq!(picture_bytes(&ctx, m, handle), Some(kept.clone()));
        let (mode, x, y, bits) = split_picture(&kept).unwrap();
        assert_eq!((mode, x, y), (8, 847, 635));
        assert!(crate::win32::wmf::is_metafile(bits));
        let again = picture_handle(&ctx, m, &kept).unwrap();
        assert_eq!(picture_bytes(&ctx, m, again), Some(kept));
        assert_eq!(tymed_of(CF_METAFILEPICT), TYMED_MFPICT);
        assert_eq!(tymed_of(CF_ENHMETAFILE), TYMED_ENHMF);
        assert_eq!(tymed_of(CF_BITMAP), TYMED_GDI);
        assert_eq!(tymed_of(CF_DIB), TYMED_HGLOBAL);
        assert_eq!(synthesized(&[CF_METAFILEPICT]), [CF_METAFILEPICT, CF_ENHMETAFILE]);
        assert_eq!(synthesized(&[CF_ENHMETAFILE]), [CF_ENHMETAFILE, CF_METAFILEPICT]);
    }
}
