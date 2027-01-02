//! NtSetInformationFile's classes, over KERNEL32's calls on a handle:
//! FileBasicInformation (SetFileInformationByHandle's FileBasicInfo, #738),
//! FileRenameInformation(Ex) (`rename`'s, #1887), FileLinkInformation(Ex)
//! (CreateHardLink's, `link`, #1657), FileDispositionInformation(Ex) (FileDispositionInfo,
//! #1241), FilePositionInformation, FileModeInformation,
//! FileEndOfFileInformation (SetEndOfFile), FileAllocationInformation,
//! FilePipeInformation (SetNamedPipeHandleState), FileCompletionInformation
//! (CreateIoCompletionPort), FileIoCompletionNotificationInformation
//! (SetFileCompletionNotificationModes) and FileValidDataLengthInformation,
//! as measured on Windows (`scripts/windows-oracle/ntfile1599.c`, #1599):
//! the class first (STATUS_INVALID_INFO_CLASS for one there is no set of),
//! the length (STATUS_INFO_LENGTH_MISMATCH), the handle, then the right
//! each class needs (STATUS_ACCESS_DENIED: the end of file and the
//! allocation FILE_WRITE_DATA, the times and attributes
//! FILE_WRITE_ATTRIBUTES, the disposition DELETE); a negative position, a
//! mode bit that is not the handle's to set, the folder attribute on a
//! file, a port bound already, a pipe mode on what is no pipe are
//! STATUS_INVALID_PARAMETER. Only a name taken already
//! (STATUS_OBJECT_NAME_COLLISION), and a link's denial and folder
//! (`link`), are written in the IO_STATUS_BLOCK too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::query::{handle_arg, kind_of, Kind, STATUS_ACCESS_DENIED, STATUS_INFO_LENGTH_MISMATCH, STATUS_INVALID_HANDLE, STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// No room on the drive for it.
pub const STATUS_DISK_FULL: u32 = 0xC000_007F;

const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;
const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;

const FILE_WRITE_DATA: u32 = 0x2;
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// The classes there is a set of and their fixed parts (`ptr` the
/// pointer's width): a shorter buffer is STATUS_INFO_LENGTH_MISMATCH.
pub fn fixed_length(class: u32, ptr: u32) -> Option<usize> {
    let ptr = ptr as usize;
    Some(match class {
        4 => 40,
        // ReplaceIfExists (or Flags), RootDirectory, FileNameLength,
        // FileName[1].
        10 | 11 | 65 | 72 => 2 * ptr + 4 + 2,
        13 => 1,
        14 | 19 | 20 | 39 => 8,
        16 | 41 | 64 => 4,
        23 => 8,
        30 => 2 * ptr,
        _ => return None,
    })
}

/// NtSetInformationFile(file, &io status, information, length, class).
pub(crate) fn set_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // (The status block and the information whole, #1960.)
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (status_at, info, length, class) = (arg(1), arg(2), p(3) as usize, p(4));
    let ptr = memory.ptr_size();
    let Some(fixed) = fixed_length(class, ptr) else {
        return STATUS_INVALID_INFO_CLASS;
    };
    if length < fixed {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    let Some(handle) = handle_arg(ctx, a.first().copied().unwrap_or(0)) else {
        return STATUS_INVALID_HANDLE;
    };
    let kind = match kind_of(ctx, handle) {
        Ok(kind) => kind,
        Err(status) => return status,
    };
    let link = matches!(class, 11 | 72);
    let (status, written) = match set(ctx, memory, handle, kind, info, length, class) {
        Ok(()) => (0, true),
        Err(status) => (status, status == STATUS_OBJECT_NAME_COLLISION || link && matches!(status, STATUS_ACCESS_DENIED | super::link::STATUS_FILE_IS_A_DIRECTORY)),
    };
    if written && status_at != 0 {
        super::query::write_io_status_at(memory, status_at, status, 0);
    }
    status
}

fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    super::kernel(ctx, memory, name, args)
}

