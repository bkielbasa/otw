//! Tests of Look in, of what the hook hears as the dialog goes up, of
//! the places' answers and of Date modified (#2408): Windows' own dialog
//! walked through its folders (`testdata/filedlg2408-windows.txt`,
//! groups lookin and more, printed by
//! `scripts/windows-oracle/filedlg2408.c`), replayed step by step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2408-windows.txt");
const BUFFER: u32 = 0x4_8000;

/// One thing done to Windows' dialog (the first: it came up) and what
/// was printed after it.
#[derive(Default)]
struct Step {
    action: &'static str,
    /// The codes of the WM_NOTIFYs the hook heard.
    codes: Vec<i32>,
    /// The folder's parsing name.
    folder: Option<&'static str>,
    /// Look in: the row shown, its index, how many rows.
    look: Option<(&'static str, usize, usize)>,
    /// Look in's rows when they were printed: (name, depth).
    rows: Vec<(&'static str, usize)>,
    /// The folder's item ID list.
    ids: Option<Vec<u8>>,
    /// CDM_GETFILEPATH and CDM_GETSPEC asked there: ("x.txt" typed, the
    /// path's answer and text, the name's answer).
    asked: Vec<(bool, i32, &'static str, u32)>,
    /// The list's selected item.
    selected: Option<&'static str>,
}

fn quoted(line: &'static str, after: &str) -> &'static str {
    line[line.find(after).unwrap() + after.len()..].split('"').nth(1).unwrap()
}

fn number(line: &str, after: &str) -> i64 {
    line[line.find(after).unwrap() + after.len()..].split(|c: char| !(c.is_ascii_digit() || c == '-')).next().unwrap().parse().unwrap()
}

fn group(name: &str) -> impl Iterator<Item = &'static str> {
    let first = format!("group {name}:");
    WINDOWS.lines().skip_while(move |l| !l.starts_with(&first)).skip(1).take_while(|l| !l.starts_with("end of group"))
}

/// The steps of a group, in order.
fn steps(name: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in group(name) {
        let text = line.trim_start();
        if line.starts_with("round ") || line.starts_with("  WM_COMMAND ") || line.starts_with("  File name ") || line.starts_with("  Backspace ") || line.starts_with("  WM_KEYDOWN ") {
            steps.push(Step { action: text, ..Step::default() });
            continue;
        }
        let step = steps.last_mut().unwrap();
        if text.starts_with("the hook: WM_NOTIFY code ") {
            step.codes.push(number(text, "code ") as i32);
        } else if text.contains(": CDM_GETFOLDERPATH=") {
            step.folder = Some(quoted(text, "parsing name "));
        } else if text.contains(": Look in \"") {
            step.look = Some((quoted(text, ": Look in "), number(text, ", item ") as usize, number(text, " of ") as usize));
        } else if text.starts_with("Look in ") {
            step.rows.push((quoted(text, ": "), (number(text, "drawn from ") as usize - 3) / 10));
        } else if text.contains("the item ID list's bytes: ") {
            step.ids = Some(text.rsplit(": ").next().unwrap().split(' ').map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect());
        } else if text.starts_with("in the place, ") {
            step.asked.push((text.contains("x.txt typed"), number(text, "CDM_GETFILEPATH=") as i32, quoted(text, "CDM_GETFILEPATH="), number(text, "CDM_GETSPEC=") as u32));
        } else if text.starts_with("item ") && text.ends_with("state 0003") {
            step.selected = Some(quoted(text, ": "));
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

/// The test's user's folders for the runner's, and the probe's folders
/// in them.
struct User {
    desktop: String,
    documents: String,
    profile: String,
}

impl User {
    fn new(ctx: &ApiContext, drive: &crate::win32::crt::TestDir) -> User {
        for folder in ["fd2408/a/deep", "fd2408/a/other", "fd2408/b/c/d"] {
            std::fs::create_dir_all(drive.join(folder)).unwrap();
        }
        // (A user whose profile is where the runner's was.)
        use crate::win32::security::{Sid, Token};
        ctx.shared.borrow_mut().token = Token::user("runneradmin", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\runneradmin", false);
        for csidl in [0x08, 0x0D, 0x27, 0x0E] {
            special(ctx, csidl);
        }
        let user = User { desktop: special(ctx, 0x10), documents: special(ctx, 0x05), profile: special(ctx, 0x28) };
        for folder in [join(&user.desktop, "fd2408sub\\inner"), join(&user.documents, "fd2408doc\\x")] {
            std::fs::create_dir_all(host_folder(ctx, &folder).unwrap()).unwrap();
        }
        user
    }

    /// One of the runner's paths as this user has it.
    fn ours(&self, path: &str) -> String {
        path.replace("C:\\Users\\runneradmin\\Desktop", &self.desktop).replace("C:\\Users\\runneradmin\\Documents", &self.documents).replace("C:\\Users\\runneradmin", &self.profile)
    }

    /// Whether Look in's row `ours` is Windows' row `theirs`: the drive
    /// by its letter (its label is the disk's), the profile by its own
    /// name.
    fn same_row(&self, ours: &str, theirs: &str) -> bool {
        match theirs {
            "Windows (C:)" => ours.ends_with("(C:)"),
            "runneradmin" => self.profile.ends_with(&format!("\\{ours}")),
            _ => ours == theirs,
        }
    }
}

/// A dialog with a hook in C:\fd2408\a, and what its hook hears.
fn hooked(ctx: &ApiContext, memory: &mut Memory) -> (u32, std::rc::Rc<std::cell::RefCell<Vec<i32>>>) {
    ofn(memory, true, "", "C:\\fd2408\\a", 1);
    set_flags(memory, 0x8_0024);
    View::new(memory, &OPENFILENAME, OFN).set(memory, 18, HOOK);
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
    let request = read_request(ctx, memory, OFN, false, true);
    (open(ctx, memory, &request, 0).unwrap().0, heard)
}

/// Do a step's action; false for the round's own line.
fn act(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, user: &User, step: &Step) -> bool {
    if step.action.starts_with("WM_COMMAND ") {
        super::super::command(ctx, memory, hwnd, number(step.action, "WM_COMMAND ") as u32, 0);
    } else if step.action.starts_with("File name ") {
        let path = user.ours(step.action.strip_prefix("File name ").unwrap().strip_suffix(" and IDOK:").unwrap());
        set_file_name(ctx, hwnd, &path);
        super::super::command(ctx, memory, hwnd, 1, 0);
    } else if step.action.starts_with("Backspace ") || step.action.starts_with("WM_KEYDOWN ") {
        super::super::command(ctx, memory, hwnd, bars::UP, 0);
    } else {
        return false;
    }
    true
}

/// Windows' walk of group lookin, for a 32- and a 64-bit program: Look
/// in's rows and how deep each is, the row shown, what the hook hears
/// (the second CDN_FOLDERCHANGE of Up into a folder no dialog had shown
/// too), the places' item ID lists, what CDM_GETFILEPATH and CDM_GETSPEC
/// say in a place, and what a place comes up with selected.
#[test]
fn look_in_is_the_hierarchy_walked() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let user = User::new(&ctx, &drive);
        let mut memory = Memory::new(ptr);
        let (hwnd, heard) = hooked(&ctx, &mut memory);
        let steps = steps("lookin");
        assert_eq!(steps.len(), 31, "the steps kept");
        for step in &steps {
            let what = format!("ptr {ptr}: {}", step.action);
            heard.borrow_mut().clear();
            let acted = act(&ctx, &mut memory, hwnd, &user, step);
            let combo = controls::list_of(&ctx, controls::dialog_item_of(&ctx, hwnd, LOOK_IN_ID));
            let (shown, count) = {
                let shared = ctx.shared.borrow();
                let control = &shared.gui.window(combo).unwrap().control;
                (control.selected as usize, control.items.len())
            };
            let rows = rows(&ctx, hwnd);
            if let Some((name, index, of)) = step.look {
                assert_eq!(count, of, "{what}: {rows:?}");
                assert_eq!(shown, index, "{what}: {rows:?}");
                assert!(user.same_row(&rows[shown].0, name), "{what}: {rows:?}");
            }
            if acted {
                assert_eq!(*heard.borrow(), step.codes, "{what}");
            }
            if let Some(parsing) = step.folder {
                let got = custom_message(&ctx, &mut memory, hwnd, CDM_GETFOLDERPATH, 100, BUFFER).unwrap() as i32;
                if parsing.starts_with("::") {
                    assert_eq!((got, folder(&ctx, hwnd).unwrap().as_str()), (-1, parsing), "{what}");
                } else {
                    assert_eq!(read_text_at(&mut memory, u64::from(BUFFER), true), user.ours(parsing), "{what}");
                }
            }
            if !step.rows.is_empty() {
                assert_eq!(rows.iter().map(|row| row.1).collect::<Vec<_>>(), step.rows.iter().map(|row| row.1).collect::<Vec<_>>(), "{what}: {rows:?}");
                for (ours, theirs) in rows.iter().zip(&step.rows) {
                    assert!(user.same_row(&ours.0, theirs.0), "{what}: {ours:?} for {theirs:?}");
                }
                // (A level is three spaces in the combo box's text.)
                let texts: Vec<String> = ctx.shared.borrow().gui.window(combo).unwrap().control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect();
                assert_eq!(texts, rows.iter().map(|(name, depth)| format!("{}{name}", "   ".repeat(*depth))).collect::<Vec<_>>(), "{what}");
            }
            if let Some(ids) = &step.ids {
                assert_eq!(custom_message(&ctx, &mut memory, hwnd, CDM_GETFOLDERIDLIST, 100, BUFFER), Some(ids.len() as u32), "{what}");
                assert_eq!(memory.read_bytes(BUFFER, ids.len()).unwrap(), *ids, "{what}: the item ID list");
            }
            if let Some(name) = step.selected {
                let lst1 = controls::dialog_item_of(&ctx, hwnd, FILE_LIST_ID);
                let selected = ctx.shared.borrow().gui.window(lst1).unwrap().control.selected;
                let entry = with_state(&ctx, hwnd, |s| usize::try_from(selected).ok().map(|i| (s.entries[i].0.clone(), s.targets[i].clone()))).flatten();
                let (ours, target) = entry.unwrap_or_else(|| panic!("{what}: nothing is selected"));
                assert!(if name.ends_with("(C:)") { target == "C:\\" } else { ours == name }, "{what}: {ours} is selected");
            }
            for &(typed, size, path, spec) in &step.asked {
                set_file_name(&ctx, hwnd, if typed { "x.txt" } else { "" });
                let got = custom_message(&ctx, &mut memory, hwnd, CDM_GETFILEPATH, 100, BUFFER).unwrap() as i32;
                if size < 0 {
                    assert_eq!(got, size, "{what}: typed {typed}");
                } else {
                    let path = user.ours(path);
                    assert_eq!(read_text_at(&mut memory, u64::from(BUFFER), true), path, "{what}: typed {typed}");
                    assert_eq!(got as usize, path.encode_utf16().count() + 1, "{what}: typed {typed}");
                }
                assert_eq!(custom_message(&ctx, &mut memory, hwnd, CDM_GETSPEC, 100, BUFFER), Some(spec), "{what}: typed {typed}");
            }
            set_file_name(&ctx, hwnd, "");
        }
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
        assert!(rows(&ctx, hwnd).is_empty(), "the rows go with the dialog");
    }
}

/// The walk of group more, a program started after group lookin's (the
/// folders that one showed are the user's shown folders here too): Up,
/// and Backspace, into a folder no dialog had shown says
/// CDN_FOLDERCHANGE, CDN_SELCHANGE and CDN_FOLDERCHANGE again; into one
/// that was shown the first two alone, also the second time up the same
/// way.
#[test]
fn up_into_a_folder_not_shown_before_says_so_twice() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let user = User::new(&ctx, &drive);
        let mut memory = Memory::new(ptr);
        for shown in group("lookin").filter(|l| l.contains("the hook: ")).map(|l| quoted(l, "CDM_GETFOLDERPATH=")).filter(|path| !path.is_empty()) {
            seen::mark(&ctx, &user.ours(shown));
        }
        let (hwnd, heard) = hooked(&ctx, &mut memory);
        let steps = steps("more");
        assert_eq!(steps.len(), 23, "the steps kept");
        let mut twice = 0;
        let mut inner = 0;
        for step in &steps {
            let what = format!("ptr {ptr}: {}", step.action);
            // (Not OTW's: the Desktop's folder gone to a second time,
            // which Windows reached as the shell's Desktop then - a
            // shorter item ID list - and took for folders not shown.)
            if step.action.starts_with("File name ") {
                inner = if step.action.contains("fd2408sub\\inner") { inner + 1 } else { inner.min(1) };
            }
            let again = inner == 2 && folder(&ctx, hwnd).unwrap().starts_with(&user.desktop);
            heard.borrow_mut().clear();
            if !act(&ctx, &mut memory, hwnd, &user, step) || again {
                continue;
            }
            assert_eq!(*heard.borrow(), step.codes, "{what}");
            twice += usize::from(step.codes == [-603, -602, -603]);
        }
        assert_eq!(twice, 3, "ptr {ptr}: b\\c, b and fd2408");
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// The folders shown are the user's, the latest first, by their paths
/// without case; a place that is no folder of the disk is always known.
#[test]
fn the_folders_shown_are_kept_for_the_user() {
    let (ctx, _drive) = context();
    assert!(!seen::known(&ctx, "C:\\Dokumenty"));
    seen::mark(&ctx, "C:\\Dokumenty\\");
    seen::mark(&ctx, "C:\\Other");
    seen::mark(&ctx, "C:\\Dokumenty");
    assert!(seen::known(&ctx, "c:\\dokumenty") && seen::known(&ctx, "C:\\Other\\") && !seen::known(&ctx, "C:\\"));
    for place in [shell::DESKTOP, shell::HOME, shell::THIS_PC, shell::LIBRARIES, shell::NETWORK] {
        assert!(seen::known(&ctx, place), "{place}");
    }
}

/// A chain is the Desktop, This PC, the drive and each folder; a new
/// chain's rows go in as the first under the row above them, and what
/// is there stays.
#[test]
fn a_chain_goes_in_first_under_its_parent() {
    let names = |rows: &[Node]| rows.iter().map(|row| format!("{}{}", row.depth, row.name)).collect::<Vec<_>>().join(" ");
    let mut rows = Vec::new();
    let chain = |folder: &str| chain(folder, Some("C:\\Users\\Ż\\Dokumenty"));
    assert_eq!(add(&mut rows, chain("C:\\x\\a")), 4);
    assert_eq!(add(&mut rows, chain(shell::HOME)), 1);
    assert_eq!(add(&mut rows, chain("c:\\X\\b\\")), 5);
    assert_eq!(add(&mut rows, chain("C:\\x")), 4);
    assert_eq!(add(&mut rows, chain("D:\\")), 3);
    assert_eq!(add(&mut rows, chain(shell::DESKTOP)), 0);
    let drive = |letter: char| crate::win32::shellfolder::parsing_name(&format!("{letter}:\\"));
    assert_eq!(names(&rows), format!("0Desktop 1Home 1This PC 2{} 2{} 3x 4b 4a", drive('D'), drive('C')));
    assert_eq!(rows[5].target, "C:\\x");
    // The Documents, without case and whatever their folder is called:
    // under the Desktop, with what is in them.
    assert_eq!(add(&mut rows, chain("c:\\users\\ż\\DOKUMENTY\\a\\b")), 3);
    assert_eq!(names(&rows[..4]), "0Desktop 1Documents 2a 3b");
    assert_eq!((rows[1].target.as_str(), rows[3].target.as_str()), ("C:\\Users\\Ż\\Dokumenty", "C:\\Users\\Ż\\Dokumenty\\a\\b"));
    assert_eq!(add(&mut rows, chain("C:\\Users\\Ż\\Dokumenty\\")), 1);
    // Beside them by name, not in them: by the drive.
    assert_eq!(chain("C:\\Users\\Ż\\Dokumenty2")[1].name, "This PC");
}

/// Up goes to the Desktop from the Documents themselves alone; a drive's
/// root given as Documents is the drive.
#[test]
fn up_from_the_documents_goes_to_the_desktop() {
    let documents = Some("C:\\Users\\u\\Documents");
    assert_eq!(above("c:\\users\\U\\documents\\", documents).as_deref(), Some(shell::DESKTOP));
    assert_eq!(above("C:\\Users\\u\\Documents\\a", documents).as_deref(), Some("C:\\Users\\u\\Documents"));
    assert_eq!(above("C:\\Users\\u", documents).as_deref(), Some("C:\\Users"));
    assert_eq!(above("C:\\Users\\u\\Documents", None).as_deref(), Some("C:\\Users\\u"));
    assert_eq!(above("D:\\", Some("D:\\")).as_deref(), Some(shell::THIS_PC));
    assert_eq!(chain("D:\\a", Some("D:\\"))[1].name, "This PC");
}

/// A Save As in the Documents, gone to by path: Look in has them under
/// the Desktop, the program is told real paths (the folder's, the file
/// chosen), the folders in them are folders as before, and Up leaves for
/// the Desktop. An item dialog there walks the path as before.
#[test]
fn saving_into_the_documents_gives_a_real_path() {
    const FILE: u64 = 0x2_0000;
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let user = User::new(&ctx, &drive);
        let inner = join(&user.documents, "fd2408doc");
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", &inner, 1);
        set_flags(&mut memory, 0x8_0024);
        View::new(&mut memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        memory.hook = Some(Box::new(|_: &mut Memory, _| 0));
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
        let names = |ctx: &ApiContext, hwnd| rows(ctx, hwnd).into_iter().skip_while(|row| row.0 != "Desktop").collect::<Vec<_>>();
        let row = |name: &str, depth: usize| (name.to_string(), depth);
        assert_eq!(names(&ctx, hwnd), [row("Desktop", 0), row("Documents", 1), row("fd2408doc", 2)], "ptr {ptr}");
        super::super::command(&ctx, &mut memory, hwnd, bars::UP, 0);
        assert_eq!(folder(&ctx, hwnd).unwrap(), user.documents, "ptr {ptr}");
        let got = custom_message(&ctx, &mut memory, hwnd, CDM_GETFOLDERPATH, 100, BUFFER).unwrap() as usize;
        assert_eq!((got, read_text_at(&mut memory, u64::from(BUFFER), true)), (user.documents.encode_utf16().count() + 1, user.documents.clone()), "ptr {ptr}");
        super::super::command(&ctx, &mut memory, hwnd, bars::UP, 0);
        assert_eq!(folder(&ctx, hwnd).unwrap(), user.desktop, "ptr {ptr}: the Desktop");
        set_file_name(&ctx, hwnd, &inner);
        super::super::command(&ctx, &mut memory, hwnd, 1, 0);
        set_file_name(&ctx, hwnd, "note");
        super::super::command(&ctx, &mut memory, hwnd, 1, 0);
        assert_eq!(read_text_at(&mut memory, FILE, true), join(&inner, "note.txt"), "ptr {ptr}");
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);

        // Without a hook or template: an item dialog (new-style).
        ofn(&mut memory, true, "", &user.documents, 1);
        set_flags(&mut memory, 0x8_0000);
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
        assert_eq!(names(&ctx, hwnd)[1], row("This PC", 1), "ptr {ptr}: {:?}", rows(&ctx, hwnd));
        super::super::command(&ctx, &mut memory, hwnd, bars::UP, 0);
        assert_eq!(folder(&ctx, hwnd).unwrap(), user.profile, "ptr {ptr}");
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// Date modified is the user's short date and short time of the file's
/// time in their zone: the four files of the probe (their times set by
/// it, the runner's zone UTC, its formats M/d/yyyy and h:mm tt) read as
/// on Windows, whose text has marks of direction that are not shown.
#[test]
fn date_modified_is_the_short_date_and_time() {
    use crate::win32::clock::format::{ClockFormat, DateOrder};
    let lines: Vec<&str> = group("lookin").collect();
    assert!(lines.iter().any(|l| l.contains("the user's short date \"M/d/yyyy\" short time \"h:mm tt\"")));
    assert!(WINDOWS.lines().any(|l| l.starts_with("group lookin:") && l.contains("time zone bias 0 minutes")));
    let format = ClockFormat { twelve_hour: true, order: DateOrder::MonthDayYear, first_day: None, week_rule: None };
    let zone = crate::win32::clock::zone::utc();
    // (As the probe set them: year, month, day, hour, minute; second 9.)
    let files = [("night", (2025, 12, 31, 0, 30)), ("noon", (2025, 1, 2, 12, 0)), ("one", (2024, 3, 5, 14, 7)), ("two", (2023, 11, 30, 9, 5))];
    for (name, (year, month, day, hour, minute)) in files {
        let line = lines.iter().find(|l| l.contains(&format!("\"{name}\": "))).unwrap_or_else(|| panic!("no line of {name}"));
        let units: Vec<u16> = line.rsplit("units ").next().unwrap().split(' ').map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect();
        assert!(units.contains(&0x200E) && units.contains(&0x200F), "{name}: Windows' marks");
        let theirs = String::from_utf16(&units.into_iter().filter(|unit| !matches!(unit, 0x200E | 0x200F)).collect::<Vec<_>>()).unwrap();
        let seconds = crate::win32::clock::days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + 9;
        assert_eq!(view::modified_shown(&format, &zone, seconds * 1_000_000), theirs, "{name}");
    }
    // (Another zone: the file's time there.)
    let warsaw = crate::win32::clock::zone::find("Central European Standard Time").unwrap();
    let noon = (crate::win32::clock::days_from_civil(2025, 1, 2) * 86_400 + 12 * 3600) * 1_000_000;
    assert_eq!(view::modified_shown(&format, &warsaw, noon), "1/2/2025 1:00 PM");
    let day_first = ClockFormat { twelve_hour: false, order: DateOrder::DayMonthYear, first_day: None, week_rule: None };
    assert_eq!(view::modified_shown(&day_first, &zone, noon), view::modified_shown(&day_first, &zone, noon + 59_000_000));
}
