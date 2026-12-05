//! The console API as programs call it (through the subsystem's dispatch,
//! as a 32-bit program's calls arrive), on consoles of the tests' own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;

const BUFFER: u32 = 0x2000;
const OUT: u32 = 0x3000;
const INFO: u32 = 0x3100;

/// A process attached to a new console of its own.
fn process() -> (ApiContext, Sparse, u32) {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    (ctx, Sparse::new(4), console)
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

fn line(console: u32, y: i32) -> String {
    with(|s| s.consoles[&console].screen().line_text(y))
}

fn write_file(ctx: &ApiContext, memory: &mut Sparse, handle: u32, bytes: &[u8]) -> u32 {
    let _ = memory.write_bytes(BUFFER, bytes);
    call(ctx, memory, "WriteFile", &[handle, BUFFER, bytes.len() as u32, OUT, 0])
}

fn type_text(console: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    with(|s| s.consoles.get_mut(&console).unwrap().type_text(&units));
}

#[test]
fn standard_output_writes_on_the_screen() {
    let (ctx, mut memory, console) = process();
    let out = call(&ctx, &mut memory, "GetStdHandle", &[STD_OUTPUT]);
    assert_eq!(write_file(&ctx, &mut memory, out, b"hello\r\nworld"), 1);
    assert_eq!(memory.read_u32(OUT), Some(12));
    assert_eq!(line(console, 0), "hello");
    assert_eq!(line(console, 1), "world");
    // GetConsoleScreenBufferInfo: size, cursor, attributes, window.
    assert_eq!(call(&ctx, &mut memory, "GetConsoleScreenBufferInfo", &[out, INFO]), 1);
    let info = memory.read_bytes(INFO, 22).unwrap();
    let get = |i: usize| i16::from_le_bytes([info[i], info[i + 1]]);
    assert_eq!((get(0), get(2)), (DEFAULT_COLUMNS as i16, DEFAULT_HEIGHT as i16));
    assert_eq!((get(4), get(6)), (5, 1), "the cursor after `world`");
    assert_eq!(get(8), 7);
    assert_eq!((get(10), get(12), get(14), get(16)), (0, 0, DEFAULT_COLUMNS as i16 - 1, DEFAULT_LINES as i16 - 1));
    // The standard handles are character devices of a console.
    assert_eq!(call(&ctx, &mut memory, "GetFileType", &[out]), 2);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleMode", &[out, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(7), "processed, wrapping, terminal sequences");
}

#[test]
fn a_process_without_a_console_has_none() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let mut memory = Sparse::new(4);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleMode", &[STD_OUTPUT, OUT]), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleWindow", &[]), 0);
    let args = Args::new(vec![u64::from(STD_OUTPUT), BUFFER as u64, 1, OUT as u64, 0], false);
    // WriteFile goes on to the rest of the subsystem (OTW's own output).
    assert!(super::call32(&ctx, &mut memory, "WriteFile", &args).is_none());
    assert!(!write_std(&ctx, 1, b"x"));
}

#[test]
fn write_console_with_colours_and_the_cursor_moved() {
    let (ctx, mut memory, console) = process();
    let text: Vec<u8> = "\x1b[32mok\x1b[0m done".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(BUFFER, &text);
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleW", &[STD_OUTPUT, BUFFER, text.len() as u32 / 2, OUT, 0]), 1);
    assert_eq!(line(console, 0), "ok done");
    assert_eq!(with(|s| s.consoles[&console].screen().cell(0, 0).unwrap().attr), screen::FOREGROUND_GREEN);
    // SetConsoleCursorPosition takes a COORD by value; text goes there.
    assert_eq!(call(&ctx, &mut memory, "SetConsoleCursorPosition", &[STD_OUTPUT, pack_coord(3, 2)]), 1);
    assert_eq!(call(&ctx, &mut memory, "SetConsoleTextAttribute", &[STD_OUTPUT, 0x1F]), 1);
    write_file(&ctx, &mut memory, STD_OUTPUT, b"X");
    assert_eq!(line(console, 2), "   X");
    assert_eq!(with(|s| s.consoles[&console].screen().cell(3, 2).unwrap().attr), 0x1F);
    assert_eq!(call(&ctx, &mut memory, "SetConsoleCursorPosition", &[STD_OUTPUT, pack_coord(-1, 0)]), 0);
}

