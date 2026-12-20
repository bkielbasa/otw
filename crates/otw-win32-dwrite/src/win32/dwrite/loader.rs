//! The program's own loaders (custom font collections and files): its COM objects called, and the files read through them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The program's own loaders (custom font collections and files) ──────

/// IUnknown's AddRef and Release, in every COM vtable.
pub(super) const ADD_REF: u32 = 1;
pub(super) const RELEASE: u32 = 2;
/// IDWriteFontCollectionLoader::CreateEnumeratorFromKey,
/// IDWriteFontFileLoader::CreateStreamFromKey, IDWriteFontFileEnumerator::
/// MoveNext, IDWriteFontFile::GetReferenceKey, IDWriteFontFileStream::
/// ReadFileFragment: each its interface's first method.
const FIRST_METHOD: u32 = 3;
/// IDWriteFontFileEnumerator::GetCurrentFontFile, IDWriteFontFile::
/// GetLoader, IDWriteFontFileStream::ReleaseFileFragment.
const SECOND_METHOD: u32 = 4;
/// IDWriteFontFileStream::GetFileSize.
const GET_FILE_SIZE: u32 = 5;
/// The most of a font file read through a program's stream.
const MOST_FILE: u64 = 64 << 20;

/// Call method `slot` of the program's COM object at `object` (an
/// address of any width) with `args` after `this`, the program's way
/// (stdcall for 32-bit code, its own convention for 64-bit code): the
/// HRESULT, or None when there is no method to call.
pub(super) fn program_call(memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u32> {
    let size = memory.ptr_size();
    let pointer = |memory: &mut dyn GuestMemory, at: u64| -> Option<u64> {
        let bytes = memory.read_bytes_at(at, size as usize)?;
        Some(if size == 8 { u64::from_le_bytes(bytes.try_into().ok()?) } else { u64::from(u32::from_le_bytes(bytes.try_into().ok()?)) })
    };
    let table = pointer(memory, object).filter(|&t| t != 0)?;
    let method = pointer(memory, table + u64::from(slot * size)).filter(|&m| m != 0)?;
    let mut with_this = vec![object];
    with_this.extend_from_slice(args);
    memory.call_guest_at(method, &with_this).map(|value| value as u32)
}

/// A call's HRESULT a success.
pub(super) fn succeeded(result: Option<u32>) -> bool {
    result.is_some_and(|hr| hr & 0x8000_0000 == 0)
}

/// Release an object, OTW's own or the program's.
pub(super) fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if object == 0 {
        return;
    }
    if let Ok(ours) = u32::try_from(object) {
        if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&ours) {
            entry.1 = entry.1.saturating_sub(1);
            return;
        }
    }
    program_call(memory, object, RELEASE, &[]);
}

/// The file and set a key of OTW's local loader names: the file's index,
/// then its set's (a 4-byte key is the system's).
pub(super) fn local_key(key: &[u8]) -> (usize, usize) {
    let word = |at: usize| key.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    (word(0), word(4))
}

/// A name for a font file the program's loader gave.
pub(super) fn file_name(bytes: &[u8], index: usize) -> String {
    format!("FONT{index}.{}", if bytes.starts_with(b"ttcf") { "TTC" } else { "TTF" })
}

/// A font file of a set a TrueType collection (several faces).
pub(super) fn is_collection_file(db: &FontDb, file: usize) -> bool {
    match db.files.get(file) {
        Some(info) if info.embedded.is_none() && info.path.as_os_str().is_empty() => db.file_data(file).starts_with(b"ttcf"),
        Some(info) => info.guest_name.to_uppercase().ends_with(".TTC"),
        None => false,
    }
}

