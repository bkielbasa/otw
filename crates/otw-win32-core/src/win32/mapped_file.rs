//! A file's mapping and the file (#1369): what a writable view of it
//! writes reaches the file, and what is written to the file reaches its
//! views.
//!
//! On Windows a file's mappings, their views, ReadFile and WriteFile all go
//! through one cache (`scripts/windows-oracle/fmap1369.c`): a byte written
//! through a view is read at once by ReadFile through any handle, by any
//! view of any mapping of the file; WriteFile's bytes are in every view at
//! once; and nothing a view wrote is lost, however the process ends (its
//! exit, a crash, TerminateProcess). A copy-on-write view (FILE_MAP_COPY)
//! never reaches the file; a page of it the process has not written still
//! shows the file's.
//!
//! A file's views share its pages (#1401, #2991): while a file has views
//! (other than copy-on-write ones), whatever its mappings' protections, it
//! has a [`Cache`], kept system-wide by the file's key: its bytes in
//! 64 KiB pieces of memory every process can map (`SharedMemory`). Every
//! FILE_MAP_WRITE or FILE_MAP_READ view of the file, of any mapping of it
//! in any process, maps those pieces (`GuestMemory::map_section`: the same
//! physical pages at each view's addresses, on the bare-metal kernels and
//! in the hosted runners alike), so a byte one view writes is in every
//! other view at once, two views writing two bytes of one page both stay,
//! and a process's ReadFile, WriteFile (and the C run-time's `_read` and
//! `_write`, which go through `crt::read_file` and `crt::write_file` too)
//! meet them in whatever process. With no page faults to say which pages
//! are written, the cache keeps a hash of each page as the file has it,
//! and once a writable view has mapped it the pages whose hash changed go
//! to the file where it could be told:
//! FlushViewOfFile, UnmapViewOfFile, the mapping's CloseHandle, ReadFile or
//! WriteFile of that part of the file through any handle of any process,
//! a new view, the process's ExitProcess, and however a process that used
//! the cache ends (a crash, TerminateProcess from another process: the
//! runner's `SystemCalls::ended`, `spawn::ended_pid`). WriteFile's bytes
//! are written into the cache at once.
//!
//! What has no cache is the process's own memory, the file's bytes copied
//! in when mapped (`xp`): a FILE_MAP_COPY view, or where the memory cannot
//! map shared pieces. Such a view that may be written keeps a hash of each
//! of its pages, written back at the points above, and copies of what is
//! written to the file are brought into these views then.
//!
//! The mapping keeps a handle of the file of its own: the program may close
//! its handle and go on with the mapping, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::SharedMemory;
use crate::win32::{ApiContext, GuestMemory};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A page: what a view's write is noticed and written back by.
const PAGE: u64 = 0x1000;
/// A piece of a file's cache: views start on 64 KiB of the file.
const PIECE: u64 = 0x1_0000;
const PIECE_PAGES: usize = (PIECE / PAGE) as usize;

/// ERROR_INVALID_ADDRESS.
pub const ERROR_INVALID_ADDRESS: u32 = 487;
/// ERROR_USER_MAPPED_FILE: a file with a mapping cannot be made shorter.
pub const ERROR_USER_MAPPED_FILE: u32 = 1224;

/// A file's mapping.
#[derive(Debug)]
pub struct Section {
    /// The mapping's own handle of the file.
    file: std::fs::File,
    /// The file, named as `nt::file_key` names it (None: known only by the
    /// handle the mapping was made with).
    key: Option<String>,
    /// The file's name, in lower case: what tells most other files apart
    /// before a key is made.
    name: Vec<u8>,
    /// The handle the mapping was made with.
    handle: u32,
}

#[derive(Debug)]
struct View {
    section: Rc<Section>,
    /// Where in the file it starts.
    offset: u64,
    length: u32,
    /// The hash of each page as the file had it last: a writable view's,
    /// and a copy-on-write view's (whose pages it wrote are its own). None
    /// for a read-only view.
    pages: Option<Vec<u64>>,
    /// Its pages go to the file: a FILE_MAP_WRITE view (not FILE_MAP_COPY).
    writes_back: bool,
    /// A view of the file's cache: the cache, and where its pieces are
    /// mapped (each `map_section`'s address).
    shared: Option<(Arc<Cache>, Vec<u32>)>,
}

/// A file's pages its views share, in every process (#1401).
pub struct Cache {
    /// The file, as `nt::file_key` names it.
    key: String,
    /// Its name in lower case (`name_of`): most other files told apart.
    name: Vec<u8>,
    /// A handle of the file of the cache's own.
    file: Mutex<std::fs::File>,
    /// Whether a writable view has mapped it (and `file` can write):
    /// without one no view changed a page of it, so `write_back` has
    /// nothing to look at.
    writable: AtomicBool,
    /// By piece (its offset / PIECE).
    pieces: Mutex<BTreeMap<u64, Piece>>,
    /// The views of it, by process id.
    users: Mutex<BTreeMap<u32, usize>>,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cache({})", self.key)
    }
}

