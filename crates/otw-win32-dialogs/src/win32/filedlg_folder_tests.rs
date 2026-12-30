//! Tests of the folder a file dialog opens in when the program names
//! none (#2314): Windows' own dialogs
//! (`testdata/filedlg2314-windows.txt`, `scripts/windows-oracle/filedlg2314.c`)
//! replayed, one after another as the probe showed them, each group a
//! program of its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2314-windows.txt");
/// The Documents folder of the user Windows ran the probe as.
const DOCUMENTS: &str = "C:\\Users\\runneradmin\\Documents";

/// One dialog Windows showed.
#[derive(Clone, Debug, Default)]
struct Round {
    name: String,
    /// The program's name (the probe's copy).
    program: String,
    /// The current directory as the dialog comes up.
    current: String,
    /// IFileOpenDialog / IFileSaveDialog, else GetOpenFileNameW /
    /// GetSaveFileNameW with `flags`.
    item: bool,
    save: bool,
    flags: u32,
    /// The last part of the client GUID's first field (1, 2, 3).
    guid: Option<u8>,
    clear: bool,
    folder: Option<String>,
    default_folder: Option<String>,
    file: String,
    initial_dir: String,
    /// The folder it opened in.
    shown: String,
    /// The path chosen, when the probe accepted the dialog, and the
    /// current directory after it (GetOpenFileName's).
    chosen: Option<String>,
    current_after: Option<String>,
}

/// The text in the first pair of `open` and `close` after `label`.
fn between<'a>(line: &'a str, label: &str, open: char, close: char) -> Option<&'a str> {
    let rest = &line[line.find(label)? + label.len()..];
    let rest = &rest[rest.find(open)? + 1..];
    Some(&rest[..rest.find(close)?])
}

fn rounds() -> Vec<Round> {
    let mut all: Vec<Round> = Vec::new();
    let (mut program, mut current) = (String::new(), String::new());
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        if let Some(group) = line.strip_prefix("group ") {
            // (`initdir-again` is `initdir`'s program started again.)
            program = group.trim_end_matches("-again").to_string();
        } else if let Some(rest) = line.strip_prefix("current directory ") {
            current = rest.trim_end_matches(": 1").to_string();
        } else if let Some(rest) = line.strip_prefix("round ") {
            // (A name may have a colon of its own: the last one ends it.)
            let (name, asked) = rest.rsplit_once(": ").unwrap();
            let item = asked.starts_with("IFile");
            let initial_dir = asked.split("lpstrInitialDir ").nth(1).map(|d| d.split(',').next().unwrap()).filter(|d| *d != "(null)");
            all.push(Round {
                name: name.into(),
                program: program.clone(),
                current: current.clone(),
                item,
                save: asked.contains("Save"),
                flags: asked.split("flags ").nth(1).map_or(0, |f| u32::from_str_radix(&f[..8], 16).unwrap()),
                file: between(asked, "lpstrFile ", '"', '"').unwrap_or("").into(),
                initial_dir: initial_dir.unwrap_or("").into(),
                ..Round::default()
            });
        } else {
            let last = all.last_mut().unwrap();
            let line = line.trim_start();
            if line.starts_with("SetClientGuid(") {
                last.guid = between(line, "SetClientGuid", '-', ')').map(|n| n.parse().unwrap());
            } else if line.starts_with("ClearClientData=") {
                assert_eq!(line, "ClearClientData=80004005");
                last.clear = true;
            } else if line.starts_with("SetFolder(") {
                last.folder = between(line, "SetFolder", '(', ')').map(str::to_string);
            } else if line.starts_with("SetDefaultFolder(") {
                last.default_folder = between(line, "SetDefaultFolder", '(', ')').map(str::to_string);
            } else if line.starts_with("SetFileName(") {
                last.file = between(line, "SetFileName", '(', ')').unwrap().into();
            } else if let Some(folder) = line.strip_prefix("first folder: ") {
                last.shown = folder.into();
            } else if line.starts_with("CDN_FOLDERCHANGE: ") || line.starts_with("address bar: ") {
                last.shown = between(line, ": ", '"', '"').unwrap().into();
            } else if let Some(path) = line.strip_prefix("result: ") {
                last.chosen = Some(path.into());
            } else if line.starts_with("answer=1") {
                last.chosen = between(line, "lpstrFile ", '"', '"').map(str::to_string);
                last.current_after = line.split("current directory ").nth(1).map(str::to_string);
            } else {
                assert_eq!(line, "accepted by WM_COMMAND IDOK", "a line the test does not know");
            }
        }
    }
    all
}

