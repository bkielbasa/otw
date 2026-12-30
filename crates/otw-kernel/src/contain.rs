//! Ending only the program when its call cannot go on: a block made for
//! it cannot be had (#349), or OTW's code serving it panics (#365: an
//! index out of range, an `unwrap` of a program's bad input, a `RefCell`
//! borrowed twice).
//!
//! The bare-metal kernel is built with `panic = "abort"` on a stable
//! toolchain, for UEFI targets whose prebuilt `core` cannot unwind: a
//! panic cannot be caught at the system-call boundary. So when a
//! program's call cannot go on, the kernel's panic handler, on the stack
//! of the task serving the call, decides here whether it may give up that
//! task for good (the program ends, every other program and the desktop
//! go on) or must stop the whole OS (the blue screen, as before).
//!
//! Giving the task up skips every destructor below it: what it held stays
//! held. That is acceptable only for what belonged to the program alone
//! (its lock, its state, its address space: given up with it, see
//! `lock::BigLock::abandon`), never for what other programs share. So the
//! task must hold no kernel-wide lock (the kernel counts them per task),
//! no other program's lock, must not be in an interrupt handler, and must
//! not have stopped while already giving up a program. What the panic was
//! does not matter beyond that: whatever state it left half-changed is
//! the program's own (anything shared sits behind a counted lock), and it
//! is never looked at again. A bug in the subsystem then ends one program
//! with a notice naming the panic and where it was, and a log line that
//! says BUG, instead of the blue screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The headless runner's side (#366).
#[cfg(feature = "std")]
pub mod host;
/// Which processes are too long about ending (#572, #2860).
pub mod late;

/// Blocks asked for until the guard goes may be refused: the caller copes
/// (it fails the call). The headless runner's allocator leaves such a
/// refusal alone (#366); on bare metal a refusal only ever reaches the
/// caller.
#[cfg(feature = "std")]
pub fn fallible() -> host::Fallible {
    host::fallible()
}

/// (Bare metal: nothing to do.)
#[cfg(not(feature = "std"))]
pub fn fallible() {}

/// What the kernel knows where it stopped (its panic handler).
#[derive(Clone, Copy, Debug)]
pub struct Stopped {
    /// The block that could not be had (its size), if that is why the
    /// kernel stopped: `allocation_failed` of the panic's message (None:
    /// any other panic, a bug).
    pub failed_block: Option<usize>,
    /// Whether the task serves a program's call (`sched::current_call`).
    pub serving_call: bool,
    /// Whether the task loads a program no other task looks into yet
    /// (`sched::Task::loading`, #2853): what it has is its process's alone.
    pub loading: bool,
    /// The process the task runs a thread of (0: the kernel's own work,
    /// the desktop).
    pub pid: u32,
    /// Kernel-wide locks the task holds (the scheduler's, the heap's
    /// excepted: never held where a block is refused).
    pub locks_held: u32,
    /// Locks of other processes the task holds (`lock::others_held`: a
    /// call that looks at another program, a program started inside
    /// another's call), which that process's threads would wait for.
    pub others_locks: u32,
    /// Whether interrupts were on (off: an interrupt handler, or a spell
    /// that must not be cut short).
    pub interrupts_on: bool,
    /// Whether the task stopped while giving up a program already.
    pub containing: bool,
}

/// Why a program's call could not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// A block of `bytes` could not be had (#349).
    NoMemory { bytes: usize },
    /// OTW's code serving the call panicked: a bug (#365).
    Panic,
}

/// STATUS_NO_MEMORY: the exit code of a process given up because a block
/// its call needed could not be had.
pub const NO_MEMORY: u32 = 0xC000_0017;

/// STATUS_INTERNAL_ERROR: the exit code of a process given up because
/// OTW's code serving its call panicked.
pub const INTERNAL_ERROR: u32 = 0xC000_00E5;

impl Cause {
    /// The cause of a panic whose message is `message`.
    pub fn of(message: &str) -> Self {
        match allocation_failed(message) {
            Some(bytes) => Cause::NoMemory { bytes },
            None => Cause::Panic,
        }
    }

    /// The exit code the process ends with, for whoever waits for it.
    pub fn exit_code(self) -> u32 {
        match self {
            Cause::NoMemory { .. } => NO_MEMORY,
            Cause::Panic => INTERNAL_ERROR,
        }
    }
}

/// What to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// End only the program, for this cause.
    EndProgram(Cause),
    /// Stop the kernel (the blue screen), for this reason (logged).
    StopKernel(&'static str),
}

