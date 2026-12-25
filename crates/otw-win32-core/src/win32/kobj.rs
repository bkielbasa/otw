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

pub mod directory;
pub mod exported;

/// Handles to shared objects start here (a process's own handles stay
/// far below).
pub const FIRST_HANDLE: u32 = 0x00A0_0000;

/// ... and stay below this one: about four million handles a process may
/// have open here at once (#1479). Each process has its own values (they
/// are keyed by process), handed out again once closed as its own handles'
/// are (`handle_values`); all in use is ERROR_NO_SYSTEM_RESOURCES, never
/// a value another range (the console's, the registry's, a desktop's) has.
pub const END_HANDLE: u32 = FIRST_HANDLE + 0x100_0000;

/// The memory of a section made with SEC_RESERVE (the .NET runtime's
/// 2 TiB section for its executable memory, mapped twice): only the 64 KiB
/// pieces views were made of exist, made as they are first mapped.
pub type Pieces = Arc<Mutex<std::collections::BTreeMap<u64, Arc<SharedMemory>>>>;

/// The size of a reserved section's pieces: the allocation granularity
/// views are placed at.
pub const PIECE: u64 = 0x1_0000;

#[derive(Clone)]
pub enum Object {
    /// `protect`: CreateFileMapping's page protection (PAGE_READONLY…),
    /// without its SEC_ flags.
    Section { memory: Arc<SharedMemory>, size: u64, protect: u32 },
    /// A section made with SEC_RESERVE: its memory comes in pieces.
    ReservedSection { pieces: Pieces, size: u64, protect: u32 },
    /// One end of a pipe (0 the server's, 1 the client's).
    PipeEnd { pipe: u64, side: usize },
    /// A process (a handle another process was given to it).
    Process { pid: u32 },
    /// An open file another process passed on: the receiving process
    /// takes it into its own file table when it first uses the handle.
    File { file: Arc<std::fs::File>, path: Vec<u8> },
    /// A job object: processes grouped to be watched and ended together.
    Job { job: u64 },
    /// An event processes share: named (CreateEvent with a name, any
    /// process opening the name), or one a process gave another a handle
    /// to (DuplicateHandle). Its state lives here, for all of them.
    Event { manual: bool, signaled: bool },
    /// A mutex processes share, as an event: owned by a thread (ids are
    /// system-wide) of process `owner_pid`, `count` times; `abandoned` from
    /// when its owner ended holding it until a wait takes it
    /// (WAIT_ABANDONED).
    Mutex { owner: u32, owner_pid: u32, count: u32, abandoned: bool },
    /// A semaphore processes share, as an event.
    Semaphore { count: u32, max: u32 },
    /// A waitable timer: signalled from its due time (`clock::uptime_ms`,
    /// the same for every process); an auto-reset one is taken by a wait
    /// and, if periodic, set again (#306).
    Timer { manual: bool, due: Option<u64>, period: u64 },
    /// An access token of its own (CreateRestrictedToken, DuplicateToken,
    /// OpenThreadToken): any process with a handle sees the same token.
    Token { token: Box<crate::win32::security::Token> },
    /// A process's own token (OpenProcessToken): changes to it change
    /// what the process runs as.
    ProcessToken { pid: u32 },
    /// A thread (thread ids are system-wide, `tid`) of process `pid`, a
    /// handle to which a process gave another (#1400): signalled once the
    /// thread ends. The receiving process takes it in as a thread handle
    /// of its own when it first uses it (`ipc::adopt_files`).
    Thread { id: u32, pid: u32 },
    /// A file's mapping (`xp`) a process gave another (#1400): the file (a handle of the mapping's own), its name, the
    /// mapping's size and page protection. The receiving process takes it
    /// in as a mapping of its own when it first uses it; its views are
    /// read from the file, as the giver's are (what a view of the giver's
    /// wrote reaches them once it reached the file, #1369).
    FileMapping { file: Arc<std::fs::File>, path: Vec<u8>, size: u32, protect: u32 },
    /// A leaf's object a process gave another (a socket, #1551): `kind`
    /// what it is, `object` the leaf's own, type-erased (the core never
    /// names the leaf's types). The receiving process's leaf takes it in
    /// when the process first uses the handle (`ipc::adopt_files`); it goes
    /// with its last holder, a handle here or a process's leaf.
    Leaf { kind: &'static str, object: LeafObject },
    /// A mailslot's own handle (CreateMailslot, #1853): `slot` in
    /// `mailslots`, which goes with its last handle.
    Mailslot { slot: u64 },
    /// A handle CreateFile opened to a mailslot, to write to it (`write`:
    /// with GENERIC_WRITE).
    MailslotFile { slot: u64, write: bool },
    /// A handle CreateFile opened to a drive's volume or the disk (#1990):
    /// `data` with a right to read or write its sectors.
    Volume { device: crate::win32::ipc::volume::Device, data: bool },
}

/// A leaf's object shared between processes ([`Object::Leaf`]).
pub type LeafObject = Arc<dyn std::any::Any + Send + Sync>;

impl std::fmt::Debug for Object {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Object::Section { size, .. } => write!(f, "Section({size:#x})"),
            Object::ReservedSection { size, .. } => write!(f, "ReservedSection({size:#x})"),
            Object::PipeEnd { pipe, side } => write!(f, "PipeEnd({pipe}, {side})"),
            Object::Process { pid } => write!(f, "Process({pid})"),
            Object::File { path, .. } => write!(f, "File({})", String::from_utf8_lossy(path)),
            Object::Job { job } => write!(f, "Job({job})"),
            Object::Event { manual, signaled } => write!(f, "Event(manual {manual}, signaled {signaled})"),
            Object::Mutex { owner, owner_pid, count, abandoned } => write!(f, "Mutex(owner {owner} of {owner_pid}, count {count}, abandoned {abandoned})"),
            Object::Semaphore { count, max } => write!(f, "Semaphore({count} of {max})"),
            Object::Timer { manual, due, period } => write!(f, "Timer(manual {manual}, due {due:?}, period {period})"),
            Object::Token { token } => write!(f, "Token({})", token.user.name),
            Object::ProcessToken { pid } => write!(f, "ProcessToken({pid})"),
            Object::Thread { id, pid } => write!(f, "Thread({id} of {pid})"),
            Object::FileMapping { path, size, .. } => write!(f, "FileMapping({}, {size:#x})", String::from_utf8_lossy(path)),
            Object::Leaf { kind, .. } => write!(f, "Leaf({kind})"),
            Object::Mailslot { slot } => write!(f, "Mailslot({slot})"),
            Object::MailslotFile { slot, write } => write!(f, "MailslotFile({slot}, write {write})"),
            Object::Volume { device, data } => write!(f, "Volume({device:?}, data {data})"),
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
    /// PIPE_TYPE_MESSAGE: what is written goes as messages (#1518).
    pub message: bool,
    /// A message pipe's messages waiting for each side, what is left of
    /// each (they add up to `inbound`'s; `ipc::message`).
    pub messages: [VecDeque<usize>; 2],
    /// Each side's handle state: PIPE_NOWAIT (1), PIPE_READMODE_MESSAGE (2).
    pub mode: [u32; 2],
    /// The server's out and in buffer sizes (the client's reads and the
    /// server's: a PIPE_NOWAIT write that does not fit writes nothing).
    pub sizes: [u32; 2],
    /// The instances its name may have (GetNamedPipeInfo).
    pub max_instances: u32,
    /// Writes into each side larger than the room its buffer had: in the
    /// pipe, their writers wait (`ipc::quota`, #1542).
    pub stalled: [VecDeque<Stalled>; 2],
    /// The processes whose waiting write a read just ended: the reader
    /// wakes them (`wake_writers`) once it lets go of the objects.
    pub wake: Vec<u32>,
    /// DisconnectNamedPipe: this server end until its next ConnectNamedPipe, or what its client's handles were moved to (`ipc::disconnect`, #1571).
    pub disconnected: bool,
    /// CreateNamedPipe's default timeout, 0 for 50 ms (WaitNamedPipe's NMPWAIT_USE_DEFAULT_WAIT, #1577).
    pub timeout: u32,
    /// Its name as CreateNamedPipe was given it, from the backslash after
    /// `\\.\pipe` (`\crashpad_1_AB`; `name` is lower-case), which
    /// GetFileInformationByHandleEx's FileNameInfo gives (#1869); empty for
    /// an anonymous pipe.
    pub shown: String,
    /// The processes of its ends: the server's (its maker's) and its
    /// client's (0 until one opens it), which GetNamedPipeClientProcessId
    /// and GetNamedPipeServerProcessId give (#1853).
    pub pids: [u32; 2],
    /// The reads waiting for each side, and how many of its bytes in
    /// `inbound` writes handed to them as they came (`ipc::handed`,
    /// #1905): a disconnect leaves those to their readers.
    pub readers: [Vec<Reader>; 2],
    pub handed: [usize; 2],
    /// Its client as the server may impersonate it (#2210).
    pub client: crate::win32::ipc::impersonate::Client,
}

/// A read waiting on a pipe end (`ipc::handed`): its process, its thread
/// (or OVERLAPPED), the bytes it asked for, whether a write handed it its
/// data yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reader {
    pub pid: u32,
    pub key: u32,
    pub len: u32,
    pub served: bool,
    /// Ended by an empty message: it reads 0 bytes (#2210).
    pub empty: bool,
}

/// A write that did not fit in its reader's buffer (`ipc::quota`): its
/// bytes are in the pipe; it is done once no more of them are unread
/// than the buffer holds.
#[derive(Debug, Clone, Default)]
pub struct Stalled {
    pub id: u64,
    /// The process, thread and handle that made it; whether it blocks its
    /// thread (no OVERLAPPED).
    pub pid: u32,
    pub thread: u32,
    pub handle: u32,
    pub blocking: bool,
    /// Its length.
    pub len: usize,
    /// The bytes waiting for the side up to its end (its own unread ones
    /// and all written before), once it is in the pipe.
    pub ahead: usize,
    /// Its bytes while it waits behind another such write to go in.
    pub queued: Option<Vec<u8>>,
    /// Cancelled before it was done: its unread bytes were taken back.
    pub cancelled: bool,
    /// Its writer was woken for its end (`Pipe::wake`).
    pub woken: bool,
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
    /// Its program's file name (`NAME.EXE`), for traces; empty when not
    /// known.
    pub image: String,
    /// Its runner let it go (`spawn::ended_pid`): its script given back,
    /// its handles closed, it does nothing more. A process another ended
    /// has ended (`exit`) before that.
    pub released: bool,
    /// When it was made and when it ended (Unix microseconds; 0 while it
    /// runs): GetProcessTimes of a handle to it once it ended (#2046).
    pub started: i64,
    pub ended_at: i64,
    /// Its program is for the GUI subsystem (Some(true)), a console one
    /// (Some(false)), or not known: what WaitForInputIdle asks (#1786).
    pub gui: Option<bool>,
}

/// What a job's completion port is told (JOB_OBJECT_MSG_*).
pub const JOB_MSG_NEW_PROCESS: u32 = 6;
pub const JOB_MSG_EXIT_PROCESS: u32 = 7;
pub const JOB_MSG_ABNORMAL_EXIT_PROCESS: u32 = 8;
pub const JOB_MSG_ACTIVE_PROCESS_ZERO: u32 = 4;

/// A job object.
#[derive(Debug, Default)]
pub struct Job {
    /// The completion port its messages go to: (process, port, key).
    pub port: Option<(u32, u32, u64)>,
    /// The processes put in it.
    pub members: Vec<u32>,
    /// Its limits and UI restrictions (`sandbox::job`).
    pub limits: crate::win32::sandbox::job::Limits,
}

/// A top-level window as other processes see it: `FindWindow` looks
/// through every process's top-level windows (Firefox's second instance
/// finds the running one's remote window by its class, #120).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopLevel {
    pub hwnd: u32,
    pub pid: u32,
    pub class: String,
    pub title: String,
    /// A message-only window (made with HWND_MESSAGE as its parent):
    /// `FindWindow` passes over it, `FindWindowEx(HWND_MESSAGE, ...)`
    /// looks only among those.
    pub message_only: bool,
    /// Another window owns it (a popup made with an owner): a posted
    /// broadcast passes over it (#871).
    pub owned: bool,
}

/// A completion packet for a port of another process: (port, bytes,
/// key, overlapped).
pub type Packet = (u32, u32, u64, u64);

