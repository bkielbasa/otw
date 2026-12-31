//! NtQueryInformationFile and NtFlushBuffersFile (and their Zw names),
//! over what KERNEL32's calls on a handle read: GetFileInformationByHandle(Ex)'s
//! times, attributes, sizes, links and index, SetFilePointer's position,
//! GetFinalPathNameByHandle's name, GetNamedPipeInfo's and
//! GetNamedPipeHandleState's pipe, FlushFileBuffers; NtQueryVolumeInformationFile
//! is `volume`'s.
//!
//! As measured on Windows (`scripts/windows-oracle/ntfile1599.c`, #1599,
//! Server 2025 and 2022, 64-bit and 32-bit):
//! - the class is looked at first (STATUS_INVALID_INFO_CLASS for one there
//!   is no query of, a 32-bit process's STATUS_NOT_IMPLEMENTED: WOW64's),
//!   then the length (STATUS_INFO_LENGTH_MISMATCH below the class's fixed
//!   part), then the handle (STATUS_INVALID_HANDLE, an event's or a
//!   process's STATUS_OBJECT_TYPE_MISMATCH); none of them writes the
//!   IO_STATUS_BLOCK;
//! - each kind of file answers its own classes: a file or folder (NTFS)
//!   all but the pipe classes, which it fails with STATUS_INVALID_PARAMETER
//!   in the IO_STATUS_BLOCK too; a pipe's end (NPFS) basic, standard (its
//!   quotas as the allocation, the bytes to read as the end, DeletePending
//!   set), internal, EA, name (`\name`, nothing for an anonymous pipe),
//!   all and the pipe classes; the console (ConDrv) and NUL only access,
//!   position, mode, alignment, priority, the processes and remote (NUL
//!   standard too), the rest STATUS_INVALID_DEVICE_REQUEST and
//!   STATUS_INVALID_INFO_CLASS;
//! - a name that does not fit is STATUS_BUFFER_OVERFLOW with the buffer
//!   full (the name's whole length in FileNameLength); a stream entry that
//!   does not fit is STATUS_BUFFER_OVERFLOW with nothing.
//!
//! A handle a leaf DLL stands in for (a socket, `SharedState::stand_ins`)
//! is the leaf's to answer first (`dlls::registry::handle_call`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
pub const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
pub const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
pub(crate) const STATUS_BUFFER_OVERFLOW: u32 = 0x8000_0005;
pub const STATUS_DATATYPE_MISALIGNMENT: u32 = 0x8000_0002;
pub(crate) const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
pub(crate) const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
pub const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub(crate) const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
/// What ConDrv's flush of a screen buffer answers (an HRESULT's
/// ERROR_INVALID_HANDLE made an NTSTATUS).
const STATUS_CONSOLE_FLUSH: u32 = 0xC007_0006;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtQueryInformationFile" | "ZwQueryInformationFile" | "NtQueryVolumeInformationFile" | "ZwQueryVolumeInformationFile" | "ZwSetInformationFile" => 5,
        "NtFlushBuffersFile" | "ZwFlushBuffersFile" => 2,
        "NtQueryEaFile" | "ZwQueryEaFile" => 9,
        "NtSetEaFile" | "ZwSetEaFile" => 4,
        _ => return None,
    })
}

/// What a handle is, as these calls tell handles apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Directory,
    /// The NUL device.
    Nul,
    /// A console handle (CONIN$: `input`, CONOUT$ or a screen buffer).
    Console { input: bool },
    /// A pipe's end: side 0 a named pipe's server end or an anonymous
    /// pipe's read end, 1 the other.
    Pipe { pipe: u64, side: usize, named: bool },
}

impl Kind {
    pub(crate) fn on_disk(self) -> bool {
        matches!(self, Kind::File | Kind::Directory)
    }
}

/// What `handle` is: STATUS_INVALID_HANDLE for no handle,
/// STATUS_OBJECT_TYPE_MISMATCH for an object that is no file (an event,
/// a process, a thread, a pseudo handle).
pub(crate) fn kind_of(ctx: &ApiContext, handle: u32) -> Result<Kind, u32> {
    let me = ctx.shared.borrow().pid;
    let pipe = crate::win32::kobj::with(|k| match k.get(me, handle) {
        Some(crate::win32::kobj::Object::PipeEnd { pipe, side }) => Some((*pipe, *side, k.pipes.get(pipe).is_some_and(|p| !p.name.is_empty()))),
        _ => None,
    });
    if let Some((pipe, side, named)) = pipe {
        return Ok(Kind::Pipe { pipe, side, named });
    }
    if crate::win32::dlls::registry::console().is_console(ctx, handle) {
        return Ok(Kind::Console { input: crate::win32::dlls::registry::console().input_of(me, handle).is_some() });
    }
    // (The console driver's device itself: a server or a reference, #2307.)
    if crate::win32::dlls::registry::console().condrv_serves(ctx, handle) {
        return Ok(Kind::Console { input: false });
    }
    if crate::win32::crt::is_null_handle(ctx, handle) {
        return Ok(Kind::Nul);
    }
    let directory = {
        let shared = ctx.shared.borrow();
        shared.files.get(&handle).map(|file| file.metadata().is_ok_and(|m| m.is_dir()))
    };
    if let Some(directory) = directory {
        // (A handle on a folder's link itself is a folder's, #1680.)
        let directory = directory || super::symlink::own_of_handle(ctx, handle).is_some_and(|own| own.directory());
        return Ok(if directory { Kind::Directory } else { Kind::File });
    }
    if crate::win32::no_handle::is_no_handle(ctx, handle) {
        return Err(STATUS_INVALID_HANDLE);
    }
    Err(STATUS_OBJECT_TYPE_MISMATCH)
}

