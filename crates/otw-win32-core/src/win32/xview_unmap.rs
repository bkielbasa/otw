//! NtUnmapViewOfSection and NtUnmapViewOfSectionEx (#2421).
//!
//! NtUnmapViewOfSectionEx(process, address, flags) is
//! NtUnmapViewOfSection with flags. As measured on Windows Server 2025
//! and 2022 (`scripts/windows-oracle/datafile2420.c`,
//! `testdata/xviewex2421-windows.txt`):
//!
//! - flags 0 and MEM_UNMAP_WITH_TRANSIENT_BOOST (1) unmap the view any
//!   address in it names, here or in another process, as
//!   NtUnmapViewOfSection does; an address in no view (the byte after
//!   one, committed memory, a free address, 0) is
//!   STATUS_NOT_MAPPED_VIEW;
//! - MEM_PRESERVE_PLACEHOLDER (2) leaves a placeholder where the view
//!   was, for a view that replaced one; for any other view it is
//!   STATUS_CONFLICTING_ADDRESSES and the view stays, and so for an
//!   address in no view or inside one (`vmem::placeholders`, #2801).
//! - any other flag is STATUS_INVALID_PARAMETER_3, before the process
//!   handle and the address are looked at;
//! - the process handle needs PROCESS_VM_OPERATION
//!   (STATUS_ACCESS_DENIED); what is no handle is
//!   STATUS_INVALID_HANDLE, a handle to something else
//!   STATUS_OBJECT_TYPE_MISMATCH.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const STATUS_NOT_MAPPED_VIEW: u32 = 0xC000_0019;
const STATUS_CONFLICTING_ADDRESSES: u32 = 0xC000_0018;
const STATUS_INVALID_PARAMETER_3: u32 = 0xC000_00F1;
const MEM_UNMAP_WITH_TRANSIENT_BOOST: u32 = 1;
use crate::win32::vmem::placeholders::MEM_PRESERVE_PLACEHOLDER;

/// NtUnmapViewOfSection (process, address) and, `ex`,
/// NtUnmapViewOfSectionEx (process, address, flags): the status.
pub fn nt_unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], ex: bool) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let flags = if ex { arg(2) as u32 } else { 0 };
    if flags & !(MEM_UNMAP_WITH_TRANSIENT_BOOST | MEM_PRESERVE_PLACEHOLDER) != 0 {
        return STATUS_INVALID_PARAMETER_3;
    }
    let target = match crate::win32::xview::target(ctx, arg(0) as u32, true) {
        Ok(target) => target,
        Err(status) => return status,
    };
    let address = arg(1);
    if flags & MEM_PRESERVE_PLACEHOLDER != 0 {
        // (Another process's placeholders are not known here.)
        let kept = target.is_none() && crate::win32::vmem::placeholders::unmap_view(ctx, memory, address).is_ok();
        return if kept { 0 } else { STATUS_CONFLICTING_ADDRESSES };
    }
    let unmapped = match target {
        // (OTW's views are below 4 GiB.)
        None => address >> 32 == 0 && crate::win32::ntfile::unmap_here(ctx, memory, address as u32),
        Some(pid) => crate::win32::remote::unmap_view(ctx, memory, pid, address),
    };
    if unmapped {
        0
    } else {
        STATUS_NOT_MAPPED_VIEW
    }
}

// (Tested with `xview`'s processes: `xviewex2421_tests.rs`.)