/// Packets waiting to be taken by their process (a cheap check before
/// taking the lock).
static PACKETS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Default)]
pub struct Kernel {
    objects: HashMap<u64, Object>,
    next_object: u64,
    /// (process, handle) to object.
    handles: HashMap<(u32, u32), u64>,
    /// Handles marked inheritable, by process.
    inheritable: std::collections::HashSet<(u32, u32)>,
    /// How each shared timer was last set or cancelled, by object: a
    /// number that changes with every SetWaitableTimer and
    /// CancelWaitableTimer through any handle in any process. A
    /// completion routine belongs to the setting that gave it (#330).
    timer_sets: HashMap<u64, u64>,
    next_timer_set: u64,
    /// Handles another process closed with DUPLICATE_CLOSE_SOURCE, kept
    /// (`revoke`) until their own process closes them too (#335).
    revoked: std::collections::HashSet<(u32, u32)>,
    /// The access of handles granted less than every right, by (process,
    /// handle), with whether it is a section's (`sync::access` keeps a
    /// section's apart): the handle's own, so that it goes with the handle
    /// into another process (DuplicateHandle, inheritance) and another
    /// process can duplicate it out (#1380). A duplicate starts with its
    /// source's; `sync::access` sets what DuplicateHandle granted.
    access: HashMap<(u32, u32), (bool, u32)>,
    /// The access of handles to open files (`Object::File`), by (process,
    /// handle): the handle's granted mask (#1400: `sync::access::file_of`).
    /// A duplicate starts with its source's; none: every right, as before.
    file_access: HashMap<(u32, u32), u32>,
    /// Pipe ends opened without overlapped I/O (CreatePipe's; a
    /// CreateNamedPipe or CreateFile without FILE_FLAG_OVERLAPPED), by
    /// object: its duplicates and inherited handles are the same open end
    /// and so synchronous too. CreateIoCompletionPort refuses them (#1251);
    /// an end not here (made some other way) binds.
    synchronous: std::collections::HashSet<u64>,
    /// Pipe ends bound to a completion port, by object: the port's process,
    /// the port and the key. The binding is the open end's, so a read or a
    /// write through any handle to it (a duplicate, an inherited handle)
    /// posts to that port with that key (#1258); binding one again
    /// (through any handle, in any process) is refused (#1251).
    bindings: HashMap<u64, (u32, u32, u64)>,
    /// Pipe ends whose operations done in the call post no packet
    /// (FILE_SKIP_COMPLETION_PORT_ON_SUCCESS), by object: set through any
    /// handle to the end (#1258).
    skip_on_success: std::collections::HashSet<u64>,
    /// Each process's handle values here: handed out, closed and handed
    /// out again (#1479, `handle_values`).
    values: HashMap<u32, crate::win32::handle_values::KernelHandles>,
    /// Values handed out again whose process may still have their closed
    /// mark, by process (`take_reissued`).
    reissued: HashMap<u32, Vec<u32>>,
    pub pipes: HashMap<u64, Pipe>,
    /// The mailslots (`ipc::mailslot`, #1853), by id.
    pub mailslots: HashMap<u64, crate::win32::ipc::mailslot::Mailslot>,
    pub processes: HashMap<u32, Process>,
    /// Each process's priority class set (SetPriorityClass, CreateProcess'
    /// flags, its parent's; `procs::priority`, #1853); none: NORMAL.
    pub priorities: HashMap<u32, u32>,
    /// Named objects (sections, jobs, events, mutexes, semaphores: one
    /// namespace), by [`object_name`].
    names: HashMap<String, u64>,
    pub jobs: HashMap<u64, Job>,
    /// Threads to wake once the lock is let go: (process, park key).
    woken: Vec<(u32, u64)>,
    /// Objects and pipes gone whose security (`object_acl`'s, kept by id)
    /// goes once the lock is let go (#1504).
    gone: Vec<u64>,
    /// Completion packets for ports, by the process that has the port.
    packets: HashMap<u32, Vec<Packet>>,
    /// Each process's slot in window handles (see [`window_process`]).
    slots: HashMap<u32, u32>,
    /// The windows there are, each with its process and the thread that
    /// made it (0: not known yet, the process's first thread).
    windows: HashMap<u32, (u32, u32)>,
    /// The top-level windows there are, oldest first, with what
    /// `FindWindow` in another process looks them up by (see
    /// [`TopLevel`]).
    top_levels: Vec<TopLevel>,
    next_slot: u32,
    /// Window messages for windows of each process, from other processes.
    pub inbox: HashMap<u32, VecDeque<crate::win32::xmsg::Message>>,
    /// The answers to messages sent to another process's window, by
    /// message, once its window procedure returned.
    pub replies: HashMap<u64, crate::win32::xmsg::Reply>,
    /// Sent messages whose senders stopped waiting (timed out).
    pub abandoned: std::collections::HashSet<u64>,
    pub next_message: u64,
    /// Window messages registered by name (RegisterWindowMessage): the
    /// same number in every process.
    pub window_messages: HashMap<String, u32>,
    /// Scripted input programs gave back when they ended, for the process
    /// each goes back to (see `spawn`).
    pub scripts: HashMap<u32, crate::win32::spawn::Script>,
    /// The processes lent scripted input with something left to do (see
    /// `spawn::script_held`): the headless runner waits for them after
    /// its first program ends (#87).
    pub script_holders: std::collections::BTreeSet<u32>,
    /// The tokens threads impersonate (SetThreadToken), by (process,
    /// thread): a parent sets its suspended child's first.
    pub thread_tokens: HashMap<(u32, u32), crate::win32::security::Token>,
    /// What each process runs as, for other processes to look at
    /// (OpenProcessToken of another process).
    pub process_tokens: HashMap<u32, crate::win32::security::Token>,
    /// Who has the foreground window (`foreground`).
    pub foreground: crate::win32::foreground::Foreground,
    /// Threads whose input `AttachThreadInput` joined: (attached, to).
    pub input_attached: Vec<(u32, u32)>,
    /// Windows of one process shown in another's (`embed`).
    pub embed: crate::win32::embed::Shared,
    /// The desktop's Z order: the programs' order and their windows
    /// (`zorder`, #1846).
    pub stack: crate::win32::zorder::Stack,
}

static KERNEL: OnceLock<Mutex<Kernel>> = OnceLock::new();

