//! Tests of open elements (#687): reverted, not opened twice, their modes refused, and the times storages and file roots keep.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};
use super::test_helpers::*;

fn open_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> u64 {
    let at = named(m, NAME, name);
    assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK, "{name}");
    out(m)
}

/// Whether an open stream answers STG_E_REVERTED.
fn stream_reverted(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64) -> bool {
    match ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, 1, COUNT]) {
        S_OK => false,
        STG_E_REVERTED => true,
        other => panic!("{other:#x}"),
    }
}

fn storage_reverted(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64) -> bool {
    match ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]) {
        S_OK => false,
        STG_E_REVERTED => true,
        other => panic!("{other:#x}"),
    }
}

#[test]
fn what_is_open_on_an_element_destroyed_replaced_or_reverted_is_reverted() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, storage, "Gone", b"gone");
        put_stream(ctx, m, x64, storage, "Kept", b"kept");
        put_stream(ctx, m, x64, storage, "Other", b"other");
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        put_stream(ctx, m, x64, sub, "Deep", b"deep");
        let (gone, kept, renamed) = (open_stream(ctx, m, x64, storage, "Gone"), open_stream(ctx, m, x64, storage, "Kept"), open_stream(ctx, m, x64, storage, "Other"));
        let deep = open_stream(ctx, m, x64, sub, "Deep");
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
        let elements = out(m);
        // Destroyed: a stream open on it, a storage, what is open in
        // that storage and its enumerator.
        let at = named(m, NAME, "Gone");
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
        assert!(stream_reverted(ctx, m, x64, gone), "x64 {x64}");
        assert!(!stream_reverted(ctx, m, x64, kept), "another stream");
        let at = named(m, NAME, "sub");
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
        assert!(storage_reverted(ctx, m, x64, sub));
        assert!(stream_reverted(ctx, m, x64, deep));
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[elements, 1, STATS, COUNT]), STG_E_REVERTED);
        // (The enumerator holds the storage it goes over, #720.)
        for (name, object) in [("Stm_Release", gone), ("Stm_Release", deep), ("Sen_Release", elements), ("Stg_Release", sub)] {
            assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}: released as ever");
        }
        // Replaced by one made with STGM_CREATE (a stream or a storage).
        let at = named(m, NAME, "Kept");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
        let new_kept = out(m);
        assert!(stream_reverted(ctx, m, x64, kept));
        assert!(!stream_reverted(ctx, m, x64, new_kept), "the new one");
        let other = put_storage(ctx, m, x64, storage, "Other");
        assert!(stream_reverted(ctx, m, x64, renamed));
        let replaced = put_storage(ctx, m, x64, storage, "OTHER");
        assert!(storage_reverted(ctx, m, x64, other));
        assert!(!storage_reverted(ctx, m, x64, replaced));
        // Replaced by CopyTo into the storage it is in.
        let from = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, from, "Kept", b"copied");
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[from, 0, 0, 0, storage]), S_OK);
        assert!(stream_reverted(ctx, m, x64, new_kept));
        for (name, object) in [("Stm_Release", kept), ("Stm_Release", renamed), ("Stm_Release", new_kept), ("Stg_Release", other), ("Stg_Release", replaced)] {
            assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
        }

        // A transacted root's Revert: all that is open in it, not the
        // root nor its enumerator.
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
        let root = out(m);
        put_stream(ctx, m, x64, root, "Committed", b"c");
        let sub = put_storage(ctx, m, x64, root, "Sub");
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[root, 0]), S_OK);
        let committed = open_stream(ctx, m, x64, root, "Committed");
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[root, 0, 0, 0, OUT]), S_OK);
        let elements = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[root]), S_OK);
        assert!(stream_reverted(ctx, m, x64, committed));
        assert!(storage_reverted(ctx, m, x64, sub));
        assert!(!storage_reverted(ctx, m, x64, root));
        assert_eq!(enumerate(ctx, m, x64, elements).len(), 2, "the root's enumerator goes on");
        assert_eq!(get_stream(ctx, m, x64, root, "Committed"), Ok(b"c".to_vec()), "opened again after");
        for (name, object) in [("Stm_Release", committed), ("Stg_Release", sub), ("Sen_Release", elements), ("Stg_Release", root), ("Lkb_Release", lockbytes)] {
            assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
        }
    }
}

