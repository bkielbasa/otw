//! ReadFileEx and WriteFileEx of a 64-bit program whose buffers and
//! OVERLAPPEDs are above 4 GiB (#1979, #1963): the data, the OVERLAPPED's
//! Internal and InternalHigh, and the OVERLAPPED the routine is handed are
//! at their whole addresses, and nothing of the calls is written in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const PATH: u32 = 0x6500;
const ROUTINE: u64 = 0x0040_1100;
const HEAP: u64 = 0x7_0000_0000;
const TEXT: u64 = HEAP + 0x100;
const BUF: u64 = HEAP + 0x200;
const OV: u64 = HEAP + 0x400;

fn call(ctx: &ApiContext, m: &mut Noting, name: &str, args: &[u64]) -> u64 {
    let import = crate::win32::ImportName::ByName(name.into());
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn settle(ctx: &ApiContext, m: &mut Noting) {
    for _ in 0..5 {
        crate::win32::ipc::poll(ctx, m);
        crate::win32::io_routines::look(ctx, m);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The low 64 KiB as it is now: what was written, and its bytes.
fn low(m: &mut Noting) -> Vec<(u32, u8)> {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.memory.0.contains_key(a)).collect();
    written.into_iter().map(|a| (a, m.read_bytes(a, 1).unwrap()[0])).collect()
}

/// An OVERLAPPED at `OV`, its offset `offset`, no event.
fn overlapped(m: &mut Noting, offset: u32) {
    m.write_bytes_at(OV, &[0; 32]).unwrap();
    m.write_u32_at(OV + 16, offset).unwrap();
}

/// The routine calls made since the last look: (error, bytes, OVERLAPPED).
fn routines(m: &mut Noting) -> Vec<(u64, u64, u64)> {
    std::mem::take(&mut m.calls)
        .into_iter()
        .map(|(routine, args)| {
            assert_eq!(u64::from(routine), ROUTINE);
            (args[0], args[1], args[2])
        })
        .collect()
}

#[test]
fn read_and_write_file_ex_above_4_gib_hand_the_routine_its_whole_overlapped() {
    let _drive = crate::win32::crt::TestDir::drive("apc1979h");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Noting::new(true);
    m.write_bytes(PATH, b"C:\\apc1979.txt\0").unwrap();
    // CREATE_ALWAYS, FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE.
    let file = call(&ctx, &mut m, "CreateFileA", &[u64::from(PATH), 0xC000_0000, 0, 0, 2, 0x4400_0000, 0]);
    assert_ne!(file as u32, u32::MAX);
    let before = low(&mut m);

    m.write_bytes_at(TEXT, b"hello").unwrap();
    overlapped(&mut m, 0);
    assert_eq!(call(&ctx, &mut m, "WriteFileEx", &[file, TEXT, 5, OV, ROUTINE]), 1);
    settle(&ctx, &mut m);
    assert_eq!(call(&ctx, &mut m, "SleepEx", &[100, 1]) as u32, 0xC0, "WAIT_IO_COMPLETION");
    assert_eq!(routines(&mut m), [(0, 5, OV)], "the write's routine, its OVERLAPPED whole");
    assert_eq!((m.read_u64_at(OV), m.read_u64_at(OV + 8)), (Some(0), Some(5)), "Internal, InternalHigh");

    overlapped(&mut m, 1);
    assert_eq!(call(&ctx, &mut m, "ReadFileEx", &[file, BUF, 64, OV, ROUTINE]), 1);
    settle(&ctx, &mut m);
    assert_eq!(call(&ctx, &mut m, "SleepEx", &[100, 1]) as u32, 0xC0);
    assert_eq!(routines(&mut m), [(0, 4, OV)], "the read's routine");
    assert_eq!(m.read_bytes_at(BUF, 4).unwrap(), b"ello", "read into the buffer above 4 GiB");
    assert_eq!(m.read_u64_at(OV + 8), Some(4));

    call(&ctx, &mut m, "CloseHandle", &[file]);
    assert_eq!(low(&mut m), before,"nothing of the calls in the low 64 KiB");
}
