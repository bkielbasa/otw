//! Tests of a storage's elements (#684): enumeration, names, state bits, times, reverted storages, MoveElementTo and CopyTo.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemory;
use super::test_helpers::*;

// ── #684: enumeration, names as Windows compares them, state bits
// and times kept, reverted storages, MoveElementTo, CopyTo ──

#[test]
fn enum_elements_gives_each_element_in_windows_order() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, storage, "Zeta", &large());
        put_stream(ctx, m, x64, storage, "ab", b"abc");
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        put_stream(ctx, m, x64, sub, "inner", b"1");
        m.write_bytes(BUFFER as u32, &[7; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0xF0F0, 0xFF00]), S_OK);
        assert_eq!(set_times(ctx, m, x64, storage, Some("sub"), Some(111), Some(222)), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);

        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK, "x64 {x64}");
        let enumerator = out(m);
        let all = enumerate(ctx, m, x64, enumerator);
        // By length, then upper case: as Windows keeps and gives them.
        let stream = |name: &str, size: u64| super::Stat { name: Some(name.into()), kind: 2, size, ..super::Stat::default() };
        let sub = super::Stat { name: Some("Sub".into()), kind: 1, mtime: 222, ctime: 111, clsid: [7; 16], state_bits: 0xF000, ..super::Stat::default() };
        assert_eq!(all, [stream("ab", 3), sub.clone(), stream("Zeta", 5000)]);

        // Next of more than are left: those, S_FALSE, the count.
        assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 5, STATS, COUNT]), S_FALSE);
        assert_eq!(m.read_u32(COUNT as u32), Some(3));
        assert_eq!(read_stat(m, x64, STATS + stride(x64)), sub);
        assert_eq!(read_stat(m, x64, STATS + 2 * stride(x64)).name.as_deref(), Some("Zeta"));
        // No count to give back is for one at a time only.
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 2, STATS, 0]), E_INVALIDARG);
        assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, 0]), S_OK);
        // Skip; a clone goes on from where it was made, on its own.
        assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 1]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Sen_Clone", &[enumerator, OUT]), S_OK);
        let clone = out(m);
        assert_eq!(enumerate(ctx, m, x64, clone).len(), 1, "Zeta");
        assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 5]), S_FALSE);
        assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[clone]), S_OK);
        assert_eq!(enumerate(ctx, m, x64, clone).len(), 3);
        // Elements made while it goes are found where they sort.
        assert_eq!(ole(ctx, m, x64, "Sen_Reset", &[enumerator]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Sen_Skip", &[enumerator, 1]), S_OK);
        put_stream(ctx, m, x64, storage, "a", b"");
        put_stream(ctx, m, x64, storage, "Yes", b"");
        let rest: Vec<_> = enumerate(ctx, m, x64, enumerator).into_iter().map(|s| s.name.unwrap()).collect();
        assert_eq!(rest, ["Sub", "Yes", "Zeta"]);
        assert_eq!(ole(ctx, m, x64, "Sen_QueryInterface", &[enumerator, BUFFER, OUT]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 1);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[clone]), 0);
        assert!(ctx.shared.borrow().ext.get::<super::StorageState>().enums.is_empty(), "gone");
        let empty = scratch(ctx, m, x64);
        assert_eq!(enum_names(ctx, m, x64, empty), Vec::<String>::new(), "an empty storage");
    }
}

