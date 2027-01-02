//! The Open with picker (#2441): its list and what its answers do, for a
//! file and for a link, asked by the shell and by a program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::open_with::{self, Picker};
use crate::win32::{assoc_defaults, registry};

const HKLM: &str = "HKEY_LOCAL_MACHINE";
const EDITOR: &str = "C:\\Program Files\\Editor\\EDIT.EXE";
const POCKET: &str = "C:\\Program Files\\Pocket\\pocket.exe";

/// A program on the test's drive.
fn program(f: &Fixture, path: &str) {
    let file = disk(f, &path[3..].replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, b"MZ").unwrap();
}

/// An editor that registered as an application (`Applications\EDIT.EXE`)
/// and for no kind of file.
pub(super) fn editor(f: &Fixture) {
    program(f, EDITOR);
    registry::set_string(&format!("{HKLM}\\SOFTWARE\\Classes\\Applications\\EDIT.EXE\\shell\\open\\command"), "", format!("\"{EDITOR}\" \"%1\"").as_bytes());
}

/// A mail program registered the old way: a client of `Clients\Mail` with
/// a `mailto` command, no capabilities and no class.
pub(super) fn pocket_mail(f: &Fixture) {
    program(f, POCKET);
    let client = format!("{HKLM}\\Software\\Clients\\Mail\\Pocket Mail");
    registry::set_string(&client, "", b"Pocket Mail");
    registry::set_string(&format!("{client}\\Protocols\\mailto\\shell\\open\\command"), "", format!("\"{POCKET}\" /mailto \"%1\"").as_bytes());
}

fn document(f: &Fixture, name: &str) -> VolPath {
    std::fs::write(disk(f, &format!("My Documents/{name}")), b"text").unwrap();
    parse_path(&format!("C:\\My Documents\\{name}"))
}

/// The picker's row of the program at `path` is highlighted, by the keys.
pub(super) fn highlight(f: &mut Fixture, path: &str) {
    let picker = f.shell.open_with_picker().expect("the picker");
    let at = picker.choices.iter().position(|c| c.program().eq_ignore_ascii_case(path)).unwrap_or_else(|| panic!("{path} among {:?}", picker.choices));
    press(&mut f.shell, Key::Home);
    for _ in 0..at {
        press(&mut f.shell, Key::Down);
    }
    let picker = f.shell.open_with_picker().unwrap();
    assert_eq!(picker.selected, at);
    assert!(picker.scroll <= at && at < picker.scroll + open_with::SHOWN, "the row highlighted is shown");
}

#[test]
fn a_file_nothing_opens_asks_which_program_and_the_answer_is_kept() {
    let mut f = fixture("open-with-file");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    let plan = document(&f, "plan.zzz");
    assert!(assoc_defaults::current(".zzz", &hkcu).is_none());
    f.shell.open_path(plan.clone(), 0);
    assert!(f.shell.take_launch().is_none(), "asked first");
    assert_eq!(f.shell.dialog_title(), Some("Open with"));
    let picker = f.shell.open_with_picker().expect("the picker");
    assert_eq!((picker.target.as_str(), picker.kind.as_deref()), ("C:\\My Documents\\plan.zzz", Some(".zzz")));
    assert_eq!(picker.registered, 0, "no program registered for the kind: the programs installed are listed");
    assert!(picker.exec && picker.always && picker.shows_always(), "nothing opens it: the answer is for the kind");
    assert_eq!(picker.always_label(), "&Always use this program to open .zzz files");
    let text = f.shell.dialog.as_ref().unwrap().lines.join(" ");
    assert!(text.contains("How do you want to open this?") && text.contains("plan.zzz"), "{text}");
    // Painted: the rows, the App Center line and the box inside the
    // dialog, over its buttons.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let (rows, link, tick) = f.shell.open_with_rects().unwrap();
    let frame = f.shell.dialog.as_ref().unwrap().rect;
    let ok = f.shell.dialog_button_rect("OK").unwrap();
    assert!(!rows.is_empty() && rows.len() <= open_with::SHOWN);
    assert!(rows.iter().chain([&link, &tick]).all(|r| frame.contains(r.left, r.top) && r.bottom <= ok.top), "{rows:?} {link:?} {tick:?} in {frame:?}");
    assert!(link.top >= rows.last().unwrap().bottom && tick.top >= link.bottom);
    // The editor, OK: it opens the file, and .zzz files from now on.
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    let launch = f.shell.take_launch().expect("the editor starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Editor\\EDIT.EXE", "\"C:\\My Documents\\plan.zzz\""));
    assert!(assoc_defaults::current(".zzz", &hkcu).is_some_and(|now| now.program().eq_ignore_ascii_case(EDITOR)));
    f.shell.open_path(plan, 0);
    assert!(f.shell.dialog.is_none(), "not asked again");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Editor\\EDIT.EXE");
}

