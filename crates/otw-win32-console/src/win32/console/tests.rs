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

/// The handles GetStdHandle answers with a console: the console calls
/// take these, not the values (#1244).
const STD_INPUT: u32 = STD_HANDLES[0];
const STD_OUTPUT: u32 = STD_HANDLES[1];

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

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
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
    // (As the console's window does once a key is in.)
    input_came(console);
}

#[test]
fn standard_output_writes_on_the_screen() {
    let (ctx, mut memory, console) = process();
    let out = call(&ctx, &mut memory, "GetStdHandle", &[super::STD_OUTPUT]);
    assert_eq!(out, STD_OUTPUT, "a handle of its own (#1244)");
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

/// `kern2260.c`'s `con` lines (#2260).
#[test]
fn the_input_wait_handle_is_signalled_while_input_waits() {
    let windows = include_str!("../../../../otw-win32-core/src/win32/testdata/kern2260-windows.txt");
    let kept = |line: String| assert!(windows.lines().any(|kept| kept == line), "{line}");
    let (ctx, mut memory, console) = process();
    let asked = |memory: &mut Sparse| {
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        let handle = call(&ctx, memory, "GetConsoleInputWaitHandle", &[]);
        (handle, format!("{} error {}", u32::from(handle != 0 && handle != u32::MAX), ctx.shared.borrow().last_error))
    };
    let (one, said) = asked(&mut memory);
    let two = asked(&mut memory).0;
    let kind = call(&ctx, &mut memory, "GetFileType", &[one]);
    let wait = |memory: &mut Sparse| call(&ctx, memory, "WaitForSingleObject", &[one, 0]);
    let empty = wait(&mut memory);
    type_text(console, "a");
    let (written, again) = (wait(&mut memory), wait(&mut memory));
    assert_eq!(call(&ctx, &mut memory, "FlushConsoleInputBuffer", &[STD_INPUT]), 1);
    kept(format!("con {said} same {} type {kind} empty {empty:X} written {written:X} again {again:X} flushed {:X}", u32::from(one == two), wait(&mut memory)));
    assert_eq!(call(&ctx, &mut memory, "FreeConsole", &[]), 1);
    kept(format!("con none {}", asked(&mut memory).1));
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
    assert!(!write_std(&ctx, &mut memory, 1, b"x"));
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

/// #827: ReadConsoleOutputCharacterA of a double-width character: a space
/// for its first cell read alone (what the sweep of every character
/// found), its best fit when both its cells are read, and fewer
/// characters than cells. As Windows Server 2025 (10.0.26100.34034)
/// answered oemfit.py's console probes in code page 437: the K lines of
/// console-cp437.txt (windows-oracle run 50305170450; the same on Server
/// 2022, run 50303745427) and console-wide.txt's "P 437 ff02" and
/// "P 437 4e2d" cases (run 50307884638).
#[test]
fn a_double_width_character_read_back_in_the_code_page() {
    let (ctx, mut memory, _console) = process();
    let units = |text: &[u16]| text.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    let dots = |ctx: &ApiContext, memory: &mut Sparse, y: i32| {
        call(ctx, memory, "FillConsoleOutputCharacterW", &[STD_OUTPUT, u32::from(b'.'), 8, pack_coord(0, y), OUT]);
    };
    // ＂ (U+FF02, '"' in 437 by best fit), A, B over dots: "woc 3".
    dots(&ctx, &mut memory, 0);
    let _ = memory.write_bytes(BUFFER, &units(&[0xFF02, 0x41, 0x42]));
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 3, 0, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    let read = BUFFER + 0x100;
    // "rca1 1 : 20" and "K ff02 20": one cell, a space.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 1, 0, OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 1).unwrap()), (Some(1), b" ".to_vec()));
    // "rcw1 1 : 0020": the W function too.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, read, 1, 0, OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 2).unwrap()), (Some(1), vec![0x20, 0]));
    // "rca 5 : 22 41 42 2e 2e": six cells, five characters, the best fit.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 6, 0, OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 5).unwrap()), (Some(5), b"\"AB..".to_vec()));
    // "rcw 5 : ff02 0041 0042 002e 002e".
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, read, 6, 0, OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 10).unwrap()), (Some(5), units(&[0xFF02, 0x41, 0x42, 0x2E, 0x2E])));
    // "rca@1 2 : 20 41": from its second cell.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 2, pack_coord(1, 0), OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 2).unwrap()), (Some(2), b" A".to_vec()));
    // "rat 6 : 0107 0207 0007 ...": the halves among the attributes.
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputAttribute", &[STD_OUTPUT, read, 3, 0, OUT]), 1);
    assert_eq!(memory.read_bytes(read, 6).unwrap(), units(&[0x0107, 0x0207, 0x0007]));
    // "row ... ff02:0107 ff02:0207 0041:0007" and "roa ... 22:0107
    // 00:0207 41:0007": ReadConsoleOutputW gives the character in both
    // cells, the A function its best fit and a zero.
    let _ = memory.write_bytes(INFO, &[0, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputW", &[STD_OUTPUT, read, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(read, 12).unwrap(), units(&[0xFF02, 0x0107, 0xFF02, 0x0207, 0x41, 7]));
    let _ = memory.write_bytes(INFO, &[0, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputA", &[STD_OUTPUT, read, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(read, 12).unwrap(), units(&[0x22, 0x0107, 0, 0x0207, 0x41, 7]));
    // 中 has no best fit: "rca 5 : 3f 41 42 2e 2e", "rca1 1 : 20";
    // "wc 2 3": WriteConsoleW of 中 A moves the cursor three columns.
    dots(&ctx, &mut memory, 1);
    let _ = memory.write_bytes(BUFFER, &units(&[0x4E2D, 0x41, 0x42]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 3, pack_coord(0, 1), OUT]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 6, pack_coord(0, 1), OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 5).unwrap()), (Some(5), b"?AB..".to_vec()));
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 1, pack_coord(0, 1), OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 1).unwrap()), (Some(1), b" ".to_vec()));
    call(&ctx, &mut memory, "SetConsoleCursorPosition", &[STD_OUTPUT, pack_coord(0, 2)]);
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleW", &[STD_OUTPUT, BUFFER, 2, OUT, 0]), 1);
    assert_eq!(memory.read_u32(OUT), Some(2));
    assert_eq!(call(&ctx, &mut memory, "GetConsoleScreenBufferInfo", &[STD_OUTPUT, INFO]), 1);
    assert_eq!(memory.read_bytes(INFO + 4, 4).unwrap(), [3, 0, 2, 0], "the cursor: column 3, row 2");
    // FillConsoleOutputCharacterW counts characters: "fill 3".
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterW", &[STD_OUTPUT, 0x4E2D, 3, pack_coord(0, 3), OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, read, 6, pack_coord(0, 3), OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    // A one-cell character with a best fit is read as it: ☺ as 0x01
    // ("P 437 263a": "rca1 1 : 01").
    let _ = memory.write_bytes(BUFFER, &units(&[0x263A]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 1, pack_coord(0, 4), OUT]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, 1, pack_coord(0, 4), OUT]), 1);
    assert_eq!((memory.read_u32(OUT), memory.read_bytes(read, 1).unwrap()), (Some(1), vec![0x01]));
}

