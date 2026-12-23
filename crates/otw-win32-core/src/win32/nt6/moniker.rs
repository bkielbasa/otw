//! OLE32's system monikers (#1623): file, item, anti, class, pointer, new
//! and generic composite monikers, and their IMoniker methods, as measured
//! on Windows (`scripts/windows-oracle/ole1624.c`, the `mk` lines of
//! `testdata/ole1624-windows.txt`).
//!
//! Each moniker is an object of OTW's (one vtable for every kind, its
//! state here by address); a moniker of the program's (a part of a
//! composite, a moniker to the left) is called through its own vtable, at
//! its whole address. What every kind answers:
//!
//! - display names: a file's path, an item's delimiter and item,
//!   `\..` for each anti moniker, `clsid:GUID:` (no braces), `new:{GUID}`,
//!   a composite's parts' names one after another; a pointer moniker has
//!   none (E_NOTIMPL); without a bind context only the new moniker gives
//!   one (E_INVALIDARG);
//! - Hash: `h * 3 ^ c` over the upper-case text of a file's path and an
//!   item's item (not its delimiter); a class's and a new moniker's
//!   CLSID's first DWORD; 0x80000000 | the count of an anti moniker; the
//!   low half of a pointer moniker's object; a composite's parts' hashes
//!   XORed;
//! - IsEqual: items whatever their delimiter and case, classes by CLSID,
//!   pointers by object, composites part by part;
//! - Reduce: itself (MK_S_REDUCED_TO_SELF); Inverse: an anti moniker (a
//!   composite: its parts' inverses in reverse), MK_E_NOINVERSE for anti
//!   monikers; Enum: none (S_OK, NULL; a pointer moniker E_NOTIMPL), a
//!   composite's parts;
//! - ComposeWith: an anti moniker to the right takes a file, item, class
//!   or pointer moniker away (S_OK, NULL); a relative file path to the
//!   right of a file is one file moniker; anything else is a generic
//!   composite, MK_E_NEEDGENERIC when only a non-generic one is asked for;
//!   CreateGenericComposite composes the parts where the two meet first.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

pub(super) const S_OK: u64 = 0;
pub(super) const S_FALSE: u64 = 1;
pub(super) const E_NOTIMPL: u64 = 0x8000_4001;
pub(super) const E_NOINTERFACE: u64 = 0x8000_4002;
pub(super) const E_UNEXPECTED: u64 = 0x8000_FFFF;
pub(super) const E_INVALIDARG: u64 = 0x8007_0057;
pub(super) const E_OUTOFMEMORY: u64 = 0x8007_000E;
pub(super) const MK_E_NEEDGENERIC: u64 = 0x8004_01E2;
pub(super) const MK_S_REDUCED_TO_SELF: u64 = 0x0004_01E2;
pub(super) const MK_E_NOINVERSE: u64 = 0x8004_01EC;
pub(super) const MK_E_NOPREFIX: u64 = 0x8004_01EE;
pub(super) const MK_S_ME: u64 = 0x0004_01E4;
pub(super) const MK_S_HIM: u64 = 0x0004_01E5;
pub(super) const MK_S_US: u64 = 0x0004_01E6;
pub(super) const MK_E_NOTBINDABLE: u64 = 0x8004_01E8;

