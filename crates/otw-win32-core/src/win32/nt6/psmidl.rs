//! The methods of an interface a MIDL-generated proxy/stub DLL marshals
//! (#1672): what a proxy has to know of each to call it (`psreg::Layout`),
//! read from the DLL's own description, as Microsoft's RPC NDR format
//! string documentation lays it out.
//!
//! Such a DLL (`ProxyStubClsid32` naming a class whose `InprocServer32` is
//! the DLL, written by its `NdrDllRegisterProxy`) hands RPCRT4 its
//! `ProxyFileInfo` list whenever COM asks it for its factory
//! (`DllGetClassObject` → `NdrDllGetClassObject(clsid, riid, &factory,
//! list, &class, ...)`) or registers (`NdrDllRegisterProxy(module, list,
//! &class)`). Each `ProxyFileInfo` names its interfaces' stub vtables
//! (`CInterfaceStubVtbl`: the IID, the `MIDL_SERVER_INFO`, the method
//! count); the server info gives the stub descriptor (`MIDL_STUB_DESC`:
//! the type format string, its `Version`, 0x20000 and up for `/Oicf`),
//! the procedure format string and, by vtable slot, each method's offset
//! in it ((unsigned short)-1: a method of the interface delegated to, the
//! `pDelegatedIIDs` entry, IDispatch's for a dual one).
//!
//! A procedure's header: the handle type, the Oi flags (`Oi_HAS_RPCFLAGS`
//! 0x08: four bytes of RPC flags follow), the procedure number and the
//! stack size: every argument's bytes, `this` and the return value
//! included. A handle type of 0 (an explicit handle) is followed by its
//! description. With `/Oif` and `/Oicf` (a stub descriptor's Version
//! 0x20000 and up) come the buffer sizes, the Oi2 flags (`HasReturn` 0x04,
//! `HasExtensions` 0x40) and the parameter count; with extensions their
//! size first (a 64-bit DLL's has the floating-point argument mask at
//! offset 8, two bits an argument, `this` first); then each parameter:
//! its attributes (`IsIn` 0x08, `IsOut` 0x10, `IsReturn` 0x20,
//! `IsBasetype` 0x40, `IsSimpleRef` 0x100), its stack offset and its base
//! type or the offset of its type in the type format string. An `/Oi`
//! procedure lists its parameters after the header in the older form
//! (`FC_IN_PARAM_BASETYPE`, `FC_RETURN_PARAM_BASETYPE` and the base type;
//! the others with their size in stack slots and a type offset), `this`
//! not among them.
//!
//! A 32-bit method takes its arguments off the stack: the return value's
//! stack offset is how many bytes (the stack size, without it, when there
//! is none). Its parameters also say which are interfaces (`FC_IP`, its
//! IID constant or named by another parameter, `iid_is`), in or out
//! through a reference pointer, and which point at a plain value: what the
//! proxy marshals (`proxyargs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::psreg::{Arg, Args, Iid, Layout, Shape};
use crate::win32::{ApiContext, GuestMemory};

/// IID_IPSFactoryBuffer {D5F569D0-593B-101A-B569-08002B2DBF7A}: what COM
/// asks a proxy DLL's class object for.
const IID_IPSFACTORYBUFFER: [u8; 16] = [0xd0, 0x69, 0xf5, 0xd5, 0x3b, 0x59, 0x1a, 0x10, 0xb5, 0x69, 0x08, 0x00, 0x2b, 0x2d, 0xbf, 0x7a];

/// The `/Oicf` stub descriptors' versions start here.
const OICF_VERSION: u32 = 0x2_0000;

const OI_HAS_RPCFLAGS: u8 = 0x08;
const HAS_RETURN: u8 = 0x04;
const HAS_EXTENSIONS: u8 = 0x40;

const IS_IN: u16 = 0x08;
const IS_OUT: u16 = 0x10;
const IS_RETURN: u16 = 0x20;
const IS_BASETYPE: u16 = 0x40;
const IS_SIMPLE_REF: u16 = 0x100;

