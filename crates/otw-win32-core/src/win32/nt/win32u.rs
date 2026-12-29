//! win32u's image (#1602): the system call stubs of the NtUser waits
//! USER32's message calls make, where Windows has a thread waiting for
//! messages (`ctx1108.c` round 1602, notes/ctx1108.md): GetMessage in
//! NtUserGetMessage, MsgWaitForMultipleObjects and
//! MsgWaitForMultipleObjectsEx in NtUserMsgWaitForMultipleObjectsEx,
//! WaitMessage in NtUserWaitMessage.
//!
//! Laid out as NTDLL's (`exports`): the export directory at 0x1000, the
//! stubs from 0x8000 (x64 `mov r10, rcx; mov eax, 0x1000 | n; syscall;
//! ret`, a service number of win32k's table as Windows' are, 0x1004 ...;
//! x86 `mov eax, n; mov edx, routine; call edx; ret 4k`, through the
//! image's own table of services), and on x64 a function table entry for
//! each stub (one UNWIND_INFO with no prologue: the return address at the
//! stack pointer), so that a stack walk from a waiting thread's context
//! goes on into its caller, as from Windows' stubs ("walk message: pc
//! win32u NtUserGetMessage+0x14 pdata 1 walk USER32 image"). A stub's
//! system call is the USER32 function it stands for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// win32u's functions OTW has stubs of, sorted, each with the USER32
/// function its system call is.
pub const WIN32U_EXPORTS: &[(&str, &str)] = &[
    ("NtUserGetMessage", "GetMessageW"),
    ("NtUserMsgWaitForMultipleObjectsEx", "MsgWaitForMultipleObjectsEx"),
    ("NtUserWaitMessage", "WaitMessage"),
];

/// The x64 service numbers of win32u's stubs: win32k's table, 0x1000 | n.
pub const WIN32K_SERVICES: u32 = 0x1000;

/// Where an x64 win32u image has its function table, and the one
/// UNWIND_INFO its entries share (version 1, no prologue, no codes).
const PDATA: u32 = 0x7000;
const UNWIND: u32 = 0x6FF0;
/// The length of a stub's function: through its `ret`.
const STUB_CODE: u32 = 0x0B;

/// win32u's image base in a process.
fn base(x64: bool, large_address_aware: bool) -> u32 {
    use crate::kernel::memory::{system_handle32, WIN32U_HANDLE32, WIN32U_HANDLE64};
    if x64 {
        WIN32U_HANDLE64
    } else {
        system_handle32(WIN32U_HANDLE32, large_address_aware)
    }
}

/// Where win32u's stub of `name` has its `ret` past its `syscall` (x86:
/// `call edx`), and its service number (x64: win32k's table's): where a
/// thread waiting in it is. None in an ARM64 process (not measured) and
/// for a name it has no stub of.
pub fn win32u_stub_return(ctx: &ApiContext, name: &str) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    if shared.arm64 {
        return None;
    }
    let index = WIN32U_EXPORTS.iter().position(|&(n, _)| n == name)? as u32;
    let (stride, ret, service) = if shared.x64 { (STUB_SIZE, 0x0A, WIN32K_SERVICES | index) } else { (STUB_SIZE32, 0x0C, index) };
    Some((base(shared.x64, shared.large_address_aware) + 0x8000 + index * stride + ret, service))
}

/// The USER32 function the x64 system call `service` of win32k's table
/// stands for (a stub of win32u's called).
pub fn win32k_service(service: u32) -> Option<&'static str> {
    let index = service.checked_sub(WIN32K_SERVICES)?;
    WIN32U_EXPORTS.get(index as usize).map(|&(_, user)| user)
}

/// Write win32u's export table, stubs and (x64) function table into its
/// image, as NTDLL's are written (`ntdll_exports`).
pub(super) fn write_win32u(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (x64, arm64, large) = {
        let shared = ctx.shared.borrow();
        (shared.x64, shared.arm64 || memory.is_arm64(), shared.large_address_aware)
    };
    if arm64 {
        return;
    }
    let base = base(x64, large);
    let count = WIN32U_EXPORTS.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll = "win32u.dll";
    let dll_name = strings;
    let _ = memory.write_bytes(base + dll_name, &[dll.as_bytes(), b"\0"].concat());
    strings += dll.len() as u32 + 1;
    if !x64 {
        let _ = memory.write_bytes(base + SERVICE_CALL32, &service_call32(base));
    }
    for (index, &(name, user)) in WIN32U_EXPORTS.iter().enumerate() {
        let index = index as u32;
        let thunk = crate::win32::kernel32::import_thunk(ctx, "user32.dll", user).unwrap_or(0);
        let stub = if x64 {
            let stub = 0x8000 + index * STUB_SIZE;
            let _ = memory.write_bytes(base + stub, &export_stub(name, WIN32K_SERVICES | index, u64::from(thunk)));
            for (slot, value) in [stub, stub + STUB_CODE, UNWIND].into_iter().enumerate() {
                let _ = memory.write_u32(base + PDATA + 12 * index + 4 * slot as u32, value);
            }
            stub
        } else {
            let stub = 0x8000 + index * STUB_SIZE32;
            let args = crate::win32::arg_count("user32.dll", &ImportName::ByName(user.into())).unwrap_or(0) as u16;
            let _ = memory.write_bytes(base + stub, &export_stub32(name, index, thunk, base, base + stub, args));
            // (Past the start of USER32's function, where its detour is.)
            let call = crate::kernel::thunk::Width::X86.call_of(u64::from(thunk)) as u32;
            let _ = memory.write_u32(base + SERVICE_TABLE32 + 4 * index, call);
            stub
        };
        let _ = memory.write_u32(base + functions + 4 * index, stub);
        let _ = memory.write_u32(base + name_table + 4 * index, strings);
        let _ = memory.write_bytes(base + ordinals + 2 * index, &(index as u16).to_le_bytes());
        let _ = memory.write_bytes(base + strings, &[name.as_bytes(), b"\0"].concat());
        strings += name.len() as u32 + 1;
    }
    let mut header = Vec::new();
    for value in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base + directory, &header);
    // The export data directory (PE32+ at 0x98 + 112, PE32 at 0x98 + 96)
    // and x64's exception directory (the fourth).
    let exports = if x64 { 0x98 + 112 } else { 0x98 + 96 };
    let _ = memory.write_u32(base + exports, directory);
    let _ = memory.write_u32(base + exports + 4, strings - directory);
    if x64 {
        let _ = memory.write_bytes(base + UNWIND, &[1, 0, 0, 0]);
        let _ = memory.write_u32(base + exports + 3 * 8, PDATA);
        let _ = memory.write_u32(base + exports + 3 * 8 + 4, 12 * count);
    }
}