struct Piece {
    memory: Arc<SharedMemory>,
    /// Each page's hash as the file has it.
    kept: [u64; PIECE_PAGES],
}

/// The files' caches.
static CACHES: Mutex<Vec<Arc<Cache>>> = Mutex::new(Vec::new());

fn caches() -> std::sync::MutexGuard<'static, Vec<Arc<Cache>>> {
    CACHES.lock().unwrap_or_else(|e| e.into_inner())
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Cache {
    fn is_writable(&self) -> bool {
        self.writable.load(Ordering::Acquire)
    }

    /// Piece `index`, read from the file when first needed (zeros past its
    /// end). None when there is no memory for it.
    fn piece(&self, index: u64) -> Option<Arc<SharedMemory>> {
        let mut pieces = locked(&self.pieces);
        if let Some(piece) = pieces.get(&index) {
            return Some(piece.memory.clone());
        }
        let memory = SharedMemory::new(PIECE as usize)?;
        let _ = read_from(&locked(&self.file), index * PIECE, PIECE as u32, &mut |at, bytes| {
            memory.write_at(at, bytes);
            true
        });
        let mut kept = [0; PIECE_PAGES];
        for (page, hash_of) in kept.iter_mut().enumerate() {
            *hash_of = hash(&memory.read(page * PAGE as usize, PAGE as usize));
        }
        pieces.insert(index, Piece { memory: memory.clone(), kept });
        Some(memory)
    }

    /// Write the pages between file offsets `from` and `to` that changed
    /// to the file (past its end nothing). What was written: (where, the
    /// bytes).
    pub fn write_back(&self, from: u64, to: u64) -> Vec<(u64, Vec<u8>)> {
        if to <= from || !self.is_writable() {
            return Vec::new();
        }
        let mut runs: Vec<(u64, Vec<u8>)> = Vec::new();
        {
            let mut pieces = locked(&self.pieces);
            for (&index, piece) in pieces.range_mut(from / PIECE..=(to - 1) / PIECE) {
                for (page, kept) in piece.kept.iter_mut().enumerate() {
                    let start = index * PIECE + page as u64 * PAGE;
                    if start + PAGE <= from || start >= to {
                        continue;
                    }
                    let bytes = piece.memory.read(page * PAGE as usize, PAGE as usize);
                    crate::win32::interleave::point("cache: page copied");
                    let now = hash(&bytes);
                    if now == *kept {
                        continue;
                    }
                    *kept = now;
                    match runs.last_mut() {
                        Some((at, run)) if *at + run.len() as u64 == start => run.extend_from_slice(&bytes),
                        _ => runs.push((start, bytes)),
                    }
                }
            }
        }
        if runs.is_empty() {
            return runs;
        }
        let file = locked(&self.file);
        let end = file.metadata().map_or(0, |m| m.len());
        let mut written = Vec::new();
        for (at, mut bytes) in runs {
            if at >= end {
                continue;
            }
            bytes.truncate((end - at).min(bytes.len() as u64) as usize);
            write_at(&file, at, &bytes);
            written.push((at, bytes));
        }
        written
    }

    /// `bytes` were written to the file at `at`: they are in the pieces
    /// read so far.
    ///
    /// A page's hash is of the page as the file has it, so it is worked
    /// out from the bytes that went to the file, never from the page read
    /// again after: the program's threads run on CPUs of their own, and a
    /// store through a view into the same page, beside the write, at any
    /// moment of this, is not in the file yet. A hash of the page read
    /// again took that store for the file's, and it never got there
    /// (#2968). So: a page that holds what the file had (its hash is the
    /// one kept) gets the hash of that with the new bytes laid over; a
    /// page a view wrote since it was last written back keeps its hash,
    /// and goes to the file whole the next time.
    pub fn take_in(&self, at: u64, bytes: &[u8]) {
        let to = at + bytes.len() as u64;
        if bytes.is_empty() {
            return;
        }
        let mut pieces = locked(&self.pieces);
        for (&index, piece) in pieces.range_mut(at / PIECE..=(to - 1) / PIECE) {
            let base = index * PIECE;
            let (from, until) = (at.max(base), to.min(base + PIECE));
            for page in ((from - base) / PAGE) as usize..((until - base).div_ceil(PAGE)) as usize {
                let start = base + page as u64 * PAGE;
                let (first, last) = (from.max(start), until.min(start + PAGE));
                let new = &bytes[(first - at) as usize..(last - at) as usize];
                let mut held = piece.memory.read(page * PAGE as usize, PAGE as usize);
                crate::win32::interleave::point("cache: before take in");
                piece.memory.write_at((first - base) as usize, new);
                crate::win32::interleave::point("cache: taken in");
                if hash(&held) == piece.kept[page] {
                    held[(first - start) as usize..(last - start) as usize].copy_from_slice(new);
                    piece.kept[page] = hash(&held);
                }
            }
        }
    }
}