#[test]
fn element_names_are_found_as_windows_compares_them() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, storage, "Contents", b"doc");
        assert_eq!(get_stream(ctx, m, x64, storage, "CONTENTS"), Ok(b"doc".to_vec()), "x64 {x64}");
        assert_eq!(get_stream(ctx, m, x64, storage, "contents"), Ok(b"doc".to_vec()));
        // One element of the name: "contents" is "Contents".
        let at = named(m, NAME, "contents");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, 0x12, 0, 0, OUT]), STG_E_FILEALREADYEXISTS);
        assert_eq!(out(m), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, 0x12, 0, 0, OUT]), STG_E_FILEALREADYEXISTS);
        // With STGM_CREATE a storage takes the stream's place.
        let sub = put_storage(ctx, m, x64, storage, "CONTENTS");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(enum_names(ctx, m, x64, storage), ["CONTENTS"]);
        assert_eq!(get_stream(ctx, m, x64, storage, "Contents"), Err(STG_E_FILENOTFOUND), "a storage is not a stream");
        let at = named(m, NAME2, "contents");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[storage, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let sub = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 0]), S_OK);
        assert_eq!(read_stat(m, x64, STATS).name.as_deref(), Some("CONTENTS"), "its name as made");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        // Destroy and rename find names in any case; a new name may not
        // be taken in any case.
        put_stream(ctx, m, x64, storage, "Other", b"");
        let (old, new) = (named(m, NAME, "other"), named(m, NAME2, "Contents"));
        assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), STG_E_FILEALREADYEXISTS);
        let new = named(m, NAME2, "Renamed");
        assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, old, new]), STG_E_FILENOTFOUND);
        assert_eq!(enum_names(ctx, m, x64, storage), ["Renamed", "CONTENTS"]);
        let gone = named(m, NAME, "contents");
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, gone]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, gone]), STG_E_FILENOTFOUND);
        // Names Windows refuses: over 31 characters, or with ! : / \.
        for bad in ["a".repeat(32).as_str(), "a!b", "a:b", "a/b", "a\\b", ""] {
            let at = named(m, NAME, bad);
            assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), STG_E_INVALIDNAME, "{bad:?}");
        }
        put_stream(ctx, m, x64, storage, &"b".repeat(31), b"");
    }
}

#[test]
fn state_bits_and_times_are_kept_in_the_compound_file() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfileOnILockBytes", &[lockbytes, STGM_RW_CREATE, 0, OUT]), S_OK);
        let storage = out(m);
        let before = crate::win32::clock::now_filetime();
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        // A storage made is stamped now.
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 1]), S_OK);
        let made = read_stat(m, x64, STATS);
        assert!(made.ctime >= before && made.ctime == made.mtime, "x64 {x64}: {made:?}");
        assert_eq!((made.name, made.kind, made.mode), (None, 1, STGM_RW_CREATE as u32), "STATFLAG_NONAME; the mode it was made with");
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0x1234_5678, u32::MAX as u64]), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0, 0xF]), S_OK);
        // A NULL name: this storage; a NULL time stays as it was.
        assert_eq!(set_times(ctx, m, x64, sub, None, Some(0x01D0_1111_2222_3333), None), S_OK);
        assert_eq!(set_times(ctx, m, x64, storage, Some("SUB"), None, Some(0x01D0_4444_5555_6666)), S_OK);
        assert_eq!(set_times(ctx, m, x64, storage, Some("None"), Some(1), Some(1)), STG_E_FILENOTFOUND);
        put_stream(ctx, m, x64, storage, "Stream", b"x");
        assert_eq!(set_times(ctx, m, x64, storage, Some("Stream"), Some(1), Some(1)), S_OK, "a stream keeps none");
        assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[storage, 0xA5, 0xFF]), S_OK);
        assert_eq!(set_times(ctx, m, x64, storage, None, None, Some(0x01D0_7777_8888_9999)), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[storage, 0]), S_OK);

        // In the directory entries, read by a compound-file reader.
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
        let file = crate::win32::cfb::Cfb::parse(block(ctx, m, x64, handle)).unwrap();
        let root = file.entries[0].meta();
        assert_eq!((root.state_bits, root.ctime, root.mtime), (0xA5, 0, 0x01D0_7777_8888_9999));
        let index = file.children(0).into_iter().find(|&i| file.entries[i].kind == crate::win32::cfb::STORAGE).unwrap();
        let entry = file.entries[index].meta();
        assert_eq!((entry.state_bits, entry.ctime, entry.mtime), (0x1234_5670, 0x01D0_1111_2222_3333, 0x01D0_4444_5555_6666));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);

        // Opened again: Stat and EnumElements give them back.
        assert_eq!(ole(ctx, m, x64, "StgOpenStorageOnILockBytes", &[lockbytes, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let storage = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[storage, STATS, 1]), S_OK);
        let stat = read_stat(m, x64, STATS);
        assert_eq!((stat.state_bits, stat.mtime, stat.mode), (0xA5, 0x01D0_7777_8888_9999, STGM_READ_EXCL as u32));
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK);
        let enumerator = out(m);
        let all = enumerate(ctx, m, x64, enumerator);
        assert_eq!((all[0].name.as_deref(), all[0].state_bits, all[0].ctime, all[0].mtime), (Some("Sub"), 0x1234_5670, 0x01D0_1111_2222_3333, 0x01D0_4444_5555_6666));
        assert_eq!((all[1].name.as_deref(), all[1].ctime, all[1].mtime, all[1].size), (Some("Stream"), 0, 0, 1));
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
        // Opened to read: nothing to destroy, rename or make.
        let at = named(m, NAME, "Stream");
        assert_eq!(ole(ctx, m, x64, "Stg_DestroyElement", &[storage, at]), STG_E_ACCESSDENIED);
        let new = named(m, NAME2, "New");
        assert_eq!(ole(ctx, m, x64, "Stg_RenameElement", &[storage, at, new]), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, new, STGM_RW_CREATE, 0, 0, OUT]), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
    }
}

