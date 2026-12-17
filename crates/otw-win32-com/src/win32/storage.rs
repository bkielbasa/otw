//! In-memory OLE structured storage: `ILockBytes`, `IStorage` and `IStream`
//! objects backed by host buffers. MFC's clipboard and embedding code saves
//! documents into storages; the tree of storages and streams lives here and
//! the guest sees ordinary COM objects with Rust-backed vtables.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const STG_E_FILENOTFOUND: u32 = 0x8003_0002;
const STG_E_FILEALREADYEXISTS: u32 = 0x8003_0050;
const STG_E_INVALIDFUNCTION: u32 = 0x8003_0001;
const STG_E_MEDIUMFULL: u32 = 0x8003_0070;

/// Make a stream's or lock bytes' memory `len` bytes long (zeros after
/// what it holds), if OTW can: a size or position the program gives may
/// be anything, and what does not fit is STG_E_MEDIUMFULL, as on Windows
/// when its HGLOBAL cannot grow (#348).
fn grow(data: &mut Vec<u8>, len: Option<usize>) -> bool {
    let Some(len) = len else { return false };
    if len > data.len() && crate::kernel::sized::reserve(data, len - data.len()).is_none() {
        return false;
    }
    data.resize(len, 0);
    true
}

const STGM_CREATE: u32 = 0x1000;

pub type Buffer = Rc<RefCell<Vec<u8>>>;

const E_INVALIDARG: u32 = 0x8007_0057;
const GMEM_MOVEABLE: u32 = 0x2;
const GMEM_NODISCARD: u32 = 0x20;
const GMEM_SHARE: u32 = 0x2000;

/// Where a stream's or lock bytes' bytes are: the host's (a storage's
/// stream), or a program's HGLOBAL (CreateStreamOnHGlobal,
/// CreateILockBytesOnHGlobal), shared by a stream and its clones (#672).
#[derive(Debug, Clone)]
pub enum Store {
    Bytes(Buffer),
    Global(Rc<RefCell<OnGlobal>>),
}

/// An HGLOBAL a stream or lock bytes keep their bytes in, as ole32's
/// hglobalstream and memlockbytes keep it: the handle (which growing may
/// change only for a fixed block, as GlobalReAlloc does), how long the
/// stream is (GlobalSize when it was made; the block may be longer) and
/// whether the last Release frees it (`fDeleteOnRelease`).
#[derive(Debug)]
pub struct OnGlobal {
    pub handle: u32,
    pub size: u32,
    pub delete_on_release: bool,
}

impl Store {
    fn on_global(handle: u32, size: u32, delete_on_release: bool) -> Self {
        Store::Global(Rc::new(RefCell::new(OnGlobal { handle, size, delete_on_release })))
    }

    /// How long it is.
    pub fn len(&self) -> usize {
        match self {
            Store::Bytes(data) => data.borrow().len(),
            Store::Global(global) => global.borrow().size as usize,
        }
    }

    /// The HGLOBAL it is in, if it is in one.
    pub fn hglobal(&self) -> Option<u32> {
        match self {
            Store::Bytes(_) => None,
            Store::Global(global) => Some(global.borrow().handle),
        }
    }

    /// Up to `len` bytes from `pos` (none past its end). An HGLOBAL's are
    /// read where its handle says now: the program may have written them
    /// through GlobalLock, or the block moved.
    pub fn read(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pos: u64, len: usize) -> Vec<u8> {
        match self {
            Store::Bytes(data) => {
                let data = data.borrow();
                let start = usize::try_from(pos).unwrap_or(usize::MAX).min(data.len());
                let end = start.saturating_add(len).min(data.len());
                data[start..end].to_vec()
            }
            Store::Global(global) => {
                let (handle, size) = {
                    let global = global.borrow();
                    (global.handle, global.size)
                };
                let Some((data, block)) = ctx.shared.borrow().heap.global_data(handle) else {
                    return Vec::new();
                };
                // (Not past the block, if the program shrank it.)
                let size = u64::from(size.min(block));
                let start = pos.min(size);
                let end = start.saturating_add(len as u64).min(size);
                memory.read_bytes(data + start as u32, (end - start) as usize).unwrap_or_default()
            }
        }
    }

    /// Make it `len` bytes long (zeros after what it holds in the host's).
    /// An HGLOBAL is GlobalReAlloc'd with GMEM_MOVEABLE: a moveable one
    /// keeps its handle; a fixed one (the documentation asks for a
    /// moveable block, programs give fixed ones too) may move, and the
    /// stream keeps the new one. False if it cannot be.
    pub fn set_size(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, len: Option<u64>) -> bool {
        match self {
            Store::Bytes(data) => grow(&mut data.borrow_mut(), len.and_then(|len| usize::try_from(len).ok())),
            Store::Global(global) => {
                let Some(len) = len.and_then(|len| u32::try_from(len).ok()) else { return false };
                let (handle, size) = {
                    let global = global.borrow();
                    (global.handle, global.size)
                };
                if len == size {
                    return true;
                }
                // (To 0 bytes a moveable block is discarded, as
                // GlobalReAlloc with GMEM_MOVEABLE does.)
                let resized = crate::win32::kernel32::global_realloc(ctx, memory, true, handle, len, GMEM_MOVEABLE);
                if resized == 0 {
                    return false;
                }
                let mut global = global.borrow_mut();
                global.handle = resized;
                global.size = len;
                true
            }
        }
    }