/// The cache of the file the handle `file` is of, if it has one.
fn cache_of_handle(ctx: &ApiContext, file: u32) -> Option<Arc<Cache>> {
    if caches().is_empty() {
        return None;
    }
    let name = name_of(ctx, file);
    let named: Vec<Arc<Cache>> = caches().iter().filter(|c| c.name == name).cloned().collect();
    if named.is_empty() {
        return None;
    }
    let key = crate::win32::nt::file_key(ctx, file)?;
    named.into_iter().find(|c| c.key == key)
}

/// ReadFile or WriteFile (any of the paths to `crt`'s) of `length` bytes at
/// `at` through `file`, in any process, is about to be done: what the
/// file's views wrote there goes to the file first.
pub fn before_file_io(ctx: &ApiContext, file: u32, at: u64, length: u64) {
    if let Some(cache) = cache_of_handle(ctx, file) {
        cache.write_back(at, at.saturating_add(length.max(1)));
    }
}

/// `bytes` were written at `at` through `file`: they are in every view of
/// the file's cache at once.
pub fn after_file_write(ctx: &ApiContext, file: u32, at: u64, bytes: &[u8]) {
    if let Some(cache) = cache_of_handle(ctx, file) {
        cache.take_in(at, bytes);
    }
}

/// Whether the file the handle `file` is of has a cache (else WriteFile
/// has none to update).
pub fn has_cache(ctx: &ApiContext, file: u32) -> bool {
    cache_of_handle(ctx, file).is_some()
}

/// Whether the file the handle `file` is of has a cache a writable view
/// has mapped (else ReadFile has nothing to write back first).
pub fn has_writable_cache(ctx: &ApiContext, file: u32) -> bool {
    if !caches().iter().any(|c| c.is_writable()) {
        return false;
    }
    cache_of_handle(ctx, file).is_some_and(|c| c.is_writable())
}

/// Process `pid` lets go of one view of `cache` (`all`: of every view, it
/// ended); the last user's going writes back what the views wrote and
/// forgets the cache.
fn let_go(cache: &Arc<Cache>, pid: u32, all: bool) {
    let mut caches = caches();
    let mut users = locked(&cache.users);
    match users.get_mut(&pid) {
        Some(count) if !all && *count > 1 => *count -= 1,
        Some(_) => {
            users.remove(&pid);
        }
        None => {}
    }
    if users.is_empty() {
        drop(users);
        // (Under the lock: a new view of the file reads what was written.)
        cache.write_back(0, u64::MAX);
        caches.retain(|c| !Arc::ptr_eq(c, cache));
    }
}

/// Process `pid` ended, however it did (its exit, a crash, ended from
/// another process or given up by the kernel): what its views of files
/// wrote is in the files, and its uses of their caches go.
pub fn process_ended(pid: u32) {
    let used: Vec<Arc<Cache>> = caches().iter().filter(|c| locked(&c.users).contains_key(&pid)).cloned().collect();
    for cache in used {
        cache.write_back(0, u64::MAX);
        let_go(&cache, pid, true);
    }
}

