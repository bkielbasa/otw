//! The Unicode ("W") half of the Win32 API, on top of the ANSI core.
//!
//! Windows 95 is an ANSI system; programs built for Windows NT/2000/XP call
//! the W functions. As Microsoft's Layer for Unicode did on Windows 9x, a W
//! function here converts its UTF-16 string arguments to ANSI, calls the A
//! function, and converts what it returns back. Windows whose procedures
//! were registered through W functions (`RegisterClassW`,
//! `SetWindowLongW`, `CreateDialogIndirectParamW`, ...) receive their
//! messages with UTF-16 text: [`call_proc`] converts the string parameters
//! of messages around the call.
//!
//! The ANSI code page is Windows-1252. Text a program is given in a code
//! page (WideCharToMultiByte, a typed character, GetWindowTextA, the
//! clipboard's CF_TEXT) has a character the code page lacks as its best
//! fit from Microsoft's tables (ą as 'a'), else `?`, as Windows gives it
//! (#707); the ANSI text OTW holds for itself (`wide_to_ansi`) has `?`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod bestfit;
mod compose;
mod dbcs;
mod dbcs_tables;
mod fold;
mod folding;
mod compat;
mod normalize;
mod idna;
mod idna_tables;
mod punycode;
pub use idna::{convert as idn_convert, Operation as IdnOperation, Refused as IdnRefused};
mod oem;
mod oem_bestfit;
mod multibyte;
mod codepage;
mod text;
mod chars;
mod messages;
mod counts;
mod native;
mod version;
#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod version_tests;
#[cfg(test)]
mod message_tests;
#[cfg(test)]
mod hook_tests;
#[cfg(test)]
mod codepage_tests;
#[cfg(test)]
mod multibyte_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod message_high_tests;
#[cfg(test)]
mod native_high_tests;

pub use dbcs::{dbcs, Dbcs};
pub use folding::fold_string;
pub use normalize::{is_normalized, normalize_into, Failure, Form};
pub use self::{multibyte::*, codepage::*, text::*, chars::*, messages::*, counts::*, native::*, version::*};

use crate::{
    kernel::pe::ImportName,
    win32::{collate, dispatch_with_memory, read_cstr, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

// ── Text ─────────────────────────────────────────────────────────────────

/// The ANSI code page (GetACP): Windows-1252, the code page of an
/// English or Western European system. It stays so whatever layout is on:
/// a layout's own code page is the input code page (`input_code_page`),
/// which only typed characters follow (#696).
pub const ACP: u32 = 1252;

/// The OEM code page (GetOEMCP, CP_OEMCP): 437, an English (US)
/// system's, the code page a console starts in (#787).
pub const OEMCP: u32 = 437;

/// Windows-1252's characters at 0x80-0xFF, as MultiByteToWideChar gives
/// them: its five undefined bytes (0x81, 0x8D, 0x8F, 0x90, 0x9D) as the
/// controls of the same number, as Windows maps them (#695).
const CP1252: [u16; 128] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021,
    0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F,
    0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7,
    0x00A8, 0x00A9, 0x00AA, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF,
    0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF,
    0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5, 0x00C6, 0x00C7,
    0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF,
    0x00D0, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7,
    0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF,
    0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7,
    0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF,
    0x00F0, 0x00F1, 0x00F2, 0x00F3, 0x00F4, 0x00F5, 0x00F6, 0x00F7,
    0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD, 0x00FE, 0x00FF,
];

/// Windows-1250 (Central European: Polish, Czech, Hungarian, ...) at
/// 0x80-0xFF.
const CP1250: [u16; 128] = [
    0x20AC, 0x0081, 0x201A, 0x0083, 0x201E, 0x2026, 0x2020, 0x2021,
    0x0088, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164, 0x017D, 0x0179,
    0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0098, 0x2122, 0x0161, 0x203A, 0x015B, 0x0165, 0x017E, 0x017A,
    0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7,
    0x00A8, 0x00A9, 0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B,
    0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C,
    0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139, 0x0106, 0x00C7,
    0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E,
    0x0110, 0x0143, 0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7,
    0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF,
    0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7,
    0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7,
    0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD, 0x0163, 0x02D9,
];

/// Windows-1251 (Cyrillic: Russian, Ukrainian, Bulgarian, ...) at
/// 0x80-0xFF.
const CP1251: [u16; 128] = [
    0x0402, 0x0403, 0x201A, 0x0453, 0x201E, 0x2026, 0x2020, 0x2021,
    0x20AC, 0x2030, 0x0409, 0x2039, 0x040A, 0x040C, 0x040B, 0x040F,
    0x0452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0098, 0x2122, 0x0459, 0x203A, 0x045A, 0x045C, 0x045B, 0x045F,
    0x00A0, 0x040E, 0x045E, 0x0408, 0x00A4, 0x0490, 0x00A6, 0x00A7,
    0x0401, 0x00A9, 0x0404, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x0407,
    0x00B0, 0x00B1, 0x0406, 0x0456, 0x0491, 0x00B5, 0x00B6, 0x00B7,
    0x0451, 0x2116, 0x0454, 0x00BB, 0x0458, 0x0405, 0x0455, 0x0457,
    0x0410, 0x0411, 0x0412, 0x0413, 0x0414, 0x0415, 0x0416, 0x0417,
    0x0418, 0x0419, 0x041A, 0x041B, 0x041C, 0x041D, 0x041E, 0x041F,
    0x0420, 0x0421, 0x0422, 0x0423, 0x0424, 0x0425, 0x0426, 0x0427,
    0x0428, 0x0429, 0x042A, 0x042B, 0x042C, 0x042D, 0x042E, 0x042F,
    0x0430, 0x0431, 0x0432, 0x0433, 0x0434, 0x0435, 0x0436, 0x0437,
    0x0438, 0x0439, 0x043A, 0x043B, 0x043C, 0x043D, 0x043E, 0x043F,
    0x0440, 0x0441, 0x0442, 0x0443, 0x0444, 0x0445, 0x0446, 0x0447,
    0x0448, 0x0449, 0x044A, 0x044B, 0x044C, 0x044D, 0x044E, 0x044F,
];

/// The upper half of a code page OTW has (1250, 1251, 1253, the OEM ones
/// 437, 850, 852 and 866; any other: 1252).
fn upper_half(code_page: u32) -> &'static [u16; 128] {
    match code_page {
        1250 => &CP1250,
        1251 => &CP1251,
        1253 => &dbcs_tables::CP1253,
        437 => &oem::CP437,
        850 => &oem::CP850,
        852 => &oem::CP852,
        866 => &oem::CP866,
        _ => &CP1252,
    }
}

