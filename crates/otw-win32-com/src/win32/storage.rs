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

mod store;
mod medium;
mod objects;
mod stat;
mod copy;
mod mode;
mod com;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod stat_tests;
#[cfg(test)]
mod com_tests;
#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod hglobal_tests;
#[cfg(test)]
mod compound_tests;
#[cfg(test)]
mod element_tests;
#[cfg(test)]
mod theirs_tests;
#[cfg(test)]
mod open_element_tests;
#[cfg(test)]
mod high_tests;

pub use self::{store::*, medium::*, objects::*, stat::*, com::*};
use self::{copy::*, mode::*};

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
    /// ReadAt, WriteAt, SetSize, Stat), whole: a 64-bit program's may be
    /// above 4 GiB (#1689).
    LockBytes(u64),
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

/// An element name at the program's whole address (a 64-bit program's
/// may be above 4 GiB, #1689).
fn read_wide(memory: &mut dyn GuestMemory, va: u64) -> String {
    let mut out = String::new();
    if va == 0 {
        return out;
    }
    for index in 0..256u64 {
        let unit = memory
            .read_bytes_at(va + index * 2, 2)
            .filter(|b| b.len() == 2)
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

/// The bytes of one of OTW's lock bytes (none for the program's, whose
/// object a 64-bit program may have above 4 GiB: not one of OTW's by its
/// low half, #1689).
fn lockbytes_data(ctx: &ApiContext, object: u64) -> Option<Store> {
    let object = u32::try_from(object).ok()?;
    ctx.shared.borrow().ext.find::<StorageState>()?.lockbytes.get(&object).map(|l| l.data.clone())
}

/// One of OTW's objects by the program's whole pointer: None for one above
/// 4 GiB (the program's own, whatever its low half).
fn own_object(whole: u64) -> Option<u32> {
    u32::try_from(whole).ok()
}

/// A call's arguments whole (#1689), as `x64::whole_args` gives them. A
/// method with a 64-bit value by value has it here as two halves but as
/// one argument of the program's: its arguments but the high halves are
/// the program's, one for one, and the high halves stay as they are.
fn whole_args(ctx: &ApiContext, name: &str, args: &[u32], count: usize) -> Vec<u64> {
    // The high halves' places (x64::split_args, one further on).
    let halves: &[usize] = match name {
        // Seek(this, move), SetSize(this, size), ReadAt/WriteAt(this,
        // offset, ...).
        "Stm_Seek" | "Stm_SetSize" | "Lkb_SetSize" | "Lkb_ReadAt" | "Lkb_WriteAt" => &[2],
        // CopyTo(this, dest, count, &read, &written).
        "Stm_CopyTo" => &[3],
        // LockRegion(this, offset, count, type).
        "Stm_LockRegion" | "Stm_UnlockRegion" | "Lkb_LockRegion" | "Lkb_UnlockRegion" => &[2, 4],
        _ => &[],
    };
    let theirs: Vec<u32> = args.iter().enumerate().filter(|(index, _)| !halves.contains(index)).map(|(_, &value)| value).collect();
    let mut whole = crate::win32::x64::whole_args(ctx, &theirs).into_iter();
    let mut w: Vec<u64> = args
        .iter()
        .enumerate()
        .map(|(index, &value)| if halves.contains(&index) { u64::from(value) } else { whole.next().unwrap_or(u64::from(value)) })
        .collect();
    w.resize(count.max(args.len()), 0);
    w
}

/// A DWORD written at the program's whole address (none at NULL).
fn put32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    if va != 0 {
        let _ = memory.write_bytes_at(va, &value.to_le_bytes());
    }
}

/// A (U)LARGE_INTEGER written at the program's whole address (none at
/// NULL).
fn put64(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if va != 0 {
        let _ = memory.write_bytes_at(va, &value.to_le_bytes());
    }
}

/// A pointer of the process's width written at the program's whole
/// address (none at NULL).
fn put_ptr(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if va != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, va, value);
    }
}

