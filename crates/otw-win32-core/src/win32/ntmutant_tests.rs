//! NtQueryMutant, NtQuerySemaphore and NtReleaseMutant's previous count
//! (#2370): what `obj2369.c`'s "mutant" and "semaphore" parts did on
//! Windows, done by a 32-bit and a 64-bit process of the test's own with
//! two threads and printed the same way, against the lines it printed
//! there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

/// `scripts/windows-oracle/obj2369.c`'s "mutant" and "semaphore" lines
/// (runs in its notes): the x64 program's, the x86 program's own after
/// "x86: ".
const WINDOWS: &str = include_str!("testdata/obj2369-query-windows.txt");

const OUT: u32 = 0x1000;
const RET: u32 = 0x1100;
const INFO: u32 = 0x1200;
const ME: u64 = u64::MAX;
const SYNCHRONIZE: u64 = 0x0010_0000;
/// What the probe leaves where an answer may be written (57005).
const UNTOUCHED: u32 = 0xDEAD;

/// The process's memory as the thread `1` sees it.
struct OnThread<'a>(&'a mut Sparse, u32);

impl GuestMemory for OnThread<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.1
    }
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
    ptr: u32,
    /// The thread that makes the calls.
    thread: u32,
    lines: Vec<String>,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        // (Thread ids are system-wide among the shared objects: its own.)
        let thread = crate::win32::tid::next_id();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = crate::win32::tid::next_id();
            shared.main_thread = thread;
        }
        Self { ctx, m: Sparse::new(ptr), ptr, thread, lines: Vec::new() }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let mut memory = OnThread(&mut self.m, self.thread);
        let outcome = SystemCalls::call(&self.ctx, &mut memory, dll, &import, &Args::from_wide(args, self.ptr == 8), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u64 {
        u64::from(self.call("KERNEL32.dll", name, args))
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args)
    }

    /// A copy of `handle` with `access` alone.
    fn narrowed(&mut self, handle: u64, access: u64) -> u64 {
        self.m.write_ptr(OUT, 0).unwrap();
        assert_ne!(self.kernel("DuplicateHandle", &[ME, handle, ME, OUT.into(), access, 0, 0]), 0);
        self.m.read_ptr(OUT).unwrap()
    }

    fn wait(&mut self, kind: &str, handle: u64) {
        let got = self.kernel("WaitForSingleObject", &[handle, 0]);
        self.lines.push(format!("{kind} wait {got}"));
    }

    /// A query of `name`: its status and the returned length.
    fn query(&mut self, name: &str, handle: u64, class: i32, length: u32) -> (u32, u32) {
        self.m.write_bytes(INFO, &[0xAA; 64]).unwrap();
        self.m.write_u32(RET, UNTOUCHED).unwrap();
        let status = self.nt(name, &[handle, u64::from(class as u32), INFO.into(), length.into(), RET.into()]);
        (status, self.m.read_u32(RET).unwrap())
    }

    /// The probe's `mutant`.
    fn mutant(&mut self, label: &str, handle: u64, class: i32, length: u32) {
        let (status, ret) = self.query("NtQueryMutant", handle, class, length);
        let mut line = format!("mutant {label} class={class} len={length}: status={status:#010x} ret={ret}");
        if status == 0 && class == 0 {
            let info = self.m.read_bytes(INFO, 8).unwrap();
            line += &format!(" count={} owned={} abandoned={}", i32::from_le_bytes([info[0], info[1], info[2], info[3]]), info[4], info[5]);
        }
        self.lines.push(line);
    }

    /// The probe's `owner`: MutantOwnerInformation into `pointers`
    /// pointers and `more` bytes; `other` is the worker thread.
    fn owner(&mut self, label: &str, handle: u64, pointers: u32, more: u32, other: u32) {
        let (status, ret) = self.query("NtQueryMutant", handle, 1, pointers * self.ptr + more);
        let mut line = format!("mutant {label} class=1 len={pointers}p+{more}: status={status:#010x} ret=");
        line += &match ret {
            UNTOUCHED => "untouched".to_string(),
            ret if ret % self.ptr == 0 => format!("{}p", ret / self.ptr),
            ret => ret.to_string(),
        };
        if status == 0 {
            let who = |value: u64, own: u32, other: u32| match value {
                0 => "0",
                value if value == u64::from(own) => "own",
                value if other != 0 && value == u64::from(other) => "other",
                _ => "unknown",
            };
            let (process, thread) = (self.m.read_ptr(INFO).unwrap(), self.m.read_ptr(INFO + self.ptr).unwrap());
            let pid = self.ctx.shared.borrow().pid;
            line += &format!(" process={} thread={}", who(process, pid, 0), who(thread, self.thread, other));
        }
        self.lines.push(line);
    }

    /// The probe's `release`.
    fn release(&mut self, label: &str, handle: u64) {
        self.m.write_u32(RET, UNTOUCHED).unwrap();
        let status = self.nt("NtReleaseMutant", &[handle, RET.into()]);
        self.lines.push(format!("mutant {label} release: status={status:#010x} previous={}", self.m.read_u32(RET).unwrap() as i32));
    }

    /// The probe's `semaphore`.
    fn semaphore(&mut self, label: &str, handle: u64, class: i32, length: u32) {
        let (status, ret) = self.query("NtQuerySemaphore", handle, class, length);
        let mut line = format!("semaphore {label} class={class} len={length}: status={status:#010x} ret={ret}");
        if status == 0 && class == 0 {
            line += &format!(" count={} maximum={}", self.m.read_u32(INFO).unwrap() as i32, self.m.read_u32(INFO + 4).unwrap() as i32);
        }
        self.lines.push(line);
    }

    /// A query with no place for the returned length, or with no buffer
    /// either.
    fn bare(&mut self, kind: &str, name: &str, handle: u64) {
        let status = self.nt(name, &[handle, 0, INFO.into(), 8, 0]);
        self.lines.push(format!("{kind} no returned length: status={status:#010x}"));
        let status = self.nt(name, &[handle, 0, 0, 8, 0]);
        self.lines.push(format!("{kind} no buffer: status={status:#010x}"));
    }
}