/// MapViewOfFile of `length` bytes of the file's mapping `mapping` from
/// `offset` with page protection `protect`, as a view of the file's cache:
/// its address, `wanted` if not 0 (MapViewOfFileEx's, on 64 KiB), else on
/// 64 KiB where there is room. None where the view is the process's own
/// memory (a copy-on-write view, a view not on 64 KiB of the file, a file
/// without a key, memory that cannot map shared pieces) or cannot be at
/// `wanted`.
pub fn map_shared(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, offset: u64, length: u32, protect: u32, wanted: u32) -> Option<u32> {
    if matches!(protect & 0xFF, 0x08 | 0x80) || offset % PIECE != 0 || length == 0 || u64::from(length) + 2 * PIECE > u64::from(u32::MAX) {
        return None;
    }
    let section = file_of(ctx, mapping)?;
    let key = section.key.clone()?;
    let pid = ctx.shared.borrow().pid;
    let writes_back = matches!(protect & 0xFF, 0x04 | 0x40);
    let cache = {
        let mut caches = caches();
        let cache = match caches.iter().find(|c| c.key == key) {
            Some(cache) => {
                // A cache made for a read-only handle gets a writable one
                // when a writable view joins it (#2991).
                if writes_back && !cache.is_writable() {
                    *locked(&cache.file) = section.clone_file()?;
                    cache.writable.store(true, Ordering::Release);
                }
                cache.clone()
            }
            None => {
                let cache = Arc::new(Cache {
                    key,
                    name: section.name.clone(),
                    file: Mutex::new(section.clone_file()?),
                    writable: AtomicBool::new(writes_back),
                    pieces: Mutex::new(BTreeMap::new()),
                    users: Mutex::new(BTreeMap::new()),
                });
                caches.push(cache.clone());
                cache
            }
        };
        *locked(&cache.users).entry(pid).or_insert(0) += 1;
        cache
    };
    // Room for the whole view on 64 KiB, then each piece's part in it.
    let size = (u64::from(length) + PAGE - 1) & !(PAGE - 1);
    let room = (size + PIECE) as u32;
    let start = if wanted != 0 {
        Some(wanted)
    } else {
        memory.map_region(crate::kernel::memory::SEPARATE_BASE, room).map(|at| {
            memory.unmap(at, room);
            ((u64::from(at) + PIECE - 1) & !(PIECE - 1)) as u32
        })
    };
    let mapped = start.and_then(|base| {
        let mut mapped = Vec::new();
        let mut done = 0;
        while done < size {
            let part = (size - done).min(PIECE);
            let want = base + done as u32;
            let placed = cache.piece((offset + done) / PIECE).and_then(|piece| memory.map_section(piece, 0, part as u32, want));
            match placed {
                Some(va) if va == want => mapped.push(va),
                other => {
                    for va in other.into_iter().chain(mapped) {
                        memory.unmap_section(va);
                    }
                    return None;
                }
            }
            done += part;
        }
        Some((base, mapped))
    });
    let Some((base, mapped)) = mapped else {
        let_go(&cache, pid, false);
        return None;
    };
    let view = View { section, offset, length, pages: None, writes_back: false, shared: Some((cache, mapped)) };
    ctx.shared.borrow_mut().mapped_files.views.insert(base, view);
    Some(base)
}

/// The process's mappings of files and their views.
#[derive(Debug, Default)]
pub struct State {
    /// By mapping handle.
    sections: HashMap<u32, Rc<Section>>,
    /// By address.
    views: BTreeMap<u32, View>,
}

impl State {
    /// Whether a mapping or a view here still has the handle value
    /// `handle`: a mapping's, or the file's a section was made through
    /// (#1466: `handle_values`).
    pub fn names(&self, handle: u32) -> bool {
        self.sections.contains_key(&handle) || self.sections.values().any(|s| s.handle == handle) || self.views.values().any(|v| v.section.handle == handle)
    }

    /// The file handle the section of the view at `view` was made through.
    pub fn view_file(&self, view: u32) -> Option<u32> {
        self.views.get(&view).map(|v| v.section.handle)
    }
}

/// A page's hash: a word changed anywhere changes it (each step is a
/// bijection of the hash so far).
pub(crate) fn hash(bytes: &[u8]) -> u64 {
    let mut h = bytes.len() as u64;
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(word.try_into().unwrap_or_default())).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
    for &b in words.remainder() {
        h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
    h
}

/// The lower-case file name of the handle's path.
fn name_of(ctx: &ApiContext, file: u32) -> Vec<u8> {
    let shared = ctx.shared.borrow();
    let Some(path) = shared.file_paths.get(&file) else { return Vec::new() };
    let start = path.iter().rposition(|&b| b == b'\\' || b == b'/').map_or(0, |i| i + 1);
    path[start..].to_ascii_lowercase()
}

/// CreateFileMapping made `mapping` of the open file `file` (not an
/// image's): it keeps a handle of the file of its own.
pub fn made(ctx: &ApiContext, mapping: u32, file: u32) {
    let clone = ctx.shared.borrow().files.get(&file).and_then(|f| f.try_clone().ok());
    let Some(clone) = clone else { return };
    let section = Section { file: clone, key: crate::win32::nt::file_key(ctx, file), name: name_of(ctx, file), handle: file };
    ctx.shared.borrow_mut().mapped_files.sections.insert(mapping, Rc::new(section));
}

/// DuplicateHandle gave `copy` of the mapping `mapping`.
pub fn duplicated(ctx: &ApiContext, mapping: u32, copy: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(section) = shared.mapped_files.sections.get(&mapping).cloned() {
        shared.mapped_files.sections.insert(copy, section);
    }
}

/// Whether the process has a view of a file (else ReadFile and WriteFile
/// have nothing to meet).
pub fn has_views(ctx: &ApiContext) -> bool {
    !ctx.shared.borrow().mapped_files.views.is_empty()
}

/// The mapping's own handle of the file, when it is a file's mapping.
pub fn file_of(ctx: &ApiContext, mapping: u32) -> Option<Rc<Section>> {
    ctx.shared.borrow().mapped_files.sections.get(&mapping).cloned()
}

