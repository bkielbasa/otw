//! Pseudoconsoles (#2230), against what Windows Server 2025 printed
//! (`scripts/windows-oracle/pcon2230.c`, run 51837492085).

use super::super::input::ENABLE_VIRTUAL_TERMINAL_INPUT;
use super::super::*;
use super::{close, close_made_by, show};
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::kobj::{self, Object};
use otw_win32_core::win32::nt6::testing::Sparse;
use otw_win32_core::win32::LaunchOptions;

const WINDOWS: &str = include_str!("../testdata/pcon2230-windows.txt");
const BUFFER: u32 = 0x2000;
const OUT: u32 = 0x3000;

/// The lines Windows printed for test `name`.
fn windows(name: &str) -> Vec<&'static str> {
    let lines: Vec<&str> = WINDOWS.lines().skip_while(|line| line.strip_prefix("== ") != Some(name)).skip(1).take_while(|line| !line.starts_with("== ")).collect();
    assert!(lines.len() > 5, "{name}");
    lines
}

/// The bytes the probe printed as `text`.
fn bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let (byte, used) = match rest.get(..2) {
            Some("\\e") => (0x1B, 2),
            Some("\\r") => (b'\r', 2),
            Some("\\n") => (b'\n', 2),
            Some("\\x") => (u8::from_str_radix(&rest[2..4], 16).unwrap(), 4),
            _ => (c as u8, 1),
        };
        out.push(byte);
        rest = &rest[used..];
    }
    out
}

/// A terminal's process, its pseudoconsole and a program in it.
struct Terminal {
    ctx: ApiContext,
    memory: Sparse,
    hpcon: u32,
    /// The terminal's ends of the pipes.
    types: u32,
    reads: u32,
    program: ApiContext,
}

impl Terminal {
    fn new(columns: i32, lines: i32) -> Self {
        let ctx = ApiContext::default();
        let me = kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = me;
        let mut memory = Sparse::new(4);
        let ends = kobj::with(|k| {
            let (inp, out) = (k.new_pipe(""), k.new_pipe(""));
            for pipe in [inp, out] {
                let p = k.pipes.get_mut(&pipe).unwrap();
                p.connected = true;
                p.sizes = [0x1_0000; 2];
            }
            [(inp, 0), (out, 1), (inp, 1), (out, 0)].map(|(pipe, side)| k.create(me, Object::PipeEnd { pipe, side }).unwrap())
        });
        let size = (lines as u32) << 16 | columns as u32;
        assert_eq!(call(&ctx, &mut memory, "CreatePseudoConsole", &[size, ends[0], ends[1], 0, OUT]), 0);
        let hpcon = memory.read_u32(OUT).unwrap();
        // (As a terminal does: the console has its own handles to them.)
        for end in &ends[..2] {
            assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[*end]), 1);
        }
        let program = ApiContext::default();
        program.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(me, false));
        Self { ctx, memory, hpcon, types: ends[2], reads: ends[3], program }
    }

    /// The same with its program started, and the output so far read.
    fn started(columns: i32, lines: i32) -> Self {
        let mut terminal = Self::new(columns, lines);
        terminal.start("C:\\prog.exe");
        terminal.sent();
        terminal
    }

    fn pid(&self) -> u32 {
        self.program.shared.borrow().pid
    }

    fn console(&self) -> u32 {
        self.hpcon & 0xFFFF
    }

    fn start(&mut self, title: &str) {
        let (parent, child) = (self.ctx.shared.borrow().pid, self.pid());
        child_created(parent, child, 0x8_0400, false, None);
        child_in_pseudo_console(child, u64::from(self.hpcon));
        process_starting(&self.program, true, title);
    }

    /// The program's call.
    fn calls(&mut self, name: &str, args: &[u32]) -> u32 {
        call(&self.program, &mut self.memory, name, args)
    }

    fn writes(&mut self, text: &str) {
        let _ = self.memory.write_bytes(BUFFER, text.as_bytes());
        assert_eq!(self.calls("WriteFile", &[STD_HANDLES[1], BUFFER, text.len() as u32, OUT, 0]), 1);
    }

    /// The terminal writes `bytes` into the input pipe.
    fn types(&mut self, bytes: &[u8]) {
        let _ = self.memory.write_bytes(BUFFER, bytes);
        assert_eq!(call(&self.ctx, &mut self.memory, "WriteFile", &[self.types, BUFFER, bytes.len() as u32, OUT, 0]), 1);
    }

    /// What came out of the output pipe since the last look.
    fn sent(&mut self) -> String {
        let _ = self.memory.write_u32(OUT, 0);
        assert_eq!(call(&self.ctx, &mut self.memory, "PeekNamedPipe", &[self.reads, 0, 0, 0, OUT, 0]), 1);
        match self.memory.read_u32(OUT).unwrap() {
            0 => String::new(),
            n => String::from_utf8(otw_win32_core::win32::ipc::pipe_read(&self.ctx, &mut self.memory, self.reads, n).unwrap().unwrap()).unwrap(),
        }
    }

    /// The program reads a line, giving up when no more was typed.
    fn reads_line(&mut self) -> Option<String> {
        let thread = self.memory.current_thread();
        let read = read_units_with(&self.program, self.console(), thread, 128, false, &mut || Waited::GiveUp);
        show(&self.program, &mut self.memory);
        read.ok().map(|units| String::from_utf16_lossy(&units))
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        close(self.console());
        process_ended(self.pid());
    }
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// The input records as the probe printed them.
fn records(terminal: &Terminal) -> Vec<String> {
    with(|s| {
        let console = s.consoles.get_mut(&terminal.console()).unwrap();
        console
            .input
            .drain(..)
            .map(|record| match record {
                Record::Key(k) => {
                    let state = if k.state == 0 { "0".to_string() } else { format!("{:#x}", k.state) };
                    format!("key {} vk {:02x} ch {:04x} state {state} rep {}", if k.down { "down" } else { "up" }, k.vk, k.ch, k.repeat)
                }
                Record::Focus(_) => "record 16".to_string(),
                other => format!("{other:?}"),
            })
            .collect()
    })
}

