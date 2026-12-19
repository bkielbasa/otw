//! Files moved or deleted at the next start (`MoveFileEx` with
//! `MOVEFILE_DELAY_UNTIL_REBOOT`).
//!
//! As on Windows, the operations are kept in the registry, in
//! `HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Session Manager`'s
//! `PendingFileRenameOperations` (REG_MULTI_SZ): pairs of a source
//! (`\??\C:\...`) and a target, the target empty for a deletion and
//! prefixed with `!` when it may be replaced. Only administrators may write
//! there, so a standard user (or an unelevated administrator) gets
//! ERROR_ACCESS_DENIED.
//!
//! The kernel carries them out when it next starts, before the desktop
//! ([`carry_out`]), and clears the value. It also carries out the `[rename]`
//! section of `C:\WINDOWS\WININIT.INI`, Windows 95's way of doing the same
//! (`DEST=SOURCE`, `NUL=SOURCE` for a deletion), and renames that file to
//! `WININIT.BAK`, as Windows 95 did.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;
use crate::win32::security::{access, Decision, RegOp, Token};

/// The key that holds the operations.
pub const KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager";
/// The value that holds them.
pub const VALUE: &str = "PendingFileRenameOperations";

const REG_MULTI_SZ: u32 = 7;
const ACCESS_DENIED: u32 = 5;
const INVALID_PARAMETER: u32 = 87;

/// MoveFileEx's flags.
pub const MOVEFILE_REPLACE_EXISTING: u32 = 1;
pub const MOVEFILE_COPY_ALLOWED: u32 = 2;
pub const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 4;

/// The NT object namespace prefix Windows writes before each path.
const NT_PREFIX: &[u8] = b"\\??\\";

/// One pending operation: move `from` to `to` (both full guest paths,
/// without `\??\`), or delete `from` when `to` is `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub from: Vec<u8>,
    pub to: Option<Vec<u8>>,
    /// The target may be replaced (`MOVEFILE_REPLACE_EXISTING`).
    pub replace: bool,
}

fn key_path() -> Vec<String> {
    KEY.split('\\').map(str::to_owned).collect()
}

/// Record a move of `from` to `to` (a deletion when `to` is `None`; both
/// full guest paths) for the next start, as `token`: MoveFileEx with
/// `MOVEFILE_DELAY_UNTIL_REBOOT` and `flags`. Err is the Win32 error.
pub fn record(token: &Token, from: &[u8], to: Option<&[u8]>, flags: u32) -> Result<(), u32> {
    if flags & MOVEFILE_COPY_ALLOWED != 0 || from.is_empty() {
        return Err(INVALID_PARAMETER);
    }
    if access::registry(token, RegOp::Write, &key_path()) != Decision::Allow {
        return Err(ACCESS_DENIED);
    }
    let mut operations = pending();
    operations.push(Operation {
        from: from.to_vec(),
        to: to.filter(|t| !t.is_empty()).map(<[u8]>::to_vec),
        replace: flags & MOVEFILE_REPLACE_EXISTING != 0,
    });
    registry::set(KEY, VALUE, REG_MULTI_SZ, &encode(&operations));
    Ok(())
}

/// The operations recorded so far, in order.
pub fn pending() -> Vec<Operation> {
    match registry::query(KEY, VALUE) {
        Some((REG_MULTI_SZ, data)) => decode(&data),
        _ => Vec::new(),
    }
}

/// The value's data: each source and target, NUL-terminated, then an
/// empty string.
pub fn encode(operations: &[Operation]) -> Vec<u8> {
    let mut data = Vec::new();
    for op in operations {
        data.extend_from_slice(NT_PREFIX);
        data.extend_from_slice(&op.from);
        data.push(0);
        if let Some(to) = &op.to {
            if op.replace {
                data.push(b'!');
            }
            data.extend_from_slice(NT_PREFIX);
            data.extend_from_slice(to);
        }
        data.push(0);
    }
    data.push(0);
    data
}

/// The operations in a value's data (with or without its last empty
/// string).
pub fn decode(data: &[u8]) -> Vec<Operation> {
    let mut strings = data.split(|&b| b == 0);
    let mut operations = Vec::new();
    while let Some(source) = strings.next() {
        if source.is_empty() {
            break;
        }
        let target = strings.next().unwrap_or_default();
        let (replace, target) = match target.strip_prefix(b"!") {
            Some(rest) => (true, rest),
            None => (false, target),
        };
        let strip = |path: &[u8]| path.strip_prefix(NT_PREFIX).unwrap_or(path).to_vec();
        operations.push(Operation {
            from: strip(source),
            to: (!target.is_empty()).then(|| strip(target)),
            replace,
        });
    }
    operations
}

