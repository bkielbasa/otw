//! RmShutdown: which programs may be closed at all, and the wait while they
//! are ([`Closing`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::apps::{self, App, Kind, ERROR_ON_STOP, RUNNING, STOPPED};
use super::closing::{Closing, Ender, Step, Target};
use super::{kobj, lock, procs, ApiContext, GuestMemory, Shared, ERROR_CANCELLED, ERROR_FAIL_NOACTION_REBOOT, ERROR_FAIL_SHUTDOWN, OUT_OF_SEQUENCE};
use crate::win32::endsession::Messenger;
use crate::win32::xmsg;

/// RmForceShutdown, RmShutdownOnlyRegistered. (Other bits are no error.)
const FORCE: u32 = 1;
const ONLY_REGISTERED: u32 = 0x10;

/// The callback hears of twelve steps: three before it is known whether
/// the programs can be closed, the fourth before they are asked, the sixth
/// once they agreed.
const STEPS: u64 = 12;
const LISTED: u64 = 3;
const ASKING: u64 = 4;
const AGREED: u64 = 6;

/// A shutdown on its way.
#[derive(Debug)]
pub struct Task {
    closing: Closing,
    /// Where its messages went ([`Link`]).
    sent: BTreeMap<u64, (u32, u32)>,
    /// The steps the callback has heard of.
    told: u64,
}

/// The status callback (a C function: `void (UINT percent)`), if there is
/// one.
pub fn tell(memory: &mut dyn GuestMemory, callback: u64, percent: u64) {
    if callback != 0 {
        memory.call_guest_at(callback, &[percent]);
    }
}

fn tell_to(memory: &mut dyn GuestMemory, callback: u64, told: &mut u64, step: u64) {
    while *told < step {
        *told += 1;
        tell(memory, callback, *told * 100 / STEPS);
    }
}

/// The messages to the programs, from this process's thread.
struct Link<'a> {
    ctx: &'a ApiContext,
    me: u32,
    thread: u32,
    sent: &'a mut BTreeMap<u64, (u32, u32)>,
}

impl Messenger for Link<'_> {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
        let message = xmsg::Message { id: 0, high: (0, 0), from: self.me, thread: self.thread, hwnd, message, wparam, lparam, wide: true, kind: xmsg::Kind::Sent, data: None };
        let id = xmsg::deliver_to(pid, message);
        self.sent.insert(id, (pid, hwnd));
        id
    }

    fn answer(&mut self, id: u64) -> Option<u32> {
        if let Some(reply) = xmsg::take_answer(id) {
            self.sent.remove(&id);
            // (A window that went meanwhile is in nobody's way.)
            return Some(if reply.gone { 1 } else { reply.result });
        }
        let &(pid, hwnd) = self.sent.get(&id)?;
        if kobj::window_process(hwnd) == Some(pid) {
            return None;
        }
        self.abandon(pid, id);
        Some(1)
    }

    fn abandon(&mut self, pid: u32, id: u64) {
        self.sent.remove(&id);
        xmsg::abandon(pid, id);
    }

    fn console_event(&mut self, pid: u32, event: u32) -> bool {
        crate::win32::console::raise_to(pid, event)
    }

    fn alive(&mut self, pid: u32) -> bool {
        kobj::with(|k| k.running(pid))
    }

    fn now_ms(&mut self) -> u64 {
        self.ctx.shared.borrow().ticks()
    }
}

impl Ender for Link<'_> {
    fn end(&mut self, pid: u32) {
        procs::terminate(pid, 0);
    }
}

/// Why none of `running` is asked at all, and how many steps the callback
/// hears of first.
fn forbidden(running: &[App], flags: u32) -> Option<(u32, u64)> {
    if running.is_empty() {
        return None;
    }
    // The caller itself, the system's, one the caller may not end.
    if apps::reasons(running) != 0 {
        return Some((ERROR_FAIL_NOACTION_REBOOT, LISTED));
    }
    // One that cannot be asked. (A service, forced or not: OTW's Restart
    // Manager does not stop them, and does not end them either.)
    if running.iter().any(|app| app.kind == Kind::Service || (app.kind == Kind::Unknown && flags & FORCE == 0)) {
        return Some((ERROR_FAIL_SHUTDOWN, LISTED));
    }
    // No program is registered to be started again.
    (flags & ONLY_REGISTERED != 0).then_some((ERROR_FAIL_NOACTION_REBOOT, ASKING))
}

/// (session, flags, callback). The thread may come off the CPU as it
/// waits: the call is then made again and goes on with the session's
/// [`Task`].
pub fn shutdown(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: &Shared, flags: u32, callback: u64) -> u32 {
    let (me, thread) = (ctx.shared.borrow().pid, memory.current_thread());
    let task = lock(session).closing.take();
    let mut task = match task {
        Some(task) => task,
        None => {
            if lock(session).restarted {
                return OUT_OF_SEQUENCE;
            }
            if let Err(code) = apps::refresh(ctx, memory, session) {
                return code;
            }
            let running: Vec<App> = {
                let mut session = lock(session);
                session.shut = true;
                session.cancelled = false;
                session.apps.iter().filter(|app| app.status & RUNNING != 0).cloned().collect()
            };
            let mut told = 0;
            if let Some((code, steps)) = forbidden(&running, flags) {
                tell_to(memory, callback, &mut told, steps);
                return code;
            }
            tell_to(memory, callback, &mut told, ASKING);
            let targets = running
                .iter()
                .map(|app| {
                    let mut windows = kobj::with(|k| k.top_levels_of(app.pid));
                    windows.reverse();
                    Target { pid: app.pid, windows }
                })
                .collect();
            let mut sent = BTreeMap::new();
            let closing = Closing::start(targets, flags & FORCE != 0, &mut Link { ctx, me, thread, sent: &mut sent });
            Task { closing, sent, told }
        }
    };
    loop {
        // (A program being closed may send this one messages meanwhile.)
        crate::win32::user::deliver_sent(ctx, memory);
        let cancelled = lock(session).cancelled;
        if cancelled || memory.stopping() {
            task.closing.give_up(&mut Link { ctx, me, thread, sent: &mut task.sent });
            return ERROR_CANCELLED;
        }
        match task.closing.step(&mut Link { ctx, me, thread, sent: &mut task.sent }) {
            Step::Asking => {}
            Step::Ending => tell_to(memory, callback, &mut task.told, AGREED),
            Step::Refused => {
                tell_to(memory, callback, &mut task.told, AGREED);
                return ERROR_FAIL_SHUTDOWN;
            }
            Step::Over(left) => {
                for app in lock(session).apps.iter_mut().filter(|app| app.status & RUNNING != 0) {
                    app.status = if left.contains(&app.pid) { RUNNING | ERROR_ON_STOP } else { STOPPED };
                }
                tell_to(memory, callback, &mut task.told, STEPS);
                return if left.is_empty() { 0 } else { ERROR_FAIL_SHUTDOWN };
            }
        }
        if crate::win32::sync::nap(ctx, memory, xmsg::answer_key(thread), 20) == crate::win32::sync::Nap::OffCpu {
            lock(session).closing = Some(task);
            return 0;
        }
    }
}
