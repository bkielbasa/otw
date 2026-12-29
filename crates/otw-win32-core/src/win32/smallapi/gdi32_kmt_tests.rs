//! The adapter by its LUID, what it says of itself and the process's GPU
//! scheduling class against Windows' answers to `kmt2696.c`
//! (testdata/kmt2696-windows.txt), as a 32-bit and a 64-bit program call
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, put, Sparse};
use super::{info, RENDER_MODEL};
use crate::win32::{gpu, nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const GDI: &str = "GDI32.dll";
const OPEN: u32 = 0x2000;
const CLOSE: u32 = 0x2100;
const QUERY: u32 = 0x2200;
const DATA: u32 = 0x3000;
const FILLED: u32 = 0x5555_5555;
const WINDOWS: &str = include_str!("testdata/kmt2696-windows.txt");
/// The shared memory of the runner the kept lines are of.
const RUNNERS_SHARED: u64 = 0x1_FFD5_F800;

/// What `kmt2696.c` printed after `case: `.
fn windows(case: &str) -> &'static str {
    let prefix = format!("{case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

/// D3DKMTOpenAdapterFromLuid with the out filled with 0x55: the status
/// and the handle.
fn open(ctx: &ApiContext, m: &mut Sparse, luid: u64) -> (u32, u32) {
    m.write_bytes(OPEN, &[0x55; 16]).unwrap();
    m.write_bytes(OPEN, &luid.to_le_bytes()).unwrap();
    let status = api(ctx, m, GDI, "D3DKMTOpenAdapterFromLuid", &[OPEN]);
    assert_eq!(m.read_bytes(OPEN + 12, 4).unwrap(), [0x55; 4], "nothing past the handle");
    assert_eq!(m.read_bytes(OPEN, 8).unwrap(), luid.to_le_bytes(), "the LUID stays");
    (status, m.read_u32(OPEN + 8).unwrap())
}

fn opened(status: u32, handle: u32) -> String {
    format!("{status:08x} handle={}", if handle == FILLED { "untouched" } else if handle == 0 { "zero" } else { "set" })
}

fn close(ctx: &ApiContext, m: &mut Sparse, handle: u32) -> String {
    m.write_bytes(CLOSE, &handle.to_le_bytes()).unwrap();
    format!("{:08x}", api(ctx, m, GDI, "D3DKMTCloseAdapter", &[CLOSE]))
}

/// D3DKMTQueryAdapterInfo with its structure laid out for the program.
fn query(ctx: &ApiContext, m: &mut Sparse, handle: u32, kind: u32, data: u32, size: u32) -> String {
    m.write_bytes(QUERY, &[0; 24]).unwrap();
    for (at, value) in [(0, handle), (4, kind), (8, data), (8 + m.1, size)] {
        m.write_bytes(QUERY + at, &value.to_le_bytes()).unwrap();
    }
    format!("{:08x}", api(ctx, m, GDI, "D3DKMTQueryAdapterInfo", &[QUERY]))
}

#[test]
fn an_adapter_is_opened_by_the_luid_dxgi_gives_it() {
    assert_eq!(windows("open adapters"), gpu::ADAPTERS.to_string());
    for (ctx, mut m) in both() {
        for index in 0..gpu::ADAPTERS {
            let of = |case: &str| windows(&format!("open adapter{index}{case}"));
            let luid = gpu::adapter_luid(index);
            let (status, first) = open(&ctx, &mut m, luid);
            assert_eq!(format!("{} same-luid=1", opened(status, first)), of(""));
            let (status, second) = open(&ctx, &mut m, luid);
            assert_eq!(format!("{status:08x} same-handle={}", u32::from(first == second)), of(" again"));
            assert_eq!(close(&ctx, &mut m, second), of(" close second"));
            assert_eq!(close(&ctx, &mut m, first), of(" close"));
            assert_eq!(close(&ctx, &mut m, first), of(" close twice"));
        }
        for (case, luid) in [("nobody", 0x1234_1234_5678), ("zero", 0), ("other high part", gpu::DISPLAY_LUID + (1 << 32))] {
            let (status, handle) = open(&ctx, &mut m, luid);
            assert_eq!(opened(status, handle), windows(&format!("open {case}")));
        }
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, "D3DKMTOpenAdapterFromLuid", &[0])), windows("open null"));
        assert!(ctx.shared.borrow().gdi.more.adapters.is_empty(), "a refused open leaves no handle");
    }
}