/// Whether MultiByteToWideChar's MB_ERR_INVALID_CHARS refuses a byte of
/// `code_page`: 1253's 0xAA, 0xD2 and 0xFF, which are no character of it
/// (measured, #915; the other single-byte code pages OTW has refuse
/// none).
pub fn cp_refuses(code_page: u32, byte: u8) -> bool {
    code_page == 1253 && dbcs_tables::REFUSED_1253.contains(&byte)
}

/// A byte of `code_page` as UTF-16 (MultiByteToWideChar of one byte).
pub fn cp_unit(code_page: u32, byte: u8) -> u16 {
    match byte {
        0..=0x7F => u16::from(byte),
        _ => upper_half(code_page)[usize::from(byte - 0x80)],
    }
}

/// MultiByteToWideChar's MB_USEGLYPHCHARS.
pub const MB_USEGLYPHCHARS: u32 = 4;

/// The characters an OEM code page's bytes 0x01-0x1F are drawn as (☺ ☻ ♥
/// ... ▼; 0x7F is ⌂, `GLYPH_7F`): what MultiByteToWideChar gives for them
/// with MB_USEGLYPHCHARS, the same in 437, 850, 852 and 866. Measured on
/// Windows Server 2025 (10.0.26100.34034, windows-oracle run 50305170450,
/// oemfit.py's M lines; the same on Server 2022), #826.
const GLYPHS: [u16; 32] = [
    0x0000, 0x263A, 0x263B, 0x2665, 0x2666, 0x2663, 0x2660, 0x2022, 0x25D8, 0x25CB, 0x25D9, 0x2642, 0x2640, 0x266A, 0x266B, 0x263C,
    0x25BA, 0x25C4, 0x2195, 0x203C, 0x00B6, 0x00A7, 0x25AC, 0x21A8, 0x2191, 0x2193, 0x2192, 0x2190, 0x221F, 0x2194, 0x25B2, 0x25BC,
];
const GLYPH_7F: u16 = 0x2302;

/// Whether `code_page` is one of the OEM code pages OTW has.
fn is_oem(code_page: u32) -> bool {
    matches!(code_page, 437 | 850 | 852 | 866)
}

