//! What OTW's own file of a system DLL exports (#2406).
//!
//! A program reads a system DLL from the disk to walk its export table
//! itself: a hook engine comparing the file with the loaded image, a
//! launcher looking a function's code up, `LoadLibraryEx(…,
//! LOAD_LIBRARY_AS_DATAFILE)` and a walk of the view by hand
//! (GetProcAddress answers ERROR_MOD_NOT_FOUND for such a handle on
//! Windows: `scripts/windows-oracle/xmap2406.c`). So OTW's file
//! (`system_files`) has a real export directory: the functions OTW
//! implements of the DLL (`system_exports.txt`, generated from OTW's
//! sources by `scripts/api-inventory.py own-exports`), under their names
//! and ordinals, the names sorted as a linker sorts them, each with a
//! small stub of its own in the file's code section, and a forwarder
//! string where the function is NTDLL's on Windows and OTW has that one
//! ([`FORWARDS`], as measured). No byte of it is from a Windows file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const LIST: &str = include_str!("system_exports.txt");

/// One export of a DLL's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    pub ordinal: u16,
    /// None: exported by ordinal only.
    pub name: Option<&'static str>,
    /// `DLL.Name`, for an export that is another DLL's function.
    pub forward: Option<&'static str>,
}

/// The exports Windows forwards to NTDLL, among those the probe asked
/// (`xmap2406.c`, `testdata/xmap2406-windows.txt`): (DLL, name, where).
const FORWARDS: &[(&str, &str, &str)] = &[
    ("kernel32.dll", "AddVectoredExceptionHandler", "NTDLL.RtlAddVectoredExceptionHandler"),
    ("kernel32.dll", "RemoveVectoredExceptionHandler", "NTDLL.RtlRemoveVectoredExceptionHandler"),
    ("kernel32.dll", "AddVectoredContinueHandler", "NTDLL.RtlAddVectoredContinueHandler"),
    ("kernel32.dll", "RemoveVectoredContinueHandler", "NTDLL.RtlRemoveVectoredContinueHandler"),
    ("kernel32.dll", "HeapAlloc", "NTDLL.RtlAllocateHeap"),
    ("kernelbase.dll", "AddVectoredExceptionHandler", "NTDLL.RtlAddVectoredExceptionHandler"),
    ("kernelbase.dll", "RemoveVectoredExceptionHandler", "NTDLL.RtlRemoveVectoredExceptionHandler"),
    ("kernelbase.dll", "AddVectoredContinueHandler", "NTDLL.RtlAddVectoredContinueHandler"),
    ("kernelbase.dll", "RemoveVectoredContinueHandler", "NTDLL.RtlRemoveVectoredContinueHandler"),
    ("kernelbase.dll", "HeapAlloc", "NTDLL.RtlAllocateHeap"),
    ("kernelbase.dll", "HeapFree", "NTDLL.RtlFreeHeap"),
    ("kernelbase.dll", "ExitProcess", "NTDLL.RtlExitUserProcess"),
    ("user32.dll", "DefWindowProcW", "NTDLL.NtdllDefWindowProc_W"),
    ("advapi32.dll", "EventRegister", "ntdll.EtwEventRegister"),
];

/// The list's part of `dll` (`version.dll`, any case): its lines.
fn section(dll: &str) -> Option<&'static str> {
    LIST.split("\n[").skip(1).find_map(|part| {
        let (name, lines) = part.split_once("]\n").unwrap_or((part.trim_end().trim_end_matches(']'), ""));
        name.eq_ignore_ascii_case(dll).then_some(lines)
    })
}

/// Whether Windows has `dll` in its system folder (and OTW provides it):
/// a file of the system's, which a program may read and not change.
pub fn in_windows(dll: &str) -> bool {
    section(dll).is_some()
}

/// The DLLs of the list, in lower case.
pub fn dlls() -> impl Iterator<Item = &'static str> {
    LIST.split("\n[").skip(1).filter_map(|part| part.split(']').next())
}

