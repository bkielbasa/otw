//! Kernel objects several processes share: processes started to run
//! alongside their parent, sections backed by the paging file, and pipes.
//! Programs reach them through handles; a handle belongs to one process,
//! and `DuplicateHandle` or inheritance gives another process a handle of
//! its own to the same object.
//!
//! Processes that run alongside others each have a host thread, so this
//! state is behind a lock. Handles to these objects are numbered from
//! `FIRST_HANDLE` up, apart from the ones each process numbers itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

use crate::kernel::memory::SharedMemory;

/// Handles to shared objects start here (a process's own handles stay
/// far below).
pub const FIRST_HANDLE: u32 = 0x00A0_0000;

#[derive(Clone)]
pub enum Object {
    Section { memory: Arc<SharedMemory>, size: u64 },
    /// One end of a pipe (0 the server's, 1 the client's).
    PipeEnd { pipe: u64, side: usize },
    /// A process (a handle another process was given to it).
    Process { pid: u32 },
    /// An open file another process passed on: the receiving process
    /// takes it into its own file table when it first uses the handle.
    File { file: Arc<std::fs::File>, path: Vec<u8> },
}

impl std::fmt::Debug for Object {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Object::Section { size, .. } => write!(f, "Section({size:#x})"),
            Object::PipeEnd { pipe, side } => write!(f, "PipeEnd({pipe}, {side})"),
            Object::Process { pid } => write!(f, "Process({pid})"),
            Object::File { path, .. } => write!(f, "File({})", String::from_utf8_lossy(path)),
        }
    }
}

#[derive(Debug, Default)]
pub struct Pipe {
    pub name: String,
    /// Bytes waiting to be read by each side.
    pub inbound: [VecDeque<u8>; 2],
    /// Handles open to each side.
    pub handles: [u32; 2],
    /// A client has opened it.
    pub connected: bool,
    /// Ends that were opened and have since been closed for good.
    pub closed: [bool; 2],
    /// When the oldest bytes waiting for each side were written.
    pub written: [Option<std::time::Instant>; 2],
    /// The completion port each side is tied to: (process, port handle).
    pub ports: [Option<(u32, u32)>; 2],
}

/// How long pipe data waited to be read, for the profiler: reads, the
/// sum and the longest wait in microseconds, reads that waited over 1 ms,
/// over 5 ms and over 20 ms.
pub static PIPE_WAITS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// The same for completion packets: from queued to taken.
pub static PORT_WAITS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

pub fn note_port_wait(queued: std::time::Instant) {
    note_wait(&PORT_WAITS, queued);
}

/// Note a read of pipe data written at `written`.
pub fn note_pipe_wait(written: std::time::Instant) {
    note_wait(&PIPE_WAITS, written);
}

fn note_wait(counts: &[std::sync::atomic::AtomicU64; 6], since: std::time::Instant) {
    use std::sync::atomic::Ordering::Relaxed;
    let us = since.elapsed().as_micros() as u64;
    counts[0].fetch_add(1, Relaxed);
    counts[1].fetch_add(us, Relaxed);
    counts[2].fetch_max(us, Relaxed);
    for (index, limit) in [(3, 1_000), (4, 5_000), (5, 20_000)] {
        if us > limit {
            counts[index].fetch_add(1, Relaxed);
        }
    }
}

/// A process running alongside the others.
#[derive(Debug, Default)]
pub struct Process {
    pub exit: Option<u32>,
    /// Created suspended, not yet resumed.
    pub suspended: bool,
    pub parent: u32,
    /// Another process ended it (TerminateProcess).
    pub terminated: bool,
}

#[derive(Default)]
pub struct Kernel {
    objects: HashMap<u64, Object>,
    next_object: u64,
    /// (process, handle) to object.
    handles: HashMap<(u32, u32), u64>,
    /// Handles marked inheritable, by process.
    inheritable: std::collections::HashSet<(u32, u32)>,
    next_handle: u32,
    pub pipes: HashMap<u64, Pipe>,
    pub processes: HashMap<u32, Process>,
    next_pid: u32,
    /// Named sections, by lower-case name.
    names: HashMap<String, u64>,
}

