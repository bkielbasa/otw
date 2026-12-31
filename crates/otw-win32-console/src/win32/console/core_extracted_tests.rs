//! Console-dependent tests moved from mixed `otw-win32-core` test files
//! (#2821): process groups in `RTL_USER_PROCESS_PARAMETERS`, remote memory
//! queries while blocked on console input, ConPTY output backpressure,
//! UCRT standard-handle / no-handle streams, 64-bit heap routing past
//! console, 32-bit MSVCRT conio, and UCRT/MSVCRT conio invalid-parameter
//! handling.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::mpsc::{channel, Receiver, Sender};
use ::std::time::{Duration, Instant};

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::console;
use otw_win32_core::win32::kobj::{self, Object};
use otw_win32_core::win32::nt6::testing::{last_error, x64, x86, Sparse};
use otw_win32_core::win32::procparams::{install, peb_offsets, Layout};
use otw_win32_core::win32::ucrt::fd::{fd_read, fd_write};
use otw_win32_core::win32::x64::x64_function;
use otw_win32_core::win32::{ApiContext, ApiOutcome, GuestMemory};

// ── procparams_tests ───────────────────────────────────────────────────

struct GroupProcess {
    ctx: ApiContext,
    memory: Sparse,
    x64: bool,
    _drive: otw_win32_core::win32::crt::TestDir,
}

impl GroupProcess {
    const PEB: u32 = 0x7FFD_E000;

    fn new(tag: &str, x64: bool) -> Self {
        let drive = otw_win32_core::win32::crt::TestDir::drive(&format!("procparams-{tag}-{}", if x64 { 64 } else { 32 }));
        std::fs::create_dir_all(drive.join("Work").join("Sub")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().needs_nt = true;
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let tib = memory.current_tib();
        if x64 {
            memory.write_u64(tib + 0x60, u64::from(Self::PEB)).unwrap();
        } else {
            memory.write_u32(tib + 0x30, Self::PEB).unwrap();
        }
        Self { ctx, memory, x64, _drive: drive }
    }

    fn block(&mut self) -> u32 {
        self.memory.read_ptr(Self::PEB + peb_offsets(self.x64).0).unwrap() as u32
    }
}

/// `ctrl2404.c pgid` (#2404): where a process finds the group it is in,
/// and that a child's is its parent's unless it leads one of its own.
#[test]
fn the_process_group_is_where_windows_keeps_it_and_a_childs_is_its_parents() {
    let kept = include_str!("../../../../otw-win32-core/src/win32/testdata/ctrl2404-windows.txt");
    let offsets: Vec<u32> = kept
        .lines()
        .filter_map(|line| line.strip_prefix("pgid the group id is at ")?.strip_suffix(" of the process parameters"))
        .map(|hex| u32::from_str_radix(hex, 16).unwrap())
        .collect();
    // The x64 build's line, then the x86 one's.
    assert_eq!(offsets.len(), 2);
    for (x64, offset) in [(true, offsets[0]), (false, offsets[1])] {
        assert_eq!(Layout { x64 }.process_group_id(), offset, "x64 {x64}");
        let pid = |parent: u32| kobj::with(|k| k.new_pid(parent, false));
        let first = pid(0);
        let (child, leader) = (pid(first), pid(first));
        let member = pid(leader);
        console::child_created(first, child, 0, false, None);
        console::child_created(first, leader, 0x200, false, None);
        console::child_created(leader, member, 0, false, None);
        // (The first process leads its own group here.)
        // (One process's memory, its parameters made anew as each.)
        let mut p = GroupProcess::new("group", x64);
        for (process, group) in [(first, first), (child, first), (leader, leader), (member, leader)] {
            p.ctx.shared.borrow_mut().pid = process;
            install(&p.ctx, &mut p.memory);
            let block = p.block();
            assert_eq!(p.memory.read_u32(block + offset), Some(group), "x64 {x64}");
        }
        for process in [member, leader, child, first] {
            console::process_ended(process);
        }
    }
}

// ── remote_tests ───────────────────────────────────────────────────────

struct RemoteMem {
    plain: Sparse,
    next_region: u32,
    thread: u32,
}

impl GuestMemory for RemoteMem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.plain.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.plain.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.plain.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.plain.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += size.max(1).next_multiple_of(0x1000);
        Some(at)
    }
}

struct RemoteProc {
    ctx: ApiContext,
    m: RemoteMem,
}

impl RemoteProc {
    const OUT: u32 = 0x2000;
    const BUFFER: u32 = 0x3000;

