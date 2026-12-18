//! An automation object's float and double results through
//! IDispatch::Invoke (#623), OLE pictures loaded from streams (#625),
//! saved (#648) and transparent (#649), and Windows metafiles recorded
//! (#650),
//! in the headless runner: `OLEPIC.EXE` and `OLEPIC32.EXE`
//! (scripts/guests/olepic.c, built by scripts/build-olepic-guest.sh).
//!
//! Each makes a COM object of its own whose methods return a double and a
//! float themselves (on 32-bit in the x87 ST0), describes it with
//! CreateDispTypeInfo and calls it through CreateStdDispatch's Invoke,
//! ten times in a row for one (past the x87 stack's eight registers);
//! then it loads a BMP (also after VB6's "lt" header from a stream of its
//! own without Stat), a GIF, an icon file, a placeable Windows metafile
//! and an enhanced one with OleLoadPicture(Ex), renders them into a DIB
//! section and checks the pixels, and asks IPictureDisp for its type
//! (stdole's Picture). Then (#650) it records a metafile into a file,
//! reads it back and plays it, whole and record by record, compares a
//! memory one's bytes with Windows' and takes an EMF to a Windows
//! metafile and back; (#648) saves pictures with SaveAsFile and
//! IPersistStream and hears PictureChanged on a sink of its own; (#649)
//! renders a GIF with a transparent colour over yellow and loads an icon
//! file with OleLoadPictureEx's sizes and colour flags; (#672) writes
//! through streams and lock bytes on HGLOBALs and reads the blocks
//! through GetHGlobalFromStream and GetHGlobalFromILockBytes, the same
//! handle each time; (#674) builds a storage on lock bytes on an HGLOBAL
//! (streams, a sub-storage with a CLSID), commits it, writes the block to
//! STG.DOC and opens that with StgOpenStorage, opens a copy of the block
//! with StgOpenStorageOnILockBytes, counts the storage's and lock bytes'
//! references, and does the same on lock bytes of its own; (#684) makes
//! ELEM.DOC, enumerates its elements with their types, sizes, CLSIDs,
//! state bits and times, finds names in any case, renames, moves, copies
//! and destroys elements, opens it again to find what was kept, and sees
//! a sub-storage reverted after its root's last Release; (#687) copies
//! (CopyTo) and moves elements (MoveElementTo) into an IStorage of its
//! own and through its wrapper of another storage, sees streams and
//! storages open on elements destroyed, replaced or thrown away by a
//! transacted Revert reverted, a storage's modification time follow its
//! elements and a file root's Stat give the file's times; (#720) sees a
//! stream and a sub-storage open from a storage refused when opened again,
//! renamed or moved (STG_E_ACCESSDENIED), kept open by a stream's clone
//! and a sub-storage's enumerator; (#721) sets OPEN.DOC's own times with
//! SetElementTimes on its root, which stay on the host's file; (#737)
//! sees elements asked for without STGM_SHARE_EXCLUSIVE or with more
//! access than their storage refused with ole32's errors; (#736) sees a
//! sub-storage's last Release revert what was opened through it; (#738)
//! sets TIMES.TXT's times with SetFileTime and OPEN.DOC's with
//! StgSetTimes, read back by GetFileTime, FindFirstFile and
//! GetFileAttributesEx and kept on the host's files. Exit code: the number
//! of failed checks.

