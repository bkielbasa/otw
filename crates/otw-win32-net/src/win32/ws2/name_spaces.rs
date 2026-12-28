//! WSAEnumNameSpaceProvidersA and W (#2265), as `ws2265.c ns-*` saw them
//! on Windows Server 2025 and 2022: the count of the WSANAMESPACE_INFOs
//! written (40 bytes each in a 64-bit process, 32 in a 32-bit one: the
//! provider's GUID, its name space, active, version, its name), the length
//! left as it was. No buffer, or a length too small: SOCKET_ERROR and
//! WSAEFAULT, the length set to what is needed; no length WSAEFAULT.
//!
//! OTW's name spaces are those WSALookupServiceBegin serves (`lookup`),
//! with the GUIDs Windows' providers of them have; the names are OTW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{x64::whole_arg, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const SOCKET_ERROR: u32 = u32::MAX;
const WSAEFAULT: u32 = 10014;
const WSANOTINITIALISED: u32 = 10093;

/// A provider's name space, GUID (as it lies in memory) and name.
const PROVIDERS: [(u32, [u8; 16], &str); 2] = [
    (12, [0x40, 0x9D, 0x05, 0x22, 0x9E, 0x7E, 0xCF, 0x11, 0xAE, 0x5A, 0x00, 0xAA, 0x00, 0xA7, 0x11, 0x2B], "Tcpip"),
    (15, [0x3A, 0x24, 0x42, 0x66, 0xA8, 0x3B, 0xA6, 0x4A, 0xBA, 0xA5, 0x2E, 0x0B, 0xD7, 0x1F, 0xDD, 0x83], "Networks"),
];

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "WSAEnumNameSpaceProvidersA" | "WSAEnumNameSpaceProvidersW").then_some(2)
}

/// The entries as they lie at `at`, the names after them.
fn entries(at: u64, size: usize, wide: bool) -> Vec<u8> {
    // (Three DWORDs after the GUID, padded to the pointer.)
    let name_place = (16 + 12_usize).next_multiple_of(size);
    let entry = name_place + size;
    let mut bytes = vec![0u8; entry * PROVIDERS.len()];
    for (index, (space, guid, name)) in PROVIDERS.iter().enumerate() {
        let (start, text) = (index * entry, bytes.len());
        bytes[start..start + 16].copy_from_slice(guid);
        bytes[start + 16..start + 20].copy_from_slice(&space.to_le_bytes());
        bytes[start + 20..start + 24].copy_from_slice(&1u32.to_le_bytes());
        bytes[start + name_place..start + entry].copy_from_slice(&(at + text as u64).to_le_bytes()[..size]);
        for unit in name.encode_utf16().chain([0]) {
            bytes.extend(&unit.to_le_bytes()[..if wide { 2 } else { 1 }]);
        }
    }
    bytes
}

/// WSAEnumNameSpaceProviders(&length, buffer).
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let failed = |code: u32| {
        crate::win32::winsock::set_last_error(ctx, code);
        Some(ApiOutcome::new(SOCKET_ERROR, count))
    };
    if !crate::win32::winsock::started(ctx) {
        return failed(WSANOTINITIALISED);
    }
    // (Both whole: a 64-bit program's may be above 4 GiB.)
    let (length_at, buffer) = (whole_arg(ctx, args, 0), whole_arg(ctx, args, 1));
    let Some(room) = (length_at != 0).then(|| memory.read_u32_at(length_at)).flatten() else {
        return failed(WSAEFAULT);
    };
    let bytes = entries(buffer, memory.ptr_size() as usize, name.ends_with('W'));
    if buffer == 0 || (room as usize) < bytes.len() {
        let _ = memory.write_u32_at(length_at, bytes.len() as u32);
        return failed(WSAEFAULT);
    }
    if memory.write_bytes_at(buffer, &bytes).is_none() {
        return failed(WSAEFAULT);
    }
    crate::win32::winsock::set_last_error(ctx, 0);
    Some(ApiOutcome::new(PROVIDERS.len() as u32, count))
}