    /// `bytes` written at `pos`, growing it to hold them: false if it
    /// cannot grow.
    pub fn write(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pos: u64, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return true;
        }
        let Some(end) = pos.checked_add(bytes.len() as u64) else { return false };
        if end > self.len() as u64 && !self.set_size(ctx, memory, Some(end)) {
            return false;
        }
        match self {
            Store::Bytes(data) => {
                let pos = pos as usize;
                data.borrow_mut()[pos..pos + bytes.len()].copy_from_slice(bytes);
                true
            }
            Store::Global(global) => {
                let handle = global.borrow().handle;
                let Some((data, _)) = ctx.shared.borrow().heap.global_data(handle) else { return false };
                memory.write_bytes(data + pos as u32, bytes).is_some()
            }
        }
    }

    /// All its bytes.
    pub fn bytes(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u8> {
        self.read(ctx, memory, 0, self.len())
    }

    /// A stream or lock bytes on it gone (their last Release): the last
    /// one on an HGLOBAL frees it if asked to (`fDeleteOnRelease`).
    fn release(self, ctx: &ApiContext) {
        if let Store::Global(global) = self {
            if Rc::strong_count(&global) == 1 {
                let global = global.borrow();
                if global.delete_on_release {
                    ctx.shared.borrow().heap.global_free(global.handle);
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Node {
    pub streams: HashMap<String, Buffer>,
    pub children: HashMap<String, Rc<RefCell<Node>>>,
    pub clsid: [u8; 16],
    pub state_bits: u32,
}

#[derive(Debug)]
pub struct StreamObject {
    pub data: Store,
    pub pos: u64,
    pub name: String,
    /// Its references (AddRef, QueryInterface, Release): at none it is
    /// gone, and its HGLOBAL with it if it is the last on it (#672).
    pub refs: u32,
}

/// An ILockBytes: its bytes, the root storage made on it, its references.
#[derive(Debug)]
pub struct LockBytes {
    pub data: Store,
    pub root: Option<Rc<RefCell<Node>>>,
    pub refs: u32,
}

/// Host state behind the guest's storage objects, keyed by object address.
#[derive(Debug, Default)]
pub struct StorageState {
    pub storages: HashMap<u32, (Rc<RefCell<Node>>, String)>,
    pub streams: HashMap<u32, StreamObject>,
    /// ILockBytes objects and the root storage created on them.
    pub lockbytes: HashMap<u32, LockBytes>,
}

/// Interface prefixes in `BUILTIN_COM`, in vtable order.
pub const STORAGE_METHODS: &[&str] = &[
    "Lkb_QueryInterface",
    "Lkb_AddRef",
    "Lkb_Release",
    "Lkb_ReadAt",
    "Lkb_WriteAt",
    "Lkb_Flush",
    "Lkb_SetSize",
    "Lkb_LockRegion",
    "Lkb_UnlockRegion",
    "Lkb_Stat",
    "Stg_QueryInterface",
    "Stg_AddRef",
    "Stg_Release",
    "Stg_CreateStream",
    "Stg_OpenStream",
    "Stg_CreateStorage",
    "Stg_OpenStorage",
    "Stg_CopyTo",
    "Stg_MoveElementTo",
    "Stg_Commit",
    "Stg_Revert",
    "Stg_EnumElements",
    "Stg_DestroyElement",
    "Stg_RenameElement",
    "Stg_SetElementTimes",
    "Stg_SetClass",
    "Stg_SetStateBits",
    "Stg_Stat",
    "Stm_QueryInterface",
    "Stm_AddRef",
    "Stm_Release",
    "Stm_Read",
    "Stm_Write",
    "Stm_Seek",
    "Stm_SetSize",
    "Stm_CopyTo",
    "Stm_Commit",
    "Stm_Revert",
    "Stm_LockRegion",
    "Stm_UnlockRegion",
    "Stm_Stat",
    "Stm_Clone",
];

pub fn method_args(name: &str) -> Option<usize> {
    Some(match name {
        "Lkb_AddRef" | "Lkb_Release" | "Lkb_Flush" | "Stg_AddRef" | "Stg_Release"
        | "Stg_Revert" | "Stm_AddRef" | "Stm_Release" | "Stm_Revert" => 1,
        "Stg_Commit" | "Stg_DestroyElement" | "Stg_SetClass" | "Stm_Commit" | "Stm_Clone" => 2,
        "Lkb_QueryInterface" | "Lkb_SetSize" | "Lkb_Stat" | "Stg_QueryInterface"
        | "Stg_RenameElement" | "Stg_SetStateBits" | "Stg_Stat" | "Stm_QueryInterface"
        | "Stm_SetSize" | "Stm_Stat" => 3,
        "Stm_Read" | "Stm_Write" => 4,
        "Stg_CopyTo"
        | "Stg_MoveElementTo"
        | "Stg_EnumElements"
        | "Stg_SetElementTimes"
        | "Stm_Seek" => 5,
        "Lkb_ReadAt" | "Lkb_WriteAt" | "Lkb_LockRegion" | "Lkb_UnlockRegion"
        | "Stg_CreateStream" | "Stg_OpenStream" | "Stg_CreateStorage" | "Stm_CopyTo"
        | "Stm_LockRegion" | "Stm_UnlockRegion" => 6,
        "Stg_OpenStorage" => 7,
        _ => return None,
    })
}

fn read_wide(memory: &mut dyn GuestMemory, va: u32) -> String {
    let mut out = String::new();
    if va == 0 {
        return out;
    }
    for index in 0..256u32 {
        let unit = memory
            .read_bytes(va + index * 2, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0);
        if unit == 0 {
            break;
        }
        out.push(char::from_u32(unit as u32).unwrap_or('?'));
    }
    out
}

fn object(ctx: &ApiContext, memory: &mut dyn GuestMemory, prefix: &str) -> u32 {
    let methods: Vec<&str> = STORAGE_METHODS
        .iter()
        .copied()
        .filter(|m| m.starts_with(prefix))
        .collect();
    let block = ctx
        .shared
        .borrow_mut()
        .heap
        .alloc(8 + 4 * methods.len() as u32)
        .unwrap_or(0);
    if block == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, block, &methods);
    block
}

fn new_storage(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    node: Rc<RefCell<Node>>,
    name: &str,
) -> u32 {
    let object = object(ctx, memory, "Stg_");
    if object != 0 {
        ctx.shared
            .borrow_mut()
            .ext
            .get_mut::<StorageState>()
            .storages
            .insert(object, (node, name.to_owned()));
    }
    object
}

fn new_stream(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    data: Store,
    name: &str,
) -> u32 {
    let object = object(ctx, memory, "Stm_");
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<StorageState>().streams.insert(
            object,
            StreamObject {
                data,
                pos: 0,
                name: name.to_owned(),
                refs: 1,
            },
        );
    }
    object
}

/// IStream over a host buffer (OTW's own, for its tests: a program's
/// streams on memory are on an HGLOBAL, CreateStreamOnHGlobal).
pub fn stream_on_bytes(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    bytes: Vec<u8>,
) -> u32 {
    new_stream(ctx, memory, Store::Bytes(Rc::new(RefCell::new(bytes))), "")
}

/// One of OTW's own streams: its bytes' store and where it is.
fn own_stream(ctx: &ApiContext, stream: u32) -> Option<(Store, u64)> {
    let shared = ctx.shared.borrow();
    let object = shared.ext.find::<StorageState>()?.streams.get(&stream)?;
    Some((object.data.clone(), object.pos))
}

/// Move one of OTW's own streams on to `pos`.
fn set_stream_pos(ctx: &ApiContext, stream: u32, pos: u64) {
    if let Some(object) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().streams.get_mut(&stream) {
        object.pos = pos;
    }
}

/// Up to `len` bytes of one of OTW's own streams from where it is, which
/// moves on past them: None if `stream` is not one (a program's).
pub fn own_stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u32, len: usize) -> Option<Vec<u8>> {
    let (data, pos) = own_stream(ctx, stream)?;
    let bytes = data.read(ctx, memory, pos, len);
    set_stream_pos(ctx, stream, pos + bytes.len() as u64);
    Some(bytes)
}

/// `bytes` written to one of OTW's own streams where it is, which moves
/// on past them: the count written, None if `stream` is not one.
pub fn own_stream_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u32, bytes: &[u8]) -> Option<usize> {
    let (data, pos) = own_stream(ctx, stream)?;
    if !data.write(ctx, memory, pos, bytes) {
        return Some(0);
    }
    set_stream_pos(ctx, stream, pos + bytes.len() as u64);
    Some(bytes.len())
}

/// The size of one of OTW's own streams (Stat's cbSize).
pub fn own_stream_size(ctx: &ApiContext, stream: u32) -> Option<u64> {
    own_stream(ctx, stream).map(|(data, _)| data.len() as u64)
}

pub fn stream_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u32) -> Option<Vec<u8>> {
    let (data, _) = own_stream(ctx, stream)?;
    Some(data.bytes(ctx, memory))
}

/// Write a STATSTG. Names are allocated with the task allocator.
fn write_stat(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    out: u32,
    name: &str,
    kind: u32,
    size: u64,
    clsid: [u8; 16],
    flag: u32,
) {
    // STATSTG: the name pointer, type, cbSize (8-aligned), three times,
    // grfMode, grfLocksSupported, clsid, grfStateBits, reserved: 72
    // bytes, 80 in a 64-bit process.
    let wide_ptr = memory.ptr_size() == 8;
    let at = |offset: usize| if wide_ptr { offset + 8 } else { offset };
    let mut bytes = vec![0u8; at(72)];
    if flag & 1 == 0 {
        let wide: Vec<u8> = name
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let va = ctx
            .shared
            .borrow_mut()
            .heap
            .alloc(wide.len() as u32)
            .unwrap_or(0);
        if va != 0 {
            let _ = memory.write_bytes(va, &wide);
        }
        bytes[0..4].copy_from_slice(&va.to_le_bytes());
    }
    let kind_at = if wide_ptr { 8 } else { 4 };
    bytes[kind_at..kind_at + 4].copy_from_slice(&kind.to_le_bytes());
    bytes[at(8)..at(16)].copy_from_slice(&size.to_le_bytes());
    bytes[at(48)..at(64)].copy_from_slice(&clsid);
    let _ = memory.write_bytes(out, &bytes);
}

