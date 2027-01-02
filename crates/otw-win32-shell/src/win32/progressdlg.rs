//! The shell's progress dialog (`CLSID_ProgressDialog`): `IProgressDialog`
//! and `IOleWindow` (#2771). calibre's portable installer makes one and
//! gives up without it.
//!
//! The dialog's window belongs to a thread of the dialog's own
//! ([`THREAD`]), which makes it, takes its messages and takes it down: a
//! program that works in one long loop without looking at its messages
//! still has a dialog that is drawn, moves and can be cancelled. The
//! methods only write down what the dialog is to say ([`Dialog`]) and wake
//! that thread, which brings the window up to date ([`Look`]).
//!
//! Measured (`scripts/windows-oracle/prog2771.cpp`, notes beside it;
//! `testdata/prog2771-windows.txt`): the same on Windows Server 2025 and
//! 2022, 32-bit and 64-bit.
//!
//! * The window is there, hidden, when StartProgressDialog returns, and
//!   comes on the screen a second later. Its owner is the window given;
//!   PROGDLG_MODAL disables that from the moment the dialog shows.
//! * Before Start and after Stop everything but GetWindow (E_FAIL)
//!   succeeds; SetProgress is S_FALSE without a window, and within 100 ms
//!   of a value it took (the bar gets that one too, a little later). A stopped dialog does not start again
//!   (E_UNEXPECTED).
//! * Cancel and closing the window are the same: HasUserCancelled is TRUE
//!   as the message returns, the button goes grey, the bar shows no
//!   position any more, the caption and the third line are SetCancelMsg's
//!   text; the window stays until Stop, and the object stays cancelled.
//!   With PROGDLG_NOCANCEL they do nothing.
//! * A dialog whose last reference is let go without Stop stays up.
//!
//! Not as Windows: the first line stands on the dialog's own colour, not
//! in a band across it; the time left (PROGDLG_AUTOTIME) is told in OTW's
//! own words; the dialog shows also while its owner's thread takes no messages
//! (Windows' waits for that thread); SetAnimation shows nothing (as on
//! Windows since Vista); the operation interfaces the object has there
//! (IActionProgress, IOperationsProgressDialog) and IObjectWithSite are not
//! answered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::apps::ui::call_with_text;
use crate::win32::nt6::typeinfo::write_ptr;
use crate::win32::user::{self, CreateParams};
use crate::win32::{com::guid, controls, gdi, sync, unicode, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_UNEXPECTED: u32 = 0x8000_FFFF;
const E_OUTOFMEMORY: u32 = 0x8007_000E;

pub const CLSID: &str = "F8383852-FCD3-11D1-A6B9-006097DF5BD4";
const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IID_IPROGRESSDIALOG: &str = "EBBC7C04-315E-11D2-B62F-006097DF5BD4";
const IID_IOLEWINDOW: &str = "00000114-0000-0000-C000-000000000046";

const PROGDLG_MODAL: u32 = 0x01;
const PROGDLG_AUTOTIME: u32 = 0x02;
const PROGDLG_NOMINIMIZE: u32 = 0x08;
const PROGDLG_NOPROGRESSBAR: u32 = 0x10;
const PROGDLG_MARQUEEPROGRESS: u32 = 0x20;
const PROGDLG_NOCANCEL: u32 = 0x40;

const PDTIMER_RESET: u32 = 1;
const PDTIMER_PAUSE: u32 = 2;
const PDTIMER_RESUME: u32 = 3;

/// The thread that has the window: `entry(object)`.
pub const THREAD: &str = "OTW_ProgressDialog";

/// IProgressDialog in vtable order, with the stack slots of a 32-bit
/// caller (`this` first).
const DIALOG_METHODS: [(&str, usize); 13] = [
    ("ProgressDialog_QueryInterface", 3),
    ("ProgressDialog_AddRef", 1),
    ("ProgressDialog_Release", 1),
    ("ProgressDialog_StartProgressDialog", 5),
    ("ProgressDialog_StopProgressDialog", 1),
    ("ProgressDialog_SetTitle", 2),
    ("ProgressDialog_SetAnimation", 3),
    ("ProgressDialog_HasUserCancelled", 1),
    ("ProgressDialog_SetProgress", 3),
    // (Two ULONGLONGs: four of its slots.)
    ("ProgressDialog_SetProgress64", 5),
    ("ProgressDialog_SetLine", 5),
    ("ProgressDialog_SetCancelMsg", 3),
    ("ProgressDialog_Timer", 3),
];

/// IOleWindow, at the object's second pointer.
const WINDOW_METHODS: [(&str, usize); 5] = [
    ("ProgressDialogWindow_QueryInterface", 3),
    ("ProgressDialogWindow_AddRef", 1),
    ("ProgressDialogWindow_Release", 1),
    ("ProgressDialogWindow_GetWindow", 2),
    ("ProgressDialogWindow_ContextSensitiveHelp", 2),
];

/// The entry points (OLE32's thunks): the methods and the thread.
pub fn methods() -> impl Iterator<Item = &'static str> {
    DIALOG_METHODS.iter().chain(&WINDOW_METHODS).map(|(name, _)| *name).chain([THREAD])
}

