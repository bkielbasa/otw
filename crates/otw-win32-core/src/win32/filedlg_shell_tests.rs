//! Tests of the file dialog's places that are no folders of the disk
//! (#2361): Windows' own dialog walked through them
//! (`testdata/filedlg2361-windows.txt`, group places, printed by
//! `scripts/windows-oracle/filedlg2361.c`), replayed step by step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2361-windows.txt");
const BUFFER: u32 = 0x4_8000;

/// One thing done to Windows' dialog and what was printed after it.
struct Step {
    /// The line that says what was done.
    action: &'static str,
    /// The codes of the WM_NOTIFYs the hook heard.
    codes: Vec<i32>,
    /// CDM_GETFOLDERPATH's and CDM_GETFOLDERIDLIST's answers, the
    /// folder's parsing name.
    folder: Option<(i32, u32, &'static str)>,
    /// The list's items printed: (index, name, selected).
    items: Vec<(usize, &'static str, bool)>,
    /// How many items the list has.
    count: Option<usize>,
    /// The places' and the toolbar's (command, state).
    places: Vec<(u32, u32)>,
    toolbar: Vec<(u32, u32)>,
}

fn quoted(line: &'static str, after: &str) -> &'static str {
    line[line.find(after).unwrap() + after.len()..].split('"').nth(1).unwrap()
}

fn number(line: &str, after: &str) -> i64 {
    line[line.find(after).unwrap() + after.len()..].split(|c: char| !(c.is_ascii_digit() || c == '-')).next().unwrap().parse().unwrap()
}

fn states(line: &str) -> Vec<(u32, u32)> {
    line.split(": ").nth(1).unwrap().split_whitespace().map(|pair| pair.split_once('=').unwrap()).map(|(command, state)| (command.parse().unwrap(), u32::from_str_radix(state, 16).unwrap())).collect()
}

/// The steps of group places, in order.
fn steps() -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in WINDOWS.lines().skip_while(|l| !l.starts_with("group places")).take_while(|l| !l.starts_with("end of group")) {
        let text = line.trim_start();
        if line.starts_with("  WM_COMMAND ") || line.starts_with("  File name ") || line.starts_with("  x.txt typed") {
            steps.push(Step { action: text, codes: Vec::new(), folder: None, items: Vec::new(), count: None, places: Vec::new(), toolbar: Vec::new() });
            continue;
        }
        let Some(step) = steps.last_mut() else {
            continue;
        };
        if text.starts_with("the hook: WM_NOTIFY code ") {
            step.codes.push(number(text, "code ") as i32);
        } else if text.contains("CDM_GETFOLDERPATH=") {
            step.folder = Some((number(text, "CDM_GETFOLDERPATH=") as i32, number(text, "CDM_GETFOLDERIDLIST=") as u32, quoted(text, "parsing name ")));
        } else if text.starts_with("item ") {
            step.items.push((number(text, "item ") as usize, quoted(text, ": "), text.ends_with("state 0003")));
        } else if text.contains(" items in the list") {
            step.count = Some(number(text, ": ") as usize);
        } else if text.starts_with("places states: ") {
            step.places = states(text);
        } else if text.starts_with("toolbar states: ") {
            step.toolbar = states(text);
        }
    }
    steps
}

/// A special folder of the test's user, made if it is not there.
fn special(ctx: &ApiContext, csidl: u32) -> String {
    let path = unicode::special_folder(ctx, csidl).unwrap();
    std::fs::create_dir_all(host_folder(ctx, &path).unwrap()).unwrap();
    path
}

/// The names of the dialog's entries, and the one selected.
fn listed(ctx: &ApiContext, dialog: u32) -> (Vec<String>, Option<usize>) {
    let names = with_state(ctx, dialog, |s| s.entries.iter().map(|e| e.0.clone()).collect()).unwrap();
    let lst1 = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let selected = ctx.shared.borrow().gui.window(lst1).map(|w| w.control.selected).unwrap();
    (names, usize::try_from(selected).ok())
}

/// Windows' walk through the places, replayed for a 32- and a 64-bit
/// program with a hook: what each place lists, what CDM_GETFOLDERPATH and
/// CDM_GETFOLDERIDLIST say there, which buttons are greyed and checked,
/// where Up goes and what it leaves selected, and the CDN_FOLDERCHANGE
/// (-603) and CDN_SELCHANGE (-602) the hook hears.
#[test]
fn the_places_are_windows_places() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        for folder in ["fd2361/a/deep", "fd2361/a/other"] {
            std::fs::create_dir_all(drive.join(folder)).unwrap();
        }
        for file in ["big.txt", "one.txt", "two.txt"] {
            std::fs::write(drive.join("fd2361/a").join(file), b"x").unwrap();
        }
        let desktop = special(&ctx, 0x10);
        for csidl in [0x05, 0x0D, 0x27, 0x0E] {
            special(&ctx, csidl);
        }
        let profile = special(&ctx, 0x28);
        std::fs::create_dir_all(host_folder(&ctx, &join(&profile, "Downloads")).unwrap()).unwrap();
        std::fs::create_dir_all(host_folder(&ctx, &join(&desktop, "fd2361sub")).unwrap()).unwrap();
        // (The runner's paths, as the test's user has them.)
        let ours = |path: &str| path.replace("C:\\Users\\runneradmin\\Desktop", &desktop).replace("C:\\Users\\runneradmin", &profile);

        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "C:\\fd2361\\a", 1);
        set_flags(&mut memory, 0x8_0024);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        {
            let heard = heard.clone();
            memory.hook = Some(Box::new(move |memory: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
                if msg == WM_NOTIFY {
                    heard.borrow_mut().push(memory.read_u32(lparam + 2 * memory.ptr).unwrap() as i32);
                }
                0
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;

        let steps = steps();
        assert_eq!(steps.len(), 19, "the steps kept");
        for step in &steps {
            let what = format!("ptr {ptr}: {}", step.action);
            heard.borrow_mut().clear();
            if step.action.starts_with("WM_COMMAND ") {
                super::super::command(&ctx, &mut memory, hwnd, number(step.action, "WM_COMMAND ") as u32, 0);
                // (Up into the Desktop folder and into the profile, which
                // no dialog had shown: a second CDN_FOLDERCHANGE, #2408.)
                assert_eq!(*heard.borrow(), step.codes, "{what}");
            } else if step.action.starts_with("File name ") {
                let path = ours(step.action.strip_prefix("File name ").unwrap().strip_suffix(" and IDOK:").unwrap());
                set_file_name(&ctx, hwnd, &path);
                super::super::command(&ctx, &mut memory, hwnd, 1, 0);
            } else {
                // "x.txt" typed in This PC: the drive selected is the
                // file's path.
                set_file_name(&ctx, hwnd, "x.txt");
                assert_eq!(custom_message(&ctx, &mut memory, hwnd, CDM_GETFILEPATH, 100, BUFFER), Some(number(step.action, "CDM_GETFILEPATH=") as u32), "{what}");
                assert_eq!(read_text_at(&mut memory, u64::from(BUFFER), true), quoted(step.action, "CDM_GETFILEPATH="), "{what}");
                assert_eq!(custom_message(&ctx, &mut memory, hwnd, CDM_GETSPEC, 100, BUFFER), Some(number(step.action, "CDM_GETSPEC=") as u32), "{what}");
                continue;
            }
            let Some((path_size, list_size, parsing)) = step.folder else {
                continue;
            };
            let got = custom_message(&ctx, &mut memory, hwnd, CDM_GETFOLDERPATH, 100, BUFFER).unwrap();
            let place = parsing.starts_with("::");
            if place {
                assert_eq!((got as i32, path_size), (-1, -1), "{what}");
                assert_eq!(folder(&ctx, hwnd).unwrap(), parsing, "{what}");
            } else {
                assert_eq!(read_text_at(&mut memory, u64::from(BUFFER), true), ours(parsing), "{what}");
                assert_eq!(got as usize, ours(parsing).encode_utf16().count() + 1, "{what}");
            }
            // (A place's list and the Desktop's are of Windows' sizes; a
            // folder's follows its path.)
            let ids = custom_message(&ctx, &mut memory, hwnd, CDM_GETFOLDERIDLIST, 0, 0).unwrap();
            if list_size <= 22 {
                assert_eq!(ids, list_size, "{what}");
            } else {
                assert!(ids > 2 && ids != 22, "{what}: {ids}");
            }
            let (names, selected) = listed(&ctx, hwnd);
            let this_pc = parsing == THIS_PC;
            if place && !this_pc {
                assert_eq!(Some(names.len()), step.count, "{what}: {names:?}");
            }
            for &(index, name, is_selected) in &step.items {
                if is_selected && this_pc {
                    assert_eq!(selected, Some(index), "{what}: the first drive is selected");
                } else if is_selected {
                    assert_eq!(selected.map(|i| names[i].as_str()), Some(name), "{what}: {names:?}");
                } else if place && !this_pc {
                    assert_eq!(names[index], name, "{what}");
                }
            }
            if step.action.starts_with("WM_COMMAND ") && !step.codes.contains(&-602) {
                assert_eq!(selected, None, "{what}: nothing is selected");
            }
            assert_eq!(bars::states(&ctx, hwnd), (step.places.clone(), step.toolbar.clone()), "{what}");
        }
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// Where Up goes: a folder's parent; This PC from a drive's root; the
/// Desktop from the other places; nowhere from the Desktop.
#[test]
fn up_goes_through_this_pc_to_the_desktop() {
    assert_eq!(above("C:\\a\\b").as_deref(), Some("C:\\a"));
    assert_eq!(above("C:\\a").as_deref(), Some("C:\\"));
    assert_eq!(above("C:\\a\\").as_deref(), Some("C:\\"));
    assert_eq!(above("C:\\").as_deref(), Some(THIS_PC));
    for place in [HOME, LIBRARIES, THIS_PC, NETWORK] {
        assert_eq!(above(place).as_deref(), Some(DESKTOP), "{place}");
    }
    assert_eq!(above(DESKTOP), None);
}

/// A place's item ID list is one item of 20 bytes with its GUID and the
/// terminator (22 bytes, as CDM_GETFOLDERIDLIST said on Windows); the
/// Desktop's the terminator alone.
#[test]
fn a_place_is_one_item_with_its_guid() {
    let list = id_list(THIS_PC);
    assert_eq!(list.len(), 22);
    assert_eq!(list[..3], [20, 0, 0x1F]);
    // (The byte after the kind is each place's own, #2408.)
    assert_eq!([HOME, THIS_PC, LIBRARIES, NETWORK].map(|place| id_list(place)[3]), [0x40, 0x50, 0x54, 0x58]);
    // {20D04FE0-3AEA-1069-A2D8-08002B30309D} in memory order.
    assert_eq!(list[4..20], [0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8, 0x08, 0x00, 0x2B, 0x30, 0x30, 0x9D]);
    assert_eq!(list[20..], [0, 0]);
    assert_eq!(id_list(DESKTOP), [0, 0]);
}

/// In a place that is no folder of the disk a name typed says nothing
/// (the dialog stays, and stays there); a whole path is gone to.
#[test]
fn a_name_typed_in_a_place_is_no_file() {
    let (ctx, drive) = context();
    std::fs::create_dir_all(drive.join("fd2361/a")).unwrap();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\fd2361", 1);
    set_flags(&mut memory, 0x8_0024);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
    super::super::command(&ctx, &mut memory, hwnd, bars::PLACE_FIRST + 4, 0);
    assert_eq!(folder(&ctx, hwnd).unwrap(), NETWORK);
    // (New Folder is greyed there, and makes nothing.)
    super::super::command(&ctx, &mut memory, hwnd, bars::NEW_FOLDER, 0);
    set_file_name(&ctx, hwnd, "x.txt");
    super::super::command(&ctx, &mut memory, hwnd, 1, 0);
    assert_eq!(folder(&ctx, hwnd).unwrap(), NETWORK);
    assert!(user::is_window(&ctx, hwnd) && state(&ctx, hwnd).is_some(), "the dialog is still up");
    set_file_name(&ctx, hwnd, "C:\\fd2361\\a");
    super::super::command(&ctx, &mut memory, hwnd, 1, 0);
    assert_eq!(folder(&ctx, hwnd).unwrap(), "C:\\fd2361\\a");
    finish(&ctx, hwnd);
    user::destroy_window(&ctx, &mut memory, hwnd);
}
