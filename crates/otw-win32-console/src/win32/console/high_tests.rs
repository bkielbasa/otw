//! A 64-bit console program's buffers, counts' outs, INPUT_RECORDs,
//! CHAR_INFO blocks, SMALL_RECTs and screen-buffer infos above 4 GiB are
//! read and written whole (#2028): the 64-bit MSYS2 runtime's heap is at
//! 0x8_0000_0000, whose low half is 0. Nothing is written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
const STD_INPUT: u64 = STD_HANDLES[0] as u64;
const STD_OUTPUT: u64 = STD_HANDLES[1] as u64;

/// A 64-bit process attached to a new console of its own.
fn process() -> (ApiContext, High, u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let console = with(|s| {
        let id = s.create("high");
        s.attach(pid, id);
        id
    });
    (ctx, High::new(), console)
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// WriteConsoleW and WriteConsoleA's text and count out, ReadConsoleW's
/// line and count, GetConsoleMode's out, the title in and out, and
/// GetConsoleScreenBufferInfo(Ex)'s structures.
#[test]
fn text_modes_titles_and_buffer_infos_above_4_gib_are_whole() {
    let (ctx, mut m, console) = process();
    let written = HEAP + 0x100;
    m.write_bytes_at(HEAP, &wide("high")).unwrap();
    assert_eq!(call(&ctx, &mut m, "WriteConsoleW", &[STD_OUTPUT, HEAP, 4, written, 0]), 1);
    assert_eq!(m.read_u32_at(written), Some(4));
    m.write_bytes_at(HEAP + 0x20, b" A").unwrap();
    assert_eq!(call(&ctx, &mut m, "WriteConsoleA", &[STD_OUTPUT, HEAP + 0x20, 2, written, 0]), 1);
    assert_eq!(m.read_u32_at(written), Some(2));
    assert_eq!(with(|s| s.consoles[&console].screen().line_text(0)), "high A");
    // A line typed, read into a buffer up there.
    let units: Vec<u16> = "dir\r".encode_utf16().collect();
    with(|s| s.consoles.get_mut(&console).unwrap().type_text(&units));
    let line = HEAP + 0x200;
    assert_eq!(call(&ctx, &mut m, "ReadConsoleW", &[STD_INPUT, line, 16, written, 0]), 1);
    assert_eq!(m.read_u32_at(written), Some(5));
    assert_eq!(m.read_bytes_at(line, 10), Some(wide("dir\r\n")));
    let mode = HEAP + 0x300;
    m.write_u32_at(mode, 0xAAAA_AAAA).unwrap();
    assert_eq!(call(&ctx, &mut m, "GetConsoleMode", &[STD_INPUT, mode]), 1);
    assert_ne!(m.read_u32_at(mode), Some(0xAAAA_AAAA));
    // The title in and out.
    m.write_bytes_at(HEAP + 0x340, &wide("Up high\0")).unwrap();
    assert_eq!(call(&ctx, &mut m, "SetConsoleTitleW", &[HEAP + 0x340]), 1);
    let title = HEAP + 0x380;
    assert_eq!(call(&ctx, &mut m, "GetConsoleTitleW", &[title, 32]), 7);
    assert_eq!(m.read_bytes_at(title, 16), Some(wide("Up high\0")));
    // CONSOLE_SCREEN_BUFFER_INFO: the cursor at the start of the line
    // after the echoed "dir"; the Ex form's own cbSize first, the colour
    // table at 32.
    let info = HEAP + 0x400;
    assert_eq!(call(&ctx, &mut m, "GetConsoleScreenBufferInfo", &[STD_OUTPUT, info]), 1);
    assert_eq!(m.read_bytes_at(info + 4, 4), Some(vec![0, 0, 1, 0]));
    let ex = HEAP + 0x500;
    m.write_u32_at(ex, 96).unwrap();
    assert_eq!(call(&ctx, &mut m, "GetConsoleScreenBufferInfoEx", &[STD_OUTPUT, ex]), 1);
    assert_eq!(m.read_bytes_at(ex + 8, 4), Some(vec![0, 0, 1, 0]));
    assert_ne!(m.read_u32_at(ex + 32), Some(0));
    low_half_untouched(&m);
}

/// Input records written and read, the event count, the cursor info, a
/// CHAR_INFO block written and read back through SMALL_RECTs, characters
/// written and read with their counts: all above 4 GiB.
#[test]
fn records_cells_and_rects_above_4_gib_are_whole() {
    let (ctx, mut m, _console) = process();
    // One KEY_EVENT INPUT_RECORD (20 bytes): EventType 1, bKeyDown 1,
    // repeat 1, 'x' as the character at 14.
    let record = HEAP;
    let mut bytes = vec![0u8; 20];
    bytes[0] = 1;
    bytes[4] = 1;
    bytes[8] = 1;
    bytes[14] = b'x';
    m.write_bytes_at(record, &bytes).unwrap();
    let count = HEAP + 0x40;
    assert_eq!(call(&ctx, &mut m, "WriteConsoleInputW", &[STD_INPUT, record, 1, count]), 1);
    assert_eq!(m.read_u32_at(count), Some(1));
    let events = HEAP + 0x60;
    assert_eq!(call(&ctx, &mut m, "GetNumberOfConsoleInputEvents", &[STD_INPUT, events]), 1);
    assert_eq!(m.read_u32_at(events), Some(1));
    let back = HEAP + 0x80;
    assert_eq!(call(&ctx, &mut m, "ReadConsoleInputW", &[STD_INPUT, back, 1, count]), 1);
    assert_eq!(m.read_u32_at(count), Some(1));
    assert_eq!(m.read_bytes_at(back + 14, 1), Some(vec![b'x']));
    // The cursor's size and visibility out and in.
    let cursor = HEAP + 0x100;
    assert_eq!(call(&ctx, &mut m, "GetConsoleCursorInfo", &[STD_OUTPUT, cursor]), 1);
    assert_eq!(m.read_u32_at(cursor + 4), Some(1));
    m.write_u32_at(cursor, 50).unwrap();
    assert_eq!(call(&ctx, &mut m, "SetConsoleCursorInfo", &[STD_OUTPUT, cursor]), 1);
    assert_eq!(call(&ctx, &mut m, "GetConsoleCursorInfo", &[STD_OUTPUT, cursor + 8]), 1);
    assert_eq!(m.read_u32_at(cursor + 8), Some(50));
    // Two CHAR_INFOs ('o', 'k' in attribute 7) written at (0, 2) and read back.
    let cells = HEAP + 0x200;
    m.write_bytes_at(cells, &[b'o', 0, 7, 0, b'k', 0, 7, 0]).unwrap();
    let region = HEAP + 0x240;
    m.write_bytes_at(region, &[0, 0, 2, 0, 1, 0, 2, 0]).unwrap();
    let size_2x1 = 2 | (1 << 16);
    assert_eq!(call(&ctx, &mut m, "WriteConsoleOutputW", &[STD_OUTPUT, cells, size_2x1, 0, region]), 1);
    let read = HEAP + 0x280;
    let region2 = HEAP + 0x2C0;
    m.write_bytes_at(region2, &[0, 0, 2, 0, 1, 0, 2, 0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "ReadConsoleOutputW", &[STD_OUTPUT, read, size_2x1, 0, region2]), 1);
    assert_eq!(m.read_bytes_at(read, 8), Some(vec![b'o', 0, 7, 0, b'k', 0, 7, 0]));
    assert_eq!(m.read_bytes_at(region2, 8), Some(vec![0, 0, 2, 0, 1, 0, 2, 0]));
    // Characters written at (0, 3), read back, with their counts.
    m.write_bytes_at(HEAP + 0x300, &wide("hi")).unwrap();
    let at = 3u64 << 16;
    assert_eq!(call(&ctx, &mut m, "WriteConsoleOutputCharacterW", &[STD_OUTPUT, HEAP + 0x300, 2, at, count]), 1);
    assert_eq!(m.read_u32_at(count), Some(2));
    let chars = HEAP + 0x340;
    assert_eq!(call(&ctx, &mut m, "ReadConsoleOutputCharacterW", &[STD_OUTPUT, chars, 2, at, count]), 1);
    assert_eq!((m.read_bytes_at(chars, 4), m.read_u32_at(count)), (Some(wide("hi")), Some(2)));
    low_half_untouched(&m);
}