/// A storage's modification time, through its parent's enumerator.
fn mtime_of(ctx: &ApiContext, m: &mut Sparse, x64: bool, parent: u64, name: &str) -> u64 {
    assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[parent, 0, 0, 0, OUT]), S_OK);
    let enumerator = out(m);
    let found = enumerate(ctx, m, x64, enumerator).into_iter().find(|s| s.name.as_deref() == Some(name)).unwrap();
    assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
    found.mtime
}

#[test]
fn a_storages_modification_time_follows_its_elements() {
    const OLD: u64 = 0x01C0_0000_0000_0000;
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        let changes = |m: &mut Sparse, what: &str, change: &dyn Fn(&mut Sparse)| {
            assert_eq!(set_times(ctx, m, x64, storage, Some("Sub"), None, Some(OLD)), S_OK);
            let before = crate::win32::clock::now_filetime();
            change(m);
            let after = mtime_of(ctx, m, x64, storage, "Sub");
            assert!(after >= before, "x64 {x64}: {what}: {after:#x} < {before:#x}");
        };
        changes(m, "a stream made", &|m| put_stream(ctx, m, x64, sub, "Data", b"1"));
        let data = {
            let at = named(m, NAME, "Data");
            assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[sub, at, 0, 0x12, 0, OUT]), S_OK);
            out(m)
        };
        changes(m, "its stream written", &|m| assert_eq!(write(ctx, m, x64, data, b"more"), S_OK));
        changes(m, "its stream's size set", &|m| assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[data, 2]), S_OK));
        changes(m, "a storage made", &|m| {
            let inner = put_storage(ctx, m, x64, sub, "Inner");
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[inner]), 0);
        });
        changes(m, "an element renamed", &|m| {
            let (old, new) = (named(m, NAME, "Inner"), named(m, NAME2, "Inner2"));
            assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[sub, old, new]), S_OK);
        });
        changes(m, "an element destroyed", &|m| {
            let at = named(m, NAME, "Inner2");
            assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[sub, at]), S_OK);
        });
        changes(m, "an element moved in", &|m| {
            put_stream(ctx, m, x64, storage, "Loose", b"x");
            let (a, b) = (named(m, NAME, "Loose"), named(m, NAME2, "Loose"));
            assert_eq!(ole(ctx, m, x64, "Stg_MoveElementTo", &[storage, a, sub, b, 0]), S_OK);
        });
        changes(m, "an element moved out", &|m| {
            let (a, b) = (named(m, NAME, "Loose"), named(m, NAME2, "Back"));
            assert_eq!(ole(ctx, m, x64, "Stg_MoveElementTo", &[sub, a, storage, b, 0]), S_OK);
        });
        changes(m, "copied into", &|m| {
            let from = scratch(ctx, m, x64);
            put_stream(ctx, m, x64, from, "Copied", b"c");
            assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[from, 0, 0, 0, sub]), S_OK);
        });
        // What is no change to its elements leaves it.
        assert_eq!(set_times(ctx, m, x64, storage, Some("Sub"), None, Some(OLD)), S_OK);
        m.write_bytes(BUFFER as u32, &[1; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 1, 1]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[data]), 0);
        assert_eq!(get_stream(ctx, m, x64, sub, "Data").map(|d| d.len()), Ok(2));
        assert_eq!(mtime_of(ctx, m, x64, storage, "Sub"), OLD);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
    }
}

#[test]
fn a_root_storage_on_a_file_gives_the_files_own_times() {
    let drive = crate::win32::crt::TestDir::drive("storage-times").kept();
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let path = named(m, NAME2, "C:\\times.doc");
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
        let storage = out(m);
        put_stream(ctx, m, x64, storage, "Data", b"x");
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
        let metadata = std::fs::metadata(drive.join("times.doc")).unwrap();
        let (created, accessed, written) = crate::win32::kernel32::metadata_times(&metadata);
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
        let stat = read_stat(m, x64, STATS);
        // (Its access time: the file's as Stat finds it; macOS's APFS
        // moves it on as Stat reads the file.)
        assert_eq!((stat.ctime, stat.mtime), (created, written), "x64 {x64}");
        assert!(stat.atime >= accessed, "x64 {x64}");
        assert!(written > crate::win32::clock::now_filetime() - 36_000_000_000, "written now");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        let _ = std::fs::remove_file(drive.join("times.doc"));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&drive);
}

