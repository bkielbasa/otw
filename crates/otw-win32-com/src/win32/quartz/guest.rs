//! What the DirectShow objects ask of the program around them: its
//! filters' methods, and the Windows functions they wait and signal with.
//!
//! Everything here runs the program's code or gives up the CPU, so no
//! borrow of the process's state may be alive across a call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::oleaut::abi::{kinds, Kind, Mem};
use crate::win32::winrt::guid_bytes;

pub const INFINITE: u32 = 0xFFFF_FFFF;
const FAILED: u32 = 0x8000_4005; // E_FAIL

impl Mem<'_> {
    /// Method `slot` of the program's object, its parameters as `spec`
    /// has them (`iface::Method`): a 64-bit number takes two slots of a
    /// 32-bit call, a double goes in a vector register of a 64-bit one.
    /// The HRESULT; E_FAIL when there is no such method.
    pub fn method(&mut self, object: u64, slot: u32, spec: &str, args: &[u64]) -> u32 {
        if object == 0 {
            return FAILED;
        }
        let vtable = self.ptr_at(object);
        let function = if vtable == 0 { 0 } else { self.ptr_at(vtable + u64::from(slot * self.ptr)) };
        if function == 0 {
            return FAILED;
        }
        let kinds = kinds(spec);
        let mut all = vec![object];
        if self.ptr == 4 {
            for (&arg, kind) in args.iter().zip(&kinds) {
                all.push(arg & 0xFFFF_FFFF);
                if matches!(kind, Kind::Wide | Kind::Double) {
                    all.push(arg >> 32);
                }
            }
            return self.memory.call_guest_at(function, &all).map_or(FAILED, |value| value as u32);
        }
        all.extend_from_slice(args);
        let floats: Vec<bool> = std::iter::once(false).chain(kinds.iter().map(|kind| *kind == Kind::Double)).collect();
        if floats.contains(&true) {
            return self.memory.call_guest_float(function, &all, &floats).map_or(FAILED, |(value, _)| value as u32);
        }
        self.memory.call_guest_at(function, &all).map_or(FAILED, |value| value as u32)
    }

    /// `f` with `size` zeroed bytes of the process's heap for its length
    /// (None: no memory).
    pub fn scratch<T>(&mut self, size: u32, f: impl FnOnce(&mut Self, u64) -> T) -> Option<T> {
        let at = self.alloc(size);
        if at == 0 {
            return None;
        }
        let value = f(self, at);
        self.free(at);
        Some(value)
    }

    /// The object's interface `iid`, a reference of ours held.
    pub fn query(&mut self, object: u64, iid: &str) -> Option<u64> {
        if object == 0 {
            return None;
        }
        self.scratch(24, |mem, at| {
            mem.write(at, &guid_bytes(iid));
            let hr = mem.method(object, 0, "pp", &[at, at + 16]);
            let found = mem.ptr_at(at + 16);
            (hr >> 31 == 0 && found != 0).then_some(found)
        })
        .flatten()
    }

    /// Whether two interface pointers are of one object: COM's rule, their
    /// IUnknowns the same.
    pub fn same_object(&mut self, a: u64, b: u64) -> bool {
        if a == b {
            return true;
        }
        let one = self.query(a, super::iface::IID_IUNKNOWN);
        let other = self.query(b, super::iface::IID_IUNKNOWN);
        for held in [one, other].into_iter().flatten() {
            self.release(held);
        }
        one.is_some() && one == other
    }

    /// A Windows function called as the program would call it: one that
    /// waits then waits in place, with this call's work under it, and is
    /// not made again from its start.
    pub fn api(&mut self, name: &str, args: &[u64]) -> u64 {
        let dll = if matches!(name, "IsWindow" | "PostMessageW") { "USER32.dll" } else { "KERNEL32.dll" };
        let Some(function) = crate::win32::sysaddr::of(self.ctx, self.memory, dll, name) else { return 0 };
        self.memory.call_guest_at(u64::from(function), args).unwrap_or(0)
    }

    /// An unnamed event (0: none).
    pub fn new_event(&mut self, manual: bool, set: bool) -> u32 {
        self.api("CreateEventW", &[0, u64::from(manual), u64::from(set), 0]) as u32
    }

    pub fn set_event(&mut self, event: u32) {
        if event != 0 {
            self.api("SetEvent", &[u64::from(event)]);
        }
    }

    pub fn reset_event(&mut self, event: u32) {
        if event != 0 {
            self.api("ResetEvent", &[u64::from(event)]);
        }
    }

    pub fn close_handle(&mut self, handle: u32) {
        if handle != 0 {
            self.api("CloseHandle", &[u64::from(handle)]);
        }
    }

    /// Waits for `handle`, at most `ms`: whether it was signalled.
    pub fn wait(&mut self, handle: u32, ms: u32) -> bool {
        handle != 0 && self.api("WaitForSingleObject", &[u64::from(handle), u64::from(ms)]) as u32 == 0
    }

    pub fn put_u64(&mut self, at: u64, value: u64) {
        self.write(at, &value.to_le_bytes());
    }
}