/// A byte of `code_page` as UTF-16 with MB_USEGLYPHCHARS: an OEM code
/// page's 0x01-0x1F and 0x7F as the characters they are drawn as
/// (`GLYPHS`), every other byte (and code page) as `cp_unit` (#826).
pub fn cp_glyph_unit(code_page: u32, byte: u8) -> u16 {
    match byte {
        0x01..=0x1F if is_oem(code_page) => GLYPHS[usize::from(byte)],
        0x7F if is_oem(code_page) => GLYPH_7F,
        _ => cp_unit(code_page, byte),
    }
}

/// The byte of `code_page` a UTF-16 unit is, if it has one.
pub fn cp_byte(code_page: u32, unit: u16) -> Option<u8> {
    match unit {
        0..=0x7F => Some(unit as u8),
        _ => upper_half(code_page).iter().position(|&c| c == unit).map(|index| 0x80 + index as u8),
    }
}

/// Bytes of `code_page` as UTF-16.
pub fn cp_to_wide(code_page: u32, bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&byte| cp_unit(code_page, byte)).collect()
}

/// The best-fit mappings of `code_page` (`upper_half`'s code pages): the
/// ANSI ones from Microsoft's published tables, the OEM ones and 1253 as
/// measured on real Windows (no published table, #781; #915).
fn best_fits(code_page: u32) -> &'static [(u16, u8)] {
    match code_page {
        1250 => bestfit::BEST_FIT_1250,
        1251 => bestfit::BEST_FIT_1251,
        1253 => dbcs_tables::BEST_FIT_1253,
        437 => oem_bestfit::BEST_FIT_437,
        850 => oem_bestfit::BEST_FIT_850,
        852 => oem_bestfit::BEST_FIT_852,
        866 => oem_bestfit::BEST_FIT_866,
        _ => bestfit::BEST_FIT_1252,
    }
}

/// The byte Windows gives a UTF-16 unit in `code_page` by default
/// (WideCharToMultiByte without WC_NO_BEST_FIT_CHARS, RtlUnicodeToMultiByteN):
/// its own, else its best fit from Microsoft's table (ą as 'a' in 1252,
/// ä as 'a' in 1251, ∞ as '8'), #707. None: '?' (the default character).
pub fn cp_fit_byte(code_page: u32, unit: u16) -> Option<u8> {
    cp_byte(code_page, unit).or_else(|| {
        let table = best_fits(code_page);
        table.binary_search_by_key(&unit, |&(u, _)| u).ok().map(|index| table[index].1)
    })
}

/// UTF-16 as bytes of `code_page`, one for each unit, as Windows converts
/// text a program is given (WideCharToMultiByte with no flags,
/// RtlUnicodeToMultiByteN): a character the code page lacks as its best
/// fit (`cp_fit_byte`), else '?' (each half of a surrogate pair too).
pub fn wide_to_cp(code_page: u32, units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| cp_fit_byte(code_page, unit).unwrap_or(b'?')).collect()
}

// ── Generic wrappers ────────────────────────────────────────────────────

/// How a W function's argument differs from its A function's.
#[derive(Clone, Copy, Debug)]
enum P {
    /// A NUL-terminated input string.
    In(usize),
    /// A NUL-terminated path, passed on in UTF-8 ([`path_arg`]).
    Path(usize),
    /// An input string of `count` characters (or NUL-terminated if -1).
    Counted(usize, usize),
    /// An output buffer whose size in characters is in another argument.
    Out(usize, usize),
}

/// What a W function becomes.
enum Plan {
    /// The A function with converted strings.
    Wrap(&'static str, &'static [P]),
    /// Implemented here, taking this many stack arguments.
    Native(usize),
}

