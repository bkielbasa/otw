//! A 64-bit program's strings, buffers and structures above 4 GiB with no
//! low mirror reach the UCRT's string, stdio and time calls whole (#2028):
//! the 64-bit MSYS2 runtime and Chromium keep them in heaps at
//! 0x8_0000_0000, whose low half is 0. What a call reads and writes is at
//! the whole address, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &[u8]) -> u64 {
    let mut bytes = text.to_vec();
    bytes.push(0);
    let _ = m.write_bytes_at(at, &bytes);
    at
}

fn put_wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn text(m: &mut High, at: u64) -> Vec<u8> {
    cstr(m, at)
}

fn wide_text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&wstr(m, at))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// strcpy, strcat, strncpy and their wide and secure forms, memchr,
/// memcpy_s, strtok_s and wcstok_s (whose context and token ends are
/// written in the string), _wcslwr, wcstombs, mbstowcs(_s),
/// wcstombs_s, mbsrtowcs, wctomb_s and strtod's end.
#[test]
fn the_string_calls_use_strings_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let (a, b, to) = (put(&mut m, HEAP + 0x100, b"Hello"), put(&mut m, HEAP + 0x180, b", world"), HEAP + 0x200);
    assert_eq!(run(&ctx, &mut m, "strcpy", &[to, a]), to);
    assert_eq!(run(&ctx, &mut m, "strcat", &[to, b]), to);
    assert_eq!(text(&mut m, to), b"Hello, world");
    assert_eq!(run(&ctx, &mut m, "strncpy", &[HEAP + 0x280, a, 8]), HEAP + 0x280);
    assert_eq!(m.read_bytes_at(HEAP + 0x280, 8).unwrap(), b"Hello\0\0\0");
    assert_eq!(run(&ctx, &mut m, "strcpy_s", &[HEAP + 0x300, 16, a]), 0);
    assert_eq!(run(&ctx, &mut m, "strcat_s", &[HEAP + 0x300, 16, b]), 0);
    assert_eq!(text(&mut m, HEAP + 0x300), b"Hello, world");
    assert_eq!(run(&ctx, &mut m, "strncpy_s", &[HEAP + 0x340, 4, a, u64::MAX]), 80, "STRUNCATE");
    assert_eq!(text(&mut m, HEAP + 0x340), b"Hel");
    assert_eq!(run(&ctx, &mut m, "memchr", &[to, u64::from(b','), 12]), to + 5);
    assert_eq!(run(&ctx, &mut m, "memcpy_s", &[HEAP + 0x380, 16, to, 5]), 0);
    assert_eq!(m.read_bytes_at(HEAP + 0x380, 5).unwrap(), b"Hello");

    // strtok_s(string, " ", &context) twice.
    let (line, context) = (put(&mut m, HEAP + 0x400, b"ab cd"), HEAP + 0x440);
    let space = put(&mut m, HEAP + 0x450, b" ");
    assert_eq!(run(&ctx, &mut m, "strtok_s", &[line, space, context]), line);
    assert_eq!(text(&mut m, line), b"ab");
    assert_eq!(m.read_u64_at(context), Some(line + 3));
    assert_eq!(run(&ctx, &mut m, "strtok_s", &[0, space, context]), line + 3);
    // wcstok_s the same way.
    let (wide, space) = (put_wide(&mut m, HEAP + 0x500, "ab cd"), put_wide(&mut m, HEAP + 0x540, " "));
    assert_eq!(run(&ctx, &mut m, "wcstok_s", &[wide, space, context]), wide);
    assert_eq!(wide_text(&mut m, wide), "ab");
    assert_eq!(m.read_u64_at(context), Some(wide + 6));
    assert_eq!(run(&ctx, &mut m, "wcstok_s", &[0, space, context]), wide + 6);

    let upper = put_wide(&mut m, HEAP + 0x600, "ABC");
    assert_eq!(run(&ctx, &mut m, "_wcslwr", &[upper]), upper);
    assert_eq!(wide_text(&mut m, upper), "abc");
    assert_eq!(run(&ctx, &mut m, "wcscpy", &[HEAP + 0x640, upper]), HEAP + 0x640);
    assert_eq!(run(&ctx, &mut m, "wcscat_s", &[HEAP + 0x640, 16, upper]), 0);
    assert_eq!(wide_text(&mut m, HEAP + 0x640), "abcabc");

    // The C locale's conversions, both ways.
    assert_eq!(run(&ctx, &mut m, "wcstombs", &[HEAP + 0x700, upper, 16]), 3);
    assert_eq!(text(&mut m, HEAP + 0x700), b"abc");
    assert_eq!(run(&ctx, &mut m, "mbstowcs", &[HEAP + 0x740, a, 16]), 5);
    assert_eq!(wide_text(&mut m, HEAP + 0x740), "Hello");
    assert_eq!(run(&ctx, &mut m, "mbstowcs_s", &[HEAP + 0x780, HEAP + 0x7C0, 16, a, u64::MAX]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x780), Some(6));
    assert_eq!(wide_text(&mut m, HEAP + 0x7C0), "Hello");
    assert_eq!(run(&ctx, &mut m, "wcstombs_s", &[HEAP + 0x800, HEAP + 0x840, 16, upper, u64::MAX]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x800), Some(4));
    assert_eq!(text(&mut m, HEAP + 0x840), b"abc");
    let _ = m.write_u64_at(HEAP + 0x880, a);
    assert_eq!(run(&ctx, &mut m, "mbsrtowcs", &[HEAP + 0x8C0, HEAP + 0x880, 16, 0]), 5);
    assert_eq!(m.read_u64_at(HEAP + 0x880), Some(0), "the source pointer: all of it read");
    assert_eq!(wide_text(&mut m, HEAP + 0x8C0), "Hello");
    // wctomb_s(&written, buffer, size, 'z').
    assert_eq!(run(&ctx, &mut m, "wctomb_s", &[HEAP + 0x900, HEAP + 0x910, 4, u64::from(b'z')]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x900), Some(1));
    assert_eq!(m.read_bytes_at(HEAP + 0x910, 1).unwrap(), b"z");
    // strtod(text, &end).
    let number = put(&mut m, HEAP + 0x980, b"2.5x");
    let _ = run(&ctx, &mut m, "strtod", &[number, HEAP + 0x9C0]);
    assert_eq!(m.read_u64_at(HEAP + 0x9C0), Some(number + 3));
    nothing_low(&m);
}