#[test]
fn set_element_times_on_a_file_root_sets_the_files_times() {
    // 1997-02-14, 2012-03-12 and 2012-02-28 (12 s on): about as OLEPIC sets them.
    const MADE: u64 = 0x01BC_1A8E_2C5D_E000;
    const READ: u64 = 0x01CD_0000_4000_0000;
    const CHANGED: u64 = 0x01CC_F5B0_6F0A_4800 + 123_456_700;
    let drive = crate::win32::crt::TestDir::drive("storage-set-times").kept();
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let file = drive.join("set.doc");
        let path = named(m, NAME2, "C:\\set.doc");
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
        let storage = out(m);
        put_stream(ctx, m, x64, storage, "Data", b"x");
        // SetElementTimes(NULL, &ctime, &atime, &mtime) on the root: the
        // file's own times, which Stat gives back.
        m.write_u64(TIMES as u32, MADE).unwrap();
        m.write_u64(TIMES as u32 + 8, READ).unwrap();
        m.write_u64(TIMES as u32 + 16, CHANGED).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, TIMES, TIMES + 8, TIMES + 16]), S_OK, "x64 {x64}");
        let host = || crate::win32::kernel32::metadata_times(&std::fs::metadata(&file).unwrap());
        let (_, accessed, written) = host();
        assert_eq!((accessed, written), (READ, CHANGED), "on the host");
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
        let stat = read_stat(m, x64, STATS);
        // (The creation time: as set where the host lets it be, the
        // file's anyway.)
        assert_eq!((stat.ctime, stat.atime, stat.mtime), host());
        #[cfg(target_os = "macos")]
        assert_eq!(stat.ctime, MADE);
        // Written again (Commit, the last Release): the times stay, as
        // NTFS keeps those set through its handle.
        put_stream(ctx, m, x64, storage, "More", b"more");
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);
        assert_eq!(host().2, CHANGED, "after Commit");
        // A NULL time is left as it is.
        m.write_u64(TIMES as u32, CHANGED + 10_000_000).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, 0, TIMES, 0]), S_OK);
        assert_eq!((host().1, host().2), (CHANGED + 10_000_000, CHANGED));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!((host().1, host().2), (CHANGED + 10_000_000, CHANGED), "after the last Release");
        // A sub-storage's times stay in the compound file; a root
        // opened only to read sets none.
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let storage = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, 0, 0, 0, TIMES]), STG_E_ACCESSDENIED);
        assert_eq!(get_stream(ctx, m, x64, storage, "More"), Ok(b"more".to_vec()));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(host().2, CHANGED);
        // In memory or on lock bytes: the root entry's, as before.
        let scratch = scratch(ctx, m, x64);
        assert_eq!(set_times(ctx, m, x64, scratch, None, Some(MADE), Some(CHANGED)), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[scratch, STATS, 1]), S_OK);
        let stat = read_stat(m, x64, STATS);
        assert_eq!((stat.ctime, stat.mtime), (MADE, CHANGED));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[scratch]), 0);
        let _ = std::fs::remove_file(&file);
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&drive);
}