fn plan(name: &str) -> Option<Plan> {
    use P::*;
    use Plan::*;
    Some(match name {
        // KERNEL32
        // Paths pass in UTF-8, whole (#706).
        "CreateFileW" => Wrap("CreateFileA", &[Path(0)]),
        "DeleteFileW" => Wrap("DeleteFileA", &[Path(0)]),
        "CreateDirectoryW" => Wrap("CreateDirectoryA", &[Path(0)]),
        "SetCurrentDirectoryW" => Wrap("SetCurrentDirectoryA", &[Path(0)]),
        "GetCurrentDirectoryW" => Native(2),
        "GetDriveTypeW" => Wrap("GetDriveTypeA", &[In(0)]),
        "GetVolumeInformationW" => Wrap("GetVolumeInformationA", &[In(0), Out(1, 2), Out(6, 7)]),
        "OutputDebugStringW" => Wrap("OutputDebugStringA", &[In(0)]),
        "GlobalAddAtomW" => Wrap("GlobalAddAtomA", &[In(0)]),
        "GlobalFindAtomW" => Wrap("GlobalFindAtomA", &[In(0)]),
        "LoadLibraryW" => Wrap("LoadLibraryA", &[Path(0)]),
        "LoadLibraryExW" => Wrap("LoadLibraryExA", &[Path(0)]),
        "GetTempPathW" => Native(2),
        "GetModuleFileNameW" => Native(3),
        "GetModuleHandleW" => Wrap("GetModuleHandleA", &[Path(0)]),
        "MoveFileExW" => Wrap("MoveFileExA", &[Path(0), Path(1)]),
        // (from, to, progress routine, its data, flags): moved at once.
        "MoveFileWithProgressW" => Wrap("MoveFileWithProgressA", &[Path(0), Path(1)]),
        "GetCompressedFileSizeW" | "SetPriorityClass" => Native(2),
        "FindFirstChangeNotificationW" => Wrap("FindFirstChangeNotificationA", &[Path(0)]),
        "FindNextChangeNotification" | "FindCloseChangeNotification" => Native(1),
        "MoveFileW" => Wrap("MoveFileA", &[Path(0), Path(1)]),
        // (directory, prefix, unique, buffer of MAX_PATH characters)
        "GetTempFileNameW" => Native(4),
        "CopyFileW" => Wrap("CopyFileA", &[Path(0), Path(1)]),
        "GetDateFormatW" => Wrap("GetDateFormatA", &[In(3), Out(4, 5)]),
        "GetTimeFormatW" => Wrap("GetTimeFormatA", &[In(3), Out(4, 5)]),
        "GetSystemDirectoryW" => Wrap("GetSystemDirectoryA", &[Out(0, 1)]),
        "GetWindowsDirectoryW" => Wrap("GetWindowsDirectoryA", &[Out(0, 1)]),
        "GetFileAttributesW" => Wrap("GetFileAttributesA", &[Path(0)]),
        "SetFileAttributesW" => Wrap("SetFileAttributesA", &[Path(0)]),
        "RemoveDirectoryW" => Wrap("RemoveDirectoryA", &[Path(0)]),
        "GetFullPathNameW" | "FindFirstFileW" | "FindNextFileW" | "GetFileAttributesExW"
        | "GetModuleHandleExW" | "GetModuleHandleExA" => Native(match name {
            "GetFullPathNameW" => 4,
            "FindFirstFileW" | "FindNextFileW" => 2,
            _ => 3,
        }),
        "lstrcmpW" | "lstrcmpiW" | "lstrcpyW" | "lstrcatW" => Native(2),
        "lstrcpynW" => Native(3),
        "GetCommandLineW" | "GetEnvironmentStringsW" => Native(0),
        "GetLogicalDriveStringsW" => Native(2),
        "FreeEnvironmentStringsW" | "GetStartupInfoW" | "GetVersionExW" | "GetVersionExA" => Native(1),
        "GetEnvironmentVariableW" | "GetEnvironmentVariableA" => Native(3),
        "SetEnvironmentVariableW" | "SetEnvironmentVariableA" => Native(2),
        "CompareStringW" | "LCMapStringW" | "CompareStringA" | "LCMapStringA" => Native(6),
        "GetStringTypeA" => Native(5),
        "GetStringTypeW" => Native(4),
        "FormatMessageW" => Native(7),
        "WinExec" => Native(2),
        // USER32
        "CreateWindowExW" => Wrap("CreateWindowExA", &[In(1), In(2)]),
        "CreateMDIWindowW" => Wrap("CreateMDIWindowA", &[In(0), In(1)]),
        // (#1057.)
        "DefMDIChildProcW" => Native(4),
        "DefFrameProcW" => Native(5),
        "SetWindowTextW" => Wrap("SetWindowTextA", &[In(1)]),
        "GetWindowTextW" => Wrap("GetWindowTextA", &[Out(1, 2)]),
        "GetWindowTextLengthW" => Wrap("GetWindowTextLengthA", &[]),
        "GetClassNameW" => Wrap("GetClassNameA", &[Out(1, 2)]),
        "SetDlgItemTextW" => Wrap("SetDlgItemTextA", &[In(2)]),
        "GetDlgItemTextW" => Wrap("GetDlgItemTextA", &[Out(2, 3)]),
        "SetPropW" => Wrap("SetPropA", &[In(1)]),
        "GetPropW" => Wrap("GetPropA", &[In(1)]),
        "RemovePropW" => Wrap("RemovePropA", &[In(1)]),
        "UnregisterClassW" => Wrap("UnregisterClassA", &[In(0)]),
        "RegisterWindowMessageW" => Wrap("RegisterWindowMessageA", &[In(0)]),
        "FindWindowW" => Wrap("FindWindowA", &[In(0), In(1)]),
        "WinHelpW" => Wrap("WinHelpA", &[In(1)]),
        "LoadIconW" => Wrap("LoadIconA", &[In(1)]),
        "LoadCursorW" => Wrap("LoadCursorA", &[In(1)]),
        "LoadCursorFromFileW" => Wrap("LoadCursorFromFileA", &[In(0)]),
        "LoadBitmapW" => Wrap("LoadBitmapA", &[In(1)]),
        "LoadImageW" => Wrap("LoadImageA", &[In(1)]),
        "LoadAcceleratorsW" => Wrap("LoadAcceleratorsA", &[In(1)]),
        "DrawTextW" => Wrap("DrawTextA", &[Counted(1, 2)]),
        "DrawTextExW" => Wrap("DrawTextExA", &[Counted(1, 2)]),
        "TabbedTextOutW" => Wrap("TabbedTextOutA", &[Counted(3, 4)]),
        "GetTabbedTextExtentW" => Wrap("GetTabbedTextExtentA", &[Counted(1, 2)]),
        "GetMessageW" => Wrap("GetMessageA", &[]),
        "PeekMessageW" => Wrap("PeekMessageA", &[]),
        "DispatchMessageW" => Wrap("DispatchMessageA", &[]),
        "PostMessageW" => Wrap("PostMessageA", &[]),
        "PostThreadMessageW" => Wrap("PostThreadMessageA", &[]),
        "IsDialogMessageW" => Wrap("IsDialogMessageA", &[]),
        "CallMsgFilterW" => Wrap("CallMsgFilterA", &[]),
        "GetWindowLongW" => Wrap("GetWindowLongA", &[]),
        "CopyAcceleratorTableW" => Wrap("CopyAcceleratorTableA", &[]),
        "TranslateAcceleratorW" => Wrap("TranslateAcceleratorA", &[]),
        "CharNextW" | "CharPrevW" => Native(if name == "CharNextW" { 1 } else { 2 }),
        "CharUpperW" | "CharLowerW" => Native(1),
        "SetWindowLongW" | "CallWindowProcW" | "DefWindowProcW" | "SendMessageW" | "SendDlgItemMessageW"
        | "RegisterClassW" | "RegisterClassExW" | "GetClassInfoW" | "GetClassInfoExW" | "CreateDialogIndirectParamW"
        | "SetWindowsHookExW" | "SystemParametersInfoW" | "GrayStringW" | "DrawStateW" | "GetClassLongW" | "GetClassLongA"
        | "FindWindowExW" | "FindWindowExA" | "MonitorFromWindow" | "GetMonitorInfoW"
        | "GetMonitorInfoA" | "CopyIcon" | "DefDlgProcW" | "DialogBoxIndirectParamW" => Native(match name {
            "CallWindowProcW" | "SendDlgItemMessageW" | "CreateDialogIndirectParamW" | "DialogBoxIndirectParamW" => 5,
            "DefWindowProcW" | "SendMessageW" | "SetWindowsHookExW" | "SystemParametersInfoW" | "FindWindowExW"
            | "FindWindowExA" | "DefDlgProcW" => 4,
            "SetWindowLongW" | "GetClassInfoW" | "GetClassInfoExW" => 3,
            "GrayStringW" => 9,
            "DrawStateW" => 10,
            "GetClassLongW" | "GetClassLongA" | "MonitorFromWindow" | "GetMonitorInfoW" | "GetMonitorInfoA" => 2,
            _ => 1,
        }),
        // GDI32
        "TextOutW" => Wrap("TextOutA", &[Counted(3, 4)]),
        "GetTextExtentPoint32W" => Wrap("GetTextExtentPoint32A", &[Counted(1, 2)]),
        "GetTextExtentPointW" => Wrap("GetTextExtentPointA", &[Counted(1, 2)]),
        "CreateDCW" => Wrap("CreateDCA", &[In(0), In(1), In(2)]),
        "CreateICW" => Wrap("CreateICA", &[In(0), In(1), In(2)]),
        // COMDLG32: CHOOSECOLOR holds no strings the dialog uses.
        "ChooseColorW" => Wrap("ChooseColorA", &[]),
        "CreateFontIndirectW" | "GetObjectW" | "EnumFontFamiliesExW" => {
            Native(if name == "CreateFontIndirectW" { 1 } else if name == "GetObjectW" { 3 } else { 5 })
        }
        // SHLWAPI
        "PathFindFileNameW" | "PathFindExtensionW" | "PathIsUNCW" | "PathStripToRootW" | "PathFileExistsW"
        | "PathRemoveFileSpecW" | "PathAddBackslashW" | "PathQuoteSpacesW" | "PathUnquoteSpacesW" => Native(1),
        "PathAppendW" | "PathCombineW" => Native(if name == "PathAppendW" { 2 } else { 3 }),
        // SHELL32
        "SHGetSpecialFolderLocation" | "SHGetPathFromIDListW" | "SHGetSpecialFolderPathW"
        | "ShellExecuteW" | "SHChangeNotify" | "SHGetFolderPathW" | "ILFree" | "SHAddToRecentDocs" | "SHGetNameFromIDList" => Native(match name {
            "SHGetSpecialFolderLocation" | "SHGetNameFromIDList" => 3,
            "SHGetPathFromIDListW" | "SHAddToRecentDocs" => 2,
            "SHGetSpecialFolderPathW" | "SHChangeNotify" => 4,
            "SHGetFolderPathW" => 5,
            "ShellExecuteW" => 6,
            _ => 1,
        }),
        // OLE32, OLEACC, WINSPOOL
        "CoCreateGuid" => Native(1),
        "LresultFromObject" | "CreateStdAccessibleObject" => Native(if name == "LresultFromObject" { 3 } else { 4 }),
        "OpenPrinterW" | "DocumentPropertiesW" => Native(if name == "OpenPrinterW" { 3 } else { 6 }),
        "GetDefaultPrinterW" => Native(2),
        "EnumPrintersW" => Native(7),
        // COMCTL32
        "InitCommonControlsEx" | "InitCommonControls" => Native(if name == "InitCommonControls" { 0 } else { 1 }),
        _ => return None,
    })
}

