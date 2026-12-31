//! A console read by a thread that comes off the CPU while it waits and
//! makes its call again (#2633): it waits once each time it has looked, it
//! loses nothing that was typed, and what gives it up lets go of it, as
//! `conread2633.c` saw Windows do it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::sync::limit_testing::{back_on_the_cpu, hold_clocks, Worker};

const BUFFER: u32 = 0x2000;
const OUT: u32 = 0x3000;
const FORMAT: u32 = 0x4000;
const LIST: u32 = 0x5000;
const NUMBERS: u32 = 0x6000;
const DEAD: u32 = 0xdead;
const STD_INPUT: u32 = STD_HANDLES[0];
const LINE_MODE: u32 = input::ENABLE_LINE_INPUT | input::ENABLE_ECHO_INPUT | input::ENABLE_PROCESSED_INPUT;
const KERNEL: &str = "KERNEL32.dll";
const UCRT: &str = "ucrtbase.dll";

/// What Windows printed (Server 2025 and 2022, both widths).
const WINDOWS: &str = include_str!("../testdata/conread2633-windows.txt");

/// A process attached to `console`, with a thread that comes off the CPU
/// whenever it waits.
struct Reader {
    ctx: ApiContext,
    m: Worker,
    pid: u32,
    thread: u32,
    console: u32,
    own_process: bool,
}

impl Reader {
    fn in_console(console: u32, ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        with(|s| s.attach(pid, console));
        let thread = otw_win32_core::win32::tid::new_thread(pid);
        Self { ctx, m: Worker::of(ptr_size, thread), pid, thread, console, own_process: true }
    }

    /// Another thread of this process.
    fn another_thread(&self) -> Self {
        let thread = otw_win32_core::win32::tid::new_thread(self.pid);
        Self { ctx: self.ctx.clone(), m: Worker::of(self.m.ptr_size(), thread), pid: self.pid, thread, console: self.console, own_process: false }
    }

