//! The C runtime's file status and file times (#789): the `_stat`,
//! `_fstat`, `_findfirst`/`_findnext` and `_utime`/`_futime` families, in
//! the UCRT's forms by their time and size widths (`_stat32`,
//! `_stat32i64`, `_stat64`, `_stat64i32`, and the same for the others;
//! MSVCRT's `_stat`, `_stati64`, `_findfirst`... are these under its own
//! names, `msvcrt` and `msvcrt64`).
//!
//! The Microsoft C runtime turns a file's FILETIME into a `time_t` through
//! local time and `__loctotime_t`, which refuses a time before 1970 or
//! past the end of its `time_t` (2038-01-19 03:14:07 for a 32-bit one,
//! 3000-12-31 23:59:59 for a 64-bit one): such a time, and a FILETIME of
//! 0 (none), is -1 in the structure, the call itself succeeds. Setting
//! one with `_utime` fails the other way: a time outside that range is
//! EINVAL and the file keeps its times.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// 1970-01-01 as a FILETIME.
const EPOCH: u64 = 116_444_736_000_000_000;
/// `_MAX__TIME64_T`: 3000-12-31 23:59:59 UTC.
const MAX_TIME64: i64 = 32_535_215_999;

/// The widths of a structure's times and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Widths {
    pub time64: bool,
    pub size64: bool,
}

impl Widths {
    /// By a name's suffix: `32`, `32i64`, `64`, `64i32`.
    fn of(suffix: &str) -> Option<Widths> {
        let (time64, size64) = match suffix {
            "32" => (false, false),
            "32i64" => (false, true),
            "64" => (true, true),
            "64i32" => (true, false),
            _ => return None,
        };
        Some(Widths { time64, size64 })
    }

    fn max_time(self) -> i64 {
        if self.time64 { MAX_TIME64 } else { i32::MAX as i64 }
    }

    /// A `time_t` of this width, little-endian.
    fn time_bytes(self, time: i64) -> Vec<u8> {
        if self.time64 { time.to_le_bytes().to_vec() } else { (time as i32).to_le_bytes().to_vec() }
    }
}

/// A FILETIME as the C runtime's `time_t`: -1 for none (0), one before
/// 1970 or one past the type's last second.
pub(super) fn crt_time(filetime: u64, widths: Widths) -> i64 {
    match filetime.checked_sub(EPOCH) {
        Some(after) if filetime != 0 => {
            let seconds = (after / 10_000_000) as i64;
            if seconds > widths.max_time() { -1 } else { seconds }
        }
        _ => -1,
    }
}

/// A `time_t` to set as a FILETIME; None for one `_utime` refuses
/// (EINVAL): before 1970 or past the type's last second.
pub(super) fn filetime_to_set(time: i64, widths: Widths) -> Option<u64> {
    (0..=widths.max_time()).contains(&time).then(|| EPOCH + time as u64 * 10_000_000)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Stat { wide: bool },
    Fstat,
    Find { wide: bool, first: bool },
    Utime { wide: bool },
    Futime,
}