/// Argument count of a function implemented here (`None` if not).
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match plan(name)? {
        Plan::Wrap(a_name, _) => super::arg_count(dll, ImportName::named(a_name)),
        Plan::Native(count) => Some(count),
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    if args.len() < count {
        return None;
    }
    match plan(name)? {
        Plan::Wrap(a_name, params) => wrap(ctx, memory, dll, a_name, args, params, count, caller),
        Plan::Native(_) => native(ctx, memory, dll, name, args, count, caller),
    }
}

/// Call `a_name` with the converted arguments, then convert outputs back.
#[allow(clippy::too_many_arguments)]
fn wrap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u32],
    params: &[P],
    count: usize,
    caller: u32,
) -> Option<ApiOutcome> {
    let mut temps = Temps::default();
    // The A function's arguments: on the stack (#394).
    let mut inline = [0u32; 16];
    let mut spilled: Vec<u32> = Vec::new();
    let a_args: &mut [u32] = if args.len() <= inline.len() {
        inline[..args.len()].copy_from_slice(args);
        &mut inline[..args.len()]
    } else {
        spilled.extend_from_slice(args);
        &mut spilled
    };
    let mut outputs = Vec::new();
    // The program's strings and buffers at their whole addresses: a 64-bit
    // program's may be above 4 GiB (#1919).
    let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    // Functions with a window's text: its UTF-16 form passes (#668).
    let keeps_wide = matches!(a_name, "SetWindowTextA" | "SetDlgItemTextA" | "GetWindowTextA" | "GetDlgItemTextA" | "CreateWindowExA");
    // (A volume's label comes back in its UTF-16 form too, #2694.)
    let answers_wide = keeps_wide || a_name == "GetVolumeInformationA";
    let mut offered = None;
    if answers_wide {
        ctx.shared.borrow_mut().gui.wide_reply = None;
    }
    for param in params {
        // Parameters past the arguments the A function reads are absent.
        let highest = match *param {
            P::In(index) | P::Path(index) => index,
            P::Counted(index, length) | P::Out(index, length) => index.max(length),
        };
        if highest >= args.len() {
            continue;
        }
        match *param {
            P::In(index) if keeps_wide && whole(index) >= 0x10000 && (a_name != "CreateWindowExA" || index == 2) => {
                // (A window's text: an EDIT keeps what the code page lacks.)
                let units = read_wstr_at(memory, whole(index));
                let ansi = wide_to_ansi(&units);
                a_args[index] = temps.bytes(ctx, memory, &ansi);
                offered = offer_wide_arg(ctx, &ansi, &units);
            }
            // LoadImageW's name with LR_LOADFROMFILE: a file's path.
            P::In(1) if a_name == "LoadImageA" && args.get(5).is_some_and(|flags| flags & 0x10 != 0) => {
                a_args[1] = path_arg_at(ctx, memory, &mut temps, whole(1));
            }
            P::In(index) => a_args[index] = ansi_arg_at(ctx, memory, &mut temps, whole(index)),
            P::Path(index) => a_args[index] = path_arg_at(ctx, memory, &mut temps, whole(index)),
            P::Counted(index, length) => {
                let va = whole(index);
                if va >= 0x10000 {
                    let units = if args[length] as i32 >= 0 {
                        read_wide_n_at(memory, va, args[length] as usize)
                    } else {
                        read_wstr_at(memory, va)
                    };
                    a_args[index] = temps.bytes(ctx, memory, &wide_to_ansi(&units));
                }
            }
            P::Out(index, size) => {
                if whole(index) != 0 {
                    // The program's count may be anything (#348): the ANSI
                    // copy has room for TEXT_LARGEST characters at most,
                    // and the ANSI function is told so.
                    let capacity = args[size].min(TEXT_LARGEST);
                    a_args[size] = capacity;
                    a_args[index] = temps.zeroed(ctx, memory, capacity + 1);
                    outputs.push((whole(index), a_args[index], capacity));
                }
            }
        }
    }
    if a_name == "CreateWindowExA" {
        // (A Unicode window, #675: CreateWindowExA takes the mark.)
        ctx.shared.borrow_mut().gui.creating_wide = true;
    }
    if matches!(a_name, "GetMessageA" | "PeekMessageA") {
        // (A character message as UTF-16, #691: the A function takes it.)
        ctx.shared.borrow_mut().gui.fetching_wide = true;
    }
    // The A call carries the W call's whole arguments where it passes them
    // on, and its own (the copies, their sizes) where the W function's
    // text is (#2066).
    let a_args: &[u32] = a_args;
    let outcome = if crate::win32::x64::carries_whole(ctx) {
        let mut whole_a = crate::win32::x64::whole_args(ctx, args);
        for param in params {
            let (index, size, highest) = match *param {
                P::In(index) | P::Path(index) => (index, None, index),
                P::Counted(index, length) => (index, None, index.max(length)),
                P::Out(index, size) => (index, Some(size), index.max(size)),
            };
            if highest >= args.len() {
                continue;
            }
            for at in std::iter::once(index).chain(size) {
                whole_a[at] = u64::from(a_args[at]);
            }
        }
        crate::win32::x64::as_call(ctx, &whole_a, || dispatch_with_memory(ctx, memory, dll, ImportName::named(a_name), a_args, caller))
    } else {
        dispatch_with_memory(ctx, memory, dll, ImportName::named(a_name), a_args, caller)
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.creating_wide = false;
        shared.gui.fetching_wide = false;
    }
    restore_wide_arg(ctx, offered);
    let mut outcome = outcome?;
    for (original, temp, capacity) in outputs {
        let ansi = read_cstr(memory, temp);
        if answers_wide && original != 0 && capacity != 0 {
            let mut units = reply_units(ctx, &ansi);
            units.truncate(capacity as usize - 1);
            write_wide_at(memory, original, &units, true);
            continue;
        }
        store_wide_at(memory, original, &ansi, capacity);
    }
    temps.free(ctx);
    outcome.arg_count = count;
    Some(outcome)
}