/// (Ordinal, name) of each function OTW implements of `dll`, as the
/// 64-bit DLL has them or (`pe32`) the 32-bit one: a line is `ordinal
/// name`, with the 32-bit DLL's ordinal after it where that is another
/// (`-` there or for the first word: that DLL has not the function).
fn listed(dll: &str, pe32: bool) -> Vec<(u16, Option<&'static str>)> {
    let Some(lines) = section(dll) else { return Vec::new() };
    let mut found: Vec<(u16, Option<&'static str>)> = lines
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let (wide, name, narrow) = (words.next()?, words.next(), words.next());
            let ordinal = if pe32 { narrow.unwrap_or(wide) } else { wide };
            Some((ordinal.parse().ok()?, name))
        })
        .collect();
    // (The 32-bit ordinals are in the 64-bit ones' order.)
    found.sort_by_key(|(ordinal, _)| *ordinal);
    found
}

/// Whether OTW's 64-bit file of `dll`, or (`pe32`) its 32-bit one,
/// exports `name`.
pub fn has(dll: &str, name: &str, pe32: bool) -> bool {
    listed(dll, pe32).iter().any(|(_, export)| *export == Some(name))
}

/// The DLLs whose named functions are served by their ordinals too, from
/// the list: import libraries bind some of them so. `d2d1.lib` has
/// `D2D1CreateFactory` as ordinal 1 and `winspool.lib`
/// `GetDefaultPrinterW` as 203 (LibreOffice, #2714).
const BY_ORDINAL: &[&str] = &["d2d1.dll", "dwrite.dll", "d3d11.dll", "dxgi.dll", "winspool.drv"];

/// The function a [`BY_ORDINAL`] DLL has at `ordinal`, if OTW serves it:
/// in the 64-bit DLL or (`pe32`) the 32-bit one, which for DXGI's
/// factories differ (CreateDXGIFactory is 10 in one and 12 in the other).
pub fn named_at(dll: &str, ordinal: u16, pe32: bool) -> Option<&'static str> {
    if !BY_ORDINAL.iter().any(|known| known.eq_ignore_ascii_case(dll)) {
        return None;
    }
    listed(dll, pe32).into_iter().find(|(at, _)| *at == ordinal)?.1
}

/// What OTW's 64-bit file of `dll` exports: nothing for a DLL Windows
/// has not, or one OTW has no function of.
pub fn of(dll: &str) -> Vec<Export> {
    of_width(dll, false)
}

/// What OTW's file of `dll` for `machine` exports: the 32-bit DLL's
/// functions under its ordinals for x86 (#2421), else as [`of`].
pub fn of_machine(dll: &str, machine: u16) -> Vec<Export> {
    of_width(dll, machine == crate::kernel::pe::IMAGE_FILE_MACHINE_I386)
}

fn of_width(dll: &str, pe32: bool) -> Vec<Export> {
    let ntdll = listed("ntdll.dll", pe32);
    listed(dll, pe32)
        .into_iter()
        .map(|(ordinal, name)| {
            let forward = name.and_then(|name| {
                let (_, _, target) = FORWARDS.iter().find(|(from, export, _)| from.eq_ignore_ascii_case(dll) && *export == name)?;
                // (Only to a function OTW's NTDLL has.)
                let function = target.rsplit('.').next()?;
                ntdll.iter().any(|(_, known)| *known == Some(function)).then_some(*target)
            });
            Export { ordinal, name, forward }
        })
        .collect()
}

