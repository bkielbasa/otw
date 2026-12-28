//! GetFileMUIInfo (#2260): whether a file is the main file of satellites,
//! a satellite or neither, the two checksums that keep them together, and
//! its language, all from its "MUI" resource. As measured by
//! `scripts/windows-oracle/kern2260.c`, section `misc`:
//!
//! - A file without that resource is of type 1 (asked for the type, or
//!   for nothing), the size set to 0; asked only for something else it is
//!   ERROR_RESOURCE_DATA_NOT_FOUND. With it, the size stays.
//! - No structure and a size of 0 asks for the size.
//! - A success leaves the last error at 0. What is no PE file is
//!   ERROR_BAD_EXE_FORMAT.
//!
//! Inferred, not measured: a main file's language is the one its resource
//! names for the last resort, as the documentation of
//! MUI_QUERY_LANGUAGE_NAME has it (where Windows was asked both of the
//! resource's names were the same). MUI_QUERY_RESOURCE_TYPES of a file
//! with the resource is not written: ERROR_NOT_SUPPORTED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::peresources::{self, Id};
use super::{read_text_at, set_error, whole};
use crate::win32::security::FileOp;
use crate::win32::{crt, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_RESOURCE_DATA_NOT_FOUND: u32 = 1812;

const QUERY_TYPE: u32 = 1;
const QUERY_CHECKSUM: u32 = 2;
const QUERY_LANGUAGE_NAME: u32 = 4;
const QUERY_RESOURCE_TYPES: u32 = 8;

/// FILEMUIINFO: its size with its first eight bytes of names, and where
/// the type, the checksum (the service's after it), the language's offset
/// and the names are.
const SIZE: u32 = 0x50;
const FILE_TYPE: u64 = 8;
const CHECKSUM: u64 = 0xC;
const SERVICE_CHECKSUM: u64 = 0x1C;
const LANGUAGE: u64 = 0x2C;
const NAMES: u32 = 0x48;

const NOT_LANGUAGE_NEUTRAL: u32 = 1;
const MAIN: u32 = 2;
const SATELLITE: u32 = 4;

/// The resource's signature, and where in it are the file's type (its low
/// bits: 1 a main file, 2 a satellite), the checksums, and the offset and
/// size of the language's name and of the last resort's.
const SIGNATURE: u32 = 0xFECD_FECD;
const RESOURCE_TYPE: usize = 0x10;
const RESOURCE_SERVICE_CHECKSUM: usize = 0x1C;
const RESOURCE_CHECKSUM: usize = 0x2C;
const RESOURCE_LANGUAGE: usize = 0x74;
const RESOURCE_LAST_RESORT: usize = 0x7C;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "GetFileMUIInfo").then_some(4)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let (path, info, size) = (whole(ctx, args, 1), whole(ctx, args, 2), whole(ctx, args, 3));
    let (value, error) = match query(ctx, memory, args[0], path, info, size) {
        Ok(()) => (1, 0),
        Err(error) => (0, error),
    };
    set_error(ctx, error);
    Some(value)
}

fn number(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The UTF-16 text whose offset and size in bytes are at `at`.
fn text(data: &[u8], at: usize) -> Vec<u8> {
    let (start, size) = (number(data, at) as usize, number(data, at + 4) as usize);
    let bytes = start.checked_add(size).and_then(|end| data.get(start..end)).unwrap_or_default();
    bytes.chunks_exact(2).take_while(|unit| unit != &[0, 0]).flatten().copied().collect()
}

/// The file's "MUI" resource; None without one.
fn resource(ctx: &ApiContext, path: &str) -> Result<Option<Vec<u8>>, u32> {
    crate::win32::system_files::provide(ctx, path.as_bytes());
    let host = crt::resolve(ctx, path.as_bytes(), FileOp::Read)?;
    let file = std::fs::read(&host).map_err(|_| ERROR_FILE_NOT_FOUND)?;
    if !peresources::is_image(&file) {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    let resources = peresources::read(&file)?;
    let kind = Id::Name("MUI".encode_utf16().collect());
    let found = resources.languages(&kind, &Id::Number(1)).find(|data| number(data, 0) == SIGNATURE).cloned();
    Ok(found)
}

fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, path: u64, info: u64, size: u64) -> Result<(), u32> {
    let room = if size == 0 { None } else { memory.read_u32_at(size) }.ok_or(ERROR_INVALID_PARAMETER)?;
    if path == 0 || flags & !(QUERY_TYPE | QUERY_CHECKSUM | QUERY_LANGUAGE_NAME | QUERY_RESOURCE_TYPES) != 0 || (info == 0 && room != 0) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if info != 0 && room < SIZE {
        let _ = memory.write_u32_at(size, SIZE);
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    if info != 0 && memory.read_u32_at(info).unwrap_or(0) < SIZE {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let path = String::from_utf16_lossy(&read_text_at(memory, path, true));
    let found = resource(ctx, &path);
    let asks_type = flags == 0 || flags & QUERY_TYPE != 0;
    let Ok(Some(data)) = found else {
        let done = found.and(if asks_type { Ok(()) } else { Err(ERROR_RESOURCE_DATA_NOT_FOUND) });
        let _ = memory.write_u32_at(size, if info == 0 && done.is_ok() { SIZE } else { 0 });
        if info != 0 && done.is_ok() {
            let _ = memory.write_u32_at(info + FILE_TYPE, NOT_LANGUAGE_NEUTRAL);
        }
        return done;
    };
    if flags & QUERY_RESOURCE_TYPES != 0 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let main = number(&data, RESOURCE_TYPE) & 1 != 0;
    let mut language = Vec::new();
    if flags & QUERY_LANGUAGE_NAME != 0 {
        language = text(&data, if main { RESOURCE_LAST_RESORT } else { RESOURCE_LANGUAGE });
        if language.is_empty() {
            language = text(&data, RESOURCE_LANGUAGE);
        }
        language.extend([0, 0]);
    }
    let needed = SIZE.max(NAMES + language.len() as u32);
    if info == 0 || room < needed {
        let _ = memory.write_u32_at(size, needed);
        return if info == 0 { Ok(()) } else { Err(ERROR_INSUFFICIENT_BUFFER) };
    }
    if asks_type {
        let _ = memory.write_u32_at(info + FILE_TYPE, if main { MAIN } else { SATELLITE });
    }
    if flags & QUERY_CHECKSUM != 0 {
        for (from, to) in [(RESOURCE_CHECKSUM, CHECKSUM), (RESOURCE_SERVICE_CHECKSUM, SERVICE_CHECKSUM)] {
            if let Some(sum) = data.get(from..from + 16) {
                let _ = memory.write_bytes_at(info + to, sum);
            }
        }
    }
    if !language.is_empty() {
        let _ = memory.write_u32_at(info + LANGUAGE, NAMES);
        let _ = memory.write_bytes_at(info + u64::from(NAMES), &language);
    }
    Ok(())
}

#[cfg(test)]
#[path = "kernel32_mui_tests.rs"]
mod tests;
