//! The system DLLs OTW provides, as files in the system folders (#2349).
//!
//! OTW's own DLLs (`dlls::builtin_dll`: KERNEL32, NTDLL, VERSION and the
//! rest) have no file: they are part of the subsystem. Programs open
//! them as files all the same: CreateFile of
//! `C:\Windows\System32\version.dll` to map it as an image and read its
//! headers, GetFileAttributes or FindFirstFile to see that a component is
//! installed. On Windows every one of these succeeds
//! (`scripts/windows-oracle/xmap2349.c`: attributes 0x20, found by name,
//! not empty, starts with `MZ`, opened for reading, mapped as an image).
//!
//! So, as the built-in programs have files of OTW's own in the system
//! folder (`crt::prepare_drive`), a built-in DLL gets one the first time
//! a program names it to CreateFile, GetFileAttributes(Ex) or
//! FindFirstFile ([`provide`]): a small image OTW writes itself
//! ([`image`]), a valid PE of the folder's kind (PE32+ in `System32` and
//! `SYSTEM`, PE32 in `SysWOW64`) with no code, an export directory that
//! names the DLL and exports nothing, and the version resource
//! GetFileVersionInfo answers for it (`version::system_block`). No byte
//! of it comes from a Windows file.
//!
//! The file is told apart by [`MARK`] where a linker puts the DOS stub:
//! the loader never loads it (`module::read_dll` passes it over, so the
//! built-in DLL is used as before), and GetFileVersionInfo answers for
//! it as it does without a file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{crt, ApiContext};

/// What OTW's own file of a built-in DLL has at 0x40, after the DOS
/// header.
pub const MARK: &[u8; 16] = b"OTW built-in DLL";

const PE_AT: usize = 0x80;
const HEADERS: usize = 0x400;
const FILE_ALIGNMENT: usize = 0x200;
const SECTION_ALIGNMENT: u32 = 0x1000;
/// Where the two sections are in memory.
const RDATA_RVA: u32 = 0x1000;
const RSRC_RVA: u32 = 0x2000;

/// Whether `bytes` are a file [`image`] made.
pub fn is_own(bytes: &[u8]) -> bool {
    bytes.get(0x40..0x40 + MARK.len()) == Some(MARK.as_slice()) && bytes.starts_with(b"MZ")
}

