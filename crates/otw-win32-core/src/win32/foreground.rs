//! The foreground window: the one window, of all processes, the user works
//! with. The keyboard goes to it (its thread), whichever process started
//! last.
//!
//! Each process activates its own windows (`user::activate`: its active
//! window, WM_ACTIVATE, its focus); taking the foreground as well is
//! subject to Windows' rules (`SetForegroundWindow`'s documentation). A
//! process may take it when:
//!
//! * no window has it (none ever had, the one that had it was hidden or
//!   destroyed, or its process ended),
//! * it has it already,
//! * the foreground process started it,
//! * the foreground process allowed it (`AllowSetForegroundWindow`),
//! * one of its threads shares its input with a thread of the foreground
//!   process (`AttachThreadInput`: NotepadNext brings its window forward
//!   so when a second copy hands it a file, #35),
//! * its own foreground window went (hidden, destroyed), or its parent's
//!   did, and the user has not turned to another program since
//!   ([`Foreground::left`]),
//! * a program in the console in the foreground started it, and the user
//!   has not typed or clicked since ([`Foreground::from_console`]: the
//!   console's window is the console host's, not its parent's),
//! * a process that may by having been started (the two rules above, and
//!   the one before them) started it, itself ended meanwhile or not, and
//!   the user has not typed or clicked since ([`Kernel::process_started`];
//!   an answer to OTW's own question over the foreground program is no
//!   such key or click, [`Foreground::kept`]),
//! * the user clicked one of its windows or picked it on the taskbar
//!   ([`set_by_user`]).
//!
//! A hidden window (WiX Burn's elevated engine has only a hidden message
//! window) never takes it (#135).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kobj::{self, Kernel};

/// `AllowSetForegroundWindow(ASFW_ANY)`.
pub const ASFW_ANY: u32 = u32::MAX;

/// Who has the foreground.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Foreground {
    /// Its process (0: none).
    pub pid: u32,
    /// Its window (0: none any more; the next one to be activated, of
    /// any process, takes it).
    pub hwnd: u32,
    /// The process the foreground process let take it, or `ASFW_ANY`.
    pub allowed: Option<u32>,
    /// The process whose own foreground window went (0: none): the window
    /// before it has the foreground now, but the process, or one it
    /// started (itself ended or not), may take it back with its next
    /// window. Firefox's first start shows a dialog and takes it away
    /// before its main window comes, which else stayed behind the program
    /// used before (#2516; measured, notes/launchfg2516.md). It ends when
    /// the user turns to another program ([`Kernel::user_input`],
    /// [`Kernel::set_foreground`]): Windows lets the process itself take
    /// it even then, OTW does not, so that no window comes up over the
    /// one the user types in.
    pub left: u32,
    /// The processes programs in a console started while the console's
    /// window had the foreground, the last at the end (0: none): each may
    /// take it with its window, the console closed meanwhile or not. The
    /// window is `CONHOST.EXE`'s, so what `start notepad` started was no
    /// child of the foreground process and got no keys (#2552; measured,
    /// notes/confg2552.md). It ends with the user's next key or click, in
    /// the console too, and when the user turns to another program. (Of
    /// one a console behind another program's window starts, Windows lets
    /// the window up as well; OTW does not: the user works in the other.)
    ///
    /// And the processes started by one that may take the foreground by
    /// having been started (a child of the foreground process, one of
    /// these, one that comes back), itself ended meanwhile or not
    /// ([`Kernel::process_started`]): Firefox, started from a console,
    /// starts itself again after an update and ends (#3081; measured,
    /// notes/fgpass3081.md: on Windows a process started since the user's
    /// last key or click may take the foreground, whoever started it).
    pub from_console: [u32; FROM_CONSOLE],
    /// What the program in the foreground had when OTW's own shell took
    /// the foreground over it: given back with the foreground when the
    /// shell's question over it is answered ([`Kernel::given_back`]).
    pub kept: Kept,
    /// Counts changes of process (the desktop follows them).
    pub generation: u64,
    /// The windows that had it, the one active last at the end (process,
    /// window; (0, 0) for none): the next to have it when the foreground
    /// window goes (`next_after`, #1812).
    pub recent: [(u32, u32); RECENT],
}

/// How many windows that had the foreground are remembered.
pub const RECENT: usize = 16;

/// How many processes started from the console are remembered (a browser
/// starts a dozen helpers before its window comes).
pub const FROM_CONSOLE: usize = 32;

/// The foreground program's rights while OTW's shell has the foreground
/// over it (an elevation question, a message of the shell's): the user's
/// answer is input to the question, not to another program, so it ends
/// none of them (#3081: Firefox asked for elevation to update, and
/// started again after the answer, came up without the keys).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The process that had the foreground (0: nothing is kept), and its
    /// window.
    pub pid: u32,
    pub hwnd: u32,
    /// [`Foreground::left`] and [`Foreground::from_console`] then, and
    /// what was started since.
    pub left: u32,
    pub from_console: [u32; FROM_CONSOLE],
}

/// `pid` joins `list`, the oldest going when it is full.
fn listed(list: &mut [u32; FROM_CONSOLE], pid: u32) {
    if pid != 0 && !list.contains(&pid) {
        list.rotate_left(1);
        list[FROM_CONSOLE - 1] = pid;
    }
}

/// The window that gets the foreground when the foreground window goes:
/// one of the same process (its own thread activates it at once) or of
/// another (that process is asked to, `Kind::Activate` with `HAND_ON`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Own(u32),
    Other { pid: u32, hwnd: u32 },
}