/// The probe's `mutants`.
fn mutants(me: &mut Process) {
    let m = me.kernel("CreateMutexW", &[0, 0, 0]);
    let event = me.kernel("CreateEventW", &[0, 1, 0, 0]);
    me.mutant("free", m, 0, 8);
    me.owner("free", m, 2, 0, 0);
    me.release("free", m);
    me.wait("mutant", m);
    me.mutant("owned once", m, 0, 8);
    me.owner("owned once", m, 2, 0, 0);
    me.wait("mutant", m);
    me.mutant("owned twice", m, 0, 8);
    me.wait("mutant", m);
    me.mutant("owned three times", m, 0, 8);
    me.release("owned three times", m);
    me.release("owned twice", m);
    me.mutant("owned once again", m, 0, 8);
    me.release("owned once", m);
    me.mutant("released", m, 0, 8);
    me.release("released", m);

    // Another thread's, then abandoned by it.
    let (main, worker) = (me.thread, crate::win32::tid::next_id());
    me.thread = worker;
    let held = me.kernel("WaitForSingleObject", &[m, 30000]);
    me.thread = main;
    me.lines.push(format!("mutant worker holds {held}"));
    me.mutant("another thread's", m, 0, 8);
    me.owner("another thread's", m, 2, 0, worker);
    me.release("another thread's", m);
    me.wait("mutant", m);
    SystemCalls::thread_exited(&me.ctx, &mut me.m, worker, 0);
    me.lines.push("mutant worker ended 0".to_string());
    me.mutant("abandoned", m, 0, 8);
    me.owner("abandoned", m, 2, 0, worker);
    me.wait("mutant", m);
    me.mutant("abandoned, taken", m, 0, 8);
    me.owner("abandoned, taken", m, 2, 0, worker);
    me.release("abandoned, taken", m);
    me.mutant("abandoned, released", m, 0, 8);
    me.wait("mutant", m);
    me.mutant("taken again", m, 0, 8);
    me.release("taken again", m);

    // Made owned.
    let own = me.kernel("CreateMutexW", &[0, 1, 0]);
    me.mutant("made owned", own, 0, 8);
    me.release("made owned", own);
    me.kernel("CloseHandle", &[own]);

    // The lengths and the classes.
    for length in [0, 1, 4, 7, 8, 9, 16] {
        me.mutant("length", m, 0, length);
    }
    for (pointers, more) in [(0, 0), (1, 0), (2, 1), (3, 0)] {
        me.owner("length", m, pointers, more, 0);
    }
    for class in [2, 3, -1] {
        me.mutant("class", m, class, 8);
    }
    me.bare("mutant", "NtQueryMutant", m);

    // The handles.
    let narrow = me.narrowed(m, SYNCHRONIZE);
    let query = me.narrowed(m, 1);
    me.mutant("may wait", narrow, 0, 8);
    me.mutant("may wait", narrow, 0, 4);
    me.mutant("may wait", narrow, 2, 8);
    me.owner("may wait", narrow, 2, 0, 0);
    me.mutant("may query", query, 0, 8);
    me.owner("may query", query, 2, 0, 0);
    for (label, handle) in [("an event", event), ("no handle", 0)] {
        me.mutant(label, handle, 0, 8);
        me.mutant(label, handle, 0, 4);
        me.mutant(label, handle, 2, 8);
    }
    me.mutant("a closed handle", 0x7FF8, 0, 8);
}