impl Section {
    /// Read `length` bytes from `offset` a part at a time into `out` (its
    /// offset into them, the part); past the end of the file nothing.
    /// False when `out` refuses a part.
    pub fn read(&self, offset: u64, length: u32, out: &mut dyn FnMut(usize, &[u8]) -> bool) -> bool {
        read_from(&self.file, offset, length, out)
    }

    /// Write `bytes` at `at`, the file's handles' positions left as they
    /// were (on a host a copy of a handle shares its position).
    fn write(&self, at: u64, bytes: &[u8]) {
        write_at(&self.file, at, bytes);
    }

    fn len(&self) -> u64 {
        self.file.metadata().map_or(0, |m| m.len())
    }

    /// Another handle of the mapping's file (for a mapping given to
    /// another process, #1400).
    pub fn clone_file(&self) -> Option<std::fs::File> {
        self.file.try_clone().ok()
    }
}

/// Write `bytes` at `at` of an open file, its handles' positions left as
/// they were. On a host a copy of a handle shares its position with the
/// program's handle, whose reads and writes run without the process's
/// lock: the position is never moved here, not even to be put back
/// (#2968, `crt::positioned`).
#[cfg(feature = "std")]
fn write_at(file: &std::fs::File, at: u64, bytes: &[u8]) {
    let _ = crate::win32::crt::positioned::write_at(file, bytes, at);
}

/// (Bare metal: the mapping's handle has a position of its own.)
#[cfg(not(feature = "std"))]
fn write_at(file: &std::fs::File, at: u64, bytes: &[u8]) {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = file;
    let position = file.stream_position().unwrap_or(0);
    if file.seek(SeekFrom::Start(at)).is_ok() {
        let _ = file.write_all(bytes);
    }
    let _ = file.seek(SeekFrom::Start(position));
}

/// `Section::read` of an open file. (On a host its position is never
/// moved: [`write_at`].)
#[cfg(feature = "std")]
pub fn read_from(file: &std::fs::File, offset: u64, length: u32, out: &mut dyn FnMut(usize, &[u8]) -> bool) -> bool {
    const PART: usize = 1 << 20;
    let mut part = vec![0u8; PART.min(length as usize)];
    let mut done = 0;
    while done < length as usize {
        let want = (length as usize - done).min(PART);
        let read = crate::win32::crt::positioned::read_at(file, &mut part[..want], offset + done as u64).unwrap_or(0);
        if read == 0 {
            break;
        }
        if !out(done, &part[..read]) {
            return false;
        }
        done += read;
    }
    true
}

/// `Section::read` of an open file.
#[cfg(not(feature = "std"))]
pub fn read_from(file: &std::fs::File, offset: u64, length: u32, out: &mut dyn FnMut(usize, &[u8]) -> bool) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const PART: usize = 1 << 20;
    let mut file = file;
    let position = file.stream_position().unwrap_or(0);
    let mut written = true;
    if file.seek(SeekFrom::Start(offset)).is_ok() {
        let mut part = vec![0u8; PART.min(length as usize)];
        let mut done = 0;
        while done < length as usize {
            let want = (length as usize - done).min(PART);
            let mut read = 0;
            while read < want {
                match file.read(&mut part[read..want]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => read += n,
                }
            }
            if read == 0 {
                break;
            }
            if !out(done, &part[..read]) {
                written = false;
                break;
            }
            done += read;
        }
    }
    let _ = file.seek(SeekFrom::Start(position));
    written
}

/// The hashes of the view's pages as its memory has them.
fn hashes(memory: &mut dyn GuestMemory, at: u32, length: u32) -> Vec<u64> {
    let count = (u64::from(length)).div_ceil(PAGE) as usize;
    let mut pages = Vec::with_capacity(count);
    for page in 0..count {
        let start = page as u64 * PAGE;
        let n = (u64::from(length) - start).min(PAGE) as usize;
        pages.push(memory.read_bytes(at.wrapping_add(start as u32), n).map_or(0, |bytes| hash(&bytes)));
    }
    pages
}

/// Whether the program wrote page `index` of the view at `at` (its bytes
/// are no longer the file's it was given): a copy-on-write view's, which
/// VirtualQuery says PAGE_READWRITE of then (#1408). None for a view that
/// keeps no hashes (a read-only one) or no such page.
pub fn page_written(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, index: usize) -> Option<bool> {
    let (kept, n) = {
        let shared = ctx.shared.borrow();
        let view = shared.mapped_files.views.get(&at)?;
        let kept = *view.pages.as_ref()?.get(index)?;
        (kept, (u64::from(view.length) - index as u64 * PAGE).min(PAGE) as usize)
    };
    let bytes = memory.read_bytes(at.wrapping_add((index as u64 * PAGE) as u32), n)?;
    Some(hash(&bytes) != kept)
}

