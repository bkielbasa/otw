//! The handle functions on a window station's and a desktop's handle
//! against Windows' answers to `gui2261b.c`'s `handles` parts
//! (testdata/gui2261b-windows.txt), as a 32-bit and a 64-bit program
//! call them (#2338, #2261).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gui2261b_lines::{both, c_hex, sys, windows, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const U32: &str = "USER32.dll";
const OUT: u64 = 0x3000;
const NAME: u64 = 0x4000;
const BUFFER: u64 = 0x5000;

/// A process of its own (the registry of stations is one for all).
fn processes() -> [(ApiContext, Sparse); 2] {
    let made = both();
    for (ctx, _) in &made {
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
    }
    made
}

/// GetHandleInformation as the probe prints it.
fn information(ctx: &ApiContext, m: &mut Sparse, handle: u64) -> String {
    let _ = m.write_u32(OUT as u32, 0xDEAD_BEEF);
    let (ok, error) = sys(ctx, m, K32, "GetHandleInformation", &[handle, OUT]);
    format!("ok={ok} flags={} err={error}", c_hex(m.read_u32(OUT as u32).unwrap()))
}

/// A call that answers TRUE or FALSE, as the probe prints it.
fn truth(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> String {
    let (ok, error) = sys(ctx, m, dll, name, args);
    format!("ok={ok} err={error}")
}

fn put(m: &mut Sparse, text: &str) -> u64 {
    let _ = m.write_bytes(NAME as u32, &text.bytes().chain([0]).collect::<Vec<u8>>());
    NAME
}

/// The text of the UNICODE_STRING NtQueryObject wrote at BUFFER.
fn counted(m: &mut Sparse) -> String {
    let length = (m.read_u32(BUFFER as u32).unwrap() & 0xFFFF) as usize;
    let at = m.read_u32(BUFFER as u32 + if m.1 == 8 { 8 } else { 4 }).unwrap();
    let bytes = m.read_bytes(at, length).unwrap();
    String::from_utf16_lossy(&bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<u16>>())
}

/// #2338: GetHandleInformation of the process's window station answers,
/// and of the handle once closed fails; nothing ends the program.
#[test]
fn the_process_stations_handle_answers_and_stays() {
    for (ctx, mut m) in processes() {
        let station = sys(&ctx, &mut m, U32, "GetProcessWindowStation", &[]).0;
        assert_ne!(station, 0);
        assert_eq!(information(&ctx, &mut m, station), windows("handles process station GetHandleInformation"));
        let (kind, error) = sys(&ctx, &mut m, K32, "GetFileType", &[station]);
        assert_eq!(format!("{kind} err={error}"), windows("handles process station GetFileType"));
        // HANDLE_FLAG_INHERIT on: the flag, and OBJ_INHERIT.
        assert_eq!(sys(&ctx, &mut m, K32, "SetHandleInformation", &[station, 1, 1]), (1, 0));
        assert_eq!(information(&ctx, &mut m, station), windows("handles process station, inherit on GetHandleInformation"));
        let (status, _) = sys(&ctx, &mut m, "ntdll.dll", "NtQueryObject", &[station, 0, BUFFER, 56, OUT]);
        let basic = format!("status={status} len={:#x} attributes={} access={:#x}", m.read_u32(OUT as u32).unwrap(), c_hex(m.read_u32(BUFFER as u32).unwrap()), m.read_u32(BUFFER as u32 + 4).unwrap());
        assert_eq!(basic, windows("handles process station, inherit on NtQueryObject basic"));
        // It is in use: neither close closes it.
        assert_eq!(truth(&ctx, &mut m, U32, "CloseWindowStation", &[station]), windows("handles process station CloseWindowStation"));
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[station]), windows("handles process station CloseHandle"));
        assert_eq!(information(&ctx, &mut m, station), windows("handles process station, after the closes GetHandleInformation"));
        assert_eq!(sys(&ctx, &mut m, U32, "GetProcessWindowStation", &[]).0, station);
    }
}

