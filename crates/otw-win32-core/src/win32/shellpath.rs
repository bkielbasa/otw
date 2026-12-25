//! SHELL32's path functions exported by ordinal only (29-57), as Windows 9x
//! and NT 4 had them before SHLWAPI: each takes ANSI strings on Windows 9x
//! and UTF-16 ones on NT (`...AW`). IE5's grpconv.exe imports them so
//! (#388). Which a string is, is told from its first two bytes (UTF-16 has
//! a zero second byte), and results are written back in the same form.
//! With them, the file functions of the same kind (Win32DeleteFile, ...)
//! and the string conversions to and from OLE's UTF-16.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

const MAX_PATH: usize = 260;
const BACKSLASH: u16 = b'\\' as u16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathIsRootAW" | "PathFindExtensionAW" | "PathAddBackslashAW" | "PathRemoveBlanksAW" | "PathFindFileNameAW"
        | "PathRemoveFileSpecAW" | "PathFileExistsAW" | "PathGetArgsAW" | "PathUnquoteSpacesAW"
        | "PathGetDriveNumberAW" | "PathQualifyAW" | "Win32RemoveDirectoryAW" | "Win32DeleteFileAW" => 1,
        "PathAppendAW" | "Win32CreateDirectoryAW" | "StrToOleStrAW" => 2,
        "OleStrToStrN" | "StrToOleStrN" => 4,
        "PathCombineAW" => 3,
        _ => return None,
    })
}

/// A string in guest memory, as code units, and whether it is UTF-16.
struct Text {
    units: Vec<u16>,
    wide: bool,
}

// (Every address whole: a 64-bit program's may be above 4 GiB, #2028.)

fn is_wide(memory: &mut dyn GuestMemory, va: u64) -> bool {
    let probe = memory.read_bytes_at(va, 2).unwrap_or_default();
    probe.len() == 2 && probe[0] != 0 && probe[1] == 0
}

fn read(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        crate::win32::read_cstr_at(memory, va).into_iter().map(u16::from).collect()
    }
}

fn text(memory: &mut dyn GuestMemory, va: u64) -> Text {
    let wide = is_wide(memory, va);
    Text { units: read(memory, va, wide), wide }
}

/// Write `units` and a terminator at `va`.
fn write(memory: &mut dyn GuestMemory, va: u64, units: &[u16], wide: bool) -> Option<()> {
    let bytes: Vec<u8> = if wide {
        units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect()
    } else {
        units.iter().map(|&u| u as u8).chain([0]).collect()
    };
    memory.write_bytes_at(va, &bytes)
}

fn address(va: u64, index: usize, wide: bool) -> u64 {
    va + (index * if wide { 2 } else { 1 }) as u64
}

fn is_unc(path: &[u16]) -> bool {
    path.starts_with(&[BACKSLASH, BACKSLASH])
}

/// `X:` at the start.
fn has_drive(path: &[u16]) -> bool {
    path.len() >= 2 && path[1] == u16::from(b':') && (path[0] as u8 as char).is_ascii_alphabetic() && path[0] < 0x80
}

fn is_relative(path: &[u16]) -> bool {
    !(path.first() == Some(&BACKSLASH) || has_drive(path))
}

/// PathIsRootA's answer (as measured, `api1852.c root`, #1852): `\`,
/// `X:\`, and `\\`, `\\server` or `\\server\share` with nothing after
/// (`/` is no separator there: `\\server/share` is a server's name); not
/// `X:`, `X:/`, `/`, `\\server\`, `\\server\share\`, `\\\`.
pub fn is_root(path: &[u16]) -> bool {
    if path == [BACKSLASH] || (path.len() == 3 && has_drive(path) && path[2] == BACKSLASH) {
        return true;
    }
    if !is_unc(path) {
        return false;
    }
    let rest = &path[2..];
    if rest.is_empty() {
        return true;
    }
    let mut parts = rest.split(|&u| u == BACKSLASH);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(server), None, None) => !server.is_empty(),
        (Some(server), Some(share), None) => !server.is_empty() && !share.is_empty(),
        _ => false,
    }
}

