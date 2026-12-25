//! File times: FILETIME conversions, setting a file's times, and the times a handle keeps (SetFileTime's -1 and -2).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// 100-ns intervals since 1601 for a UNIX time.
pub(super) fn filetime_from_unix(secs: u64, nanos: u32) -> u64 {
    (secs + 11_644_473_600) * 10_000_000 + nanos as u64 / 100
}

/// A FILETIME at a whole address (a 64-bit program's may be above 4 GiB
/// with a low half of 0, no NULL, #2028): its two DWORDs.
pub(super) fn write_filetime(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if va != 0 {
        let _ = memory.write_u32_at(va, value as u32);
        let _ = memory.write_u32_at(va + 4, (value >> 32) as u32);
    }
}

pub(super) fn read_filetime(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    let lo = memory.read_u32_at(va).unwrap_or(0) as u64;
    let hi = memory.read_u32_at(va + 4).unwrap_or(0) as u64;
    lo | (hi << 32)
}

/// A host file's creation, last access and last write times as FILETIMEs.
/// Every call that reports a file's times goes through here, so they
/// agree to the 100 ns: the .NET Framework's loader takes an assembly's
/// write time from GetFileAttributesEx and again from
/// GetFileInformationByHandle, and refuses the file as changed when they
/// differ.
pub fn metadata_times(metadata: &std::fs::Metadata) -> (u64, u64, u64) {
    let convert = |time: std::io::Result<std::time::SystemTime>| time.map_or(filetime_from_unix(820_454_400, 0), filetime_of);
    (
        convert(metadata.created()),
        convert(metadata.accessed()),
        convert(metadata.modified()),
    )
}

/// A time as a FILETIME, to the 100 ns: one before 1970 too (#784; a
/// host's own times go back past it, the bare-metal platform's to 1601),
/// one before 1601 as 1601.
pub fn filetime_of(time: std::time::SystemTime) -> u64 {
    const EPOCH: u64 = 116_444_736_000_000_000; // 1970 in FILETIME units
    let units = |span: std::time::Duration| u64::try_from(span.as_nanos() / 100).unwrap_or(u64::MAX);
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => EPOCH.saturating_add(units(after)),
        // (Its 100 ns: a time 50 ns before one is in that one's 100 ns.)
        Err(before) => EPOCH.saturating_sub(units(before.duration()) + u64::from(before.duration().subsec_nanos() % 100 != 0)),
    }
}

/// A FILETIME as a time; None for one the system cannot hold.
pub fn time_of_filetime(filetime: u64) -> Option<std::time::SystemTime> {
    const EPOCH: u64 = 116_444_736_000_000_000;
    let span = |units: u64| std::time::Duration::new(units / 10_000_000, (units % 10_000_000) as u32 * 100);
    match filetime.checked_sub(EPOCH) {
        Some(after) => std::time::UNIX_EPOCH.checked_add(span(after)),
        None => std::time::UNIX_EPOCH.checked_sub(span(EPOCH - filetime)),
    }
}