/// The 64-bit MSVCRT's own wcscat, wcsncat, wcsspn and _get_fmode (the
/// MinGW-w64 runtime's): their strings and out whole.
#[test]
fn the_64_bit_msvcrt_s_own_calls_use_strings_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let msvcrt = |m: &mut High, name: &str, args: &[u64]| {
        let outcome = crate::win32::msvcrt64::call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let (to, tail) = (put_wide(&mut m, HEAP + 0x100, "ab"), put_wide(&mut m, HEAP + 0x200, "cdef"));
    assert_eq!(msvcrt(&mut m, "wcscat", &[to, tail]), to);
    assert_eq!(msvcrt(&mut m, "wcsncat", &[to, tail, 1]), to);
    assert_eq!(wide_text(&mut m, to), "abcdefc");
    let set = put_wide(&mut m, HEAP + 0x300, "ba");
    assert_eq!(msvcrt(&mut m, "wcsspn", &[to, set]), 2);
    let _ = m.write_u32_at(HEAP + 0x400, 0xDEAD_BEEF);
    assert_eq!(msvcrt(&mut m, "_get_fmode", &[HEAP + 0x400]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x400), Some(0), "MSVCRT's _fmode starts as 0");
    nothing_low(&m);
}

/// _time64, _ftime64, _gmtime64_s, _mkgmtime64, asctime, strftime,
/// _ctime64 and _get_timezone take their times and buffers whole.
#[test]
fn the_time_calls_use_times_and_buffers_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let now = run(&ctx, &mut m, "_time64", &[HEAP + 0x100]);
    assert_eq!(m.read_u64_at(HEAP + 0x100), Some(now));
    assert_eq!(run(&ctx, &mut m, "_ftime64", &[HEAP + 0x140]), 0);
    assert_ne!(m.read_u64_at(HEAP + 0x140), Some(0));
    // 2000-01-02 03:04:05 UTC.
    let _ = m.write_u64_at(HEAP + 0x180, 946_782_245);
    assert_eq!(run(&ctx, &mut m, "_gmtime64_s", &[HEAP + 0x200, HEAP + 0x180]), 0);
    let tm: Vec<u32> = (0..6).map(|i| m.read_u32_at(HEAP + 0x200 + i * 4).unwrap()).collect();
    assert_eq!(tm, [5, 4, 3, 2, 0, 100]);
    assert_eq!(run(&ctx, &mut m, "_mkgmtime64", &[HEAP + 0x200]), 946_782_245);
    let block = run(&ctx, &mut m, "asctime", &[HEAP + 0x200]);
    assert_eq!(text(&mut m, block), b"Sun Jan  2 03:04:05 2000\n");
    let format = put(&mut m, HEAP + 0x280, b"%Y-%m-%d");
    assert_eq!(run(&ctx, &mut m, "strftime", &[HEAP + 0x300, 32, format, HEAP + 0x200]), 10);
    assert_eq!(text(&mut m, HEAP + 0x300), b"2000-01-02");
    assert_ne!(run(&ctx, &mut m, "_ctime64", &[HEAP + 0x180]), 0);
    let _ = m.write_u32_at(HEAP + 0x380, 0xDEAD_BEEF);
    assert_eq!(run(&ctx, &mut m, "_get_timezone", &[HEAP + 0x380]), 0);
    assert_ne!(m.read_u32_at(HEAP + 0x380), Some(0xDEAD_BEEF));
    nothing_low(&m);
}

