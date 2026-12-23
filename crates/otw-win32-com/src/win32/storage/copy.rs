//! CopyTo and MoveElementTo: into one of OTW's storages, or into a program's own IStorage through its methods (#687).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A copy of a tree: new bytes, new trees.
pub(super) fn deep_copy(from: &Node) -> Node {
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
pub(super) struct Exclude {
    pub(super) storages: bool,
    pub(super) streams: bool,
    pub(super) names: Vec<String>,
}

/// `from` copied into `to` as IStorage::CopyTo copies (ole32's
/// CopyStorageEntryTo): its CLSID and state bits; each stream in place of
/// what `to` holds of its name; each storage into the one of its name,
/// made (now) if there is none, merged if there is. `from` is a copy of
/// its own, so `to` may be inside the tree it came from.
/// STG_E_FILENOTFOUND where a storage meets a stream of its name. A
/// storage something is copied into is changed now (#687).
pub(super) fn merge_into(from: &Node, to: &mut Node, exclude: &Exclude, top: bool) -> Result<(), u32> {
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
pub(super) const STGM_SHARE_EXCLUSIVE: u32 = 0x10;
pub(super) const STGM_FAILIFTHERE: u32 = 0;
/// How much of a stream goes to the destination's Write at a time.
const COPY_CHUNK: usize = 0x1000;

/// One of the program's methods called with `name` as a wide string and
/// a pointer for what it makes: (its HRESULT, what it made). The
/// program's objects whole: a 64-bit program's may be above 4 GiB, and
/// so may what it makes (#1689).
fn call_making(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, name: &str, args: impl Fn(u32, u32) -> Vec<u32>) -> (u32, u64) {
    let wide: Vec<u8> = name.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
    with_scratch(ctx, wide.len() as u32 + 16, |scratch| {
        let (text, made) = (scratch + 8, scratch);
        let _ = memory.write_bytes(text, &wide);
        let _ = memory.write_ptr(made, 0);
        let hr = crate::win32::clipboard::com_call(memory, object, slot, &args(text, made)).unwrap_or(STG_E_INVALIDFUNCTION);
        (hr, memory.read_ptr(made).unwrap_or(0))
    })
    .unwrap_or((E_OUTOFMEMORY, 0))
}

/// The program's IStorage::CreateStream(name, mode, 0, 0, &stream).
fn their_create_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, name: &str, mode: u32) -> (u32, u64) {
    call_making(ctx, memory, storage, STG_CREATESTREAM, name, |text, made| vec![text, mode, 0, 0, made])
}

/// The program's IStorage::CreateStorage(name, mode, 0, 0, &storage).
fn their_create_storage(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, name: &str, mode: u32) -> (u32, u64) {
    call_making(ctx, memory, storage, STG_CREATESTORAGE, name, |text, made| vec![text, mode, 0, 0, made])
}

/// `bytes` written to the program's stream through its Write, a chunk at
/// a time: S_OK, its failure, or STG_E_MEDIUMFULL if it took fewer.
fn write_their_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> u32 {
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
pub(super) fn copy_to_theirs(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: &Node, dest: u64, exclude: &Exclude, top: bool) -> u32 {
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
pub(super) fn move_to_theirs(ctx: &ApiContext, memory: &mut dyn GuestMemory, element: &Element, dest: u64, name: &str, flags: u32) -> u32 {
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