#[test]
fn clearing_the_screen_as_cls_does() {
    // FillConsoleOutputCharacter / FillConsoleOutputAttribute over the
    // buffer, then the cursor home.
    let (ctx, mut memory, console) = process();
    write_file(&ctx, &mut memory, STD_OUTPUT, b"some text");
    let size = (DEFAULT_COLUMNS * DEFAULT_HEIGHT) as u32;
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterA", &[STD_OUTPUT, b' ' as u32, size, 0, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(size));
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputAttribute", &[STD_OUTPUT, 0x2E, 4, pack_coord(0, 1), OUT]), 1);
    assert_eq!(line(console, 0), "");
    assert_eq!(with(|s| s.consoles[&console].screen().cell(3, 1).unwrap().attr), 0x2E);
    // The characters and attributes read back.
    let _ = memory.write_bytes(BUFFER, b"abc");
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterA", &[STD_OUTPUT, BUFFER, 3, pack_coord(1, 1), OUT]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, BUFFER + 0x100, 4, pack_coord(0, 1), OUT]), 1);
    assert_eq!(memory.read_bytes(BUFFER + 0x100, 4).unwrap(), b" abc");
}

#[test]
fn reading_a_line_echoes_it_and_ends_at_enter() {
    let (ctx, mut memory, console) = process();
    write_file(&ctx, &mut memory, STD_OUTPUT, b"C:\\>");
    type_text(console, "dir\r");
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleA", &[STD_INPUT, BUFFER, 100, OUT, 0]), 1);
    assert_eq!(memory.read_u32(OUT), Some(5));
    assert_eq!(memory.read_bytes(BUFFER, 5).unwrap(), b"dir\r\n");
    assert_eq!(line(console, 0), "C:\\>dir", "echoed after the prompt");
    // A short read leaves the rest of the line for the next.
    type_text(console, "hello\r");
    assert_eq!(call(&ctx, &mut memory, "ReadFile", &[STD_INPUT, BUFFER, 2, OUT, 0]), 1);
    assert_eq!(memory.read_bytes(BUFFER, 2).unwrap(), b"he");
    assert_eq!(call(&ctx, &mut memory, "ReadFile", &[STD_INPUT, BUFFER, 64, OUT, 0]), 1);
    let n = memory.read_u32(OUT).unwrap() as usize;
    assert_eq!(memory.read_bytes(BUFFER, n).unwrap(), b"llo\r\n");
    // Ctrl+Z on a line of its own: the end of the input for ReadFile.
    type_text(console, "\u{1a}\r");
    assert_eq!(call(&ctx, &mut memory, "ReadFile", &[STD_INPUT, BUFFER, 64, OUT, 0]), 1);
    assert_eq!(memory.read_u32(OUT), Some(0));
}

