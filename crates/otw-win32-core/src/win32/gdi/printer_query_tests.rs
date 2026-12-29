//! GetPrinter and DeviceCapabilities (#2712: LibreOffice asks both of the
//! default printer as it opens a spreadsheet, and ended there): what
//! Windows answered for its printer to PDF (`prn2712.c`,
//! `testdata/prn2712-windows.txt`) asked of OTW's, in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, High};

const WINDOWS: &str = include_str!("../testdata/prn2712-windows.txt");
const DEVICE: u64 = 0x100;
const NEEDED: u64 = 0x200;
const BUFFER: u64 = 0x1000;
/// What the probe set the last error, and the size out, to.
const BEFORE: u32 = 48879;
const FILL: u32 = 0xCCCC_CCCC;

/// The function's answer as an int, and the last error.
fn ask(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64], x64: bool) -> (i32, u32) {
    // (Where the thread has it: a 64-bit one's TEB is read at the call.)
    ctx.set_thread_error(m, x64, BEFORE);
    let args = if x64 { Args::from_wide(args, true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let outcome = SystemCalls::call(ctx, m, "WINSPOOL.DRV", &ImportName::ByName(name.into()), &args, 0);
    let value = outcome.unwrap_or_else(|| panic!("{name} not handled")).value as i32;
    let error = ctx.shared.borrow().last_error;
    (value, error)
}

fn put_name(m: &mut dyn GuestMemory, name: &str, wide: bool) -> u64 {
    let name = format!("{name}\0");
    let bytes: Vec<u8> = if wide { name.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { name.into_bytes() };
    m.write_bytes_at(DEVICE, &bytes).unwrap();
    DEVICE
}

/// The structure in the buffer, as the probe prints it.
fn told(m: &mut dyn GuestMemory, level: u32, wide: bool) -> String {
    let ptr = u64::from(m.ptr_size());
    let mut text = |key: &str, i: u64| {
        let at = if ptr == 8 { m.read_u64_at(BUFFER + i * ptr) } else { m.read_u32_at(BUFFER + i * ptr).map(u64::from) }.unwrap();
        if at == 0 {
            format!(" {key}=NULL")
        } else {
            format!(" {key}=\"{}\"", read_name(m, at, wide))
        }
    };
    let letter = if wide { 'W' } else { 'A' };
    match level {
        1 => {
            let rest = [text("description", 1), text("name", 2), text("comment", 3)].concat();
            format!("  level 1{letter}: flags={:x}{rest}", m.read_u32_at(BUFFER).unwrap())
        }
        2 => {
            let first = ["server", "printer", "share", "port", "driver", "comment", "location"];
            let after = ["sepfile", "processor", "datatype", "parameters"];
            let first: String = first.iter().zip(0..).map(|(key, i)| text(key, i)).collect();
            let after: String = after.iter().zip(8..).map(|(key, i)| text(key, i)).collect();
            format!("  level 2{letter}:{first}{after}")
        }
        5 => {
            let names = [text("printer", 0), text("port", 1)].concat();
            let [attributes, first, second] = [0, 4, 8].map(|i| m.read_u32_at(BUFFER + 2 * ptr + i).unwrap());
            format!("  level 5{letter}:{names} attributes={attributes:x} notselected={first} retry={second}")
        }
        _ => panic!("level {level}"),
    }
}

/// A "get-" line's question, answered in the line's own words.
fn get_printer_line(ctx: &ApiContext, m: &mut dyn GuestMemory, what: &str, level: u32, x64: bool) -> String {
    let (kind, wide) = (&what[..what.len() - 1], what.ends_with('W'));
    let name = if wide { "GetPrinterW" } else { "GetPrinterA" };
    let handle = u64::from(HANDLE);
    let mut get = |handle: u64, level: u32, buffer: u64, size: u32| {
        m.write_u32_at(NEEDED, FILL).unwrap();
        let (value, error) = ask(ctx, m, name, &[handle, level.into(), buffer, size.into(), NEEDED], x64);
        (value, error, m.read_u32_at(NEEDED).unwrap())
    };
    let size = get(handle, level, 0, 0);
    let in_words = |needed: u32| if needed == size.2 { "same" } else { "other" };
    match kind {
        "get-size" => {
            let (value, error, needed) = size;
            if error == 124 { format!("{what} level={level} -> {value} {error}") } else { format!("{what} level={level} -> {value} {error} needed={}", if needed > 0 { "some" } else { "0" }) }
        }
        "get-less" => {
            let (value, error, needed) = get(handle, level, BUFFER, size.2 - 1);
            format!("{what} level={level} -> {value} {error} needed={} first={:02x}", in_words(needed), m.read_bytes_at(BUFFER, 1).unwrap()[0])
        }
        "get-fits" => {
            let (value, error, needed) = get(handle, level, BUFFER, size.2);
            assert_eq!(m.read_u32_at(BUFFER + u64::from(size.2)), Some(FILL), "nothing after the size asked for");
            format!("{what} level={level} -> {value} {error} needed={}", in_words(needed))
        }
        "get-null" => {
            let (value, error, needed) = get(handle, level, 0, size.2);
            format!("{what} level={level} -> {value} {error} needed={needed}")
        }
        "get-nohandle" | "get-badhandle" => {
            let (value, error, needed) = get(if kind == "get-nohandle" { 0 } else { 0x1234 }, 2, 0, 0);
            format!("{what} -> {value} {error} needed={needed:x}")
        }
        _ => panic!("{what}"),
    }
}

#[test]
fn get_printer_answers_as_windows_does() {
    let mut lines = 0;
    for (wide_program, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        for line in WINDOWS.lines().filter(|line| line.starts_with("get-") || line.starts_with("  level")) {
            lines += 1;
            // The structure the "get-fits" line before it filled in: the
            // printer's names and attributes are OTW's own.
            if let Some(rest) = line.strip_prefix("  level ") {
                let windows = line.replace("Microsoft Print to PDF", NAME).replace("Microsoft Print To PDF", NAME).replace("attributes=240", &format!("attributes={ATTRIBUTES:x}"));
                assert_eq!(told(&mut m, rest[..1].parse().unwrap(), &rest[1..2] == "W"), windows);
                continue;
            }
            m.write_bytes_at(BUFFER, &[0xCC; 0x800]).unwrap();
            let level = line.split_once("level=").map_or(2, |(_, rest)| rest.split(' ').next().unwrap().parse().unwrap());
            assert_eq!(get_printer_line(&ctx, &mut m, line.split(' ').next().unwrap(), level, wide_program), line);
        }
    }
    assert_eq!(lines, 2 * 52);
}

/// Levels 6, 8 and 9 (the status; the DEVMODE) and the end of level 2:
/// the DEVMODE, no jobs.
#[test]
fn get_printer_tells_the_status_and_the_devmode() {
    for (wide_program, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        let ptr = if wide_program { 8 } else { 4 };
        assert_eq!(ask(&ctx, &mut m, "GetPrinterW", &[HANDLE.into(), 6, BUFFER, 0x800, NEEDED], wide_program), (1, BEFORE));
        assert_eq!((m.read_u32_at(BUFFER), m.read_u32_at(NEEDED)), (Some(0), Some(4)));
        for (level, at) in [(8, 0), (9, 0), (2, 7 * ptr)] {
            m.write_bytes_at(BUFFER, &[0xCC; 0x800]).unwrap();
            assert_eq!(ask(&ctx, &mut m, "GetPrinterW", &[HANDLE.into(), level, BUFFER, 0x800, NEEDED], wide_program), (1, BEFORE));
            let devmode = u64::from(m.read_u32_at(BUFFER + at).unwrap());
            assert_eq!(read_devmode(&mut m, devmode, true, Page { paper: 0, landscape: true }), Page::default(), "level {level}");
        }
        let numbers: Vec<u32> = (0..8).map(|i| m.read_u32_at(BUFFER + 13 * ptr + 4 * i).unwrap()).collect();
        assert_eq!(numbers, [ATTRIBUTES, 1, 0, 0, 0, 0, 0, 0]);
    }
}

#[test]
fn device_capabilities_answers_as_windows_does() {
    let mut lines = 0;
    for (wide_program, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        for line in WINDOWS.lines().filter(|line| line.starts_with("cap")) {
            lines += 1;
            let words: Vec<&str> = line.split(' ').collect();
            let wide = words[0] == "capW";
            let device = put_name(&mut m, NAME, wide);
            let name = if wide { "DeviceCapabilitiesW" } else { "DeviceCapabilitiesA" };
            let what: u64 = words[1].parse().unwrap();
            let (value, error) = ask(&ctx, &mut m, name, &[device, 0, what, 0, 0], wide_program);
            assert_eq!(value, words[3].parse::<i32>().unwrap(), "{line}");
            // (ERROR_NOT_SUPPORTED as the 64-bit DLL has it; the 32-bit
            // one leaves what its way to the driver left.)
            let unknown = matches!(what, 0 | 19..=21 | 23 | 24 | 36..);
            assert_eq!(error, if unknown { 50 } else { BEFORE }, "{line}");
        }
    }
    assert_eq!(lines, 2 * 44);
}

/// The lists, of OTW's own five papers, laid out as Windows lays them out;
/// nothing is written past them, and no other printer has any.
#[test]
fn device_capabilities_lists_the_papers() {
    for (wide_program, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        for wide in [true, false] {
            let name = if wide { "DeviceCapabilitiesW" } else { "DeviceCapabilitiesA" };
            let device = put_name(&mut m, NAME, wide);
            let mut list = |what: u64, bytes: usize| {
                m.write_bytes_at(BUFFER, &[0xCC; 0x800]).unwrap();
                let count = ask(&ctx, &mut m, name, &[device, 0, what, BUFFER, 0], wide_program).0;
                let written = m.read_bytes_at(BUFFER, count as usize * bytes + 1).unwrap();
                assert_eq!(written.last(), Some(&0xCC), "{what}");
                (count, written[..count as usize * bytes].to_vec())
            };
            let (count, papers) = list(2, 2);
            assert_eq!((count, papers), (5, vec![1, 0, 5, 0, 8, 0, 9, 0, 11, 0]));
            let longs = |bytes: Vec<u8>| bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<_>>();
            assert_eq!(longs(list(3, 8).1), [2159, 2794, 2159, 3556, 2970, 4200, 2100, 2970, 1480, 2100]);
            assert_eq!(longs(list(13, 8).1), [DPI, DPI]);
            let size = if wide { 128 } else { 64 };
            let mut names = |what: u64| {
                let bytes = list(what, size).1;
                let text = |c: &[u8]| if wide { String::from_utf16_lossy(&c.chunks(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(c).into_owned() };
                bytes.chunks(size).map(|c| text(c).trim_end_matches('\0').to_owned()).collect::<Vec<_>>()
            };
            assert_eq!(names(16), ["Letter", "Legal", "A3", "A4", "A5"]);
            assert_eq!(names(29), ["A4"]);
            // The extents: the width low, the height high, each on its own.
            let mut value = |device: u64, what: u64| ask(&ctx, &mut m, name, &[device, 0, what, 0, 0], wide_program);
            assert_eq!(value(device, 4).0, 2100 << 16 | 1480);
            assert_eq!(value(device, 5).0, 4200 << 16 | 2970);
            assert_eq!(value(device, 1).0, 0x12D03);
            assert_eq!(value(0, 2), (-1, 6));
            let other = put_name(&mut m, "HP", wide);
            assert_eq!(ask(&ctx, &mut m, name, &[other, 0, 2, 0, 0], wide_program), (-1, 1801));
        }
    }
}

/// GetJob: no job is ever there, said as Windows says it (#2643,
/// `prndlg2643.c`).
#[test]
fn a_job_that_is_not_there_is_answered_as_windows_does() {
    const LINES: &str = include_str!("../testdata/prndlg2643-windows.txt");
    // What the probe set the size to.
    const SIZE: u32 = 119;
    let lines: Vec<&str> = LINES.lines().filter_map(|line| line.strip_prefix("job ")).collect();
    assert_eq!(lines.len(), 13);
    for (wide_program, line) in [(false, &lines), (true, &lines)].into_iter().flat_map(|(x64, lines)| lines.iter().map(move |line| (x64, *line))) {
        let (what, answer) = line.split_once(": ").unwrap();
        let (ctx, mut m) = if wide_program { x64() } else { x86() };
        let printer = u64::from(HANDLE);
        let (handle, job, level, buffer) = match what {
            "null handle" => (0, 1, 1, BUFFER),
            "zero" => (printer, 0, 1, BUFFER),
            "null buffer" => (printer, 1, 1, 0),
            level => (printer, 1, level.split(' ').nth(1).unwrap().parse().unwrap(), BUFFER),
        };
        let name = if what.ends_with(" a") { "GetJobA" } else { "GetJobW" };
        m.write_u32_at(NEEDED, SIZE).unwrap();
        let (value, error) = ask(&ctx, &mut m, name, &[handle, job, level, buffer, 64, NEEDED], wide_program);
        assert_eq!(format!("{value} error={error} needed={}", m.read_u32_at(NEEDED).unwrap()), answer, "{what} x64={wide_program}");
    }
}

/// Every pointer of a 64-bit program is taken whole: above 4 GiB.
#[test]
fn the_pointers_are_taken_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    let (ctx, _) = x64();
    let mut m = High::new();
    let (needed, buffer) = (HEAP, HEAP + 0x1000);
    assert_eq!(ask(&ctx, &mut m, "GetPrinterW", &[HANDLE.into(), 5, buffer, 0x800, needed], true), (1, BEFORE));
    assert!(m.read_u32_at(needed).unwrap() > 0);
    let name = m.read_u64_at(buffer).unwrap();
    assert!(name > buffer && name < buffer + 0x800, "{name:#x}");
    assert_eq!(read_name(&mut m, name, true), NAME);
    let (papers, copy) = (HEAP + 0x2000, HEAP + 0x3000);
    m.write_u32_at(papers, 0).unwrap();
    let device: Vec<u8> = "OTW PDF\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(copy, &device).unwrap();
    assert_eq!(ask(&ctx, &mut m, "DeviceCapabilitiesW", &[copy, 0, 2, papers, 0], true).0, 5);
    assert_eq!(m.read_u32_at(papers), Some(5 << 16 | 1));
}
