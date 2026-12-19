//! OLE structured storage: `ILockBytes`, `IStorage` and `IStream` objects
//! with Rust-backed vtables. MFC's clipboard and embedding code saves
//! documents into storages. A storage's tree of storages and streams is
//! kept here while it is open; a root storage on lock bytes or on a file
//! reads it from a compound file there and writes it back as one
//! ([`crate::win32::cfb`], #674): on Commit, and in direct mode also when
//! it goes and before what is under it is read (GetHGlobalFromILockBytes,
//! ReadAt), so the bytes are a document another program or Windows reads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use crate::kernel::pe::ImportName;
use crate::win32::cfb;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const STG_E_FILENOTFOUND: u32 = 0x8003_0002;
const STG_E_FILEALREADYEXISTS: u32 = 0x8003_0050;
const STG_E_INVALIDFUNCTION: u32 = 0x8003_0001;
const STG_E_MEDIUMFULL: u32 = 0x8003_0070;
const STG_E_INVALIDPOINTER: u32 = 0x8003_0009;
const STG_E_ACCESSDENIED: u32 = 0x8003_0005;
const STG_E_WRITEFAULT: u32 = 0x8003_001D;
const STG_E_READFAULT: u32 = 0x8003_001E;
const STG_E_REVERTED: u32 = 0x8003_0102;
const STG_E_INVALIDNAME: u32 = 0x8003_00FC;
const STG_E_INVALIDFLAG: u32 = 0x8003_00FF;
const STATFLAG_NONAME: u32 = 1;
const STGTY_STORAGE: u32 = 1;
const STGTY_STREAM: u32 = 2;
const STGTY_LOCKBYTES: u32 = 3;
const STGMOVE_MOVE: u32 = 0;
const STGMOVE_COPY: u32 = 1;
/// IID_IStorage and IID_IStream, as CopyTo's exclusions name them.
const IID_ISTORAGE: [u8; 16] = [0x0B, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_ISTREAM: [u8; 16] = [0x0C, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const STGM_WRITE: u32 = 0x1;
const STGM_READWRITE: u32 = 0x2;
const STGM_TRANSACTED: u32 = 0x1_0000;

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

/// An element of a storage: a stream's bytes, or a storage's tree.
#[derive(Debug, Clone)]
pub enum Element {
    Stream(Buffer),
    Storage(Rc<RefCell<Node>>),
}

/// A storage's tree: what it holds, and what a compound file keeps of it
/// beside (its CLSID, state bits, creation and modification times as
/// FILETIMEs; #684).
#[derive(Debug, Default)]
pub struct Node {
    /// Each element by the name it was made with. Names are found as
    /// Windows compares them ([MS-CFB] 2.6.4, upper case): "Contents"
    /// opens "CONTENTS", and a storage holds one of the two (#684).
    pub elements: Vec<(String, Element)>,
    pub clsid: [u8; 16],
    pub state_bits: u32,
    pub ctime: u64,
    pub mtime: u64,
}

fn units(name: &str) -> Vec<u16> {
    name.encode_utf16().collect()
}

/// Whether Windows takes two element names for one.
fn same_name(a: &str, b: &str) -> bool {
    cfb::compare_names(&units(a), &units(b)).is_eq()
}

impl Node {
    fn position(&self, name: &str) -> Option<usize> {
        self.elements.iter().position(|(have, _)| same_name(have, name))
    }

    /// The element named `name` (in any case): its name as made, and it.
    pub fn get(&self, name: &str) -> Option<(String, Element)> {
        self.position(name).map(|i| self.elements[i].clone())
    }

    /// Stream `name`'s bytes, if `name` is a stream.
    pub fn stream(&self, name: &str) -> Option<Buffer> {
        match self.get(name)?.1 {
            Element::Stream(data) => Some(data),
            Element::Storage(_) => None,
        }
    }

    /// Storage `name`'s tree, if `name` is a storage.
    pub fn storage(&self, name: &str) -> Option<Rc<RefCell<Node>>> {
        match self.get(name)?.1 {
            Element::Storage(node) => Some(node),
            Element::Stream(_) => None,
        }
    }

    /// Element `name` taken out.
    pub fn remove(&mut self, name: &str) -> Option<(String, Element)> {
        self.position(name).map(|i| self.elements.remove(i))
    }

    /// `element` put in as `name`, in place of one of that name.
    pub fn put(&mut self, name: String, element: Element) {
        self.remove(&name);
        self.elements.push((name, element));
    }

    /// Its elements in the order Windows keeps and enumerates them (by
    /// length, then upper case).
    pub fn sorted(&self) -> Vec<(String, Element)> {
        let mut out = self.elements.clone();
        out.sort_by(|a, b| cfb::compare_names(&units(&a.0), &units(&b.0)));
        out
    }

    fn meta(&self) -> cfb::Meta {
        cfb::Meta { clsid: self.clsid, state_bits: self.state_bits, ctime: self.ctime, mtime: self.mtime }
    }

    fn with_meta(meta: cfb::Meta) -> Node {
        Node { clsid: meta.clsid, state_bits: meta.state_bits, ctime: meta.ctime, mtime: meta.mtime, ..Node::default() }
    }

    /// A new storage's tree: made now (Windows stamps a storage it creates).
    fn created_now() -> Node {
        let now = crate::win32::clock::now_filetime();
        Node { ctime: now, mtime: now, ..Node::default() }
    }
}

#[derive(Debug)]
pub struct StreamObject {
    pub data: Store,
    pub pos: u64,
    pub name: String,
    /// Its references (AddRef, QueryInterface, Release): at none it is
    /// gone, and its HGLOBAL with it if it is the last on it (#672).
    pub refs: u32,
    /// The root storage a storage's stream is in (reverted with it).
    pub root: Option<Rc<RefCell<Root>>>,
    /// The storage it is in, whose modification time a write updates.
    pub parent: Option<Weak<RefCell<Node>>>,
    /// Its element was destroyed, replaced or thrown away by Revert:
    /// STG_E_REVERTED, as on Windows (#687).
    pub reverted: bool,
    /// The storage object it was opened (or made) from, while that one
    /// lives (0 for none): its element counts as open there, so that
    /// storage does not open, rename or move it again (#720).
    pub from: u32,
}

/// An ILockBytes: its bytes, the root storage open on it, its references.
#[derive(Debug)]
pub struct LockBytes {
    pub data: Store,
    /// The storage open on it, to be written into it before it is read
    /// (a direct-mode storage's bytes are the document as it is).
    pub storage: Option<Weak<RefCell<Root>>>,
    pub refs: u32,
}

/// Where a root storage keeps its compound file.
#[derive(Debug, Clone, PartialEq)]
pub enum Medium {
    /// Nowhere (StgCreateDocfile with no name: scratch space).
    Memory,
    /// An ILockBytes: one of OTW's, or the program's own (through its
    /// ReadAt, WriteAt, SetSize, Stat).
    LockBytes(u32),
    /// A file, by the program's path.
    File(Vec<u8>),
}

/// A root storage: its tree, where it is kept, how it was opened.
#[derive(Debug)]
pub struct Root {
    pub node: Rc<RefCell<Node>>,
    pub medium: Medium,
    /// STGM_TRANSACTED: the medium changes on Commit only.
    pub transacted: bool,
    /// Opened to write (STGM_WRITE, STGM_READWRITE; created).
    pub writable: bool,
    /// Its last Release came: what is still open in it answers
    /// STG_E_REVERTED, as on Windows (#684).
    pub reverted: bool,
    /// The times SetElementTimes(NULL) gave a root on a file (creation,
    /// access, modification; None for one left): the file's own, and kept
    /// through its later writes, as NTFS keeps a time set through a
    /// handle (#721).
    pub file_times: [Option<u64>; 3],
}

impl Root {
    /// Its elements cannot change: opened only to read, and not
    /// transacted (a transacted one changes in memory, as Wine's).
    fn read_only(&self) -> bool {
        !self.writable && !self.transacted
    }
}

/// An IStorage: its tree, its name, its references and the root storage
/// it is in (itself, for the root).
#[derive(Debug)]
pub struct StorageObject {
    pub node: Rc<RefCell<Node>>,
    pub name: String,
    pub refs: u32,
    pub root: Rc<RefCell<Root>>,
    pub is_root: bool,
    /// The mode it was opened with (Stat's grfMode).
    pub mode: u32,
    /// Its element was destroyed, replaced or thrown away by Revert
    /// (#687).
    pub reverted: bool,
    /// The storage object it was opened (or made) from, while that one
    /// lives (0 for a root or none, #720).
    pub from: u32,
}

/// An IEnumSTATSTG (IStorage::EnumElements, #684): the storage's tree and
/// the last name it gave, as ole32 keeps it, so elements made or
/// destroyed while it goes are seen as Windows sees them.
#[derive(Debug)]
pub struct Enumerator {
    pub node: Rc<RefCell<Node>>,
    pub root: Rc<RefCell<Root>>,
    pub last: Option<String>,
    pub refs: u32,
    /// The storage it goes over was destroyed, replaced or reverted.
    pub reverted: bool,
    /// The sub-storage object it holds a reference on (0 for a root's):
    /// as ole32's, it keeps that storage open (#720).
    pub holds: u32,
}

/// Host state behind the guest's storage objects, keyed by object address.
#[derive(Debug, Default)]
pub struct StorageState {
    pub storages: HashMap<u32, StorageObject>,
    pub streams: HashMap<u32, StreamObject>,
    /// ILockBytes objects and the root storage created on them.
    pub lockbytes: HashMap<u32, LockBytes>,
    /// IEnumSTATSTG objects.
    pub enums: HashMap<u32, Enumerator>,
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
    "Sen_QueryInterface",
    "Sen_AddRef",
    "Sen_Release",
    "Sen_Next",
    "Sen_Skip",
    "Sen_Reset",
    "Sen_Clone",
];

pub fn method_args(name: &str) -> Option<usize> {
    Some(match name {
        "Lkb_AddRef" | "Lkb_Release" | "Lkb_Flush" | "Stg_AddRef" | "Stg_Release"
        | "Stg_Revert" | "Stm_AddRef" | "Stm_Release" | "Stm_Revert" | "Sen_AddRef"
        | "Sen_Release" | "Sen_Reset" => 1,
        "Stg_Commit" | "Stg_DestroyElement" | "Stg_SetClass" | "Stm_Commit" | "Stm_Clone"
        | "Sen_Skip" | "Sen_Clone" => 2,
        "Lkb_QueryInterface" | "Lkb_SetSize" | "Lkb_Stat" | "Stg_QueryInterface"
        | "Stg_RenameElement" | "Stg_SetStateBits" | "Stg_Stat" | "Stm_QueryInterface"
        | "Stm_SetSize" | "Stm_Stat" | "Sen_QueryInterface" => 3,
        "Stm_Read" | "Stm_Write" | "Sen_Next" => 4,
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
    root: Rc<RefCell<Root>>,
    is_root: bool,
    mode: u32,
    from: u32,
) -> u32 {
    let object = object(ctx, memory, "Stg_");
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<StorageState>().storages.insert(
            object,
            StorageObject { node, name: name.to_owned(), refs: 1, root, is_root, mode, reverted: false, from },
        );
    }
    object
}

/// A storage's tree.
fn storage_node(ctx: &ApiContext, storage: u32) -> Option<Rc<RefCell<Node>>> {
    ctx.shared.borrow().ext.find::<StorageState>()?.storages.get(&storage).map(|s| s.node.clone())
}

/// A tree as a compound file.
pub fn to_compound_file(node: &Node) -> Vec<u8> {
    fn nodes(node: &Node) -> Vec<cfb::Node> {
        node.elements
            .iter()
            .map(|(name, element)| match element {
                Element::Stream(data) => cfb::Node::Stream(units(name), data.borrow().clone()),
                Element::Storage(child) => {
                    let child = child.borrow();
                    cfb::Node::Storage(units(name), child.meta(), nodes(&child))
                }
            })
            .collect()
    }
    cfb::build_tree_with(&nodes(node), node.meta())
}

/// The tree of a compound file; None if it is not one.
pub fn from_compound_file(bytes: Vec<u8>) -> Option<Node> {
    fn fill(file: &cfb::Cfb, storage: usize, node: &mut Node, depth: u32) -> Option<()> {
        // (A tree that loops or is absurdly deep is not a document.)
        if depth > 64 {
            return None;
        }
        for index in file.children(storage) {
            let entry = &file.entries[index];
            let name = String::from_utf16_lossy(&entry.name);
            match entry.kind {
                cfb::STREAM => {
                    node.put(name, Element::Stream(Rc::new(RefCell::new(file.read(index).ok()?))));
                }
                cfb::STORAGE => {
                    let mut child = Node::with_meta(entry.meta());
                    fill(file, index, &mut child, depth + 1)?;
                    node.put(name, Element::Storage(Rc::new(RefCell::new(child))));
                }
                _ => {}
            }
        }
        Some(())
    }
    let file = cfb::Cfb::parse(bytes).ok()?;
    let mut root = Node::with_meta(file.entries[0].meta());
    fill(&file, 0, &mut root, 0)?;
    Some(root)
}

/// The program's ILockBytes methods by their vtable slot.
const LKB_ADDREF: u32 = 1;
const LKB_RELEASE: u32 = 2;
const LKB_READAT: u32 = 3;
const LKB_WRITEAT: u32 = 4;
const LKB_SETSIZE: u32 = 6;
const LKB_STAT: u32 = 9;

/// A ULARGE_INTEGER passed by value: two halves on a 32-bit stack, one
/// register in a 64-bit call.
fn large(memory: &dyn GuestMemory, value: u64) -> Vec<u32> {
    if memory.ptr_size() == 8 {
        // (OTW's guest addresses and the sizes here fit in 32 bits.)
        vec![value as u32]
    } else {
        vec![value as u32, (value >> 32) as u32]
    }
}

/// A block of OTW's heap for a call into the program, freed after `f`.
fn with_scratch<T>(ctx: &ApiContext, size: u32, f: impl FnOnce(u32) -> T) -> Option<T> {
    let scratch = ctx.shared.borrow_mut().heap.alloc(size.max(16))?;
    let result = f(scratch);
    ctx.shared.borrow_mut().heap.free(scratch);
    Some(result)
}

/// What lock bytes hold: OTW's own, or the program's read through its
/// Stat and ReadAt. None if they cannot be read.
fn read_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u32) -> Option<Vec<u8>> {
    if let Some(data) = lockbytes_data(ctx, lockbytes) {
        return Some(data.bytes(ctx, memory));
    }
    // STATSTG's cbSize: after the name pointer and the type.
    let size_at = if memory.ptr_size() == 8 { 16 } else { 8 };
    let size = with_scratch(ctx, 96, |stat| {
        let hr = crate::win32::clipboard::com_call(memory, lockbytes, LKB_STAT, &[stat, 1])?;
        (hr == S_OK).then(|| memory.read_bytes(stat + size_at, 8)).flatten().map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    })??;
    // (Not more than OTW would make a block of.)
    let size = u32::try_from(size).ok().filter(|&size| size <= 0x4000_0000)?;
    with_scratch(ctx, size + 4, |buffer| {
        let done = buffer + size;
        let mut args = large(memory, 0);
        args.extend([buffer, size, done]);
        let hr = crate::win32::clipboard::com_call(memory, lockbytes, LKB_READAT, &args)?;
        let read = memory.read_u32(done)?.min(size);
        (hr == S_OK).then(|| memory.read_bytes(buffer, read as usize)).flatten()
    })?
}

/// `bytes` made all that lock bytes hold: S_OK, or why not.
fn write_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u32, bytes: &[u8]) -> u32 {
    if let Some(data) = lockbytes_data(ctx, lockbytes) {
        if !data.set_size(ctx, memory, Some(bytes.len() as u64)) || !data.write(ctx, memory, 0, bytes) {
            return STG_E_MEDIUMFULL;
        }
        return S_OK;
    }
    let size = bytes.len() as u32;
    with_scratch(ctx, size + 4, |buffer| {
        let done = buffer + size;
        let _ = memory.write_bytes(buffer, bytes);
        let mut args = large(memory, 0);
        args.extend([buffer, size, done]);
        let hr = crate::win32::clipboard::com_call(memory, lockbytes, LKB_WRITEAT, &args).unwrap_or(STG_E_WRITEFAULT);
        if hr != S_OK {
            return hr;
        }
        let args = large(memory, u64::from(size));
        // (SetSize after: lock bytes that were longer end with the file.)
        let _ = crate::win32::clipboard::com_call(memory, lockbytes, LKB_SETSIZE, &args);
        S_OK
    })
    .unwrap_or(E_OUTOFMEMORY)
}

/// A program's path from its wide string (UTF-8, whole: #706).
fn wide_path(memory: &mut dyn GuestMemory, va: u32) -> Vec<u8> {
    crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr(memory, va))
}

/// What a root storage's medium holds: None for nothing (no file, no
/// memory medium) or what cannot be read.
fn read_medium(ctx: &ApiContext, memory: &mut dyn GuestMemory, medium: &Medium) -> Option<Vec<u8>> {
    match medium {
        Medium::Memory => None,
        Medium::LockBytes(lockbytes) => read_lockbytes(ctx, memory, *lockbytes),
        Medium::File(path) => std::fs::read(crate::win32::crt::host_path_in(ctx, path)?).ok(),
    }
}

/// A root storage written to its medium as a compound file: S_OK, or why
/// not. One opened only to read is not written.
fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, root: &Rc<RefCell<Root>>) -> u32 {
    let (bytes, medium) = {
        let root = root.borrow();
        if !root.writable || root.medium == Medium::Memory {
            return S_OK;
        }
        let bytes = to_compound_file(&root.node.borrow());
        (bytes, root.medium.clone())
    };
    match medium {
        Medium::Memory => S_OK,
        Medium::LockBytes(lockbytes) => write_lockbytes(ctx, memory, lockbytes, &bytes),
        Medium::File(path) => match crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write) {
            Ok(host) if std::fs::write(&host, &bytes).is_ok() => {
                // (Times SetElementTimes gave it stay, as NTFS keeps a
                // time set through a handle past its later writes, #721.)
                let [created, accessed, written] = root.borrow().file_times;
                if created.or(accessed).or(written).is_some() {
                    crate::win32::kernel32::set_host_times(&host, created, accessed, written);
                }
                S_OK
            }
            Ok(_) => STG_E_WRITEFAULT,
            Err(_) => STG_E_ACCESSDENIED,
        },
    }
}

/// Before lock bytes are read: a direct-mode storage open on them written
/// into them, so they hold the document as it is.
fn sync_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u32) {
    let root = ctx
        .shared
        .borrow()
        .ext
        .find::<StorageState>()
        .and_then(|state| state.lockbytes.get(&lockbytes))
        .and_then(|l| l.storage.as_ref())
        .and_then(Weak::upgrade);
    if let Some(root) = root {
        if !root.borrow().transacted {
            save(ctx, memory, &root);
        }
    }
}

/// A root storage's hold on its lock bytes taken (AddRef) or let go
/// (Release): OTW's counted here, the program's through its methods.
fn hold_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u32, hold: bool) {
    if lockbytes_data(ctx, lockbytes).is_some() {
        if hold {
            add_ref(ctx, lockbytes, 1);
        } else {
            release_object(ctx, lockbytes, false);
        }
    } else {
        let _ = crate::win32::clipboard::com_call(memory, lockbytes, if hold { LKB_ADDREF } else { LKB_RELEASE }, &[]);
    }
}