const fn system(n: u8) -> [u8; 16] {
    [n, 3, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
pub const CLSID_FILE_MONIKER: [u8; 16] = system(0x03);
pub const CLSID_ITEM_MONIKER: [u8; 16] = system(0x04);
pub const CLSID_ANTI_MONIKER: [u8; 16] = system(0x05);
pub const CLSID_POINTER_MONIKER: [u8; 16] = system(0x06);
pub const CLSID_COMPOSITE_MONIKER: [u8; 16] = system(0x09);
pub const CLSID_CLASS_MONIKER: [u8; 16] = system(0x1A);
/// {ECABAFC6-7F19-11D2-978E-0000F8757E2A}
pub const CLSID_NEW_MONIKER: [u8; 16] = [0xC6, 0xAF, 0xAB, 0xEC, 0x19, 0x7F, 0xD2, 0x11, 0x97, 0x8E, 0, 0, 0xF8, 0x75, 0x7E, 0x2A];

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IMONIKER: [u8; 16] = [0x0F, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IPERSIST: [u8; 16] = [0x0C, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IPERSISTSTREAM: [u8; 16] = [0x09, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IENUMMONIKER: [u8; 16] = [0x02, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// IMoniker's methods, in its vtable's order.
pub const METHODS: &[&str] = &[
    "Mk_QueryInterface",
    "Mk_AddRef",
    "Mk_Release",
    "Mk_GetClassID",
    "Mk_IsDirty",
    "Mk_Load",
    "Mk_Save",
    "Mk_GetSizeMax",
    "Mk_BindToObject",
    "Mk_BindToStorage",
    "Mk_Reduce",
    "Mk_ComposeWith",
    "Mk_Enum",
    "Mk_IsEqual",
    "Mk_Hash",
    "Mk_IsRunning",
    "Mk_GetTimeOfLastChange",
    "Mk_Inverse",
    "Mk_CommonPrefixWith",
    "Mk_RelativePathTo",
    "Mk_GetDisplayName",
    "Mk_ParseDisplayName",
    "Mk_IsSystemMoniker",
];

/// IEnumMoniker's methods (a composite's Enum).
pub const ENUM_METHODS: &[&str] = &["MkEnum_QueryInterface", "MkEnum_AddRef", "MkEnum_Release", "MkEnum_Next", "MkEnum_Skip", "MkEnum_Reset", "MkEnum_Clone"];

/// What a moniker names.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A path (`..\` for each anti moniker it starts with, as made), and
    /// how many bytes its last Save wrote (GetSizeMax counts them after).
    File { path: Vec<u16>, saved: Option<u32> },
    /// CreateItemMoniker's delimiter and item (NULL ones kept as such).
    Item { delim: Option<Vec<u16>>, item: Option<Vec<u16>> },
    /// `count` anti monikers (one made; more only loaded).
    Anti(u32),
    Class([u8; 16]),
    /// The program's object, held.
    Pointer(u64),
    /// `new:`: the class, and the ProgID or GUID text it was named by.
    New { clsid: [u8; 16], name: Vec<u16> },
    /// The parts, each held (OTW's monikers or the program's).
    Composite(Vec<u64>),
}

impl Kind {
    pub fn clsid(&self) -> [u8; 16] {
        match self {
            Kind::File { .. } => CLSID_FILE_MONIKER,
            Kind::Item { .. } => CLSID_ITEM_MONIKER,
            Kind::Anti(_) => CLSID_ANTI_MONIKER,
            Kind::Class(_) => CLSID_CLASS_MONIKER,
            Kind::Pointer(_) => CLSID_POINTER_MONIKER,
            Kind::New { .. } => CLSID_NEW_MONIKER,
            Kind::Composite(_) => CLSID_COMPOSITE_MONIKER,
        }
    }

    /// IsSystemMoniker's MKSYS (MKSYS_NONE for the new moniker).
    pub fn mksys(&self) -> u32 {
        match self {
            Kind::Composite(_) => 1,
            Kind::File { .. } => 2,
            Kind::Anti(_) => 3,
            Kind::Item { .. } => 4,
            Kind::Pointer(_) => 5,
            Kind::Class(_) => 7,
            Kind::New { .. } => 0,
        }
    }

    /// The moniker CoCreateInstance makes of a system moniker's class, as
    /// Load fills it.
    pub fn empty_of(clsid: &[u8; 16]) -> Option<Kind> {
        Some(match *clsid {
            CLSID_FILE_MONIKER => Kind::File { path: Vec::new(), saved: None },
            CLSID_ITEM_MONIKER => Kind::Item { delim: None, item: None },
            CLSID_ANTI_MONIKER => Kind::Anti(1),
            CLSID_CLASS_MONIKER => Kind::Class([0; 16]),
            CLSID_POINTER_MONIKER => Kind::Pointer(0),
            CLSID_NEW_MONIKER => Kind::New { clsid: [0; 16], name: Vec::new() },
            CLSID_COMPOSITE_MONIKER => Kind::Composite(Vec::new()),
            _ => return None,
        })
    }
}

#[derive(Debug)]
struct Object {
    kind: Kind,
    refs: u32,
}

#[derive(Debug)]
struct Enumerator {
    parts: Vec<u64>,
    at: usize,
    refs: u32,
}

/// The process's monikers and enumerators, by address.
#[derive(Debug, Default)]
pub struct Monikers {
    objects: BTreeMap<u64, Object>,
    enums: BTreeMap<u64, Enumerator>,
    vtable: u64,
    enum_vtable: u64,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "Mk_AddRef" | "Mk_Release" | "Mk_IsDirty" | "MkEnum_AddRef" | "MkEnum_Release" | "MkEnum_Reset" => 1,
        "CreateAntiMoniker" => 1,
        "Mk_GetClassID" | "Mk_Load" | "Mk_GetSizeMax" | "Mk_IsEqual" | "Mk_Hash" | "Mk_Inverse" | "Mk_IsSystemMoniker" | "MkEnum_Skip" | "MkEnum_Clone" => 2,
        "CreateClassMoniker" | "CreatePointerMoniker" | "CreateFileMoniker" => 2,
        "Mk_QueryInterface" | "Mk_Save" | "Mk_Enum" | "Mk_CommonPrefixWith" | "Mk_RelativePathTo" | "MkEnum_QueryInterface" => 3,
        "CreateItemMoniker" | "CreateGenericComposite" => 3,
        "Mk_ComposeWith" | "Mk_IsRunning" | "Mk_GetTimeOfLastChange" | "Mk_GetDisplayName" | "MkEnum_Next" => 4,
        "BindMoniker" | "CoGetObject" => 4,
        "Mk_BindToObject" | "Mk_BindToStorage" | "Mk_Reduce" => 5,
        "Mk_ParseDisplayName" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if let Some(method) = name.strip_prefix("MkEnum_") {
        return Some(enum_method(ctx, memory, method, a));
    }
    if let Some(method) = name.strip_prefix("Mk_") {
        return Some(method_call(ctx, memory, method, a));
    }
    Some(match name {
        "CreateFileMoniker" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let path = super::guidstr::read_wide(memory, a[0]);
            out_new(ctx, memory, a[1], Kind::File { path, saved: None })
        }
        // (delimiter, item, &moniker): either may be NULL.
        "CreateItemMoniker" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let text = |memory: &mut dyn GuestMemory, at: u64| (at != 0).then(|| super::guidstr::read_wide(memory, at));
            let (delim, item) = (text(memory, a[0]), text(memory, a[1]));
            out_new(ctx, memory, a[2], Kind::Item { delim, item })
        }
        "CreateAntiMoniker" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            out_new(ctx, memory, a[0], Kind::Anti(1))
        }
        "CreateClassMoniker" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid_at(memory, a[0]);
            out_new(ctx, memory, a[1], Kind::Class(clsid))
        }
        // (object, &moniker): the object held (one of NULL too).
        "CreatePointerMoniker" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            if a[0] != 0 {
                add_ref(ctx, memory, a[0]);
            }
            out_new(ctx, memory, a[1], Kind::Pointer(a[0]))
        }
        "CreateGenericComposite" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            match super::moniker_compose::generic(ctx, memory, a[0], a[1]) {
                Ok(moniker) => {
                    write_ptr(memory, a[2], moniker);
                    S_OK
                }
                Err(hr) => {
                    write_ptr(memory, a[2], 0);
                    hr
                }
            }
        }
        "BindMoniker" => super::moniker_bind::bind_moniker(ctx, memory, a[0], a[1] as u32, a[2], a[3]),
        "CoGetObject" => super::moniker_bind::co_get_object(ctx, memory, a[0], a[1], a[2], a[3]),
        _ => return None,
    })
}

