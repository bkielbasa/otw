//! How OLEAUT32's functions here get their arguments (a 32-bit caller's
//! stack slots, a 64-bit caller's registers and XMM registers, an ARM64
//! caller's X and D registers) and reach guest memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

/// Guest memory with the process's heap and pointer size, addressed with
/// whole 64-bit pointers.
pub struct Mem<'a> {
    pub ctx: &'a ApiContext,
    pub memory: &'a mut dyn GuestMemory,
    pub ptr: u32,
}

impl<'a> Mem<'a> {
    pub fn new(ctx: &'a ApiContext, memory: &'a mut dyn GuestMemory) -> Self {
        let ptr = memory.ptr_size();
        Mem { ctx, memory, ptr }
    }

    /// `len` bytes at `at` (zeros where nothing can be read).
    pub fn read(&mut self, at: u64, len: usize) -> Vec<u8> {
        self.memory.read_bytes_at(at, len).unwrap_or_else(|| vec![0; len])
    }

    pub fn write(&mut self, at: u64, bytes: &[u8]) {
        let _ = self.memory.write_bytes_at(at, bytes);
    }

    pub fn u16(&mut self, at: u64) -> u16 {
        let b = self.read(at, 2);
        u16::from_le_bytes([b[0], b[1]])
    }

