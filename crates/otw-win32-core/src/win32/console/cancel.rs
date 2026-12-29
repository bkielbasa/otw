//! The console reads under way, and what becomes of one that is given up:
//! CancelSynchronousIo of its thread, and CancelIoEx(handle, NULL), of a
//! blocking console read (#1579), as `pipe1518.c x-con-*` saw it on
//! Windows Server 2025 and 2022, 64-bit and 32-bit alike (run
//! 51346402121; each case in a process of its own with a console of its
//! own):
//!
//! - TRUE for a thread in ReadFile, ReadConsoleW, ReadConsoleA or
//!   ReadConsoleInputW of the input, line mode or not; with none under way
//!   CancelIoEx is FALSE with ERROR_NOT_FOUND.
//! - The read ends at once: ReadFile and ReadConsoleInputW FALSE with
//!   ERROR_OPERATION_ABORTED and 0 read; ReadConsoleW and ReadConsoleA
//!   TRUE, the last error ERROR_OPERATION_ABORTED, the count left as it
//!   was.
//! - The console keeps the read the call gave up (`Zombie`): it takes
//!   what comes next, and no read sees that. A text read takes the next
//!   line in line mode (with what was typed of it before the cancel:
//!   "ab" typed, cancelled, then "c" Enter, and the next ReadFile sees
//!   neither), the next characters typed otherwise; a ReadConsoleInputW
//!   the next record (of "next" Enter, the next ReadFile read "ext").
//!
//! And as `conread2633.c` saw it there (run 52444403936, #2633;
//! testdata/conread2633-windows.txt):
//!
//! - The C library's reads are cancelled too: `_getch` answers EOF, `fgets`
//!   NULL with the stream's error flag and EINVAL. `_getch` gives up a read
//!   of a record.
//! - TerminateThread of the reading thread gives its read up in the same
//!   way: the console keeps it.
//! - The end of the reading process does not: the half-typed line, whose
//!   echo stays on the screen, and a read the console kept for the process
//!   are gone, and the next line typed is the next reader's.
//! - Two threads reading the same console get its lines in the order their
//!   reads began (`order-file`, #2680); a read whose thread left it without
//!   ending it does not hold up the others.
//!
//! A read notes its thread here until it ends, also while the thread is
//! off the CPU in it (`reads`); the canceller marks it and ends its wait,
//! and the read, looking again, gives up.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::reads::Wants;
use super::*;

/// What the console still reads for a call that was given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zombie {
    /// A text read's in line mode: the next line.
    Text,
    /// A text read's in another mode: the next characters typed, not
    /// echoed, in whatever mode the input is by then (`conread2633.c
    /// thread-raw`).
    Raw,
    /// ReadConsoleInput's and `_getch`'s: the next record.
    Record,
}

/// A read under way.
#[derive(Clone, Copy, Debug)]
struct Read {
    pid: u32,
    thread: u32,
    known: bool,
    handle: u32,
    console: u32,
    wants: Wants,
    cancelled: bool,
    /// It looked at the input once and found too little: it waits.
    parked: bool,
    /// Its `reading` call is on a host stack now (not off the CPU).
    running: bool,
}

impl Read {
    fn is(&self, pid: u32, thread: u32) -> bool {
        (self.pid, self.thread) == (pid, thread)
    }
}

static READS: std::sync::Mutex<Vec<Read>> = std::sync::Mutex::new(Vec::new());
/// How many reads in `READS` have their thread off the CPU (`!running`).
static OFF_CPU: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn reads() -> std::sync::MutexGuard<'static, Vec<Read>> {
    READS.lock().unwrap_or_else(|p| p.into_inner())
}

fn recount(list: &[Read]) {
    OFF_CPU.store(list.iter().filter(|x| !x.running).count(), std::sync::atomic::Ordering::SeqCst);
}

pub(super) fn any_off_cpu() -> bool {
    OFF_CPU.load(std::sync::atomic::Ordering::Relaxed) != 0
}

impl Console {
    /// Whether it keeps a read of this kind that was given up.
    pub(super) fn keeps(&self, zombie: Zombie) -> bool {
        self.zombie.is_some_and(|(kept, _)| kept == zombie)
    }

    /// A given-up read that is not of a line takes what has come: a
    /// ReadConsoleInput's the next record, a raw one's the characters.
    pub(super) fn zombie_takes(&mut self) {
        let took = if self.keeps(Zombie::Raw) {
            self.input.drain(..).any(|record| matches!(record, Record::Key(key) if key.down && key.ch != 0))
        } else {
            self.keeps(Zombie::Record) && self.input.pop_front().is_some()
        };
        if took {
            self.zombie = None;
        }
    }

