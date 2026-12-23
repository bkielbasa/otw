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

/// Call IUnknown method `slot` (1 AddRef, 2 Release) of an object, its
/// vtable and method at their whole addresses (a 64-bit program's object
/// may be above 4 GiB, #1637).
fn unknown_call(memory: &mut dyn GuestMemory, object: u64, slot: u64) {
    if object == 0 {
        return;
    }
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    let method = if vtable != 0 { read_ptr(memory, vtable + slot * size) } else { 0 };
    if method != 0 {
        let _ = memory.call_guest_at(method, &[object]);
    }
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
            if p(0) != 0 || p(1) == 0 {
                return Some(E_INVALIDARG);
            }
            let thread = memory.current_thread();
            let object = ctx.shared.borrow_mut().nt6.error_info.remove(&thread);
            write_ptr(memory, p(1), object.unwrap_or(0));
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

    /// A 64-bit process's memory: below 4 GiB the calls recorded, above
    /// it bytes of their own (where a program's own heap may be).
    struct High {
        low: super::super::testing::Calls,
        high: std::collections::BTreeMap<u64, u8>,
    }

    impl GuestMemory for High {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.low.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.low.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.low.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            match u32::try_from(va) {
                Ok(low) => self.low.read_bytes(low, len),
                Err(_) => Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect()),
            }
        }
        fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            match u32::try_from(va) {
                Ok(low) => self.low.write_bytes(low, bytes),
                Err(_) => {
                    for (i, &b) in bytes.iter().enumerate() {
                        self.high.insert(va + i as u64, b);
                    }
                    Some(())
                }
            }
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.low.call_guest_at(func, args)
        }
    }

    #[test]
    fn a_64_bit_error_object_above_4_gib_is_kept_whole() {
        use super::super::testing::{Calls, Sparse};
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = High { low: Calls::new(Sparse::new(8)), high: Default::default() };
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