#[test]
fn without_always_the_program_opens_the_file_this_once() {
    let mut f = fixture("open-with-once");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    let plan = document(&f, "plan.yyy");
    f.shell.open_path(plan.clone(), 0);
    let (_, _, tick) = f.shell.open_with_rects().unwrap();
    click(&mut f.shell, center(tick));
    assert!(!f.shell.open_with_picker().unwrap().always);
    // Space ticks it too, and unticks it.
    press(&mut f.shell, Key::Char(' '));
    assert!(f.shell.open_with_picker().unwrap().always);
    press(&mut f.shell, Key::Char(' '));
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().expect("the editor starts").path, "\\Program Files\\Editor\\EDIT.EXE");
    assert!(assoc_defaults::current(".yyy", &hkcu).is_none(), "no choice kept");
    // Asked again the next time; Cancel and Escape open nothing.
    f.shell.open_path(plan.clone(), 0);
    assert!(f.shell.open_with_picker().is_some());
    let cancel = f.shell.dialog_button_rect("Cancel").unwrap();
    click(&mut f.shell, center(cancel));
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none());
    f.shell.open_path(plan.clone(), 0);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none());
    // Shift+Tab from the list chooses Cancel, which Enter and Space then
    // press; Up and Down stay the list's (#3012, #3019).
    let shift = Mods { shift: true, ..Mods::default() };
    for answer in [Key::Enter, Key::Char(' ')] {
        f.shell.open_path(plan.clone(), 0);
        f.shell.key(Key::Tab, shift);
        press(&mut f.shell, Key::Down);
        press(&mut f.shell, answer);
        assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none(), "{answer:?} is Cancel");
    }
    assert!(assoc_defaults::current(".yyy", &hkcu).is_none());
    f.shell.open_path(plan, 0);
    f.shell.key(Key::Tab, shift);
    press(&mut f.shell, Key::Left);
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().is_some(), "back on OK");
}