/// MapViewOfFile mapped a view of `length` bytes of `mapping` at `at`,
/// from `offset`, with page protection `protect`; its memory holds the
/// file's bytes.
pub fn mapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, mapping: u32, offset: u64, length: u32, protect: u32) {
    let Some(section) = file_of(ctx, mapping) else { return };
    let writes_back = matches!(protect & 0xFF, 0x04 | 0x40);
    let copy = matches!(protect & 0xFF, 0x08 | 0x80);
    let pages = (writes_back || copy).then(|| hashes(memory, at, length));
    ctx.shared.borrow_mut().mapped_files.views.insert(at, View { section, offset, length, pages, writes_back, shared: None });
}

/// Write the pages of the view at `at` between `from` and `to` (offsets
/// into it) that changed to the file; past the file's end nothing. What
/// was written: (where in the file, the bytes).
fn write_back(memory: &mut dyn GuestMemory, at: u32, view: &mut View, from: u64, to: u64) -> Vec<(u64, Vec<u8>)> {
    let Some(pages) = view.pages.as_mut().filter(|_| view.writes_back) else { return Vec::new() };
    let length = u64::from(view.length);
    let first = (from / PAGE) as usize;
    let last = (to.min(length).div_ceil(PAGE) as usize).min(pages.len());
    let mut run: Option<(u64, Vec<u8>)> = None;
    let mut runs = Vec::new();
    for (page, kept) in pages.iter_mut().enumerate().take(last).skip(first) {
        let start = page as u64 * PAGE;
        let n = (length - start).min(PAGE) as usize;
        let Some(bytes) = memory.read_bytes(at.wrapping_add(start as u32), n) else { continue };
        let now = hash(&bytes);
        if now == *kept {
            runs.extend(run.take());
            continue;
        }
        *kept = now;
        match &mut run {
            Some((_, written)) => written.extend_from_slice(&bytes),
            None => run = Some((start, bytes)),
        }
    }
    runs.extend(run);
    if runs.is_empty() {
        return runs;
    }
    let end = view.section.len();
    let mut written = Vec::new();
    for (start, mut bytes) in runs {
        let file_at = view.offset + start;
        if file_at >= end {
            continue;
        }
        bytes.truncate((end - file_at).min(bytes.len() as u64) as usize);
        view.section.write(file_at, &bytes);
        written.push((file_at, bytes));
    }
    written
}

/// Copy `bytes`, the file's from `at`, into the view at `view_at` where
/// they meet it. A page the view wrote and has not given the file (a
/// copy-on-write view's own) keeps what it holds. A view of the file's
/// cache has them already.
fn copy_into(memory: &mut dyn GuestMemory, view_at: u32, view: &mut View, at: u64, bytes: &[u8]) {
    let to = at + bytes.len() as u64;
    let view_end = view.offset + u64::from(view.length);
    if to <= view.offset || view_end <= at || view.shared.is_some() {
        return;
    }
    let (start, end) = (at.max(view.offset), to.min(view_end));
    for page in (start - view.offset) / PAGE..(end - view.offset).div_ceil(PAGE) {
        let page_start = view.offset + page * PAGE;
        let page_end = (page_start + PAGE).min(view_end);
        let (from, until) = (start.max(page_start), end.min(page_end));
        let page_at = view_at.wrapping_add((page * PAGE) as u32);
        let n = (page_end - page_start) as usize;
        if let Some(pages) = &view.pages {
            let held = memory.read_bytes(page_at, n).map(|b| hash(&b));
            if held != Some(pages[page as usize]) {
                continue;
            }
        }
        let _ = memory.write_bytes(view_at.wrapping_add((from - view.offset) as u32), &bytes[(from - at) as usize..(until - at) as usize]);
        if let Some(pages) = &mut view.pages {
            if let Some(now) = memory.read_bytes(page_at, n) {
                pages[page as usize] = hash(&now);
            }
        }
    }
}

/// Copy what was written to the file (`written`: where, the bytes) into
/// the views at `targets`.
fn copy_into_views(ctx: &ApiContext, memory: &mut dyn GuestMemory, targets: &[u32], written: &[(u64, Vec<u8>)]) {
    for &view_at in targets {
        let Some(mut view) = ctx.shared.borrow_mut().mapped_files.views.remove(&view_at) else { continue };
        for (at, bytes) in written {
            copy_into(memory, view_at, &mut view, *at, bytes);
        }
        ctx.shared.borrow_mut().mapped_files.views.insert(view_at, view);
    }
}

/// The views of the file `section` is of, but the one at `except`.
fn views_of_section(ctx: &ApiContext, section: &Rc<Section>, except: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    shared
        .mapped_files
        .views
        .iter()
        .filter(|(&at, v)| at != except && (Rc::ptr_eq(&v.section, section) || section.key.is_some() && v.section.key == section.key))
        .map(|(&at, _)| at)
        .collect()
}

