//! SHCreateStreamOnFileA, SHCreateStreamOnFileW and SHCreateStreamOnFileEx
//! (SHLWAPI): an IStream on a file, which stays open as long as the stream
//! lives (#2264). Measured (`shl2264.c`, testdata/shl2264-stream-windows.txt):
//!
//! - The two plain ones take an access, a share and STGM_CREATE, nothing
//!   else (E_INVALIDARG); with STGM_CREATE the file is opened to read and
//!   write and shared so, whatever the mode says. The Ex one takes any mode,
//!   makes a file with `fCreate` or STGM_CREATE, and with STGM_TRANSACTED
//!   keeps what is written until Commit.
//! - Read gives S_FALSE when it is short; Write on a stream to read is
//!   STG_E_ACCESSDENIED; Clone and Revert are E_NOTIMPL. Stat's name is the
//!   file's without its folder, its mode the one given.
//!
//! Not as Windows: what is written goes to the file at once (Windows keeps
//! up to 4 KiB until the next Seek, Stat, Commit or Release), and a region
//! locked is locked for nobody (its S_OK is all that was measured).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::unicode;

const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
/// HRESULT_FROM_WIN32(ERROR_NEGATIVE_SEEK).
const NEGATIVE_SEEK: u32 = 0x8007_0083;
const FROM_WIN32: u32 = 0x8007_0000;

/// STGM_READ, WRITE and READWRITE (and 3, which is both too); the share
/// bits.
const ACCESS: u32 = 0x3;
const SHARE: u32 = 0x70;

const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const FILE_SHARE_READ: u64 = 1;
const FILE_SHARE_WRITE: u64 = 2;
const CREATE_NEW: u64 = 1;
const CREATE_ALWAYS: u64 = 2;
const OPEN_EXISTING: u64 = 3;

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_ISEQUENTIALSTREAM: [u8; 16] = [0x30, 0x3A, 0x73, 0x0C, 0x1C, 0x2A, 0xCE, 0x11, 0xAD, 0xE5, 0x00, 0xAA, 0x00, 0x44, 0x77, 0x3D];

/// How much of a file CopyTo hands on at a time.
const COPY_CHUNK: u64 = 0x1_0000;

/// A stream on a file.
#[derive(Debug, Clone)]
pub struct FileStream {
    /// The process's handle to the file, the stream's own.
    handle: u32,
    /// The mode it was made with (Stat's grfMode).
    mode: u32,
    /// The file's name without its folder.
    name: String,
    pos: u64,
    refs: u32,
    /// STGM_TRANSACTED: what the file will be at Commit, once something was
    /// written.
    pending: Option<Rc<RefCell<Vec<u8>>>>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SHCreateStreamOnFileA" | "SHCreateStreamOnFileW" => 3,
        "SHCreateStreamOnFileEx" => 6,
        _ => return None,
    })
}

/// One of KERNEL32's functions, its arguments whole.
fn k32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    let narrow: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
    let import = ImportName::ByName(name.into());
    crate::win32::x64::as_call(ctx, args, || crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &narrow, 0)).map_or(0, |outcome| outcome.value)
}

/// Why the last function of KERNEL32's failed, as an HRESULT.
fn last_error(ctx: &ApiContext) -> u32 {
    FROM_WIN32 | (ctx.shared.borrow().last_error & 0xFFFF)
}