/// OTW's file of its built-in DLL `file` (`version.dll`): a PE32+ image
/// for x86-64 (`x64`) or a PE32 one for x86, with an export directory
/// naming it and the version resource `version` (a VS_VERSION_INFO
/// block) as RT_VERSION 1, US English.
pub fn image(file: &str, x64: bool, version: &[u8]) -> Vec<u8> {
    let pad = |bytes: &mut Vec<u8>, to: usize| bytes.resize(bytes.len().next_multiple_of(to), 0);
    // .rdata: the export directory, then the DLL's name.
    let mut rdata = vec![0u8; 40];
    let name_rva = RDATA_RVA + 40;
    rdata.extend_from_slice(file.as_bytes());
    rdata.push(0);
    pad(&mut rdata, 4);
    let tables = RDATA_RVA + rdata.len() as u32;
    rdata.extend_from_slice(&[0; 4]);
    // (Name, Base 1, no functions, no names; the three tables' addresses.)
    for (at, value) in [(12, name_rva), (16, 1), (28, tables), (32, tables), (36, tables)] {
        rdata[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
    }
    let exports = rdata.len() as u32;
    // .rsrc: type 16 (RT_VERSION), name 1, language 0x409, the block.
    let mut rsrc = Vec::new();
    for (id, target) in [(16u32, 0x8000_0018u32), (1, 0x8000_0030), (0x409, 0x48)] {
        rsrc.extend_from_slice(&[0; 12]);
        rsrc.extend_from_slice(&0u16.to_le_bytes());
        rsrc.extend_from_slice(&1u16.to_le_bytes());
        rsrc.extend_from_slice(&id.to_le_bytes());
        rsrc.extend_from_slice(&target.to_le_bytes());
    }
    for value in [RSRC_RVA + 0x58, version.len() as u32, 0, 0] {
        rsrc.extend_from_slice(&value.to_le_bytes());
    }
    rsrc.extend_from_slice(version);
    let resources = rsrc.len() as u32;
    let rdata_raw = rdata.len().next_multiple_of(FILE_ALIGNMENT);
    let rsrc_raw = rsrc.len().next_multiple_of(FILE_ALIGNMENT);
    let size_of_image = RSRC_RVA + resources.next_multiple_of(SECTION_ALIGNMENT);

    let mut bytes = vec![0u8; PE_AT];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3C..0x40].copy_from_slice(&(PE_AT as u32).to_le_bytes());
    bytes[0x40..0x40 + MARK.len()].copy_from_slice(MARK);
    let u16s = |bytes: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
    let u32s = |bytes: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
    bytes.extend_from_slice(b"PE\0\0");
    // The file header: machine, two sections, no symbols, the optional
    // header's size, an executable image that is a DLL (large address
    // aware, or for a 32-bit machine).
    u16s(&mut bytes, &[if x64 { 0x8664 } else { 0x014C }, 2]);
    u32s(&mut bytes, &[0, 0, 0]);
    u16s(&mut bytes, &[if x64 { 0xF0 } else { 0xE0 }, if x64 { 0x2022 } else { 0x2102 }]);
    // The optional header.
    u16s(&mut bytes, &[if x64 { 0x20B } else { 0x10B }, 14]);
    u32s(&mut bytes, &[0, (rdata_raw + rsrc_raw) as u32, 0, 0, RDATA_RVA]);
    if x64 {
        bytes.extend_from_slice(&0x1_8000_0000u64.to_le_bytes());
    } else {
        // (BaseOfData, then the base.)
        u32s(&mut bytes, &[RDATA_RVA, 0x1000_0000]);
    }
    u32s(&mut bytes, &[SECTION_ALIGNMENT, FILE_ALIGNMENT as u32]);
    // Operating system 6.0, image 10.0, subsystem 6.0.
    u16s(&mut bytes, &[6, 0, 10, 0, 6, 0]);
    u32s(&mut bytes, &[0, size_of_image, HEADERS as u32, 0]);
    // A console DLL; NX compatible.
    u16s(&mut bytes, &[3, 0x0100]);
    for size in [0x10_0000u64, 0x1000, 0x10_0000, 0x1000] {
        if x64 {
            bytes.extend_from_slice(&size.to_le_bytes());
        } else {
            bytes.extend_from_slice(&(size as u32).to_le_bytes());
        }
    }
    u32s(&mut bytes, &[0, 16]);
    // The data directories: exports (0) and resources (2).
    for directory in 0..16 {
        match directory {
            0 => u32s(&mut bytes, &[RDATA_RVA, exports]),
            2 => u32s(&mut bytes, &[RSRC_RVA, resources]),
            _ => u32s(&mut bytes, &[0, 0]),
        }
    }
    // The sections: initialized data, readable.
    let mut at = HEADERS;
    for (name, rva, size, raw) in [(b".rdata\0\0", RDATA_RVA, exports, rdata_raw), (b".rsrc\0\0\0", RSRC_RVA, resources, rsrc_raw)] {
        bytes.extend_from_slice(name);
        u32s(&mut bytes, &[size, rva, raw as u32, at as u32, 0, 0, 0, 0x4000_0040]);
        at += raw;
    }
    pad(&mut bytes, HEADERS);
    bytes.extend_from_slice(&rdata);
    pad(&mut bytes, FILE_ALIGNMENT);
    bytes.extend_from_slice(&rsrc);
    pad(&mut bytes, FILE_ALIGNMENT);
    bytes
}

/// The system folder and the DLL a full path names, when it is a `.dll`
/// file in one of the system folders itself: (whether the folder is
/// `SysWOW64`, the file's name).
fn system_dll(path: &[u8]) -> Option<(bool, String)> {
    let path = String::from_utf8_lossy(path).replace('/', "\\");
    let (folder, name) = path.rsplit_once('\\')?;
    if !name.to_ascii_lowercase().ends_with(".dll") {
        return None;
    }
    if folder.eq_ignore_ascii_case(crt::SYSWOW64) {
        return Some((true, name.to_owned()));
    }
    ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS\\SYSTEM32"].iter().any(|system| folder.eq_ignore_ascii_case(system)).then(|| (false, name.to_owned()))
}

/// A program names the file `guest` to a file call: when it is a DLL
/// OTW provides, in a system folder (as the process's file system
/// redirector shows it), and the drive has no file of it, OTW's own is
/// written there ([`image`]), for the call to find. A program of
/// Windows 95's kind, whose system has no such files to show, gets
/// none.
pub fn provide(ctx: &ApiContext, guest: &[u8]) {
    if !guest.len().checked_sub(4).is_some_and(|at| guest[at..].eq_ignore_ascii_case(b".dll")) {
        return;
    }
    {
        let shared = ctx.shared.borrow();
        if !shared.x64 && !shared.needs_nt {
            return;
        }
    }
    let path = crt::Paths::of(ctx).absolute(guest);
    let Some((wow64, name)) = system_dll(&path) else { return };
    let Some(version) = crate::win32::version::system_block(ctx, &name) else { return };
    let Some(host) = crt::host_path_to_write(&path) else { return };
    crate::win32::slow::io(ctx, || {
        if host.exists() {
            return;
        }
        if let Some(folder) = host.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(&host, image(&name.to_ascii_lowercase(), !wow64, &version));
    });
}

#[cfg(all(test, feature = "std"))]
#[path = "system_files_tests.rs"]
mod tests;