    fn new(ptr_size: u32) -> Self {
        hold_clocks();
        let console = with(|s| s.create("made again"));
        Self::in_console(console, ptr_size)
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), self.m.ptr_size() == 8);
        loop {
            let answer = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            if !self.m.is_off() || self.ctx.shared.borrow().sync.waits_for_thread(self.thread) {
                return answer;
            }
            // (Its time slice was up before the call began, on a slow
            // host: `sync::preempt`.)
            back_on_the_cpu(&self.ctx, &mut self.m);
        }
    }

    fn set_last_error(&mut self) {
        self.call(KERNEL, "SetLastError", &[DEAD]);
    }

    fn last_error(&mut self) -> u32 {
        self.call(KERNEL, "GetLastError", &[])
    }

    fn crt(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call(UCRT, name, args)
    }

    /// `text` typed; '←' and '↑' are the arrow keys.
    fn types(&self, text: &str) {
        for unit in text.encode_utf16() {
            let vk = match unit {
                0x2190 => Some(input::VK_LEFT),
                0x2191 => Some(input::VK_UP),
                _ => None,
            };
            let event = with(|s| {
                let c = s.consoles.get_mut(&self.console).unwrap();
                match vk {
                    Some(vk) => c.type_key(Key::virtual_key(vk)),
                    None => {
                        c.type_text(&[unit]);
                        None
                    }
                }
            });
            assert_eq!(event, None);
        }
    }

    fn mode(&mut self, mode: u32) {
        assert_eq!(self.call(KERNEL, "SetConsoleMode", &[STD_INPUT, mode]), 1);
    }

    /// The call `name`, which comes off the CPU each time it finds too
    /// little: then the next of `typed` is typed and the call made again,
    /// with the whole of it used when it answers.
    fn made_again(&mut self, dll: &str, name: &str, args: &[u32], typed: &[&str]) -> u32 {
        let mut typed = typed.iter();
        loop {
            let answer = self.call(dll, name, args);
            if !self.m.is_off() {
                assert_eq!(typed.next(), None, "{name} answered before it was typed");
                return answer;
            }
            let text = typed.next().unwrap_or_else(|| panic!("{name} waits for more"));
            self.types(text);
            back_on_the_cpu(&self.ctx, &mut self.m);
        }
    }

    /// `name`, a read into `BUFFER` that answers how many in `OUT`: its
    /// text.
    fn reads(&mut self, name: &str, room: u32, typed: &[&str]) -> String {
        assert_eq!(self.made_again(KERNEL, name, &[STD_INPUT, BUFFER, room, OUT, 0], typed), 1, "{name}");
        let n = self.m.read_u32(OUT).unwrap() as usize;
        self.buffer(n, name.ends_with('W'))
    }

    fn buffer(&mut self, n: usize, wide: bool) -> String {
        let size = if wide { 2 } else { 1 };
        self.m.read_bytes(BUFFER, n * size).unwrap().chunks(size).map(|c| c[0] as char).collect()
    }

    fn cstr(&mut self, va: u32) -> String {
        self.m.read_bytes(va, 64).unwrap().into_iter().take_while(|&b| b != 0).map(char::from).collect()
    }

    fn stdin(&mut self) -> u32 {
        self.crt("__acrt_iob_func", &[0])
    }

    /// `fgets(BUFFER, 64, stdin)`: the line.
    fn fgets(&mut self, typed: &[&str]) -> String {
        let stdin = self.stdin();
        assert_eq!(self.made_again(UCRT, "fgets", &[BUFFER, 64, stdin], typed), BUFFER);
        self.cstr(BUFFER)
    }

    /// `scanf(format, NUMBERS, NUMBERS + 4, ...)`: the fields it assigned.
    fn scanf(&mut self, format: &str, typed: &[&str]) -> i32 {
        let stdin = self.stdin();
        let size = self.m.ptr_size();
        self.m.write_bytes(FORMAT, &[format.as_bytes(), &[0]].concat()).unwrap();
        for i in 0..4 {
            self.m.write_ptr(LIST + i * size, u64::from(NUMBERS + 4 * i)).unwrap();
            self.m.write_u32(NUMBERS + 4 * i, DEAD).unwrap();
        }
        // (The options are 64 bits wide.)
        let options: &[u32] = if size == 8 { &[0] } else { &[0, 0] };
        self.made_again(UCRT, "__stdio_common_vfscanf", &[options, &[stdin, FORMAT, 0, LIST]].concat(), typed) as i32
    }

    fn number(&mut self, i: u32) -> u32 {
        self.m.read_u32(NUMBERS + 4 * i).unwrap()
    }

    fn row(&self, y: i32) -> String {
        with(|s| s.consoles[&self.console].screen().line_text(y))
    }

    fn cursor(&self) -> (i32, i32) {
        with(|s| s.consoles[&self.console].screen().cursor)
    }

    /// CancelSynchronousIo of the thread.
    fn cancel(&self) -> bool {
        cancel_reads(&self.ctx, None, Some(self.thread))
    }

    fn end(&self) {
        process_ended(self.pid);
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.own_process {
            process_ended(self.pid);
            otw_win32_core::win32::kobj::with(|k| k.end(self.pid, 0));
        } else {
            otw_win32_core::win32::tid::thread_ended(self.thread);
        }
    }
}

const TEXT_READS: [&str; 3] = ["ReadFile", "ReadConsoleA", "ReadConsoleW"];

#[test]
fn a_line_typed_in_parts_is_read_whole() {
    for ptr_size in [4, 8] {
        for name in TEXT_READS {
            let mut p = Reader::new(ptr_size);
            assert_eq!(p.reads(name, 64, &["di", "r", "\r"]), "dir\r\n", "{name} {ptr_size}");
            assert_eq!((p.row(0), p.cursor()), ("dir".into(), (0, 1)), "echoed once");
        }
    }
}

#[test]
fn a_line_is_edited_across_the_calls_and_comes_back_from_the_history() {
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.reads("ReadConsoleW", 64, &["ac", "←", "b", "\u{8}", "b", "\r"]), "abc\r\n");
        assert_eq!(p.row(0), "abc");
        assert_eq!(p.reads("ReadConsoleW", 64, &["x", "↑", "\r"]), "abc\r\n", "the line before");
        assert_eq!(p.row(1), "abc");
    }
}

