//! KERNEL32's `FindFirstStreamW` and `FindNextStreamW` (#2588, #2668):
//! a file's unnamed stream `::$DATA` of its byte length, then
//! `ERROR_HANDLE_EOF` (as measured by `scripts/windows-oracle/nana2588.cpp`
//! section `streams`, Server 2022 and 2025, x64 and x86).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, INVALID};
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;
use crate::win32::{unicode, ApiContext, FindSearch, GuestMemory};

/// `sizeof(WIN32_FIND_STREAM_DATA)`: `LARGE_INTEGER StreamSize` (8 bytes)
/// and `WCHAR cStreamName[MAX_PATH + 36]` (296 code units, 592 bytes).
const STREAM_DATA_BYTES: usize = 8 + (260 + 36) * 2;

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_TOO_MANY_OPEN_FILES: u32 = 4;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_HANDLE_EOF: u32 = 38;
const ERROR_INVALID_PARAMETER: u32 = 87;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// `FindFirstStreamW(lpFileName, InfoLevel, lpFindStreamData, dwFlags)`.
pub(super) fn find_first(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name_va: u64,
    level: u32,
    data_va: u64,
    flags: u32,
) -> u32 {
    if level != 0 || flags != 0 || data_va == 0 {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return INVALID;
    }
    let units = unicode::read_wstr_at(memory, name_va);
    if name_va == 0 || units.is_empty() {
        set_error(ctx, ERROR_PATH_NOT_FOUND);
        return INVALID;
    }
    let raw = crate::win32::crt::wide_path(&units);
    let (path, stream) = match crate::win32::crt::default_stream(&raw) {
        Some(file) => (file.to_vec(), true),
        None => (raw, false),
    };
    crate::win32::system_files::provide(ctx, &path);
    let paths = crate::win32::crt::Paths::of(ctx);
    let found = crate::win32::slow::io(ctx, || {
        let host = paths.resolve(&path, crate::win32::security::FileOp::Read)?;
        if let Some(code) = crate::win32::file_errors::attributes(&path, &host) {
            return Err(code);
        }
        if crate::win32::shares::with(|s| s.is_pending(&host.to_string_lossy())) {
            return Err(ERROR_ACCESS_DENIED);
        }
        if stream && host.is_dir() {
            return Err(ERROR_ACCESS_DENIED);
        }
        match std::fs::metadata(&host) {
            Ok(meta) if meta.is_dir() => Ok(None),
            Ok(meta) => Ok(Some(meta.len())),
            Err(_) => Err(2), // ERROR_FILE_NOT_FOUND
        }
    });
    let found = match found {
        Err(ERROR_ACCESS_DENIED) => {
            let text = String::from_utf8_lossy(&path).into_owned();
            match crate::win32::ntfile::brokered_attributes(ctx, memory, &text) {
                Some(attr) if attr.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 => {
                    if stream { Err(ERROR_ACCESS_DENIED) } else { Ok(None) }
                }
                Some(attr) => Ok(Some(attr.size)),
                None => Err(ERROR_ACCESS_DENIED),
            }
        }
        other => other,
    };
    let size = match found {
        Err(code) => {
            set_error(ctx, code);
            return INVALID;
        }
        // A folder has no unnamed data stream (`nana2588.cpp` `folder`).
        Ok(None) => {
            set_error(ctx, ERROR_HANDLE_EOF);
            return INVALID;
        }
        Ok(Some(size)) => size,
    };
    let handle = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(handle) = shared.alloc_kernel_handle() else {
            drop(shared);
            set_error(ctx, ERROR_TOO_MANY_OPEN_FILES);
            return INVALID;
        };
        shared.finds.insert(handle, FindSearch { entries: Vec::new(), next: 0, details: Vec::new() });
        handle
    };
    let mut bytes = vec![0u8; STREAM_DATA_BYTES];
    bytes[..8].copy_from_slice(&size.to_le_bytes());
    for (i, unit) in "::$DATA".encode_utf16().enumerate() {
        bytes[8 + i * 2..10 + i * 2].copy_from_slice(&unit.to_le_bytes());
    }
    let _ = memory.write_bytes_at(data_va, &bytes);
    handle
}

/// `FindNextStreamW(hFindStream, lpFindStreamData)`: OTW's files have only
/// their unnamed stream, so any open search (stream or file, #2668) is at
/// `ERROR_HANDLE_EOF`, and anything else is `ERROR_INVALID_HANDLE`.
pub(super) fn find_next(ctx: &ApiContext, handle: u64) -> u32 {
    let is_search = u32::try_from(handle)
        .ok()
        .is_some_and(|h| ctx.shared.borrow().finds.contains_key(&h) || crate::win32::netfs::found_name(ctx, h).is_some());
    set_error(ctx, if is_search { ERROR_HANDLE_EOF } else { ERROR_INVALID_HANDLE });
    0
}