fn deep_copy(from: &Node, to: &mut Node) {
    for (name, data) in &from.streams {
        to.streams
            .insert(name.clone(), Rc::new(RefCell::new(data.borrow().clone())));
    }
    for (name, child) in &from.children {
        let mut copy = Node::default();
        deep_copy(&child.borrow(), &mut copy);
        to.children
            .insert(name.clone(), Rc::new(RefCell::new(copy)));
    }
    to.clsid = from.clsid;
}

/// OLE32 functions that create storage objects.
pub fn api_args(name: &str) -> Option<usize> {
    Some(match name {
        "GetHGlobalFromStream"
        | "GetHGlobalFromILockBytes"
        | "StgIsStorageILockBytes"
        | "WriteClassStg"
        | "ReadClassStg"
        | "WriteClassStm"
        | "ReadClassStm" => {
            if name.starts_with("StgIs") {
                1
            } else {
                2
            }
        }
        "CreateStreamOnHGlobal"
        | "CreateILockBytesOnHGlobal"
        | "WriteFmtUserTypeStg"
        | "ReadFmtUserTypeStg" => 3,
        "StgCreateDocfileOnILockBytes" | "StgCreateDocfile" => 4,
        "StgOpenStorageOnILockBytes" => 6,
        _ => return None,
    })
}

/// A stream's or lock bytes' references changed by `by`: how many it has
/// now (0 for what is neither).
fn add_ref(ctx: &ApiContext, object: u32, by: i32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<StorageState>();
    let refs = match state.streams.get_mut(&object) {
        Some(stream) => &mut stream.refs,
        None => match state.lockbytes.get_mut(&object) {
            Some(lockbytes) => &mut lockbytes.refs,
            None => return 0,
        },
    };
    *refs = refs.saturating_add_signed(by);
    *refs
}

/// The bytes of one of OTW's lock bytes.
fn lockbytes_data(ctx: &ApiContext, object: u32) -> Option<Store> {
    ctx.shared.borrow().ext.find::<StorageState>()?.lockbytes.get(&object).map(|l| l.data.clone())
}