/// What CreateFile is asked for: access, share and disposition.
fn opening(mode: u32, create_new: bool, ex: bool) -> [u64; 3] {
    let create = mode & STGM_CREATE != 0;
    let disposition = if create { CREATE_ALWAYS } else if create_new { CREATE_NEW } else { OPEN_EXISTING };
    let both = FILE_SHARE_READ | FILE_SHARE_WRITE;
    if create && !ex {
        return [GENERIC_READ | GENERIC_WRITE, both, disposition];
    }
    let access = match mode & ACCESS {
        0 => GENERIC_READ,
        STGM_WRITE => GENERIC_WRITE,
        _ => GENERIC_READ | GENERIC_WRITE,
    };
    let share = match mode & SHARE {
        0x10 => 0,
        0x20 => FILE_SHARE_READ,
        0x30 => FILE_SHARE_WRITE,
        _ => both,
    };
    [access, share, disposition]
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let ex = name == "SHCreateStreamOnFileEx";
    // (file, mode, &stream); (file, mode, attributes, create, template, &stream)
    let (file, mode, out) = (a[0], a[1] as u32, a[if ex { 5 } else { 2 }]);
    if out == 0 {
        return Some(E_INVALIDARG.into());
    }
    if !ex {
        put_ptr(memory, out, 0);
    }
    let ansi = name.ends_with('A');
    let refused = !ex && mode & !(ACCESS | SHARE | STGM_CREATE) != 0;
    if refused || (file == 0 && !ansi) {
        return Some(E_INVALIDARG.into());
    }
    let path = match file {
        0 => Vec::new(),
        _ if ansi => unicode::cp_to_wide(unicode::ACP, &crate::kernel::memory::read_long_cstr_at(memory, file)),
        _ => unicode::read_wstr_at(memory, file),
    };
    let made = open(ctx, memory, &path, mode, if ex { (a[2] as u32, a[3] as u32 != 0) } else { (0, false) }, ex);
    put_ptr(memory, out, made.unwrap_or(0).into());
    Some(made.err().unwrap_or(S_OK).into())
}

/// A stream on the file at `path`: its object, or why there is none.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16], mode: u32, (attributes, create_new): (u32, bool), ex: bool) -> Result<u32, u32> {
    const ERROR_PATH_NOT_FOUND: u32 = 3;
    const INVALID_HANDLE: u32 = u32::MAX;
    if path.is_empty() {
        return Err(FROM_WIN32 | ERROR_PATH_NOT_FOUND);
    }
    let [access, share, disposition] = opening(mode, create_new, ex);
    let handle = with_scratch(ctx, 2 * path.len() as u32 + 2, |text| {
        unicode::write_wide(memory, text, path, true);
        k32(ctx, memory, "CreateFileW", &[text.into(), access, share, 0, disposition, attributes.into(), 0])
    })
    .ok_or(E_OUTOFMEMORY)?;
    if handle == INVALID_HANDLE {
        return Err(last_error(ctx));
    }
    let object = object(ctx, memory, "Fst_");
    if object == 0 {
        k32(ctx, memory, "CloseHandle", &[handle.into()]);
        return Err(E_OUTOFMEMORY);
    }
    let folder = path.iter().rposition(|&unit| matches!(u8::try_from(unit), Ok(b'\\' | b'/' | b':'))).map_or(0, |at| at + 1);
    let stream = FileStream { handle, mode, name: String::from_utf16_lossy(&path[folder..]), pos: 0, refs: 1, pending: None };
    ctx.shared.borrow_mut().ext.get_mut::<StorageState>().files.insert(object, stream);
    Ok(object)
}

/// The stream `object` is, if it is one on a file.
pub(super) fn file_stream(ctx: &ApiContext, object: u32) -> Option<FileStream> {
    ctx.shared.borrow().ext.find::<StorageState>()?.files.get(&object).cloned()
}

fn change<R>(ctx: &ApiContext, object: u32, f: impl FnOnce(&mut FileStream) -> R) -> Option<R> {
    ctx.shared.borrow_mut().ext.get_mut::<StorageState>().files.get_mut(&object).map(f)
}

impl FileStream {
    fn writable(&self) -> bool {
        self.mode & ACCESS != 0
    }

    fn readable(&self) -> bool {
        self.mode & ACCESS != STGM_WRITE
    }

    /// The file's pointer moved to `pos`.
    fn move_to(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pos: u64) -> Result<(), u32> {
        let done = k32(ctx, memory, "SetFilePointerEx", &[self.handle.into(), pos & 0xFFFF_FFFF, pos >> 32, 0, 0]);
        if done == 0 { Err(last_error(ctx)) } else { Ok(()) }
    }