pub fn arg_count(name: &str) -> Option<usize> {
    if name == THREAD {
        return Some(1);
    }
    DIALOG_METHODS.iter().chain(&WINDOW_METHODS).find(|(method, _)| *method == name).map(|(_, count)| *count)
}

pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid(CLSID)
}

// ── What a dialog is to say ──────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Made,
    Up,
    Stopped,
}

/// How long the dialog is up before it comes on the screen.
const HIDDEN_MS: u64 = 1000;
/// How far apart SetProgress takes values.
const PACE_MS: u64 = 100;
/// What a cancelled dialog says without SetCancelMsg.
const CANCELLING: &str = "Cancelling...";
/// The references the dialog itself holds on the object while it is up.
const OWN_REFS: u32 = 2;

/// A progress dialog as its program set it.
#[derive(Debug, Default)]
struct Dialog {
    refs: u32,
    phase: Phase,
    flags: u32,
    owner: u32,
    title: Vec<u16>,
    lines: [Vec<u16>; 3],
    /// SetLine's fCompactPath.
    paths: [bool; 3],
    cancel_message: Vec<u16>,
    done: u64,
    total: u64,
    /// When SetProgress last answered S_OK.
    taken: Option<u64>,
    cancelled: bool,
    clock: Clock,
    /// Its window, once the thread made it, and whether it was shown.
    window: u32,
    shown: bool,
    started: u64,
    /// The owner was disabled for it.
    disabled_owner: bool,
    /// The thread was woken and has not looked since.
    woken: bool,
    /// The thread could not make the window, or is gone.
    ended: bool,
}

/// The time PROGDLG_AUTOTIME counts: running since `since`, after
/// `before` milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Clock {
    before: u64,
    since: Option<u64>,
}

impl Clock {
    fn elapsed(self, now: u64) -> u64 {
        self.before + self.since.map_or(0, |since| now.saturating_sub(since))
    }

    /// IProgressDialog::Timer; false for an action there is none.
    fn act(&mut self, action: u32, now: u64) -> bool {
        match action {
            PDTIMER_RESET => *self = Clock { before: 0, since: Some(now) },
            PDTIMER_PAUSE => *self = Clock { before: self.elapsed(now), since: None },
            PDTIMER_RESUME => *self = Clock { before: self.elapsed(now), since: Some(now) },
            _ => return false,
        }
        true
    }
}

/// How much is done, of 1000: nothing without an end, or past it.
fn permille(done: u64, total: u64) -> u32 {
    if total == 0 || done > total {
        return 0;
    }
    (u128::from(done) * 1000 / u128::from(total)) as u32
}

