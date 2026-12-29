//! COM's process-wide security settings (OLE32) and each thread's error
//! object (OLEAUT32). OTW's COM runs every object in the process, so the
//! security settings have nothing to secure; they can still be set only
//! once, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::typeinfo::{read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_INVALIDARG: u64 = 0x8007_0057;
const RPC_E_TOO_LATE: u64 = 0x8001_0119;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CoInitializeSecurity" => 9,
        "GetErrorInfo" | "SetErrorInfo" => 2,
        _ => return None,
    })
}

/// A reference of an object more (`by` 1) or less (-1), its vtable and
/// method at their whole addresses (a 64-bit program's object may be above
/// 4 GiB, #1637). OTW's own error objects (`rterror`) are counted here.
pub(super) fn reference(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, by: i32) {
    if object == 0 || super::rterror::count(ctx, memory, object, by).is_some() {
        return;
    }
    let slot = if by > 0 { 1 } else { 2 };
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    let method = if vtable != 0 { read_ptr(memory, vtable + slot * size) } else { 0 };
    if method != 0 {
        let _ = memory.call_guest_at(method, &[object]);
    }
}

/// The running thread's error object taken from it, its reference with it
/// (0: none).
pub(super) fn take(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().nt6.error_info.remove(&thread).unwrap_or(0)
}

/// The running thread's error object from now (0: none), whose reference
/// is given with it; the one before is let go.
pub(super) fn replace(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    let before = take(ctx, memory);
    if object != 0 {
        let thread = memory.current_thread();
        ctx.shared.borrow_mut().nt6.error_info.insert(thread, object);
    }
    reference(ctx, memory, before, -1);
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i];
    Some(match name {
        "CoInitializeSecurity" => {
            let mut shared = ctx.shared.borrow_mut();
            if shared.nt6.com_security {
                return Some(RPC_E_TOO_LATE);
            }
            shared.nt6.com_security = true;
            S_OK
        }
        // (reserved, &error object): the thread's, handed over.
        "GetErrorInfo" => {
            // (The out whole: a 64-bit program's may be above 4 GiB, with a
            // low half of 0, #2028.)
            if p(0) != 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let object = take(ctx, memory);
            write_ptr(memory, a[1], object);
            if object != 0 { S_OK } else { S_FALSE }
        }
        // (reserved, error object): the thread's from now, kept.
        "SetErrorInfo" => {
            if p(0) != 0 {
                return Some(E_INVALIDARG);
            }
            reference(ctx, memory, p(1), 1);
            replace(ctx, memory, p(1));
            S_OK
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, x64};
    use super::*;

    #[test]
    fn security_is_set_once() {
        let (ctx, mut memory) = x64();
        let args = [0u64, u64::MAX, 0, 0, 0, 3, 0, 0, 0];
        assert_eq!(call(&ctx, &mut memory, "CoInitializeSecurity", &args), S_OK);
        assert_eq!(call(&ctx, &mut memory, "CoInitializeSecurity", &args), RPC_E_TOO_LATE);
    }

    #[test]
    fn error_info_is_handed_over_once() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_u64(0x100, 0xAAAA);
        assert_eq!(call(&ctx, &mut memory, "GetErrorInfo", &[0, 0x100]), S_FALSE);
        assert_eq!(memory.read_u64(0x100), Some(0));
        // An object without a vtable (nothing to call) still is kept.
        assert_eq!(call(&ctx, &mut memory, "SetErrorInfo", &[0, 0x5000]), S_OK);
        assert_eq!(call(&ctx, &mut memory, "GetErrorInfo", &[0, 0x100]), S_OK);
        assert_eq!(memory.read_u64(0x100), Some(0x5000));
        assert_eq!(call(&ctx, &mut memory, "GetErrorInfo", &[0, 0x100]), S_FALSE);
        assert_eq!(call(&ctx, &mut memory, "GetErrorInfo", &[1, 0x100]), E_INVALIDARG);
    }

    #[test]
    fn a_64_bit_error_object_above_4_gib_is_kept_whole() {
        use super::super::testing::High;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = High::new();
        // Objects and their vtables above 4 GiB, the low halves of their
        // addresses something else: QueryInterface, AddRef, Release.
        const FIRST: u64 = 0x2_0000_5000;
        const SECOND: u64 = 0x2_0000_6000;
        const VTABLE: u64 = 0x2_0000_7000;
        const ADD_REF: u64 = 0x3_0000_0010;
        const RELEASE: u64 = 0x3_0000_0020;
        for object in [FIRST, SECOND] {
            let _ = memory.write_bytes_at(object, &VTABLE.to_le_bytes());
        }
        for (slot, method) in [(0, 0x3_0000_0000u64), (1, ADD_REF), (2, RELEASE)] {
            let _ = memory.write_bytes_at(VTABLE + 8 * slot, &method.to_le_bytes());
        }
        let outcome = |memory: &mut High, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).unwrap();
        assert_eq!(outcome(&mut memory, "SetErrorInfo", &[0, FIRST]), S_OK);
        assert_eq!(memory.low.calls, [(ADD_REF, vec![FIRST])]);
        // Replaced: the new one held, the old one let go, both whole.
        assert_eq!(outcome(&mut memory, "SetErrorInfo", &[0, SECOND]), S_OK);
        assert_eq!(memory.low.calls[1..], [(ADD_REF, vec![SECOND]), (RELEASE, vec![FIRST])]);
        // Handed over whole to an out pointer above 4 GiB too.
        const OUT: u64 = 0x2_0000_9000;
        assert_eq!(outcome(&mut memory, "GetErrorInfo", &[0, OUT]), S_OK);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(SECOND.to_le_bytes().to_vec()));
        assert_eq!(memory.low.calls.len(), 3, "the reference goes with the object");
        assert_eq!(outcome(&mut memory, "GetErrorInfo", &[0, OUT]), S_FALSE);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(vec![0; 8]));
        // Cleared: the one held let go.
        assert_eq!(outcome(&mut memory, "SetErrorInfo", &[0, FIRST]), S_OK);
        assert_eq!(outcome(&mut memory, "SetErrorInfo", &[0, 0]), S_OK);
        assert_eq!(memory.low.calls[3..], [(ADD_REF, vec![FIRST]), (RELEASE, vec![FIRST])]);
    }
}