pub(super) fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// A new moniker written at `out`: S_OK, or E_OUTOFMEMORY (NULL).
fn out_new(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, kind: Kind) -> u64 {
    let moniker = new(ctx, memory, kind);
    write_ptr(memory, out, moniker);
    if moniker == 0 {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// The table of `names`' entry points, made once (`slot`: where it is kept).
fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &[&str], slot: fn(&mut Monikers) -> &mut u64) -> u64 {
    let existing = *slot(ctx.shared.borrow_mut().ext.get_mut::<Monikers>());
    if existing != 0 {
        return existing;
    }
    let size = memory.ptr_size();
    let Some(table) = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32) else { return 0 };
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    *slot(ctx.shared.borrow_mut().ext.get_mut::<Monikers>()) = u64::from(table);
    u64::from(table)
}

/// A new moniker of `kind`, one reference: its address, or 0. (What it
/// holds is the caller's to have AddRef'd.)
pub fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u64 {
    let table = vtable(ctx, memory, METHODS, |m| &mut m.vtable);
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size() + 8) else { return 0 };
    let at = u64::from(at);
    write_ptr(memory, at, table);
    ctx.shared.borrow_mut().ext.get_mut::<Monikers>().objects.insert(at, Object { kind, refs: 1 });
    at
}

/// CoCreateInstance(clsid, outer, iid, &out) of a system moniker's class:
/// an empty moniker of it (what Load fills, as OleLoadFromStream does).
/// None: not such a class.
pub fn create_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], outer: u64, iid: u64, out: u64) -> Option<u64> {
    let kind = Kind::empty_of(clsid)?;
    if out == 0 {
        return Some(E_INVALIDARG);
    }
    write_ptr(memory, out, 0);
    if outer != 0 {
        return Some(0x8004_0110); // CLASS_E_NOAGGREGATION
    }
    let moniker = new(ctx, memory, kind);
    if moniker == 0 {
        return Some(E_OUTOFMEMORY);
    }
    let hr = method_call(ctx, memory, "QueryInterface", &[moniker, iid, out]);
    release(ctx, memory, moniker);
    Some(hr)
}