/// #836: the A functions of a screen buffer in code page 65001, where a
/// character is not a byte. As Windows Server 2025 (10.0.26100.34034)
/// answered oemfit.py's console probes (console-wide.txt's "A 65001"
/// lines, windows-oracle run 50471533257; all of them are replayed by
/// screen.rs's `windows_console_measurements`):
/// - ReadConsoleOutputCharacterA succeeds with 0 characters when any
///   character outside ASCII is among those read, and reads ASCII alone
///   as ever;
/// - ReadConsoleOutputA gives a zero byte for such a character's cell;
/// - WriteConsoleOutputCharacterA takes the bytes as UTF-8 text and says
///   it wrote the bytes of the text's UTF-8 form, U+FFFD's three for a
///   byte that is no UTF-8;
/// - FillConsoleOutputCharacterA and WriteConsoleOutputA with a byte
///   outside ASCII put U+FFFD.
#[test]
fn the_a_functions_of_a_screen_buffer_in_utf8() {
    let (ctx, mut memory, _console) = process();
    let units = |text: &[u16]| text.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    let read = BUFFER + 0x100;
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[65001]), 1);
    let dots = |ctx: &ApiContext, memory: &mut Sparse, y: i32| {
        call(ctx, memory, "FillConsoleOutputCharacterW", &[STD_OUTPUT, u32::from(b'.'), 8, pack_coord(0, y), OUT]);
    };
    let row = |ctx: &ApiContext, memory: &mut Sparse, y: i32, count: u32| {
        assert_eq!(call(ctx, memory, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, read, count, pack_coord(0, y), OUT]), 1);
        let n = memory.read_u32(OUT).unwrap() as usize;
        memory.read_bytes(read, 2 * n).unwrap().chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<u16>>()
    };
    let read_a = |ctx: &ApiContext, memory: &mut Sparse, x: i32, y: i32, count: u32| {
        let _ = memory.write_bytes(read, &[0xEE; 8]);
        assert_eq!(call(ctx, memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, count, pack_coord(x, y), OUT]), 1);
        let n = memory.read_u32(OUT).unwrap() as usize;
        memory.read_bytes(read, n).unwrap()
    };
    // "A 65001 e-acute woca 4 | rcw 8 : 00e9 0041 0042 002e ...": four
    // bytes, three characters, four "written".
    let write_a = |ctx: &ApiContext, memory: &mut Sparse, y: i32, bytes: &[u8]| {
        dots(ctx, memory, y);
        let _ = memory.write_bytes(BUFFER, bytes);
        assert_eq!(call(ctx, memory, "WriteConsoleOutputCharacterA", &[STD_OUTPUT, BUFFER, bytes.len() as u32, pack_coord(0, y), OUT]), 1);
        memory.read_u32(OUT).unwrap()
    };
    assert_eq!(write_a(&ctx, &mut memory, 0, b"\xc3\xa9AB"), 4);
    assert_eq!(row(&ctx, &mut memory, 0, 4), [0xE9, 0x41, 0x42, 0x2E]);
    // "A 65001 han woca 5 | rcw 7 : 4e2d 0041 0042 ...": two cells.
    assert_eq!(write_a(&ctx, &mut memory, 1, b"\xe4\xb8\xadAB"), 5);
    assert_eq!(row(&ctx, &mut memory, 1, 5), [0x4E2D, 0x41, 0x42, 0x2E]);
    // "A 65001 emoji woca 6 | rcw 7 : fffd 0041 0042 ...": one character
    // outside the plane, in two cells.
    assert_eq!(write_a(&ctx, &mut memory, 2, b"\xf0\x9f\x98\x80AB"), 6);
    assert_eq!(row(&ctx, &mut memory, 2, 5), [0xFFFD, 0x41, 0x42, 0x2E]);
    // "A 65001 lone-lead woca 5 | rcw 8 : fffd 0041 0042": three bytes
    // given, five "written"; "cp437 woca 7 | rcw 8 : fffd fffd 0042".
    assert_eq!(write_a(&ctx, &mut memory, 3, b"\xc3AB"), 5);
    assert_eq!(row(&ctx, &mut memory, 3, 4), [0xFFFD, 0x41, 0x42, 0x2E]);
    assert_eq!(write_a(&ctx, &mut memory, 3, b"\x82\xe9B"), 7);
    assert_eq!(row(&ctx, &mut memory, 3, 4), [0xFFFD, 0xFFFD, 0x42, 0x2E]);
    // "A 65001 read-narrow 0+2 2 : 41 42 | 0+3 0 : | 2+1 0 : | 3+2 2 :
    // 43 44 | 0+8 0 :": A B é C D.
    dots(&ctx, &mut memory, 4);
    let _ = memory.write_bytes(BUFFER, &units(&[0x41, 0x42, 0xE9, 0x43, 0x44]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 5, pack_coord(0, 4), OUT]);
    assert_eq!(read_a(&ctx, &mut memory, 0, 4, 2), b"AB");
    assert_eq!(read_a(&ctx, &mut memory, 0, 4, 3), b"");
    assert_eq!(read_a(&ctx, &mut memory, 2, 4, 1), b"");
    assert_eq!(read_a(&ctx, &mut memory, 3, 4, 2), b"CD");
    assert_eq!(read_a(&ctx, &mut memory, 0, 4, 8), b"");
    assert_eq!(memory.read_bytes(read, 2).unwrap(), [0xEE, 0xEE], "nothing is written");
    // "roa ... 41:0007 42:0007 00:0007 43:0007".
    let _ = memory.write_bytes(INFO, &[0, 0, 4, 0, 3, 0, 4, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputA", &[STD_OUTPUT, read, pack_coord(4, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(read, 16).unwrap(), units(&[0x41, 7, 0x42, 7, 0, 7, 0x43, 7]));
    // "A 65001 read-wide 0+3 3 : 41 42 20 | 2+2 0 : | 0+8 0 :": half of
    // 中 reads as a space, the whole of it gives nothing.
    dots(&ctx, &mut memory, 5);
    let _ = memory.write_bytes(BUFFER, &units(&[0x41, 0x42, 0x4E2D, 0x43, 0x44]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 5, pack_coord(0, 5), OUT]);
    assert_eq!(read_a(&ctx, &mut memory, 0, 5, 3), b"AB ");
    assert_eq!(read_a(&ctx, &mut memory, 2, 5, 2), b"");
    assert_eq!(read_a(&ctx, &mut memory, 0, 5, 8), b"");
    // "A 65001 fill-e9 3 | rcw 6 : fffd fffd fffd 002e ...", "fill-41".
    dots(&ctx, &mut memory, 6);
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterA", &[STD_OUTPUT, 0xE9, 3, pack_coord(0, 6), OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    assert_eq!(row(&ctx, &mut memory, 6, 4), [0xFFFD, 0xFFFD, 0xFFFD, 0x2E]);
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterA", &[STD_OUTPUT, 0x41, 2, pack_coord(0, 6), OUT]), 1);
    assert_eq!(row(&ctx, &mut memory, 6, 4), [0x41, 0x41, 0xFFFD, 0x2E]);
    // "A 65001 wouta-utf8 ... rcw 6 : fffd fffd 0041": each cell's byte
    // on its own.
    let _ = memory.write_bytes(BUFFER, &units(&[0xC3, 7, 0xA9, 7, 0x41, 7]));
    let _ = memory.write_bytes(INFO, &[0, 0, 7, 0, 2, 0, 7, 0]);
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleOutputA", &[STD_OUTPUT, BUFFER, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(row(&ctx, &mut memory, 7, 3), [0xFFFD, 0xFFFD, 0x41]);
    // Code page 437 is as it was: "A 437 cp437 woca 3 | rcw 8 : 00e9
    // 0398 0042", "rca 8 : 82 e9 42 2e ...".
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[437]), 1);
    assert_eq!(write_a(&ctx, &mut memory, 8, b"\x82\xe9B"), 3);
    assert_eq!(row(&ctx, &mut memory, 8, 4), [0xE9, 0x398, 0x42, 0x2E]);
    assert_eq!(read_a(&ctx, &mut memory, 0, 8, 4), b"\x82\xe9B.");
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
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[12345]), 0, "no code page");
}