/// A scratch block of `size` bytes in the process's heap.
fn scratch(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

fn free(ctx: &ApiContext, at: u32) {
    ctx.shared.borrow_mut().heap.free(at);
}

fn denies(ctx: &ApiContext, handle: u32, rights: u32) -> bool {
    crate::win32::sync::access::file_denies(ctx, handle, rights)
}

fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, kind: Kind, info: u64, length: usize, class: u32) -> Result<(), u32> {
    let ptr = u64::from(memory.ptr_size());
    let disk = kind.on_disk();
    match class {
        4 if disk => {
            let attributes = memory.read_u32_at(info + 32).unwrap_or(0);
            if kind == Kind::File && attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            if denies(ctx, handle, FILE_WRITE_ATTRIBUTES) {
                return Err(STATUS_ACCESS_DENIED);
            }
            crate::win32::kernel32::set_basic_information(ctx, memory, handle, info).map_err(|code| match code {
                6 => STATUS_INVALID_HANDLE,
                87 => STATUS_INVALID_PARAMETER,
                _ => STATUS_ACCESS_DENIED,
            })
        }
        // A folder has no links.
        11 | 72 if kind == Kind::Directory => Err(super::link::STATUS_FILE_IS_A_DIRECTORY),
        10 | 11 | 65 | 72 if disk => {
            let replace = if matches!(class, 65 | 72) { memory.read_u32_at(info).unwrap_or(0) & 1 != 0 } else { memory.read_bytes_at(info, 1).is_some_and(|b| b[0] != 0) };
            let name_length = memory.read_u32_at(info + 2 * ptr).unwrap_or(0) as usize;
            if 2 * ptr as usize + 4 + name_length > length {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let units: Vec<u16> = memory.read_bytes_at(info + 2 * ptr + 4, name_length.min(0x8000)).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let native = String::from_utf16_lossy(&units);
            let to = super::win32_path(&native).ok_or(STATUS_INVALID_PARAMETER)?;
            if matches!(class, 11 | 72) {
                return super::link::link(ctx, &path_of(ctx, handle)?, to.as_bytes(), replace);
            }
            let ntfs = super::rename::on_ntfs(ctx, &path_of(ctx, handle)?);
            let how = if class == 65 { super::rename::How::of_flags(memory.read_u32_at(info).unwrap_or(0), ntfs) } else { super::rename::How { replace, ntfs, ..Default::default() } };
            rename(ctx, memory, handle, &to, how)
        }
        13 | 64 if disk => {
            let delete = if class == 64 { memory.read_u32_at(info).unwrap_or(0) & 1 != 0 } else { memory.read_bytes_at(info, 1).is_some_and(|b| b[0] != 0) };
            let pid = ctx.shared.borrow().pid;
            // Anything read-only, a folder that holds something (#2333).
            let host = crate::win32::shares::with(|s| s.host_path_of((pid, handle)));
            // (FILE_DISPOSITION_IGNORE_READONLY_ATTRIBUTE, 0x10.)
            let ignore = class == 64 && memory.read_u32_at(info).unwrap_or(0) & 0x10 != 0;
            if let Some(status) = host.filter(|_| delete).and_then(|host| crate::win32::file_errors::nt_disposition(std::path::Path::new(&host), ignore)) {
                return Err(status);
            }
            // A running program's or a loaded DLL's file (#2451).
            use crate::win32::shares::loaded::Removal;
            let how = if class == 13 { Removal::Disposition } else { Removal::DispositionEx(memory.read_u32_at(info).unwrap_or(0)) };
            if delete && crate::win32::shares::with(|s| s.may_dispose((pid, handle), how)).is_err() {
                return Err(crate::win32::file_errors::STATUS_CANNOT_DELETE);
            }
            match crate::win32::shares::with(|s| s.set_disposition((pid, handle), delete)) {
                Some(Err(_)) => Err(STATUS_ACCESS_DENIED),
                _ => Ok(()),
            }
        }
        14 => {
            let offset = memory.read_u64_at(info).unwrap_or(0);
            if (offset as i64) < 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            super::query::set_position(ctx, handle, kind, offset);
            Ok(())
        }
        16 => match super::query::set_mode(ctx, handle, kind, memory.read_u32_at(info).unwrap_or(0)) {
            0 => Ok(()),
            status => Err(status),
        },
        // The end of the file (SetEndOfFile's); an allocation leaves it
        // where it is.
        19 | 20 if kind == Kind::File => {
            if denies(ctx, handle, FILE_WRITE_DATA) {
                return Err(STATUS_ACCESS_DENIED);
            }
            let size = memory.read_u64_at(info).unwrap_or(0);
            // A size its drive has no room for: STATUS_DISK_FULL at the
            // call, as Windows takes the clusters then (#1828).
            if class == 19 {
                let room = ctx.shared.borrow().files.get(&handle).is_none_or(|file| crate::win32::crt::can_hold(file, size));
                return if room { Ok(()) } else { Err(STATUS_DISK_FULL) };
            }
            let set = ctx.shared.borrow().files.get(&handle).map(|file| file.set_len(size).map_err(|e| e.kind()));
            crate::win32::kernel32::after_handle_write(ctx, handle);
            match set {
                Some(Ok(())) => Ok(()),
                Some(Err(std::io::ErrorKind::StorageFull)) => Err(STATUS_DISK_FULL),
                _ => Err(STATUS_ACCESS_DENIED),
            }
        }
        // (ReadMode, CompletionMode): SetNamedPipeHandleState's
        // PIPE_READMODE_MESSAGE and PIPE_NOWAIT.
        23 if matches!(kind, Kind::Pipe { .. }) => {
            let read = memory.read_u32_at(info).unwrap_or(0);
            let completion = memory.read_u32_at(info + 4).unwrap_or(0);
            if read > 1 || completion > 1 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let at = scratch(ctx, 4);
            let _ = memory.write_u32(at, read << 1 | completion);
            let set = kernel(ctx, memory, "SetNamedPipeHandleState", &[handle, at, 0, 0]) != 0;
            free(ctx, at);
            if set { Ok(()) } else { Err(STATUS_INVALID_PARAMETER) }
        }
        // (Port, Key): CreateIoCompletionPort; no port, or one bound
        // already, STATUS_INVALID_PARAMETER.
        30 => {
            let port = memory.read_ptr_at(info).unwrap_or(0) as u32;
            // The key whole: a 64-bit program's is often a pointer (#1961).
            let key = memory.read_ptr_at(info + ptr).unwrap_or(0);
            if port == 0 {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let whole = [u64::from(handle), u64::from(port), key, 0];
            let bound = match crate::win32::ipc::call(ctx, memory, "CreateIoCompletionPort", &whole) {
                Some(outcome) => outcome.value,
                None => crate::win32::x64::with_whole(ctx, &whole, || super::win32(ctx, memory, "CreateIoCompletionPort", &[handle, port, key as u32, 0])),
            };
            if bound != 0 {
                return Ok(());
            }
            Err(if ctx.shared.borrow().last_error == 6 { STATUS_INVALID_HANDLE } else { STATUS_INVALID_PARAMETER })
        }
        // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS and the other bits:
        // SetFileCompletionNotificationModes' (a handle without
        // overlapped I/O refused).
        41 => {
            let modes = memory.read_u32_at(info).unwrap_or(0) & 0x3;
            if kernel(ctx, memory, "SetFileCompletionNotificationModes", &[handle, modes]) != 0 { Ok(()) } else { Err(STATUS_INVALID_PARAMETER) }
        }
        // SE_MANAGE_VOLUME_NAME is no program's.
        39 if disk => Err(STATUS_PRIVILEGE_NOT_HELD),
        _ => Err(STATUS_INVALID_PARAMETER),
    }
}

/// The guest path the handle was opened by.
fn path_of(ctx: &ApiContext, handle: u32) -> Result<Vec<u8>, u32> {
    ctx.shared.borrow().file_paths.get(&handle).cloned().ok_or(STATUS_INVALID_HANDLE)
}

/// Whether guest paths `a` and `b` are one file (two of its names).
fn same_file(ctx: &ApiContext, a: &[u8], b: &[u8]) -> bool {
    let id = |path: &[u8]| {
        let host = crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, path))?;
        crate::win32::shares::identity(&std::fs::metadata(host).ok()?)
    };
    matches!((id(a), id(b)), (Some(x), Some(y)) if x == y)
}