    pub fn u32(&mut self, at: u64) -> u32 {
        let b = self.read(at, 4);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    pub fn u64(&mut self, at: u64) -> u64 {
        let b = self.read(at, 8);
        u64::from_le_bytes(b.try_into().unwrap_or([0; 8]))
    }

    /// A pointer-sized value.
    pub fn ptr_at(&mut self, at: u64) -> u64 {
        if self.ptr == 8 {
            self.u64(at)
        } else {
            u64::from(self.u32(at))
        }
    }

    pub fn put_u16(&mut self, at: u64, value: u16) {
        self.write(at, &value.to_le_bytes());
    }

    pub fn put_u32(&mut self, at: u64, value: u32) {
        self.write(at, &value.to_le_bytes());
    }

    pub fn put_ptr(&mut self, at: u64, value: u64) {
        let bytes = value.to_le_bytes();
        let n = self.ptr as usize;
        self.write(at, &bytes[..n]);
    }

    /// A zeroed block of the process heap (0: none).
    pub fn alloc(&mut self, size: u32) -> u64 {
        let block = self.ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
        if block != 0 {
            let _ = self.memory.fill_bytes(block, 0, size as usize);
        }
        u64::from(block)
    }

    pub fn free(&mut self, at: u64) {
        if at != 0 && at < 1 << 32 {
            self.ctx.shared.borrow_mut().heap.free(at as u32);
        }
    }

    /// A new BSTR of `units`, as SysAllocStringLen makes it: the byte
    /// length before, two zero bytes after (0: out of memory).
    pub fn alloc_bstr(&mut self, units: &[u16]) -> u64 {
        let bytes = units.len() as u32 * 2;
        let block = self.alloc(bytes + 6);
        if block == 0 {
            return 0;
        }
        self.put_u32(block, bytes);
        let data: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        self.write(block + 4, &data);
        block + 4
    }

    /// The characters of the BSTR at `at` (None: a NULL BSTR).
    pub fn bstr(&mut self, at: u64) -> Option<Vec<u16>> {
        if at == 0 {
            return None;
        }
        let bytes = self.u32(at - 4).min(1 << 24);
        let data = self.read(at, bytes as usize & !1);
        Some(data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }

    /// SysFreeString of the BSTR at `at`: one reference let go, the string
    /// freed with the last (SysAddRefString's references honoured, as by
    /// VariantClear, SafeArrayDestroy and SysReleaseString on Windows,
    /// #1683).
    pub fn free_bstr(&mut self, at: u64) {
        if at >= 4 && crate::win32::ole::bstr_release(self.ctx, at) {
            self.free(at - 4);
        }
    }

    /// A NUL-terminated UTF-16 string (None: a NULL pointer).
    pub fn wide(&mut self, at: u64) -> Option<Vec<u16>> {
        if at == 0 {
            return None;
        }
        let mut out = Vec::new();
        while out.len() < 1 << 20 {
            let unit = self.u16(at + 2 * out.len() as u64);
            if unit == 0 {
                break;
            }
            out.push(unit);
        }
        Some(out)
    }

    /// Method `slot` of the COM object at `object`, called with `args`
    /// after `this`.
    pub fn call_method(&mut self, object: u64, slot: u64, args: &[u64]) -> u64 {
        if object == 0 {
            return 0;
        }
        let vtable = self.ptr_at(object);
        let method = self.ptr_at(vtable + slot * u64::from(self.ptr));
        if vtable == 0 || method == 0 {
            return 0;
        }
        let mut all = vec![object];
        all.extend_from_slice(args);
        self.memory.call_guest_at(method, &all).unwrap_or(0)
    }

    pub fn add_ref(&mut self, object: u64) {
        self.call_method(object, 1, &[]);
    }

    pub fn release(&mut self, object: u64) {
        self.call_method(object, 2, &[]);
    }
}

/// How a caller passed an argument.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A pointer, a handle or a 32-bit integer: one slot or register.
    Int,
    /// A 64-bit integer by value (LONG64, ULONG64, CY): two slots in a
    /// 32-bit process.
    Wide,
    /// A FLOAT: one slot, or an XMM / S register.
    Float,
    /// A DOUBLE (and DATE): two slots, or an XMM / D register.
    Double,
}

/// The kinds of a signature written as letters: `p` (or `u`) one slot,
/// `q` a 64-bit integer, `f` a FLOAT, `d` a DOUBLE.
pub fn kinds(signature: &str) -> Vec<Kind> {
    signature
        .bytes()
        .map(|c| match c {
            b'q' => Kind::Wide,
            b'f' => Kind::Float,
            b'd' => Kind::Double,
            _ => Kind::Int,
        })
        .collect()
}

/// The stack slots a 32-bit caller pushes for `signature`.
pub fn slots32(signature: &str) -> usize {
    kinds(signature).iter().map(|k| if matches!(k, Kind::Wide | Kind::Double) { 2 } else { 1 }).sum()
}

/// The arguments of a call, each whole: an integer as it is, a FLOAT's or
/// a DOUBLE's bits.
pub enum Raw<'a> {
    /// A 32-bit caller's stack slots.
    Slots(&'a [u32]),
    /// A 64-bit caller's integer arguments in order (x64: each position
    /// its own, floats' too; ARM64: integers only).
    Wide(&'a [u64]),
}

pub fn decode(signature: &str, raw: Raw, memory: &mut dyn GuestMemory) -> Vec<u64> {
    let kinds = kinds(signature);
    let mut out = Vec::with_capacity(kinds.len());
    match raw {
        Raw::Slots(slots) => {
            let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
            let mut at = 0;
            for kind in kinds {
                match kind {
                    Kind::Wide | Kind::Double => {
                        out.push(slot(at) | slot(at + 1) << 32);
                        at += 2;
                    }
                    _ => {
                        out.push(slot(at));
                        at += 1;
                    }
                }
            }
        }
        Raw::Wide(args) => {
            let arm64 = memory.is_arm64();
            let (mut ints, mut floats) = (0, 0);
            for (index, kind) in kinds.into_iter().enumerate() {
                match kind {
                    Kind::Float | Kind::Double => {
                        let register = if arm64 { floats } else { index };
                        let bits = memory.xmm(register);
                        out.push(if kind == Kind::Float { bits & 0xFFFF_FFFF } else { bits });
                        floats += 1;
                    }
                    _ => {
                        let position = if arm64 { ints } else { index };
                        out.push(args.get(position).copied().unwrap_or(0));
                        ints += 1;
                    }
                }
            }
        }
    }
    out
}