/// What the classes say of a handle, gathered once.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    /// Creation, last access, last write and change times.
    pub times: [u64; 4],
    pub attributes: u32,
    /// The reparse tag of a handle on a link itself (#1680; 0: none).
    pub tag: u32,
    pub allocation: u64,
    pub size: u64,
    pub links: u32,
    /// Every name the file has, one deleted while a handle is open on it
    /// too (FileStandardLinkInformation's TotalNumberOfLinks).
    pub total_links: u32,
    pub delete_pending: bool,
    pub directory: bool,
    pub index: u64,
    pub serial: u64,
    /// The rights the handle was granted.
    pub access: u32,
    pub position: u64,
    /// FILE_WRITE_THROUGH, FILE_SEQUENTIAL_ONLY, FILE_NO_INTERMEDIATE_BUFFERING,
    /// FILE_SYNCHRONOUS_IO_(NON)ALERT.
    pub mode: u32,
    /// The name without its drive (`\dir\file`; a named pipe's `\name`),
    /// UTF-16.
    pub name: Vec<u16>,
    pub pipe: Option<PipeFacts>,
    /// The process asking (FileProcessIdsUsingFileInformation).
    pub pid: u32,
}

/// FILE_PIPE_LOCAL_INFORMATION's and FILE_PIPE_INFORMATION's fields.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PipeFacts {
    pub message: bool,
    pub reject_remote: bool,
    pub read_message: bool,
    pub nowait: bool,
    pub max_instances: u32,
    pub instances: u32,
    /// The server's in and out buffers (both ends see the same).
    pub inbound_quota: u32,
    pub outbound_quota: u32,
    /// Bytes waiting for this end to read.
    pub available: u32,
    /// Room left for this end's writes.
    pub write_quota: u32,
    /// FILE_PIPE_DISCONNECTED 1, LISTENING 2, CONNECTED 3, CLOSING 4.
    pub state: u32,
    /// FILE_PIPE_SERVER_END (an anonymous pipe's read end too).
    pub server: bool,
}

/// The file's name as the classes give it: no drive, a folder's without
/// its last backslash but a drive's root (`\`).
pub(crate) fn name_without_drive(absolute: &str) -> String {
    let rest = if absolute.len() >= 2 && absolute.as_bytes()[1] == b':' { &absolute[2..] } else { absolute };
    let rest = rest.replace('/', "\\");
    if rest.len() > 1 {
        rest.trim_end_matches('\\').to_string()
    } else if rest.is_empty() {
        "\\".into()
    } else {
        rest
    }
}

const FILE_READ_DATA: u32 = 0x1;
const FILE_WRITE_DATA: u32 = 0x2;
const FILE_APPEND_DATA: u32 = 0x4;
const FILE_READ_EA: u32 = 0x8;
const FILE_WRITE_EA: u32 = 0x10;
const DELETE: u32 = 0x1_0000;
/// Every right a file has (FileStatInformation's EffectiveAccess: the
/// file's, not the handle's).
pub(crate) const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
/// GENERIC_READ | GENERIC_WRITE on a file (a named pipe's ends, the
/// console's, NUL's).
const READ_WRITE: u32 = 0x0012_019F;
/// An anonymous pipe's read end and its write end (CreatePipe's rights).
pub(crate) const ANONYMOUS_READ: u32 = 0x0012_0189;
pub(crate) const ANONYMOUS_WRITE: u32 = 0x0012_0196;

/// The handle's access (FileAccessInformation).
fn access_of(ctx: &ApiContext, handle: u32, kind: Kind) -> u32 {
    let kept = crate::win32::sync::access::file_of(ctx, handle);
    let access = match kind {
        Kind::Pipe { named: false, side, .. } => kept.unwrap_or(if side == 0 { ANONYMOUS_READ } else { ANONYMOUS_WRITE }),
        Kind::Pipe { .. } | Kind::Console { .. } | Kind::Nul => kept.unwrap_or(READ_WRITE),
        Kind::File | Kind::Directory => kept.unwrap_or(FILE_ALL_ACCESS),
    };
    // FILE_FLAG_DELETE_ON_CLOSE asks for DELETE too.
    if mode_note(ctx, handle).is_some_and(|mode| mode & DELETE_ON_CLOSE != 0) { access | DELETE } else { access }
}