/// The probe's `semaphores`.
fn semaphores(me: &mut Process) {
    let s = me.kernel("CreateSemaphoreW", &[0, 1, 3, 0]);
    let event = me.kernel("CreateEventW", &[0, 1, 0, 0]);
    me.semaphore("made", s, 0, 8);
    me.wait("semaphore", s);
    me.semaphore("taken", s, 0, 8);
    let released = me.kernel("ReleaseSemaphore", &[s, 3, 0]);
    me.lines.push(format!("semaphore release {released}"));
    me.semaphore("full", s, 0, 8);
    me.wait("semaphore", s);
    me.semaphore("one taken", s, 0, 8);
    for length in [0, 1, 4, 7, 8, 9, 16] {
        me.semaphore("length", s, 0, length);
    }
    for class in [1, 2, -1] {
        me.semaphore("class", s, class, 8);
    }
    me.bare("semaphore", "NtQuerySemaphore", s);
    let narrow = me.narrowed(s, SYNCHRONIZE);
    let query = me.narrowed(s, 1);
    let modify = me.narrowed(s, 2);
    me.semaphore("may wait", narrow, 0, 8);
    me.semaphore("may wait", narrow, 0, 4);
    me.semaphore("may wait", narrow, 1, 8);
    me.semaphore("may query", query, 0, 8);
    me.semaphore("may release", modify, 0, 8);
    for (label, handle) in [("an event", event), ("no handle", 0)] {
        me.semaphore(label, handle, 0, 8);
        me.semaphore(label, handle, 0, 4);
        me.semaphore(label, handle, 1, 8);
    }
    me.semaphore("a closed handle", 0x7FF8, 0, 8);
}

/// The lines a program of `ptr`-byte pointers printed on Windows.
fn windows(ptr: u32) -> Vec<&'static str> {
    let mut lines: Vec<&str> = Vec::new();
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        match line.strip_prefix("x86: ") {
            Some(own) if ptr == 4 => *lines.last_mut().unwrap() = own,
            Some(_) => {}
            None => lines.push(line),
        }
    }
    lines
}

fn replay(ptr: u32) {
    let mut me = Process::new(ptr);
    mutants(&mut me);
    semaphores(&mut me);
    let windows = windows(ptr);
    let wrong: Vec<String> = windows.iter().zip(&me.lines).filter(|(windows, otw)| windows != otw).map(|(windows, otw)| format!("{otw} (Windows: {windows})")).collect();
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(me.lines.len(), windows.len());
}

#[test]
fn mutant_and_semaphore_queries_in_a_32_bit_process_as_on_windows() {
    replay(4);
}

#[test]
fn mutant_and_semaphore_queries_in_a_64_bit_process_as_on_windows() {
    replay(8);
}

/// A mutex and a semaphore other processes share (named ones are) answer
/// the same.
#[test]
fn shared_objects_are_queried_too() {
    let mut me = Process::new(8);
    me.m.write_bytes(0x2000, &"otw-ntmutant-shared\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    let m = me.kernel("CreateMutexW", &[0, 1, 0x2000]);
    me.mutant("named", m, 0, 8);
    me.owner("named", m, 2, 0, 0);
    me.m.write_bytes(0x2000, &"otw-ntmutant-shared-s\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    let s = me.kernel("CreateSemaphoreW", &[0, 2, 5, 0x2000]);
    me.semaphore("named", s, 0, 8);
    assert_eq!(
        me.lines,
        [
            "mutant named class=0 len=8: status=0x00000000 ret=8 count=0 owned=1 abandoned=0",
            "mutant named class=1 len=2p+0: status=0x00000000 ret=2p process=own thread=own",
            "semaphore named class=0 len=8: status=0x00000000 ret=8 count=2 maximum=5",
        ]
    );
}

#[test]
fn the_count_of_a_mutex() {
    assert_eq!(current_count(0), 1, "free");
    assert_eq!(current_count(1), 0);
    assert_eq!(current_count(3), -2);
}