    fn new() -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
        }
        let thread = otw_win32_core::win32::tid::new_thread(pid);
        otw_win32_core::win32::remote::open(pid);
        Self { ctx, m: RemoteMem { plain: Sparse::new(8), next_region: 0x6000_0000, thread } }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "kernel32.dll", &import, &Args::from_wide(args, true), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn alloc_with(&mut self, bytes: &[u8]) -> u64 {
        let at = self.call("VirtualAlloc", &[0, 0x1000, 0x3000, 4]).0;
        assert_ne!(at, 0);
        self.m.write_bytes(at as u32, bytes).unwrap();
        at
    }

    fn read(&mut self, process: u64, at: u64, len: u32) -> Result<Vec<u8>, u32> {
        self.m.write_bytes(Self::OUT, &[0; 8]).unwrap();
        match self.call("ReadProcessMemory", &[process, at, u64::from(Self::BUFFER), u64::from(len), u64::from(Self::OUT)]) {
            (0, error) => Err(error),
            _ => {
                assert_eq!(self.m.read_u64(Self::OUT), Some(u64::from(len)), "the count read");
                Ok(self.m.read_bytes(Self::BUFFER, len as usize).unwrap())
            }
        }
    }

    fn write(&mut self, process: u64, at: u64, bytes: &[u8]) -> Result<(), u32> {
        self.m.write_bytes(Self::BUFFER, bytes).unwrap();
        self.m.write_bytes(Self::OUT, &[0; 8]).unwrap();
        match self.call("WriteProcessMemory", &[process, at, u64::from(Self::BUFFER), bytes.len() as u64, u64::from(Self::OUT)]) {
            (0, error) => Err(error),
            _ => {
                assert_eq!(self.m.read_u64(Self::OUT), Some(bytes.len() as u64), "the count written");
                Ok(())
            }
        }
    }

    fn query(&mut self, process: u64, at: u64) -> (u64, u32, u32) {
        self.m.write_bytes(Self::BUFFER, &[0; 48]).unwrap();
        let written = self.call("VirtualQueryEx", &[process, at, u64::from(Self::BUFFER), 48]).0;
        assert_eq!(written, 48, "VirtualQueryEx's MEMORY_BASIC_INFORMATION");
        let base = self.m.read_u64(Self::BUFFER).unwrap();
        (base, self.m.read_u32(Self::BUFFER + 32).unwrap(), self.m.read_u32(Self::BUFFER + 36).unwrap())
    }
}

type RemoteJob = Box<dyn FnOnce(&mut RemoteProc) -> u64 + Send>;

struct RemoteTarget {
    jobs: Option<Sender<RemoteJob>>,
    done: Receiver<u64>,
    pid: u32,
    host: Option<::std::thread::JoinHandle<()>>,
}

impl RemoteTarget {
    fn new() -> Self {
        let (jobs, take) = channel::<RemoteJob>();
        let (give, done) = channel();
        let (ids, said) = channel();
        let host = ::std::thread::spawn(move || {
            let mut p = RemoteProc::new();
            let pid = p.pid();
            ids.send(pid).unwrap();
            while let Ok(job) = take.recv() {
                if give.send(job(&mut p)).is_err() {
                    break;
                }
            }
            otw_win32_core::win32::remote::close(pid);
            kobj::with(|k| k.close_all(pid));
        });
        let pid = said.recv().unwrap();
        Self { jobs: Some(jobs), done, pid, host: Some(host) }
    }

    fn start(&self, job: impl FnOnce(&mut RemoteProc) -> u64 + Send + 'static) {
        self.jobs.as_ref().unwrap().send(Box::new(job)).unwrap();
    }

    fn result(&self) -> u64 {
        self.done.recv_timeout(Duration::from_secs(20)).expect("the target's job ended")
    }

    fn run(&self, job: impl FnOnce(&mut RemoteProc) -> u64 + Send + 'static) -> u64 {
        self.start(job);
        self.result()
    }

    fn still_waiting(&self) -> bool {
        self.done.recv_timeout(Duration::from_millis(300)).is_err()
    }

    fn alloc_with(&self, bytes: &'static [u8]) -> u64 {
        self.run(move |p| p.alloc_with(bytes))
    }

    fn own_word(&self, at: u64) -> u64 {
        self.run(move |p| u64::from_le_bytes(p.m.read_bytes(at as u32, 8).unwrap().try_into().unwrap()))
    }

    fn start_asleep(&self, job: impl FnOnce(&mut RemoteProc) -> u64 + Send + 'static) {
        self.start(job);
        ::std::thread::sleep(Duration::from_millis(150));
    }
}

impl Drop for RemoteTarget {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(host) = self.host.take() {
            let _ = host.join();
        }
    }
}