/// A host file given times as FILETIMEs (None leaves one as it is), so
/// `metadata_times` reads them back (`set_file_times`). False if the file
/// could not be opened or its times set.
pub fn set_host_times(host: &std::path::Path, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> bool {
    std::fs::OpenOptions::new().write(true).open(host).is_ok_and(|file| set_file_times(&file, created, accessed, written).is_ok())
}

/// An open file given times as FILETIMEs (None leaves one as it is), so
/// `metadata_times` reads them back: the access and write times on every
/// host, the creation time where the host lets it be set (macOS; Linux
/// keeps a birth time no call sets, and it is left). On bare metal the
/// drive keeps them as its file system can (NTFS: to the 100 ns; FAT32:
/// the write time to 2 seconds, the creation time to 10 ms, the access
/// date; #778); times before 1970 as well as after (#784): NTFS and a
/// host drive keep them, FAT refuses a time before 1980 as Windows' FAT
/// driver does. Err the Win32 error if the times could not be set:
/// ERROR_INVALID_PARAMETER for a time the drive (or the system) cannot
/// hold, else ERROR_ACCESS_DENIED.
pub fn set_file_times(file: &std::fs::File, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), u32> {
    const INVALID: u32 = 87; // ERROR_INVALID_PARAMETER
    let time = |filetime: u64| time_of_filetime(filetime).ok_or(INVALID);
    if created.or(accessed).or(written).is_none() {
        return Ok(());
    }
    let mut times = std::fs::FileTimes::new();
    if let Some(at) = accessed {
        times = times.set_accessed(time(at)?);
    }
    if let Some(at) = written {
        times = times.set_modified(time(at)?);
    }
    #[cfg(all(feature = "std", target_os = "macos"))]
    if let Some(at) = created {
        use ::std::os::macos::fs::FileTimesExt;
        times = times.set_created(time(at)?);
    }
    #[cfg(not(feature = "std"))]
    if let Some(at) = created {
        times = times.set_created(time(at)?);
    }
    #[cfg(all(feature = "std", not(target_os = "macos")))]
    if created.is_some() && accessed.or(written).is_none() {
        // (Nothing this host can set: done, as Wine does.)
        return Ok(());
    }
    file.set_times(times).map_err(|e| if e.kind() == std::io::ErrorKind::InvalidInput { INVALID } else { 5 }) // ERROR_ACCESS_DENIED
}

/// FILE_BASIC_INFORMATION (FILE_BASIC_INFO) at `info` applied to the
/// file open as `handle` (`set_handle_times`): its creation, access and
/// write times; its change time and attributes are not kept.
pub fn set_basic_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, info: u64) -> Result<(), u32> {
    // (`info` whole: a 64-bit program's may be above 4 GiB, #1960.)
    let mut time = |at: u64| memory.read_u64_at(at).unwrap_or(0);
    let (created, accessed, written) = (time(info), time(info + 8), time(info + 16));
    set_handle_times(ctx, handle, created, accessed, written)?;
    // FileAttributes (0: leave them), as SetFileAttributes sets them
    // (#773), on the file the handle was opened by.
    let attributes = memory.read_u32_at(info + 32).unwrap_or(0);
    if attributes != 0 {
        let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
        if let Some(host) = path.and_then(|guest| crt::host_path(&guest)) {
            crate::win32::fileattr::set(&host, attributes)?;
        }
    }
    Ok(())
}

/// What FILE_BASIC_INFORMATION (SetFileTime, NtSetInformationFile,
/// SetFileInformationByHandle) asks of one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeToSet {
    /// 0: leave it.
    Leave,
    /// This time.
    Set(u64),
    /// -1: leave it, and the handle's own operations stop changing it
    /// until it is closed (Windows 7 / Server 2008 R2 on, #752).
    Keep,
    /// -2: leave it, and the handle's operations change it again.
    Resume,
}

/// The time FILE_BASIC_INFORMATION gives to set ([`TimeToSet`]); Err
/// for a negative one other than -1 and -2 (STATUS_INVALID_PARAMETER).
pub fn time_to_set(value: u64) -> Result<TimeToSet, ()> {
    match value as i64 {
        0 => Ok(TimeToSet::Leave),
        -1 => Ok(TimeToSet::Keep),
        -2 => Ok(TimeToSet::Resume),
        v if v < 0 => Err(()),
        _ => Ok(TimeToSet::Set(value)),
    }
}

/// The access and write times (FILETIMEs) an open file keeps for itself
/// after it was given -1 for them (`SharedState::kept_times`): its own
/// writes leave them as they were then (or as later set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptTimes {
    pub accessed: Option<u64>,
    pub written: Option<u64>,
}

impl KeptTimes {
    /// After a SetFileTime of `accessed` and `written` on a handle whose
    /// file's times are now `current` (access, write): -1 keeps one as
    /// it is, -2 lets it go, a time set while it is kept is kept.
    pub fn after(self, current: (u64, u64), accessed: TimeToSet, written: TimeToSet) -> Self {
        let next = |kept: Option<u64>, now: u64, asked: TimeToSet| match asked {
            TimeToSet::Keep => Some(kept.unwrap_or(now)),
            TimeToSet::Resume => None,
            TimeToSet::Set(time) => kept.map(|_| time),
            TimeToSet::Leave => kept,
        };
        Self { accessed: next(self.accessed, current.0, accessed), written: next(self.written, current.1, written) }
    }

