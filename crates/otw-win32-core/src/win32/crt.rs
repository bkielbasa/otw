//! MSVCRT20 runtime pieces backed by the guest heap and host files, plus the
//! host file layer shared with KERNEL32's file APIs.
//!
//! Guest paths on drive C: map to a host directory (`OTW_DRIVE_C`, default
//! `~/.otw/C`). Components are matched case-insensitively, like FAT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

// (Bare metal reads files through `File::read_from`, `files.rs`.)
#[cfg(feature = "std")]
use std::io::Read;
use std::{
    io::{Seek, SeekFrom, Write},
    path::PathBuf,
};

use crate::win32::security::{access, Decision, FileOp, Token};
use crate::win32::{read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory};

mod dos_devices;
mod dos_defined;
mod drives;
mod shown;
mod paths;
mod files;
mod fonts_folder;
#[cfg(test)]
mod fonts_folder_tests;
mod windows_folder;
#[cfg(test)]
mod windows_folder_tests;
#[cfg(test)]
mod program_drive_tests;
pub use self::fonts_folder::add_shown_fonts;
use self::fonts_folder::make_fonts_folder;

pub use self::dos_defined::{define_device, defined_folder_is_there, defined_path, undefine_device};
pub use self::{dos_devices::*, drives::*, shown::*, paths::*, files::*, windows_folder::*};

// ── C runtime ────────────────────────────────────────────────────────────

/// Guest addresses of CRT data tables, created on first use.
#[derive(Clone, Copy, Debug, Default)]
pub struct CrtTables {
    pub pctype: u32,
    pub pctype_slot: u32,
    pub mbctype: u32,
    pub mb_cur_max: u32,
    pub tm: u32,
    pub strtok: u32,
}

/// Where `strtok` keeps the place it goes on from (a 32-bit MSVCRT's
/// `_mbstok` keeps its own there too, #2425).
pub(crate) fn strtok_place(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    tables(ctx, memory).strtok
}

fn tables(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> CrtTables {
    let existing = ctx.shared.borrow().crt_tables;
    if existing.pctype != 0 {
        return existing;
    }
    let shared = ctx.shared.borrow_mut();
    let base = shared.heap.alloc(0x800).unwrap_or(0);
    drop(shared);
    let t = CrtTables {
        pctype: base + 2, // index -1 is valid (EOF)
        pctype_slot: base + 0x400,
        mbctype: base + 0x410,
        mb_cur_max: base + 0x520,
        tm: base + 0x530,
        strtok: base + 0x560,
    };
    let mut table = vec![0u8; 2 + 512];
    for c in 0..256usize {
        let b = c as u8;
        let mut flags: u16 = 0;
        if b.is_ascii_uppercase() {
            flags |= 0x1;
        }
        if b.is_ascii_lowercase() {
            flags |= 0x2;
        }
        if b.is_ascii_digit() {
            flags |= 0x4;
        }
        if matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
            flags |= 0x8;
        }
        if b.is_ascii_punctuation() {
            flags |= 0x10;
        }
        if b < 0x20 || b == 0x7F {
            flags |= 0x20;
        }
        if b == b' ' {
            flags |= 0x40;
        }
        if b.is_ascii_hexdigit() {
            flags |= 0x80;
        }
        table[2 + c * 2..4 + c * 2].copy_from_slice(&flags.to_le_bytes());
    }
    let _ = memory.write_bytes(base, &table);
    let _ = memory.write_u32(t.pctype_slot, t.pctype);
    let _ = memory.write_bytes(t.mbctype, &[0u8; 260]);
    let _ = memory.write_u32(t.mb_cur_max, 1);
    ctx.shared.borrow_mut().crt_tables = t;
    t
}

/// The classes of `c`; a letter has _ALPHA (0x100) too but in the "C"
/// locale (`named`: another is chosen, #2388).
fn ctype_flags(c: u32, named: bool) -> u32 {
    let b = (c & 0xFF) as u8;
    let mut flags = 0;
    if b.is_ascii_uppercase() {
        flags |= 0x1;
    }
    if b.is_ascii_lowercase() {
        flags |= 0x2;
    }
    if b.is_ascii_digit() {
        flags |= 0x4;
    }
    if matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
        flags |= 0x8;
    }
    if b.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if b < 0x20 || b == 0x7F {
        flags |= 0x20;
    }
    if b == b' ' {
        flags |= 0x40;
    }
    if b.is_ascii_hexdigit() {
        flags |= 0x80;
    }
    if named && b.is_ascii_alphabetic() {
        flags |= 0x100;
    }
    flags
}