/// CreateStreamOnHGlobal's and CreateILockBytesOnHGlobal's HGLOBAL: the
/// program's, as long as GlobalSize says, or for NULL a moveable block of
/// their own with `flags` (0 bytes, as ole32 makes it). None if there is
/// no memory for it.
fn on_hglobal(ctx: &ApiContext, memory: &mut dyn GuestMemory, hglobal: u32, delete_on_release: bool, flags: u32) -> Option<Store> {
    if hglobal == 0 {
        let handle = crate::win32::kernel32::global_alloc(ctx, memory, true, flags, 0);
        return (handle != 0).then(|| Store::on_global(handle, 0, delete_on_release));
    }
    // (A moveable block's data is where its handle says, #661; a
    // discarded one's size 0.)
    let size = ctx.shared.borrow().heap.global_data(hglobal).map_or(0, |(_, size)| size);
    Some(Store::on_global(hglobal, size, delete_on_release))
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let out = |memory: &mut dyn GuestMemory, va: u32, value: u32| {
        if va != 0 {
            let _ = memory.write_u32(va, value);
        }
    };
    match name {
        // CreateILockBytesOnHGlobal(hGlobal, fDeleteOnRelease, &lockbytes):
        // its bytes are the HGLOBAL's (#672).
        "CreateILockBytesOnHGlobal" => {
            if args[2] == 0 {
                return ok(E_INVALIDARG);
            }
            let Some(data) = on_hglobal(ctx, memory, args[0], args[1] != 0, GMEM_MOVEABLE | GMEM_NODISCARD) else {
                let _ = memory.write_ptr(args[2], 0);
                return ok(E_OUTOFMEMORY);
            };
            let object = object(ctx, memory, "Lkb_");
            if object == 0 {
                data.release(ctx);
                let _ = memory.write_ptr(args[2], 0);
                return ok(E_OUTOFMEMORY);
            }
            ctx.shared
                .borrow_mut()
                .ext
                .get_mut::<StorageState>()
                .lockbytes
                .insert(object, LockBytes { data, root: None, refs: 1 });
            let _ = memory.write_ptr(args[2], u64::from(object));
            ok(S_OK)
        }
        "StgCreateDocfileOnILockBytes" | "StgOpenStorageOnILockBytes" => {
            let lockbytes = args[0];
            let existing = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .lockbytes
                .get(&lockbytes)
                .and_then(|entry| entry.root.clone());
            let creating = name == "StgCreateDocfileOnILockBytes";
            let root = match (existing, creating) {
                (Some(root), false) => root,
                (None, false) => return ok(STG_E_FILENOTFOUND),
                _ => Rc::new(RefCell::new(Node::default())),
            };
            if let Some(entry) = ctx
                .shared
                .borrow_mut()
                .ext
                .get_mut::<StorageState>()
                .lockbytes
                .get_mut(&lockbytes)
            {
                // (The storage holds the lock bytes, as on Windows; OTW's
                // storages are not counted, so it holds them for good.)
                entry.root = Some(root.clone());
                entry.refs += 1;
            }
            let storage = new_storage(ctx, memory, root, "Root Entry");
            let out_index = if creating { 3 } else { 5 };
            out(memory, args[out_index], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        "StgCreateDocfile" => {
            // Compound files on disk are not supported; a transient storage
            // still lets callers that only need scratch space proceed.
            if args[0] != 0 {
                out(memory, args[3], 0);
                return ok(E_NOTIMPL);
            }
            let storage = new_storage(
                ctx,
                memory,
                Rc::new(RefCell::new(Node::default())),
                "Root Entry",
            );
            out(memory, args[3], storage);
            ok(S_OK)
        }
        "StgIsStorageILockBytes" => {
            let has_root = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .lockbytes
                .get(&args[0])
                .map(|entry| entry.root.is_some())
                .unwrap_or(false);
            ok(if has_root { S_OK } else { S_FALSE })
        }
        // CreateStreamOnHGlobal(hGlobal, fDeleteOnRelease, &stream): the
        // stream lives in the HGLOBAL, as ole32's hglobalstream: reads and
        // writes go to it, growing GlobalReAllocs it, the last Release
        // frees it if asked (#672).
        "CreateStreamOnHGlobal" => {
            if args[2] == 0 {
                return ok(E_INVALIDARG);
            }
            let Some(data) = on_hglobal(ctx, memory, args[0], args[1] != 0, GMEM_MOVEABLE | GMEM_NODISCARD | GMEM_SHARE) else {
                let _ = memory.write_ptr(args[2], 0);
                return ok(E_OUTOFMEMORY);
            };
            let stream = new_stream(ctx, memory, data.clone(), "");
            if stream == 0 {
                data.release(ctx);
            }
            let _ = memory.write_ptr(args[2], u64::from(stream));
            ok(if stream == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // GetHGlobalFromStream(stream, &hglobal), GetHGlobalFromILockBytes:
        // the HGLOBAL it lives in, the same handle each time (no copy);
        // E_INVALIDARG for one that is in none (a storage's stream).
        "GetHGlobalFromStream" | "GetHGlobalFromILockBytes" => {
            let handle = {
                let shared = ctx.shared.borrow();
                let state = shared.ext.find::<StorageState>();
                if name == "GetHGlobalFromStream" {
                    state.and_then(|state| state.streams.get(&args[0])).and_then(|s| s.data.hglobal())
                } else {
                    state.and_then(|state| state.lockbytes.get(&args[0])).and_then(|l| l.data.hglobal())
                }
            };
            if args[1] == 0 {
                return ok(E_INVALIDARG);
            }
            let _ = memory.write_ptr(args[1], u64::from(handle.unwrap_or(0)));
            ok(if handle.is_some_and(|handle| handle != 0) { S_OK } else { E_INVALIDARG })
        }
        "WriteClassStg" | "ReadClassStg" => {
            let node = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[0])
                .map(|(n, _)| n.clone());
            let Some(node) = node else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if name == "WriteClassStg" {
                if let Some(clsid) = memory.read_bytes(args[1], 16) {
                    node.borrow_mut().clsid.copy_from_slice(&clsid);
                }
            } else {
                let clsid = node.borrow().clsid;
                let _ = memory.write_bytes(args[1], &clsid);
            }
            ok(S_OK)
        }
        "WriteClassStm" | "ReadClassStm" => {
            let Some((data, pos)) = own_stream(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if name == "WriteClassStm" {
                let clsid = memory
                    .read_bytes(args[1], 16)
                    .unwrap_or_else(|| vec![0; 16]);
                if !data.write(ctx, memory, pos, &clsid) {
                    return ok(STG_E_MEDIUMFULL);
                }
            } else {
                let clsid = data.read(ctx, memory, pos, 16);
                if clsid.len() < 16 {
                    return ok(0x8003_001E); // STG_E_READFAULT
                }
                let _ = memory.write_bytes(args[1], &clsid);
            }
            set_stream_pos(ctx, args[0], pos + 16);
            ok(S_OK)
        }
        "WriteFmtUserTypeStg" => ok(S_OK),
        "ReadFmtUserTypeStg" => {
            out(memory, args[1], 0);
            out(memory, args[2], 0);
            ok(S_OK)
        }

        // ── ILockBytes ──
        // (Any interface: the object itself, counted as AddRef counts it.)
        "Lkb_QueryInterface" | "Stg_QueryInterface" | "Stm_QueryInterface" => {
            let _ = memory.write_ptr(args[2], u64::from(args[0]));
            add_ref(ctx, args[0], 1);
            ok(S_OK)
        }
        "Stg_AddRef" | "Stg_Release" => ok(1),
        "Lkb_AddRef" | "Stm_AddRef" => ok(add_ref(ctx, args[0], 1)),
        // The last Release of a stream or lock bytes: gone, and the
        // HGLOBAL with it if it was the last on it and asked to be (#672).
        "Lkb_Release" | "Stm_Release" => {
            let refs = add_ref(ctx, args[0], -1);
            if refs == 0 {
                let data = {
                    let mut shared = ctx.shared.borrow_mut();
                    let state = shared.ext.get_mut::<StorageState>();
                    if name == "Stm_Release" {
                        state.streams.remove(&args[0]).map(|s| s.data)
                    } else {
                        state.lockbytes.remove(&args[0]).map(|l| l.data)
                    }
                };
                if let Some(data) = data {
                    data.release(ctx);
                }
            }
            ok(refs)
        }
        // ReadAt(this, offset (two halves), buffer, count, &done).
        "Lkb_ReadAt" | "Lkb_WriteAt" => {
            let offset = u64::from(args[1]) | u64::from(args[2]) << 32;
            let Some(data) = lockbytes_data(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let done = if name == "Lkb_ReadAt" {
                let chunk = data.read(ctx, memory, offset, args[4] as usize);
                let _ = memory.write_bytes(args[3], &chunk);
                chunk.len()
            } else {
                let chunk = memory
                    .read_bytes(args[3], args[4] as usize)
                    .unwrap_or_default();
                if !data.write(ctx, memory, offset, &chunk) {
                    out(memory, args[5], 0);
                    return ok(STG_E_MEDIUMFULL);
                }
                chunk.len()
            };
            out(memory, args[5], done as u32);
            ok(S_OK)
        }
        "Lkb_Flush" | "Lkb_LockRegion" | "Lkb_UnlockRegion" => ok(S_OK),
        "Lkb_SetSize" => {
            if let Some(data) = lockbytes_data(ctx, args[0]) {
                if !data.set_size(ctx, memory, Some(u64::from(args[1]) | u64::from(args[2]) << 32)) {
                    return ok(STG_E_MEDIUMFULL);
                }
            }
            ok(S_OK)
        }
        "Lkb_Stat" => {
            let size = lockbytes_data(ctx, args[0]).map_or(0, |data| data.len());
            write_stat(ctx, memory, args[1], "", 3, size as u64, [0; 16], args[2]);
            ok(S_OK)
        }

        // ── IStorage ──
        "Stg_CreateStream" | "Stg_OpenStream" => {
            let element = read_wide(memory, args[1]);
            let mode = if name == "Stg_CreateStream" {
                args[2]
            } else {
                args[3]
            };
            let node = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[0])
                .map(|(n, _)| n.clone());
            let Some(node) = node else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let existing = node.borrow().streams.get(&element).cloned();
            let data = match (existing, name == "Stg_CreateStream") {
                (Some(data), false) => data,
                (None, false) => {
                    out(memory, args[5], 0);
                    return ok(STG_E_FILENOTFOUND);
                }
                (Some(_), true) if mode & STGM_CREATE == 0 => {
                    out(memory, args[5], 0);
                    return ok(STG_E_FILEALREADYEXISTS);
                }
                _ => {
                    let data: Buffer = Rc::new(RefCell::new(Vec::new()));
                    node.borrow_mut()
                        .streams
                        .insert(element.clone(), data.clone());
                    data
                }
            };
            let stream = new_stream(ctx, memory, Store::Bytes(data), &element);
            out(memory, args[5], stream);
            ok(if stream == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        "Stg_CreateStorage" | "Stg_OpenStorage" => {
            let element = read_wide(memory, args[1]);
            let out_index = if name == "Stg_CreateStorage" { 5 } else { 6 };
            let node = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[0])
                .map(|(n, _)| n.clone());
            let Some(node) = node else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let existing = node.borrow().children.get(&element).cloned();
            let child = match (existing, name == "Stg_CreateStorage") {
                (Some(child), false) => child,
                (None, false) => {
                    out(memory, args[out_index], 0);
                    return ok(STG_E_FILENOTFOUND);
                }
                (Some(_), true) if args[2] & STGM_CREATE == 0 => {
                    out(memory, args[out_index], 0);
                    return ok(STG_E_FILEALREADYEXISTS);
                }
                _ => {
                    let child = Rc::new(RefCell::new(Node::default()));
                    node.borrow_mut()
                        .children
                        .insert(element.clone(), child.clone());
                    child
                }
            };
            let storage = new_storage(ctx, memory, child, &element);
            out(memory, args[out_index], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        "Stg_CopyTo" => {
            let shared = ctx.shared.borrow();
            let from = shared
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[0])
                .map(|(n, _)| n.clone());
            let to = shared
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[4])
                .map(|(n, _)| n.clone());
            drop(shared);
            match (from, to) {
                (Some(from), Some(to)) => {
                    if !Rc::ptr_eq(&from, &to) {
                        deep_copy(&from.borrow(), &mut to.borrow_mut());
                    }
                    ok(S_OK)
                }
                _ => ok(STG_E_INVALIDFUNCTION),
            }
        }
        "Stg_MoveElementTo" | "Stg_EnumElements" => {
            if name == "Stg_EnumElements" {
                out(memory, args[4], 0);
            }
            ok(E_NOTIMPL)
        }
        "Stg_Commit" | "Stg_Revert" | "Stg_SetElementTimes" => ok(S_OK),
        "Stg_DestroyElement" => {
            let element = read_wide(memory, args[1]);
            if let Some((node, _)) = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]) {
                let mut node = node.borrow_mut();
                let removed = node.streams.remove(&element).is_some()
                    | node.children.remove(&element).is_some();
                return ok(if removed { S_OK } else { STG_E_FILENOTFOUND });
            }
            ok(STG_E_INVALIDFUNCTION)
        }
        "Stg_RenameElement" => {
            let (from, to) = (read_wide(memory, args[1]), read_wide(memory, args[2]));
            if let Some((node, _)) = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]) {
                let mut node = node.borrow_mut();
                if let Some(stream) = node.streams.remove(&from) {
                    node.streams.insert(to, stream);
                } else if let Some(child) = node.children.remove(&from) {
                    node.children.insert(to, child);
                } else {
                    return ok(STG_E_FILENOTFOUND);
                }
                return ok(S_OK);
            }
            ok(STG_E_INVALIDFUNCTION)
        }
        "Stg_SetClass" => {
            let clsid = memory
                .read_bytes(args[1], 16)
                .unwrap_or_else(|| vec![0; 16]);
            if let Some((node, _)) = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]) {
                node.borrow_mut().clsid.copy_from_slice(&clsid);
            }
            ok(S_OK)
        }
        "Stg_SetStateBits" => {
            if let Some((node, _)) = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]) {
                let mut node = node.borrow_mut();
                node.state_bits = (node.state_bits & !args[2]) | (args[1] & args[2]);
            }
            ok(S_OK)
        }
        "Stg_Stat" => {
            let entry = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .storages
                .get(&args[0])
                .map(|(n, name)| (n.borrow().clsid, name.clone()));
            let Some((clsid, element)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            write_stat(ctx, memory, args[1], &element, 1, 0, clsid, args[2]);
            ok(S_OK)
        }

        // ── IStream ──
        "Stm_Read" | "Stm_Write" => {
            let Some((data, pos)) = own_stream(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let on_global = data.hglobal().is_some();
            let done = if name == "Stm_Read" {
                let chunk = data.read(ctx, memory, pos, args[2] as usize);
                let _ = memory.write_bytes(args[1], &chunk);
                chunk.len()
            } else {
                let chunk = memory
                    .read_bytes(args[1], args[2] as usize)
                    .unwrap_or_default();
                if !data.write(ctx, memory, pos, &chunk) {
                    out(memory, args[3], 0);
                    // (A stream on an HGLOBAL that cannot grow:
                    // E_OUTOFMEMORY, as GlobalReAlloc's failure is.)
                    return ok(if on_global { E_OUTOFMEMORY } else { STG_E_MEDIUMFULL });
                }
                chunk.len()
            };
            set_stream_pos(ctx, args[0], pos + done as u64);
            out(memory, args[3], done as u32);
            // (Short of what was asked: S_OK on an HGLOBAL, as ole32's
            // hglobalstream answers.)
            ok(if name == "Stm_Read" && done < args[2] as usize && !on_global {
                S_FALSE
            } else {
                S_OK
            })
        }
        "Stm_Seek" => {
            let offset = (args[1] as u64 | (args[2] as u64) << 32) as i64;
            let mut shared = ctx.shared.borrow_mut();
            let Some(stream) = shared.ext.get_mut::<StorageState>().streams.get_mut(&args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let base = match args[3] {
                0 => 0,
                1 => stream.pos as i64,
                _ => stream.data.len() as i64,
            };
            let next = (base + offset).max(0) as u64;
            stream.pos = next;
            drop(shared);
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], next as u32);
                let _ = memory.write_u32(args[4] + 4, (next >> 32) as u32);
            }
            ok(S_OK)
        }
        // SetSize(this, size (two halves)): an HGLOBAL GlobalReAlloc'd to
        // it (E_OUTOFMEMORY if it cannot be; past 4 GiB
        // STG_E_INVALIDFUNCTION), as ole32 does.
        "Stm_SetSize" => {
            if let Some((data, _)) = own_stream(ctx, args[0]) {
                let on_global = data.hglobal().is_some();
                if on_global && args[2] != 0 {
                    return ok(STG_E_INVALIDFUNCTION);
                }
                if !data.set_size(ctx, memory, Some(u64::from(args[1]) | u64::from(args[2]) << 32)) {
                    return ok(if on_global { E_OUTOFMEMORY } else { STG_E_MEDIUMFULL });
                }
            }
            ok(S_OK)
        }
        "Stm_CopyTo" => {
            let Some((source, pos)) = own_stream(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let wanted = args[2] as usize;
            let chunk = source.read(ctx, memory, pos, wanted);
            if let Some(stream) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().streams.get_mut(&args[0]) {
                stream.pos += chunk.len() as u64;
            }
            // Write through the destination's own Write method.
            let scratch = ctx
                .shared
                .borrow_mut()
                .heap
                .alloc(chunk.len().max(1) as u32 + 4)
                .unwrap_or(0);
            let _ = memory.write_bytes(scratch, &chunk);
            crate::win32::clipboard::com_call(
                memory,
                args[1],
                4,
                &[scratch, chunk.len() as u32, 0],
            );
            ctx.shared.borrow_mut().heap.free(scratch);
            for (index, value) in [(4usize, chunk.len()), (5, chunk.len())] {
                if args[index] != 0 {
                    let _ = memory.write_u32(args[index], value as u32);
                    let _ = memory.write_u32(args[index] + 4, 0);
                }
            }
            ok(S_OK)
        }
        "Stm_Commit" | "Stm_Revert" | "Stm_LockRegion" | "Stm_UnlockRegion" => ok(S_OK),
        "Stm_Stat" => {
            let entry = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .streams
                .get(&args[0])
                .map(|s| (s.data.len(), s.name.clone()));
            let Some((size, element)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            write_stat(
                ctx,
                memory,
                args[1],
                &element,
                2,
                size as u64,
                [0; 16],
                args[2],
            );
            ok(S_OK)
        }
        "Stm_Clone" => {
            let entry = ctx
                .shared
                .borrow()
                .ext
                .get::<StorageState>()
                .streams
                .get(&args[0])
                .map(|s| (s.data.clone(), s.pos, s.name.clone()));
            let Some((data, pos, element)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // (A clone shares the bytes, an HGLOBAL too, #672.)
            let clone = new_stream(ctx, memory, data, &element);
            set_stream_pos(ctx, clone, pos);
            let _ = memory.write_ptr(args[1], u64::from(clone));
            ok(if clone == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_stream_grows_as_asked_but_not_past_what_otw_can_give() {
        // IStream::SetSize / a write at a position the program sought to
        // (#348): gigabytes are STG_E_MEDIUMFULL, not the kernel's heap.
        let mut data = vec![1u8, 2];
        assert!(grow(&mut data, Some(5)));
        assert_eq!(data, [1, 2, 0, 0, 0]);
        assert!(grow(&mut data, Some(1)));
        assert_eq!(data, [1]);
        assert!(!grow(&mut data, Some(0xFFFF_FFFF)));
        assert!(!grow(&mut data, None), "a position past usize");
        assert_eq!(data, [1]);
    }

    #[test]
    fn stat_lays_statstg_out_for_the_pointer_size() {
        // A 64-bit program's STATSTG has its type at 8 and cbSize at 16
        // (OLEPIC.EXE read a stream's size as 0 before, #648).
        for (ptr, kind, size, clsid, length) in [(4u32, 4usize, 8usize, 48usize, 72usize), (8, 8, 16, 56, 80)] {
            let ctx = ApiContext::default();
            let mut m = crate::win32::nt6::testing::Sparse::new(ptr);
            m.write_bytes(0x1000, &[0xEE; 96]).unwrap();
            write_stat(&ctx, &mut m, 0x1000, "", 2, 0x1234, [7; 16], 1);
            let b = m.read_bytes(0x1000, 96).unwrap();
            assert_eq!(u32::from_le_bytes(b[kind..kind + 4].try_into().unwrap()), 2, "{ptr}: type");
            assert_eq!(u64::from_le_bytes(b[size..size + 8].try_into().unwrap()), 0x1234, "{ptr}: cbSize");
            assert_eq!(&b[clsid..clsid + 16], [7; 16], "{ptr}: clsid");
            assert_eq!((b[length - 1], b[length]), (0, 0xEE), "{ptr}: its length");
        }
    }
}

/// OLE's and COM's objects outside the core (#401): structured storage,
/// bind contexts, pictures, the category manager, MSXML, the Task
/// Scheduler and the Windows Runtime, registered with the core: their
/// methods through OLE32's table (and the Task Scheduler's and the Windows
/// Runtime's own), their classes for CoCreateInstance and
/// RoGetActivationFactory.
pub struct Com;

/// What `leaves` registers.
pub static DLL: Com = Com;

impl crate::win32::dlls::Dll for Com {
    fn name(&self) -> &'static str {
        "com"
    }

    fn order(&self) -> u8 {
        110
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        use crate::win32::{bindctx, catmgr, msxml, picture, taskschd, winrt};
        let methods = STORAGE_METHODS.iter().chain(bindctx::METHODS).chain(picture::METHODS).chain(picture::DISP_METHODS).chain(picture::PERSIST_METHODS).chain(picture::CPC_METHODS).chain(picture::CP_METHODS).chain(catmgr::methods()).chain(msxml::methods());
        entries.extend(methods.map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
        entries.extend(winrt::entry_names().into_iter().map(|name| ("combase.dll".to_owned(), name)));
        entries.extend(taskschd::entry_names().into_iter().map(|name| ("taskschd.dll".to_owned(), name)));
        entries.extend(crate::win32::netlistmgr::entry_names().into_iter().map(|name| ("netprofm.dll".to_owned(), name)));
    }

    fn ole_arg_count(&self, dll: &str, name: &str) -> Option<usize> {
        use crate::win32::{bindctx, catmgr, msxml};
        match dll {
            "ole32.dll" => method_args(name)
                .or_else(|| bindctx::arg_count(name))
                .or_else(|| catmgr::arg_count(name))
                .or_else(|| msxml::arg_count(name))
                .or_else(|| api_args(name))
                .or_else(|| (name == "CreateBindCtx").then_some(2)),
            _ => None,
        }
    }

    fn ole_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], count: usize) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{bindctx, catmgr, msxml};
        match dll {
            "ole32.dll" if method_args(name).is_some() || api_args(name).is_some() => Some(dispatch(ctx, memory, name, args, count)),
            "ole32.dll" if catmgr::arg_count(name).is_some() => Some(catmgr::dispatch(ctx, memory, name, args)),
            "ole32.dll" if msxml::arg_count(name).is_some() => Some(msxml::dispatch(ctx, memory, name, args)),
            "ole32.dll" if bindctx::arg_count(name).is_some() => Some(bindctx::dispatch(ctx, memory, name, args)),
            // CreateBindCtx(reserved, &out).
            "ole32.dll" if name == "CreateBindCtx" => {
                let object = bindctx::create(ctx, memory);
                let _ = memory.write_ptr(args[1], u64::from(object));
                Some(Some(ApiOutcome::new(0, count)))
            }
            _ => None,
        }
    }

    // OLE pictures (`picture`): OleCreatePictureIndirect,
    // OleLoadPicturePath and the IPicture and IPictureDisp methods, with
    // whole arguments (a 64-bit DLL's IID may be above 4 GiB), for 32-bit
    // programs too.
    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::picture::arg_count(name)
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        crate::win32::picture::call(ctx, memory, name, a)
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        crate::win32::picture::arg_count(name).is_some()
    }

    fn ordinal_arg_count(&self, dll: &str, ordinal: u16) -> crate::win32::dlls::Answer<usize> {
        let name = crate::win32::picture::ordinal_name(ordinal).filter(|_| dll.eq_ignore_ascii_case("oleaut32.dll"))?;
        Some(crate::win32::picture::arg_count(name))
    }

    fn ordinal_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let name = crate::win32::picture::ordinal_name(ordinal).filter(|_| dll.eq_ignore_ascii_case("oleaut32.dll"))?;
        let count = crate::win32::picture::arg_count(name)?;
        let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        Some(crate::win32::picture::call(ctx, memory, name, &wide).map(|value| ApiOutcome::new(value as u32, count)))
    }

    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u32, iid: u32, out: u32) -> Option<u32> {
        use crate::win32::{catmgr, msxml, taskschd};
        if outer != 0 {
            return None;
        }
        let iid = |memory: &mut dyn GuestMemory| memory.read_bytes(iid, 16).unwrap_or_default();
        if clsid == catmgr::CLSID_CATMGR {
            let iid = iid(memory);
            return Some(catmgr::create(ctx, memory, &iid, out));
        }
        if msxml::is_document_class(clsid) {
            let iid = iid(memory);
            return Some(msxml::create(ctx, memory, &iid, out));
        }
        if taskschd::is_class(clsid) {
            let iid = iid(memory);
            return Some(taskschd::create(ctx, memory, &iid, out));
        }
        if crate::win32::netlistmgr::is_class(clsid) {
            let iid = iid(memory);
            return Some(crate::win32::netlistmgr::create(ctx, memory, &iid, out));
        }
        None
    }

    fn class_of_progid(&self, progid: &str) -> Option<[u8; 16]> {
        crate::win32::msxml::class_of_progid(progid)
    }

    fn activation_factory(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> Option<u64> {
        use crate::win32::winrt;
        (class == winrt::UI_SETTINGS).then(|| winrt::activation_factory(ctx, memory, class, iid, out))
    }

    fn late32_arg_count(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count32(text).or_else(|| winrt::arg_count32(text)).or_else(|| crate::win32::netlistmgr::arg_count32(text))?))
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{nt, taskschd, winrt};
        let text = name.as_str()?;
        let wide = |args: &[u32]| -> Vec<u64> { args.iter().map(|&a| u64::from(a)).collect() };
        if let Some(count) = taskschd::arg_count32(text) {
            return Some(taskschd::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if let Some(count) = crate::win32::netlistmgr::arg_count32(text) {
            return Some(crate::win32::netlistmgr::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        let count = winrt::arg_count32(text)?;
        let outcome = if text.starts_with("WR_") { winrt::call(ctx, memory, text, &wide(args)) } else { nt::call(ctx, memory, text, &wide(args)) };
        Some(outcome.map(|outcome| ApiOutcome { arg_count: count, ..outcome }))
    }

    fn arg_count64(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count(text).or_else(|| winrt::arg_count(text)).or_else(|| crate::win32::netlistmgr::arg_count(text))?))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        if text.starts_with("TS_") {
            return Some(taskschd::call(ctx, memory, text, args));
        }
        if text.starts_with("NL_") {
            return Some(crate::win32::netlistmgr::call(ctx, memory, text, args));
        }
        // A Windows Runtime function by name (RoGetActivationFactory, ...)
        // is the core's: only the objects' methods are here.
        text.starts_with("WR_").then(|| winrt::call(ctx, memory, text, args))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<StorageState>();
        shared.ext.reset::<crate::win32::netlistmgr::State>();
    }
}