fn hear(_: &ApiContext, _: &mut dyn GuestMemory, _: u32, _: u32, _: &Event<'_>) -> u32 {
    0
}

/// The probe's client GUIDs: 6c1f2314-000N-4e5a-9110-23140000000N.
fn guid(n: u8) -> [u8; 16] {
    [0x14, 0x23, 0x1F, 0x6C, n, 0, 0x5A, 0x4E, 0x91, 0x10, 0x23, 0x14, 0, 0, 0, n]
}

/// The probe's folders on the test's drive, and the user's Documents:
/// its path here.
fn probe_drive(ctx: &ApiContext, drive: &std::path::Path) -> String {
    for (folder, file) in [("a", "one.txt"), ("b", "one.txt"), ("c", "one.txt"), ("cwd-txt", "x.txt"), ("cwd-empty", "")] {
        std::fs::create_dir_all(drive.join("fd2314").join(folder)).unwrap();
        if !file.is_empty() {
            std::fs::write(drive.join("fd2314").join(folder).join(file), b"x").unwrap();
        }
    }
    let documents = unicode::special_folder(ctx, 0x05).unwrap();
    std::fs::create_dir_all(drive.join(documents[3..].replace('\\', "/"))).unwrap();
    documents
}

/// Show `round`'s dialog here: the folder it opens in; accepted when
/// Windows' was (the path chosen as there), else cancelled.
fn show(ctx: &ApiContext, memory: &mut Memory, round: &Round) -> String {
    let before = round.current.as_bytes().to_vec();
    ctx.shared.borrow_mut().current_dir = before.clone();
    ctx.shared.borrow_mut().program_path = format!("C:\\Probe\\fd2314-{}.exe", round.program).into_bytes();
    ofn(memory, true, &round.file, &round.initial_dir, 1);
    if round.item {
        set_flags(memory, OFN_EXPLORER | OFN_HIDEREADONLY);
        let client = round.guid.map(guid);
        if let (true, Some(client)) = (round.clear, client) {
            filedlg_kept::clear(ctx, &Client::Guid(client));
        }
        listen_as(ctx, OFN, hear, 7, ItemAsk { client, folder: round.folder.clone(), default_folder: round.default_folder.clone() });
    } else {
        set_flags(memory, round.flags);
        if round.flags & OFN_ENABLEHOOK != 0 {
            View::new(memory, &OPENFILENAME, OFN).set(memory, 18, HOOK);
        }
    }
    let request = read_request(ctx, memory, OFN, round.save, true);
    let (dialog, _) = open(ctx, memory, &request, 0).unwrap();
    let shown = folder(ctx, dialog).unwrap();
    if let Some(chosen) = &round.chosen {
        accept(ctx, memory, dialog);
        let choice = finish(ctx, dialog).unwrap_or_else(|| panic!("{}: nothing chosen", round.name));
        assert_eq!(&choice.paths, &[chosen.clone()], "{}: the path chosen", round.name);
        // (GetOpenFileName puts the current directory back with
        // OFN_NOCHANGEDIR.)
        if round.flags & OFN_NOCHANGEDIR != 0 {
            ctx.shared.borrow_mut().current_dir = before;
        }
        if let Some(after) = &round.current_after {
            assert_eq!(String::from_utf8_lossy(&ctx.shared.borrow().current_dir), *after, "{}: the current directory", round.name);
        }
    } else {
        finish(ctx, dialog);
    }
    user::destroy_window(ctx, memory, dialog);
    shown
}