#[test]
fn what_the_terminal_types_becomes_the_keys_it_becomes_on_windows() {
    for (test, mode) in [("keys", 0), ("keys with ENABLE_VIRTUAL_TERMINAL_INPUT", ENABLE_VIRTUAL_TERMINAL_INPUT)] {
        let mut terminal = Terminal::started(80, 25);
        with(|s| s.consoles.get_mut(&terminal.console()).unwrap().input_mode = mode);
        let lines = windows(test);
        let mut typed = 0;
        for line in lines.iter().filter_map(|line| line.strip_prefix("typed ")) {
            terminal.types(&bytes(line.split_once(' ').unwrap().1));
            typed += 1;
        }
        assert_eq!(typed, 31);
        let expected: Vec<&str> = lines.iter().copied().filter(|line| line.starts_with("key ") || line.starts_with("record ")).collect();
        assert_eq!(records(&terminal), expected, "{test}");
    }
}

#[test]
fn a_character_or_a_sequence_cut_between_two_writes_is_one() {
    let mut terminal = Terminal::started(80, 25);
    with(|s| s.consoles.get_mut(&terminal.console()).unwrap().input_mode = 0);
    terminal.types(b"\xc3");
    terminal.types(b"\xa9\x1b[");
    assert_eq!(records(&terminal), ["key down vk 00 ch 00e9 state 0 rep 1", "key up vk 00 ch 00e9 state 0 rep 1"]);
    terminal.types(b"A");
    assert_eq!(records(&terminal), ["key down vk 26 ch 0000 state 0x100 rep 1", "key up vk 26 ch 0000 state 0x100 rep 1"]);
}

