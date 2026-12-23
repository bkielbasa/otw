//! The arguments of a call through a proxy (#1671), as measured on
//! Windows (`scripts/windows-oracle/com1622.c`, the `arg` lines of
//! `testdata/com1622-windows.txt`): the callee gets copies, never the
//! caller's own memory. An interface of the caller's apartment reaches it
//! as a proxy whose calls run in the caller's apartment (the callee may
//! keep it and call it later from its own thread: an event sink); one of
//! the callee's own apartment as the object itself. A BSTR, a VARIANT
//! (its BSTR, interface or SAFEARRAY), a SAFEARRAY and IDispatch::Invoke's
//! DISPPARAMS are copies freed after the call; a pointer argument points
//! at a copy of the caller's value, written back to the caller's after the
//! call (a VT_BYREF value of a VARIANT too). What the callee gives out
//! (an interface, a BSTR, a VARIANT, an array) is had by the caller as a
//! proxy of the callee's object (its own object when it lives in the
//! caller's apartment) and copies, the callee's freed.
//!
//! Which arguments are what, the method's description says
//! (`psreg::Layout::args`: a type library's or the system interfaces'
//! declarations). A SAFEARRAY is copied by OLEAUT32's SafeArrayCopy (its
//! interfaces AddRef'd, not marshalled); without OLEAUT32 it is handed on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::proxy;
use super::psreg::{Arg, Iid, IID_IDISPATCH, IID_IUNKNOWN};
use super::typeinfo::{read_ptr, write_ptr};
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const VT_VARIANT: u16 = 12;
const VT_UNKNOWN: u16 = 13;
const VT_ARRAY: u16 = 0x2000;
const VT_BYREF: u16 = 0x4000;

/// The two apartments of a call: the caller's and the object's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hop {
    pub from: u32,
    pub to: u32,
}

/// What is done once the call returned.
#[derive(Debug, Clone, PartialEq, Eq)]
enum After {
    /// A proxy made for the callee: the reference it was given let go.
    Release(u64),
    /// An interface had for the callee with a reference of its own.
    ReleaseDirect(u64),
    FreeBstr(u64),
    DestroyArray(u64),
    /// An interface out: the callee's at `from` had by the caller at `to`
    /// (`given`: what went in, for one in and out).
    Iface { from: u64, to: u64, iid: [u8; 16], given: Option<u64> },
    Bstr { from: u64, to: u64, given: Option<u64> },
    Variant { from: u64, to: u64, inout: bool },
    Array { from: u64, to: u64, given: Option<u64> },
    Data { from: u64, to: u64, size: u32 },
    /// IEnum*::Next's interfaces or VARIANTs, in the caller's array.
    Items { array: u64, count: u64, fetched: u64, iid: Option<[u8; 16]> },
    /// A VT_BYREF value of a VARIANT: the copy at `from` written back to
    /// the caller's at `to`.
    ByRef { from: u64, to: u64, vt: u16, given: u64 },
}

/// A call's arguments as the callee gets them, and what is done after it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prepared {
    pub args: Vec<u64>,
    after: Vec<After>,
    scratch: Vec<u32>,
}

fn variant_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 {
        24
    } else {
        16
    }
}

