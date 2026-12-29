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

use crate::win32::security::FileOp;
use crate::win32::system_exports::{self, Export};
use crate::win32::{crt, ApiContext};

/// What OTW's own file of a built-in DLL has at 0x40, after the DOS
/// header.
pub const MARK: &[u8; 16] = b"OTW built-in DLL";

const PE_AT: usize = 0x80;
const HEADERS: usize = 0x400;
const FILE_ALIGNMENT: usize = 0x200;
const SECTION_ALIGNMENT: u32 = 0x1000;
/// Where the code is in memory; the export directory's section and the
/// resources' follow it.
const TEXT_RVA: u32 = 0x1000;
/// Which layout of the file this is, kept after the mark: a file of an
/// earlier one (0: no exports, #2349; 2: the 64-bit DLL's ordinals in
/// the PE32 file too, #2421) is written again.
const LAYOUT: u32 = 3;
const LAYOUT_AT: usize = 0x50;

/// Whether `bytes` are a file [`image`] made.
pub fn is_own(bytes: &[u8]) -> bool {
    bytes.get(0x40..0x40 + MARK.len()) == Some(MARK.as_slice()) && bytes.starts_with(b"MZ")
}

/// The system services' numbers in the file of a DLL that has them
/// (NTDLL's `Nt…` and `Zw…`, win32u's): `name`'s is its number in this
/// process (`services`, `nt::exports`) where it has one, else one no
/// service has, the export's own.
fn service(file: &str, name: &str, ordinal: u16, services: &[&str]) -> Option<u32> {
    let stem = file.strip_suffix(".dll").unwrap_or(file);
    if !(stem.eq_ignore_ascii_case("ntdll") || stem.eq_ignore_ascii_case("win32u")) || !(name.starts_with("Nt") || name.starts_with("Zw")) {
        return None;
    }
    Some(services.iter().position(|known| *known == name).map_or(0x1000 + u32::from(ordinal), |number| number as u32))
}