/// Write back what the view at `at`, taken out of the table, wrote between
/// `from` and `to` (offsets into it); the file's other views get it too, as
/// they show one memory on Windows. (A view of the file's cache: the
/// cache's pages there.)
fn write_back_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, view: &mut View, from: u64, to: u64) {
    let written = match &view.shared {
        Some((cache, _)) => cache.write_back(view.offset + from, view.offset + to.min(u64::from(view.length))),
        None => write_back(memory, at, view, from, to),
    };
    if !written.is_empty() {
        let others = views_of_section(ctx, &view.section, at);
        copy_into_views(ctx, memory, &others, &written);
    }
}

fn may_write_back(view: &View) -> bool {
    view.writes_back || view.shared.as_ref().is_some_and(|(c, _)| c.is_writable())
}

/// Write back what the views `which` picks wrote between file offsets
/// `from` and `to`.
fn flush_where(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: &dyn Fn(&View) -> bool, from: u64, to: u64) {
    let picked: Vec<u32> = {
        let shared = ctx.shared.borrow();
        shared
            .mapped_files
            .views
            .iter()
            .filter(|(_, v)| may_write_back(v) && v.offset < to && from < v.offset + u64::from(v.length) && which(v))
            .map(|(&at, _)| at)
            .collect()
    };
    flush_at(ctx, memory, &picked, from, to);
}

/// Write back what the views at `picked` wrote between file offsets `from`
/// and `to`.
fn flush_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, picked: &[u32], from: u64, to: u64) {
    for &at in picked {
        let Some(mut view) = ctx.shared.borrow_mut().mapped_files.views.remove(&at) else { continue };
        let (start, end) = (from.saturating_sub(view.offset), to.saturating_sub(view.offset));
        write_back_view(ctx, memory, at, &mut view, start, end);
        ctx.shared.borrow_mut().mapped_files.views.insert(at, view);
    }
}

/// FlushViewOfFile(address, bytes): what the view there wrote, to the
/// file. ERROR_INVALID_ADDRESS for an address in no view (NULL too), and
/// for a range that leaves the view of a file it starts in (fmap1369.c). A
/// view of the paging file has nothing to write: TRUE. (So is any address
/// while there are views of `ipc`'s sections, whose sizes it does not
/// keep.)
pub fn flush(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, bytes: u32) -> Result<(), u32> {
    if address == 0 {
        return Err(ERROR_INVALID_ADDRESS);
    }
    let found = {
        let shared = ctx.shared.borrow();
        shared.mapped_files.views.range(..=address).next_back().filter(|(&at, v)| address - at < v.length).map(|(&at, v)| (at, v.length))
    };
    let Some((at, length)) = found else {
        let in_view = ctx.shared.borrow().mapped_views.iter().any(|(&at, &(_, _, length))| address >= at && address - at < length.max(1));
        return if in_view || crate::win32::ipc::has_views(ctx) { Ok(()) } else { Err(ERROR_INVALID_ADDRESS) };
    };
    let from = address - at;
    let to = if bytes == 0 { length } else { from.checked_add(bytes).filter(|&end| end <= length).ok_or(ERROR_INVALID_ADDRESS)? };
    let Some(mut view) = ctx.shared.borrow_mut().mapped_files.views.remove(&at) else { return Ok(()) };
    write_back_view(ctx, memory, at, &mut view, u64::from(from), u64::from(to));
    ctx.shared.borrow_mut().mapped_files.views.insert(at, view);
    Ok(())
}

/// Let go of a section: the last holder closes its handle of the file.
fn release(ctx: &ApiContext, section: Rc<Section>) {
    if let Ok(section) = Rc::try_unwrap(section) {
        crate::win32::crt::drop_file(ctx, section.file);
    }
}

/// UnmapViewOfFile of the view at `at`: what it wrote, to the file.
/// Whether it was a view of the file's cache, its pieces unmapped here.
pub fn unmapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> bool {
    let Some(mut view) = ctx.shared.borrow_mut().mapped_files.views.remove(&at) else { return false };
    let length = u64::from(view.length);
    write_back_view(ctx, memory, at, &mut view, 0, length);
    let shared = view.shared.take();
    if let Some((cache, pieces)) = &shared {
        for &va in pieces {
            memory.unmap_section(va);
        }
        let pid = ctx.shared.borrow().pid;
        let_go(cache, pid, false);
    }
    let was_shared = shared.is_some();
    drop(shared);
    release(ctx, view.section);
    was_shared
}

/// CloseHandle of `mapping`: its views stay, what they wrote so far goes
/// to the file.
pub fn closed(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32) {
    let Some(section) = ctx.shared.borrow_mut().mapped_files.sections.remove(&mapping) else { return };
    flush_where(ctx, memory, &|v| Rc::ptr_eq(&v.section, &section), 0, u64::MAX);
    release(ctx, section);
}