#[test]
fn the_rest_of_a_line_and_what_is_typed_ahead_go_to_the_next_reads() {
    for ptr_size in [4, 8] {
        for name in TEXT_READS {
            let mut p = Reader::new(ptr_size);
            assert_eq!(p.reads(name, 2, &["abc", "d\rnext\r"]), "ab", "{name}");
            assert_eq!(p.reads(name, 64, &[]), "cd\r\n", "{name}");
            assert_eq!(p.reads(name, 64, &[]), "next\r\n", "{name}");
        }
    }
}

#[test]
fn a_character_cut_by_a_read_waits_for_the_next_one() {
    // (U+0119 in UTF-8: two bytes, each read has room for one.)
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.call(KERNEL, "SetConsoleCP", &[65001]), 1);
        assert_eq!(p.reads("ReadFile", 1, &["\u{119}", "\r"]), "\u{c4}");
        assert_eq!(p.reads("ReadFile", 1, &[]), "\u{99}", "without waiting");
        assert_eq!(p.reads("ReadFile", 8, &[]), "\r\n");
    }
}

#[test]
fn a_raw_read_takes_what_there_is_without_echo() {
    for ptr_size in [4, 8] {
        for name in TEXT_READS {
            let mut p = Reader::new(ptr_size);
            p.mode(0);
            assert_eq!(p.reads(name, 64, &["←", "xy"]), "xy", "{name}: a key without a character is none");
            assert_eq!(p.reads(name, 1, &["zw"]), "z", "{name}");
            assert_eq!(p.reads(name, 64, &[]), "w", "{name}");
            assert_eq!(p.row(0), "");
        }
    }
}

#[test]
fn a_long_text_pasted_is_read_line_by_line() {
    let mut p = Reader::new(8);
    let lines: Vec<String> = (0..200).map(|i| format!("line {i} {}", "x".repeat(i % 60))).collect();
    let text: String = lines.iter().flat_map(|line| [line.as_str(), "\r"]).collect();
    assert_eq!(p.reads("ReadConsoleW", 512, &[&text]), format!("{}\r\n", lines[0]));
    for line in &lines[1..] {
        assert_eq!(p.reads("ReadConsoleW", 512, &[]), format!("{line}\r\n"));
    }
}

#[test]
fn records_are_read_once_and_a_peek_never_waits() {
    for ptr_size in [4, 8] {
        for wide in ["A", "W"] {
            let mut p = Reader::new(ptr_size);
            assert_eq!(p.call(KERNEL, &format!("PeekConsoleInput{wide}"), &[STD_INPUT, BUFFER, 8, OUT]), 1);
            assert_eq!((p.m.read_u32(OUT), p.m.is_off()), (Some(0), false));
            let read = format!("ReadConsoleInput{wide}");
            assert_eq!(p.made_again(KERNEL, &read, &[STD_INPUT, BUFFER, 1, OUT], &["k"]), 1);
            assert_eq!(p.m.read_u32(OUT), Some(1));
            // (KeyDown, the character.)
            let record = |p: &mut Reader| (p.m.read_u32(BUFFER + 4).unwrap(), p.m.read_bytes(BUFFER + 14, 1).unwrap()[0]);
            assert_eq!(record(&mut p), (1, b'k'));
            assert_eq!(p.made_again(KERNEL, &read, &[STD_INPUT, BUFFER, 8, OUT], &[]), 1, "the key's way up");
            assert_eq!((p.m.read_u32(OUT), record(&mut p)), (Some(1), (0, b'k')));
        }
    }
}

#[test]
fn keys_come_one_at_a_time() {
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.crt("_kbhit", &[]), 0);
        assert_eq!(p.made_again(UCRT, "_getch", &[], &["←", "yn"]), u32::from(b'y'));
        assert_eq!(p.crt("_kbhit", &[]), 1);
        assert_eq!(p.crt("_ungetch", &[u32::from(b'q')]), u32::from(b'q'));
        assert_eq!(p.made_again(UCRT, "_getwch", &[], &[]), u32::from(b'q'));
        assert_eq!(p.made_again(UCRT, "_getch", &[], &[]), u32::from(b'n'));
        assert_eq!(p.row(0), "");
        assert_eq!(p.made_again(UCRT, "_getche", &[], &["e"]), u32::from(b'e'));
        assert_eq!(p.row(0), "e");
    }
}