/// `Kind::Activate`'s wParam for a window handed the foreground because
/// the one that had it went: activated if it still can be, else the next
/// is asked (`hand_on`).
pub const HAND_ON: u32 = 2;

/// [`HAND_ON`] for the window that owned the one that went: it is
/// activated disabled too (`user::owner_can_take_activation`, #3080).
pub const HAND_ON_OWNER: u32 = 4;

impl Kernel {
    /// Whether process `pid` may take the foreground now (see the module's
    /// rules; the user's own choice is [`Kernel::set_foreground`]).
    pub fn may_take_foreground(&self, pid: u32) -> bool {
        let fg = self.foreground;
        if fg.pid == 0 || fg.hwnd == 0 || fg.pid == pid || !self.running(fg.pid) {
            return true;
        }
        if self.processes.get(&pid).is_some_and(|p| p.parent == fg.pid) {
            return true;
        }
        if matches!(fg.allowed, Some(allowed) if allowed == ASFW_ANY || allowed == pid) {
            return true;
        }
        self.comes_back(pid) || (pid != 0 && fg.from_console.contains(&pid)) || self.input_joined(pid, fg.pid)
    }

    /// Programs in the console whose window is process `host`'s started
    /// `pids`: they may take the foreground if that window has it, or had
    /// it until what they started before took it, the user doing nothing
    /// since (`two-after`; so the host is remembered with them,
    /// [`Foreground::from_console`]).
    pub fn started_from_console(&mut self, host: u32, pids: &[u32]) {
        let fg = &mut self.foreground;
        if host == 0 || (fg.pid != host && !fg.from_console.contains(&host)) {
            return;
        }
        for &pid in core::iter::once(&host).chain(pids) {
            listed(&mut fg.from_console, pid);
        }
    }

    /// Process `parent` started `child`: if `parent` may take the
    /// foreground by having been started (it descends from the foreground
    /// process, is one of [`Foreground::from_console`] or comes back),
    /// `child` may too, `parent` ended meanwhile or not, until the user's
    /// next key or click. With OTW's own question over the foreground
    /// program it is that program's rights that count and grow
    /// ([`Foreground::kept`]).
    pub fn process_started(&mut self, parent: u32, child: u32) {
        let fg = self.foreground;
        let asked = fg.pid == 0 && fg.kept.pid != 0;
        let (over, list) = if asked { (fg.kept.pid, fg.kept.from_console) } else { (fg.pid, fg.from_console) };
        // (The foreground process's own child may anyway.)
        if over == 0 || parent == 0 || parent == over || !self.running(over) {
            return;
        }
        let left = if asked { fg.kept.left } else { fg.left };
        // (Or `parent` started the one whose window went, and starts
        // another: LibreOffice's launcher starts it a second time when it
        // set itself up, its first window gone meanwhile.)
        let may = list.contains(&parent) || descends(self, parent, over) || (left != 0 && (descends(self, parent, left) || descends(self, left, parent)));
        if may {
            listed(if asked { &mut self.foreground.kept.from_console } else { &mut self.foreground.from_console }, child);
        }
    }

    /// OTW's shell gives the foreground back to `hwnd` of `pid`, which had
    /// it when the shell's question came up over it: with what the
    /// program had then ([`Foreground::kept`]), if it is that window and
    /// the user gave no program a key or a click meanwhile. (Not after
    /// Task Manager or another window of the shell's whose closing hands
    /// the foreground on, `shell_window_gone`: that is turning to another
    /// program. The desktop gives back the same way after the folder
    /// window over the program closed, which it does not tell from a
    /// question. The elevation question takes no foreground at all.)
    pub fn given_back(&mut self, pid: u32, hwnd: u32) {
        let kept = self.foreground.kept;
        self.set_foreground(pid, hwnd);
        if pid != 0 && (kept.pid, kept.hwnd) == (pid, hwnd) {
            self.foreground.left = kept.left;
            self.foreground.from_console = kept.from_console;
        }
    }

    /// Whether `pid`'s own foreground window went, or that of the process
    /// that started it (see [`Foreground::left`]).
    fn comes_back(&self, pid: u32) -> bool {
        let left = self.foreground.left;
        left != 0 && (pid == left || self.processes.get(&pid).is_some_and(|p| p.parent == left))
    }

    /// The user pressed a key or a button for a window of `pid`: another
    /// process whose foreground window went may no longer take the
    /// foreground back, nor may what a console started take it.
    pub fn user_input(&mut self, pid: u32) {
        self.foreground.from_console = [0; FROM_CONSOLE];
        self.foreground.kept = Kept::default();
        if self.foreground.left != pid {
            self.foreground.left = 0;
        }
    }

    /// Whether a thread of `pid` and one of `other` share their input
    /// (`AttachThreadInput`; one input queue, so the foreground one for
    /// both). Threads that ended share nothing.
    fn input_joined(&self, pid: u32, other: u32) -> bool {
        let of = |thread| crate::win32::tid::process_of(thread);
        self.input_attached.iter().any(|&(a, b)| {
            let (a, b) = (of(a), of(b));
            (a == Some(pid) && b == Some(other)) || (a == Some(other) && b == Some(pid))
        })
    }

    /// `AttachThreadInput(attach, to, on)`: whether it did. Both threads
    /// must be live and differ.
    pub fn attach_input(&mut self, attach: u32, to: u32, on: bool) -> bool {
        let live = |thread| crate::win32::tid::process_of(thread).is_some();
        if attach == to || !live(attach) || !live(to) {
            return false;
        }
        let joined = |&(a, b): &(u32, u32)| (a, b) == (attach, to);
        if on {
            if !self.input_attached.iter().any(joined) {
                self.input_attached.push((attach, to));
            }
            true
        } else {
            let before = self.input_attached.len();
            self.input_attached.retain(|pair| !joined(pair));
            self.input_attached.len() != before
        }
    }

