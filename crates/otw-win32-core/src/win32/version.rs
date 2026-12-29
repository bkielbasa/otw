//! VERSION.DLL: reading the version resource of a file on drive C:.
//!
//! The version block is copied as stored (32-bit files keep it in UTF-16);
//! `VerQueryValueA` answers `\` with the fixed file information, and
//! `\VarFileInfo\Translation` and `\StringFileInfo\<lang>\<name>` with the
//! value, strings converted to ANSI.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{crt, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// A program file's version (VS_FIXEDFILEINFO's file version), from its
/// bytes.
pub fn file_version_of(bytes: &[u8]) -> Option<[u32; 4]> {
    image_file_version(&crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?)
}

/// [`file_version_of`] an image already parsed.
pub fn image_file_version(image: &crate::kernel::pe::PeImage) -> Option<[u32; 4]> {
    let info = crate::kernel::resources::find(image, 16, Some(1))?;
    let at = info.windows(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes())?;
    let u32_at = |o: usize| info.get(at + o..at + o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (ms, ls) = (u32_at(8)?, u32_at(12)?);
    Some([ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF])
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetFileVersionInfoSizeA" | "GetFileVersionInfoSizeW" => 2,
        "GetFileVersionInfoSizeExA" | "GetFileVersionInfoSizeExW" => 3,
        "GetFileVersionInfoExA" | "GetFileVersionInfoExW" => 5,
        "GetFileVersionInfoA" | "GetFileVersionInfoW" | "VerQueryValueA" | "VerQueryValueW" => 4,
        "VerFindFileA" | "VerInstallFileA" => 8,
        "VerLanguageNameA" | "VerLanguageNameW" => 3,
        _ => return None,
    })
}

/// Whether `name` of `dll` is one of these functions that KERNEL32 (and
/// KERNELBASE) exports itself: VerLanguageName is KERNEL32's on Windows,
/// VERSION.dll only forwarding it, and .NET's FileVersionInfo imports it
/// from KERNEL32 (ILSpy's about page, #58).
pub fn kernel32_own(dll: &str, name: &str) -> bool {
    matches!(name, "VerLanguageNameA" | "VerLanguageNameW")
        && (dll.eq_ignore_ascii_case("kernel32.dll") || dll.eq_ignore_ascii_case("kernelbase.dll") || dll.eq_ignore_ascii_case("kernel32"))
}

/// The name VerLanguageName gives a language identifier, as an English
/// Windows 11 names it (testdata/netfx443-windows.txt); a language not
/// listed is named as neutral.
fn language_name(lang: u32) -> &'static str {
    match lang & 0xFFFF {
        0x0400 => "Process Default Language",
        0x007F => "Invariant Language (Invariant Country)",
        0x0401 => "Arabic (Saudi Arabia)",
        0x0404 => "Chinese (Traditional, Taiwan)",
        0x0405 => "Czech (Czechia)",
        0x0406 => "Danish (Denmark)",
        0x0407 => "German (Germany)",
        0x0408 => "Greek (Greece)",
        0x0409 => "English (United States)",
        0x040B => "Finnish (Finland)",
        0x040C => "French (France)",
        0x040D => "Hebrew (Israel)",
        0x040E => "Hungarian (Hungary)",
        0x0410 => "Italian (Italy)",
        0x0411 => "Japanese (Japan)",
        0x0412 => "Korean (Korea)",
        0x0413 => "Dutch (Netherlands)",
        0x0414 => "Norwegian Bokmål (Norway)",
        0x0415 => "Polish (Poland)",
        0x0416 => "Portuguese (Brazil)",
        0x0419 => "Russian (Russia)",
        0x041D => "Swedish (Sweden)",
        0x041F => "Turkish (Türkiye)",
        0x0804 => "Chinese (Simplified, Mainland China)",
        0x0809 => "English (United Kingdom)",
        0x0816 => "Portuguese (Portugal)",
        0x0C0A => "Spanish (Spain, International Sort)",
        _ => "Language Neutral",
    }
}