/// #934: a screen buffer's A functions in the double-byte code page 932,
/// as Windows Server 2025's console answered (console-cells-windows.txt's
/// "D 932 3042" and "K 932" lines, windows-oracle run 50482772179; all of
/// them, in the four code pages, are replayed by screen.rs's
/// `windows_console_measurements`): two bytes are one character, in two
/// cells when it is a double-width one.
#[test]
fn the_a_functions_of_a_screen_buffer_in_a_double_byte_code_page() {
    let (ctx, mut memory, console) = process();
    let units = |text: &[u16]| text.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    let read = BUFFER + 0x100;
    // "D 932 set 1 ... now 932".
    assert_eq!(call(&ctx, &mut memory, "SetConsoleOutputCP", &[932]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetConsoleOutputCP", &[]), 932);
    let row = |ctx: &ApiContext, memory: &mut Sparse, y: i32, count: u32| {
        assert_eq!(call(ctx, memory, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, read, count, pack_coord(0, y), OUT]), 1);
        let n = memory.read_u32(OUT).unwrap() as usize;
        memory.read_bytes(read, 2 * n).unwrap().chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<u16>>()
    };
    let write = |ctx: &ApiContext, memory: &mut Sparse, name: &str, bytes: &[u8]| {
        let _ = memory.write_bytes(BUFFER, bytes);
        let _ = memory.write_u32(OUT, 99);
        assert_eq!(call(ctx, memory, name, &[STD_OUTPUT, BUFFER, bytes.len() as u32, OUT, 0]), 1);
        memory.read_u32(OUT).unwrap()
    };
    // "D 932 3042 wca 3 cursor 3": あ A, three bytes, three cells.
    assert_eq!(write(&ctx, &mut memory, "WriteConsoleA", b"\x82\xa0A"), 3);
    assert_eq!(row(&ctx, &mut memory, 0, 4), [0x3042, 0x41, 0x20]);
    assert_eq!(with(|s| s.consoles[&console].screen().cursor), (3, 0));
    // "K 932 wca-split 1 cursor 0 then 2 cursor 3": the lead byte waits
    // for the next call; "K 932 writefile 3": WriteFile the same.
    write(&ctx, &mut memory, "WriteConsoleA", b"\r\n");
    assert_eq!(write(&ctx, &mut memory, "WriteConsoleA", b"\x82"), 1);
    assert_eq!(with(|s| s.consoles[&console].screen().cursor), (0, 1));
    assert_eq!(write(&ctx, &mut memory, "WriteFile", b"\xa0A"), 2);
    assert_eq!(row(&ctx, &mut memory, 1, 4), [0x3042, 0x41, 0x20]);
    // "K 932 wca-lone-lead 3 ... 30fb 0042": a lead byte takes the byte
    // after it, and the two that are no character are the default one.
    write(&ctx, &mut memory, "WriteConsoleA", b"\r\n");
    assert_eq!(write(&ctx, &mut memory, "WriteConsoleA", b"\x82AB"), 3);
    assert_eq!(row(&ctx, &mut memory, 2, 4), [0x30FB, 0x42, 0x20]);
    // "D 932 3042 woca 4", "K 932 woca-lead-last 4": what
    // WriteConsoleOutputCharacterA says is the bytes of what it put.
    let put = |ctx: &ApiContext, memory: &mut Sparse, y: i32, bytes: &[u8]| {
        let _ = memory.write_bytes(BUFFER, bytes);
        assert_eq!(call(ctx, memory, "WriteConsoleOutputCharacterA", &[STD_OUTPUT, BUFFER, bytes.len() as u32, pack_coord(0, y), OUT]), 1);
        memory.read_u32(OUT).unwrap()
    };
    assert_eq!(put(&ctx, &mut memory, 3, b"\x82\xa0AB"), 4);
    assert_eq!(row(&ctx, &mut memory, 3, 5), [0x3042, 0x41, 0x42, 0x20]);
    assert_eq!(put(&ctx, &mut memory, 4, b"AB\x82"), 4);
    assert_eq!(row(&ctx, &mut memory, 4, 4), [0x41, 0x42, 0x30FB]);
    // "rca 6 : 82 a0 41 42 2e 2e" (of six cells), "rca1 1 : 20", "rca2 2
    // : 82 a0", "rca@1 2 : 20 41".
    let read_a = |ctx: &ApiContext, memory: &mut Sparse, x: i32, y: i32, count: u32| {
        assert_eq!(call(ctx, memory, "ReadConsoleOutputCharacterA", &[STD_OUTPUT, read, count, pack_coord(x, y), OUT]), 1);
        let n = memory.read_u32(OUT).unwrap() as usize;
        memory.read_bytes(read, n).unwrap()
    };
    assert_eq!(read_a(&ctx, &mut memory, 0, 3, 6), b"\x82\xa0AB  ");
    assert_eq!(read_a(&ctx, &mut memory, 0, 3, 1), b" ");
    assert_eq!(read_a(&ctx, &mut memory, 0, 3, 2), b"\x82\xa0");
    assert_eq!(read_a(&ctx, &mut memory, 1, 3, 2), b" A");
    // "K 932 narrow-de read 0+1 0 :": Д, two bytes in one cell, has no
    // room in a read of that cell.
    let _ = memory.write_bytes(BUFFER, &units(&[0x414, 0x41]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 2, pack_coord(0, 5), OUT]);
    assert_eq!(read_a(&ctx, &mut memory, 0, 5, 1), b"");
    assert_eq!(read_a(&ctx, &mut memory, 0, 5, 3), b"", "four bytes of three cells");
    // "K 932 narrow-fits read 0+3 3 : 84 44 3f": Д and two cells of a
    // character the code page lacks.
    let _ = memory.write_bytes(BUFFER, &units(&[0x414, 0xD83D, 0xDE00, 0x41]));
    call(&ctx, &mut memory, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, BUFFER, 4, pack_coord(0, 5), OUT]);
    assert_eq!(read_a(&ctx, &mut memory, 0, 5, 3), b"\x84\x44?");
    // "D 932 3042 wouta-plain ... row 3042:0107 3042:0207 0041:0007 | roa
    // ... 82:0107 a0:0207 41:0007": WriteConsoleOutputA's two cells are
    // one character, and ReadConsoleOutputA gives its two bytes.
    let _ = memory.write_bytes(BUFFER, &units(&[0x82, 7, 0xA0, 7, 0x41, 7]));
    let _ = memory.write_bytes(INFO, &[0, 0, 6, 0, 2, 0, 6, 0]);
    assert_eq!(call(&ctx, &mut memory, "WriteConsoleOutputA", &[STD_OUTPUT, BUFFER, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(row(&ctx, &mut memory, 6, 3), [0x3042, 0x41]);
    let _ = memory.write_bytes(INFO, &[0, 0, 6, 0, 2, 0, 6, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputA", &[STD_OUTPUT, read, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(read, 12).unwrap(), units(&[0x82, 0x107, 0xA0, 0x207, 0x41, 7]));
    let _ = memory.write_bytes(INFO, &[0, 0, 6, 0, 2, 0, 6, 0]);
    assert_eq!(call(&ctx, &mut memory, "ReadConsoleOutputW", &[STD_OUTPUT, read, pack_coord(3, 1), 0, INFO]), 1);
    assert_eq!(memory.read_bytes(read, 12).unwrap(), units(&[0x3042, 0x107, 0x3042, 0x207, 0x41, 7]));
    // "D 932 3042 filla 3 | rcw 3 : 30fb 30fb 30fb" (a lead byte: the
    // default character), "K 932 filla-b1 3 ... ff71 ff71 ff71".
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterA", &[STD_OUTPUT, 0xB1, 3, pack_coord(0, 7), OUT]), 1);
    assert_eq!((memory.read_u32(OUT), row(&ctx, &mut memory, 7, 3)), (Some(3), vec![0xFF71; 3]));
    assert_eq!(call(&ctx, &mut memory, "FillConsoleOutputCharacterA", &[STD_OUTPUT, 0x82, 3, pack_coord(0, 8), OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(3));
    assert_eq!(row(&ctx, &mut memory, 8, 6), [0x30FB, 0x30FB, 0x30FB]);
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
            // (As CreatePipe(0) makes them: the pseudo console's output
            // waits for room as WriteFile does, #1581.)
            let p = k.pipes.get_mut(&pipe).unwrap();
            p.connected = true;
            p.sizes = [4096; 2];
        }
        (k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe: out, side: 1 }).unwrap(), k.create(pid, Object::PipeEnd { pipe: out, side: 0 }).unwrap())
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
    assert_eq!(crate::win32::ipc::pipe_read(&ctx, &mut memory, reader, 64), Some(Ok(b"\x1b[1mbold\x1b[0m".to_vec())));
    assert_eq!(with(|s| s.consoles[&console].screen().size()), (80, 25), "no larger than its window (`pcon2230.c`)");
    assert_eq!(call(&ctx, &mut memory, "ClosePseudoConsole", &[hpcon]), 0);
    process_ended(child_pid);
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

/// A wait on the console input by a thread that comes off the CPU ends
/// when its time is out, however often the call is made again (#2631).
#[test]
fn a_wait_on_the_console_input_made_again_keeps_its_time() {
    use otw_win32_core::win32::sync::limit_testing::{hold_clocks, takes_its_time, until_it_ends, Worker};
    hold_clocks();
    let (ctx, _, console) = process();
    let mut worker = Worker::new(4);
    for name in ["WaitForSingleObject", "WaitForSingleObjectEx"] {
        takes_its_time(&ctx, &mut worker, name, 505, 0x102, &mut |memory| call(&ctx, memory, name, &[STD_INPUT, 505, 0]).into());
        // A key typed while it is off the CPU ends it.
        let mut calls = 0;
        let (got, took) = until_it_ends(&ctx, &mut worker, &mut |memory| {
            calls += 1;
            let answer = call(&ctx, memory, name, &[STD_INPUT, 505, 0]).into();
            if calls == 1 {
                assert!(memory.is_off());
                type_text(console, "k");
            }
            answer
        });
        // (Made again for the key, not every 10 ms, #2633.)
        assert_eq!((got, calls), (0, 2));
        assert!(took < 505, "{took} ms");
        call(&ctx, &mut worker, "FlushConsoleInputBuffer", &[STD_INPUT]);
    }
    let pid = ctx.shared.borrow().pid;
    process_ended(pid);
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

/// A program's memory that says when its thread, having looked at what it
/// waits for, goes to sleep.
struct Sleeper {
    memory: Sparse,
    asleep: ::std::sync::mpsc::Sender<()>,
    slept: bool,
}

impl GuestMemory for Sleeper {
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
    fn current_thread(&self) -> u32 {
        self.memory.current_thread()
    }
    /// (A wait catches up with the other threads' memory as it parks.)
    fn sync_memory(&mut self) {
        self.slept = true;
        let _ = self.asleep.send(());
    }
}

#[test]
fn a_lone_threads_endless_wait_on_the_console_input_waits_for_a_key() {
    // #281: a console program's only thread waits for good on an event of
    // its own or its input (WaitForMultipleObjects; WaitForSingleObject
    // on the input alone has a loop of its own). Nothing else of the
    // process can run, but the user may still type: it got WAIT_OBJECT_0
    // at once, "the event", set by no one. (The key is typed once the wait
    // sleeps, not after a while by the clock, #2514.)
    let (ctx, memory, console) = process();
    let (asleep, sleeps) = ::std::sync::mpsc::channel();
    let mut memory = Sleeper { memory, asleep, slept: false };
    let event = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
    let _ = memory.write_u32(BUFFER, event);
    let _ = memory.write_u32(BUFFER + 4, STD_INPUT);
    let typist = std::thread::spawn(move || {
        // (Err: the wait ended without ever sleeping.)
        if sleeps.recv().is_ok() {
            type_text(console, "k");
        }
    });
    assert_eq!(call(&ctx, &mut memory, "WaitForMultipleObjects", &[2, BUFFER, 0, u32::MAX]), 1, "the input, not the event");
    assert!(memory.slept, "it succeeded at once, with no input");
    typist.join().unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetNumberOfConsoleInputEvents", &[STD_INPUT, OUT]), 1);
    assert_eq!(memory.read_u32(OUT), Some(2), "the key is there to read");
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

struct Threaded<'a> {
    ctx: &'a ApiContext,
    inner: crate::win32::nt6::testing::Sparse,
    current: u32,
    next_tid: u32,
    waiting: std::collections::HashMap<u32, (u32, u32)>,
    exit_code: Option<u32>,
    /// `(thread_id, handler_va, ctrl_event)` for every guest handler invocation.
    calls: Vec<(u32, u32, u32)>,
    /// `Some(ret)` returns `ret`; `None` simulates the handler calling `ExitProcess(42)`.
    results: std::collections::HashMap<u32, Option<u32>>,
    /// A handler that sets this event (SetEvent) when called.
    sets: std::collections::HashMap<u32, u32>,
    /// When the process stops, if nothing ended it before.
    give_up: Option<std::time::Instant>,
}

impl<'a> Threaded<'a> {
    fn new(ctx: &'a ApiContext, inner: crate::win32::nt6::testing::Sparse) -> Self {
        Self {
            ctx,
            inner,
            current: 1,
            next_tid: 2,
            waiting: std::collections::HashMap::new(),
            exit_code: None,
            calls: Vec::new(),
            results: std::collections::HashMap::new(),
            sets: std::collections::HashMap::new(),
            give_up: None,
        }
    }
}

impl GuestMemory for Threaded<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }

    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, data)
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }

    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }

    fn current_thread(&self) -> u32 {
        self.current
    }

    fn stopping(&self) -> bool {
        self.exit_code.is_some() || self.give_up.is_some_and(|at| std::time::Instant::now() >= at)
    }

    fn create_thread(&mut self, start: u32, parameter: u32, _stack_size: u32) -> Option<u32> {
        let tid = self.next_tid;
        self.next_tid += 1;
        self.waiting.insert(tid, (start, parameter));
        Some(tid)
    }

    fn waiting_threads(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.waiting.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    fn run_thread(&mut self, id: u32) -> Option<crate::kernel::memory::ThreadRun> {
        use crate::kernel::{
            pe::ImportName,
            syscall::{Args, SystemCalls},
        };
        let (start, parameter) = self.waiting.remove(&id)?;
        let prev = self.current;
        self.current = id;
        let name = self
            .ctx
            .procs
            .get(&start)
            .cloned()
            .unwrap_or_else(|| "OTW_CtrlRoutine".into());
        let outcome = SystemCalls::call(
            self.ctx,
            self,
            "KERNEL32.dll",
            &ImportName::ByName(name),
            &Args::narrow(&[parameter]),
            0,
        );
        if let Some(code) = outcome.and_then(|o| o.exit_code) {
            self.exit_code = Some(code);
        }
        self.current = prev;
        Some(crate::kernel::memory::ThreadRun::Exited(0))
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let event = args.first().copied().unwrap_or(0) as u32;
        self.calls.push((self.current, func, event));
        if let Some(&handle) = self.sets.get(&func) {
            let ctx = self.ctx;
            let set = SystemCalls::call(ctx, self, "KERNEL32.dll", &ImportName::ByName("SetEvent".into()), &Args::narrow(&[handle]), 0);
            assert_eq!(set.map(|o| o.value), Some(1), "SetEvent in the handler");
        }
        match self.results.get(&func).copied() {
            Some(Some(ret)) => Some(u64::from(ret)),
            Some(None) => {
                self.exit_code = Some(42);
                None
            }
            None => Some(0),
        }
    }
}

#[test]
fn ctrl_c_runs_handlers_last_to_first_on_a_new_thread() {
    use crate::{
        kernel::{
            pe::ImportName,
            syscall::{Args, SystemCalls},
        },
        win32::nt6::testing::{call32, x86},
    };
    let (ctx, mut sparse) = x86();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });

    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x401000, 1]), 1);
    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x402000, 1]), 1);
    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x403000, 1]), 1);

    let mut mem = Threaded::new(&ctx, sparse);
    mem.results.insert(0x403000, Some(0)); // FALSE -> continue
    mem.results.insert(0x402000, Some(1)); // TRUE  -> handled, stop before 0x401000
    mem.results.insert(0x401000, Some(1));

    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(
        &ctx,
        &mut mem,
        "KERNEL32.dll",
        &ImportName::ByName("GetConsoleCP".into()),
        &Args::narrow(&[]),
        0,
    )
    .unwrap();
    assert_eq!(outcome.exit_code, None);
    assert_eq!(mem.exit_code, None);
    assert_eq!(
        mem.calls,
        vec![(2, 0x403000, CTRL_C_EVENT), (2, 0x402000, CTRL_C_EVENT)],
        "handlers must run last-to-first on a new thread (tid 2 != main tid 1)"
    );
    assert_eq!(mem.current_thread(), 1);
    process_ended(pid);
}