    /// Process `pid` asks for the foreground for its visible top-level
    /// window `hwnd`: whether it has it now.
    pub fn take_foreground(&mut self, pid: u32, hwnd: u32) -> bool {
        if !self.may_take_foreground(pid) {
            return false;
        }
        // (The window before it, handed the foreground, takes it here: the
        // process that left it may still come back.)
        let left = if self.comes_back(pid) { 0 } else { self.foreground.left };
        // (No act of the user's: what the console started keeps its right.)
        let from_console = self.foreground.from_console;
        self.set_foreground(pid, hwnd);
        self.foreground.left = left;
        self.foreground.from_console = from_console;
        true
    }

    /// The foreground goes to `hwnd` of `pid` (the user chose it; 0, 0:
    /// the desktop or OTW's own shell).
    pub fn set_foreground(&mut self, pid: u32, hwnd: u32) {
        let fg = &mut self.foreground;
        // (No key pressed since, for GetAsyncKeyState, #2088.)
        if (fg.pid, fg.hwnd) != (pid, hwnd) {
            crate::win32::keystate::held::foreground_changed();
        }
        if fg.pid != pid {
            fg.generation += 1;
            fg.allowed = None;
        }
        // (The shell takes it over a program: what that one had is kept
        // for `given_back`, until a program has the foreground again.)
        fg.kept = match (pid, fg.pid) {
            (0, 0) => fg.kept,
            (0, _) if fg.hwnd != 0 => Kept { pid: fg.pid, hwnd: fg.hwnd, left: fg.left, from_console: fg.from_console },
            _ => Kept::default(),
        };
        fg.pid = pid;
        fg.hwnd = hwnd;
        fg.left = 0;
        fg.from_console = [0; FROM_CONSOLE];
        if hwnd != 0 {
            remember(&mut fg.recent, pid, hwnd);
        }
        // Its program comes to the front of the desktop's Z order (#1846).
        self.stack.raise(pid);
    }

    /// The windows that had the foreground, the last first, of processes
    /// that still run (and `me`'s, whatever the kernel knows of it), but
    /// `hwnd`.
    pub fn recent_but(&self, me: u32, hwnd: u32) -> Vec<(u32, u32)> {
        self.foreground.recent.iter().rev().copied().filter(|&(pid, h)| h != 0 && h != hwnd && (pid == me || self.running(pid))).collect()
    }

    /// The foreground window (`pid`'s `hwnd`, or any of `pid`'s when its
    /// process ends: `hwnd` 0) went with the foreground: the window that
    /// had it before and still is there gets it, as on Windows (measured,
    /// sendmsg.c `after`): asked of its process to activate (`HAND_ON`).
    /// Whether one was asked.
    pub fn hand_on(&mut self, pid: u32, hwnd: u32) -> bool {
        let gone = |&(p, h): &(u32, u32)| p == pid && (hwnd == 0 || h == hwnd);
        for entry in self.foreground.recent.iter_mut() {
            if gone(entry) {
                *entry = (0, 0);
            }
        }
        let next = self
            .foreground
            .recent
            .iter()
            .rev()
            .copied()
            .find(|&(p, h)| h != 0 && (p != pid || hwnd != 0) && self.running(p))
            .or_else(|| {
                self.desktop_order()
                    .into_iter()
                    .find(|&(p, e)| (p != pid || hwnd != 0) && e.hwnd != hwnd && e.activatable && e.activated && !e.minimized)
                    .map(|(p, e)| (p, e.hwnd))
            });
        let Some((target, window)) = next else {
            return false;
        };
        crate::win32::xmsg::queue_activate(self, target, window, HAND_ON);
        true
    }

    /// Process `pid`'s `hwnd` was asked to take the foreground ([`HAND_ON`])
    /// and cannot now (hidden, disabled or minimized meanwhile): the window
    /// that had it before that one is asked, as Windows passes such a
    /// window over (notes/sendmsg-1812.md: history-before-*). It stays
    /// remembered where it was: enabled or shown again, it is the next to
    /// have the foreground when the window that got it instead goes
    /// (#3080: Firefox's window, disabled when asked, was forgotten, and
    /// the console's closing brought an older program's window up). With
    /// none before it, the top window in the desktop's Z order that was
    /// active once and is not one of those remembered. Whether one was
    /// asked.
    pub fn hand_past(&mut self, pid: u32, hwnd: u32) -> bool {
        let recent = self.foreground.recent;
        let at = recent.iter().position(|&entry| entry == (pid, hwnd)).unwrap_or(RECENT);
        let next = recent[..at].iter().rev().copied().find(|&(p, h)| h != 0 && (p, h) != (pid, hwnd) && self.running(p)).or_else(|| {
            self.desktop_order()
                .into_iter()
                .find(|&(p, e)| e.hwnd != hwnd && e.activatable && e.activated && !e.minimized && !recent.contains(&(p, e.hwnd)))
                .map(|(p, e)| (p, e.hwnd))
        });
        let Some((target, window)) = next else {
            return false;
        };
        crate::win32::xmsg::queue_activate(self, target, window, HAND_ON);
        true
    }