#[cfg(test)]
mod leaf_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::pe::ImportName;
    use crate::win32::dlls::registry;
    use crate::win32::nt6::testing::{call32, x64, x86};
    use crate::win32::GuestMemory;

    #[test]
    fn a_stream_on_global_memory_is_as_long_as_the_block_was_asked_for() {
        // #656: over a 42-byte GlobalAlloc block (a GIF, OLEPIC.EXE) the
        // stream was 48 bytes, the heap's 16-byte units, and
        // OleLoadPicture kept six bytes of garbage after the GIF.
        let (ctx, mut m) = x86();
        let global = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalAlloc", &[0, 42]) as u32;
        m.write_bytes(global, &[7; 42]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[global, 0, 0x100]), 0);
        let stream = m.read_u32(0x100).unwrap();
        assert_eq!(super::stream_bytes(&ctx, &mut m, stream), Some(vec![7; 42]));
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateILockBytesOnHGlobal", &[global, 0, 0x104]), 0);
        let bytes = m.read_u32(0x104).unwrap();
        let length = ctx.shared.borrow().ext.get::<super::StorageState>().lockbytes.get(&bytes).map(|l| l.data.len());
        assert_eq!(length, Some(42));

        // #661: over a GMEM_MOVEABLE block (most programs' kind) the
        // stream has the block's data, not the bytes at its handle.
        let moveable = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalAlloc", &[0x2, 5]) as u32;
        let data = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalLock", &[moveable]) as u32;
        assert_ne!(data, moveable);
        m.write_bytes(data, b"GIF89").unwrap();
        call32(&ctx, &mut m, "KERNEL32.dll", "GlobalUnlock", &[moveable]);
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[moveable, 0, 0x108]), 0);
        let stream = m.read_u32(0x108).unwrap();
        assert_eq!(super::stream_bytes(&ctx, &mut m, stream), Some(b"GIF89".to_vec()));
    }

    #[test]
    fn ole_and_com_objects_reach_it_through_the_dll_registry() {
        // OLE's and COM's objects outside the core register with it
        // (#401): a stream on global memory and a bind context through
        // OLE32's table, their state in the leaf's; MSXML's class and
        // ProgID; the Task Scheduler's and the Windows Runtime's methods
        // for 32- and 64-bit programs; the Windows Runtime's activation.
        let (ctx, mut m) = x86();
        // CreateStreamOnHGlobal(NULL, TRUE, &stream).
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[0, 1, 0x100]), 0);
        assert_ne!(m.read_u32(0x100), Some(0));
        assert!(ctx.shared.borrow().ext.find::<super::StorageState>().is_some_and(|state| !state.streams.is_empty()), "the stream, in the leaf's state");
        ctx.shared.borrow_mut().reset_for_process();
        assert!(ctx.shared.borrow().ext.find::<super::StorageState>().is_some_and(|state| state.streams.is_empty()), "gone with the program");
        assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateBindCtx", &[0, 0x104]), 0);
        assert_ne!(m.read_u32(0x104), Some(0));
        assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::ByName("OleLoadPicturePath".into())), Some(6));
        assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::ByName("OleCreatePictureIndirect".into())), Some(4));
        assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::Ordinal(419)), Some(4), "by ordinal");
        assert_eq!(registry::class_of_progid(crate::win32::msxml::PROGIDS[0]), Some(crate::win32::msxml::CLSID_DOMDOCUMENT));
        let entries = crate::win32::entry_points();
        let method = crate::win32::winrt::entry_names().remove(0);
        let task_method = crate::win32::taskschd::entry_names().remove(0);
        for (dll, name) in [("OLE32.dll", crate::win32::bindctx::METHODS[0]), ("combase.dll", method.as_str()), ("taskschd.dll", task_method.as_str())] {
            assert!(entries.iter().any(|(d, n)| d == dll && n == name), "{dll}!{name}");
        }
        assert!(registry::late32_arg_count("combase.dll", &ImportName::ByName(method.clone())).is_some());
        assert!(registry::late32_arg_count("taskschd.dll", &ImportName::ByName(task_method.clone())).is_some());
        assert_eq!(registry::late32_arg_count("kernel32.dll", &ImportName::ByName("GetTickCount".into())), None);

        let (ctx, mut m) = x64();
        assert!(crate::win32::x64::arg_count(&ctx, "taskschd.dll", &ImportName::ByName(task_method)).is_some());
        let class = "Windows.UI.ViewManagement.UISettings";
        let _ = m.write_bytes(0x200, &crate::win32::shell::parse_guid("00000000-0000-0000-C000-000000000046").unwrap());
        let mut memory = crate::kernel::memory::AsDyn(&mut m);
        assert_eq!(registry::activation_factory(&ctx, &mut memory, class, 0x200, 0x300), Some(0));
        assert_eq!(registry::activation_factory(&ctx, &mut memory, "Windows.Nothing", 0x200, 0x300), None);
        assert_ne!(m.read_u64(0x300), Some(0));
    }
}

