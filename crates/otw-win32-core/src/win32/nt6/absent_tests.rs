//! `absent` against what Windows answered `fib2152.c` (`testdata/
//! fib2152-windows.txt`, Server 2025; Server 2022 the same): D3D12's
//! argument checks, ETW's sessions and logs, TDH and the process
//! snapshots.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{self, Sparse};

const WINDOWS: &str = include_str!("testdata/fib2152-windows.txt");

fn windows(bits: &str, section: &str, case: &str) -> &'static str {
    let prefix = format!("{bits} {section} {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"))
}

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

const LOG: u64 = 0x1000;
const TEXT: u64 = 0x2000;
const HANDLES: u64 = 0x3000;
const OUT: u64 = 0x3100;
const BUF: u64 = 0x4000;

#[test]
fn d3d12_create_device_checks_the_feature_level_and_has_no_adapter() {
    let (ctx, mut m) = testing::x64();
    m.write_u64_at(OUT, 0x5A5A).unwrap();
    for (case, level) in [("create-9_1", 0x9100), ("create-level-0", 0)] {
        let hr = call(&ctx, &mut m, "D3D12CreateDevice", &[0, level, BUF, OUT]);
        assert_eq!(format!("0x{hr:08x} dev untouched"), windows("x64", "d3d12", case), "{case}");
    }
    // No adapter has 11_0 (the runners' had: S_OK there).
    assert_eq!(call(&ctx, &mut m, "D3D12CreateDevice", &[0, 0xB000, BUF, OUT]), DXGI_ERROR_UNSUPPORTED);
    assert_eq!(m.read_u64_at(OUT), Some(0x5A5A), "the device out untouched");
}

#[test]
fn event_tracing_has_no_sessions_and_reads_no_logs() {
    for (bits, (ctx, mut m)) in [("x64", testing::x64()), ("x86", testing::x86())] {
        let wide = m.ptr_size() == 8;
        let (logger_at, mode_at) = if wide { (8, 0x1C) } else { (4, 0x14) };
        let log = |m: &mut Sparse, file: Option<&str>, logger: Option<&str>, mode: u32| {
            m.write_bytes(LOG as u32, &[0; 0x200]).unwrap();
            for (at, text, slot) in [(0, file, TEXT), (logger_at, logger, TEXT + 0x100)] {
                if let Some(text) = text {
                    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    m.write_bytes(slot as u32, &units).unwrap();
                    m.write_ptr_at(LOG + at, slot).unwrap();
                }
            }
            m.write_u32_at(LOG + mode_at, mode).unwrap();
        };
        let invalid = |h: u64| if h == u64::MAX { "invalid" } else { "valid" };
        // A missing log file (`open-missing-file: handle 0xffffffffffffffff
        // err 2`).
        log(&mut m, Some("C:\\no-such-2152.etl"), None, 0x1000_0000);
        let h = call(&ctx, &mut m, "OpenTraceW", &[LOG]);
        assert_eq!(h, u64::MAX, "{bits}");
        assert_eq!(field(windows(bits, "etw", "open-missing-file"), "err"), error(&ctx).to_string(), "{bits}");
        // A real-time session that is not there: a handle, then
        // ERROR_WMI_INSTANCE_NOT_FOUND, closed once.
        log(&mut m, None, Some("NoSuchSession2152"), 0x1000_0100);
        let h = call(&ctx, &mut m, "OpenTraceW", &[LOG]);
        assert_eq!(format!("handle {} err {}", invalid(h), error(&ctx)), windows(bits, "etw", "open-missing-session"), "{bits}");
        m.write_u64_at(HANDLES, h).unwrap();
        let status = call(&ctx, &mut m, "ProcessTrace", &[HANDLES, 1, 0, 0]);
        assert_eq!(format!("{status} err {}", error(&ctx)), windows(bits, "etw", "process-missing-session"), "{bits}");
        assert_eq!(call(&ctx, &mut m, "CloseTrace", &[h]).to_string(), windows(bits, "etw", "close-missing-session"));
        assert_eq!(call(&ctx, &mut m, "CloseTrace", &[h]).to_string(), windows(bits, "etw", "close-again"));
        // Neither name; no structure.
        log(&mut m, None, None, 0);
        let h = call(&ctx, &mut m, "OpenTraceW", &[LOG]);
        assert_eq!(format!("handle {} err {}", invalid(h), error(&ctx)), windows(bits, "etw", "open-no-name"), "{bits}");
        let h = call(&ctx, &mut m, "OpenTraceW", &[0]);
        assert_eq!(format!("handle {} err {}", invalid(h), error(&ctx)), windows(bits, "etw", "open-null"), "{bits}");
        // ProcessTrace and CloseTrace of handles OpenTrace did not give.
        m.write_u64_at(HANDLES, u64::MAX).unwrap();
        assert_eq!(field(windows(bits, "etw", "process-invalid"), ""), call(&ctx, &mut m, "ProcessTrace", &[HANDLES, 1, 0, 0]).to_string());
        m.write_u64_at(HANDLES, 0x1234).unwrap();
        assert_eq!(call(&ctx, &mut m, "ProcessTrace", &[HANDLES, 1, 0, 0]).to_string(), windows(bits, "etw", "process-bogus"));
        assert_eq!(call(&ctx, &mut m, "ProcessTrace", &[HANDLES, 0, 0, 0]).to_string(), windows(bits, "etw", "process-count-0"));
        assert_eq!(call(&ctx, &mut m, "ProcessTrace", &[0, 1, 0, 0]).to_string(), windows(bits, "etw", "process-null"));
        for (case, h) in [("close-invalid", u64::MAX), ("close-bogus", 0x1234), ("close-zero", 0)] {
            assert_eq!(call(&ctx, &mut m, "CloseTrace", &[h]).to_string(), windows(bits, "etw", case), "{bits} {case}");
        }
    }
}

