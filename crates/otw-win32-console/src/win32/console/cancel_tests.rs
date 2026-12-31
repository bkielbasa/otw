//! `pipe1518.c x-con-*` (#1579) replayed: a console read on another
//! thread of the process (a context of the same pid on a thread of the
//! test's), cancelled by CancelSynchronousIo of its thread or
//! CancelIoEx(handle, NULL), then what the console does with what is
//! typed next.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::Sparse;

const BUFFER: u32 = 0x2000;
const OUT: u32 = 0x3000;
const DEAD: u32 = 0xdead;
const STD_INPUT: u32 = STD_HANDLES[0];
const LINE_MODE: u32 = input::ENABLE_LINE_INPUT | input::ENABLE_ECHO_INPUT | input::ENABLE_PROCESSED_INPUT;

/// What Windows printed (Server 2025, 64-bit; 2022 and 32-bit the same).
const X1579: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/pipe1518-x1579-windows.txt");

/// A thread's memory: the process's calls as made by thread `thread`.
struct ThreadMemory {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for ThreadMemory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// A process attached to a console of its own; the console.
fn process(mode: u32) -> (ApiContext, ThreadMemory, u32) {
    let ctx = ApiContext::default();
    let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("cancel");
        s.attach(pid, id);
        id
    });
    let mut m = ThreadMemory { memory: Sparse::new(4), thread: otw_win32_core::win32::tid::next_id() };
    assert_eq!(call(&ctx, &mut m, "SetConsoleMode", &[STD_INPUT, mode]), 1);
    (ctx, m, console)
}

fn type_text(console: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    with(|s| s.consoles.get_mut(&console).unwrap().type_text(&units));
    input_came(console);
}

/// A read (`name`) of 64 on another thread, as the probe's x_start: back
/// once it waits.
struct Read {
    thread: u32,
    done: Option<(u32, u32, u32, Vec<u8>)>,
    rx: ::std::sync::mpsc::Receiver<(u32, u32, u32, Vec<u8>)>,
}

fn start(ctx: &ApiContext, name: &'static str) -> Read {
    let pid = super::pid(ctx);
    let thread = otw_win32_core::win32::tid::next_id();
    let (tx, rx) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = pid;
        let mut m = ThreadMemory { memory: Sparse::new(4), thread };
        m.write_u32(OUT, DEAD).unwrap();
        ctx.shared.borrow_mut().last_error = DEAD;
        let ret = call(&ctx, &mut m, name, &[STD_INPUT, BUFFER, if name == "ReadConsoleInputW" { 1 } else { 64 }, OUT, 0]);
        let gle = ctx.shared.borrow().last_error;
        let n = m.read_u32(OUT).unwrap();
        let wide = name == "ReadConsoleW";
        let bytes = if n != DEAD && name != "ReadConsoleInputW" { m.read_bytes(BUFFER, n as usize * if wide { 2 } else { 1 }).unwrap() } else { Vec::new() };
        let text = if wide { bytes.chunks(2).map(|c| c[0]).collect() } else { bytes };
        let _ = tx.send((ret, gle, n, text));
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut done = None;
    while !cancel::is_reading(pid, thread) {
        done = rx.try_recv().ok();
        if done.is_some() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the read neither waits nor returned");
        ::std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Read { thread, done, rx }
}

impl Read {
    /// The probe's x_result: `ret= gle= n=` and the text.
    fn result(self) -> (u32, u32, u32, Vec<u8>) {
        match self.done {
            Some(done) => done,
            None => self.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the read returns"),
        }
    }

    fn end(self, label: &str) -> String {
        let (ret, gle, n, text) = self.result();
        let mut line = format!("{label} ended=1 ret={ret} gle={gle} n={n}");
        if n != DEAD && !text.is_empty() || n == 0 {
            let shown: String = text.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
            line += &format!(" data=\"{shown}\"");
        }
        line
    }
}

/// CancelSynchronousIo of `thread` (through a handle to it) or
/// CancelIoEx(the input, NULL): the probe's csi or cix line.
fn cancel(ctx: &ApiContext, m: &mut ThreadMemory, label: &str, thread: Option<u32>) -> String {
    ctx.shared.borrow_mut().last_error = DEAD;
    let ret = match thread {
        Some(id) => {
            let handle = 0x7_7770;
            ctx.shared.borrow_mut().sync.objects.insert(handle, otw_win32_core::win32::sync::Object::Thread { id, exit: None });
            let ret = call(ctx, m, "CancelSynchronousIo", &[handle]);
            ctx.shared.borrow_mut().sync.objects.remove(&handle);
            ret
        }
        None => call(ctx, m, "CancelIoEx", &[STD_INPUT, 0]),
    };
    let gle = ctx.shared.borrow().last_error;
    format!("{label} ret={ret} gle={}", if ret != 0 { 0 } else { gle })
}

fn windows(label: &str) -> &'static str {
    X1579.lines().find(|l| l.starts_with(label) && l.as_bytes().get(label.len()) == Some(&b' ')).unwrap_or_else(|| panic!("{label}"))
}