const FC_FLOAT: u8 = 0x0a;
const FC_DOUBLE: u8 = 0x0c;
const FC_STRUCT: u8 = 0x15;
const FC_RP: u8 = 0x11;
const FC_FP: u8 = 0x14;
const FC_IP: u8 = 0x2f;
const FC_IN_PARAM_BASETYPE: u8 = 0x4e;
const FC_RETURN_PARAM: u8 = 0x52;
const FC_RETURN_PARAM_BASETYPE: u8 = 0x53;
const FC_CONSTANT_IID: u8 = 0x5a;
const FC_SIMPLE_POINTER: u8 = 0x08;

/// The proxy file lists the process's proxy DLLs handed RPCRT4, by the
/// class that makes their proxies.
#[derive(Debug, Default)]
pub struct ProxyLists {
    by_class: BTreeMap<[u8; 16], u64>,
}

/// `list` (a `ProxyFileInfo` list) is the one of class `clsid`'s DLL.
pub fn record(ctx: &ApiContext, clsid: [u8; 16], list: u64) {
    if list != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<ProxyLists>().by_class.insert(clsid, list);
    }
}

fn recorded(ctx: &ApiContext, clsid: &[u8; 16]) -> Option<u64> {
    ctx.shared.borrow().ext.find::<ProxyLists>()?.by_class.get(clsid).copied()
}

/// The proxy file list of class `clsid`'s DLL: the one it handed RPCRT4,
/// else its class object asked for (as COM does to make a proxy), which
/// hands it over.
pub fn list_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16]) -> Option<u64> {
    if let Some(list) = recorded(ctx, clsid) {
        return Some(list);
    }
    let scratch = ctx.shared.borrow_mut().heap.alloc(32)?;
    let at = u64::from(scratch);
    let _ = memory.write_bytes_at(at, &IID_IPSFACTORYBUFFER);
    super::typeinfo::write_ptr(memory, at + 16, 0);
    let hr = crate::win32::com::get_class_object(ctx, memory, clsid, at, at + 16);
    let factory = super::typeinfo::read_ptr(memory, at + 16);
    ctx.shared.borrow_mut().heap.free(scratch);
    if hr == 0 && factory != 0 {
        super::proxy::release_direct(memory, factory);
    }
    recorded(ctx, clsid)
}

fn ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    super::typeinfo::read_ptr(memory, at)
}