#[test]
fn what_is_open_in_a_released_root_storage_is_reverted() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let storage = scratch(ctx, m, x64);
        let sub = put_storage(ctx, m, x64, storage, "Sub");
        put_stream(ctx, m, x64, sub, "Inner", b"inner");
        let at = named(m, NAME, "Inner");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStream", &[sub, at, 0, STGM_READ_EXCL, 0, OUT]), S_OK);
        let stream = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[sub, 0, 0, 0, OUT]), S_OK);
        let enumerator = out(m);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[storage]), 0);
        // The root went: its storage, stream and enumerator are reverted.
        assert_eq!(ole(ctx, m, x64, "Stg_Stat", &[sub, STATS, 1]), STG_E_REVERTED, "x64 {x64}");
        assert_eq!(get_stream(ctx, m, x64, sub, "Inner"), Err(STG_E_REVERTED));
        let at = named(m, NAME, "New");
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[sub, at, STGM_RW_CREATE, 0, 0, OUT]), STG_E_REVERTED);
        assert_eq!(ole(ctx, m, x64, "Stg_Commit", &[sub, 0]), STG_E_REVERTED);
        assert_eq!(ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, 5, COUNT]), STG_E_REVERTED);
        assert_eq!(ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, COUNT]), STG_E_REVERTED);
        // Counting still works, and their last Release (the
        // enumerator holds the storage it goes over, #720).
        assert_eq!(ole(ctx, m, x64, "Stg_AddRef", &[sub]), 3);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 2);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 1);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
        assert!(ctx.shared.borrow().ext.get::<super::StorageState>().storages.is_empty(), "the storage let go with it");
        // A stream on an HGLOBAL is in no storage: never reverted.
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, OUT]), S_OK);
        let free = out(m);
        assert_eq!(write(ctx, m, x64, free, b"ok"), S_OK);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[free]), 0);
    }
}

#[test]
fn move_element_to_moves_or_copies_a_stream_or_a_storage() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let source = scratch(ctx, m, x64);
        let dest = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, source, "Data", &large());
        let sub = put_storage(ctx, m, x64, source, "Folder");
        put_stream(ctx, m, x64, sub, "Leaf", b"leaf");
        m.write_bytes(BUFFER as u32, &[4; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
        let move_to = |m: &mut Sparse, from: u64, name: &str, to: u64, new: &str, flags: u64| {
            let (a, b) = (named(m, NAME, name), named(m, NAME2, new));
            ole(ctx, m, x64, "Stg_MoveElementTo", &[from, a, to, b, flags])
        };
        // A stream moved, renamed on the way: gone from the source.
        assert_eq!(move_to(m, source, "data", dest, "Moved", 0), S_OK, "x64 {x64}");
        assert_eq!(get_stream(ctx, m, x64, dest, "Moved"), Ok(large()));
        assert_eq!(get_stream(ctx, m, x64, source, "Data"), Err(STG_E_FILENOTFOUND));
        // Open from the source: neither moved nor copied (#720).
        assert_eq!(move_to(m, source, "Folder", dest, "Copy", 1), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        // A storage copied: its CLSID and streams, the source kept.
        assert_eq!(move_to(m, source, "Folder", dest, "Copy", 1), S_OK);
        let at = named(m, NAME2, "Folder");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[source, at, 0, STGM_RW_CREATE & !0x1000, 0, 0, OUT]), S_OK);
        let sub = out(m);
        let at = named(m, NAME2, "Copy");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[dest, at, 0, STGM_RW_CREATE & !0x1000, 0, 0, OUT]), S_OK);
        let copy = out(m);
        assert_eq!(get_stream(ctx, m, x64, copy, "Leaf"), Ok(b"leaf".to_vec()));
        assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[copy, BUFFER]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [4; 16]);
        // A copy of its own: the source's stream unchanged by it.
        put_stream(ctx, m, x64, copy, "Leaf", b"changed");
        assert_eq!(get_stream(ctx, m, x64, sub, "Leaf"), Ok(b"leaf".to_vec()));
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[copy]), 0);
        // Moved onto a name taken: STG_E_FILEALREADYEXISTS; copied, it
        // takes the place.
        put_stream(ctx, m, x64, source, "Data", b"new");
        assert_eq!(move_to(m, source, "Data", dest, "moved", 0), STG_E_FILEALREADYEXISTS);
        assert_eq!(move_to(m, source, "Data", dest, "moved", 1), S_OK);
        assert_eq!(get_stream(ctx, m, x64, dest, "Moved"), Ok(b"new".to_vec()));
        // In one storage: as a rename; onto itself or into itself not.
        assert_eq!(move_to(m, source, "Data", source, "Data2", 0), S_OK);
        assert_eq!(enum_names(ctx, m, x64, source), ["Data2", "Folder"]);
        assert_eq!(move_to(m, source, "Data2", source, "DATA2", 0), STG_E_ACCESSDENIED);
        assert_eq!(move_to(m, source, "Folder", sub, "Inside", 0), STG_E_ACCESSDENIED);
        assert_eq!(move_to(m, source, "None", dest, "X", 0), STG_E_FILENOTFOUND);
        assert_eq!(move_to(m, source, "Data2", dest, "X", 2), 0x8003_00FF, "STGMOVE_SHALLOWCOPY");
        assert_eq!(move_to(m, source, "Data2", dest, "a:b", 0), STG_E_INVALIDNAME);
        // A storage moved.
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
        assert_eq!(move_to(m, source, "Folder", dest, "Folder", 0), S_OK);
        assert_eq!(enum_names(ctx, m, x64, source), ["Data2"]);
        // (The copy that took "Moved"'s place has the name it was given.)
        assert_eq!(enum_names(ctx, m, x64, dest), ["Copy", "moved", "Folder"]);
    }
}

