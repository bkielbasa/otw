//! The parameters SystemParametersInfo keeps (`KeptParameters`: the
//! nonclient metrics and the frame sizes they give, the work area, the
//! wheel's scroll lines) are the session's, as on Windows (#1583): a SET in
//! any process is what every process's GET answers from then on, a process
//! started later starts with them, and each process's windows take new
//! frame sizes when it next looks for messages.
//!
//! A thread of another process asleep in GetMessage or
//! MsgWaitForMultipleObjects is woken for what its windows are owed (new
//! frame sizes; the work area app bars left, for its maximised ones), and
//! its wait ends (#2374): on Windows the placing messages are sent, and
//! GetQueueStatus there has QS_SENDMESSAGE right after the SET, with no
//! SPIF_SENDCHANGE too (`testdata/ncm1583-windows.txt`, "ncm changed
//! fWinIni=0": queue=0x6A006A). For the other parameters nothing is owed
//! to a process asleep: its next call reads them. (WM_SETTINGCHANGE goes
//! by `xmsg::deliver_to`, which wakes.)
//!
//! One store for every process (a lock held only to copy in and out; the
//! bare-metal kernel and the headless runner run every process against
//! this crate's one copy of it, as `access`'s settings are), written by
//! `keep` alone. Each process has its own copy in `gui.ext`, which its
//! readers (`work_area`, `wheel_scroll_lines`, `nonclient_metrics`,
//! `frame_metrics`) read: brought up to the session's at each USER32 call
//! (`follow_session`, one atomic load when nothing changed). Unit tests'
//! processes share their test thread's store.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, PoisonError,
};

use super::*;

/// The session's parameters and how many SETs made them.
static SESSION: Mutex<Option<KeptParameters>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// Each unit test's session (they run side by side).
    static TEST_SESSION: core::cell::RefCell<(u64, Option<KeptParameters>)> = const { core::cell::RefCell::new((0, None)) };
}

/// Which of the session's SETs this process's copy has, and whether its
/// windows still have to take the frame sizes it then got.
#[derive(Clone, Copy, Debug, Default)]
struct SessionSeen {
    generation: u64,
    refit: bool,
    /// The app bars moved (#1540): maximised windows to be fitted to the
    /// work area.
    remax: bool,
}

fn generation() -> u64 {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| s.borrow().0);
    }
    GENERATION.load(Ordering::Acquire)
}

/// The session's parameters (Windows' own: the default) and their SET count.
fn session() -> (u64, KeptParameters) {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| {
            let s = s.borrow();
            (s.0, s.1.clone().unwrap_or_default())
        });
    }
    let kept = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    (GENERATION.load(Ordering::Acquire), kept.clone().unwrap_or_default())
}

/// The session's parameters changed by `change`: their SET count now,
/// what they are, and whether other processes' windows are owed anything
/// for it (`follow_session`'s `refit` and `remax`).
fn change_session(change: impl FnOnce(&mut KeptParameters)) -> (u64, KeptParameters, bool) {
    let changed = |kept: &mut Option<KeptParameters>| {
        let kept = kept.get_or_insert_with(Default::default);
        let before = (kept.frame, kept.bars_moved);
        change(kept);
        (kept.clone(), before != (kept.frame, kept.bars_moved))
    };
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| {
            let mut s = s.borrow_mut();
            let (kept, owed) = changed(&mut s.1);
            s.0 += 1;
            (s.0, kept, owed)
        });
    }
    let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    let (kept, owed) = changed(&mut session);
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    (generation, kept, owed)
}

/// A SET of this process's (the one way the parameters are written): the
/// session's changed by `change`, this process's copy made the session's,
/// and the other processes woken for what their windows are owed. Returns
/// what this process had before.
pub fn keep(ctx: &ApiContext, change: impl FnOnce(&mut KeptParameters)) -> KeptParameters {
    let (generation, kept, owed) = change_session(change);
    let (old, me) = {
        let mut shared = ctx.shared.borrow_mut();
        let old = core::mem::replace(shared.gui.ext.get_mut::<KeptParameters>(), kept);
        shared.gui.ext.get_mut::<SessionSeen>().generation = generation;
        (old, shared.pid)
    };
    if owed {
        wake_others(me);
    }
    old
}