    /// Process `pid` left the console: the line one of its reads had
    /// half typed is dropped, and a read kept for it.
    pub(super) fn left_by(&mut self, pid: u32) {
        if self.zombie.is_some_and(|(_, owner)| owner == pid) {
            self.zombie = None;
        }
        if pid != 0 && self.line_of == pid {
            self.line_of = 0;
            self.editor.cancel();
        }
    }
}

/// A text read of `console` begins (`delta` 1) or is over (-1).
fn count(console: u32, delta: i32) {
    with(|s| {
        if let Some(c) = s.consoles.get_mut(&console) {
            c.readers = c.readers.saturating_add_signed(delta);
            // A read of text drops the bytes an A record read left
            // ("M 437 han-a ... ra1 1 : 003f" after 65001's left
            // one, #951).
            c.input_rest.clear();
        }
    });
}

/// The read of thread `thread` of `pid`, no longer under way.
fn take(pid: u32, thread: u32) -> Option<Read> {
    let read = {
        let mut reads = reads();
        let at = reads.iter().position(|x| x.is(pid, thread))?;
        let read = reads.remove(at);
        recount(&reads);
        read
    };
    if read.wants.is_text() {
        count(read.console, -1);
    }
    Some(read)
}

/// Another read of `console` waits behind one that just ended: wake it to
/// look at what is already there (#2680).
fn wake_next(console: u32) {
    if reads().iter().any(|x| x.console == console) {
        input_came(console);
    }
}

/// The console keeps `read`, which was given up.
fn keep(read: &Read) {
    with(|s| {
        if let Some(c) = s.consoles.get_mut(&read.console) {
            let zombie = match read.wants {
                w if w.is_text() && c.input_mode & input::ENABLE_LINE_INPUT != 0 => Zombie::Text,
                w if w.is_text() => Zombie::Raw,
                _ => Zombie::Record,
            };
            c.zombie = Some((zombie, read.pid));
        }
    });
}

/// Thread `thread` of `pid` starts a read of `console` through `handle`.
pub(super) fn begin(pid: u32, thread: u32, handle: u32, console: u32, wants: Wants) {
    // (One it came off the CPU in and never made again is over.)
    left(pid, thread);
    take(pid, thread);
    if wants.is_text() {
        count(console, 1);
    }
    let known = crate::win32::tid::alive(thread);
    let mut list = reads();
    list.push(Read { pid, thread, known, handle, console, wants, cancelled: false, parked: false, running: true });
    recount(&list);
}

/// Thread `thread` of `pid` makes its console read again.
pub(super) fn resume(pid: u32, thread: u32) {
    let mut list = reads();
    if let Some(read) = list.iter_mut().find(|x| x.is(pid, thread)) {
        read.running = true;
        recount(&list);
    }
}

/// Thread `thread` of `pid` came off the CPU in its console read.
pub(super) fn off_cpu(pid: u32, thread: u32) {
    let mut list = reads();
    if let Some(read) = list.iter_mut().find(|x| x.is(pid, thread)) {
        read.running = false;
        recount(&list);
    }
}

/// Thread `thread` of `pid` left the console read it was off the CPU in
/// without ending it (an exception, `SetThreadContext`): it holds up
/// nobody else (#2680).
pub(super) fn left(pid: u32, thread: u32) -> bool {
    let removed = {
        let mut list = reads();
        let Some(at) = list.iter().position(|x| x.is(pid, thread) && !x.running) else { return false };
        let read = list.remove(at);
        recount(&list);
        read
    };
    if removed.wants.is_text() {
        count(removed.console, -1);
    }
    forget_ctrl_c(removed.console);
    wake_next(removed.console);
    true
}

/// Whether no read of `console` that began before `thread` of `pid`'s
/// still waits (#2680).
pub(super) fn may_take(console: u32, pid: u32, thread: u32) -> bool {
    none_ahead(console, pid, thread, |_| true)
}

/// Whether Ctrl+C, typed while `console` was read, ends the text read of
/// thread `thread` of `pid`: the first text read's. (A read of records or
/// of a character before it goes on: it would never take the Ctrl+C.)
pub(super) fn takes_ctrl_c(console: u32, pid: u32, thread: u32) -> bool {
    with(|s| s.consoles.get(&console).is_some_and(|c| c.interrupted)) && none_ahead(console, pid, thread, |read| read.wants.is_text())
}