#[test]
fn a_process_blocked_reading_its_console_answers_at_once_and_reads_its_line() {
    const ASKER_RIGHTS: u64 = 0x8 | 0x10 | 0x20 | 0x40 | 0x400;
    let at_once = |what: &str, f: &mut dyn FnMut() -> ()| {
        let started = Instant::now();
        f();
        assert!(started.elapsed() < Duration::from_millis(1500), "{what} took {:?}: the target did not answer while it waited", started.elapsed());
    };
    let target = RemoteTarget::new();
    let at = target.alloc_with(b"console.");
    let pid = target.pid;
    let con = console::with(|s| {
        let id = s.create("remote");
        s.attach(pid, id);
        id
    });
    target.start_asleep(|p| {
        let line = console::read_std(&p.ctx, &mut p.m, 64).expect("a console");
        u64::from(line.as_deref() == Some(b"typed\r\n"))
    });
    let mut asker = RemoteProc::new();
    let process = asker.call("OpenProcess", &[ASKER_RIGHTS, 0, u64::from(target.pid)]).0;
    assert_ne!(process, 0);
    at_once("ReadProcessMemory", &mut || assert_eq!(asker.read(process, at, 8), Ok(b"console.".to_vec())));
    at_once("WriteProcessMemory", &mut || assert_eq!(asker.write(process, at, b"answered"), Ok(())));
    at_once("VirtualQueryEx", &mut || assert_eq!(asker.query(process, at), (at, 0x1000, 4)));
    assert!(target.still_waiting(), "the console read ended with nothing typed");
    let units: Vec<u16> = "typed\r".encode_utf16().collect();
    console::with(|s| s.consoles.get_mut(&con).unwrap().type_text(&units));
    console::input_came(con);
    assert_eq!(target.result(), 1, "the line typed");
    assert_eq!(target.own_word(at), u64::from_le_bytes(*b"answered"));
    let asker_pid = asker.pid();
    otw_win32_core::win32::remote::close(asker_pid);
    kobj::with(|k| k.close_all(asker_pid));
}

// ── ipc/runtime_write_tests ────────────────────────────────────────────

struct Between {
    pipe: u64,
    reader_pid: u32,
    reader: u32,
    writer_pid: u32,
    writer: u32,
}

fn between(size: u32) -> Between {
    let reader_pid = kobj::with(|k| k.new_pid(0, false));
    let writer_pid = kobj::with(|k| k.new_pid(reader_pid, false));
    kobj::with(|k| {
        let pipe = k.new_pipe("");
        let p = k.pipes.get_mut(&pipe).unwrap();
        p.connected = true;
        p.sizes = [size; 2];
        let reader = k.create(reader_pid, Object::PipeEnd { pipe, side: 0 }).unwrap();
        let writer = k.create(writer_pid, Object::PipeEnd { pipe, side: 1 }).unwrap();
        Between { pipe, reader_pid, reader, writer_pid, writer }
    })
}

fn crt_call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let x64 = m.1 == 8;
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{dll} {name}"));
    if x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
}

#[test]
fn a_pseudo_console_s_output_waits_for_its_terminal_to_read() {
    const BUF: u64 = 0x1_0000;
    const OUT: u64 = 0x8100;
    let b = between(16);
    let terminal = ApiContext::default();
    terminal.shared.borrow_mut().pid = b.reader_pid;
    let mut tm = Sparse::new(4);
    let (input, output) = kobj::with(|k| {
        let inp = k.new_pipe("");
        k.pipes.get_mut(&inp).unwrap().connected = true;
        let input = k.create(b.reader_pid, Object::PipeEnd { pipe: inp, side: 0 }).unwrap();
        let output = k.duplicate(b.writer_pid, b.writer, b.reader_pid, None).unwrap();
        (input, output)
    });
    let size = 80 | (25 << 16);
    let kernel = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| crt_call(ctx, m, "KERNEL32.dll", name, args);
    assert_eq!(kernel(&terminal, &mut tm, "CreatePseudoConsole", &[size, u64::from(input), u64::from(output), 0, OUT]), 0);
    let hpcon = tm.read_u32(OUT as u32).unwrap();
    let child_pid = b.writer_pid;
    console::with(|s| s.attach(child_pid, hpcon & 0xFFFF));
    let thread = ::std::thread::spawn(move || {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = child_pid;
        let mut m = Sparse::new(4);
        m.write_bytes(BUF as u32, &[b'c'; 100]).unwrap();
        let ok = crt_call(&ctx, &mut m, "KERNEL32.dll", "WriteFile", &[u64::from(console::STD_HANDLES[1]), BUF, 100, OUT, 0]);
        (ok, m.read_u32(OUT as u32).unwrap())
    });
    loop {
        let generation = kobj::generation();
        if kobj::with(|k| k.pipes.get(&b.pipe).is_some_and(|p| !p.stalled[0].is_empty())) {
            break;
        }
        kobj::wait_change(generation, Duration::from_millis(10));
    }
    let read_ctx = ApiContext::default();
    read_ctx.shared.borrow_mut().pid = b.reader_pid;
    let mut got = Vec::new();
    while got.len() < 100 {
        let mut no_mem = otw_win32_core::win32::heap::NoGuestMemory;
        let chunk = otw_win32_core::win32::ipc::pipe_read(&read_ctx, &mut no_mem, b.reader, (100 - got.len()) as u32).unwrap().unwrap();
        assert!(!chunk.is_empty());
        got.extend_from_slice(&chunk);
    }
    assert_eq!(got, [b'c'; 100]);
    assert_eq!(thread.join().unwrap(), (1, 100));
    assert_eq!(kernel(&terminal, &mut tm, "ClosePseudoConsole", &[u64::from(hpcon)]), 0);
    kobj::with(|k| {
        k.close(b.reader_pid, b.reader);
        k.close(b.writer_pid, b.writer);
        k.close(b.reader_pid, input);
    });
}