#[test]
fn nt_query_object_names_a_station_and_a_desktop() {
    for (ctx, mut m) in processes() {
        let station = sys(&ctx, &mut m, U32, "GetProcessWindowStation", &[]).0;
        let desktop = sys(&ctx, &mut m, U32, "GetThreadDesktop", &[0]).0;
        assert_ne!(desktop, 0);
        // (OTW's session is 1, the runner's was 2.)
        let name = |m: &mut Sparse, handle: u64, class: u64| {
            let (status, _) = sys(&ctx, m, "ntdll.dll", "NtQueryObject", &[handle, class, BUFFER, 512, OUT]);
            format!("status={status} text={}", counted(m))
        };
        let station_name = windows("handles process station NtQueryObject name").split_once("text=").unwrap().1.replace("Sessions\\2", "Sessions\\1");
        assert_eq!(name(&mut m, station, 1), format!("status=0 text={station_name}"));
        assert_eq!(name(&mut m, station, 2), windows("handles process station NtQueryObject type"));
        let desktop_name = windows("handles thread desktop NtQueryObject name").split_once("text=").unwrap().1;
        assert_eq!(name(&mut m, desktop, 1), format!("status=0 text={desktop_name}"));
        assert_eq!(name(&mut m, desktop, 2), windows("handles thread desktop NtQueryObject type"));
        // Too small a buffer: the status, and the length needed given.
        let _ = m.write_u32(OUT as u32, 0);
        let (status, _) = sys(&ctx, &mut m, "ntdll.dll", "NtQueryObject", &[station, 1, BUFFER, 4, OUT]);
        let given = u32::from(m.read_u32(OUT as u32).unwrap() > 4);
        assert_eq!(format!("status={status:#x} len_given={given}"), windows("handles process station NtQueryObject name in 4 bytes"));
        // The thread's desktop stays open too.
        assert_eq!(truth(&ctx, &mut m, U32, "CloseDesktop", &[desktop]), windows("handles thread desktop CloseDesktop"));
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[desktop]), windows("handles thread desktop CloseHandle"));
        assert_eq!(information(&ctx, &mut m, desktop), windows("handles thread desktop, after the closes GetHandleInformation"));
    }
}

#[test]
fn a_made_stations_handle_is_closed_by_either_close_unless_protected() {
    for (ctx, mut m) in processes() {
        let width = m.1;
        let name = put(&mut m, &format!("gui2261b_station_{width}"));
        let station = sys(&ctx, &mut m, U32, "CreateWindowStationA", &[name, 0, 0x37F, 0]).0;
        assert_ne!(station, 0);
        assert_eq!(information(&ctx, &mut m, station), windows("handles new station GetHandleInformation"));
        // HANDLE_FLAG_PROTECT_FROM_CLOSE: no close closes it.
        assert_eq!(sys(&ctx, &mut m, K32, "SetHandleInformation", &[station, 2, 2]), (1, 0));
        assert_eq!(information(&ctx, &mut m, station), windows("handles new station, protected GetHandleInformation"));
        assert_eq!(truth(&ctx, &mut m, U32, "CloseWindowStation", &[station]), windows("handles new station, protected CloseWindowStation"));
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[station]), windows("handles new station, protected CloseHandle"));
        assert_eq!(sys(&ctx, &mut m, K32, "SetHandleInformation", &[station, 2, 0]), (1, 0));
        assert_eq!(truth(&ctx, &mut m, U32, "CloseWindowStation", &[station]), windows("handles new station CloseWindowStation"));
        // Closed: no handle any more, to anything.
        assert_eq!(information(&ctx, &mut m, station), windows("handles new station, closed by CloseWindowStation GetHandleInformation"));
        assert_eq!(truth(&ctx, &mut m, U32, "CloseWindowStation", &[station]), windows("handles new station, closed CloseWindowStation again"));
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[station]), windows("handles new station, closed CloseHandle"));
        // CloseHandle closes one as well.
        let name = put(&mut m, &format!("gui2261b_station2_{width}"));
        let second = sys(&ctx, &mut m, U32, "CreateWindowStationA", &[name, 0, 0x37F, 0]).0;
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[second]), windows("handles second new station CloseHandle"));
        assert_eq!(information(&ctx, &mut m, second), windows("handles second new station, closed by CloseHandle GetHandleInformation"));
    }
}

#[test]
fn a_made_desktops_handle_is_closed_by_close_desktop_only() {
    for (ctx, mut m) in processes() {
        let width = m.1;
        let name = put(&mut m, &format!("gui2261b_desktop_{width}"));
        let desktop = sys(&ctx, &mut m, U32, "CreateDesktopA", &[name, 0, 0, 0, 3, 0]).0;
        assert_ne!(desktop, 0);
        assert_eq!(truth(&ctx, &mut m, K32, "CloseHandle", &[desktop]), windows("handles second new desktop CloseHandle"));
        assert_eq!(information(&ctx, &mut m, desktop), windows("handles second new desktop, closed by CloseHandle GetHandleInformation"));
        assert_eq!(truth(&ctx, &mut m, U32, "CloseDesktop", &[desktop]), windows("handles new desktop CloseDesktop"));
        assert_eq!(information(&ctx, &mut m, desktop), windows("handles new desktop, closed by CloseDesktop GetHandleInformation"));
    }
}

/// No value ends the program: one that never was a handle, and NULL.
#[test]
fn a_value_that_is_no_handle_fails_with_invalid_handle() {
    for (ctx, mut m) in processes() {
        assert_eq!(information(&ctx, &mut m, 0x00AB_CDE0), windows("handles a value never a handle GetHandleInformation"));
        assert_eq!(information(&ctx, &mut m, 0), windows("handles NULL GetHandleInformation"));
        assert_eq!(truth(&ctx, &mut m, K32, "SetHandleInformation", &[0x00AB_CDE0, 1, 1]), "ok=0 err=6");
    }
}