fn parse_long(text: &[u8], base: u32) -> (i64, usize) {
    let mut i = 0;
    while i < text.len() && text[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        negative = text[i] == b'-';
        i += 1;
    }
    let mut base = base;
    if (base == 0 || base == 16)
        && i + 1 < text.len()
        && text[i] == b'0'
        && (text[i + 1] | 0x20) == b'x'
    {
        base = 16;
        i += 2;
    } else if base == 0 && i < text.len() && text[i] == b'0' {
        base = 8;
    } else if base == 0 {
        base = 10;
    }
    let start = i;
    let mut value: i64 = 0;
    while i < text.len() {
        let digit = match text[i] {
            b'0'..=b'9' => (text[i] - b'0') as u32,
            b'a'..=b'z' => (text[i] - b'a' + 10) as u32,
            b'A'..=b'Z' => (text[i] - b'A' + 10) as u32,
            _ => break,
        };
        if digit >= base {
            break;
        }
        value = value
            .saturating_mul(base as i64)
            .saturating_add(digit as i64);
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    (if negative { -value } else { value }, i)
}

fn parse_double(text: &[u8]) -> (f64, usize) {
    let mut i = 0;
    while i < text.len() && text[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        i += 1;
    }
    while i < text.len() && text[i].is_ascii_digit() {
        i += 1;
    }
    if i < text.len() && text[i] == b'.' {
        i += 1;
        while i < text.len() && text[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < text.len() && (text[i] | 0x20) == b'e' {
        let mark = i;
        i += 1;
        if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
            i += 1;
        }
        let digits = i;
        while i < text.len() && text[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits {
            i = mark;
        }
    }
    let value = std::str::from_utf8(&text[start..i])
        .ok()
        .and_then(|s| s.parse::<f64>().ok());
    match value {
        Some(v) => (v, i),
        None => (0.0, 0),
    }
}

/// Seconds since 1970 → broken-down UTC time fields.
fn civil(secs: i64) -> [i32; 9] {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (hour, min, sec) = (
        (rem / 3600) as i32,
        ((rem % 3600) / 60) as i32,
        (rem % 60) as i32,
    );
    // Howard Hinnant's days-from-civil inverse.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as i32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as i32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    let wday = ((days + 4).rem_euclid(7)) as i32;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let cumulative = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = cumulative[(m - 1) as usize] + d - 1 + if leap && m > 2 { 1 } else { 0 };
    [sec, min, hour, d, m - 1, year - 1900, wday, yday, 0]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__p___mb_cur_max" | "__p__mbctype" | "__p__pctype" | "__doserrno" | "_errno" | "abort"
        | "_endthreadex" => 0,
        "malloc"
        | "_strdup"
        | "_msize"
        | "strlen"
        | "wcslen"
        | "time"
        | "localtime"
        | "gmtime"
        | "mktime"
        | "fclose"
        | "fflush"
        | "clearerr"
        | "_get_osfhandle"
        | "_mbclen"
        | "_ismbcdigit"
        | "_ismbcspace"
        | "_setmbcp"
        | "?set_terminate@@YAP6AXXZP6AXXZ@Z"
        | "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z"
        | "toupper"
        | "tolower"
        | "isalpha"
        | "isdigit"
        | "isspace"
        | "isalnum"
        | "isupper"
        | "islower"
        | "isxdigit"
        | "atol"
        | "atof"
        | "_mbsinc"
        | "_strupr"
        | "_strlwr"
        | "_mbsupr"
        | "_mbslwr"
        | "srand"
        | "_close"
        | "fgetc"
        | "_isatty"
        | "_fileno"
        | "ftell"
        | "rewind"
        | "_mbsdup" => 1,
        "realloc" | "calloc" | "_mbschr" | "_mbsrchr" | "_mbsstr" | "_mbspbrk" | "_mbscspn"
        | "_mbsspn" | "_mbsdec" | "_isctype" | "_open_osfhandle" | "_fdopen" | "fgetpos"
        | "fputs" | "strtod" | "_expand" | "strcmp" | "strcpy" | "strcat" | "strchr"
        | "strrchr" | "strstr" | "_stricmp" | "_strcmpi" | "strspn" | "strcspn" | "strpbrk"
        | "fopen" | "_mbscpy" | "_mbscat" | "fsetpos" | "fputc" | "strtok" | "_mbstok" => 2,
        "strtol" | "strtoul" | "fgets" | "fseek" | "_gcvt" | "vsprintf" | "memmove" | "memchr"
        | "strncmp" | "_strnicmp" | "strncat" | "_mbsncpy" | "_mbsnbcpy" | "_mbsncmp"
        | "_mbsnicmp" | "_mbsnbicmp" | "_read" | "_write" | "_lseek" | "_vsnprintf" => 3,
        "fread" | "fwrite" | "strftime" | "_snprintf" => 4,
        "sprintf" | "_beginthread" => 8,
        "_beginthreadex" => 6,
        _ => return None,
    })
}

fn cdecl(value: u32) -> Option<ApiOutcome> {
    Some(ApiOutcome::new(value, 0))
}

/// FILE* layout: we keep the host handle in `_file` (offset 16) and an
/// error/eof flag word in `_flag` (offset 12).
pub(crate) fn file_handle(memory: &mut dyn GuestMemory, stream: u32) -> u32 {
    memory.read_u32(stream + 16).unwrap_or(0)
}

fn new_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> u32 {
    let stream = ctx.shared.borrow_mut().heap.alloc(32).unwrap_or(0);
    if stream != 0 {
        let _ = memory.write_bytes(stream, &[0u8; 32]);
        let _ = memory.write_u32(stream + 16, handle);
    }
    stream
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let t = tables(ctx, memory);
    let named = || crate::win32::ucrt::named_ctype(ctx, memory);
    match name {
        "malloc" => cdecl(ctx.shared.borrow_mut().heap.alloc(args[0]).unwrap_or(0)),
        "calloc" => {
            let size = args[0].saturating_mul(args[1]);
            let address = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if address != 0 {
                let _ = memory.fill_bytes(address, 0, size as usize);
            }
            cdecl(address)
        }
        "realloc" => {
            if args[0] == 0 {
                return cdecl(ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0));
            }
            if args[1] == 0 {
                ctx.shared.borrow_mut().heap.free(args[0]);
                return cdecl(0);
            }
            let old_size = ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0);
            if ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) {
                return cdecl(args[0]);
            }
            let address = ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0);
            if address != 0 {
                if let Some(bytes) = memory.read_bytes(args[0], old_size.min(args[1]) as usize) {
                    let _ = memory.write_bytes(address, &bytes);
                }
                ctx.shared.borrow_mut().heap.free(args[0]);
            }
            cdecl(address)
        }
        "_expand" => cdecl(if ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) { args[0] } else { 0 }),
        "_msize" => cdecl(ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0)),
        "_strdup" | "_mbsdup" => {
            if args[0] == 0 {
                return cdecl(0);
            }
            let text = read_cstr(memory, args[0]);
            let address = ctx
                .shared
                .borrow_mut()
                .heap
                .alloc(text.len() as u32 + 1)
                .unwrap_or(0);
            let _ = write_cstr(memory, address, &text);
            cdecl(address)
        }
        "strlen" => cdecl(read_cstr(memory, args[0]).len() as u32),
        "wcslen" => {
            let mut length = 0u32;
            while let Some(bytes) = memory.read_bytes(args[0] + length * 2, 2) {
                if bytes == [0, 0] || length > 1 << 20 {
                    break;
                }
                length += 1;
            }
            cdecl(length)
        }
        "memmove" => {
            // (Both addresses whole for a 64-bit program, #2007.)
            let (to, from) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1));
            if let Some(bytes) = memory.read_bytes_at(from, (args[2] as usize).min(64 << 20)) {
                let _ = memory.write_bytes_at(to, &bytes);
            }
            cdecl(args[0])
        }
        "memchr" => {
            let bytes = memory
                .read_bytes(args[0], args[2] as usize)
                .unwrap_or_default();
            cdecl(
                bytes
                    .iter()
                    .position(|b| *b == args[1] as u8)
                    .map(|p| args[0] + p as u32)
                    .unwrap_or(0),
            )
        }
        "strcmp" | "_stricmp" | "_strcmpi" => {
            let mut a = read_cstr(memory, args[0]);
            let mut b = read_cstr(memory, args[1]);
            if name != "strcmp" {
                a.make_ascii_lowercase();
                b.make_ascii_lowercase();
            }
            cdecl(crate::win32::cstr_cmp(&a, &b).signum() as u32)
        }
        "strncmp" | "_strnicmp" | "_mbsncmp" | "_mbsnicmp" | "_mbsnbicmp" => {
            let mut a = read_cstr(memory, args[0]);
            let mut b = read_cstr(memory, args[1]);
            a.truncate(args[2] as usize);
            b.truncate(args[2] as usize);
            if name.contains('i') && name != "strncmp" {
                a.make_ascii_lowercase();
                b.make_ascii_lowercase();
            }
            cdecl(crate::win32::cstr_cmp(&a, &b).signum() as u32)
        }
        "strcpy" | "_mbscpy" => {
            let text = read_cstr(memory, args[1]);
            let _ = write_cstr(memory, args[0], &text);
            cdecl(args[0])
        }
        "strcat" | "_mbscat" | "strncat" => {
            let mut text = read_cstr(memory, args[0]);
            let mut tail = read_cstr(memory, args[1]);
            if name == "strncat" {
                tail.truncate(args[2] as usize);
            }
            text.extend_from_slice(&tail);
            let _ = write_cstr(memory, args[0], &text);
            cdecl(args[0])
        }
        "_mbsncpy" | "_mbsnbcpy" => {
            let mut text = read_cstr(memory, args[1]);
            text.truncate(args[2] as usize);
            // Zeros up to the count written in place (#348).
            let _ = memory.write_bytes(args[0], &text);
            let _ = memory.fill_bytes(args[0].wrapping_add(text.len() as u32), 0, (args[2] as usize).saturating_sub(text.len()));
            cdecl(args[0])
        }
        "strchr" | "_mbschr" | "strrchr" | "_mbsrchr" => {
            let text = read_cstr(memory, args[0]);
            let ch = args[1] as u8;
            if ch == 0 {
                return cdecl(args[0] + text.len() as u32);
            }
            let found = if name.contains('r') && name != "strchr" && name != "_mbschr" {
                text.iter().rposition(|b| *b == ch)
            } else {
                text.iter().position(|b| *b == ch)
            };
            cdecl(found.map(|p| args[0] + p as u32).unwrap_or(0))
        }
        "strstr" | "_mbsstr" => {
            let hay = read_cstr(memory, args[0]);
            let needle = read_cstr(memory, args[1]);
            if needle.is_empty() {
                return cdecl(args[0]);
            }
            cdecl(
                hay.windows(needle.len())
                    .position(|w| w == needle.as_slice())
                    .map(|p| args[0] + p as u32)
                    .unwrap_or(0),
            )
        }
        "strspn" | "_mbsspn" | "strcspn" | "_mbscspn" | "strpbrk" | "_mbspbrk" => {
            let text = read_cstr(memory, args[0]);
            let set = read_cstr(memory, args[1]);
            let accept = name.ends_with("spn") && !name.contains('c');
            let position = text.iter().position(|b| set.contains(b) != accept);
            if name.ends_with("pbrk") {
                let p = text.iter().position(|b| set.contains(b));
                return cdecl(p.map(|p| args[0] + p as u32).unwrap_or(0));
            }
            cdecl(position.unwrap_or(text.len()) as u32)
        }
        "strtok" | "_mbstok" => {
            let saved = memory.read_u32(t.strtok).unwrap_or(0);
            let start = if args[0] != 0 { args[0] } else { saved };
            if start == 0 {
                return cdecl(0);
            }
            let text = read_cstr(memory, start);
            let delims = read_cstr(memory, args[1]);
            // (The place stays at the text's end once it is used up: a
            // 32-bit MSVCRT's `_mbstok` goes on from the same place,
            // #2425.)
            let Some(begin) = text.iter().position(|b| !delims.contains(b)) else {
                let _ = memory.write_u32(t.strtok, start + text.len() as u32);
                return cdecl(0);
            };
            let end = text[begin..]
                .iter()
                .position(|b| delims.contains(b))
                .map(|p| p + begin);
            match end {
                Some(end) => {
                    let _ = memory.write_bytes(start + end as u32, &[0]);
                    let _ = memory.write_u32(t.strtok, start + end as u32 + 1);
                }
                None => {
                    let _ = memory.write_u32(t.strtok, start + text.len() as u32);
                }
            }
            cdecl(start + begin as u32)
        }
        "_mbsinc" => cdecl(args[0] + 1),
        "_mbsdec" => cdecl(if args[1] > args[0] { args[1] - 1 } else { 0 }),
        "_mbclen" => cdecl(1),
        "_ismbcdigit" => cdecl((args[0] < 0x100 && (args[0] as u8).is_ascii_digit()) as u32),
        "_ismbcspace" => cdecl((args[0] < 0x100 && (args[0] as u8).is_ascii_whitespace()) as u32),
        "_setmbcp" => cdecl(0),
        "_isctype" => cdecl(ctype_flags(args[0], named()) & args[1]),
        "toupper" => cdecl((args[0] as u8).to_ascii_uppercase() as u32),
        "tolower" => cdecl((args[0] as u8).to_ascii_lowercase() as u32),
        "isalpha" => cdecl(ctype_flags(args[0], named()) & 0x103),
        "isdigit" => cdecl(ctype_flags(args[0], named()) & 0x4),
        "isspace" => cdecl(ctype_flags(args[0], named()) & 0x8),
        "isalnum" => cdecl(ctype_flags(args[0], named()) & 0x107),
        "isupper" => cdecl(ctype_flags(args[0], named()) & 0x1),
        "islower" => cdecl(ctype_flags(args[0], named()) & 0x2),
        "isxdigit" => cdecl(ctype_flags(args[0], named()) & 0x80),
        "_strupr" | "_mbsupr" | "_strlwr" | "_mbslwr" => {
            let text = read_cstr(memory, args[0]);
            let converted = if name.contains("upr") {
                text.to_ascii_uppercase()
            } else {
                text.to_ascii_lowercase()
            };
            let _ = memory.write_bytes(args[0], &converted);
            cdecl(args[0])
        }
        "__p___mb_cur_max" => cdecl(t.mb_cur_max),
        "__p__mbctype" => cdecl(t.mbctype),
        "__p__pctype" => cdecl(t.pctype_slot),
        // The calling thread's, shared with the UCRT's functions MSVCRT
        // hands on (#160).
        "__doserrno" => cdecl(crate::win32::ucrt::errno_block(ctx, memory) + 4),
        "_errno" => cdecl(crate::win32::ucrt::errno_block(ctx, memory)),
        "strtol" | "strtoul" | "atol" => {
            let text = read_cstr(memory, args[0]);
            let base = if name == "atol" { 10 } else { args[2] };
            let (value, used) = parse_long(&text, base);
            if name != "atol" && args[1] != 0 {
                let _ = memory.write_u32(args[1], args[0] + used as u32);
            }
            cdecl(if name == "strtoul" {
                value as u32
            } else {
                value.clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32
            })
        }
        "strtod" | "atof" => {
            let text = read_cstr(memory, args[0]);
            let (value, used) = parse_double(&text);
            if name == "strtod" && args[1] != 0 {
                let _ = memory.write_u32(args[1], args[0] + used as u32);
            }
            // Doubles return in ST(0); the CPU backend loads `fpu_result`.
            ctx.shared.borrow_mut().fpu_result = Some(value);
            cdecl(0)
        }
        "_gcvt" => {
            let value = f64::from_bits((args[0] as u64) | ((args[1] as u64) << 32));
            let digits = args[2] as usize;
            let mut text = format!("{value:.*}", digits.saturating_sub(1).min(17));
            if text.contains('.') {
                while text.ends_with('0') {
                    text.pop();
                }
            }
            let _ = write_cstr(memory, args[3.min(args.len() - 1)], text.as_bytes());
            cdecl(args[2])
        }
        "vsprintf" | "_vsnprintf" => {
            let (buffer, limit, format_va, va_list) = if name == "vsprintf" {
                (args[0], usize::MAX, args[1], args[2])
            } else {
                (
                    args[0],
                    args[1] as usize,
                    args[2],
                    args.get(3).copied().unwrap_or(0),
                )
            };
            let format = read_cstr(memory, format_va);
            let mut text =
                crate::win32::controls::format_printf(memory, &format, &[], Some(va_list));
            if text.len() > limit {
                text.truncate(limit);
            }
            let _ = write_cstr(memory, buffer, &text);
            cdecl(text.len() as u32)
        }
        "sprintf" | "_snprintf" => {
            let (buffer, format_va, rest) = if name == "sprintf" {
                (args[0], args[1], &args[2..])
            } else {
                (args[0], args[2], &args[3..])
            };
            let format = read_cstr(memory, format_va);
            let text = crate::win32::controls::format_printf(memory, &format, rest, None);
            let _ = write_cstr(memory, buffer, &text);
            cdecl(text.len() as u32)
        }
        "time" => {
            let now = crate::win32::clock::now_secs() as u32;
            if args[0] != 0 {
                let _ = memory.write_u32(args[0], now);
            }
            cdecl(now)
        }
        "localtime" | "gmtime" => {
            let secs = memory.read_u32(args[0]).unwrap_or(0) as i64;
            let fields = if name == "gmtime" {
                civil(secs)
            } else {
                let (local, daylight) = crate::win32::clock::api::crt_local(secs);
                let mut fields = civil(local);
                fields[8] = i32::from(daylight);
                fields
            };
            let mut bytes = Vec::new();
            for field in fields {
                bytes.extend_from_slice(&field.to_le_bytes());
            }
            let _ = memory.write_bytes(t.tm, &bytes);
            cdecl(t.tm)
        }
        "mktime" => {
            let bytes = memory
                .read_bytes(args[0], 36)
                .unwrap_or_else(|| vec![0; 36]);
            let v = |i: usize| {
                i32::from_le_bytes([
                    bytes[i * 4],
                    bytes[i * 4 + 1],
                    bytes[i * 4 + 2],
                    bytes[i * 4 + 3],
                ]) as i64
            };
            // A local time, with tm_isdst as given (negative: found out).
            let (year, month) = (v(5) + 1900 + v(4).div_euclid(12), v(4).rem_euclid(12) + 1);
            let days = days_from_civil(year, month, 1) + v(3) - 1;
            let local = days * 86400 + v(2) * 3600 + v(1) * 60 + v(0);
            // MSVCRT's time_t is 32 bits: -1 beyond 2038 too.
            let secs = crate::win32::clock::api::crt_utc(local, v(8) as i32);
            cdecl(if secs > i32::MAX as i64 { u32::MAX } else { secs as u32 })
        }
        "strftime" => {
            let format = read_cstr(memory, args[2]);
            let bytes = memory
                .read_bytes(args[3], 36)
                .unwrap_or_else(|| vec![0; 36]);
            let v = |i: usize| {
                i32::from_le_bytes([
                    bytes[i * 4],
                    bytes[i * 4 + 1],
                    bytes[i * 4 + 2],
                    bytes[i * 4 + 3],
                ])
            };
            let months = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ];
            let days = [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ];
            let mut out = String::new();
            let mut chars = format.iter().copied().peekable();
            while let Some(c) = chars.next() {
                if c != b'%' {
                    out.push(c as char);
                    continue;
                }
                let mut spec = chars.next().unwrap_or(b'%');
                if spec == b'#' {
                    spec = chars.next().unwrap_or(b'%');
                }
                match spec {
                    b'Y' => out += &(v(5) + 1900).to_string(),
                    b'y' => out += &format!("{:02}", (v(5) + 1900) % 100),
                    b'm' => out += &format!("{:02}", v(4) + 1),
                    b'd' => out += &format!("{:02}", v(3)),
                    b'H' => out += &format!("{:02}", v(2)),
                    b'I' => out += &format!("{:02}", (v(2) + 11) % 12 + 1),
                    b'M' => out += &format!("{:02}", v(1)),
                    b'S' => out += &format!("{:02}", v(0)),
                    b'p' => out += if v(2) < 12 { "AM" } else { "PM" },
                    b'B' => out += months[(v(4).clamp(0, 11)) as usize],
                    b'b' => out += &months[(v(4).clamp(0, 11)) as usize][..3],
                    b'A' => out += days[(v(6).clamp(0, 6)) as usize],
                    b'a' => out += &days[(v(6).clamp(0, 6)) as usize][..3],
                    b'j' => out += &format!("{:03}", v(7) + 1),
                    b'x' => {
                        out += &format!("{:02}/{:02}/{:02}", v(4) + 1, v(3), (v(5) + 1900) % 100)
                    }
                    b'X' => out += &format!("{:02}:{:02}:{:02}", v(2), v(1), v(0)),
                    b'c' => {
                        out += &format!(
                            "{:02}/{:02}/{:02} {:02}:{:02}:{:02}",
                            v(4) + 1,
                            v(3),
                            (v(5) + 1900) % 100,
                            v(2),
                            v(1),
                            v(0)
                        )
                    }
                    b'%' => out.push('%'),
                    _ => {}
                }
            }
            let mut bytes = out.into_bytes();
            if bytes.len() + 1 > args[1] as usize {
                return cdecl(0);
            }
            bytes.truncate(args[1] as usize - 1);
            let _ = write_cstr(memory, args[0], &bytes);
            cdecl(bytes.len() as u32)
        }
        "srand" => {
            ctx.shared.borrow_mut().crt.rand_state = args[0];
            cdecl(0)
        }
        "?set_terminate@@YAP6AXXZP6AXXZ@Z" | "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z" => cdecl(0),
        "abort" => Some(ApiOutcome {
            wide: None,
            value: 0,
            arg_count: 0,
            exit_code: Some(3),
        }),
        "_beginthreadex" | "_beginthread" => {
            eprintln!("[crt] {name}: threads are not supported; reporting failure");
            cdecl(0)
        }
        "_endthreadex" => Some(ApiOutcome {
            wide: None,
            value: 0,
            arg_count: 0,
            exit_code: Some(0),
        }),

        // ── stdio over host files ──
        "_open_osfhandle" => cdecl(args[0]),
        "_get_osfhandle" | "_fileno" => cdecl(if name == "_fileno" {
            file_handle(memory, args[0])
        } else {
            args[0]
        }),
        "_fdopen" => cdecl(new_stream(ctx, memory, args[0])),
        "fopen" => {
            let path = read_path(ctx, memory, args[0]);
            let mode = read_cstr(memory, args[1]);
            let write = mode.contains(&b'w') || mode.contains(&b'a') || mode.contains(&b'+');
            let read = mode.contains(&b'r') || mode.contains(&b'+');
            let truncate = mode.contains(&b'w');
            // "a" and "a+": every write at the end, whatever fseek did
            // (#580).
            let append = mode.starts_with(b"a");
            match open_file_with(
                ctx,
                &path,
                read,
                write,
                write && !mode.starts_with(b"r"),
                truncate,
                false,
                append,
            ) {
                Ok(handle) => {
                    if mode.contains(&b'a') {
                        seek_file(ctx, handle, 0, 2);
                    }
                    cdecl(new_stream(ctx, memory, handle))
                }
                // errno and _doserrno from the Win32 error (#160).
                Err(error) => {
                    crate::win32::ucrt::set_dos_error(ctx, memory, error);
                    cdecl(0)
                }
            }
        }
        "fclose" => {
            let handle = file_handle(memory, args[0]);
            close_file(ctx, handle);
            ctx.shared.borrow_mut().heap.free(args[0]);
            cdecl(0)
        }
        "fflush" => cdecl(0),
        "clearerr" => {
            let _ = memory.write_u32(args[0] + 12, 0);
            cdecl(0)
        }
        "fseek" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                if seek_file(ctx, handle, args[1] as i32 as i64, args[2]).is_some() {
                    0
                } else {
                    u32::MAX
                },
            )
        }
        "ftell" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                seek_file(ctx, handle, 0, 1)
                    .map(|p| p as u32)
                    .unwrap_or(u32::MAX),
            )
        }
        "rewind" => {
            let handle = file_handle(memory, args[0]);
            seek_file(ctx, handle, 0, 0);
            cdecl(0)
        }
        "fgetpos" => {
            let handle = file_handle(memory, args[0]);
            let position = seek_file(ctx, handle, 0, 1).unwrap_or(0);
            let _ = memory.write_u32(args[1], position as u32);
            let _ = memory.write_u32(args[1] + 4, (position >> 32) as u32);
            cdecl(0)
        }
        "fsetpos" => {
            let handle = file_handle(memory, args[0]);
            let position = memory.read_u32(args[1]).unwrap_or(0);
            seek_file(ctx, handle, position as i64, 0);
            cdecl(0)
        }
        "fread" => {
            let handle = file_handle(memory, args[3]);
            let size = args[1].max(1) as usize;
            let bytes = read_file(ctx, memory, handle, size * args[2] as usize).unwrap_or_default();
            let _ = memory.write_bytes(args[0], &bytes);
            let items = bytes.len() / size;
            if items < args[2] as usize {
                let _ = memory.write_u32(args[3] + 12, 0x10);
            }
            cdecl(items as u32)
        }
        "fwrite" => {
            let handle = file_handle(memory, args[3]);
            let size = args[1].max(1) as usize;
            let bytes = memory
                .read_bytes(args[0], size * args[2] as usize)
                .unwrap_or_default();
            let (redirected, lost) = {
                let shared = ctx.shared.borrow();
                (shared.std_handles[1], shared.crt_no_std[1])
            };
            let written = if handle == 0 && lost {
                // No standard output (#1224): as if written, as Windows'
                // C runtime answers printf to it (`std1209.c`); OTW's log
                // keeps it.
                let _ = std::io::stdout().write_all(&bytes);
                bytes.len()
            } else if handle == 0 && redirected != 0 {
                // Standard output its parent gave it (a pipe, a file).
                write_file(ctx, memory, redirected, &bytes).unwrap_or(0)
            } else if handle == 0 {
                if !crate::win32::console::write_std(ctx, memory, 1, &bytes) {
                    let _ = std::io::stdout().write_all(&bytes);
                }
                bytes.len()
            } else {
                write_file(ctx, memory, handle, &bytes).unwrap_or(0)
            };
            cdecl((written / size) as u32)
        }
        "fgets" => {
            let handle = file_handle(memory, args[2]);
            let mut line = Vec::new();
            while line.len() + 1 < args[1] as usize {
                let Some(byte) = read_file(ctx, memory, handle, 1) else {
                    break;
                };
                let Some(&byte) = byte.first() else { break };
                line.push(byte);
                if byte == b'\n' {
                    break;
                }
            }
            if line.is_empty() {
                return cdecl(0);
            }
            let _ = write_cstr(memory, args[0], &line);
            cdecl(args[0])
        }
        "fgetc" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                read_file(ctx, memory, handle, 1)
                    .and_then(|b| b.first().copied())
                    .map(|b| b as u32)
                    .unwrap_or(u32::MAX),
            )
        }
        "fputs" | "fputc" => {
            let handle = file_handle(memory, args[1]);
            let bytes = if name == "fputs" {
                read_cstr(memory, args[0])
            } else {
                vec![args[0] as u8]
            };
            write_file(ctx, memory, handle, &bytes);
            cdecl(if name == "fputc" { args[0] & 0xFF } else { 0 })
        }
        "_isatty" => cdecl(0),
        "_close" => {
            close_file(ctx, args[0]);
            cdecl(0)
        }
        "_read" => {
            let bytes = read_file(ctx, memory, args[0], args[2] as usize).unwrap_or_default();
            let _ = memory.write_bytes(args[1], &bytes);
            cdecl(bytes.len() as u32)
        }
        "_write" => {
            let bytes = memory
                .read_bytes(args[1], args[2] as usize)
                .unwrap_or_default();
            // A pipe whose reader is gone: -1, errno from its error
            // (#1581).
            match write_handle(ctx, memory, args[0], &bytes) {
                Ok(written) => cdecl(written as u32),
                Err(0) => cdecl(0),
                Err(code) => {
                    crate::win32::ucrt::set_dos_error(ctx, memory, code);
                    cdecl(u32::MAX)
                }
            }
        }
        "_lseek" => cdecl(
            seek_file(ctx, args[0], args[1] as i32 as i64, args[2])
                .map(|p| p as u32)
                .unwrap_or(u32::MAX),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod writers_guard_tests;
#[cfg(test)]
mod own_output_tests;
#[cfg(test)]
mod program_files_tests;

/// Paths are Unicode end to end (#706): a W function's whole, an A
/// function's through the code page, OTW's own calls' in UTF-8; for
/// 32- and 64-bit programs, as their imports call the functions.
#[cfg(test)]
mod unicode_paths;

#[cfg(test)]
mod dos_devices_tests;