/// The time left after `elapsed` milliseconds for the part done, in words;
/// nothing in the first seconds, when it says little.
fn time_left(elapsed: u64, done: u64, total: u64) -> String {
    if elapsed < 3000 || done == 0 || done >= total {
        return String::new();
    }
    let left = u128::from(elapsed) * u128::from(total - done) / u128::from(done) / 1000;
    let (count, unit) = match left {
        0..=59 => ((left / 5 + 1) * 5, "second"),
        60..=3599 => (left.div_ceil(60), "minute"),
        _ => (left.div_ceil(3600), "hour"),
    };
    format!("About {count} {unit}{} left", if count == 1 { "" } else { "s" })
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Look {
    title: Vec<u16>,
    lines: [Vec<u16>; 3],
    paths: [bool; 3],
    /// The bar's position; None: it shows none (a marquee).
    bar: Option<u32>,
    /// Cancel can be pressed.
    cancel: bool,
}

/// The window as [`open`] makes it.
const BLANK: Look = Look { title: Vec::new(), lines: [Vec::new(), Vec::new(), Vec::new()], paths: [false; 3], bar: Some(0), cancel: true };

impl Dialog {
    fn look(&self, now: u64) -> Look {
        let mut lines = self.lines.clone();
        let mut paths = self.paths;
        if self.flags & PROGDLG_AUTOTIME != 0 && !self.cancelled {
            // (Until there is one, the program's own third line.)
            let left = time_left(self.clock.elapsed(now), self.done, self.total);
            if !left.is_empty() {
                lines[2] = left.encode_utf16().collect();
                paths[2] = false;
            }
        }
        let bar = if self.cancelled || self.flags & PROGDLG_MARQUEEPROGRESS != 0 { None } else { Some(permille(self.done, self.total)) };
        Look { title: self.title.clone(), lines, paths, bar, cancel: !self.cancelled }
    }

    /// The user asked it to stop. Whether that counts. SetCancelMsg's text
    /// is the caption and the third line then, the second is empty; what
    /// the program sets after that is shown.
    fn cancel(&mut self) -> bool {
        if self.flags & PROGDLG_NOCANCEL != 0 {
            return false;
        }
        if !std::mem::replace(&mut self.cancelled, true) {
            let said = if self.cancel_message.is_empty() { CANCELLING.encode_utf16().collect() } else { self.cancel_message.clone() };
            self.title = said.clone();
            self.lines[1].clear();
            self.lines[2] = said;
            self.paths = [self.paths[0], false, false];
        }
        true
    }

    /// SetProgress: S_FALSE without a window and for a value that comes too
    /// soon after another.
    fn progress(&mut self, done: u64, total: u64, now: u64) -> u32 {
        (self.done, self.total) = (done, total);
        if self.window == 0 || self.taken.is_some_and(|taken| now < taken + PACE_MS) {
            return S_FALSE;
        }
        self.taken = Some(now);
        S_OK
    }
}

/// `path` in at most `width`, as `measure` has it: its middle folders give
/// way to dots, the file's name stays.
fn compacted(path: &[u16], width: i32, measure: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    if measure(path) <= width {
        return path.to_vec();
    }
    let dots = [u16::from(b'.'); 3];
    let slash = path.iter().rposition(|&unit| unit == u16::from(b'\\')).unwrap_or(0);
    let (before, name) = path.split_at(slash);
    for kept in (0..before.len()).rev() {
        let shorter = [&before[..kept], &dots, name].concat();
        if measure(&shorter) <= width {
            return shorter;
        }
    }
    // Not even the name fits: its beginning.
    for kept in (0..name.len()).rev() {
        let shorter = [&name[..kept], &dots].concat();
        if measure(&shorter) <= width {
            return shorter;
        }
    }
    Vec::new()
}

// ── The objects ──────────────────────────────────────────────────────────

/// The process's progress dialogs, by object address.
#[derive(Debug, Default)]
pub struct Dialogs(BTreeMap<u32, Dialog>);

fn with<T>(ctx: &ApiContext, object: u32, change: impl FnOnce(&mut Dialog) -> T) -> Option<T> {
    ctx.shared.borrow_mut().ext.get_mut::<Dialogs>().0.get_mut(&object).map(change)
}

fn object_of(ctx: &ApiContext, window: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    shared.ext.find::<Dialogs>()?.0.iter().find(|(_, dialog)| window != 0 && dialog.window == window).map(|(&object, _)| object)
}

/// The thread's own message: nothing by itself, it looks again.
const WM_LOOK: u32 = 0x8000;

/// Tell the dialog's thread that what it shows changed: once, until it
/// has looked (a program may set its progress for every file).
fn wake(ctx: &ApiContext, object: u32) {
    let window = with(ctx, object, |dialog| if dialog.window == 0 || std::mem::replace(&mut dialog.woken, true) { 0 } else { dialog.window });
    if let Some(window) = window.filter(|&window| window != 0) {
        user::post(ctx, window, WM_LOOK, 0, 0);
    }
}

/// `CoCreateInstance(CLSID_ProgressDialog, ...)`: the interface `iid` asks for.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let size = memory.ptr_size();
    let _ = memory.write_ptr(out, 0);
    let Some(offset) = interface(iid, size) else { return E_NOINTERFACE };
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return E_OUTOFMEMORY };
    crate::win32::set_vtable(ctx, memory, object, &DIALOG_METHODS.map(|(name, _)| name));
    crate::win32::set_vtable(ctx, memory, object + size, &WINDOW_METHODS.map(|(name, _)| name));
    ctx.shared.borrow_mut().ext.get_mut::<Dialogs>().0.insert(object, Dialog { refs: 1, ..Dialog::default() });
    let _ = memory.write_ptr(out, u64::from(object + offset));
    S_OK
}