#[test]
fn the_displays_adapter_has_one_luid_whoever_names_it() {
    // (D3DKMTOpenAdapterFromGdiDisplayName gave one of its own, which no
    // other function knew.)
    assert_eq!(windows("open by name"), "00000000 adapter=0");
    for (ctx, mut m) in both() {
        put(&mut m, OPEN, r"\\.\DISPLAY1", true);
        assert_eq!(api(&ctx, &mut m, GDI, "D3DKMTOpenAdapterFromGdiDisplayName", &[OPEN]), 0);
        let luid = u64::from_le_bytes(m.read_bytes(OPEN + 68, 8).unwrap().try_into().unwrap());
        assert_eq!(gpu::adapter_of(luid), Some(0));
        let named = m.read_u32(OPEN + 64).unwrap();
        // The handle is one the queries take.
        assert_eq!(query(&ctx, &mut m, named, super::ADAPTERTYPE, DATA, 4), "00000000");
        assert_eq!(m.read_u32(DATA), Some(super::DISPLAY_TYPE));
    }
}

/// The words after `key` in a `type` line.
fn words(line: &str, key: &str) -> Vec<u32> {
    let rest = line.split_once(key).unwrap().1;
    let list = rest.split_once("words=").unwrap().1.split(' ').next().unwrap();
    list.split(',').map(|word| u32::from_str_radix(word, 16).unwrap()).collect()
}

#[test]
fn each_type_answers_what_windows_did_at_its_own_size_only() {
    let mut served = 0;
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("type adapter")) {
        let (index, rest) = line.split_once(' ').unwrap();
        let (kind, answer) = rest.split_once(": ").unwrap();
        let (index, kind): (u32, u32) = (index.parse().unwrap(), kind.parse().unwrap());
        let of = |given: &[u8]| info(index, kind, given, RUNNERS_SHARED);
        let taken: Vec<usize> = (0..=1024).filter(|&size| of(&vec![0; size]).is_some()).collect();
        if answer.contains(" none ") {
            assert!(taken.is_empty(), "{line}");
            continue;
        }
        served += 1;
        let size: usize = answer.split_once("first=").unwrap().1.split(' ').next().unwrap().parse().unwrap();
        assert_eq!(taken, [size], "{line}");
        let given: Vec<u32> = of(&vec![0; size]).unwrap().chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let mut expected = words(answer, "zeroed:");
        // (The render driver's model is its Windows' own.)
        if kind == super::DRIVERVERSION_RENDER || (kind == super::DRIVERVERSION && index == 1) {
            assert_eq!(expected, [3200], "{line}");
            expected = vec![RENDER_MODEL];
        }
        assert_eq!(given, expected, "{line}");
        // A buffer of 0x55 is overwritten whole, or (a physical adapter
        // there is not asked for) refused.
        let filled = answer.split_once("filled: ").unwrap().1;
        assert_eq!(of(&vec![0x55; size]).is_some(), filled.starts_with("00000000"), "{line}");
    }
    assert_eq!(served, 18);
}