#[test]
fn a_line_being_typed_is_echoed_to_the_terminal_as_on_windows() {
    let lines = windows("line");
    let windows = |label: &str| String::from_utf8(bytes(lines.iter().find_map(|line| line.strip_prefix(label)).unwrap())).unwrap();
    let mut terminal = Terminal::started(80, 25);
    let mut echo = |typed: &[u8]| {
        terminal.types(typed);
        let line = terminal.reads_line();
        (terminal.sent(), line)
    };
    // (Windows' first output carries the cleared screen too.)
    assert!(windows("echo d ").contains("\x1b[Hd\x1b]0;"));
    assert_eq!(echo(b"d"), ("d".into(), None));
    assert_eq!(echo(b"irx"), (windows("echo irx "), None));
    assert_eq!(echo(b"\x7f"), (windows("echo del "), None));
    assert_eq!(echo(b"\x1b[D"), (windows("echo left "), None));
    assert_eq!(echo(b"Q"), (windows("echo insert "), None));
    assert_eq!(echo(b"\r"), (windows("echo enter "), Some("diQr\r\n".into())));
}

#[test]
fn a_program_with_null_standard_handles_has_the_pseudoconsoles() {
    // node-pty: STARTF_USESTDHANDLES, three NULLs.
    let mut terminal = Terminal::new(80, 25);
    {
        let mut shared = terminal.program.shared.borrow_mut();
        shared.std_given = true;
        shared.std_none = [true; 3];
    }
    terminal.start("C:\\prog.exe");
    assert_eq!(console_of(terminal.pid()), Some(terminal.console()));
    assert_eq!(terminal.program.shared.borrow().std_none, [false; 3]);
    let lines = windows("std, NULL handles");
    for (index, label) in ["in", "out", "err"].into_iter().enumerate() {
        let _ = terminal.memory.write_u32(OUT, u32::MAX);
        let ok = terminal.calls("GetConsoleMode", &[STD_HANDLES[index], OUT]);
        let mode = terminal.memory.read_u32(OUT).unwrap();
        // (0x10, the mouse, and 0x100, ENABLE_AUTO_POSITION, are every
        // OTW console's own matter.)
        let said = lines.iter().find_map(|line| line.strip_prefix(label)?.strip_prefix(" type 2 mode 1 0x")).unwrap();
        let said = u32::from_str_radix(said, 16).unwrap();
        assert_eq!((ok, mode & !0x110), (1, said & !0x110), "{label}");
    }
    assert!(lines.contains(&"processes 1 cp 437 437"));
    assert_eq!((terminal.calls("GetConsoleCP", &[]), terminal.calls("GetConsoleOutputCP", &[])), (codepage::OEM, codepage::OEM));
    assert!(lines.contains(&"size 80,25 window 0,0-79,24 cursor 0,0"));
    assert_eq!(with(|s| (s.consoles[&terminal.console()].screen().size(), s.consoles[&terminal.console()].screen().window)), ((80, 25), (0, 0, 80, 25)));
}

#[test]
fn a_program_given_no_standard_handles_keeps_its_parents() {
    let mut terminal = Terminal::new(80, 25);
    {
        // (Its parent's input is a pipe, its output none.)
        let mut shared = terminal.program.shared.borrow_mut();
        shared.std_handles_duplicated = true;
        shared.std_handles = [0x44, 0, 0];
        shared.std_none = [false, true, true];
    }
    terminal.start("C:\\prog.exe");
    let shared = terminal.program.shared.borrow();
    assert_eq!((shared.std_handles, shared.std_none), ([0x44, 0, 0], [false; 3]));
    assert!(windows("std, none given").contains(&"in type 3 mode 0 0xffffffff"));
}