/// #3019: Tab and Shift+Tab go round the list, the App Center line, the
/// "Always" box (when shown), OK and Cancel; Space and Enter act on the
/// stop or chosen button.
#[test]
fn tab_and_shift_tab_go_round_the_list_app_center_check_box_and_buttons() {
    use crate::win32::explorer::{ask, Request};
    let mut f = fixture("open-with-tab");
    editor(&f);
    program(&f, "C:\\Program Files\\App Center\\app-center-gui.exe");
    let hkcu = f.shell.user_hkcu();
    let plan = document(&f, "plan.yyy");
    let shift = Mods { shift: true, ..Mods::default() };
    let paint = |f: &Fixture| {
        let mut s = Surface::new(1024, 700, 24);
        f.shell.paint(&mut s, Layer::Top, &[]);
        s
    };
    let button_chosen = |f: &Fixture| -> Vec<&'static str> {
        let s = paint(f);
        ["OK", "Cancel"]
            .into_iter()
            .filter(|label| {
                let r = f.shell.dialog_button_rect(label).unwrap();
                s.get(r.left + 5, r.top + 5) == Some(theme::accent_strong())
            })
            .collect()
    };

    f.shell.open_path(plan.clone(), 0);
    let (rows, link, check) = f.shell.open_with_rects().unwrap();
    // List -> App Center -> Always -> OK -> Cancel -> List.
    assert_eq!(paint(&f).get(rows[0].left + 6, rows[0].top + 2), Some(theme::accent()), "list focused");
    assert_eq!(button_chosen(&f), ["OK"]);

    press(&mut f.shell, Key::Tab);
    assert_eq!(paint(&f).get(link.left + 6, link.top), Some(theme::accent()), "App Center focused");
    assert!(button_chosen(&f).is_empty(), "Enter will open the App Center, not OK");

    press(&mut f.shell, Key::Tab);
    assert_eq!(paint(&f).get(check.left + 6, check.top), Some(theme::accent()), "Always box focused");
    assert_eq!(button_chosen(&f), ["OK"]);
    assert!(f.shell.open_with_picker().unwrap().always);
    press(&mut f.shell, Key::Char(' '));
    assert!(!f.shell.open_with_picker().unwrap().always, "Space unticks Always");

    press(&mut f.shell, Key::Tab);
    assert_ne!(paint(&f).get(check.left + 6, check.top), Some(theme::accent()));
    assert_eq!(button_chosen(&f), ["OK"]);

    press(&mut f.shell, Key::Tab);
    assert_eq!(button_chosen(&f), ["Cancel"]);

    press(&mut f.shell, Key::Tab);
    assert_eq!(paint(&f).get(rows[0].left + 6, rows[0].top + 2), Some(theme::accent()), "back on the list");
    assert_eq!(button_chosen(&f), ["OK"]);

    // Shift+Tab walks backward: Cancel -> OK -> Always -> App Center, where
    // Enter opens the App Center; Space there does too.
    for answer in [Key::Enter, Key::Char(' ')] {
        f.shell.open_path(plan.clone(), 0);
        press(&mut f.shell, Key::Tab);
        press(&mut f.shell, answer);
        assert!(f.shell.dialog.is_none());
        assert!(f.shell.take_launch().expect("the App Center").path.ends_with("app-center-gui.exe"), "{answer:?}");
    }
    assert!(assoc_defaults::current(".yyy", &hkcu).is_none());

    // Without the "Always" box (a file with no extension): List -> App
    // Center -> OK -> Cancel -> List.
    crate::win32::prompt::attach_host();
    assert!(ask(Request::OpenWith { file: "C:\\My Documents\\README".into(), exec: true }));
    f.shell.poll_prompts();
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    assert_eq!(button_chosen(&f), ["OK"]);
    press(&mut f.shell, Key::Tab);
    assert_eq!(button_chosen(&f), ["Cancel"]);
    f.shell.key(Key::Tab, shift);
    assert_eq!(button_chosen(&f), ["OK"]);
    press(&mut f.shell, Key::Escape);

    // With no programs listed: opens on OK, and Shift+Tab reaches the App
    // Center line.
    f.shell.open_url("mailto:ann@example.com", false);
    assert_eq!(button_chosen(&f), ["OK"]);
    f.shell.key(Key::Tab, shift);
    assert!(button_chosen(&f).is_empty());
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().expect("the App Center").path.ends_with("app-center-gui.exe"));
}

#[test]
fn a_file_that_opens_already_is_opened_with_another_program_just_once() {
    let mut f = fixture("open-with-another");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    let notes = document(&f, "notes.txt");
    let before = assoc_defaults::current(".txt", &hkcu).expect(".txt opens").program();
    // The folder window's Open with has the picker.
    let menu = f.shell.open_with_menu(&notes).expect("Open with");
    let popup::Kind::Submenu(items) = &menu.kind else { panic!("a submenu") };
    let another = items.iter().find(|i| i.label == "&Choose another program...").expect("the picker's item");
    let popup::Kind::Command(command) = another.kind.clone() else { panic!("a command") };
    f.shell.execute(command, Place::Explorer);
    let picker = f.shell.open_with_picker().expect("the picker");
    assert_eq!(picker.target, "C:\\My Documents\\notes.txt");
    assert!(picker.registered >= 1, "the programs of the kind first");
    assert!(picker.choices[..picker.registered].iter().any(|c| c.program().eq_ignore_ascii_case(&before)));
    assert!(picker.shows_always() && !picker.always, "it opens already: just this once, unless ticked");
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Editor\\EDIT.EXE");
    assert_eq!(assoc_defaults::current(".txt", &hkcu).unwrap().program(), before, "the default stays");
}