#[test]
fn an_element_open_from_a_storage_is_not_opened_renamed_or_moved_again() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        let dest = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, storage, "Data", b"data");
        put_stream(ctx, m, x64, storage, "Taken", b"");
        let open = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, mode, 0, OUT])
        };
        let open_storage = |m: &mut Sparse, storage: u64, name: &str| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT])
        };
        let rename = |m: &mut Sparse, storage: u64, from: &str, to: &str| {
            let (a, b) = (named(m, NAME, from), named(m, NAME2, to));
            ole(ctx, m, x64, "Stg_RenameElement", &[storage, a, b])
        };
        let move_to = |m: &mut Sparse, from: u64, name: &str, to: u64, new: &str, flags: u64| {
            let (a, b) = (named(m, NAME, name), named(m, NAME2, new));
            ole(ctx, m, x64, "Stg_MoveElementTo", &[from, a, to, b, flags])
        };
        // A stream open: not opened again (to read or to write), not
        // renamed, not moved nor copied (ole32 opens it to copy it).
        let stream = open_stream(ctx, m, x64, storage, "Data");
        assert_eq!(open(m, storage, "data", STGM_READ_EXCL), STG_E_ACCESSDENIED, "x64 {x64}");
        assert_eq!(open(m, storage, "Data", 0x12), STG_E_ACCESSDENIED);
        assert_eq!(out(m), 0, "no stream given");
        assert_eq!(rename(m, storage, "Data", "Renamed"), STG_E_ACCESSDENIED);
        assert_eq!(rename(m, storage, "Data", "TAKEN"), STG_E_FILEALREADYEXISTS, "a name taken first");
        assert_eq!(rename(m, storage, "None", "Renamed"), STG_E_FILENOTFOUND);
        assert_eq!(move_to(m, storage, "Data", dest, "Moved", 0), STG_E_ACCESSDENIED);
        assert_eq!(move_to(m, storage, "Data", dest, "Copied", 1), STG_E_ACCESSDENIED);
        assert_eq!(enum_names(ctx, m, x64, dest), Vec::<String>::new());
        // Others are, and the storage's CopyTo copies the open one.
        assert_eq!(rename(m, storage, "Taken", "Other"), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[storage, 0, 0, 0, dest]), S_OK);
        assert_eq!(get_stream(ctx, m, x64, dest, "Data"), Ok(b"data".to_vec()));
        // A clone keeps it open; the last of them let go, it opens.
        assert_eq!(ole(ctx, m, x64, "Stm_Clone", &[stream, OUT]), S_OK);
        let clone = out(m);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(open(m, storage, "Data", STGM_READ_EXCL), STG_E_ACCESSDENIED, "the clone's");
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[clone]), 0);
        assert_eq!(get_stream(ctx, m, x64, storage, "Data"), Ok(b"data".to_vec()));
        assert_eq!(rename(m, storage, "Data", "Renamed"), S_OK);
        // One made with CreateStream is open too; destroyed or replaced
        // with STGM_CREATE it may be (#687), and opened after.
        let at = named(m, NAME, "Made");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
        let made = out(m);
        assert_eq!(open(m, storage, "Made", STGM_READ_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
        let again = out(m);
        assert_eq!(open(m, storage, "Made", STGM_READ_EXCL), STG_E_ACCESSDENIED, "the new one is open");
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), S_OK);
        put_stream(ctx, m, x64, storage, "Made", b"m");
        assert_eq!(get_stream(ctx, m, x64, storage, "Made"), Ok(b"m".to_vec()));
        for object in [made, again] {
            assert_eq!(ole(ctx, m, x64, "Stm_Release", &[object]), 0);
        }

        // A storage open: the same, and one opened through it too.
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        put_stream(ctx, m, x64, sub, "Deep", b"deep");
        let deep = open_stream(ctx, m, x64, sub, "Deep");
        assert_eq!(open_storage(m, storage, "SUB"), STG_E_ACCESSDENIED);
        assert_eq!(rename(m, storage, "Sub", "Renamed2"), STG_E_ACCESSDENIED);
        assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 0), STG_E_ACCESSDENIED);
        assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 1), STG_E_ACCESSDENIED);
        assert_eq!(open(m, sub, "Deep", STGM_READ_EXCL), STG_E_ACCESSDENIED);
        // (A stream is open only from the storage object it came
        // through: its own let go, opened through another it is not.)
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(open_storage(m, storage, "Sub"), S_OK);
        let sub = out(m);
        assert_eq!(get_stream(ctx, m, x64, sub, "Deep"), Ok(b"deep".to_vec()));
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[deep]), 0);
        // An enumerator of it keeps it open, as ole32's holds it.
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
        let elements = out(m);
        assert_eq!(ole(ctx, m, x64, "Sen_Clone", &[elements, OUT]), S_OK);
        let clone = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 2, "held by both");
        assert_eq!(open_storage(m, storage, "Sub"), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[elements]), 0);
        assert_eq!(enumerate(ctx, m, x64, clone).len(), 1, "Deep");
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[clone]), 0);
        assert_eq!(open_storage(m, storage, "Sub"), S_OK);
        let sub = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(move_to(m, storage, "Sub", dest, "Sub2", 0), S_OK);
        // A root's enumerator holds nothing: the root is let go.
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[dest, 0, 0, 0, OUT]), S_OK);
        let elements = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[dest]), 0);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[elements]), 0);

        // In a transacted root: the same.
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE | STGM_TRANSACTED, 0, OUT]), S_OK);
        let root = out(m);
        put_stream(ctx, m, x64, root, "T", b"t");
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[root, 0]), S_OK);
        let t = open_stream(ctx, m, x64, root, "T");
        assert_eq!(open(m, root, "T", STGM_READ_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(rename(m, root, "T", "U"), STG_E_ACCESSDENIED);
        // Reverted by the root's Revert: open no more.
        assert_eq!(ole(ctx, m, x64, "Stg_Revert", &[root]), S_OK);
        assert_eq!(get_stream(ctx, m, x64, root, "T"), Ok(b"t".to_vec()));
        assert_eq!(rename(m, root, "T", "U"), S_OK);
        for (name, object) in [("Stm_Release", t), ("Stg_Release", root), ("Lkb_Release", lockbytes), ("Stg_Release", storage)] {
            assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
        }
    }
}