#[test]
fn create_process_reads_the_pseudoconsole_from_the_attribute_list() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    let (info, list) = (0x1000, 0x2000);
    let _ = memory.write_u64(info + 104, u64::from(list));
    let _ = memory.write_u32(list, 0x4C57_544F);
    let _ = memory.write_u32(list + 4, 1);
    // (The value is the HPCON, as UpdateProcThreadAttribute was given it.)
    let _ = memory.write_u64(list + 8, 0x2_0016);
    let _ = memory.write_u64(list + 16, 0x7C00_0003);
    let _ = memory.write_u64(list + 24, 8);
    let mut options = |flags| -> LaunchOptions { otw_win32_core::win32::sync::launch_options(&ctx, &mut memory, &[0, 0, 0, 0, 0, flags, 0, 0, info, 0], true) };
    assert_eq!(options(0x8_0400).pseudo_console, Some(0x7C00_0003));
    assert_eq!(options(0x400).pseudo_console, None, "no EXTENDED_STARTUPINFO_PRESENT");
}

#[test]
fn the_output_begins_with_a_clear_screen_and_the_title() {
    let mut terminal = Terminal::new(80, 25);
    terminal.start("D:\\pcon2230.exe");
    // As Server 2022's; Server 2025 also asks for win32 input and focus.
    assert_eq!(terminal.sent(), "\x1b[2J\x1b[m\x1b[H\x1b]0;D:\\pcon2230.exe\x07\x1b[?25h");
    // A second program in it (the first one's child) says nothing more.
    let other = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(terminal.pid(), false));
    other.shared.borrow_mut().pid = pid;
    child_created(terminal.pid(), pid, 0, false, None);
    process_starting(&other, true, "other.exe");
    assert_eq!((console_of(pid), terminal.sent()), (Some(terminal.console()), String::new()));
    process_ended(pid);
}

#[test]
fn what_a_program_does_by_call_reaches_the_terminal() {
    let mut terminal = Terminal::started(80, 25);
    let out = STD_HANDLES[1];
    terminal.writes("one\r\ntwo\n");
    assert_eq!(terminal.sent(), "one\r\ntwo\r\n");
    let _ = terminal.memory.write_bytes(BUFFER, b"a title\0");
    terminal.calls("SetConsoleTitleA", &[BUFFER]);
    assert_eq!(terminal.sent(), "\x1b]0;a title\x07");
    terminal.calls("SetConsoleTextAttribute", &[out, 0x1C]);
    terminal.writes("red");
    let red = "\x1b[38;5;9m\x1b[48;5;4mred";
    assert!(windows("out").last().unwrap().contains("\\e[38;5;9m\\e[48;5;4mred"));
    assert_eq!(terminal.sent(), red);
    terminal.calls("SetConsoleTextAttribute", &[out, 7]);
    terminal.calls("SetConsoleCursorPosition", &[out, 3 << 16 | 5]);
    assert_eq!(terminal.sent(), "\x1b[4;6H");
    terminal.writes("at");
    assert_eq!(terminal.sent(), "\x1b[mat");
    // A fill with spaces: what was there is written over (in the colours
    // the cells keep), the rest of the screen left alone.
    terminal.calls("FillConsoleOutputCharacterA", &[out, 0x20, 80 * 25, 0, OUT]);
    assert_eq!(terminal.sent(), "\x1b[1;1H   \r\n   \r\n\x1b[38;5;9m\x1b[48;5;4m   \x1b[4;6H\x1b[m  ");
    with(|s| assert_eq!(s.consoles[&terminal.console()].screen().line_text(0), ""));
}

#[test]
fn cls_clears_the_terminal() {
    let mut terminal = Terminal::started(20, 5);
    terminal.writes("a longer line\r\ntwo");
    terminal.sent();
    clear(&terminal.program, STD_HANDLES[1]);
    terminal.writes(">");
    assert_eq!(terminal.sent(), "\x1b[1;1H\x1b[K\r\n   \x1b[1;1H>");
}

#[test]
fn lines_that_scroll_away_all_reach_the_terminal() {
    let mut terminal = Terminal::started(20, 3);
    // Without the terminal's sequences the screen's changes are sent.
    terminal.calls("SetConsoleMode", &[STD_HANDLES[1], 3]);
    terminal.writes("1\n2\n3\n4\n5\n6");
    assert_eq!(terminal.sent(), "1\r\n2\r\n3\r\n4\r\n5\r\n6");
    // An escape character is then no sequence.
    terminal.writes("\x1b[2J");
    assert!(!terminal.sent().contains('\x1b'));
}