/// The process ends (ExitProcess, its last thread's ExitThread, exit):
/// what every view wrote, to its file.
pub fn process_exiting(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().mapped_files.views.is_empty() {
        return;
    }
    flush_where(ctx, memory, &|_| true, 0, u64::MAX);
}

/// Whether `section` is of the file the open handle `file` is of; `key`
/// is the handle's, made once when first needed.
fn same_file(ctx: &ApiContext, section: &Section, file: u32, name: &[u8], key: &mut Option<Option<String>>) -> bool {
    if section.handle == file {
        return true;
    }
    let Some(own) = &section.key else { return false };
    if section.name != name {
        return false;
    }
    key.get_or_insert_with(|| crate::win32::nt::file_key(ctx, file)).as_ref() == Some(own)
}

/// The views' addresses that are of the file the handle `file` is of,
/// `which` picks, and meet file offsets `from` to `to`.
fn views_of(ctx: &ApiContext, file: u32, from: u64, to: u64, which: &dyn Fn(&View) -> bool) -> Vec<u32> {
    {
        let shared = ctx.shared.borrow();
        let views = &shared.mapped_files.views;
        if views.is_empty() || !views.values().any(|v| which(v) && v.offset < to && from < v.offset + u64::from(v.length)) {
            return Vec::new();
        }
    }
    let name = name_of(ctx, file);
    let mut key = None;
    let candidates: Vec<(u32, Rc<Section>)> = ctx
        .shared
        .borrow()
        .mapped_files
        .views
        .iter()
        .filter(|(_, v)| which(v) && v.offset < to && from < v.offset + u64::from(v.length))
        .map(|(&at, v)| (at, v.section.clone()))
        .collect();
    candidates.into_iter().filter(|(_, section)| same_file(ctx, section, file, &name, &mut key)).map(|(at, _)| at).collect()
}

/// ReadFile or WriteFile of `length` bytes at `at` through the handle
/// `file` is about to be done: what this process's views of the file
/// wrote there goes to the file first.
pub fn before_io(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, at: u64, length: u64) {
    let to = at.saturating_add(length.max(1));
    let views = views_of(ctx, file, at, to, &may_write_back);
    flush_at(ctx, memory, &views, at, to);
}

/// A new view of `length` bytes of `mapping` from `offset` is about to be
/// read from the file: what the other views of the file wrote there goes
/// to the file first.
pub fn before_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, offset: u64, length: u32) {
    let Some(section) = file_of(ctx, mapping) else { return };
    let to = offset + u64::from(length.max(1));
    if let Some(key) = &section.key {
        let cache = caches().iter().find(|c| c.key == *key && c.is_writable()).cloned();
        if let Some(cache) = cache {
            cache.write_back(offset, to);
        }
    }
    if ctx.shared.borrow().mapped_files.views.is_empty() {
        return;
    }
    let key = section.key.clone();
    flush_where(ctx, memory, &|v| Rc::ptr_eq(&v.section, &section) || key.is_some() && v.section.key == key, offset, to);
}

/// WriteFile wrote `bytes` at `at` through the handle `file`: they are in
/// this process's own-memory views of that part of the file at once (a
/// copy-on-write view's pages it wrote itself aside; shared views got
/// them through `after_file_write`).
pub fn after_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, at: u64, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let to = at + bytes.len() as u64;
    let views = views_of(ctx, file, at, to, &|v| v.shared.is_none());
    copy_into_views(ctx, memory, &views, &[(at, bytes.to_vec())]);
}

/// Whether the file the handle `file` is of has a mapping in this process
/// (a handle to one, or a view): SetEndOfFile cannot make it shorter then
/// (ERROR_USER_MAPPED_FILE, with a view or not, fmap1369.c).
pub fn is_mapped(ctx: &ApiContext, file: u32) -> bool {
    let sections: Vec<Rc<Section>> = {
        let shared = ctx.shared.borrow();
        let state = &shared.mapped_files;
        if state.sections.is_empty() && state.views.is_empty() {
            return false;
        }
        state.sections.values().cloned().chain(state.views.values().map(|v| v.section.clone())).collect()
    };
    let name = name_of(ctx, file);
    let mut key = None;
    sections.iter().any(|section| same_file(ctx, section, file, &name, &mut key))
}

/// (Tests: the memory of the 64 KiB piece `index` of the cache of the
/// file named `name`, as a store through a view on another CPU reaches
/// it, `file_model_tests`.)
#[cfg(all(test, feature = "std"))]
pub(crate) fn unit_of(name: &[u8], index: u64) -> Option<Arc<SharedMemory>> {
    let cache = caches().iter().find(|c| c.name == name).cloned()?;
    cache.piece(index)
}

#[cfg(all(test, feature = "std"))]
#[path = "mapped_file_tests.rs"]
mod tests;