fn kernel() -> MutexGuard<'static, Kernel> {
    static KERNEL: OnceLock<Mutex<Kernel>> = OnceLock::new();
    KERNEL
        .get_or_init(|| Mutex::new(Kernel::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Work on the shared state.
pub fn with<R>(f: impl FnOnce(&mut Kernel) -> R) -> R {
    f(&mut kernel())
}

impl Kernel {
    fn new_handle(&mut self) -> u32 {
        self.next_handle += 4;
        FIRST_HANDLE + self.next_handle
    }

    /// A new object and `pid`'s first handle to it.
    pub fn create(&mut self, pid: u32, object: Object) -> u32 {
        self.next_object += 1;
        let id = self.next_object;
        if let Object::PipeEnd { pipe, side } = &object {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] += 1;
            }
        }
        self.objects.insert(id, object);
        let handle = self.new_handle();
        self.handles.insert((pid, handle), id);
        handle
    }

    pub fn get(&self, pid: u32, handle: u32) -> Option<&Object> {
        self.objects.get(self.handles.get(&(pid, handle))?)
    }

    pub fn owns(&self, pid: u32, handle: u32) -> bool {
        self.handles.contains_key(&(pid, handle))
    }

    /// Give `target` a handle to the object behind `pid`'s `handle`
    /// (numbered `value` when given, as an inherited handle keeps its
    /// number).
    pub fn duplicate(&mut self, pid: u32, handle: u32, target: u32, value: Option<u32>) -> Option<u32> {
        let id = *self.handles.get(&(pid, handle))?;
        let new = value.unwrap_or_else(|| self.new_handle());
        if let Some(Object::PipeEnd { pipe, side }) = self.objects.get(&id) {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] += 1;
            }
        }
        self.handles.insert((target, new), id);
        Some(new)
    }

    /// Close `pid`'s handle. Returns whether it was one of these.
    pub fn close(&mut self, pid: u32, handle: u32) -> bool {
        let Some(id) = self.handles.remove(&(pid, handle)) else {
            return false;
        };
        self.inheritable.remove(&(pid, handle));
        if let Some(Object::PipeEnd { pipe, side }) = self.objects.get(&id) {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] = p.handles[*side].saturating_sub(1);
                if p.handles[*side] == 0 {
                    p.closed[*side] = true;
                }
            }
        }
        if !self.handles.values().any(|&other| other == id) {
            self.objects.remove(&id);
        }
        true
    }

    pub fn set_inheritable(&mut self, pid: u32, handle: u32, inherit: bool) {
        if inherit {
            self.inheritable.insert((pid, handle));
        } else {
            self.inheritable.remove(&(pid, handle));
        }
    }

    /// `pid`'s handles a child it starts inheriting all of may have.
    pub fn inheritable(&self, pid: u32) -> Vec<u32> {
        self.inheritable.iter().filter(|(p, _)| *p == pid).map(|&(_, h)| h).collect()
    }

    /// Give `pid` a handle to the named object, if there is one.
    pub fn named(&mut self, pid: u32, name: &str) -> Option<u32> {
        let id = *self.names.get(name)?;
        if !self.objects.contains_key(&id) {
            self.names.remove(name);
            return None;
        }
        let handle = self.new_handle();
        self.handles.insert((pid, handle), id);
        Some(handle)
    }

    /// Name the object behind `pid`'s handle.
    pub fn name(&mut self, pid: u32, handle: u32, name: &str) {
        if let Some(&id) = self.handles.get(&(pid, handle)) {
            self.names.insert(name.to_string(), id);
        }
    }

    /// A handle in `owner` to process `pid`.
    pub fn process_handle(&mut self, owner: u32, pid: u32) -> u32 {
        self.create(owner, Object::Process { pid })
    }

    /// Close every handle of a process that ended (its file locks go
    /// too).
    pub fn close_all(&mut self, pid: u32) {
        let handles: Vec<u32> = self.handles.keys().filter(|(p, _)| *p == pid).map(|&(_, h)| h).collect();
        for handle in handles {
            self.close(pid, handle);
        }
        crate::win32::locks::with(|locks| locks.release(pid, None));
    }

    pub fn new_pipe(&mut self, name: &str) -> u64 {
        self.next_object += 1;
        let id = self.next_object;
        self.pipes.insert(id, Pipe { name: name.to_ascii_lowercase(), ..Pipe::default() });
        id
    }

    /// A pipe of that name waiting for a client.
    pub fn listening_pipe(&self, name: &str) -> Option<u64> {
        let name = name.to_ascii_lowercase();
        self.pipes.iter().find(|(_, p)| p.name == name && !p.connected && !p.closed[0]).map(|(&id, _)| id)
    }

    pub fn pipe_exists(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        self.pipes.values().any(|p| p.name == name && !p.closed[0])
    }

    /// A process id for a new process.
    pub fn new_pid(&mut self, parent: u32, suspended: bool) -> u32 {
        self.next_pid += 4;
        let pid = 0x1000 + self.next_pid;
        self.processes.insert(pid, Process { exit: None, suspended, parent, terminated: false });
        pid
    }
}