fn read_u16(memory: &mut dyn GuestMemory, at: u64) -> u16 {
    memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

impl Prepared {
    /// Zeroed memory of the call's own (freed after it).
    fn alloc(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> u64 {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(size.max(4)) else { return 0 };
        let _ = memory.write_bytes_at(u64::from(at), &vec![0; size.max(4) as usize]);
        self.scratch.push(at);
        u64::from(at)
    }
}

/// The arguments `original` (`this` already the object's) of a call from
/// `hop.from` into `hop.to` as the callee gets them.
pub fn prepare(ctx: &ApiContext, memory: &mut dyn GuestMemory, described: &[(u8, Arg)], original: &[u64], hop: Hop) -> Prepared {
    let mut call = Prepared { args: original.to_vec(), ..Prepared::default() };
    let size = u64::from(memory.ptr_size());
    for &(position, arg) in described {
        let at = usize::from(position);
        let Some(&value) = original.get(at) else { continue };
        let iid = |memory: &mut dyn GuestMemory, which: Iid| match which {
            Iid::Of(iid) => iid,
            Iid::At(n) => original.get(usize::from(n)).map_or([0; 16], |&p| if p == 0 { [0; 16] } else { guid_at(memory, p) }),
        };
        let new = match arg {
            Arg::In(which) => {
                let iid = iid(memory, which);
                iface_in(ctx, memory, value, &iid, hop, Some(&mut call.after))
            }
            Arg::Bstr => {
                let copy = bstr_copy(ctx, memory, value);
                if copy != 0 {
                    call.after.push(After::FreeBstr(copy));
                }
                copy
            }
            Arg::SafeArray => match array_copy(ctx, memory, value) {
                Some(copy) if copy != 0 => {
                    call.after.push(After::DestroyArray(copy));
                    copy
                }
                _ => value,
            },
            Arg::Variant if value != 0 => {
                let vsize = variant_size(memory);
                let copy = call.alloc(ctx, memory, vsize);
                copy_bytes(memory, value, copy, vsize);
                variant_in(ctx, memory, copy, hop, &mut call, false);
                copy
            }
            Arg::VariantInline => {
                // Four stack slots of a 32-bit call, the VARIANT's 16 bytes.
                let copy = call.alloc(ctx, memory, 16);
                for i in 0..4 {
                    let word = original.get(at + i).copied().unwrap_or(0) as u32;
                    let _ = memory.write_bytes_at(copy + 4 * i as u64, &word.to_le_bytes());
                }
                variant_in(ctx, memory, copy, hop, &mut call, false);
                for i in 0..4 {
                    if let Some(slot) = call.args.get_mut(at + i) {
                        *slot = u64::from(read_u32(memory, copy + 4 * i as u64));
                    }
                }
                continue;
            }
            Arg::DispParams if value != 0 => disp_params(ctx, memory, value, hop, &mut call),
            Arg::Out(which, inout) if value != 0 => {
                let iid = iid(memory, which);
                let slot = call.alloc(ctx, memory, size as u32);
                let given = inout.then(|| {
                    let mine = read_ptr(memory, value);
                    iface_in(ctx, memory, mine, &iid, hop, None)
                });
                write_ptr(memory, slot, given.unwrap_or(0));
                call.after.push(After::Iface { from: slot, to: value, iid, given });
                slot
            }
            Arg::OutArray(which) => {
                let iid = iid(memory, which);
                call.after.push(After::Items { array: value, count: original.get(1).copied().unwrap_or(0), fetched: original.get(3).copied().unwrap_or(0), iid: Some(iid) });
                value
            }
            Arg::VariantArray => {
                call.after.push(After::Items { array: value, count: original.get(1).copied().unwrap_or(0), fetched: original.get(3).copied().unwrap_or(0), iid: None });
                value
            }
            Arg::BstrOut(inout) if value != 0 => {
                let slot = call.alloc(ctx, memory, size as u32);
                let given = inout.then(|| {
                    let mine = read_ptr(memory, value);
                    bstr_copy(ctx, memory, mine)
                });
                write_ptr(memory, slot, given.unwrap_or(0));
                call.after.push(After::Bstr { from: slot, to: value, given });
                slot
            }
            Arg::VariantOut(inout) if value != 0 => {
                let vsize = variant_size(memory);
                let slot = call.alloc(ctx, memory, vsize);
                if inout {
                    copy_bytes(memory, value, slot, vsize);
                    variant_in(ctx, memory, slot, hop, &mut call, true);
                }
                call.after.push(After::Variant { from: slot, to: value, inout });
                slot
            }
            Arg::SafeArrayOut(inout) if value != 0 => {
                let slot = call.alloc(ctx, memory, size as u32);
                let given = inout.then(|| {
                    let mine = read_ptr(memory, value);
                    array_copy(ctx, memory, mine).unwrap_or(mine)
                });
                write_ptr(memory, slot, given.unwrap_or(0));
                call.after.push(After::Array { from: slot, to: value, given });
                slot
            }
            Arg::Data { size, input, output } if value != 0 => {
                let slot = call.alloc(ctx, memory, u32::from(size));
                if input {
                    copy_bytes(memory, value, slot, u32::from(size));
                }
                if output {
                    call.after.push(After::Data { from: slot, to: value, size: u32::from(size) });
                }
                slot
            }
            _ => value,
        };
        if let Some(slot) = call.args.get_mut(at) {
            *slot = new;
        }
    }
    call
}

/// The call returned `result`: what it gave out had by the caller, the
/// copies made for it freed.
pub fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: Prepared, result: u64, hop: Hop) {
    let size = u64::from(memory.ptr_size());
    let ok = result & 0x8000_0000 == 0;
    for after in call.after {
        match after {
            After::Release(proxy) => proxy::release_proxy(ctx, memory, proxy),
            After::ReleaseDirect(object) => proxy::release_direct(memory, object),
            After::FreeBstr(bstr) => bstr_free(ctx, memory, bstr),
            After::DestroyArray(array) => array_destroy(ctx, memory, array),
            After::Iface { from, to, iid, given } => {
                let got = read_ptr(memory, from);
                match given {
                    // In and out, given back unchanged: the caller keeps its own.
                    Some(given) if got == given => {
                        if proxy::get(ctx, given).is_some_and(|p| p.owner == hop.from) {
                            proxy::release_proxy(ctx, memory, given);
                        }
                    }
                    Some(_) => {
                        // (The callee let the one given go: the caller's
                        // reference with it.)
                        let mine = read_ptr(memory, to);
                        proxy::release_direct(memory, mine);
                        let made = iface_out(ctx, memory, got, &iid, hop);
                        write_ptr(memory, to, made);
                    }
                    None => {
                        let made = if ok { iface_out(ctx, memory, got, &iid, hop) } else { 0 };
                        write_ptr(memory, to, made);
                    }
                }
            }
            After::Bstr { from, to, given } => {
                let got = read_ptr(memory, from);
                // (In and out: the caller's freed, a copy of the callee's
                // its, changed or not.)
                if given.is_some() {
                    let mine = read_ptr(memory, to);
                    bstr_free(ctx, memory, mine);
                }
                let copy = bstr_copy(ctx, memory, got);
                bstr_free(ctx, memory, got);
                write_ptr(memory, to, copy);
            }
            After::Variant { from, to, inout } => {
                if inout {
                    variant_clear(ctx, memory, to);
                }
                variant_out(ctx, memory, from, hop);
                let vsize = variant_size(memory);
                copy_bytes(memory, from, to, vsize);
            }
            After::Array { from, to, given } => {
                let got = read_ptr(memory, from);
                if given == Some(got) {
                    if given != Some(read_ptr(memory, to)) {
                        array_destroy(ctx, memory, got);
                    }
                    continue;
                }
                if given.is_some() {
                    let mine = read_ptr(memory, to);
                    array_destroy(ctx, memory, mine);
                }
                let copy = match array_copy(ctx, memory, got) {
                    Some(copy) => {
                        array_destroy(ctx, memory, got);
                        copy
                    }
                    None => got,
                };
                write_ptr(memory, to, copy);
            }
            After::Data { from, to, size } => copy_bytes(memory, from, to, size),
            After::Items { array, count, fetched, iid } => {
                let n = if fetched != 0 {
                    u64::from(read_u32(memory, fetched))
                } else if result == S_OK {
                    count
                } else {
                    0
                };
                let vsize = variant_size(memory);
                for index in 0..n.min(count).min(4096) {
                    match iid {
                        Some(iid) => {
                            let at = array + index * size;
                            let got = read_ptr(memory, at);
                            let made = iface_out(ctx, memory, got, &iid, hop);
                            write_ptr(memory, at, made);
                        }
                        None => variant_out(ctx, memory, array + index * u64::from(vsize), hop),
                    }
                }
            }
            After::ByRef { from, to, vt, given } => by_ref_back(ctx, memory, from, to, vt, given, hop),
        }
    }
    for at in call.scratch {
        ctx.shared.borrow_mut().heap.free(at);
    }
}

/// The call did not run (its apartment ended): only what was made for it
/// let go.
pub fn discard(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: Prepared) {
    for after in &call.after {
        match *after {
            After::Release(proxy) => proxy::release_proxy(ctx, memory, proxy),
            After::ReleaseDirect(object) => proxy::release_direct(memory, object),
            After::FreeBstr(bstr) => bstr_free(ctx, memory, bstr),
            After::DestroyArray(array) => array_destroy(ctx, memory, array),
            _ => {}
        }
    }
    for at in call.scratch {
        ctx.shared.borrow_mut().heap.free(at);
    }
}

fn copy_bytes(memory: &mut dyn GuestMemory, from: u64, to: u64, size: u32) {
    if let Some(bytes) = memory.read_bytes_at(from, size as usize) {
        let _ = memory.write_bytes_at(to, &bytes);
    }
}

/// An interface `p` of the caller's as the callee has it: its own object
/// when `p` is a proxy of the callee's apartment, else a proxy whose calls
/// run in the caller's (let go after the call when `after` is given, else
/// the callee's to keep).
fn iface_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: u64, iid: &[u8; 16], hop: Hop, after: Option<&mut Vec<After>>) -> u64 {
    if p == 0 {
        return 0;
    }
    if let Some(found) = proxy::get(ctx, p) {
        if found.owner != hop.to {
            return p;
        }
        if found.iid == *iid || *iid == IID_IUNKNOWN {
            if after.is_none() {
                proxy::add_ref_direct(memory, found.real);
            }
            return found.real;
        }
        let (_, interface) = proxy::query_direct(ctx, memory, found.real, iid);
        if interface == 0 {
            return p;
        }
        if let Some(after) = after {
            after.push(After::ReleaseDirect(interface));
        }
        return interface;
    }
    if !proxy::can_proxy(ctx, memory, iid) {
        return p;
    }
    // (The caller's apartment answers the callee's calls through its
    // channel window.)
    super::apartment::open(ctx, memory);
    proxy::add_ref_direct(memory, p);
    let identity = proxy::identity_of(ctx, memory, p);
    let made = proxy::make(ctx, memory, p, identity, hop.from, iid);
    if made == 0 {
        return p;
    }
    if let Some(after) = after {
        after.push(After::Release(made));
    }
    made
}

