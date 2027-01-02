//! The names the shell shows files by, with or without their extension,
//! as Windows gave them (#2067, `scripts/windows-oracle/shfi1920.c
//! names2067`, `rules2067` and `kinds2067`, run 51703151435, Windows
//! Server 2025; x86 and x64 printed the same, kept as
//! `testdata/shfi2067-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{field, shell_full};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::registry;

const WINDOWS_2067: &str = include_str!("testdata/shfi2067-windows.txt");

/// The probe's folder, as `<dir>` stands for it in the lines.
const DIR: &str = "C:\\runneradmin\\p2067";

/// The probe's folders (the rest of its names are files).
const FOLDERS: [&str; 6] = ["plaindir", "dir.txt", "dir.zzq", "dir.exe", "dir.zz1", ".hidden"];

/// Kinds the runner's own programs register (hidden there): not Windows'.
const RUNNERS_KINDS: [&str; 3] = ["a.json", "a.7z", "a.pyc"];

/// The user's "Hide extensions for known file types" key.
const ADVANCED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

/// The probe's folders on a drive of the test's, for a user of their own
/// (the registry is the test thread's: other tests register `.zz1` their
/// way) whose classes are the probe's: `names2067`'s `.zz1`..`.zz9` and
/// `rules2067`'s `.zza`..`.zzn`. Returns the user's key too.
fn probe_2067(x64: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir, String) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "shfi2067w" } else { "shfi2067n" });
    let dir = drive.join("runneradmin").join("p2067");
    let rules = drive.join("runneradmin").join("p2067r");
    std::fs::create_dir_all(&rules).unwrap();
    for folder in FOLDERS {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    for line in WINDOWS_2067.lines() {
        if let Some((name, _)) = line.strip_prefix("file ").and_then(|l| l.split_once(" shgfi ")).filter(|(n, _)| !FOLDERS.contains(n)) {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        if let Some(name) = line.strip_prefix("rule ").and_then(|l| l.split(' ').next()) {
            std::fs::write(rules.join(name), b"x").unwrap();
        }
    }
    let ctx = ApiContext::default();
    let me = crate::win32::security::Sid::parse(&format!("S-1-5-21-20-67-{}-1001", if x64 { 64 } else { 32 })).unwrap();
    ctx.shared.borrow_mut().token = crate::win32::security::Token::user("probe2067", me, false, "C:\\Users\\probe2067", false);
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let classes = format!("{hkcu}\\Software\\Classes");
    let set = |key: &str, value: &str, data: &str| registry::set_string(&format!("{classes}\\{key}"), value, data.as_bytes());
    // names2067: NeverShowExt / AlwaysShowExt on the class, on the
    // extension's key, both, as a DWORD 0; a class with neither; one named
    // but not there.
    for (ext, class) in [(".zz1", "otw2067.never"), (".zz2", "otw2067.always"), (".zz3", "otw2067.plain"), (".zz4", "otw2067.gone"), (".zz6", "otw2067.plain"), (".zz7", "otw2067.both"), (".zz8", "otw2067.plain"), (".zz9", "otw2067.never0")] {
        set(ext, "", class);
    }
    for class in ["otw2067.never", "otw2067.always", "otw2067.plain", "otw2067.both", "otw2067.never0"] {
        set(class, "", "A thing");
    }
    for (key, value) in [("otw2067.never", "NeverShowExt"), ("otw2067.always", "AlwaysShowExt"), ("otw2067.both", "NeverShowExt"), ("otw2067.both", "AlwaysShowExt"), (".zz5", "NeverShowExt"), (".zz6", "AlwaysShowExt"), (".zz8", "NeverShowExt")] {
        set(key, value, "");
    }
    registry::set(&format!("{classes}\\otw2067.never0"), "NeverShowExt", 4, &0u32.to_le_bytes());
    // rules2067: PerceivedType, OpenWithProgids, Content Type, an open
    // command, NoOpen, SystemFileAssociations.
    for class in ["otw2067r.plain", "otw2067r.open", "otw2067r.noopen"] {
        set(class, "", "A thing");
    }
    set("otw2067r.open\\shell\\open\\command", "", "C:\\Windows\\system32\\notepad.exe \"%1\"");
    set("otw2067r.noopen", "NoOpen", "");
    for ext in [".zza", ".zzb", ".zzc", ".zze", ".zzi", ".zzj", ".zzk", ".zzl", ".zzm", ".zzn"] {
        set(ext, "", "otw2067r.plain");
    }
    set(".zza", "PerceivedType", "system");
    registry::set(&format!("{classes}\\.zzb\\OpenWithProgids"), "otw2067r.plain", 0, &[]);
    registry::create_key(&format!("{classes}\\.zzc\\OpenWithProgids"));
    registry::set(&format!("{classes}\\.zzd\\OpenWithProgids"), "otw2067r.plain", 0, &[]);
    set(".zze", "Content Type", "text/plain");
    set(".zzf", "", "otw2067r.open");
    set(".zzg", "", "otw2067r.open");
    registry::set(&format!("{classes}\\.zzg\\OpenWithProgids"), "otw2067r.open", 0, &[]);
    set(".zzh", "", "otw2067r.noopen");
    set(".zzi", "PerceivedType", "image");
    set("SystemFileAssociations\\.zzj", "AlwaysShowExt", "");
    set("SystemFileAssociations\\.zzk", "NeverShowExt", "");
    set(".zzm", "PerceivedType", "otw2067kind");
    set("SystemFileAssociations\\otw2067kind", "AlwaysShowExt", "");
    registry::set(&format!("{classes}\\.zzn\\OpenWithProgids"), "otw2067r.gone", 0, &[]);
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive, hkcu)
}