const STG_E_INVALIDFLAG: u64 = 0x8003_00FF;
const STG_E_INVALIDFUNCTION: u64 = 0x8003_0001;
const STG_E_INVALIDPARAMETER: u64 = 0x8003_0057;
const READWRITE_EXCL: u64 = 0x12;
const WRITE_EXCL: u64 = 0x11;

#[test]
fn element_modes_are_refused_as_ole32_refuses_them() {
    // #737: what Wine's StorageBaseImpl_OpenStream, OpenStorage,
    // CreateStream and CreateStorage answer, whose tests (storage32's
    // test_storage_stream, test_open_storage, test_access) Windows
    // passes. OLEPIC checks them on MODES.DOC.
    let drive = crate::win32::crt::TestDir::drive("storage-modes").kept();
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let path = named(m, NAME2, "C:\\modes.doc");
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
        let doc = out(m);
        put_stream(ctx, m, x64, doc, "Data", b"data");
        let sub = put_storage(ctx, m, x64, doc, "Sub");
        put_stream(ctx, m, x64, sub, "Leaf", b"leaf");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        let create = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, mode, 0, 0, OUT])
        };
        let open = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, mode, 0, OUT])
        };
        let open_storage = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, mode, 0, 0, OUT])
        };
        let create_storage = |m: &mut Sparse, storage: u64, name: &str, mode: u64| {
            let at = named(m, NAME, name);
            ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, mode, 0, 0, OUT])
        };
        // A stream: STGM_SHARE_EXCLUSIVE or STG_E_INVALIDFLAG; deleted
        // on release or transacted, STG_E_INVALIDFUNCTION.
        for mode in [0x2, 0x0, 0x1, 0x42, 0x40] {
            assert_eq!(create(m, doc, "New", mode), STG_E_INVALIDFLAG, "x64 {x64}: CreateStream {mode:#x}");
        }
        assert_eq!(open(m, doc, "Data", 0x20), STG_E_INVALIDFLAG, "deny write");
        assert_eq!(open(m, doc, "Data", 0x10 | 0x1_0000), STG_E_INVALIDFUNCTION, "transacted");
        assert_eq!(open(m, doc, "Data", 0x10 | 0x400_0000), STG_E_INVALIDFUNCTION, "deleted on release");
        assert_eq!(create(m, doc, "New", READWRITE_EXCL | 0x1_0000), STG_E_INVALIDFUNCTION);
        assert_eq!(create(m, doc, "New", 0x8000_0012), STG_E_INVALIDFLAG, "a flag ole32 does not know");
        assert_eq!(create(m, doc, "New", 0x3012), STG_E_INVALIDFLAG, "two create modes");
        // Reserved arguments of CreateStream: STG_E_INVALIDPARAMETER.
        let at = named(m, NAME, "New");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[doc, at, READWRITE_EXCL, 1, 0, OUT]), STG_E_INVALIDPARAMETER);
        assert_eq!(out(m), 0, "no stream given");
        // A storage opened: STGM_SHARE_EXCLUSIVE, no priority, not
        // deleted on release, or STG_E_INVALIDFUNCTION; one made
        // deleted on release: STG_E_INVALIDFLAG; an SNB: none.
        assert_eq!(open_storage(m, doc, "Sub", 0x20), STG_E_INVALIDFUNCTION);
        assert_eq!(open_storage(m, doc, "Sub", 0x10 | 0x4_0000), STG_E_INVALIDFUNCTION);
        assert_eq!(open_storage(m, doc, "Sub", 0x10 | 0x400_0000), STG_E_INVALIDFUNCTION);
        assert_eq!(open_storage(m, doc, "Sub", 0x3), STG_E_INVALIDFLAG, "no access mode 3");
        assert_eq!(create_storage(m, doc, "Other", READWRITE_EXCL | 0x400_0000), STG_E_INVALIDFLAG);
        let at = named(m, NAME, "Sub");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[doc, at, 0, STGM_READ_EXCL, 0x1234, 0, OUT]), STG_E_INVALIDPARAMETER);
        // (A storage made needs no STGM_SHARE_EXCLUSIVE, as in Wine.)
        assert_eq!(create_storage(m, doc, "Shared", 0x22), S_OK);
        let made = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[made]), 0);

        // A sub-storage opened to read, its root not transacted: no
        // element wider, nothing made in it.
        assert_eq!(open_storage(m, doc, "Sub", STGM_READ_EXCL), S_OK);
        let reading = out(m);
        assert_eq!(open(m, reading, "Leaf", READWRITE_EXCL), STG_E_INVALIDFLAG);
        assert_eq!(open(m, reading, "None", READWRITE_EXCL), STG_E_INVALIDFLAG, "before it looks");
        assert_eq!(get_stream(ctx, m, x64, reading, "Leaf"), Ok(b"leaf".to_vec()));
        assert_eq!(create(m, reading, "New", STGM_READ_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(create_storage(m, reading, "New", STGM_READ_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(create_storage(m, reading, "Leaf", STGM_READ_EXCL | 0x1000), STG_E_FILEALREADYEXISTS, "a name taken");
        assert_eq!(open_storage(m, reading, "None", READWRITE_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[reading]), 0);
        // Opened to write only: nothing to read and write from it.
        assert_eq!(open_storage(m, doc, "Sub", WRITE_EXCL), S_OK);
        let writing = out(m);
        assert_eq!(create(m, writing, "New", READWRITE_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(create_storage(m, writing, "New", READWRITE_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(open_storage(m, writing, "None", READWRITE_EXCL), STG_E_ACCESSDENIED);
        assert_eq!(create(m, writing, "Written", WRITE_EXCL | 0x1000), S_OK);
        let made = out(m);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[writing]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);

        // Transacted and opened to read: its elements may ask for more.
        let path = named(m, NAME2, "C:\\modes.doc");
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, 0x1_0000, 0, 0, OUT]), S_OK, "read, deny none, transacted");
        let transacted = out(m);
        assert_eq!(open(m, transacted, "Data", READWRITE_EXCL), S_OK);
        let made = out(m);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
        assert_eq!(open(m, transacted, "None", READWRITE_EXCL), STG_E_FILENOTFOUND);
        assert_eq!(open_storage(m, transacted, "Sub", READWRITE_EXCL), S_OK);
        let sub = out(m);
        // (Its sub-storage, not transacted itself, keeps to its own.)
        assert_eq!(create(m, sub, "Wider", READWRITE_EXCL), S_OK);
        let made = out(m);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[made]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[transacted]), 0);
        let _ = std::fs::remove_file(drive.join("modes.doc"));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

#[test]
fn a_sub_storages_last_release_reverts_what_was_opened_through_it() {
    // #736: as Wine's test_parent_free finds Windows does
    // (StorageInternalImpl_Destroy -> StorageBaseImpl_DeleteAll): its
    // streams, the storages made or opened in it and what was opened
    // through those, and the enumerators over them, answer
    // STG_E_REVERTED. OLEPIC checks it on PARENT.DOC.
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let root = scratch(ctx, m, x64);
        let parent = put_storage(ctx, m, x64, root, "Parent");
        let at = named(m, NAME, "Leaf");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[parent, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK);
        let leaf = out(m);
        assert_eq!(write(ctx, m, x64, leaf, b"kept"), S_OK);
        let child = put_storage(ctx, m, x64, parent, "Child");
        put_stream(ctx, m, x64, child, "Deep", b"deep");
        let deep = open_stream(ctx, m, x64, child, "Deep");
        let grandchild = put_storage(ctx, m, x64, child, "Grandchild");
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[child, 0, 0, 0, OUT]), S_OK);
        let elements = out(m);
        // Another storage in the root and its stream: not through it.
        let other = put_storage(ctx, m, x64, root, "Other");
        put_stream(ctx, m, x64, other, "Own", b"own");
        let own = open_stream(ctx, m, x64, other, "Own");

        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[parent]), 0, "x64 {x64}");
        assert_eq!(write(ctx, m, x64, leaf, b"x"), STG_E_REVERTED);
        assert!(storage_reverted(ctx, m, x64, child));
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[child, 1, 1]), STG_E_REVERTED);
        assert!(stream_reverted(ctx, m, x64, deep));
        assert!(storage_reverted(ctx, m, x64, grandchild), "a grandchild");
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[elements, 1, STATS, COUNT]), STG_E_REVERTED, "its enumerator");
        assert!(!stream_reverted(ctx, m, x64, own));
        assert!(!storage_reverted(ctx, m, x64, other));
        assert!(!storage_reverted(ctx, m, x64, root));
        // Each still counts its references down; the elements are
        // there, as written, and open again.
        for (name, object) in [("Stm_Release", leaf), ("Stm_Release", deep), ("Stg_Release", grandchild), ("Sen_Release", elements), ("Stg_Release", child)] {
            assert_eq!(ole(ctx, m, x64, name, &[object]), 0, "{name}");
        }
        let at = named(m, NAME, "Parent");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[root, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let parent = out(m);
        assert_eq!(get_stream(ctx, m, x64, parent, "Leaf"), Ok(b"kept".to_vec()));
        let at = named(m, NAME, "Child");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[parent, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let child = out(m);
        assert_eq!(get_stream(ctx, m, x64, child, "Deep"), Ok(b"deep".to_vec()));
        for storage in [child, parent] {
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        }
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[own]), 0);
        for storage in [other, root] {
            assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        }
    }
}