/// Where in the object the interface `iid` is.
fn interface(iid: &[u8], size: u32) -> Option<u32> {
    if iid == guid(IID_IUNKNOWN) || iid == guid(IID_IPROGRESSDIALOG) {
        Some(0)
    } else if iid == guid(IID_IOLEWINDOW) {
        Some(size)
    } else {
        None
    }
}

/// Let go of `count` references; those left.
fn release(ctx: &ApiContext, object: u32, count: u32) -> u32 {
    let left = with(ctx, object, |dialog| {
        dialog.refs = dialog.refs.saturating_sub(count);
        dialog.refs
    });
    if left == Some(0) {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<Dialogs>().0.remove(&object);
        shared.heap.free(object);
    }
    left.unwrap_or(0)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let w = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    let arg = |i: usize| w.get(i).copied().unwrap_or(0);
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    if name == THREAD {
        run(ctx, memory, args.first().copied().unwrap_or(0));
        return done(0);
    }
    let size = memory.ptr_size();
    let (method, object) = match name.strip_prefix("ProgressDialogWindow_") {
        Some(method) => (method, (arg(0) as u32).wrapping_sub(size)),
        None => (name.strip_prefix("ProgressDialog_")?, arg(0) as u32),
    };
    let phase = with(ctx, object, |dialog| dialog.phase);
    let Some(phase) = phase else { return done(E_UNEXPECTED) };
    let now = ctx.shared.borrow().ticks();
    done(match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            if arg(2) == 0 {
                E_POINTER
            } else if let Some(offset) = interface(&iid, size) {
                with(ctx, object, |dialog| dialog.refs += 1);
                write_ptr(memory, arg(2), u64::from(object + offset));
                S_OK
            } else {
                write_ptr(memory, arg(2), 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => with(ctx, object, |dialog| {
            dialog.refs += 1;
            dialog.refs
        })
        .unwrap_or(0),
        "Release" => release(ctx, object, 1),
        "StartProgressDialog" => match phase {
            Phase::Made => start(ctx, memory, object, arg(1) as u32, arg(3) as u32),
            Phase::Up => S_OK,
            Phase::Stopped => E_UNEXPECTED,
        },
        "StopProgressDialog" => {
            if phase == Phase::Up {
                with(ctx, object, |dialog| dialog.phase = Phase::Stopped);
                wake(ctx, object);
            }
            S_OK
        }
        "SetTitle" => {
            let text = unicode::read_wstr_at(memory, arg(1));
            set(ctx, object, |dialog| dialog.title = text)
        }
        "SetAnimation" => S_OK,
        "HasUserCancelled" => with(ctx, object, |dialog| u32::from(dialog.cancelled)).unwrap_or(0),
        "SetProgress" => progress(ctx, object, arg(1) & 0xFFFF_FFFF, arg(2) & 0xFFFF_FFFF, now),
        "SetProgress64" => {
            let (completed, total) = if size == 8 { (arg(1), arg(2)) } else { (arg(1) & 0xFFFF_FFFF | arg(2) << 32, arg(3) & 0xFFFF_FFFF | arg(4) << 32) };
            progress(ctx, object, completed, total, now)
        }
        "SetLine" => {
            let text = unicode::read_wstr_at(memory, arg(2));
            let path = arg(3) as u32 != 0;
            // (Any other number succeeds and shows nothing.)
            match arg(1) as u32 {
                line @ 1..=3 => set(ctx, object, |dialog| {
                    dialog.lines[line as usize - 1] = text;
                    dialog.paths[line as usize - 1] = path;
                }),
                _ => S_OK,
            }
        }
        "SetCancelMsg" => {
            let text = unicode::read_wstr_at(memory, arg(1));
            set(ctx, object, |dialog| dialog.cancel_message = text)
        }
        "Timer" => match with(ctx, object, |dialog| dialog.clock.act(arg(1) as u32, now)) {
            Some(true) => S_OK,
            _ => E_NOTIMPL,
        },
        "GetWindow" => {
            let window = with(ctx, object, |dialog| dialog.window).unwrap_or(0);
            if arg(1) == 0 {
                return done(E_POINTER);
            }
            write_ptr(memory, arg(1), u64::from(window));
            if window == 0 { E_FAIL } else { S_OK }
        }
        "ContextSensitiveHelp" => E_NOTIMPL,
        _ => return None,
    })
}

fn set(ctx: &ApiContext, object: u32, change: impl FnOnce(&mut Dialog)) -> u32 {
    with(ctx, object, change);
    wake(ctx, object);
    S_OK
}

fn progress(ctx: &ApiContext, object: u32, done: u64, total: u64, now: u64) -> u32 {
    let answer = with(ctx, object, |dialog| dialog.progress(done, total, now)).unwrap_or(S_FALSE);
    wake(ctx, object);
    answer
}

/// How long Start waits for the thread to make the window.
const START_MS: u64 = 10_000;

/// StartProgressDialog: the thread, and the wait until its window is made.
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, owner: u32, flags: u32) -> u32 {
    let now = ctx.shared.borrow().ticks();
    with(ctx, object, |dialog| {
        dialog.phase = Phase::Up;
        dialog.refs += OWN_REFS;
        dialog.flags = flags;
        dialog.owner = owner;
        dialog.started = now;
        dialog.taken = Some(now);
        dialog.clock.act(PDTIMER_RESET, now);
    });
    let entry = ctx.builtin_proc(THREAD);
    if entry == 0 || crate::win32::callback_stacks::thread(ctx, memory, entry, object).is_none() {
        with(ctx, object, |dialog| dialog.phase = Phase::Made);
        release(ctx, object, OWN_REFS);
        return E_OUTOFMEMORY;
    }
    loop {
        let made = with(ctx, object, |dialog| (dialog.window, dialog.ended));
        match made {
            Some((0, false)) => {}
            Some((0, true)) => return E_FAIL,
            _ => return S_OK,
        }
        if sync::ending(ctx, memory) || ctx.shared.borrow().ticks() > now + START_MS {
            return S_OK;
        }
        if !sync::run_ready_threads(ctx, memory) {
            sync::wait_in_place(ctx, memory, &[crate::win32::kobj::KEY_MESSAGES], None, None, Some(50));
        }
    }
}