/// "VS_VERSION_INFO" in UTF-16.
fn signature() -> Vec<u8> {
    "VS_VERSION_INFO".bytes().flat_map(|b| [b, 0]).collect()
}

/// The version block of a PE file.
fn version_block(bytes: &[u8]) -> Option<Vec<u8>> {
    let at = bytes.windows(30).position(|w| w == signature().as_slice())?;
    let start = at.checked_sub(6)?;
    let length = u16::from_le_bytes([bytes[start], bytes[start + 1]]) as usize;
    bytes.get(start..start + length).map(<[u8]>::to_vec)
}

/// A file's path: UTF-8, whole from a W caller, from the code page from
/// an A one (#706).
fn path_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u8> {
    if wide {
        crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        crt::read_path_at(ctx, memory, va)
    }
}

/// ERROR_FILE_NOT_FOUND.
const NOT_FOUND: u32 = 2;
/// ERROR_RESOURCE_DATA_NOT_FOUND: a file with no version block, or no name.
const NO_VERSION: u32 = 1812;

/// A file's version block, or the error Windows gives (`qt1916-windows.txt`,
/// #1916). A name with no folder is looked for as a DLL loaded as a data
/// file is (`module::find_data_file`): OBS Studio asks for "msvcp140.dll",
/// which is in the system folder, and gave up when OTW looked in the
/// current folder alone.
///
/// A file with its version in several languages, or in its satellites,
/// gives the one found for `thread` and GetFileVersionInfoEx's `flags`
/// (`version_lang`, #2483).
fn file_block(ctx: &ApiContext, thread: u32, path: &[u8], flags: u32) -> Result<Vec<u8>, u32> {
    if path.is_empty() {
        return Err(NO_VERSION);
    }
    let bytes = if path.iter().any(|&b| matches!(b, b'\\' | b'/' | b':')) {
        match crt::host_path_in(ctx, path).filter(|host| host.is_file()) {
            Some(host) => {
                let bytes = std::fs::read(host).map_err(|_| NOT_FOUND)?;
                // OTW's own file of a DLL it provides (`system_files`,
                // #2349): the block as this process is told its system.
                // A program's (`system_programs`) is the file's own.
                if crate::win32::system_files::is_own(&bytes) && !names_a_program(path) {
                    return system_dll_in_folder(ctx, path).and_then(|name| system_block(ctx, &name)).ok_or(NOT_FOUND);
                }
                std::sync::Arc::new(bytes)
            }
            None => return system_dll_in_folder(ctx, path).and_then(|name| system_block(ctx, &name)).ok_or(NOT_FOUND),
        }
    } else {
        let name = String::from_utf8_lossy(path).into_owned();
        match crate::win32::module::find_data_file(ctx, &name) {
            Some((_, bytes)) => bytes,
            None => return system_block(ctx, &name).ok_or(NOT_FOUND),
        }
    };
    match crate::win32::version_lang::block(ctx, thread, path, &bytes, flags) {
        Some(found) => found,
        None => version_block(&bytes).ok_or(NO_VERSION),
    }
}

/// Whether `path`'s file is one of `system_programs`'.
fn names_a_program(path: &[u8]) -> bool {
    let name = path.rsplit(|&b| b == b'\\' || b == b'/').next().unwrap_or(path);
    crate::win32::system_programs::is_one(&String::from_utf8_lossy(name))
}

/// The DLL a path in a system folder names (`C:\Windows\System32\x.dll`;
/// `SYSTEM` is the folder OTW tells 64-bit programs), for
/// [`system_block`]. (Windows answers such a path of kernel32.dll with a
/// file version of 6.2 to a program with no manifest, unlike the bare
/// name: not done here.)
fn system_dll_in_folder(ctx: &ApiContext, path: &[u8]) -> Option<String> {
    let path = String::from_utf8_lossy(&crt::absolute(ctx, path)).replace('/', "\\");
    let (folder, name) = path.rsplit_once('\\')?;
    ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSWOW64"]
        .iter()
        .any(|system| folder.eq_ignore_ascii_case(system))
        .then(|| name.to_owned())
}