#[test]
fn a_link_nothing_opens_asks_and_always_makes_the_program_its_default() {
    let mut f = fixture("open-with-link");
    let hkcu = f.shell.user_hkcu();
    // No mail program: the picker says so, and its App Center line
    // starts the App Center.
    f.shell.open_url("mailto:ann@example.com", false);
    let picker = f.shell.open_with_picker().expect("the picker");
    assert!(picker.choices.is_empty() && !picker.shows_always());
    assert!(f.shell.dialog.as_ref().unwrap().lines.join(" ").contains("No program on this computer opens mailto links"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none(), "OK with nothing to choose");
    program(&f, "C:\\Program Files\\App Center\\app-center-gui.exe");
    f.shell.open_url("mailto:ann@example.com", false);
    let (_, link, _) = f.shell.open_with_rects().unwrap();
    click(&mut f.shell, center(link));
    assert!(f.shell.dialog.is_none());
    assert!(f.shell.take_launch().expect("the App Center").path.ends_with("app-center-gui.exe"));
    // A mail program installed: it is offered, and with Always is what
    // mailto opens with from now on.
    pocket_mail(&f);
    assert!(Picker::asks_for_link(&hkcu, "mailto:ann@example.com", &|_| true));
    f.shell.open_url("mailto:ann@example.com", false);
    let picker = f.shell.open_with_picker().expect("the picker");
    assert_eq!(picker.choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Pocket Mail"]);
    assert_eq!((picker.kind.as_deref(), picker.registered, picker.always), (Some("mailto"), 1, true));
    assert_eq!(picker.always_label(), "&Always use this program to open mailto links");
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().expect("the mail program starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Pocket\\pocket.exe", "/mailto \"mailto:ann@example.com\""));
    assert!(crate::win32::userchoice::chosen(&hkcu, "mailto").is_some());
    f.shell.open_url("mailto:bob@example.com", false);
    assert!(f.shell.dialog.is_none(), "not asked again");
    assert_eq!(f.shell.take_launch().unwrap().arguments, "/mailto \"mailto:bob@example.com\"");
}

#[test]
fn a_program_asks_for_the_picker_with_or_without_opening() {
    use crate::win32::explorer::{ask, Request};
    let mut f = fixture("open-with-asked");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    crate::win32::prompt::attach_host();
    // SHOpenWithDialog without OAIF_EXEC: the choice only.
    assert!(ask(Request::OpenWith { file: "C:\\My Documents\\draft.qqq".into(), exec: false }));
    f.shell.poll_prompts();
    let picker = f.shell.open_with_picker().expect("the picker");
    assert!(!picker.exec && !picker.shows_always() && picker.always);
    assert!(f.shell.dialog.as_ref().unwrap().lines.join(" ").contains("Choose the program that opens .qqq files."));
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().is_none(), "nothing opened");
    assert!(assoc_defaults::current(".qqq", &hkcu).is_some_and(|now| now.program().eq_ignore_ascii_case(EDITOR)));
    // OpenAs_RunDLL, a ShellExecute of what no class knows: it opens. A
    // double click on a program is OK.
    assert!(ask(Request::OpenWith { file: "C:\\My Documents\\draft.ppp".into(), exec: true }));
    f.shell.poll_prompts();
    highlight(&mut f, EDITOR);
    let picker = f.shell.open_with_picker().unwrap();
    let row = f.shell.open_with_rects().unwrap().0[picker.selected - picker.scroll];
    f.shell.last_click = None;
    double_click(&mut f.shell, center(row));
    let launch = f.shell.take_launch().expect("the editor starts");
    assert_eq!(launch.arguments, "\"C:\\My Documents\\draft.ppp\"");
    // A file without an extension: no choice can be kept for it.
    assert!(ask(Request::OpenWith { file: "C:\\My Documents\\README".into(), exec: true }));
    f.shell.poll_prompts();
    let picker = f.shell.open_with_picker().unwrap();
    assert!(picker.kind.is_none() && !picker.shows_always());
    highlight(&mut f, EDITOR);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().arguments, "\"C:\\My Documents\\README\"");
}