#[test]
fn the_console_answers_where_the_cursor_is_not_the_terminal() {
    let mut terminal = Terminal::started(80, 25);
    terminal.writes("ab\x1b[6nc");
    assert_eq!(terminal.sent(), "abc");
    assert_eq!(with(|s| s.consoles[&terminal.console()].input.len()), "\x1b[1;3R".len());
}

#[test]
fn ctrl_c_reaches_a_program_that_reads_nothing() {
    let mut terminal = Terminal::started(80, 25);
    terminal.types(b"\x03");
    assert_eq!(take_event_list(&terminal.program), [CTRL_C_EVENT]);
    assert!(windows("ctrl").contains(&"ctrl event 0"));
    assert_eq!(records(&terminal), Vec::<String>::new());
}

#[test]
fn closing_it_ends_its_program_and_the_output() {
    let mut terminal = Terminal::started(80, 25);
    assert_eq!(call(&terminal.ctx, &mut terminal.memory, "ClosePseudoConsole", &[terminal.hpcon]), 0);
    assert_eq!(take_event_list(&terminal.program), [CTRL_CLOSE_EVENT]);
    assert!(windows("stay").contains(&"child exit code 0xc000013a"));
    // (Asked with a call that cannot wait.)
    assert_eq!(call(&terminal.ctx, &mut terminal.memory, "PeekNamedPipe", &[terminal.reads, 0, 0, 0, OUT, 0]), 0);
    assert_eq!(terminal.ctx.shared.borrow().last_error, 109, "ERROR_BROKEN_PIPE");
}

/// #2914: the maker's end closes what it left open.
#[test]
fn the_end_of_its_maker_closes_it_too() {
    let windows = include_str!("../testdata/conpty2914-windows.txt");
    for case in ["case exit, client none:", "case killed, client none:", "case exit, client cmd:", "case killed, client cmd:"] {
        assert!(windows.contains(&format!("{case}\n  client ended C000013A, at once\n")), "{case}");
    }
    let mut terminal = Terminal::started(80, 25);
    let maker = terminal.ctx.shared.borrow().pid;
    // Another process's end is not its maker's.
    close_made_by(terminal.pid());
    assert_eq!(take_event_list(&terminal.program), Vec::<u32>::new());
    process_ended(maker);
    assert_eq!(take_event_list(&terminal.program), [CTRL_CLOSE_EVENT]);
    with(|s| assert!(s.consoles[&terminal.console()].pseudo.is_none()));
    // Once: a ClosePseudoConsole after it finds nothing to close.
    assert_eq!(call(&terminal.ctx, &mut terminal.memory, "ClosePseudoConsole", &[terminal.hpcon]), 0);
    assert_eq!(take_event_list(&terminal.program), Vec::<u32>::new());
}