#[test]
fn a_lone_main_threads_endless_wait_ends_when_its_ctrl_handler_sets_the_event() {
    // #1469: "wait until Ctrl+C": the only thread waits INFINITE on its
    // own event, which its console control handler sets. Nothing else of
    // the process can run until Ctrl+C comes, yet the wait goes on until
    // then (it got WAIT_OBJECT_0 at once, #274's rule), and ends when the
    // handler, on a thread of its own, sets the event.
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut sparse) = x86();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("ctrl-wait");
        s.attach(pid, id);
        id
    });
    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x401000, 1]), 1);
    let event = call32(&ctx, &mut sparse, "KERNEL32.dll", "CreateEventW", &[0, 0, 0, 0]) as u32;
    assert_ne!(event, 0);
    let mut mem = Threaded::new(&ctx, sparse);
    mem.results.insert(0x401000, Some(1));
    mem.sets.insert(0x401000, event);
    mem.give_up = Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
    let after = std::time::Duration::from_millis(150);
    let press = std::thread::spawn(move || {
        std::thread::sleep(after);
        raise(console, CTRL_C_EVENT);
    });
    let start = std::time::Instant::now();
    let wait = SystemCalls::call(&ctx, &mut mem, "KERNEL32.dll", &ImportName::ByName("WaitForSingleObject".into()), &Args::narrow(&[event, u32::MAX]), 0);
    let took = start.elapsed();
    press.join().unwrap();
    assert!(took >= after, "the wait ended after {took:?}, before Ctrl+C");
    assert!(took < std::time::Duration::from_secs(5), "not woken by the handler's set");
    assert_eq!(wait.map(|o| o.value), Some(0), "WAIT_OBJECT_0");
    assert_eq!(mem.calls, vec![(2, 0x401000, CTRL_C_EVENT)], "the handler ran on a new thread");
    assert_eq!(mem.exit_code, None);
    process_ended(pid);
}