#[test]
fn stg_set_times_sets_a_compound_files_own_times() {
    // #738: as ole32's StgSetTimes, StgOpenStorage(READWRITE) and the
    // root's SetElementTimes(NULL); OLEPIC sets OPEN.DOC's.
    const WRITTEN: u64 = 0x01C2_FB39_9702_1940; // 2003-04-05 06:07:08.5
    const READ: u64 = 0x01DD_78D7_7871_AB40; // 2026-11-20 10:11:12.5
    let drive = crate::win32::crt::TestDir::drive("stg-set-times").kept();
    std::fs::write(drive.join("plain.txt"), b"no compound file").unwrap();
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let path = named(m, NAME2, "C:\\stg.doc");
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[path, STGM_RW_CREATE, 0, OUT]), S_OK);
        let doc = out(m);
        put_stream(ctx, m, x64, doc, "Data", b"data");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);
        m.write_u64(TIMES as u32, READ).unwrap();
        m.write_u64(TIMES as u32 + 8, WRITTEN).unwrap();
        assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[path, 0, TIMES, TIMES + 8]), S_OK, "x64 {x64}");
        let host = || crate::win32::kernel32::metadata_times(&std::fs::metadata(drive.join("stg.doc")).unwrap());
        assert_eq!(host().2, WRITTEN);
        // Still the document, which Stat dates as the file.
        assert_eq!(ole(ctx, m, x64, "StgOpenStorage", &[path, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let doc = out(m);
        assert_eq!(get_stream(ctx, m, x64, doc, "Data"), Ok(b"data".to_vec()));
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[doc, STATS, 1]), S_OK);
        assert_eq!(read_stat(m, x64, STATS).mtime, WRITTEN);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[doc]), 0);
        // Not a compound file, none: as StgOpenStorage answers.
        let plain = named(m, NAME, "C:\\plain.txt");
        assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[plain, 0, 0, TIMES + 8]), STG_E_FILEALREADYEXISTS);
        let none = named(m, NAME, "C:\\none.doc");
        assert_eq!(ole(ctx, m, x64, "StgSetTimes", &[none, 0, 0, TIMES + 8]), STG_E_FILENOTFOUND);
        let _ = std::fs::remove_file(drive.join("stg.doc"));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}
