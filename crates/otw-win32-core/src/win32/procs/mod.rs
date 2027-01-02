//! The processes running, as the system tells of them: Task Manager, and
//! programs that list processes (`EnumProcesses`, toolhelp, PSAPI,
//! `NtQuerySystemInformation`, see [`api`]).
//!
//! A process's Win32 state is its own (reached only from its threads), so
//! each process tells the others about itself: about once a second, while
//! it makes calls, it leaves a description in a table every process can
//! read ([`publish`]): its program, user, threads, handles, memory,
//! modules and top-level windows. `kobj` keeps whether it still runs; the
//! kernel counts its time on the processors (`platform::load`).
//!
//! Whether a window answers: each thread that looks for messages
//! (`GetMessage`, `PeekMessage`) marks the time on its process's
//! [`Heartbeat`], and marks when it starts to wait for one. A thread that
//! has neither looked nor waited for five seconds is not responding
//! (`IsHungAppWindow`): the desktop shows its windows as "(Not
//! responding)", offers to close the program, and Task Manager says so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
};

use crate::platform::load;
use crate::win32::{kobj, security::Token, ApiContext, GuestMemory};

pub mod api;
pub mod affinity;
pub mod priority;
pub mod input_idle;

/// How long a thread may go without looking for messages (and without
/// waiting for one) before its windows are not responding.
pub const HUNG_AFTER_US: u64 = 5_000_000;

/// How often a process tells the others about itself, at most.
const PUBLISH_EVERY_US: u64 = 1_000_000;

/// A module of a process: an executable image it has mapped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub path: String,
    pub base: u64,
    pub size: u32,
}

/// A top-level window of a process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub hwnd: u32,
    /// The thread whose messages it gets (0: any).
    pub thread: u32,
    pub title: String,
    pub visible: bool,
}

/// What a process tells of itself.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub pid: u32,
    pub parent: u32,
    /// The program's path (`C:\...\NAME.EXE`).
    pub path: String,
    pub command_line: String,
    /// Who it runs as.
    pub token: Token,
    pub x64: bool,
    /// When it started (Unix microseconds, UTC).
    pub created: i64,
    /// Its threads' ids.
    pub threads: Vec<u32>,
    pub handles: u32,
    pub working_set: u64,
    pub private: u64,
    pub peak_working_set: u64,
    pub peak_private: u64,
    pub modules: Vec<Module>,
    pub windows: Vec<Window>,
    /// Its exit code, once it ended (`kobj`'s word).
    pub exit: Option<u32>,
}

impl Info {
    /// The program's file name (`NAME.EXE`).
    pub fn name(&self) -> &str {
        let path = self.path.as_str();
        path.rsplit(['\\', '/']).next().unwrap_or(path)
    }

    /// The title of its main window: the first visible top-level window
    /// with a title.
    pub fn title(&self) -> Option<&str> {
        self.windows.iter().find(|w| w.visible && !w.title.is_empty()).map(|w| w.title.as_str())
    }

    /// Whether its windows (any of those shown) do not answer now: each by
    /// its own thread's looks for messages ([`Heartbeat::hung`]), a
    /// process whose lock is kept from the desktop included (#2026: not
    /// all its windows at once because one thread keeps the lock).
    pub fn hung(&self, now: u64) -> bool {
        let Some(beat) = heartbeat_of(self.pid) else {
            return false;
        };
        self.windows.iter().filter(|w| w.visible).any(|w| beat.hung(w.thread, now))
    }
}

/// When each thread of a process last looked for messages, and whether
/// it waits for one now.
#[derive(Debug, Default)]
pub struct Heartbeat {
    pumps: Mutex<BTreeMap<u32, Pump>>,
    /// One hold of the process's lock has kept it from the desktop for
    /// [`HUNG_AFTER_US`], since this time ([`now`]'s clock; 0: not kept):
    /// a call of one of its threads keeps it (#563). No thread of the
    /// process looked for messages since (a look needs the lock), so a
    /// thread that is not waiting for a message and last looked before
    /// then, or never, does not answer (#2026); one waiting does.
    kept_since: std::sync::atomic::AtomicU64,
    /// When the process began ([`now`]'s clock; 0: not told), and
    /// whether its start is over: see [`Heartbeat::starting`].
    began: std::sync::atomic::AtomicU64,
    started: std::sync::atomic::AtomicBool,
    /// One of its threads has looked for input or waited for it: the
    /// process went input idle once (`input_idle`, WaitForInputIdle).
    idle: std::sync::atomic::AtomicBool,
}