/// fwrite and fread, fgetpos and fsetpos, _write and _read, through a
/// file, with their buffers and positions above 4 GiB; and the C++
/// support's __std_exception_copy and __std_exception_destroy.
#[test]
fn the_stdio_calls_and_exceptions_use_buffers_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let _drive = crate::win32::crt::TestDir::drive("ucrt-high2028");
    let path = put(&mut m, HEAP + 0x100, b"C:\\HIGH.TXT");
    let mode = put(&mut m, HEAP + 0x200, b"w+b");
    let stream = run(&ctx, &mut m, "fopen", &[path, mode]);
    assert_ne!(stream, 0, "fopen");
    let data = put(&mut m, HEAP + 0x300, b"abcdef");
    assert_eq!(run(&ctx, &mut m, "fwrite", &[data, 1, 6, stream]), 6);
    assert_eq!(run(&ctx, &mut m, "fgetpos", &[stream, HEAP + 0x380]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x380), Some(6));
    let _ = m.write_u64_at(HEAP + 0x380, 2);
    assert_eq!(run(&ctx, &mut m, "fsetpos", &[stream, HEAP + 0x380]), 0);
    assert_eq!(run(&ctx, &mut m, "fread", &[HEAP + 0x400, 1, 4, stream]), 4);
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 4).unwrap(), b"cdef");
    assert_eq!(run(&ctx, &mut m, "fclose", &[stream]), 0);

    // _open, _write, _lseek, _read.
    let fd = run(&ctx, &mut m, "_open", &[path, 0x8002]); // _O_BINARY | _O_RDWR
    assert!(fd < 0x1000, "_open: {fd:x}");
    assert_eq!(run(&ctx, &mut m, "_write", &[fd, data, 3]), 3);
    assert_eq!(run(&ctx, &mut m, "_lseek", &[fd, 0, 0]), 0);
    assert_eq!(run(&ctx, &mut m, "_read", &[fd, HEAP + 0x480, 4]), 4);
    assert_eq!(m.read_bytes_at(HEAP + 0x480, 4).unwrap(), b"abcd");
    let _ = run(&ctx, &mut m, "_close", &[fd]);

    // __std_exception_copy(&from, &to) of an owned text, then destroy.
    let what = put(&mut m, HEAP + 0x500, b"bad thing");
    let _ = m.write_u64_at(HEAP + 0x600, what);
    let _ = m.write_bytes_at(HEAP + 0x608, &[1]);
    assert_eq!(run(&ctx, &mut m, "__std_exception_copy", &[HEAP + 0x600, HEAP + 0x700]), 0);
    let copy = m.read_u64_at(HEAP + 0x700).unwrap();
    assert!(copy != 0 && copy != what);
    assert_eq!(text(&mut m, copy), b"bad thing");
    assert_eq!(m.read_bytes_at(HEAP + 0x708, 1).unwrap(), [1]);
    assert_eq!(run(&ctx, &mut m, "__std_exception_destroy", &[HEAP + 0x700]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x700), Some(0));
    nothing_low(&m);
}