/// The size of the block whose allocation failed, from the panic's
/// message (`alloc`'s own: "memory allocation of N bytes failed"); None
/// for any other panic.
pub fn allocation_failed(message: &str) -> Option<usize> {
    let rest = message.strip_prefix("memory allocation of ")?;
    let bytes = rest.strip_suffix(" bytes failed")?;
    bytes.parse().ok()
}

/// Whether the kernel may end only the program (see the module's text).
/// The same rules hold for a block that could not be had and for any
/// other panic: what decides is what the task holds, not why it stopped.
pub fn verdict(stopped: &Stopped) -> Verdict {
    if stopped.containing {
        return Verdict::StopKernel("stopped again while ending a program");
    }
    if !(stopped.serving_call || stopped.loading) || stopped.pid == 0 {
        return Verdict::StopKernel("not in a program's call");
    }
    if !stopped.interrupts_on {
        return Verdict::StopKernel("interrupts off");
    }
    if stopped.locks_held != 0 {
        return Verdict::StopKernel("a lock other programs need is held");
    }
    if stopped.others_locks != 0 {
        return Verdict::StopKernel("another program's lock is held");
    }
    Verdict::EndProgram(match stopped.failed_block {
        Some(bytes) => Cause::NoMemory { bytes },
        None => Cause::Panic,
    })
}

/// A panic as the log and the notice show it: its message, and where in
/// OTW's code it was (`file:line:column`), if known.
pub fn panic_text(message: &str, at: Option<(&str, u32, u32)>) -> String {
    match at {
        Some((file, line, column)) => format!("{message} (at {}:{line}:{column})", in_repository(file)),
        None => String::from(message),
    }
}

/// A source file's path from the repository's root (`crates/...`,
/// `baremetal/...`), not the build machine's folder it was built in.
fn in_repository(file: &str) -> &str {
    const ROOTS: [&str; 3] = ["crates/", "baremetal/", "src/"];
    if ROOTS.iter().any(|root| file.starts_with(root)) {
        return file;
    }
    ROOTS
        .iter()
        .find_map(|root| file.find(&format!("/{root}")).map(|at| &file[at + 1..]))
        .unwrap_or(file)
}

/// Why the program ended, for its log line and the desktop's notice:
/// `call` names the import being served (`iat::stopped_during`'s form),
/// `panic` the panic ([`panic_text`]; only a bug's reason shows it).
pub fn reason(cause: Cause, call: &str, panic: &str) -> String {
    match cause {
        Cause::NoMemory { bytes } => format!("out of memory in {call}: a block of {} could not be had", amount(bytes)),
        Cause::Panic => format!("a bug in OTW in {call}: {panic}"),
    }
}

/// Whether a test setting's list (`;` between: OTW_TEST_NO_MEMORY,
/// OTW_TEST_PANIC) names the import `name`.
pub fn names(list: &str, name: &str) -> bool {
    list.split(';').any(|n| !n.is_empty() && n == name)
}

/// As [`names`], for the calls of program `program` (its file name): an
/// entry `PROGRAM:import` names the import in that program alone (#572:
/// `SPAWN.EXE:GetTickCount`, not every program's GetTickCount).
pub fn names_in(list: &str, program: &str, name: &str) -> bool {
    list.split(';').any(|n| match n.split_once(':') {
        Some((only, n)) => only.eq_ignore_ascii_case(program) && !n.is_empty() && n == name,
        None => !n.is_empty() && n == name,
    })
}

/// OTW_TEST_PANIC: panic as a bug in a call's code would, by indexing
/// past the end of a list (#365), to try ending only the program.
pub fn panic_on_purpose() {
    let list: Vec<u8> = Vec::new();
    let index = core::hint::black_box(8usize);
    core::hint::black_box(list[index]);
}

/// OTW_TEST_SPIN: loop for good as a call's code that never waits nor
/// looks whether its process ends would (#572), making and freeing a
/// block each time round (the heap's lock taken again and again), to try
/// stopping a thread where it stands.
pub fn spin_on_purpose() -> ! {
    let mut rounds = 0u64;
    loop {
        let block: Vec<u64> = Vec::with_capacity(16);
        core::hint::black_box(&block);
        drop(block);
        rounds = core::hint::black_box(rounds.wrapping_add(1));
    }
}