#[test]
fn copy_to_merges_and_leaves_out_what_it_is_asked_to() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        let source = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, source, "One", b"1");
        put_stream(ctx, m, x64, source, "Two", b"2");
        let sub = put_storage(ctx, m, x64, source, "Sub");
        put_stream(ctx, m, x64, sub, "Deep", b"deep");
        m.write_bytes(BUFFER as u32, &[6; 16]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[source, BUFFER]), S_OK);
        let dest = scratch(ctx, m, x64);
        put_stream(ctx, m, x64, dest, "One", b"old");
        let theirs = put_storage(ctx, m, x64, dest, "Sub");
        put_stream(ctx, m, x64, theirs, "Kept", b"kept");
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[theirs]), 0);
        // Leaving out "Two" by name (an SNB: a NULL-ended list).
        let two = named(m, NAME, "Two");
        let ptr = if x64 { 8 } else { 4 };
        m.write_ptr(0x700, two).unwrap();
        m.write_ptr(0x700 + ptr, 0).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0x700, dest]), S_OK, "x64 {x64}");
        assert_eq!(enum_names(ctx, m, x64, dest), ["One", "Sub"]);
        assert_eq!(get_stream(ctx, m, x64, dest, "One"), Ok(b"1".to_vec()), "a stream replaced");
        let at = named(m, NAME2, "Sub");
        assert_eq!(ole(ctx, m, x64, "Stg_OpenStorage", &[dest, at, 0, 0x12, 0, 0, OUT]), S_OK);
        let theirs = out(m);
        assert_eq!(enum_names(ctx, m, x64, theirs), ["Deep", "Kept"], "storages merged");
        assert_eq!(ole(ctx, m, x64, "ReadClassStg", &[dest, BUFFER]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [6; 16], "the CLSID copied");
        // IID_IStream left out: storages only.
        let other = scratch(ctx, m, x64);
        m.write_bytes(0x780, &[0x0C, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 1, 0x780, 0, other]), S_OK);
        assert_eq!(enum_names(ctx, m, x64, other), ["Sub"]);
        // Into itself or a storage in it: STG_E_ACCESSDENIED, unless the
        // one it is in is left out.
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0, source]), STG_E_ACCESSDENIED);
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0, sub]), STG_E_ACCESSDENIED);
        let sub_name = named(m, NAME, "Sub");
        m.write_ptr(0x700, sub_name).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_CopyTo", &[source, 0, 0, 0x700, sub]), S_OK);
        assert_eq!(enum_names(ctx, m, x64, sub), ["One", "Two", "Deep"]);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[theirs]), 0);
        assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
    }
}