/// Call the A function `a_name`, which gives a path in its argument
/// `buffer` (with room for as many bytes as its argument `size` says):
/// its value, and the path as UTF-16. The call is OTW's own, so the path
/// comes in UTF-8, whole (`crt::PathText`, #706); the buffer is OTW's,
/// with room for the longest.
///
/// `args` are the A call's own, whole: it is made with them as its whole
/// arguments (`x64::as_call`), not with the W call's. With the program's
/// in place, an argument of its own that it gives as 0 (GetFullPathNameW's
/// lpFilePart, which it writes itself) was taken by the A function for the
/// program's pointer at that place when the pointer's low half was 0 (one
/// at 0x8_0000_0000): it wrote a pointer into OTW's buffer there, also
/// where the W call writes none.
#[allow(clippy::too_many_arguments)]
fn a_path_out(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u64],
    buffer: usize,
    size: Option<usize>,
    caller: u32,
) -> (u32, Vec<u16>) {
    let mut temps = Temps::default();
    let room = TEXT_LARGEST * 3 + 1;
    let block = temps.alloc(ctx, room);
    let _ = memory.write_bytes(block, &[0]);
    let mut whole = args.to_vec();
    whole[buffer] = u64::from(block);
    if let Some(size) = size {
        whole[size] = u64::from(room);
    }
    let a_args: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    let value = crate::win32::x64::as_call(ctx, &whole, || call_a(ctx, memory, dll, a_name, &a_args, caller));
    let path = crate::win32::crt::path_wide(&read_cstr(memory, block));
    temps.free(ctx);
    (value, path)
}