fn u16_at(memory: &mut dyn GuestMemory, at: u64) -> u16 {
    memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> Option<[u8; 16]> {
    memory.read_bytes_at(at, 16)?.try_into().ok()
}

/// One interface of a proxy file list: its stub vtable, and the IID its
/// file delegates its first methods to.
struct Found {
    stub: u64,
    delegated: Option<[u8; 16]>,
}

fn find(memory: &mut dyn GuestMemory, list: u64, iid: &[u8; 16]) -> Option<Found> {
    let p = u64::from(memory.ptr_size());
    for file_index in 0..256 {
        let file = ptr(memory, list + file_index * p);
        if file == 0 {
            break;
        }
        let stubs = ptr(memory, file + p);
        let delegates = ptr(memory, file + 3 * p);
        let size = u16_at(memory, file + 5 * p);
        for index in 0..u64::from(size) {
            let stub = ptr(memory, stubs + index * p);
            if stub == 0 {
                continue;
            }
            let iid_at = ptr(memory, stub);
            if guid_at(memory, iid_at).as_ref() != Some(iid) {
                continue;
            }
            let delegated = if delegates == 0 {
                None
            } else {
                let at = ptr(memory, delegates + index * p);
                if at == 0 {
                    None
                } else {
                    guid_at(memory, at)
                }
            };
            return Some(Found { stub, delegated });
        }
    }
    None
}

/// What list `list` says of interface `iid`'s methods (the slots of its
/// methods it delegates None), and the IID it delegates to.
pub fn layout(memory: &mut dyn GuestMemory, list: u64, iid: &[u8; 16]) -> Option<(Layout, Option<[u8; 16]>)> {
    let found = find(memory, list, iid)?;
    let p = u64::from(memory.ptr_size());
    let server = ptr(memory, found.stub + p);
    let count = u32_at(memory, found.stub + 2 * p).min(super::proxy::SLOTS as u32) as usize;
    if server == 0 {
        return None;
    }
    let desc = ptr(memory, server);
    let procs = ptr(memory, server + 2 * p);
    let offsets = ptr(memory, server + 3 * p);
    if procs == 0 || offsets == 0 {
        return None;
    }
    let (types, version) = if desc == 0 { (0, 0) } else { (ptr(memory, desc + 8 * p), u32_at(memory, desc + 9 * p + 4)) };
    let oicf = version >= OICF_VERSION;
    let mut layout = Layout { methods: vec![None; count.max(3)], args: vec![Vec::new(); count.max(3)], whole: vec![false; count.max(3)] };
    for slot in 3..count {
        let offset = u16_at(memory, offsets + 2 * slot as u64);
        if offset == 0xFFFF {
            continue;
        }
        if let Some((shape, args, whole)) = procedure(memory, procs + u64::from(offset), types, oicf) {
            layout.methods[slot] = Some(shape);
            layout.args[slot] = args;
            layout.whole[slot] = whole;
        }
    }
    Some((layout, found.delegated))
}

/// The bytes a value of base type `fc` takes in memory (a pointer-sized
/// integer's: `p`).
fn base_size(fc: u8, p: u8) -> u8 {
    match fc {
        0x01..=0x04 => 1,
        0x05..=0x07 => 2,
        0x0b | FC_DOUBLE => 8,
        0xb8 | 0xb9 => p,
        _ => 4,
    }
}

/// The stack bytes a base type takes in a call (a slot, a double or a
/// hyper two of a 32-bit one).
fn base_stack(fc: u8, p: u8) -> u64 {
    u64::from(base_size(fc, p).max(p))
}

/// One procedure's shape and arguments, from its format string at `at`,
/// and whether its every argument is a value or among them.
fn procedure(memory: &mut dyn GuestMemory, at: u64, types: u64, oicf: bool) -> Option<(Shape, Args, bool)> {
    let p = memory.ptr_size() as u8;
    let bytes = memory.read_bytes_at(at, 24)?;
    let flags = bytes[1];
    let mut i = 2usize;
    if flags & OI_HAS_RPCFLAGS != 0 {
        i += 4;
    }
    let stack = u64::from(u16::from_le_bytes([bytes[i + 2], bytes[i + 3]]));
    i += 4;
    // An explicit handle's description: FC_BIND_PRIMITIVE 4 bytes,
    // FC_BIND_GENERIC and FC_BIND_CONTEXT 6.
    if bytes[0] == 0 {
        i += if bytes[i] == 0x32 { 4 } else { 6 };
    }
    let mut floats = [false; 4];
    let mut args = Args::new();
    // Where the return value is: what a 32-bit method takes off the stack
    // ends there.
    let mut returned: Option<u64> = None;
    let mut whole = true;
    if oicf {
        let header = memory.read_bytes_at(at + i as u64, 6)?;
        let (oi2, count) = (header[4], usize::from(header[5]));
        let mut at = at + i as u64 + 6;
        if oi2 & HAS_EXTENSIONS != 0 {
            let ext = memory.read_bytes_at(at, 10)?;
            if p == 8 && ext[0] >= 10 {
                let mask = u16::from_le_bytes([ext[8], ext[9]]);
                for (position, float) in floats.iter_mut().enumerate() {
                    *float = (mask >> (2 * position)) & 3 != 0;
                }
            }
            at += u64::from(ext[0]);
        }
        for _ in 0..count.min(64) {
            let param = memory.read_bytes_at(at, 6)?;
            at += 6;
            let attr = u16::from_le_bytes([param[0], param[1]]);
            let offset = u64::from(u16::from_le_bytes([param[2], param[3]]));
            let position = offset / u64::from(p);
            if attr & IS_RETURN != 0 {
                returned = Some(offset);
                continue;
            }
            let Ok(at_position) = u8::try_from(position) else { continue };
            let input = attr & IS_IN != 0;
            let output = attr & IS_OUT != 0;
            if attr & IS_BASETYPE != 0 {
                let fc = param[4];
                if attr & IS_SIMPLE_REF != 0 {
                    args.push((at_position, Arg::Data { size: base_size(fc, p), input, output }));
                } else if p == 8 && matches!(fc, FC_FLOAT | FC_DOUBLE) && position < 4 {
                    floats[position as usize] = true;
                }
                continue;
            }
            let type_offset = u64::from(u16::from_le_bytes([param[4], param[5]]));
            if types == 0 {
                whole = false;
                continue;
            }
            // A simple structure by reference (a REFIID): its bytes.
            if attr & IS_SIMPLE_REF != 0 {
                if let Some(head) = memory.read_bytes_at(types + type_offset, 4).filter(|h| h[0] == FC_STRUCT) {
                    if let Ok(size) = u8::try_from(u16::from_le_bytes([head[2], head[3]])) {
                        args.push((at_position, Arg::Data { size, input, output }));
                        continue;
                    }
                }
            }
            match typed(memory, types, type_offset, input, output) {
                Some(arg) => args.push((at_position, arg)),
                None => whole = false,
            }
        }
        if oi2 & HAS_RETURN == 0 {
            returned = None;
        }
    } else {
        // The older parameters, `this` before them.
        let mut offset = u64::from(p);
        let mut at = at + i as u64;
        for _ in 0..64 {
            if offset >= stack {
                break;
            }
            let param = memory.read_bytes_at(at, 4)?;
            match param[0] {
                FC_IN_PARAM_BASETYPE | FC_RETURN_PARAM_BASETYPE => {
                    if param[0] == FC_RETURN_PARAM_BASETYPE {
                        returned = Some(offset);
                    }
                    offset += base_stack(param[1], p);
                    at += 2;
                }
                kind => {
                    if kind == FC_RETURN_PARAM {
                        returned = Some(offset);
                    }
                    // (Its types are not read: not carried to another
                    // process.)
                    whole = false;
                    offset += u64::from(param[1]) * u64::from(p);
                    at += 4;
                }
            }
        }
    }
    let end = returned.unwrap_or(stack);
    let slots = u16::try_from(end.div_ceil(u64::from(p))).ok()?.max(1);
    Some((Shape { slots, floats }, args, whole))
}

/// What a parameter of the type at `offset` in the type format string is
/// to a proxy, if more than a value.
fn typed(memory: &mut dyn GuestMemory, types: u64, offset: u64, input: bool, output: bool) -> Option<Arg> {
    let at = types + offset;
    let head = memory.read_bytes_at(at, 4)?;
    match head[0] {
        FC_IP if !output => Some(Arg::In(interface(memory, at)?)),
        FC_RP..=FC_FP => {
            if head[1] & FC_SIMPLE_POINTER != 0 {
                return Some(Arg::Data { size: base_size(head[2], memory.ptr_size() as u8), input, output });
            }
            let relative = i64::from(i16::from_le_bytes([head[2], head[3]]));
            let target = (at as i64 + 2 + relative) as u64;
            let kind = memory.read_bytes_at(target, 1)?[0];
            (kind == FC_IP && output).then(|| interface(memory, target).map(|iid| Arg::Out(iid, input))).flatten()
        }
        _ => None,
    }
}

/// The IID of the interface pointer described at `at` (FC_IP): a constant
/// one, or the one another parameter points at (`iid_is`: its stack offset
/// in the correlation descriptor).
fn interface(memory: &mut dyn GuestMemory, at: u64) -> Option<Iid> {
    let bytes = memory.read_bytes_at(at, 18)?;
    if bytes[1] == FC_CONSTANT_IID {
        return Some(Iid::Of(bytes[2..18].try_into().ok()?));
    }
    let offset = u16::from_le_bytes([bytes[4], bytes[5]]);
    u8::try_from(u32::from(offset) / memory.ptr_size()).ok().map(Iid::At)
}

#[cfg(test)]
#[path = "psmidl_tests.rs"]
mod tests;