#[test]
fn a_line_of_keys_is_echoed_once() {
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.made_again(UCRT, "_cgets_s", &[BUFFER, 64, OUT], &["a", "b", "c\r"]), 0);
        assert_eq!((p.cstr(BUFFER), p.m.read_u32(OUT)), ("abc".into(), Some(3)));
        assert_eq!(p.row(0), "abc");
    }
}

#[test]
fn the_c_librarys_line_reads_lose_nothing() {
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.fgets(&["he", "llo\r"]), "hello\n");
        assert_eq!(p.row(0), "hello");
        assert_eq!(p.made_again(UCRT, "getchar", &[], &["ab\r"]), u32::from(b'a'));
        assert_eq!(p.fgets(&[]), "b\n", "the rest of the line");
        assert_eq!(p.made_again(UCRT, "gets_s", &[BUFFER, 64], &["one", " two\r"]), BUFFER);
        assert_eq!(p.cstr(BUFFER), "one two");
        assert_eq!(p.made_again(UCRT, "_read", &[0, BUFFER, 64], &["r", "ead\r"]), 5);
        assert_eq!(p.buffer(5, false), "read\n");
        let stdin = p.stdin();
        assert_eq!(p.made_again(UCRT, "fread", &[BUFFER, 1, 5, stdin], &["frea", "d\r"]), 5);
        assert_eq!(p.buffer(5, false), "fread");
        // A character put back comes first, however often the call is made.
        assert_eq!(p.crt("ungetc", &[u32::from(b'<'), stdin]), u32::from(b'<'));
        assert_eq!(p.fgets(&[]), "<\n");
        assert_eq!(p.crt("ungetc", &[u32::from(b'>'), stdin]), u32::from(b'>'));
        assert_eq!(p.fgets(&["x", "\r"]), ">x\n");
    }
}

#[test]
fn scanf_reads_on_until_its_format_is_filled_and_leaves_the_rest() {
    for ptr_size in [4, 8] {
        let mut p = Reader::new(ptr_size);
        assert_eq!(p.scanf("%d %d", &["1", "2\r", "\r", "34 5\r"]), 2);
        assert_eq!((p.number(0), p.number(1)), (12, 34));
        assert_eq!(p.scanf("%d", &[]), 1, "the rest of the line");
        assert_eq!(p.number(0), 5);
        assert_eq!(p.fgets(&[]), "\n");
        assert_eq!(p.scanf("%d", &["x\r"]), 0);
        assert_eq!(p.fgets(&[]), "x\n", "what it does not use");
        // Ctrl+Z on a line of its own: the end.
        assert_eq!(p.scanf("%d", &["\u{1a}\r"]), -1);
    }
}

#[test]
fn scanf_of_raw_keys_ends_with_the_field() {
    let mut p = Reader::new(8);
    p.mode(0);
    assert_eq!(p.scanf("%d", &["1", "2", " "]), 1);
    assert_eq!(p.number(0), 12);
    assert_eq!(p.made_again(UCRT, "getchar", &[], &[]), u32::from(b' '));
    assert_eq!(p.scanf("%x%c", &["0", "x", "1", "f", "g"]), 2);
    assert_eq!((p.number(0), p.number(1) & 0xFF), (0x1f, u32::from(b'g')));
}

#[test]
fn a_stream_read_keeps_its_streams_lock_while_off_the_cpu() {
    let mut p = Reader::new(8);
    let stdin = p.stdin();
    let args = [BUFFER, 64, stdin];
    p.crt("fgets", &args);
    assert!(p.m.is_off());
    let held = |p: &mut Reader| otw_win32_core::win32::ucrt::times_held(&p.ctx, &mut p.m, stdin.into());
    for text in ["a", "b", "\r"] {
        assert_eq!(held(&mut p), 1);
        p.types(text);
        back_on_the_cpu(&p.ctx, &mut p.m);
        let answer = p.crt("fgets", &args);
        assert_eq!(p.m.is_off(), text != "\r");
        assert!(p.m.is_off() || answer == BUFFER);
    }
    assert_eq!(held(&mut p), 0, "given back");
}

