//! The bytes of a stream or of lock bytes: OTW's own, or the program's HGLOBAL (#672).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Make a stream's or lock bytes' memory `len` bytes long (zeros after
/// what it holds), if OTW can: a size or position the program gives may
/// be anything, and what does not fit is STG_E_MEDIUMFULL, as on Windows
/// when its HGLOBAL cannot grow (#348).
pub(super) fn grow(data: &mut Vec<u8>, len: Option<usize>) -> bool {
    let Some(len) = len else { return false };
    if len > data.len() && crate::kernel::sized::reserve(data, len - data.len()).is_none() {
        return false;
    }
    data.resize(len, 0);
    true
}

pub(super) const STGM_CREATE: u32 = 0x1000;

pub type Buffer = Rc<RefCell<Vec<u8>>>;

pub(super) const E_INVALIDARG: u32 = 0x8007_0057;
pub(super) const GMEM_MOVEABLE: u32 = 0x2;
pub(super) const GMEM_NODISCARD: u32 = 0x20;
pub(super) const GMEM_SHARE: u32 = 0x2000;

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
    pub(super) fn on_global(handle: u32, size: u32, delete_on_release: bool) -> Self {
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
    pub(super) fn release(self, ctx: &ApiContext) {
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