/// The bytes of the file the program's IDWriteFontFileLoader `loader`
/// has under `key`: CreateStreamFromKey, then the stream's GetFileSize,
/// one ReadFileFragment of the whole file (its 64-bit offset and size in
/// two stack slots each for 32-bit code), ReleaseFileFragment and
/// Release.
pub(super) fn read_through_loader(ctx: &ApiContext, memory: &mut dyn GuestMemory, loader: u64, key: &[u8]) -> Option<Vec<u8>> {
    // Out slots: stream (0), size (8), fragment start (16), context (24);
    // the key from 32 on.
    let scratch = ctx.shared.borrow_mut().heap.alloc(32 + key.len() as u32)?;
    let _ = memory.write_bytes(scratch, &[0; 32]);
    let _ = memory.write_bytes(scratch + 32, key);
    let bytes = (|| {
        if !succeeded(program_call(memory, loader, FIRST_METHOD, &[u64::from(scratch + 32), key.len() as u64, u64::from(scratch)])) {
            return None;
        }
        let stream = memory.read_ptr(scratch).filter(|&s| s != 0)?;
        let bytes = (|| {
            if !succeeded(program_call(memory, stream, GET_FILE_SIZE, &[u64::from(scratch + 8)])) {
                return None;
            }
            let size = memory.read_u64(scratch + 8)?;
            if size == 0 || size > MOST_FILE {
                return None;
            }
            let args: Vec<u64> = if memory.ptr_size() == 4 {
                vec![u64::from(scratch + 16), 0, 0, size & 0xFFFF_FFFF, size >> 32, u64::from(scratch + 24)]
            } else {
                vec![u64::from(scratch + 16), 0, size, u64::from(scratch + 24)]
            };
            if !succeeded(program_call(memory, stream, FIRST_METHOD, &args)) {
                return None;
            }
            let (start, context) = (memory.read_ptr(scratch + 16)?, memory.read_ptr(scratch + 24).unwrap_or(0));
            let bytes = memory.read_bytes_at(start, size as usize);
            program_call(memory, stream, SECOND_METHOD, &[context]);
            bytes
        })();
        program_call(memory, stream, RELEASE, &[]);
        bytes
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    if trace() {
        eprintln!("[dwrite] loader {loader:#x} key {key:02x?}: {:?} bytes", bytes.as_ref().map(Vec::len));
    }
    bytes
}

/// A font file an enumerator gave: its name, bytes and origin. OTW's own
/// file objects are their set's file; a file object of the program's is
/// read through its loader (its GetReferenceKey and GetLoader).
/// A program's file already among `seen` (the same loader and key, as
/// Windows compares them) is not read again: None.
fn file_of(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    file: u64,
    index: usize,
    seen: &[(String, std::sync::Arc<Vec<u8>>, Origin)],
) -> Option<(String, std::sync::Arc<Vec<u8>>, Origin)> {
    if let Some((object, set)) = object_in(ctx, file) {
        let Object::File(file) = object else { return None };
        let db = db_of(ctx, set);
        let info = db.files.get(file)?;
        return Some((info.guest_name.clone(), db.file_data(file), origin(ctx, set, file)));
    }
    let scratch = ctx.shared.borrow_mut().heap.alloc(24)?;
    let _ = memory.write_bytes(scratch, &[0; 24]);
    let found = (|| {
        if !succeeded(program_call(memory, file, FIRST_METHOD, &[u64::from(scratch), u64::from(scratch + 8)])) {
            return None;
        }
        let (at, length) = (memory.read_ptr(scratch)?, memory.read_u32(scratch + 8)?.min(1 << 16));
        let key = if length == 0 { Vec::new() } else { memory.read_bytes_at(at, length as usize)? };
        if !succeeded(program_call(memory, file, SECOND_METHOD, &[u64::from(scratch + 16)])) {
            return None;
        }
        let loader = memory.read_ptr(scratch + 16).filter(|&l| l != 0)?;
        let found = if let Some((Object::Loader, _)) = object_in(ctx, loader) {
            let (file, set) = local_key(&key);
            let db = db_of(ctx, set);
            db.files.get(file).map(|info| (info.guest_name.clone(), db.file_data(file), Origin::Local))
        } else if seen.iter().any(|f| matches!(&f.2, Origin::Program { loader: l, key: k } if *l == loader && *k == key)) {
            None
        } else {
            read_through_loader(ctx, memory, loader, &key).map(|bytes| (file_name(&bytes, index), std::sync::Arc::new(bytes), Origin::Program { loader, key }))
        };
        release(ctx, memory, loader);
        found
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    found
}

/// IDWriteFactory::CreateCustomFontCollection's work: the program's
/// collection loader's enumerator for `key` (CreateEnumeratorFromKey),
/// each file it gives (MoveNext, GetCurrentFontFile) read once, and a new
/// set of them all. The set's number, or the program's failure.
pub(super) fn custom_collection(ctx: &ApiContext, memory: &mut dyn GuestMemory, factory: u32, loader: u64, key: u64, size: u32) -> Result<usize, u64> {
    const MOST_FILES: usize = 4096;
    let scratch = ctx.shared.borrow_mut().heap.alloc(16).ok_or(E_FAIL)?;
    let _ = memory.write_bytes(scratch, &[0; 16]);
    let result = (|| {
        let made = program_call(memory, loader, FIRST_METHOD, &[u64::from(factory), key, u64::from(size), u64::from(scratch)]);
        if !succeeded(made) {
            return Err(made.map_or(E_FAIL, u64::from));
        }
        let enumerator = memory.read_ptr(scratch).filter(|&e| e != 0).ok_or(E_FAIL)?;
        let mut files: Vec<(String, std::sync::Arc<Vec<u8>>, Origin)> = Vec::new();
        let mut failed = None;
        while files.len() < MOST_FILES {
            let _ = memory.write_bytes(scratch + 8, &[0; 8]);
            if !succeeded(program_call(memory, enumerator, FIRST_METHOD, &[u64::from(scratch + 8)])) || memory.read_u32(scratch + 8) == Some(0) {
                break;
            }
            let _ = memory.write_bytes(scratch, &[0; 8]);
            let got = program_call(memory, enumerator, SECOND_METHOD, &[u64::from(scratch)]);
            if !succeeded(got) {
                failed = Some(got.map_or(E_FAIL, u64::from));
                break;
            }
            let file = memory.read_ptr(scratch).unwrap_or(0);
            if file == 0 {
                continue;
            }
            if let Some(found) = file_of(ctx, memory, file, files.len(), &files) {
                // A file given twice is read once.
                let same = files.iter().any(|f| std::sync::Arc::ptr_eq(&f.1, &found.1) || (found.2 != Origin::Local && f.2 == found.2));
                if !same {
                    files.push(found);
                }
            }
            release(ctx, memory, file);
        }
        release(ctx, memory, enumerator);
        if let Some(error) = failed {
            return Err(error);
        }
        if trace() {
            eprintln!("[dwrite] custom collection of {} files: {:?}", files.len(), files.iter().map(|f| (&f.0, f.1.len())).collect::<Vec<_>>());
        }
        Ok(add_set(ctx, files))
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    result
}