/// The kind of moniker `object` is, if it is one of OTW's.
pub fn kind_of(ctx: &ApiContext, object: u64) -> Option<Kind> {
    ctx.shared.borrow().ext.find::<Monikers>()?.objects.get(&object).map(|o| o.kind.clone())
}

pub(super) fn set_kind(ctx: &ApiContext, object: u64, kind: Kind) {
    if let Some(o) = ctx.shared.borrow_mut().ext.get_mut::<Monikers>().objects.get_mut(&object) {
        o.kind = kind;
    }
}

/// A file moniker's path (CreateFileMoniker's), if `object` is one.
pub fn file_path(ctx: &ApiContext, object: u64) -> Option<Vec<u16>> {
    match kind_of(ctx, object)? {
        Kind::File { path, .. } => Some(path),
        _ => None,
    }
}

/// AddRef of any object: OTW's monikers here, the program's through its
/// vtable.
pub(super) fn add_ref(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if object == 0 {
        return;
    }
    let ours = ctx.shared.borrow_mut().ext.get_mut::<Monikers>().objects.get_mut(&object).map(|o| o.refs += 1).is_some();
    if !ours {
        let _ = call_method(memory, object, 1, &[]);
    }
}

/// Release of any object; a moniker of OTW's let go of at none, with what
/// it holds.
pub(super) fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u64 {
    if object == 0 {
        return 0;
    }
    let left = {
        let mut shared = ctx.shared.borrow_mut();
        let monikers = shared.ext.get_mut::<Monikers>();
        match monikers.objects.get_mut(&object) {
            Some(o) => {
                o.refs = o.refs.saturating_sub(1);
                Some((o.refs, if o.refs == 0 { monikers.objects.remove(&object).map(|o| o.kind) } else { None }))
            }
            None => None,
        }
    };
    let Some((refs, gone)) = left else {
        return call_method(memory, object, 2, &[]).unwrap_or(0) & 0xFFFF_FFFF;
    };
    match gone {
        Some(Kind::Composite(parts)) => {
            for part in parts {
                release(ctx, memory, part);
            }
        }
        Some(Kind::Pointer(target)) if target != 0 => {
            let _ = call_method(memory, target, 2, &[]);
        }
        _ => {}
    }
    if refs == 0 && object < 1 << 32 {
        ctx.shared.borrow_mut().heap.free(object as u32);
    }
    u64::from(refs)
}