/// The export directory of `file` for the image address `rva`, with
/// everything it points at (the three tables, the names, the forwarder
/// strings), all inside the directory's range as a forwarder has to be:
/// `code(i)` is the address of export `i`'s code.
pub fn directory(file: &str, exports: &[Export], rva: u32, code: &dyn Fn(usize) -> u32) -> Vec<u8> {
    let base = exports.iter().map(|e| u32::from(e.ordinal)).min().unwrap_or(1);
    let functions = exports.iter().map(|e| u32::from(e.ordinal) - base + 1).max().unwrap_or(0);
    let mut named: Vec<(&str, u16)> = exports.iter().filter_map(|e| Some((e.name?, (u32::from(e.ordinal) - base) as u16))).collect();
    named.sort_unstable();
    let function_table = 40;
    let name_table = function_table + 4 * functions as usize;
    let ordinal_table = name_table + 4 * named.len();
    let mut bytes = vec![0u8; (ordinal_table + 2 * named.len()).next_multiple_of(4)];
    let put = |bytes: &mut Vec<u8>, at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let text = |bytes: &mut Vec<u8>, text: &str| {
        let at = rva + bytes.len() as u32;
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
        at
    };
    let dll_name = text(&mut bytes, file);
    for (index, (name, function)) in named.iter().enumerate() {
        let at = text(&mut bytes, name);
        put(&mut bytes, name_table + 4 * index, at);
        bytes[ordinal_table + 2 * index..ordinal_table + 2 * index + 2].copy_from_slice(&function.to_le_bytes());
    }
    for (index, export) in exports.iter().enumerate() {
        let address = match export.forward {
            Some(target) => text(&mut bytes, target),
            None => code(index),
        };
        put(&mut bytes, function_table + 4 * (u32::from(export.ordinal) - base) as usize, address);
    }
    let tables = [rva + function_table as u32, rva + name_table as u32, rva + ordinal_table as u32];
    for (at, value) in [(12, dll_name), (16, base), (20, functions), (24, named.len() as u32), (28, tables[0]), (32, tables[1]), (36, tables[2])] {
        put(&mut bytes, at, value);
    }
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

/// The size of each export's code in the file.
pub const STUB: u32 = 16;

/// The code of an export in the file, for `machine`: a system service's
/// (`service`: its number, the bytes of its arguments, the address of the
/// file's service routine) is the stub NTDLL's image has in a process
/// (`nt::exports`: `mov r10, rcx; mov eax, n; syscall; ret`, or WOW64's
/// `mov eax, n; mov edx, routine; call edx; ret 4n`), which is what a
/// program reads a service's number from; any other is `mov eax,
/// ordinal; ret` (ARM64: `mov w0, #ordinal; ret`), so that no two exports
/// have the same bytes.
pub fn stub(machine: u16, service: Option<(u32, u16, u32)>, ordinal: u16) -> [u8; STUB as usize] {
    let mut code = Vec::with_capacity(STUB as usize);
    match (machine, service) {
        (crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64, _) => {
            code.extend_from_slice(&(0x5280_0000u32 | u32::from(ordinal) << 5).to_le_bytes());
            code.extend_from_slice(&0xD65F_03C0u32.to_le_bytes());
            code.extend_from_slice(&0xD420_0000u32.to_le_bytes());
            code.extend_from_slice(&0xD420_0000u32.to_le_bytes());
        }
        (crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64, Some((number, _, _))) => {
            code.extend_from_slice(&[0x4C, 0x8B, 0xD1, 0xB8]);
            code.extend_from_slice(&number.to_le_bytes());
            code.extend_from_slice(&[0x0F, 0x05, 0xC3]);
        }
        (_, Some((number, arguments, routine))) => {
            code.push(0xB8);
            code.extend_from_slice(&number.to_le_bytes());
            code.push(0xBA);
            code.extend_from_slice(&routine.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD2, 0xC2]);
            code.extend_from_slice(&arguments.to_le_bytes());
        }
        (_, None) => {
            code.push(0xB8);
            code.extend_from_slice(&u32::from(ordinal).to_le_bytes());
            code.push(0xC3);
        }
    }
    code.resize(STUB as usize, 0xCC);
    code.try_into().unwrap_or([0xCC; STUB as usize])
}

#[cfg(all(test, feature = "std"))]
#[path = "system_exports_tests.rs"]
pub(crate) mod tests;