/// #2978: OTW's own cmd.exe in a pseudoconsole that closes (by
/// ClosePseudoConsole or by its maker's end, `conpty2914.c`'s `client cmd`)
/// ends with STATUS_CONTROL_C_EXIT (0xC000013A), as Windows' cmd.exe does;
/// EOF on a pipe or at the prompt without closing the console still ends
/// with 0.
#[test]
fn cmd_in_a_closed_pseudoconsole_ends_with_control_c_exit() {
    struct OnWait<F: FnMut()> {
        memory: Sparse,
        on_wait: Option<F>,
    }
    impl<F: FnMut()> GuestMemory for OnWait<F> {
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
            self.memory.ptr_size()
        }
        fn sync_memory(&mut self) {
            if let Some(mut f) = self.on_wait.take() {
                f();
            }
        }
    }

    // 1. ClosePseudoConsole while cmd.exe waits at its prompt.
    let terminal = Terminal::started(80, 25);
    terminal.program.shared.borrow_mut().command_line = "cmd.exe".into();
    let (maker_ctx, hpcon) = (terminal.ctx.clone(), terminal.hpcon);
    let mut mem = OnWait {
        memory: Sparse::new(4),
        on_wait: Some(move || {
            let mut m = Sparse::new(4);
            assert_eq!(call(&maker_ctx, &mut m, "ClosePseudoConsole", &[hpcon]), 0);
        }),
    };
    let outcome = SystemCalls::call(&terminal.program, &mut mem, "KERNEL32.dll", &ImportName::ByName("OTW_Cmd".into()), &Args::new(vec![], false), 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT), "ClosePseudoConsole");

    // 2. Its maker ends without ClosePseudoConsole (`conpty2914.c` `client cmd`).
    let terminal = Terminal::started(80, 25);
    terminal.program.shared.borrow_mut().command_line = "cmd.exe".into();
    let maker = terminal.ctx.shared.borrow().pid;
    let mut mem = OnWait {
        memory: Sparse::new(4),
        on_wait: Some(move || process_ended(maker)),
    };
    let outcome = SystemCalls::call(&terminal.program, &mut mem, "KERNEL32.dll", &ImportName::ByName("OTW_Cmd".into()), &Args::new(vec![], false), 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT), "maker ended");

    // 3. Redirected pipe stdin reaching EOF (console still open) exits with 0.
    let mut terminal = Terminal::started(80, 25);
    terminal.program.shared.borrow_mut().command_line = "cmd.exe".into();
    assert_eq!(terminal.calls("CreatePipe", &[OUT, OUT + 4, 0, 0]), 1);
    let (pipe_read, pipe_write) = (terminal.memory.read_u32(OUT).unwrap(), terminal.memory.read_u32(OUT + 4).unwrap());
    let _ = terminal.memory.write_bytes(BUFFER, b"echo from-pipe\r\n");
    assert_eq!(terminal.calls("WriteFile", &[pipe_write, BUFFER, 16, OUT + 8, 0]), 1);
    assert_eq!(terminal.calls("CloseHandle", &[pipe_write]), 1);
    assert_eq!(terminal.calls("SetStdHandle", &[-10i32 as u32, pipe_read]), 1);
    let outcome = SystemCalls::call(&terminal.program, &mut terminal.memory, "KERNEL32.dll", &ImportName::ByName("OTW_Cmd".into()), &Args::new(vec![], false), 0).unwrap();
    assert_eq!(outcome.exit_code, Some(0), "pipe EOF");
    assert!(terminal.sent().contains("from-pipe"));

    // 4. Ctrl+Z on the console (console still open) exits with 0.
    let mut terminal = Terminal::started(80, 25);
    terminal.program.shared.borrow_mut().command_line = "cmd.exe".into();
    terminal.types(b"\x1a\r");
    let outcome = SystemCalls::call(&terminal.program, &mut terminal.memory, "KERNEL32.dll", &ImportName::ByName("OTW_Cmd".into()), &Args::new(vec![], false), 0).unwrap();
    assert_eq!(outcome.exit_code, Some(0), "Ctrl+Z");
}

#[test]
fn a_new_size_is_the_buffers_and_is_drawn_again() {
    let mut terminal = Terminal::started(20, 5);
    terminal.writes("one\r\ntwo\r\n>");
    terminal.sent();
    assert_eq!(call(&terminal.ctx, &mut terminal.memory, "ResizePseudoConsole", &[terminal.hpcon, 2 << 16 | 10]), 0);
    assert_eq!(terminal.sent(), "\x1b[2J\x1b[m\x1b[Htwo\r\n>");
    with(|s| {
        let c = &s.consoles[&terminal.console()];
        assert_eq!((c.screen().size(), c.screen().cursor, c.input.back()), ((10, 2), (1, 1), Some(&Record::Size(10, 2))));
    });
    // The same size again: nothing.
    assert_eq!(call(&terminal.ctx, &mut terminal.memory, "ResizePseudoConsole", &[terminal.hpcon, 2 << 16 | 10]), 0);
    assert_eq!(terminal.sent(), "");
}