/// A moniker's parts: a composite's of OTW's, else itself.
pub(super) fn parts(ctx: &ApiContext, object: u64) -> Vec<u64> {
    match kind_of(ctx, object) {
        Some(Kind::Composite(parts)) => parts,
        _ => vec![object],
    }
}

/// A guest copy of `bytes` (freed by the caller), or 0.
pub(super) fn guest_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(1) as u32) else { return 0 };
    let _ = memory.write_bytes(at, bytes);
    u64::from(at)
}

pub(super) fn free(ctx: &ApiContext, at: u64) {
    if at != 0 && at < 1 << 32 {
        ctx.shared.borrow_mut().heap.free(at as u32);
    }
}

/// `text` as a NUL-terminated UTF-16 string, CoTaskMemAlloc'ed.
pub(super) fn task_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u16]) -> u64 {
    let bytes: Vec<u8> = text.iter().copied().chain([0]).flat_map(u16::to_le_bytes).collect();
    guest_bytes(ctx, memory, &bytes)
}

/// Method `slot` of any moniker: OTW's called here, the program's
/// through its vtable. (The HRESULT's 32 bits.)
pub(super) fn method_or_ours(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    if kind_of(ctx, object).is_some() {
        if let Some(name) = METHODS.get(slot as usize) {
            let mut all = vec![object];
            all.extend_from_slice(args);
            all.resize(arg_count(name).unwrap_or(all.len()).max(all.len()), 0);
            return method_call(ctx, memory, &name[3..], &all) & 0xFFFF_FFFF;
        }
    }
    call_method(memory, object, slot, args).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF)
}