// ── ucrt/stream_tests ──────────────────────────────────────────────────

#[test]
fn standard_output_goes_to_the_pipe_a_parent_gave() {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let (output, input, reader, writer) = kobj::with(|k| {
        let out = k.new_pipe("");
        let inp = k.new_pipe("");
        for pipe in [out, inp] {
            let p = k.pipes.get_mut(&pipe).unwrap();
            p.connected = true;
            p.sizes = [4096; 2];
        }
        (
            k.create(pid, Object::PipeEnd { pipe: out, side: 1 }).unwrap(),
            k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }).unwrap(),
            k.create(pid, Object::PipeEnd { pipe: out, side: 0 }).unwrap(),
            k.create(pid, Object::PipeEnd { pipe: inp, side: 1 }).unwrap(),
        )
    });
    ctx.shared.borrow_mut().std_handles = [input, output, output];
    assert_eq!(fd_write(&ctx, &mut otw_win32_core::win32::heap::NoGuestMemory, 1, b"printed"), Some(7));
    assert_eq!(otw_win32_core::win32::ipc::pipe_read(&ctx, &mut otw_win32_core::win32::heap::NoGuestMemory, reader, 64), Some(Ok(b"printed".to_vec())));
    assert_eq!(otw_win32_core::win32::ipc::pipe_write(&ctx, writer, b"typed"), Some(Ok(5)));
    kobj::with(|k| k.close(pid, writer));
    assert_eq!(fd_read(&ctx, &mut otw_win32_core::win32::heap::NoGuestMemory, 0, 64), Some(b"typed".to_vec()));
    assert_eq!(fd_read(&ctx, &mut otw_win32_core::win32::heap::NoGuestMemory, 0, 64), Some(Vec::new()), "the end of the input");
}

#[test]
fn the_c_runtime_with_no_standard_handles_answers_as_windows_and_a_console_got_later_changes_nothing() {
    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/std1209-windows.txt");
    let section = "== the C runtime, DETACHED_PROCESS, its DLL (/MD), no standard handles";
    let windows: String = WINDOWS
        .lines()
        .skip_while(|l| *l != section)
        .skip(1)
        .take_while(|l| !l.is_empty())
        .filter(|l| l.starts_with("  crt "))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(!windows.is_empty());
    let ctx = ApiContext::default();
    let mut m = Sparse::new(8);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.std_none = [true; 3];
        shared.crt_no_std = [true; 3];
    }
    let ucrt = |m: &mut Sparse, name: &str, args: &[u64]| otw_win32_core::win32::ucrt::call(&ctx, m, name, args).unwrap();
    let errno_at = ucrt(&mut m, "_errno", &[]).wide.unwrap() as u32;
    let stream = |m: &mut Sparse, i: u64| ucrt(m, "__acrt_iob_func", &[i]).wide.unwrap();
    let (stdin, stdout, stderr) = (stream(&mut m, 0), stream(&mut m, 1), stream(&mut m, 2));
    m.write_bytes(0x500, b"x\0").unwrap();
    let mut ours = String::new();
    let mut line = |m: &mut Sparse, what: &str, name: &str, args: &[u64]| {
        m.write_u32(errno_at, 0).unwrap();
        let value = if name == "AllocConsole" {
            let import = ImportName::ByName(name.into());
            u64::from(SystemCalls::call(&ctx, m, "KERNEL32.dll", &import, &Args::narrow(&[]), 0).unwrap().value)
        } else {
            let outcome = ucrt(m, name, args);
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        let value = if value >> 32 == 0 { i64::from(value as u32 as i32) } else { value as i64 };
        ours += &format!("  crt {what}: {value}, errno {}\n", m.read_u32(errno_at).unwrap());
    };
    line(&mut m, "_fileno(stdin)", "_fileno", &[stdin]);
    line(&mut m, "_fileno(stdout)", "_fileno", &[stdout]);
    line(&mut m, "_fileno(stderr)", "_fileno", &[stderr]);
    for fd in 0..3 {
        line(&mut m, &format!("_get_osfhandle({fd})"), "_get_osfhandle", &[fd]);
    }
    line(&mut m, "_isatty(1)", "_isatty", &[1]);
    line(&mut m, "printf", "__stdio_common_vfprintf", &[0, stdout, 0x500, 0, 0]);
    line(&mut m, "fflush(stdout)", "fflush", &[stdout]);
    line(&mut m, "puts", "puts", &[0x500]);
    line(&mut m, "fputs(stderr)", "fputs", &[0x500, stderr]);
    line(&mut m, "fprintf(stderr)", "__stdio_common_vfprintf", &[0, stderr, 0x500, 0, 0]);
    line(&mut m, "_write(1)", "_write", &[1, 0x500, 1]);
    line(&mut m, "_write(2)", "_write", &[2, 0x500, 1]);
    line(&mut m, "_read(0)", "_read", &[0, 0x600, 1]);
    line(&mut m, "fgetc(stdin)", "fgetc", &[stdin]);
    line(&mut m, "AllocConsole", "AllocConsole", &[]);
    line(&mut m, "then _get_osfhandle(1)", "_get_osfhandle", &[1]);
    line(&mut m, "then printf", "__stdio_common_vfprintf", &[0, stdout, 0x500, 0, 0]);
    line(&mut m, "then fflush(stdout)", "fflush", &[stdout]);
    line(&mut m, "then _write(1)", "_write", &[1, 0x500, 1]);
    assert_eq!(ours, windows);
    let pid = ctx.shared.borrow().pid;
    console::process_ended(pid);
}

