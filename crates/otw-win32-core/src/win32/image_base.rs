//! Where an executable's image (a SEC_IMAGE section) is mapped (#2406).
//!
//! Measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/xmap2406.c`,
//! `testdata/xmap2406-windows.txt`, a DLL linked for a fixed address and
//! one the system relocates): an image has one base in the whole system,
//! the address it was linked for, or for a DLL the system may place
//! (DYNAMIC_BASE) the address the system chose when it was first mapped,
//! the same in every process and for every section of the file, and
//! still its base once every view is gone. A view with no address asked
//! goes to the base where that is free there, and NtMapViewOfSection
//! answers STATUS_SUCCESS; anywhere else (the base taken, by an earlier
//! view of the image too, or another address asked for) the view is
//! mapped all the same and the status is STATUS_IMAGE_NOT_AT_BASE.
//!
//! OTW chooses a relocatable image's base as its first view is placed:
//! where that view went. A process's views are below 4 GiB, so an image
//! linked for a fixed address above is never at its base here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::win32::ApiContext;

/// The base the system chose for each relocatable image mapped so far,
/// by the file on the drive.
static CHOSEN: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE.
const DYNAMIC_BASE: u16 = 0x40;

/// The file of this process's image mapping `section` (what tells it
/// from another), the address it was linked for and whether the system
/// may place it elsewhere; None for a handle that is no image's.
fn image(ctx: &ApiContext, section: u32) -> Option<(String, u64, bool)> {
    let (file, path) = {
        let shared = ctx.shared.borrow();
        if !shared.image_mappings.contains(&section) {
            return None;
        }
        let file = shared.file_mappings.get(&section).map(|&(file, _)| file)?;
        (file, shared.file_paths.get(&file).cloned().unwrap_or_default())
    };
    let pe = crate::win32::xp::image_headers(ctx, file)?;
    // (The file by its name and its image's size: the same in every
    // process that has it open.)
    let key = format!("{}:{:x}", String::from_utf8_lossy(&path).to_ascii_lowercase(), pe.size_of_image);
    Some((key, pe.preferred_base, pe.dll_characteristics() & DYNAMIC_BASE != 0))
}

/// The machine of the executable this process's image mapping `section`
/// is of (IMAGE_FILE_MACHINE_*); None for a handle that is no image's.
pub fn machine(ctx: &ApiContext, section: u32) -> Option<u16> {
    let file = {
        let shared = ctx.shared.borrow();
        if !shared.image_mappings.contains(&section) {
            return None;
        }
        shared.file_mappings.get(&section).map(|&(file, _)| file)?
    };
    crate::win32::xp::image_headers(ctx, file).map(|pe| pe.machine)
}

/// The base of this process's image mapping `section`: where a view of
/// it is at its base. None for a relocatable image no view was mapped of
/// yet (any address will be its base), and for a handle that is no
/// image's.
pub fn of(ctx: &ApiContext, section: u32) -> Option<u64> {
    let (key, linked, relocatable) = image(ctx, section)?;
    if !relocatable {
        return Some(linked);
    }
    CHOSEN.lock().ok()?.get(&key).copied()
}

/// Room for a view of `section` of `room` bytes, at `wanted` if not 0
/// (`vmem::place`): an image's with no address asked is put at its base
/// where that is free, and a relocatable image's first view anywhere
/// chooses its base. The view's address, or the Win32 error.
pub fn place(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, section: u32, wanted: u32, room: u32) -> Result<u32, u32> {
    let Some((key, linked, relocatable)) = image(ctx, section) else {
        return crate::win32::vmem::place(ctx, memory, wanted, room);
    };
    let chosen = |key: &str| CHOSEN.lock().ok().and_then(|chosen| chosen.get(key).copied());
    let base = if relocatable { chosen(&key) } else { Some(linked) };
    let at_base = base.filter(|_| wanted == 0).and_then(|base| u32::try_from(base).ok()).filter(|base| base % crate::win32::vmem::ALLOCATION_GRANULARITY == 0);
    let view = match at_base.and_then(|base| crate::win32::vmem::place(ctx, memory, base, room).ok()) {
        Some(view) => view,
        None => crate::win32::vmem::place(ctx, memory, wanted, room)?,
    };
    if relocatable {
        if let Ok(mut chosen) = CHOSEN.lock() {
            chosen.entry(key).or_insert(u64::from(view));
        }
    }
    Ok(view)
}

// (Tested with `xview`'s processes: `xmap2406_image_tests.rs`.)