/// Wake the message waits of the processes with windows but `me`: the
/// parameters their windows' places come from changed.
fn wake_others(me: u32) {
    // (Another crate's unit tests share the system's processes with each
    // other, and each has a session of its own: none.)
    #[cfg(all(not(test), feature = "testing"))]
    if crate::unit_tests() {
        return;
    }
    crate::win32::kobj::with(|k| {
        let mut pids = k.window_owners();
        pids.retain(|&pid| pid != me && k.running(pid));
        // (A test's reaches the processes it names.)
        #[cfg(test)]
        crate::win32::xmsg::TEST_REACH.with(|reach| pids.retain(|pid| reach.borrow().contains(pid)));
        for pid in pids {
            k.wake_messages(pid);
        }
    });
}

/// Whether a window of `thread`'s is still to take the frame sizes, or
/// the work area, another process SET (`refit_if_told`, which the
/// thread's next look for messages makes): it ends the thread's wait for
/// messages, as the messages Windows sends for it do.
pub fn refit_waits_for(ctx: &ApiContext, thread: u32) -> bool {
    follow_session(ctx);
    let shared = ctx.shared.borrow();
    let gui = &shared.gui;
    let Some(seen) = gui.ext.find::<SessionSeen>().copied().filter(|seen| seen.refit || seen.remax) else { return false };
    let new = frame_metrics(gui);
    gui.windows.iter().filter(|w| w.thread == 0 || w.thread == thread).any(|w| (seen.refit && w.metrics != new) || (seen.remax && w.maximized && !w.minimized))
}

/// This process's copy brought up to the session's, if another process
/// SET since (or this one started after a SET): its GETs answer the
/// session's values and its windows made from now on take the session's
/// frame sizes; those there are take them when it next looks for messages
/// (`refit_if_told`).
pub fn follow_session(ctx: &ApiContext) {
    let now = generation();
    let Ok(mut shared) = ctx.shared.try_borrow_mut() else { return };
    if shared.gui.ext.find::<SessionSeen>().map_or(0, |seen| seen.generation) == now {
        return;
    }
    let (generation, kept) = session();
    let (frame, moved) = (kept.frame, kept.bars_moved);
    let old = core::mem::replace(shared.gui.ext.get_mut::<KeptParameters>(), kept);
    let seen = shared.gui.ext.get_mut::<SessionSeen>();
    seen.generation = generation;
    seen.refit |= old.frame != frame;
    seen.remax |= old.bars_moved != moved;
}

/// The screen's size changed (`screen_changed`): a work area a program
/// set is dropped, the work area is the screen less the taskbar and the
/// app bars again, as Windows Server 2022 and 2025 have it after a
/// display change (spi1590.c round `display`, #1540).
pub fn screen_changed_session(gui: &mut GuiState) {
    let screen = gui.screen;
    // (Nobody is owed anything: the host tells every process itself.)
    let (generation, kept, _) = change_session(|kept| kept.work_area = super::appbar::bars_work_area(&kept.app_bars, screen));
    *gui.ext.get_mut::<KeptParameters>() = kept;
    gui.ext.get_mut::<SessionSeen>().generation = generation;
}

/// When this process looks for messages: its windows that have not taken
/// the session's frame sizes take them, placed again as a SET places the
/// caller's (`refit_windows`).
pub fn refit_if_told(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    follow_session(ctx);
    let (told, remax) = {
        let Ok(mut shared) = ctx.shared.try_borrow_mut() else { return };
        match shared.gui.ext.find::<SessionSeen>().copied() {
            Some(seen) if seen.refit || seen.remax => {
                let seen_now = shared.gui.ext.get_mut::<SessionSeen>();
                seen_now.refit = false;
                seen_now.remax = false;
                (seen.refit, seen.remax)
            }
            _ => (false, false),
        }
    };
    if told {
        let new = frame_metrics(&ctx.shared.borrow().gui);
        refit_windows(ctx, memory, None, &new);
    }
    if remax {
        super::appbar::fit_maximized_to_work_area(ctx, memory);
    }
}