/// OTW's file of its built-in DLL `file` (`version.dll`): a PE32+ image
/// for `machine` (x86-64, ARM64) or a PE32 one for x86, with the code of
/// its exports (`system_exports::stub`: one small stub each, after the
/// routine a 32-bit system service's stub calls), an export directory
/// of `exports` and the version resource `version` (a VS_VERSION_INFO
/// block) as RT_VERSION 1, US English. Its other marks are what
/// Windows' own files have (`xmap2406.c`): a DLL the system places
/// (DYNAMIC_BASE, NX_COMPAT; HIGH_ENTROPY_VA in a 64-bit one), its
/// export directory in a read-only data section.
pub fn image(file: &str, machine: u16, version: &[u8], exports: &[Export], services: &[&str]) -> Vec<u8> {
    let x64 = machine != crate::kernel::pe::IMAGE_FILE_MACHINE_I386;
    let base: u64 = if x64 { 0x1_8000_0000 } else { 0x1000_0000 };
    let pad = |bytes: &mut Vec<u8>, to: usize| bytes.resize(bytes.len().next_multiple_of(to), 0);
    // .text: the service routine (a return), then each export's stub.
    let mut text = system_exports::stub(machine, None, 0).to_vec();
    if machine != crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 {
        text[..6].copy_from_slice(&[0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC]);
    }
    for export in exports {
        let service = export.name.and_then(|name| {
            let arguments = crate::win32::nt::arg_count(name).unwrap_or(0) as u16 * 4;
            Some((service(file, name, export.ordinal, services)?, arguments, base as u32 + TEXT_RVA))
        });
        text.extend_from_slice(&system_exports::stub(machine, service, export.ordinal));
    }
    let code = text.len() as u32;
    let rdata_rva = TEXT_RVA + code.next_multiple_of(SECTION_ALIGNMENT);
    // .rdata: the export directory and what it points at.
    let rdata = system_exports::directory(file, exports, rdata_rva, &|index| TEXT_RVA + system_exports::STUB * (index as u32 + 1));
    let exported = rdata.len() as u32;
    let rsrc_rva = rdata_rva + exported.next_multiple_of(SECTION_ALIGNMENT);
    // .rsrc: type 16 (RT_VERSION), name 1, language 0x409, the block.
    let mut rsrc = Vec::new();
    for (id, target) in [(16u32, 0x8000_0018u32), (1, 0x8000_0030), (0x409, 0x48)] {
        rsrc.extend_from_slice(&[0; 12]);
        rsrc.extend_from_slice(&0u16.to_le_bytes());
        rsrc.extend_from_slice(&1u16.to_le_bytes());
        rsrc.extend_from_slice(&id.to_le_bytes());
        rsrc.extend_from_slice(&target.to_le_bytes());
    }
    for value in [rsrc_rva + 0x58, version.len() as u32, 0, 0] {
        rsrc.extend_from_slice(&value.to_le_bytes());
    }
    rsrc.extend_from_slice(version);
    let resources = rsrc.len() as u32;
    let text_raw = text.len().next_multiple_of(FILE_ALIGNMENT);
    let rdata_raw = rdata.len().next_multiple_of(FILE_ALIGNMENT);
    let rsrc_raw = rsrc.len().next_multiple_of(FILE_ALIGNMENT);
    let size_of_image = rsrc_rva + resources.next_multiple_of(SECTION_ALIGNMENT);

    let mut bytes = vec![0u8; PE_AT];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3C..0x40].copy_from_slice(&(PE_AT as u32).to_le_bytes());
    bytes[0x40..0x40 + MARK.len()].copy_from_slice(MARK);
    bytes[LAYOUT_AT..LAYOUT_AT + 4].copy_from_slice(&LAYOUT.to_le_bytes());
    let u16s = |bytes: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
    let u32s = |bytes: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| bytes.extend_from_slice(&v.to_le_bytes()));
    bytes.extend_from_slice(b"PE\0\0");
    // The file header: machine, three sections, no symbols, the optional
    // header's size, an executable image that is a DLL (large address
    // aware, or for a 32-bit machine).
    u16s(&mut bytes, &[machine, 3]);
    u32s(&mut bytes, &[0, 0, 0]);
    u16s(&mut bytes, &[if x64 { 0xF0 } else { 0xE0 }, if x64 { 0x2022 } else { 0x2102 }]);
    // The optional header.
    u16s(&mut bytes, &[if x64 { 0x20B } else { 0x10B }, 14]);
    u32s(&mut bytes, &[text_raw as u32, (rdata_raw + rsrc_raw) as u32, 0, 0, TEXT_RVA]);
    if x64 {
        bytes.extend_from_slice(&base.to_le_bytes());
    } else {
        // (BaseOfData, then the base.)
        u32s(&mut bytes, &[rdata_rva, base as u32]);
    }
    u32s(&mut bytes, &[SECTION_ALIGNMENT, FILE_ALIGNMENT as u32]);
    // Operating system 6.0, image 10.0, subsystem 6.0.
    u16s(&mut bytes, &[6, 0, 10, 0, 6, 0]);
    u32s(&mut bytes, &[0, size_of_image, HEADERS as u32, 0]);
    // A console DLL; placed by the system, NX compatible.
    u16s(&mut bytes, &[3, if x64 { 0x0160 } else { 0x0140 }]);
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
            0 => u32s(&mut bytes, &[rdata_rva, exported]),
            2 => u32s(&mut bytes, &[rsrc_rva, resources]),
            _ => u32s(&mut bytes, &[0, 0]),
        }
    }
    // The sections: code, executable and readable; initialized data,
    // readable.
    let mut at = HEADERS;
    for (name, rva, size, raw, flags) in [
        (b".text\0\0\0", TEXT_RVA, code, text_raw, 0x6000_0020u32),
        (b".rdata\0\0", rdata_rva, exported, rdata_raw, 0x4000_0040),
        (b".rsrc\0\0\0", rsrc_rva, resources, rsrc_raw, 0x4000_0040),
    ] {
        bytes.extend_from_slice(name);
        u32s(&mut bytes, &[size, rva, raw as u32, at as u32, 0, 0, 0, flags]);
        at += raw;
    }
    pad(&mut bytes, HEADERS);
    bytes.extend_from_slice(&text);
    pad(&mut bytes, FILE_ALIGNMENT);
    bytes.extend_from_slice(&rdata);
    pad(&mut bytes, FILE_ALIGNMENT);
    bytes.extend_from_slice(&rsrc);
    pad(&mut bytes, FILE_ALIGNMENT);
    bytes
}