/// `len` bytes of the program's at its whole address.
fn bytes_at(memory: &mut dyn GuestMemory, va: u64, len: usize) -> Option<Vec<u8>> {
    memory.read_bytes_at(va, len).filter(|b| b.len() == len)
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
    // The program's names, buffers, structures, objects and out pointers
    // whole: a 64-bit program's may be above 4 GiB (#1689). `args` stay
    // for values and OTW's own objects (`this`).
    let w = whole_args(ctx, name, args, count);
    // (A pointer: 8 bytes in a 64-bit program.)
    let out_ptr = |memory: &mut dyn GuestMemory, va: u64, value: u32| put_ptr(memory, va, u64::from(value));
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
            if w[2] == 0 {
                return ok(E_INVALIDARG);
            }
            let Some(data) = on_hglobal(ctx, memory, args[0], args[1] != 0, GMEM_MOVEABLE | GMEM_NODISCARD) else {
                out_ptr(memory, w[2], 0);
                return ok(E_OUTOFMEMORY);
            };
            let object = object(ctx, memory, "Lkb_");
            if object == 0 {
                data.release(ctx);
                out_ptr(memory, w[2], 0);
                return ok(E_OUTOFMEMORY);
            }
            ctx.shared
                .borrow_mut()
                .ext
                .get_mut::<StorageState>()
                .lockbytes
                .insert(object, LockBytes { data, storage: None, refs: 1 });
            out_ptr(memory, w[2], object);
            ok(S_OK)
        }
        // StgCreateDocfileOnILockBytes(lockbytes, mode, reserved, &storage):
        // a new compound file in them, written at once (#674); the storage
        // holds them.
        "StgCreateDocfileOnILockBytes" => {
            if w[0] == 0 || w[3] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            // (The program's lock bytes kept whole, #1689.)
            let storage = new_root(ctx, memory, Node::default(), Medium::LockBytes(w[0]), args[1], true, "Root Entry");
            out_ptr(memory, w[3], storage);
            if storage == 0 {
                return ok(E_OUTOFMEMORY);
            }
            let root = ctx.shared.borrow().ext.get::<StorageState>().storages.get(&storage).map(|s| s.root.clone());
            let hr = root.map_or(S_OK, |root| save(ctx, memory, &root));
            if hr != S_OK {
                release_storage(ctx, memory, storage);
                out_ptr(memory, w[3], 0);
            }
            ok(hr)
        }
        // StgOpenStorageOnILockBytes(lockbytes, priority, mode, exclude,
        // reserved, &storage) and StgOpenStorage(name, ...): the compound
        // file in them, read (#674). STG_E_FILEALREADYEXISTS for what is
        // not one, as Windows answers.
        "StgOpenStorageOnILockBytes" | "StgOpenStorage" => {
            if w[0] == 0 || w[5] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            out_ptr(memory, w[5], 0);
            // (A file's root storage is named by its path, as on Windows.)
            let root_name = if name == "StgOpenStorage" { read_wide(memory, w[0]) } else { "Root Entry".to_owned() };
            let medium = if name == "StgOpenStorage" {
                Medium::File(wide_path(memory, w[0]))
            } else {
                sync_lockbytes(ctx, memory, w[0]);
                Medium::LockBytes(w[0])
            };
            let Some(bytes) = read_medium(ctx, memory, &medium) else {
                return ok(if name == "StgOpenStorage" { STG_E_FILENOTFOUND } else { STG_E_READFAULT });
            };
            let Some(node) = from_compound_file(bytes) else {
                return ok(STG_E_FILEALREADYEXISTS);
            };
            let writable = args[2] & (STGM_WRITE | STGM_READWRITE) != 0;
            let storage = new_root(ctx, memory, node, medium, args[2], writable, &root_name);
            out_ptr(memory, w[5], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // StgCreateDocfile(name, mode, reserved, &storage): a compound file
        // on disk, written at once (#674); with no name, scratch space in
        // memory (Windows makes a temporary file).
        "StgCreateDocfile" => {
            if w[3] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            out_ptr(memory, w[3], 0);
            let medium = if w[0] == 0 {
                Medium::Memory
            } else {
                let path = wide_path(memory, w[0]);
                let exists = crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.is_file());
                if exists && args[1] & STGM_CREATE == 0 {
                    return ok(STG_E_FILEALREADYEXISTS);
                }
                Medium::File(path)
            };
            let root_name = if w[0] == 0 { "Root Entry".to_owned() } else { read_wide(memory, w[0]) };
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
            out_ptr(memory, w[3], storage);
            ok(S_OK)
        }
        // StgSetTimes(name, &creation, &access, &modification): as ole32
        // does it, the compound file opened to write (READWRITE,
        // SHARE_DENY_WRITE) and its root's SetElementTimes(NULL): the
        // file's own times, which Stat and GetFileTime give (#738).
        "StgSetTimes" => {
            // (Its own calls given the program's pointers whole, #1689.)
            fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, wide: &[u64]) -> u32 {
                let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
                crate::win32::x64::with_whole(ctx, wide, || dispatch(ctx, memory, name, &narrow, narrow.len())).map_or(E_OUTOFMEMORY, |o| o.value)
            }
            let hr = with_scratch(ctx, 8, |slot| {
                let hr = own(ctx, memory, "StgOpenStorage", &[w[0], 0, u64::from(STGM_READWRITE | STGM_SHARE_DENY_WRITE), 0, 0, u64::from(slot)]);
                if hr != S_OK {
                    return hr;
                }
                let storage = memory.read_ptr(slot).unwrap_or(0);
                let hr = own(ctx, memory, "Stg_SetElementTimes", &[storage, 0, w[1], w[2], w[3]]);
                own(ctx, memory, "Stg_Release", &[storage]);
                hr
            });
            ok(hr.unwrap_or(E_OUTOFMEMORY))
        }
        // StgIsStorageILockBytes(lockbytes), StgIsStorageFile(name): S_OK
        // if they hold a compound file, else S_FALSE.
        "StgIsStorageILockBytes" | "StgIsStorageFile" => {
            let bytes = if name == "StgIsStorageFile" {
                let path = wide_path(memory, w[0]);
                match crate::win32::crt::host_path_in(ctx, &path).map(std::fs::read) {
                    Some(Ok(bytes)) => bytes,
                    _ => return ok(STG_E_FILENOTFOUND),
                }
            } else {
                sync_lockbytes(ctx, memory, w[0]);
                read_lockbytes(ctx, memory, w[0]).unwrap_or_default()
            };
            ok(if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) { S_OK } else { S_FALSE })
        }
        // CreateStreamOnHGlobal(hGlobal, fDeleteOnRelease, &stream): the
        // stream lives in the HGLOBAL, as ole32's hglobalstream: reads and
        // writes go to it, growing GlobalReAllocs it, the last Release
        // frees it if asked (#672).
        "CreateStreamOnHGlobal" => {
            if w[2] == 0 {
                return ok(E_INVALIDARG);
            }
            let Some(data) = on_hglobal(ctx, memory, args[0], args[1] != 0, GMEM_MOVEABLE | GMEM_NODISCARD | GMEM_SHARE) else {
                out_ptr(memory, w[2], 0);
                return ok(E_OUTOFMEMORY);
            };
            let stream = new_stream(ctx, memory, data.clone(), "", None, None, 0);
            if stream == 0 {
                data.release(ctx);
            }
            out_ptr(memory, w[2], stream);
            ok(if stream == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // GetHGlobalFromStream(stream, &hglobal), GetHGlobalFromILockBytes:
        // the HGLOBAL it lives in, the same handle each time (no copy);
        // E_INVALIDARG for one that is in none (a storage's stream).
        "GetHGlobalFromStream" | "GetHGlobalFromILockBytes" => {
            // (A storage open on them in direct mode: its document in
            // them first, #674.)
            if name == "GetHGlobalFromILockBytes" {
                sync_lockbytes(ctx, memory, w[0]);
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
            if w[1] == 0 {
                return ok(E_INVALIDARG);
            }
            out_ptr(memory, w[1], handle.unwrap_or(0));
            ok(if handle.is_some_and(|handle| handle != 0) { S_OK } else { E_INVALIDARG })
        }
        "WriteClassStg" | "ReadClassStg" => {
            let Some(node) = storage_node(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if name == "WriteClassStg" {
                if let Some(clsid) = bytes_at(memory, w[1], 16) {
                    node.borrow_mut().clsid.copy_from_slice(&clsid);
                }
            } else {
                let clsid = node.borrow().clsid;
                let _ = memory.write_bytes_at(w[1], &clsid);
            }
            ok(S_OK)
        }
        "WriteClassStm" | "ReadClassStm" => {
            let Some((data, pos)) = own_stream(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if name == "WriteClassStm" {
                let clsid = bytes_at(memory, w[1], 16).unwrap_or_else(|| vec![0; 16]);
                if !data.write(ctx, memory, pos, &clsid) {
                    return ok(STG_E_MEDIUMFULL);
                }
            } else {
                let clsid = data.read(ctx, memory, pos, 16);
                if clsid.len() < 16 {
                    return ok(0x8003_001E); // STG_E_READFAULT
                }
                let _ = memory.write_bytes_at(w[1], &clsid);
            }
            set_stream_pos(ctx, args[0], pos + 16);
            ok(S_OK)
        }
        "WriteFmtUserTypeStg" => ok(S_OK),
        // ReadFmtUserTypeStg(storage, &clipformat, &userType): no format
        // (a CLIPFORMAT, as was written) and a NULL string pointer.
        "ReadFmtUserTypeStg" => {
            put32(memory, w[1], 0);
            put_ptr(memory, w[2], 0);
            ok(S_OK)
        }

        // ── ILockBytes ──
        // (Any interface: the object itself, counted as AddRef counts it.)
        "Lkb_QueryInterface" | "Stg_QueryInterface" | "Stm_QueryInterface" | "Sen_QueryInterface" => {
            put_ptr(memory, w[2], u64::from(args[0]));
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
                sync_lockbytes(ctx, memory, w[0]);
            }
            let Some(data) = lockbytes_data(ctx, w[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let done = if name == "Lkb_ReadAt" {
                let chunk = data.read(ctx, memory, offset, args[4] as usize);
                let _ = memory.write_bytes_at(w[3], &chunk);
                chunk.len()
            } else {
                let chunk = bytes_at(memory, w[3], args[4] as usize).unwrap_or_default();
                if !data.write(ctx, memory, offset, &chunk) {
                    put32(memory, w[5], 0);
                    return ok(STG_E_MEDIUMFULL);
                }
                chunk.len()
            };
            put32(memory, w[5], done as u32);
            ok(S_OK)
        }
        "Lkb_Flush" | "Lkb_LockRegion" | "Lkb_UnlockRegion" => ok(S_OK),
        "Lkb_SetSize" => {
            if let Some(data) = lockbytes_data(ctx, w[0]) {
                if !data.set_size(ctx, memory, Some(u64::from(args[1]) | u64::from(args[2]) << 32)) {
                    return ok(STG_E_MEDIUMFULL);
                }
            }
            ok(S_OK)
        }
        "Lkb_Stat" => {
            sync_lockbytes(ctx, memory, w[0]);
            let size = lockbytes_data(ctx, w[0]).map_or(0, |data| data.len());
            write_stat(ctx, memory, w[1], &Stat { name: Some(String::new()), kind: STGTY_LOCKBYTES, size: size as u64, ..Stat::default() }, args[2]);
            ok(S_OK)
        }

        // ── IStorage ──
        // CreateStream(this, name, mode, 0, 0, &stream), OpenStream(this,
        // name, 0, mode, 0, &stream): names as Windows compares them
        // (#684); a stream made with STGM_CREATE takes the place of what
        // has its name (a storage too).
        "Stg_CreateStream" | "Stg_OpenStream" => {
            let element = read_wide(memory, w[1]);
            let create = name == "Stg_CreateStream";
            let mode = if create { args[2] } else { args[3] };
            out_ptr(memory, w[5], 0);
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            if create && (w[3] != 0 || w[4] != 0) {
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
            out_ptr(memory, w[5], stream);
            ok(if stream == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // CreateStorage(this, name, mode, 0, 0, &storage), OpenStorage(this,
        // name, 0, mode, 0, 0, &storage). A storage made is stamped now.
        "Stg_CreateStorage" | "Stg_OpenStorage" => {
            let element = read_wide(memory, w[1]);
            let create = name == "Stg_CreateStorage";
            let out_index = if create { 5 } else { 6 };
            let mode = if create { args[2] } else { args[3] };
            out_ptr(memory, w[out_index], 0);
            let Some((node, root, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            // (OpenStorage's SNB to leave out: none, as documented.)
            if !create && w[4] != 0 {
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
            out_ptr(memory, w[out_index], storage);
            ok(if storage == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        // CopyTo(this, ciidExclude, rgiidExclude, snbExclude, dest): this
        // storage's elements into another, as ole32 copies (merging
        // storages of one name): one of OTW's directly, the program's own
        // through its methods (#687); STG_E_ACCESSDENIED into itself or a
        // storage inside it, unless the SNB leaves that one out.
        "Stg_CopyTo" => {
            if w[4] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let Some((from, _, _)) = storage_parts(ctx, args[0]) else {
                return ok(STG_E_INVALIDFUNCTION);
            };
            let mut exclude = Exclude::default();
            for i in 0..u64::from(args[1].min(64)) {
                let iid = bytes_at(memory, w[2] + i * 16, 16).unwrap_or_default();
                exclude.storages |= iid == IID_ISTORAGE;
                exclude.streams |= iid == IID_ISTREAM;
            }
            if w[3] != 0 {
                // (An SNB: pointers of the process's width, each whole.)
                let step = u64::from(memory.ptr_size());
                for i in 0..256 {
                    let name = crate::win32::nt6::typeinfo::read_ptr(memory, w[3] + i * step);
                    if name == 0 {
                        break;
                    }
                    exclude.names.push(read_wide(memory, name));
                }
            }
            // (A destination above 4 GiB is the program's, whatever its
            // low half.)
            let Some((to, to_root, _)) = own_object(w[4]).and_then(|dest| storage_parts(ctx, dest)) else {
                // The program's: what it holds now, copied through its
                // methods (which may call back into this storage).
                let snapshot = deep_copy(&from.borrow());
                return ok(copy_to_theirs(ctx, memory, &snapshot, w[4], &exclude, true));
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
            if w[1] == 0 || w[3] == 0 {
                return ok(STG_E_INVALIDNAME);
            }
            if w[2] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let (element, new_name) = (read_wide(memory, w[1]), read_wide(memory, w[3]));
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
            let Some((to, to_root, _)) = own_object(w[2]).and_then(|dest| storage_parts(ctx, dest)) else {
                // The program's storage: the name is its to judge.
                if flags == STGMOVE_MOVE && from_root.borrow().read_only() {
                    return ok(STG_E_ACCESSDENIED);
                }
                let snapshot = match &source {
                    Element::Stream(data) => Element::Stream(Rc::new(RefCell::new(data.borrow().clone()))),
                    Element::Storage(child) => Element::Storage(Rc::new(RefCell::new(deep_copy(&child.borrow())))),
                };
                let hr = move_to_theirs(ctx, memory, &snapshot, w[2], &new_name, flags);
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
            if w[4] == 0 {
                return ok(E_INVALIDARG);
            }
            out_ptr(memory, w[4], 0);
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
            out_ptr(memory, w[4], enumerator);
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
            // (FILETIMEs at the program's whole addresses, #1689.)
            let time = |memory: &mut dyn GuestMemory, va: u64| (va != 0).then(|| bytes_at(memory, va, 8)).flatten().map(|b| u64::from_le_bytes(b.try_into().unwrap()));
            if let (0, true, Medium::File(path)) = (w[1], is_root, medium) {
                let times = [time(memory, w[2]), time(memory, w[3]), time(memory, w[4])];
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
            let target = if w[1] == 0 {
                Some(node)
            } else {
                let element = read_wide(memory, w[1]);
                match node.borrow().get(&element) {
                    None => return ok(STG_E_FILENOTFOUND),
                    Some((_, Element::Storage(child))) => Some(child),
                    Some((_, Element::Stream(_))) => None,
                }
            };
            let (ctime, mtime) = (time(memory, w[2]), time(memory, w[4]));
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
            if w[1] == 0 {
                return ok(STG_E_INVALIDPOINTER);
            }
            let element = read_wide(memory, w[1]);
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
            let (from, to) = (read_wide(memory, w[1]), read_wide(memory, w[2]));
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
            let clsid = bytes_at(memory, w[1], 16).unwrap_or_else(|| vec![0; 16]);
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
            if w[1] == 0 {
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
            write_stat(ctx, memory, w[1], &stat, args[2]);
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
            let (count, stats, fetched) = (args[1], w[2], w[3]);
            if stats == 0 || (count != 1 && fetched == 0) {
                return ok(E_INVALIDARG);
            }
            let size = stat_size(memory);
            let mut done = 0;
            while done < count {
                let at = stats + u64::from(done) * u64::from(size);
                let Some((name, element)) = enumerate(ctx, args[0]) else {
                    let _ = memory.write_bytes_at(at, &vec![0; size as usize]);
                    break;
                };
                write_stat(ctx, memory, at, &Stat::of_element(&name, &element), 0);
                done += 1;
            }
            put32(memory, fetched, done);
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
            if w[1] == 0 {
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
            out_ptr(memory, w[1], clone);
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
                let _ = memory.write_bytes_at(w[1], &chunk);
                chunk.len()
            } else {
                let chunk = bytes_at(memory, w[1], args[2] as usize).unwrap_or_default();
                if !data.write(ctx, memory, pos, &chunk) {
                    put32(memory, w[3], 0);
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
            put32(memory, w[3], done as u32);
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
            // (The new position's ULARGE_INTEGER at its whole address.)
            put64(memory, w[4], next);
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
            // (The destination called through its whole vtable, #1689.)
            crate::win32::clipboard::com_call(memory, w[1], 4, &[scratch, chunk.len() as u32, 0]);
            ctx.shared.borrow_mut().heap.free(scratch);
            // (pcbRead and pcbWritten: ULARGE_INTEGERs, whole.)
            for index in [4usize, 5] {
                put64(memory, w[index], chunk.len() as u64);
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
            write_stat(ctx, memory, w[1], &Stat { name: Some(element), kind: STGTY_STREAM, size: size as u64, ..Stat::default() }, args[2]);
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
            out_ptr(memory, w[1], clone);
            ok(if clone == 0 { E_OUTOFMEMORY } else { S_OK })
        }
        _ => None,
    }
}