    /// `hwnd` of `pid` was hidden or destroyed: if it was the foreground
    /// window, no window has the foreground until the next one is
    /// activated, and `pid` may take it back (`Foreground::left`).
    pub fn foreground_window_gone(&mut self, pid: u32, hwnd: u32) -> bool {
        let was = self.foreground_window_minimized(pid, hwnd);
        if was {
            self.foreground.left = pid;
        }
        was
    }

    /// [`Kernel::foreground_window_gone`] for a window minimized: the
    /// user put it away, so `pid` may not take the foreground back.
    pub fn foreground_window_minimized(&mut self, pid: u32, hwnd: u32) -> bool {
        for entry in self.foreground.recent.iter_mut() {
            if *entry == (pid, hwnd) {
                *entry = (0, 0);
            }
        }
        let was = self.foreground.pid == pid && self.foreground.hwnd == hwnd;
        if was {
            self.foreground.hwnd = 0;
        }
        was
    }

    /// `GetForegroundWindow`: the foreground window, of whichever process
    /// (0: none, when the desktop or OTW's own shell has the foreground,
    /// or the window that had it went).
    pub fn foreground_window(&self) -> u32 {
        let fg = self.foreground;
        if fg.pid != 0 && !self.running(fg.pid) {
            return 0;
        }
        fg.hwnd
    }

    /// `SetForegroundWindow` by process `pid` of window `hwnd` of process
    /// `owner` (another one): as far as the rules let `pid` take the
    /// foreground, it goes to `owner` (whose thread then activates the
    /// window). Whether it did.
    pub fn give_foreground(&mut self, pid: u32, owner: u32, hwnd: u32) -> bool {
        if !self.may_take_foreground(pid) {
            return false;
        }
        self.set_foreground(owner, hwnd);
        true
    }

    /// The user acted on one of `pid`'s notification-area icons: as
    /// Windows' shell does before it sends the icon's callback message,
    /// the shell lets `pid` take the foreground, so the menu it shows
    /// for the icon comes up in front and goes when clicked away
    /// (#556). Until the foreground changes.
    pub fn shell_allows(&mut self, pid: u32) {
        self.foreground.allowed = Some(pid);
    }

    /// `AllowSetForegroundWindow(target)` by `pid`: only a process that
    /// could take the foreground itself may hand it on.
    pub fn allow_foreground(&mut self, pid: u32, target: u32) -> bool {
        if !self.may_take_foreground(pid) {
            return false;
        }
        if self.foreground.pid == pid {
            self.foreground.allowed = Some(target);
        }
        true
    }
}

/// Who has the foreground now.
pub fn current() -> Foreground {
    kobj::with(|k| k.foreground)
}

/// See [`Kernel::started_from_console`].
pub fn started_from_console(host: u32, pid: u32) {
    kobj::with(|k| k.started_from_console(host, &[pid]));
}

/// The console of `programs` got its window, process `host`'s: what ran in
/// it before, and what those started, came from it as well (a program's
/// console comes up after the program started: `cmd /c start notepad`).
pub fn console_shown(host: u32, programs: &[u32]) {
    kobj::with(|k| {
        let mut pids = programs.to_vec();
        pids.extend(k.processes.iter().filter(|(_, p)| p.exit.is_none() && programs.contains(&p.parent)).map(|(&pid, _)| pid));
        k.started_from_console(host, &pids);
    });
}

/// See [`Kernel::take_foreground`].
pub fn take(pid: u32, hwnd: u32) -> bool {
    let (before, taken) = kobj::with(|k| (k.foreground, k.take_foreground(pid, hwnd)));
    if std::env::var_os("OTW_TRACE_INPUT").is_some() && (before.pid, before.hwnd) != (pid, hwnd) {
        let verdict = if taken { "takes it" } else { "may not take it" };
        eprintln!("[input] foreground {:#x} (process {:#x}): window {hwnd:#x} of process {pid:#x} {verdict}", before.hwnd, before.pid);
    }
    taken
}

/// See [`Kernel::set_foreground`].
pub fn set_by_user(pid: u32, hwnd: u32) {
    // A test's process must be one the kernel knows and runs (as its
    // default context's is): a pid a test made up counts as ended, and
    // the next window the test shows takes the foreground from it (#874).
    // (Each test has a foreground of its own: `kobj::TEST_FOREGROUND`.)
    #[cfg(test)]
    assert!(pid == 0 || kobj::with(|k| k.processes.contains_key(&pid)), "process {pid:#x} is not one the kernel knows: any window shown takes the foreground from it (#874)");
    kobj::with(|k| k.set_foreground(pid, hwnd));
}

/// See [`Kernel::given_back`].
pub fn given_back(pid: u32, hwnd: u32) {
    kobj::with(|k| k.given_back(pid, hwnd));
}

/// See [`Kernel::process_started`].
pub fn process_started(parent: u32, child: u32) {
    kobj::with(|k| k.process_started(parent, child));
}

/// See [`Kernel::shell_allows`].
pub fn shell_allows(pid: u32) {
    kobj::with(|k| k.shell_allows(pid));
}

/// See [`Kernel::foreground_window_gone`]: whether it had the
/// foreground.
pub fn window_gone(pid: u32, hwnd: u32) -> bool {
    kobj::with(|k| k.foreground_window_gone(pid, hwnd))
}

/// See [`Kernel::foreground_window_minimized`]: whether it had the
/// foreground.
pub fn window_minimized(pid: u32, hwnd: u32) -> bool {
    kobj::with(|k| k.foreground_window_minimized(pid, hwnd))
}

/// The desktop gives `pid` this input of the user's: a press is
/// [`Kernel::user_input`].
pub fn input_given(pid: u32, event: &crate::win32::RawInput) {
    use crate::win32::RawInput;
    if matches!(event, RawInput::Key { down: true, .. } | RawInput::Button { down: true, .. } | RawInput::Wheel { .. }) {
        kobj::with(|k| k.user_input(pid));
    }
}