/// An interface `v` the callee gave out (with a reference) as the caller
/// has it: a proxy of the callee's object, or the caller's own object.
fn iface_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, v: u64, iid: &[u8; 16], hop: Hop) -> u64 {
    if v == 0 {
        return 0;
    }
    if let Some(found) = proxy::get(ctx, v) {
        if found.owner != hop.from {
            return v;
        }
        let real = if found.iid == *iid || *iid == IID_IUNKNOWN {
            proxy::add_ref_direct(memory, found.real);
            found.real
        } else {
            match proxy::query_direct(ctx, memory, found.real, iid) {
                (_, 0) => {
                    proxy::add_ref_direct(memory, found.real);
                    found.real
                }
                (_, interface) => interface,
            }
        };
        proxy::release_proxy(ctx, memory, v);
        return real;
    }
    if !proxy::can_proxy(ctx, memory, iid) {
        return v;
    }
    let identity = proxy::identity_of(ctx, memory, v);
    proxy::make(ctx, memory, v, identity, hop.to, iid)
}

/// A copy of BSTR `b` (0 for NULL).
fn bstr_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, b: u64) -> u64 {
    if b == 0 {
        return 0;
    }
    let bytes = read_u32(memory, b - 4);
    let copy = u64::from(super::win32(ctx, memory, "OLEAUT32.dll", "SysAllocStringByteLen", &[0, bytes]));
    if copy != 0 {
        copy_bytes(memory, b, copy, bytes);
    }
    copy
}