/// The exit code of a process running alongside others, once it ended.
pub fn exit_code(pid: u32) -> Option<u32> {
    with(|k| k.processes.get(&pid).and_then(|p| p.exit))
}

/// Whether a process id names a process of these (alive or ended).
pub fn known_process(pid: u32) -> bool {
    with(|k| k.processes.contains_key(&pid))
}

/// Whether another process ended this one.
pub fn terminated(pid: u32) -> bool {
    pid != 1 && with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
}

/// A count of changes other processes may wait for (data written to a
/// pipe, a pipe closed, a process resumed or ended), so that a process
/// with nothing to do sleeps until one comes rather than for a fixed time.
fn changes() -> &'static (Mutex<u64>, std::sync::Condvar) {
    static CHANGES: OnceLock<(Mutex<u64>, std::sync::Condvar)> = OnceLock::new();
    CHANGES.get_or_init(|| (Mutex::new(0), std::sync::Condvar::new()))
}

/// Counts for the profiler: notifications, threads woken by them, wakes
/// by key, parks, parks that ended woken.
pub static COUNTS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

fn count(index: usize, n: u64) {
    COUNTS[index].fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

/// Note a change and wake the processes waiting for one.
pub fn notify() {
    changed();
    wake_shared();
}

fn changed() {
    count(0, 1);
    let (count, condvar) = changes();
    *count.lock().unwrap_or_else(|p| p.into_inner()) += 1;
    condvar.notify_all();
}

/// Data was written for `side` of `pipe`: wake only the process that
/// reads it. When the end is tied to a completion port, the threads
/// waiting on that port: one of them takes the data in and finds its
/// packet at once (rather than another thread taking it in and then
/// waking the port's). Else one of its threads waiting on shared objects.
pub fn notify_pipe(pipe: u64, side: usize) {
    changed();
    let (readers, port) = with(|k| {
        let port = k.pipes.get(&pipe).and_then(|p| p.ports[side]);
        let mut readers: Vec<u32> = k
            .handles
            .iter()
            .filter(|(_, id)| matches!(k.objects.get(*id), Some(Object::PipeEnd { pipe: p, side: s }) if *p == pipe && *s == side))
            .map(|(&(pid, _), _)| pid)
            .collect();
        readers.sort_unstable();
        readers.dedup();
        (readers, port)
    });
    if let Some((pid, port)) = port.filter(|(pid, _)| readers.contains(pid)) {
        let parkers: Vec<Arc<Parker>> = registry().get(&(pid, KEY_HANDLE | port as u64)).cloned().unwrap_or_default();
        if !parkers.is_empty() {
            count(1, parkers.len() as u64);
            for parker in parkers {
                parker.unpark();
            }
            return;
        }
    }
    if readers.is_empty() {
        wake_shared();
        return;
    }
    let parkers: Vec<Arc<Parker>> = {
        let registry = registry();
        readers.iter().filter_map(|&pid| registry.get(&(pid, KEY_SHARED)).and_then(|p| p.first().cloned())).collect()
    };
    count(1, parkers.len() as u64);
    for parker in parkers {
        parker.unpark();
    }
}

/// The change count now.
pub fn generation() -> u64 {
    *changes().0.lock().unwrap_or_else(|p| p.into_inner())
}

/// Sleep until there was a change since `since`, or for `timeout`.
pub fn wait_change(since: u64, timeout: std::time::Duration) {
    let (count, condvar) = changes();
    let guard = count.lock().unwrap_or_else(|p| p.into_inner());
    if *guard != since {
        return;
    }
    let _ = condvar.wait_timeout_while(guard, timeout, |now| *now == since);
}

// ── Parking: a waiting thread sleeps until something it waits for changes ──

/// Kinds of things a thread waits for, in the high bits of a park key.
pub const KEY_HANDLE: u64 = 1 << 40;
pub const KEY_SECTION: u64 = 2 << 40;
pub const KEY_SRW: u64 = 3 << 40;
pub const KEY_WAKE: u64 = 4 << 40;
pub const KEY_MESSAGES: u64 = 5 << 40;
/// Changes of the objects processes share (pipes, processes).
pub const KEY_SHARED: u64 = 6 << 40;

#[derive(Default)]
pub struct Parker {
    woken: Mutex<bool>,
    wake: std::sync::Condvar,
}

impl Parker {
    fn unpark(&self) {
        *self.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.wake.notify_one();
    }
}

type Registry = HashMap<(u32, u64), Vec<Arc<Parker>>>;

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|p| p.into_inner())
}