/// The user's HideFileExt.
fn hide_extensions(hkcu: &str, hide: u32) {
    registry::set(&format!("{hkcu}\\{ADVANCED_KEY}"), "HideFileExt", 4, &hide.to_le_bytes());
}

/// A line's quoted `KEY="text"` pairs after `from`, `<dir>` as the probe's
/// folder.
fn pairs(line: &str, from: &str) -> Vec<(u32, String)> {
    let mut rest = &line[line.find(from).unwrap() + from.len()..];
    let mut out = Vec::new();
    while let Some(eq) = rest.find("=\"") {
        let key = rest[..eq].trim();
        let text = &rest[eq + 2..];
        let end = text.find('"').unwrap();
        out.push((u32::from_str_radix(key, 16).unwrap(), text[..end].replace("<dir>", DIR)));
        rest = &text[end + 1..];
    }
    out
}

/// Every line of the three rounds, 32- and 64-bit: SHGetFileInfo's
/// SHGFI_DISPLAYNAME of each file and folder from the disk, by its whole
/// path and by its name alone (SHGFI_USEFILEATTRIBUTES), and of names that
/// are not there; each SHGDN form of GetDisplayNameOf and each SIGDN form
/// of SHGetNameFromIDList and IShellItem::GetDisplayName, the names those
/// give ([`crate::win32::shellfolder::name_of_form`]); with the user hiding
/// known kinds' extensions (HideFileExt 1, the runner's) and showing them
/// (0, after SHGetSetSettings). (The registry phase: Windows' process kept
/// the setting it had read, 1; OTW reads it each time, and the phase is
/// replayed with the setting the process had.) The probe's classes'
/// display names and type names (`rules2067`), and Windows' own kinds by
/// name (`kinds2067`, the runner's programs' kinds left out).
#[test]
fn every_name_of_every_file_as_on_windows() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drive, hkcu) = probe_2067(x64);
        let mut replayed = 0;
        for line in WINDOWS_2067.lines() {
            let at = |what: &str| format!("x64 {x64}: {what}: {line}");
            if let Some(phase) = line.strip_prefix("phase ") {
                hide_extensions(&hkcu, if phase.starts_with("setsettings") { 0 } else { 1 });
                // (SHGetSetSettings' fShowExtensions, the second bit.)
                let shown = field(line, "fShowExtensions") != "0";
                assert_eq!(user_shows_extensions(&hkcu), shown, "{}", at("setting"));
                replayed += 1;
            } else if let Some(rest) = line.strip_prefix("file ") {
                let (name, form) = ["shgfi", "shgdn", "sigdn", "item"].iter().find_map(|form| rest.split_once(&format!(" {form}")).map(|(n, _)| (n, *form))).unwrap();
                let is_dir = FOLDERS.contains(&name);
                let path = format!("{DIR}\\{name}");
                if form == "shgfi" {
                    let attributes = if is_dir { 0x10 } else { 0x80 };
                    for (key, asked, attributes, flags) in [("disk", path.as_str(), 0, 0x200), ("attrs", path.as_str(), attributes, 0x210), ("bare", name, attributes, 0x210)] {
                        let (ret, _, _, _, display, _) = shell_full(&ctx, &mut memory, asked, attributes, flags);
                        assert_eq!(ret, 1, "{}", at(key));
                        assert_eq!(display, field(line, key), "{}", at(key));
                    }
                } else {
                    for (form, windows) in pairs(line, &format!(" {form} ")) {
                        assert_eq!(crate::win32::shellfolder::name_of_form(&path, form, is_dir, &hkcu), windows, "{}", at(&format!("{form:08x}")));
                    }
                }
                replayed += 1;
            } else if let Some(rest) = line.strip_prefix("absent ") {
                let name = rest.split(' ').next().unwrap();
                for (key, asked) in [("bare", name.to_owned()), ("full", format!("C:\\otw-no-dir-2067\\{name}"))] {
                    let (_, _, _, _, display, _) = shell_full(&ctx, &mut memory, &asked, 0x80, 0x210);
                    assert_eq!(display, field(line, key), "{}", at(key));
                }
                replayed += 1;
            } else if let Some(rest) = line.strip_prefix("rule ") {
                let name = rest.split(' ').next().unwrap();
                let (_, _, _, _, display, kind) = shell_full(&ctx, &mut memory, &format!("C:\\runneradmin\\p2067r\\{name}"), 0, 0x600);
                assert_eq!(display, field(line, "display"), "{}", at("display"));
                // (A kind named by its OpenWithProgids alone, `.zzd`, and
                // one whose OpenWithProgids names a class not there, `.zzn`,
                // have other type names on Windows: #2072.)
                if !["a.zzd", "a.zzn"].contains(&name) {
                    assert_eq!(kind, field(line, "type"), "{}", at("type"));
                }
                replayed += 1;
            } else if let Some(rest) = line.strip_prefix("kind ") {
                let name = rest.split(' ').next().unwrap();
                if RUNNERS_KINDS.contains(&name) {
                    continue;
                }
                let (_, _, _, _, display, _) = shell_full(&ctx, &mut memory, name, 0x80, 0x210);
                assert_eq!(display, field(line, "display"), "{}", at("display"));
                replayed += 1;
            }
        }
        // (4 phases; 65 names in 3 phases and a.txt after, 4 lines each; 7
        // names not there in 3; 14 rules; 91 kinds.)
        assert_eq!(replayed, 4 + (65 * 3 + 1) * 4 + 7 * 3 + 14 + 91 - RUNNERS_KINDS.len(), "x64 {x64}: the lines replayed");
    }
}