// ── The window, on its own thread ────────────────────────────────────────

const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
/// WS_POPUP | WS_CLIPSIBLINGS | WS_CAPTION | WS_SYSMENU | DS_3DLOOK and
/// the rest of a dialog's, as Windows' has them.
const STYLE: u32 = 0x84C8_09CC;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
/// WS_EX_APPWINDOW | WS_EX_CONTROLPARENT | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME.
const EX_STYLE: u32 = 0x0005_0101;
/// Its client area; without a bar it is the bar's height less.
const CLIENT: (i32, i32) = (400, 163);
/// The bar and Cancel, as Windows' has them.
const BAR: (i32, i32, i32, i32) = (22, 90, 355, 15);
const CANCEL: (i32, i32, i32, i32) = (303, 129, 75, 25);
/// The three lines of text: the second and third have their ink in the rows
/// 53 to 64 and 68 to 79, as Windows' have.
const LINES: [(i32, i32, i32, i32); 3] = [(22, 14, 355, 16), (22, 51, 355, 15), (22, 66, 355, 15)];

/// SS_NOPREFIX | SS_LEFTNOWORDWRAP: a line is one line, an & is an &.
const LINE_STYLE: u32 = 0x8C;
const PBS_MARQUEE: u32 = 8;
const PBM_SETPOS: u32 = 0x402;
const PBM_SETRANGE32: u32 = 0x406;
const PBM_SETMARQUEE: u32 = 0x40A;

