//! A root storage's compound file in lock bytes or in a file: read from there and saved back (#674).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) fn large(memory: &dyn GuestMemory, value: u64) -> Vec<u32> {
    if memory.ptr_size() == 8 {
        // (OTW's guest addresses and the sizes here fit in 32 bits.)
        vec![value as u32]
    } else {
        vec![value as u32, (value >> 32) as u32]
    }
}

/// A block of OTW's heap for a call into the program, freed after `f`.
pub(super) fn with_scratch<T>(ctx: &ApiContext, size: u32, f: impl FnOnce(u32) -> T) -> Option<T> {
    let scratch = ctx.shared.borrow_mut().heap.alloc(size.max(16))?;
    let result = f(scratch);
    ctx.shared.borrow_mut().heap.free(scratch);
    Some(result)
}

/// What lock bytes hold: OTW's own, or the program's read through its
/// Stat and ReadAt (called at its whole address, #1689). None if they
/// cannot be read.
pub(super) fn read_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u64) -> Option<Vec<u8>> {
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
fn write_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u64, bytes: &[u8]) -> u32 {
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

/// A program's path from its wide string (UTF-8, whole: #706) at its
/// whole address (#1689).
pub(super) fn wide_path(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let units: Vec<u16> = match u32::try_from(va) {
        Ok(low) => crate::win32::unicode::read_wstr(memory, low),
        Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, va).encode_utf16().collect(),
    };
    crate::win32::crt::wide_path(&units)
}

/// What a root storage's medium holds: None for nothing (no file, no
/// memory medium) or what cannot be read.
pub(super) fn read_medium(ctx: &ApiContext, memory: &mut dyn GuestMemory, medium: &Medium) -> Option<Vec<u8>> {
    match medium {
        Medium::Memory => None,
        Medium::LockBytes(lockbytes) => read_lockbytes(ctx, memory, *lockbytes),
        Medium::File(path) => std::fs::read(crate::win32::crt::host_path_in(ctx, path)?).ok(),
    }
}

/// A root storage written to its medium as a compound file: S_OK, or why
/// not. One opened only to read is not written.
pub(super) fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, root: &Rc<RefCell<Root>>) -> u32 {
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
pub(super) fn sync_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u64) {
    // (Only OTW's own have a storage of OTW's on them to write first.)
    let Some(lockbytes) = own_object(lockbytes) else { return };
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
pub(super) fn hold_lockbytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, lockbytes: u64, hold: bool) {
    if let Some(own) = own_object(lockbytes).filter(|_| lockbytes_data(ctx, lockbytes).is_some()) {
        if hold {
            add_ref(ctx, own, 1);
        } else {
            release_object(ctx, own, false);
        }
    } else {
        let _ = crate::win32::clipboard::com_call(memory, lockbytes, if hold { LKB_ADDREF } else { LKB_RELEASE }, &[]);
    }
}