/// A path a W function gives in `buffer`, which has room for `capacity`
/// characters: its length when it fits (written, with its NUL), else the
/// room it needs, NUL included (nothing written), as GetCurrentDirectoryW,
/// GetTempPathW and GetFullPathNameW give it.
/// `buffer` is the program's whole address (#1919).
pub fn give_path(memory: &mut dyn GuestMemory, buffer: u64, capacity: u32, path: &[u16]) -> u32 {
    if buffer != 0 && (path.len() as u32) < capacity {
        write_wide_at(memory, buffer, path, true);
        path.len() as u32
    } else {
        path.len() as u32 + 1
    }
}

/// A WIN32_FIND_DATAW: the fields before the names (`head`, 44 bytes, as
/// WIN32_FIND_DATAA has them), the name (MAX_PATH characters) and its
/// alternate name (14).
pub fn find_data_wide(head: &[u8], name: &[u16], short: &[u16]) -> Vec<u8> {
    let mut data = head.to_vec();
    data.resize(44, 0);
    let mut names = [0u16; 274];
    let kept = name.len().min(259);
    names[..kept].copy_from_slice(&name[..kept]);
    let short = &short[..short.len().min(13)];
    names[260..260 + short.len()].copy_from_slice(short);
    data.extend(names.iter().flat_map(|unit| unit.to_le_bytes()));
    data
}