// ── x64/heap_route_tests ───────────────────────────────────────────────

#[test]
fn heap_functions_are_kernel32s_alone() {
    const HEAP: u32 = 0x1234;
    let heap_process = || {
        let (ctx, memory) = x64();
        let extra = (otw_win32_core::kernel::memory::HEAP64_EXTRA_BASE, otw_win32_core::kernel::memory::HEAP64_EXTRA_SIZE);
        ctx.shared.borrow_mut().heap.add_range(extra.0, extra.1);
        (ctx, memory)
    };
    let answer = |outcome: Option<ApiOutcome>| {
        let outcome = outcome.expect("handled");
        (outcome.value, outcome.arg_count)
    };
    let (ctx, mut memory) = heap_process();
    let block = u64::from(otw_win32_core::win32::vmem::heap_alloc(&ctx, &mut memory, 16).unwrap());
    for name in ["HeapAlloc", "HeapFree", "HeapReAlloc", "HeapSize"] {
        let args = [u64::from(HEAP), 0, block, 32];
        assert!(console::call_any(&ctx, &mut memory, name, &args).is_none(), "console: {name}");
        assert!(otw_win32_core::win32::procs::api::call(&ctx, &mut memory, name, &args).is_none(), "procs: {name}");
        assert!(otw_win32_core::win32::ipc::call(&ctx, &mut memory, name, &args).is_none(), "ipc: {name}");
        assert!(otw_win32_core::win32::seh64::call(&ctx, &mut memory, name, &args).is_none(), "seh64: {name}");
        assert!(otw_win32_core::win32::nt::call(&ctx, &mut memory, name, &args).is_none(), "nt: {name}");
        assert!(otw_win32_core::win32::nt6::call(&ctx, &mut memory, name, &args).is_none(), "nt6: {name}");
        assert!(x64_function(&ctx, &mut memory, name, &args).is_none(), "x64_function: {name}");
        let import = ImportName::ByName(name.into());
        assert!(otw_win32_core::win32::dlls::registry::arg_count64("KERNEL32.dll", &import).is_none(), "a leaf: {name}");
        let count = SystemCalls::arg_count64(&ctx, "KERNEL32.dll", &import);
        assert!(count.is_some(), "{name}");
        assert_eq!(count, otw_win32_core::win32::kernel32::arg_count(name), "{name}");
        assert_eq!(count, SystemCalls::arg_count(&ctx, "KERNEL32.dll", &import), "{name}");
    }
    let (whole, mut whole_memory) = heap_process();
    let (straight, mut straight_memory) = heap_process();
    let first = |ctx: &ApiContext, memory: &mut Sparse| {
        let a = otw_win32_core::win32::vmem::heap_alloc(ctx, memory, 8).unwrap();
        let b = otw_win32_core::win32::vmem::heap_alloc(ctx, memory, 8).unwrap();
        (a, b)
    };
    let (block, other) = first(&whole, &mut whole_memory);
    assert_eq!(first(&straight, &mut straight_memory), (block, other));
    let calls = [
        ("HeapAlloc", vec![HEAP, 0x8, 40]),
        ("HeapAlloc", vec![HEAP, 0, 24]),
        ("HeapSize", vec![HEAP, 0, block]),
        ("HeapReAlloc", vec![HEAP, 0x8, block, 100]),
        ("HeapReAlloc", vec![HEAP, 0x10, other, 0x10_0000]),
        ("HeapFree", vec![HEAP, 0, other]),
        ("HeapAlloc", vec![HEAP, 0, 0xFFFF_FFF0]),
        ("HeapSize", vec![HEAP, 0, other]),
        ("HeapFree", vec![HEAP, 0, 0]),
    ];
    for (name, args) in calls {
        let import = ImportName::ByName(name.into());
        whole.shared.borrow_mut().last_error = 0;
        straight.shared.borrow_mut().last_error = 0;
        let by_all = answer(otw_win32_core::win32::dispatch_program(&whole, &mut whole_memory, "KERNEL32.dll", &import, &args, 0));
        let by_kernel32 = answer(otw_win32_core::win32::heap_program(&straight, &mut straight_memory, &import, &args));
        assert_eq!(by_kernel32, by_all, "{name}{args:x?}");
        assert_eq!(last_error(&straight), last_error(&whole), "{name}{args:x?}: last error");
    }
}

// ── msvcrt.rs ──────────────────────────────────────────────────────────