/// A new BSTR of `bytes` (another process's, #1673): 0 when none could be
/// made.
pub fn bstr_new(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u64 {
    let made = u64::from(super::win32(ctx, memory, "OLEAUT32.dll", "SysAllocStringByteLen", &[0, bytes.len() as u32]));
    if made != 0 {
        let _ = memory.write_bytes_at(made, bytes);
    }
    made
}

/// BSTR `b`'s bytes (none for NULL).
pub fn bstr_bytes(memory: &mut dyn GuestMemory, b: u64) -> Vec<u8> {
    if b == 0 {
        return Vec::new();
    }
    let size = read_u32(memory, b - 4);
    memory.read_bytes_at(b, size as usize).unwrap_or_default()
}

pub fn bstr_free(ctx: &ApiContext, memory: &mut dyn GuestMemory, b: u64) {
    if b != 0 {
        super::win32(ctx, memory, "OLEAUT32.dll", "SysFreeString", &[b as u32]);
    }
}

/// OLEAUT32's function `name` (a leaf's): None without it.
fn oleaut(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    if memory.ptr_size() == 8 {
        crate::win32::dlls::registry::call64(ctx, memory, "OLEAUT32.dll", &ImportName::ByName(name.into()), args).flatten().map(|o| o.wide.unwrap_or(u64::from(o.value)))
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        crate::win32::dlls::registry::call32(ctx, memory, "OLEAUT32.dll", name, &narrow, 0).flatten().map(|o| u64::from(o.value))
    }
}

/// A copy of SAFEARRAY `sa` (SafeArrayCopy): None when it cannot be made.
fn array_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, sa: u64) -> Option<u64> {
    if sa == 0 {
        return Some(0);
    }
    let out = ctx.shared.borrow_mut().heap.alloc(8)?;
    let _ = memory.write_bytes_at(u64::from(out), &[0; 8]);
    let hr = oleaut(ctx, memory, "SafeArrayCopy", &[sa, u64::from(out)]);
    let copy = read_ptr(memory, u64::from(out));
    ctx.shared.borrow_mut().heap.free(out);
    (hr == Some(S_OK) && copy != 0).then_some(copy)
}