/// FileRenameInformation(Ex): the file the handle was opened by renamed
/// through it (`rename::rename_open`; onto another of its own names, that
/// name goes); the handle names the new path afterwards.
fn rename(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, to: &str, how: super::rename::How) -> Result<(), u32> {
    let from = path_of(ctx, handle)?;
    let own_name = same_file(ctx, &from, to.as_bytes()) && !crate::win32::crt::absolute(ctx, &from).eq_ignore_ascii_case(&crate::win32::crt::absolute(ctx, to.as_bytes()));
    if own_name {
        // Onto another of its names: the name it had goes (a host's
        // rename would leave both).
        let host = crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, &from)).ok_or(STATUS_INVALID_PARAMETER)?;
        let target = crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, to.as_bytes())).ok_or(STATUS_INVALID_PARAMETER)?;
        let (from_key, to_key) = (host.to_string_lossy().into_owned(), target.to_string_lossy().into_owned());
        let moved = crate::win32::shares::File::of(&from_key);
        crate::win32::slow::io(ctx, || std::fs::remove_file(&host)).map_err(|_| STATUS_ACCESS_DENIED)?;
        // (Its handles and locks are on the name left, as MoveFileEx's.)
        crate::win32::shares::with(|s| s.rename(&moved, &to_key));
        crate::win32::locks::with(|l| l.rename(&moved.key, &to_key));
        ctx.shared.borrow_mut().file_paths.insert(handle, to.as_bytes().to_vec());
        return Ok(());
    }
    // Through the handle: its own sharing is no matter (#1887).
    match super::rename::rename_open(ctx, handle, to.as_bytes(), how) {
        Ok(()) => Ok(()),
        // A sandboxed process: its broker may move it (as MoveFileEx's).
        Err(5) if !denies(ctx, handle, 0x1_0000) && crate::win32::kernel32::brokered_move(ctx, memory, &from, to.as_bytes(), how.replace) => {
            ctx.shared.borrow_mut().file_paths.insert(handle, to.as_bytes().to_vec());
            Ok(())
        }
        Err(code) => Err(super::status_of(code)),
    }
}