fn kind(name: &str) -> Option<(Kind, Widths)> {
    const PREFIXES: &[(&str, Kind)] = &[
        ("_wfindfirst", Kind::Find { wide: true, first: true }),
        ("_wfindnext", Kind::Find { wide: true, first: false }),
        ("_findfirst", Kind::Find { wide: false, first: true }),
        ("_findnext", Kind::Find { wide: false, first: false }),
        ("_wstat", Kind::Stat { wide: true }),
        ("_fstat", Kind::Fstat),
        ("_stat", Kind::Stat { wide: false }),
        ("_wutime", Kind::Utime { wide: true }),
        ("_futime", Kind::Futime),
        ("_utime", Kind::Utime { wide: false }),
    ];
    PREFIXES.iter().find_map(|&(prefix, kind)| {
        let widths = Widths::of(name.strip_prefix(prefix)?)?;
        // (`_utime` and `_futime` come in 32 and 64 only.)
        let timed = matches!(kind, Kind::Utime { .. } | Kind::Futime);
        (!timed || widths.time64 == widths.size64).then_some((kind, widths))
    })
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    if name == "_findclose" {
        return Some(1);
    }
    kind(name).map(|_| 2)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let signed = |value: i64| Some(ApiOutcome::wide(value as u64, count));
    if name == "_findclose" {
        return ok(find(ctx, memory, None, arg(0), 0));
    }
    let (kind, widths) = kind(name)?;
    match kind {
        Kind::Stat { wide } => {
            let path = path_arg(ctx, memory, arg(0), wide);
            match crt::host_path_in(ctx, &path).and_then(|host| std::fs::metadata(host).ok()) {
                Some(metadata) => {
                    // (The structure whole, here and below: #2247.)
                    write_stat(memory, arg(1), &metadata, crate::win32::kernel32::metadata_times(&metadata), widths);
                    ok(0)
                }
                None => {
                    set_dos_error(ctx, memory, 2); // ERROR_FILE_NOT_FOUND
                    signed(-1)
                }
            }
        }
        Kind::Fstat => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => {
                let metadata = ctx.shared.borrow().files.get(&handle).and_then(|f| f.metadata().ok());
                match metadata {
                    Some(metadata) => {
                        // (The handle's times: those a -1 keeps, #752.)
                        let times = crate::win32::kernel32::handle_times(ctx, handle, &metadata);
                        write_stat(memory, arg(1), &metadata, times, widths);
                    }
                    // A pipe: a FIFO.
                    None => character_device(memory, arg(1), 0x1000, widths),
                }
                ok(0)
            }
            Some(Fd::Std(_)) => {
                character_device(memory, arg(1), 0x2000, widths);
                ok(0)
            }
            None => {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        },
        Kind::Find { wide, first } => {
            let value = find(ctx, memory, Some((wide, first, widths)), arg(0), arg(1));
            // A handle of a 32-bit process, or -1, as an intptr_t.
            ok(if value == u64::MAX && memory.ptr_size() == 4 { u64::from(u32::MAX) } else { value })
        }
        Kind::Utime { wide } => {
            // As the UCRT: the file opened for writing (EACCES for a
            // folder or a read-only file, ENOENT for none), then _futime.
            let path = path_arg(ctx, memory, arg(0), wide);
            match open_path(ctx, &path, 0x8002, super::textmode::Mode::Binary) {
                Ok(fd) => {
                    let result = futime(ctx, memory, fd, arg(1), widths);
                    close_fd(ctx, fd);
                    signed(result)
                }
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        Kind::Futime => signed(futime(ctx, memory, p(0) as i32, arg(1), widths)),
    }
}

/// `_futime(fd, times)`: the access and write times of `times` (a
/// `__utimbuf32` or `__utimbuf64`: actime, modtime), or now for NULL.
fn futime(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, times: u64, widths: Widths) -> i64 {
    let Some(Fd::File(handle)) = fd_of(ctx, fd) else {
        set_errno(ctx, memory, EBADF);
        return -1;
    };
    let (accessed, written) = if times == 0 {
        let now = crate::win32::clock::now_filetime();
        (Some(now), Some(now))
    } else {
        let read = |memory: &mut dyn GuestMemory, at: u64| {
            if widths.time64 {
                memory.read_u64_at(at).map(|t| t as i64)
            } else {
                memory.read_u32_at(at).map(|t| t as i32 as i64)
            }
        };
        let step = if widths.time64 { 8 } else { 4 };
        let accessed = read(memory, times).and_then(|t| filetime_to_set(t, widths));
        let written = read(memory, times + step).and_then(|t| filetime_to_set(t, widths));
        (accessed, written)
    };
    let (Some(accessed), Some(written)) = (accessed, written) else {
        set_errno(ctx, memory, EINVAL);
        return -1;
    };
    match crate::win32::kernel32::set_handle_times(ctx, handle, 0, accessed, written) {
        Ok(()) => 0,
        Err(error) => {
            set_dos_error(ctx, memory, error);
            -1
        }
    }
}

/// The bytes of a `struct _stat` of `widths`: the device, mode, links and
/// size, then the access, write and creation times.
fn stat_bytes(mode: u16, size: u64, times: [i64; 3], widths: Widths) -> Vec<u8> {
    let length = match (widths.time64, widths.size64) {
        (false, false) => 36,
        (true, true) => 56,
        _ => 48,
    };
    let mut bytes = vec![0u8; length];
    bytes[6..8].copy_from_slice(&mode.to_le_bytes());
    bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
    let times_at = if widths.size64 {
        bytes[24..32].copy_from_slice(&size.to_le_bytes());
        32
    } else {
        bytes[20..24].copy_from_slice(&(size.min(i32::MAX as u64) as u32).to_le_bytes());
        24
    };
    let mut at = times_at;
    for time in times {
        let field = widths.time_bytes(time);
        bytes[at..at + field.len()].copy_from_slice(&field);
        at += field.len();
    }
    bytes
}

/// Fill a `struct _stat` of `widths` for a file: `times` its FILETIMEs
/// (created, accessed, written).
pub(super) fn write_stat(memory: &mut dyn GuestMemory, va: impl Into<u64>, metadata: &std::fs::Metadata, times: (u64, u64, u64), widths: Widths) {
    let directory = metadata.is_dir();
    let mut mode: u16 = if directory { 0x4000 | 0x49 } else { 0x8000 };
    mode |= 0x124; // readable
    if !metadata.permissions().readonly() {
        mode |= 0x92;
    }
    let (created, accessed, written) = times;
    let size = if directory { 0 } else { metadata.len() };
    // st_atime, st_mtime, st_ctime (the creation time on Windows).
    let times = [crt_time(accessed, widths), crt_time(written, widths), crt_time(created, widths)];
    let mut bytes = stat_bytes(mode, size, times, widths);
    bytes[0..4].copy_from_slice(&2u32.to_le_bytes()); // st_dev: drive C:
    bytes[16..20].copy_from_slice(&2u32.to_le_bytes()); // st_rdev
    let _ = memory.write_bytes_at(va.into(), &bytes);
}

/// A device's `struct _stat` (`mode` its type), readable and writable.
pub(super) fn character_device(memory: &mut dyn GuestMemory, va: impl Into<u64>, mode: u16, widths: Widths) {
    let _ = memory.write_bytes_at(va.into(), &stat_bytes(mode | 0x1B6, 0, [0; 3], widths));
}

/// `_findfirst`, `_findnext` (`how`: wide, first, widths) and
/// `_findclose` (None): a folder's entries, as MinGW-w64's `opendir`
/// and `readdir` read them (VLC finds its plugins with them).
/// KERNEL32's FindFirstFile does the search; the entry is copied into a
/// `_finddata_t` of the widths (`finddata`). Failure: -1, errno from the
/// search's Win32 error (ENOENT for a name not found).
fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, how: Option<(bool, bool, Widths)>, a0: u64, a1: u64) -> u64 {
    const FAILED: u64 = u64::MAX;
    const ERROR_INVALID_HANDLE: u32 = 6;
    // (Passed on with the program's own pattern: an A search's paths are
    // in the code page, as the program's call takes them, #706; whole, in
    // the call's own scope: a pattern above 4 GiB was read at its low
    // half, #2247.)
    let kernel32 = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| {
        let import = crate::kernel::pe::ImportName::ByName(function.into());
        let narrow: Vec<u32> = args.iter().map(|&value| value as u32).collect(); // guard: values (whole in the scope)
        crate::win32::x64::as_call(ctx, args, || {
            crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &import, &narrow, 0).map_or(0, |o| o.value)
        })
    };
    let fail = |memory: &mut dyn GuestMemory| {
        // FindFirstFile's error (no such file or folder: ENOENT).
        let error = match ctx.shared.borrow().last_error {
            0 => 2,
            error => error,
        };
        set_dos_error(ctx, memory, error);
        FAILED
    };
    // A search's handle is a small number of OTW's: a value that does
    // not fit 32 bits is no search (ERROR_INVALID_HANDLE, as FindClose
    // says of one), and the search at its low half goes on (#2247).
    if (how.is_none() || how.is_some_and(|(_, first, _)| !first)) && a0 > u64::from(u32::MAX) {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
        return fail(memory);
    }
    let Some((wide, first, widths)) = how else {
        return if kernel32(memory, "FindClose", &[a0]) != 0 { 0 } else { fail(memory) };
    };
    // WIN32_FIND_DATAA or W, for the search to fill.
    let size = if wide { 592 } else { 320 };
    let Some(data) = ctx.shared.borrow_mut().heap.alloc(size) else {
        return fail(memory);
    };
    let suffix = if wide { "W" } else { "A" };
    let found = if first {
        kernel32(memory, &format!("FindFirstFile{suffix}"), &[a0, u64::from(data)])
    } else {
        kernel32(memory, &format!("FindNextFile{suffix}"), &[a0, u64::from(data)])
    };
    let result = if (first && found == u32::MAX) || (!first && found == 0) {
        fail(memory)
    } else {
        let entry = memory.read_bytes(data, size as usize).unwrap_or_default();
        let _ = memory.write_bytes_at(a1, &finddata(&entry, wide, widths));
        if first { u64::from(found) } else { 0 }
    };
    ctx.shared.borrow_mut().heap.free(data);
    result
}

