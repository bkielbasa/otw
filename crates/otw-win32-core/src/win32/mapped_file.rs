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
//! OTW's views of a file are the process's own memory, the file's bytes
//! copied in when mapped (`xp`), with no page faults to say which pages the
//! program writes. So a view that may be written keeps a hash of each of
//! its pages as the file had it, and where the program could tell the
//! difference the pages whose hash changed go to the file: FlushViewOfFile,
//! UnmapViewOfFile, the mapping's CloseHandle, ReadFile or WriteFile of the
//! part of the file they are of (through any handle of this process), a new
//! view of that part, and the process's ExitProcess. WriteFile's bytes are
//! then copied into the views of the part it wrote. A read-only view keeps
//! no hashes (a browser maps its large archives so: they cost nothing more).
//!
//! The mapping keeps a handle of the file of its own: the program may close
//! its handle and go on with the mapping, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// A page: what a view's write is noticed and written back by.
const PAGE: u64 = 0x1000;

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
}

/// The process's mappings of files and their views.
#[derive(Debug, Default)]
pub struct State {
    /// By mapping handle.
    sections: HashMap<u32, Rc<Section>>,
    /// By address.
    views: BTreeMap<u32, View>,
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
        use std::io::{Seek, SeekFrom, Write};
        let mut file = &self.file;
        let position = file.stream_position().unwrap_or(0);
        if file.seek(SeekFrom::Start(at)).is_ok() {
            let _ = file.write_all(bytes);
        }
        let _ = file.seek(SeekFrom::Start(position));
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

/// `Section::read` of an open file.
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
    ctx.shared.borrow_mut().mapped_files.views.insert(at, View { section, offset, length, pages, writes_back });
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
/// copy-on-write view's own) keeps what it holds.
fn copy_into(memory: &mut dyn GuestMemory, view_at: u32, view: &mut View, at: u64, bytes: &[u8]) {
    let to = at + bytes.len() as u64;
    let view_end = view.offset + u64::from(view.length);
    if to <= view.offset || view_end <= at {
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
/// they show one memory on Windows.
fn write_back_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, view: &mut View, from: u64, to: u64) {
    let written = write_back(memory, at, view, from, to);
    if !written.is_empty() {
        let others = views_of_section(ctx, &view.section, at);
        copy_into_views(ctx, memory, &others, &written);
    }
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
            .filter(|(_, v)| v.writes_back && v.offset < to && from < v.offset + u64::from(v.length) && which(v))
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
pub fn unmapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let Some(mut view) = ctx.shared.borrow_mut().mapped_files.views.remove(&at) else { return };
    let length = u64::from(view.length);
    write_back_view(ctx, memory, at, &mut view, 0, length);
    release(ctx, view.section);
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
    let views = views_of(ctx, file, at, to, &|v| v.writes_back);
    flush_at(ctx, memory, &views, at, to);
}

/// A new view of `length` bytes of `mapping` from `offset` is about to be
/// read from the file: what the other views of the file wrote there goes
/// to the file first.
pub fn before_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, offset: u64, length: u32) {
    let Some(section) = file_of(ctx, mapping) else { return };
    if ctx.shared.borrow().mapped_files.views.is_empty() {
        return;
    }
    let to = offset + u64::from(length.max(1));
    let key = section.key.clone();
    flush_where(ctx, memory, &|v| Rc::ptr_eq(&v.section, &section) || key.is_some() && v.section.key == key, offset, to);
}

/// WriteFile wrote `bytes` at `at` through the handle `file`: they are in
/// this process's views of that part of the file at once (a copy-on-write
/// view's pages it wrote itself aside).
pub fn after_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, at: u64, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let to = at + bytes.len() as u64;
    let views = views_of(ctx, file, at, to, &|_| true);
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

#[cfg(all(test, feature = "std"))]
#[path = "mapped_file_tests.rs"]
mod tests;