/// The value after `name ` in a line (`""`: its first word).
fn field<'a>(line: &'a str, name: &str) -> &'a str {
    if name.is_empty() {
        return line.split(' ').next().unwrap();
    }
    let at = line.find(&format!("{name} ")).unwrap_or_else(|| panic!("no {name} in {line}")) + name.len() + 1;
    line[at..].split(' ').next().unwrap()
}

#[test]
fn tdh_knows_no_providers_events() {
    let (ctx, mut m) = testing::x64();
    const EVENT: u64 = 0x5000;
    const SIZE: u64 = 0x5800;
    m.write_bytes(EVENT as u32, &[0; 0x70]).unwrap();
    let tdh = |m: &mut Sparse, event: u64, count: u64, buffer: u64, size: Option<u32>| {
        let size_at = match size {
            Some(size) => {
                m.write_u32_at(SIZE, size).unwrap();
                SIZE
            }
            None => 0,
        };
        let status = call(&ctx, m, "TdhGetEventInformation", &[event, count, 0, buffer, size_at]);
        match size {
            Some(_) => format!("{status} size {:#x}", m.read_u32_at(SIZE).unwrap()),
            None => status.to_string(),
        }
    };
    assert_eq!(tdh(&mut m, EVENT, 0, 0, Some(0x1234)), windows("x64", "tdh", "zero-record-size"));
    assert_eq!(tdh(&mut m, EVENT, 0, BUF, Some(0x100)), windows("x64", "tdh", "zero-record-buffer"));
    assert_eq!(tdh(&mut m, 0, 0, 0, Some(0x1234)), windows("x64", "tdh", "null-record"));
    assert_eq!(tdh(&mut m, EVENT, 0, 0, None), windows("x64", "tdh", "null-size"));
    // A provider of no manifest OTW has, asked with no buffer and size 0.
    m.write_bytes(EVENT as u32 + 0x18, &[0x42; 16]).unwrap();
    assert_eq!(tdh(&mut m, EVENT, 0, 0, Some(0)), windows("x64", "tdh", "bogus-provider"));
    assert_eq!(tdh(&mut m, EVENT, 1, 0, None).split(' ').next(), Some(windows("x64", "tdh", "context-count-1-null")));
}

