//! Views of a section in another process (#2349): NtMapViewOfSection,
//! MapViewOfFile2, MapViewOfFileNuma2 and MapViewOfFile3 with another
//! process's handle.
//!
//! A process's memory is its own thread's (`remote`): the caller lends
//! the process a handle to the section ([`lend`]) and asks it to map the
//! view ([`map_given`], in the process). A section in the paging file is
//! `kobj`'s and is duplicated; a file's mapping, an executable's
//! (SEC_IMAGE) too, is this process's own (`xp`) and is given as
//! `kobj::Object::FileMapping`, which the process takes in for the view
//! and closes again: the view keeps the file's pages, shared with every
//! other view of the file in whatever process (`mapped_file`), and an
//! image's is laid out there from the file.
//!
//! What is refused, and how, is as measured on Windows Server 2025 and
//! 2022 (`scripts/windows-oracle/xmap2349.c`,
//! `testdata/xmap2349-windows.txt`): the process handle needs
//! PROCESS_VM_OPERATION, a handle that names another kind of object is
//! STATUS_OBJECT_TYPE_MISMATCH, a view past the section's end
//! STATUS_INVALID_VIEW_SIZE (ERROR_ACCESS_DENIED from KERNELBASE's
//! forms), a protection of 0 STATUS_INVALID_PAGE_PROTECTION, and an image
//! mapped anywhere but at the address it was linked for comes with
//! STATUS_IMAGE_NOT_AT_BASE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kobj, ApiContext, GuestMemory};

/// The view is mapped, not where the image was linked for.
pub const STATUS_IMAGE_NOT_AT_BASE: u32 = 0x4000_0003;
const STATUS_IMAGE_MACHINE_TYPE_MISMATCH: u32 = 0x4000_000E;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_VIEW_SIZE: u32 = 0xC000_001F;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_INVALID_PAGE_PROTECTION: u32 = 0xC000_0045;
const PROCESS_VM_OPERATION: u32 = 0x8;

/// Whether `handle` names an object of this process's, of any kind.
fn names_object(ctx: &ApiContext, handle: u32) -> bool {
    let (own, me) = {
        let shared = ctx.shared.borrow();
        (shared.sync.has(handle) || shared.files.contains_key(&handle) || shared.file_mappings.contains_key(&handle), shared.pid)
    };
    own || kobj::with(|k| k.owns(me, handle))
}

/// The process a view is mapped in or unmapped from: None for the
/// caller's own (the current-process pseudo handle, or a handle to
/// itself), else the other process's id. STATUS_INVALID_HANDLE for a
/// value that is no handle, STATUS_OBJECT_TYPE_MISMATCH for a handle to
/// something else, and, mapping (`operate`), STATUS_ACCESS_DENIED for a
/// process handle without PROCESS_VM_OPERATION.
pub fn target(ctx: &ApiContext, handle: u32, operate: bool) -> Result<Option<u32>, u32> {
    if handle == u32::MAX {
        return Ok(None);
    }
    let Some(pid) = crate::win32::sync::process_id(ctx, handle) else {
        return Err(if names_object(ctx, handle) { STATUS_OBJECT_TYPE_MISMATCH } else { STATUS_INVALID_HANDLE });
    };
    if operate && crate::win32::sync::access::denies(ctx, handle, PROCESS_VM_OPERATION) {
        return Err(STATUS_ACCESS_DENIED);
    }
    let me = ctx.shared.borrow().pid;
    Ok((pid != me).then_some(pid))
}

/// What NtMapViewOfSection refuses before it looks at the handle's
/// rights: a section handle that is none, a protection of 0, a view that
/// starts or ends past the section (in whole pages).
pub fn refused(ctx: &ApiContext, section: u32, protect: u32, offset: u64, size: u64) -> Option<u32> {
    let Some((length, _)) = crate::win32::ipc::mapping_of(ctx, section) else {
        return Some(if names_object(ctx, section) { STATUS_OBJECT_TYPE_MISMATCH } else { STATUS_INVALID_HANDLE });
    };
    if protect == 0 {
        return Some(STATUS_INVALID_PAGE_PROTECTION);
    }
    let whole = length.max(1).next_multiple_of(0x1000);
    (offset >= whole || size > whole - offset).then_some(STATUS_INVALID_VIEW_SIZE)
}