#[test]
fn a_query_is_refused_with_nothing_written_unless_all_of_it_is_right() {
    for (ctx, mut m) in both() {
        let (_, handle) = open(&ctx, &mut m, gpu::DISPLAY_LUID);
        for size in [0, 1, 3, 4, 5, 8, 64] {
            m.write_bytes(DATA, &[0x55; 64]).unwrap();
            let status = query(&ctx, &mut m, handle, 70, DATA, size);
            let word = m.read_u32(DATA).unwrap();
            assert_eq!(format!("{status} word={word:08x}"), windows(&format!("query adapter0 type70 size{size}")));
            assert_eq!(m.read_bytes(DATA + 4, 60).unwrap(), [0x55; 60]);
        }
        assert_eq!(query(&ctx, &mut m, handle, 70, DATA, u32::MAX), "c000000d");
        assert_eq!(query(&ctx, &mut m, handle, 70, 0, 4), windows("query adapter0 type70 no data"));
        assert_eq!(query(&ctx, &mut m, handle, 70, 0, 0), windows("query adapter0 type70 no data no size"));
        assert_eq!(query(&ctx, &mut m, handle, 0xFFFF, DATA, 4), windows("query adapter0 type65535"));
        assert_eq!(query(&ctx, &mut m, handle, u32::MAX, DATA, 4), windows("query adapter0 type-1"));
        assert_eq!(query(&ctx, &mut m, 0, 15, DATA, 4), windows("query no adapter"));
        assert_eq!(query(&ctx, &mut m, 0x1234_5678, 15, DATA, 4), windows("query unknown adapter"));
        assert_eq!(query(&ctx, &mut m, 0, 0xFFFF, DATA, 4), windows("query no adapter type65535"));
        assert_eq!(query(&ctx, &mut m, 0, 15, 0, 0), windows("query no adapter no data"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, "D3DKMTQueryAdapterInfo", &[0])), windows("query null"));
        close(&ctx, &mut m, handle);
        assert_eq!(query(&ctx, &mut m, handle, 15, DATA, 4), windows("query adapter0 closed"));
    }
}

#[test]
fn a_type_windows_serves_and_otw_does_not_is_refused_not_left_empty() {
    // The driver's private data, its file, the adapter's GUID, the mode
    // list, the display's PnP key, the block lists.
    for kind in [0, 1, 4, 10, 41, 50, 51] {
        assert!((0..=1024).all(|size| info(0, kind, &vec![0; size], RUNNERS_SHARED).is_none()), "{kind}");
    }
}

#[test]
fn the_scheduling_class_is_a_process_handles_and_known() {
    const SET: &str = "D3DKMTSetProcessSchedulingPriorityClass";
    for (ctx, mut m) in both() {
        for (case, class) in [("0", 0), ("1", 1), ("2", 2), ("3", 3), ("4", 4), ("5", 5), ("6", 6), ("-1", u32::MAX)] {
            let status = format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[u32::MAX, class]));
            assert_eq!(status, windows(&format!("class as started set{case}")).split(' ').next().unwrap(), "{case}");
        }
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[0, 2])), windows("class no process"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[0x1_2344, 2])), windows("class unknown process"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[0, 6])), windows("class no process set6"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[u32::MAX - 1, 2])), windows("class a thread"));
        let pid = api(&ctx, &mut m, "KERNEL32.dll", "GetCurrentProcessId", &[]);
        for (case, access) in [("limited", 0x1000), ("set-information", 0x200)] {
            let process = api(&ctx, &mut m, "KERNEL32.dll", "OpenProcess", &[access, 0, pid]);
            assert_ne!(process, 0, "{case}");
            assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, SET, &[process, 2])), windows(&format!("class {case} handle")));
        }
    }
}

#[test]
fn a_64_bit_programs_structures_above_4_gib_are_taken_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let run = |m: &mut High, name: &str, at: u64| {
        crate::win32::x64::as_call(&ctx, &[at], || super::call(&ctx, m, name, &[at as u32])).unwrap()
    };
    // The structure's low half is 0: no NULL.
    m.write_u64_at(HEAP, gpu::DISPLAY_LUID).unwrap();
    assert_eq!(run(&mut m, "D3DKMTOpenAdapterFromLuid", HEAP), 0);
    let handle = m.read_u32_at(HEAP + 8).unwrap();
    let (at, data) = (HEAP + 0x100, HEAP + 0x200);
    m.write_u32_at(at, handle).unwrap();
    m.write_u32_at(at + 4, 15).unwrap();
    m.write_u64_at(at + 8, data).unwrap();
    m.write_u32_at(at + 16, 4).unwrap();
    m.write_u32_at(data, FILLED).unwrap();
    assert_eq!(run(&mut m, "D3DKMTQueryAdapterInfo", at), 0);
    assert_eq!(m.read_u32_at(data), Some(0x10A));
}