/// A byte count as people read it (MiB, GiB above a few of them).
fn amount(bytes: usize) -> String {
    const MIB: usize = 1 << 20;
    const GIB: usize = 1 << 30;
    if bytes >= 4 * GIB {
        format!("{} GiB", bytes / GIB)
    } else if bytes >= 4 * MIB {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

/// The threads of a process that have not stopped yet, and whether the
/// process was given up (#364): counted up as each is made (the first
/// counts from the start), down as each stops, whether it ends as threads
/// do or is given up where it stands. Once the process was given up, the
/// one call that finds no thread left says so: that one frees what the
/// threads ran in (the address space, the given-up tasks' stacks). Never
/// earlier: a thread not yet stopped may still run in it.
#[derive(Debug)]
pub struct Threads(std::sync::atomic::AtomicU32);

/// The bit of [`Threads`] that says the process was given up.
const GIVEN_UP: u32 = 1 << 31;

impl Default for Threads {
    fn default() -> Self {
        Self::new()
    }
}

impl Threads {
    /// A process's count: its first thread.
    pub const fn new() -> Self {
        Self(std::sync::atomic::AtomicU32::new(1))
    }

    /// One more thread (counted before it can run: a thread that may run
    /// but is not counted could find the memory gone).
    pub fn started(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// A thread stopped (it runs nothing of the process any more): true
    /// if it was the last of a process given up, whose memory may go now.
    pub fn stopped(&self) -> bool {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == GIVEN_UP | 1
    }

    /// The process is given up: true if no thread of it is left (then
    /// its memory may go now; otherwise the last to stop says so).
    pub fn give_up(&self) -> bool {
        self.0.fetch_or(GIVEN_UP, std::sync::atomic::Ordering::SeqCst) == 0
    }

    /// Threads not stopped yet.
    pub fn left(&self) -> u32 {
        self.0.load(std::sync::atomic::Ordering::SeqCst) & !GIVEN_UP
    }
}

/// What the kernel knows of a thread back from a wait (a `Condvar`'s,
/// `wait_on`), with none of the wait's own locks held (#371).
#[derive(Clone, Copy, Debug)]
pub struct Woken {
    /// The process the task runs a thread of (0: the kernel's own work,
    /// the desktop).
    pub pid: u32,
    /// Whether that process was given up (`contain`).
    pub given_up: bool,
    /// Kernel-wide locks the task holds (or work it posted that others
    /// may still be doing on its stack: `parallel::run`).
    pub locks_held: u32,
    /// Whether interrupts are on.
    pub interrupts_on: bool,
    /// Whether the task is giving a program up itself.
    pub containing: bool,
}

/// Whether a thread back from a wait stops there for good (#371): its
/// process was given up, so whatever it waited for may never come (only
/// the given-up thread would have done it), and a wait with no time limit
/// would go back to sleep for good, its thread never counted as stopped
/// (`Threads`) and the process's memory never freed. It stops as a
/// thread that finds its process's lock abandoned does, under the same
/// rules as giving a thread up ([`verdict`]): never with a lock other
/// programs need, nor what other threads still use on its stack.
pub fn stops_after_wake(woken: &Woken) -> bool {
    woken.pid != 0 && woken.given_up && woken.locks_held == 0 && woken.interrupts_on && !woken.containing
}

/// Which given-up tasks' stacks may be freed (#364), once every thread of
/// their process has stopped: `stacks` are the tasks' ids and the
/// addresses their stacks take, `waits` what tasks wait on (the address
/// of the word, and the waiting task). A stack something still waits on
/// (a word in it), or whose task is still listed as waiting, is kept:
/// freed, the wait's next wake would write to memory that is someone
/// else's. Returns (freed, kept), in the order given.
pub fn stacks_to_free(stacks: &[(u64, core::ops::Range<usize>)], waits: &[(usize, u64)]) -> (Vec<u64>, Vec<u64>) {
    let mut freed = Vec::new();
    let mut kept = Vec::new();
    for (task, stack) in stacks {
        let pointed_at = waits.iter().any(|(word, waiter)| waiter == task || stack.contains(word));
        if pointed_at {
            kept.push(*task);
        } else {
            freed.push(*task);
        }
    }
    (freed, kept)
}

/// How long a process that ends (another process ended it, End task, its
/// user logged off, or it exits) may keep its lock busy before it is given
/// up where its threads stand (#572). A thread looping inside one of
/// OTW's calls without ever waiting or looking whether its process ends
/// (`sync::ending`) never comes for the lock again: on Windows
/// TerminateProcess ends a thread wherever it is in user mode, and OTW's
/// calls are the program's user mode here. The time lets every call that
/// does look (waits, console reads, CMD's loops) end the clean way first.
pub const ENDING_GRACE_US: u64 = 300_000;

/// As [`ENDING_GRACE_US`], for a process that exits of itself (ExitProcess,
/// its first thread's end) rather than being ended: what OTW does for it
/// as it goes (closing its files, writing what they kept) must not be cut
/// short, so only a lock kept far longer than that takes counts.
pub const EXITING_GRACE_US: u64 = 5_000_000;

/// The processes seen ending, and since when (#572): the kernel's watch
/// over ending processes asks which have been ending for the grace time
/// ([`ENDING_GRACE_US`], [`EXITING_GRACE_US`]), then looks whether their
/// lock is still busy.
#[derive(Debug)]
pub struct Ending {
    since: std::collections::BTreeMap<u32, u64>,
    grace_us: u64,
}

impl Ending {
    /// Processes overdue once seen ending for `grace_us`.
    pub fn new(grace_us: u64) -> Self {
        Self { since: std::collections::BTreeMap::new(), grace_us }
    }

    /// `ending`: the processes seen ending at `now_us`. Returns those seen
    /// ending for the grace time at least, in order; a process no longer
    /// listed (it went) is forgotten.
    pub fn overdue(&mut self, now_us: u64, ending: &[u32]) -> Vec<u32> {
        self.since.retain(|pid, _| ending.contains(pid));
        for &pid in ending {
            self.since.entry(pid).or_insert(now_us);
        }
        self.since.iter().filter(|(_, &since)| now_us.saturating_sub(since) >= self.grace_us).map(|(&pid, _)| pid).collect()
    }

    /// Since when process `pid` has been seen ending (None: not seen).
    pub fn since(&self, pid: u32) -> Option<u64> {
        self.since.get(&pid).copied()
    }

    /// The process was given up (or found answering): looked at again
    /// only if it is still seen ending later, from then.
    pub fn forget(&mut self, pid: u32) {
        self.since.remove(&pid);
    }
}

/// The processes given up whose threads stop wherever the timer finds
/// them in OTW's code (#572), with their runners (an address the kernel
/// knows them by: it lives until every thread of the process has
/// stopped). Looked at from interrupt handlers, so it takes no lock: a
/// fixed number of slots, each a process id (0: free) and its runner.
pub struct Stopping {
    slots: [(std::sync::atomic::AtomicU32, std::sync::atomic::AtomicUsize); STOPPING_SLOTS],
    count: std::sync::atomic::AtomicUsize,
}

/// How many processes may be stopping at once (more wait for their
/// threads to come for their lock, as before).
pub const STOPPING_SLOTS: usize = 16;

impl Default for Stopping {
    fn default() -> Self {
        Self::new()
    }
}

impl Stopping {
    pub const fn new() -> Self {
        Self {
            slots: [const { (std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicUsize::new(0)) }; STOPPING_SLOTS],
            count: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Process `pid` (never 0), whose runner is `runner`, stops; false if
    /// every slot is taken.
    pub fn add(&self, pid: u32, runner: usize) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if pid == 0 || self.runner_of(pid).is_some() {
            return pid != 0;
        }
        for (slot, at) in &self.slots {
            if slot.compare_exchange(0, pid, SeqCst, SeqCst).is_ok() {
                at.store(runner, SeqCst);
                self.count.fetch_add(1, SeqCst);
                return true;
            }
        }
        false
    }

    /// Process `pid` is gone (every thread of it stopped).
    pub fn remove(&self, pid: u32) {
        use std::sync::atomic::Ordering::SeqCst;
        for (slot, at) in &self.slots {
            if pid != 0 && slot.load(SeqCst) == pid {
                at.store(0, SeqCst);
                slot.store(0, SeqCst);
                self.count.fetch_sub(1, SeqCst);
            }
        }
    }

    /// Whether any process stops (what an interrupt looks at first).
    pub fn any(&self) -> bool {
        self.count.load(std::sync::atomic::Ordering::Relaxed) != 0
    }

    /// The runner of process `pid` if it stops.
    pub fn runner_of(&self, pid: u32) -> Option<usize> {
        use std::sync::atomic::Ordering::SeqCst;
        if pid == 0 {
            return None;
        }
        self.slots.iter().find(|(slot, _)| slot.load(SeqCst) == pid).map(|(_, at)| at.load(SeqCst)).filter(|&at| at != 0)
    }
}

/// What the kernel knows of the task a timer interrupt found running
/// OTW's own code (not a program's), for whether it stops there (#572).
#[derive(Clone, Copy, Debug)]
pub struct Interrupted {
    /// The process the task runs a thread of (0: the kernel's own work,
    /// the desktop).
    pub pid: u32,
    /// Whether that process was given up and its threads stop where they
    /// stand ([`Stopping`]).
    pub stopping: bool,
    /// Whether the code interrupted ran on the task's own stack (a CPU
    /// in the middle of switching tasks runs one task's code on the
    /// other's stack).
    pub on_own_stack: bool,
    /// Kernel-wide locks the task holds (the library's, the kernel's own
    /// spin locks, a `OnceLock` it is filling in).
    pub locks_held: u32,
    /// Whether the kernel heap's lock is held (by anyone: its holds are
    /// not counted per task).
    pub heap_busy: bool,
    /// Whether interrupts were on in the code interrupted (off: an
    /// interrupt handler, or a spell that must not be cut short).
    pub interrupts_on: bool,
    /// Whether the task is giving a program up itself.
    pub containing: bool,
}

/// Whether a task the timer interrupted in OTW's code stops there for
/// good (#572): the interrupt returns into the kernel's stop, not into
/// the code it interrupted, which never runs on. Its process was given
/// up, so what that code was doing was for the process alone (its state,
/// its lock: abandoned, never looked at again), but only while the task
/// holds nothing others need: no kernel-wide lock, not the heap's, not in
/// an interrupt handler or a switch, not while giving a program up (the
/// rules of [`verdict`]). Otherwise the next interrupt looks again: a
/// loop that holds a lock for good would hang others anyway.
pub fn stops_where_interrupted(i: &Interrupted) -> bool {
    i.pid != 0 && i.stopping && i.on_own_stack && i.locks_held == 0 && !i.heap_busy && i.interrupts_on && !i.containing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint() -> Stopped {
        // #336: Paint's CreateDIBSection asked for 8,570,923,464 bytes.
        Stopped {
            failed_block: allocation_failed("memory allocation of 8570923464 bytes failed"),
            serving_call: true,
            loading: false,
            pid: 0x1c,
            locks_held: 0,
            others_locks: 0,
            interrupts_on: true,
            containing: false,
        }
    }

    fn bug() -> Stopped {
        // #365: a call whose code indexes past a list's end (a program's
        // bad input), with the process's state borrowed.
        Stopped { failed_block: allocation_failed("index out of bounds: the len is 3 but the index is 8"), ..paint() }
    }

    #[test]
    fn the_allocation_failure_message_names_the_size() {
        assert_eq!(allocation_failed("memory allocation of 8570923464 bytes failed"), Some(8_570_923_464));
        assert_eq!(allocation_failed("memory allocation of 0 bytes failed"), Some(0));
        assert_eq!(allocation_failed("already borrowed: BorrowMutError"), None);
        assert_eq!(allocation_failed("memory allocation of many bytes failed"), None);
        assert_eq!(allocation_failed("index out of bounds: the len is 3 but the index is 8570923464"), None);
    }

    #[test]
    fn a_block_a_programs_call_could_not_have_ends_only_the_program() {
        assert_eq!(verdict(&paint()), Verdict::EndProgram(Cause::NoMemory { bytes: 8_570_923_464 }));
    }

    #[test]
    fn any_panic_in_a_programs_call_ends_only_the_program() {
        // #365: an index out of range, an `unwrap` on None, a `RefCell`
        // borrowed twice, a debug assertion: the same rules as a block
        // that could not be had.
        for message in [
            "index out of bounds: the len is 3 but the index is 8",
            "called `Option::unwrap()` on a `None` value",
            "already borrowed: BorrowMutError",
            "assertion failed: size <= 0x1000",
        ] {
            let stopped = Stopped { failed_block: allocation_failed(message), ..bug() };
            assert_eq!(verdict(&stopped), Verdict::EndProgram(Cause::Panic), "{message}");
        }
    }

    #[test]
    fn a_program_that_cannot_be_loaded_ends_alone() {
        // #2853: a child's start asked for 504,733,696 bytes the heap did
        // not have, in no program's call, and the kernel stopped.
        let block = allocation_failed("memory allocation of 504733696 bytes failed");
        let loading = Stopped { failed_block: block, serving_call: false, loading: true, ..paint() };
        assert_eq!(verdict(&loading), Verdict::EndProgram(Cause::NoMemory { bytes: 504_733_696 }));
        // Not with a lock others need (the file system's), nor for no
        // process.
        assert!(matches!(verdict(&Stopped { locks_held: 1, ..loading }), Verdict::StopKernel(_)));
        assert!(matches!(verdict(&Stopped { pid: 0, ..loading }), Verdict::StopKernel(_)));
        assert!(matches!(verdict(&Stopped { containing: true, ..loading }), Verdict::StopKernel(_)));
    }

    #[test]
    fn the_kernel_stops_when_ending_the_program_is_not_safe() {
        // The same for a block that could not be had and for a bug.
        for stopped in [paint(), bug()] {
            // The desktop's own work, or the kernel's.
            assert!(matches!(verdict(&Stopped { serving_call: false, ..stopped }), Verdict::StopKernel(_)));
            assert!(matches!(verdict(&Stopped { pid: 0, ..stopped }), Verdict::StopKernel(_)));
            // The process table, the file system: other programs need them.
            assert!(matches!(verdict(&Stopped { locks_held: 1, ..stopped }), Verdict::StopKernel(_)));
            // Another program's lock (a look at it, a program started
            // inside the call): its threads would wait for good.
            assert_eq!(
                verdict(&Stopped { others_locks: 1, ..stopped }),
                Verdict::StopKernel("another program's lock is held")
            );
            assert!(matches!(verdict(&Stopped { interrupts_on: false, ..stopped }), Verdict::StopKernel(_)));
            // Stopped again while giving the program up.
            assert!(matches!(verdict(&Stopped { containing: true, ..stopped }), Verdict::StopKernel(_)));
        }
    }

    #[test]
    fn each_cause_has_its_exit_code() {
        assert_eq!(Cause::of("memory allocation of 4096 bytes failed"), Cause::NoMemory { bytes: 4096 });
        assert_eq!(Cause::of("already borrowed: BorrowMutError"), Cause::Panic);
        assert_eq!(Cause::NoMemory { bytes: 1 }.exit_code(), 0xC000_0017, "STATUS_NO_MEMORY");
        assert_eq!(Cause::Panic.exit_code(), 0xC000_00E5, "STATUS_INTERNAL_ERROR");
    }

    #[test]
    fn the_reason_names_the_call_and_the_size() {
        let no_memory = |bytes| Cause::NoMemory { bytes };
        assert_eq!(
            reason(no_memory(8_570_923_464), "GDI32.dll!CreateDIBSection", ""),
            "out of memory in GDI32.dll!CreateDIBSection: a block of 7 GiB could not be had"
        );
        assert_eq!(reason(no_memory(100 << 20), "x!y", ""), "out of memory in x!y: a block of 100 MiB could not be had");
        assert_eq!(reason(no_memory(4096), "x!y", ""), "out of memory in x!y: a block of 4096 bytes could not be had");
    }

    #[test]
    fn a_bugs_reason_names_the_call_the_panic_and_where_it_was() {
        let panic = panic_text("index out of bounds: the len is 0 but the index is 8", Some(("crates/otw-win32-core/src/win32/x.rs", 12, 5)));
        assert_eq!(
            reason(Cause::Panic, "USER32.dll!MessageBoxW", &panic),
            "a bug in OTW in USER32.dll!MessageBoxW: index out of bounds: the len is 0 but the index is 8 (at crates/otw-win32-core/src/win32/x.rs:12:5)"
        );
        assert_eq!(panic_text("explicit panic", None), "explicit panic");
        // The build machine's folder is left out.
        assert_eq!(
            panic_text("x", Some(("/home/b/Projects/otw-runs/a365-vm/crates/otw-kernel/src/contain.rs", 183, 31))),
            "x (at crates/otw-kernel/src/contain.rs:183:31)"
        );
        assert_eq!(panic_text("x", Some(("/build/otw/baremetal/src/runner.rs", 1, 2))), "x (at baremetal/src/runner.rs:1:2)");
        assert_eq!(panic_text("x", Some(("/build/otw/src/vm.rs", 1, 2))), "x (at src/vm.rs:1:2)");
        assert_eq!(panic_text("x", Some(("src/vm.rs", 1, 2))), "x (at src/vm.rs:1:2)");
    }

    #[test]
    fn a_test_setting_names_imports() {
        assert!(names("MessageBoxW;WriteFile", "WriteFile"));
        assert!(!names("MessageBoxW;WriteFile", "Write"));
        assert!(!names("", ""));
        assert!(!names("a;;b", ""));
    }

    #[test]
    fn the_test_panic_is_an_index_out_of_range() {
        let message = std::panic::catch_unwind(panic_on_purpose).unwrap_err();
        let message = message.downcast_ref::<String>().unwrap();
        assert_eq!(message, "index out of bounds: the len is 0 but the index is 8");
        assert_eq!(Cause::of(message), Cause::Panic);
    }

    #[test]
    fn the_last_thread_of_a_process_given_up_frees_its_memory() {
        // #364: THREADS64 on four CPUs: the first thread and four workers.
        let threads = Threads::new();
        for _ in 0..4 {
            threads.started();
        }
        assert_eq!(threads.left(), 5);
        // One worker's call cannot have its block: the process is given
        // up while its threads run (no memory goes yet).
        assert!(!threads.give_up());
        // The failing worker, then the other three and the first thread,
        // each where it next comes for the process's lock: only the last
        // frees the memory.
        let freed: Vec<bool> = (0..5).map(|_| threads.stopped()).collect();
        assert_eq!(freed, [false, false, false, false, true]);
        assert_eq!(threads.left(), 0);
    }

    #[test]
    fn threads_that_end_as_threads_do_count_down_too() {
        // A worker that ended before the process was given up, and one
        // that ends after it (it held the lock when another thread failed
        // outside it): neither frees anything until the last has stopped.
        let threads = Threads::new();
        threads.started();
        threads.started();
        assert!(!threads.stopped(), "not given up: nothing to free");
        assert!(!threads.give_up());
        assert!(!threads.stopped());
        assert!(threads.stopped(), "the first thread, the last");
    }

    #[test]
    fn a_process_with_no_thread_left_when_given_up_is_freed_at_once() {
        let threads = Threads::new();
        assert!(!threads.stopped(), "a process that ends as processes do frees its memory itself");
        assert!(threads.give_up());
        // Said once.
        assert!(!threads.give_up());
    }

    #[test]
    fn a_process_that_ends_normally_never_says_free() {
        // The threads of a process not given up count down as they end;
        // its memory goes the usual way (dropped as the process ends).
        let threads = Threads::new();
        threads.started();
        assert!(!threads.stopped());
        assert_eq!(threads.left(), 1);
    }

    fn waiting_worker() -> Woken {
        // #371: a worker of THREADS64 asleep in a wait with no time limit
        // when another of its threads is given up; woken (`wake_process`).
        Woken { pid: 0x1014, given_up: true, locks_held: 0, interrupts_on: true, containing: false }
    }

    #[test]
    fn a_thread_of_a_given_up_process_stops_after_its_wait() {
        assert!(stops_after_wake(&waiting_worker()));
    }

    #[test]
    fn a_wake_goes_on_as_before_when_stopping_is_not_for_this_thread() {
        // Its process goes on: the wait goes on (or ends) as waits do.
        assert!(!stops_after_wake(&Woken { given_up: false, ..waiting_worker() }));
        // The kernel's own work, the desktop, the draw's helpers.
        assert!(!stops_after_wake(&Woken { pid: 0, ..waiting_worker() }));
        // A lock other programs need, or a job others still do on its
        // stack: it goes on to the process's lock and stops there.
        assert!(!stops_after_wake(&Woken { locks_held: 1, ..waiting_worker() }));
        assert!(!stops_after_wake(&Woken { interrupts_on: false, ..waiting_worker() }));
        // The thread giving the process up waits too (a lock's wait): it
        // finishes that work first.
        assert!(!stops_after_wake(&Woken { containing: true, ..waiting_worker() }));
    }

    #[test]
    fn a_waiting_thread_stopped_after_its_wake_lets_the_memory_go() {
        // #371: the first thread and a worker; the worker's call cannot
        // have its block, while the first thread sleeps in a wait with no
        // time limit (only the worker would have ended it). Woken, the
        // first thread stops instead of sleeping again: it is the last,
        // and the process's memory goes.
        let threads = Threads::new();
        threads.started();
        assert!(!threads.give_up());
        assert!(!threads.stopped(), "the worker, given up where it stood");
        assert!(stops_after_wake(&waiting_worker()));
        assert!(threads.stopped(), "the first thread, stopped after its wake: the last");
    }

    #[test]
    fn a_stack_something_waits_on_is_kept() {
        let stacks = [(13, 0x1000..0x2000), (15, 0x3000..0x4000), (16, 0x5000..0x6000)];
        // Nothing waits: all three go.
        assert_eq!(stacks_to_free(&stacks, &[]), (vec![13, 15, 16], vec![]));
        // A task waits on a word in task 15's stack; task 16 is still
        // listed as waiting (on a word elsewhere); another wait is on a
        // word of no given-up task.
        let waits = [(0x3ff8, 2), (0x9000, 16), (0x8000, 7)];
        assert_eq!(stacks_to_free(&stacks, &waits), (vec![13], vec![15, 16]));
        // The end of a stack is not in it.
        assert_eq!(stacks_to_free(&stacks[..1], &[(0x2000, 2)]), (vec![13], vec![]));
    }

    #[test]
    fn a_test_setting_may_name_an_import_of_one_program() {
        assert!(names_in("WriteFile", "SPAWN.EXE", "WriteFile"));
        assert!(names_in("MessageBoxW;GetTickCount", "x.exe", "GetTickCount"));
        assert!(names_in("SPAWN.EXE:GetTickCount", "SPAWN.EXE", "GetTickCount"));
        assert!(names_in("spawn.exe:GetTickCount", "SPAWN.EXE", "GetTickCount"));
        assert!(!names_in("SPAWN.EXE:GetTickCount", "TASKMGR.EXE", "GetTickCount"));
        assert!(!names_in("SPAWN.EXE:GetTickCount", "SPAWN.EXE", "Sleep"));
        assert!(!names_in("SPAWN.EXE:;;", "SPAWN.EXE", ""));
    }

    #[test]
    fn a_process_ending_is_overdue_after_the_grace_time() {
        let mut ending = Ending::new(ENDING_GRACE_US);
        assert!(ending.overdue(1_000, &[0x1014]).is_empty(), "just seen ending");
        assert!(ending.overdue(1_000 + ENDING_GRACE_US - 1, &[0x1014, 0x1020]).is_empty());
        assert_eq!(ending.overdue(1_000 + ENDING_GRACE_US, &[0x1014, 0x1020]), vec![0x1014]);
        assert_eq!(ending.since(0x1014), Some(1_000));
        assert_eq!(ending.since(0x1020), Some(1_000 + ENDING_GRACE_US - 1));
        assert_eq!(ending.since(0x9999), None);
        // One that went is forgotten; seen ending again, it counts from then.
        assert!(ending.overdue(1_000 + 2 * ENDING_GRACE_US, &[0x1020]).contains(&0x1020));
        assert!(ending.overdue(1_000 + 2 * ENDING_GRACE_US, &[0x1014, 0x1020]) == vec![0x1020]);
        // Given up (or found answering): from the next time it is seen.
        ending.forget(0x1020);
        assert!(ending.overdue(10 * ENDING_GRACE_US, &[0x1020]).is_empty());
        assert_eq!(ending.overdue(11 * ENDING_GRACE_US, &[0x1020]), vec![0x1020]);
    }

    #[test]
    fn a_process_exiting_of_itself_has_far_longer() {
        assert!(EXITING_GRACE_US >= 10 * ENDING_GRACE_US);
        let mut exiting = Ending::new(EXITING_GRACE_US);
        assert!(exiting.overdue(0, &[0x1014]).is_empty());
        assert!(exiting.overdue(ENDING_GRACE_US, &[0x1014]).is_empty(), "its files are being closed");
        assert_eq!(exiting.overdue(EXITING_GRACE_US, &[0x1014]), vec![0x1014]);
    }

    #[test]
    fn processes_stopping_are_listed_without_a_lock() {
        let stopping = Stopping::new();
        assert!(!stopping.any());
        assert_eq!(stopping.runner_of(0x1014), None);
        assert!(stopping.add(0x1014, 0xA000));
        assert!(stopping.add(0x1014, 0xA000), "listed once");
        assert!(stopping.add(0x1020, 0xB000));
        assert!(stopping.any());
        assert_eq!(stopping.runner_of(0x1014), Some(0xA000));
        assert_eq!(stopping.runner_of(0x1020), Some(0xB000));
        assert_eq!(stopping.runner_of(0), None, "the kernel's own work never stops");
        assert!(!stopping.add(0, 0xC000));
        stopping.remove(0x1014);
        assert_eq!(stopping.runner_of(0x1014), None);
        assert!(stopping.any());
        stopping.remove(0x1020);
        assert!(!stopping.any());
        // Full: the rest wait for their threads to come for their lock.
        for pid in 1..=STOPPING_SLOTS as u32 {
            assert!(stopping.add(pid, pid as usize));
        }
        assert!(!stopping.add(0x9999, 1));
        stopping.remove(3);
        assert!(stopping.add(0x9999, 1));
        assert_eq!(stopping.runner_of(0x9999), Some(1));
    }

    fn spinning() -> Interrupted {
        // #572: a thread of a process ended by End task, looping inside a
        // call that never waits, found by the timer between two of its
        // steps.
        Interrupted { pid: 0x1014, stopping: true, on_own_stack: true, locks_held: 0, heap_busy: false, interrupts_on: true, containing: false }
    }

    #[test]
    fn a_thread_of_a_process_given_up_stops_where_the_timer_finds_it() {
        assert!(stops_where_interrupted(&spinning()));
    }

    #[test]
    fn a_thread_the_timer_finds_holding_what_others_need_runs_on_until_the_next_tick() {
        // The process table, the file system: other programs need them.
        assert!(!stops_where_interrupted(&Interrupted { locks_held: 1, ..spinning() }));
        // In the middle of an allocation: the heap's lock.
        assert!(!stops_where_interrupted(&Interrupted { heap_busy: true, ..spinning() }));
        // A CPU switching tasks runs one task's code on the other's stack.
        assert!(!stops_where_interrupted(&Interrupted { on_own_stack: false, ..spinning() }));
        assert!(!stops_where_interrupted(&Interrupted { interrupts_on: false, ..spinning() }));
        assert!(!stops_where_interrupted(&Interrupted { containing: true, ..spinning() }));
    }

    #[test]
    fn only_threads_of_a_process_given_up_stop_at_a_tick() {
        // A process not ended, or the kernel's own work (the desktop).
        assert!(!stops_where_interrupted(&Interrupted { stopping: false, ..spinning() }));
        assert!(!stops_where_interrupted(&Interrupted { pid: 0, ..spinning() }));
    }
}