const OLEPIC_EXE: &[u8] = include_bytes!("../binaries/guests/OLEPIC.EXE");
const OLEPIC32_EXE: &[u8] = include_bytes!("../binaries/guests/OLEPIC32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn float_results_and_loaded_pictures_as_on_windows() {
    for (exe, bytes, pointer) in [("OLEPIC.EXE", OLEPIC_EXE, 8), ("OLEPIC32.EXE", OLEPIC32_EXE, 4)] {
        let drive = std::env::temp_dir().join(format!("otw-olepic-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        // (#721, #738: the modification time SetElementTimes, then
        // StgSetTimes gave OPEN.DOC, and SetFileTime TIMES.TXT,
        // 2003-04-05 06:07:08.5, on the host's files; the creation time
        // 2001-02-03 04:05:07.1234567 where the host sets one.)
        let metadata = |name: &str| std::fs::metadata(drive.join("OTW").join(name)).ok();
        let (open_doc, times) = (metadata("OPEN.DOC"), metadata("TIMES.TXT"));
        let _ = std::fs::remove_dir_all(&drive);
        let at = |filetime: u64| std::time::UNIX_EPOCH + std::time::Duration::from_nanos((filetime - 116_444_736_000_000_000) * 100);
        let written = at(0x01C2_FB39_9702_1940);
        assert_eq!(open_doc.and_then(|m| m.modified().ok()), Some(written), "{exe}: OPEN.DOC's modification time on the host");
        assert_eq!(times.as_ref().and_then(|m| m.modified().ok()), Some(written), "{exe}: TIMES.TXT's modification time on the host");
        let made_set = cfg!(target_os = "macos");
        if made_set {
            assert_eq!(times.and_then(|m| m.created().ok()), Some(at(0x01C0_8D96_7E60_7207)), "{exe}: TIMES.TXT's creation time on macOS");
        }
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}");
        for line in [
            format!("pointer size {pointer}"),
            "Rate: 0, vt 5, 2.5".to_string(),
            "Level: 0, vt 4, 0.75".to_string(),
            "Scale: 10 of 10 calls right, 10 made".to_string(),
            "1/3 after the calls: 0.333333".to_string(),
            "bmp: type 1, 53x53 HIMETRIC, a handle".to_string(),
            "bmp rendered: 0; 0000ff 00ff00 / ff0000 ffffff, outside ffffff; map mode 1".to_string(),
            "IPictureDisp's type: Picture, kind 4, 1 functions, 5 properties, Width 4, IID_IPictureDisp yes".to_string(),
            "bmp from the program's stream: type 1, 53x53 HIMETRIC, a handle".to_string(),
            "gif rendered: 0; e51aff 000000 / ffffff fc6239, outside ffffff; map mode 1".to_string(),
            "ico: type 3, 53x53 HIMETRIC, a handle".to_string(),
            "ico rendered: 0; 0000ff 00ff00 / ff0000 ffffff, outside ffffff; map mode 1".to_string(),
            "wmf: type 2, 176x176 HIMETRIC, a handle".to_string(),
            "wmf rendered: 0; 0000ff ffffff / ffffff ffffff, outside ffffff; map mode 1".to_string(),
            "emf: type 4, 2540x1270 HIMETRIC, a handle".to_string(),
            "OleLoadPictureEx(plain wmf): 0x80004005".to_string(),
            // #650
            "metafile DC: object type 4, technology 5, ArcTo 0, GetPixel ffffffff, old point -1,-1".to_string(),
            "MF_GRAPHICS_BITS: 68 bytes, the same".to_string(),
            "CloseMetaFile: a metafile, the DC's type after 0".to_string(),
            "REC.WMF played: 0000ff 00ff00 / ffffff ff0000".to_string(),
            "EnumMetaFile: 12 records".to_string(),
            "REC.WMF enumerated: 0000ff 00ff00 / ffffff ff0000".to_string(),
            "GetWinMetaFileBits: the EMF and more; SetWinMetaFileBits of it: the same EMF".to_string(),
            "GetWinMetaFileBits played: 0000ff".to_string(),
            // #648
            "SaveAsFile(loaded gif): 0, 42 bytes, the GIF".to_string(),
            "IPersistStream::Save: 0, 50 bytes, lt header yes, GetSizeMax 50, CLSID_StdPicture yes".to_string(),
            "saved gif loaded again rendered: 0; e51aff 000000 / ffffff fc6239, outside ffffff; map mode 1".to_string(),
            "PictureChanged: the sink heard 1, DISPID 0".to_string(),
            "SaveAsFile(changed gif): 0, 70 bytes, BM".to_string(),
            "SaveAsFile(changed gif, no memory copy): 0x80004005".to_string(),
            "SaveAsFile(1x1 bitmap): 0, BM; without a memory copy 0x80004005".to_string(),
            // #649
            "transparent gif: attributes 2, rendered 0: e51aff 00ffff / ffffff fc6239".to_string(),
            "OleLoadPictureEx(4x4, flags 0): 0, width 106 HIMETRIC, colour 00ff00".to_string(),
            "OleLoadPictureEx(4x4, flags 2): 0, width 106 HIMETRIC, colour ff0000".to_string(),
            "OleLoadPictureEx(2x2, flags 4): 0, width 53 HIMETRIC, colour 0000ff".to_string(),
            "OleLoadPictureEx(16x16, flags 0): 0, width 423 HIMETRIC, colour 00ff00".to_string(),
            "OleLoadPictureEx(2x2, flags 1): 0, width 53 HIMETRIC, colour 000000".to_string(),
            // #672
            "GetHGlobalFromStream(NULL's stream): the same handle yes, moveable yes, the stream's bytes yes, the block's written read back: Jello".to_string(),
            "GlobalFree after the stream's Release: freed".to_string(),
            "CreateStreamOnHGlobal(moveable block): grown in it yes, its handle back yes, the clone's yes, size 12".to_string(),
            "GetHGlobalFromILockBytes: the same handle yes, the bytes in it yes".to_string(),
            // #674
            "StgCreateDocfileOnILockBytes + Commit: 0, the block a compound file, AddRef 2 Release 1".to_string(),
            "references: the lock bytes 3 with the storage, the storage's last Release 0, the lock bytes' 0".to_string(),
            "StgIsStorageFile(STG.DOC): 0".to_string(),
            "STG.DOC written yes, StgOpenStorage: 0".to_string(),
            "STG.DOC: Contents 16 bytes right, Objects 0, Data 5000 bytes right, its class right".to_string(),
            "StgIsStorageILockBytes(a copy): 0, StgOpenStorageOnILockBytes: 0".to_string(),
            "a copy of the block: Contents 16 bytes right, Objects 0, Data 5000 bytes right, its class right".to_string(),
            "StgCreateDocfileOnILockBytes(the program's): 0, written through WriteAt yes, a compound file yes, held yes, let go yes".to_string(),
            "StgOpenStorageOnILockBytes(the program's): 0, read through ReadAt yes, Contents 16 bytes right".to_string(),
            // #684
            "a new storage's times: now".to_string(),
            "SetElementTimes(OBJECTS): 0".to_string(),
            "OpenStream(CONTENTS): 16 bytes; CreateStream(contents): 0x80030050".to_string(),
            "EnumElements: Zeta:2:5000 Objects:1:1515847681 Contents:2:16; Objects' class and times right".to_string(),
            "Next(3): 0, 3; Skip(1): 0; the clone's Next(3): 0x1, 2, first Objects".to_string(),
            "RenameElement: 0, MoveElementTo: 0, copied: 0, onto a name taken: 0x80030050, DestroyElement: 0".to_string(),
            "Archive: Moved:2:5000 Contents copy:2:16".to_string(),
            "Commit: 0, Release 0".to_string(),
            "ELEM.DOC opened: Archive:1:0 Objects:1:1515847681 Contents:2:16; Objects' class and times right; the root's state bits 0x80".to_string(),
            "a sub-storage after its root's Release: 0x80030102".to_string(),
            // #687
            "CopyTo(the program's storage): 0; CreateStream 3, CreateStorage 1, SetClass 2; what it holds right, references 1".to_string(),
            "MoveElementTo(the program's storage): 0, Moved right, Big here -1; onto a name it holds 0x80030050; a storage copied 0, right".to_string(),
            "CopyTo(a wrapper of a storage): 0, through it yes".to_string(),
            "the wrapped storage: Contents 16 bytes right, Objects 0, Data 5000 bytes right, its class right".to_string(),
            "destroyed 0: its open stream 0x80030102; replaced: its open storage 0x80030102, a stream in it 0x80030102, the new one 0".to_string(),
            "a storage's modification time after a stream made in it: later".to_string(),
            "a file's root storage's times: the file's".to_string(),
            "Revert: 0; open streams 0x80030102, 0x80030102; opened again: Kept 4 bytes, Dropped -1".to_string(),
            // #720, #721
            "an open stream: OpenStream 0x80030005, NULL; RenameElement 0x80030005, MoveElementTo 0x80030005, copied 0x80030005; the storage's CopyTo 0, 4 bytes".to_string(),
            "its clone open: OpenStream 0x80030005; both let go: 4 bytes, RenameElement 0".to_string(),
            "an open storage: OpenStorage 0x80030005, NULL; RenameElement 0x80030005, MoveElementTo 0x80030005; held by its enumerator: Release left references, OpenStorage 0x80030005; let go 0".to_string(),
            "SetElementTimes(NULL) on a file's root: 0; Stat's access and modification times as set, all three the file's yes; after a Commit (0) and the last Release the file's modification time as set".to_string(),
            // #737
            "modes: CreateStream without share exclusive 0x800300ff, deny none 0x800300ff; OpenStream deny write 0x800300ff, transacted 0x80030001, delete on release 0x80030001; OpenStorage deny write 0x80030001, priority 0x80030001; CreateStorage delete on release 0x800300ff".to_string(),
            "a sub-storage opened to read: OpenStream to write 0x800300ff, to read 0; CreateStream 0x80030005, CreateStorage 0x80030005; a missing one to write 0x800300ff; opened to write only: CreateStream to read and write 0x80030005, OpenStorage 0x80030005".to_string(),
            "transacted, opened to read: OpenStream to write 0, a missing one 0x80030002".to_string(),
            // #736
            "a sub-storage's last Release (none left): its stream's Write 0x80030102; a storage made in it: Stat 0x80030102, SetStateBits 0x80030102, its stream's Write 0x80030102, its enumerator's Next 0x80030102; opened again 0, 4 bytes kept".to_string(),
            // #738 (a host that sets no creation time leaves it)
            format!(
                "SetFileTime 1, GetFileTime 1: write time as set; 0 and -1 left them 1, a negative one 0 (error 87); closed: write time as set, access time as set, creation time {}; FindFirstFile the same yes",
                if made_set { "as set" } else { "not as set" }
            ),
            "StgSetTimes 0: OPEN.DOC's write time as set, Stat the same yes; on a file that is no compound file 0x80030050, on none 0x80030002".to_string(),
            "result: 0 failed".to_string(),
        ] {
            assert!(stdout.contains(&line), "{exe}: {line:?} not in\n{stdout}");
        }
        assert_eq!(output.status.code(), Some(0), "{exe}:\n{stdout}");
    }
}