fn array_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, sa: u64) {
    if sa != 0 {
        let _ = oleaut(ctx, memory, "SafeArrayDestroy", &[sa]);
    }
}

/// The VARIANT at `at` (a copy of the caller's) made the callee's: its
/// BSTR and SAFEARRAY copied, its interface a proxy, a VT_BYREF value a
/// pointer to a copy. `owned`: the callee's to free (an in and out one).
fn variant_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, hop: Hop, call: &mut Prepared, owned: bool) {
    let vt = read_u16(memory, at);
    let value = read_ptr(memory, at + 8);
    if vt & VT_BYREF != 0 {
        by_ref_in(ctx, memory, at, vt & !VT_BYREF, value, hop, call);
        return;
    }
    let new = if vt & VT_ARRAY != 0 {
        match array_copy(ctx, memory, value) {
            Some(copy) if copy != 0 => {
                if !owned {
                    call.after.push(After::DestroyArray(copy));
                }
                copy
            }
            _ => value,
        }
    } else {
        match vt {
            VT_BSTR => {
                let copy = bstr_copy(ctx, memory, value);
                if !owned && copy != 0 {
                    call.after.push(After::FreeBstr(copy));
                }
                copy
            }
            VT_UNKNOWN | VT_DISPATCH => {
                let iid = if vt == VT_UNKNOWN { IID_IUNKNOWN } else { IID_IDISPATCH };
                iface_in(ctx, memory, value, &iid, hop, if owned { None } else { Some(&mut call.after) })
            }
            _ => return,
        }
    };
    write_ptr(memory, at + 8, new);
}

/// The bytes a VT_BYREF value of type `vt` takes.
fn by_ref_size(memory: &dyn GuestMemory, vt: u16) -> u32 {
    match vt {
        16 | 17 => 1,
        2 | 11 | 18 => 2,
        3 | 4 | 10 | 19 | 22 | 23 => 4,
        5 | 6 | 7 | 20 | 21 => 8,
        VT_VARIANT => variant_size(memory),
        14 => 16,
        _ => memory.ptr_size(),
    }
}

/// A VT_BYREF value (`pointer`, of type `vt`) of the VARIANT at `at`: a
/// pointer to a copy of what it points at, written back after the call.
fn by_ref_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, vt: u16, pointer: u64, hop: Hop, call: &mut Prepared) {
    if pointer == 0 {
        return;
    }
    let size = by_ref_size(memory, vt);
    let copy = call.alloc(ctx, memory, size);
    copy_bytes(memory, pointer, copy, size);
    let mine = read_ptr(memory, pointer);
    let given = if vt & VT_ARRAY != 0 {
        array_copy(ctx, memory, mine).unwrap_or(mine)
    } else {
        match vt {
            VT_BSTR => bstr_copy(ctx, memory, mine),
            VT_UNKNOWN | VT_DISPATCH => {
                let iid = if vt == VT_UNKNOWN { IID_IUNKNOWN } else { IID_IDISPATCH };
                iface_in(ctx, memory, mine, &iid, hop, None)
            }
            VT_VARIANT => {
                variant_in(ctx, memory, copy, hop, call, true);
                0
            }
            _ => 0,
        }
    };
    if matches!(vt, VT_BSTR | VT_UNKNOWN | VT_DISPATCH) || vt & VT_ARRAY != 0 {
        write_ptr(memory, copy, given);
    }
    call.after.push(After::ByRef { from: copy, to: pointer, vt, given });
    write_ptr(memory, at + 8, copy);
}