/// #2463: `OpenWith.exe FILE` shows the picker, waits while it is up, and
/// exits with 0 when a program was chosen (which starts) and 1 however else
/// the picker went.
#[test]
fn openwith_exe_waits_for_the_picker_and_exits_with_its_answer() {
    use crate::win32::{openwith, ApiContext};
    let mut f = fixture("open-with-program");
    editor(&f);
    document(&f, "plan b.zzz");
    crate::win32::prompt::attach_host();
    let line = "\"C:\\Windows\\System32\\OpenWith.exe\" \"C:\\My Documents\\plan b.zzz\"";
    // The program run beside the shell: each time it waits the desktop
    // takes a step, and the user answers once a picker is up.
    let ask = |f: &mut Fixture, answer: &mut dyn FnMut(&mut Fixture)| {
        let mut waits = 0;
        let code = openwith::run(&ApiContext::default(), line, || {
            waits += 1;
            assert!(waits < 10, "the answer reaches the program");
            f.shell.poll_prompts();
            match f.shell.open_with_picker() {
                // (Still up at the first look: it goes on waiting.)
                Some(picker) if waits == 1 => assert_eq!((picker.target.as_str(), picker.exec), ("C:\\My Documents\\plan b.zzz", true)),
                Some(_) => answer(f),
                None => panic!("no picker"),
            }
            true
        });
        assert!(f.shell.dialog.is_none());
        (code, f.shell.take_launch(), waits)
    };
    let (code, launch, waits) = ask(&mut f, &mut |f| press(&mut f.shell, Key::Escape));
    assert_eq!((code, launch.is_none(), waits), (openwith::NOT_CHOSEN, true, 2), "cancelled");
    // Its App Center line, or the session's screens, close it too.
    let (code, launch, _) = ask(&mut f, &mut |f| f.shell.drop_dialogs());
    assert_eq!((code, launch.is_none()), (openwith::NOT_CHOSEN, true));
    // Chosen, without "Always": the editor opens the file, this once.
    let (code, launch, _) = ask(&mut f, &mut |f| {
        press(&mut f.shell, Key::Char(' '));
        highlight(f, EDITOR);
        press(&mut f.shell, Key::Enter);
    });
    let launch = launch.expect("the editor starts");
    assert_eq!((code, launch.path.as_str(), launch.arguments.as_str()), (openwith::CHOSEN, "\\Program Files\\Editor\\EDIT.EXE", "\"C:\\My Documents\\plan b.zzz\""));
    assert!(assoc_defaults::current(".zzz", &f.shell.user_hkcu()).is_none());
}

/// #2461: a file whose kind only names a class in `OpenWithProgids` opens
/// with it at a double click, and Default apps shows it; a picture or a
/// text file a program only offers itself for stays with the viewer and
/// Notepad.
#[test]
fn a_kind_only_openwithprogids_names_a_class_for_opens_with_it() {
    let mut f = fixture("open-with-progids");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    let classes = format!("{HKLM}\\SOFTWARE\\Classes");
    registry::set_string(&format!("{classes}\\Editor.Any\\shell\\open\\command"), "", format!("\"{EDITOR}\" \"%1\"").as_bytes());
    let before = assoc_defaults::current(".txt", &hkcu).expect(".txt opens").program();
    for kind in [".zzz", ".txt", ".png"] {
        registry::set(&format!("{classes}\\{kind}\\OpenWithProgids"), "Editor.Any", 0, &[]);
    }
    let plan = document(&f, "plan.zzz");
    f.shell.open_path(plan, 0);
    assert!(f.shell.dialog.is_none(), "not asked");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Editor\\EDIT.EXE");
    assert_eq!(assoc_defaults::current(".zzz", &hkcu).unwrap().prog_id, "Editor.Any");
    assert_eq!(assoc_defaults::current(".txt", &hkcu).unwrap().program(), before);
    assert!(assoc_defaults::current(".png", &hkcu).is_none());
}

#[test]
fn the_wheel_and_the_keys_move_through_a_long_list() {
    let handler = |i: usize| crate::win32::assoc::Handler { prog_id: format!("P{i}"), name: format!("Program {i}"), command: format!("\"C:\\p\\p{i}.exe\" \"%1\"") };
    let mut picker = Picker { target: "C:\\a.zzz".into(), kind: Some(".zzz".into()), choices: (0..9).map(handler).collect(), registered: 2, selected: 0, scroll: 0, always: false, focus: open_with::Focus::List, admin: false, exec: true, asker: None };
    assert_eq!(picker.rows(10, 100, 300).iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    assert_eq!(picker.extra_height(), 6 * open_with::ROW + open_with::LINK + open_with::CHECK + 8);
    picker.wheel(-2);
    assert_eq!(picker.rows(10, 100, 300)[0].0, 2);
    picker.wheel(-20);
    assert_eq!(picker.scroll, 3, "no further than the last program");
    picker.wheel(20);
    assert_eq!(picker.scroll, 0);
    assert!(picker.key(Key::End));
    assert_eq!((picker.selected, picker.scroll), (8, 3));
    assert!(picker.key(Key::Up) && picker.key(Key::Home));
    assert_eq!((picker.selected, picker.scroll), (0, 0));
    assert!(!picker.key(Key::Char('q')));
    assert!(picker.key(Key::Char('a')) && picker.always);
}