/// A version node: wLength, wValueLength, wType (1 for text), its key in
/// UTF-16, the value and the children, each on 32 bits.
pub(crate) fn node(key: &str, value: &[u8], value_length: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let pad = |bytes: &mut Vec<u8>| bytes.resize(bytes.len().next_multiple_of(4), 0);
    let mut bytes = vec![0u8; 6];
    bytes.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    pad(&mut bytes);
    bytes.extend_from_slice(value);
    for child in children {
        pad(&mut bytes);
        bytes.extend_from_slice(child);
    }
    let length = bytes.len() as u16;
    bytes[0..2].copy_from_slice(&length.to_le_bytes());
    bytes[2..4].copy_from_slice(&value_length.to_le_bytes());
    bytes[4..6].copy_from_slice(&u16::from(text).to_le_bytes());
    bytes
}

/// The version block of one of OTW's own system DLLs, which has no file:
/// laid out as Windows' (`ver2046.c`, testdata/ver2046-windows.txt, #2046:
/// kernel32, kernelbase, ntdll and user32 alike): file and product
/// version the system's (Windows': its build's and the file's revision;
/// OTW's: its version, revision 0), flags mask 0x3F, no flags,
/// VOS_NT_WINDOWS32, VFT_DLL, no date; one translation, US English and
/// Unicode (040904b0), with the eight usual strings (OTW's own words).
/// Chromium reads kernel32.dll's (else kernelbase.dll's) and stops
/// without (`base::win::OSInfo`). None for a DLL OTW does not provide.
pub(crate) fn system_block(ctx: &ApiContext, name: &str) -> Option<Vec<u8>> {
    crate::win32::dlls::builtin_dll(name).then(|| block_for(crate::win32::unicode::os_version(ctx), name))
}

/// [`system_block`] of the file `name` (a DLL's, with `.dll` or without,
/// or a program's of `system_programs`, whose file has it, #2741) on the
/// Windows `os`.
pub(crate) fn block_for(os: crate::win32::unicode::OsVersion, name: &str) -> Vec<u8> {
    let (ms, ls) = ((os.major << 16) | os.minor, os.build << 16);
    let lower = name.to_ascii_lowercase();
    let program = crate::win32::system_programs::is_one(&lower);
    let file = if program || lower.ends_with(".dll") { lower } else { format!("{lower}.dll") };
    let stem = file.trim_end_matches(".dll").trim_end_matches(".exe").to_owned();
    // VFT_APP, VFT_DLL.
    let file_type = if program { 1 } else { 2 };
    let mut fixed = Vec::with_capacity(52);
    for word in [0xFEEF_04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, file_type, 0, 0, 0] {
        fixed.extend_from_slice(&u32::to_le_bytes(word));
    }
    let version = format!("{}.{}.{}.0", os.major, os.minor, os.build);
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "OTW".to_owned()),
        ("FileDescription", format!("OTW {file}")),
        ("FileVersion", version.clone()),
        ("InternalName", stem),
        ("LegalCopyright", "OTW contributors".to_owned()),
        ("OriginalFilename", file.clone()),
        ("ProductName", "OTW".to_owned()),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(key, value)| {
        let text: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        node(key, &text, (text.len() / 2) as u16, true, &[])
    })
    .collect();
    let table = node("040904b0", &[], 0, true, &strings);
    let string_info = node("StringFileInfo", &[], 0, true, &[table]);
    let translation = node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let var_info = node("VarFileInfo", &[], 0, true, &[translation]);
    node("VS_VERSION_INFO", &fixed, 52, false, &[string_info, var_info])
}

