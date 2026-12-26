//! The access of opened and duplicated event, mutex, semaphore and timer
//! handles (#2332): each line `objacc2332.c` printed on Windows names a
//! handle ("open event 0x00100000") and what it may do; a 32-bit and a
//! 64-bit process of the test's own make the handle and ask the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestMemory;

/// `scripts/windows-oracle/objacc2332.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("testdata/objacc2332-windows.txt");

const KINDS: [&str; 4] = ["event", "mutex", "semaphore", "timer"];
const NAME: u32 = 0x1000;
const OUT: u32 = 0x1800;
const INFO: u32 = 0x1900;
const DUE: u32 = 0x1A00;
const ATTRIBUTES: u32 = 0x2000;
const SYNCHRONIZE: u64 = 0x0010_0000;
const ME: u64 = u64::MAX;

struct Process {
    ctx: ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
    makers: [u64; 4],
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        // (The tests run side by side: a process and names of its own.)
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let mut me = Self { ctx, m: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), x64, makers: [0; 4] };
        for kind in 0..4 {
            me.makers[kind] = me.create(kind);
            assert_ne!(me.makers[kind], 0, "{}", KINDS[kind]);
        }
        me
    }

    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        if self.x64 {
            // (A 64-bit thread's is in its TEB.)
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead).unwrap();
        }
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    /// KERNEL32's `name` after SetLastError(0xdead).
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call_in("KERNEL32.dll", name, args)
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call_in("ntdll.dll", name, args).0 as u32
    }

    /// "ok" or "err N".
    fn res(&mut self, name: &str, args: &[u64]) -> String {
        match self.call(name, args) {
            (0, code) => format!("err {code}"),
            _ => "ok".into(),
        }
    }

    /// What this process's names start with.
    fn prefix(&self) -> String {
        format!("otw-objacc2332-{}-", if self.x64 { 64 } else { 32 })
    }

    fn name(&mut self, kind: usize) -> u64 {
        self.m.write_bytes(NAME, format!("{}{}\0", self.prefix(), KINDS[kind]).as_bytes()).unwrap();
        u64::from(NAME)
    }

    fn create(&mut self, kind: usize) -> u64 {
        let name = self.name(kind);
        match kind {
            0 => self.call("CreateEventA", &[0, 1, 1, name]).0,
            1 => self.call("CreateMutexA", &[0, 0, name]).0,
            2 => self.call("CreateSemaphoreA", &[0, 1, 2, name]).0,
            _ => self.call("CreateWaitableTimerA", &[0, 1, name]).0,
        }
    }

    fn open(&mut self, kind: usize, access: u64) -> (u64, u32) {
        let name = self.name(kind);
        let function = ["OpenEventA", "OpenMutexA", "OpenSemaphoreA", "OpenWaitableTimerA"][kind];
        self.call(function, &[access, 0, name])
    }

    /// NtOpenEvent, NtOpenMutant or NtOpenSemaphore by the native name:
    /// the status and the handle.
    fn nt_open(&mut self, kind: usize, access: u64) -> (u32, u64) {
        let ptr = self.m.ptr_size();
        let native = format!("\\Sessions\\{}\\BaseNamedObjects\\{}{}", crate::win32::kobj::SESSION, self.prefix(), KINDS[kind]);
        let units: Vec<u8> = native.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (string, text) = (ATTRIBUTES + 0x40, ATTRIBUTES + 0x80);
        self.m.write_bytes(text, &[units.as_slice(), &[0, 0]].concat()).unwrap();
        self.m.write_bytes(string, &(units.len() as u16).to_le_bytes()).unwrap();
        self.m.write_bytes(string + 2, &(units.len() as u16 + 2).to_le_bytes()).unwrap();
        self.m.write_ptr(string + ptr, u64::from(text)).unwrap();
        self.m.write_bytes(ATTRIBUTES, &[0; 0x30]).unwrap();
        self.m.write_u32(ATTRIBUTES, 6 * ptr).unwrap();
        self.m.write_ptr(ATTRIBUTES + 2 * ptr, u64::from(string)).unwrap();
        self.m.write_u32(ATTRIBUTES + 3 * ptr, 0x40).unwrap();
        self.m.write_ptr(OUT, 0).unwrap();
        let function = ["NtOpenEvent", "NtOpenMutant", "NtOpenSemaphore"][kind];
        let status = self.nt(function, &[OUT.into(), access, ATTRIBUTES.into()]);
        (status, self.m.read_ptr(OUT).unwrap())
    }

    fn duplicate(&mut self, source: u64, access: u64, options: u64) -> (u64, u32) {
        self.m.write_ptr(OUT, 0).unwrap();
        let (ok, error) = self.call("DuplicateHandle", &[ME, source, ME, OUT.into(), access, 0, options]);
        (if ok == 0 { 0 } else { self.m.read_ptr(OUT).unwrap() }, error)
    }

    fn close(&mut self, handle: u64) {
        self.call("CloseHandle", &[handle]);
    }

    /// The probe's `restore`.
    fn restore(&mut self, kind: usize) {
        let maker = self.makers[kind];
        match kind {
            0 => {
                self.call("SetEvent", &[maker]);
            }
            1 => while self.call("ReleaseMutex", &[maker]).0 != 0 {},
            2 => {
                while self.call("WaitForSingleObject", &[maker, 0]).0 == 0 {}
                self.call("ReleaseSemaphore", &[maker, 1, 0]);
            }
            _ => {
                self.call("CancelWaitableTimer", &[maker]);
            }
        }
    }

    /// The probe's `ask`, after "LABEL KIND 0xACCESS: ".
    fn ask(&mut self, kind: usize, handle: u64) -> String {
        self.m.write_bytes(INFO, &[0; 64]).unwrap();
        let status = self.nt("NtQueryObject", &[handle, 0, INFO.into(), 56, OUT.into()]);
        let granted = if status == 0 { format!("{:#08x}", self.m.read_u32(INFO + 4).unwrap()) } else { format!("({status:#010x})") };
        let wait = match self.call("WaitForSingleObject", &[handle, 0]) {
            (value, code) if value as u32 == u32::MAX => format!("err {code}"),
            (value, _) => format!("{}", value as u32),
        };
        let mut line = format!("granted={granted} wait={wait}");
        let info = u64::from(INFO);
        let out = u64::from(OUT);
        match kind {
            0 => {
                line += &format!(" set={}", self.res("SetEvent", &[handle]));
                line += &format!(" reset={}", self.res("ResetEvent", &[handle]));
                line += &format!(" pulse={}", self.res("PulseEvent", &[handle]));
                line += &format!(" query={:#010x}", self.nt("NtQueryEvent", &[handle, 0, info, 8, out]));
            }
            // (NtQueryMutant and NtQuerySemaphore: #2370.)
            1 => {
                line += &format!(" release={}", self.res("ReleaseMutex", &[handle]));
                line += &format!(" query={:#010x}", self.nt("NtQueryMutant", &[handle, 0, info, 8, out]));
            }
            2 => {
                line += &format!(" release={}", self.res("ReleaseSemaphore", &[handle, 1, 0]));
                line += &format!(" query={:#010x}", self.nt("NtQuerySemaphore", &[handle, 0, info, 8, out]));
            }
            _ => {
                self.m.write_bytes(DUE, &(-36_000_000_000i64).to_le_bytes()).unwrap();
                line += &format!(" set={}", self.res("SetWaitableTimer", &[handle, DUE.into(), 0, 0, 0, 0]));
                line += &format!(" cancel={}", self.res("CancelWaitableTimer", &[handle]));
                line += &format!(" query={:#010x}", self.nt("NtQueryTimer", &[handle, 0, info, 16, out]));
            }
        }
        self.restore(kind);
        line
    }

    /// What a handle made as `label` says, as the probe's line after its
    /// colon.
    fn handle_line(&mut self, label: &str, kind: usize, access: u64) -> String {
        let (handle, error) = match label {
            "made" => return self.ask(kind, self.makers[kind]),
            "made-again" => (self.create(kind), 0),
            "open" => self.open(kind, access),
            "ntopen" => match self.nt_open(kind, access) {
                (0, handle) => (handle, 0),
                (0xC000_0022, _) => (0, 5),
                (0xC000_0061, _) => (0, 1314),
                (status, _) => panic!("NtOpen {} {access:#x}: {status:#x}", KINDS[kind]),
            },
            "dup" => self.duplicate(self.makers[kind], access, 0),
            "dup-narrow" | "dup-narrow-same" => {
                let narrow = self.open(kind, SYNCHRONIZE).0;
                assert_ne!(narrow, 0);
                let copy = self.duplicate(narrow, access, if label == "dup-narrow" { 0 } else { 2 });
                self.close(narrow);
                copy
            }
            other => panic!("no label {other}"),
        };
        if handle == 0 {
            return format!("err {error}");
        }
        let line = self.ask(kind, handle);
        self.close(handle);
        line
    }
}