/// What pipe end `handle` may do (`ipc::rights`, #2495); None: it is none.
pub(crate) fn pipe_access(ctx: &ApiContext, handle: u32) -> Option<u32> {
    kind_of(ctx, handle).ok().filter(|kind| matches!(kind, Kind::Pipe { .. })).map(|kind| access_of(ctx, handle, kind))
}

/// Whether pipe end `handle` may be written and so flushed (`ipc::flush`,
/// #2492): FILE_APPEND_DATA alone is not enough (`pipe2495.c acc`).
pub(crate) fn may_write_pipe(ctx: &ApiContext, handle: u32) -> bool {
    pipe_access(ctx, handle).is_some_and(|access| access & FILE_WRITE_DATA != 0)
}

/// Whether pipe end `handle` has FILE_READ_DATA (`ipc::peek`, #2491).
pub(crate) fn may_read_pipe(ctx: &ApiContext, handle: u32) -> bool {
    pipe_access(ctx, handle).is_some_and(|access| access & crate::win32::sync::access::FILE_READ_DATA != 0)
}

/// The handle's facts (its file's, for a file or folder).
pub(crate) fn facts(ctx: &ApiContext, handle: u32, kind: Kind) -> Facts {
    let pid = ctx.shared.borrow().pid;
    let mut facts = Facts { access: access_of(ctx, handle, kind), mode: mode_of(ctx, handle, kind) & !(DELETE_ON_CLOSE | OPEN_REPARSE), pid, ..Facts::default() };
    match kind {
        Kind::File | Kind::Directory => {
            let metadata = ctx.shared.borrow().files.get(&handle).and_then(|f| f.metadata().ok());
            if let Some(metadata) = &metadata {
                let (created, accessed, written) = crate::win32::kernel32::handle_times(ctx, handle, metadata);
                facts.times = [created, accessed, written, written];
                facts.attributes = crate::win32::fileattr::of_handle(ctx, handle, metadata);
                // A handle on a link itself: 0 bytes, its tag (#1680).
                let link = super::symlink::own_of_handle(ctx, handle);
                facts.tag = link.as_ref().map_or(0, super::symlink::Own::tag);
                facts.directory = kind == Kind::Directory;
                facts.size = if facts.directory || link.is_some() { 0 } else { metadata.len() };
                facts.allocation = (facts.size + 4095) & !4095;
                let (pending, kept) = crate::win32::shares::with(|s| (s.delete_pending((pid, handle)), s.pending_name((pid, handle))));
                facts.delete_pending = pending;
                // A name whose deletion is pending is no link left; one
                // deleted the POSIX way (DeleteFile) is gone, but counts
                // in the total while the file is open (`link1657`).
                let names = if facts.directory { 1 } else { crate::win32::shares::links(metadata) };
                facts.links = names - u32::from(kept && !facts.directory).min(names);
                facts.total_links = names + u32::from(pending && !kept && !facts.directory);
                facts.index = crate::win32::shares::identity(metadata).map_or(u64::from(handle), |(_, file)| file);
                // GetFileInformationByHandle's volume serial.
                facts.serial = 0x4F54_5700;
            }
            facts.position = position_of(ctx, handle, kind, facts.mode);
            if let Some(path) = ctx.shared.borrow().file_paths.get(&handle).cloned() {
                let absolute = crate::win32::crt::absolute(ctx, &path);
                facts.name = name_without_drive(&String::from_utf8_lossy(&absolute)).encode_utf16().collect();
            }
        }
        Kind::Pipe { pipe, side, named } => {
            let (p, name) = pipe_facts(pipe, side, named);
            facts.attributes = 0x80;
            facts.allocation = u64::from(p.inbound_quota) + u64::from(p.outbound_quota);
            facts.size = u64::from(p.available);
            facts.links = 1;
            facts.delete_pending = true;
            facts.index = pipe;
            facts.name = if named { format!("\\{name}").encode_utf16().collect() } else { Vec::new() };
            facts.pipe = Some(p);
        }
        Kind::Nul => facts.links = 1,
        Kind::Console { .. } => {}
    }
    facts
}