/// A VT_BYREF value's copy at `from` written back to the caller's at `to`.
fn by_ref_back(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64, vt: u16, given: u64, hop: Hop) {
    let got = read_ptr(memory, from);
    if vt & VT_ARRAY != 0 {
        if got != given {
            let mine = read_ptr(memory, to);
            array_destroy(ctx, memory, mine);
            let copy = array_copy(ctx, memory, got).unwrap_or(got);
            if copy != got {
                array_destroy(ctx, memory, got);
            }
            write_ptr(memory, to, copy);
        } else if got != read_ptr(memory, to) {
            array_destroy(ctx, memory, got);
        }
        return;
    }
    match vt {
        VT_BSTR => {
            // The caller's freed, a copy of the callee's its (whether the
            // callee changed it or not).
            let _ = given;
            let mine = read_ptr(memory, to);
            bstr_free(ctx, memory, mine);
            let copy = bstr_copy(ctx, memory, got);
            bstr_free(ctx, memory, got);
            write_ptr(memory, to, copy);
        }
        VT_UNKNOWN | VT_DISPATCH => {
            let iid = if vt == VT_UNKNOWN { IID_IUNKNOWN } else { IID_IDISPATCH };
            if got == given {
                if proxy::get(ctx, given).is_some_and(|p| p.owner == hop.from) {
                    proxy::release_proxy(ctx, memory, given);
                }
                return;
            }
            let mine = read_ptr(memory, to);
            proxy::release_direct(memory, mine);
            let made = iface_out(ctx, memory, got, &iid, hop);
            write_ptr(memory, to, made);
        }
        VT_VARIANT => {
            variant_clear(ctx, memory, to);
            variant_out(ctx, memory, from, hop);
            let vsize = variant_size(memory);
            copy_bytes(memory, from, to, vsize);
        }
        _ => {
            let size = by_ref_size(memory, vt);
            copy_bytes(memory, from, to, size);
        }
    }
}

/// The VARIANT at `at` the callee gave out made the caller's: its BSTR and
/// SAFEARRAY copies (the callee's freed), its interface a proxy.
fn variant_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, hop: Hop) {
    let vt = read_u16(memory, at);
    let value = read_ptr(memory, at + 8);
    if vt & VT_BYREF != 0 {
        return;
    }
    let new = if vt & VT_ARRAY != 0 {
        match array_copy(ctx, memory, value) {
            Some(copy) => {
                array_destroy(ctx, memory, value);
                copy
            }
            None => value,
        }
    } else {
        match vt {
            VT_BSTR => {
                let copy = bstr_copy(ctx, memory, value);
                bstr_free(ctx, memory, value);
                copy
            }
            VT_UNKNOWN | VT_DISPATCH => {
                let iid = if vt == VT_UNKNOWN { IID_IUNKNOWN } else { IID_IDISPATCH };
                iface_out(ctx, memory, value, &iid, hop)
            }
            _ => return,
        }
    };
    write_ptr(memory, at + 8, new);
}

/// VariantClear of the caller's VARIANT at `at` (before an in and out one
/// is written back).
fn variant_clear(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) {
    let vt = read_u16(memory, at);
    let value = read_ptr(memory, at + 8);
    if vt & VT_BYREF != 0 {
        return;
    }
    if vt & VT_ARRAY != 0 {
        array_destroy(ctx, memory, value);
    } else {
        match vt {
            VT_BSTR => bstr_free(ctx, memory, value),
            VT_UNKNOWN | VT_DISPATCH => proxy::release_direct(memory, value),
            _ => {}
        }
    }
    let _ = memory.write_bytes_at(at, &[0; 2]);
}

/// IDispatch::Invoke's DISPPARAMS at `at` as the callee gets it: a copy,
/// with copies of its VARIANTs and named arguments.
fn disp_params(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, hop: Hop, call: &mut Prepared) -> u64 {
    let size = u64::from(memory.ptr_size());
    let args = read_ptr(memory, at);
    let named = read_ptr(memory, at + size);
    let count = read_u32(memory, at + 2 * size).min(1024);
    let named_count = read_u32(memory, at + 2 * size + 4).min(1024);
    let copy = call.alloc(ctx, memory, 2 * size as u32 + 8);
    let variants = if args != 0 && count > 0 {
        let vsize = variant_size(memory);
        let bytes = vsize;
        let variants = call.alloc(ctx, memory, bytes * count);
        copy_bytes(memory, args, variants, bytes * count);
        for index in 0..u64::from(count) {
            variant_in(ctx, memory, variants + index * u64::from(bytes), hop, call, false);
        }
        variants
    } else {
        args
    };
    let names = if named != 0 && named_count > 0 {
        let names = call.alloc(ctx, memory, 4 * named_count);
        copy_bytes(memory, named, names, 4 * named_count);
        names
    } else {
        named
    };
    write_ptr(memory, copy, variants);
    write_ptr(memory, copy + size, names);
    let _ = memory.write_bytes_at(copy + 2 * size, &count.to_le_bytes());
    let _ = memory.write_bytes_at(copy + 2 * size + 4, &named_count.to_le_bytes());
    copy
}

#[cfg(test)]
#[path = "proxyargs_tests.rs"]
mod tests;
