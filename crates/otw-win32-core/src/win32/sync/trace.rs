//! What threads wait on, named and logged for traces.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// OTW_TRACE_LONG_WAITS: the waits under way (process, thread, what,
/// since), so a process ended from outside can say what its threads were
/// waiting for (`log_waits_of`).
static WAITING: std::sync::Mutex<Vec<(u32, u32, String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// Threads' names (SetThreadDescription), by thread id: for the logs.
static THREAD_NAMES: std::sync::Mutex<std::collections::BTreeMap<u32, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Threads' UTF-16 descriptions (SetThreadDescription / GetThreadDescription),
/// by (process id, thread id).
static THREAD_DESCRIPTIONS: std::sync::Mutex<std::collections::BTreeMap<(u32, u32), Vec<u16>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// OTW_TRACE_SEMAPHORES: log semaphores made, released and waited for
/// alone, with the callers on the stack.
pub(super) fn trace_semaphores() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_SEMAPHORES").is_some())
}

/// Remember `thread`'s name (SetThreadDescription).
pub fn set_thread_name(thread: u32, name: String) {
    if name.is_empty() {
        THREAD_NAMES.lock().unwrap().remove(&thread);
    } else {
        THREAD_NAMES.lock().unwrap().insert(thread, name);
    }
}

/// Remember `(pid, thread)`'s UTF-16 description and log name.
pub fn set_thread_description(pid: u32, thread: u32, units: Vec<u16>) {
    if units.is_empty() {
        THREAD_DESCRIPTIONS.lock().unwrap().remove(&(pid, thread));
        THREAD_NAMES.lock().unwrap().remove(&thread);
    } else {
        set_thread_name(thread, String::from_utf16_lossy(&units));
        THREAD_DESCRIPTIONS.lock().unwrap().insert((pid, thread), units);
    }
}

/// `(pid, thread)`'s UTF-16 description (empty until set).
pub fn thread_description(pid: u32, thread: u32) -> Vec<u16> {
    THREAD_DESCRIPTIONS.lock().unwrap().get(&(pid, thread)).cloned().unwrap_or_default()
}

/// Forget the thread descriptions kept for `pid`.
pub fn forget_thread_descriptions(pid: u32) {
    THREAD_DESCRIPTIONS.lock().unwrap().retain(|&(p, _), _| p != pid);
}

/// `thread`, with its name if it has one, for the logs: `4236 "Main"`.
pub fn thread_label(thread: u32) -> String {
    match THREAD_NAMES.lock().unwrap().get(&thread) {
        Some(name) => format!("{thread} {name:?}"),
        None => format!("{thread}"),
    }
}

/// OTW_TRACE_LONG_WAITS: log what `pid`'s threads are waiting for now.
pub fn log_waits_of(pid: u32) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    for (p, thread, what, since) in WAITING.lock().unwrap().iter() {
        if *p == pid {
            eprintln!("[wait] process {pid:#x} thread {} has waited {} ms for {what} when it is ended", thread_label(*thread), since.elapsed().as_millis());
        }
    }
}

/// OTW_TRACE_LONG_WAITS: the last steps on each condition variable
/// (sleeps, wake-ups), for `log_all_waits`: a lost wake-up shows (#409).
static SYNC_NOTES: std::sync::Mutex<std::collections::BTreeMap<u64, std::collections::VecDeque<String>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Note a step on `key` (OTW_TRACE_LONG_WAITS).
pub fn note(key: u64, step: impl FnOnce() -> String) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    let mut notes = SYNC_NOTES.lock().unwrap();
    let list = notes.entry(key).or_default();
    if list.len() == 24 {
        list.pop_front();
    }
    list.push_back(format!("{:?} {}", std::time::Instant::now(), step()));
}