#[test]
fn raw_input_and_input_records() {
    let (ctx, mut memory, console) = process();
    // Without line input, each character as it comes.
    assert_eq!(call(&ctx, &mut memory, "SetConsoleMode", &[STD_INPUT, input::ENABLE_PROCESSED_INPUT]), 1);
    type_text(console, "ab");
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleW", &[STD_INPUT, BUFFER, 1, OUT, 0]), 1);
    assert_eq!(memory.read_bytes(BUFFER, 2).unwrap(), [b'a', 0]);
    assert_eq!(line(console, 0), "", "nothing echoed");
    // The events left: a going up, b down and up.
    assert_eq!(call(&ctx, &mut memory, "GetNumberOfConsoleInputEvents", &[STD_INPUT, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    assert_eq!(call(&ctx, &mut memory, "PeekConsoleInputW", &[STD_INPUT, BUFFER, 8, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleInputW", &[STD_INPUT, BUFFER, 8, OUT]), 1);
    let record = memory.read_bytes(BUFFER + 20, 20).unwrap();
    assert_eq!(&record[0..2], &[1, 0], "KEY_EVENT");
    assert_eq!(record[4], 1, "down");
    assert_eq!(&record[14..16], &[b'b', 0]);
    assert_eq!(memory.read_bytes(BUFFER + 40, 5).unwrap()[4], 0, "then up");
    // WriteConsoleInput puts events in for others to read.
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleInputW", &[STD_INPUT, BUFFER, 1, OUT]), 1);
    assert_eq!(with(|s| s.consoles[&console].input.len()), 1);
    assert_eq!(call(&ctx, &mut memory, "FlushConsoleInputBuffer", &[STD_INPUT]), 1);
    assert_eq!(with(|s| s.consoles[&console].input.len()), 0);
}

#[test]
fn utf8_output_code_page() {
    let (ctx, mut memory, console) = process();
    assert_eq!(call(&ctx, &mut memory, "GetConsoleOutputCP", &[]), 437);
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[65001]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleOutputCP", &[]), 65001);
    let text = "żółw ✓".as_bytes();
    write_file(&ctx, &mut memory, STD_OUTPUT, &text[..2]);
    write_file(&ctx, &mut memory, STD_OUTPUT, &text[2..]);
    assert_eq!(line(console, 0), "żółw ✓");
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[932]), 0, "not a code page consoles have");
}

#[test]
fn console_devices_and_more_screen_buffers() {
    let (ctx, mut memory, console) = process();
    let _ = memory.write_bytes(BUFFER, b"CONOUT$\0");
    let out = call(&ctx, &mut memory, "CreateFileA", &[BUFFER, 0xC000_0000, 3, 0, 3, 0, 0]);
    assert!(out >= FIRST_HANDLE);
    write_file(&ctx, &mut memory, out, b"through CONOUT$");
    assert_eq!(line(console, 0), "through CONOUT$");
    // A second screen buffer, shown and written to, then the first again.
    let second = call(&ctx, &mut memory, "CreateConsoleScreenBuffer", &[0xC000_0000, 3, 0, 1, 0]);
    write_file(&ctx, &mut memory, second, b"full screen");
    assert_eq!(line(console, 0), "through CONOUT$", "not shown yet");
    assert_eq!(call(&ctx, &mut memory, "SetConsoleActiveScreenBuffer", &[second]), 1);
    assert_eq!(line(console, 0), "full screen");
    assert_eq!(call(&ctx, &mut memory, "SetConsoleActiveScreenBuffer", &[out]), 1);
    assert_eq!(line(console, 0), "through CONOUT$");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[second]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleMode", &[second, OUT]), 0);
}

#[test]
fn the_title() {
    let (ctx, mut memory, console) = process();
    let _ = memory.write_bytes(BUFFER, b"My program\0");
    assert_eq!(call(&ctx, &mut memory, "SetConsoleTitleA", &[BUFFER]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleTitleA", &[BUFFER + 0x100, 64]), 10);
    assert_eq!(memory.read_bytes(BUFFER + 0x100, 11).unwrap(), b"My program\0");
    // Also from a terminal sequence.
    write_file(&ctx, &mut memory, STD_OUTPUT, b"\x1b]0;From VT\x07");
    assert_eq!(String::from_utf16_lossy(&with(|s| s.consoles[&console].title.clone())), "From VT");
}

#[test]
fn ctrl_c_ends_a_process_without_a_handler() {
    let (ctx, mut memory, console) = process();
    raise(console, CTRL_C_EVENT);
    // The next call it makes ends it.
    let args = Args::new(vec![], false);
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &args, 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT));
    // Ignoring Ctrl+C (SetConsoleCtrlHandler(NULL, TRUE)): nothing comes.
    assert_eq!(call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[0, 1]), 1);
    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &args, 0).unwrap();
    assert_eq!(outcome.exit_code, None);
    // Ctrl+Break still does.
    call(&ctx, &mut memory, "GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, 0]);
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &args, 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT));
}

#[test]
fn ctrl_c_reaches_the_c_librarys_sigint_handler() {
    // signal(SIGINT, handler): Ctrl+C is the program's, it goes on.
    let (ctx, mut memory, console) = process();
    crate::win32::ucrt::call(&ctx, &mut memory, "signal", &[2, 0x1234]).unwrap();
    raise(console, CTRL_C_EVENT);
    let none = Args::new(vec![], false);
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &none, 0).unwrap();
    assert_eq!(outcome.exit_code, None);
    // The handler went back to the default, as C resets it: the next ends it.
    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &none, 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT));
}

