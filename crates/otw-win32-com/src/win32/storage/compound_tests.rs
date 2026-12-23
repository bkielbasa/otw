//! Tests of storages on lock bytes and files being compound files (#674).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use super::test_helpers::*;

// ── #674: storages on lock bytes and files are compound files ──

#[test]
fn a_storage_on_lock_bytes_writes_a_compound_file_into_them() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK, "x64 {x64}");
        let storage = out(m);
        // Made at once: an empty compound file in the block.
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
        assert_eq!(listing(block(ctx, m, x64, handle)), [("".to_string(), [0; 16], Vec::new())]);
        assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), S_OK);

        put_stream(ctx, m, x64, storage, "Contents", b"hello, document");
        m.write_bytes(BUFFER as u32, &[7; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[storage, BUFFER]), S_OK);
        let at = named(m, NAME, "Sub");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
        let sub = out(m);
        put_stream(ctx, m, x64, sub, "Big", &large());
        put_stream(ctx, m, x64, sub, "\u{1}Ole", b"");
        m.write_bytes(BUFFER as u32, &[9; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "WriteClassStg", &[sub, BUFFER]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[sub, 0]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);

        // The block is the document: its streams and storages read by
        // a compound-file reader of its own, the same handle.
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), handle);
        let bytes = block(ctx, m, x64, handle);
        assert_eq!(bytes.len() % 512, 0);
        assert_eq!(
            listing(bytes),
            [
                ("".to_string(), [7; 16], Vec::new()),
                ("/Sub".to_string(), [9; 16], Vec::new()),
                ("/Sub/Big".to_string(), [0; 16], large()),
                ("/Sub/\u{1}Ole".to_string(), [0; 16], Vec::new()),
                ("/Contents".to_string(), [0; 16], b"hello, document".to_vec()),
            ]
        );
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "fDeleteOnRelease: freed with the last");
    }
}

#[test]
fn a_storage_opens_the_compound_file_a_program_puts_in_an_hglobal() {
    use crate::win32::cfb::{build_tree, Node};
    let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
    let file = build_tree(
        &[Node::Stream(units("Top"), b"top bytes".to_vec()), Node::Storage(units("Inner"), crate::win32::cfb::Meta::class([5; 16]), vec![Node::Stream(units("Deep"), large())])],
        [3; 16],
    );
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        // From the clipboard or a file: the program's block.
        let handle = k32(ctx, m, x64, "GlobalAlloc", &[0x2, file.len() as u64]);
        let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
        m.write_bytes(data as u32, &file).unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[handle, 0, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), S_OK);
        assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK, "x64 {x64}");
        let storage = out(m);
        assert_eq!(get_stream(ctx, m, x64, storage, "Top"), Ok(b"top bytes".to_vec()));
        // A read short of what was asked (the stream's end): S_OK, as
        // a compound file's streams answer; 0 bytes after.
        let at = named(m, NAME, "Top");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK);
        let stream = out(m);
        assert_eq!(read(ctx, m, x64, stream, 100), (S_OK, b"top bytes".to_vec()));
        assert_eq!(read(ctx, m, x64, stream, 100), (S_OK, Vec::new()));
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(get_stream(ctx, m, x64, storage, "None"), Err(0x8003_0002));
        m.write_bytes(BUFFER as u32, &[0; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[storage, BUFFER]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [3; 16]);
        let at = named(m, NAME2, "Inner");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let inner = out(m);
        assert_eq!(get_stream(ctx, m, x64, inner, "Deep"), Ok(large()));
        assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[inner, BUFFER]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [5; 16]);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[inner]), 0);
        // Opened to read: the program's bytes as they were.
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(block(ctx, m, x64, handle), file);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);

        // What is not a compound file.
        let other = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 600]);
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[other, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgIsStorageILockBytes", &[lockbytes]), 1);
        m.write_ptr(OUT as u32, 0x55).unwrap();
        assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0050);
        assert_eq!(out(m), 0);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
    }
}