/// PathIsRootW's: [`is_root`]'s, and also a drive's root or a share after
/// the `\\?\` prefix (`\\?\C:\`, `\\?\UNC\server\share`); `\\?\` alone
/// not (#1852).
pub fn is_root_wide(path: &[u16]) -> bool {
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    let unc = units("\\\\?\\UNC\\");
    let long = units("\\\\?\\");
    if path.len() > unc.len() && path.starts_with(&unc) {
        let mut share = units("\\\\");
        share.extend_from_slice(&path[unc.len()..]);
        return is_root(&share);
    }
    if path.starts_with(&long) {
        let rest = &path[long.len()..];
        return rest.len() == 3 && has_drive(rest) && rest[2] == BACKSLASH;
    }
    is_root(path)
}

/// Where the extension starts (its dot), or the end.
pub fn find_extension(path: &[u16]) -> usize {
    let mut dot = None;
    for (index, &unit) in path.iter().enumerate() {
        if unit == BACKSLASH || unit == u16::from(b' ') {
            dot = None;
        } else if unit == u16::from(b'.') {
            dot = Some(index);
        }
    }
    dot.unwrap_or(path.len())
}

/// Where the last component starts.
pub fn find_file_name(path: &[u16]) -> usize {
    let mut start = 0;
    for index in 0..path.len() {
        let unit = path[index];
        let next = path.get(index + 1).copied().unwrap_or(0);
        if (unit == BACKSLASH || unit == u16::from(b'/') || unit == u16::from(b':')) && next != 0 && next != BACKSLASH && next != u16::from(b'/') {
            start = index + 1;
        }
    }
    start
}

/// Where PathRemoveFileSpec cuts the path (Windows' own walk: a UNC
/// prefix kept, a drive's root kept), or None when there is nothing to cut.
pub fn file_spec(path: &[u16]) -> Option<usize> {
    let mut at = 0;
    let mut spec = 0;
    for _ in 0..2 {
        if path.get(at) == Some(&BACKSLASH) {
            at += 1;
            spec = at;
        }
    }
    while at < path.len() {
        if path[at] == BACKSLASH {
            spec = at;
        } else if path[at] == u16::from(b':') {
            at += 1;
            spec = at;
            if path.get(at) == Some(&BACKSLASH) {
                spec += 1;
            }
        }
        at += 1;
    }
    (spec < path.len()).then_some(spec)
}

/// `.` and `..` components taken out (PathCanonicalize, for what
/// PathCombine makes).
pub fn canonicalize(path: &[u16]) -> Vec<u16> {
    let root_len = if is_unc(path) {
        2
    } else if has_drive(path) {
        if path.get(2) == Some(&BACKSLASH) { 3 } else { 2 }
    } else if path.first() == Some(&BACKSLASH) {
        1
    } else {
        0
    };
    let (root, rest) = path.split_at(root_len);
    let trailing = rest.last() == Some(&BACKSLASH);
    let mut parts: Vec<&[u16]> = Vec::new();
    for part in rest.split(|&u| u == BACKSLASH) {
        if part.is_empty() || part == [u16::from(b'.')] {
            continue;
        }
        if part == [u16::from(b'.'), u16::from(b'.')] {
            parts.pop();
            continue;
        }
        parts.push(part);
    }
    let mut out = root.to_vec();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(BACKSLASH);
        }
        out.extend_from_slice(part);
    }
    if trailing && !parts.is_empty() {
        out.push(BACKSLASH);
    }
    if out.is_empty() && !path.is_empty() {
        out.push(BACKSLASH);
    }
    out
}

/// PathCombine of a directory and a file: None when too long.
pub fn combine(directory: &[u16], file: &[u16]) -> Option<Vec<u16>> {
    let joined = if file.is_empty() {
        directory.to_vec()
    } else if directory.is_empty() || !is_relative(file) {
        if !directory.is_empty() && file[0] == BACKSLASH && !is_unc(file) {
            // Rooted at the directory's drive.
            let mut root: Vec<u16> = if has_drive(directory) { directory[..2].to_vec() } else { Vec::new() };
            root.extend_from_slice(file);
            root
        } else {
            file.to_vec()
        }
    } else {
        let mut joined = directory.to_vec();
        if joined.last() != Some(&BACKSLASH) {
            joined.push(BACKSLASH);
        }
        joined.extend_from_slice(file);
        joined
    };
    let out = canonicalize(&joined);
    (out.len() < MAX_PATH).then_some(out)
}