#[test]
fn ctrl_c_typed_goes_to_the_processes_and_ends_the_read() {
    let (ctx, mut memory, console) = process();
    set_internal(super::pid(&ctx));
    let ctrl_c = Key { down: true, repeat: 1, vk: b'C' as u16, scan: 0, ch: 3, state: input::LEFT_CTRL_PRESSED };
    // With no read under way, nothing is to be cancelled.
    let event = with(|s| s.consoles.get_mut(&console).unwrap().type_key(ctrl_c));
    assert_eq!(event, Some(CTRL_C_EVENT), "not typed into the input");
    assert!(!with(|s| s.consoles[&console].interrupted));
    // While a read waits for keys, it is.
    with(|s| s.consoles.get_mut(&console).unwrap().readers = 1);
    let event = with(|s| s.consoles.get_mut(&console).unwrap().type_key(ctrl_c));
    with(|s| s.consoles.get_mut(&console).unwrap().readers = 0);
    assert_eq!(event, Some(CTRL_C_EVENT));
    assert_eq!(with(|s| s.consoles[&console].input.len()), 0);
    // The read comes back with nothing.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleA", &[STD_INPUT, BUFFER, 100, OUT, 0]), 1);
    assert_eq!(memory.read_u32(OUT), Some(0));
    assert_eq!(ctx.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
    // Without processed input it is a character like the others.
    call(&ctx, &mut memory, "SetConsoleMode", &[STD_INPUT, 0]);
    assert_eq!(with(|s| s.consoles.get_mut(&console).unwrap().type_key(ctrl_c)), None);
    assert_eq!(with(|s| s.consoles[&console].input.len()), 1);
}

#[test]
fn a_new_console_takes_the_title_its_startup_info_gives() {
    let (ctx, _, _) = process();
    let parent = super::pid(&ctx);
    let child = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
    child.shared.borrow_mut().pid = pid;
    // `start "My App" prog.exe`: a program in a console of its own.
    child_created(parent, pid, CREATE_NEW_CONSOLE, false, Some("My App".into()));
    process_starting(&child, true, "PROG.EXE");
    let console = console_of(pid).expect("a console of its own");
    assert_eq!(String::from_utf16_lossy(&with(|s| s.consoles[&console].title.clone())), "My App");
    process_ended(pid);
}

#[test]
fn children_share_their_parents_console() {
    let (ctx, _, console) = process();
    let parent = super::pid(&ctx);
    let child = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
    child.shared.borrow_mut().pid = pid;
    child_created(parent, pid, 0, false, None);
    process_starting(&child, true, "child");
    assert_eq!(console_of(pid), Some(console));
    // A window program does not attach; DETACHED_PROCESS has none.
    for (flags, gui) in [(0, true), (DETACHED_PROCESS, false)] {
        let other = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
        other.shared.borrow_mut().pid = pid;
        child_created(parent, pid, flags, false, None);
        process_starting(&other, !gui, "other");
        assert_eq!(console_of(pid), None);
    }
    // Ctrl+C reaches both.
    with(|s| s.raise(console, CTRL_C_EVENT, None));
    let queued = |p: u32| with(|s| s.processes[&p].events.len());
    assert_eq!((queued(parent), queued(pid)), (1, 1));
    process_ended(pid);
    process_ended(parent);
    assert_eq!(with(|s| s.processes_of(console)), Vec::<u32>::new());
}

#[test]
fn attach_and_free() {
    let (ctx, mut memory, console) = process();
    let other = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    other.shared.borrow_mut().pid = pid;
    assert_eq!(call(&other, &mut memory, "AttachConsole", &[super::pid(&ctx)]), 1);
    assert_eq!(console_of(pid), Some(console));
    assert_eq!(call(&other, &mut memory, "AttachConsole", &[super::pid(&ctx)]), 0, "it has one");
    let _ = memory.write_bytes(OUT, &[0; 16]);
    assert_eq!(call(&other, &mut memory, "GetConsoleProcessList", &[OUT, 4]), 2);
    assert_eq!(call(&other, &mut memory, "FreeConsole", &[]), 1);
    assert_eq!(console_of(pid), None);
    assert_eq!(call(&other, &mut memory, "AllocConsole", &[]), 1);
    let new = console_of(pid).unwrap();
    assert_ne!(new, console);
}

#[test]
fn scrolling_a_rectangle() {
    let (ctx, mut memory, console) = process();
    write_file(&ctx, &mut memory, STD_OUTPUT, b"line one\r\nline two");
    // Move rows 0-1 down by one, filling with '.'.
    let _ = memory.write_bytes(BUFFER, &[0, 0, 0, 0, (DEFAULT_COLUMNS - 1) as u8, 0, 1, 0]);
    let _ = memory.write_bytes(BUFFER + 8, &[b'.', 0, 7, 0]);
    assert_eq!(call(&ctx, &mut memory, "ScrollConsoleScreenBufferA", &[STD_OUTPUT, BUFFER, 0, pack_coord(0, 1), BUFFER + 8]), 1);
    assert!(line(console, 0).starts_with("........"));
    assert_eq!(line(console, 1), "line one");
    assert_eq!(line(console, 2), "line two");
}

#[test]
fn reading_and_writing_cells() {
    let (ctx, mut memory, console) = process();
    // A 2x1 grid of CHAR_INFO written at (4, 3).
    let _ = memory.write_bytes(BUFFER, &[b'h', 0, 0x0A, 0, b'i', 0, 0x0C, 0]);
    let _ = memory.write_bytes(INFO, &[4, 0, 3, 0, 10, 0, 3, 0]);
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleOutputA", &[STD_OUTPUT, BUFFER, pack_coord(2, 1), 0, INFO]), 1);
    assert_eq!(line(console, 3), "    hi");
    assert_eq!(memory.read_bytes(INFO, 8).unwrap(), [4, 0, 3, 0, 5, 0, 3, 0], "the rectangle written");
    let _ = memory.write_bytes(INFO, &[4, 0, 3, 0, 5, 0, 3, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputW", &[STD_OUTPUT, BUFFER + 0x100, pack_coord(2, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(BUFFER + 0x100, 8).unwrap(), [b'h', 0, 0x0A, 0, b'i', 0, 0x0C, 0]);
}

#[test]
fn a_pseudo_console_writes_to_its_pipe() {
    use crate::win32::kobj::{self, Object};
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let mut memory = Sparse::new(4);
    let (input, output, reader) = kobj::with(|k| {
        let inp = k.new_pipe("");
        let out = k.new_pipe("");
        for pipe in [inp, out] {
            k.pipes.get_mut(&pipe).unwrap().connected = true;
        }
        (k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }), k.create(pid, Object::PipeEnd { pipe: out, side: 1 }), k.create(pid, Object::PipeEnd { pipe: out, side: 0 }))
    });
    assert_eq!(call(&ctx, &mut memory, "CreatePseudoConsole", &[pack_coord(80, 25), input, output, 0, OUT]), 0);
    let hpcon = memory.read_u32(OUT).unwrap();
    let console = hpcon & 0xFFFF;
    // A program attached to it writes; the pipe gets the text as UTF-8.
    let child = ApiContext::default();
    let child_pid = kobj::with(|k| k.new_pid(pid, false));
    child.shared.borrow_mut().pid = child_pid;
    with(|s| s.attach(child_pid, console));
    write_file(&child, &mut memory, STD_OUTPUT, b"\x1b[1mbold\x1b[0m");
    assert_eq!(crate::win32::ipc::pipe_read(&ctx, reader, 64), Some(Ok(b"\x1b[1mbold\x1b[0m".to_vec())));
    assert_eq!(with(|s| s.consoles[&console].screen().size()), (80, DEFAULT_HEIGHT));
    assert_eq!(call(&ctx, &mut memory, "ClosePseudoConsole", &[hpcon]), 0);
}

#[test]
fn a_wait_on_the_console_input_ends_when_input_waits_and_takes_nothing() {
    // The console input handle is signalled while input waits in it (a
    // key, any record), and a wait on it leaves the input where it is.
    let (ctx, mut memory, console) = process();
    let event = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[STD_INPUT, 0]), 0x102, "no input: WAIT_TIMEOUT");
    let _ = memory.write_u32(BUFFER, event);
    let _ = memory.write_u32(BUFFER + 4, STD_INPUT);
    assert_eq!(call(&ctx, &mut memory, "WaitForMultipleObjects", &[2, BUFFER, 0, 0]), 0x102, "neither signalled");
    type_text(console, "k");
    assert_eq!(call(&ctx, &mut memory, "WaitForMultipleObjects", &[2, BUFFER, 0, 0]), 1, "the input is the one signalled");
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[STD_INPUT, 0]), 0, "still signalled: not taken");
    assert_eq!(call(&ctx, &mut memory, "GetNumberOfConsoleInputEvents", &[STD_INPUT, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(2), "the key down and up are both there");
}

#[test]
fn a_console_without_a_launcher_keeps_its_output_for_the_standard_output() {
    // No program can start the console's window here (no launcher): the
    // console has no host, so its text still goes to OTW's output.
    let (ctx, _, _) = process();
    let parent = super::pid(&ctx);
    let child = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
    child.shared.borrow_mut().pid = pid;
    child_created(parent, pid, CREATE_NEW_CONSOLE, false, None);
    process_starting(&child, true, "child");
    let console = console_of(pid).expect("a console of its own");
    assert!(!with(|s| s.consoles[&console].wants_host), "no host was started");
    process_ended(pid);
}