/// The ends of the probe's case `p`: the read's line (the ReadFile and
/// ReadConsoleInputW lines carry their text: "" for 0 read; ReadConsole's
/// count is left as it was, 0xdead).
fn case(name: &'static str, kind: &str, how: &str, mode: u32) {
    let (ctx, mut m, console) = process(mode);
    let p = format!("x-con-{}-{kind}-{how}", if mode == 0 { "raw" } else { "line" });
    let read = start(&ctx, name);
    let thread = (how == "csi").then_some(read.thread);
    assert_eq!(cancel(&ctx, &mut m, &p, thread), windows(&p));
    let end = read.end(&format!("{p}-end"));
    let expected = windows(&format!("{p}-end"));
    // (ReadConsoleInput's records are not shown.)
    let expected = if name == "ReadConsoleInputW" { format!("{expected} data=\"\"") } else { expected.to_string() };
    assert_eq!(end, expected);
    // The console still reads for it: what comes next is its, not the
    // next read's ("next" in line mode, "n" in raw mode, one record of
    // ReadConsoleInput's), and the read after gets what follows.
    type_text(console, if mode == 0 { "n" } else { "next\r" });
    let next = start(&ctx, "ReadFile");
    type_text(console, "z\r");
    let (_, _, n, text) = next.result();
    let got = String::from_utf8_lossy(&text[..n as usize]).replace(['\r', '\n'], ".");
    if name == "ReadConsoleInputW" && mode != 0 {
        // (Windows': "ext" Enter, the cancelled read took the 'n' down.)
        assert_eq!(windows(&format!("{p}-next")), format!("{p}-next ended=1 ret=1 gle=57005 n=5 data=\"ext..\""));
        assert_eq!(got, "ext..");
    } else {
        let then = windows(&format!("{p}-next-then"));
        assert!(then.ends_with(&format!("data=\"{got}\"")), "{then} / {got}");
    }
    process_ended(super::pid(&ctx));
}

#[test]
fn cancelling_a_console_readfile_fails_it_with_operation_aborted() {
    case("ReadFile", "readfile", "csi", LINE_MODE);
    case("ReadFile", "readfile", "cix", LINE_MODE);
    case("ReadFile", "readfile", "csi", 0);
    case("ReadFile", "readfile", "cix", 0);
}

#[test]
fn cancelling_readconsole_returns_true_with_operation_aborted() {
    case("ReadConsoleW", "readconsolew", "csi", LINE_MODE);
    case("ReadConsoleA", "readconsolea", "cix", LINE_MODE);
    case("ReadConsoleW", "readconsolew", "cix", 0);
    case("ReadConsoleA", "readconsolea", "csi", 0);
}

#[test]
fn cancelling_readconsoleinput_fails_it_and_the_console_takes_one_record() {
    case("ReadConsoleInputW", "readinput", "csi", LINE_MODE);
    case("ReadConsoleInputW", "readinput", "cix", LINE_MODE);
}

/// "ab" typed into a line read that is then cancelled: the console's read
/// keeps them, and "c" Enter ends its line, not the next read's.
#[test]
fn a_half_typed_line_goes_with_the_cancelled_read() {
    let (ctx, mut m, console) = process(LINE_MODE);
    let read = start(&ctx, "ReadFile");
    type_text(console, "ab");
    let p = "x-con-line-readfile-half";
    assert_eq!(cancel(&ctx, &mut m, p, Some(read.thread)), windows(p));
    assert_eq!(read.end(&format!("{p}-end")), windows(&format!("{p}-end")));
    type_text(console, "c\r");
    let next = start(&ctx, "ReadFile");
    type_text(console, "z\r");
    assert_eq!(next.end(&format!("{p}-next-then")), windows(&format!("{p}-next-then")));
    process_ended(super::pid(&ctx));
}

/// CancelIoEx of the input with no read under way: ERROR_NOT_FOUND.
#[test]
fn cancelling_no_console_read_is_not_found() {
    let (ctx, mut m, _) = process(LINE_MODE);
    let p = "x-con-line-readfile-control-cix-idle";
    assert_eq!(cancel(&ctx, &mut m, p, None), windows(p));
    process_ended(super::pid(&ctx));
}