/// How long Windows takes a process for starting when nothing ends its
/// start sooner (#880). Measured on Windows Server 2025 (10.0.26100):
/// still starting 30.4 s after the process was made, no more 31.4 s
/// after (scripts/windows-oracle/sendmsg.c `process N`, bits 16 to 23;
/// testdata/sendmsg-process-starting-windows.txt): 30 s and what it
/// takes Windows to notice.
pub const STARTING_US: u64 = 31_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pump {
    /// When (`platform::load::uptime_us`).
    pub at: u64,
    /// It waits for a message (blocked in `GetMessage`, `WaitMessage`).
    pub waiting: bool,
}

impl Pump {
    fn stale(&self, now: u64) -> bool {
        !self.waiting && now.saturating_sub(self.at) >= HUNG_AFTER_US
    }
}

impl Heartbeat {
    fn pumps(&self) -> std::sync::MutexGuard<'_, BTreeMap<u32, Pump>> {
        self.pumps.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `thread` looked for messages at `now`.
    pub fn pumped(&self, thread: u32, now: u64) {
        self.pumps().insert(thread, Pump { at: now, waiting: false });
        self.idle.store(true, std::sync::atomic::Ordering::Release);
    }

    /// `thread` waits for a message from `now`.
    pub fn waits(&self, thread: u32, now: u64) {
        self.pumps().insert(thread, Pump { at: now, waiting: true });
        self.idle.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether the process went input idle: one of its threads looked for
    /// input (a look that keeps it answering) or waited for it, once.
    pub fn went_idle(&self) -> bool {
        self.idle.load(std::sync::atomic::Ordering::Acquire)
    }

    /// `thread` ended.
    pub fn ended(&self, thread: u32) {
        self.pumps().remove(&thread);
    }

    /// One hold of the process's lock has kept it from the desktop since
    /// `since` for [`HUNG_AFTER_US`] (Some), or the desktop had the lock
    /// again or another hold began (None): see [`Heartbeat`]'s
    /// `kept_since`.
    pub fn set_kept(&self, since: Option<u64>) {
        self.kept_since.store(since.map_or(0, |s| s.max(1)), std::sync::atomic::Ordering::Release);
    }

    /// Since when one hold has kept the process's lock from the desktop,
    /// if it has for [`HUNG_AFTER_US`] ([`Heartbeat::set_kept`]).
    pub fn kept(&self) -> Option<u64> {
        let since = self.kept_since.load(std::sync::atomic::Ordering::Acquire);
        (since != 0).then_some(since)
    }

    /// The process began at `now` (told once: the first time stands).
    pub fn begins(&self, now: u64) {
        use std::sync::atomic::Ordering;
        let _ = self.began.compare_exchange(0, now.max(1), Ordering::AcqRel, Ordering::Acquire);
    }

    /// The process's start is over: one of its windows was activated.
    pub fn start_over(&self) {
        self.started.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether the process is still starting at `now` (#880): from when
    /// it began until one of its windows is activated (by any of its
    /// threads, shown or not), or [`STARTING_US`] have passed. Until
    /// then Windows does not take its threads for "not responding" when
    /// another process sends them a message with SMTO_ABORTIFHUNG or
    /// SMTO_NOTIMEOUTIFNOTHUNG, however long they have not looked for
    /// messages (IsHungAppWindow says TRUE all the same). What does not
    /// end it, as measured: a window shown without being activated, any
    /// number of messages taken, waiting in GetMessage. A process nobody
    /// told the beginning of is not starting.
    pub fn starting(&self, now: u64) -> bool {
        use std::sync::atomic::Ordering;
        let began = self.began.load(Ordering::Acquire);
        began != 0 && !self.started.load(Ordering::Acquire) && now.saturating_sub(began) < STARTING_US
    }

    /// Whether the windows of `thread` (0: windows any thread takes the
    /// messages of) do not answer at `now`: the thread made no look that
    /// counts for [`HUNG_AFTER_US`] and does not wait for a message
    /// (Windows' rule, hung2005.c), its own looks alone deciding; when
    /// one hold keeps the process's lock from the desktop
    /// ([`Heartbeat::kept`]), a thread that did not look since that hold
    /// began, or never did, and does not wait. Otherwise a thread that
    /// never looked for a message is still starting. How often or late
    /// the desktop looked, and holds of the lock that end, change nothing
    /// (#2026); the thread's next look answers at once.
    pub fn hung(&self, thread: u32, now: u64) -> bool {
        let kept = self.kept();
        let silent = |pump: Option<&Pump>| match pump {
            Some(p) => p.stale(now) || kept.is_some_and(|since| !p.waiting && p.at <= since),
            None => kept.is_some(),
        };
        let pumps = self.pumps();
        if thread == 0 {
            return if pumps.is_empty() { kept.is_some() } else { pumps.values().all(|p| silent(Some(p))) };
        }
        silent(pumps.get(&thread))
    }

    pub fn pump(&self, thread: u32) -> Option<Pump> {
        self.pumps().get(&thread).copied()
    }
}

/// A process's own part: its heartbeat, when it last told of itself, the
/// toolhelp snapshots it made.
#[derive(Debug, Default)]
pub struct Local {
    pub heartbeat: Arc<Heartbeat>,
    /// The process its heartbeat was put in the table for.
    registered: u32,
    /// The heartbeat was told the process's start is over (`tick`).
    start_over: bool,
    calls: u32,
    published: Option<u64>,
    /// Toolhelp snapshots, by handle: a handle DuplicateHandle made names
    /// the same snapshot, read position and all, as both handles name one
    /// section on Windows (#335).
    pub snapshots: HashMap<u32, std::rc::Rc<std::cell::RefCell<api::Snapshot>>>,
    /// How many snapshots it made (their creation order, #1490).
    snapshots_made: u64,
    /// When it started (Unix microseconds).
    created: Option<i64>,
}

struct Entry {
    info: Info,
    heartbeat: Arc<Heartbeat>,
}

static TABLE: Mutex<BTreeMap<u32, Entry>> = Mutex::new(BTreeMap::new());

#[cfg(all(feature = "std", any(test, feature = "testing")))]
std::thread_local! {
    /// A unit test's own table (this thread only; never freed, a few
    /// words a test). The unit tests of one process ran on the one table:
    /// a shell test that listed the running programs' windows (the
    /// launcher, Task Manager) found those another test had just put
    /// there for its own Task Manager, and the launcher's first words
    /// were "HANG.EXE - window, running, 1 of 1" (#932).
    static TEST_TABLE: &'static Mutex<BTreeMap<u32, Entry>> = Box::leak(Box::default());
}

fn table() -> std::sync::MutexGuard<'static, BTreeMap<u32, Entry>> {
    #[cfg(all(feature = "std", any(test, feature = "testing")))]
    if crate::unit_tests() {
        return TEST_TABLE.with(|table| *table).lock().unwrap_or_else(PoisonError::into_inner);
    }
    TABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Now, on the heartbeat's clock.
pub fn now() -> u64 {
    #[cfg(test)]
    return load::uptime_us() + tests::SKEW.with(|s| s.get());
    #[cfg(not(test))]
    load::uptime_us()
}

/// Put a description in the table (replacing the process's last one).
pub fn put(info: Info) {
    let mut table = table();
    match table.get_mut(&info.pid) {
        Some(entry) => entry.info = info,
        None => {
            let pid = info.pid;
            table.insert(pid, Entry { info, heartbeat: Arc::default() });
        }
    }
}

/// Process `pid`'s heartbeat, when it has told of itself.
pub fn heartbeat_of(pid: u32) -> Option<Arc<Heartbeat>> {
    table().get(&pid).map(|e| e.heartbeat.clone())
}

/// Forget a process (it ended, or a test is done with it).
pub fn forget(pid: u32) {
    table().remove(&pid);
}

/// The processes that run, by id, as they last told of themselves; ended
/// ones leave the table.
pub fn snapshot() -> Vec<Info> {
    let mut infos: Vec<Info> = table().values().map(|e| e.info.clone()).collect();
    let exits: Vec<Option<Option<u32>>> = kobj::with(|k| infos.iter().map(|i| k.processes.get(&i.pid).map(|p| p.exit)).collect());
    let mut ended = Vec::new();
    for (info, exit) in infos.iter_mut().zip(exits) {
        match exit {
            // Not one of `kobj`'s (a test's own): it runs.
            None => {}
            Some(Some(code)) => {
                info.exit = Some(code);
                ended.push(info.pid);
            }
            Some(None) => {}
        }
    }
    if !ended.is_empty() {
        let mut table = table();
        for pid in &ended {
            table.remove(pid);
        }
    }
    infos.retain(|i| i.exit.is_none());
    infos
}

/// One process, as it last told of itself.
pub fn find(pid: u32) -> Option<Info> {
    snapshot().into_iter().find(|i| i.pid == pid)
}

/// Its processes' children (all the way down), `pid` first.
pub fn tree(pid: u32, all: &[Info]) -> Vec<u32> {
    let mut out = vec![pid];
    let mut at = 0;
    while at < out.len() {
        let parent = out[at];
        for info in all {
            if info.parent == parent && info.pid != parent && !out.contains(&info.pid) {
                out.push(info.pid);
            }
        }
        at += 1;
    }
    out
}

/// Whether `actor` may end (or read the memory of) a process running as
/// `target`: its own unelevated programs; an elevated one only elevated;
/// anyone's with an administrator's full rights.
pub fn may_end(actor: &Token, target: &Token) -> bool {
    actor.is_admin() || actor.is_legacy() || (actor.user.sid == target.user.sid && (actor.elevated || !target.elevated))
}

/// THREAD_QUERY_LIMITED_INFORMATION and SYNCHRONIZE: what only looks.
pub const THREAD_LOOK_ONLY: u32 = 0x0800 | 0x0010_0000;

/// Whether `actor` may open a thread of a process running as `target`
/// with `access` (OpenThread of another process's thread). As Windows
/// decides it from the thread's security:
/// - its DACL (the owning token's default) gives everything to the
///   process's user, or to Administrators when that process is elevated,
///   and to SYSTEM; the user may still look at an elevated process's
///   threads (its logon session's read access);
/// - a restricted token (a sandbox's) must also be granted through one of
///   its restricting SIDs, and deny-only SIDs grant nothing (`granted_by`);
/// - the label (the process's integrity level) keeps a lower level from
///   anything beyond looking (no write-up).
///
/// Windows 95 programs (the legacy token) know no security: anything.
pub fn may_open_thread(actor: &Token, target: &Token, access: u32) -> bool {
    use crate::win32::security::{sid, Sid};
    if actor.is_legacy() {
        return true;
    }
    let well_known = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let system = well_known(sid::LOCAL_SYSTEM);
    let owners = if target.elevated && target.user.admin { well_known(sid::ADMINISTRATORS) } else { target.user.sid.clone() };
    let full = [owners, system.clone()];
    let looks = access & !THREAD_LOOK_ONLY == 0;
    if looks {
        return actor.granted_by(&full) || actor.granted_by(&[target.user.sid.clone(), system]);
    }
    actor.granted_by(&full) && actor.integrity_rid() >= target.integrity_rid()
}

/// End process `pid` with `code` (TerminateProcess): its threads stop, its
/// handles close. Whether it ran.
pub fn terminate(pid: u32, code: u32) -> bool {
    let ended = kobj::with(|k| {
        if let Some(process) = k.processes.get_mut(&pid) {
            if process.exit.is_some() {
                return false;
            }
            process.terminated = true;
        }
        let ended = k.end(pid, code);
        if ended {
            k.close_all(pid);
        }
        ended
    });
    kobj::notify();
    if ended {
        forget(pid);
    }
    ended
}

/// Ask process `pid` to close: WM_CLOSE to its visible top-level
/// windows. Whether it has any to ask.
pub fn ask_to_close(pid: u32) -> bool {
    const WM_CLOSE: u32 = 0x0010;
    let Some(info) = table().get(&pid).map(|e| e.info.clone()) else {
        return false;
    };
    let windows: Vec<&Window> = info.windows.iter().filter(|w| w.visible).collect();
    for window in &windows {
        crate::win32::xmsg::deliver_to(
            pid,
            crate::win32::xmsg::Message {
                id: 0,
                high: (0, 0),
                from: 0,
                thread: 0,
                hwnd: window.hwnd,
                message: WM_CLOSE,
                wparam: 0,
                lparam: 0,
                wide: true,
                kind: crate::win32::xmsg::Kind::Posted,
                data: None,
            },
        );
    }
    !windows.is_empty()
}

/// Whether process `pid` is still starting at `now`
/// ([`Heartbeat::starting`]).
pub fn starting(pid: u32, now: u64) -> bool {
    let beat = table().get(&pid).map(|entry| entry.heartbeat.clone());
    beat.is_some_and(|beat| beat.starting(now))
}

/// What the desktop adds to the title of a window that does not answer
/// (its taskbar button), as Windows does.
pub const NOT_RESPONDING: &str = " (Not responding)";

/// A window's title as the taskbar shows it: with [`NOT_RESPONDING`] while
/// it does not answer, as it is once it answers again.
pub fn shown_title(title: &str, hung: bool) -> String {
    if hung {
        format!("{title}{NOT_RESPONDING}")
    } else {
        title.to_string()
    }
}

/// Whether the window `hwnd` of process `pid` does not answer (for
/// another process: as it last told of its windows).
pub fn window_hung(pid: u32, hwnd: u32, now: u64) -> bool {
    window_beat(pid, hwnd).is_some_and(|(thread, beat)| beat.hung(thread, now))
}

/// Whether the thread of window `hwnd` of process `pid` takes its messages:
/// it has looked for them (one that never did only starts) and does not
/// count as hung.
pub fn window_takes_messages(pid: u32, hwnd: u32, now: u64) -> bool {
    window_beat(pid, hwnd).is_some_and(|(thread, beat)| {
        let looked = if thread == 0 { !beat.pumps().is_empty() } else { beat.pump(thread).is_some() };
        looked && !beat.hung(thread, now)
    })
}

/// The thread of window `hwnd` of process `pid` (0: any) and the process's
/// heartbeat.
fn window_beat(pid: u32, hwnd: u32) -> Option<(u32, Arc<Heartbeat>)> {
    let table = table();
    let entry = table.get(&pid)?;
    let thread = entry.info.windows.iter().find(|w| w.hwnd == hwnd).map_or(0, |w| w.thread);
    Some((thread, entry.heartbeat.clone()))
}

// ── A process's own side ─────────────────────────────────────────────────

/// The process's heartbeat, in the table under its id.
fn heartbeat(ctx: &ApiContext) -> Arc<Heartbeat> {
    let (pid, beat, registered) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.procs.heartbeat.clone(), shared.procs.registered)
    };
    if registered != pid {
        let mut table = table();
        let entry = table.entry(pid).or_insert_with(|| Entry { info: Info { pid, ..Info::default() }, heartbeat: beat.clone() });
        entry.heartbeat = beat.clone();
        drop(table);
        // (The first the system hears of the process: it begins, #880.)
        beat.begins(now());
        ctx.shared.borrow_mut().procs.registered = pid;
    }
    beat
}

/// A thread of this process looks for messages (and, at most once a
/// second, the process tells of itself: its windows change).
pub fn pumped(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    looked(ctx, memory, thread, true);
}

/// As [`pumped`], for a look that keeps the thread answering only if
/// `answers` (a PeekMessage with a message range or without input among
/// its kinds does not, #2005: `user::fetch::look_answers`); the process
/// tells of itself all the same.
pub fn looked(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, answers: bool) {
    let at = now();
    if answers {
        heartbeat(ctx).pumped(thread, at);
    }
    let due = {
        let mut shared = ctx.shared.borrow_mut();
        let local = &mut shared.procs;
        let due = local.published.is_none_or(|p| at.saturating_sub(p) >= PUBLISH_EVERY_US);
        if due {
            local.published = Some(at);
        }
        due
    };
    if due {
        publish(ctx, memory);
    }
}

/// A thread of this process waits for a message.
pub fn waits(ctx: &ApiContext, thread: u32) {
    heartbeat(ctx).waits(thread, now());
}

/// Whether this process's window `hwnd` (of thread `thread`) answers.
pub fn own_window_hung(ctx: &ApiContext, thread: u32) -> bool {
    let beat = ctx.shared.borrow().procs.heartbeat.clone();
    beat.hung(thread, now())
}

/// Whether the window of this process that the keyboard goes to does not
/// answer at `now` (#872): the foreground window `front` when it is this
/// process's, else its active window, else its topmost visible top-level
/// one that is not minimized. A process that shows no window has none
/// to close.
pub fn front_window_hung(shared: &crate::win32::SharedState, front: u32, now: u64) -> bool {
    let gui = &shared.gui;
    let window = [front, gui.active_hwnd]
        .into_iter()
        .filter(|&hwnd| hwnd != 0)
        .find_map(|hwnd| gui.window(hwnd))
        .filter(|w| w.visible)
        .or_else(|| gui.windows.iter().rev().find(|w| (w.parent == 0 || w.style & crate::win32::user::WS_CHILD == 0) && w.visible && !w.minimized));
    window.is_some_and(|w| shared.procs.heartbeat.hung(w.thread, now))
}

/// A call of this process: about once a second, it tells of itself.
pub fn tick(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    {
        let mut shared = ctx.shared.borrow_mut();
        // A window of the process is the active one: its start is over
        // (#880), seen at the next call of any of its threads.
        let active = shared.gui.active_hwnd != 0;
        let local = &mut shared.procs;
        if active && !local.start_over {
            local.start_over = true;
            local.heartbeat.start_over();
        }
        local.calls = local.calls.wrapping_add(1);
        if local.calls % 64 != 1 {
            return;
        }
        let at = now();
        if local.published.is_some_and(|p| at.saturating_sub(p) < PUBLISH_EVERY_US) {
            return;
        }
        local.published = Some(at);
    }
    publish(ctx, memory);
}

/// Tell the other processes about this one now.
pub fn publish(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let _ = heartbeat(ctx);
    let info = describe(ctx, memory);
    put(info);
}

/// Publish a newly started kernel process (`kobj::known_process`) before
/// its code runs, so another process or `tasklist` sees it and its
/// modules at once (#3077).
pub fn started(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let pid = ctx.shared.borrow().pid;
    if !kobj::known_process(pid) {
        return;
    }
    ctx.shared.borrow_mut().procs.published = Some(now());
    publish(ctx, memory);
}

/// Refresh only the module list of a process already in the table (after
/// `LoadLibrary` or `FreeLibrary`), without walking its memory (#3077).
pub fn refresh_modules(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let pid = ctx.shared.borrow().pid;
    if !table().contains_key(&pid) {
        return;
    }
    let main = String::from_utf8_lossy(&crate::win32::kernel32::module_path(ctx, 0)).into_owned();
    let modules = modules_of(ctx, memory, &main);
    if let Some(entry) = table().get_mut(&pid) {
        entry.info.modules = modules;
    }
}

/// This process as it is now.
pub fn describe(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Info {
    let counted = crate::win32::vmem::working_set_size(ctx, memory);
    described(ctx, memory, counted)
}

/// This process as it is now but for its memory, whose four figures are 0:
/// they are counted from every heap block, commitment and mapping it has,
/// far more work than all the rest (Shotcut asks for its modules 676
/// times as it starts, two for each plugin it loads, with 300,000 heap
/// blocks at the end: #2860). Not for the table (`put`).
pub fn describe_but_memory(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Info {
    Info { peak_working_set: 0, peak_private: 0, ..described(ctx, memory, (0, 0)) }
}

fn described(ctx: &ApiContext, memory: &mut dyn GuestMemory, (working_set, private): (u64, u64)) -> Info {
    let main = String::from_utf8_lossy(&crate::win32::kernel32::module_path(ctx, 0)).into_owned();
    let command_line = crate::win32::command_line_text(ctx, memory);
    let mut shared = ctx.shared.borrow_mut();
    let started = shared.started.elapsed().as_micros() as i64;
    let created = *shared.procs.created.get_or_insert_with(|| crate::win32::clock::now_us() - started);
    let peak = &mut shared.nt6.peak;
    peak.0 = peak.0.max(working_set);
    peak.1 = peak.1.max(private);
    let peak = *peak;
    let pid = shared.pid;
    let mut threads = vec![shared.main_thread];
    // (Also those whose handles were closed, #305.)
    for id in crate::win32::sync::live_threads(&shared.sync) {
        if !threads.contains(&id) {
            threads.push(id);
        }
    }
    threads.sort_unstable();
    let own_handles = shared.sync.objects.len() + shared.files.len();
    let windows = shared
        .gui
        .windows
        .iter()
        .filter(|w| w.parent == 0 && w.style & crate::win32::user::WS_CHILD == 0)
        .map(|w| Window { hwnd: w.hwnd, thread: w.thread, title: w.title.clone(), visible: w.visible })
        .collect();
    let token = shared.token.clone();
    let x64 = shared.x64;
    drop(shared);
    let modules = modules_of(ctx, memory, &main);
    let (parent, kernel_handles) = kobj::with(|k| (k.processes.get(&pid).map_or(0, |p| p.parent), k.handle_count(pid)));
    Info {
        pid,
        parent,
        path: main,
        command_line,
        token,
        x64,
        created,
        threads,
        handles: (own_handles + kernel_handles) as u32 + 8,
        working_set,
        private,
        peak_working_set: peak.0,
        peak_private: peak.1,
        modules,
        windows,
        exit: None,
    }
}

/// The modules loaded in `ctx`: its program first, then the core system
/// DLLs every Windows process has, the OTW system DLLs imported at start,
/// the DLLs mapped from disk, and the OTW system DLLs held at run time
/// (#3077).
fn modules_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, main: &str) -> Vec<Module> {
    let mut modules = vec![Module {
        name: main.rsplit('\\').next().unwrap_or(main).to_string(),
        path: main.to_string(),
        // Where it runs: the high base of a program mapped twice (#1470).
        base: crate::win32::vmem::images::public_base(memory, ctx.image_base),
        size: image_size(memory, ctx.image_base),
    }];
    let genuine: Vec<(String, Vec<u8>, u32, u32, bool)> = ctx
        .modules
        .borrow()
        .iter()
        .filter(|m| m.image_base != ctx.image_base && !m.going)
        .map(|m| (m.name.clone(), m.path.clone(), m.image_base, m.size, m.private))
        .collect();
    let mut push_own = |modules: &mut Vec<Module>, handle: u32, only_if_absent: bool| {
        let Some(name) = crate::win32::kernel32::process_module_name(ctx, handle) else { return };
        if modules.iter().any(|m| m.base == u64::from(handle)) {
            return;
        }
        if only_if_absent && genuine.iter().any(|(n, _, _, _, private)| !private && otw_fs::filesystem::same_name(n.rsplit(['\\', '/']).next().unwrap_or(n), name)) {
            return;
        }
        let path = String::from_utf8_lossy(&crate::win32::kernel32::module_path(ctx, handle)).into_owned();
        let size = match image_size(memory, handle) {
            0 => crate::kernel::memory::SYSTEM_IMAGE32_SIZE,
            size => size,
        };
        modules.push(Module { name: name.into(), path, base: u64::from(handle), size });
    };
    for dll in ["ntdll.dll", "kernel32.dll", "kernelbase.dll"] {
        if let Some(handle) = crate::win32::kernel32::process_module_handle(ctx, dll) {
            push_own(&mut modules, handle, true);
        }
    }
    for handle in crate::win32::modrefs::started_builtins(ctx) {
        push_own(&mut modules, handle, false);
    }
    for (name, raw_path, base, size, _) in &genuine {
        let path = if raw_path.is_empty() {
            format!("C:\\WINDOWS\\SYSTEM\\{}", name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_uppercase())
        } else {
            String::from_utf8_lossy(raw_path).into_owned()
        };
        let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
        modules.push(Module { name, path, base: u64::from(*base), size: *size });
    }
    for handle in crate::win32::modrefs::runtime_builtins(ctx) {
        push_own(&mut modules, handle, false);
    }
    modules
}

/// SizeOfImage of the image at `base` (0 when there is none).
fn image_size(memory: &mut dyn GuestMemory, base: u32) -> u32 {
    if base == 0 {
        return 0;
    }
    let pe = memory.read_u32(base + 0x3C).unwrap_or(0);
    if pe == 0 || pe > 0x1000 {
        return 0;
    }
    memory.read_u32(base + pe + 80).unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod open_tests;

#[cfg(test)]
mod times_tests;

#[cfg(test)]
mod uncounted_tests;

#[cfg(test)]
mod high_tests;

#[cfg(all(test, feature = "std"))]
mod modules_tests;