/// A Release of a stream (`stream`) or lock bytes: their references now;
/// at none they are gone, and their HGLOBAL with them if it was the last
/// on it and asked to be (#672).
fn release_object(ctx: &ApiContext, object: u32, stream: bool) -> u32 {
    let refs = add_ref(ctx, object, -1);
    if refs == 0 {
        let data = {
            let mut shared = ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<StorageState>();
            if stream {
                state.streams.remove(&object).map(|s| s.data)
            } else {
                state.lockbytes.remove(&object).map(|l| l.data)
            }
        };
        if let Some(data) = data {
            data.release(ctx);
        }
    }
    refs
}

/// A Release of a storage: its references now. At none it is gone; a
/// root storage in direct mode writes itself to its medium first, then
/// lets its lock bytes go (#674).
fn release_storage(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u32) -> u32 {
    let refs = add_ref(ctx, storage, -1);
    if refs != 0 {
        return refs;
    }
    let Some(object) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().storages.remove(&storage) else {
        return 0;
    };
    // What was opened from it is on its lists no more (#720). A
    // sub-storage's last Release also reverts what was opened through it,
    // and through those in turn, and the enumerators over them: they
    // answer STG_E_REVERTED from now on, as ole32's
    // StorageInternalImpl_Destroy invalidates them (Wine's
    // StorageBaseImpl_DeleteAll, test_parent_free; #736). A root's
    // reverts all that is in it below.
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<StorageState>();
        let mut through = HashSet::new();
        through.insert(storage);
        if !object.is_root {
            loop {
                let more: Vec<u32> = state.storages.iter().filter(|(id, s)| through.contains(&s.from) && !through.contains(*id)).map(|(id, _)| *id).collect();
                if more.is_empty() {
                    break;
                }
                through.extend(more);
            }
            for (id, child) in state.storages.iter_mut() {
                child.reverted |= through.contains(id);
            }
            for stream in state.streams.values_mut().filter(|s| through.contains(&s.from)) {
                stream.reverted = true;
            }
            for enumerator in state.enums.values_mut().filter(|e| through.contains(&e.holds)) {
                enumerator.reverted = true;
            }
        }
        for stream in state.streams.values_mut().filter(|s| s.from == storage) {
            stream.from = 0;
        }
        for child in state.storages.values_mut().filter(|s| s.from == storage) {
            child.from = 0;
        }
    }
    if object.is_root {
        if !object.root.borrow().transacted {
            save(ctx, memory, &object.root);
        }
        // (What is still open in it is reverted, #684.)
        object.root.borrow_mut().reverted = true;
        let medium = object.root.borrow().medium.clone();
        if let Medium::LockBytes(lockbytes) = medium {
            if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().lockbytes.get_mut(&lockbytes) {
                entry.storage = None;
            }
            hold_lockbytes(ctx, memory, lockbytes, false);
        }
    }
    0
}

/// A new root storage on `medium` over `node`, its object (0 for no
/// memory), holding lock bytes it is on.
fn new_root(ctx: &ApiContext, memory: &mut dyn GuestMemory, node: Node, medium: Medium, mode: u32, writable: bool, name: &str) -> u32 {
    let node = Rc::new(RefCell::new(node));
    let root = Rc::new(RefCell::new(Root { node: node.clone(), medium: medium.clone(), transacted: mode & STGM_TRANSACTED != 0, writable, reverted: false, file_times: [None; 3] }));
    let storage = new_storage(ctx, memory, node, name, root.clone(), true, mode, 0);
    if storage != 0 {
        if let Medium::LockBytes(lockbytes) = medium {
            hold_lockbytes(ctx, memory, lockbytes, true);
            if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().lockbytes.get_mut(&lockbytes) {
                entry.storage = Some(Rc::downgrade(&root));
            }
        }
    }
    storage
}

fn new_stream(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    data: Store,
    name: &str,
    root: Option<Rc<RefCell<Root>>>,
    parent: Option<Weak<RefCell<Node>>>,
    from: u32,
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
                root,
                parent,
                reverted: false,
                from,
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
    new_stream(ctx, memory, Store::Bytes(Rc::new(RefCell::new(bytes))), "", None, None, 0)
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

/// What a STATSTG says.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stat {
    /// Its name (None: a NULL pointer).
    pub name: Option<String>,
    pub kind: u32,
    pub size: u64,
    pub mtime: u64,
    pub ctime: u64,
    pub atime: u64,
    pub mode: u32,
    pub clsid: [u8; 16],
    pub state_bits: u32,
}

impl Stat {
    /// An element of a storage, as IEnumSTATSTG::Next gives it: a
    /// stream's size; a storage's CLSID, state bits and times.
    fn of_element(name: &str, element: &Element) -> Stat {
        match element {
            Element::Stream(data) => Stat { name: Some(name.to_owned()), kind: STGTY_STREAM, size: data.borrow().len() as u64, ..Stat::default() },
            Element::Storage(node) => {
                let node = node.borrow();
                Stat { name: Some(name.to_owned()), kind: STGTY_STORAGE, mtime: node.mtime, ctime: node.ctime, clsid: node.clsid, state_bits: node.state_bits, ..Stat::default() }
            }
        }
    }
}

/// The size of a STATSTG: 72 bytes, 80 in a 64-bit process.
fn stat_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 {
        80
    } else {
        72
    }
}

/// Write a STATSTG. Names are allocated with the task allocator (none
/// with STATFLAG_NONAME).
fn write_stat(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, stat: &Stat, flag: u32) {
    // STATSTG: the name pointer, type, cbSize (8-aligned), mtime, ctime,
    // atime, grfMode, grfLocksSupported, clsid, grfStateBits, reserved.
    let wide_ptr = memory.ptr_size() == 8;
    let at = |offset: usize| if wide_ptr { offset + 8 } else { offset };
    let mut bytes = vec![0u8; stat_size(memory) as usize];
    if let Some(name) = stat.name.as_deref().filter(|_| flag & STATFLAG_NONAME == 0) {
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
    bytes[kind_at..kind_at + 4].copy_from_slice(&stat.kind.to_le_bytes());
    bytes[at(8)..at(16)].copy_from_slice(&stat.size.to_le_bytes());
    bytes[at(16)..at(24)].copy_from_slice(&stat.mtime.to_le_bytes());
    bytes[at(24)..at(32)].copy_from_slice(&stat.ctime.to_le_bytes());
    bytes[at(32)..at(40)].copy_from_slice(&stat.atime.to_le_bytes());
    bytes[at(40)..at(44)].copy_from_slice(&stat.mode.to_le_bytes());
    bytes[at(48)..at(64)].copy_from_slice(&stat.clsid);
    bytes[at(64)..at(68)].copy_from_slice(&stat.state_bits.to_le_bytes());
    let _ = memory.write_bytes(out, &bytes);
}

/// A copy of a tree: new bytes, new trees.
fn deep_copy(from: &Node) -> Node {
    let mut to = Node::with_meta(from.meta());
    for (name, element) in &from.elements {
        let copy = match element {
            Element::Stream(data) => Element::Stream(Rc::new(RefCell::new(data.borrow().clone()))),
            Element::Storage(child) => Element::Storage(Rc::new(RefCell::new(deep_copy(&child.borrow())))),
        };
        to.elements.push((name.clone(), copy));
    }
    to
}

/// What IStorage::CopyTo leaves out: sub-storages (IID_IStorage
/// excluded), streams (IID_IStream), and names at the top (the SNB,
/// compared exactly, as ole32 does).
#[derive(Debug, Default)]
struct Exclude {
    storages: bool,
    streams: bool,
    names: Vec<String>,
}

/// `from` copied into `to` as IStorage::CopyTo copies (ole32's
/// CopyStorageEntryTo): its CLSID and state bits; each stream in place of
/// what `to` holds of its name; each storage into the one of its name,
/// made (now) if there is none, merged if there is. `from` is a copy of
/// its own, so `to` may be inside the tree it came from.
/// STG_E_FILENOTFOUND where a storage meets a stream of its name. A
/// storage something is copied into is changed now (#687).
fn merge_into(from: &Node, to: &mut Node, exclude: &Exclude, top: bool) -> Result<(), u32> {
    to.clsid = from.clsid;
    to.state_bits = from.state_bits;
    let copied = from.elements.iter().any(|(name, element)| !(top && exclude.names.contains(name)) && match element {
        Element::Stream(_) => !exclude.streams,
        Element::Storage(_) => !exclude.storages,
    });
    if copied {
        to.mtime = crate::win32::clock::now_filetime();
    }
    for (name, element) in from.sorted() {
        if top && exclude.names.iter().any(|skip| *skip == name) {
            continue;
        }
        match element {
            Element::Stream(_) if exclude.streams => {}
            Element::Storage(_) if exclude.storages => {}
            Element::Stream(data) => to.put(name, Element::Stream(Rc::new(RefCell::new(data.borrow().clone())))),
            Element::Storage(child) => {
                let target = match to.get(&name) {
                    Some((_, Element::Storage(target))) => target,
                    Some((_, Element::Stream(_))) => return Err(STG_E_FILENOTFOUND),
                    None => {
                        let target = Rc::new(RefCell::new(Node::created_now()));
                        to.put(name, Element::Storage(target.clone()));
                        target
                    }
                };
                merge_into(&child.borrow(), &mut target.borrow_mut(), exclude, false)?;
            }
        }
    }
    Ok(())
}

// ── Copies into a program's own IStorage (#687) ──
// As ole32 copies into any IStorage (Wine's StorageBaseImpl_CopyTo,
// CopyChildEntryTo, MoveElementTo): through the destination's own
// methods, so a program's storage (an OLE container's wrapper of another
// storage, a .NET COM-interop one) gets the elements as it would from
// Windows.

/// The program's IStorage and IStream methods by their vtable slot.
const STG_RELEASE: u32 = 2;
const STG_CREATESTREAM: u32 = 3;
const STG_CREATESTORAGE: u32 = 5;
const STG_OPENSTORAGE: u32 = 6;
const STG_SETCLASS: u32 = 15;
const STG_SETSTATEBITS: u32 = 16;
const STM_RELEASE: u32 = 2;
const STM_WRITE: u32 = 4;
const STM_SETSIZE: u32 = 6;
/// The modes ole32 makes and opens the destination's elements with.
const STGM_SHARE_EXCLUSIVE: u32 = 0x10;
const STGM_FAILIFTHERE: u32 = 0;
/// How much of a stream goes to the destination's Write at a time.
const COPY_CHUNK: usize = 0x1000;

const STGM_CONVERT: u32 = 0x2_0000;
const STGM_PRIORITY: u32 = 0x4_0000;
const STGM_NOSCRATCH: u32 = 0x10_0000;
const STGM_NOSNAPSHOT: u32 = 0x20_0000;
const STGM_DIRECT_SWMR: u32 = 0x40_0000;
const STGM_DELETEONRELEASE: u32 = 0x400_0000;
const STGM_SIMPLE: u32 = 0x800_0000;
const STGM_SHARE_DENY_WRITE: u32 = 0x20;
const STG_E_INVALIDPARAMETER: u32 = 0x8003_0057;

/// Whether ole32 takes `mode` at all (Wine's validateSTGM): flags it
/// knows, one access, one share mode (none only transacted), one create
/// mode, and none of the pairs it refuses.
fn valid_mode(mode: u32) -> bool {
    let known = 0xF0FF | STGM_TRANSACTED | STGM_CONVERT | STGM_PRIORITY | STGM_NOSCRATCH | STGM_NOSNAPSHOT | STGM_DIRECT_SWMR | STGM_DELETEONRELEASE | STGM_SIMPLE;
    let (access, share, create) = (mode & 0xF, mode & 0xF0, mode & 0xF000);
    let transacted = mode & STGM_TRANSACTED != 0;
    mode & !known == 0
        && access <= STGM_READWRITE
        && (share != 0 || transacted)
        && share <= 0x40
        && (create == STGM_CREATE || create == STGM_FAILIFTHERE)
        && !(transacted && mode & STGM_SIMPLE != 0)
        && !(create == STGM_CREATE && mode & STGM_CONVERT != 0)
        && !(mode & STGM_NOSCRATCH != 0 && !transacted)
        && !(mode & STGM_NOSNAPSHOT != 0 && (!transacted || share == STGM_SHARE_EXCLUSIVE || share == STGM_SHARE_DENY_WRITE))
}

/// What ole32 answers when a storage opened with `parent` mode is asked
/// to open or make an element with `mode` (#737), before it looks for
/// the element; None if it goes on. As Wine's StorageBaseImpl_OpenStream,
/// OpenStorage, CreateStream and CreateStorage, whose tests native
/// Windows passes: an element needs STGM_SHARE_EXCLUSIVE (a storage made
/// does not); a stream is neither deleted on release nor transacted; a
/// storage not transacted gives no element more access than its own
/// (STGM_READ < STGM_WRITE < STGM_READWRITE), and makes none if it was
/// opened only to read.
fn refused_mode(call: &str, parent: u32, mode: u32) -> Option<u32> {
    let share_exclusive = mode & 0xF0 == STGM_SHARE_EXCLUSIVE;
    let wider = parent & STGM_TRANSACTED == 0 && mode & 0xF > parent & 0xF;
    let read_only = parent & STGM_TRANSACTED == 0 && parent & 0xF == 0;
    match call {
        "Stg_OpenStream" => {
            if !valid_mode(mode) || !share_exclusive {
                Some(STG_E_INVALIDFLAG)
            } else if mode & (STGM_DELETEONRELEASE | STGM_TRANSACTED) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if wider {
                Some(STG_E_INVALIDFLAG)
            } else {
                None
            }
        }
        "Stg_OpenStorage" => {
            if parent & STGM_SIMPLE != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if !valid_mode(mode) {
                Some(STG_E_INVALIDFLAG)
            } else if !share_exclusive || mode & (STGM_DELETEONRELEASE | STGM_PRIORITY) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if wider {
                Some(STG_E_ACCESSDENIED)
            } else {
                None
            }
        }
        "Stg_CreateStream" => {
            if !valid_mode(mode) || !share_exclusive {
                Some(STG_E_INVALIDFLAG)
            } else if mode & (STGM_DELETEONRELEASE | STGM_TRANSACTED) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if read_only || wider {
                Some(STG_E_ACCESSDENIED)
            } else if parent & STGM_SIMPLE != 0 && mode & STGM_CREATE != 0 {
                Some(STG_E_INVALIDFLAG)
            } else {
                None
            }
        }
        _ => {
            if parent & STGM_SIMPLE != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if !valid_mode(mode) || mode & STGM_DELETEONRELEASE != 0 {
                Some(STG_E_INVALIDFLAG)
            } else if wider {
                Some(STG_E_ACCESSDENIED)
            } else {
                None
            }
        }
    }
}

/// One of the program's methods called with `name` as a wide string and
/// a pointer for what it makes: (its HRESULT, what it made).
fn call_making(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, slot: u32, name: &str, args: impl Fn(u32, u32) -> Vec<u32>) -> (u32, u32) {
    let wide: Vec<u8> = name.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
    with_scratch(ctx, wide.len() as u32 + 16, |scratch| {
        let (text, made) = (scratch + 8, scratch);
        let _ = memory.write_bytes(text, &wide);
        let _ = memory.write_ptr(made, 0);
        let hr = crate::win32::clipboard::com_call(memory, object, slot, &args(text, made)).unwrap_or(STG_E_INVALIDFUNCTION);
        (hr, memory.read_ptr(made).unwrap_or(0) as u32)
    })
    .unwrap_or((E_OUTOFMEMORY, 0))
}

/// The program's IStorage::CreateStream(name, mode, 0, 0, &stream).
fn their_create_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u32, name: &str, mode: u32) -> (u32, u32) {
    call_making(ctx, memory, storage, STG_CREATESTREAM, name, |text, made| vec![text, mode, 0, 0, made])
}

/// The program's IStorage::CreateStorage(name, mode, 0, 0, &storage).
fn their_create_storage(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u32, name: &str, mode: u32) -> (u32, u32) {
    call_making(ctx, memory, storage, STG_CREATESTORAGE, name, |text, made| vec![text, mode, 0, 0, made])
}

/// `bytes` written to the program's stream through its Write, a chunk at
/// a time: S_OK, its failure, or STG_E_MEDIUMFULL if it took fewer.
fn write_their_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u32, bytes: &[u8]) -> u32 {
    with_scratch(ctx, COPY_CHUNK as u32 + 8, |scratch| {
        let done = scratch + COPY_CHUNK as u32;
        for chunk in bytes.chunks(COPY_CHUNK) {
            let _ = memory.write_bytes(scratch, chunk);
            let _ = memory.write_u32(done, 0);
            let hr = crate::win32::clipboard::com_call(memory, stream, STM_WRITE, &[scratch, chunk.len() as u32, done]).unwrap_or(STG_E_WRITEFAULT);
            if hr & 0x8000_0000 != 0 {
                return hr;
            }
            if memory.read_u32(done).unwrap_or(0) as usize != chunk.len() {
                return STG_E_MEDIUMFULL;
            }
        }
        S_OK
    })
    .unwrap_or(E_OUTOFMEMORY)
}

/// A tree copied into the program's IStorage `dest` as ole32's CopyTo
/// copies: SetClass and SetStateBits (STG_E_INVALIDFUNCTION from the
/// latter taken as "not kept"), then for each element left in, a storage
/// made with CreateStorage (STGM_FAILIFTHERE; one there opened with
/// OpenStorage) and copied into the same way, a stream made with
/// CreateStream (STGM_CREATE), sized with SetSize and written with Write.
/// Each is released after. The first failure stops it and is the answer.
fn copy_to_theirs(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: &Node, dest: u32, exclude: &Exclude, top: bool) -> u32 {
    let hr = with_scratch(ctx, 16, |clsid| {
        let _ = memory.write_bytes(clsid, &from.clsid);
        crate::win32::clipboard::com_call(memory, dest, STG_SETCLASS, &[clsid]).unwrap_or(STG_E_INVALIDFUNCTION)
    })
    .unwrap_or(E_OUTOFMEMORY);
    if hr & 0x8000_0000 != 0 {
        return hr;
    }
    let hr = crate::win32::clipboard::com_call(memory, dest, STG_SETSTATEBITS, &[from.state_bits, u32::MAX]).unwrap_or(STG_E_INVALIDFUNCTION);
    if hr & 0x8000_0000 != 0 && hr != STG_E_INVALIDFUNCTION {
        return hr;
    }
    for (name, element) in from.sorted() {
        if top && exclude.names.contains(&name) {
            continue;
        }
        let hr = match element {
            Element::Stream(_) if exclude.streams => S_OK,
            Element::Storage(_) if exclude.storages => S_OK,
            Element::Storage(child) => {
                let mode = STGM_FAILIFTHERE | STGM_WRITE | STGM_SHARE_EXCLUSIVE;
                let (mut hr, mut made) = their_create_storage(ctx, memory, dest, &name, mode);
                if hr == STG_E_FILEALREADYEXISTS {
                    // OpenStorage(name, NULL, mode, NULL, 0, &storage).
                    (hr, made) = call_making(ctx, memory, dest, STG_OPENSTORAGE, &name, |text, out| vec![text, 0, mode, 0, 0, out]);
                }
                if hr & 0x8000_0000 == 0 && made != 0 {
                    hr = copy_to_theirs(ctx, memory, &child.borrow(), made, exclude, false);
                    let _ = crate::win32::clipboard::com_call(memory, made, STG_RELEASE, &[]);
                }
                hr
            }
            Element::Stream(data) => {
                let (hr, made) = their_create_stream(ctx, memory, dest, &name, STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE);
                if hr & 0x8000_0000 != 0 || made == 0 {
                    hr
                } else {
                    let bytes = data.borrow().clone();
                    let size = large(memory, bytes.len() as u64);
                    let _ = crate::win32::clipboard::com_call(memory, made, STM_SETSIZE, &size);
                    let hr = write_their_stream(ctx, memory, made, &bytes);
                    let _ = crate::win32::clipboard::com_call(memory, made, STM_RELEASE, &[]);
                    hr
                }
            }
        };
        if hr & 0x8000_0000 != 0 {
            return hr;
        }
    }
    S_OK
}