/// IMoniker's method `method` of OTW's moniker `a[0]`.
fn method_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let this = a[0];
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return E_INVALIDARG;
            }
            let iid = guid_at(memory, a[1]);
            // IPersist only the class and new monikers answer.
            let persist = matches!(kind, Kind::Class(_) | Kind::New { .. });
            if [IID_IUNKNOWN, IID_IMONIKER, IID_IPERSISTSTREAM].contains(&iid) || (persist && iid == IID_IPERSIST) {
                add_ref(ctx, memory, this);
                write_ptr(memory, a[2], this);
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            add_ref(ctx, memory, this);
            ctx.shared.borrow().ext.find::<Monikers>().and_then(|m| m.objects.get(&this)).map_or(0, |o| u64::from(o.refs))
        }
        "Release" => release(ctx, memory, this),
        "GetClassID" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_bytes_at(a[1], &kind.clsid());
            S_OK
        }
        "IsDirty" => S_FALSE,
        "IsSystemMoniker" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_bytes_at(a[1], &kind.mksys().to_le_bytes());
            if kind.mksys() == 0 {
                S_FALSE
            } else {
                S_OK
            }
        }
        "Hash" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            match hash(ctx, memory, this) {
                Ok(value) => {
                    let _ = memory.write_bytes_at(a[1], &value.to_le_bytes());
                    S_OK
                }
                Err(hr) => {
                    let _ = memory.write_bytes_at(a[1], &0u32.to_le_bytes());
                    hr
                }
            }
        }
        "IsEqual" => {
            if equal(ctx, memory, this, a[1]) {
                S_OK
            } else {
                S_FALSE
            }
        }
        "GetDisplayName" => {
            // (bind context, left, &name)
            if a[3] == 0 {
                return E_INVALIDARG;
            }
            write_ptr(memory, a[3], 0);
            if a[1] == 0 && !matches!(kind, Kind::New { .. }) {
                return E_INVALIDARG;
            }
            match display_name(ctx, memory, this, a[1]) {
                Ok(text) => {
                    let name = task_string(ctx, memory, &text);
                    write_ptr(memory, a[3], name);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        "Reduce" => {
            // (bind context, how far, &left, &reduced): every kind itself.
            if a[4] == 0 {
                return E_INVALIDARG;
            }
            add_ref(ctx, memory, this);
            write_ptr(memory, a[4], this);
            MK_S_REDUCED_TO_SELF
        }
        "GetSizeMax" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            match size_max(ctx, memory, this) {
                Ok(size) => {
                    let _ = memory.write_bytes_at(a[1], &u64::from(size).to_le_bytes());
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        "Save" => super::moniker_persist::save(ctx, memory, this, a[1], a[2] != 0),
        "Load" => super::moniker_persist::load(ctx, memory, this, a[1]),
        "ComposeWith" => super::moniker_compose::compose_with(ctx, memory, this, a[1], a[2] as u32 != 0, a[3]),
        "Enum" => super::moniker_compose::enumerate(ctx, memory, this, a[1] as u32 != 0, a[2]),
        "Inverse" => super::moniker_compose::inverse_out(ctx, memory, this, a[1]),
        "CommonPrefixWith" => super::moniker_compose::common_prefix(ctx, memory, this, a[1], a[2]),
        "RelativePathTo" => super::moniker_compose::relative_path_to(ctx, memory, this, a[1], a[2]),
        "BindToObject" => super::moniker_bind::bind_to_object(ctx, memory, this, a[1], a[2], a[3], a[4]),
        "BindToStorage" => super::moniker_bind::bind_to_storage(ctx, memory, this, a[1], a[2], a[3], a[4]),
        "IsRunning" => super::moniker_bind::is_running(ctx, memory, this, a[1], a[2], a[3]),
        "GetTimeOfLastChange" => super::moniker_bind::time_of_last_change(ctx, memory, this, a[1], a[2], a[3]),
        "ParseDisplayName" => super::moniker_bind::parse_display_name(ctx, memory, this, a[1], a[2], a[3], a[4], a[5]),
        _ => E_NOTIMPL,
    }
}

/// A UTF-16 unit in upper case (one unit for one, else as it is).
pub(super) fn upper_unit(unit: u16) -> u16 {
    char::from_u32(u32::from(unit))
        .map(|c| {
            let mut upper = c.to_uppercase();
            if upper.len() == 1 {
                upper.next().map_or(unit, |u| u as u32 as u16)
            } else {
                unit
            }
        })
        .unwrap_or(unit)
}

/// The hash Windows gives a file's path and an item: `h * 3 ^ c` over its
/// upper-case units.
pub fn text_hash(text: &[u16]) -> u32 {
    text.iter().fold(0u32, |h, &c| h.wrapping_mul(3) ^ u32::from(upper_unit(c)))
}

pub(super) fn same_text(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| upper_unit(x) == upper_unit(y))
}

fn hash(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Result<u32, u64> {
    let Some(kind) = kind_of(ctx, object) else {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(4) else { return Err(E_OUTOFMEMORY) };
        let hr = call_method(memory, object, 14, &[u64::from(at)]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
        let value = memory.read_u32(at).unwrap_or(0);
        ctx.shared.borrow_mut().heap.free(at);
        return if hr == S_OK { Ok(value) } else { Err(hr) };
    };
    Ok(match kind {
        // The path's hash after its leading `..\`s, and their count in it
        // (Windows' `..\x.txt` is `x.txt`'s hash with bit 0 flipped: only
        // one `..\` measured, so xor and add are the same there).
        Kind::File { path, .. } => {
            let (anti, rest) = split_anti(&path);
            text_hash(rest) ^ u32::from(anti)
        }
        Kind::Item { item: Some(item), .. } => text_hash(&item),
        Kind::Item { item: None, .. } => return Err(E_UNEXPECTED),
        Kind::Anti(count) => 0x8000_0000 | count,
        Kind::Class(clsid) | Kind::New { clsid, .. } => u32::from_le_bytes([clsid[0], clsid[1], clsid[2], clsid[3]]),
        Kind::Pointer(target) => target as u32,
        Kind::Composite(parts) => {
            let mut value = 0;
            for part in parts {
                value ^= hash(ctx, memory, part)?;
            }
            value
        }
    })
}

/// Whether two monikers are equal (IsEqual's S_OK).
pub(super) fn equal(ctx: &ApiContext, memory: &mut dyn GuestMemory, one: u64, other: u64) -> bool {
    if other == 0 {
        return false;
    }
    if one == other {
        return true;
    }
    let (Some(a), Some(b)) = (kind_of(ctx, one), kind_of(ctx, other)) else {
        // The program's: its own IsEqual.
        return kind_of(ctx, one).is_none() && call_method(memory, one, 13, &[other]) == Some(S_OK);
    };
    match (a, b) {
        (Kind::File { path: x, .. }, Kind::File { path: y, .. }) => same_text(&x, &y),
        (Kind::Item { item: x, .. }, Kind::Item { item: y, .. }) => same_text(x.as_deref().unwrap_or(&[]), y.as_deref().unwrap_or(&[])),
        (Kind::Anti(x), Kind::Anti(y)) => x == y,
        (Kind::Class(x), Kind::Class(y)) => x == y,
        (Kind::New { clsid: x, .. }, Kind::New { clsid: y, .. }) => x == y,
        (Kind::Pointer(x), Kind::Pointer(y)) => x == y,
        (Kind::Composite(x), Kind::Composite(y)) => x.len() == y.len() && x.iter().zip(&y).all(|(&p, &q)| equal(ctx, memory, p, q)),
        _ => false,
    }
}

/// `clsid` as `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`.
pub(super) fn bare_guid(clsid: &[u8; 16]) -> String {
    crate::win32::shell::guid_text(clsid).trim_matches(|c| c == '{' || c == '}').to_owned()
}

/// A moniker's display name (the program's: its GetDisplayName with the
/// bind context).
pub(super) fn display_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, bind: u64) -> Result<Vec<u16>, u64> {
    let Some(kind) = kind_of(ctx, object) else {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return Err(E_OUTOFMEMORY) };
        let at = u64::from(at);
        write_ptr(memory, at, 0);
        let hr = call_method(memory, object, 20, &[bind, 0, at]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
        let name = read_ptr(memory, at);
        free(ctx, at);
        if hr != S_OK {
            return Err(hr);
        }
        let text = super::guidstr::read_wide(memory, name);
        free(ctx, name);
        return Ok(text);
    };
    let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    Ok(match kind {
        Kind::File { path, .. } => path,
        Kind::Item { delim, item } => [delim.unwrap_or_default(), item.unwrap_or_default()].concat(),
        Kind::Anti(count) => wide(&"\\..".repeat(count as usize)),
        Kind::Class(clsid) => wide(&format!("clsid:{}:", bare_guid(&clsid))),
        Kind::New { clsid, .. } => wide(&format!("new:{}", crate::win32::shell::guid_text(&clsid))),
        Kind::Pointer(_) => return Err(E_NOTIMPL),
        Kind::Composite(parts) => {
            let mut text = Vec::new();
            for part in parts {
                text.extend(display_name(ctx, memory, part, bind)?);
            }
            text
        }
    })
}

/// A file path's units after the `..\` it starts with, and how many.
pub(super) fn split_anti(path: &[u16]) -> (u16, &[u16]) {
    let mut count = 0;
    let mut rest = path;
    while rest.len() >= 3 && rest[0] == u16::from(b'.') && rest[1] == u16::from(b'.') && rest[2] == u16::from(b'\\') {
        count += 1;
        rest = &rest[3..];
    }
    (count, rest)
}

/// GetSizeMax: an item's `26 + 4 (delimiter + 1) + 4 (item + 1)` (a NULL
/// one 0), a file's `56 + 4 * its length` until it is saved and then what
/// its Save wrote `+ 2 * length + 22`, a composite's `20 + 16 + each
/// part's`, as Windows answers; a pointer moniker E_NOTIMPL.
fn size_max(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Result<u32, u64> {
    let Some(kind) = kind_of(ctx, object) else {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return Err(E_OUTOFMEMORY) };
        let hr = call_method(memory, object, 7, &[u64::from(at)]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
        let value = memory.read_u32(at).unwrap_or(0);
        ctx.shared.borrow_mut().heap.free(at);
        return if hr == S_OK { Ok(value) } else { Err(hr) };
    };
    let field = |text: &Option<Vec<u16>>| text.as_ref().map_or(0, |t| 4 * (t.len() as u32 + 1));
    Ok(match kind {
        Kind::Item { delim, item } => 26 + field(&delim) + field(&item),
        Kind::File { path, saved } => {
            let length = split_anti(&path).1.len() as u32;
            saved.map_or(56 + 4 * length, |bytes| bytes + 2 * length + 22)
        }
        Kind::Anti(_) | Kind::Class(_) => 20,
        Kind::New { name, .. } => 24 + 2 * name.len() as u32,
        Kind::Pointer(_) => return Err(E_NOTIMPL),
        Kind::Composite(parts) => {
            let mut size = 20;
            for part in parts {
                size += 16 + size_max(ctx, memory, part)?;
            }
            size
        }
    })
}

/// IEnumMoniker over `parts` (each held while it lives).
pub(super) fn new_enum(ctx: &ApiContext, memory: &mut dyn GuestMemory, parts: Vec<u64>, at: usize) -> u64 {
    let table = vtable(ctx, memory, ENUM_METHODS, |m| &mut m.enum_vtable);
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size() + 8) else { return 0 };
    let object = u64::from(object);
    write_ptr(memory, object, table);
    for &part in &parts {
        add_ref(ctx, memory, part);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Monikers>().enums.insert(object, Enumerator { parts, at, refs: 1 });
    object
}

fn enum_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let this = a[0];
    let Some((parts, at)) = ctx.shared.borrow().ext.find::<Monikers>().and_then(|m| m.enums.get(&this)).map(|e| (e.parts.clone(), e.at)) else {
        return E_UNEXPECTED;
    };
    let set_at = |ctx: &ApiContext, at: usize| {
        if let Some(e) = ctx.shared.borrow_mut().ext.get_mut::<Monikers>().enums.get_mut(&this) {
            e.at = at;
        }
    };
    match method {
        "QueryInterface" => {
            let iid = guid_at(memory, a[1]);
            if iid == IID_IUNKNOWN || iid == IID_IENUMMONIKER {
                if let Some(e) = ctx.shared.borrow_mut().ext.get_mut::<Monikers>().enums.get_mut(&this) {
                    e.refs += 1;
                }
                write_ptr(memory, a[2], this);
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.ext.get_mut::<Monikers>().enums.get_mut(&this);
            e.map_or(0, |e| {
                e.refs += 1;
                u64::from(e.refs)
            })
        }
        "Release" => {
            let gone = {
                let mut shared = ctx.shared.borrow_mut();
                let enums = &mut shared.ext.get_mut::<Monikers>().enums;
                let refs = enums.get_mut(&this).map_or(0, |e| {
                    e.refs = e.refs.saturating_sub(1);
                    e.refs
                });
                (refs, if refs == 0 { enums.remove(&this) } else { None })
            };
            if let (0, Some(e)) = gone {
                for part in e.parts {
                    release(ctx, memory, part);
                }
                free(ctx, this);
            }
            u64::from(gone.0)
        }
        // Next(count, monikers, &fetched): each given AddRef'd.
        "Next" => {
            let want = a[1] as usize;
            let size = u64::from(memory.ptr_size());
            let mut fetched = 0;
            while fetched < want && at + fetched < parts.len() {
                let part = parts[at + fetched];
                add_ref(ctx, memory, part);
                write_ptr(memory, a[2] + size * fetched as u64, part);
                fetched += 1;
            }
            set_at(ctx, at + fetched);
            if a[3] != 0 {
                let _ = memory.write_bytes_at(a[3], &(fetched as u32).to_le_bytes());
            }
            if fetched == want {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Skip" => {
            let next = at + a[1] as usize;
            set_at(ctx, next.min(parts.len()));
            if next <= parts.len() {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Reset" => {
            set_at(ctx, 0);
            S_OK
        }
        "Clone" => {
            let clone = new_enum(ctx, memory, parts, at);
            write_ptr(memory, a[1], clone);
            if clone == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "moniker_tests.rs"]
mod tests;