/// Streams and lock bytes on a program's HGLOBAL (#672), for 32- and
/// 64-bit programs, as ole32's hglobalstream and memlockbytes keep them.
#[cfg(test)]
mod hglobal_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::Args;
    use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
    use crate::win32::{ApiContext, GuestMemory};

    const S_OK: u64 = 0;
    const E_INVALIDARG: u64 = 0x8007_0057;
    const OUT: u64 = 0x100;
    const COUNT: u64 = 0x180;
    const BUFFER: u64 = 0x200;

    /// Both kinds of program: its context and memory, and whether it is
    /// 64-bit.
    fn programs() -> [(ApiContext, Sparse, bool); 2] {
        let (a, b) = x86();
        let (c, d) = x64();
        [(a, b, false), (c, d, true)]
    }

    /// `name` called as the program makes the call: a 32-bit one with its
    /// 64-bit values by value as two halves on the stack.
    fn call(ctx: &ApiContext, m: &mut Sparse, x64: bool, dll: &str, name: &str, args: &[u64]) -> u64 {
        if x64 {
            let outcome = crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
            return outcome.unwrap_or_else(|| panic!("{name}: not handled")).value.into();
        }
        let split: &[usize] = match name {
            "Stm_Seek" | "Stm_SetSize" | "Lkb_SetSize" | "Lkb_ReadAt" | "Lkb_WriteAt" => &[1],
            _ => &[],
        };
        let mut narrow = Vec::new();
        for (index, &value) in args.iter().enumerate() {
            narrow.push(value as u32);
            if split.contains(&index) {
                narrow.push((value >> 32) as u32);
            }
        }
        call32(ctx, m, dll, name, &narrow)
    }

    fn k32(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, x64, "KERNEL32.dll", name, args)
    }

    fn ole(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, x64, "ole32.dll", name, args)
    }

    /// What a call put in OUT (a pointer, a handle).
    fn out(m: &mut Sparse) -> u64 {
        m.read_ptr(OUT as u32).unwrap()
    }

    /// The HGLOBAL a stream (or lock bytes) lives in.
    fn hglobal(ctx: &ApiContext, m: &mut Sparse, x64: bool, of: &str, object: u64) -> u64 {
        m.write_ptr(OUT as u32, 0xDEAD_BEEF_DEAD_BEEF & if x64 { u64::MAX } else { 0xFFFF_FFFF }).unwrap();
        assert_eq!(ole(ctx, m, x64, of, &[object, OUT]), S_OK, "{of}");
        out(m)
    }

    /// A block's bytes, through GlobalLock.
    fn block(ctx: &ApiContext, m: &mut Sparse, x64: bool, handle: u64) -> Vec<u8> {
        let size = k32(ctx, m, x64, "GlobalSize", &[handle]);
        let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
        let bytes = m.read_bytes(data as u32, size as usize).unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        bytes
    }

    fn write(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, bytes: &[u8]) -> u64 {
        m.write_bytes(BUFFER as u32, bytes).unwrap();
        ole(ctx, m, x64, "Stm_Write", &[stream, BUFFER, bytes.len() as u64, COUNT])
    }

    fn read(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, len: u64) -> (u64, Vec<u8>) {
        let hr = ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, len, COUNT]);
        let count = m.read_u32(COUNT as u32).unwrap();
        (hr, m.read_bytes(BUFFER as u32, count as usize).unwrap())
    }

    fn seek(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, to: i64, origin: u64) {
        assert_eq!(ole(ctx, m, x64, "Stm_Seek", &[stream, to as u64, origin, 0]), S_OK);
    }

    #[test]
    fn a_stream_lives_in_the_programs_hglobal_and_gives_the_same_handle_back() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            // A moveable block of the program's with "abcd".
            let handle = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 4]);
            let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
            m.write_bytes(data as u32, b"abcd").unwrap();
            k32(ctx, m, x64, "GlobalUnlock", &[handle]);
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[handle, 1, OUT]), S_OK);
            let stream = out(m);

            // The same handle each time, not a new copy (which leaked).
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle, "x64 {x64}");
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle);

            // What the stream writes is in the block ...
            assert_eq!(write(ctx, m, x64, stream, b"XY"), S_OK);
            assert_eq!(block(ctx, m, x64, handle), b"XYcd");
            // ... and what the program writes in the block, the stream reads.
            let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
            m.write_bytes(data as u32 + 3, b"Q").unwrap();
            k32(ctx, m, x64, "GlobalUnlock", &[handle]);
            seek(ctx, m, x64, stream, 0, 0);
            assert_eq!(read(ctx, m, x64, stream, 4), (S_OK, b"XYcQ".to_vec()));

            // Writing past its end grows the block (GlobalReAlloc): the
            // same handle, the bytes kept.
            seek(ctx, m, x64, stream, 0, 2);
            assert_eq!(write(ctx, m, x64, stream, b"123456"), S_OK);
            assert_eq!(m.read_u32(COUNT as u32), Some(6));
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle);
            assert_eq!(block(ctx, m, x64, handle), b"XYcQ123456");
            // A read past its end: what there is, S_OK (as ole32's).
            seek(ctx, m, x64, stream, 8, 0);
            assert_eq!(read(ctx, m, x64, stream, 10), (S_OK, b"56".to_vec()));

            // SetSize resizes the block.
            assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[stream, 2]), S_OK);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 2);
            assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[stream, 1 << 32]), 0x8003_0001, "past 4 GiB");

            // A clone shares the block; the last Release frees it
            // (fDeleteOnRelease), not the first.
            assert_eq!(ole(ctx, m, x64, "Stm_Clone", &[stream, OUT]), S_OK);
            let clone = out(m);
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", clone), handle);
            seek(ctx, m, x64, clone, 0, 2);
            assert_eq!(write(ctx, m, x64, clone, b"!"), S_OK);
            assert_eq!(block(ctx, m, x64, handle), b"XY!");
            assert_eq!(ole(ctx, m, x64, "Stm_AddRef", &[stream]), 2);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 1);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3, "still the clone's");
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[clone]), 0);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 0, "freed");
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "the handle freed too");
        }
    }

    #[test]
    fn a_stream_on_no_hglobal_makes_a_moveable_block_the_program_keeps() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            // CreateStreamOnHGlobal(NULL, FALSE, &stream): a moveable block
            // of 0 bytes, the stream's.
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 0, OUT]), S_OK);
            let stream = out(m);
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromStream", stream);
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_some(), "x64 {x64}: a moveable block");
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 0);
            assert_eq!(write(ctx, m, x64, stream, b"hello"), S_OK);
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle, "the same handle as it grows");
            assert_ne!(k32(ctx, m, x64, "GlobalLock", &[handle]), handle, "its data is not at its handle");
            k32(ctx, m, x64, "GlobalUnlock", &[handle]);
            assert_eq!(block(ctx, m, x64, handle), b"hello");
            // Not fDeleteOnRelease: the block outlives the stream, the
            // program frees it.
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
            assert_eq!(block(ctx, m, x64, handle), b"hello");
            assert_eq!(k32(ctx, m, x64, "GlobalFree", &[handle]), 0);

            // A fixed block (the documentation asks for a moveable one;
            // programs give fixed ones too) grows by moving: the stream
            // keeps the new block, with the bytes.
            let fixed = k32(ctx, m, x64, "GlobalAlloc", &[0, 2]);
            m.write_bytes(fixed as u32, b"ok").unwrap();
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[fixed, 0, OUT]), S_OK);
            let stream = out(m);
            seek(ctx, m, x64, stream, 0, 2);
            assert_eq!(write(ctx, m, x64, stream, &[b'.'; 100]), S_OK);
            let grown = hglobal(ctx, m, x64, "GetHGlobalFromStream", stream);
            assert_eq!(&block(ctx, m, x64, grown)[..4], b"ok..");
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[grown]), 102);
        }
    }

    #[test]
    fn get_hglobal_from_stream_refuses_what_is_on_no_hglobal() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            // A storage's stream is in no HGLOBAL.
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[0, 0x1012, 0, OUT]), S_OK);
            let storage = out(m);
            m.write_bytes(BUFFER as u32, &crate::win32::nt6::testing::wide("S")).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, BUFFER, 0x1012, 0, 0, OUT]), S_OK);
            let stream = out(m);
            m.write_ptr(OUT as u32, 0x77).unwrap();
            assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[stream, OUT]), E_INVALIDARG, "x64 {x64}");
            assert_eq!(out(m), 0);
            assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[0x5000, OUT]), E_INVALIDARG, "no stream");
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, 0]), E_INVALIDARG, "nowhere to put it");
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, OUT]), S_OK);
            let stream = out(m);
            assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[stream, 0]), E_INVALIDARG, "nowhere to put the handle");
        }
    }

    #[test]
    fn lock_bytes_live_in_the_hglobal_too() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_some(), "x64 {x64}: a moveable block");
            // WriteAt past its end grows the block; ReadAt reads it.
            m.write_bytes(BUFFER as u32, b"zz").unwrap();
            assert_eq!(ole(ctx, m, x64, "Lkb_WriteAt", &[lockbytes, 4, BUFFER, 2, COUNT]), S_OK);
            assert_eq!(m.read_u32(COUNT as u32), Some(2));
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), handle);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 6);
            assert_eq!(&block(ctx, m, x64, handle)[4..], b"zz");
            let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
            m.write_bytes(data as u32, b"ab").unwrap();
            k32(ctx, m, x64, "GlobalUnlock", &[handle]);
            assert_eq!(ole(ctx, m, x64, "Lkb_ReadAt", &[lockbytes, 0, BUFFER, 10, COUNT]), S_OK);
            assert_eq!(m.read_u32(COUNT as u32), Some(6));
            assert_eq!(&m.read_bytes(BUFFER as u32, 2).unwrap(), b"ab");
            assert_eq!(ole(ctx, m, x64, "Lkb_SetSize", &[lockbytes, 3]), S_OK);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3);
            // A QueryInterface counts; the last Release frees the block.
            assert_eq!(ole(ctx, m, x64, "Lkb_QueryInterface", &[lockbytes, BUFFER, OUT]), S_OK);
            assert_eq!(out(m), lockbytes);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 1);
            assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "freed");

            // Over the program's block: its bytes, its handle back.
            let given = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 3]);
            let data = k32(ctx, m, x64, "GlobalLock", &[given]);
            m.write_bytes(data as u32, b"xyz").unwrap();
            k32(ctx, m, x64, "GlobalUnlock", &[given]);
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[given, 0, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), given);
            assert_eq!(ole(ctx, m, x64, "Lkb_ReadAt", &[lockbytes, 1, BUFFER, 10, COUNT]), S_OK);
            let count = m.read_u32(COUNT as u32).unwrap();
            assert_eq!(m.read_bytes(BUFFER as u32, count as usize).unwrap(), b"yz");
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
            assert_eq!(block(ctx, m, x64, given), b"xyz", "not fDeleteOnRelease: the program's still");
        }
    }
}