/// Element `element` (a copy of its own) made in the program's IStorage
/// `dest` as `name`, as ole32's MoveElementTo makes it there: a stream
/// with CreateStream and written; a storage with CreateStorage and
/// copied into as CopyTo copies. Moved, it may not take the place of one
/// of that name (STGM_FAILIFTHERE); copied, it does (STGM_CREATE).
fn move_to_theirs(ctx: &ApiContext, memory: &mut dyn GuestMemory, element: &Element, dest: u32, name: &str, flags: u32) -> u32 {
    let mode = STGM_WRITE | STGM_SHARE_EXCLUSIVE | if flags == STGMOVE_MOVE { STGM_FAILIFTHERE } else { STGM_CREATE };
    let (hr, made) = match element {
        Element::Stream(_) => their_create_stream(ctx, memory, dest, name, mode),
        Element::Storage(_) => their_create_storage(ctx, memory, dest, name, mode),
    };
    if hr & 0x8000_0000 != 0 || made == 0 {
        return if hr & 0x8000_0000 != 0 { hr } else { STG_E_INVALIDFUNCTION };
    }
    match element {
        Element::Stream(data) => {
            let bytes = data.borrow().clone();
            let hr = write_their_stream(ctx, memory, made, &bytes);
            let _ = crate::win32::clipboard::com_call(memory, made, STM_RELEASE, &[]);
            hr
        }
        Element::Storage(child) => {
            let hr = copy_to_theirs(ctx, memory, &child.borrow(), made, &Exclude::default(), true);
            let _ = crate::win32::clipboard::com_call(memory, made, STG_RELEASE, &[]);
            hr
        }
    }
}

/// Whether `inner` is `outer` or inside it.
fn within(inner: &Rc<RefCell<Node>>, outer: &Rc<RefCell<Node>>) -> bool {
    if Rc::ptr_eq(inner, outer) {
        return true;
    }
    outer.borrow().elements.iter().any(|(_, element)| matches!(element, Element::Storage(child) if within(inner, child)))
}

/// An element name Windows takes: up to 31 UTF-16 units, none of `!`,
/// `:`, `/` or `\\` ([MS-CFB] 2.6.1).
fn valid_name(name: &str) -> bool {
    let length = name.encode_utf16().count();
    (1..=31).contains(&length) && !name.contains(['!', ':', '/', '\\'])
}

/// OLE32 functions that create storage objects.
pub fn api_args(name: &str) -> Option<usize> {
    Some(match name {
        "GetHGlobalFromStream"
        | "GetHGlobalFromILockBytes"
        | "StgIsStorageILockBytes"
        | "StgIsStorageFile"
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
        "StgCreateDocfileOnILockBytes" | "StgCreateDocfile" | "StgSetTimes" => 4,
        "StgOpenStorageOnILockBytes" | "StgOpenStorage" => 6,
        _ => return None,
    })
}

