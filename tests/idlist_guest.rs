//! The shell's items by their ID lists (#663), in the headless runner:
//! `IDLIST.EXE test` and `IDLIST32.EXE test` (scripts/guests/idlist.c,
//! built by scripts/build-idlist-guest.sh) make a file's ID list with
//! ILCreateFromPathW, resolve it with SHGetPathFromIDListW and with
//! SHBindToParent + IShellFolder::GetDisplayNameOf (as programs resolve a
//! `Shell IDList Array` the shell drags or copies), and bind a drive's
//! list to its parent, the desktop; and (#703) does all that, and
//! SHParseDisplayName and IShellFolder::ParseDisplayName, for a name the
//! code page cannot say, "Żółw ąę.txt", which it makes with CreateFileW;
//! and (#706) makes, lists, renames, copies, reads, loads and deletes
//! files and a folder named in Polish, Japanese and an emoji. Exit code: the number of failed
//! checks. (Run without `test`, the guest is a drop target that logs what
//! the shell's drag and clipboard carry: the desktop check of #663.)

const IDLIST_EXE: &[u8] = include_bytes!("../binaries/guests/IDLIST.EXE");
const IDLIST32_EXE: &[u8] = include_bytes!("../binaries/guests/IDLIST32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn id_lists_resolve_through_shbindtoparent_and_shgetpathfromidlist() {
    for (exe, bytes) in [("IDLIST.EXE", IDLIST_EXE), ("IDLIST32.EXE", IDLIST32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-idlist-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .args(["--args", "test"])
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        for line in [
            "a.txt: path C:\\OTW\\IDLTEST\\a.txt; SHBindToParent 0x0, parsing C:\\OTW\\IDLTEST\\a.txt, name a.txt",
            "ok: SHBindToParent of a file",
            "ok: the parent folder names the file by its path",
            "ok: SHBindToParent of a drive: the desktop",
            "ok: SHBindToParent for another interface",
            // #706: made by the guest with CreateFileW, and the rest of
            // the W file functions with Polish, Japanese and emoji names.
            "ok: CreateFileW of a Unicode name",
            "ok: FindFirstFileW lists it whole",
            "ok: GetCurrentDirectoryW gives it whole, its length in UTF-16 units",
            "ok: GetFullPathNameW: the whole path and its file part",
            "ok: FindFirstFileW finds the emoji's name",
            "ok: '?' in a pattern is one character",
            "ok: MoveFileW to a Japanese name",
            "ok: CreateFileW reads it back",
            "ok: LoadLibraryExW of a DLL named with an emoji",
            "ok: GetCurrentDirectoryA: '?' for what the code page lacks",
            "ok: RemoveDirectoryW of the folder",
            "unicode: path C:\\OTW\\IDLTEST\\Żółw ąę.txt; SHBindToParent 0x0, parsing C:\\OTW\\IDLTEST\\Żółw ąę.txt, name Żółw ąę.txt",
            "ok: SHGetPathFromIDListW gives the Unicode path whole",
            "ok: SHGetPathFromIDListA gives it in the code page",
            "ok: GetDisplayNameOf for parsing: the Unicode path",
            "ok: GetDisplayNameOf in its folder: the Unicode name",
            "ok: SHParseDisplayName's list resolves to the Unicode path",
            "ok: ParseDisplayName's list resolves to the Unicode path",
            "0 failed",
        ] {
            assert!(stdout.contains(line), "{exe}: {line:?} not in\n{stdout}");
        }
        assert_eq!(output.status.code(), Some(0), "{exe}:\n{stdout}");
    }
}
