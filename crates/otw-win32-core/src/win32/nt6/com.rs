//! COM's process-wide security settings (OLE32) and each thread's error
//! object (OLEAUT32). OTW's COM runs every object in the process, so the
//! security settings have nothing to secure; they can still be set only
//! once, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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

/// Call IUnknown method `slot` (1 AddRef, 2 Release) of an object.
fn unknown_call(memory: &mut dyn GuestMemory, object: u32, slot: u32) {
    if object == 0 {
        return;
    }
    let size = memory.ptr_size();
    let vtable = memory.read_ptr(object).unwrap_or(0) as u32;
    let method = memory.read_ptr(vtable + slot * size).unwrap_or(0) as u32;
    if vtable != 0 && method != 0 {
        let _ = memory.call_guest(method, &[object]);
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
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
            if p(0) != 0 || p(1) == 0 {
                return Some(E_INVALIDARG);
            }
            let thread = memory.current_thread();
            let object = ctx.shared.borrow_mut().nt6.error_info.remove(&thread);
            let _ = memory.write_ptr(p(1), object.unwrap_or(0) as u64);
            if object.is_some() { S_OK } else { S_FALSE }
        }
        // (reserved, error object): the thread's from now, kept.
        "SetErrorInfo" => {
            if p(0) != 0 {
                return Some(E_INVALIDARG);
            }
            let thread = memory.current_thread();
            unknown_call(memory, p(1), 1);
            let before = if p(1) != 0 {
                ctx.shared.borrow_mut().nt6.error_info.insert(thread, p(1))
            } else {
                ctx.shared.borrow_mut().nt6.error_info.remove(&thread)
            };
            if let Some(before) = before {
                unknown_call(memory, before, 2);
            }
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
}