/// A window of OTW's own shell that had the keyboard (Task Manager, the
/// screenshot markup, the picture viewer: windows of their own processes
/// on Windows, the foreground one while in use) closed, and none of the
/// shell's takes it: as when any foreground window is destroyed (measured,
/// sendmsg.c `after`, notes/sendmsg-1812.md), the window that had the
/// foreground before it and still can have it gets it, of whichever
/// program (its process asked, `HAND_ON`: one hidden, disabled or
/// minimized meanwhile hands on to the one before, #2058). Nothing when a
/// program took the foreground meanwhile. Whether one was asked.
pub fn shell_window_gone() -> bool {
    kobj::with(|k| k.foreground.pid == 0 && k.hand_on(0, 0))
}

/// `(pid, hwnd)` had the foreground just now: the last of `recent`.
fn remember(recent: &mut [(u32, u32); RECENT], pid: u32, hwnd: u32) {
    let mut kept: Vec<(u32, u32)> = recent.iter().copied().filter(|&e| e != (0, 0) && e != (pid, hwnd)).collect();
    kept.push((pid, hwnd));
    let from = kept.len().saturating_sub(RECENT);
    *recent = [(0, 0); RECENT];
    for (slot, entry) in recent.iter_mut().zip(&kept[from..]) {
        *slot = *entry;
    }
}

/// Which window becomes the active one when process `pid`'s active window
/// `hwnd` (owned by `owner`) is hidden or destroyed, `foreground`: it had
/// the foreground. As Windows does it (measured, scripts/windows-oracle/
/// sendmsg.c's `after` round, notes/after1812.md): the window active last
/// before it that still can be (on show, enabled, not minimized), of
/// whichever process, an owned popup's owner no more than any other;
/// another process's only when it had the foreground (else its own active
/// window is all that changes). With none of those remembered, the window
/// on top that can be (`other_window`), as before.
pub fn next_after(gui: &crate::win32::GuiState, pid: u32, hwnd: u32, owner: u32, foreground: bool) -> Option<Next> {
    let recent = kobj::with(|k| k.recent_but(pid, hwnd));
    for (p, h) in recent {
        if p == pid {
            // (Its owner disabled too: `user::owner_can_take_activation`.)
            let can = |w: &crate::win32::GuestWindow| if h == owner { crate::win32::user::owner_can_take_activation(w, hwnd) } else { crate::win32::user::can_take_activation(w, hwnd) };
            if gui.window(h).is_some_and(|w| can(w) && !w.minimized) {
                return Some(Next::Own(h));
            }
        } else if foreground {
            return Some(Next::Other { pid: p, hwnd: h });
        }
    }
    // (Of another program, when it had the foreground: the top window in
    // the desktop's Z order that was active once, #1846.)
    crate::win32::user::other_window(gui, hwnd, owner)
        .map(Next::Own)
        .or_else(|| foreground.then(|| crate::win32::zorder::top_activated_but(pid)).flatten().map(|(pid, hwnd)| Next::Other { pid, hwnd }))
}

/// `Kind::Activate`'s wParam for a process asked to activate its top
/// window in Z order that can be (the window above it was minimized,
/// #1832); with none, the next process is asked (`hand_on`).
pub const HAND_ON_TOP: u32 = 3;

/// This process was asked to activate its top window (`HAND_ON_TOP`) and
/// has none that can be: as Windows gives the activation to the next
/// window in Z order (notes/sendmsg-1812.md: other-minimize), the next
/// program in the desktop's Z order with a window that can be is asked in
/// turn (#1861), this one's windows told first (so none asks it again);
/// a program the desktop's order does not know: the one that had the
/// foreground before. None: the desktop has it.
pub fn hand_on_below(shared: &mut crate::win32::SharedState) {
    crate::win32::zorder::publish_state(shared);
    let me = shared.pid;
    let next = crate::win32::zorder::next_below(me, 0).or_else(|| kobj::with(|k| k.recent_but(me, 0).into_iter().find(|&(p, _)| p != me && !k.stack.knows(p))));
    if let Some((pid, hwnd)) = next {
        kobj::with(|k| crate::win32::xmsg::queue_activate(k, pid, hwnd, HAND_ON_TOP));
    }
}

/// The window this process's top-level windows (`gui.windows`, bottom to
/// top) have on top in Z order that can be activated in place of `hwnd`:
/// on show, enabled, not minimized, not owned by `hwnd` (minimized with
/// it), never-activated ones too.
pub fn top_that_can_take(gui: &crate::win32::GuiState, hwnd: u32) -> Option<u32> {
    gui.windows.iter().rev().find(|w| crate::win32::user::can_take_activation(w, hwnd) && !w.minimized && (hwnd == 0 || w.owner != hwnd)).map(|w| w.hwnd)
}

