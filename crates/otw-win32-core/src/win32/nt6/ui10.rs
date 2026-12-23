//! Functions of USER32, GDI32, MSCTF and OLE32 from Windows 8 and 10 that
//! Firefox looks up at start (#108): pointer input, window arrangement
//! (snapping), input scopes, the graphics kernel's statistics, the
//! multithreaded apartment's usage count and WinRT activation in a DLL.
//!
//! What OTW's desktop has: no pointer (WM_POINTER*) input, so no pointer
//! id is valid; no snapping, so no window is arranged; no text services
//! that read input scopes (they are kept per window); one display adapter,
//! the software one DXGI describes, which has no video memory segments.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{alloc, fail, own_process};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_POINTER: u64 = 0x8000_4003;
const CLASS_E_CLASSNOTAVAILABLE: u64 = 0x8004_0111;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
/// IID_IActivationFactory.
const IACTIVATION_FACTORY: &str = "00000035-0000-0000-c000-000000000046";

const STATUS_SUCCESS: u64 = 0;
const STATUS_INVALID_HANDLE: u64 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u64 = 0xC000_000D;

/// The adapter's LUID (its low part; DXGI_ADAPTER_DESC, `d3d11`).
pub const ADAPTER_LUID: u32 = 0x004F_5457;

/// D3DKMT_QUERYSTATISTICS_TYPE.
const QUERY_ADAPTER: u32 = 0;
const QUERY_PROCESS: u32 = 1;
const QUERY_PROCESS_ADAPTER: u32 = 2;
/// How much of the result union is written: the counters of the adapter
/// and process queries (zero), well within the union.
const RESULT_BYTES: usize = 0x100;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsWindowArranged" | "D3DKMTQueryStatistics" | "CoIncrementMTAUsage" | "CoDecrementMTAUsage" => 1,
        "GetPointerInfo" | "GetPointerPenInfo" | "GetPointerTouchInfo" | "GetPointerType" | "SetInputScope"
        | "DllGetActivationFactory" => 2,
        "SetInputScopes" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (pointer id, &information): no pointer messages are sent, so no
        // id names a pointer.
        "GetPointerInfo" | "GetPointerPenInfo" | "GetPointerTouchInfo" | "GetPointerType" => fail(ctx, ERROR_INVALID_PARAMETER),
        // (window): not snapped; OTW's desktop does not arrange windows.
        "IsWindowArranged" => 0,
        // (window, scopes, count, phrases, count, regular expression,
        // grammar) and (window, scope): kept for the window.
        "SetInputScopes" => {
            if a[2] != 0 && p(1) == 0 {
                return Some(E_INVALIDARG);
            }
            let scopes: Vec<u32> = (0..p(2).min(256)).map(|i| memory.read_u32(p(1) + 4 * i).unwrap_or(0)).collect();
            set_scopes(ctx, p(0), scopes);
            S_OK
        }
        "SetInputScope" => {
            set_scopes(ctx, p(0), vec![p(1)]);
            S_OK
        }
        // (&D3DKMT_QUERYSTATISTICS): NTSTATUS.
        "D3DKMTQueryStatistics" => query_statistics(ctx, memory, p(0)),
        // (&cookie) and (cookie): S_OK; the apartment stays while any is
        // held.
        "CoIncrementMTAUsage" => {
            if p(0) == 0 {
                return Some(E_INVALIDARG);
            }
            let cookie = {
                let mut shared = ctx.shared.borrow_mut();
                shared.nt6.mta_cookies += 1;
                let cookie = 0x4D54_0000 | (shared.nt6.mta_cookies & 0xFFFF);
                shared.nt6.mta_usage.insert(cookie);
                cookie
            };
            let _ = memory.write_ptr(p(0), cookie as u64);
            S_OK
        }
        "CoDecrementMTAUsage" => {
            if ctx.shared.borrow_mut().nt6.mta_usage.remove(&p(0)) {
                // (While held, a thread in no apartment is in the implicit
                // MTA; the last let go, the MTA may end, #1738.)
                crate::win32::nt6::apartment::mta_usage_released(ctx, memory);
                S_OK
            } else {
                E_INVALIDARG
            }
        }
        // (class, &factory): a WinRT class of the DLL's; those OTW has
        // (`winrt`), or CLASS_E_CLASSNOTAVAILABLE.
        "DllGetActivationFactory" => {
            if a[1] == 0 {
                return Some(E_POINTER);
            }
            let class = crate::win32::nt::hstring_text(memory, p(0));
            // (The out pointer whole: a 64-bit program's may be above
            // 4 GiB, #1653.)
            use crate::win32::nt6::typeinfo::write_ptr;
            write_ptr(memory, a[1], 0);
            if class.is_empty() {
                return Some(E_INVALIDARG);
            }
            let iid = alloc(ctx, 16);
            let _ = memory.write_bytes(iid, &crate::win32::shell::parse_guid(IACTIVATION_FACTORY).unwrap_or_default());
            let result = crate::win32::dlls::registry::activation_factory(ctx, memory, &class, iid.into(), a[1]).unwrap_or_else(|| {
                write_ptr(memory, a[1], 0);
                REGDB_E_CLASSNOTREG
            });
            ctx.shared.borrow_mut().heap.free(iid);
            if result == REGDB_E_CLASSNOTREG { CLASS_E_CLASSNOTAVAILABLE } else { result }
        }
        _ => return None,
    })
}