    pub fn any(&self) -> bool {
        self.accessed.or(self.written).is_some()
    }

    /// The file's times (created, accessed, written) as this handle
    /// reports them: the kept ones over what the file says (on bare metal
    /// a file written and not yet written back says "now").
    pub fn over(&self, (created, accessed, written): (u64, u64, u64)) -> (u64, u64, u64) {
        (created, self.accessed.unwrap_or(accessed), self.written.unwrap_or(written))
    }
}

/// The times (created, accessed, written) of the file open as `handle`
/// (`metadata` its metadata) as the handle reports them: with those it
/// keeps after a -1 (#752).
pub fn handle_times(ctx: &ApiContext, handle: u32, metadata: &std::fs::Metadata) -> (u64, u64, u64) {
    let times = metadata_times(metadata);
    match ctx.shared.borrow().kept_times.get(&handle) {
        Some(kept) => kept.over(times),
        None => times,
    }
}

/// After the file open as `handle` was written through it (WriteFile,
/// SetEndOfFile): the times it keeps put back (#752). On a host drive
/// the host moved them at once; on bare metal the drive stamps the file
/// when it is written back, at the latest when the handle closes
/// ([`release_kept_times`]), and the handle reports the kept ones until
/// then ([`handle_times`]).
pub fn after_handle_write(ctx: &ApiContext, handle: u32) {
    #[cfg(feature = "std")]
    {
        let shared = ctx.shared.borrow();
        if let (Some(kept), Some(file)) = (shared.kept_times.get(&handle), shared.files.get(&handle)) {
            let _ = set_file_times(file, None, kept.accessed, kept.written);
        }
    }
    #[cfg(not(feature = "std"))]
    let _ = (ctx, handle);
}

/// The handle `handle` to `file` closes: the times it kept put back
/// once more, after what it wrote goes to the drive (#752).
pub fn release_kept_times(ctx: &ApiContext, handle: u32, file: &std::fs::File) {
    let kept = ctx.shared.borrow_mut().kept_times.remove(&handle);
    if let Some(kept) = kept {
        let _ = set_file_times(file, None, kept.accessed, kept.written);
    }
}

/// Set the times of the file open as `handle` (FILETIMEs as
/// FILE_BASIC_INFORMATION gives them, `time_to_set`): Ok, or the Win32
/// error (ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER,
/// ERROR_ACCESS_DENIED).
pub fn set_handle_times(ctx: &ApiContext, handle: u32, created: u64, accessed: u64, written: u64) -> Result<(), u32> {
    let (Ok(created), Ok(accessed), Ok(written)) = (time_to_set(created), time_to_set(accessed), time_to_set(written)) else {
        return Err(87); // ERROR_INVALID_PARAMETER
    };
    let value = |asked: TimeToSet| match asked {
        TimeToSet::Set(time) => Some(time),
        _ => None,
    };
    // A handle to a file OTW only shows on the drive (a font of its set)
    // was opened without the right to change it (CreateFile gives one
    // that asks for it the drive's own copy): Windows' answer for a
    // handle without FILE_WRITE_ATTRIBUTES, and the host's file, which a
    // host would let be touched through a handle opened to read, keeps
    // its times (#892).
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
    if path.is_some_and(|guest| crt::shows_only(&crt::absolute(ctx, &guest))) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(file) = shared.files.get(&handle) else {
        return Err(6); // ERROR_INVALID_HANDLE
    };
    // The same for a handle that is on the host's file although its path
    // no longer shows it: opened to read before another handle's write
    // made the path the drive's own copy, or before the file was renamed.
    // The handle is asked, so its copies answer alike (#933).
    if crt::open_on_shown(file) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    set_file_times(file, value(created), value(accessed), value(written))?;
    let kept = shared.kept_times.get(&handle).copied().unwrap_or_default();
    if kept.any() || [accessed, written].contains(&TimeToSet::Keep) {
        let current = file.metadata().map(|m| kept.over(metadata_times(&m))).unwrap_or_default();
        let kept = kept.after((current.1, current.2), accessed, written);
        if kept.any() {
            shared.kept_times.insert(handle, kept);
        } else {
            shared.kept_times.remove(&handle);
        }
    }
    Ok(())
}