/// Where the arguments of a command line start: after its first space
/// outside quotes, or its end.
pub fn arguments(line: &[u16]) -> usize {
    let mut quoted = false;
    for (index, &unit) in line.iter().enumerate() {
        if unit == u16::from(b'"') {
            quoted = !quoted;
        } else if unit == u16::from(b' ') && !quoted {
            return index + 1;
        }
    }
    line.len()
}

/// KERNEL32's `name` (`A`/`W` chosen by `wide`) with `args`: the
/// program's own paths, passed on as its call takes them (an A path in the
/// code page, #706).
fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, wide: bool, args: &[u64]) -> u32 {
    let name = format!("{name}{}", if wide { 'W' } else { 'A' });
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::as_call(ctx, args, || crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name), &narrow, 0))
        .map_or(0, |o| o.value)
}

/// ANSI bytes at `va`: `length` of them, or up to the terminator (-1).
fn counted(memory: &mut dyn GuestMemory, va: u64, length: u32, _wide: bool) -> Vec<u8> {
    if length == u32::MAX {
        crate::win32::read_cstr_at(memory, va)
    } else {
        memory.read_bytes_at(va, length as usize).unwrap_or_default()
    }
}

/// UTF-16 units at `va`: `length` of them, or up to the terminator (-1).
fn read_counted(memory: &mut dyn GuestMemory, va: u64, length: u32) -> Vec<u16> {
    if length == u32::MAX {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        let bytes = memory.read_bytes_at(va, 2 * length as usize).unwrap_or_default();
        bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    }
}