#[test]
fn unhandled_ctrl_c_exits_with_status_control_c_exit_from_ctrl_thread() {
    use crate::{
        kernel::{
            pe::ImportName,
            syscall::{Args, SystemCalls},
        },
        win32::nt6::testing::{call32, x64},
    };
    let (ctx, mut sparse) = x64();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("test64");
        s.attach(pid, id);
        id
    });

    // Register two handlers that both return FALSE.
    assert_eq!(
        super::call(&ctx, &mut sparse, "SetConsoleCtrlHandler", &[0x401000, 1]).unwrap().value,
        1
    );
    assert_eq!(
        super::call(&ctx, &mut sparse, "SetConsoleCtrlHandler", &[0x402000, 1]).unwrap().value,
        1
    );

    let mut mem = Threaded::new(&ctx, sparse);
    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(
        &ctx,
        &mut mem,
        "KERNEL32.dll",
        &ImportName::ByName("GetConsoleCP".into()),
        &Args::new(vec![], true),
        0,
    )
    .unwrap();
    let code = mem.exit_code.or(outcome.exit_code);
    assert_eq!(code, Some(STATUS_CONTROL_C_EXIT));
    assert_eq!(
        mem.calls,
        vec![(2, 0x402000, CTRL_C_EVENT), (2, 0x401000, CTRL_C_EVENT)],
        "all handlers returning FALSE run last-to-first on a new thread before default exit"
    );

    // Sanity check 32-bit helper import stays used too.
    let _ = call32;
    process_ended(pid);
}

#[test]
fn ignore_ctrl_c_blocks_ctrl_c_even_with_handlers_but_ctrl_break_still_delivers() {
    use crate::{
        kernel::{
            pe::ImportName,
            syscall::{Args, SystemCalls},
        },
        win32::nt6::testing::{call32, x86},
    };
    let (ctx, mut sparse) = x86();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("ignore");
        s.attach(pid, id);
        id
    });

    // Register a handler returning FALSE, and ignore Ctrl+C via SetConsoleCtrlHandler(NULL, TRUE).
    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x401000, 1]), 1);
    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0, 1]), 1);

    let mut mem = Threaded::new(&ctx, sparse);
    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(
        &ctx,
        &mut mem,
        "KERNEL32.dll",
        &ImportName::ByName("GetConsoleCP".into()),
        &Args::narrow(&[]),
        0,
    )
    .unwrap();
    assert_eq!(outcome.exit_code, None);
    assert_eq!(mem.exit_code, None);
    assert!(mem.calls.is_empty(), "CTRL_C_EVENT is ignored when SetConsoleCtrlHandler(NULL, TRUE) is active");

    // CTRL_BREAK_EVENT ignores the ignore_ctrl_c flag, calls the handler on a new thread, and exits 0xC000013A.
    raise(console, CTRL_BREAK_EVENT);
    let outcome = SystemCalls::call(
        &ctx,
        &mut mem,
        "KERNEL32.dll",
        &ImportName::ByName("GetConsoleCP".into()),
        &Args::narrow(&[]),
        0,
    )
    .unwrap();
    assert_eq!(mem.calls, vec![(2, 0x401000, CTRL_BREAK_EVENT)]);
    assert_eq!(mem.exit_code.or(outcome.exit_code), Some(STATUS_CONTROL_C_EXIT));
    process_ended(pid);
}