fn kernel() -> MutexGuard<'static, Kernel> {
    KERNEL
        .get_or_init(|| Mutex::new(Kernel::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// [`with`], unless the kernel's objects are locked now (by this thread
/// too: the file layer tells of a change from wherever it makes it, a
/// handle's file dropped here among them, #1831): None then.
pub fn try_with<R>(f: impl FnOnce(&mut Kernel) -> R) -> Option<R> {
    let (result, woken, gone) = {
        let mut kernel = match KERNEL.get_or_init(|| Mutex::new(Kernel::default())).try_lock() {
            Ok(kernel) => kernel,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        let result = f(&mut kernel);
        (result, kernel.take_woken(), core::mem::take(&mut kernel.gone))
    };
    for (pid, key) in woken {
        wake(pid, key);
    }
    for id in gone {
        crate::win32::security::object_acl::forget(&crate::win32::security::object_acl::Object::Kernel(id));
    }
    Some(result)
}

/// How many handles are revoked (`Kernel::revoke`): a process looks for
/// its own among them only while there are any.
static REVOKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many handles have an access of their own here (`Kernel::access`):
/// a process looks there only while there are any.
static ACCESS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether a handle to an open file was ever given an access here
/// (`Kernel::file_access`): a process looks there only then.
static FILE_ACCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a file handle may have an access here (`Kernel::file_access`).
pub fn any_file_access() -> bool {
    FILE_ACCESS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether any handle has an access of its own here (`Kernel::access`).
pub fn any_access() -> bool {
    ACCESS.load(std::sync::atomic::Ordering::Relaxed) != 0
}

/// Whether any process has a revoked handle (`Kernel::revoke`).
pub fn any_revoked() -> bool {
    REVOKED.load(std::sync::atomic::Ordering::Relaxed) != 0
}

/// What OutputDebugString found of a debug monitor
/// (`Kernel::debug_monitor_write`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugMonitor {
    /// None listens.
    None,
    /// One listens, but has not taken the last string yet.
    Busy,
    /// The string is in its buffer.
    Written,
}

/// The most of a debug string a monitor's 4 KiB buffer takes (after the
/// process id, before the NUL).
pub const DEBUG_MONITOR_TEXT: usize = 4096 - 4 - 1;

/// Whether an object was ever named DBWIN_*: a debug monitor may listen
/// (OutputDebugString without the process's lock looks no further when
/// none ever did, #256, #285).
static DBWIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a debug monitor may listen (see `DBWIN`).
pub fn debug_monitor_maybe() -> bool {
    DBWIN.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// Each unit test's foreground (they run side by side, and there is
    /// one foreground for every process: one test's window took it from
    /// another's, or was refused it while another test's process had it,
    /// #1025, #1096).
    static TEST_FOREGROUND: core::cell::Cell<crate::win32::foreground::Foreground> = core::cell::Cell::new(Default::default());
    /// Each unit test's desktop Z order, for the same reason (#1846).
    static TEST_STACK: core::cell::RefCell<crate::win32::zorder::Stack> = core::cell::RefCell::new(Default::default());
}

/// Work on the shared state.
pub fn with<R>(f: impl FnOnce(&mut Kernel) -> R) -> R {
    let (result, woken, gone) = {
        let mut kernel = kernel();
        #[cfg(any(test, feature = "testing"))]
        let test = crate::unit_tests();
        #[cfg(any(test, feature = "testing"))]
        if test {
            kernel.foreground = TEST_FOREGROUND.with(|fg| fg.get());
            kernel.stack = TEST_STACK.with(|stack| stack.take());
        }
        let result = f(&mut kernel);
        #[cfg(any(test, feature = "testing"))]
        if test {
            TEST_FOREGROUND.with(|fg| fg.set(kernel.foreground));
            TEST_STACK.with(|stack| *stack.borrow_mut() = core::mem::take(&mut kernel.stack));
        }
        (result, kernel.take_woken(), core::mem::take(&mut kernel.gone))
    };
    for (pid, key) in woken {
        wake(pid, key);
    }
    for id in gone {
        crate::win32::security::object_acl::forget(&crate::win32::security::object_acl::Object::Kernel(id));
    }
    result
}

/// The completion packets other processes' ends left for `pid`'s ports.
pub fn take_packets(pid: u32) -> Vec<Packet> {
    if PACKETS.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        return Vec::new();
    }
    with(|k| {
        let packets = k.packets.remove(&pid).unwrap_or_default();
        PACKETS.fetch_sub(packets.len(), std::sync::atomic::Ordering::SeqCst);
        packets
    })
}

/// How many processes other processes (or the desktop) ended: the kernel
/// takes a CPU running program code back when it changes, so that the
/// threads of one ended while it computed stop.
pub static TERMINATIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether a process was ever given a handle to another's thread here
/// (`Kernel::thread_handle`): a thread's end looks for its waiters only
/// then.
static THREADS_GIVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Thread `id` ended: see [`Kernel::thread_ended`].
pub fn thread_ended(id: u32) {
    if THREADS_GIVEN.load(std::sync::atomic::Ordering::Relaxed) {
        with(|k| k.thread_ended(id));
    }
}

/// Process `pid` ended with `code`: see [`Kernel::end`].
pub fn end(pid: u32, code: u32) -> bool {
    with(|k| k.end(pid, code))
}

/// How many values are in `Kernel::reissued` (a call looks there only
/// while there are any).
static REISSUED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The values of `pid`'s handles here handed out again since it last
/// asked, that it still has (#1479): their closed marks go
/// (`handle_values::forget_reissued`).
pub fn take_reissued(pid: u32) -> Vec<u32> {
    if REISSUED.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    with(|k| {
        let values = k.reissued.remove(&pid).unwrap_or_default();
        REISSUED.fetch_sub(values.len(), std::sync::atomic::Ordering::Relaxed);
        values.into_iter().filter(|&value| k.handles.contains_key(&(pid, value))).collect()
    })
}

impl Kernel {
    /// A value for a new handle of `pid`'s here (#1479): one of its own
    /// that nothing names, a closed one again after the quarantine
    /// (`handle_values`); None when every one is in use.
    fn new_handle(&mut self, pid: u32) -> Option<u32> {
        let values = self.values.entry(pid).or_insert_with(crate::win32::handle_values::KernelHandles::shared);
        loop {
            let (value, again) = values.next_value()?;
            // (One a handle has already: an inherited handle's, at its
            // parent's value.)
            if self.handles.contains_key(&(pid, value)) || self.revoked.contains(&(pid, value)) {
                continue;
            }
            if again {
                self.reissued.entry(pid).or_default().push(value);
                REISSUED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            return Some(value);
        }
    }

    /// `pid` closed its `value` here and nothing of its own names it any
    /// more (`handle_values::closed`): it goes back to be handed out again,
    /// unless a handle here still has it. Whether it did.
    pub fn give_back(&mut self, pid: u32, value: u32) -> bool {
        if self.names(pid, value) {
            return false;
        }
        self.values.get_mut(&pid).is_some_and(|values| values.give_back(value))
    }

    /// Whether `pid`'s `value` went back and waits to be handed out again.
    pub fn is_back(&self, pid: u32, value: u32) -> bool {
        self.values.get(&pid).is_some_and(|values| values.is_back(value))
    }

    /// `pid`'s values here below `limit` only (a test's small table).
    #[cfg(any(test, feature = "testing"))]
    pub fn limit_values(&mut self, pid: u32, limit: u32) {
        self.values.entry(pid).or_insert_with(crate::win32::handle_values::KernelHandles::shared).set_limit(limit);
    }

    /// A new object and `pid`'s first handle to it; None when all of
    /// `pid`'s values are in use (ERROR_NO_SYSTEM_RESOURCES, #1479).
    pub fn create(&mut self, pid: u32, object: Object) -> Option<u32> {
        let handle = self.new_handle(pid)?;
        self.next_object += 1;
        let id = self.next_object;
        if let Object::PipeEnd { pipe, side } = &object {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] += 1;
            }
        }
        self.objects.insert(id, object);
        self.handles.insert((pid, handle), id);
        Some(handle)
    }

    pub fn get(&self, pid: u32, handle: u32) -> Option<&Object> {
        self.objects.get(self.handles.get(&(pid, handle))?)
    }

    pub fn get_mut(&mut self, pid: u32, handle: u32) -> Option<&mut Object> {
        let id = *self.handles.get(&(pid, handle))?;
        self.objects.get_mut(&id)
    }

    pub fn owns(&self, pid: u32, handle: u32) -> bool {
        self.handles.contains_key(&(pid, handle)) && !self.revoked.contains(&(pid, handle))
    }

    /// Another process closed `pid`'s handle to a shared event, mutex,
    /// semaphore or timer (DuplicateHandle with DUPLICATE_CLOSE_SOURCE):
    /// it is no longer `pid`'s to use or pass on, but the object stays
    /// reachable through it until `pid` itself closes it (`sync`'s
    /// `closed_elsewhere`): a wait under way there holds it, as on
    /// Windows (#335).
    pub fn revoke(&mut self, pid: u32, handle: u32) {
        if self.handles.contains_key(&(pid, handle)) && self.revoked.insert((pid, handle)) {
            self.inheritable.remove(&(pid, handle));
            REVOKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Whether `pid` has a handle `handle` here, revoked or not (#1466:
    /// a value of the process's own an object was shared at is not handed
    /// out again while it is).
    pub fn names(&self, pid: u32, handle: u32) -> bool {
        self.handles.contains_key(&(pid, handle)) || self.revoked.contains(&(pid, handle))
    }

    /// Whether `pid`'s handle was revoked (`revoke`).
    pub fn revoked(&self, pid: u32, handle: u32) -> bool {
        self.revoked.contains(&(pid, handle))
    }

    /// Give `target` a handle to the object behind `pid`'s `handle`
    /// (numbered `value` when given, as an inherited handle keeps its
    /// number).
    pub fn duplicate(&mut self, pid: u32, handle: u32, target: u32, value: Option<u32>) -> Option<u32> {
        if self.revoked.contains(&(pid, handle)) {
            return None;
        }
        let id = *self.handles.get(&(pid, handle))?;
        // (None: all of `target`'s values in use, #1479.)
        let new = match value {
            // (Its fresh values from above it: closed, it goes back and
            // comes out again as any of its values, its closed mark
            // forgotten then.)
            Some(value) => {
                self.values.entry(target).or_insert_with(crate::win32::handle_values::KernelHandles::shared).reserve_through(value);
                value
            }
            None => self.new_handle(target)?,
        };
        if let Some(Object::PipeEnd { pipe, side }) = self.objects.get(&id) {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] += 1;
            }
        }
        self.handles.insert((target, new), id);
        if let Some(&access) = self.access.get(&(pid, handle)) {
            self.set_access(target, new, Some(access));
        }
        if let Some(&access) = self.file_access.get(&(pid, handle)) {
            self.file_access.insert((target, new), access);
        }
        Some(new)
    }

    /// Keep `access` (the granted mask; None: every right) as `pid`'s
    /// handle `handle`'s to an open file (`file_access`).
    pub fn set_file_access(&mut self, pid: u32, handle: u32, access: Option<u32>) {
        if access.is_some() {
            FILE_ACCESS.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        match access {
            Some(access) => self.file_access.insert((pid, handle), access),
            None => self.file_access.remove(&(pid, handle)),
        };
    }

    /// `pid`'s handle `handle`'s access to an open file, if it was given
    /// one (`file_access`).
    pub fn file_access(&self, pid: u32, handle: u32) -> Option<u32> {
        self.file_access.get(&(pid, handle)).copied()
    }

    /// Keep `access` (whether a section's, the granted mask) as `pid`'s
    /// `handle`'s, None for every right (see `access`).
    pub fn set_access(&mut self, pid: u32, handle: u32, access: Option<(bool, u32)>) {
        let before = match access {
            Some(access) => self.access.insert((pid, handle), access),
            None => self.access.remove(&(pid, handle)),
        };
        match (before.is_some(), access.is_some()) {
            (false, true) => ACCESS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            (true, false) => ACCESS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed),
            _ => 0,
        };
    }

    /// `pid`'s `handle`'s access, if it was granted less than every right
    /// (see `access`).
    pub fn access(&self, pid: u32, handle: u32) -> Option<(bool, u32)> {
        self.access.get(&(pid, handle)).copied()
    }

    /// Close `pid`'s handle. Returns whether it was one of these.
    pub fn close(&mut self, pid: u32, handle: u32) -> bool {
        let Some(id) = self.handles.remove(&(pid, handle)) else {
            return false;
        };
        if let Some(values) = self.reissued.get_mut(&pid) {
            let before = values.len();
            values.retain(|&value| value != handle);
            REISSUED.fetch_sub(before - values.len(), std::sync::atomic::Ordering::Relaxed);
        }
        self.inheritable.remove(&(pid, handle));
        self.set_access(pid, handle, None);
        self.file_access.remove(&(pid, handle));
        if self.revoked.remove(&(pid, handle)) {
            REVOKED.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(Object::PipeEnd { pipe, side }) = self.objects.get(&id) {
            if let Some(p) = self.pipes.get_mut(pipe) {
                p.handles[*side] = p.handles[*side].saturating_sub(1);
                if p.handles[*side] == 0 {
                    p.closed[*side] = true;
                }
            }
        }
        if !self.handles.values().any(|&other| other == id) {
            self.synchronous.remove(&id);
            self.bindings.remove(&id);
            self.skip_on_success.remove(&id);
            self.forget_object(id);
        }
        true
    }

    /// The last handle to object `id`, in any process, closed: the object
    /// goes, and its name with it (#1504). An event, mutex, semaphore or
    /// timer lives while a process has a handle to it; then its name is
    /// free again (the next CreateMutex of a single-instance guard's name
    /// makes a new one, without ERROR_ALREADY_EXISTS). A section's name
    /// goes with its last handle too, even while a view of it is mapped
    /// (OpenFileMapping: ERROR_FILE_NOT_FOUND, CreateFileMapping a new
    /// one, `sec1504-windows.txt`); the views hold its memory (each one
    /// its `SharedMemory` or pieces) until they are unmapped. A file or a
    /// file's mapping another process gave lets go of its host file
    /// (#1500). A pipe goes once neither of its ends has a handle. A
    /// process's or a thread's object is only a handle's target: the
    /// process itself is kept in `processes`.
    fn forget_object(&mut self, id: u64) {
        let Some(object) = self.objects.remove(&id) else {
            return;
        };
        self.timer_sets.remove(&id);
        self.names.retain(|_, named| *named != id);
        // Its security, once the lock is let go (`with`).
        self.gone.push(id);
        match object {
            // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE ends its processes.
            Object::Job { job } => {
                if let Some(job) = self.jobs.remove(&job) {
                    crate::win32::sandbox::job::closed(self, job);
                }
            }
            Object::PipeEnd { pipe, .. } => {
                if self.pipes.get(&pipe).is_some_and(|p| p.handles == [0, 0]) {
                    self.pipes.remove(&pipe);
                    self.gone.push(pipe);
                }
            }
            // A mailslot goes with its own last handle: a handle written
            // through ends then (`api1884.c` `ms-write after-close`).
            Object::Mailslot { slot } => {
                self.mailslots.remove(&slot);
            }
            _ => {}
        }
    }

    /// Whether object `id` is there (a test's look at what a close left).
    #[cfg(any(test, feature = "testing"))]
    pub fn has_object(&self, id: u64) -> bool {
        self.objects.contains_key(&id)
    }

    /// Whether pipe `id` is there.
    #[cfg(any(test, feature = "testing"))]
    pub fn has_pipe(&self, id: u64) -> bool {
        self.pipes.contains_key(&id)
    }

    /// `pid`'s `handle` was opened without overlapped I/O (see
    /// `synchronous`).
    pub fn set_synchronous(&mut self, pid: u32, handle: u32) {
        if let Some(&id) = self.handles.get(&(pid, handle)) {
            self.synchronous.insert(id);
        }
    }

    /// Whether `pid`'s `handle` was opened without overlapped I/O, through
    /// any handle to the same object.
    pub fn is_synchronous(&self, pid: u32, handle: u32) -> bool {
        self.handles.get(&(pid, handle)).is_some_and(|id| self.synchronous.contains(id))
    }

    /// The synchronous pipe end (file object) behind `pid`'s `handle`, and
    /// how many handles of any process it has (`ipc::turn`, #1578).
    pub fn synchronous_pipe_end(&self, pid: u32, handle: u32) -> Option<(u64, usize)> {
        let id = *self.handles.get(&(pid, handle))?;
        (self.synchronous.contains(&id) && matches!(self.objects.get(&id), Some(Object::PipeEnd { .. }))).then(|| (id, self.handles.values().filter(|&&o| o == id).count()))
    }

    /// Bind the object behind `pid`'s `handle` to `pid`'s `port` with
    /// `key`: false when it was bound already (see `bindings`).
    pub fn bind_port(&mut self, pid: u32, handle: u32, port: u32, key: u64) -> bool {
        let Some(&id) = self.handles.get(&(pid, handle)) else {
            return false;
        };
        if self.bindings.contains_key(&id) {
            return false;
        }
        self.bindings.insert(id, (pid, port, key));
        true
    }

    /// Whether the object behind `pid`'s `handle` is bound to a completion
    /// port.
    pub fn port_bound(&self, pid: u32, handle: u32) -> bool {
        self.handles.get(&(pid, handle)).is_some_and(|id| self.bindings.contains_key(id))
    }

    /// The port the object behind `pid`'s `handle` is bound to (its
    /// process, the port, the key) and whether it skips the packets of
    /// operations done in the call.
    pub fn binding(&self, pid: u32, handle: u32) -> Option<((u32, u32, u64), bool)> {
        let id = self.handles.get(&(pid, handle))?;
        Some((*self.bindings.get(id)?, self.skip_on_success.contains(id)))
    }

    /// FILE_SKIP_COMPLETION_PORT_ON_SUCCESS for the object behind `pid`'s
    /// `handle` (for good: no mode clears it).
    pub fn skip_on_success(&mut self, pid: u32, handle: u32) {
        if let Some(&id) = self.handles.get(&(pid, handle)) {
            self.skip_on_success.insert(id);
        }
    }

    /// `pid`'s completion port `port` is closed and nothing of the
    /// process's own posts to it or waits on it (#1490): whether nothing
    /// here posts to it either (an open pipe end or file bound to it, a
    /// job whose messages go there). If so it is forgotten here: its
    /// packets not taken in yet are dropped, as a closed port's are on
    /// Windows, and the pipe ends tied to it wake its value's waiters no
    /// more (the value may become another object's).
    pub fn let_go_port(&mut self, pid: u32, port: u32) -> bool {
        let ours = |&(owner, bound, _): &(u32, u32, u64)| owner == pid && bound == port;
        if self.bindings.values().any(ours) || self.jobs.values().any(|job| job.port.as_ref().is_some_and(ours)) {
            return false;
        }
        for pipe in self.pipes.values_mut() {
            for side in &mut pipe.ports {
                if *side == Some((pid, port)) {
                    *side = None;
                }
            }
        }
        if let Some(packets) = self.packets.get_mut(&pid) {
            let before = packets.len();
            packets.retain(|packet| packet.0 != port);
            PACKETS.fetch_sub(before - packets.len(), std::sync::atomic::Ordering::SeqCst);
        }
        true
    }

    /// Queue a completion packet for `owner`'s port (it takes it in when
    /// its threads next look) and wake that port's waiters.
    pub fn post_packet(&mut self, owner: u32, packet: Packet) {
        self.post(owner, packet);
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

    /// Give `pid` a handle to the named object, if there is one (and a
    /// value for it, #1479).
    pub fn named(&mut self, pid: u32, name: &str) -> Option<u32> {
        let id = *self.names.get(name)?;
        if !self.objects.contains_key(&id) {
            self.names.remove(name);
            return None;
        }
        let handle = self.new_handle(pid)?;
        self.handles.insert((pid, handle), id);
        Some(handle)
    }

    /// The id of the object named `name` (as [`object_name`] gives it).
    pub fn named_id(&self, name: &str) -> Option<u64> {
        self.names.get(name).copied().filter(|id| self.objects.contains_key(id))
    }

    /// Name the object behind `pid`'s handle.
    pub fn name(&mut self, pid: u32, handle: u32, name: &str) {
        if let Some(&id) = self.handles.get(&(pid, handle)) {
            if name.starts_with("DBWIN_") {
                DBWIN.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.names.insert(name.to_string(), id);
        }
    }

    /// The live object named `name`.
    fn named_object(&self, name: &str) -> Option<(u64, &Object)> {
        let id = *self.names.get(name)?;
        Some((id, self.objects.get(&id)?))
    }

    /// OutputDebugString's part for a debug monitor (DbgView and the like,
    /// #285): if a monitor listens (a section named DBWIN_BUFFER and the
    /// events DBWIN_BUFFER_READY and DBWIN_DATA_READY exist) and its buffer
    /// is free (BUFFER_READY set, which this takes), process `pid` and the
    /// ANSI string `text` go into the buffer (the id, then at most 4091
    /// bytes and a NUL: 4 KiB in all) and DATA_READY is set, as Windows'
    /// OutputDebugStringA does. All under this lock: no other writer comes
    /// in between (Windows holds the DBWinMutex mutex for it).
    pub fn debug_monitor_write(&mut self, pid: u32, text: &[u8]) -> DebugMonitor {
        let Some((_, Object::Section { memory, .. })) = self.named_object("DBWIN_BUFFER") else {
            return DebugMonitor::None;
        };
        let memory = memory.clone();
        let (Some((ready, Object::Event { .. })), Some((data, Object::Event { .. }))) = (self.named_object("DBWIN_BUFFER_READY"), self.named_object("DBWIN_DATA_READY")) else {
            return DebugMonitor::None;
        };
        let Some(Object::Event { manual, signaled }) = self.objects.get_mut(&ready) else {
            return DebugMonitor::None;
        };
        if !*signaled {
            return DebugMonitor::Busy;
        }
        if !*manual {
            *signaled = false;
        }
        let text = &text[..text.len().min(DEBUG_MONITOR_TEXT)];
        let mut record = pid.to_le_bytes().to_vec();
        record.extend_from_slice(text);
        record.push(0);
        memory.write_at(0, &record);
        if let Some(Object::Event { signaled, .. }) = self.objects.get_mut(&data) {
            *signaled = true;
        }
        self.wake_waiters(data);
        DebugMonitor::Written
    }

    /// A handle in `owner` to process `pid` (None: no value left, #1479).
    pub fn process_handle(&mut self, owner: u32, pid: u32) -> Option<u32> {
        self.create(owner, Object::Process { pid })
    }

    /// Whether another live process holds a handle to process `pid` with
    /// `right` (PROCESS_DUP_HANDLE: it could duplicate any of `pid`'s
    /// objects out of it, #1465): one of these (a copy it was given, one
    /// it inherited) or one of its own (`exported`: OpenProcess, the
    /// handle CreateProcess gave a parent).
    pub fn held_by_another(&self, pid: u32, right: u32) -> bool {
        let alive = |holder: u32| holder != pid && self.processes.get(&holder).is_none_or(|p| p.exit.is_none());
        let here = self.handles.iter().any(|(&(holder, handle), id)| {
            matches!(self.objects.get(id), Some(Object::Process { pid: target }) if *target == pid)
                && alive(holder)
                && self.access.get(&(holder, handle)).is_none_or(|&(_, granted)| granted & right != 0)
        });
        // (`exported`'s lock is taken under this one, never the other way.)
        here || exported::holders_of(pid, right).into_iter().any(alive)
    }

    /// The handles process `pid` has to objects kept here.
    /// The handles process `pid` has to objects kept here.
    pub fn handles_of(&self, pid: u32) -> Vec<u32> {
        self.handles.keys().filter(|(p, _)| *p == pid).map(|&(_, h)| h).collect()
    }

    pub fn handle_count(&self, pid: u32) -> usize {
        self.handles.keys().filter(|(p, _)| *p == pid).count()
    }

    /// Close every handle of a process that ended (its file locks go
    /// too; the mutexes its threads held are abandoned first).
    pub fn close_all(&mut self, pid: u32) {
        self.abandon(|_, owner_pid| owner_pid == pid);
        // Its writes still waiting to be read end first: what of them is
        // unread goes (`ipc::quota`, #1542).
        for pipe in self.pipes.values_mut() {
            pipe.writer_gone(pid);
        }
        let handles: Vec<u32> = self.handles.keys().filter(|(p, _)| *p == pid).map(|&(_, h)| h).collect();
        for handle in handles {
            self.close(pid, handle);
        }
        crate::win32::locks::with(|locks| locks.release(pid, None));
        crate::win32::shares::release(pid, None);
        // Its own handles others could duplicate out of it (#1429).
        exported::forget_process(pid);
        // And its values here (#1479): a handle given it later starts
        // them again, past any it has.
        self.values.remove(&pid);
        if let Some(values) = self.reissued.remove(&pid) {
            REISSUED.fetch_sub(values.len(), std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// A new mailslot's id.
    pub fn new_mailslot(&mut self, slot: crate::win32::ipc::mailslot::Mailslot) -> u64 {
        self.next_object += 1;
        let id = self.next_object;
        self.mailslots.insert(id, slot);
        id
    }

    pub fn new_pipe(&mut self, name: &str) -> u64 {
        self.next_object += 1;
        let id = self.next_object;
        self.pipes.insert(id, Pipe { name: name.to_ascii_lowercase(), ..Pipe::default() });
        id
    }

    /// A pipe of that name waiting for a client: the first made of those,
    /// always the same one (`pipe1518.c inst3-client-info`: the client of
    /// three instances, of 512, 256 and 512 bytes, had 512; one picked in
    /// the map's order sometimes had the second's).
    pub fn listening_pipe(&self, name: &str) -> Option<u64> {
        let name = name.to_ascii_lowercase();
        self.pipes.iter().filter(|(_, p)| p.name == name && !p.connected && !p.closed[0] && !p.disconnected).map(|(&id, _)| id).min()
    }

    /// The handles to side `side` of pipe `from` are to that side of `to` from now on (`ipc::disconnect`, #1571).
    pub fn move_pipe_end(&mut self, from: u64, side: usize, to: u64) {
        for object in self.objects.values_mut() {
            if let Object::PipeEnd { pipe, side: s } = object {
                if *pipe == from && *s == side {
                    *pipe = to;
                }
            }
        }
    }

    pub fn pipe_exists(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        self.pipes.values().any(|p| p.name == name && !p.closed[0])
    }

    /// A new job object and `pid`'s handle to it (None: no value left,
    /// #1479).
    pub fn new_job(&mut self, pid: u32) -> Option<u32> {
        self.next_object += 1;
        let job = self.next_object;
        let handle = self.create(pid, Object::Job { job })?;
        self.jobs.insert(job, Job::default());
        Some(handle)
    }

    /// The job behind `pid`'s handle.
    pub fn job(&mut self, pid: u32, handle: u32) -> Option<&mut Job> {
        let job = match self.get(pid, handle)? {
            Object::Job { job } => *job,
            _ => return None,
        };
        self.jobs.get_mut(&job)
    }

    /// Put process `member` in the job behind `pid`'s handle. A process
    /// that has already ended is reported ended at once (a short-lived
    /// child may be gone before its parent puts it in a job).
    pub fn assign(&mut self, pid: u32, handle: u32, member: u32) -> bool {
        let Some(Object::Job { job }) = self.get(pid, handle) else {
            return false;
        };
        let job = *job;
        self.join(job, member);
        true
    }

    /// Put process `member` in job `job` (its port is told).
    pub fn join(&mut self, job: u64, member: u32) {
        let Some(entry) = self.jobs.get_mut(&job) else {
            return;
        };
        if !entry.members.contains(&member) {
            entry.members.push(member);
        }
        let port = entry.port;
        if let Some((owner, port, key)) = port {
            self.post(owner, (port, JOB_MSG_NEW_PROCESS, key, member as u64));
        }
        if let Some(code) = self.processes.get(&member).and_then(|p| p.exit) {
            self.report_exit(member, code);
        }
    }

    /// End the processes of the job behind `pid`'s handle (they exit
    /// with `code`). Returns them.
    pub fn terminate_job(&mut self, pid: u32, handle: u32, code: u32) -> Option<Vec<u32>> {
        let members = self.job(pid, handle)?.members.clone();
        let mut ended = Vec::new();
        for member in members {
            let alive = self.processes.get(&member).is_some_and(|p| p.exit.is_none());
            if alive {
                if let Some(process) = self.processes.get_mut(&member) {
                    process.terminated = true;
                }
                self.end(member, code);
                ended.push(member);
            }
        }
        Some(ended)
    }

    /// Process `pid` ended with `code` (unless it had already): its exit
    /// code for those who wait for it, its files' locks and share modes
    /// released, and word to the completion ports
    /// of the jobs it is in. Returns whether it had not ended before.
    pub fn end(&mut self, pid: u32, code: u32) -> bool {
        let Some(process) = self.processes.get_mut(&pid) else {
            return false;
        };
        if process.exit.is_some() {
            return false;
        }
        process.exit = Some(code);
        process.ended_at = crate::win32::clock::now_us();
        let terminated = process.terminated;
        crate::win32::tid::process_ended(pid);
        // The threads of every process waiting on a handle to it here
        // (#1403: one another process gave theirs) are woken, once the
        // lock is let go.
        // (And on a handle to one of its threads, #1400: they ended too.)
        let handles_to_it: Vec<u64> = self.objects.iter().filter(|(_, o)| matches!(o, Object::Process { pid: p } | Object::Thread { pid: p, .. } if *p == pid)).map(|(&id, _)| id).collect();
        for id in handles_to_it {
            self.wake_waiters(id);
        }
        if terminated {
            // Its threads may be running program code on a CPU: the kernel
            // looks again (`TERMINATIONS`).
            TERMINATIONS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ENDED_BY_ANOTHER.lock().unwrap_or_else(|p| p.into_inner()).push(pid);
        }
        // What was sent to its windows goes unanswered; they are gone.
        crate::win32::xmsg::process_ended(self, pid);
        // It had the foreground: the window that had it before gets it
        // (#1812). (Its windows are forgotten either way.)
        let had_foreground = self.foreground.pid == pid && self.foreground.hwnd != 0;
        if had_foreground {
            self.foreground.hwnd = 0;
            self.hand_on(pid, 0);
        } else {
            for entry in self.foreground.recent.iter_mut().filter(|e| e.0 == pid) {
                *entry = (0, 0);
            }
        }
        // Its low-level hooks go; nobody waits for them (#803).
        crate::win32::llhook::process_ended(pid);
        // And its raw input registrations (#1612).
        crate::win32::rawinput::registry::process_ended(pid);
        self.embed.process_ended(pid);
        self.windows.retain(|_, (owner, _)| *owner != pid);
        self.top_levels.retain(|w| w.pid != pid);
        self.stack.forget(pid);
        // A screen mode it showed and did not keep goes with it.
        crate::win32::adapter::process_ended(pid);
        // So does what it asked SetThreadExecutionState for.
        crate::win32::power::process_ended(pid);
        // And its sound.
        crate::audio::mixer::with(|mixer| mixer.close_owner(pid));
        crate::audio::input::with(|recorder| recorder.close_owner(pid));
        // And its window station and desktop handles.
        crate::win32::sandbox::process_ended(pid);
        // And what SetProcessInformation set for it.
        crate::win32::nt6::win10::forget(pid);
        // Its files are closed: their locks and share modes go (a
        // process another ended keeps them in the way no longer).
        crate::win32::locks::with(|locks| locks.release(pid, None));
        crate::win32::shares::release(pid, None);
        self.report_exit(pid, code);
        true
    }

    /// Tell the jobs `pid` is in that it ended (and the ones it was the
    /// last live process of that they have none left).
    fn report_exit(&mut self, pid: u32, code: u32) {
        let message = if code & 0xC000_0000 == 0xC000_0000 { JOB_MSG_ABNORMAL_EXIT_PROCESS } else { JOB_MSG_EXIT_PROCESS };
        let mut posts = Vec::new();
        for job in self.jobs.values() {
            let Some((owner, port, key)) = job.port else { continue };
            if !job.members.contains(&pid) {
                continue;
            }
            posts.push((owner, (port, message, key, pid as u64)));
            let none_left = job.members.iter().all(|m| self.processes.get(m).is_none_or(|p| p.exit.is_some()));
            if none_left {
                posts.push((owner, (port, JOB_MSG_ACTIVE_PROCESS_ZERO, key, 0)));
            }
        }
        for (owner, packet) in posts {
            self.post(owner, packet);
        }
    }

    /// Queue a packet for a port of process `owner` (it takes it in when
    /// its threads next look, [`take_packets`]).
    fn post(&mut self, owner: u32, packet: Packet) {
        self.packets.entry(owner).or_default().push(packet);
        PACKETS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.woken.push((owner, KEY_HANDLE | packet.0 as u64));
    }

    /// The waiters to wake for what was just posted (woken once the lock
    /// is let go).
    pub(crate) fn take_woken(&mut self) -> Vec<(u32, u64)> {
        std::mem::take(&mut self.woken)
    }

    /// A process id for a new process.
    pub fn new_pid(&mut self, parent: u32, suspended: bool) -> u32 {
        // From the counter thread ids come from too (`tid`).
        let pid = crate::win32::tid::next_id();
        self.processes.insert(pid, Process { suspended, parent, started: crate::win32::clock::now_us(), ..Process::default() });
        // An IDLE or BELOW_NORMAL parent's class is its child's
        // (`api1884.c` `prio-get in-child`, #1853).
        if let Some(&class) = self.priorities.get(&parent).filter(|&&class| class == 0x40 || class == 0x4000) {
            self.priorities.insert(pid, class);
        }
        self.new_slot(pid);
        // It joins its parent's jobs, desktop and what CreateProcess asked.
        crate::win32::sandbox::born(self, parent, pid);
        pid
    }

    /// Give `pid` a slot in window handles: the next one no running
    /// process has (slot 0 is the first program's of the Linux runner).
    fn new_slot(&mut self, pid: u32) {
        for _ in 0..HWND_SLOTS {
            self.next_slot = self.next_slot % (HWND_SLOTS - 1) + 1;
            let taken = self.slots.get(&self.next_slot).is_some_and(|owner| self.processes.get(owner).is_some_and(|p| p.exit.is_none()));
            if !taken {
                break;
            }
        }
        self.slots.insert(self.next_slot, pid);
    }

    /// The slot of `pid`'s window handles.
    pub fn slot(&self, pid: u32) -> u32 {
        self.slots.iter().find(|(_, &owner)| owner == pid).map(|(&slot, _)| slot).unwrap_or(0)
    }

    /// The process a window belongs to (None: no such window).
    pub fn window_process(&self, hwnd: u32) -> Option<u32> {
        self.windows.get(&hwnd).map(|&(pid, _)| pid)
    }

    /// The thread that made a window (None: no such window, or its thread
    /// not noted).
    pub fn window_thread(&self, hwnd: u32) -> Option<u32> {
        self.windows.get(&hwnd).map(|&(_, thread)| thread).filter(|&thread| thread != 0)
    }

    /// A window `pid` made.
    pub fn add_window(&mut self, hwnd: u32, pid: u32) {
        self.windows.insert(hwnd, (pid, 0));
    }

    /// Note which thread made window `hwnd` (its process's
    /// `GetWindowThreadProcessId` answer to other processes).
    pub fn set_window_thread(&mut self, hwnd: u32, thread: u32) {
        if let Some(entry) = self.windows.get_mut(&hwnd) {
            entry.1 = thread;
        }
    }

    /// Process `pid` ended with what is left of the scripted input it was
    /// lent: it goes to its parent, or the nearest ancestor still running
    /// when the parent has ended too (none: it is dropped).
    pub fn give_back_script(&mut self, pid: u32, script: crate::win32::spawn::Script) {
        let mut to = self.processes.get(&pid).map_or(0, |p| p.parent);
        for _ in 0..64 {
            match self.processes.get(&to) {
                Some(process) if process.exit.is_some() => to = process.parent,
                Some(_) => break,
                // The headless runner's first program (`tid::first_program`,
                // no longer 1 since #1931) is not among the processes
                // started; 0 is no process. (#2034: with `1` here, the
                // input an elevated or helper child gave back to it was
                // dropped, and msiexec's last message box waited for an
                // Enter that never came.)
                None => {
                    if to != crate::win32::tid::first_program() {
                        return;
                    }
                    break;
                }
            }
        }
        let slot = self.scripts.entry(to).or_default();
        // (An empty one, from a process that had handed its script on,
        // leaves what waits there as it is.)
        if !script.commands.is_empty() || script.wait != 0 || script.until.is_some() {
            slot.commands.extend(script.commands);
            slot.wait = script.wait;
            slot.until = script.until;
        }
        self.woken.push((to, KEY_MESSAGES));
    }

    /// Wake `pid`'s threads that wait for messages (or scripted input).
    pub fn wake_messages(&mut self, pid: u32) {
        self.woken.push((pid, KEY_MESSAGES));
    }

    /// Whether `pid` can answer a message: it runs.
    pub fn answers(&self, pid: u32) -> bool {
        self.running(pid)
    }

    /// The processes that have windows.
    pub fn window_owners(&self) -> Vec<u32> {
        let mut pids: Vec<u32> = self.windows.values().map(|&(pid, _)| pid).collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// A window that was destroyed.
    pub fn remove_window(&mut self, hwnd: u32) {
        self.windows.remove(&hwnd);
        self.embed.window_gone(hwnd);
        self.top_levels.retain(|w| w.hwnd != hwnd);
    }

    /// Note a top-level window for other processes' `FindWindow`.
    pub fn add_top_level(&mut self, window: TopLevel) {
        self.top_levels.retain(|w| w.hwnd != window.hwnd);
        self.top_levels.push(window);
    }

    /// The top-level windows of process `pid` that are not message-only,
    /// oldest first: what the end of the session asks (#51).
    pub fn top_levels_of(&self, pid: u32) -> Vec<u32> {
        self.top_levels.iter().filter(|w| w.pid == pid && !w.message_only).map(|w| w.hwnd).collect()
    }

    /// The windows of the processes other than `me` that a broadcast
    /// reaches (#871), each with its process, the newest first: the
    /// top-level windows that are not message-only, of processes that
    /// run; a posted one (`posted`) only those no window owns. As
    /// measured on Windows (scripts/windows-oracle/sendmsg.c `broadcast`).
    pub fn broadcast_targets(&self, me: u32, posted: bool) -> Vec<(u32, u32)> {
        self.top_levels
            .iter()
            .rev()
            .filter(|w| w.pid != me && !w.message_only && !(posted && w.owned) && self.running(w.pid) && self.windows.contains_key(&w.hwnd))
            .map(|w| (w.hwnd, w.pid))
            .collect()
    }

    /// A top-level window's title changed.
    /// The foreground window's class and title, when it is a top-level
    /// window there is (the scripted input's `f` step).
    pub fn foreground_top_level(&self) -> Option<(String, String)> {
        let hwnd = self.foreground.hwnd;
        self.top_levels.iter().find(|w| hwnd != 0 && w.hwnd == hwnd).map(|w| (w.class.clone(), w.title.clone()))
    }

    pub fn set_top_level_title(&mut self, hwnd: u32, title: &str) {
        if let Some(window) = self.top_levels.iter_mut().find(|w| w.hwnd == hwnd) {
            window.title = title.to_string();
        }
    }

    /// `FindWindow` / `FindWindowEx` among the top-level windows of the
    /// processes other than `me` that run: the newest first (the top of
    /// the z-order), after `after` when it is one of them, the class
    /// (case-insensitive) and the title asked for, message-only windows
    /// or the others. 0: none.
    pub fn find_top_level(&self, me: u32, after: u32, message_only: bool, class: Option<&str>, title: Option<&str>) -> u32 {
        let mut windows = self
            .top_levels
            .iter()
            .rev()
            .filter(|w| w.pid != me && w.message_only == message_only && self.running(w.pid) && self.windows.contains_key(&w.hwnd));
        if after != 0 && self.top_levels.iter().any(|w| w.hwnd == after) && !windows.by_ref().any(|w| w.hwnd == after) {
            return 0;
        }
        windows
            .find(|w| class.is_none_or(|c| w.class.eq_ignore_ascii_case(c)) && title.is_none_or(|t| w.title == t))
            .map(|w| w.hwnd)
            .unwrap_or(0)
    }

    /// Whether process `pid` runs (the Linux runner's first program, 1,
    /// is not among the processes started).
    /// Whether a program the first one started (or one of theirs) still
    /// runs with the scripted input it was lent (see `spawn`).
    pub fn script_held(&self) -> bool {
        self.script_held_under(crate::win32::tid::first_program())
    }

    /// [`script_held`](Self::script_held), of the programs `root` started
    /// (directly or not). `root` itself may have ended and be among the
    /// processes by then (`spawn::top_program_ended`, #1786): the walk up
    /// stops at it, not at the first process no table has.
    pub fn script_held_under(&self, root: u32) -> bool {
        self.script_holders.iter().any(|&pid| {
            let running = self.processes.get(&pid).is_some_and(|p| p.exit.is_none());
            running && pid != root && crate::win32::foreground::descends(self, pid, root)
        })
    }

    /// The processes `root` started, and those they started, at any depth,
    /// that still run: resumed and not ended. One created suspended that
    /// nobody resumed runs no code and is not counted (it would never end
    /// on its own once the processes that could resume it are gone).
    pub fn descendants_running(&self, root: u32) -> Vec<u32> {
        let mut found: Vec<u32> = self
            .processes
            .iter()
            .filter(|(_, p)| p.exit.is_none() && !p.suspended)
            .map(|(&pid, _)| pid)
            .filter(|&pid| {
                let mut ancestor = pid;
                for _ in 0..64 {
                    match self.processes.get(&ancestor) {
                        Some(process) if process.parent == root => return true,
                        Some(process) if process.parent != ancestor => ancestor = process.parent,
                        _ => return false,
                    }
                }
                false
            })
            .collect();
        found.sort_unstable();
        found
    }

    pub fn running(&self, pid: u32) -> bool {
        match self.processes.get(&pid) {
            Some(process) => process.exit.is_none(),
            None => pid == crate::win32::tid::first_program(),
        }
    }

    /// Share `pid`'s event, mutex or semaphore `handle` (its own handle,
    /// kept by number) with other processes: its state (`object`) moves
    /// here.
    pub fn share(&mut self, pid: u32, handle: u32, object: Object) {
        if self.handles.contains_key(&(pid, handle)) {
            return;
        }
        self.next_object += 1;
        let id = self.next_object;
        self.objects.insert(id, object);
        self.handles.insert((pid, handle), id);
    }

    /// Share `pid`'s event `handle` with other processes ([`Kernel::share`]).
    pub fn share_event(&mut self, pid: u32, handle: u32, manual: bool, signaled: bool) {
        self.share(pid, handle, Object::Event { manual, signaled });
    }

    /// Whether `pid`'s handle is to a shared event.
    pub fn is_event(&self, pid: u32, handle: u32) -> bool {
        matches!(self.get(pid, handle), Some(Object::Event { .. }))
    }

    /// What kind of shared synchronisation object `pid`'s handle is to,
    /// if it is one.
    pub fn sync_kind(&self, pid: u32, handle: u32) -> Option<crate::win32::sync::ObjectKind> {
        use crate::win32::sync::ObjectKind;
        match self.get(pid, handle)? {
            Object::Event { .. } => Some(ObjectKind::Event),
            Object::Mutex { .. } => Some(ObjectKind::Mutex),
            Object::Semaphore { .. } => Some(ObjectKind::Semaphore),
            Object::Timer { .. } => Some(ObjectKind::Timer),
            _ => None,
        }
    }

    /// SetWaitableTimer (`due` in `clock::uptime_ms`, then every `period`
    /// ms) or CancelWaitableTimer (`due` None) on `pid`'s shared timer;
    /// its waiters in every process look again. Whether it is one.
    pub fn set_timer(&mut self, pid: u32, handle: u32, due: Option<u64>, period: u64) -> bool {
        let Some(&id) = self.handles.get(&(pid, handle)) else {
            return false;
        };
        let Some(Object::Timer { due: at, period: every, .. }) = self.objects.get_mut(&id) else {
            return false;
        };
        *at = due;
        *every = period;
        self.next_timer_set += 1;
        self.timer_sets.insert(id, self.next_timer_set);
        self.wake_waiters(id);
        true
    }

    /// The object behind `pid`'s handle (the same for every handle to it,
    /// in any process).
    pub fn object_id(&self, pid: u32, handle: u32) -> Option<u64> {
        self.handles.get(&(pid, handle)).copied()
    }

    /// The setting of shared timer `id` now (see `timer_sets`; 0 before
    /// the first): None once the timer is gone, its last handle closed.
    pub fn timer_setting(&self, id: u64) -> Option<u64> {
        matches!(self.objects.get(&id), Some(Object::Timer { .. })).then(|| self.timer_sets.get(&id).copied().unwrap_or(0))
    }

    /// When `pid`'s shared timer `handle` is due, if it is one that is set.
    pub fn timer_due(&self, pid: u32, handle: u32) -> Option<u64> {
        match self.get(pid, handle)? {
            Object::Timer { due, .. } => *due,
            _ => None,
        }
    }

    /// CreateEvent, CreateMutex or CreateSemaphore with a name (as
    /// [`object_name`] gives it) in process `pid`: a handle to the object
    /// of that name, made as `object` if there is none, with whether it
    /// was there already (ERROR_ALREADY_EXISTS; a mutex that was is not
    /// taken, whatever the call asked). A name another kind of object
    /// has: Err(ERROR_INVALID_HANDLE), as on Windows. No value left for
    /// the handle: Err(ERROR_NO_SYSTEM_RESOURCES) (#1479).
    pub fn create_sync(&mut self, pid: u32, name: &str, object: Object) -> Result<(u32, bool), u32> {
        use crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES;
        if let Some(&id) = self.names.get(name) {
            match self.objects.get(&id) {
                Some(there) if std::mem::discriminant(there) == std::mem::discriminant(&object) => {
                    let handle = self.new_handle(pid).ok_or(ERROR_NO_SYSTEM_RESOURCES)?;
                    self.handles.insert((pid, handle), id);
                    return Ok((handle, true));
                }
                Some(_) => return Err(ERROR_INVALID_HANDLE),
                None => {
                    self.names.remove(name);
                }
            }
        }
        let handle = self.create(pid, object).ok_or(ERROR_NO_SYSTEM_RESOURCES)?;
        self.name(pid, handle, name);
        Ok((handle, false))
    }

    /// OpenEvent, OpenMutex or OpenSemaphore: a handle in `pid` to the
    /// object named `name` ([`object_name`]), if it is of `kind`. Else the
    /// error: ERROR_FILE_NOT_FOUND (no such name) or ERROR_INVALID_HANDLE
    /// (another kind of object has it).
    pub fn open_sync(&mut self, pid: u32, name: &str, kind: crate::win32::sync::ObjectKind) -> Result<u32, u32> {
        let Some(handle) = self.named(pid, name) else {
            // (There, but no value left for a handle: #1479.)
            return Err(if self.named_id(name).is_some() { crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES } else { ERROR_FILE_NOT_FOUND });
        };
        if self.sync_kind(pid, handle) != Some(kind) {
            self.close(pid, handle);
            return Err(ERROR_INVALID_HANDLE);
        }
        Ok(handle)
    }

    /// Whether `pid`'s shared synchronisation object `handle` is
    /// signalled for `thread` (a mutex: free, or that thread's).
    pub fn sync_signaled(&self, pid: u32, handle: u32, thread: u32) -> Option<bool> {
        Some(match self.get(pid, handle)? {
            Object::Event { signaled, .. } => *signaled,
            Object::Mutex { owner, .. } => *owner == 0 || *owner == thread,
            Object::Semaphore { count, .. } => *count > 0,
            Object::Timer { due, .. } => due.is_some_and(|due| due <= crate::win32::clock::uptime_ms()),
            // A process another gave this one a handle to (#1403):
            // signalled once it has ended, and for good (the handle keeps
            // the process's exit code: `end` forgets no process).
            Object::Process { pid } => !self.running(*pid),
            // A thread another process gave it (#1400): once it has ended.
            Object::Thread { id, .. } => !crate::win32::tid::alive(*id),
            _ => return None,
        })
    }

    /// Whether `pid`'s handle is one a wait looks at here
    /// (`sync_signaled`): a shared event, mutex, semaphore or timer, or a
    /// process (#1403) or thread (#1400) another process gave it.
    pub fn waitable(&self, pid: u32, handle: u32) -> bool {
        self.sync_kind(pid, handle).is_some() || matches!(self.get(pid, handle), Some(Object::Process { .. } | Object::Thread { .. }))
    }

    /// A handle in `owner` to thread `id` of process `pid` (#1400); None:
    /// no value left (#1479).
    pub fn thread_handle(&mut self, owner: u32, id: u32, pid: u32) -> Option<u32> {
        THREADS_GIVEN.store(true, std::sync::atomic::Ordering::Relaxed);
        self.create(owner, Object::Thread { id, pid })
    }

    /// Thread `id` ended: the threads of every process waiting on a handle
    /// to it here are woken, once the lock is let go (#1400).
    pub fn thread_ended(&mut self, id: u32) {
        let handles_to_it: Vec<u64> = self.objects.iter().filter(|(_, o)| matches!(o, Object::Thread { id: t, .. } if *t == id)).map(|(&id, _)| id).collect();
        for object in handles_to_it {
            self.wake_waiters(object);
        }
    }

    /// A wait of `thread` of process `pid` that `handle` (signalled)
    /// ended takes it: an auto-reset event is reset, a mutex owned, a
    /// semaphore's count taken. Whether it was a mutex its owner had
    /// abandoned (WAIT_ABANDONED).
    pub fn sync_take(&mut self, pid: u32, handle: u32, thread: u32) -> bool {
        match self.get_mut(pid, handle) {
            Some(Object::Event { manual: false, signaled }) => *signaled = false,
            Some(Object::Mutex { owner, owner_pid, count, abandoned }) => {
                *owner = thread;
                *owner_pid = pid;
                *count += 1;
                return std::mem::replace(abandoned, false);
            }
            Some(Object::Semaphore { count, .. }) => *count = count.saturating_sub(1),
            Some(Object::Timer { manual: false, due, period }) => {
                *due = (*period > 0).then(|| due.unwrap_or(0) + *period);
            }
            _ => {}
        }
        false
    }

    /// Whether `pid`'s shared event is signalled; `take` resets an
    /// auto-reset one that is (a wait satisfied by it).
    pub fn event_signaled(&mut self, pid: u32, handle: u32, take: bool) -> Option<bool> {
        let id = *self.handles.get(&(pid, handle))?;
        match self.objects.get_mut(&id) {
            Some(Object::Event { manual, signaled }) => {
                let was = *signaled;
                if take && was && !*manual {
                    *signaled = false;
                }
                Some(was)
            }
            _ => None,
        }
    }

    /// Wake the threads of every process that wait on a handle to object
    /// `id` (once the lock is let go).
    fn wake_waiters(&mut self, id: u64) {
        let waiters: Vec<(u32, u64)> = self.handles.iter().filter(|(_, &o)| o == id).map(|(&(p, h), _)| (p, KEY_HANDLE | h as u64)).collect();
        self.woken.extend(waiters);
    }

    /// SetEvent (`Some(true)`), ResetEvent (`Some(false)`) or PulseEvent
    /// (`None`: set, its waiters woken, then reset by them or here) on
    /// `pid`'s shared event; the threads of every process with a handle
    /// to it that wait on it are woken. Whether it is one.
    pub fn set_event(&mut self, pid: u32, handle: u32, state: Option<bool>) -> bool {
        let Some(&id) = self.handles.get(&(pid, handle)) else {
            return false;
        };
        let Some(Object::Event { signaled, .. }) = self.objects.get_mut(&id) else {
            return false;
        };
        *signaled = state.unwrap_or(true);
        if *signaled || state.is_none() {
            self.wake_waiters(id);
        }
        true
    }

    /// ReleaseMutex by `thread` on `pid`'s shared mutex: `Some(false)` if
    /// the thread does not own it (ERROR_NOT_OWNER). Its last release
    /// frees it and wakes the waiters of every process. None: not a
    /// shared mutex.
    pub fn release_mutex(&mut self, pid: u32, handle: u32, thread: u32) -> Option<bool> {
        let id = *self.handles.get(&(pid, handle))?;
        let Some(Object::Mutex { owner, owner_pid, count, .. }) = self.objects.get_mut(&id) else {
            return None;
        };
        if *owner != thread || *count == 0 {
            return Some(false);
        }
        *count -= 1;
        if *count == 0 {
            *owner = 0;
            *owner_pid = 0;
            self.wake_waiters(id);
        }
        Some(true)
    }

    /// ReleaseSemaphore on `pid`'s shared semaphore: its count before, or
    /// Err past its maximum (ERROR_TOO_MANY_POSTS; nothing changes). None:
    /// not a shared semaphore.
    pub fn release_semaphore(&mut self, pid: u32, handle: u32, release: u32) -> Option<Result<u32, ()>> {
        let id = *self.handles.get(&(pid, handle))?;
        let Some(Object::Semaphore { count, max }) = self.objects.get_mut(&id) else {
            return None;
        };
        let previous = *count;
        if previous.checked_add(release).is_none_or(|after| after > *max) {
            return Some(Err(()));
        }
        *count += release;
        if release > 0 {
            self.wake_waiters(id);
        }
        Some(Ok(previous))
    }

    /// The shared mutexes held by threads that ended (`ended(owner,
    /// owner_pid)`) are abandoned: free, and the next wait to take one is
    /// told so (WAIT_ABANDONED). Their waiters, in every process, are
    /// woken.
    pub fn abandon(&mut self, ended: impl Fn(u32, u32) -> bool) {
        let mut freed = Vec::new();
        for (&id, object) in self.objects.iter_mut() {
            if let Object::Mutex { owner, owner_pid, count, abandoned } = object {
                if *owner != 0 && ended(*owner, *owner_pid) {
                    *owner = 0;
                    *owner_pid = 0;
                    *count = 0;
                    *abandoned = true;
                    freed.push(id);
                }
            }
        }
        for id in freed {
            self.wake_waiters(id);
        }
    }
}

/// ERROR_FILE_NOT_FOUND: no object of that name.
const ERROR_FILE_NOT_FOUND: u32 = 2;
/// ERROR_INVALID_HANDLE: the name is another kind of object's.
const ERROR_INVALID_HANDLE: u32 = 6;

/// The key of a named object (CreateEvent, CreateMutex, CreateSemaphore,
/// CreateFileMapping, CreateJobObject: one namespace for all of them):
/// the session's namespace for a name with no prefix or with `Local\`,
/// the system's for `Global\` (the prefixes in any case). The name itself
/// is compared case-sensitively, as on Windows.
pub fn object_name(name: &str) -> String {
    let prefix = |p: &str| name.get(..p.len()).is_some_and(|start| start.eq_ignore_ascii_case(p));
    if prefix("Global\\") {
        format!("Global\\{}", &name[7..])
    } else if prefix("Local\\") {
        name[6..].to_string()
    } else {
        name.to_string()
    }
}

/// The key of a named object a process in AppContainer `package` names
/// (None: a process in none), as [`object_name`] makes it for others.
/// Its own names, with no prefix or with `Local\`, are in its package's
/// directory (`\Sessions\<n>\AppContainerNamedObjects\<SID>` on
/// Windows), apart from its session's: a process in an AppContainer does
/// not meet the session's objects of the same names, and they do not
/// meet its. Anyone may name an object there in full, as
/// GetAppContainerNamedObjectPath gives the directory
/// (`AppContainerNamedObjects\<SID>\Name`): a broker makes the objects
/// its AppContainer's process opens so (#396).
///
/// Its `Global\` names, as the windows-latest runner showed (#449,
/// scripts/windows-oracle/namedsec.c `appcontainer-objects`, the kernel's
/// names of what its AppContainer processes made and opened): what it
/// makes is in its directory's own `Global` (`\Sessions\<n>\
/// AppContainerNamedObjects\<SID>\Global\Name`, a new object even where
/// `\BaseNamedObjects\Name` exists), and what it opens is that one if it
/// is there, else `\BaseNamedObjects\Name` (a shadow directory:
/// [`object_key_to_open`]).
pub fn object_name_in(name: &str, package: Option<&crate::win32::security::Sid>) -> String {
    const DIRECTORY: &str = "AppContainerNamedObjects\\";
    let prefix = |p: &str| name.get(..p.len()).is_some_and(|start| start.eq_ignore_ascii_case(p));
    if prefix(DIRECTORY) {
        // The SID in its standard spelling (`S-1-15-2-…`, any case given).
        let rest = &name[DIRECTORY.len()..];
        let (sid, object) = rest.split_once('\\').unwrap_or((rest, ""));
        let sid = crate::win32::security::Sid::parse(sid).map_or_else(|| sid.to_string(), |sid| sid.to_string());
        return format!("{DIRECTORY}{sid}\\{object}");
    }
    let key = object_name(name);
    match package {
        Some(package) => format!("{DIRECTORY}{package}\\{key}"),
        None => key,
    }
}

/// The global name an AppContainer's `Global\` key falls back to when
/// opened (`AppContainerNamedObjects\<SID>\Global\Name`: `Global\Name`),
/// None for any other key.
pub fn shadowed(key: &str) -> Option<String> {
    let rest = key.strip_prefix("AppContainerNamedObjects\\")?;
    let (_, rest) = rest.split_once('\\')?;
    rest.strip_prefix("Global\\").map(|name| format!("Global\\{name}"))
}

/// The key of the named object `name` that `ctx`'s process opens
/// (OpenEvent, OpenFileMapping, SetNamedSecurityInfo): [`object_name_for`]'s,
/// or for an AppContainer's `Global\` name that is not in its directory,
/// the global one (#449).
pub fn object_key_to_open(ctx: &crate::win32::ApiContext, name: &str) -> String {
    let key = object_name_for(ctx, name);
    match shadowed(&key) {
        Some(global) if with(|k| k.named_id(&key)).is_none() => global,
        _ => key,
    }
}

/// The session OTW's programs run in (ProcessIdToSessionId).
pub const SESSION: u32 = 1;

/// The key a pipe named `name` (`\\.\pipe\…` or `\\?\pipe\…`, any
/// case) is kept under, for a process in AppContainer `package` (None: in
/// none), as the windows-latest runner showed (#447,
/// scripts/windows-oracle/namedsec.c): an AppContainer's `LOCAL\` names
/// are in its package's directory of the pipe file system,
/// `\Device\NamedPipe\Sessions\<n>\AppContainerNamedObjects\<SID>\`,
/// which anyone may name in full (`\\.\pipe\Sessions\…`); for any
/// other process `LOCAL\` is part of the name, and an AppContainer's other
/// names are the pipe file system's own (where it may make no new pipe).
/// Lower case, `\\.\pipe\` first.
pub fn pipe_key_in(name: &str, package: Option<&crate::win32::security::Sid>) -> String {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix("\\\\.\\pipe\\").or_else(|| lower.strip_prefix("\\\\?\\pipe\\")).unwrap_or(&lower);
    match (package, rest.strip_prefix("local\\")) {
        (Some(package), Some(local)) => format!("{}{local}", pipe_directory(package)),
        _ => format!("\\\\.\\pipe\\{rest}"),
    }
}

/// The pipe directory of AppContainer `package` (#447), as a pipe key's
/// start: `\\.\pipe\sessions\<n>\appcontainernamedobjects\<sid>\`.
pub fn pipe_directory(package: &crate::win32::security::Sid) -> String {
    format!("\\\\.\\pipe\\sessions\\{SESSION}\\appcontainernamedobjects\\{}\\", package.to_string().to_ascii_lowercase())
}

impl Object {
    /// What CreateEvent and its kin open an object of this kind that is
    /// there already with: EVENT_ALL_ACCESS, MUTANT_ALL_ACCESS,
    /// SEMAPHORE_ALL_ACCESS, TIMER_ALL_ACCESS, SECTION_ALL_ACCESS.
    pub fn all_access(&self) -> u32 {
        match self {
            Object::Mutex { .. } => 0x1F_0001,
            Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. } => 0xF_001F,
            _ => 0x1F_0003,
        }
    }
}

/// How the generic rights of the kernel object `id` map to its own
/// (an event's, a mutex's, a section's…).
fn mapping_of(kernel: &Kernel, id: u64) -> crate::win32::security::object_acl::Mapping {
    use crate::win32::security::object_acl;
    match kernel.objects.get(&id) {
        Some(Object::Mutex { .. }) => object_acl::MUTANT_MAPPING,
        Some(Object::Semaphore { .. }) => object_acl::SEMAPHORE_MAPPING,
        // (A file's too: a named one's DACL is a section's, #1507.)
        Some(Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. }) => object_acl::SECTION_MAPPING,
        _ => object_acl::EVENT_MAPPING,
    }
}

/// Whether `ctx`'s process may have `desired` (specific or generic rights)
/// to the named object `key` it opened as `handle`: what the object's
/// DACL and mandatory label give its token (`object_acl::kernel_access`,
/// #438, #441, #447, #449). Objects made with no descriptor in the
/// session's namespace grant the session's logon SID, so the logged-on
/// user's unelevated processes open what the elevated ones made; in
/// `Global\` an elevated process's grant the unelevated ones only
/// reading and waiting. A sandbox's restricted token is checked a second
/// time with its restricting SIDs, and a Low one may not write to what
/// has no label (Medium). An AppContainer's token is checked as its user
/// and groups and again as its package and capabilities. The token is
/// the thread's, if it impersonates one (a sandboxed process starts on
/// its initial token).
///
/// What is in an AppContainer's own directory (`AppContainerNamedObjects\
/// <SID>`) its processes open fully: the directory hands SYSTEM,
/// Administrators, the logon SID and the package full access down to
/// everything made there, and Windows adds those entries even to a
/// descriptor given (a NULL DACL became the maker's default one with
/// them; #449: the elevated side's objects made there with no
/// descriptor, for Everyone only, and with a NULL DACL, were all opened
/// fully by the AppContainer, LPAC ones too).
pub fn may_open(ctx: &crate::win32::ApiContext, key: &str, handle: u32, desired: u32) -> bool {
    use crate::win32::security::object_acl;
    let token = crate::win32::security::handles::effective(ctx);
    let pid = ctx.shared.borrow().pid;
    if let Some(app_container) = &token.limits.app_container {
        if key.starts_with(&format!("AppContainerNamedObjects\\{}\\", app_container.package)) {
            return true;
        }
    }
    let Some((id, mapping)) = with(|k| k.object_id(pid, handle).map(|id| (id, mapping_of(k, id)))) else {
        return true;
    };
    let allowed = object_acl::kernel_access(&token, &object_acl::Object::Kernel(id), desired, mapping);
    if !allowed && std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] {key}'s DACL or label denies {} ({desired:#x})", token.user.name);
    }
    allowed
}

/// A named object `ctx`'s process just made as `handle` (`key` its name,
/// as [`object_name_for`] gives it), before its descriptor, if it was
/// given one, is applied: the security Windows gives one made without.
/// A process in an AppContainer: its token's default DACL, which grants
/// its package (#421). Any other: what `object_acl::named_object_dacl`
/// says for the namespace (#438). Below Medium, the creator's own level
/// as its label (#441).
pub fn secure_default(ctx: &crate::win32::ApiContext, key: &str, handle: u32) {
    use crate::win32::security::object_acl;
    let token = crate::win32::security::handles::effective(ctx);
    let pid = ctx.shared.borrow().pid;
    let Some((id, mapping)) = with(|k| k.object_id(pid, handle).map(|id| (id, mapping_of(k, id)))) else {
        return;
    };
    let dacl = match object_acl::lowbox_default_dacl(&token) {
        Some(dacl) => dacl,
        None => object_acl::named_object_dacl(&token, key.starts_with("Global\\"), mapping),
    };
    let object = object_acl::Object::Kernel(id);
    let _ = object_acl::set(object.clone(), Some(&dacl), false);
    if let Some(label) = object_acl::creator_label(&token) {
        object_acl::set_label(object, label);
    }
}

/// Whether `ctx`'s process may make a new named object `key` (as
/// [`object_name_for`] gives it): what the namespace's directory lets its
/// token make (`object_acl::may_create_named`, #441). A process in an
/// AppContainer makes its objects in its own directory, which lets it.
pub fn may_create_named(ctx: &crate::win32::ApiContext, key: &str) -> bool {
    let token = crate::win32::security::handles::effective(ctx);
    if token.limits.app_container.is_some() {
        return true;
    }
    let allowed = crate::win32::security::object_acl::may_create_named(&token, key.starts_with("Global\\"));
    if !allowed && std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] {} may not make {key} (its directory denies it)", token.user.name);
    }
    allowed
}

/// Whether `ctx`'s process may make a section in `Global\`
/// (`object_acl::may_create_global_section`, #438).
pub fn may_create_global_section(ctx: &crate::win32::ApiContext) -> bool {
    crate::win32::security::object_acl::may_create_global_section(&crate::win32::security::handles::effective(ctx))
}

/// The key of a named object `ctx`'s process names (see [`object_name_in`]).
pub fn object_name_for(ctx: &crate::win32::ApiContext, name: &str) -> String {
    let package = ctx.shared.borrow().token.limits.app_container.as_ref().map(|ac| ac.package.clone());
    object_name_in(name, package.as_ref())
}

/// Window handles carry their process's slot from this bit up.
pub const HWND_SLOT_SHIFT: u32 = 20;
/// Slots there are (window handles stay below 0x8000_0000).
const HWND_SLOTS: u32 = 0x800;

/// The slot of `pid`'s window handles.
pub fn window_slot(pid: u32) -> u32 {
    with(|k| k.slot(pid))
}

/// The process a window belongs to.
pub fn window_process(hwnd: u32) -> Option<u32> {
    with(|k| k.window_process(hwnd))
}

/// A window was destroyed.
pub fn remove_window(hwnd: u32) {
    with(|k| k.remove_window(hwnd));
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
    pid != crate::win32::tid::first_program() && with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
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

/// Processes another ended (TerminateProcess, a job, the end of a run)
/// since [`notify`] last looked: their CPUs are to be taken back from
/// their code.
static ENDED_BY_ANOTHER: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Note a change and wake the processes waiting for one. The CPUs of
/// those another ended meanwhile are taken back from their code: on the
/// Linux runner they end there (`SystemCalls::interrupted`, #770), the
/// bare-metal kernel's look at `TERMINATIONS`.
pub fn notify() {
    let ended = core::mem::take(&mut *ENDED_BY_ANOTHER.lock().unwrap_or_else(|p| p.into_inner()));
    for pid in ended {
        crate::kernel::memory::interrupt_process(pid);
    }
    changed();
    wake_shared();
}

fn changed() {
    count(0, 1);
    let (count, condvar) = changes();
    *count.lock().unwrap_or_else(|p| p.into_inner()) += 1;
    condvar.notify_all();
    wake(0, KEY_CHANGE);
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

/// Wake the processes whose write waiting for room a read just ended
/// (`Pipe::wake`, #1542), as `notify_pipe` wakes a pipe's readers: the
/// change count moves (a wait for a change ends) and one waiting thread of
/// each looks again.
pub fn wake_writers(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    changed();
    let parkers: Vec<Arc<Parker>> = {
        let registry = registry();
        pids.iter().filter_map(|&pid| registry.get(&(pid, KEY_SHARED)).and_then(|p| p.first().cloned())).collect()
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

/// Kinds of things a thread waits for, in the high bits of a park key:
/// above any user address (a 64-bit program's lock may be anywhere below
/// 2^48, Chromium's at 0x1984_000d_4018, #1982), so a key of a lock's
/// whole address keeps its kind.
pub const KEY_HANDLE: u64 = 1 << 56;
pub const KEY_SECTION: u64 = 2 << 56;
pub const KEY_SRW: u64 = 3 << 56;
pub const KEY_WAKE: u64 = 4 << 56;
pub const KEY_MESSAGES: u64 = 5 << 56;
/// Changes of the objects processes share (pipes, processes).
pub const KEY_SHARED: u64 = 6 << 56;
/// A call queued to a thread (QueueUserAPC), by thread id: its alertable
/// wait ends to make it.
pub const KEY_APC: u64 = 7 << 56;
/// Word for a thread itself (TerminateThread, #582), by thread id: its
/// wait ends, for it to end.
pub const KEY_THREAD: u64 = 8 << 56;
/// Any key of the process: the thread that runs the process's threads off
/// the CPU wakes whenever one of them is woken, whatever it waits for
/// (`sync::idle`, #2251).
pub const KEY_ANY: u64 = 9 << 56;
/// Something happened to a socket (`socket_activity`, #2254): one waiting
/// thread of each process whose network leaf watches sockets looks at
/// them for the whole process.
pub const KEY_SOCKET: u64 = 10 << 56;
/// ... and every thread waiting where it stands in a socket call of its
/// own (`select`, a blocking `recv`).
pub const KEY_SOCKET_WAIT: u64 = KEY_SOCKET | 1;
/// Any change of the shared objects (`changed`: what `generation`
/// counts), registered for process 0: a thread waiting where it stands
/// for one (`sync::wait_in_place`).
pub const KEY_CHANGE: u64 = 11 << 56;

mod net;
pub use net::{socket_activity, socket_generation};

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

/// The threads waiting, by (process, key); and the emptied lists of keys
/// no thread waits for any more, kept for the next key (#394: a wait
/// registers and withdraws its keys at every look at the state, and a
/// list made and freed for each was most of the waits' heap allocations).
#[derive(Default)]
struct Registry {
    waiting: HashMap<(u32, u64), Vec<Arc<Parker>>>,
    spare: Vec<Vec<Arc<Parker>>>,
}

/// Emptied lists `Registry` keeps at most.
const SPARE_LISTS: usize = 256;

impl core::ops::Deref for Registry {
    type Target = HashMap<(u32, u64), Vec<Arc<Parker>>>;
    fn deref(&self) -> &Self::Target {
        &self.waiting
    }
}

impl Registry {
    /// Note `parker` as waiting for `key` of process `pid`.
    fn add(&mut self, pid: u32, key: u64, parker: &Arc<Parker>) {
        let Registry { waiting, spare } = self;
        waiting.entry((pid, key)).or_insert_with(|| spare.pop().unwrap_or_default()).push(parker.clone());
    }

    /// `parker` waits for `key` of process `pid` no more.
    fn remove(&mut self, pid: u32, key: u64, parker: &Arc<Parker>) {
        let Some(parkers) = self.waiting.get_mut(&(pid, key)) else { return };
        if let Some(index) = parkers.iter().position(|p| Arc::ptr_eq(p, parker)) {
            parkers.swap_remove(index);
        }
        if parkers.is_empty() {
            if let Some(list) = self.waiting.remove(&(pid, key)) {
                if self.spare.len() < SPARE_LISTS {
                    self.spare.push(list);
                }
            }
        }
    }
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default())).lock().unwrap_or_else(|p| p.into_inner())
}

/// Wake the parkers `pick` chooses from the registry, unparked after its
/// lock is let go; up to eight without a list on the heap (#394).
fn unpark_picked(pick: impl FnOnce(&Registry, &mut dyn FnMut(&Arc<Parker>))) -> usize {
    let mut few: [Option<Arc<Parker>>; 8] = Default::default();
    let mut more: Vec<Arc<Parker>> = Vec::new();
    let mut n = 0;
    {
        let registry = registry();
        pick(&registry, &mut |parker| {
            match few.get_mut(n) {
                Some(slot) => *slot = Some(parker.clone()),
                None => more.push(parker.clone()),
            }
            n += 1;
        });
    }
    for parker in few.iter().flatten().chain(&more) {
        parker.unpark();
    }
    n
}

thread_local! {
    static PARKER: Arc<Parker> = Arc::new(Parker::default());
}

/// Registered interest of this host thread in some keys of a process; it
/// is withdrawn when dropped.
pub struct Interest<'a> {
    pid: u32,
    keys: &'a [u64],
    parker: Arc<Parker>,
}

/// Be woken by changes to `keys` of process `pid` (register before
/// looking at the state, so no change in between is missed). The keys are
/// borrowed: a wait registers the same ones at every look (#394).
pub fn interest(pid: u32, keys: &[u64]) -> Interest<'_> {
    let parker = PARKER.with(Arc::clone);
    let mut registry = registry();
    for &key in keys {
        registry.add(pid, key, &parker);
    }
    Interest { pid, keys, parker }
}

impl Drop for Interest<'_> {
    fn drop(&mut self) {
        let mut registry = registry();
        for &key in self.keys {
            registry.remove(self.pid, key, &self.parker);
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
        #[cfg(any(test, feature = "testing"))]
        PARKS.with(|parks| {
            let (by_wake, ran_out) = parks.get();
            parks.set((by_wake + woken as u32, ran_out + !woken as u32));
        });
        woken
    })
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static PARKS: core::cell::Cell<(u32, u32)> = core::cell::Cell::new((0, 0));
}

/// How many of this thread's parks a wake ended, and how many ran out:
/// what tells a test that a wake ended a park without measuring time.
#[cfg(any(test, feature = "testing"))]
pub fn parks_of_this_thread() -> (u32, u32) {
    PARKS.with(|parks| parks.get())
}

/// Whether a thread of process `pid` waits for `key` now (a test's look
/// that another process's thread has come into its wait, #2133).
#[cfg(any(test, feature = "testing"))]
pub fn waited_for(pid: u32, key: u64) -> bool {
    registry().get(&(pid, key)).is_some_and(|parkers| !parkers.is_empty())
}

/// Wake the threads waiting for `key` of process `pid`, and the one that
/// waits for any of its keys (`KEY_ANY`).
pub fn wake(pid: u32, key: u64) {
    let n = unpark_picked(|registry, unpark| registry.get(&(pid, key)).into_iter().chain(registry.get(&(pid, KEY_ANY))).flatten().for_each(unpark));
    count(2, n as u64);
}

/// Wake every thread of process `pid` that sleeps in a wait, whatever it
/// waits for: each looks again, and serves what another process asked of
/// it (`remote::serve`, #1450).
pub fn wake_process(pid: u32) {
    let n = unpark_picked(|registry, unpark| registry.iter().filter(|((p, _), _)| *p == pid).flat_map(|(_, parkers)| parkers).for_each(unpark));
    count(2, n as u64);
}

/// Wake one thread of process `pid` that sleeps in a wait, whichever: it
/// looks again, and serves what another process asked of its memory
/// before it sleeps again (`remote::serve`, #1528). One is enough: it
/// serves every request waiting; waking all of a process's hundred
/// threads for each ReadProcessMemory was a hundred looks for one answer.
pub fn wake_one_of_process(pid: u32) {
    let n = unpark_picked(|registry, unpark| {
        if let Some(parker) = registry.iter().filter(|((p, _), _)| *p == pid).flat_map(|(_, parkers)| parkers).next() {
            unpark(parker);
        }
    });
    count(2, n as u64);
}

/// Have each process waiting on shared objects look at them: one of its
/// waiting threads (which takes in pipe data and notes ended processes for
/// the whole process, waking the threads that wait for them by key).
/// Waking all of them woke a hundred threads of Firefox at each message.
fn wake_shared() {
    let n = unpark_picked(|registry, unpark| {
        registry.iter().filter(|((_, key), _)| *key == KEY_SHARED).filter_map(|(_, parkers)| parkers.first()).for_each(unpark)
    });
    count(1, n as u64);
}

#[cfg(test)]
#[path = "kobj_script_tests.rs"]
mod script_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A kernel with a parent (process 1, which has job handle and port
    /// 0x40) and a child it started.
    fn parent_and_child() -> (Kernel, u32, u32) {
        let mut k = Kernel::default();
        k.processes.insert(1, Process::default());
        let child = k.new_pid(1, false);
        let job = k.new_job(1).unwrap();
        k.job(1, job).unwrap().port = Some((1, 0x40, 0x4000_0007));
        (k, job, child)
    }

    fn packets(k: &mut Kernel, pid: u32) -> Vec<Packet> {
        k.packets.remove(&pid).unwrap_or_default()
    }

    #[test]
    fn registering_a_wait_s_keys_again_allocates_nothing() {
        // #394: a waiting thread registers its keys and withdraws them at
        // every look at the state; the keys were copied, and each key's
        // list of waiting threads made and freed, every time.
        let keys = [KEY_HANDLE | 0x394, KEY_MESSAGES, KEY_WAKE | 0x3940];
        drop(interest(0x3940_0000, &keys));
        // (Other tests' waits share the registry: its table may grow under
        // one round; the least of a few is this thread's own.)
        let least = (0..5)
            .map(|_| {
                crate::kernel::sized::TestHeap::counted(|| {
                    for _ in 0..10 {
                        drop(interest(0x3940_0000, &keys));
                    }
                })
                .1
            })
            .min();
        assert_eq!(least, Some(0));
        // Registered, the thread is woken by each key; withdrawn, by none.
        let registered = interest(0x3940_0000, &keys);
        assert!(registry().get(&(0x3940_0000, KEY_MESSAGES)).is_some_and(|p| p.len() == 1));
        drop(registered);
        assert!(registry().get(&(0x3940_0000, KEY_MESSAGES)).is_none());
    }

    #[test]
    fn a_process_s_top_level_windows_are_those_the_session_s_end_asks() {
        let mut k = Kernel::default();
        let top = |hwnd, pid, message_only| TopLevel { hwnd, pid, class: "C".into(), title: String::new(), message_only, owned: false };
        k.add_top_level(top(0x10, 1, false));
        k.add_top_level(top(0x20, 2, false));
        k.add_top_level(top(0x11, 1, true));
        k.add_top_level(top(0x12, 1, false));
        assert_eq!(k.top_levels_of(1), [0x10, 0x12], "its own, not message-only, oldest first");
        k.remove_window(0x10);
        assert_eq!(k.top_levels_of(1), [0x12]);
        assert!(k.top_levels_of(3).is_empty());
    }

    #[test]
    fn the_runner_waits_for_every_process_the_first_one_started() {
        // Process 1 (the headless runner's first program) starts a
        // launcher, which starts the browser and ends; the browser starts
        // a content process. Another tree has nothing to do with process 1.
        let mut k = Kernel::default();
        let launcher = k.new_pid(1, false);
        let browser = k.new_pid(launcher, false);
        let content = k.new_pid(browser, false);
        let stranger = k.new_pid(0x7777, false);
        assert_eq!(k.descendants_running(1), [launcher, browser, content]);
        // The launcher hands off and ends: the run goes on with the
        // grandchildren.
        k.end(launcher, 0);
        assert_eq!(k.descendants_running(1), [browser, content]);
        k.end(browser, 0);
        assert_eq!(k.descendants_running(1), [content]);
        k.end(content, 0);
        assert!(k.descendants_running(1).is_empty());
        // A process outside the tree does not keep the run going.
        assert!(k.running(stranger));
    }

    #[test]
    fn a_child_nobody_resumed_does_not_keep_the_run_going() {
        let mut k = Kernel::default();
        let child = k.new_pid(1, true);
        assert!(k.descendants_running(1).is_empty());
        // Resumed (ResumeThread on its process), it counts.
        k.processes.get_mut(&child).unwrap().suspended = false;
        assert_eq!(k.descendants_running(1), [child]);
    }

    #[test]
    fn a_parent_loop_ends_the_walk() {
        let mut k = Kernel::default();
        k.processes.insert(5, Process { parent: 6, ..Process::default() });
        k.processes.insert(6, Process { parent: 5, ..Process::default() });
        k.processes.insert(7, Process { parent: 7, ..Process::default() });
        assert!(k.descendants_running(1).is_empty());
    }

    #[test]
    fn each_process_has_its_own_window_handles() {
        // A window handle names its process: an elevated installer sends
        // to its unelevated parent's window by the handle on its command
        // line (the NSIS UAC plug-in's /UAC:<window>).
        let mut k = Kernel::default();
        let first = k.new_pid(1, false);
        let second = k.new_pid(first, false);
        let (a, b) = (k.slot(first), k.slot(second));
        assert!(a != 0 && b != 0 && a != b);
        let (one, two) = (a << HWND_SLOT_SHIFT | 0x1002, b << HWND_SLOT_SHIFT | 0x1002);
        k.add_window(one, first);
        k.add_window(two, second);
        assert_eq!(k.window_process(one), Some(first));
        assert_eq!(k.window_process(two), Some(second));
        // A handle no window has names nothing (the Linux runner's first
        // program keeps slot 0, its windows their old numbers).
        assert_eq!(k.window_process(0x1002), None);
        k.remove_window(two);
        assert_eq!(k.window_process(two), None);
        // (The headless runner's first program, which no table has, runs.)
        assert!(k.running(first) && k.running(crate::win32::tid::first_program()));
        assert!(!k.running(1), "an id no process has");
        k.end(first, 0);
        assert!(!k.running(first));
        assert_eq!(k.window_process(one), None, "a process's windows go with it");
    }

    #[test]
    fn a_slot_is_reused_only_once_its_process_ended() {
        let mut k = Kernel::default();
        let live = k.new_pid(1, false);
        let slot = k.slot(live);
        for _ in 0..HWND_SLOTS + 3 {
            let pid = k.new_pid(1, false);
            assert_ne!(k.slot(pid), slot, "a live process's slot was given again");
            k.end(pid, 0);
        }
        assert!((k.slot(live) << HWND_SLOT_SHIFT) < 0x8000_0000);
    }

    #[test]
    fn a_shared_event_wakes_the_waiters_of_every_process_with_a_handle() {
        // The UAC plug-in's processes signal each other through events the
        // unelevated one duplicates into the elevated one.
        let mut k = Kernel::default();
        let child = k.new_pid(1, false);
        k.share_event(1, 0x206, false, false);
        let theirs = k.duplicate(1, 0x206, child, None).unwrap();
        assert!(k.is_event(child, theirs) && k.is_event(1, 0x206));
        assert_eq!(k.event_signaled(child, theirs, false), Some(false));
        assert!(k.set_event(child, theirs, Some(true)));
        let woken = k.take_woken();
        assert!(woken.contains(&(1, KEY_HANDLE | 0x206)) && woken.contains(&(child, KEY_HANDLE | theirs as u64)));
        // An auto-reset event is taken by the wait it ends.
        assert_eq!(k.event_signaled(1, 0x206, true), Some(true));
        assert_eq!(k.event_signaled(child, theirs, false), Some(false));
        // A manual-reset one stays set until reset.
        k.share_event(1, 0x300, true, true);
        assert_eq!(k.event_signaled(1, 0x300, true), Some(true));
        assert_eq!(k.event_signaled(1, 0x300, true), Some(true));
        k.set_event(1, 0x300, Some(false));
        assert_eq!(k.event_signaled(1, 0x300, false), Some(false));
        assert!(!k.set_event(1, 0x999, Some(true)));
    }

    #[test]
    fn an_app_containers_object_names_are_in_its_directory() {
        // #396: `Local\` and bare names of a process in an AppContainer go
        // to its package's directory; `Global\` stays; anyone may name the
        // directory in full.
        let package = crate::win32::security::sid::app_container("fx.sb.cdm.kobj");
        let dir = format!("AppContainerNamedObjects\\{package}\\");
        assert_eq!(object_name_in("Foo", Some(&package)), format!("{dir}Foo"));
        assert_eq!(object_name_in("local\\Foo", Some(&package)), format!("{dir}Foo"));
        // #449: its `Global\` is its directory's, shadowing the global one.
        assert_eq!(object_name_in("Global\\Foo", Some(&package)), format!("{dir}Global\\Foo"));
        assert_eq!(shadowed(&object_name_in("Global\\Foo", Some(&package))).as_deref(), Some("Global\\Foo"));
        assert_eq!(shadowed(&format!("{dir}Foo")), None);
        assert_eq!(shadowed("Global\\Foo"), None);
        assert_eq!(object_name_in("Foo", None), "Foo");
        let full = format!("appcontainernamedobjects\\{}\\Foo", package.to_string().to_lowercase());
        assert_eq!(object_name_in(&full, None), format!("{dir}Foo"));
        assert_eq!(object_name_in(&full, Some(&package)), format!("{dir}Foo"));
        assert_ne!(object_name_in("Foo", Some(&package)), object_name_in("foo", Some(&package)), "names stay case-sensitive");
        let other = crate::win32::security::sid::app_container("fx.sb.other");
        assert_ne!(object_name_in("Foo", Some(&package)), object_name_in("Foo", Some(&other)));
    }

    #[test]
    fn object_names_take_the_namespace_from_their_prefix() {
        assert_eq!(object_name("Local\\Foo"), "Foo");
        assert_eq!(object_name("local\\Foo"), "Foo");
        assert_eq!(object_name("Foo"), "Foo");
        assert_eq!(object_name("GLOBAL\\Foo"), "Global\\Foo");
        assert_ne!(object_name("Foo"), object_name("foo"));
        assert_ne!(object_name("Global\\Foo"), object_name("Foo"));
        assert_eq!(object_name("Glob"), "Glob");
    }

    #[test]
    fn a_shared_semaphore_counts_for_every_process_and_wakes_them_all() {
        use crate::win32::sync::ObjectKind;
        let mut k = Kernel::default();
        let (parent, child) = (1, k.new_pid(1, false));
        let (ours, existed) = k.create_sync(parent, "otw-kobj-semaphore", Object::Semaphore { count: 0, max: 3 }).unwrap();
        assert!(!existed);
        let theirs = k.open_sync(child, "otw-kobj-semaphore", ObjectKind::Semaphore).unwrap();
        assert_eq!(k.open_sync(child, "otw-kobj-semaphore", ObjectKind::Event), Err(6));
        assert_eq!(k.release_semaphore(child, theirs, 2), Some(Ok(0)));
        let woken = k.take_woken();
        assert!(woken.contains(&(parent, KEY_HANDLE | ours as u64)) && woken.contains(&(child, KEY_HANDLE | theirs as u64)));
        assert_eq!(k.release_semaphore(parent, ours, 2), Some(Err(())));
        assert_eq!(k.sync_signaled(parent, ours, 1), Some(true));
        assert!(!k.sync_take(parent, ours, 1));
        assert!(!k.sync_take(child, theirs, 2));
        assert_eq!(k.sync_signaled(child, theirs, 2), Some(false));
    }

    #[test]
    fn a_shared_mutex_and_its_name_go_with_the_last_handle() {
        let mut k = Kernel::default();
        let (parent, child) = (1, k.new_pid(1, false));
        let mutex = Object::Mutex { owner: 0, owner_pid: 0, count: 0, abandoned: false };
        let (ours, _) = k.create_sync(parent, "otw-kobj-mutex", mutex.clone()).unwrap();
        let (theirs, existed) = k.create_sync(child, "otw-kobj-mutex", mutex.clone()).unwrap();
        assert!(existed);
        assert!(!k.sync_take(child, theirs, 0x1004));
        assert_eq!(k.release_mutex(parent, ours, 0x1008), Some(false), "not its owner");
        k.close_all(child);
        assert!(k.sync_take(parent, ours, 0x1008), "abandoned when its owner's process ended");
        assert_eq!(k.release_mutex(parent, ours, 0x1008), Some(true));
        k.close(parent, ours);
        assert_eq!(k.create_sync(parent, "otw-kobj-mutex", mutex), Ok((ours + 4, false)), "a new one (the parent's next value, #1479)");
    }

    #[test]
    fn a_job_tells_its_port_when_its_process_exits() {
        // Firefox's Subprocess worker learns that a child ended only from
        // these packets (its key, the message, the child's id).
        let (mut k, job, child) = parent_and_child();
        assert!(k.assign(1, job, child));
        assert_eq!(packets(&mut k, 1), vec![(0x40, JOB_MSG_NEW_PROCESS, 0x4000_0007, child as u64)]);
        assert!(k.end(child, 0));
        assert_eq!(
            packets(&mut k, 1),
            vec![(0x40, JOB_MSG_EXIT_PROCESS, 0x4000_0007, child as u64), (0x40, JOB_MSG_ACTIVE_PROCESS_ZERO, 0x4000_0007, 0)]
        );
        assert_eq!(k.processes[&child].exit, Some(0));
        // The waiters on the port are woken.
        assert!(k.take_woken().contains(&(1, KEY_HANDLE | 0x40)));
    }

    #[test]
    fn a_programs_screen_mode_goes_when_it_ends() {
        use crate::win32::adapter::{self, tests::install_memory, Mode, Takes};
        let (mut k, _job, child) = parent_and_child();
        install_memory(Takes::Now, Mode::new(1024, 768));
        adapter::change_for(child, Mode::new(800, 600), false);
        assert!(k.end(child, 0));
        assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
    }

    #[test]
    fn a_process_ends_once() {
        let (mut k, job, child) = parent_and_child();
        k.assign(1, job, child);
        packets(&mut k, 1);
        assert!(k.end(child, 3));
        packets(&mut k, 1);
        assert!(!k.end(child, 4));
        assert_eq!(k.processes[&child].exit, Some(3));
        assert!(packets(&mut k, 1).is_empty());
    }

    #[test]
    fn a_crash_is_an_abnormal_exit() {
        let (mut k, job, child) = parent_and_child();
        k.assign(1, job, child);
        packets(&mut k, 1);
        k.end(child, 0xC000_0005);
        assert_eq!(packets(&mut k, 1)[0].1, JOB_MSG_ABNORMAL_EXIT_PROCESS);
    }

    #[test]
    fn a_child_that_ended_before_it_was_put_in_the_job_is_reported() {
        let (mut k, job, child) = parent_and_child();
        k.end(child, 0);
        k.assign(1, job, child);
        let messages: Vec<u32> = packets(&mut k, 1).iter().map(|p| p.1).collect();
        assert_eq!(messages, vec![JOB_MSG_NEW_PROCESS, JOB_MSG_EXIT_PROCESS, JOB_MSG_ACTIVE_PROCESS_ZERO]);
    }

    #[test]
    fn no_active_process_zero_while_a_member_lives() {
        let (mut k, job, child) = parent_and_child();
        let other = k.new_pid(1, false);
        k.assign(1, job, child);
        k.assign(1, job, other);
        packets(&mut k, 1);
        k.end(child, 0);
        let messages: Vec<u32> = packets(&mut k, 1).iter().map(|p| p.1).collect();
        assert_eq!(messages, vec![JOB_MSG_EXIT_PROCESS]);
    }

    #[test]
    fn terminating_a_job_ends_its_live_processes() {
        // Subprocess's kill(): TerminateJobObject, then the exit packets.
        let (mut k, job, child) = parent_and_child();
        k.assign(1, job, child);
        packets(&mut k, 1);
        assert_eq!(k.terminate_job(1, job, 0x7f), Some(vec![child]));
        assert!(k.processes[&child].terminated);
        assert_eq!(k.processes[&child].exit, Some(0x7f));
        assert_eq!(packets(&mut k, 1)[0], (0x40, JOB_MSG_EXIT_PROCESS, 0x4000_0007, child as u64));
        // Again: nothing left to end.
        assert_eq!(k.terminate_job(1, job, 0x7f), Some(vec![]));
    }

    #[test]
    fn a_job_without_a_port_posts_nothing() {
        let mut k = Kernel::default();
        let child = k.new_pid(1, false);
        let job = k.new_job(1).unwrap();
        k.assign(1, job, child);
        k.end(child, 0);
        assert!(k.packets.is_empty());
    }

    #[test]
    fn a_process_that_ends_closes_its_files() {
        // A child another process ended (TerminateJobObject) keeps no
        // file from its parent.
        let (mut k, _, child) = parent_and_child();
        let file = "/kobj-test/ended-child.lock";
        let rw = crate::win32::shares::uses(0xC000_0000);
        crate::win32::shares::with(|s| s.open(file, (child, 0x10), rw, 0)).unwrap();
        assert!(crate::win32::shares::with(|s| s.check(file, rw, 0)).is_err());
        k.end(child, 0x7f);
        assert_eq!(crate::win32::shares::with(|s| s.check(file, rw, 0)), Ok(()));
    }

    #[test]
    fn a_process_is_held_by_another_while_a_live_other_has_a_handle_to_it_with_the_right() {
        // #1465: who could duplicate an object out of `child`.
        const DUP: u32 = 0x40;
        let (mut k, _, child) = parent_and_child();
        let other = k.new_pid(0, false);
        assert!(!k.held_by_another(child, DUP));
        // Its own handle to itself does not count.
        let own = k.process_handle(child, child).unwrap();
        assert!(!k.held_by_another(child, DUP));
        k.close(child, own);
        // A copy in `other` (here): with every right, then without the one.
        let copy = k.process_handle(other, child).unwrap();
        assert!(k.held_by_another(child, DUP));
        k.set_access(other, copy, Some((false, 0x0010_1000)));
        assert!(!k.held_by_another(child, DUP));
        k.set_access(other, copy, None);
        assert!(k.held_by_another(child, DUP));
        k.close(other, copy);
        assert!(!k.held_by_another(child, DUP));
        // One of `other`'s own (`exported`), until `other` ends.
        exported::publish(other, 0x1464, exported::Exported::Process { pid: child }, Some(DUP | 0x1000));
        assert!(k.held_by_another(child, DUP));
        assert!(!k.held_by_another(child, 0x1), "PROCESS_TERMINATE it lacks");
        k.processes.get_mut(&other).unwrap().exit = Some(0);
        assert!(!k.held_by_another(child, DUP), "an ended holder");
        exported::forget_process(other);
    }

    #[test]
    fn closing_the_last_handle_drops_the_job() {
        let (mut k, job, _) = parent_and_child();
        assert!(k.close(1, job));
        assert!(k.jobs.is_empty());
        assert!(k.job(1, job).is_none());
    }

    /// Every kind of object goes with its last handle in any process
    /// (#1504: a section, a file's mapping, a pipe's end, a process's,
    /// a thread's and a token's object were kept for good), its name and
    /// its security with it; while a handle is left, in either process, it
    /// stays.
    #[test]
    fn every_kind_of_object_goes_with_its_last_handle_in_any_process() {
        let (mut k, _, child) = parent_and_child();
        let file = || Arc::new(std::fs::File::open(env!("CARGO_MANIFEST_DIR")).or_else(|_| std::fs::File::open(".")).unwrap());
        let kinds = [
            Object::Section { memory: SharedMemory::new(0x1000).unwrap(), size: 0x1000, protect: 4 },
            Object::ReservedSection { pieces: Default::default(), size: 0x10_0000, protect: 4 },
            Object::FileMapping { file: file(), path: b"C:\\x.bin".to_vec(), size: 0x1000, protect: 4 },
            Object::File { file: file(), path: b"C:\\x.bin".to_vec() },
            Object::Process { pid: child },
            Object::Thread { id: 0x1504, pid: child },
            Object::Token { token: Box::default() },
            Object::ProcessToken { pid: child },
            Object::Event { manual: true, signaled: false },
            Object::Mutex { owner: 0, owner_pid: 0, count: 0, abandoned: false },
            Object::Semaphore { count: 0, max: 1 },
            Object::Timer { manual: true, due: None, period: 0 },
        ];
        for (n, object) in kinds.into_iter().enumerate() {
            let what = format!("{object:?}");
            let name = format!("Local\\otw1504-{n}");
            let mine = k.create(1, object).unwrap();
            k.name(1, mine, &name);
            let id = k.object_id(1, mine).unwrap();
            let theirs = k.duplicate(1, mine, child, None).unwrap();
            k.close(1, mine);
            assert!(k.has_object(id), "{what}: the child's handle holds it");
            let again = k.named(child, &name).expect("opened by name while a handle is left");
            k.close(child, theirs);
            assert!(k.has_object(id), "{what}: its handle by name holds it");
            k.close(child, again);
            assert!(!k.has_object(id), "{what}: kept with no handle left");
            assert!(k.named(1, &name).is_none(), "{what}: its name outlived it");
            assert!(k.gone.contains(&id), "{what}: its security is not let go");
        }
        // A pipe goes once neither end has a handle; its ends' objects
        // each with their last handle.
        let pipe = k.new_pipe("");
        let read = k.create(1, Object::PipeEnd { pipe, side: 0 }).unwrap();
        let write = k.create(1, Object::PipeEnd { pipe, side: 1 }).unwrap();
        let (read_id, write_id) = (k.object_id(1, read).unwrap(), k.object_id(1, write).unwrap());
        let given = k.duplicate(1, write, child, None).unwrap();
        k.close(1, write);
        assert!(k.has_object(write_id));
        k.close(child, given);
        assert!(!k.has_object(write_id));
        assert!(k.has_pipe(pipe), "the read end is open: what was written is read, then the pipe is broken");
        assert!(k.pipes[&pipe].closed[1]);
        k.close(1, read);
        assert!(!k.has_object(read_id));
        assert!(!k.has_pipe(pipe), "a pipe neither end of which is open");
    }
}
