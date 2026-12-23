//! Storages and streams made and released, and OTW's own streams as the other COM objects read them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A Release of a stream (`stream`) or lock bytes: their references now;
/// at none they are gone, and their HGLOBAL with them if it was the last
/// on it and asked to be (#672).
pub(super) fn release_object(ctx: &ApiContext, object: u32, stream: bool) -> u32 {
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
pub(super) fn release_storage(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u32) -> u32 {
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
            // (OTW's own by their address; the program's, whole, are not.)
            if let Some(own) = own_object(lockbytes) {
                if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().lockbytes.get_mut(&own) {
                    entry.storage = None;
                }
            }
            hold_lockbytes(ctx, memory, lockbytes, false);
        }
    }
    0
}

/// A new root storage on `medium` over `node`, its object (0 for no
/// memory), holding lock bytes it is on.
pub(super) fn new_root(ctx: &ApiContext, memory: &mut dyn GuestMemory, node: Node, medium: Medium, mode: u32, writable: bool, name: &str) -> u32 {
    let node = Rc::new(RefCell::new(node));
    let root = Rc::new(RefCell::new(Root { node: node.clone(), medium: medium.clone(), transacted: mode & STGM_TRANSACTED != 0, writable, reverted: false, file_times: [None; 3] }));
    let storage = new_storage(ctx, memory, node, name, root.clone(), true, mode, 0);
    if storage != 0 {
        if let Medium::LockBytes(lockbytes) = medium {
            hold_lockbytes(ctx, memory, lockbytes, true);
            if let Some(own) = own_object(lockbytes) {
                if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<StorageState>().lockbytes.get_mut(&own) {
                    entry.storage = Some(Rc::downgrade(&root));
                }
            }
        }
    }
    storage
}

pub(super) fn new_stream(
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
pub(super) fn own_stream(ctx: &ApiContext, stream: u32) -> Option<(Store, u64)> {
    let shared = ctx.shared.borrow();
    let object = shared.ext.find::<StorageState>()?.streams.get(&stream)?;
    Some((object.data.clone(), object.pos))
}

/// Move one of OTW's own streams on to `pos`.
pub(super) fn set_stream_pos(ctx: &ApiContext, stream: u32, pos: u64) {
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