/// The Win32 error KERNELBASE's forms give for a status of [`target`]
/// and [`refused`].
pub fn win32_error(status: u32) -> u32 {
    match status {
        STATUS_INVALID_HANDLE | STATUS_OBJECT_TYPE_MISMATCH => 6,
        STATUS_ACCESS_DENIED | STATUS_INVALID_VIEW_SIZE => 5,
        _ => 87,
    }
}

/// NtMapViewOfSection's status for a view mapped at `view` of this
/// process's `section`: STATUS_IMAGE_NOT_AT_BASE for an executable's
/// (SEC_IMAGE) that is not at its base (`image_base`: where it was
/// linked for, or where the system first placed it), else success.
pub fn mapped_status(ctx: &ApiContext, section: u32, view: u64) -> u32 {
    // An image of the other width (`datafile2420.c`, #2421): a 32-bit
    // one in a 64-bit process is mapped and
    // STATUS_IMAGE_MACHINE_TYPE_MISMATCH said; a 64-bit one in a 32-bit
    // process is never at its base.
    let wide = ctx.shared.borrow().x64;
    match crate::win32::image_base::machine(ctx, section) {
        Some(crate::kernel::pe::IMAGE_FILE_MACHINE_I386) if wide => return STATUS_IMAGE_MACHINE_TYPE_MISMATCH,
        Some(machine) if !wide && machine != crate::kernel::pe::IMAGE_FILE_MACHINE_I386 => return STATUS_IMAGE_NOT_AT_BASE,
        _ => {}
    }
    match crate::win32::image_base::of(ctx, section) {
        Some(base) if base != view => STATUS_IMAGE_NOT_AT_BASE,
        _ => 0,
    }
}

/// Give process `pid` a handle to this process's `section` for a view of
/// it there: (its handle, whether it is an executable's image, whether
/// the process closes the handle itself once the view is mapped). A
/// section of `kobj`'s is duplicated (its access with it); a file's
/// mapping of this process's own is given as `xp` gives it. The Win32
/// error for a handle that is no mapping.
pub fn lend(ctx: &ApiContext, section: u32, pid: u32) -> Result<(u32, bool, bool), u32> {
    let me = ctx.shared.borrow().pid;
    let kept = kobj::with(|k| match k.get(me, section) {
        Some(kobj::Object::Section { .. } | kobj::Object::ReservedSection { .. }) => Some(false),
        // (A file's with a name, or one another process gave this one.)
        Some(kobj::Object::FileMapping { .. }) => Some(true),
        _ => None,
    });
    if let Some(closes) = kept {
        let theirs = kobj::with(|k| k.duplicate(me, section, pid, None)).ok_or(6u32)?; // ERROR_INVALID_HANDLE
        return Ok((theirs, false, closes));
    }
    let (mapping, image) = crate::win32::xp::give_for_view(ctx, section).ok_or(6u32)?;
    let theirs = kobj::with(|k| k.create(pid, mapping)).ok_or(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)?;
    Ok((theirs, image, true))
}

/// In the process asked (`remote::Request::MapView`): map a view of
/// `section`, the handle the caller lent ([`lend`]). A file's mapping is
/// taken in as this process's own for the view and closed again, the
/// view staying (as one whose handle the program closed does); a section
/// in the paging file is mapped as it is, its handle the caller's to
/// close. (The view's address and size), or the Win32 error.
#[allow(clippy::too_many_arguments)]
pub fn map_given(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    section: u32,
    protect: u32,
    offset: u64,
    size: u64,
    address: u64,
    image: bool,
) -> Result<(u64, u64), u32> {
    let me = ctx.shared.borrow().pid;
    let given = kobj::with(|k| match k.get(me, section) {
        Some(kobj::Object::FileMapping { file, path, size, protect }) => Some((file.clone(), path.clone(), *size, *protect)),
        _ => None,
    });
    let Some((file, path, length, mapping_protect)) = given else {
        return crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, address);
    };
    let inner = if image {
        crate::win32::xp::take_in_image(ctx, section, &file, &path, length, mapping_protect)
    } else {
        crate::win32::xp::take_in_mapping(ctx, section, &file, &path, length, mapping_protect);
        None
    };
    let mapped = crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, address);
    // Closed, as CloseHandle closes a mapping another process gave.
    crate::win32::xp::forget_mapping(ctx, memory, section);
    let kept = inner.and_then(|inner| {
        let mut shared = ctx.shared.borrow_mut();
        shared.file_paths.remove(&inner);
        shared.files.remove(&inner)
    });
    if let Some(kept) = kept {
        crate::win32::crt::drop_file(ctx, kept);
    }
    crate::win32::ipc::close_object(ctx, section);
    crate::win32::handle_values::closed(ctx, section);
    mapped
}