/// Which window becomes the active one when process `pid`'s active window
/// `hwnd` (owned by `owner`) is minimized, `foreground`: it had the
/// foreground. As Windows does it (measured, sendmsg.c's `after` round,
/// notes/sendmsg-1812.md: owned-minimize, history-z-minimize,
/// other-minimize): the next window in Z order that can be activated, an
/// owned window's owner first, windows never activated too; not the order
/// windows were active in. A program's windows are together in the
/// desktop's Z order (`zorder`: the desktop draws a program as a whole),
/// so this process's come first; below them (when this one had the
/// foreground) the next window in the desktop's Z order that can be, of
/// another program, whose process activates its top window (`HAND_ON_TOP`,
/// #1846). A program the desktop's order does not know yet: the one that
/// had the foreground before. None: nothing is left, the desktop has it.
pub fn next_on_minimize(gui: &crate::win32::GuiState, pid: u32, hwnd: u32, owner: u32, foreground: bool) -> Option<Next> {
    if owner != 0 {
        let top = gui.top_level_for(owner).unwrap_or(owner);
        if gui.window(top).is_some_and(|w| crate::win32::user::can_take_activation(w, hwnd) && !w.minimized) {
            return Some(Next::Own(top));
        }
    }
    if let Some(next) = top_that_can_take(gui, hwnd) {
        return Some(Next::Own(next));
    }
    if !foreground {
        return None;
    }
    if let Some((pid, hwnd)) = crate::win32::zorder::next_below(pid, hwnd) {
        return Some(Next::Other { pid, hwnd });
    }
    let recent: Vec<(u32, u32)> = kobj::with(|k| k.recent_but(pid, hwnd).into_iter().filter(|&(p, _)| p != pid && !k.stack.knows(p)).collect());
    recent.first().map(|&(pid, hwnd)| Next::Other { pid, hwnd })
}

/// Which program gets the keyboard, of the programs on the desktop
/// (back to front: each one's process and whether it shows a top-level
/// window): the foreground process if it shows a window; else the front
/// one that shows a window (a process started later with none, such as
/// WiX Burn's elevated engine or Firefox's content processes, never takes
/// the keys); else the front one.
pub fn keyboard_program(programs: &[(u32, bool)], fg: Foreground) -> Option<usize> {
    if fg.pid != 0 {
        if let Some(index) = programs.iter().rposition(|&(pid, shows)| pid == fg.pid && shows) {
            return Some(index);
        }
    }
    programs.iter().rposition(|&(_, shows)| shows).or_else(|| programs.len().checked_sub(1))
}

/// The processes `pid` descends from, the nearest first, as far as the
/// kernel still knows them.
pub fn ancestors(k: &Kernel, pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut at = pid;
    for _ in 0..16 {
        match k.processes.get(&at) {
            Some(process) if process.parent != 0 && process.parent != at && !found.contains(&process.parent) => at = process.parent,
            _ => break,
        }
        found.push(at);
    }
    found
}