/// What carrying out the operations did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Operations carried out.
    pub done: usize,
    /// Those that could not be, and why.
    pub failed: Vec<String>,
}

/// Carry out what `WININIT.INI` and `PendingFileRenameOperations` ask for
/// (at start, before any program runs), then clear them.
pub fn carry_out() -> Report {
    let mut report = Report::default();
    for op in wininit() {
        perform(&op, &mut report);
    }
    let operations = pending();
    if registry::query(KEY, VALUE).is_some() {
        for op in &operations {
            perform(op, &mut report);
        }
        registry::delete_value(KEY, VALUE);
        registry::flush();
    }
    report
}

/// The `[rename]` section of `C:\WINDOWS\WININIT.INI`, which is renamed to
/// `WININIT.BAK` (as Windows 95 did once it had carried it out).
fn wininit() -> Vec<Operation> {
    let Some(file) = crate::win32::crt::host_path(b"C:\\WINDOWS\\WININIT.INI") else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read(&file) else {
        return Vec::new();
    };
    if let Some(backup) = crate::win32::crt::host_path(b"C:\\WINDOWS\\WININIT.BAK") {
        let _ = std::fs::remove_file(&backup);
        if std::fs::rename(&file, &backup).is_err() {
            let _ = std::fs::remove_file(&file);
        }
    }
    parse_wininit(&text)
}

/// The operations of a `WININIT.INI`'s `[rename]` section: `DEST=SOURCE`
/// moves SOURCE to DEST (replacing it), `NUL=SOURCE` deletes SOURCE.
pub fn parse_wininit(text: &[u8]) -> Vec<Operation> {
    let mut operations = Vec::new();
    let mut in_rename = false;
    for line in text.split(|&b| b == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() || line.starts_with(b";") {
            continue;
        }
        if line.starts_with(b"[") {
            in_rename = line.eq_ignore_ascii_case(b"[rename]");
            continue;
        }
        if !in_rename {
            continue;
        }
        let Some(equals) = line.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (target, source) = (line[..equals].trim_ascii(), line[equals + 1..].trim_ascii());
        if source.is_empty() {
            continue;
        }
        operations.push(Operation {
            from: source.to_vec(),
            to: (!target.eq_ignore_ascii_case(b"NUL")).then(|| target.to_vec()),
            replace: true,
        });
    }
    operations
}