/// Every dialog of the measurement opens in the folder Windows' did, for
/// 32- and 64-bit programs: an item dialog in Documents the first time,
/// then where a file was last chosen (by the program; under a client
/// GUID by any program; never where a dialog was only cancelled), in
/// SetFolder's whatever was kept and in SetDefaultFolder's only while
/// nothing is; GetOpenFileName / GetSaveFileName in the folder lpstrFile
/// names, in lpstrInitialDir, where a file was last chosen, in the
/// current directory when it holds a file of the type, else in Documents
/// - a hooked dialog keeping its own last folder and following it when
/// the program gives its first lpstrInitialDir again.
#[test]
fn every_dialog_opens_in_the_folder_windows_opened_it_in() {
    let all = rounds();
    assert_eq!(all.len(), 77, "the rounds kept");
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        let documents = probe_drive(&ctx, &drive);
        let mut program = String::new();
        for round in &all {
            if round.program != program || round.name.starts_with("h10 ") {
                // Another program, or the same one started again.
                program = round.program.clone();
                *ctx.shared.borrow_mut().ext.get_mut::<InitialDirs>() = InitialDirs::None;
            }
            let shown = show(&ctx, &mut memory, round);
            let windows = round.shown.replace(DOCUMENTS, &documents);
            assert_eq!(shown, windows, "ptr {ptr}, round {}: {round:?}", round.name);
        }
    }
}

/// What the rounds say, in short (so that a change of the kept lines
/// that loses a case is seen).
#[test]
fn the_kept_rounds_hold_each_case() {
    let all = rounds();
    let shown = |name: &str| all.iter().find(|r| r.name.starts_with(name)).unwrap_or_else(|| panic!("no round {name}")).shown.clone();
    assert_eq!(shown("f1 "), DOCUMENTS, "an item dialog's first time");
    assert_eq!(shown("f3 "), "C:\\fd2314\\a", "where a file was chosen");
    assert_eq!(shown("f6 "), "C:\\fd2314\\a", "not where a dialog was cancelled");
    assert_eq!((shown("f9 "), shown("f10 ")), ("C:\\fd2314\\b".into(), "C:\\fd2314\\c".into()), "SetDefaultFolder, SetFolder");
    assert_eq!((shown("f12 "), shown("f14 "), shown("f16 "), shown("f17 ")), (DOCUMENTS.into(), "C:\\fd2314\\a".into(), DOCUMENTS.into(), "C:\\fd2314\\b".into()));
    assert_eq!((shown("f20 "), shown("g1 "), shown("g2 ")), (DOCUMENTS.into(), DOCUMENTS.into(), "C:\\fd2314\\c".into()), "ClearClientData; another program");
    assert_eq!((shown("c1 "), shown("d1 "), shown("c3 ")), ("C:\\fd2314\\cwd-txt".into(), DOCUMENTS.into(), "C:\\fd2314\\a".into()));
    assert_eq!((shown("c12 "), shown("e6 "), shown("e10 ")), (DOCUMENTS.into(), "C:\\fd2314\\a".into(), "C:\\fd2314\\cwd-txt".into()), "who shares a folder");
    assert_eq!((shown("h3 "), shown("h5 "), shown("h6 "), shown("i3 "), shown("i4 ")), ("C:\\fd2314\\a".into(), "C:\\fd2314\\c".into(), "C:\\fd2314\\b".into(), "C:\\fd2314\\b".into(), "C:\\fd2314\\a".into()));
    assert_eq!((shown("j3 "), shown("j6 ")), ("C:\\fd2314\\b".into(), "C:\\fd2314\\a".into()), "without a hook lpstrInitialDir always counts");
}

/// An old-style dialog (a hook without OFN_EXPLORER) keeps none and
/// opens where it did: in lpstrInitialDir, else the current directory.
#[test]
fn an_old_style_dialog_opens_in_the_current_directory() {
    let (ctx, drive) = context();
    let mut memory = Memory::new(4);
    probe_drive(&ctx, &drive);
    let old = Round { name: "old".into(), program: "old".into(), current: "C:\\fd2314\\cwd-empty".into(), flags: OFN_ENABLEHOOK, ..Round::default() };
    assert_eq!(show(&ctx, &mut memory, &old), "C:\\fd2314\\cwd-empty");
    let chosen = Round { file: "C:\\fd2314\\a\\one.txt".into(), chosen: Some("C:\\fd2314\\a\\one.txt".into()), ..old.clone() };
    assert_eq!(show(&ctx, &mut memory, &chosen), "C:\\fd2314\\a");
    assert_eq!(show(&ctx, &mut memory, &old), "C:\\fd2314\\cwd-empty", "nothing kept");
    assert_eq!(show(&ctx, &mut memory, &Round { initial_dir: "C:\\fd2314\\b".into(), ..old.clone() }), "C:\\fd2314\\b");
}