fn replay(x64: bool) {
    let mut me = Process::new(x64);
    let mut wrong = Vec::new();
    let mut asked = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (head, windows) = line.split_once(": ").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let Some(kind) = KINDS.iter().position(|kind| *kind == words[1]).filter(|_| words.len() == 3 && words[2].starts_with("0x")) else {
            continue; // (The names that open nothing: below.)
        };
        let access = u64::from_str_radix(&words[2][2..], 16).unwrap();
        // The lines the kept file leaves out say the same: NtOpen as
        // Open (no NtOpenTimer here), a copy of a handle that may only
        // wait as a copy of the maker's.
        let labels: &[&str] = match words[0] {
            "open" if kind < 3 => &["open", "ntopen"],
            "dup" => &["dup", "dup-narrow"],
            _ => &words[..1],
        };
        for label in labels {
            let otw = me.handle_line(label, kind, if words[0] == "made-again" { 0 } else { access });
            asked += 1;
            if otw != windows {
                wrong.push(format!("{label} {} {access:#010x}: {otw} (Windows: {windows})", KINDS[kind]));
            }
        }
    }
    // A name that is not there, one of another kind, no name.
    let named = |me: &mut Process, kind: usize, name: &str| {
        let name = if name.is_empty() { String::new() } else { format!("{}{name}", me.prefix()) };
        me.m.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
        let function = ["OpenEventA", "OpenMutexA", "OpenSemaphoreA", "OpenWaitableTimerA"][kind];
        match me.call(function, &[SYNCHRONIZE, 0, u64::from(NAME)]) {
            (0, code) => format!("err {code}"),
            _ => "ok".to_string(),
        }
    };
    let none = match me.call("OpenEventA", &[SYNCHRONIZE, 0, 0]) {
        (0, code) => format!("err {code}"),
        _ => "ok".to_string(),
    };
    let others = [
        ("open event missing", named(&mut me, 0, "none")),
        ("open event a mutex", named(&mut me, 0, "mutex")),
        ("open mutex an event", named(&mut me, 1, "event")),
        ("open semaphore a timer", named(&mut me, 2, "timer")),
        ("open timer a semaphore", named(&mut me, 3, "semaphore")),
        ("open event no name", none),
        ("open event empty name", named(&mut me, 0, "")),
    ];
    for (label, otw) in others {
        let windows = WINDOWS.lines().find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": "))).unwrap_or_else(|| panic!("{label}"));
        asked += 1;
        if otw != windows {
            wrong.push(format!("{label}: {otw} (Windows: {windows})"));
        }
    }
    assert!(wrong.is_empty(), "{} of {asked} differ:\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(asked, 4 * (3 + 24 + 24 + 24) + 3 * 24 + 7);
}

#[test]
fn rights_of_generic_and_maximum_access() {
    use crate::win32::sync::ObjectKind::{Event, Mutex};
    assert_eq!(on_open(Event, 0x8000_0000), Ok(0x0002_0001));
    assert_eq!(on_open(Event, 0x4000_0000), Ok(0x0002_0002));
    assert_eq!(on_open(Mutex, 0x4000_0000), Ok(0x0002_0000));
    assert_eq!(on_open(Event, 0x2000_0000), Ok(0x0012_0000));
    assert_eq!(on_open(Mutex, 0x0200_0000), Ok(0x001F_0001));
    assert_eq!(on_open(Mutex, 2), Err(5), "a mutex has no MODIFY_STATE");
    assert_eq!(on_open(Event, 0), Err(5));
    assert_eq!(on_open(Event, 0x0100_0000), Err(1314));
}

#[test]
fn opened_handles_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn opened_handles_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