/// A child block of `block` (a version structure) by key, as (start, length,
/// value offset, value length, type).
fn children(block: &[u8]) -> Vec<(String, usize, usize)> {
    // Header: wLength, wValueLength, wType, key (UTF-16, NUL), padding, value.
    let mut list = Vec::new();
    let header = |at: usize| -> Option<(usize, usize, String, usize)> {
        let length = u16::from_le_bytes([*block.get(at)?, *block.get(at + 1)?]) as usize;
        let mut key = String::new();
        let mut cursor = at + 6;
        while cursor + 1 < block.len() {
            let unit = u16::from_le_bytes([block[cursor], block[cursor + 1]]);
            cursor += 2;
            if unit == 0 {
                break;
            }
            key.push(char::from_u32(unit as u32).unwrap_or('?'));
        }
        let value = (cursor + 3) & !3;
        Some((length, value, key, cursor))
    };
    let Some((length, value, _, _)) = header(0) else {
        return list;
    };
    let value_length = u16::from_le_bytes([block[2], block[3]]) as usize;
    let mut at = (value + value_length + 3) & !3;
    while at + 6 < length.min(block.len()) {
        let Some((child_length, _, key, _)) = header(at) else { break };
        if child_length == 0 {
            break;
        }
        list.push((key, at, child_length));
        at = (at + child_length + 3) & !3;
    }
    list
}

/// Find a value by path: (offset of the value in `block`, value length in
/// bytes, is text).
fn query(block: &[u8], path: &str) -> Option<(usize, usize, bool)> {
    let mut start = 0;
    let mut length = block.len();
    for part in path.split('\\').filter(|p| !p.is_empty()) {
        let sub = &block[start..start + length];
        let (_, at, child) = children(sub).into_iter().find(|(key, _, _)| key.eq_ignore_ascii_case(part))?;
        start += at;
        length = child;
    }
    let sub = &block[start..start + length];
    let value_length = u16::from_le_bytes([sub[2], sub[3]]) as usize;
    let text = u16::from_le_bytes([sub[4], sub[5]]) == 1;
    let mut cursor = 6;
    while cursor + 1 < sub.len() && (sub[cursor] != 0 || sub[cursor + 1] != 0) {
        cursor += 2;
    }
    let value = (cursor + 2 + 3) & !3;
    // Text lengths count characters.
    let bytes = if text { value_length * 2 } else { value_length };
    Some((start + value, bytes, text))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    answer(ctx, memory, name, args, crate::win32::version_lang::PLAIN)
}