/// Whether none of the reads of `console` that `counts` and began before
/// thread `thread` of `pid`'s still waits. (One whose thread is suspended
/// takes nothing until it is resumed, perhaps never: it holds up nobody,
/// and has its place again then.)
fn none_ahead(console: u32, pid: u32, thread: u32, counts: fn(&Read) -> bool) -> bool {
    let holds = |x: &Read| x.console == console && counts(x) && !crate::kernel::suspend::asked(x.thread);
    let ahead: Vec<(u32, u32, bool)> = {
        let list = reads();
        list.iter()
            .take_while(|x| !x.is(pid, thread))
            .filter(|x| holds(x))
            .map(|x| (x.pid, x.thread, x.known))
            .collect()
    };
    if ahead.is_empty() {
        return true;
    }
    for (other_pid, other_thread, known) in ahead {
        if crate::win32::kobj::exit_code(other_pid).is_some() {
            super::process_ended(other_pid);
        } else if known && !crate::win32::tid::alive(other_thread) {
            left(other_pid, other_thread);
        }
    }
    reads().iter().take_while(|x| !x.is(pid, thread)).all(|x| !holds(x))
}

/// Whether thread `thread` of `pid` has a read under way.
pub(super) fn is_under_way(pid: u32, thread: u32) -> bool {
    reads().iter().any(|x| x.is(pid, thread))
}

/// The read of thread `thread` of `pid` found too little and waits.
pub(super) fn park(pid: u32, thread: u32) {
    if let Some(read) = reads().iter_mut().find(|x| x.is(pid, thread)) {
        read.parked = true;
    }
}

/// Whether the read thread `thread` of `pid` makes was cancelled.
pub(super) fn is_cancelled(pid: u32, thread: u32) -> bool {
    reads().iter().any(|x| x.is(pid, thread) && x.cancelled)
}

/// The read is over: whether it was cancelled; if it was, or its thread
/// was terminated in it, the console keeps it.
pub(super) fn end(pid: u32, thread: u32) -> bool {
    let Some(peeked) = reads().iter().find(|x| x.is(pid, thread)).copied() else { return false };
    if peeked.cancelled || crate::kernel::terminate::code_of(thread).is_some() {
        keep(&peeked);
    }
    let Some(read) = take(pid, thread) else { return peeked.cancelled };
    wake_next(read.console);
    read.cancelled
}

/// Thread `thread` of `pid` ended; the console keeps the read it was off
/// the CPU in.
pub(super) fn thread_ended(pid: u32, thread: u32) {
    let Some(peeked) = reads().iter().find(|x| x.is(pid, thread)).copied() else { return };
    keep(&peeked);
    let Some(read) = take(pid, thread) else { return };
    forget_ctrl_c(read.console);
    wake_next(read.console);
}

/// Process `pid` ended, and its reads with it.
pub(super) fn process_ended(pid: u32) {
    loop {
        let Some(thread) = reads().iter().find(|x| x.pid == pid).map(|x| x.thread) else { return };
        if let Some(read) = take(pid, thread) {
            forget_ctrl_c(read.console);
            wake_next(read.console);
        }
    }
}

/// Ctrl+C, typed as the last read ended, is not the next one's.
fn forget_ctrl_c(console: u32) {
    with(|s| {
        if let Some(c) = s.consoles.get_mut(&console).filter(|c| c.readers == 0) {
            c.interrupted = false;
        }
    });
}

/// Cancel this process's console reads of `handle` (CancelIoEx with no
/// OVERLAPPED) or of `thread` (CancelSynchronousIo): whether any waited.
pub fn cancel_reads(ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool {
    let me = pid(ctx);
    let woken: Vec<u32> = reads()
        .iter_mut()
        .filter(|x| x.pid == me && !x.cancelled && handle.is_none_or(|h| h == x.handle) && thread.is_none_or(|t| t == x.thread))
        .map(|x| {
            x.cancelled = true;
            x.thread
        })
        .collect();
    for &thread in &woken {
        crate::win32::sync::end_nap(ctx, thread);
    }
    !woken.is_empty()
}

/// Whether thread `thread` of `pid` waits in a console read, having
/// looked at the input (a test's look for the probe's Sleep(200): what is
/// typed after it reaches a read that is waiting, not one yet to look).
#[cfg(test)]
pub(super) fn is_reading(pid: u32, thread: u32) -> bool {
    reads().iter().any(|x| x.is(pid, thread) && !x.cancelled && x.parked)
}

#[cfg(test)]
#[path = "cancel_tests.rs"]
mod tests;