/// A `_finddata_t` of `widths` (`_wfinddata_t` when `wide`) for a
/// WIN32_FIND_DATA: the attributes (u32), the creation, access and write
/// times, the size and the name (260 characters).
fn finddata(entry: &[u8], wide: bool, widths: Widths) -> Vec<u8> {
    let u32_at = |at: usize| entry.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let filetime = |at: usize| u64::from(u32_at(at)) | u64::from(u32_at(at + 4)) << 32;
    // The times after the attributes, 8-aligned when they are 64-bit.
    let times_at: usize = if widths.time64 { 8 } else { 4 };
    let size_at = times_at + 3 * if widths.time64 { 8 } else { 4 };
    let size_at = if widths.size64 { size_at.next_multiple_of(8) } else { size_at };
    let name_at = size_at + if widths.size64 { 8 } else { 4 };
    let name_length = if wide { 520 } else { 260 };
    let aligned = if widths.time64 || widths.size64 { 8 } else { 4 };
    let mut out = vec![0u8; (name_at + name_length).next_multiple_of(aligned)];
    out[0..4].copy_from_slice(&u32_at(0).to_le_bytes());
    let mut at = times_at;
    for source in [4, 12, 20] {
        let field = widths.time_bytes(crt_time(filetime(source), widths));
        out[at..at + field.len()].copy_from_slice(&field);
        at += field.len();
    }
    // nFileSizeHigh at 28, nFileSizeLow at 32.
    let size = u64::from(u32_at(28)) << 32 | u64::from(u32_at(32));
    if widths.size64 {
        out[size_at..size_at + 8].copy_from_slice(&size.to_le_bytes());
    } else {
        out[size_at..size_at + 4].copy_from_slice(&(size as u32).to_le_bytes());
    }
    let name = &entry[44..(44 + name_length).min(entry.len())];
    out[name_at..name_at + name.len()].copy_from_slice(name);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    use super::super::tests::Sparse;

    const W32: Widths = Widths { time64: false, size64: false };
    const W32I64: Widths = Widths { time64: false, size64: true };
    const W64: Widths = Widths { time64: true, size64: true };
    const W64I32: Widths = Widths { time64: true, size64: false };

    /// 1965-06-15 12:00:00.1234567 UTC, as ATTRIB sets it (#784).
    const Y1965: u64 = 0x0198990b3a637687;
    /// 2001-09-09 01:46:40 UTC: 10^9 seconds.
    const BILLION: u64 = EPOCH + 1_000_000_000 * 10_000_000;

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn names_give_their_widths() {
        assert_eq!(kind("_stat32"), Some((Kind::Stat { wide: false }, W32)));
        assert_eq!(kind("_wstat32i64"), Some((Kind::Stat { wide: true }, W32I64)));
        assert_eq!(kind("_fstat64"), Some((Kind::Fstat, W64)));
        assert_eq!(kind("_stat64i32"), Some((Kind::Stat { wide: false }, W64I32)));
        assert_eq!(kind("_wfindnext64i32"), Some((Kind::Find { wide: true, first: false }, W64I32)));
        assert_eq!(kind("_findfirst32"), Some((Kind::Find { wide: false, first: true }, W32)));
        assert_eq!(kind("_utime32"), Some((Kind::Utime { wide: false }, W32)));
        assert_eq!(kind("_wutime64"), Some((Kind::Utime { wide: true }, W64)));
        assert_eq!(kind("_futime64"), Some((Kind::Futime, W64)));
        // MSVCRT's names are aliases (msvcrt, msvcrt64); the UCRT has no
        // _utime64i32.
        for name in ["_stat", "_stati64", "_findfirst", "_utime", "_utime64i32", "_futime32i64"] {
            assert_eq!(kind(name), None, "{name}");
        }
        assert_eq!(arg_count("_findclose"), Some(1));
        assert_eq!(arg_count("_wstat64"), Some(2));
    }

    #[test]
    fn a_time_before_1970_or_past_its_type_is_minus_one() {
        // #789: a file of 1965 was 0 (1970) in _stat.
        for widths in [W32, W64, W32I64, W64I32] {
            assert_eq!(crt_time(Y1965, widths), -1);
            assert_eq!(crt_time(0, widths), -1, "no time");
            assert_eq!(crt_time(1, widths), -1, "1601");
            assert_eq!(crt_time(EPOCH - 1, widths), -1, "the last 100 ns of 1969");
            assert_eq!(crt_time(EPOCH, widths), 0);
            assert_eq!(crt_time(BILLION + 9_999_999, widths), 1_000_000_000, "whole seconds");
        }
        // 2038-01-19 03:14:07 is a 32-bit time_t's last second.
        let last32 = EPOCH + i32::MAX as u64 * 10_000_000;
        assert_eq!(crt_time(last32, W32), i32::MAX as i64);
        assert_eq!(crt_time(last32 + 10_000_000, W32), -1);
        assert_eq!(crt_time(last32 + 10_000_000, W64), i32::MAX as i64 + 1);
        // 3000-12-31 23:59:59 a 64-bit one's.
        let last64 = EPOCH + MAX_TIME64 as u64 * 10_000_000;
        assert_eq!(crt_time(last64, W64), MAX_TIME64);
        assert_eq!(crt_time(last64 + 10_000_000, W64I32), -1);
    }

    #[test]
    fn utime_sets_only_times_from_1970_to_its_types_end() {
        assert_eq!(filetime_to_set(0, W32), Some(EPOCH));
        assert_eq!(filetime_to_set(1_000_000_000, W64), Some(BILLION));
        assert_eq!(filetime_to_set(-1, W64), None);
        assert_eq!(filetime_to_set(-143_467_200, W32), None, "1965");
        assert_eq!(filetime_to_set(i32::MAX as i64 + 1, W64), Some(EPOCH + (i32::MAX as u64 + 1) * 10_000_000));
        assert_eq!(filetime_to_set(MAX_TIME64 + 1, W64), None);
    }

    #[test]
    fn stat_structures_of_each_width() {
        let times = [1, 2, -1];
        // _stat32: size at 20, times at 24, 28, 32.
        let b = stat_bytes(0x81A4, 7, times, W32);
        assert_eq!(b.len(), 36);
        assert_eq!(&b[20..24], &7u32.to_le_bytes());
        assert_eq!(&b[24..36], &[1, 0, 0, 0, 2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        // _stat32i64: size at 24, times at 32.
        let b = stat_bytes(0x81A4, 7, times, W32I64);
        assert_eq!(b.len(), 48);
        assert_eq!(&b[24..32], &7u64.to_le_bytes());
        assert_eq!(&b[32..44], &[1, 0, 0, 0, 2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        // _stat64i32: size at 20, times at 24.
        let b = stat_bytes(0x81A4, 7, times, W64I32);
        assert_eq!(b.len(), 48);
        assert_eq!(&b[20..24], &7u32.to_le_bytes());
        assert_eq!(&b[40..48], &(-1i64).to_le_bytes());
        // _stat64: size at 24, times at 32.
        let b = stat_bytes(0x81A4, 7, times, W64);
        assert_eq!(b.len(), 56);
        assert_eq!(&b[24..32], &7u64.to_le_bytes());
        assert_eq!(&b[32..40], &1i64.to_le_bytes());
        assert_eq!(&b[48..56], &(-1i64).to_le_bytes());
        assert_eq!(&b[6..10], &[0xA4, 0x81, 1, 0], "mode, one link");
    }

    /// A WIN32_FIND_DATA: a folder created in 1965, written at 10^9
    /// seconds, no access time, 0x1_0000_1234 bytes, "plugins".
    fn entry(wide_name: bool) -> Vec<u8> {
        let mut entry = vec![0u8; if wide_name { 592 } else { 320 }];
        entry[0..4].copy_from_slice(&0x10u32.to_le_bytes());
        entry[4..12].copy_from_slice(&Y1965.to_le_bytes());
        entry[20..28].copy_from_slice(&BILLION.to_le_bytes());
        entry[28..32].copy_from_slice(&1u32.to_le_bytes());
        entry[32..36].copy_from_slice(&0x1234u32.to_le_bytes());
        let name = if wide_name { wide("plugins") } else { b"plugins\0".to_vec() };
        entry[44..44 + name.len()].copy_from_slice(&name);
        entry
    }

    #[test]
    fn finddata_of_each_width() {
        let i32_at = |b: &[u8], at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let i64_at = |b: &[u8], at: usize| i64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        // _finddata32_t: times at 4, 8, 12, size at 16, name at 20.
        let out = finddata(&entry(false), false, W32);
        assert_eq!(out.len(), 280);
        assert_eq!((i32_at(&out, 4), i32_at(&out, 8), i32_at(&out, 12)), (-1, -1, 1_000_000_000), "1965, none, 2001");
        assert_eq!(i32_at(&out, 16), 0x1234);
        assert_eq!(&out[20..28], b"plugins\0");
        // _finddata32i64_t: size at 16 (64-bit), name at 24.
        let out = finddata(&entry(false), false, W32I64);
        assert_eq!(out.len(), 288);
        assert_eq!(i64_at(&out, 16), 0x1_0000_1234);
        assert_eq!(&out[24..32], b"plugins\0");
        // _finddata64i32_t: times at 8, 16, 24, size at 32, name at 36.
        let out = finddata(&entry(true), true, W64I32);
        assert_eq!(out.len(), 560);
        assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), 0x10, "attrib");
        assert_eq!((i64_at(&out, 8), i64_at(&out, 16), i64_at(&out, 24)), (-1, -1, 1_000_000_000));
        assert_eq!(i32_at(&out, 32), 0x1234);
        assert_eq!(&out[36..52], &wide("plugins")[..16]);
        // _finddata64_t: size at 32 (64-bit), name at 40.
        let out = finddata(&entry(false), false, W64);
        assert_eq!(out.len(), 304);
        assert_eq!(i64_at(&out, 32), 0x1_0000_1234);
        assert_eq!(&out[40..48], b"plugins\0");
        assert_eq!(finddata(&entry(true), true, W32).len(), 540);
        assert_eq!(finddata(&entry(true), true, W64).len(), 560);
    }

    /// A process on its own drive C: with `OLD.TXT`, dated 1965, and
    /// `NEW.TXT`, dated 10^9 seconds.
    fn on_drive(name: &str) -> (ApiContext, Sparse, std::path::PathBuf) {
        let root = crate::win32::crt::TestDir::drive(&format!("ucrt-stat-{name}")).kept();
        std::fs::write(root.join("OLD.TXT"), b"old").unwrap();
        std::fs::write(root.join("NEW.TXT"), b"new!").unwrap();
        assert!(crate::win32::kernel32::set_host_times(&root.join("OLD.TXT"), None, Some(Y1965), Some(Y1965)));
        assert!(crate::win32::kernel32::set_host_times(&root.join("NEW.TXT"), None, Some(BILLION), Some(BILLION)));
        (ApiContext::default(), Sparse::default(), root)
    }

    fn value(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> i64 {
        super::super::call(ctx, m, name, args).unwrap().wide.unwrap() as i64
    }

    fn errno(ctx: &ApiContext, m: &mut Sparse) -> u32 {
        let at = value(ctx, m, "_errno", &[]) as u32;
        m.read_u32(at).unwrap()
    }

    #[test]
    fn stat_of_a_file_from_1965_gives_minus_one() {
        let (ctx, mut m, _root) = on_drive("old");
        m.write_bytes(0x100, b"C:\\OLD.TXT\0").unwrap();
        m.write_bytes(0x200, &wide("C:\\NEW.TXT")).unwrap();
        // _stat64: st_atime and st_mtime at 32 and 40.
        assert_eq!(value(&ctx, &mut m, "_stat64", &[0x100, 0x1000]), 0, "found");
        assert_eq!(m.read_u64(0x1000 + 24), Some(3), "size");
        assert_eq!((m.read_u64(0x1000 + 32), m.read_u64(0x1000 + 40)), (Some(u64::MAX), Some(u64::MAX)));
        // _stat32: at 24 and 28.
        assert_eq!(value(&ctx, &mut m, "_stat32", &[0x100, 0x1000]), 0);
        assert_eq!((m.read_u32(0x1000 + 24), m.read_u32(0x1000 + 28)), (Some(u32::MAX), Some(u32::MAX)));
        // _wstat64i32 of the newer one: its times.
        assert_eq!(value(&ctx, &mut m, "_wstat64i32", &[0x200, 0x1000]), 0);
        assert_eq!(m.read_u32(0x1000 + 20), Some(4), "size");
        assert_eq!((m.read_u64(0x1000 + 24), m.read_u64(0x1000 + 32)), (Some(1_000_000_000), Some(1_000_000_000)));
        // _fstat32i64 of an open one: its times at 32.
        let fd = value(&ctx, &mut m, "_open", &[0x100, 0, 0]);
        assert!(fd >= 3);
        assert_eq!(value(&ctx, &mut m, "_fstat32i64", &[fd as u64, 0x1000]), 0);
        assert_eq!(m.read_u64(0x1000 + 24), Some(3));
        assert_eq!(m.read_u32(0x1000 + 36), Some(u32::MAX), "st_mtime");
        assert_eq!(value(&ctx, &mut m, "_close", &[fd as u64]), 0);
        assert_eq!(value(&ctx, &mut m, "_fstat64", &[fd as u64, 0x1000]), -1, "closed");
        assert_eq!(errno(&ctx, &mut m), EBADF);
    }

    #[test]
    fn findfirst_gives_minus_one_for_1965() {
        let (ctx, mut m, _root) = on_drive("find");
        m.write_bytes(0x100, b"C:\\OLD.TXT\0").unwrap();
        for (name, write_at, time64) in [("_findfirst32", 12, false), ("_findfirst64", 24, true), ("_findfirst64i32", 24, true)] {
            let handle = value(&ctx, &mut m, name, &[0x100, 0x1000]);
            assert_ne!(handle, -1, "{name}");
            let written = if time64 { m.read_u64(0x1000 + write_at).map(|t| t as i64) } else { m.read_u32(0x1000 + write_at).map(|t| t as i32 as i64) };
            assert_eq!(written, Some(-1), "{name}");
            assert_eq!(value(&ctx, &mut m, "_findclose", &[handle as u64]), 0);
        }
    }

    #[test]
    fn utime_refuses_1965_and_keeps_the_files_times() {
        let (ctx, mut m, root) = on_drive("utime");
        let written = || crate::win32::kernel32::metadata_times(&std::fs::metadata(root.join("NEW.TXT")).unwrap()).2;
        m.write_bytes(0x100, b"C:\\NEW.TXT\0").unwrap();
        // 1965-06-15 12:00:00 as a time_t.
        let old: i64 = -143_467_200;
        m.write_bytes(0x2000, &old.to_le_bytes()).unwrap();
        m.write_bytes(0x2008, &old.to_le_bytes()).unwrap();
        assert_eq!(value(&ctx, &mut m, "_utime64", &[0x100, 0x2000]), -1);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        assert_eq!(written(), BILLION, "kept");
        m.write_bytes(0x2100, &(old as i32).to_le_bytes()).unwrap();
        m.write_bytes(0x2104, &(old as i32).to_le_bytes()).unwrap();
        assert_eq!(value(&ctx, &mut m, "_utime32", &[0x100, 0x2100]), -1);
        assert_eq!(written(), BILLION, "kept");
        // A time it takes: set.
        m.write_bytes(0x2000, &500_000_000i64.to_le_bytes()).unwrap();
        m.write_bytes(0x2008, &600_000_000i64.to_le_bytes()).unwrap();
        assert_eq!(value(&ctx, &mut m, "_utime64", &[0x100, 0x2000]), 0);
        assert_eq!(written(), EPOCH + 600_000_000 * 10_000_000);
        // _futime32 on an open file; -1 refused.
        let fd = value(&ctx, &mut m, "_open", &[0x100, 2, 0]);
        m.write_bytes(0x2100, &700_000_000i32.to_le_bytes()).unwrap();
        m.write_bytes(0x2104, &800_000_000i32.to_le_bytes()).unwrap();
        assert_eq!(value(&ctx, &mut m, "_futime32", &[fd as u64, 0x2100]), 0);
        assert_eq!(written(), EPOCH + 800_000_000 * 10_000_000);
        m.write_bytes(0x2104, &(-1i32).to_le_bytes()).unwrap();
        assert_eq!(value(&ctx, &mut m, "_futime32", &[fd as u64, 0x2100]), -1);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        assert_eq!(written(), EPOCH + 800_000_000 * 10_000_000, "kept");
        value(&ctx, &mut m, "_close", &[fd as u64]);
        assert_eq!(value(&ctx, &mut m, "_futime64", &[fd as u64, 0x2000]), -1, "closed");
        assert_eq!(errno(&ctx, &mut m), EBADF);
        // No such file: ENOENT.
        m.write_bytes(0x100, b"C:\\NONE.TXT\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "_utime64", &[0x100, 0x2000]), -1);
        assert_eq!(errno(&ctx, &mut m), ENOENT);
    }
}