/// [`dispatch`] with the flags of the Ex forms (FILE_VER_GET_LOCALISED,
/// FILE_VER_GET_NEUTRAL: which language's block, `version_lang`).
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], flags: u32) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // The Ex forms take flags first.
    if let Some(plain) = name.strip_prefix("GetFileVersionInfo").and_then(|rest| rest.strip_prefix("SizeEx").map(|w| ("GetFileVersionInfoSize", w)).or_else(|| rest.strip_prefix("Ex").map(|w| ("GetFileVersionInfo", w)))) {
        let plain = format!("{}{}", plain.0, plain.1);
        // (The plain form's arguments whole, at their own places.)
        let whole = crate::win32::x64::whole_args(ctx, args);
        let flags = args.first().copied().unwrap_or(0);
        let outcome = crate::win32::x64::with_whole(ctx, whole.get(1..).unwrap_or_default(), || answer(ctx, memory, &plain, args.get(1..).unwrap_or_default(), flags))?;
        return Some(ApiOutcome::new(outcome.value, count));
    }
    let thread = memory.current_thread();
    let wide = name.ends_with('W');
    // A 64-bit program's names, blocks and buffers whole: Chromium's
    // (VS Code's) are above 4 GiB (#2046).
    let a = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let value = match name {
        "GetFileVersionInfoSizeA" | "GetFileVersionInfoSizeW" => {
            let path = path_arg(ctx, memory, a(0), wide);
            let block = file_block(ctx, thread, &path, flags);
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] version of {:?}: {:?}", String::from_utf8_lossy(&path), block.as_ref().map(Vec::len));
            }
            if a(1) != 0 {
                let _ = memory.write_u32_at(a(1), 0);
            }
            // Found, the last error is 0.
            let (size, error) = match block {
                Ok(block) => (block.len() as u32, 0),
                Err(error) => (0, error),
            };
            ctx.shared.borrow_mut().last_error = error;
            size
        }
        "GetFileVersionInfoA" | "GetFileVersionInfoW" => {
            // (path, handle, size, buffer)
            let path = path_arg(ctx, memory, a(0), wide);
            match file_block(ctx, thread, &path, flags) {
                Ok(block) => {
                    let length = block.len().min(args[2] as usize);
                    let _ = memory.write_bytes_at(a(3), &block[..length]);
                    1
                }
                Err(error) => {
                    ctx.shared.borrow_mut().last_error = error;
                    0
                }
            }
        }
        // (language, buffer, its length in characters): the characters
        // copied, at most length - 1 and a NUL; with no buffer, 0.
        "VerLanguageNameA" | "VerLanguageNameW" => {
            let name = language_name(args[0]);
            let units: Vec<u16> = if wide { name.encode_utf16().collect() } else { crate::win32::unicode::string_to_cp(&name).into_iter().map(u16::from).collect() };
            // (The buffer whole, #2028.)
            if a(1) == 0 || args[2] == 0 {
                0
            } else {
                let copied = units.len().min(args[2] as usize - 1);
                let mut bytes: Vec<u8> = if wide {
                    units[..copied].iter().flat_map(|u| u.to_le_bytes()).collect()
                } else {
                    units[..copied].iter().map(|&u| u as u8).collect()
                };
                bytes.extend_from_slice(if wide { &[0, 0] } else { &[0] });
                let _ = memory.write_bytes_at(a(1), &bytes);
                copied as u32
            }
        }
        "VerQueryValueA" | "VerQueryValueW" => {
            // (block, sub-block, &pointer, &length)
            let total = memory.read_u16_at(a(0)).unwrap_or(0);
            let block = memory.read_bytes_at(a(0), total as usize).unwrap_or_default();
            let path = String::from_utf8_lossy(&path_arg(ctx, memory, a(1), wide)).into_owned();
            match query(&block, &path) {
                Some((offset, length, text)) if !block.is_empty() => {
                    let (pointer, size) = if text && !wide {
                        // An ANSI copy of the string.
                        let units: Vec<u16> = block[offset..(offset + length).min(block.len())]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .take_while(|&u| u != 0)
                            .collect();
                        let ansi = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units);
                        let copy = ctx.shared.borrow_mut().heap.alloc(ansi.len() as u32 + 1).unwrap_or(0);
                        let _ = memory.write_bytes(copy, &[ansi.as_slice(), &[0]].concat());
                        (u64::from(copy), ansi.len() as u32 + 1)
                    } else {
                        (a(0) + offset as u64, if text { length as u32 / 2 } else { length as u32 })
                    };
                    let _ = memory.write_ptr_at(a(2), pointer);
                    if a(3) != 0 {
                        let _ = memory.write_u32_at(a(3), size);
                    }
                    1
                }
                _ => 0,
            }
        }
        // VerInstallFileA(flags, source name, destination name, source
        // folder, destination folder, current folder, temporary name,
        // &temporary length): copy the file over.
        "VerInstallFileA" => {
            // (The names and the out whole, #2028.)
            let name = |memory: &mut dyn GuestMemory, va: u64| String::from_utf8_lossy(&crt::read_path_at(ctx, memory, va)).into_owned();
            let (source, target) = (name(memory, a(1)), name(memory, a(2)));
            let (from_dir, to_dir) = (name(memory, a(3)), name(memory, a(4)));
            let from = format!("{}\\{source}", from_dir.trim_end_matches('\\'));
            let to = format!("{}\\{target}", to_dir.trim_end_matches('\\'));
            let target = crt::resolve(ctx, to.as_bytes(), crate::win32::security::FileOp::Write);
            let copied = match (crt::host_path_in(ctx, from.as_bytes()), &target) {
                (Some(from), Ok(to)) => std::fs::copy(from, to).is_ok(),
                _ => false,
            };
            if a(7) != 0 {
                let _ = memory.write_u32_at(a(7), 0);
            }
            match target {
                Err(5) => 0x800, // VIF_ACCESSVIOLATION
                _ if copied => 0,
                _ => 0x20, // VIF_CANNOTREADSRC
            }
        }
        "VerFindFileA" => {
            // (flags, file, Windows dir, application dir, &current dir,
            //  &length, &destination dir, &length): where a file is and
            //  where it belongs (the system folder when shared).
            const VFFF_ISSHAREDFILE: u32 = 1;
            // (The names, buffers and lengths whole, #2028.)
            let file = crt::read_path_at(ctx, memory, a(1));
            let app_dir = crt::read_path_at(ctx, memory, a(3));
            let system = b"C:\\WINDOWS\\SYSTEM".to_vec();
            let windows = b"C:\\WINDOWS".to_vec();
            let exists = |dir: &[u8]| {
                crt::host_path_in(ctx, &[dir, b"\\", &file].concat()).is_some_and(|p| p.exists())
            };
            let current = [system.clone(), windows.clone(), app_dir.clone()].into_iter().find(|dir| !dir.is_empty() && exists(dir)).unwrap_or_default();
            let destination = if args[0] & VFFF_ISSHAREDFILE != 0 || app_dir.is_empty() { system } else { app_dir };
            let write = |memory: &mut dyn GuestMemory, buffer: u64, length: u64, text: &[u8]| {
                let capacity = memory.read_u32_at(length).unwrap_or(0) as usize;
                if buffer != 0 && capacity > text.len() {
                    let _ = memory.write_bytes_at(buffer, &[text, &[0]].concat());
                }
                let _ = memory.write_u32_at(length, text.len() as u32 + 1);
            };
            let (current, destination) = (crt::path_out(ctx, memory, &current), crt::path_out(ctx, memory, &destination));
            write(memory, a(4), a(5), &current);
            write(memory, a(6), a(7), &destination);
            u32::from(!current.is_empty() && !current.eq_ignore_ascii_case(&destination)) // VFF_CURNEDEST
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
#[path = "version_system_tests.rs"]
mod system_tests;

#[cfg(test)]
#[path = "version_high_tests.rs"]
mod high_tests;

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    /// Memory of a 64-bit process, made as it is written.
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    #[test]
    fn languages_are_named_as_an_english_windows_names_them() {
        // Windows Forms' ThreadExceptionDialog reads the program's version
        // and names its language (FileVersionInfo, #443). What Windows
        // answered: scripts/windows-oracle/netfx443.c.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap();
        let windows = include_str!("testdata/netfx443-windows.txt");
        let mut seen = 0;
        for line in windows.lines().filter_map(|l| l.strip_prefix("lang ")).filter(|l| !l.starts_with("cut")) {
            let mut parts = line.splitn(4, ' ');
            let lang = u32::from_str_radix(parts.next().unwrap(), 16).unwrap();
            let (copied, bufferless): (u32, u32) = (parts.next().unwrap().parse().unwrap(), parts.next().unwrap().parse().unwrap());
            let name = parts.next().unwrap();
            let outcome = call(&mut m, "VerLanguageNameW", &[lang, 0x100, 128]);
            assert_eq!((outcome.value, outcome.arg_count), (copied, 3), "{line}");
            let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            assert_eq!(m.read_bytes(0x100, wide.len()).unwrap(), wide, "{line}");
            assert_eq!(call(&mut m, "VerLanguageNameW", &[lang, 0, 0]).value, bufferless, "no buffer: {line}");
            seen += 1;
        }
        assert_eq!(seen, 29);
        // Too small a buffer: cut, NUL-terminated ("lang cut 8: 7").
        assert_eq!(call(&mut m, "VerLanguageNameW", &[0x0409, 0x200, 8]).value, 7);
        assert_eq!(m.read_bytes(0x200, 16).unwrap(), "English\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        assert_eq!(call(&mut m, "VerLanguageNameA", &[0x0409, 0x300, 8]).value, 7);
        assert_eq!(m.read_bytes(0x300, 8).unwrap(), b"English\0");
    }

    #[test]
    fn ver_language_name_is_kernel32s_too() {
        // .NET's FileVersionInfo P/Invokes it from KERNEL32: without it
        // ILSpy's about page threw EntryPointNotFoundException (#58).
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Sparse::default();
        for dll in ["KERNEL32.dll", "KERNELBASE.dll", "VERSION.dll"] {
            let import = crate::kernel::pe::ImportName::named("VerLanguageNameW");
            assert_eq!(crate::win32::x64::arg_count(&ctx, dll, import), Some(3), "{dll}");
            let outcome = crate::win32::dispatch_with_memory(&ctx, &mut m, dll, import, &[0x0409, 0x100, 64], 0).unwrap();
            assert_eq!(outcome.value, 23, "{dll}");
        }
        assert!(!kernel32_own("KERNEL32.dll", "VerQueryValueW"), "the rest are VERSION.dll's alone");
        assert!(!kernel32_own("USER32.dll", "VerLanguageNameW"));
    }

    #[test]
    fn the_ex_forms_take_flags_first_and_pointers_are_pointer_sized() {
        // The .NET runtime reports an unhandled exception with its own
        // version (GetFileVersionInfoSizeExW, GetFileVersionInfoExW,
        // VerQueryValueW in a 64-bit process).
        let root = crate::win32::crt::TestDir::drive("version-ex").kept();
        std::fs::create_dir_all(&root).unwrap();
        // VS_VERSIONINFO: header, key, padding, VS_FIXEDFILEINFO.
        let mut block = vec![0u8; 92];
        block[0..2].copy_from_slice(&92u16.to_le_bytes());
        block[2..4].copy_from_slice(&52u16.to_le_bytes());
        block[6..36].copy_from_slice(&signature());
        block[40..44].copy_from_slice(&0xFEEF_04BDu32.to_le_bytes());
        let mut file = b"MZ padding ".to_vec();
        file.extend_from_slice(&block);
        std::fs::write(root.join("coreclr.dll"), file).unwrap();
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let path: Vec<u8> = "C:\\coreclr.dll\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x100, &path).unwrap();
        let size = dispatch(&ctx, &mut m, "GetFileVersionInfoSizeExW", &[2, 0x100, 0x200]).unwrap();
        assert_eq!((size.value, size.arg_count), (92, 3));
        assert_eq!(dispatch(&ctx, &mut m, "GetFileVersionInfoExW", &[2, 0x100, 0, 92, 0x1000]).unwrap().value, 1);
        m.write_bytes(0x300, &[b'\\', 0, 0, 0]).unwrap();
        m.write_bytes(0x400, &[0xAA; 8]).unwrap();
        assert_eq!(dispatch(&ctx, &mut m, "VerQueryValueW", &[0x1000, 0x300, 0x400, 0x500]).unwrap().value, 1);
        assert_eq!(m.read_u64(0x400), Some(0x1000 + 40), "the whole pointer written");
        assert_eq!(m.read_u32(0x500), Some(52));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Memory of a 32-bit process.
    #[derive(Default)]
    struct Narrow(Sparse);
    impl GuestMemory for Narrow {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
    }

    #[test]
    fn a_bare_file_name_is_looked_for_as_a_data_file_dll_is() {
        // OBS Studio 33 checks the version of "msvcp140.dll", named with
        // no folder, and quit ("Failed to get msvcp140.dll version info
        // size") when OTW looked in the current folder alone (#1916).
        // What Windows answered: scripts/windows-oracle/qt1916.c, the
        // same on Server 2025 and 2022, 32- and 64-bit. (Its "loaded"
        // cases name KERNEL32.dll, which OTW has no file of: its block
        // is made, #2046.)
        let root = crate::win32::crt::TestDir::drive("version-search").kept();
        let mut block = vec![0u8; 92];
        block[0..2].copy_from_slice(&92u16.to_le_bytes());
        block[2..4].copy_from_slice(&52u16.to_le_bytes());
        block[6..36].copy_from_slice(&signature());
        let dll = [b"MZ padding ".as_slice(), &block].concat();
        for (folder, file) in [
            ("WINDOWS/SYSTEM", "msvcp140.dll"),
            ("WINDOWS/SYSTEM", "shlwapi.dll"),
            ("app", "vfiapp.dll"),
            ("cwd", "vficwd.dll"),
            ("cwd/sub", "vfisub.dll"),
            ("pathdir", "vfipath.dll"),
        ] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(file), &dll).unwrap();
        }
        std::fs::write(root.join("cwd/plain.dll"), b"not a PE").unwrap();
        let windows = include_str!("testdata/qt1916-windows.txt");
        for wide in [true, false] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().program_path = b"C:\\app\\qt1916.exe".to_vec();
            ctx.shared.borrow_mut().current_dir = b"C:\\cwd".to_vec();
            crate::win32::env::set(&ctx, "PATH", Some("C:\\pathdir;C:\\WINDOWS"));
            let mut memories: [Box<dyn GuestMemory>; 2] = [Box::new(Sparse::default()), Box::new(Narrow::default())];
            for m in memories.iter_mut() {
                let mut seen = 0;
                for line in windows.lines().filter_map(|l| l.strip_prefix("vfi-")) {
                    let label = line.split(' ').next().unwrap();
                    let name = match label {
                        // (OTW's own KERNEL32, which has no file: its
                        // version block made, #2046.)
                        "loaded" => "kernel32.dll",
                        "loaded-upper" => "KERNEL32.DLL",
                        "loaded-noext" => "kernel32",
                        "system" => "shlwapi.dll",
                        "system-noext" => "shlwapi",
                        "msvcp140" => "msvcp140.dll",
                        "appdir" => "vfiapp.dll",
                        "cwd" => "vficwd.dll",
                        "path" => "vfipath.dll",
                        "relative" => "sub\\vfisub.dll",
                        "relative-dot" => ".\\vficwd.dll",
                        "nowhere" => "vfinowhere.dll",
                        "noversion" => "plain.dll",
                        "empty" => "",
                        other => panic!("a case this test does not know: {other}"),
                    };
                    let text: Vec<u8> = if wide { name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [name.as_bytes(), &[0]].concat() };
                    m.write_bytes(0x100, &text).unwrap();
                    m.write_u32(0x80, 0xdead).unwrap();
                    ctx.shared.borrow_mut().last_error = 0xbeef;
                    let size = dispatch(&ctx, m.as_mut(), if wide { "GetFileVersionInfoSizeW" } else { "GetFileVersionInfoSizeA" }, &[0x100, 0x80]).unwrap().value;
                    let error = ctx.shared.borrow().last_error;
                    let info = if size != 0 { dispatch(&ctx, m.as_mut(), if wide { "GetFileVersionInfoW" } else { "GetFileVersionInfoA" }, &[0x100, 0, size, 0x1000]).unwrap().value } else { 0 };
                    let handle = m.read_u32(0x80).unwrap();
                    let got = format!("{label} size={} handle={handle} error={error} info={info}", if size != 0 { "nonzero" } else { "0" });
                    assert_eq!(got, line, "wide={wide} ptr={}", m.ptr_size());
                    seen += 1;
                }
                assert_eq!(seen, 14);
            }
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