/// Carry out one operation (a folder is deleted only when empty, as on
/// Windows).
fn perform(op: &Operation, report: &mut Report) {
    let name = String::from_utf8_lossy(&op.from).into_owned();
    let result = (|| -> Result<(), &'static str> {
        let from = crate::win32::crt::host_path(&op.from).ok_or("no such drive")?;
        match &op.to {
            None => {
                let removed = if from.is_dir() {
                    std::fs::remove_dir(&from).map_err(|_| "the folder is not empty")
                } else if from.exists() {
                    std::fs::remove_file(&from).map_err(|_| "it could not be deleted")
                } else {
                    Err("it is not there")
                };
                if removed.is_ok() {
                    crate::win32::crt::note_deleted(&from);
                }
                removed
            }
            Some(to) => {
                let to = crate::win32::crt::host_path(to).ok_or("no such drive")?;
                if !from.exists() {
                    return Err("it is not there");
                }
                if to.exists() {
                    if !op.replace {
                        return Err("the target exists");
                    }
                    std::fs::remove_file(&to).map_err(|_| "the target could not be replaced")?;
                }
                crate::win32::crt::move_host(&from, &to).map_err(|_| "it could not be moved")?;
                crate::win32::crt::note_moved(&from, &to);
                Ok(())
            }
        }
    })();
    match result {
        Ok(()) => report.done += 1,
        Err(why) => report.failed.push(format!("{name}: {why}")),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::Sid;
    use std::path::PathBuf;

    struct Drive(PathBuf);

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn drive(tag: &str) -> Drive {
        let root = std::env::temp_dir().join(format!("otw-pending-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("App/uninstall")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        Drive(root)
    }

    fn user(admin: bool, elevated: bool) -> Token {
        Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), admin, "C:\\Users\\Alice", elevated)
    }

    #[test]
    fn the_value_is_windows_multi_string_of_nt_paths() {
        let operations = vec![
            Operation { from: b"C:\\App\\a.exe".to_vec(), to: None, replace: true },
            Operation { from: b"C:\\App\\new.dll".to_vec(), to: Some(b"C:\\App\\old.dll".to_vec()), replace: true },
            Operation { from: b"C:\\App\\b".to_vec(), to: Some(b"C:\\App\\c".to_vec()), replace: false },
        ];
        let data = encode(&operations);
        assert_eq!(data, b"\\??\\C:\\App\\a.exe\0\0\\??\\C:\\App\\new.dll\0!\\??\\C:\\App\\old.dll\0\\??\\C:\\App\\b\0\\??\\C:\\App\\c\0\0");
        // A deletion's `replace` is not kept: there is no target to replace.
        let mut back = operations.clone();
        back[0].replace = false;
        assert_eq!(decode(&data), back);
        // Without the last terminator (as the registry gives strings back).
        assert_eq!(decode(&data[..data.len() - 1]), back);
        assert_eq!(decode(b""), vec![]);
    }

    #[test]
    fn an_elevated_administrator_records_moves_in_order() {
        let _drive = drive("record");
        let admin = user(true, true);
        assert_eq!(record(&admin, b"C:\\App\\a.exe.moz-delete", None, MOVEFILE_DELAY_UNTIL_REBOOT | MOVEFILE_REPLACE_EXISTING), Ok(()));
        assert_eq!(record(&admin, b"C:\\App\\new", Some(b"C:\\App\\old"), MOVEFILE_DELAY_UNTIL_REBOOT), Ok(()));
        let (kind, data) = registry::query(KEY, VALUE).expect("recorded");
        assert_eq!(kind, REG_MULTI_SZ);
        assert!(data.starts_with(b"\\??\\C:\\App\\a.exe.moz-delete\0\0\\??\\C:\\App\\new\0\\??\\C:\\App\\old\0"), "{data:?}");
        assert_eq!(pending().len(), 2);
        // The legacy user (Windows 95's, with no accounts) may as well.
        assert_eq!(record(&Token::legacy(), b"C:\\App\\x", None, MOVEFILE_DELAY_UNTIL_REBOOT), Ok(()));
        assert_eq!(pending().len(), 3);
    }

    #[test]
    fn a_standard_user_may_not_record_moves() {
        let _drive = drive("denied");
        for token in [user(false, false), user(true, false)] {
            assert_eq!(record(&token, b"C:\\App\\a.exe", None, MOVEFILE_DELAY_UNTIL_REBOOT), Err(ACCESS_DENIED));
        }
        assert_eq!(registry::query(KEY, VALUE), None);
        // Copying is not a thing that can wait for a restart.
        assert_eq!(record(&user(true, true), b"C:\\a", Some(b"D:\\a"), MOVEFILE_DELAY_UNTIL_REBOOT | MOVEFILE_COPY_ALLOWED), Err(INVALID_PARAMETER));
    }

    #[test]
    fn move_file_ex_until_reboot_records_the_move_and_touches_nothing() {
        // NSIS's uninstaller (Firefox's helper.exe, run from its copy in
        // TEMP) asks for that copy and its folder to go at the next start:
        // MoveFileEx(path, NULL, MOVEFILE_DELAY_UNTIL_REBOOT). The call
        // succeeds, the file stays until then, and NSIS does not fall back
        // to writing WININIT.INI (which it does when the call fails).
        use crate::win32::GuestMemory;
        let drive = drive("api");
        let root = &drive.0;
        std::fs::create_dir_all(root.join("TEMP/~nsuA.tmp")).unwrap();
        std::fs::write(root.join("TEMP/~nsuA.tmp/Un_A.exe"), b"copy").unwrap();
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().token = Token::legacy();
        let mut call = |name: &str, from: &str, flags: u32| {
            let wide = name.ends_with('W');
            let bytes: Vec<u8> = if wide { from.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [from.as_bytes(), &[0]].concat() };
            let _ = m.write_bytes(0x2_0000, &bytes);
            ctx.shared.borrow_mut().last_error = 0;
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            let value = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &import, &[0x2_0000, 0, flags], 0).unwrap().value;
            (value, ctx.shared.borrow().last_error)
        };
        assert_eq!(call("MoveFileExW", "C:\\TEMP\\~nsuA.tmp\\Un_A.exe", MOVEFILE_DELAY_UNTIL_REBOOT), (1, 0));
        assert_eq!(call("MoveFileExA", "C:\\TEMP\\~nsuA.tmp", MOVEFILE_DELAY_UNTIL_REBOOT), (1, 0));
        let froms: Vec<String> = pending().iter().map(|o| String::from_utf8_lossy(&o.from).into_owned()).collect();
        assert_eq!(froms, ["C:\\TEMP\\~nsuA.tmp\\Un_A.exe", "C:\\TEMP\\~nsuA.tmp"]);
        assert!(pending().iter().all(|o| o.to.is_none()), "deletions");
        assert!(root.join("TEMP/~nsuA.tmp/Un_A.exe").is_file(), "not yet");
        assert!(!root.join("WINDOWS/WININIT.INI").exists());
        // The next start: the file, then its folder.
        let report = carry_out();
        assert!(report.failed.is_empty(), "{report:?}");
        assert!(pending().is_empty());
        assert!(!root.join("TEMP/~nsuA.tmp").exists());
        // An unelevated administrator is refused, as on Windows.
        ctx.shared.borrow_mut().token = user(true, false);
        assert_eq!(call("MoveFileExW", "C:\\TEMP\\x", MOVEFILE_DELAY_UNTIL_REBOOT), (0, ACCESS_DENIED));
    }

    #[test]
    fn the_next_start_carries_them_out_and_clears_them() {
        let drive = drive("carry");
        let root = &drive.0;
        std::fs::write(root.join("App/firefox.exe.moz-delete"), b"old").unwrap();
        std::fs::write(root.join("App/uninstall/helper.exe"), b"helper").unwrap();
        std::fs::write(root.join("App/new.dll"), b"new").unwrap();
        std::fs::write(root.join("App/old.dll"), b"old").unwrap();
        std::fs::write(root.join("App/keep.dll"), b"keep").unwrap();
        std::fs::write(root.join("App/other.dll"), b"other").unwrap();
        let admin = user(true, true);
        let delay = MOVEFILE_DELAY_UNTIL_REBOOT;
        record(&admin, b"C:\\App\\firefox.exe.moz-delete", None, delay | MOVEFILE_REPLACE_EXISTING).unwrap();
        record(&admin, b"C:\\App\\new.dll", Some(b"C:\\App\\old.dll"), delay | MOVEFILE_REPLACE_EXISTING).unwrap();
        // Without MOVEFILE_REPLACE_EXISTING an existing target stays.
        record(&admin, b"C:\\App\\other.dll", Some(b"C:\\App\\keep.dll"), delay).unwrap();
        // A folder goes once it is empty (files first, as NSIS records them).
        record(&admin, b"C:\\App\\uninstall\\helper.exe", None, delay).unwrap();
        record(&admin, b"C:\\App\\uninstall", None, delay).unwrap();
        let report = carry_out();
        assert_eq!(report.done, 4, "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert!(!root.join("App/firefox.exe.moz-delete").exists());
        assert!(!root.join("App/new.dll").exists());
        assert_eq!(std::fs::read(root.join("App/old.dll")).unwrap(), b"new");
        assert_eq!(std::fs::read(root.join("App/keep.dll")).unwrap(), b"keep");
        assert!(root.join("App/other.dll").exists());
        assert!(!root.join("App/uninstall").exists());
        // Done once: the value is gone, from the registry file as well.
        assert_eq!(registry::query(KEY, VALUE), None);
        let saved = std::fs::read_to_string(root.join("WINDOWS/REGISTRY.REG")).unwrap();
        assert!(!saved.contains(VALUE), "{saved}");
        assert_eq!(carry_out(), Report::default());
    }

    /// #892: a move put off until restart whose target or source is a
    /// font OTW only shows in the fonts folder (an installer replacing a
    /// font "in use") changes the drive's own file, never OTW's (on a
    /// host a committed file of `fonts/`).
    #[test]
    fn a_delayed_move_in_the_fonts_folder_leaves_otws_own_fonts_alone() {
        let drive = drive("fonts");
        let root = &drive.0;
        std::fs::create_dir_all(root.join("WINDOWS/Fonts")).unwrap();
        std::fs::write(root.join("App/new.ttf"), b"an installer's font").unwrap();
        std::fs::write(root.join("WINDOWS/WININIT.INI"), b"[rename]\r\nC:\\WINDOWS\\Fonts\\Caladea-Italic.ttf=C:\\App\\ini.ttf\r\nNUL=C:\\WINDOWS\\Fonts\\Caladea-Bold.ttf\r\n").unwrap();
        std::fs::write(root.join("App/ini.ttf"), b"from WININIT.INI").unwrap();
        let otws = |name: &str| crate::win32::fonts::db().host_path(name).expect("in OTW's set");
        let names = ["Carlito-Italic.ttf", "Carlito-BoldItalic.ttf", "Caladea-Italic.ttf", "Caladea-Bold.ttf"];
        let state = |name: &str| {
            let metadata = std::fs::metadata(otws(name)).unwrap();
            (std::fs::read(otws(name)).unwrap(), metadata.modified().unwrap(), metadata.permissions().readonly())
        };
        let before: Vec<_> = names.iter().map(|name| state(name)).collect();
        let admin = user(true, true);
        let delay = MOVEFILE_DELAY_UNTIL_REBOOT;
        record(&admin, b"C:\\App\\new.ttf", Some(b"C:\\WINDOWS\\Fonts\\Carlito-Italic.ttf"), delay | MOVEFILE_REPLACE_EXISTING).unwrap();
        record(&admin, b"C:\\WINDOWS\\Fonts\\Carlito-BoldItalic.ttf", None, delay).unwrap();
        record(&admin, b"C:\\WINDOWS\\Fonts\\Carlito-BoldItalic.ttf", Some(b"C:\\App\\taken.ttf"), delay).unwrap();
        let report = carry_out();
        assert_eq!((report.done, report.failed.len()), (2, 3), "{report:?}");
        // The drive has the installer's fonts, and shows them.
        assert_eq!(std::fs::read(root.join("WINDOWS/Fonts/Carlito-Italic.ttf")).unwrap(), b"an installer's font");
        assert_eq!(std::fs::read(root.join("WINDOWS/Fonts/Caladea-Italic.ttf")).unwrap(), b"from WININIT.INI");
        assert_eq!(crate::win32::crt::shown_path(b"C:\\WINDOWS\\Fonts\\Carlito-Italic.ttf").unwrap(), root.join("WINDOWS/Fonts/Carlito-Italic.ttf"));
        assert!(!root.join("App/taken.ttf").exists());
        for (name, before) in names.iter().zip(&before) {
            assert!(state(name) == *before, "{name}: OTW's own file was changed");
        }
    }

    #[test]
    fn a_folder_with_files_left_stays() {
        let drive = drive("folder");
        std::fs::write(drive.0.join("App/uninstall/left.txt"), b"x").unwrap();
        record(&user(true, true), b"C:\\App\\uninstall", None, MOVEFILE_DELAY_UNTIL_REBOOT).unwrap();
        let report = carry_out();
        assert_eq!((report.done, report.failed.len()), (0, 1));
        assert!(drive.0.join("App/uninstall/left.txt").exists());
        assert_eq!(registry::query(KEY, VALUE), None);
    }

    #[test]
    fn wininit_ini_renames_are_carried_out_too() {
        let text = b"[Settings]\r\nx=1\r\n[rename]\r\nNUL=C:\\App\\A.TMP\r\n; a note\r\nC:\\App\\B.DLL=C:\\App\\B.NEW\r\n\r\n[other]\r\nNUL=C:\\keep\r\n";
        assert_eq!(
            parse_wininit(text),
            vec![
                Operation { from: b"C:\\App\\A.TMP".to_vec(), to: None, replace: true },
                Operation { from: b"C:\\App\\B.NEW".to_vec(), to: Some(b"C:\\App\\B.DLL".to_vec()), replace: true },
            ]
        );
        let drive = drive("wininit");
        let root = &drive.0;
        std::fs::write(root.join("App/A.TMP"), b"a").unwrap();
        std::fs::write(root.join("App/B.DLL"), b"old").unwrap();
        std::fs::write(root.join("App/B.NEW"), b"new").unwrap();
        std::fs::write(root.join("WINDOWS/WININIT.INI"), text).unwrap();
        let report = carry_out();
        assert_eq!((report.done, report.failed.len()), (2, 0), "{report:?}");
        assert!(!root.join("App/A.TMP").exists());
        assert_eq!(std::fs::read(root.join("App/B.DLL")).unwrap(), b"new");
        assert!(!root.join("WINDOWS/WININIT.INI").exists());
        assert!(root.join("WINDOWS/WININIT.BAK").exists());
    }
}