/// `text` and a terminator into a buffer of `size` characters: whether
/// it fit (what does not fit is cut, still terminated).
fn give(memory: &mut dyn GuestMemory, va: u64, size: u32, text: &[u16], wide: bool) -> bool {
    if va == 0 || size == 0 {
        return false;
    }
    let kept = text.len().min(size as usize - 1);
    write(memory, va, &text[..kept], wide).is_some() && kept == text.len()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The strings and buffers whole (sizes and lengths are the low halves).
    let a = crate::win32::x64::whole_args(ctx, args);
    let va = a[0];
    match name {
        // (path [, security]): KERNEL32's, ANSI or UTF-16.
        "Win32DeleteFileAW" | "Win32RemoveDirectoryAW" | "Win32CreateDirectoryAW" => {
            let wide = va != 0 && is_wide(memory, va);
            let (function, rest) = match name {
                "Win32DeleteFileAW" => ("DeleteFile", &a[..1]),
                "Win32RemoveDirectoryAW" => ("RemoveDirectory", &a[..1]),
                _ => ("CreateDirectory", &a[..2]),
            };
            return Some(ApiOutcome::new(kernel32(ctx, memory, function, wide, rest), count));
        }
        // (UTF-16 out, its size in characters, ANSI in, its length or -1).
        "StrToOleStrN" => {
            let text = crate::win32::unicode::ansi_to_wide(&counted(memory, a[2], args[3], false));
            return Some(ApiOutcome::new(u32::from(give(memory, a[0], args[1], &text, true)), count));
        }
        // (ANSI out, its size, UTF-16 in, its length or -1).
        "OleStrToStrN" => {
            let text: Vec<u16> = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &read_counted(memory, a[2], args[3])).into_iter().map(u16::from).collect();
            return Some(ApiOutcome::new(u32::from(give(memory, a[0], args[1], &text, false)), count));
        }
        // (UTF-16 out of MAX_PATH, ANSI in, or UTF-16 on NT): its length
        // with the terminator.
        "StrToOleStrAW" => {
            if a[1] != 0 && is_wide(memory, a[1]) {
                let units = read(memory, a[1], true);
                let _ = write(memory, va, &units[..units.len().min(MAX_PATH - 1)], true);
                return Some(ApiOutcome::new(units.len().min(MAX_PATH - 1) as u32 + 1, count));
            }
            let text = crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, a[1]));
            let text = &text[..text.len().min(MAX_PATH - 1)];
            let _ = write(memory, va, text, true);
            return Some(ApiOutcome::new(text.len() as u32 + 1, count));
        }
        // (path): made full, in place, as GetFullPathName makes it.
        "PathQualifyAW" if va != 0 => {
            let wide = is_wide(memory, va);
            let buffer = ctx.shared.borrow_mut().heap.alloc(2 * MAX_PATH as u32).unwrap_or(0);
            if buffer != 0 {
                let length = kernel32(ctx, memory, "GetFullPathName", wide, &[va, MAX_PATH as u64, buffer.into(), 0]);
                if length != 0 && (length as usize) < MAX_PATH {
                    let full = read(memory, buffer.into(), wide);
                    let _ = write(memory, va, &full, wide);
                }
                ctx.shared.borrow_mut().heap.free(buffer);
            }
            return Some(ApiOutcome::new(0, count));
        }
        _ => {}
    }
    if va == 0 && name != "PathCombineAW" {
        let value = if name == "PathGetDriveNumberAW" { u32::MAX } else { 0 };
        return Some(ApiOutcome::new(value, count));
    }
    // (The pointers into the path, and PathCombine's destination, whole.)
    let value: u64 = match name {
        "PathIsRootAW" => {
            let path = text(memory, va);
            u64::from(if path.wide { is_root_wide(&path.units) } else { is_root(&path.units) })
        }
        "PathFindExtensionAW" => {
            let Text { units, wide } = text(memory, va);
            address(va, find_extension(&units), wide)
        }
        "PathFindFileNameAW" => {
            let Text { units, wide } = text(memory, va);
            address(va, find_file_name(&units), wide)
        }
        "PathGetArgsAW" => {
            let Text { units, wide } = text(memory, va);
            address(va, arguments(&units), wide)
        }
        "PathAddBackslashAW" => {
            let Text { mut units, wide } = text(memory, va);
            if units.len() >= MAX_PATH {
                0
            } else if units.is_empty() || units.last() == Some(&BACKSLASH) {
                address(va, units.len(), wide)
            } else {
                units.push(BACKSLASH);
                write(memory, va, &units, wide).map_or(0, |()| address(va, units.len(), wide))
            }
        }
        "PathRemoveBlanksAW" => {
            let Text { units, wide } = text(memory, va);
            let space = u16::from(b' ');
            let start = units.iter().position(|&u| u != space).unwrap_or(units.len());
            let end = units.iter().rposition(|&u| u != space).map_or(start, |i| i + 1);
            let _ = write(memory, va, &units[start..end.max(start)], wide);
            0
        }
        "PathRemoveFileSpecAW" => {
            let Text { units, wide } = text(memory, va);
            match file_spec(&units) {
                Some(at) => u64::from(write(memory, va, &units[..at], wide).is_some()),
                None => 0,
            }
        }
        "PathUnquoteSpacesAW" => {
            let Text { units, wide } = text(memory, va);
            let quote = u16::from(b'"');
            if units.len() >= 2 && units[0] == quote && units[units.len() - 1] == quote {
                let _ = write(memory, va, &units[1..units.len() - 1], wide);
            }
            0
        }
        "PathGetDriveNumberAW" => {
            let units = text(memory, va).units;
            if has_drive(&units) {
                u64::from((units[0] as u8).to_ascii_uppercase() - b'A')
            } else {
                u64::from(u32::MAX)
            }
        }
        "PathFileExistsAW" => {
            let wide = is_wide(memory, va);
            let attributes = kernel32(ctx, memory, "GetFileAttributes", wide, &[va]);
            u64::from(attributes != u32::MAX)
        }
        // (path, more): `more` without its leading backslashes, combined.
        "PathAppendAW" => {
            if a[1] == 0 {
                0
            } else {
                let Text { units, wide } = text(memory, va);
                let more = read(memory, a[1], wide);
                let more = if is_unc(&more) { &more[..] } else { &more[more.iter().take_while(|&&u| u == BACKSLASH).count()..] };
                match combine(&units, more) {
                    Some(path) => u64::from(write(memory, va, &path, wide).is_some()),
                    None => 0,
                }
            }
        }
        // (destination, directory, file): the destination, or NULL.
        "PathCombineAW" => {
            let (destination, directory, file) = (a[0], a[1], a[2]);
            if destination == 0 || (directory == 0 && file == 0) {
                0
            } else {
                let probe = if directory != 0 { directory } else { file };
                let wide = is_wide(memory, probe) || (directory != 0 && file != 0 && is_wide(memory, file));
                let directory = if directory == 0 { Vec::new() } else { read(memory, directory, wide) };
                let file = if file == 0 { Vec::new() } else { read(memory, file, wide) };
                match combine(&directory, &file) {
                    Some(path) if write(memory, destination, &path, wide).is_some() => destination,
                    _ => {
                        let _ = write(memory, destination, &[], wide);
                        0
                    }
                }
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{read_wide, wide, x86, Sparse};

    fn u(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// A 32-bit program's call of SHELL32 by ordinal, as its import makes it.
    fn ordinal32(ctx: &ApiContext, memory: &mut Sparse, ordinal: u16, args: &[u32]) -> u32 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let import = ImportName::Ordinal(ordinal);
        assert_eq!(SystemCalls::arg_count(ctx, "SHELL32.dll", &import), Some(args.len()), "#{ordinal}");
        SystemCalls::call(ctx, memory, "SHELL32.dll", &import, &Args::narrow(args), 0).expect("handled").value
    }

    fn ansi(memory: &mut Sparse, va: u32) -> String {
        String::from_utf8(crate::win32::read_cstr(memory, va)).unwrap()
    }

    #[test]
    fn path_add_backslash_is_ordinal_32_and_takes_ansi_or_utf16() {
        let (ctx, mut m) = x86();
        m.write_bytes(0x1000, b"C:\\WINDOWS\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0x1000]), 0x100B);
        assert_eq!(ansi(&mut m, 0x1000), "C:\\WINDOWS\\");
        // Already ending in a backslash: unchanged, the end returned.
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0x1000]), 0x100B);
        // Empty: nothing added.
        m.write_bytes(0x2000, b"\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0x2000]), 0x2000);
        assert_eq!(ansi(&mut m, 0x2000), "");
        // UTF-16 (NT's SHELL32 takes it).
        m.write_bytes(0x3000, &wide("C:\\X")).unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0x3000]), 0x300A);
        assert_eq!(read_wide(&mut m, 0x3000), "C:\\X\\");
        // MAX_PATH long already: NULL.
        m.write_bytes(0x4000, &[b'a'; 260]).unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0x4000]), 0);
        assert_eq!(ordinal32(&ctx, &mut m, 32, &[0]), 0);
    }

    #[test]
    fn grpconvs_path_ordinals() {
        // IE5's grpconv.exe imports these by ordinal (#388).
        let (ctx, mut m) = x86();
        // 36 PathAppend: leading backslashes of the second part dropped.
        m.write_bytes(0x1000, b"C:\\WINDOWS\\Start Menu\0").unwrap();
        m.write_bytes(0x1100, b"\\Programs\\..\\Programs\\Accessories\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 36, &[0x1000, 0x1100]), 1);
        assert_eq!(ansi(&mut m, 0x1000), "C:\\WINDOWS\\Start Menu\\Programs\\Accessories");
        // 34 PathFindFileName, 31 PathFindExtension.
        m.write_bytes(0x1200, b"C:\\WINDOWS\\GRPCONV.EXE\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 34, &[0x1200]), 0x120B);
        assert_eq!(ordinal32(&ctx, &mut m, 31, &[0x1200]), 0x1212);
        // 35 PathRemoveFileSpec: true when it cut, the drive's root kept.
        assert_eq!(ordinal32(&ctx, &mut m, 35, &[0x1200]), 1);
        assert_eq!(ansi(&mut m, 0x1200), "C:\\WINDOWS");
        assert_eq!(ordinal32(&ctx, &mut m, 35, &[0x1200]), 1);
        assert_eq!(ansi(&mut m, 0x1200), "C:\\");
        assert_eq!(ordinal32(&ctx, &mut m, 35, &[0x1200]), 0);
        // 29 PathIsRoot.
        assert_eq!(ordinal32(&ctx, &mut m, 29, &[0x1200]), 1);
        // 37 PathCombine: the destination.
        m.write_bytes(0x1300, b"C:\\A\\B\0").unwrap();
        m.write_bytes(0x1340, b"..\\C.TXT\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 37, &[0x1400, 0x1300, 0x1340]), 0x1400);
        assert_eq!(ansi(&mut m, 0x1400), "C:\\A\\C.TXT");
        // 33 PathRemoveBlanks, 56 PathUnquoteSpaces, 52 PathGetArgs, 57.
        m.write_bytes(0x1500, b"  \"C:\\Program Files\"  \0").unwrap();
        ordinal32(&ctx, &mut m, 33, &[0x1500]);
        assert_eq!(ansi(&mut m, 0x1500), "\"C:\\Program Files\"");
        ordinal32(&ctx, &mut m, 56, &[0x1500]);
        assert_eq!(ansi(&mut m, 0x1500), "C:\\Program Files");
        m.write_bytes(0x1600, b"\"C:\\A B\\X.EXE\" /s\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 52, &[0x1600]), 0x1600 + 15);
        assert_eq!(ordinal32(&ctx, &mut m, 57, &[0x1600]), u32::MAX);
        assert_eq!(ordinal32(&ctx, &mut m, 57, &[0x1500]), 2);
        // UTF-16 too.
        m.write_bytes(0x2000, &wide("D:\\x\\y.txt")).unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 34, &[0x2000]), 0x2000 + 10);
        assert_eq!(ordinal32(&ctx, &mut m, 57, &[0x2000]), 3);
    }

    #[test]
    fn grpconvs_file_and_string_ordinals() {
        let (ctx, mut m) = x86();
        // 79 StrToOleStrN, 78 OleStrToStrN, 163 StrToOleStr.
        m.write_bytes(0x1000, b"Accessories\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 79, &[0x2000, 32, 0x1000, u32::MAX]), 1);
        assert_eq!(read_wide(&mut m, 0x2000), "Accessories");
        assert_eq!(ordinal32(&ctx, &mut m, 78, &[0x3000, 32, 0x2000, u32::MAX]), 1);
        assert_eq!(ansi(&mut m, 0x3000), "Accessories");
        assert_eq!(ordinal32(&ctx, &mut m, 163, &[0x4000, 0x1000]), 12);
        assert_eq!(read_wide(&mut m, 0x4000), "Accessories");
        // 164 Win32DeleteFile, 94 Win32RemoveDirectory, 93
        // Win32CreateDirectory: KERNEL32's, so a missing file fails.
        m.write_bytes(0x5000, b"Z:\\NO\\SUCH\\FILE.GRP\0").unwrap();
        assert_eq!(ordinal32(&ctx, &mut m, 164, &[0x5000]), 0);
        assert_eq!(ordinal32(&ctx, &mut m, 94, &[0x5000]), 0);
        assert_eq!(ordinal32(&ctx, &mut m, 93, &[0x5000, 0]), 0);
    }

    #[test]
    fn paths_are_combined_and_cut_as_windows_does() {
        assert_eq!(combine(&u("C:\\A"), &u("\\B")), Some(u("C:\\B")));
        assert_eq!(combine(&u("C:\\A"), &u("D:\\B")), Some(u("D:\\B")));
        assert_eq!(combine(&u("C:\\A\\"), &u("")), Some(u("C:\\A\\")));
        assert_eq!(combine(&u("C:\\A"), &u("..\\..\\B")), Some(u("C:\\B")));
        assert_eq!(combine(&u("\\\\srv\\share"), &u("x")), Some(u("\\\\srv\\share\\x")));
        assert_eq!(combine(&u("C:\\"), &vec![u16::from(b'a'); 300]), None);
        assert_eq!(file_spec(&u("\\\\srv\\share")), Some(5));
        assert_eq!(file_spec(&u("FILE.TXT")), Some(0));
        assert_eq!(file_spec(&u("")), None);
        assert!(is_root(&u("\\\\srv\\share")) && is_root(&u("\\")) && !is_root(&u("\\\\srv\\share\\x")));
        assert_eq!(find_extension(&u("C:\\a.b\\c")), 8);
        assert_eq!(find_file_name(&u("C:\\dir\\")), 3);
    }
}