#[test]
fn handler_calling_exit_process_is_not_overwritten_by_status_control_c_exit() {
    use crate::{
        kernel::{
            pe::ImportName,
            syscall::{Args, SystemCalls},
        },
        win32::nt6::testing::{call32, x86},
    };
    let (ctx, mut sparse) = x86();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("exit42");
        s.attach(pid, id);
        id
    });

    assert_eq!(call32(&ctx, &mut sparse, "KERNEL32.dll", "SetConsoleCtrlHandler", &[0x401000, 1]), 1);
    let mut mem = Threaded::new(&ctx, sparse);
    mem.results.insert(0x401000, None); // simulates ExitProcess(42) inside the handler

    raise(console, CTRL_C_EVENT);
    let outcome = SystemCalls::call(
        &ctx,
        &mut mem,
        "KERNEL32.dll",
        &ImportName::ByName("GetConsoleCP".into()),
        &Args::narrow(&[]),
        0,
    );
    assert_eq!(mem.exit_code, Some(42));
    assert_ne!(outcome.and_then(|o| o.exit_code), Some(STATUS_CONTROL_C_EXIT));
    process_ended(pid);
}

/// A process attached to a new console, its ctrl-handler thread at its
/// entry (stack at 0x6ad0_ff38, the thread's end 0x7000_0010), with
/// `OTW_CtrlRoutine` at 0x7000_0400.
fn ctrl_thread_at_entry(wide: bool) -> (ApiContext, crate::win32::own_code::testing::Noting, u32) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = wide;
    ctx.builtin = std::rc::Rc::new([("OTW_CtrlRoutine".to_string(), 0x7000_0400)].into_iter().collect());
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, wide));
    ctx.shared.borrow_mut().pid = pid;
    with(|s| {
        let id = s.create("own-code");
        s.attach(pid, id);
    });
    let mut memory = crate::win32::own_code::testing::Noting::new(wide);
    memory.at_entry(0x6ad0_ff38, 0x7000_0010);
    (ctx, memory, pid)
}

fn ctrl_routine_call(ctx: &ApiContext, memory: &mut crate::win32::own_code::testing::Noting, event: u64) -> ApiOutcome {
    super::call(ctx, memory, "OTW_CtrlRoutine", &[event]).unwrap()
}

#[test]
fn the_ctrl_thread_goes_on_in_each_handler_as_its_own_code() {
    // #245: the handlers were called from inside OTW_CtrlRoutine, a call
    // into the program from OTW's code, where the thread cannot come off
    // the CPU: a handler that waited for the main thread (below it on the
    // host stack, letting it run) waited for good. The thread goes on in
    // each handler instead, which returns into OTW_CtrlRoutine for the
    // next one.
    let (ctx, mut memory, pid) = ctrl_thread_at_entry(true);
    for handler in [0x40_1000u64, 0x40_2000] {
        assert_eq!(super::call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[handler, 1]).unwrap().value, 1);
    }
    let outcome = ctrl_routine_call(&ctx, &mut memory, u64::from(CTRL_C_EVENT));
    assert_eq!(outcome.exit_code, None);
    let full = memory.resumed_full.clone().expect("goes on in the last handler set");
    assert_eq!((full.rip, full.gpr[1]), (0x40_2000, u64::from(CTRL_C_EVENT)));
    assert_eq!(memory.read_u64(full.gpr[4] as u32), Some(0x7000_0400), "returns into OTW_CtrlRoutine");
    // FALSE: on to the next one, the event still in RCX.
    memory.returned(0);
    ctrl_routine_call(&ctx, &mut memory, 0xdead);
    let full = memory.resumed_full.clone().unwrap();
    assert_eq!((full.rip, full.gpr[1]), (0x40_1000, u64::from(CTRL_C_EVENT)));
    // TRUE: handled, the thread ends where it started.
    memory.returned(1);
    let outcome = ctrl_routine_call(&ctx, &mut memory, 0xdead);
    assert_eq!(outcome.exit_code, None);
    let full = memory.resumed_full.clone().unwrap();
    assert_eq!((full.rip, full.gpr[0], full.gpr[4]), (0x7000_0010, 0, 0x6ad0_ff40));
    assert!(memory.calls.is_empty(), "no call into the program from OTW's code: {:x?}", memory.calls);
    assert_eq!(crate::win32::own_code::running(&ctx, memory.thread), None);
    process_ended(pid);
}

#[test]
fn a_32_bit_ctrl_thread_finds_the_event_on_the_stack_and_ends_the_process_when_nothing_takes_it() {
    let (ctx, mut memory, pid) = ctrl_thread_at_entry(false);
    assert_eq!(super::call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[0x40_1000, 1]).unwrap().value, 1);
    ctrl_routine_call(&ctx, &mut memory, u64::from(CTRL_BREAK_EVENT));
    let resume = memory.resumed.expect("goes on in the handler");
    assert_eq!(resume.eip, 0x40_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(0x7000_0400));
    assert_eq!(memory.read_u32(resume.esp + 4), Some(CTRL_BREAK_EVENT));
    // FALSE, and no other handler: the process ends.
    memory.returned(0);
    let outcome = ctrl_routine_call(&ctx, &mut memory, 0);
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT));
    assert!(memory.calls.is_empty());
    assert_eq!(crate::win32::own_code::running(&ctx, memory.thread), None);
    process_ended(pid);
}

#[test]
fn the_c_librarys_signal_handler_comes_after_the_handlers_and_takes_the_event() {
    let (ctx, mut memory, pid) = ctrl_thread_at_entry(true);
    assert_eq!(super::call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[0x40_1000, 1]).unwrap().value, 1);
    crate::win32::ucrt::call(&ctx, &mut memory, "signal", &[2, 0x40_5000]).unwrap();
    ctrl_routine_call(&ctx, &mut memory, u64::from(CTRL_C_EVENT));
    memory.returned(0);
    ctrl_routine_call(&ctx, &mut memory, 0);
    let full = memory.resumed_full.clone().unwrap();
    assert_eq!((full.rip, full.gpr[1]), (0x40_5000, 2), "signal(SIGINT, handler)");
    // Whatever it returns, the event is handled.
    memory.returned(0);
    let outcome = ctrl_routine_call(&ctx, &mut memory, 0);
    assert_eq!(outcome.exit_code, None);
    assert_eq!(memory.resumed_full.clone().unwrap().rip, 0x7000_0010);
    assert!(memory.calls.is_empty());
    process_ended(pid);
}

#[test]
fn the_ctrl_thread_calls_the_handlers_itself_where_the_runner_cannot_say_where_it_is() {
    let (ctx, mut memory, pid) = ctrl_thread_at_entry(true);
    memory.full = None;
    assert_eq!(super::call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[0x40_1000, 1]).unwrap().value, 1);
    let outcome = ctrl_routine_call(&ctx, &mut memory, u64::from(CTRL_C_EVENT));
    assert_eq!(memory.calls, vec![(0x40_1000, vec![u64::from(CTRL_C_EVENT)])]);
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT), "it returned FALSE");
    process_ended(pid);
}