/// An `_onexit_table_t` in a DLL's image above 4 GiB (Round 18 of #2028):
/// registered into and run, last first, as one below; `_time32`'s out
/// written whole.
#[test]
fn an_onexit_table_above_4_gib_is_used_whole() {
    fn table_run(base: u64) -> (Vec<u64>, High) {
        let (ctx, mut m) = x64();
        let table = base + 0x100;
        assert_eq!(run(&ctx, &mut m, "_initialize_onexit_table", &[table]), 0);
        for function in [0x7_0000_1000u64, 0x7_0000_2000] {
            assert_eq!(run(&ctx, &mut m, "_register_onexit_function", &[table, function]), 0);
        }
        let (first, last) = (m.read_u64_at(table).unwrap(), m.read_u64_at(table + 8).unwrap());
        assert_eq!(last - first, 16, "two functions in the table's list");
        assert_eq!(run(&ctx, &mut m, "_execute_onexit_table", &[table]), 0);
        assert_eq!(m.read_u64_at(table + 8), Some(first), "emptied");
        let _ = m.write_u32_at(base + 0x200, 0xEEEE_EEEE);
        let secs = run(&ctx, &mut m, "_time32", &[base + 0x200]);
        assert_eq!(m.read_u32_at(base + 0x200).map(u64::from), Some(secs));
        let called = m.take_calls().into_iter().map(|(function, _)| function).collect();
        (called, m)
    }
    let (low, _) = table_run(0x0010_0000);
    let (high, m) = table_run(HEAP);
    assert_eq!(low, [0x7_0000_2000, 0x7_0000_1000]);
    assert_eq!(high, low);
    nothing_low(&m);
}

/// The heap's blocks are all below 4 GiB: free, realloc, _msize and the
/// aligned forms given a pointer above it whose low half is one of them
/// leave that block alone (they freed or moved it, #2028).
#[test]
fn a_pointer_above_4_gib_is_none_of_the_heaps_blocks() {
    let (ctx, mut m) = x64();
    let block = run(&ctx, &mut m, "malloc", &[24]);
    assert!(block != 0 && block < 1 << 32);
    let _ = m.write_bytes_at(block, b"kept");
    let alias = (1 << 32) | block;
    assert_eq!(run(&ctx, &mut m, "free", &[alias]), 0);
    assert_eq!(run(&ctx, &mut m, "realloc", &[alias, 64]), 0);
    assert_eq!(run(&ctx, &mut m, "_recalloc", &[alias, 4, 16]), 0);
    assert_eq!(run(&ctx, &mut m, "_msize", &[alias]), u64::MAX, "no block of the heap's");
    assert_eq!(run(&ctx, &mut m, "_msize", &[block]), 24, "still there, its size unchanged");
    assert_eq!(m.read_bytes_at(block, 4).unwrap(), b"kept");
    let aligned = run(&ctx, &mut m, "_aligned_malloc", &[32, 16]);
    assert!(aligned != 0 && aligned < 1 << 32);
    assert_eq!(run(&ctx, &mut m, "_aligned_free", &[(1 << 32) | aligned]), 0);
    assert_eq!(run(&ctx, &mut m, "_aligned_realloc", &[(1 << 32) | aligned, 64, 16]), 0);
    // The aligned block is still its own: freed once, it is gone.
    assert_eq!(run(&ctx, &mut m, "_aligned_free", &[aligned]), 0);
    assert_eq!(run(&ctx, &mut m, "free", &[block]), 0);
    assert_eq!(run(&ctx, &mut m, "_msize", &[block]), u64::MAX);
}