/// OTW's file of a program in the system folders (`system_programs`):
/// [`image`]'s, as an executable instead of a DLL, with no export
/// directory.
pub fn program_image(file: &str, machine: u16, version: &[u8]) -> Vec<u8> {
    let mut bytes = image(file, machine, version, &[], &[]);
    // IMAGE_FILE_DLL, in the file header's characteristics.
    bytes[PE_AT + 23] &= !0x20;
    // The first data directory: the exports.
    let directories = PE_AT + 24 + if machine == crate::kernel::pe::IMAGE_FILE_MACHINE_I386 { 96 } else { 112 };
    bytes[directories..directories + 8].fill(0);
    bytes
}

/// The system folder and the DLL a full path names, when it is a `.dll`
/// file in one of the system folders itself: (whether the folder is
/// `SysWOW64`, the file's name).
pub(crate) fn system_dll(path: &[u8]) -> Option<(bool, String)> {
    let path = String::from_utf8_lossy(path).replace('/', "\\");
    let (folder, name) = path.rsplit_once('\\')?;
    if !name.to_ascii_lowercase().ends_with(".dll") {
        return None;
    }
    system_folder(folder).map(|wow64| (wow64, name.to_owned()))
}

/// Whether `folder` is one of the system folders: `SysWOW64` (true), or
/// `System32` or `SYSTEM` (false).
fn system_folder(folder: &str) -> Option<bool> {
    let folder = folder.replace('/', "\\");
    if folder.eq_ignore_ascii_case(crt::SYSWOW64) {
        return Some(true);
    }
    ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS\\SYSTEM32"].iter().any(|system| folder.eq_ignore_ascii_case(system)).then_some(false)
}

/// A program names the file `guest` to a file call: when it is a DLL
/// OTW provides, in a system folder (as the process's file system
/// redirector shows it), and the drive has no file of it, OTW's own is
/// written there ([`image`]), for the call to find. A program of
/// Windows 95's kind, whose system has no such files to show, gets
/// none.
pub fn provide(ctx: &ApiContext, guest: &[u8]) {
    let wildcard = guest.iter().rev().take_while(|&&b| b != b'\\' && b != b'/').any(|b| matches!(b, b'*' | b'?'));
    if !wildcard && !guest.len().checked_sub(4).is_some_and(|at| guest[at..].eq_ignore_ascii_case(b".dll")) {
        return;
    }
    {
        let shared = ctx.shared.borrow();
        if !shared.x64 && !shared.needs_nt {
            return;
        }
    }
    let path = crt::Paths::of(ctx).absolute(guest);
    if !wildcard {
        if let Some((wow64, name)) = system_dll(&path) {
            write(ctx, &path, wow64, &name);
        }
        return;
    }
    // A search of the folder with a wildcard: every DLL Windows has
    // there and OTW provides is listed (`xmap2406.c`: `*.dll` lists
    // version.dll before anything named it).
    let Some(cut) = path.iter().rposition(|&b| b == b'\\' || b == b'/') else { return };
    let (folder, pattern) = (&path[..cut], &path[cut + 1..]);
    let Some(wow64) = system_folder(&String::from_utf8_lossy(folder)) else { return };
    for dll in system_exports::dlls().filter(|dll| crate::win32::kernel32::wildcard_match(pattern, dll.as_bytes())) {
        write(ctx, &[folder, b"\\", dll.as_bytes()].concat(), wow64, dll);
    }
}