#[test]
fn storages_count_their_references_and_write_themselves_as_they_go() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK);
        let storage = out(m);
        // The storage holds the lock bytes.
        assert_eq!(ole(ctx, m, x64, "Lkb_AddRef", &[lockbytes]), 3, "x64 {x64}: the program's, the storage's, this");
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 2);
        // AddRef, QueryInterface and Release count.
        assert_eq!(ole(ctx, m, x64, "Stg_AddRef", &[storage]), 2);
        assert_eq!(ole(ctx, m, x64, "Stg_QueryInterface", &[storage, BUFFER, OUT]), S_OK);
        assert_eq!(out(m), storage);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 2);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 1);
        // Direct mode: no Commit, the last Release writes it.
        put_stream(ctx, m, x64, storage, "Direct", b"no commit");
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert!(ctx.shared.borrow().ext.find::<super::StorageState>().unwrap().storages.is_empty(), "gone");
        assert_eq!(listing(block(ctx, m, x64, handle)).last().unwrap().2, b"no commit");
        // The storage let the lock bytes go: the program's Release is
        // the last, and frees the block (fDeleteOnRelease).
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "freed");

        // Transacted: the lock bytes change on Commit only; Revert
        // goes back to what they hold.
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 0, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
        let storage = out(m);
        put_stream(ctx, m, x64, storage, "Kept", b"1");
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
        put_stream(ctx, m, x64, storage, "Dropped", b"2");
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
        let names = |bytes| listing(bytes).into_iter().map(|(name, _, _)| name).collect::<Vec<_>>();
        assert_eq!(names(block(ctx, m, x64, handle)), ["", "/Kept"]);
        assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[storage]), S_OK);
        assert_eq!(get_stream(ctx, m, x64, storage, "Dropped"), Err(0x8003_0002));
        assert_eq!(get_stream(ctx, m, x64, storage, "Kept"), Ok(b"1".to_vec()));
        put_stream(ctx, m, x64, storage, "Dropped", b"2");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(names(block(ctx, m, x64, handle)), ["", "/Kept"], "released without Commit");
        // Opened again: what was committed.
        assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, 0x12, 0, 0, OUT]), S_OK);
        let storage = out(m);
        assert_eq!(get_stream(ctx, m, x64, storage, "Kept"), Ok(b"1".to_vec()));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        assert_eq!(k32(ctx, m, x64, "GlobalFree", &[handle]), 0, "not fDeleteOnRelease: the program's");
    }
}

#[test]
fn a_storage_on_a_file_is_a_compound_file_on_disk() {
    let drive = crate::win32::crt::TestDir::drive("storage").kept();
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let path = named(m, NAME2, "C:\\report.doc");
        assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[path]), 0x8003_0002, "x64 {x64}: no file yet");
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
        let storage = out(m);
        assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[path]), S_OK, "written at once");
        put_stream(ctx, m, x64, storage, "WordDocument", &large());
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        let on_disk = std::fs::read(drive.join("report.doc")).unwrap();
        assert_eq!(listing(on_disk)[1], ("/WordDocument".to_string(), [0; 16], large()));
        // Without STGM_CREATE a file that is there is not replaced.
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, 0x12, 0, OUT]), 0x8003_0050);
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let storage = out(m);
        assert_eq!(get_stream(ctx, m, x64, storage, "WordDocument"), Ok(large()));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        std::fs::write(drive.join("plain.txt"), b"not a storage").unwrap();
        let plain = named(m, NAME2, "C:\\plain.txt");
        assert_eq!(ole(ctx, m, x64, "StgIsStorageFile", &[plain]), 1);
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[plain, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0050);
        let none = named(m, NAME2, "C:\\none.doc");
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[none, 0, STGM_READ_EXCL, 0, 0, OUT]), 0x8003_0002);
        let _ = std::fs::remove_file(drive.join("report.doc"));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&drive);
}

// ── #1624: OLE's class and CompObj functions on OTW's own storages ──

#[test]
fn the_class_and_user_type_functions_reach_otws_storages_and_streams() {
    // ReadClassStg and the others are `nt6::olestg`'s, through the
    // storage's and the stream's own methods; OTW's are served by the
    // leaf directly (their vtables need no program's processor).
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        m.write_bytes(BUFFER as u32, &[5; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "WriteClassStg", &[storage, BUFFER]), S_OK, "x64 {x64}");
        assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[storage, BUFFER + 0x20]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32 + 0x20, 16).unwrap(), [5; 16]);
        // No CompObj stream yet: STG_E_FILENOTFOUND; written, read back.
        assert_eq!(ole(ctx, m, x64, "ReadFmtUserTypeStg", &[storage, COUNT, OUT]), STG_E_FILENOTFOUND);
        let user = named(m, NAME, "Doc");
        assert_eq!(ole(ctx, m, x64, "WriteFmtUserTypeStg", &[storage, 1, user]), S_OK);
        assert!(get_stream(ctx, m, x64, storage, "\u{1}CompObj").is_ok_and(|bytes| bytes.len() > 28));
        m.write_bytes(COUNT as u32, &[0xEE; 4]).unwrap();
        assert_eq!(ole(ctx, m, x64, "ReadFmtUserTypeStg", &[storage, COUNT, OUT]), S_OK);
        // (A CLIPFORMAT: two bytes, the ones after it as they were.)
        assert_eq!(m.read_bytes(COUNT as u32, 4).unwrap(), [1, 0, 0xEE, 0xEE]);
        let text = out(m);
        assert_eq!(crate::win32::nt6::testing::read_wide(m, text as u32), "Doc");
        // A stream of OTW's: the class where the stream is.
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, OUT]), S_OK);
        let stream = out(m);
        assert_eq!(ole(ctx, m, x64, "ReadClassStm", &[stream, BUFFER + 0x20]), 0x8003_001E);
        // (`get_stream` read into BUFFER.)
        m.write_bytes(BUFFER as u32, &[5; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "WriteClassStm", &[stream, BUFFER]), S_OK);
        seek(ctx, m, x64, stream, 0, 0);
        m.write_bytes(BUFFER as u32 + 0x20, &[0; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "ReadClassStm", &[stream, BUFFER + 0x20]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32 + 0x20, 16).unwrap(), [5; 16]);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
    }
}