fn set_scopes(ctx: &ApiContext, hwnd: u32, scopes: Vec<u32>) {
    let mut shared = ctx.shared.borrow_mut();
    if scopes.is_empty() {
        shared.nt6.input_scopes.remove(&hwnd);
    } else {
        shared.nt6.input_scopes.insert(hwnd, scopes);
    }
}

/// D3DKMTQueryStatistics: the adapter (by LUID) and a process's use of
/// it. OTW's adapter renders in software: no segments, no nodes, no
/// video memory, nothing used. Queries of a segment, node or display
/// source name one it does not have.
fn query_statistics(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> u64 {
    if at == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let kind = memory.read_u32(at).unwrap_or(u32::MAX);
    let (low, high) = (memory.read_u32(at + 4).unwrap_or(0), memory.read_u32(at + 8).unwrap_or(0));
    if low != ADAPTER_LUID || high != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    // Type, LUID, then the process handle (pointer-aligned) and the
    // result (8-aligned).
    let (process_at, result_at) = if memory.ptr_size() == 8 { (at + 16, at + 24) } else { (at + 12, at + 16) };
    match kind {
        QUERY_ADAPTER => {}
        QUERY_PROCESS | QUERY_PROCESS_ADAPTER => {
            let process = memory.read_ptr(process_at).unwrap_or(0);
            if own_process(ctx, process).is_none() {
                return STATUS_INVALID_HANDLE;
            }
        }
        _ => return STATUS_INVALID_PARAMETER,
    }
    let _ = memory.write_bytes(result_at, &[0u8; RESULT_BYTES]);
    STATUS_SUCCESS
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{call, last_error, x64};

    #[test]
    fn no_pointer_and_no_arrangement() {
        let (ctx, mut memory) = x64();
        for name in ["GetPointerInfo", "GetPointerPenInfo", "GetPointerTouchInfo", "GetPointerType"] {
            assert_eq!(call(&ctx, &mut memory, name, &[1, 0x1000]), 0, "{name}");
            assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        }
        assert_eq!(call(&ctx, &mut memory, "IsWindowArranged", &[0x10010]), 0);
    }

    #[test]
    fn input_scopes_are_kept_per_window() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x1000, 5); // IS_DIGITS
        let _ = memory.write_u32(0x1004, 1); // IS_URL
        assert_eq!(call(&ctx, &mut memory, "SetInputScopes", &[0x10010, 0x1000, 2, 0, 0, 0, 0]), S_OK);
        assert_eq!(ctx.shared.borrow().nt6.input_scopes.get(&0x10010), Some(&vec![5, 1]));
        // None: the window's default again.
        assert_eq!(call(&ctx, &mut memory, "SetInputScopes", &[0x10010, 0, 0, 0, 0, 0, 0]), S_OK);
        assert!(ctx.shared.borrow().nt6.input_scopes.is_empty());
        assert_eq!(call(&ctx, &mut memory, "SetInputScopes", &[0x10010, 0, 1, 0, 0, 0, 0]), E_INVALIDARG);
        assert_eq!(call(&ctx, &mut memory, "SetInputScope", &[0x10010, 2]), S_OK);
        assert_eq!(ctx.shared.borrow().nt6.input_scopes.get(&0x10010), Some(&vec![2]));
    }

    #[test]
    fn mta_usage_cookies_are_counted() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "CoIncrementMTAUsage", &[0x1000]), S_OK);
        assert_eq!(call(&ctx, &mut memory, "CoIncrementMTAUsage", &[0x1008]), S_OK);
        let (first, second) = (memory.read_u64(0x1000).unwrap(), memory.read_u64(0x1008).unwrap());
        assert!(first != 0 && first != second);
        assert_eq!(call(&ctx, &mut memory, "CoDecrementMTAUsage", &[first]), S_OK);
        assert_eq!(call(&ctx, &mut memory, "CoDecrementMTAUsage", &[first]), E_INVALIDARG);
        assert_eq!(call(&ctx, &mut memory, "CoDecrementMTAUsage", &[second]), S_OK);
        assert_eq!(call(&ctx, &mut memory, "CoIncrementMTAUsage", &[0]), E_INVALIDARG);
    }

    /// D3DKMT_QUERYSTATISTICS of a 64-bit process at 0x1000.
    fn query(memory: &mut dyn GuestMemory, kind: u32, luid: u32, process: u64) {
        let _ = memory.write_bytes(0x1000, &[0xEE; 0x200]);
        let _ = memory.write_u32(0x1000, kind);
        let _ = memory.write_u32(0x1004, luid);
        let _ = memory.write_u32(0x1008, 0);
        let _ = memory.write_u64(0x1010, process);
    }

    #[test]
    fn statistics_of_the_software_adapter() {
        let (ctx, mut memory) = x64();
        // The adapter: no segments, nodes or sources; nothing used.
        query(&mut memory, QUERY_ADAPTER, ADAPTER_LUID, 0);
        assert_eq!(call(&ctx, &mut memory, "D3DKMTQueryStatistics", &[0x1000]), STATUS_SUCCESS);
        assert_eq!(memory.read_bytes(0x1018, RESULT_BYTES).unwrap(), vec![0u8; RESULT_BYTES]);
        // Untouched past the counters.
        assert_eq!(memory.read_bytes(0x1018 + RESULT_BYTES as u32, 1).unwrap(), [0xEE]);
        // This process's use.
        query(&mut memory, QUERY_PROCESS_ADAPTER, ADAPTER_LUID, u64::MAX);
        assert_eq!(call(&ctx, &mut memory, "D3DKMTQueryStatistics", &[0x1000]), STATUS_SUCCESS);
        query(&mut memory, QUERY_PROCESS, ADAPTER_LUID, 0x1234);
        assert_eq!(call(&ctx, &mut memory, "D3DKMTQueryStatistics", &[0x1000]), STATUS_INVALID_HANDLE);
        // Another adapter, a segment it does not have.
        query(&mut memory, QUERY_ADAPTER, 0x1234, 0);
        assert_eq!(call(&ctx, &mut memory, "D3DKMTQueryStatistics", &[0x1000]), STATUS_INVALID_PARAMETER);
        query(&mut memory, 3, ADAPTER_LUID, 0);
        assert_eq!(call(&ctx, &mut memory, "D3DKMTQueryStatistics", &[0x1000]), STATUS_INVALID_PARAMETER);
    }

    /// An HSTRING at 0x4000 holding `text`.
    fn hstring(memory: &mut dyn GuestMemory, text: &str) {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(0x4100, &units);
        let _ = memory.write_u32(0x4004, text.encode_utf16().count() as u32);
        let _ = memory.write_u64(0x4010, 0x4100);
    }

    #[test]
    fn activation_factories_of_a_dll() {
        let (ctx, mut memory) = x64();
        hstring(&mut memory, "Windows.Storage.ApplicationData");
        let _ = memory.write_u64(0x1000, 0xDEAD);
        assert_eq!(call(&ctx, &mut memory, "DllGetActivationFactory", &[0x4000, 0x1000]), CLASS_E_CLASSNOTAVAILABLE);
        assert_eq!(memory.read_u64(0x1000), Some(0));
        assert_eq!(call(&ctx, &mut memory, "DllGetActivationFactory", &[0x4000, 0]), E_POINTER);
        assert_eq!(call(&ctx, &mut memory, "DllGetActivationFactory", &[0, 0x1000]), E_INVALIDARG);
    }
}