#[test]
fn a_64_bit_ctrl_handler_above_4_gib_is_called_at_its_whole_address() {
    // #271: it was called at the low 32 bits of its address.
    use crate::win32::nt6::testing::{x64, Calls, HIGH};
    let (ctx, sparse) = x64();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
    ctx.shared.borrow_mut().pid = pid;
    with(|s| {
        let id = s.create("test64-high");
        s.attach(pid, id);
    });
    let mut memory = Calls::new(sparse);
    assert_eq!(super::call(&ctx, &mut memory, "SetConsoleCtrlHandler", &[HIGH, 1]).unwrap().value, 1);
    // The handler thread goes on in it at its whole address (#245's own code)...
    assert_eq!(ctrl_step(&ctx, CTRL_C_EVENT, 0, None), CtrlStep::Call { function: HIGH, argument: CTRL_C_EVENT, called: 1 });
    // ...and where the runner cannot say where the thread is, OTW calls it
    // there. TRUE: handled, no more handlers and no exit.
    memory.result = 1;
    assert_eq!(ctrl_routine(&ctx, &mut memory, CTRL_C_EVENT, 0, None), None);
    assert_eq!(memory.calls, vec![(HIGH, vec![u64::from(CTRL_C_EVENT)])]);
    process_ended(pid);
}

/// #935: WriteConsoleInputA's bytes in the input code page, and the
/// records PeekConsoleInputA gives, as Windows Server 2025's console
/// answered oemfit.py's probe (testdata/console-input-windows.txt,
/// windows-oracle run 50482772179): what the probe did, line for line.
#[test]
fn console_input_in_the_input_code_page() {
    let (ctx, mut memory, _console) = process();
    let records = |chars: &[u16]| -> Vec<u8> {
        chars.iter().flat_map(|&ch| Record::Key(Key { down: true, repeat: 1, vk: 0, scan: 0, ch, state: 0 }).to_bytes(|unit| unit)).collect()
    };
    let peek = |ctx: &ApiContext, memory: &mut Sparse, wide: bool| -> String {
        call(ctx, memory, "GetNumberOfConsoleInputEvents", &[STD_INPUT, OUT]);
        if memory.read_u32(OUT) == Some(0) {
            return "0 :".into();
        }
        let read = BUFFER + 0x400;
        assert_eq!(call(ctx, memory, if wide { "PeekConsoleInputW" } else { "PeekConsoleInputA" }, &[STD_INPUT, read, 16, OUT]), 1);
        let got = memory.read_u32(OUT).unwrap();
        let units: Vec<String> = (0..got).map(|i| format!("{:04x}", u16::from_le_bytes(memory.read_bytes(read + 20 * i + 14, 2).unwrap().try_into().unwrap()))).collect();
        format!("{got} : {}", units.join(" "))
    };
    let write = |ctx: &ApiContext, memory: &mut Sparse, name: &str, chars: &[u16]| -> u32 {
        call(ctx, memory, "FlushConsoleInputBuffer", &[STD_INPUT]);
        let _ = memory.write_bytes(BUFFER, &records(chars));
        let _ = memory.write_u32(OUT, 0);
        assert_eq!(call(ctx, memory, name, &[STD_INPUT, BUFFER, chars.len() as u32, OUT]), 1);
        memory.read_u32(OUT).unwrap()
    };
    let cases: [(u32, &[(&str, &[u16])]); 5] = [
        (65001, &[("e9", &[0xE9]), ("utf8", &[0xC3, 0xA9]), ("ascii", &[0x41]), ("high-word", &[0x1141])]),
        (437, &[("82", &[0x82]), ("01", &[0x01])]),
        (1252, &[("e9", &[0xE9])]),
        (932, &[("pair", &[0x82, 0xA0]), ("kana", &[0xB1]), ("lead", &[0x82]), ("lead-letter", &[0x82, 0x41]), ("pair-word", &[0x82A0])]),
        (936, &[("pair", &[0xD6, 0xD0])]),
    ];
    let wides: [(&str, &[u16]); 5] = [("w-e9", &[0xE9]), ("w-kana", &[0x3042]), ("w-han", &[0x4E2D]), ("w-pair", &[0xD83D, 0xDE00]), ("w-half", &[0xFF71])];
    let mut lines = Vec::new();
    for (cp, cases) in cases {
        let set = call(&ctx, &mut memory, "SetConsoleCP", &[cp]);
        lines.push(format!("N {cp} set {set} now {}", call(&ctx, &mut memory, "GetConsoleCP", &[])));
        for (name, chars) in cases {
            for wide in [true, false] {
                let wrote = write(&ctx, &mut memory, "WriteConsoleInputA", chars);
                lines.push(format!("N {cp} {name} wcia {wrote} | peek{} {}", if wide { 'w' } else { 'a' }, peek(&ctx, &mut memory, wide)));
            }
        }
        for (name, units) in wides {
            let wrote = write(&ctx, &mut memory, "WriteConsoleInputW", units);
            lines.push(format!("N {cp} {name} wciw {wrote} | peeka {} | peekw {}", peek(&ctx, &mut memory, false), peek(&ctx, &mut memory, true)));
        }
    }
    let measured: Vec<&str> = include_str!("../testdata/console-input-windows.txt").lines().filter(|line| !line.starts_with('#')).collect();
    let ours: Vec<&str> = lines.iter().map(|line| line.trim_end()).collect();
    assert_eq!(ours, measured);
}