/// Whether `pid`, a process started by `ancestor` or one of its children,
/// or `ancestor` itself.
pub fn descends(k: &Kernel, pid: u32, ancestor: u32) -> bool {
    let mut at = pid;
    for _ in 0..64 {
        if at == ancestor {
            return true;
        }
        match k.processes.get(&at) {
            Some(process) if process.parent != at => at = process.parent,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A kernel with the user interface 0x100 (started by the shell) and
    /// the processes it started: 0x200 (an elevated engine) and 0x300 (a
    /// helper of 0x200); 0x400 was started by nobody running here.
    fn kernel() -> Kernel {
        let mut k = Kernel::default();
        for (pid, parent) in [(0x100, 0), (0x200, 0x100), (0x300, 0x200), (0x400, 0)] {
            k.processes.insert(pid, kobj::Process { parent, ..kobj::Process::default() });
        }
        k
    }

    /// #1812: the windows that had the foreground, the last first: one
    /// that has it again moves to the end, a hidden or destroyed one is
    /// forgotten, the oldest go past `RECENT`, ended processes' are passed
    /// over.
    #[test]
    fn the_windows_that_had_the_foreground_are_remembered_last_first() {
        let mut k = kernel();
        for (pid, hwnd) in [(0x100, 0x1010), (0x200, 0x2010), (0x100, 0x1020), (0x100, 0x1010)] {
            k.set_foreground(pid, hwnd);
        }
        assert_eq!(k.recent_but(0x100, 0x1010), [(0x100, 0x1020), (0x200, 0x2010)]);
        assert!(k.foreground_window_gone(0x100, 0x1010), "it had the foreground");
        assert!(!k.foreground_window_gone(0x100, 0x1020));
        assert_eq!(k.recent_but(0x100, 0), [(0x200, 0x2010)]);
        k.processes.get_mut(&0x200).unwrap().exit = Some(0);
        assert_eq!(k.recent_but(0x100, 0), []);
        for hwnd in 0..RECENT as u32 + 4 {
            k.set_foreground(0x100, 0x5000 + hwnd);
        }
        let kept = k.recent_but(0x100, 0);
        assert_eq!(kept.len(), RECENT);
        assert_eq!(kept[0], (0x100, 0x5000 + RECENT as u32 + 3));
    }

    #[test]
    fn the_first_window_shown_takes_the_foreground_and_keeps_it_from_unrelated_processes() {
        let mut k = kernel();
        assert!(k.take_foreground(0x100, 0x1010));
        assert_eq!((k.foreground.pid, k.foreground.hwnd), (0x100, 0x1010));
        // Another of its windows (a dialog): still its own.
        assert!(k.take_foreground(0x100, 0x1020));
        // A process it did not start may not.
        assert!(!k.take_foreground(0x400, 0x4010));
        assert!(!k.take_foreground(0x300, 0x3010), "a grandchild is not started by the foreground process");
        assert_eq!(k.foreground.pid, 0x100);
    }

    #[test]
    fn a_process_the_foreground_process_started_may_take_it() {
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        let generation = k.foreground.generation;
        assert!(k.take_foreground(0x200, 0x2010));
        assert_eq!(k.foreground.pid, 0x200);
        assert_eq!(k.foreground.generation, generation + 1);
        // And the parent, no longer the foreground, may not take it back
        // on its own (the user can: set_foreground).
        assert!(!k.take_foreground(0x100, 0x1010));
        k.set_foreground(0x100, 0x1010);
        assert_eq!(k.foreground.pid, 0x100);
    }

    #[test]
    fn allow_set_foreground_window_lets_a_named_process_or_any_take_it() {
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        // A background process cannot hand on what it does not have.
        assert!(!k.allow_foreground(0x400, ASFW_ANY));
        assert!(k.allow_foreground(0x100, 0x300));
        assert!(!k.take_foreground(0x400, 0x4010));
        assert!(k.take_foreground(0x300, 0x3010));
        // The permission went with the change.
        assert_eq!(k.foreground.allowed, None);
        k.set_foreground(0x100, 0x1010);
        assert!(k.allow_foreground(0x100, ASFW_ANY));
        assert!(k.take_foreground(0x400, 0x4010));
    }

    #[test]
    fn a_hidden_or_destroyed_foreground_window_or_an_ended_process_frees_it() {
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        // Another process's window that is not the foreground one: no change.
        k.foreground_window_gone(0x100, 0x1020);
        assert!(!k.may_take_foreground(0x400));
        k.foreground_window_gone(0x100, 0x1010);
        assert!(k.take_foreground(0x400, 0x4010));
        k.processes.get_mut(&0x400).unwrap().exit = Some(0);
        assert!(k.take_foreground(0x300, 0x3010));
    }

    /// #2516 (measured, notes/launchfg2516.md): 0x100's dialog had the
    /// foreground and went, and 0x400's window got it back.
    fn dialog_gone() -> Kernel {
        let mut k = kernel();
        k.set_foreground(0x400, 0x4010);
        k.set_foreground(0, 0);
        assert!(k.take_foreground(0x100, 0x1010));
        assert!(k.foreground_window_gone(0x100, 0x1010));
        assert!(k.take_foreground(0x400, 0x4010), "handed on (`HAND_ON`)");
        k
    }

    /// `first`, `child`, `child-parent-gone`: the process may take it back,
    /// or one it started; nobody else, and once.
    #[test]
    fn a_process_whose_foreground_window_went_may_take_it_back_with_its_next_window() {
        let mut k = dialog_gone();
        assert!(!k.take_foreground(0x300, 0x3010), "not a grandchild");
        assert!(k.take_foreground(0x100, 0x1020));
        // `twice`: the user goes back to the other program.
        k.set_foreground(0x400, 0x4010);
        assert!(!k.take_foreground(0x100, 0x1030));
        let mut k = dialog_gone();
        k.processes.get_mut(&0x100).unwrap().exit = Some(0);
        assert!(k.take_foreground(0x200, 0x2010), "its child, itself ended");
        k.set_foreground(0x400, 0x4010);
        assert!(!k.take_foreground(0x200, 0x2020));
    }

    /// `child-key-in-x-after`; and the process itself, which Windows lets
    /// (`key-in-x-after-d`, `s-clicked-after-d`): not over what the user
    /// works in. Input for the process itself takes nothing from it.
    #[test]
    fn a_process_whose_foreground_window_went_may_not_take_it_from_a_program_the_user_works_in() {
        let mut k = dialog_gone();
        k.user_input(0x100);
        assert!(k.may_take_foreground(0x100) && k.may_take_foreground(0x200));
        k.user_input(0x400);
        assert!(!k.may_take_foreground(0x100) && !k.may_take_foreground(0x200));
        // The user clicked another program, or opened a window of the
        // shell's and then went back.
        for turned_to in [(0x300, 0x3010), (0, 0)] {
            let mut k = dialog_gone();
            k.set_foreground(turned_to.0, turned_to.1);
            assert!(k.take_foreground(0x400, 0x4010) == (turned_to.0 == 0));
            assert!(!k.may_take_foreground(0x100));
        }
        // `gone-in-background`: its window went without the foreground.
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        k.set_foreground(0x400, 0x4010);
        assert!(!k.foreground_window_gone(0x100, 0x1010));
        assert!(!k.may_take_foreground(0x100));
        // Minimized: the user put it away.
        k.set_foreground(0x100, 0x1010);
        assert!(k.foreground_window_minimized(0x100, 0x1010));
        assert!(k.take_foreground(0x400, 0x4010));
        assert!(!k.may_take_foreground(0x100));
    }

    /// Only presses are the user working in a program: a key let go or
    /// the pointer moved over it is not.
    #[test]
    fn a_press_for_another_program_ends_the_right_to_come_back() {
        use crate::win32::RawInput;
        let key = |down| RawInput::Key { vk: 0x4B, down, ch: None, origin: None, given: None };
        let button = |down| RawInput::Button { x: 1, y: 1, button: 0, down };
        let wheel = RawInput::Wheel { x: 1, y: 1, delta: 120, horizontal: false };
        for (event, ends) in [(key(false), false), (button(false), false), (RawInput::Move { x: 1, y: 1 }, false), (key(true), true), (button(true), true), (wheel, true)] {
            kobj::with(|k| k.foreground.left = 0x100);
            input_given(0x400, &event);
            assert_eq!(current().left == 0, ends, "{event:?}");
        }
    }

    #[test]
    fn get_foreground_window_answers_for_the_system_not_the_caller() {
        let mut k = kernel();
        // Nothing has it yet.
        assert_eq!(k.foreground_window(), 0);
        k.set_foreground(0x100, 0x1010);
        // Whichever process asks: 0x400's own window is not the answer.
        assert_eq!(k.foreground_window(), 0x1010);
        // The shell (the desktop) took it: no window.
        k.set_foreground(0, 0);
        assert_eq!(k.foreground_window(), 0);
        // Its window went, or its process ended.
        k.set_foreground(0x100, 0x1010);
        k.foreground_window_gone(0x100, 0x1010);
        assert_eq!(k.foreground_window(), 0);
        k.set_foreground(0x400, 0x4010);
        k.processes.get_mut(&0x400).unwrap().exit = Some(0);
        assert_eq!(k.foreground_window(), 0);
    }

    #[test]
    fn set_foreground_window_of_another_process_follows_the_callers_rights() {
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        // A background process cannot hand it to anyone.
        assert!(!k.give_foreground(0x400, 0x200, 0x2010));
        assert_eq!(k.foreground_window(), 0x1010);
        // The foreground process can: another process's window (Firefox's
        // second start brings the first one's window up so).
        assert!(k.give_foreground(0x100, 0x400, 0x4010));
        assert_eq!((k.foreground.pid, k.foreground_window()), (0x400, 0x4010));
    }

    #[test]
    fn a_program_whose_tray_icon_the_user_clicked_may_take_the_foreground() {
        let mut k = kernel();
        k.set_foreground(0x100, 0x1010);
        assert!(!k.may_take_foreground(0x400));
        k.shell_allows(0x400);
        // Its SetForegroundWindow (before TrackPopupMenu) succeeds.
        assert!(k.take_foreground(0x400, 0x4010));
        assert_eq!(k.foreground.pid, 0x400);
        // Once: the foreground moved, the right went with it.
        k.set_foreground(0x100, 0x1010);
        assert!(!k.may_take_foreground(0x400));
    }

    #[test]
    fn the_keyboard_goes_to_the_foreground_program_not_the_one_started_last() {
        let fg = |pid| Foreground { pid, hwnd: 0x1010, ..Default::default() };
        // The user interface (0x100) in front of another program, and its
        // elevated engine (0x200) started later, with no window on show.
        let programs = [(0x400, true), (0x100, true), (0x200, false)];
        assert_eq!(keyboard_program(&programs, fg(0x100)), Some(1));
        // Even if the engine showed a window it was not let make the
        // foreground one, the keys stay with the foreground program.
        let programs = [(0x400, true), (0x100, true), (0x200, true)];
        assert_eq!(keyboard_program(&programs, fg(0x100)), Some(1));
        assert_eq!(keyboard_program(&programs, fg(0x400)), Some(0));
        // No foreground (the user clicked the desktop), or one that shows
        // nothing any more: the front program with a window.
        assert_eq!(keyboard_program(&programs, fg(0)), Some(2));
        let programs = [(0x400, true), (0x100, false), (0x200, false)];
        assert_eq!(keyboard_program(&programs, fg(0x100)), Some(0));
        // No window anywhere: the front one.
        assert_eq!(keyboard_program(&[(0x100, false), (0x200, false)], fg(0)), Some(1));
        assert_eq!(keyboard_program(&[], fg(0)), None);
    }

    #[test]
    fn a_thread_attached_to_the_foreground_threads_input_may_take_it() {
        let mut k = kernel();
        let front = crate::win32::tid::new_thread(0x100);
        let back = crate::win32::tid::new_thread(0x400);
        k.set_foreground(0x100, 0x1010);
        assert!(!k.take_foreground(0x400, 0x4010));
        // NotepadNext: AttachThreadInput(the foreground window's thread,
        // its own thread, TRUE), SetForegroundWindow, then detach.
        assert!(k.attach_input(front, back, true));
        assert!(k.take_foreground(0x400, 0x4010));
        assert_eq!(k.foreground.pid, 0x400);
        assert!(k.attach_input(front, back, false));
        assert!(!k.attach_input(front, back, false), "not attached any more");
        k.set_foreground(0x100, 0x1010);
        assert!(!k.take_foreground(0x400, 0x4010));
        // Itself, or a thread that ended: refused.
        assert!(!k.attach_input(back, back, true));
        assert!(k.attach_input(back, front, true));
        crate::win32::tid::thread_ended(back);
        assert!(!k.take_foreground(0x400, 0x4010));
        assert!(!k.attach_input(front, back, true));
    }

    #[test]
    fn descends_follows_parents() {
        let k = kernel();
        assert!(descends(&k, 0x300, 0x100));
        assert!(descends(&k, 0x200, 0x200));
        assert!(!descends(&k, 0x100, 0x200));
        assert!(!descends(&k, 0x400, 0x100));
    }

    /// #1096: two tests running side by side, each with a default
    /// context, each show a window that takes the foreground. Each keeps
    /// its own: one test's window does not take the foreground from the
    /// other's, nor is it refused because the other has it.
    #[test]
    fn parallel_tests_each_have_a_foreground_of_their_own() {
        let taken = std::sync::Barrier::new(2);
        let run = |hwnd: u32| {
            let ctx = crate::win32::ApiContext::default();
            let pid = ctx.shared.borrow().pid;
            let took = take(pid, hwnd);
            taken.wait();
            assert!(took, "window {hwnd:#x} may not take the foreground");
            assert_eq!(kobj::with(|k| k.foreground_window()), hwnd, "the other test's window took the foreground");
        };
        ::std::thread::scope(|scope| {
            let first = scope.spawn(|| run(0x1010));
            let second = scope.spawn(|| run(0x2020));
            let (first, second) = (first.join(), second.join());
            if let Err(panic) = first.and(second) {
                ::std::panic::resume_unwind(panic);
            }
        });
    }
}