    fn size(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Result<u64, u32> {
        if let Some(pending) = &self.pending {
            return Ok(pending.borrow().len() as u64);
        }
        with_scratch(ctx, 8, |size| match k32(ctx, memory, "GetFileSizeEx", &[self.handle.into(), size.into()]) {
            0 => Err(last_error(ctx)),
            _ => memory.read_bytes(size, 8).and_then(|bytes| bytes.try_into().ok()).map(u64::from_le_bytes).ok_or(STG_E_READFAULT),
        })
        .unwrap_or(Err(E_OUTOFMEMORY))
    }

    /// `count` bytes from `pos` on into the program's memory at `to`: how
    /// many there were.
    fn read(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pos: u64, to: u64, count: u32) -> Result<u32, u32> {
        if count == 0 {
            return Ok(0);
        }
        if let Some(pending) = &self.pending {
            let pending = pending.borrow();
            let from = usize::try_from(pos).map_or(pending.len(), |pos| pos.min(pending.len()));
            let bytes = &pending[from..pending.len().min(from.saturating_add(count as usize))];
            return memory.write_bytes_at(to, bytes).map(|()| bytes.len() as u32).ok_or(STG_E_INVALIDPOINTER);
        }
        self.move_to(ctx, memory, pos)?;
        self.moved(ctx, memory, "ReadFile", to, count)
    }

    /// `count` bytes of the program's memory at `from` written to the file
    /// at `pos`.
    fn write(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pos: u64, from: u64, count: u32) -> Result<u32, u32> {
        if count == 0 {
            return Ok(0);
        }
        if let Some(pending) = &self.pending {
            let bytes = bytes_at(memory, from, count as usize).ok_or(STG_E_INVALIDPOINTER)?;
            let start = usize::try_from(pos).map_err(|_| STG_E_MEDIUMFULL)?;
            let end = start.checked_add(bytes.len()).ok_or(STG_E_MEDIUMFULL)?;
            let mut pending = pending.borrow_mut();
            if end > pending.len() {
                resize(&mut pending, end)?;
            }
            pending[start..end].copy_from_slice(&bytes);
            return Ok(count);
        }
        self.move_to(ctx, memory, pos)?;
        self.moved(ctx, memory, "WriteFile", from, count)
    }

    /// ReadFile or WriteFile where the file's pointer is.
    fn moved(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, function: &str, buffer: u64, count: u32) -> Result<u32, u32> {
        with_scratch(ctx, 4, |done| {
            let _ = memory.write_u32(done, 0);
            match k32(ctx, memory, function, &[self.handle.into(), buffer, count.into(), done.into(), 0]) {
                0 => Err(last_error(ctx)),
                _ => Ok(memory.read_u32(done).unwrap_or(0)),
            }
        })
        .unwrap_or(Err(E_OUTOFMEMORY))
    }

    fn set_size(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> Result<(), u32> {
        if let Some(pending) = &self.pending {
            return resize(&mut pending.borrow_mut(), usize::try_from(size).map_err(|_| STG_E_MEDIUMFULL)?);
        }
        self.move_to(ctx, memory, size)?;
        if k32(ctx, memory, "SetEndOfFile", &[self.handle.into()]) == 0 { Err(last_error(ctx)) } else { Ok(()) }
    }

    /// The file made what was written to the stream (Commit).
    fn commit(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Result<(), u32> {
        let Some(pending) = &self.pending else { return Ok(()) };
        let direct = FileStream { pending: None, ..self.clone() };
        let bytes = pending.borrow();
        direct.set_size(ctx, memory, bytes.len() as u64)?;
        for (index, chunk) in bytes.chunks(COPY_CHUNK as usize).enumerate() {
            let written = with_scratch(ctx, chunk.len() as u32, |buffer| {
                let _ = memory.write_bytes(buffer, chunk);
                direct.write(ctx, memory, index as u64 * COPY_CHUNK, buffer.into(), chunk.len() as u32)
            });
            if written.unwrap_or(Err(E_OUTOFMEMORY))? as usize != chunk.len() {
                return Err(STG_E_WRITEFAULT);
            }
        }
        Ok(())
    }
}

/// `bytes` made `size` long, zeros after what there was.
fn resize(bytes: &mut Vec<u8>, size: usize) -> Result<(), u32> {
    bytes.try_reserve(size.saturating_sub(bytes.len())).map_err(|_| STG_E_MEDIUMFULL)?;
    bytes.resize(size, 0);
    Ok(())
}

/// The stream to write to: a transacted one with its file's bytes in memory
/// from now on.
fn to_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, stream: FileStream) -> Result<FileStream, u32> {
    if stream.mode & STGM_TRANSACTED == 0 || stream.pending.is_some() {
        return Ok(stream);
    }
    let size = stream.size(ctx, memory)?;
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < size {
        let part = (size - bytes.len() as u64).min(COPY_CHUNK) as u32;
        let read = with_scratch(ctx, part, |buffer| {
            let count = stream.read(ctx, memory, bytes.len() as u64, buffer.into(), part)?;
            memory.read_bytes(buffer, count as usize).ok_or(STG_E_READFAULT)
        });
        let read = read.unwrap_or(Err(E_OUTOFMEMORY))?;
        if read.is_empty() {
            break;
        }
        bytes.extend(read);
    }
    let pending = Some(Rc::new(RefCell::new(bytes)));
    change(ctx, object, |stream| stream.pending = pending.clone());
    Ok(FileStream { pending, ..stream })
}

/// The file's times: created, last read and last written.
fn times(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> [u64; 3] {
    with_scratch(ctx, 24, |at| {
        let _ = memory.write_bytes(at, &[0; 24]);
        k32(ctx, memory, "GetFileTime", &[handle.into(), at.into(), (at + 8).into(), (at + 16).into()]);
        let bytes = memory.read_bytes(at, 24).unwrap_or_else(|| vec![0; 24]);
        [0, 8, 16].map(|field| u64::from_le_bytes(bytes[field..field + 8].try_into().unwrap()))
    })
    .unwrap_or_default()
}

/// The methods (`w`: the arguments whole, a 64-bit value by value as its two
/// halves).
pub(super) fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, w: &[u64]) -> u32 {
    let Some(this) = own_object(w[0]) else { return STG_E_INVALIDFUNCTION };
    let Some(stream) = file_stream(ctx, this) else { return STG_E_INVALIDFUNCTION };
    done(match name {
        "Fst_QueryInterface" => {
            if w[2] == 0 {
                return E_POINTER;
            }
            let iid = bytes_at(memory, w[1], 16).unwrap_or_default();
            let ours = [IID_IUNKNOWN, IID_ISEQUENTIALSTREAM, IID_ISTREAM].iter().any(|own| iid == own);
            put_ptr(memory, w[2], if ours { w[0] } else { 0 });
            if !ours {
                return E_NOINTERFACE;
            }
            change(ctx, this, |stream| stream.refs += 1);
            Ok(())
        }
        "Fst_AddRef" => {
            return change(ctx, this, |stream| {
                stream.refs += 1;
                stream.refs
            })
            .unwrap_or(0);
        }
        // (A transacted one's writes that were not committed are gone.)
        "Fst_Release" => {
            if stream.refs > 1 {
                change(ctx, this, |stream| stream.refs -= 1);
                return stream.refs - 1;
            }
            ctx.shared.borrow_mut().ext.get_mut::<StorageState>().files.remove(&this);
            k32(ctx, memory, "CloseHandle", &[stream.handle.into()]);
            return 0;
        }
        // (this, buffer, count, &done)
        "Fst_Read" => {
            let count = w[2] as u32;
            let read = if stream.readable() { stream.read(ctx, memory, stream.pos, w[1], count) } else { Ok(0) };
            read.map(|read| {
                change(ctx, this, |stream| stream.pos += u64::from(read));
                put32(memory, w[3], read);
                read == count
            })
            .and_then(|whole| if whole { Ok(()) } else { Err(S_FALSE) })
        }
        "Fst_Write" => {
            if !stream.writable() {
                return STG_E_ACCESSDENIED;
            }
            to_write(ctx, memory, this, stream).and_then(|stream| stream.write(ctx, memory, stream.pos, w[1], w[2] as u32)).map(|written| {
                change(ctx, this, |stream| stream.pos += u64::from(written));
                put32(memory, w[3], written);
            })
        }
        // (this, by (two halves), from, &position)
        "Fst_Seek" => {
            let by = (w[1] & 0xFFFF_FFFF | w[2] << 32) as i64;
            let base = match w[3] as u32 {
                0 => Ok(0),
                1 => Ok(stream.pos),
                2 => stream.size(ctx, memory),
                _ => Err(E_INVALIDARG),
            };
            base.and_then(|base| base.checked_add_signed(by).filter(|&pos| i64::try_from(pos).is_ok()).ok_or(NEGATIVE_SEEK)).map(|pos| {
                change(ctx, this, |stream| stream.pos = pos);
                put64(memory, w[4], pos);
            })
        }
        "Fst_SetSize" => {
            if !stream.writable() {
                return STG_E_ACCESSDENIED;
            }
            let size = w[1] & 0xFFFF_FFFF | w[2] << 32;
            to_write(ctx, memory, this, stream).and_then(|stream| stream.set_size(ctx, memory, size))
        }
        // (this, stream, count (two halves), &read, &written)
        "Fst_CopyTo" => copy_to(ctx, memory, this, w),
        "Fst_Commit" => stream.commit(ctx, memory),
        "Fst_LockRegion" | "Fst_UnlockRegion" => Ok(()),
        "Fst_Revert" => return E_NOTIMPL,
        "Fst_Clone" => {
            put_ptr(memory, w[1], 0);
            return E_NOTIMPL;
        }
        // (this, &STATSTG, flags)
        "Fst_Stat" => {
            if w[1] == 0 {
                return STG_E_INVALIDPOINTER;
            }
            let [ctime, atime, mtime] = times(ctx, memory, stream.handle);
            stream.size(ctx, memory).map(|size| {
                let stat = Stat { name: Some(stream.name.clone()), kind: STGTY_STREAM, size, mtime, ctime, atime, mode: stream.mode, ..Stat::default() };
                write_stat(ctx, memory, w[1], &stat, w[2] as u32);
            })
        }
        _ => return E_NOTIMPL,
    })
}

fn done(result: Result<(), u32>) -> u32 {
    result.err().unwrap_or(S_OK)
}

/// CopyTo, through the other stream's Write.
fn copy_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, w: &[u64]) -> Result<(), u32> {
    const WRITE: u32 = 4;
    let wanted = w[2] & 0xFFFF_FFFF | w[3] << 32;
    let (mut read, mut written) = (0u64, 0u64);
    let mut result = Ok(());
    while w[1] != 0 && read < wanted {
        let part = (wanted - read).min(COPY_CHUNK) as u32;
        // (Looked up each time: the other stream's Write is the program's,
        // which may use this one.)
        let Some(stream) = file_stream(ctx, this).filter(FileStream::readable) else { break };
        let copied = with_scratch(ctx, part + 4, |buffer| {
            let done = buffer + part;
            let count = stream.read(ctx, memory, stream.pos, buffer.into(), part)?;
            change(ctx, this, |stream| stream.pos += u64::from(count));
            read += u64::from(count);
            if count == 0 {
                return Ok(false);
            }
            let _ = memory.write_u32(done, 0);
            let hr = crate::win32::clipboard::com_call(memory, w[1], WRITE, &[buffer, count, done]).unwrap_or(STG_E_WRITEFAULT);
            written += u64::from(memory.read_u32(done).unwrap_or(0));
            if hr >> 31 != 0 { Err(hr) } else { Ok(count == part) }
        });
        match copied.unwrap_or(Err(E_OUTOFMEMORY)) {
            Ok(true) => {}
            Ok(false) => break,
            Err(hr) => {
                result = Err(hr);
                break;
            }
        }
    }
    put64(memory, w[4], read);
    put64(memory, w[5], written);
    result
}

#[cfg(test)]
#[path = "filestream_tests.rs"]
mod tests;