#[test]
fn ctrl_c_ends_a_read_off_the_cpu_and_drops_its_line() {
    let ctrl_c = Key { state: input::LEFT_CTRL_PRESSED, ..Key::char(3) };
    let ctrl_c = Key { vk: b'C' as u16, ..ctrl_c };
    for ptr_size in [4, 8] {
        for name in TEXT_READS {
            let mut p = Reader::new(ptr_size);
            set_internal(p.pid);
            let args = [STD_INPUT, BUFFER, 64, OUT, 0];
            p.call(KERNEL, name, &args);
            p.types("ab");
            back_on_the_cpu(&p.ctx, &mut p.m);
            p.call(KERNEL, name, &args);
            assert!(p.m.is_off());
            assert_eq!(with(|s| s.consoles.get_mut(&p.console).unwrap().type_key(ctrl_c)), Some(CTRL_C_EVENT));
            back_on_the_cpu(&p.ctx, &mut p.m);
            assert_eq!(p.call(KERNEL, name, &args), u32::from(name != "ReadFile"));
            assert_eq!((p.m.is_off(), p.m.read_u32(OUT)), (false, Some(0)), "{name}");
            assert_eq!(p.last_error(), ERROR_OPERATION_ABORTED);
            assert_eq!(p.reads(name, 64, &["c\r"]), "c\r\n", "{name}: the next read's line is its own");
        }
    }
}

#[test]
fn cancelioex_ends_a_read_off_the_cpu_through_its_handle() {
    let mut p = Reader::new(8);
    let args = [STD_INPUT, BUFFER, 64, OUT, 0];
    assert_eq!(p.call(KERNEL, "CancelIoEx", &[STD_INPUT, 0]), 0, "none under way");
    p.call(KERNEL, "ReadFile", &args);
    assert!(p.m.is_off());
    // (Another thread's call.)
    assert!(cancel_reads(&p.ctx, Some(STD_INPUT), None));
    back_on_the_cpu(&p.ctx, &mut p.m);
    assert_eq!(p.call(KERNEL, "ReadFile", &args), 0);
    assert_eq!((p.m.is_off(), p.last_error()), (false, ERROR_OPERATION_ABORTED));
    // A _getch names no handle.
    p.crt("_getch", &[]);
    assert!(p.m.is_off());
    assert!(!cancel_reads(&p.ctx, Some(STD_INPUT), None));
    assert!(p.cancel());
}

#[test]
fn threads_of_two_processes_get_a_line_each() {
    let mut p = Reader::new(8);
    let mut q = Reader::in_console(p.console, 4);
    let args = [STD_INPUT, BUFFER, 64, OUT, 0];
    p.call(KERNEL, "ReadFile", &args);
    q.call(KERNEL, "ReadFile", &args);
    assert!(p.m.is_off() && q.m.is_off());
    p.types("one\rtwo\r");
    for reader in [&mut p, &mut q] {
        back_on_the_cpu(&reader.ctx, &mut reader.m);
        assert_eq!(reader.call(KERNEL, "ReadFile", &args), 1);
    }
    assert_eq!((p.buffer(5, false), q.buffer(5, false)), ("one\r\n".into(), "two\r\n".into()));
}

/// The probe's read `kind`, made once (again).
fn probes_read(p: &mut Reader, kind: &str) -> u32 {
    match kind {
        "input" => p.call(KERNEL, "ReadConsoleInputW", &[STD_INPUT, BUFFER, 1, OUT]),
        "getch" => p.crt("_getch", &[]),
        "fgets" => {
            let stdin = p.stdin();
            p.crt("fgets", &[BUFFER, 64, stdin])
        }
        _ => p.call(KERNEL, "ReadFile", &[STD_INPUT, BUFFER, 64, OUT, 0]),
    }
}

/// The probe's line for the read `kind` that answered `answer`.
fn probes_line(p: &mut Reader, kind: &str, answer: u32) -> String {
    let gle = p.last_error();
    let ret = u32::from(kind != "getch" && answer != 0);
    let errno = |p: &mut Reader| {
        let at = p.crt("_errno", &[]);
        p.m.read_u32(at).unwrap()
    };
    let (what, text) = match kind {
        "getch" => (format!("value={} errno={}", answer as i32, errno(p)), String::new()),
        "fgets" => {
            let (errno, stdin) = (errno(p), p.stdin());
            let (eof, error) = (p.crt("feof", &[stdin]), p.crt("ferror", &[stdin]));
            (format!("errno={errno} eof={} error={}", u32::from(eof != 0), u32::from(error != 0)), String::new())
        }
        _ => {
            let n = p.m.read_u32(OUT).unwrap();
            (format!("n={n}"), p.buffer(n as usize, false))
        }
    };
    format!("ret={ret} gle={gle} {what} text=\"{}\"", text.replace('\r', "\\r").replace('\n', "\\n"))
}