const LINE_IDS: [u32; 3] = [0x101, 0x102, 0x103];
const BAR_ID: u32 = 0x104;
const IDCANCEL: u32 = 2;
/// The timer that shows the dialog and counts the time left.
const TIMER_MS: u32 = 250;

/// Make the window of `object`'s dialog, hidden; 0 if there is none.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let Some((flags, owner, title)) = with(ctx, object, |dialog| (dialog.flags, dialog.owner, dialog.title.clone())) else { return 0 };
    let bar = flags & PROGDLG_NOPROGRESSBAR == 0;
    let up = if bar { 0 } else { BAR.3 };
    let style = STYLE | if flags & (PROGDLG_MODAL | PROGDLG_NOMINIMIZE) == 0 { WS_MINIMIZEBOX } else { 0 };
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, EX_STYLE, false);
    let (width, height) = (CLIENT.0 + l + r, CLIENT.1 - up + t + b);
    let area = user::work_area(&ctx.shared.borrow().gui);
    let (x, y) = ((area.left + area.right - width) / 2, (area.top + area.bottom - height) / 2);
    let owner = if owner == 0 { 0 } else { ctx.shared.borrow().gui.top_level_for(owner).unwrap_or(0) };
    let titled = |text: &[u16]| (unicode::ansi_per_unit(text), Some(text.to_vec()));
    let (caption, caption_wide) = titled(&title);
    let params = CreateParams { ex_style: EX_STYLE, class: "#32770".into(), title: caption, title_wide: caption_wide, style, x, y, width, height, parent: owner, wide: true, ..CreateParams::default() };
    let window = user::create_window(ctx, memory, params);
    if window == 0 {
        return 0;
    }
    let child = |memory: &mut dyn GuestMemory, class: &str, text: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32| {
        let (title, title_wide) = titled(&text.encode_utf16().collect::<Vec<_>>());
        user::create_window(ctx, memory, CreateParams { class: class.into(), title, title_wide, style: WS_CHILD | style, x, y, width, height, parent: window, menu: id, wide: true, ..CreateParams::default() })
    };
    for (id, place) in LINE_IDS.into_iter().zip(LINES) {
        child(memory, "Static", "", WS_VISIBLE | LINE_STYLE, place, id);
    }
    let marquee = if flags & PROGDLG_MARQUEEPROGRESS != 0 { PBS_MARQUEE } else { 0 };
    let made = child(memory, "msctls_progress32", "", marquee | if bar { WS_VISIBLE } else { 0 }, BAR, BAR_ID);
    user::send(ctx, memory, made, PBM_SETRANGE32, 0, 1000);
    if marquee != 0 {
        user::send(ctx, memory, made, PBM_SETMARQUEE, 1, 0);
    }
    let shown = if flags & PROGDLG_NOCANCEL == 0 { WS_VISIBLE } else { 0 };
    // (BS_DEFPUSHBUTTON.)
    child(memory, "Button", "Cancel", WS_TABSTOP | 1 | shown, (CANCEL.0, CANCEL.1 - up, CANCEL.2, CANCEL.3), IDCANCEL);
    controls::use_shell_font(ctx, window);
    api(ctx, memory, "SetTimer", &[window, 1, TIMER_MS, 0]);
    with(ctx, object, |dialog| dialog.window = window);
    window
}

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |outcome| outcome.value)
}

fn set_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: u32, units: &[u16]) {
    call_with_text(ctx, memory, "USER32.dll", "SetWindowTextW", &[window, 0], 1, &String::from_utf16_lossy(units));
}

/// A line as it fits: a path loses its middle.
fn fitted(ctx: &ApiContext, line: &[u16], path: bool) -> Vec<u16> {
    if !path {
        return line.to_vec();
    }
    let font = controls::shell_dialog_font(ctx);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
    }
    let fits = compacted(line, LINES[0].2, |units| controls::label_extent(ctx, hdc, units).0);
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    fits
}