/// A pipe's facts as `side` sees them, and its name.
fn pipe_facts(pipe: u64, side: usize, named: bool) -> (PipeFacts, String) {
    crate::win32::kobj::with(|k| {
        let Some(p) = k.pipes.get(&pipe) else {
            return (PipeFacts::default(), String::new());
        };
        let instances = if named { k.pipes.values().filter(|o| o.name == p.name && !o.closed[0]).count() as u32 } else { 1 };
        let other = 1 - side;
        // (`sizes`: the server's out buffer, what the client reads, and
        // its in buffer, what the server reads.)
        let [outbound_quota, inbound_quota] = p.sizes;
        // What this end writes waits for the other end, in that end's buffer.
        let room = if side == 0 { outbound_quota } else { inbound_quota };
        let state = if p.closed[other] {
            4
        } else if named && !p.connected {
            2
        } else {
            3
        };
        let short = p.name.rsplit('\\').next().unwrap_or(&p.name).to_string();
        let facts = PipeFacts {
            message: p.message,
            reject_remote: p.reject_remote,
            read_message: p.mode[side] & 2 != 0,
            nowait: p.mode[side] & 1 != 0,
            max_instances: if named { p.max_instances } else { 1 },
            instances: instances.max(1),
            inbound_quota,
            outbound_quota,
            available: p.inbound[side].len() as u32,
            write_quota: room.saturating_sub(p.inbound[other].len() as u32),
            state,
            server: side == 0,
        };
        (facts, short)
    })
}

/// FILE_DELETE_ON_CLOSE in a kept mode: the handle was asked DELETE.
const DELETE_ON_CLOSE: u32 = 0x1000;
/// FILE_OPEN_REPARSE_POINT (FILE_FLAG_OPEN_REPARSE_POINT) in a kept mode,
/// never reported: the handle is on a link itself, not its target
/// (`symlink`, #1680).
pub(crate) const OPEN_REPARSE: u32 = 0x0020_0000;

/// Whether `handle` was opened with FILE_FLAG_OPEN_REPARSE_POINT.
pub(crate) fn opens_reparse(ctx: &ApiContext, handle: u32) -> bool {
    mode_note(ctx, handle).is_some_and(|mode| mode & OPEN_REPARSE != 0)
}
const SYNCHRONOUS: u32 = 0x10 | 0x20;

/// Each handle's kept mode (FileModeInformation: what it was opened with,
/// `note_mode`, or set to) and, for a handle without synchronous I/O, the
/// position FilePositionInformation sets and reports (its reads and
/// writes go where their OVERLAPPED says and leave it).
#[derive(Default)]
pub struct FileModes {
    pub(crate) modes: std::collections::HashMap<u32, u32>,
    pub(crate) positions: std::collections::HashMap<u32, u64>,
}

/// The mode bits CreateFile's flags give a handle (`ntfile1599.c mode`):
/// FILE_FLAG_WRITE_THROUGH FILE_WRITE_THROUGH, FILE_FLAG_SEQUENTIAL_SCAN
/// FILE_SEQUENTIAL_ONLY, FILE_FLAG_NO_BUFFERING FILE_NO_INTERMEDIATE_BUFFERING,
/// without FILE_FLAG_OVERLAPPED FILE_SYNCHRONOUS_IO_NONALERT (and
/// FILE_FLAG_DELETE_ON_CLOSE, kept but never reported: it adds DELETE to
/// the access).
pub fn mode_of_flags(flags: u32) -> u32 {
    let mut mode = 0;
    for (flag, bit) in [(0x8000_0000u32, 0x2u32), (0x0800_0000, 0x4), (0x2000_0000, 0x8), (0x0400_0000, DELETE_ON_CLOSE), (OPEN_REPARSE, OPEN_REPARSE)] {
        if flags & flag != 0 {
            mode |= bit;
        }
    }
    if flags & 0x4000_0000 == 0 {
        mode |= 0x20;
    }
    mode
}

/// Keep `mode` as `handle`'s (None: forget it, and its position).
pub fn note_mode(ctx: &ApiContext, handle: u32, mode: Option<u32>) {
    let mut shared = ctx.shared.borrow_mut();
    let modes = shared.ext.get_mut::<FileModes>();
    match mode {
        Some(mode) => {
            modes.modes.insert(handle, mode);
        }
        None => {
            modes.modes.remove(&handle);
            modes.positions.remove(&handle);
        }
    }
}

fn mode_note(ctx: &ApiContext, handle: u32) -> Option<u32> {
    ctx.shared.borrow().ext.find::<FileModes>().and_then(|modes| modes.modes.get(&handle).copied())
}

pub(crate) fn mode_of(ctx: &ApiContext, handle: u32, kind: Kind) -> u32 {
    if let Some(mode) = mode_note(ctx, handle).filter(|_| matches!(kind, Kind::File | Kind::Directory | Kind::Nul)) {
        return mode;
    }
    let me = ctx.shared.borrow().pid;
    let synchronous = match kind {
        Kind::File | Kind::Directory => !crate::win32::kernel32::is_overlapped_file(ctx, handle),
        Kind::Nul => crate::win32::kernel32::is_synchronous_nul(ctx, handle),
        Kind::Console { .. } => crate::win32::dlls::registry::console().is_synchronous_console(ctx, handle),
        Kind::Pipe { .. } => crate::win32::kobj::with(|k| k.is_synchronous(me, handle)),
    };
    if synchronous { 0x20 } else { 0 }
}