/// The A function `a_name` called with `args`: OTW's own call, whose
/// whole arguments are none (all narrow), or the W call's when `args` is
/// the W call's own list (`x64::own_call`, #2066).
fn call_a(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    a_name: &'static str,
    args: &[u32],
    caller: u32,
) -> u32 {
    dispatch_with_memory(ctx, memory, dll, ImportName::named(a_name), args, caller)
        .map(|outcome| outcome.value)
        .unwrap_or(0)
}

/// [`call_a`] with whole arguments: `whole` (the W call's passed on, or
/// OTW's own), the A function's narrow ones their low halves.
fn call_a_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, a_name: &'static str, whole: &[u64], caller: u32) -> u32 {
    // (On the stack: a message's relay is made often, #390.)
    let mut low = [0u32; 12];
    for (slot, &value) in low.iter_mut().zip(whole) {
        *slot = value as u32;
    }
    let narrow = &low[..whole.len().min(low.len())];
    crate::win32::x64::as_call(ctx, whole, || call_a(ctx, memory, dll, a_name, narrow, caller))
}

fn set_last_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// CompareString, lstrcmp, LCMapString(LCMAP_SORTKEY), CompareStringOrdinal
/// and FindNLSString as 32- and 64-bit programs call them (#700): what
/// COLLATE.EXE and COLLATE32.EXE (collate.c until #1048) check when
/// they are run (on Windows too), without the programs: the
/// `collate_guest_*` tests hold all of their tables.
#[cfg(test)]
mod nls_api_tests;

/// WCTOMB.EXE and WCTOMB32.EXE's conversions (scripts/guests/wctomb.c;
/// #707, #781, #787, #823, #826) line by line, without the programs:
/// every WideCharToMultiByte, MultiByteToWideChar, CharToOem and OemToChar
/// call the guest makes, as a 32- and a 64-bit program makes it, saying
/// what the guest says. The lines are what Windows prints for the same
/// program (scripts/windows-oracle/guests.py).
#[cfg(test)]
mod wctomb_guest;
