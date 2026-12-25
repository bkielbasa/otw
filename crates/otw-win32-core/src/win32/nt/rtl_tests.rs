//! Tests of the run-time library's bitmaps, interlocked lists and Win32
//! errors of statuses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

#[test]
fn rtl_bitmaps_find_clear_runs_and_set_them() {
    use super::call;
    // wpfgfx's handle tables: RtlInitializeBitMap over a buffer, then
    // RtlFindClearBitsAndSet for free slots, RtlClearBits to free (#58).
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (header, buffer) = (0x5000u64, 0x6000u64);
    memory.write_bytes(buffer as u32, &[0; 8]).unwrap();
    let c = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, a: &[u64]| call(&ctx, memory, name, a).unwrap().wide.unwrap();
    c(&mut memory, "RtlInitializeBitMap", &[header, buffer, 64]);
    assert_eq!(memory.read_u32(header as u32), Some(64));
    assert_eq!(memory.read_u64(header as u32 + 8), Some(buffer));
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 3, 0]), 0);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 2, 0]), 3);
    assert_eq!(memory.read_bytes(buffer as u32, 1), Some(vec![0x1F]));
    c(&mut memory, "RtlClearBits", &[header, 1, 1]);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), 1, "the freed slot");
    assert_eq!(c(&mut memory, "RtlFindClearBits", &[header, 4, 62]), 5, "from the hint, then from the start");
    assert_eq!(c(&mut memory, "RtlNumberOfSetBits", &[header]), 5);
    assert_eq!(c(&mut memory, "RtlAreBitsSet", &[header, 0, 5]), 1);
    assert_eq!(c(&mut memory, "RtlAreBitsClear", &[header, 5, 59]), 1);
    c(&mut memory, "RtlSetBits", &[header, 5, 59]);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), u32::MAX as u64, "full");
}

#[test]
fn rtl_slist_names_are_the_kernel32_functions() {
    use super::call;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (head, entry) = (0x5000u64, 0x6010u64);
    memory.write_bytes(head as u32, &[0; 16]).unwrap();
    call(&ctx, &mut memory, "RtlInterlockedPushEntrySList", &[head, entry]).unwrap();
    assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(1));
    assert_eq!(call(&ctx, &mut memory, "RtlInterlockedFlushSList", &[head]).unwrap().wide, Some(entry));
    assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(0));
}

/// libuv's pipe read in VS Code's agent host (#2131): its zero-byte read's
/// completion says STATUS_PIPE_BROKEN once the child exits, and libuv
/// takes the Win32 error from RtlNtStatusToDosError: ERROR_BROKEN_PIPE is
/// its end of file, anything else an error (317 was `read UNKNOWN`). A
/// read that failed at once is kept as NTSTATUS_FROM_WIN32 and turned
/// back the same way. As measured (`pipe2131.c status`, Server 2025 and
/// 2022).
#[test]
fn rtl_nt_status_to_dos_error_gives_a_broken_pipe_and_win32_statuses_back() {
    use super::call;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let to_dos = |memory: &mut crate::win32::nt6::testing::Sparse, status: u64| call(&ctx, memory, "RtlNtStatusToDosError", &[status]).unwrap().wide.unwrap();
    // STATUS_PIPE_BROKEN, STATUS_PIPE_DISCONNECTED, STATUS_PIPE_CLOSING,
    // STATUS_PIPE_EMPTY, STATUS_CANCELLED, STATUS_END_OF_FILE,
    // STATUS_CONNECTION_RESET, STATUS_CONNECTION_REFUSED.
    for (status, error) in [(0xC000_014B, 109), (0xC000_00B0, 233), (0xC000_00B1, 232), (0xC000_00D9, 232), (0xC000_0120, 995), (0xC000_0011, 38), (0xC000_020D, 64), (0xC000_0236, 1225)] {
        assert_eq!(to_dos(&mut memory, status), error, "{status:#x}");
    }
    // FACILITY_NTWIN32 (and 0xC001xxxx): the low word, either severity
    // bit; informational or success ones are not mapped.
    for (status, error) in [(0xC007_006D, 109), (0x8007_006D, 109), (0xC007_03E3, 995), (0xC007_2746, 10054), (0xC007_FFFF, 65535), (0xC001_006D, 109), (0x4007_006D, 317), (0x0007_006D, 317), (0xC008_006D, 317)] {
        assert_eq!(to_dos(&mut memory, status), error, "{status:#x}");
    }
    // A status with the customer bit is its own answer.
    assert_eq!(to_dos(&mut memory, 0xE007_006D), 0xE007_006D);
    assert_eq!(to_dos(&mut memory, 0), 0);
    assert_eq!(to_dos(&mut memory, 0x0000_0103), 997, "STATUS_PENDING");
    assert_eq!(to_dos(&mut memory, 0xC000_07FF), 317, "none in Windows' table");
}

/// Every line of the measured table is what dos_error gives, and the
/// statuses OTW mapped before the table (LsaNtStatusToWinError's,
/// `api1852.c`, #1852) are in it unchanged.
#[test]
fn dos_error_is_windows_table_line_for_line() {
    let table = include_str!("status-dos-windows.txt");
    let mut count = 0;
    for line in table.lines() {
        let (from, to) = line.strip_prefix("status ").and_then(|rest| rest.split_once(" -> ")).expect(line);
        let (status, error) = (u32::from_str_radix(from, 16).unwrap(), to.parse::<u32>().unwrap());
        assert_eq!(super::dos_error(status), error, "{line}");
        count += 1;
    }
    assert_eq!(count, 1169);
    for (status, error) in [(0xC000_0034, 2), (0xC000_0022, 5), (0xC000_0005, 998), (0x0000_0107, 1301), (0xC000_0135, 126), (0x8000_0005, 234)] {
        assert_eq!(super::dos_error(status), error, "{status:#x}");
    }
}