/// The rule on its own, for one user's registry: a kind nobody registers
/// keeps its extension, Windows' own known kinds lose it, NeverShowExt
/// kinds always lose it; the class's values decide over Windows' list; a
/// class named but not there is Windows' to say for its own kinds;
/// upper case is the same kind; a name that is only an extension, or a
/// folder's, is whole.
#[test]
fn which_names_keep_their_extension() {
    // (A drive C: of its own: the registry is the drive's, and one a run
    // before used still held this test's class for `.dll`, #2177.)
    let _drive = crate::win32::crt::TestDir::drive("shfi2067keep");
    const HKCU: &str = "HKEY_USERS\\S-1-5-21-20-67-0-1002";
    for (name, shown) in [("e.exe", "e"), ("U.EXE", "U"), ("a.b.txt", "a.b"), ("a.dll", "a.dll"), ("a.zzq", "a.zzq"), ("plain", "plain"), (".txt", ".txt"), (".gitignore", ".gitignore"), ("a b.txt", "a b"), ("x.lnk", "x"), ("a.txt.dll", "a.txt.dll")] {
        assert_eq!(shown_name(name, false, HKCU), shown, "{name}");
    }
    assert_eq!(shown_name("dir.txt", true, HKCU), "dir.txt");
    hide_extensions(HKCU, 0);
    assert_eq!((shown_name("a.txt", false, HKCU), shown_name("x.lnk", false, HKCU)), ("a.txt".into(), "x".into()), "shown, but NeverShowExt's");
    hide_extensions(HKCU, 1);
    let classes = format!("{HKCU}\\Software\\Classes");
    // A program's class for `.dll` without values: a known kind.
    registry::set_string(&format!("{classes}\\.dll"), "", b"OTW.Dll2067");
    registry::set_string(&format!("{classes}\\OTW.Dll2067"), "", b"Library");
    assert_eq!(shown_name("a.dll", false, HKCU), "a");
    registry::set_string(&format!("{classes}\\OTW.Dll2067"), "AlwaysShowExt", b"");
    assert_eq!(shown_name("a.dll", false, HKCU), "a.dll");
    // `.txt` naming a class OTW's registry does not hold: Windows' txtfile.
    registry::set_string(&format!("{classes}\\.txt"), "", b"txtfile");
    assert_eq!(shown_name("a.txt", false, HKCU), "a");
    // A user's choice of a class that is there decides.
    registry::set_string(&format!("{classes}\\.zq2067"), "OtherValue", b"x");
    assert_eq!(shown_name("a.zq2067", false, HKCU), "a.zq2067", "no class: not a known kind");
    registry::set_string(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.zq2067\\UserChoice"), "ProgId", b"OTW.Dll2067");
    registry::delete_value(&format!("{classes}\\OTW.Dll2067"), "AlwaysShowExt");
    assert_eq!(shown_name("a.zq2067", false, HKCU), "a");
}

/// The display names round 1920 measured (`real` from the drive, `attrs`
/// by name), now answered: `a.exe` and `a.txt` without their extension,
/// `A.DLL.TXT` as `A.DLL`, `a.dll`, `a.zzq` and `a.map` (the runner's
/// Visual Studio's kind; none in OTW) with it, a folder whole.
#[test]
pub(super) fn round_1920s_display_names() {
    let _drive = crate::win32::crt::TestDir::drive("shfi2067r1920");
    const WINDOWS_1920: &str = include_str!("testdata/shfi1920-windows.txt");
    const HKCU: &str = "HKEY_USERS\\S-1-5-21-20-67-0-1003";
    let mut checked = 0;
    for line in WINDOWS_1920.lines().filter(|l| l.contains(" flags=4601 ") || l.contains(" flags=4611 ")) {
        let name = line.split(" attrs=").next().unwrap().split_once(' ').unwrap().1;
        if name.ends_with(":\\") {
            continue;
        }
        let is_dir = name == "Extensions";
        assert_eq!(crate::win32::shellfolder::display_name(&format!("C:\\p1920\\{name}"), is_dir, HKCU), field(line, "display"), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 16);
}

/// SHGetNameFromIDList answers each form from an ID list as
/// `name_of_form` does, and E_INVALIDARG with the name null for a list of
/// no file-system item; the string at the out pointer's whole address.
#[test]
fn sh_get_name_from_id_list_names_each_form() {
    const PIDL: u32 = 0x3000;
    const OUT: u32 = 0x3800;
    for x64 in [false, true] {
        let drive = crate::win32::crt::TestDir::drive(if x64 { "shfi2067iw" } else { "shfi2067in" });
        std::fs::create_dir_all(drive.join("p2067")).unwrap();
        std::fs::write(drive.join("p2067").join("e.exe"), b"x").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let list = crate::win32::shellfolder::path_items("", "C:\\p2067\\e.exe").unwrap();
        memory.write_bytes(PIDL, &[list.as_slice(), &[0, 0]].concat()).unwrap();
        for (sigdn, want) in [(0, "e"), (0x8001_8001, "e.exe"), (0x8003_1001, "e"), (0x8005_8000, "C:\\p2067\\e.exe"), (0x8006_8000, "file:///C:/p2067/e.exe")] {
            let hr = crate::win32::unicode::dispatch(&ctx, &mut memory, "shell32.dll", "SHGetNameFromIDList", &[PIDL, sigdn, OUT], 0).unwrap().value;
            assert_eq!(hr, 0, "x64 {x64}: {sigdn:08x}");
            let text = memory.read_ptr(OUT).unwrap() as u32;
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, text)), want, "x64 {x64}: {sigdn:08x}");
        }
        let hr = crate::win32::unicode::dispatch(&ctx, &mut memory, "shell32.dll", "SHGetNameFromIDList", &[0, 0, OUT], 0).unwrap().value;
        assert_eq!((hr, memory.read_ptr(OUT).unwrap()), (0x8007_0057, 0), "x64 {x64}");
    }
}