/// Whether the file `host` is there and needs no writing: any file but
/// OTW's own of an earlier layout or of another machine than `machine`
/// (a drive both an x86-64 and an ARM64 process use: each finds the
/// file of its own kind, #2421).
pub(crate) fn kept(host: &std::path::Path, machine: u16) -> bool {
    use std::io::Read;
    let mut head = [0u8; PE_AT + 6];
    let Ok(mut file) = std::fs::File::open(host) else { return false };
    let read = file.read(&mut head).unwrap_or(0);
    !(is_own(&head[..read]) && (head[LAYOUT_AT..LAYOUT_AT + 4] != LAYOUT.to_le_bytes() || head[PE_AT + 4..] != machine.to_le_bytes()))
}

/// Write OTW's file of the DLL `name` at the guest path `path` (in
/// `SysWOW64`: `wow64`) unless the drive has one.
fn write(ctx: &ApiContext, path: &[u8], wow64: bool, name: &str) {
    let Some(version) = crate::win32::version::system_block(ctx, name) else { return };
    let Some(host) = crt::host_path_to_write(path) else { return };
    let (machine, services) = {
        let shared = ctx.shared.borrow();
        let machine = match (wow64, shared.arm64) {
            (true, _) => crate::kernel::pe::IMAGE_FILE_MACHINE_I386,
            (false, true) => crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64,
            (false, false) => crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64,
        };
        (machine, shared.nt.services.clone())
    };
    crate::win32::slow::io(ctx, || {
        if kept(&host, machine) {
            return;
        }
        if let Some(folder) = host.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let name = name.to_ascii_lowercase();
        let _ = std::fs::write(&host, image(&name, machine, &version, &system_exports::of_machine(&name, machine), &services));
    });
}

/// Whether the guest path `path` (absolute) names a system file a
/// program may read and not change: OTW's own file of a DLL Windows has
/// in its system folder. Windows refuses to open such a file for
/// writing, to delete, rename or replace it, with ERROR_ACCESS_DENIED
/// (`xmap2406.c`, version.dll); a DLL the program brought there itself
/// (none of OTW's own) is the program's. A file `System32` lacks is
/// `SYSTEM`'s of that name (#2548).
pub fn protected(path: &[u8]) -> bool {
    let dll = system_dll(path).is_some_and(|(_, name)| system_exports::in_windows(&name));
    let program = || {
        let path = String::from_utf8_lossy(path).replace('/', "\\");
        path.rsplit_once('\\').is_some_and(|(folder, name)| system_folder(folder).is_some() && crate::win32::system_programs::is_one(name))
    };
    if !dll && !program() {
        return false;
    }
    use std::io::Read;
    let mut head = [0u8; 0x50];
    let there = |path: &[u8]| crt::host_path(path).filter(|host| host.is_file());
    let host = there(path).or_else(|| there(&crt::system32_in_system(path)?));
    host.and_then(|host| std::fs::File::open(host).ok()).is_some_and(|mut file| file.read(&mut head).is_ok_and(|read| is_own(&head[..read])))
}

/// CreateFile's operation on the file at `path` (absolute), `op` as its
/// access and disposition say: a protected file ([`protected`]) asked
/// with a right that changes it is opened to write (and so refused), and
/// one that CREATE_NEW (1) or OPEN_ALWAYS (4) finds there is only read
/// (ERROR_FILE_EXISTS, and opened with ERROR_ALREADY_EXISTS).
pub fn open_op(path: &[u8], op: FileOp, access: u32, writes: bool, disposition: u32) -> FileOp {
    if !protected(path) {
        return op;
    }
    if writes || access & crt::CHANGING_RIGHTS != 0 {
        FileOp::Write
    } else if matches!(disposition, 1 | 4) {
        FileOp::Read
    } else {
        op
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "system_files_tests.rs"]
mod tests;