/// Bring the window from what it shows (`last`) to what the dialog says
/// `now`, and on the screen when its time has come. False: it is to go.
fn update(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, now: u64, last: &mut Look) -> bool {
    let Some((look, phase, window, flags, show)) = with(ctx, object, |dialog| {
        dialog.woken = false;
        let show = !dialog.shown && now >= dialog.started + HIDDEN_MS;
        (dialog.look(now), dialog.phase, dialog.window, dialog.flags, show)
    }) else {
        return false;
    };
    if phase != Phase::Up || !user::is_window(ctx, window) {
        return false;
    }
    let item = |id: u32| controls::dialog_item_of(ctx, window, id);
    if look.title != last.title {
        set_text(ctx, memory, window, &look.title);
    }
    for (i, id) in LINE_IDS.into_iter().enumerate() {
        if (&look.lines[i], look.paths[i]) != (&last.lines[i], last.paths[i]) {
            let text = fitted(ctx, &look.lines[i], look.paths[i]);
            set_text(ctx, memory, item(id), &text);
        }
    }
    if look.bar != last.bar {
        let bar = item(BAR_ID);
        if look.bar.is_none() && flags & PROGDLG_MARQUEEPROGRESS == 0 {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(bar) {
                window.style |= PBS_MARQUEE;
            }
            user::send(ctx, memory, bar, PBM_SETMARQUEE, 1, 0);
        }
        user::send(ctx, memory, bar, PBM_SETPOS, look.bar.unwrap_or(0), 0);
    }
    if !look.cancel && last.cancel {
        user::enable_window(ctx, memory, item(IDCANCEL), false);
    }
    *last = look;
    if show {
        put_up(ctx, memory, object, window);
    }
    true
}

/// The dialog comes on the screen; its owner takes no input under a modal
/// one.
fn put_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, window: u32) {
    let modal = with(ctx, object, |dialog| {
        dialog.shown = true;
        dialog.flags & PROGDLG_MODAL != 0
    }) == Some(true);
    if modal {
        let disabled = {
            let mut shared = ctx.shared.borrow_mut();
            let owner = shared.gui.window(window).map_or(0, |w| w.owner);
            shared.gui.window_mut(owner).is_some_and(|w| !std::mem::replace(&mut w.disabled, true))
        };
        with(ctx, object, |dialog| dialog.disabled_owner = disabled);
    }
    // SW_SHOW
    user::show_window(ctx, memory, window, 5);
}

/// The window goes, its owner is enabled again first; the object is let go.
fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) {
    let (window, disabled) = with(ctx, object, |dialog| (dialog.window, std::mem::take(&mut dialog.disabled_owner))).unwrap_or_default();
    if disabled {
        let mut shared = ctx.shared.borrow_mut();
        let owner = shared.gui.window(window).map_or(0, |w| w.owner);
        if let Some(owner) = shared.gui.window_mut(owner) {
            owner.disabled = false;
        }
    }
    if user::is_window(ctx, window) {
        user::destroy_window(ctx, memory, window);
    }
    with(ctx, object, |dialog| (dialog.window, dialog.ended) = (0, true));
    release(ctx, object, OWN_REFS);
}

/// `OTW_ProgressDialog(object)`: the dialog's thread, from its window's
/// making to its end.
fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) {
    if open(ctx, memory, object) != 0 {
        // (Start waits for the window.)
        sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
        let mut last = BLANK;
        loop {
            let now = ctx.shared.borrow().ticks();
            if !update(ctx, memory, object, now, &mut last) {
                break;
            }
            let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, true) else { continue };
            if message.message == user::WM_QUIT {
                break;
            }
            let window = with(ctx, object, |dialog| dialog.window).unwrap_or(0);
            controls::dialog_loop_message(ctx, memory, window, message);
        }
    }
    close(ctx, memory, object);
    sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
}

/// WM_COMMAND to `window` (its button, Esc, WM_CLOSE: IDCANCEL); false when
/// it is no progress dialog.
pub fn command(ctx: &ApiContext, window: u32, id: u32) -> bool {
    let Some(object) = object_of(ctx, window) else { return false };
    if id == IDCANCEL && with(ctx, object, Dialog::cancel) == Some(true) {
        wake(ctx, object);
    }
    true
}

#[cfg(test)]
#[path = "progressdlg_tests.rs"]
mod tests;