/// OTW_TRACE_LONG_WAITS: where each thread was when it last came off the
/// CPU in a wait (`log_all_waits`).
pub(super) static OFF_CPU_STACKS: std::sync::Mutex<std::collections::BTreeMap<u32, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// OTW_TRACE_LONG_WAITS: log what every thread of this process waits for
/// now (on the CPU or taken off it), as a scripted run ends (`q`): a run
/// that ends stuck says on what (#409).
pub fn log_all_waits(ctx: &ApiContext) {
    if crate::kernel::lock::long_wait_threshold().is_none() {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    log_waits_of(pid);
    let waits: Vec<(u32, Wait)> = ctx.shared.borrow().sync.waits.iter().map(|(t, w)| (*t, w.clone())).collect();
    let alive: Vec<u32> = ctx.shared.borrow().sync.threads.iter().filter(|(_, exit)| exit.is_none()).map(|(t, _)| *t).collect();
    let on_cpu: Vec<u32> = WAITING.lock().unwrap().iter().filter(|w| w.0 == pid).map(|w| w.1).collect();
    for thread in alive {
        if !waits.iter().any(|(t, _)| *t == thread) && !on_cpu.contains(&thread) {
            let stack = OFF_CPU_STACKS.lock().unwrap().get(&thread).cloned().unwrap_or_default();
            eprintln!("[wait] process {pid:#x} thread {} is in no wait (running, or off the CPU between calls); last off the CPU at: {stack}", thread_label(thread));
        }
    }
    for (thread, wait) in waits {
        let wakes = ctx.shared.borrow().sync.wakes.get(&wait.wake_key).cloned();
        let stack = OFF_CPU_STACKS.lock().unwrap().get(&thread).cloned().unwrap_or_default();
        eprintln!(
            "[wait] process {pid:#x} thread {} is off the CPU waiting for {} (wakes {wakes:?} counted from {}): {stack}",
            thread_label(thread),
            describe_wait(ctx, &wait),
            wait.wake_count
        );
        if wait.wake_key != 0 {
            let notes = SYNC_NOTES.lock().unwrap();
            for step in notes.get(&wait.wake_key).into_iter().flatten() {
                eprintln!("[wait]     {:#x}: {step}", wait.wake_key);
            }
        }
    }
}

pub(super) fn wait_logged(ctx: &ApiContext, memory: &mut dyn GuestMemory, wait: Wait, timeout: u32) -> Outcome {
    let Some(threshold) = crate::kernel::lock::long_wait_threshold() else {
        return wait_for(ctx, memory, wait, timeout);
    };
    let began = std::time::Instant::now();
    let thread = memory.current_thread();
    let what = format!("{} at {}", describe_wait(ctx, &wait), crate::win32::seh64::stack_places(ctx, memory, 12));
    let pid = ctx.shared.borrow().pid;
    WAITING.lock().unwrap().push((pid, thread, what.clone(), began));
    let outcome = wait_for(ctx, memory, wait, timeout);
    WAITING.lock().unwrap().retain(|w| !(w.0 == pid && w.1 == thread));
    let ms = began.elapsed().as_millis() as u64;
    if ms >= threshold && matches!(outcome, Outcome::Signaled(_)) {
        let pid = ctx.shared.borrow().pid;
        eprintln!("[wait] {:?} process {pid:#x} thread {} waited {ms} ms for {what} (timeout {timeout})", std::time::Instant::now(), thread_label(thread));
    }
    outcome
}

/// What a wait is for, for the log.
fn describe_wait(ctx: &ApiContext, wait: &Wait) -> String {
    let shared = ctx.shared.borrow();
    let mut parts: Vec<String> = wait
        .handles
        .iter()
        .map(|h| match shared.sync.objects.get(h) {
            None if shared.sync.shared.contains_key(h) => format!("{:?} {h:#x} shared with other processes", object_kind_shared(shared.pid, *h)),
            Some(Object::Event { manual, .. }) => format!("event {h:#x}{}", if *manual { " (manual)" } else { "" }),
            Some(Object::Mutex { .. }) => format!("mutex {h:#x}"),
            Some(Object::Semaphore { .. }) => format!("semaphore {h:#x}"),
            Some(Object::Thread { id, .. }) => format!("thread {id}'s end"),
            Some(Object::RemoteThread { id, pid }) => format!("thread {id}'s end (process {pid:#x})"),
            Some(Object::Process { pid, .. }) => format!("process {pid:#x}'s end"),
            Some(Object::Timer { .. }) => format!("timer {h:#x}"),
            None => format!("handle {h:#x}"),
        })
        .collect();
    if wait.section != 0 {
        parts.push(format!("critical section {:#x}", wait.section));
    }
    if wait.srw != 0 {
        parts.push(format!("SRW lock {:#x}", wait.srw));
    }
    if wait.address != 0 {
        parts.push(format!("address {:#x}", wait.address));
    }
    if wait.wake_key != 0 {
        parts.push(format!("wake-up on {:#x}", wait.wake_key));
    }
    if wait.messages {
        parts.push("messages".into());
    }
    if parts.is_empty() {
        parts.push("time".into());
    }
    parts.join(", ")
}