/// The probe's `one(how, kind)`: its lines.
fn case(how: &str, kind: &str, ptr_size: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = |text: String| lines.push(format!("{how}-{kind} {text}"));
    // (The next reads are another process's here, which the console does
    // not tell from the same one's while that lives.)
    let mut next = Reader::new(ptr_size);
    let mut reader = Reader::in_console(next.console, ptr_size);
    next.mode(if kind == "raw" { 0 } else { LINE_MODE });
    let again = |p: &mut Reader| {
        back_on_the_cpu(&p.ctx, &mut p.m);
    };
    if how != "none" {
        reader.set_last_error();
        probes_read(&mut reader, kind);
        assert!(reader.m.is_off());
    }
    if matches!(kind, "file" | "fgets") {
        next.types("ab");
        if how != "none" {
            again(&mut reader);
            probes_read(&mut reader, kind);
            assert!(reader.m.is_off());
        }
    }
    if how.starts_with("cancel") {
        assert!(reader.cancel());
        again(&mut reader);
        let answer = probes_read(&mut reader, kind);
        assert!(!reader.m.is_off());
        let text = probes_line(&mut reader, kind, answer);
        line(format!("reader {text}"));
    }
    match how {
        "thread" => otw_win32_core::win32::sync::thread_exited(&reader.ctx, reader.thread, 7),
        "exit" | "cancelexit" => reader.end(),
        _ => {}
    }
    next.mode(LINE_MODE);
    next.types("c\r");
    next.set_last_error();
    let mut answer = probes_read(&mut next, "file");
    let waits = next.m.is_off();
    if waits {
        line("next waits".into());
    } else {
        let text = probes_line(&mut next, "file", answer);
        line(format!("next {text}"));
    }
    next.types("d\r");
    if waits {
        again(&mut next);
    } else {
        next.set_last_error();
    }
    answer = probes_read(&mut next, "file");
    assert!(!next.m.is_off());
    let text = probes_line(&mut next, "file", answer);
    line(format!("{} {text}", if waits { "next-again" } else { "after" }));
    line(format!("row=\"{:16}\"", next.row(0)));
    lines
}

/// The probe's `order()`: two threads of the process in ReadFile, one
/// after the other, two lines typed (`order-file`, #2680). Even when the
/// second looks first, the first gets the first line.
fn order_case(ptr_size: u32) -> Vec<String> {
    let mut first = Reader::new(ptr_size);
    let mut second = first.another_thread();
    first.mode(LINE_MODE);
    first.set_last_error();
    probes_read(&mut first, "file");
    assert!(first.m.is_off());
    second.set_last_error();
    probes_read(&mut second, "file");
    assert!(second.m.is_off());
    first.types("a\r");
    // The second looks before the first gets the CPU: it still waits.
    assert!(!otw_win32_core::win32::sync::can_go(&second.ctx, &mut second.m, second.thread, 0, false));
    assert!(otw_win32_core::win32::sync::can_go(&first.ctx, &mut first.m, first.thread, 0, false));
    back_on_the_cpu(&first.ctx, &mut first.m);
    let first_answer = probes_read(&mut first, "file");
    assert!(!first.m.is_off());
    let first_line = format!("order-file first {}", probes_line(&mut first, "file", first_answer));
    first.types("b\r");
    back_on_the_cpu(&second.ctx, &mut second.m);
    let second_answer = probes_read(&mut second, "file");
    assert!(!second.m.is_off());
    let second_line = format!("order-file second {}", probes_line(&mut second, "file", second_answer));
    vec![first_line, second_line]
}

#[test]
fn a_read_given_up_leaves_the_console_as_on_windows() {
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| !l.starts_with('#')).collect();
    for ptr_size in [4, 8] {
        let mut lines = case("none", "file", ptr_size);
        for how in ["thread", "exit", "cancel", "cancelexit"] {
            for kind in ["file", "raw", "input", "getch", "fgets"] {
                lines.extend(case(how, kind, ptr_size));
            }
        }
        lines.extend(order_case(ptr_size));
        assert_eq!(lines, windows, "{ptr_size}");
    }
}