/// #951: ReadConsoleInputA and PeekConsoleInputA with room for only some
/// of a character's bytes, and ReadConsoleA and ReadFile of typed
/// characters, as Windows Server 2025's console answered oemfit.py's
/// probe (testdata/console-input-cuts-windows.txt, windows-oracle run
/// 50496540369): what the probe did, line for line.
#[test]
fn console_input_cut_short() {
    let (ctx, mut memory, console) = process();
    let key = |ch: u16, vk: u16, scan: u16| Record::Key(Key { down: true, repeat: 1, vk, scan, ch, state: 0 }).to_bytes(|unit| unit);
    let write = |ctx: &ApiContext, memory: &mut Sparse, units: &[u16], enter: bool| -> u32 {
        let mut data: Vec<u8> = units.iter().flat_map(|&u| key(u, if u == 0x41 { 0x41 } else { 0 }, 0)).collect();
        if enter {
            data.extend(key(0x0D, 0x0D, 0x1C));
        }
        let _ = memory.write_bytes(BUFFER, &data);
        let _ = memory.write_u32(OUT, 0);
        assert_eq!(call(ctx, memory, "WriteConsoleInputW", &[STD_INPUT, BUFFER, (data.len() / 20) as u32, OUT]), 1);
        memory.read_u32(OUT).unwrap()
    };
    let events = |ctx: &ApiContext, memory: &mut Sparse| -> u32 {
        call(ctx, memory, "GetNumberOfConsoleInputEvents", &[STD_INPUT, OUT]);
        memory.read_u32(OUT).unwrap()
    };
    let records = |ctx: &ApiContext, memory: &mut Sparse, name: &str, length: u32| -> String {
        if events(ctx, memory) == 0 {
            return "0 :".into();
        }
        let read = BUFFER + 0x400;
        assert_eq!(call(ctx, memory, name, &[STD_INPUT, read, length, OUT]), 1);
        let got = memory.read_u32(OUT).unwrap();
        let units: Vec<String> = (0..got).map(|i| format!("{:04x}", u16::from_le_bytes(memory.read_bytes(read + 20 * i + 14, 2).unwrap().try_into().unwrap()))).collect();
        format!("{got} : {}", units.join(" "))
    };
    let flush = |ctx: &ApiContext, memory: &mut Sparse| call(ctx, memory, "FlushConsoleInputBuffer", &[STD_INPUT]);
    let mode = |ctx: &ApiContext, memory: &mut Sparse, mode: u32| call(ctx, memory, "SetConsoleMode", &[STD_INPUT, mode]);
    // A text read the probe made on a thread of its own (a read that
    // waits would have said "waited": none did); here one with nothing to
    // read would wait for ever, so it is not made.
    let text_reads = |ctx: &ApiContext, memory: &mut Sparse, name: &str, lengths: &[u32], total: u32| -> String {
        let mut out = Vec::new();
        let mut seen = 0;
        for &length in lengths {
            if seen >= total {
                break;
            }
            let waiting = with(|s| s.consoles.get(&console).is_some_and(|c| !c.read_rest.is_empty() || !c.ready.is_empty() || !c.input.is_empty()));
            if !waiting {
                out.push(format!("{length}> would wait"));
                break;
            }
            let read = BUFFER + 0x800;
            assert_eq!(call(ctx, memory, name, &[STD_INPUT, read, length, OUT, 0]), 1);
            let got = memory.read_u32(OUT).unwrap();
            let bytes: String = memory.read_bytes(read, got as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            out.push(format!("{length}> {got} : {bytes}"));
            seen += got;
        }
        out.join(" | ")
    };
    let mut lines = Vec::new();
    for cp in [932u32, 936, 949, 950, 65001, 437] {
        let set = call(&ctx, &mut memory, "SetConsoleCP", &[cp]);
        lines.push(format!("M {cp} set {set} now {}", call(&ctx, &mut memory, "GetConsoleCP", &[])));
        mode(&ctx, &mut memory, 0);
        let cases: [(&str, [u16; 2]); 3] = [("han-a", [0x4E2D, 0x41]), ("han-han", [0x4E2D, 0x4E2D]), ("a-han", [0x41, 0x4E2D])];
        for (name, units) in cases {
            flush(&ctx, &mut memory);
            let wrote = write(&ctx, &mut memory, &units, false);
            let mut parts = vec![format!("events {}", events(&ctx, &mut memory))];
            for _ in 0..6 {
                if events(&ctx, &mut memory) == 0 {
                    break;
                }
                let got = records(&ctx, &mut memory, "ReadConsoleInputA", 1);
                parts.push(format!("ra1 {got} ({})", events(&ctx, &mut memory)));
            }
            lines.push(format!("M {cp} {name} wciw {wrote} | {}", parts.join(" | ")));
            flush(&ctx, &mut memory);
            let wrote = write(&ctx, &mut memory, &units, false);
            let mut parts = vec![
                format!("pa1 {}", records(&ctx, &mut memory, "PeekConsoleInputA", 1)),
                format!("pa2 {}", records(&ctx, &mut memory, "PeekConsoleInputA", 2)),
            ];
            let got = records(&ctx, &mut memory, "ReadConsoleInputA", 1);
            parts.push(format!("ra1 {got} ({})", events(&ctx, &mut memory)));
            parts.push(format!("pa4 {}", records(&ctx, &mut memory, "PeekConsoleInputA", 4)));
            parts.push(format!("pw4 {}", records(&ctx, &mut memory, "PeekConsoleInputW", 4)));
            let got = records(&ctx, &mut memory, "ReadConsoleInputW", 4);
            parts.push(format!("rw4 {got} ({})", events(&ctx, &mut memory)));
            lines.push(format!("M {cp} {name}-mixed wciw {wrote} | {}", parts.join(" | ")));
            flush(&ctx, &mut memory);
            let wrote = write(&ctx, &mut memory, &units, false);
            let first = records(&ctx, &mut memory, "ReadConsoleInputA", 3);
            let after = events(&ctx, &mut memory);
            let second = records(&ctx, &mut memory, "ReadConsoleInputA", 3);
            lines.push(format!("M {cp} {name}-three wciw {wrote} | ra3 {first} ({after}) | ra3 {second} ({})", events(&ctx, &mut memory)));
        }
        for name in ["ReadConsoleA", "ReadFile"] {
            let sizes: [(&str, &[u32]); 3] = [("whole", &[64]), ("ones", &[1; 8]), ("twos", &[2; 5])];
            for (size, lengths) in sizes {
                flush(&ctx, &mut memory);
                mode(&ctx, &mut memory, 7);
                let wrote = write(&ctx, &mut memory, &[0x4E2D, 0x41, 0x4E2D], true);
                let total = match cp {
                    65001 => 9,
                    437 => 5,
                    _ => 7,
                };
                let said = text_reads(&ctx, &mut memory, name, lengths, total);
                lines.push(format!("M {cp} {name}-line-{size} wciw {wrote} | {said}"));
                flush(&ctx, &mut memory);
                mode(&ctx, &mut memory, 0);
                let wrote = write(&ctx, &mut memory, &[0x4E2D, 0x41], false);
                let total = match cp {
                    65001 => 4,
                    437 => 2,
                    _ => 3,
                };
                let said = text_reads(&ctx, &mut memory, name, lengths, total);
                lines.push(format!("M {cp} {name}-raw-{size} wciw {wrote} | {said} | left {}", events(&ctx, &mut memory)));
            }
        }
    }
    let measured: Vec<&str> = include_str!("../testdata/console-input-cuts-windows.txt").lines().filter(|line| !line.starts_with('#')).collect();
    let ours: Vec<&str> = lines.iter().map(|line| line.trim_end()).collect();
    let differ: Vec<String> = ours.iter().zip(&measured).filter(|(a, b)| a != b).map(|(a, b)| format!("OTW:     {a}\nWindows: {b}")).collect();
    assert!(differ.is_empty() && ours.len() == measured.len(), "{} lines of {} differ ({} made):\n{}", differ.len(), measured.len(), ours.len(), differ.join("\n"));
}

/// A window program started with CREATE_NEW_CONSOLE (git-bash.exe starting
/// mintty.exe) gets no console and so no console window, from a window
/// parent or a console one, shown or hidden: each line of msys1894b says
/// "console window no" (and NULL for each standard handle, which a window
/// child of a parent with none inherits). A console program so started
/// gets its own.
#[test]
fn a_window_program_gets_no_console_from_create_new_console() {
    let (ctx, _, console) = process();
    let parent = super::pid(&ctx);
    let windows = include_str!("../testdata/msys1894b-windows.txt");
    assert!(windows.lines().count() >= 18);
    for line in windows.lines() {
        let (case, said) = line.split_once(": ").expect("case: result");
        let child = case.split_once(", child ").expect("a child").1;
        let flags = match child.split(',').next().unwrap() {
            "no flags" => 0,
            "CREATE_NEW_CONSOLE" => CREATE_NEW_CONSOLE,
            "CREATE_NO_WINDOW" => CREATE_NO_WINDOW,
            "DETACHED_PROCESS" => DETACHED_PROCESS,
            other => panic!("unknown case {other}"),
        };
        assert!(said.starts_with("console window no;"), "{line}");
        for hidden in [false, true] {
            let gui = ApiContext::default();
            let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
            gui.shared.borrow_mut().pid = pid;
            child_created(parent, pid, flags, hidden, None);
            process_starting(&gui, false, "mintty.exe");
            assert_eq!(console_of(pid), None, "{line} (hidden {hidden})");
            process_ended(pid);
        }
    }
    let program = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(parent, false));
    program.shared.borrow_mut().pid = pid;
    child_created(parent, pid, CREATE_NEW_CONSOLE, true, None);
    process_starting(&program, true, "bash.exe");
    let own = console_of(pid).expect("a console of its own");
    assert_ne!(own, console);
    process_ended(pid);
    process_ended(parent);
}