#[test]
fn a_32_bit_program_reads_its_keys_with_conio() {
    use otw_win32_core::win32::nt6::testing::call32;
    let (ctx, mut m) = x86();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let con = console::with(|s| {
        let id = s.create("msvcrt");
        s.attach(pid, id);
        id
    });
    console::with(|s| s.consoles.get_mut(&con).unwrap().type_text(&[b'k' as u16]));
    assert_eq!(call32(&ctx, &mut m, "msvcrt.dll", "_kbhit", &[]), 1);
    assert_eq!(call32(&ctx, &mut m, "msvcrt.dll", "_getch", &[]), u64::from(b'k'));
}

// ── ucrt/invalid2424_tests (conio lines) ───────────────────────────────

mod inv2424_conio {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::{x64, x86, ApiContext, ApiOutcome, Args, GuestMemory, ImportName, Sparse, SystemCalls};

    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/inv2424-windows.txt");
    const WINDOWS_X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/inv2424-windows-x86.txt");
    const FAST_FAIL: u32 = 0xC000_0409;
    const HANDLER: u64 = 0x7_1000;
    const BUF: u64 = 0x3000;
    const STR: u64 = 0x3100;
    const WBUF: u64 = 0x3200;
    const WSTR: u64 = 0x3300;
    const IP: u64 = 0x3400;
    const ZP: u64 = 0x3410;
    const PP: u64 = 0x3420;
    const LITERALS: u64 = 0x4000;

    struct Guest {
        m: Sparse,
        errno_at: u32,
        runs: u32,
        first: Option<(Vec<u64>, u32)>,
    }