#[test]
fn a_process_that_ends_leaves_nothing_of_its_reads() {
    let p = Reader::new(8);
    let mut q = Reader::in_console(p.console, 8);
    let stdin = q.stdin();
    q.crt("fgets", &[BUFFER, 64, stdin]);
    assert!(q.m.is_off() && cancel::is_reading(q.pid, q.thread));
    assert_eq!((with(|s| s.consoles[&p.console].readers), calls::has(q.pid, q.thread)), (1, true));
    q.end();
    assert!(!cancel::is_reading(q.pid, q.thread));
    assert_eq!((with(|s| s.consoles[&p.console].readers), calls::has(q.pid, q.thread)), (0, false));
}

#[test]
fn a_line_typed_into_a_pseudoconsoles_pipe_reaches_a_thread_off_the_cpu() {
    let mut p = Reader::new(8);
    let console = p.console;
    with(|s| pseudo::made(s.consoles.get_mut(&console).unwrap(), (80, 25), 0, (0, 0), None));
    let args = [STD_INPUT, BUFFER, 64, OUT, 0];
    for text in ["di", "r", "\r"] {
        p.call(KERNEL, "ReadFile", &args);
        assert!(p.m.is_off());
        with(|s| pseudo::typed(s.consoles.get_mut(&console).unwrap(), text.as_bytes()));
        back_on_the_cpu(&p.ctx, &mut p.m);
    }
    assert_eq!(p.call(KERNEL, "ReadFile", &args), 1);
    assert_eq!(p.buffer(5, false), "dir\r\n");
    pseudo::close(console);
}

/// A thread that cannot come off the CPU (one on a CPU of its own) waits
/// where it stands, asleep until its console's input comes: a wake, not a
/// look after a while, brings it back.
#[test]
fn what_is_typed_wakes_a_read_that_waits_where_it_stands() {
    use otw_win32_core::win32::nt6::testing::Sparse;
    struct Asleep {
        memory: Sparse,
        thread: u32,
    }
    impl GuestMemory for Asleep {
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
            8
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }
    let mut p = Reader::new(8);
    let (pid, console) = (p.pid, p.console);
    for name in ["ReadFile", "ReadConsoleInputW", "_getch", "WaitForSingleObject"] {
        let thread = otw_win32_core::win32::tid::next_id();
        let (done, ended) = ::std::sync::mpsc::channel();
        let reader = ::std::thread::spawn(move || {
            otw_win32_core::win32::sync::idle::no_slow_look_on_this_thread();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().pid = pid;
            let mut m = Asleep { memory: Sparse::new(8), thread };
            let (dll, args): (_, &[u64]) = match name {
                "_getch" => (UCRT, &[]),
                "WaitForSingleObject" => (KERNEL, &[STD_INPUT as u64, u32::MAX as u64]),
                _ => (KERNEL, &[STD_INPUT as u64, BUFFER as u64, 64, OUT as u64, 0]),
            };
            let answer = SystemCalls::call(&ctx, &mut m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap().value;
            done.send(answer).unwrap();
        });
        // Asleep: its interest in the console is registered.
        while !otw_win32_core::win32::kobj::errand::is_waited_for(0, key_of(console)) {
            assert!(!reader.is_finished(), "{name} did not wait");
            ::std::thread::yield_now();
        }
        // (WriteConsoleInput's word, as the console's window gives it.)
        let record = Record::Key(Key::char(b'k' as u16)).to_bytes(|unit| unit);
        p.m.write_bytes(BUFFER, &record).unwrap();
        p.m.write_bytes(BUFFER + 20, &Record::Key(Key::char(b'\r' as u16)).to_bytes(|unit| unit)).unwrap();
        assert_eq!(p.call(KERNEL, "WriteConsoleInputW", &[STD_INPUT, BUFFER, 2, OUT]), 1);
        let answer = ended.recv().unwrap();
        assert_eq!(answer, match name { "_getch" => u32::from(b'k'), "WaitForSingleObject" => 0, _ => 1 }, "{name}");
        reader.join().unwrap();
        assert_eq!(p.call(KERNEL, "FlushConsoleInputBuffer", &[STD_INPUT]), 1);
    }
}