/// FilePositionInformation's offset: a synchronous file's position; a
/// file without synchronous I/O the one last set (0 at first).
fn position_of(ctx: &ApiContext, handle: u32, kind: Kind, mode: u32) -> u64 {
    if kind != Kind::File {
        return 0;
    }
    if mode & SYNCHRONOUS == 0 {
        return ctx.shared.borrow().ext.find::<FileModes>().and_then(|m| m.positions.get(&handle).copied()).unwrap_or(0);
    }
    crate::win32::crt::seek_file(ctx, handle, 0, 1).unwrap_or(0)
}

/// FilePositionInformation set (`offset`, not negative).
pub(crate) fn set_position(ctx: &ApiContext, handle: u32, kind: Kind, offset: u64) {
    if kind != Kind::File {
        return;
    }
    if mode_of(ctx, handle, kind) & SYNCHRONOUS == 0 {
        ctx.shared.borrow_mut().ext.get_mut::<FileModes>().positions.insert(handle, offset);
    } else {
        crate::win32::crt::seek_file(ctx, handle, offset as i64, 0);
    }
}

/// FileModeInformation set: FILE_WRITE_THROUGH and FILE_SEQUENTIAL_ONLY
/// as asked, and of a synchronous handle one of the synchronous bits
/// (alert or not); any other bit (FILE_NO_INTERMEDIATE_BUFFERING,
/// FILE_DELETE_ON_CLOSE), both synchronous bits or a change of whether
/// it is synchronous is STATUS_INVALID_PARAMETER.
pub(crate) fn set_mode(ctx: &ApiContext, handle: u32, kind: Kind, mode: u32) -> u32 {
    let current = mode_of(ctx, handle, kind);
    let asked_synchronous = mode & SYNCHRONOUS;
    if mode & !(0x2 | 0x4 | SYNCHRONOUS) != 0 || asked_synchronous == SYNCHRONOUS || (asked_synchronous != 0) != (current & SYNCHRONOUS != 0) {
        return STATUS_INVALID_PARAMETER;
    }
    if matches!(kind, Kind::File | Kind::Directory | Kind::Nul) {
        note_mode(ctx, handle, Some(current & (0x8 | DELETE_ON_CLOSE | OPEN_REPARSE) | mode));
    }
    0
}