/// A stream's, lock bytes' or storage's references changed by `by`: how
/// many it has now (0 for what is none of them).
fn add_ref(ctx: &ApiContext, object: u32, by: i32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<StorageState>();
    let refs = if let Some(stream) = state.streams.get_mut(&object) {
        &mut stream.refs
    } else if let Some(lockbytes) = state.lockbytes.get_mut(&object) {
        &mut lockbytes.refs
    } else if let Some(storage) = state.storages.get_mut(&object) {
        &mut storage.refs
    } else if let Some(enumerator) = state.enums.get_mut(&object) {
        &mut enumerator.refs
    } else {
        return 0;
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

/// The mode a storage object was opened (or made) with.
fn storage_mode(ctx: &ApiContext, storage: u32) -> u32 {
    ctx.shared.borrow().ext.find::<StorageState>().and_then(|state| state.storages.get(&storage)).map_or(0, |s| s.mode)
}

/// A storage object's tree, its root and whether it is the root.
fn storage_parts(ctx: &ApiContext, storage: u32) -> Option<(Rc<RefCell<Node>>, Rc<RefCell<Root>>, bool)> {
    let shared = ctx.shared.borrow();
    let object = shared.ext.find::<StorageState>()?.storages.get(&storage)?;
    Some((object.node.clone(), object.root.clone(), object.is_root))
}

/// Whether a storage, a storage's stream or an enumerator is in a root
/// storage that had its last Release.
fn is_reverted(ctx: &ApiContext, object: u32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(state) = shared.ext.find::<StorageState>() else { return false };
    let (root, own) = if let Some(s) = state.storages.get(&object) {
        (Some(s.root.clone()), s.reverted)
    } else if let Some(s) = state.streams.get(&object) {
        (s.root.clone(), s.reverted)
    } else if let Some(e) = state.enums.get(&object) {
        (Some(e.root.clone()), e.reverted)
    } else {
        (None, false)
    };
    own || root.is_some_and(|root| root.borrow().reverted)
}

/// What is open in `root` on an element no longer in its tree (destroyed,
/// replaced by one made with STGM_CREATE, moved away, thrown away by
/// Revert) reverted: its streams, storages and enumerators answer
/// STG_E_REVERTED from now on, as ole32 invalidates them (Wine's
/// deleteStreamContents, deleteStorageContents, StorageBaseImpl_DeleteAll;
/// #687).
fn revert_detached(ctx: &ApiContext, root: &Rc<RefCell<Root>>) {
    fn collect(node: &Rc<RefCell<Node>>, nodes: &mut HashSet<*const RefCell<Node>>, buffers: &mut HashSet<*const RefCell<Vec<u8>>>) {
        nodes.insert(Rc::as_ptr(node));
        for (_, element) in &node.borrow().elements {
            match element {
                Element::Stream(data) => {
                    buffers.insert(Rc::as_ptr(data));
                }
                Element::Storage(child) => collect(child, nodes, buffers),
            }
        }
    }
    let (mut nodes, mut buffers) = (HashSet::new(), HashSet::new());
    let tree = root.borrow().node.clone();
    collect(&tree, &mut nodes, &mut buffers);
    let mut shared = ctx.shared.borrow_mut();
    let Some(state) = shared.ext.find_mut::<StorageState>() else { return };
    for storage in state.storages.values_mut().filter(|s| Rc::ptr_eq(&s.root, root)) {
        storage.reverted |= !nodes.contains(&Rc::as_ptr(&storage.node));
    }
    for enumerator in state.enums.values_mut().filter(|e| Rc::ptr_eq(&e.root, root)) {
        enumerator.reverted |= !nodes.contains(&Rc::as_ptr(&enumerator.node));
    }
    for stream in state.streams.values_mut().filter(|s| s.root.as_ref().is_some_and(|r| Rc::ptr_eq(r, root))) {
        if let Store::Bytes(data) = &stream.data {
            stream.reverted |= !buffers.contains(&Rc::as_ptr(data));
        }
    }
}

/// A storage's stream written or resized: the storage it is in changed.
fn touch_parent(ctx: &ApiContext, stream: u32) {
    let parent = ctx.shared.borrow().ext.find::<StorageState>().and_then(|state| state.streams.get(&stream)).and_then(|s| s.parent.as_ref()).and_then(Weak::upgrade);
    if let Some(parent) = parent {
        touch(&parent);
    }
}

/// A storage's elements changed: its modification time is now, as
/// Windows keeps it for a storage in a compound file (#687).
fn touch(node: &Rc<RefCell<Node>>) {
    node.borrow_mut().mtime = crate::win32::clock::now_filetime();
}

/// Whether `element` of the storage object `storage` is open from it: a
/// stream or a sub-storage opened (or made) through it and not released
/// or reverted. ole32 keeps each opened from a storage on that storage's
/// lists and refuses to open, rename or move one of them again:
/// STG_E_ACCESSDENIED (Wine's StorageBaseImpl_IsStreamOpen and
/// IsStorageOpen; on Windows, "Opening the same stream more than once
/// from the same storage is not supported"), #720.
fn is_open(ctx: &ApiContext, storage: u32, element: &Element) -> bool {
    let shared = ctx.shared.borrow();
    let Some(state) = shared.ext.find::<StorageState>() else {
        return false;
    };
    match element {
        Element::Stream(data) => state
            .streams
            .values()
            .any(|s| s.from == storage && !s.reverted && matches!(&s.data, Store::Bytes(open) if Rc::ptr_eq(open, data))),
        Element::Storage(node) => state.storages.values().any(|s| s.from == storage && !s.reverted && Rc::ptr_eq(&s.node, node)),
    }
}

/// A new IEnumSTATSTG.
fn new_enumerator(ctx: &ApiContext, memory: &mut dyn GuestMemory, enumerator: Enumerator) -> u32 {
    let object = object(ctx, memory, "Sen_");
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<StorageState>().enums.insert(object, enumerator);
    }
    object
}

/// An enumerator's next element: the first after the last it gave, in
/// Windows' order, as ole32 finds it (so what is made or destroyed while
/// it goes is seen); it moves on past it.
fn enumerate(ctx: &ApiContext, enumerator: u32) -> Option<(String, Element)> {
    let mut shared = ctx.shared.borrow_mut();
    let enumerator = shared.ext.get_mut::<StorageState>().enums.get_mut(&enumerator)?;
    let last = enumerator.last.as_deref().map(units);
    let next = enumerator.node.borrow().sorted().into_iter().find(|(name, _)| last.as_ref().is_none_or(|last| cfb::compare_names(&units(name), last).is_gt()))?;
    enumerator.last = Some(next.0.clone());
    Some(next)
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
    // (A pointer: 8 bytes in a 64-bit program.)
    let out_ptr = |memory: &mut dyn GuestMemory, va: u32, value: u32| {
        if va != 0 {
            let _ = memory.write_ptr(va, u64::from(value));
        }
    };
    // A storage, a stream of one or an enumerator whose root storage had
    // its last Release: STG_E_REVERTED for all but counting (#684).
    let counting = name.ends_with("_AddRef") || name.ends_with("_Release") || name.ends_with("_QueryInterface");
    if !counting && (name.starts_with("Stg_") || name.starts_with("Stm_") || name.starts_with("Sen_")) && is_reverted(ctx, args[0]) {
        return ok(STG_E_REVERTED);
    }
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
                .insert(object, LockBytes { data, storage: None, refs: 1 });
            let _ = memory.write_ptr(args[2], u64::from(object));
            ok(S_OK)
        }
        // StgCreateDocfileOnILockBytes(lockbytes, mode, reserved, &storage):
        // a new compound file in them, written at once (#674); the storage
        // holds them.
        "StgCreateDocfileOnILockBytes" => {
            if args[0] == 0 || args[3] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let storage = new_root(ctx, memory, Node::default(), Medium::LockBytes(args[0]), args[1], true, "Root Entry");
            out(memory, args[3], storage);
            if storage == 0 {
                return ok(E_OUTOFMEMORY);
            }
            let root = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&storage).map(|s| s.root.clone());
            let hr = root.map_or(S_OK, |root| save(ctx, memory, &root));
            if hr != S_OK {
                release_storage(ctx, memory, storage);
                out(memory, args[3], 0);
            }
            ok(hr)
        }
        // StgOpenStorageOnILockBytes(lockbytes, priority, mode, exclude,
        // reserved, &storage) and StgOpenStorage(name, ...): the compound
        // file in them, read (#674). STG_E_FILEALREADYEXISTS for what is
        // not one, as Windows answers.
        "StgOpenStorageOnILockBytes" | "StgOpenStorage" => {
            if args[0] == 0 || args[5] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            out(memory, args[5], 0);
            // (A file's root storage is named by its path, as on Windows.)
            let root_name = if name == "StgOpenStorage" { read_wide(memory, args[0]) } else { "Root Entry".to_owned() };
            let medium = if name == "StgOpenStorage" {
                Medium::File(wide_path(memory, args[0]))
            } else {
                sync_lockbytes(ctx, memory, args[0]);
                Medium::LockBytes(args[0])
            };
            let Some(bytes) = read_medium(ctx, memory, &medium) else {
                return ok(if name == "StgOpenStorage" { STG_E_FILENOTFOUND } else { STG_E_READFAULT });
            };
            let Some(node) = from_compound_file(bytes) else {
                return ok(STG_E_FILEALREADYEXISTS);
            };
            let writable = args[2] & (STGM_WRITE | STGM_READWRITE) != 0;
            let storage = new_root(ctx, memory, node, medium, args[2], writable, &root_name);
            out(memory, args[5], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // StgCreateDocfile(name, mode, reserved, &storage): a compound file
        // on disk, written at once (#674); with no name, scratch space in
        // memory (Windows makes a temporary file).
        "StgCreateDocfile" => {
            if args[3] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            out(memory, args[3], 0);
            let medium = if args[0] == 0 {
                Medium::Memory
            } else {
                let path = wide_path(memory, args[0]);
                let exists = crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.is_file());
                if exists && args[1] & STGM_CREATE == 0 {
                    return ok(STG_E_FILEALREADYEXISTS);
                }
                Medium::File(path)
            };
            let root_name = if args[0] == 0 { "Root Entry".to_owned() } else { read_wide(memory, args[0]) };
            let storage = new_root(ctx, memory, Node::default(), medium, args[1], true, &root_name);
            if storage == 0 {
                return ok(E_OUTOFMEMORY);
            }
            let root = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&storage).map(|s| s.root.clone());
            let hr = root.map_or(S_OK, |root| save(ctx, memory, &root));
            if hr != S_OK {
                release_storage(ctx, memory, storage);
                return ok(hr);
            }
            out(memory, args[3], storage);
            ok(S_OK)
        }
        // StgSetTimes(name, &creation, &access, &modification): as ole32
        // does it, the compound file opened to write (READWRITE,
        // SHARE_DENY_WRITE) and its root's SetElementTimes(NULL): the
        // file's own times, which Stat and GetFileTime give (#738).
        "StgSetTimes" => {
            fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
                dispatch(ctx, memory, name, args, args.len()).map_or(E_OUTOFMEMORY, |o| o.value)
            }
            let hr = with_scratch(ctx, 8, |slot| {
                let hr = own(ctx, memory, "StgOpenStorage", &[args[0], 0, STGM_READWRITE | STGM_SHARE_DENY_WRITE, 0, 0, slot]);
                if hr != S_OK {
                    return hr;
                }
                let storage = memory.read_ptr(slot).unwrap_or(0) as u32;
                let hr = own(ctx, memory, "Stg_SetElementTimes", &[storage, 0, args[1], args[2], args[3]]);
                own(ctx, memory, "Stg_Release", &[storage]);
                hr
            });
            ok(hr.unwrap_or(E_OUTOFMEMORY))
        }
        // StgIsStorageILockBytes(lockbytes), StgIsStorageFile(name): S_OK
        // if they hold a compound file, else S_FALSE.
        "StgIsStorageILockBytes" | "StgIsStorageFile" => {
            let bytes = if name == "StgIsStorageFile" {
                let path = wide_path(memory, args[0]);
                match crate::win32::crt::host_path_in(ctx, &path).map(std::fs::read) {
                    Some(Ok(bytes)) => bytes,
                    _ => return ok(STG_E_FILENOTFOUND),
                }
            } else {
                sync_lockbytes(ctx, memory, args[0]);
                read_lockbytes(ctx, memory, args[0]).unwrap_or_default()
            };
            ok(if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) { S_OK } else { S_FALSE })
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
            let stream = new_stream(ctx, memory, data.clone(), "", None, None, 0);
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
            // (A storage open on them in direct mode: its document in
            // them first, #674.)
            if name == "GetHGlobalFromILockBytes" {
                sync_lockbytes(ctx, memory, args[0]);
            }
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
            let Some(node) = storage_node(ctx, args[0]) else {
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
        "Lkb_QueryInterface" | "Stg_QueryInterface" | "Stm_QueryInterface" | "Sen_QueryInterface" => {
            let _ = memory.write_ptr(args[2], u64::from(args[0]));
            add_ref(ctx, args[0], 1);
            ok(S_OK)
        }
        "Lkb_AddRef" | "Stm_AddRef" | "Stg_AddRef" | "Sen_AddRef" => ok(add_ref(ctx, args[0], 1)),
        // The last Release of a stream or lock bytes: gone, and the
        // HGLOBAL with it if it was the last on it and asked to be (#672).
        "Lkb_Release" | "Stm_Release" => ok(release_object(ctx, args[0], name == "Stm_Release")),
        // A storage's (#674): at none it is gone; a root storage in direct
        // mode written to its medium first, and its lock bytes let go.
        "Stg_Release" => ok(release_storage(ctx, memory, args[0])),
        // ReadAt(this, offset (two halves), buffer, count, &done).
        "Lkb_ReadAt" | "Lkb_WriteAt" => {
            let offset = u64::from(args[1]) | u64::from(args[2]) << 32;
            if name == "Lkb_ReadAt" {
                sync_lockbytes(ctx, memory, args[0]);
            }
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
            sync_lockbytes(ctx, memory, args[0]);
            let size = lockbytes_data(ctx, args[0]).map_or(0, |data| data.len());
            write_stat(ctx, memory, args[1], &Stat { name: Some(String::new()), kind: STGTY_LOCKBYTES, size: size as u64, ..Stat::default() }, args[2]);
            ok(S_OK)
        }

        // ── IStorage ──
        // CreateStream(this, name, mode, 0, 0, &stream), OpenStream(this,
        // name, 0, mode, 0, &stream): names as Windows compares them
        // (#684); a stream made with STGM_CREATE takes the place of what
        // has its name (a storage too).
        "Stg_CreateStream" | "Stg_OpenStream" => {
            let element = read_wide(memory, args[1]);
            let create = name == "Stg_CreateStream";
            let mode = if create { args[2] } else { args[3] };
            out_ptr(memory, args[5], 0);
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if create && (args[3] != 0 || args[4] != 0) {
                return ok(STG_E_INVALIDPARAMETER);
            }
            if let Some(hr) = refused_mode(name, storage_mode(ctx, args[0]), mode) {
                return ok(hr);
            }
            let existing = node.borrow().get(&element);
            let replaced = create && existing.is_some();
            let data = match (existing, create) {
                // (Open from this storage already: refused, #720.)
                (Some((_, Element::Stream(data))), false) if is_open(ctx, args[0], &Element::Stream(data.clone())) => return ok(STG_E_ACCESSDENIED),
                (Some((_, Element::Stream(data))), false) => data,
                (_, false) => return ok(STG_E_FILENOTFOUND),
                (_, true) if !valid_name(&element) => return ok(STG_E_INVALIDNAME),
                (Some(_), true) if mode & STGM_CREATE == 0 || root.borrow().read_only() => return ok(STG_E_FILEALREADYEXISTS),
                (None, true) if root.borrow().read_only() => return ok(STG_E_ACCESSDENIED),
                (_, true) => {
                    let data: Buffer = Rc::new(RefCell::new(Vec::new()));
                    node.borrow_mut().put(element.clone(), Element::Stream(data.clone()));
                    touch(&node);
                    data
                }
            };
            // (What was open on the element it replaced is reverted, #687.)
            if replaced {
                revert_detached(ctx, &root);
            }
            let stream = new_stream(ctx, memory, Store::Bytes(data), &element, Some(root), Some(Rc::downgrade(&node)), args[0]);
            out_ptr(memory, args[5], stream);
            ok(if stream == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // CreateStorage(this, name, mode, 0, 0, &storage), OpenStorage(this,
        // name, 0, mode, 0, 0, &storage). A storage made is stamped now.
        "Stg_CreateStorage" | "Stg_OpenStorage" => {
            let element = read_wide(memory, args[1]);
            let create = name == "Stg_CreateStorage";
            let out_index = if create { 5 } else { 6 };
            let mode = if create { args[2] } else { args[3] };
            out_ptr(memory, args[out_index], 0);
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // (OpenStorage's SNB to leave out: none, as documented.)
            if !create && args[4] != 0 {
                return ok(STG_E_INVALIDPARAMETER);
            }
            let parent = storage_mode(ctx, args[0]);
            if let Some(hr) = refused_mode(name, parent, mode) {
                return ok(hr);
            }
            let existing = node.borrow().get(&element);
            // (One opened only to read, not transacted, makes nothing.)
            if create && parent & STGM_TRANSACTED == 0 && parent & 0xF == 0 {
                return ok(if existing.is_some() { STG_E_FILEALREADYEXISTS } else { STG_E_ACCESSDENIED });
            }
            let replaced = create && existing.is_some();
            let (child, element) = match (existing, create) {
                // (Open from this storage already: refused, #720.)
                (Some((_, Element::Storage(child))), false) if is_open(ctx, args[0], &Element::Storage(child.clone())) => return ok(STG_E_ACCESSDENIED),
                (Some((made, Element::Storage(child))), false) => (child, made),
                (_, false) => return ok(STG_E_FILENOTFOUND),
                (_, true) if !valid_name(&element) => return ok(STG_E_INVALIDNAME),
                (Some(_), true) if mode & STGM_CREATE == 0 || root.borrow().read_only() => return ok(STG_E_FILEALREADYEXISTS),
                (None, true) if root.borrow().read_only() => return ok(STG_E_ACCESSDENIED),
                (_, true) => {
                    let child = Rc::new(RefCell::new(Node::created_now()));
                    node.borrow_mut().put(element.clone(), Element::Storage(child.clone()));
                    touch(&node);
                    (child, element)
                }
            };
            if replaced {
                revert_detached(ctx, &root);
            }
            let storage = new_storage(ctx, memory, child, &element, root, false, mode, args[0]);
            out_ptr(memory, args[out_index], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // CopyTo(this, ciidExclude, rgiidExclude, snbExclude, dest): this
        // storage's elements into another, as ole32 copies (merging
        // storages of one name): one of OTW's directly, the program's own
        // through its methods (#687); STG_E_ACCESSDENIED into itself or a
        // storage inside it, unless the SNB leaves that one out.
        "Stg_CopyTo" => {
            if args[4] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let Some((from, _, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let mut exclude = Exclude::default();
            for i in 0..args[1].min(64) {
                let iid = memory.read_bytes(args[2] + i * 16, 16).unwrap_or_default();
                exclude.storages |= iid == IID_ISTORAGE;
                exclude.streams |= iid == IID_ISTREAM;
            }
            if args[3] != 0 {
                let step = memory.ptr_size() as u32;
                for i in 0..256 {
                    let name = memory.read_ptr(args[3] + i * step).unwrap_or(0) as u32;
                    if name == 0 {
                        break;
                    }
                    exclude.names.push(read_wide(memory, name));
                }
            }
            let Some((to, to_root, _)) = storage_parts(ctx, args[4]) else {
                // The program's: what it holds now, copied through its
                // methods (which may call back into this storage).
                let snapshot = deep_copy(&from.borrow());
                return ok(copy_to_theirs(ctx, memory, &snapshot, args[4], &exclude, true));
            };
            if is_reverted(ctx, args[4]) {
                return ok(STG_E_REVERTED);
            }
            if !exclude.storages && within(&to, &from) {
                // (Inside it: allowed only if the child it is in is left out.)
                let allowed = from.borrow().elements.iter().any(|(name, element)| {
                    matches!(element, Element::Storage(child) if within(&to, child)) && exclude.names.contains(name)
                });
                if !allowed {
                    return ok(STG_E_ACCESSDENIED);
                }
            }
            if to_root.borrow().read_only() {
                return ok(STG_E_ACCESSDENIED);
            }
            let snapshot = deep_copy(&from.borrow());
            let merged = merge_into(&snapshot, &mut to.borrow_mut(), &exclude, true);
            // (A stream open on one it replaced is reverted, as ole32's
            // CreateStream with STGM_CREATE destroys what was there, #687.)
            revert_detached(ctx, &to_root);
            ok(merged.err().unwrap_or(S_OK))
        }
        // MoveElementTo(this, name, dest, newName, flags): element `name`
        // (a stream, or a storage and what it holds) copied into another
        // storage as `newName` (one of OTW's directly, #684; the program's
        // own through its methods, #687), then destroyed here for
        // STGMOVE_MOVE, reverting what is open on it. As ole32: moved, it
        // may not take the place of one of that name
        // (STG_E_FILEALREADYEXISTS); copied, it does.
        "Stg_MoveElementTo" => {
            let flags = args[4];
            if flags != STGMOVE_MOVE && flags != STGMOVE_COPY {
                return ok(STG_E_INVALIDFLAG);
            }
            if args[1] == 0 || args[3] == 0 {
                return ok(STG_E_INVALIDNAME);
            }
            if args[2] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let (element, new_name) = (read_wide(memory, args[1]), read_wide(memory, args[3]));
            let Some((from, from_root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let Some((_, source)) = from.borrow().get(&element) else {
                return ok(STG_E_FILENOTFOUND);
            };
            // (ole32 opens the source from this storage to copy it:
            // refused if it is open from here, moved or copied, #720.)
            if is_open(ctx, args[0], &source) {
                return ok(STG_E_ACCESSDENIED);
            }
            let Some((to, to_root, _)) = storage_parts(ctx, args[2]) else {
                // The program's storage: the name is its to judge.
                if flags == STGMOVE_MOVE && from_root.borrow().read_only() {
                    return ok(STG_E_ACCESSDENIED);
                }
                let snapshot = match &source {
                    Element::Stream(data) => Element::Stream(Rc::new(RefCell::new(data.borrow().clone()))),
                    Element::Storage(child) => Element::Storage(Rc::new(RefCell::new(deep_copy(&child.borrow())))),
                };
                let hr = move_to_theirs(ctx, memory, &snapshot, args[2], &new_name, flags);
                if hr == S_OK && flags == STGMOVE_MOVE && from.borrow_mut().remove(&element).is_some() {
                    touch(&from);
                    revert_detached(ctx, &from_root);
                }
                return ok(hr);
            };
            if is_reverted(ctx, args[2]) {
                return ok(STG_E_REVERTED);
            }
            if !valid_name(&new_name) {
                return ok(STG_E_INVALIDNAME);
            }
            if Rc::ptr_eq(&from, &to) && same_name(&element, &new_name) {
                return ok(STG_E_ACCESSDENIED);
            }
            if matches!(&source, Element::Storage(child) if within(&to, child)) {
                return ok(STG_E_ACCESSDENIED);
            }
            if to_root.borrow().read_only() || (flags == STGMOVE_MOVE && from_root.borrow().read_only()) {
                return ok(STG_E_ACCESSDENIED);
            }
            if flags == STGMOVE_MOVE && to.borrow().get(&new_name).is_some() {
                return ok(STG_E_FILEALREADYEXISTS);
            }
            let copy = match &source {
                Element::Stream(data) => Element::Stream(Rc::new(RefCell::new(data.borrow().clone()))),
                Element::Storage(child) => {
                    // (A new storage, stamped now, with the source's
                    // CLSID and elements: CreateStorage and CopyTo.)
                    let mut made = Node::created_now();
                    if let Err(hr) = merge_into(&deep_copy(&child.borrow()), &mut made, &Exclude::default(), true) {
                        return ok(hr);
                    }
                    Element::Storage(Rc::new(RefCell::new(made)))
                }
            };
            to.borrow_mut().put(new_name, copy);
            touch(&to);
            if flags == STGMOVE_MOVE {
                from.borrow_mut().remove(&element);
                touch(&from);
            }
            // (What was open on an element it replaced or moved away is
            // reverted, #687.)
            revert_detached(ctx, &to_root);
            if !Rc::ptr_eq(&to_root, &from_root) {
                revert_detached(ctx, &from_root);
            }
            ok(S_OK)
        }
        // EnumElements(this, 0, NULL, 0, &enum): an IEnumSTATSTG over its
        // elements (#684).
        "Stg_EnumElements" => {
            if args[4] == 0 {
                return ok(E_INVALIDARG);
            }
            out_ptr(memory, args[4], 0);
            let Some((node, root, is_root)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // (It holds a sub-storage, which stays open while it goes, as
            // ole32's does: opened again, STG_E_ACCESSDENIED, #720.)
            let holds = if is_root { 0 } else { args[0] };
            let enumerator = new_enumerator(ctx, memory, Enumerator { node, root, last: None, refs: 1, reverted: false, holds });
            if enumerator != 0 && holds != 0 {
                add_ref(ctx, holds, 1);
            }
            out_ptr(memory, args[4], enumerator);
            ok(if enumerator == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // Commit: the root's tree written to its medium (a substorage's
        // in transacted mode goes with its root's Commit), #674.
        "Stg_Commit" => {
            let entry = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]).map(|s| (s.root.clone(), s.is_root));
            let Some((root, is_root)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if !is_root && root.borrow().transacted {
                return ok(S_OK);
            }
            ok(save(ctx, memory, &root))
        }
        // Revert: a transacted root back to what its medium holds.
        "Stg_Revert" => {
            let entry = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]).map(|s| (s.root.clone(), s.is_root));
            let Some((root, is_root)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let (transacted, medium) = {
                let root = root.borrow();
                (root.transacted, root.medium.clone())
            };
            if is_root && transacted {
                if let Some(node) = read_medium(ctx, memory, &medium).and_then(from_compound_file) {
                    *root.borrow().node.borrow_mut() = node;
                    // (What was open in it is reverted, as ole32's
                    // TransactedSnapshotImpl_Revert does, #687.)
                    revert_detached(ctx, &root);
                }
            }
            ok(S_OK)
        }
        // SetElementTimes(this, name, &ctime, &atime, &mtime): a storage's
        // creation and modification times, kept in the compound file
        // (#684); NULL for a time leaves it, a NULL name is this storage.
        // A compound file keeps no access time, nor times for a stream.
        // A root storage on a file: the file's own three times (#721), as
        // Windows sets them ("root storage objects support whatever is
        // supported by the underlying file system"), which Stat gives.
        "Stg_SetElementTimes" => {
            let Some((node, root, is_root)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let medium = root.borrow().medium.clone();
            if let (0, true, Medium::File(path)) = (args[1], is_root, medium) {
                let time = |memory: &mut dyn GuestMemory, va: u32| (va != 0).then(|| memory.read_bytes(va, 8)).flatten().map(|b| u64::from_le_bytes(b.try_into().unwrap()));
                let times = [time(memory, args[2]), time(memory, args[3]), time(memory, args[4])];
                // (Opened only to read: its file's times are not its to set.)
                if !root.borrow().writable {
                    return ok(STG_E_ACCESSDENIED);
                }
                let Ok(host) = crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write) else {
                    return ok(STG_E_ACCESSDENIED);
                };
                let [created, accessed, written] = times;
                if !crate::win32::kernel32::set_host_times(&host, created, accessed, written) && created.or(accessed).or(written).is_some() {
                    return ok(STG_E_ACCESSDENIED);
                }
                let mut root = root.borrow_mut();
                for (kept, set) in root.file_times.iter_mut().zip(times) {
                    *kept = set.or(*kept);
                }
                return ok(S_OK);
            }
            let target = if args[1] == 0 {
                Some(node)
            } else {
                let element = read_wide(memory, args[1]);
                match node.borrow().get(&element) {
                    None => return ok(STG_E_FILENOTFOUND),
                    Some((_, Element::Storage(child))) => Some(child),
                    Some((_, Element::Stream(_))) => None,
                }
            };
            let time = |memory: &mut dyn GuestMemory, va: u32| (va != 0).then(|| memory.read_bytes(va, 8)).flatten().map(|b| u64::from_le_bytes(b.try_into().unwrap()));
            let (ctime, mtime) = (time(memory, args[2]), time(memory, args[4]));
            if let Some(target) = target {
                let mut target = target.borrow_mut();
                target.ctime = ctime.unwrap_or(target.ctime);
                target.mtime = mtime.unwrap_or(target.mtime);
            }
            ok(S_OK)
        }
        // DestroyElement(this, name): a stream, or a storage and all it
        // holds.
        "Stg_DestroyElement" => {
            if args[1] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let element = read_wide(memory, args[1]);
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if root.borrow().read_only() {
                return ok(STG_E_ACCESSDENIED);
            }
            let removed = node.borrow_mut().remove(&element).is_some();
            if !removed {
                return ok(STG_E_FILENOTFOUND);
            }
            // (What is open on it is reverted, #687.)
            touch(&node);
            revert_detached(ctx, &root);
            ok(S_OK)
        }
        // RenameElement(this, old, new): STG_E_FILEALREADYEXISTS if `new`
        // is taken (in any case).
        "Stg_RenameElement" => {
            let (from, to) = (read_wide(memory, args[1]), read_wide(memory, args[2]));
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if root.borrow().read_only() {
                return ok(STG_E_ACCESSDENIED);
            }
            if !valid_name(&to) {
                return ok(STG_E_INVALIDNAME);
            }
            let Some((_, open)) = node.borrow().get(&from) else {
                return ok(STG_E_FILENOTFOUND);
            };
            if node.borrow().get(&to).is_some() {
                return ok(STG_E_FILEALREADYEXISTS);
            }
            // (Open from this storage: not renamed, #720.)
            if is_open(ctx, args[0], &open) {
                return ok(STG_E_ACCESSDENIED);
            }
            let mut node = node.borrow_mut();
            let (_, element) = node.remove(&from).unwrap();
            node.put(to, element);
            node.mtime = crate::win32::clock::now_filetime();
            ok(S_OK)
        }
        "Stg_SetClass" => {
            let clsid = memory
                .read_bytes(args[1], 16)
                .unwrap_or_else(|| vec![0; 16]);
            if let Some(node) = storage_node(ctx, args[0]) {
                node.borrow_mut().clsid.copy_from_slice(&clsid);
            }
            ok(S_OK)
        }
        // SetStateBits(this, bits, mask): kept in the compound file (#684).
        "Stg_SetStateBits" => {
            if let Some(node) = storage_node(ctx, args[0]) {
                let mut node = node.borrow_mut();
                node.state_bits = (node.state_bits & !args[2]) | (args[1] & args[2]);
            }
            ok(S_OK)
        }
        // Stat(this, &stat, flag): its name (a file's root: the path), CLSID,
        // state bits, times (a file's root: the file's) and the mode it was
        // opened with.
        "Stg_Stat" => {
            if args[1] == 0 {
                return ok(E_INVALIDARG);
            }
            let entry = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]).map(|s| {
                let node = s.node.borrow();
                Stat { name: Some(s.name.clone()), kind: STGTY_STORAGE, mtime: node.mtime, ctime: node.ctime, mode: s.mode, clsid: node.clsid, state_bits: node.state_bits, ..Stat::default() }
            });
            let Some(mut stat) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // A root storage on a file: the file's own times, as Windows
            // gives a root storage what its file system keeps (#687).
            let medium = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&args[0]).filter(|s| s.is_root).map(|s| s.root.borrow().medium.clone());
            if let Some(Medium::File(path)) = medium {
                if let Some(metadata) = crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::metadata(host).ok()) {
                    (stat.ctime, stat.atime, stat.mtime) = crate::win32::kernel32::metadata_times(&metadata);
                }
            }
            write_stat(ctx, memory, args[1], &stat, args[2]);
            ok(S_OK)
        }

        // ── IEnumSTATSTG (#684) ──
        "Sen_Release" => {
            let refs = add_ref(ctx, args[0], -1);
            if refs == 0 {
                let gone = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().enums.remove(&args[0]);
                // (The sub-storage it held let go, #720.)
                if let Some(holds) = gone.map(|e| e.holds).filter(|&holds| holds != 0) {
                    release_storage(ctx, memory, holds);
                }
            }
            ok(refs)
        }
        // Next(this, count, &stats, &fetched): up to `count` STATSTGs, in
        // Windows' order; S_FALSE for fewer. `fetched` may be NULL only
        // for one.
        "Sen_Next" => {
            let (count, stats, fetched) = (args[1], args[2], args[3]);
            if stats == 0 || (count != 1 && fetched == 0) {
                return ok(E_INVALIDARG);
            }
            let size = stat_size(memory);
            let mut done = 0;
            while done < count {
                let at = stats + done * size;
                let Some((name, element)) = enumerate(ctx, args[0]) else {
                    let _ = memory.write_bytes(at, &vec![0; size as usize]);
                    break;
                };
                write_stat(ctx, memory, at, &Stat::of_element(&name, &element), 0);
                done += 1;
            }
            out(memory, fetched, done);
            ok(if done == count { S_OK } else { S_FALSE })
        }
        "Sen_Skip" => {
            let mut done = 0;
            while done < args[1] && enumerate(ctx, args[0]).is_some() {
                done += 1;
            }
            ok(if done == args[1] { S_OK } else { S_FALSE })
        }
        "Sen_Reset" => {
            if let Some(enumerator) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().enums.get_mut(&args[0]) {
                enumerator.last = None;
            }
            ok(S_OK)
        }
        "Sen_Clone" => {
            if args[1] == 0 {
                return ok(E_INVALIDARG);
            }
            let copy = ctx.shared.borrow().ext.get::<StorageState>().enums.get(&args[0]).map(|e| Enumerator { node: e.node.clone(), root: e.root.clone(), last: e.last.clone(), refs: 1, reverted: e.reverted, holds: e.holds });
            let Some(copy) = copy else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let holds = copy.holds;
            let clone = new_enumerator(ctx, memory, copy);
            if clone != 0 && holds != 0 {
                add_ref(ctx, holds, 1);
            }
            out_ptr(memory, args[1], clone);
            ok(if clone == 0 { E_OUTOFMEMORY } else { S_OK })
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
                if !chunk.is_empty() {
                    touch_parent(ctx, args[0]);
                }
                chunk.len()
            };
            set_stream_pos(ctx, args[0], pos + done as u64);
            out(memory, args[3], done as u32);
            // (Short of what was asked: S_OK, as ole32's hglobalstream and
            // a compound file's streams answer; a program reads until it
            // gets 0 bytes, #674.)
            ok(S_OK)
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
                touch_parent(ctx, args[0]);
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
            write_stat(ctx, memory, args[1], &Stat { name: Some(element), kind: STGTY_STREAM, size: size as u64, ..Stat::default() }, args[2]);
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
                .map(|s| (s.data.clone(), s.pos, s.name.clone(), s.root.clone(), s.parent.clone(), s.from));
            let Some((data, pos, element, root, parent, from)) = entry else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // (A clone shares the bytes, an HGLOBAL too, #672; it keeps
            // its element open as ole32's does, #720.)
            let clone = new_stream(ctx, memory, data, &element, root, parent, from);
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
            write_stat(&ctx, &mut m, 0x1000, &Stat { kind: 2, size: 0x1234, clsid: [7; 16], ..Stat::default() }, 1);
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
        entries.extend(crate::win32::toast::entry_names().into_iter().map(|name| ("combase.dll".to_owned(), name)));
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
        use crate::win32::{toast, winrt};
        if toast::is_class(class) {
            return Some(toast::activation_factory(ctx, memory, class, iid, out));
        }
        (class == winrt::UI_SETTINGS).then(|| winrt::activation_factory(ctx, memory, class, iid, out))
    }

    fn late32_arg_count(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count32(text).or_else(|| crate::win32::toast::arg_count32(text)).or_else(|| winrt::arg_count32(text)).or_else(|| crate::win32::netlistmgr::arg_count32(text))?))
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
        if let Some(count) = crate::win32::toast::arg_count32(text) {
            return Some(crate::win32::toast::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        let count = winrt::arg_count32(text)?;
        let outcome = if text.starts_with("WR_") { winrt::call(ctx, memory, text, &wide(args)) } else { nt::call(ctx, memory, text, &wide(args)) };
        Some(outcome.map(|outcome| ApiOutcome { arg_count: count, ..outcome }))
    }

    fn arg_count64(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count(text).or_else(|| crate::win32::toast::arg_count(text)).or_else(|| winrt::arg_count(text)).or_else(|| crate::win32::netlistmgr::arg_count(text))?))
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
        if text.starts_with("WT_") {
            return Some(crate::win32::toast::call(ctx, memory, text, args));
        }
        // A Windows Runtime function by name (RoGetActivationFactory, ...)
        // is the core's: only the objects' methods are here.
        text.starts_with("WR_").then(|| winrt::call(ctx, memory, text, args))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<StorageState>();
        shared.ext.reset::<crate::win32::netlistmgr::State>();
        shared.ext.reset::<crate::win32::toast::State>();
    }

    // What became of the process's toasts: their handlers called (#584).
    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        crate::win32::toast::poll(ctx, memory);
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

    // ── #674: storages on lock bytes and files are compound files ──

    const NAME: u64 = 0x300;
    const NAME2: u64 = 0x380;
    const STGM_RW_CREATE: u64 = 0x1012; // STGM_CREATE | SHARE_EXCLUSIVE | READWRITE
    const STGM_READ_EXCL: u64 = 0x10; // STGM_READ | SHARE_EXCLUSIVE
    const STGM_TRANSACTED: u64 = 0x1_0000;

    fn named(m: &mut Sparse, at: u64, name: &str) -> u64 {
        m.write_bytes(at as u32, &crate::win32::nt6::testing::wide(name)).unwrap();
        at
    }

    /// A new stream `name` in `storage` with `bytes`, released.
    fn put_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str, bytes: &[u8]) {
        let at = named(m, NAME, name);
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK, "{name}");
        let stream = out(m);
        for chunk in bytes.chunks(0x100) {
            assert_eq!(write(ctx, m, x64, stream, chunk), S_OK);
        }
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
    }

    /// All of stream `name` of `storage`, or the HRESULT opening it gave.
    fn get_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> Result<Vec<u8>, u64> {
        let at = named(m, NAME, name);
        let hr = ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]);
        if hr != S_OK {
            return Err(hr);
        }
        let stream = out(m);
        let mut all = Vec::new();
        loop {
            let (_, chunk) = read(ctx, m, x64, stream, 0x100);
            if chunk.is_empty() {
                break;
            }
            all.extend(chunk);
        }
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        Ok(all)
    }

    fn large() -> Vec<u8> {
        (0..5000u32).map(|i| (i * 31 % 251) as u8).collect()
    }

    /// A compound file's streams and storages, read by the reader MSI
    /// packages are read with: (path, CLSID of storages, bytes of streams).
    fn listing(bytes: Vec<u8>) -> Vec<(String, [u8; 16], Vec<u8>)> {
        let file = crate::win32::cfb::Cfb::parse(bytes).expect("a compound file");
        let mut out = vec![("".to_string(), file.entries[0].clsid, Vec::new())];
        fn walk(file: &crate::win32::cfb::Cfb, storage: usize, path: &str, out: &mut Vec<(String, [u8; 16], Vec<u8>)>) {
            for index in file.children(storage) {
                let entry = &file.entries[index];
                let name = format!("{path}/{}", String::from_utf16_lossy(&entry.name));
                if entry.kind == crate::win32::cfb::STREAM {
                    out.push((name, [0; 16], file.read(index).unwrap()));
                } else {
                    out.push((name.clone(), entry.clsid, Vec::new()));
                    walk(file, index, &name, out);
                }
            }
        }
        walk(&file, 0, "", &mut out);
        out
    }

    #[test]
    fn a_storage_on_lock_bytes_writes_a_compound_file_into_them() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK, "x64 {x64}");
            let storage = out(m);
            // Made at once: an empty compound file in the block.
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
            assert_eq!(listing(block(ctx, m, x64, handle)), [("".to_string(), [0; 16], Vec::new())]);
            assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), S_OK);

            put_stream(ctx, m, x64, storage, "Contents", b"hello, document");
            m.write_bytes(BUFFER as u32, &[7; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[storage, BUFFER]), S_OK);
            let at = named(m, NAME, "Sub");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
            let sub = out(m);
            put_stream(ctx, m, x64, sub, "Big", &large());
            put_stream(ctx, m, x64, sub, "\u{1}Ole", b"");
            m.write_bytes(BUFFER as u32, &[9; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "WriteClassStg", &[sub, BUFFER]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[sub, 0]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);

            // The block is the document: its streams and storages read by
            // a compound-file reader of its own, the same handle.
            assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), handle);
            let bytes = block(ctx, m, x64, handle);
            assert_eq!(bytes.len() % 512, 0);
            assert_eq!(
                listing(bytes),
                [
                    ("".to_string(), [7; 16], Vec::new()),
                    ("/Sub".to_string(), [9; 16], Vec::new()),
                    ("/Sub/Big".to_string(), [0; 16], large()),
                    ("/Sub/\u{1}Ole".to_string(), [0; 16], Vec::new()),
                    ("/Contents".to_string(), [0; 16], b"hello, document".to_vec()),
                ]
            );
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "fDeleteOnRelease: freed with the last");
        }
    }

    #[test]
    fn a_storage_opens_the_compound_file_a_program_puts_in_an_hglobal() {
        use crate::win32::cfb::{build_tree, Node};
        let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
        let file = build_tree(
            &[Node::Stream(units("Top"), b"top bytes".to_vec()), Node::Storage(units("Inner"), crate::win32::cfb::Meta::class([5; 16]), vec![Node::Stream(units("Deep"), large())])],
            [3; 16],
        );
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            // From the clipboard or a file: the program's block.
            let handle = k32(ctx, m, x64, "GlobalAlloc", &[0x2, file.len() as u64]);
            let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
            m.write_bytes(data as u32, &file).unwrap();
            k32(ctx, m, x64, "GlobalUnlock", &[handle]);
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[handle, 0, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), S_OK);
            assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK, "x64 {x64}");
            let storage = out(m);
            assert_eq!(get_stream(ctx, m, x64, storage, "Top"), Ok(b"top bytes".to_vec()));
            // A read short of what was asked (the stream's end): S_OK, as
            // a compound file's streams answer; 0 bytes after.
            let at = named(m, NAME, "Top");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK);
            let stream = out(m);
            assert_eq!(read(ctx, m, x64, stream, 100), (S_OK, b"top bytes".to_vec()));
            assert_eq!(read(ctx, m, x64, stream, 100), (S_OK, Vec::new()));
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
            assert_eq!(get_stream(ctx, m, x64, storage, "None"), Err(0x8003_0002));
            m.write_bytes(BUFFER as u32, &[0; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[storage, BUFFER]), S_OK);
            assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [3; 16]);
            let at = named(m, NAME2, "Inner");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let inner = out(m);
            assert_eq!(get_stream(ctx, m, x64, inner, "Deep"), Ok(large()));
            assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[inner, BUFFER]), S_OK);
            assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [5; 16]);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[inner]), 0);
            // Opened to read: the program's bytes as they were.
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(block(ctx, m, x64, handle), file);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);

            // What is not a compound file.
            let other = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 600]);
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[other, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), 1);
            m.write_ptr(OUT as u32, 0x55).unwrap();
            assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0050);
            assert_eq!(out(m), 0);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        }
    }

    #[test]
    fn storages_count_their_references_and_write_themselves_as_they_go() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK);
            let storage = out(m);
            // The storage holds the lock bytes.
            assert_eq!(ole(ctx, m, x64, "Lkb_AddRef", &[lockbytes]), 3, "x64 {x64}: the program's, the storage's, this");
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 2);
            // AddRef, QueryInterface and Release count.
            assert_eq!(ole(ctx, m, x64, "Stg_AddRef", &[storage]), 2);
            assert_eq!(ole(ctx, m, x64, "Stg_QueryInterface", &[storage, BUFFER, OUT]), S_OK);
            assert_eq!(out(m), storage);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 2);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 1);
            // Direct mode: no Commit, the last Release writes it.
            put_stream(ctx, m, x64, storage, "Direct", b"no commit");
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert!(ctx.shared.borrow().ext.find::<super::StorageState>().unwrap().storages.is_empty(), "gone");
            assert_eq!(listing(block(ctx, m, x64, handle)).last().unwrap().2, b"no commit");
            // The storage let the lock bytes go: the program's Release is
            // the last, and frees the block (fDeleteOnRelease).
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
            assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "freed");

            // Transacted: the lock bytes change on Commit only; Revert
            // goes back to what they hold.
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 0, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
            let storage = out(m);
            put_stream(ctx, m, x64, storage, "Kept", b"1");
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
            put_stream(ctx, m, x64, storage, "Dropped", b"2");
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
            let names = |bytes| listing(bytes).into_iter().map(|(name, _, _)| name).collect::<Vec<_>>();
            assert_eq!(names(block(ctx, m, x64, handle)), ["", "/Kept"]);
            assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[storage]), S_OK);
            assert_eq!(get_stream(ctx, m, x64, storage, "Dropped"), Err(0x8003_0002));
            assert_eq!(get_stream(ctx, m, x64, storage, "Kept"), Ok(b"1".to_vec()));
            put_stream(ctx, m, x64, storage, "Dropped", b"2");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(names(block(ctx, m, x64, handle)), ["", "/Kept"], "released without Commit");
            // Opened again: what was committed.
            assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, 0x12, 0, 0, OUT]), S_OK);
            let storage = out(m);
            assert_eq!(get_stream(ctx, m, x64, storage, "Kept"), Ok(b"1".to_vec()));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
            assert_eq!(k32(ctx, m, x64, "GlobalFree", &[handle]), 0, "not fDeleteOnRelease: the program's");
        }
    }

    #[test]
    fn a_storage_on_a_file_is_a_compound_file_on_disk() {
        let drive = crate::win32::crt::TestDir::drive("storage").kept();
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let path = named(m, NAME2, "C:\\report.doc");
            assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[path]), 0x8003_0002, "x64 {x64}: no file yet");
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
            let storage = out(m);
            assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[path]), S_OK, "written at once");
            put_stream(ctx, m, x64, storage, "WordDocument", &large());
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            let on_disk = std::fs::read(drive.join("report.doc")).unwrap();
            assert_eq!(listing(on_disk)[1], ("/WordDocument".to_string(), [0; 16], large()));
            // Without STGM_CREATE a file that is there is not replaced.
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, 0x12, 0, OUT]), 0x8003_0050);
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let storage = out(m);
            assert_eq!(get_stream(ctx, m, x64, storage, "WordDocument"), Ok(large()));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            std::fs::write(drive.join("plain.txt"), b"not a storage").unwrap();
            let plain = named(m, NAME2, "C:\\plain.txt");
            assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[plain]), 1);
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[plain, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0050);
            let none = named(m, NAME2, "C:\\none.doc");
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[none, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0002);
            let _ = std::fs::remove_file(drive.join("report.doc"));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }


    // ── #684: enumeration, names as Windows compares them, state bits
    // and times kept, reverted storages, MoveElementTo, CopyTo ──

    const STATS: u64 = 0x600;
    const TIMES: u64 = 0x900;
    const STG_E_REVERTED: u64 = 0x8003_0102;
    const STG_E_FILENOTFOUND: u64 = 0x8003_0002;
    const STG_E_FILEALREADYEXISTS: u64 = 0x8003_0050;
    const STG_E_ACCESSDENIED: u64 = 0x8003_0005;
    const STG_E_INVALIDNAME: u64 = 0x8003_00FC;
    const S_FALSE: u64 = 1;

    /// The STATSTG at `at`, its name read (and freed by nobody: a test).
    fn read_stat(m: &mut Sparse, x64: bool, at: u64) -> super::Stat {
        let at = at as u32;
        let o = |offset: u32| if x64 { offset + 8 } else { offset };
        let name = m.read_ptr(at).unwrap() as u32;
        let u32_at = |m: &mut Sparse, offset: u32| m.read_u32(at + offset).unwrap();
        let u64_at = |m: &mut Sparse, offset: u32| m.read_u64(at + offset).unwrap();
        super::Stat {
            name: (name != 0).then(|| crate::win32::nt6::testing::read_wide(m, name)),
            kind: u32_at(m, if x64 { 8 } else { 4 }),
            size: u64_at(m, o(8)),
            mtime: u64_at(m, o(16)),
            ctime: u64_at(m, o(24)),
            atime: u64_at(m, o(32)),
            mode: u32_at(m, o(40)),
            clsid: m.read_bytes(at + o(48), 16).unwrap().try_into().unwrap(),
            state_bits: u32_at(m, o(64)),
        }
    }

    fn stride(x64: bool) -> u64 {
        if x64 {
            80
        } else {
            72
        }
    }

    /// A new storage `name` in `storage`.
    fn put_storage(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> u64 {
        let at = named(m, NAME2, name);
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK, "{name}");
        out(m)
    }

    /// Every element an enumerator gives from where it is, one Next each.
    fn enumerate(ctx: &ApiContext, m: &mut Sparse, x64: bool, enumerator: u64) -> Vec<super::Stat> {
        let mut all = Vec::new();
        loop {
            let hr = ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, COUNT]);
            if hr != S_OK {
                assert_eq!((hr, m.read_u32(COUNT as u32)), (S_FALSE, Some(0)));
                break;
            }
            all.push(read_stat(m, x64, STATS));
        }
        all
    }

    fn enum_names(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64) -> Vec<String> {
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK);
        let enumerator = out(m);
        let names = enumerate(ctx, m, x64, enumerator).into_iter().map(|stat| stat.name.unwrap()).collect();
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
        names
    }

    fn set_times(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: Option<&str>, ctime: Option<u64>, mtime: Option<u64>) -> u64 {
        let at = name.map_or(0, |name| named(m, NAME2, name));
        m.write_u64(TIMES as u32, ctime.unwrap_or(0)).unwrap();
        m.write_u64(TIMES as u32 + 8, mtime.unwrap_or(0)).unwrap();
        m.write_u64(TIMES as u32 + 16, 0x1234).unwrap();
        let (c, a, w) = (ctime.map_or(0, |_| TIMES), TIMES + 16, mtime.map_or(0, |_| TIMES + 8));
        ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, at, c, a, w])
    }

    /// A storage in memory (StgCreateDocfile with no name).
    fn scratch(ctx: &ApiContext, m: &mut Sparse, x64: bool) -> u64 {
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[0, STGM_RW_CREATE, 0, OUT]), S_OK);
        out(m)
    }

    #[test]
    fn enum_elements_gives_each_element_in_windows_order() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, storage, "Zeta", &large());
            put_stream(ctx, m, x64, storage, "ab", b"abc");
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            put_stream(ctx, m, x64, sub, "inner", b"1");
            m.write_bytes(BUFFER as u32, &[7; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0xF0F0, 0xFF00]), S_OK);
            assert_eq!(set_times(ctx, m, x64, storage, Some("sub"), Some(111), Some(222)), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);

            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK, "x64 {x64}");
            let enumerator = out(m);
            let all = enumerate(ctx, m, x64, enumerator);
            // By length, then upper case: as Windows keeps and gives them.
            let stream = |name: &str, size: u64| super::Stat { name: Some(name.into()), kind: 2, size, ..super::Stat::default() };
            let sub = super::Stat { name: Some("Sub".into()), kind: 1, mtime: 222, ctime: 111, clsid: [7; 16], state_bits: 0xF000, ..super::Stat::default() };
            assert_eq!(all, [stream("ab", 3), sub.clone(), stream("Zeta", 5000)]);

            // Next of more than are left: those, S_FALSE, the count.
            assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 5, STATS, COUNT]), S_FALSE);
            assert_eq!(m.read_u32(COUNT as u32), Some(3));
            assert_eq!(read_stat(m, x64, STATS + stride(x64)), sub);
            assert_eq!(read_stat(m, x64, STATS + 2 * stride(x64)).name.as_deref(), Some("Zeta"));
            // No count to give back is for one at a time only.
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 2, STATS, 0]), E_INVALIDARG);
            assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, 0]), S_OK);
            // Skip; a clone goes on from where it was made, on its own.
            assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 1]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Sen_Clone", &[enumerator, OUT]), S_OK);
            let clone = out(m);
            assert_eq!(enumerate(ctx, m, x64, clone).len(), 1, "Zeta");
            assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 5]), S_FALSE);
            assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[clone]), S_OK);
            assert_eq!(enumerate(ctx, m, x64, clone).len(), 3);
            // Elements made while it goes are found where they sort.
            assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 1]), S_OK);
            put_stream(ctx, m, x64, storage, "a", b"");
            put_stream(ctx, m, x64, storage, "Yes", b"");
            let rest: Vec<_> = enumerate(ctx, m, x64, enumerator).into_iter().map(|s| s.name.unwrap()).collect();
            assert_eq!(rest, ["Sub", "Yes", "Zeta"]);
            assert_eq!(ole(ctx, m, x64, "Sen_QueryInterface", &[enumerator, BUFFER, OUT]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 1);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[clone]), 0);
            assert!(ctx.shared.borrow().ext.get::<super::StorageState>().enums.is_empty(), "gone");
            let empty = scratch(ctx, m, x64);
            assert_eq!(enum_names(ctx, m, x64, empty), Vec::<String>::new(), "an empty storage");
        }
    }

    #[test]
    fn element_names_are_found_as_windows_compares_them() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, storage, "Contents", b"doc");
            assert_eq!(get_stream(ctx, m, x64, storage, "CONTENTS"), Ok(b"doc".to_vec()), "x64 {x64}");
            assert_eq!(get_stream(ctx, m, x64, storage, "contents"), Ok(b"doc".to_vec()));
            // One element of the name: "contents" is "Contents".
            let at = named(m, NAME, "contents");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, 0x12, 0, 0, OUT]), STG_E_FILEALREADYEXISTS);
            assert_eq!(out(m), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, 0x12, 0, 0, OUT]), STG_E_FILEALREADYEXISTS);
            // With STGM_CREATE a storage takes the stream's place.
            let sub = put_storage(ctx, m, x64, storage, "CONTENTS");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(enum_names(ctx, m, x64, storage), ["CONTENTS"]);
            assert_eq!(get_stream(ctx, m, x64, storage, "Contents"), Err(STG_E_FILENOTFOUND), "a storage is not a stream");
            let at = named(m, NAME2, "contents");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let sub = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 0]), S_OK);
            assert_eq!(read_stat(m, x64, STATS).name.as_deref(), Some("CONTENTS"), "its name as made");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            // Destroy and rename find names in any case; a new name may not
            // be taken in any case.
            put_stream(ctx, m, x64, storage, "Other", b"");
            let (old, new) = (named(m, NAME, "other"), named(m, NAME2, "Contents"));
            assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), STG_E_FILEALREADYEXISTS);
            let new = named(m, NAME2, "Renamed");
            assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), STG_E_FILENOTFOUND);
            assert_eq!(enum_names(ctx, m, x64, storage), ["Renamed", "CONTENTS"]);
            let gone = named(m, NAME, "contents");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, gone]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, gone]), STG_E_FILENOTFOUND);
            // Names Windows refuses: over 31 characters, or with ! : / \.
            for bad in ["a".repeat(32).as_str(), "a!b", "a:b", "a/b", "a\\b", ""] {
                let at = named(m, NAME, bad);
                assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), STG_E_INVALIDNAME, "{bad:?}");
            }
            put_stream(ctx, m, x64, storage, &"b".repeat(31), b"");
        }
    }

    #[test]
    fn state_bits_and_times_are_kept_in_the_compound_file() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK);
            let storage = out(m);
            let before = crate::win32::clock::now_filetime();
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            // A storage made is stamped now.
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 1]), S_OK);
            let made = read_stat(m, x64, STATS);
            assert!(made.ctime >= before && made.ctime == made.mtime, "x64 {x64}: {made:?}");
            assert_eq!((made.name, made.kind, made.mode), (None, 1, STGM_RW_CREATE as u32), "STATFLAG_NONAME; the mode it was made with");
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0x1234_5678, u32::MAX as u64]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0, 0xF]), S_OK);
            // A NULL name: this storage; a NULL time stays as it was.
            assert_eq!(set_times(ctx, m, x64, sub, None, Some(0x01D0_1111_2222_3333), None), S_OK);
            assert_eq!(set_times(ctx, m, x64, storage, Some("SUB"), None, Some(0x01D0_4444_5555_6666)), S_OK);
            assert_eq!(set_times(ctx, m, x64, storage, Some("None"), Some(1), Some(1)), STG_E_FILENOTFOUND);
            put_stream(ctx, m, x64, storage, "Stream", b"x");
            assert_eq!(set_times(ctx, m, x64, storage, Some("Stream"), Some(1), Some(1)), S_OK, "a stream keeps none");
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[storage, 0xA5, 0xFF]), S_OK);
            assert_eq!(set_times(ctx, m, x64, storage, None, None, Some(0x01D0_7777_8888_9999)), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);

            // In the directory entries, read by a compound-file reader.
            let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
            let file = crate::win32::cfb::Cfb::parse(block(ctx, m, x64, handle)).unwrap();
            let root = file.entries[0].meta();
            assert_eq!((root.state_bits, root.ctime, root.mtime), (0xA5, 0, 0x01D0_7777_8888_9999));
            let index = file.children(0).into_iter().find(|&i| file.entries[i].kind == crate::win32::cfb::STORAGE).unwrap();
            let entry = file.entries[index].meta();
            assert_eq!((entry.state_bits, entry.ctime, entry.mtime), (0x1234_5670, 0x01D0_1111_2222_3333, 0x01D0_4444_5555_6666));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);

            // Opened again: Stat and EnumElements give them back.
            assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let storage = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
            let stat = read_stat(m, x64, STATS);
            assert_eq!((stat.state_bits, stat.mtime, stat.mode), (0xA5, 0x01D0_7777_8888_9999, STGM_READ_EXCL as u32));
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK);
            let enumerator = out(m);
            let all = enumerate(ctx, m, x64, enumerator);
            assert_eq!((all[0].name.as_deref(), all[0].state_bits, all[0].ctime, all[0].mtime), (Some("Sub"), 0x1234_5670, 0x01D0_1111_2222_3333, 0x01D0_4444_5555_6666));
            assert_eq!((all[1].name.as_deref(), all[1].ctime, all[1].mtime, all[1].size), (Some("Stream"), 0, 0, 1));
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
            // Opened to read: nothing to destroy, rename or make.
            let at = named(m, NAME, "Stream");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), STG_E_ACCESSDENIED);
            let new = named(m, NAME2, "New");
            assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, at, new]), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, new, STGM_RW_CREATE, 0, 0, OUT]), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        }
    }

    #[test]
    fn what_is_open_in_a_released_root_storage_is_reverted() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            put_stream(ctx, m, x64, sub, "Inner", b"inner");
            let at = named(m, NAME, "Inner");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[sub, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK);
            let stream = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
            let enumerator = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            // The root went: its storage, stream and enumerator are reverted.
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 1]), STG_E_REVERTED, "x64 {x64}");
            assert_eq!(get_stream(ctx, m, x64, sub, "Inner"), Err(STG_E_REVERTED));
            let at = named(m, NAME, "New");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[sub, at, STGM_RW_CREATE, 0, 0, OUT]), STG_E_REVERTED);
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[sub, 0]), STG_E_REVERTED);
            assert_eq!(ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, 5, COUNT]), STG_E_REVERTED);
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, COUNT]), STG_E_REVERTED);
            // Counting still works, and their last Release (the
            // enumerator holds the storage it goes over, #720).
            assert_eq!(ole(ctx, m, x64, "Stg_AddRef", &[sub]), 3);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 2);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 1);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
            assert!(ctx.shared.borrow().ext.get::<super::StorageState>().storages.is_empty(), "the storage let go with it");
            // A stream on an HGLOBAL is in no storage: never reverted.
            assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, OUT]), S_OK);
            let free = out(m);
            assert_eq!(write(ctx, m, x64, free, b"ok"), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[free]), 0);
        }
    }

    #[test]
    fn move_element_to_moves_or_copies_a_stream_or_a_storage() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let source = scratch(ctx, m, x64);
            let dest = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, source, "Data", &large());
            let sub = put_storage(ctx, m, x64, source, "Folder");
            put_stream(ctx, m, x64, sub, "Leaf", b"leaf");
            m.write_bytes(BUFFER as u32, &[4; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
            let move_to = |m: &mut Sparse, from: u64, name: &str, to: u64, new: &str, flags: u64| {
                let (a, b) = (named(m, NAME, name), named(m, NAME2, new));
                ole(ctx, m, x64, "Stg_MoveElementTo", &[from, a, to, b, flags])
            };
            // A stream moved, renamed on the way: gone from the source.
            assert_eq!(move_to(m, source, "data", dest, "Moved", 0), S_OK, "x64 {x64}");
            assert_eq!(get_stream(ctx, m, x64, dest, "Moved"), Ok(large()));
            assert_eq!(get_stream(ctx, m, x64, source, "Data"), Err(STG_E_FILENOTFOUND));
            // Open from the source: neither moved nor copied (#720).
            assert_eq!(move_to(m, source, "Folder", dest, "Copy", 1), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            // A storage copied: its CLSID and streams, the source kept.
            assert_eq!(move_to(m, source, "Folder", dest, "Copy", 1), S_OK);
            let at = named(m, NAME2, "Folder");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[source, at, 0, STGM_RW_CREATE & !0x1000, 0, 0, OUT]), S_OK);
            let sub = out(m);
            let at = named(m, NAME2, "Copy");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[dest, at, 0, STGM_RW_CREATE & !0x1000, 0, 0, OUT]), S_OK);
            let copy = out(m);
            assert_eq!(get_stream(ctx, m, x64, copy, "Leaf"), Ok(b"leaf".to_vec()));
            assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[copy, BUFFER]), S_OK);
            assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [4; 16]);
            // A copy of its own: the source's stream unchanged by it.
            put_stream(ctx, m, x64, copy, "Leaf", b"changed");
            assert_eq!(get_stream(ctx, m, x64, sub, "Leaf"), Ok(b"leaf".to_vec()));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[copy]), 0);
            // Moved onto a name taken: STG_E_FILEALREADYEXISTS; copied, it
            // takes the place.
            put_stream(ctx, m, x64, source, "Data", b"new");
            assert_eq!(move_to(m, source, "Data", dest, "moved", 0), STG_E_FILEALREADYEXISTS);
            assert_eq!(move_to(m, source, "Data", dest, "moved", 1), S_OK);
            assert_eq!(get_stream(ctx, m, x64, dest, "Moved"), Ok(b"new".to_vec()));
            // In one storage: as a rename; onto itself or into itself not.
            assert_eq!(move_to(m, source, "Data", source, "Data2", 0), S_OK);
            assert_eq!(enum_names(ctx, m, x64, source), ["Data2", "Folder"]);
            assert_eq!(move_to(m, source, "Data2", source, "DATA2", 0), STG_E_ACCESSDENIED);
            assert_eq!(move_to(m, source, "Folder", sub, "Inside", 0), STG_E_ACCESSDENIED);
            assert_eq!(move_to(m, source, "None", dest, "X", 0), STG_E_FILENOTFOUND);
            assert_eq!(move_to(m, source, "Data2", dest, "X", 2), 0x8003_00FF, "STGMOVE_SHALLOWCOPY");
            assert_eq!(move_to(m, source, "Data2", dest, "a:b", 0), STG_E_INVALIDNAME);
            // A storage moved.
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(move_to(m, source, "Folder", dest, "Folder", 0), S_OK);
            assert_eq!(enum_names(ctx, m, x64, source), ["Data2"]);
            // (The copy that took "Moved"'s place has the name it was given.)
            assert_eq!(enum_names(ctx, m, x64, dest), ["Copy", "moved", "Folder"]);
        }
    }

    #[test]
    fn copy_to_merges_and_leaves_out_what_it_is_asked_to() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let source = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, source, "One", b"1");
            put_stream(ctx, m, x64, source, "Two", b"2");
            let sub = put_storage(ctx, m, x64, source, "Sub");
            put_stream(ctx, m, x64, sub, "Deep", b"deep");
            m.write_bytes(BUFFER as u32, &[6; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[source, BUFFER]), S_OK);
            let dest = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, dest, "One", b"old");
            let theirs = put_storage(ctx, m, x64, dest, "Sub");
            put_stream(ctx, m, x64, theirs, "Kept", b"kept");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[theirs]), 0);
            // Leaving out "Two" by name (an SNB: a NULL-ended list).
            let two = named(m, NAME, "Two");
            let ptr = if x64 { 8 } else { 4 };
            m.write_ptr(0x700, two).unwrap();
            m.write_ptr(0x700 + ptr, 0).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0x700, dest]), S_OK, "x64 {x64}");
            assert_eq!(enum_names(ctx, m, x64, dest), ["One", "Sub"]);
            assert_eq!(get_stream(ctx, m, x64, dest, "One"), Ok(b"1".to_vec()), "a stream replaced");
            let at = named(m, NAME2, "Sub");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[dest, at, 0, 0x12, 0, 0, OUT]), S_OK);
            let theirs = out(m);
            assert_eq!(enum_names(ctx, m, x64, theirs), ["Deep", "Kept"], "storages merged");
            assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[dest, BUFFER]), S_OK);
            assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [6; 16], "the CLSID copied");
            // IID_IStream left out: storages only.
            let other = scratch(ctx, m, x64);
            m.write_bytes(0x780, &[0x0C, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 1, 0x780, 0, other]), S_OK);
            assert_eq!(enum_names(ctx, m, x64, other), ["Sub"]);
            // Into itself or a storage in it: STG_E_ACCESSDENIED, unless the
            // one it is in is left out.
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0, source]), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0, sub]), STG_E_ACCESSDENIED);
            let sub_name = named(m, NAME, "Sub");
            m.write_ptr(0x700, sub_name).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0x700, sub]), S_OK);
            assert_eq!(enum_names(ctx, m, x64, sub), ["One", "Two", "Deep"]);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[theirs]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        }
    }


    // ── #687: copies into a program's own IStorage, open elements
    // reverted, modification times kept, a file root's times ──

    const E_NOTIMPL: u32 = 0x8000_4001;
    /// Where the program's storages' and streams' vtables are, its objects,
    /// and the addresses its methods are called at (storage, stream).
    const STG_VTABLE: u32 = 0x6800_0000;
    const STM_VTABLE: u32 = 0x6800_0100;
    const OBJECTS: u32 = 0x6900_0000;
    const STG_METHODS: u32 = 0x6A00_0000;
    const STM_METHODS: u32 = 0x6A00_1000;

    /// An element of the program's storage.
    #[derive(Debug, Clone, PartialEq)]
    enum Theirs {
        Stream(Vec<u8>),
        Storage(u32),
    }

    /// One of the program's IStorages: what it holds, or the storage of
    /// OTW's it forwards to (an OLE container's wrapper).
    #[derive(Debug, Default)]
    struct TheirStorage {
        clsid: [u8; 16],
        state_bits: u32,
        elements: Vec<(String, Theirs)>,
        wraps: Option<u32>,
        refs: u32,
    }

    /// A program with IStorage and IStream implementations of its own,
    /// called through their vtables as ole32 calls them: each call
    /// written down.
    struct Program {
        memory: Sparse,
        ctx: ApiContext,
        storages: std::collections::BTreeMap<u32, TheirStorage>,
        /// Each stream: its storage and name, or the stream of OTW's it
        /// forwards to.
        streams: std::collections::BTreeMap<u32, (u32, String, Option<u32>, u32)>,
        next: u32,
        calls: Vec<String>,
        /// What its SetClass and SetStateBits answer.
        set_class: u32,
        set_state_bits: u32,
    }

    impl Program {
        fn new(ctx: &ApiContext, memory: Sparse) -> Self {
            let mut program = Program { memory, ctx: ctx.clone(), storages: Default::default(), streams: Default::default(), next: OBJECTS, calls: Vec::new(), set_class: 0, set_state_bits: 0 };
            let step = program.memory.ptr_size();
            for slot in 0..18 {
                program.memory.write_ptr(STG_VTABLE + slot * step, u64::from(STG_METHODS + slot)).unwrap();
            }
            for slot in 0..14 {
                program.memory.write_ptr(STM_VTABLE + slot * step, u64::from(STM_METHODS + slot)).unwrap();
            }
            program
        }

        fn object(&mut self, vtable: u32) -> u32 {
            let at = self.next;
            self.next += 16;
            self.memory.write_ptr(at, u64::from(vtable)).unwrap();
            at
        }

        /// A new storage of its own (wrapping one of OTW's).
        fn storage(&mut self, wraps: Option<u32>) -> u32 {
            let at = self.object(STG_VTABLE);
            self.storages.insert(at, TheirStorage { wraps, refs: 1, ..TheirStorage::default() });
            at
        }

        fn x64(&self) -> bool {
            self.memory.ptr_size() == 8
        }

        /// One of OTW's methods, called as the program calls it.
        fn ole(&mut self, name: &str, args: &[u32]) -> u32 {
            let ctx = self.ctx.clone();
            super::dispatch(&ctx, self, name, args, super::method_args(name).unwrap()).unwrap().value
        }

        fn wide(&mut self, at: u64) -> String {
            crate::win32::nt6::testing::read_wide(&mut self.memory, at as u32)
        }

        fn element(&self, storage: u32, name: &str) -> Option<Theirs> {
            self.storages[&storage].elements.iter().find(|(have, _)| have == name).map(|(_, e)| e.clone())
        }

        fn put(&mut self, storage: u32, name: &str, element: Theirs) {
            let elements = &mut self.storages.get_mut(&storage).unwrap().elements;
            elements.retain(|(have, _)| have != name);
            elements.push((name.to_owned(), element));
        }

        fn storage_call(&mut self, this: u32, slot: u32, a: &[u64]) -> u64 {
            let wraps = self.storages[&this].wraps;
            match slot {
                2 => {
                    let storage = self.storages.get_mut(&this).unwrap();
                    storage.refs -= 1;
                    self.calls.push("Release storage".into());
                    // (The last: the storage it wraps let go too, so it
                    // is not left open there, #720.)
                    if let (0, Some(inner)) = (self.storages[&this].refs, wraps) {
                        self.ole("Stg_Release", &[inner]);
                    }
                    u64::from(self.storages[&this].refs)
                }
                // CreateStream(name, mode, 0, 0, &stream), CreateStorage.
                3 | 5 => {
                    let (name, mode) = (self.wide(a[0]), a[1] as u32);
                    let kind = if slot == 3 { "CreateStream" } else { "CreateStorage" };
                    self.calls.push(format!("{kind} {name} {mode:#x}"));
                    let made = if let Some(inner) = wraps {
                        // Forwarded to OTW's storage it wraps.
                        let hr = self.ole(if slot == 3 { "Stg_CreateStream" } else { "Stg_CreateStorage" }, &[inner, a[0] as u32, mode, 0, 0, OUT as u32]);
                        if hr != 0 {
                            return u64::from(hr);
                        }
                        let theirs = self.memory.read_ptr(OUT as u32).unwrap() as u32;
                        if slot == 3 {
                            let stream = self.object(STM_VTABLE);
                            self.streams.insert(stream, (this, name, Some(theirs), 1));
                            stream
                        } else {
                            self.storage(Some(theirs))
                        }
                    } else {
                        if self.element(this, &name).is_some() && mode & 0x1000 == 0 {
                            return 0x8003_0050;
                        }
                        if slot == 3 {
                            self.put(this, &name, Theirs::Stream(Vec::new()));
                            let stream = self.object(STM_VTABLE);
                            self.streams.insert(stream, (this, name, None, 1));
                            stream
                        } else {
                            let storage = self.storage(None);
                            self.put(this, &name, Theirs::Storage(storage));
                            storage
                        }
                    };
                    self.memory.write_ptr(a[4] as u32, u64::from(made)).unwrap();
                    0
                }
                // OpenStorage(name, NULL, mode, NULL, 0, &storage).
                6 => {
                    let name = self.wide(a[0]);
                    self.calls.push(format!("OpenStorage {name} {:#x}", a[2]));
                    let Some(Theirs::Storage(storage)) = self.element(this, &name) else { return 0x8003_0002 };
                    self.storages.get_mut(&storage).unwrap().refs += 1;
                    self.memory.write_ptr(a[5] as u32, u64::from(storage)).unwrap();
                    0
                }
                15 => {
                    let clsid: [u8; 16] = self.memory.read_bytes(a[0] as u32, 16).unwrap().try_into().unwrap();
                    self.calls.push(format!("SetClass {}", clsid[0]));
                    if self.set_class == 0 {
                        self.storages.get_mut(&this).unwrap().clsid = clsid;
                        if let Some(inner) = wraps {
                            return u64::from(self.ole("Stg_SetClass", &[inner, a[0] as u32]));
                        }
                    }
                    u64::from(self.set_class)
                }
                16 => {
                    self.calls.push(format!("SetStateBits {:#x} {:#x}", a[0], a[1]));
                    if self.set_state_bits == 0 {
                        self.storages.get_mut(&this).unwrap().state_bits = a[0] as u32;
                        if let Some(inner) = wraps {
                            return u64::from(self.ole("Stg_SetStateBits", &[inner, a[0] as u32, a[1] as u32]));
                        }
                    }
                    u64::from(self.set_state_bits)
                }
                _ => u64::from(E_NOTIMPL),
            }
        }

        fn stream_call(&mut self, this: u32, slot: u32, a: &[u64]) -> u64 {
            let (storage, name, wraps, _) = self.streams[&this].clone();
            match slot {
                2 => {
                    self.calls.push(format!("Release {name}"));
                    if let Some(inner) = wraps {
                        self.ole("Stm_Release", &[inner]);
                    }
                    let entry = self.streams.get_mut(&this).unwrap();
                    entry.3 -= 1;
                    u64::from(entry.3)
                }
                // Write(buffer, count, &written).
                4 => {
                    let bytes = self.memory.read_bytes(a[0] as u32, a[1] as usize).unwrap();
                    self.calls.push(format!("Write {name} {}", bytes.len()));
                    if let Some(inner) = wraps {
                        return u64::from(self.ole("Stm_Write", &[inner, a[0] as u32, a[1] as u32, a[2] as u32]));
                    }
                    let Some(Theirs::Stream(mut data)) = self.element(storage, &name) else { panic!("{name}") };
                    data.extend(&bytes);
                    self.put(storage, &name, Theirs::Stream(data));
                    self.memory.write_u32(a[2] as u32, bytes.len() as u32).unwrap();
                    0
                }
                // SetSize(size): one register, or two halves on a 32-bit stack.
                6 => {
                    let size = if self.x64() { a[0] } else { a[0] | a[1] << 32 };
                    self.calls.push(format!("SetSize {name} {size}"));
                    if let Some(inner) = wraps {
                        return u64::from(self.ole("Stm_SetSize", &[inner, size as u32, (size >> 32) as u32]));
                    }
                    0
                }
                _ => u64::from(E_NOTIMPL),
            }
        }
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let (func, this) = (func as u32, args[0] as u32);
            Some(if (STM_METHODS..STM_METHODS + 14).contains(&func) {
                self.stream_call(this, func - STM_METHODS, &args[1..])
            } else {
                assert!((STG_METHODS..STG_METHODS + 18).contains(&func), "{func:#x}");
                self.storage_call(this, func - STG_METHODS, &args[1..])
            })
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            self.call_guest_at(func.into(), &wide).map(|value| value as u32)
        }
    }

    /// A storage of OTW's with a stream, a big stream, one left out and a
    /// sub-storage, each with a CLSID and state bits.
    fn source(ctx: &ApiContext, m: &mut Sparse, x64: bool) -> u64 {
        let source = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, source, "One", b"1");
        put_stream(ctx, m, x64, source, "Big", &large());
        put_stream(ctx, m, x64, source, "Two", b"2");
        let sub = put_storage(ctx, m, x64, source, "Sub");
        put_stream(ctx, m, x64, sub, "Deep", b"deep");
        m.write_bytes(BUFFER as u32, &[4; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0x44, 0xFF]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        m.write_bytes(BUFFER as u32, &[6; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[source, BUFFER]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[source, 0x66, 0xFF]), S_OK);
        source
    }

    #[test]
    fn copy_to_a_programs_own_storage_goes_through_its_methods() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let source = source(ctx, &mut m, x64) as u32;
            // An SNB leaving "Two" out.
            let two = named(&mut m, NAME, "Two");
            let ptr = if x64 { 8 } else { 4 };
            m.write_ptr(0x700, two).unwrap();
            m.write_ptr(0x700 + ptr, 0).unwrap();
            let mut program = Program::new(ctx, m);
            let dest = program.storage(None);
            // It holds a "Sub" already: opened when CreateStorage finds it.
            let theirs = program.storage(None);
            program.put(dest, "Sub", Theirs::Storage(theirs));
            assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0x700, dest]), 0, "x64 {x64}");
            // As ole32 calls them: the CLSID and state bits first, each
            // element in order, each stream made with STGM_CREATE, sized and
            // written, each storage with STGM_FAILIFTHERE (else opened) and
            // copied into the same way; each released.
            assert_eq!(
                program.calls,
                [
                    "SetClass 6", "SetStateBits 0x66 0xffffffff",
                    "CreateStream Big 0x1011", "SetSize Big 5000", "Write Big 4096", "Write Big 904", "Release Big",
                    "CreateStream One 0x1011", "SetSize One 1", "Write One 1", "Release One",
                    "CreateStorage Sub 0x11", "OpenStorage Sub 0x11", "SetClass 4", "SetStateBits 0x44 0xffffffff",
                    "CreateStream Deep 0x1011", "SetSize Deep 4", "Write Deep 4", "Release Deep", "Release storage",
                ],
                "x64 {x64}"
            );
            assert_eq!(program.element(dest, "Big"), Some(Theirs::Stream(large())));
            assert_eq!(program.element(dest, "One"), Some(Theirs::Stream(b"1".to_vec())));
            assert_eq!(program.element(dest, "Two"), None, "left out");
            assert_eq!(program.element(theirs, "Deep"), Some(Theirs::Stream(b"deep".to_vec())));
            assert_eq!((program.storages[&dest].clsid, program.storages[&dest].state_bits), ([6; 16], 0x66));
            assert_eq!((program.storages[&theirs].clsid, program.storages[&theirs].state_bits, program.storages[&theirs].refs), ([4; 16], 0x44, 1));

            // IID_IStorage left out: its streams only.
            let other = program.storage(None);
            program.memory.write_bytes(0x780, &super::IID_ISTORAGE).unwrap();
            program.calls.clear();
            assert_eq!(program.ole("Stg_CopyTo", &[source, 1, 0x780, 0, other]), 0);
            let names: Vec<_> = program.storages[&other].elements.iter().map(|(name, _)| name.clone()).collect();
            assert_eq!(names, ["Big", "One", "Two"]);
            // State bits it does not keep (STG_E_INVALIDFUNCTION): copied on.
            let keeps_none = program.storage(None);
            program.set_state_bits = 0x8003_0001;
            assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, keeps_none]), 0);
            assert_eq!(program.storages[&keeps_none].elements.len(), 4);
            // Another failure stops it, and is the answer.
            let refuses = program.storage(None);
            program.set_state_bits = 0;
            program.set_class = E_NOTIMPL;
            program.calls.clear();
            assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, refuses]), E_NOTIMPL);
            assert_eq!(program.calls, ["SetClass 6"]);
        }
    }

    #[test]
    fn move_element_to_a_programs_own_storage_makes_it_there() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let source = source(ctx, &mut m, x64) as u32;
            let mut program = Program::new(ctx, m);
            let dest = program.storage(None);
            let move_to = |program: &mut Program, name: &str, new: &str, flags: u32| {
                let (a, b) = (named(&mut program.memory, NAME, name), named(&mut program.memory, NAME2, new));
                program.ole("Stg_MoveElementTo", &[source, a as u32, dest, b as u32, flags])
            };
            // A stream moved: made there without STGM_CREATE and written,
            // gone here.
            assert_eq!(move_to(&mut program, "big", "Moved", 0), 0, "x64 {x64}");
            assert_eq!(program.calls, ["CreateStream Moved 0x11", "Write Moved 4096", "Write Moved 904", "Release Moved"]);
            assert_eq!(program.element(dest, "Moved"), Some(Theirs::Stream(large())));
            // Onto a name it holds: its answer; nothing moved.
            assert_eq!(move_to(&mut program, "One", "Moved", 0), STG_E_FILEALREADYEXISTS as u32);
            // Copied: STGM_CREATE, it takes the place; kept here.
            program.calls.clear();
            assert_eq!(move_to(&mut program, "One", "Moved", 1), 0);
            assert_eq!(program.calls, ["CreateStream Moved 0x1011", "Write Moved 1", "Release Moved"]);
            assert_eq!(program.element(dest, "Moved"), Some(Theirs::Stream(b"1".to_vec())));
            // A storage moved: made there, copied into as CopyTo copies.
            program.calls.clear();
            assert_eq!(move_to(&mut program, "Sub", "Folder", 0), 0);
            assert_eq!(program.calls[..3], ["CreateStorage Folder 0x11", "SetClass 4", "SetStateBits 0x44 0xffffffff"]);
            let Some(Theirs::Storage(folder)) = program.element(dest, "Folder") else { panic!("no Folder") };
            assert_eq!(program.element(folder, "Deep"), Some(Theirs::Stream(b"deep".to_vec())));
            let names: Vec<String> = {
                let mut m = program.memory;
                let names = enum_names(ctx, &mut m, x64, source as u64);
                program.memory = m;
                names
            };
            assert_eq!(names, ["One", "Two"]);
        }
    }

    #[test]
    fn a_programs_storage_wrapping_one_of_otws_gets_the_copy_through_it() {
        // An OLE container's storage wrapper: each of its methods calls
        // the storage of OTW's it wraps, so the copy calls back in.
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let source = source(ctx, &mut m, x64) as u32;
            let inner = scratch(ctx, &mut m, x64);
            let mut program = Program::new(ctx, m);
            let wrapper = program.storage(Some(inner as u32));
            assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, wrapper]), 0, "x64 {x64}");
            let a = named(&mut program.memory, NAME, "One");
            let b = named(&mut program.memory, NAME2, "Again");
            assert_eq!(program.ole("Stg_MoveElementTo", &[source, a as u32, wrapper, b as u32, 1]), 0);
            let mut m = program.memory;
            assert_eq!(enum_names(ctx, &mut m, x64, inner), ["Big", "One", "Sub", "Two", "Again"]);
            assert_eq!(get_stream(ctx, &mut m, x64, inner, "Big"), Ok(large()));
            m.write_bytes(BUFFER as u32, &[0; 16]).unwrap();
            assert_eq!(ole(ctx, &mut m, x64, "ReadClassStg", &[inner, BUFFER]), S_OK);
            assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [6; 16]);
            let at = named(&mut m, NAME2, "Sub");
            assert_eq!(ole(ctx, &mut m, x64, "Stg_OpenStorage", &[inner, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let sub = out(&mut m);
            assert_eq!(get_stream(ctx, &mut m, x64, sub, "Deep"), Ok(b"deep".to_vec()));
            assert_eq!(ole(ctx, &mut m, x64, "Stg_Stat", &[sub, STATS, 1]), S_OK);
            assert_eq!((read_stat(&mut m, x64, STATS).clsid, read_stat(&mut m, x64, STATS).state_bits), ([4; 16], 0x44));
            assert_eq!(ole(ctx, &mut m, x64, "Stg_Release", &[sub]), 0);
        }
    }

    /// Stream `name` of `storage`, opened and left open.
    fn open_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> u64 {
        let at = named(m, NAME, name);
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK, "{name}");
        out(m)
    }

    /// Whether an open stream answers STG_E_REVERTED.
    fn stream_reverted(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64) -> bool {
        match ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, 1, COUNT]) {
            S_OK => false,
            STG_E_REVERTED => true,
            other => panic!("{other:#x}"),
        }
    }

    fn storage_reverted(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64) -> bool {
        match ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]) {
            S_OK => false,
            STG_E_REVERTED => true,
            other => panic!("{other:#x}"),
        }
    }

    #[test]
    fn what_is_open_on_an_element_destroyed_replaced_or_reverted_is_reverted() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, storage, "Gone", b"gone");
            put_stream(ctx, m, x64, storage, "Kept", b"kept");
            put_stream(ctx, m, x64, storage, "Other", b"other");
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            put_stream(ctx, m, x64, sub, "Deep", b"deep");
            let (gone, kept, renamed) = (open_stream(ctx, m, x64, storage, "Gone"), open_stream(ctx, m, x64, storage, "Kept"), open_stream(ctx, m, x64, storage, "Other"));
            let deep = open_stream(ctx, m, x64, sub, "Deep");
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
            let elements = out(m);
            // Destroyed: a stream open on it, a storage, what is open in
            // that storage and its enumerator.
            let at = named(m, NAME, "Gone");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
            assert!(stream_reverted(ctx, m, x64, gone), "x64 {x64}");
            assert!(!stream_reverted(ctx, m, x64, kept), "another stream");
            let at = named(m, NAME, "sub");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
            assert!(storage_reverted(ctx, m, x64, sub));
            assert!(stream_reverted(ctx, m, x64, deep));
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[elements, 1, STATS, COUNT]), STG_E_REVERTED);
            // (The enumerator holds the storage it goes over, #720.)
            for (name, object) in [("Stm_Release", gone), ("Stm_Release", deep), ("Sen_Release", elements), ("Stg_Release", sub)] {
                assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}: released as ever");
            }
            // Replaced by one made with STGM_CREATE (a stream or a storage).
            let at = named(m, NAME, "Kept");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
            let new_kept = out(m);
            assert!(stream_reverted(ctx, m, x64, kept));
            assert!(!stream_reverted(ctx, m, x64, new_kept), "the new one");
            let other = put_storage(ctx, m, x64, storage, "Other");
            assert!(stream_reverted(ctx, m, x64, renamed));
            let replaced = put_storage(ctx, m, x64, storage, "OTHER");
            assert!(storage_reverted(ctx, m, x64, other));
            assert!(!storage_reverted(ctx, m, x64, replaced));
            // Replaced by CopyTo into the storage it is in.
            let from = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, from, "Kept", b"copied");
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[from, 0, 0, 0, storage]), S_OK);
            assert!(stream_reverted(ctx, m, x64, new_kept));
            for (name, object) in [("Stm_Release", kept), ("Stm_Release", renamed), ("Stm_Release", new_kept), ("Stg_Release", other), ("Stg_Release", replaced)] {
                assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
            }

            // A transacted root's Revert: all that is open in it, not the
            // root nor its enumerator.
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
            let root = out(m);
            put_stream(ctx, m, x64, root, "Committed", b"c");
            let sub = put_storage(ctx, m, x64, root, "Sub");
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[root, 0]), S_OK);
            let committed = open_stream(ctx, m, x64, root, "Committed");
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[root, 0, 0, 0, OUT]), S_OK);
            let elements = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[root]), S_OK);
            assert!(stream_reverted(ctx, m, x64, committed));
            assert!(storage_reverted(ctx, m, x64, sub));
            assert!(!storage_reverted(ctx, m, x64, root));
            assert_eq!(enumerate(ctx, m, x64, elements).len(), 2, "the root's enumerator goes on");
            assert_eq!(get_stream(ctx, m, x64, root, "Committed"), Ok(b"c".to_vec()), "opened again after");
            for (name, object) in [("Stm_Release", committed), ("Stg_Release", sub), ("Sen_Release", elements), ("Stg_Release", root), ("Lkb_Release", lockbytes)] {
                assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
            }
        }
    }

    /// A storage's modification time, through its parent's enumerator.
    fn mtime_of(ctx: &ApiContext, m: &mut Sparse, x64: bool, parent: u64, name: &str) -> u64 {
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[parent, 0, 0, 0, OUT]), S_OK);
        let enumerator = out(m);
        let found = enumerate(ctx, m, x64, enumerator).into_iter().find(|s| s.name.as_deref() == Some(name)).unwrap();
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
        found.mtime
    }

    #[test]
    fn a_storages_modification_time_follows_its_elements() {
        const OLD: u64 = 0x01C0_0000_0000_0000;
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            let changes = |m: &mut Sparse, what: &str, change: &dyn Fn(&mut Sparse)| {
                assert_eq!(set_times(ctx, m, x64, storage, Some("Sub"), None, Some(OLD)), S_OK);
                let before = crate::win32::clock::now_filetime();
                change(m);
                let after = mtime_of(ctx, m, x64, storage, "Sub");
                assert!(after >= before, "x64 {x64}: {what}: {after:#x} < {before:#x}");
            };
            changes(m, "a stream made", &|m| put_stream(ctx, m, x64, sub, "Data", b"1"));
            let data = {
                let at = named(m, NAME, "Data");
                assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[sub, at, 0, 0x12, 0, OUT]), S_OK);
                out(m)
            };
            changes(m, "its stream written", &|m| assert_eq!(write(ctx, m, x64, data, b"more"), S_OK));
            changes(m, "its stream's size set", &|m| assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[data, 2]), S_OK));
            changes(m, "a storage made", &|m| {
                let inner = put_storage(ctx, m, x64, sub, "Inner");
                assert_eq!(ole(ctx, m, x64, "Stg_Release", &[inner]), 0);
            });
            changes(m, "an element renamed", &|m| {
                let (old, new) = (named(m, NAME, "Inner"), named(m, NAME2, "Inner2"));
                assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[sub, old, new]), S_OK);
            });
            changes(m, "an element destroyed", &|m| {
                let at = named(m, NAME, "Inner2");
                assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[sub, at]), S_OK);
            });
            changes(m, "an element moved in", &|m| {
                put_stream(ctx, m, x64, storage, "Loose", b"x");
                let (a, b) = (named(m, NAME, "Loose"), named(m, NAME2, "Loose"));
                assert_eq!(ole(ctx, m, x64, "Stg_MoveElementTo", &[storage, a, sub, b, 0]), S_OK);
            });
            changes(m, "an element moved out", &|m| {
                let (a, b) = (named(m, NAME, "Loose"), named(m, NAME2, "Back"));
                assert_eq!(ole(ctx, m, x64, "Stg_MoveElementTo", &[sub, a, storage, b, 0]), S_OK);
            });
            changes(m, "copied into", &|m| {
                let from = scratch(ctx, m, x64);
                put_stream(ctx, m, x64, from, "Copied", b"c");
                assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[from, 0, 0, 0, sub]), S_OK);
            });
            // What is no change to its elements leaves it.
            assert_eq!(set_times(ctx, m, x64, storage, Some("Sub"), None, Some(OLD)), S_OK);
            m.write_bytes(BUFFER as u32, &[1; 16]).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 1, 1]), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[data]), 0);
            assert_eq!(get_stream(ctx, m, x64, sub, "Data").map(|d| d.len()), Ok(2));
            assert_eq!(mtime_of(ctx, m, x64, storage, "Sub"), OLD);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        }
    }

    #[test]
    fn a_root_storage_on_a_file_gives_the_files_own_times() {
        let drive = crate::win32::crt::TestDir::drive("storage-times").kept();
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let path = named(m, NAME2, "C:\\times.doc");
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
            let storage = out(m);
            put_stream(ctx, m, x64, storage, "Data", b"x");
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
            let metadata = std::fs::metadata(drive.join("times.doc")).unwrap();
            let (created, accessed, written) = crate::win32::kernel32::metadata_times(&metadata);
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
            let stat = read_stat(m, x64, STATS);
            // (Its access time: the file's as Stat finds it; macOS's APFS
            // moves it on as Stat reads the file.)
            assert_eq!((stat.ctime, stat.mtime), (created, written), "x64 {x64}");
            assert!(stat.atime >= accessed, "x64 {x64}");
            assert!(written > crate::win32::clock::now_filetime() - 36_000_000_000, "written now");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            let _ = std::fs::remove_file(drive.join("times.doc"));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    #[test]
    fn set_element_times_on_a_file_root_sets_the_files_times() {
        // 1997-02-14, 2012-03-12 and 2012-02-28 (12 s on): about as OLEPIC sets them.
        const MADE: u64 = 0x01BC_1A8E_2C5D_E000;
        const READ: u64 = 0x01CD_0000_4000_0000;
        const CHANGED: u64 = 0x01CC_F5B0_6F0A_4800 + 123_456_700;
        let drive = crate::win32::crt::TestDir::drive("storage-set-times").kept();
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let file = drive.join("set.doc");
            let path = named(m, NAME2, "C:\\set.doc");
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
            let storage = out(m);
            put_stream(ctx, m, x64, storage, "Data", b"x");
            // SetElementTimes(NULL, &ctime, &atime, &mtime) on the root: the
            // file's own times, which Stat gives back.
            m.write_u64(TIMES as u32, MADE).unwrap();
            m.write_u64(TIMES as u32 + 8, READ).unwrap();
            m.write_u64(TIMES as u32 + 16, CHANGED).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, TIMES, TIMES + 8, TIMES + 16]), S_OK, "x64 {x64}");
            let host = || crate::win32::kernel32::metadata_times(&std::fs::metadata(&file).unwrap());
            let (_, accessed, written) = host();
            assert_eq!((accessed, written), (READ, CHANGED), "on the host");
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
            let stat = read_stat(m, x64, STATS);
            // (The creation time: as set where the host lets it be, the
            // file's anyway.)
            assert_eq!((stat.ctime, stat.atime, stat.mtime), host());
            #[cfg(target_os = "macos")]
            assert_eq!(stat.ctime, MADE);
            // Written again (Commit, the last Release): the times stay, as
            // NTFS keeps those set through its handle.
            put_stream(ctx, m, x64, storage, "More", b"more");
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
            assert_eq!(host().2, CHANGED, "after Commit");
            // A NULL time is left as it is.
            m.write_u64(TIMES as u32, CHANGED + 10_000_000).unwrap();
            assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, 0, TIMES, 0]), S_OK);
            assert_eq!((host().1, host().2), (CHANGED + 10_000_000, CHANGED));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!((host().1, host().2), (CHANGED + 10_000_000, CHANGED), "after the last Release");
            // A sub-storage's times stay in the compound file; a root
            // opened only to read sets none.
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let storage = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, 0, 0, TIMES]), STG_E_ACCESSDENIED);
            assert_eq!(get_stream(ctx, m, x64, storage, "More"), Ok(b"more".to_vec()));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            assert_eq!(host().2, CHANGED);
            // In memory or on lock bytes: the root entry's, as before.
            let scratch = scratch(ctx, m, x64);
            assert_eq!(set_times(ctx, m, x64, scratch, None, Some(MADE), Some(CHANGED)), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[scratch, STATS, 1]), S_OK);
            let stat = read_stat(m, x64, STATS);
            assert_eq!((stat.ctime, stat.mtime), (MADE, CHANGED));
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[scratch]), 0);
            let _ = std::fs::remove_file(&file);
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    #[test]
    fn an_element_open_from_a_storage_is_not_opened_renamed_or_moved_again() {
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let storage = scratch(ctx, m, x64);
            let dest = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, storage, "Data", b"data");
            put_stream(ctx, m, x64, storage, "Taken", b"");
            let open = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, mode, 0, OUT])
            };
            let open_storage = |m: &mut Sparse, storage: u64, name: &str| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT])
            };
            let rename = |m: &mut Sparse, storage: u64, from: &str, to: &str| {
                let (a, b) = (named(m, NAME, from), named(m, NAME2, to));
                ole(ctx, m, x64, "Stg_RenameElement", &[storage, a, b])
            };
            let move_to = |m: &mut Sparse, from: u64, name: &str, to: u64, new: &str, flags: u64| {
                let (a, b) = (named(m, NAME, name), named(m, NAME2, new));
                ole(ctx, m, x64, "Stg_MoveElementTo", &[from, a, to, b, flags])
            };
            // A stream open: not opened again (to read or to write), not
            // renamed, not moved nor copied (ole32 opens it to copy it).
            let stream = open_stream(ctx, m, x64, storage, "Data");
            assert_eq!(open(m, storage, "data", STGM_READ_EXCL), STG_E_ACCESSDENIED, "x64 {x64}");
            assert_eq!(open(m, storage, "Data", 0x12), STG_E_ACCESSDENIED);
            assert_eq!(out(m), 0, "no stream given");
            assert_eq!(rename(m, storage, "Data", "Renamed"), STG_E_ACCESSDENIED);
            assert_eq!(rename(m, storage, "Data", "TAKEN"), STG_E_FILEALREADYEXISTS, "a name taken first");
            assert_eq!(rename(m, storage, "None", "Renamed"), STG_E_FILENOTFOUND);
            assert_eq!(move_to(m, storage, "Data", dest, "Moved", 0), STG_E_ACCESSDENIED);
            assert_eq!(move_to(m, storage, "Data", dest, "Copied", 1), STG_E_ACCESSDENIED);
            assert_eq!(enum_names(ctx, m, x64, dest), Vec::<String>::new());
            // Others are, and the storage's CopyTo copies the open one.
            assert_eq!(rename(m, storage, "Taken", "Other"), S_OK);
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[storage, 0, 0, 0, dest]), S_OK);
            assert_eq!(get_stream(ctx, m, x64, dest, "Data"), Ok(b"data".to_vec()));
            // A clone keeps it open; the last of them let go, it opens.
            assert_eq!(ole(ctx, m, x64, "Stm_Clone", &[stream, OUT]), S_OK);
            let clone = out(m);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
            assert_eq!(open(m, storage, "Data", STGM_READ_EXCL), STG_E_ACCESSDENIED, "the clone's");
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[clone]), 0);
            assert_eq!(get_stream(ctx, m, x64, storage, "Data"), Ok(b"data".to_vec()));
            assert_eq!(rename(m, storage, "Data", "Renamed"), S_OK);
            // One made with CreateStream is open too; destroyed or replaced
            // with STGM_CREATE it may be (#687), and opened after.
            let at = named(m, NAME, "Made");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
            let made = out(m);
            assert_eq!(open(m, storage, "Made", STGM_READ_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
            let again = out(m);
            assert_eq!(open(m, storage, "Made", STGM_READ_EXCL), STG_E_ACCESSDENIED, "the new one is open");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
            put_stream(ctx, m, x64, storage, "Made", b"m");
            assert_eq!(get_stream(ctx, m, x64, storage, "Made"), Ok(b"m".to_vec()));
            for object in [made, again] {
                assert_eq!(ole(ctx, m, x64, "Stm_Release", &[object]), 0);
            }

            // A storage open: the same, and one opened through it too.
            let sub = put_storage(ctx, m, x64, storage, "Sub");
            put_stream(ctx, m, x64, sub, "Deep", b"deep");
            let deep = open_stream(ctx, m, x64, sub, "Deep");
            assert_eq!(open_storage(m, storage, "SUB"), STG_E_ACCESSDENIED);
            assert_eq!(rename(m, storage, "Sub", "Renamed2"), STG_E_ACCESSDENIED);
            assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 0), STG_E_ACCESSDENIED);
            assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 1), STG_E_ACCESSDENIED);
            assert_eq!(open(m, sub, "Deep", STGM_READ_EXCL), STG_E_ACCESSDENIED);
            // (A stream is open only from the storage object it came
            // through: its own let go, opened through another it is not.)
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(open_storage(m, storage, "Sub"), S_OK);
            let sub = out(m);
            assert_eq!(get_stream(ctx, m, x64, sub, "Deep"), Ok(b"deep".to_vec()));
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[deep]), 0);
            // An enumerator of it keeps it open, as ole32's holds it.
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
            let elements = out(m);
            assert_eq!(ole(ctx, m, x64, "Sen_Clone", &[elements, OUT]), S_OK);
            let clone = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 2, "held by both");
            assert_eq!(open_storage(m, storage, "Sub"), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[elements]), 0);
            assert_eq!(enumerate(ctx, m, x64, clone).len(), 1, "Deep");
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[clone]), 0);
            assert_eq!(open_storage(m, storage, "Sub"), S_OK);
            let sub = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 0), S_OK);
            // A root's enumerator holds nothing: the root is let go.
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[dest, 0, 0, 0, OUT]), S_OK);
            let elements = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[dest]), 0);
            assert_eq!(ole(ctx, m, x64, "Sen_Release", &[elements]), 0);

            // In a transacted root: the same.
            assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
            let lockbytes = out(m);
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
            let root = out(m);
            put_stream(ctx, m, x64, root, "T", b"t");
            assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[root, 0]), S_OK);
            let t = open_stream(ctx, m, x64, root, "T");
            assert_eq!(open(m, root, "T", STGM_READ_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(rename(m, root, "T", "U"), STG_E_ACCESSDENIED);
            // Reverted by the root's Revert: open no more.
            assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[root]), S_OK);
            assert_eq!(get_stream(ctx, m, x64, root, "T"), Ok(b"t".to_vec()));
            assert_eq!(rename(m, root, "T", "U"), S_OK);
            for (name, object) in [("Stm_Release", t), ("Stg_Release", root), ("Lkb_Release", lockbytes), ("Stg_Release", storage)] {
                assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
            }
        }
    }

    const STG_E_INVALIDFLAG: u64 = 0x8003_00FF;
    const STG_E_INVALIDFUNCTION: u64 = 0x8003_0001;
    const STG_E_INVALIDPARAMETER: u64 = 0x8003_0057;
    const READWRITE_EXCL: u64 = 0x12;
    const WRITE_EXCL: u64 = 0x11;

    #[test]
    fn element_modes_are_refused_as_ole32_refuses_them() {
        // #737: what Wine's StorageBaseImpl_OpenStream, OpenStorage,
        // CreateStream and CreateStorage answer, whose tests (storage32's
        // test_storage_stream, test_open_storage, test_access) Windows
        // passes. OLEPIC checks them on MODES.DOC.
        let drive = crate::win32::crt::TestDir::drive("storage-modes").kept();
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let path = named(m, NAME2, "C:\\modes.doc");
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
            let doc = out(m);
            put_stream(ctx, m, x64, doc, "Data", b"data");
            let sub = put_storage(ctx, m, x64, doc, "Sub");
            put_stream(ctx, m, x64, sub, "Leaf", b"leaf");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            let create = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, mode, 0, 0, OUT])
            };
            let open = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, mode, 0, OUT])
            };
            let open_storage = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, mode, 0, 0, OUT])
            };
            let create_storage = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
                let at = named(m, NAME, name);
                ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, mode, 0, 0, OUT])
            };
            // A stream: STGM_SHARE_EXCLUSIVE or STG_E_INVALIDFLAG; deleted
            // on release or transacted, STG_E_INVALIDFUNCTION.
            for mode in [0x2, 0x0, 0x1, 0x42, 0x40] {
                assert_eq!(create(m, doc, "New", mode), STG_E_INVALIDFLAG, "x64 {x64}: CreateStream {mode:#x}");
            }
            assert_eq!(open(m, doc, "Data", 0x20), STG_E_INVALIDFLAG, "deny write");
            assert_eq!(open(m, doc, "Data", 0x10 | 0x1_0000), STG_E_INVALIDFUNCTION, "transacted");
            assert_eq!(open(m, doc, "Data", 0x10 | 0x400_0000), STG_E_INVALIDFUNCTION, "deleted on release");
            assert_eq!(create(m, doc, "New", READWRITE_EXCL | 0x1_0000), STG_E_INVALIDFUNCTION);
            assert_eq!(create(m, doc, "New", 0x8000_0012), STG_E_INVALIDFLAG, "a flag ole32 does not know");
            assert_eq!(create(m, doc, "New", 0x3012), STG_E_INVALIDFLAG, "two create modes");
            // Reserved arguments of CreateStream: STG_E_INVALIDPARAMETER.
            let at = named(m, NAME, "New");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[doc, at, READWRITE_EXCL, 1, 0, OUT]), STG_E_INVALIDPARAMETER);
            assert_eq!(out(m), 0, "no stream given");
            // A storage opened: STGM_SHARE_EXCLUSIVE, no priority, not
            // deleted on release, or STG_E_INVALIDFUNCTION; one made
            // deleted on release: STG_E_INVALIDFLAG; an SNB: none.
            assert_eq!(open_storage(m, doc, "Sub", 0x20), STG_E_INVALIDFUNCTION);
            assert_eq!(open_storage(m, doc, "Sub", 0x10 | 0x4_0000), STG_E_INVALIDFUNCTION);
            assert_eq!(open_storage(m, doc, "Sub", 0x10 | 0x400_0000), STG_E_INVALIDFUNCTION);
            assert_eq!(open_storage(m, doc, "Sub", 0x3), STG_E_INVALIDFLAG, "no access mode 3");
            assert_eq!(create_storage(m, doc, "Other", READWRITE_EXCL | 0x400_0000), STG_E_INVALIDFLAG);
            let at = named(m, NAME, "Sub");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[doc, at, 0, STGM_READ_EXCL, 0x1234, 0, OUT]), STG_E_INVALIDPARAMETER);
            // (A storage made needs no STGM_SHARE_EXCLUSIVE, as in Wine.)
            assert_eq!(create_storage(m, doc, "Shared", 0x22), S_OK);
            let made = out(m);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[made]), 0);

            // A sub-storage opened to read, its root not transacted: no
            // element wider, nothing made in it.
            assert_eq!(open_storage(m, doc, "Sub", STGM_READ_EXCL), S_OK);
            let reading = out(m);
            assert_eq!(open(m, reading, "Leaf", READWRITE_EXCL), STG_E_INVALIDFLAG);
            assert_eq!(open(m, reading, "None", READWRITE_EXCL), STG_E_INVALIDFLAG, "before it looks");
            assert_eq!(get_stream(ctx, m, x64, reading, "Leaf"), Ok(b"leaf".to_vec()));
            assert_eq!(create(m, reading, "New", STGM_READ_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(create_storage(m, reading, "New", STGM_READ_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(create_storage(m, reading, "Leaf", STGM_READ_EXCL | 0x1000), STG_E_FILEALREADYEXISTS, "a name taken");
            assert_eq!(open_storage(m, reading, "None", READWRITE_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[reading]), 0);
            // Opened to write only: nothing to read and write from it.
            assert_eq!(open_storage(m, doc, "Sub", WRITE_EXCL), S_OK);
            let writing = out(m);
            assert_eq!(create(m, writing, "New", READWRITE_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(create_storage(m, writing, "New", READWRITE_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(open_storage(m, writing, "None", READWRITE_EXCL), STG_E_ACCESSDENIED);
            assert_eq!(create(m, writing, "Written", WRITE_EXCL | 0x1000), S_OK);
            let made = out(m);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[writing]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);

            // Transacted and opened to read: its elements may ask for more.
            let path = named(m, NAME2, "C:\\modes.doc");
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, 0x1_0000, 0, 0, OUT]), S_OK, "read, deny none, transacted");
            let transacted = out(m);
            assert_eq!(open(m, transacted, "Data", READWRITE_EXCL), S_OK);
            let made = out(m);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
            assert_eq!(open(m, transacted, "None", READWRITE_EXCL), STG_E_FILENOTFOUND);
            assert_eq!(open_storage(m, transacted, "Sub", READWRITE_EXCL), S_OK);
            let sub = out(m);
            // (Its sub-storage, not transacted itself, keeps to its own.)
            assert_eq!(create(m, sub, "Wider", READWRITE_EXCL), S_OK);
            let made = out(m);
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[transacted]), 0);
            let _ = std::fs::remove_file(drive.join("modes.doc"));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }

    #[test]
    fn a_sub_storages_last_release_reverts_what_was_opened_through_it() {
        // #736: as Wine's test_parent_free finds Windows does
        // (StorageInternalImpl_Destroy -> StorageBaseImpl_DeleteAll): its
        // streams, the storages made or opened in it and what was opened
        // through those, and the enumerators over them, answer
        // STG_E_REVERTED. OLEPIC checks it on PARENT.DOC.
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let root = scratch(ctx, m, x64);
            let parent = put_storage(ctx, m, x64, root, "Parent");
            let at = named(m, NAME, "Leaf");
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[parent, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
            let leaf = out(m);
            assert_eq!(write(ctx, m, x64, leaf, b"kept"), S_OK);
            let child = put_storage(ctx, m, x64, parent, "Child");
            put_stream(ctx, m, x64, child, "Deep", b"deep");
            let deep = open_stream(ctx, m, x64, child, "Deep");
            let grandchild = put_storage(ctx, m, x64, child, "Grandchild");
            assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[child, 0, 0, 0, OUT]), S_OK);
            let elements = out(m);
            // Another storage in the root and its stream: not through it.
            let other = put_storage(ctx, m, x64, root, "Other");
            put_stream(ctx, m, x64, other, "Own", b"own");
            let own = open_stream(ctx, m, x64, other, "Own");

            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[parent]), 0, "x64 {x64}");
            assert_eq!(write(ctx, m, x64, leaf, b"x"), STG_E_REVERTED);
            assert!(storage_reverted(ctx, m, x64, child));
            assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[child, 1, 1]), STG_E_REVERTED);
            assert!(stream_reverted(ctx, m, x64, deep));
            assert!(storage_reverted(ctx, m, x64, grandchild), "a grandchild");
            assert_eq!(ole(ctx, m, x64, "Sen_Next", &[elements, 1, STATS, COUNT]), STG_E_REVERTED, "its enumerator");
            assert!(!stream_reverted(ctx, m, x64, own));
            assert!(!storage_reverted(ctx, m, x64, other));
            assert!(!storage_reverted(ctx, m, x64, root));
            // Each still counts its references down; the elements are
            // there, as written, and open again.
            for (name, object) in [("Stm_Release", leaf), ("Stm_Release", deep), ("Stg_Release", grandchild), ("Sen_Release", elements), ("Stg_Release", child)] {
                assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
            }
            let at = named(m, NAME, "Parent");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[root, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let parent = out(m);
            assert_eq!(get_stream(ctx, m, x64, parent, "Leaf"), Ok(b"kept".to_vec()));
            let at = named(m, NAME, "Child");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[parent, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let child = out(m);
            assert_eq!(get_stream(ctx, m, x64, child, "Deep"), Ok(b"deep".to_vec()));
            for storage in [child, parent] {
                assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            }
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[own]), 0);
            for storage in [other, root] {
                assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
            }
        }
    }

    #[test]
    fn stg_set_times_sets_a_compound_files_own_times() {
        // #738: as ole32's StgSetTimes, StgOpenStorage(READWRITE) and the
        // root's SetElementTimes(NULL); OLEPIC sets OPEN.DOC's.
        const WRITTEN: u64 = 0x01C2_FB39_9702_1940; // 2003-04-05 06:07:08.5
        const READ: u64 = 0x01DD_78D7_7871_AB40; // 2026-11-20 10:11:12.5
        let drive = crate::win32::crt::TestDir::drive("stg-set-times").kept();
        std::fs::write(drive.join("plain.txt"), b"no compound file").unwrap();
        for (ctx, mut m, x64) in programs() {
            let ctx = &ctx;
            let m = &mut m;
            let path = named(m, NAME2, "C:\\stg.doc");
            assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
            let doc = out(m);
            put_stream(ctx, m, x64, doc, "Data", b"data");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);
            m.write_u64(TIMES as u32, READ).unwrap();
            m.write_u64(TIMES as u32 + 8, WRITTEN).unwrap();
            assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[path, 0, TIMES, TIMES + 8]), S_OK, "x64 {x64}");
            let host = || crate::win32::kernel32::metadata_times(&std::fs::metadata(drive.join("stg.doc")).unwrap());
            assert_eq!(host().2, WRITTEN);
            // Still the document, which Stat dates as the file.
            assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
            let doc = out(m);
            assert_eq!(get_stream(ctx, m, x64, doc, "Data"), Ok(b"data".to_vec()));
            assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[doc, STATS, 1]), S_OK);
            assert_eq!(read_stat(m, x64, STATS).mtime, WRITTEN);
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);
            // Not a compound file, none: as StgOpenStorage answers.
            let plain = named(m, NAME, "C:\\plain.txt");
            assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[plain, 0, 0, TIMES + 8]), STG_E_FILEALREADYEXISTS);
            let none = named(m, NAME, "C:\\none.doc");
            assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[none, 0, 0, TIMES + 8]), STG_E_FILENOTFOUND);
            let _ = std::fs::remove_file(drive.join("stg.doc"));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }
}