thread_local! {
    static PARKER: Arc<Parker> = Arc::new(Parker::default());
}

/// Registered interest of this host thread in some keys of a process; it
/// is withdrawn when dropped.
pub struct Interest {
    pid: u32,
    keys: Vec<u64>,
    parker: Arc<Parker>,
}

/// Be woken by changes to `keys` of process `pid` (register before
/// looking at the state, so no change in between is missed).
pub fn interest(pid: u32, keys: Vec<u64>) -> Interest {
    let parker = PARKER.with(Arc::clone);
    let mut registry = registry();
    for &key in &keys {
        registry.entry((pid, key)).or_default().push(parker.clone());
    }
    Interest { pid, keys, parker }
}

impl Drop for Interest {
    fn drop(&mut self) {
        let mut registry = registry();
        for &key in &self.keys {
            if let Some(parkers) = registry.get_mut(&(self.pid, key)) {
                if let Some(index) = parkers.iter().position(|p| Arc::ptr_eq(p, &self.parker)) {
                    parkers.swap_remove(index);
                }
                if parkers.is_empty() {
                    registry.remove(&(self.pid, key));
                }
            }
        }
    }
}

/// Sleep until woken (or `timeout`); returns whether woken.
pub fn park(timeout: std::time::Duration) -> bool {
    PARKER.with(|parker| {
        let woken = parker.woken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = parker.wake.wait_timeout_while(woken, timeout, |w| !*w).unwrap_or_else(|p| p.into_inner());
        let woken = std::mem::replace(&mut *woken, false);
        count(3, 1);
        count(4, woken as u64);
        woken
    })
}

/// Wake the threads waiting for `key` of process `pid`.
pub fn wake(pid: u32, key: u64) {
    let parkers: Vec<Arc<Parker>> = registry().get(&(pid, key)).cloned().unwrap_or_default();
    count(2, parkers.len() as u64);
    for parker in parkers {
        parker.unpark();
    }
}

/// Have each process waiting on shared objects look at them: one of its
/// waiting threads (which takes in pipe data and notes ended processes for
/// the whole process, waking the threads that wait for them by key).
/// Waking all of them woke a hundred threads of Firefox at each message.
fn wake_shared() {
    let parkers: Vec<Arc<Parker>> = registry()
        .iter()
        .filter(|((_, key), _)| *key == KEY_SHARED)
        .filter_map(|(_, parkers)| parkers.first().cloned())
        .collect();
    count(1, parkers.len() as u64);
    for parker in parkers {
        parker.unpark();
    }
}