/// KERNELBASE's MapViewOfFileNuma2, MapViewOfFile2 and MapViewOfFile3: a
/// view of `section` in the process `process` names (`null_is_here`:
/// NULL is the caller's own, as MapViewOfFile3 takes it). `within`: what
/// MapViewOfFile3's allocation type and extended parameters ask
/// (`xview_ex::asked`: an error of theirs, or where the view may go). The
/// view's address, or the last error.
#[allow(clippy::too_many_arguments)]
pub fn map_win32(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    section: u32,
    process: u32,
    null_is_here: bool,
    protect: u32,
    offset: u64,
    size: u64,
    wanted: u64,
    within: Result<Option<crate::win32::nt6::alloc2::Requirements>, u32>,
) -> Result<u64, u32> {
    let target = if null_is_here && process == 0 { None } else { target(ctx, process, true).map_err(win32_error)? };
    if let Some(status) = refused(ctx, section, protect, offset, size) {
        return Err(win32_error(status));
    }
    // (#1368: the handle's rights and the section's protection.)
    crate::win32::sync::access::check_view(ctx, section, protect).map_err(crate::win32::sync::access::view_error)?;
    let mapped = match (within?, target) {
        (Some(within), _) => crate::win32::xview_ex::map_within(ctx, memory, section, target, protect, offset, size, within),
        (None, None) => crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, wanted),
        (None, Some(pid)) => crate::win32::remote::map_view(ctx, memory, section, pid, protect, offset, size, wanted),
    };
    mapped.map(|(view, _)| view)
}

/// Write `bytes` at `address` a page at a time, up to the first page
/// that cannot be written: how many bytes were (WriteProcessMemory's
/// count when it fails with ERROR_PARTIAL_COPY).
pub fn write_pages(memory: &mut dyn GuestMemory, address: u64, bytes: &[u8]) -> u64 {
    if memory.ptr_size() != 8 && address >> 32 != 0 {
        return 0;
    }
    let mut done = 0usize;
    while done < bytes.len() {
        let at = address + done as u64;
        let step = ((0x1000 - (at & 0xFFF)) as usize).min(bytes.len() - done);
        if memory.write_bytes_at(at, &bytes[done..done + step]).is_none() {
            break;
        }
        done += step;
    }
    done as u64
}

/// Whether WriteProcessMemory of no bytes at `address` of this process
/// is done: not at NULL, in reserved memory, or in a page that is
/// read-only or of no access, where Windows fails it with
/// ERROR_NOACCESS (`xmap2406.c`, #2406; other protections were not
/// measured and pass). Memory OTW keeps no state of counts when it can
/// be read.
pub fn takes_no_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> bool {
    if address < 0x1_0000 || (memory.ptr_size() != 8 && address >> 32 != 0) {
        return false;
    }
    let (state, protect) = if address >> 32 != 0 {
        crate::win32::vmem::query_high(ctx, address).map_or((0, 0), |values| (values[4] as u32, values[5] as u32))
    } else {
        let values = crate::win32::vmem::query(ctx, memory, address as u32);
        (values[4], values[5])
    };
    match state {
        0x2000 => false,                          // MEM_RESERVE
        0x1000 => !matches!(protect & 0xFF, 1 | 2), // MEM_COMMIT: PAGE_NOACCESS, PAGE_READONLY
        _ => memory.read_bytes_at(address, 1).is_some(),
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "xview_tests.rs"]
mod tests;