/// A class's answer: its bytes, the fixed part first.
pub(crate) struct Answer {
    pub bytes: Vec<u8>,
    /// Nothing fits but the whole (a stream entry): STATUS_BUFFER_OVERFLOW
    /// with no bytes when it does not.
    pub whole: bool,
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

pub(crate) fn units_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// FILE_NAME_INFORMATION: the length in bytes, the name.
fn name_information(name: &[u16]) -> Vec<u8> {
    let mut bytes = (name.len() as u32 * 2).to_le_bytes().to_vec();
    bytes.extend(units_bytes(name));
    bytes
}

fn basic(facts: &Facts) -> Vec<u8> {
    let mut bytes = vec![0u8; 40];
    for (i, time) in facts.times.iter().enumerate() {
        put64(&mut bytes, i * 8, *time);
    }
    put32(&mut bytes, 32, facts.attributes);
    bytes
}

fn standard(facts: &Facts) -> Vec<u8> {
    let mut bytes = vec![0u8; 24];
    put64(&mut bytes, 0, facts.allocation);
    put64(&mut bytes, 8, facts.size);
    put32(&mut bytes, 16, facts.links);
    bytes[20] = u8::from(facts.delete_pending);
    bytes[21] = u8::from(facts.directory);
    bytes
}

/// The classes NtQueryInformationFile has a query of, and the fixed part
/// a buffer must hold (`ptr` the caller's pointer width): a shorter one
/// is STATUS_INFO_LENGTH_MISMATCH.
pub fn fixed_length(class: u32, ptr: u32) -> Option<usize> {
    Some(match class {
        4 => 40,
        5 => 24,
        6 | 9 | 14 | 23 | 35 | 48 => 8,
        7 | 8 | 16 | 17 | 41 | 43 | 71 => 4,
        18 => 104,
        22 => 32,
        24 => 40,
        34 => 56,
        // ULONG and ULONG_PTR[1].
        47 => 2 * ptr as usize,
        51 => 1,
        54 => 12,
        59 => 24,
        68 => 72,
        _ => return None,
    })
}

/// What `class` (one of [`fixed_length`]'s) answers for a handle of
/// `kind` with `facts`, `ptr` the caller's pointer width: its bytes, or
/// the status and whether the file system wrote it in the
/// IO_STATUS_BLOCK.
pub(crate) fn answer(class: u32, kind: Kind, facts: &Facts, ptr: u32) -> Result<Answer, (u32, bool)> {
    let disk = kind.on_disk();
    let pipe = matches!(kind, Kind::Pipe { .. });
    let named = pipe || disk;
    let mut whole = false;
    let bytes = match class {
        4 if named => basic(facts),
        5 if named || kind == Kind::Nul => standard(facts),
        6 if named => facts.index.to_le_bytes().to_vec(),
        7 if named => vec![0; 4],
        8 => facts.access.to_le_bytes().to_vec(),
        9 if named => name_information(&facts.name),
        48 if disk => name_information(&facts.name),
        14 => facts.position.to_le_bytes().to_vec(),
        16 => facts.mode.to_le_bytes().to_vec(),
        // FILE_BYTE_ALIGNMENT but a disk's FILE_WORD_ALIGNMENT.
        17 => u32::from(disk).to_le_bytes().to_vec(),
        18 if named => {
            let mut bytes = basic(facts);
            bytes.extend(standard(facts));
            bytes.extend(facts.index.to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(facts.access.to_le_bytes());
            // (A pipe's position here is the bytes it has to read.)
            bytes.extend(if pipe { facts.size } else { facts.position }.to_le_bytes());
            bytes.extend(facts.mode.to_le_bytes());
            bytes.extend(u32::from(disk).to_le_bytes());
            bytes.extend(name_information(&facts.name));
            bytes
        }
        // A file's one stream, `::$DATA`; a folder has none.
        22 if disk => {
            whole = true;
            if facts.directory {
                Vec::new()
            } else {
                let name: Vec<u16> = "::$DATA".encode_utf16().collect();
                let mut bytes = vec![0u8; 24];
                put32(&mut bytes, 4, name.len() as u32 * 2);
                put64(&mut bytes, 8, facts.size);
                put64(&mut bytes, 16, facts.allocation);
                bytes.extend(units_bytes(&name));
                bytes
            }
        }
        23 if pipe => {
            let p = facts.pipe.unwrap_or_default();
            [u32::from(p.read_message), u32::from(p.nowait)].iter().flat_map(|v| v.to_le_bytes()).collect()
        }
        24 if pipe => {
            let p = facts.pipe.unwrap_or_default();
            // (Every pipe is FILE_PIPE_FULL_DUPLEX, an anonymous one too.)
            let values = [
                u32::from(p.message) | (u32::from(p.reject_remote) << 1),
                2,
                p.max_instances,
                p.instances,
                p.inbound_quota,
                p.available,
                p.outbound_quota,
                p.write_quota,
                p.state,
                u32::from(p.server),
            ];
            values.iter().flat_map(|v| v.to_le_bytes()).collect()
        }
        23 | 24 if disk => return Err((STATUS_INVALID_PARAMETER, true)),
        34 if disk => {
            let mut bytes = vec![0u8; 56];
            for (i, time) in facts.times.iter().enumerate() {
                put64(&mut bytes, i * 8, *time);
            }
            put64(&mut bytes, 32, facts.allocation);
            put64(&mut bytes, 40, facts.size);
            put32(&mut bytes, 48, facts.attributes);
            bytes
        }
        35 if disk => [facts.attributes, facts.tag].iter().flat_map(|v| v.to_le_bytes()).collect(),
        // FileIoCompletionNotificationInformation: none kept here.
        41 if disk => vec![0; 4],
        // IoPriorityNormal (2); a pipe's end without the right to read
        // may not ask.
        43 if pipe && facts.access & FILE_READ_DATA == 0 => return Err((STATUS_ACCESS_DENIED, false)),
        43 => 2u32.to_le_bytes().to_vec(),
        // The processes using it: none listed for a file, a folder or the
        // console; a pipe's and NUL's this one. (The list's length counts
        // 8 bytes an entry, a 32-bit caller's too: WOW64's, though its
        // list is of 4-byte entries.)
        47 => {
            let listed = matches!(kind, Kind::Pipe { .. } | Kind::Nul);
            let mut bytes = vec![0u8; if listed { 16 } else { 8 }];
            if listed {
                put32(&mut bytes, 0, 1);
                bytes[ptr as usize..ptr as usize + 4].copy_from_slice(&facts.pid.to_le_bytes());
            }
            bytes
        }
        51 => vec![0],
        54 if disk => {
            let mut bytes = vec![0u8; 12];
            put32(&mut bytes, 0, facts.links);
            put32(&mut bytes, 4, facts.total_links.max(1));
            bytes[8] = u8::from(facts.delete_pending);
            bytes[9] = u8::from(facts.directory);
            bytes
        }
        59 if disk => {
            let mut bytes = vec![0u8; 24];
            put64(&mut bytes, 0, facts.serial);
            put64(&mut bytes, 8, facts.index);
            bytes
        }
        68 if disk => {
            let mut bytes = vec![0u8; 72];
            put64(&mut bytes, 0, facts.index);
            for (i, time) in facts.times.iter().enumerate() {
                put64(&mut bytes, 8 + i * 8, *time);
            }
            put64(&mut bytes, 40, facts.allocation);
            put64(&mut bytes, 48, facts.size);
            put32(&mut bytes, 56, facts.attributes);
            put32(&mut bytes, 64, facts.links);
            put32(&mut bytes, 68, FILE_ALL_ACCESS);
            bytes
        }
        // Not case-sensitive.
        71 if disk => vec![0; 4],
        _ => {
            return Err((
                match kind {
                    Kind::File | Kind::Directory | Kind::Pipe { .. } => STATUS_INVALID_PARAMETER,
                    Kind::Console { .. } => STATUS_INVALID_DEVICE_REQUEST,
                    Kind::Nul => STATUS_INVALID_INFO_CLASS,
                },
                false,
            ))
        }
    };
    Ok(Answer { bytes, whole })
}

/// Write `answer` in `length` bytes at `buffer`: STATUS_SUCCESS and the
/// bytes written, or STATUS_BUFFER_OVERFLOW and what fitted (a whole
/// entry's nothing). None when the buffer cannot be written.
/// `buffer` is whole: a 64-bit program's may be above 4 GiB (#1960).
pub(crate) fn deliver(memory: &mut dyn GuestMemory, buffer: u64, length: usize, answer: &Answer) -> Option<(u32, u64)> {
    let (status, count) = match answer.bytes.len() <= length {
        true => (0, answer.bytes.len()),
        false if answer.whole => (STATUS_BUFFER_OVERFLOW, 0),
        false => (STATUS_BUFFER_OVERFLOW, length),
    };
    if count != 0 {
        memory.write_bytes_at(buffer, &answer.bytes[..count])?;
    }
    Some((status, count as u64))
}

pub fn write_io_status(memory: &mut dyn GuestMemory, at: u32, status: u32, information: u64) -> bool {
    write_io_status_at(memory, u64::from(at), status, information)
}

/// The IO_STATUS_BLOCK at a whole address (#1960): the MSYS2 runtime's
/// are on its stacks at 0x6_0000_0000.
pub fn write_io_status_at(memory: &mut dyn GuestMemory, at: u64, status: u32, information: u64) -> bool {
    let ptr = u64::from(memory.ptr_size());
    memory.write_ptr_at(at, u64::from(status)).is_some() && memory.write_ptr_at(at + ptr, information).is_some()
}

/// The handle a call names, as OTW numbers it (None: no handle of 32 bits).
pub(crate) fn handle_arg(ctx: &ApiContext, value: u64) -> Option<u32> {
    crate::win32::no_handle::narrow(value).map(|h| crate::win32::no_handle::untag(ctx, h))
}

/// Whether the buffer can be written (a page of it there): a buffer
/// that cannot is STATUS_ACCESS_VIOLATION before anything is looked at.
pub fn writable(memory: &mut dyn GuestMemory, at: u32, length: usize) -> bool {
    writable_at(memory, u64::from(at), length)
}

/// [`writable`] at a whole address (#1960).
pub fn writable_at(memory: &mut dyn GuestMemory, at: u64, length: usize) -> bool {
    if length == 0 {
        return true;
    }
    let end = at + length as u64 - 1;
    let first = memory.read_bytes_at(at, 1);
    let last = memory.read_bytes_at(end, 1);
    match (first, last) {
        (Some(a), Some(b)) => memory.write_bytes_at(at, &a).is_some() && memory.write_bytes_at(end, &b).is_some(),
        _ => false,
    }
}

/// NtQueryInformationFile(handle, &io status, buffer, length, class).
/// The status block and the buffer are whole (#1960).
pub(crate) fn query_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0);
    let (status_at, buffer, length, class) = (p(1), p(2), p(3) as u32 as usize, p(4) as u32);
    let ptr = memory.ptr_size();
    let Some(fixed) = fixed_length(class, ptr) else {
        return if ptr == 4 { STATUS_NOT_IMPLEMENTED } else { STATUS_INVALID_INFO_CLASS };
    };
    if length < fixed {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    // (A 64-bit caller's buffer must be aligned; WOW64 copies a 32-bit
    // one's.)
    if ptr == 8 && class != 51 && buffer % 4 != 0 {
        return STATUS_DATATYPE_MISALIGNMENT;
    }
    if !writable_at(memory, buffer, length) || !writable_at(memory, status_at, 2 * ptr as usize) {
        return STATUS_ACCESS_VIOLATION;
    }
    let Some(handle) = handle_arg(ctx, p(0)) else {
        return STATUS_INVALID_HANDLE;
    };
    let kind = match kind_of(ctx, handle) {
        Ok(kind) => kind,
        Err(status) => return status,
    };
    let facts = facts(ctx, handle, kind);
    match answer(class, kind, &facts, ptr) {
        // (What it leaves a wait on a pipe's end, #2490.)
        Ok(_) if matches!(kind, Kind::Pipe { .. }) => crate::win32::ipc::file_event::asked(ctx, handle),
        _ => {}
    }
    match answer(class, kind, &facts, ptr) {
        Ok(answer) => match deliver(memory, buffer, length, &answer) {
            Some((status, information)) => {
                write_io_status_at(memory, status_at, status, information);
                status
            }
            None => STATUS_ACCESS_VIOLATION,
        },
        Err((status, written)) => {
            if written {
                write_io_status_at(memory, status_at, status, 0);
            }
            status
        }
    }
}

/// NtFlushBuffersFile(handle, &io status): FlushFileBuffers, with a
/// file's need of the right to write (a folder's, a read-only handle's,
/// an anonymous pipe's read end STATUS_ACCESS_DENIED), NUL's
/// STATUS_INVALID_DEVICE_REQUEST and a screen buffer's ConDrv answer.
pub(crate) fn flush(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(handle) = handle_arg(ctx, p(0)) else {
        return STATUS_INVALID_HANDLE;
    };
    let kind = match kind_of(ctx, handle) {
        Ok(kind) => kind,
        Err(status) => return status,
    };
    let access = access_of(ctx, handle, kind);
    let status = match kind {
        Kind::File | Kind::Directory | Kind::Pipe { .. } if access & (FILE_WRITE_DATA | FILE_APPEND_DATA) == 0 => return STATUS_ACCESS_DENIED,
        Kind::Nul => return STATUS_INVALID_DEVICE_REQUEST,
        // (It waits for the reader, and says itself what is written, #2492.)
        Kind::Pipe { .. } => match crate::win32::ipc::flush::native(ctx, memory, handle) {
            (status, None) => return status,
            (status, Some(written)) => return if write_io_status_at(memory, p(1), written, 0) { status } else { STATUS_ACCESS_VIOLATION },
        },
        Kind::Console { input: false } => STATUS_CONSOLE_FLUSH,
        _ => {
            let flushed = super::win32(ctx, memory, "FlushFileBuffers", &[handle]) != 0;
            if flushed { 0 } else { super::status_of(ctx.shared.borrow().last_error) }
        }
    };
    if !write_io_status_at(memory, p(1), status, 0) {
        return STATUS_ACCESS_VIOLATION;
    }
    status
}

/// NtQueryEaFile(handle, &io status, buffer, length, single, names, names'
/// length, &index, restart) and NtSetEaFile(handle, &io status, buffer,
/// length), which need `right`: OTW's volumes hold no extended attributes,
/// so what Windows answers on a FAT32 or exFAT one (`ea2694.c`, #2694):
/// the handle and its right first, then STATUS_INVALID_DEVICE_REQUEST
/// whatever the buffer, with nothing written.
fn extended_attributes(ctx: &ApiContext, handle: u64, right: u32) -> u32 {
    let Some(handle) = handle_arg(ctx, handle) else {
        return STATUS_INVALID_HANDLE;
    };
    match kind_of(ctx, handle) {
        Ok(kind) if access_of(ctx, handle, kind) & right == 0 => STATUS_ACCESS_DENIED,
        Ok(_) => STATUS_INVALID_DEVICE_REQUEST,
        Err(status) => status,
    }
}

/// A leaf's stand-in (a socket) is the leaf's to answer: NTDLL's `nt`
/// (NtQueryInformationFile, NtQueryVolumeInformationFile,
/// NtFlushBuffersFile, NtSetInformationFile) of `a`'s handle when it is
/// one (#1596).
pub(crate) fn leaf_answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, nt: &str, a: &[u64]) -> Option<ApiOutcome> {
    let handle = crate::win32::no_handle::narrow(a.first().copied().unwrap_or(0))?;
    if !ctx.shared.borrow().stand_ins.contains_key(&handle) {
        return None;
    }
    crate::win32::dlls::registry::handle_call(ctx, memory, nt, a)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let nt = name.replacen("Zw", "Nt", 1);
    if let Some(outcome) = leaf_answer(ctx, memory, &nt, a) {
        return Some(outcome);
    }
    let status = match nt.as_str() {
        "NtQueryInformationFile" => query_information(ctx, memory, a),
        "NtQueryVolumeInformationFile" => super::volume::query(ctx, memory, a),
        "NtFlushBuffersFile" => flush(ctx, memory, a),
        "NtQueryEaFile" => extended_attributes(ctx, a.first().copied().unwrap_or(0), FILE_READ_EA),
        "NtSetEaFile" => extended_attributes(ctx, a.first().copied().unwrap_or(0), FILE_WRITE_EA),
        "NtSetInformationFile" => return crate::win32::ntnative::call(ctx, memory, "NtSetInformationFile", a),
        _ => return None,
    };
    Some(ApiOutcome::wide(u64::from(status), count))
}