    impl GuestMemory for Guest {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.m.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.m.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.m.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.m.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            if func == HANDLER {
                if self.runs == 0 {
                    let errno = self.m.read_u32(self.errno_at).unwrap_or(0);
                    self.first = Some((args.to_vec(), errno));
                }
                self.runs += 1;
            }
            Some(0)
        }
    }

    #[derive(Clone, Copy)]
    enum Runtime {
        Ucrt,
        Msvcrt,
    }

    #[derive(Clone, Copy)]
    enum Arg {
        Word(u64),
        Quad(u64),
    }

    struct Program {
        ctx: ApiContext,
        m: Guest,
        wide: bool,
        runtime: Runtime,
        literals: u64,
    }

    impl Program {
        fn new(wide: bool, runtime: Runtime) -> Self {
            let (ctx, base) = if wide { x64() } else { x86() };
            let mut m = Guest { m: base, errno_at: 0, runs: 0, first: None };
            let errno_args = if wide { Args::new(Vec::new(), true) } else { Args::narrow(&[]) };
            let errno_out = SystemCalls::call(&ctx, &mut m, "ucrtbase.dll", &ImportName::ByName("_errno".into()), &errno_args, 0)
                .expect("_errno on ucrtbase.dll");
            m.errno_at = errno_out.wide.unwrap_or(u64::from(errno_out.value)) as u32;
            let mut program = Self { ctx, m, wide, runtime, literals: LITERALS };
            program.prepare();
            program
        }

        fn prepare(&mut self) {
            let m = &mut self.m;
            let mut buf = [b'x'; 64];
            buf[63] = 0;
            m.write_bytes_at(BUF, &buf).unwrap();
            buf[..4].copy_from_slice(b"abc\0");
            m.write_bytes_at(STR, &buf).unwrap();
            let mut units = [u16::from(b'x'); 32];
            units[31] = 0;
            let bytes = |units: &[u16]| units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
            m.write_bytes_at(WBUF, &bytes(&units)).unwrap();
            units[..4].copy_from_slice(&[0x61, 0x62, 0x63, 0]);
            m.write_bytes_at(WSTR, &bytes(&units)).unwrap();
            m.write_bytes_at(IP, &0x77u64.to_le_bytes()).unwrap();
            m.write_bytes_at(ZP, &0x77u64.to_le_bytes()).unwrap();
            m.write_bytes_at(PP, &0x11u64.to_le_bytes()).unwrap();
        }

        fn call_dll(&mut self, dll: &str, name: &str, args: &[Arg]) -> Option<ApiOutcome> {
            let call_args = if self.wide {
                let wide: Vec<u64> = args.iter().map(|arg| match *arg {
                    Arg::Word(v) | Arg::Quad(v) => v,
                }).collect();
                Args::new(wide, true)
            } else {
                let slots: Vec<u32> = args.iter().flat_map(|arg| match *arg {
                    Arg::Word(v) => vec![v as u32],
                    Arg::Quad(v) => vec![v as u32, (v >> 32) as u32],
                }).collect();
                Args::narrow(&slots)
            };
            SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &call_args, 0)
        }

        fn outcome(&mut self, name: &str, args: &[Arg]) -> Option<ApiOutcome> {
            let dll = match self.runtime {
                Runtime::Ucrt => "ucrtbase.dll",
                Runtime::Msvcrt => "msvcrt.dll",
            };
            self.call_dll(dll, name, args)
        }

        fn set_ucrt_handler(&mut self, handler: u64) {
            self.call_dll("ucrtbase.dll", "_set_invalid_parameter_handler", &[Arg::Word(handler)])
                .expect("_set_invalid_parameter_handler");
        }

        fn literal(&mut self, bytes: &[u8]) -> u64 {
            let at = self.literals;
            self.m.write_bytes_at(at, bytes).unwrap();
            self.literals += (bytes.len() as u64 + 15) & !15;
            at
        }

        fn all_ones(&self) -> u64 {
            if self.wide { u64::MAX } else { 0xFFFF_FFFF }
        }

        fn number(text: &str) -> i64 {
            let (negative, digits) = match text.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let value = match digits.strip_prefix("0x") {
                Some(hex) => i128::from_str_radix(hex, 16),
                None => digits.parse(),
            }
            .unwrap_or_else(|_| panic!("the number {text}"));
            (if negative { -value } else { value }) as i64
        }

        fn argument(&mut self, token: &str) -> Arg {
            let unescape = |text: &str| text.replace("\\\\", "\\");
            if let Some(text) = token.strip_prefix("L\"") {
                let text = unescape(text.strip_suffix('"').unwrap());
                let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
                return Arg::Word(self.literal(&bytes));
            }
            if let Some(text) = token.strip_prefix('"') {
                let text = unescape(text.strip_suffix('"').unwrap());
                return Arg::Word(self.literal(&[text.as_bytes(), &[0]].concat()));
            }
            if let Some(inner) = token.strip_prefix("Z(") {
                let value = Self::number(inner.strip_suffix(')').unwrap());
                return Arg::Word(value as u64 & self.all_ones());
            }
            if let Some(inner) = token.strip_prefix("Q(") {
                return Arg::Quad(Self::number(inner.strip_suffix(')').unwrap()) as u64);
            }
            Arg::Word(match token {
                "NULL" => 0,
                "buf" => BUF,
                "str" => STR,
                "wbuf" => WBUF,
                "wstr" => WSTR,
                "ip" => IP,
                "zp" => ZP,
                "pp" => PP,
                _ => Self::number(token) as i32 as u32 as u64,
            })
        }

        fn errno(&mut self) -> u32 {
            self.m.m.read_u32(self.m.errno_at).unwrap()
        }

        fn set_errno(&mut self, value: u32) {
            let at = self.m.errno_at;
            self.m.m.write_u32(at, value).unwrap();
        }

        fn hex(&mut self, at: u64, bytes: usize) -> String {
            self.m.read_bytes_at(at, bytes).unwrap().iter().map(|b| format!("{b:02x}")).collect()
        }

        fn units(&mut self, at: u64, count: usize) -> String {
            let bytes = self.m.read_bytes_at(at, count * 2).unwrap();
            bytes.chunks(2).map(|c| format!("{:04x}", u16::from_le_bytes([c[0], c[1]]))).collect::<Vec<_>>().join(",")
        }

        fn pointer(&mut self, at: u64) -> u64 {
            let bytes = self.m.read_bytes_at(at, 8).unwrap();
            u64::from_le_bytes(bytes.try_into().unwrap()) & self.all_ones()
        }
    }

    fn tokens(arguments: &str) -> Vec<String> {
        let (mut out, mut now, mut quoted, mut depth) = (Vec::new(), String::new(), false, 0);
        let mut chars = arguments.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if quoted => {
                    now.push(c);
                    now.extend(chars.next());
                    continue;
                }
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => depth -= 1,
                ',' if !quoted && depth == 0 => {
                    out.push(now.trim().to_owned());
                    now.clear();
                    continue;
                }
                _ => {}
            }
            now.push(c);
        }
        if !now.trim().is_empty() {
            out.push(now.trim().to_owned());
        }
        out
    }

    struct Kept {
        call: &'static str,
        handler: &'static str,
        none: Option<&'static str>,
        msvcrt: Option<&'static str>,
    }

    fn kept_conio(wide: bool) -> Vec<Kept> {
        let parse = |line: &'static str| {
            let (call, rest) = line.split_once(" => ").unwrap_or_else(|| panic!("{line}"));
            let mut parts = rest.split("; ");
            let handler = parts.next().unwrap();
            let (mut none, mut msvcrt) = (None, None);
            for part in parts {
                if let Some(text) = part.strip_prefix("none: ") {
                    none = Some(text);
                } else if let Some(text) = part.strip_prefix("msvcrt: ") {
                    msvcrt = Some(text);
                } else {
                    panic!("{line}");
                }
            }
            Kept { call, handler, none, msvcrt }
        };
        let lines = |text: &'static str| {
            text.lines()
                .filter(|line| !line.starts_with('#') && !line.is_empty())
                .map(parse)
                .filter(|k| matches!(k.call.split('(').next(), Some("_cputs" | "_cputws" | "_cgets_s")))
                .collect::<Vec<_>>()
        };
        let narrow = lines(WINDOWS_X86);
        let mut all = lines(WINDOWS);
        if !wide {
            for line in all.iter_mut() {
                if let Some(own) = narrow.iter().find(|own| own.call == line.call) {
                    *line = Kept { call: own.call, handler: own.handler, none: own.none, msvcrt: own.msvcrt };
                }
            }
        }
        all
    }

    fn field<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
        let prefix = format!("{name}=");
        answer.split(' ').find_map(|part| part.strip_prefix(prefix.as_str()))
    }

    fn replay(program: &mut Program, call: &str, answer: &str, ended: bool) -> Vec<String> {
        let (name, arguments) = call.split_once('(').unwrap();
        let arguments = arguments.strip_suffix(')').unwrap();
        let args: Vec<Arg> = tokens(arguments).iter().map(|token| program.argument(token)).collect();
        program.set_errno(0);
        let Some(outcome) = program.outcome(name, &args) else {
            return vec!["not there".into()];
        };
        let mut wrong = Vec::new();
        let exit = outcome.exit_code;
        if ended {
            if exit != Some(FAST_FAIL) {
                wrong.push(format!("the program goes on ({exit:x?})"));
            }
            return wrong;
        }
        if exit.is_some() {
            wrong.push(format!("the program ends ({exit:x?})"));
            return wrong;
        }
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        let ones = program.all_ones();
        let ret = field(answer, "ret").unwrap_or("void");
        let right = match ret {
            "void" | "other" => true,
            "NULL" => value & ones == 0,
            "buf" => value == BUF,
            "str" => value == STR,
            "wbuf" => value == WBUF,
            "wstr" => value == WSTR,
            "ptr" => value & ones != 0,
            number => {
                let number = Program::number(number);
                value as i64 == number || i64::from(value as u32 as i32) == number || i64::from(value as u32) == number
            }
        };
        if !right {
            wrong.push(format!("ret {ret}, here {value:#x}"));
        }
        let mut check = |name: &str, usual: &str, here: String| {
            let windows = field(answer, name).unwrap_or(usual);
            if windows != here {
                wrong.push(format!("{name} {windows}, here {here}"));
            }
        };
        let errno = program.errno();
        check("errno", "0", errno.to_string());
        check("invalid", "0", program.m.runs.to_string());
        if let Some((args, then)) = program.m.first.clone() {
            check("eih", &errno.to_string(), then.to_string());
            check("args", "0,0,0,0,0", args.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(","));
        }
        check("buf", "78787878", program.hex(BUF, 4));
        check("str", "616263007878", program.hex(STR, 6));
        check("wbuf", "0078,0078", program.units(WBUF, 2));
        check("wstr", "0061,0062,0063,0000,0078", program.units(WSTR, 5));
        let ip = program.pointer(IP) as u32 as i32;
        check("ip", "119", ip.to_string());
        let zp = program.pointer(ZP);
        check("zp", "119", zp.to_string());
        let pp = match program.pointer(PP) {
            0 => "NULL",
            0x11 => "kept",
            _ => "set",
        };
        check("pp", "kept", pp.to_string());
        wrong
    }

    pub(super) fn mismatches(wide: bool) -> Vec<String> {
        let width = if wide { "x64" } else { "x86" };
        let lines = kept_conio(wide);
        assert_eq!(lines.len(), 3, "expected all 3 kept conio lines from inv2424-windows.txt");
        let mut all = Vec::new();
        for line in lines {
            let mut report = |what: &str, wrong: Vec<String>| {
                if !wrong.is_empty() {
                    all.push(format!("{width} {what} {}: {}", line.call, wrong.join("; ")));
                }
            };
            let ends = line.handler.starts_with("exit=");
            if line.handler != "absent" {
                let mut program = Program::new(wide, Runtime::Ucrt);
                program.set_ucrt_handler(HANDLER);
                report("handler", replay(&mut program, line.call, line.handler, ends));
                let ran = field(line.handler, "invalid").is_some_and(|runs| runs != "0");
                let (answer, ended) = match line.none {
                    Some(own) => (own, own.starts_with("exit=")),
                    None => (line.handler, ran || ends),
                };
                let mut program = Program::new(wide, Runtime::Ucrt);
                report("none", replay(&mut program, line.call, answer, ended));
            }
            let answer = match line.msvcrt {
                Some("absent") => continue,
                Some(own) => own.to_owned(),
                None => line.handler.replace("invalid=1", "invalid=0").replace("invalid=2", "invalid=0"),
            };
            if answer.contains("fault=") || answer.contains("exit=") {
                continue;
            }
            let mut program = Program::new(wide, Runtime::Msvcrt);
            program.set_ucrt_handler(HANDLER);
            let wrong = replay(&mut program, line.call, &answer, false);
            report(
                "msvcrt",
                wrong
                    .into_iter()
                    .filter(|w| w == "not there" || w.starts_with("the program") || w.starts_with("invalid") || w.starts_with("zp ") || w.starts_with("buf "))
                    .collect(),
            );
        }
        all
    }
}

#[test]
fn invalid_parameters_of_cputs_cputws_and_cgets_s_answer_as_on_windows() {
    for wide in [true, false] {
        let wrong = inv2424_conio::mismatches(wide);
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    }
}