#[test]
fn a_process_snapshot_of_nothing_is_walked_as_on_windows() {
    let (ctx, mut m) = testing::x64();
    const SNAP: u64 = 0x6000;
    const MARKER: u64 = 0x6008;
    let capture = call(&ctx, &mut m, "PssCaptureSnapshot", &[u64::MAX, 0, 0, SNAP]);
    let snap = m.read_u64_at(SNAP).unwrap();
    assert_eq!(format!("{capture} snap {}", if snap != 0 { "set" } else { "null" }), windows("x64", "pss", "capture-none"));
    let made = call(&ctx, &mut m, "PssWalkMarkerCreate", &[0, MARKER]);
    let marker = m.read_u64_at(MARKER).unwrap();
    assert_eq!(format!("{made} marker {}", if marker != 0 { "set" } else { "null" }), windows("x64", "pss", "marker-create"));
    for (case, class) in [("walk-threads-none", 3), ("walk-handles-none", 2), ("walk-va-none", 1), ("walk-aux-none", 0), ("walk-class-9", 9)] {
        assert_eq!(call(&ctx, &mut m, "PssWalkSnapshot", &[snap, class, marker, BUF, 1024]).to_string(), windows("x64", "pss", case), "{case}");
    }
    // A buffer of the entry's size: nothing captured, not found; a bigger
    // one is no entry's either.
    for (case, class) in [("walk-threads-none-exact", 3), ("walk-handles-none-exact", 2), ("walk-va-none-exact", 1), ("walk-aux-none-exact", 0)] {
        let size = u64::from(entry_size(class, true));
        assert_eq!(call(&ctx, &mut m, "PssWalkSnapshot", &[snap, u64::from(class), marker, BUF, size]).to_string(), windows("x64", "pss", case), "{case}");
    }
    let bigger = u64::from(entry_size(3, true)) + 8;
    assert_eq!(call(&ctx, &mut m, "PssWalkSnapshot", &[snap, 3, marker, BUF, bigger]).to_string(), windows("x64", "pss", "walk-threads-none-bigger"));
    assert_eq!(call(&ctx, &mut m, "PssFreeSnapshot", &[u64::MAX, snap]).to_string(), windows("x64", "pss", "free"));
    assert_eq!(call(&ctx, &mut m, "PssWalkMarkerFree", &[marker]).to_string(), windows("x64", "pss", "marker-free"));
    // A handle that is no process: no snapshot ("capture-bogus-process: 6
    // snap null").
    m.write_u64_at(SNAP, 0).unwrap();
    let capture = call(&ctx, &mut m, "PssCaptureSnapshot", &[0x1230, 0, 0, SNAP]);
    let snap = m.read_u64_at(SNAP).unwrap();
    assert_eq!(format!("{capture} snap {}", if snap != 0 { "set" } else { "null" }), windows("x64", "pss", "capture-bogus-process"));
}

#[test]
fn a_walks_entries_are_windows_sizes() {
    for bits in ["x64", "x86"] {
        let wide = bits == "x64";
        let line = windows(bits, "pss", "sizes");
        for (name, class) in [("aux", 0), ("va", 1), ("handle", 2), ("thread", 3)] {
            assert_eq!(format!("{:#x}", entry_size(class, wide)), field(line, name), "{bits} {name}");
        }
    }
}

#[test]
fn a_sessions_name_without_real_time_and_many_handles_are_refused() {
    let (ctx, mut m) = testing::x64();
    m.write_bytes(LOG as u32, &[0; 0x200]).unwrap();
    let units: Vec<u8> = "NoSuchSession2152\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(TEXT as u32, &units).unwrap();
    m.write_u64_at(LOG + 8, TEXT).unwrap();
    m.write_u32_at(LOG + 0x1C, 0x1000_0000).unwrap();
    let h = call(&ctx, &mut m, "OpenTraceW", &[LOG]);
    assert_eq!(format!("handle {} err {}", if h == u64::MAX { "invalid" } else { "valid" }, error(&ctx)), windows("x64", "etw", "open-session-not-real-time"));
    m.write_bytes(HANDLES as u32, &[0x12; 65 * 8]).unwrap();
    assert_eq!(call(&ctx, &mut m, "ProcessTrace", &[HANDLES, 65, 0, 0]).to_string(), windows("x64", "etw", "process-count-65"));
}
