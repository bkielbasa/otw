//! The Run dialog, and URLs opened in the registered browser.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn run_dialog_starts_programs_with_arguments() {
    let mut f = fixture("run");
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "run");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    type_text(&mut f.shell, "notepad C:\\README.TXT");
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(
        (launch.path.as_str(), launch.arguments.as_str()),
        ("\\WINDOWS\\NOTEPAD.EXE", "C:\\README.TXT")
    );
}

#[test]
fn run_dialog_opens_a_url_in_the_default_browser() {
    let mut f = fixture("run-url");
    let run = |f: &mut Fixture, text: &str| {
        f.shell.key(Key::Logo, Mods::default());
        type_text(&mut f.shell, "run");
        press(&mut f.shell, Key::Enter);
        type_text(&mut f.shell, text);
        press(&mut f.shell, Key::Enter);
    };
    // Nothing opens https yet: the picker says so, nothing starts.
    run(&mut f, "https://example.com/");
    assert!(f.shell.take_launch().is_none());
    assert_eq!(f.shell.dialog_title(), Some("Open with"));
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("No program on this computer opens https links")));
    press(&mut f.shell, Key::Enter);
    // Firefox registered and chosen as the default browser (its signed
    // UserChoice names its FirefoxURL class): the URL opens in Firefox.
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Firefox", "C:\\ff\\firefox.exe");
    let class = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-308046B0AF4A39CB\\shell\\open\\command";
    crate::win32::registry::set_string(class, "", b"\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
    let hkcu = f.shell.user_hkcu();
    let choice = format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice");
    crate::win32::registry::set_string(&choice, "ProgId", b"FirefoxURL-308046B0AF4A39CB");
    run(&mut f, "https://example.com/");
    let launch = f.shell.take_launch().expect("Firefox starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\ff\\firefox.exe", "-osint -url \"https://example.com/\""));
}

/// Firefox as its silent install registers it (#593): RegisteredApplications,
/// its Capabilities' URLAssociations and its FirefoxURL class, but no
/// UserChoice and no `https` class.
fn firefox_registered(f: &Fixture) {
    use crate::win32::registry;
    let program = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
    std::fs::create_dir_all(disk(f, "Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(disk(f, "Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    let client = "Firefox-308046B0AF4A39CB";
    let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", b"Firefox");
    for scheme in ["http", "https"] {
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), scheme, b"FirefoxURL-308046B0AF4A39CB");
    }
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-308046B0AF4A39CB\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
}

#[test]
fn a_url_no_browser_is_chosen_for_asks_which_registered_one_opens_it() {
    // #593: after Firefox's silent install, Run `https://example.com/`
    // said there was no program associated with it.
    let mut f = fixture("url-chooser");
    let run = |f: &mut Fixture, text: &str| {
        f.shell.key(Key::Logo, Mods::default());
        type_text(&mut f.shell, "run");
        press(&mut f.shell, Key::Enter);
        type_text(&mut f.shell, text);
        press(&mut f.shell, Key::Enter);
    };
    firefox_registered(&f);
    let hkcu = f.shell.user_hkcu();
    run(&mut f, "https://example.com/");
    assert!(f.shell.take_launch().is_none(), "asked first");
    assert_eq!(f.shell.dialog_title(), Some("Open with"));
    let chooser = f.shell.open_with_picker().expect("How do you want to open this?");
    assert_eq!(chooser.choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Firefox"]);
    assert!(f.shell.dialog.as_ref().unwrap().lines[0].contains("How do you want to open this?"));
    // Painted: its rows and box inside the dialog.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let (rows, _, tick) = f.shell.open_with_rects().unwrap();
    let frame = f.shell.dialog.as_ref().unwrap().rect;
    let ok = f.shell.dialog_button_rect("OK").unwrap();
    assert!(rows.iter().chain([&tick]).all(|r| frame.contains(r.left, r.top) && r.bottom <= ok.top), "{rows:?} {tick:?} in {frame:?}");
    // The box clicked off and on again; Escape: nothing opens.
    click(&mut f.shell, center(tick));
    assert!(!f.shell.open_with_picker().unwrap().always);
    click(&mut f.shell, center(tick));
    assert!(f.shell.open_with_picker().unwrap().always);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none());
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https"), None);
    // Firefox, always: it opens the link, and is https's default.
    run(&mut f, "https://example.com/");
    let firefox = center(f.shell.open_with_rects().unwrap().0[0]);
    click(&mut f.shell, firefox);
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().expect("Firefox starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Mozilla Firefox\\firefox.exe", "-osint -url \"https://example.com/\""));
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
    assert!(crate::win32::userchoice::signed(&hkcu, "https"));
    // The next link opens without a question.
    run(&mut f, "https://example.org/");
    assert!(f.shell.dialog.is_none());
    assert_eq!(f.shell.take_launch().map(|l| l.arguments), Some("-osint -url \"https://example.org/\"".into()));
    // A program's ShellExecute of an http link (no choice for http yet):
    // the shell asks; a double click on Firefox opens it.
    crate::win32::prompt::attach_host();
    assert!(crate::win32::explorer::ask(crate::win32::explorer::Request::OpenUrl("http://example.com/".into())));
    f.shell.poll_prompts();
    assert!(f.shell.open_with_picker().is_some());
    let row = center(f.shell.open_with_rects().unwrap().0[0]);
    f.shell.last_click = None;
    click(&mut f.shell, row);
    click(&mut f.shell, row);
    assert_eq!(f.shell.take_launch().map(|l| l.arguments), Some("-osint -url \"http://example.com/\"".into()));
    // The Menu button's search offers to run a link it can ask about.
    assert!(!f.shell.runnable("ftp://example.com/"));
}

/// What the VLC, Firefox and Notepad++ installers write (#581): their
/// program under `App Paths`, in a folder not on PATH.
fn app_paths_installed(f: &Fixture) {
    let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths";
    for (name, dir, file) in [
        ("vlc.exe", "Program Files/VideoLAN/VLC", "vlc.exe"),
        ("firefox.exe", "Program Files/Mozilla Firefox", "firefox.exe"),
        ("notepad++.exe", "Program Files/Notepad++", "notepad++.exe"),
    ] {
        std::fs::create_dir_all(disk(f, dir)).unwrap();
        std::fs::write(disk(f, &format!("{dir}/{file}")), b"MZ").unwrap();
        let program = format!("C:\\{}\\{file}", dir.replace('/', "\\"));
        crate::win32::registry::set_string(&format!("{key}\\{name}"), "", program.as_bytes());
    }
}

#[test]
fn run_finds_programs_by_their_app_paths_key() {
    let mut f = fixture("run-apppaths");
    app_paths_installed(&f);
    for (typed, path, arguments) in [
        ("vlc", "\\Program Files\\VideoLAN\\VLC\\vlc.exe", ""),
        ("firefox https://example.com/", "\\Program Files\\Mozilla Firefox\\firefox.exe", "https://example.com/"),
        ("notepad++ C:\\README.TXT", "\\Program Files\\Notepad++\\notepad++.exe", "C:\\README.TXT"),
        ("VLC.EXE", "\\Program Files\\VideoLAN\\VLC\\vlc.exe", ""),
    ] {
        run_dialog(&mut f, typed, Mods::default());
        let launch = f.shell.take_launch().unwrap_or_else(|| panic!("{typed} starts: {:?}", f.shell.dialog.as_ref().map(|d| d.lines.clone())));
        assert_eq!((launch.path.as_str(), launch.arguments.as_str()), (path, arguments), "{typed}");
    }
    // The Windows folder still comes first: Notepad is the one there.
    run_dialog(&mut f, "notepad", Mods::default());
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // What is nowhere: as Windows says it.
    run_dialog(&mut f, "nothing-here", Mods::default());
    assert!(f.shell.take_launch().is_none());
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("Cannot find the file 'nothing-here'")));
}

#[test]
fn run_remembers_what_ran_and_suggests_it_and_app_paths_names() {
    let mut f = fixture("run-history");
    app_paths_installed(&f);
    run_dialog(&mut f, "vlc", Mods::default());
    f.shell.take_launch().unwrap();
    run_dialog(&mut f, "notepad C:\\README.TXT", Mods::default());
    f.shell.take_launch().unwrap();
    // Not remembered: what did not open.
    run_dialog(&mut f, "nothing-here", Mods::default());
    press(&mut f.shell, Key::Enter);
    let hkcu = f.shell.user_hkcu();
    assert_eq!(run::history(&hkcu), ["notepad C:\\README.TXT", "vlc"]);
    // The dialog opens with the last command; typing lists the history's
    // and App Paths' matches; Down takes one.
    f.shell.execute(Command::Run, Place::Desktop);
    let text = |f: &Fixture| match &f.shell.dialog.as_ref().unwrap().kind {
        DialogKind::Run(run) => (run.edit.text.clone(), run.list.clone()),
        _ => panic!("the Run dialog"),
    };
    assert_eq!(text(&f).0, "notepad C:\\README.TXT");
    type_text(&mut f.shell, "n");
    assert_eq!(text(&f), ("n".to_string(), vec!["notepad C:\\README.TXT".to_string(), "notepad++".to_string()]));
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Down);
    assert_eq!(text(&f).0, "notepad++");
    // A suggestion clicked.
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "f");
    let dialog = f.shell.dialog.as_ref().unwrap();
    let row = Shell::run_list_rects(dialog)[0];
    click(&mut f.shell, center(row));
    assert_eq!(text(&f).0, "firefox");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Mozilla Firefox\\firefox.exe");
    assert_eq!(run::history(&hkcu)[0], "firefox");
    // Escape closes the list, then the dialog.
    f.shell.execute(Command::Run, Place::Desktop);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog.is_none());
}

#[test]
fn run_expands_variables_and_opens_folders() {
    let mut f = fixture("run-vars");
    run_dialog(&mut f, "%windir%\\NOTEPAD.EXE %windir%\\WIN.INI", Mods::default());
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\WINDOWS\\NOTEPAD.EXE", "C:\\WINDOWS\\WIN.INI"));
    let hkcu = f.shell.user_hkcu();
    assert_eq!(run::history(&hkcu)[0], "%windir%\\NOTEPAD.EXE %windir%\\WIN.INI", "remembered as typed");
    // A folder opens in a folder window, by its path or its name.
    run_dialog(&mut f, "%SystemRoot%", Mods::default());
    assert_eq!(f.shell.explorer.as_ref().map(|e| path_text(&e.path)), Some("\\WINDOWS".to_string()));
    f.shell.explorer = None;
    run_dialog(&mut f, "windows", Mods::default());
    assert_eq!(f.shell.explorer.as_ref().map(|e| path_text(&e.path)), Some("\\WINDOWS".to_string()));
}

#[test]
fn run_with_ctrl_shift_enter_starts_as_administrator() {
    let mut f = fixture("run-admin");
    app_paths_installed(&f);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    run_dialog(&mut f, "vlc --fullscreen", Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(f.shell.dialog.is_none());
    assert!(f.shell.elevation_shown().is_some(), "she is asked");
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\VideoLAN\\VLC\\vlc.exe", "--fullscreen"));
    assert!(launch.token.unwrap().elevated);
    // Enter alone: as herself.
    run_dialog(&mut f, "vlc", Mods::default());
    assert!(f.shell.elevation_shown().is_none());
    assert!(f.shell.take_launch().unwrap().token.is_none());
    end_accounts();
}

#[test]
fn the_menu_search_offers_to_run_what_run_would_open() {
    let mut f = fixture("run-search");
    app_paths_installed(&f);
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "vlc");
    let labels = f.shell.grid_labels();
    assert!(labels.iter().any(|l| l == "Run \"vlc\""), "{labels:?}");
    // A program deeper than the search looks, found by its key alone:
    // the one result, and Enter runs it.
    press(&mut f.shell, Key::Escape);
    std::fs::create_dir_all(disk(&f, "A/B/C/D/E/F/G")).unwrap();
    std::fs::write(disk(&f, "A/B/C/D/E/F/G/deep.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\deep.exe", "", b"C:\\A\\B\\C\\D\\E\\F\\G\\deep.exe");
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "deep");
    let labels = f.shell.grid_labels();
    assert_eq!(labels, ["Run \"deep\""]);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\A\\B\\C\\D\\E\\F\\G\\deep.exe");
    // What Run would not open is not offered.
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "zzqx");
    let labels = f.shell.grid_labels();
    assert_eq!(labels, ["No programs found"]);
}

/// Win+E opens a folder window (My Computer) and Win+I Settings, each in
/// front with the keyboard, as Windows' shortcuts do; Win+R stays Run.
#[test]
fn win_e_opens_a_folder_window_and_win_i_settings() {
    let mut f = fixture("wine");
    assert!(f.shell.key(Key::Char('e'), Mods { logo: true, ..Mods::default() }));
    assert!(f.shell.foreground_explorer(), "Win+E: the folder window in use");
    assert!(f.shell.key(Key::Char('i'), Mods { logo: true, ..Mods::default() }));
    assert!(f.shell.settings.is_some() && f.shell.focus == Focus::Settings, "Win+I: Settings in use");
    assert!(!f.shell.foreground_explorer());
}

/// #1812: on Windows, when the active window closes or is minimized, the
/// window active before it becomes active again. The folder window or
/// Settings opened over a program's window gives it back the activation
/// (and so the keyboard); opened from the desktop, the desktop keeps it.
#[test]
fn the_program_under_the_folder_window_or_settings_is_active_again_when_it_goes() {
    use crate::shell::activation::{Activation, Change};
    let logo = |c| (Key::Char(c), Mods { logo: true, ..Mods::default() });
    let mut f = fixture("handback");
    let program = (0x40, 0x1_0010);
    let mut a = Activation::default();
    for (open, close) in [('e', 0), ('e', 1), ('i', 2)] {
        f.shell.focus_program();
        assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::None);
        let (key, mods) = logo(open);
        assert!(f.shell.key(key, mods));
        assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::Deactivate);
        // (Deactivated: the shell has the foreground.)
        assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, (0, 0), 1), Change::None);
        match close {
            0 => f.shell.execute(Command::Close, Place::Explorer),
            1 => f.shell.execute(Command::Minimize, Place::Explorer),
            _ => f.shell.close_settings(),
        }
        assert!(!f.shell.has_focus(), "case {close}: the keyboard goes back to the program");
        assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, (0, 0), 1), Change::GiveBack { pid: 0x40, hwnd: 0x1_0010 }, "case {close}");
        f.shell.explorer = None;
    }
    // Opened from the desktop: closing it leaves the desktop in use.
    f.shell.focus_desktop();
    assert!(f.shell.key(Key::Char('e'), Mods { logo: true, ..Mods::default() }));
    f.shell.execute(Command::Close, Place::Explorer);
    assert!(f.shell.has_focus() && f.shell.focus == Focus::Desktop);
    // Settings opened from the folder window over the program: closing
    // Settings gives the folder window the keyboard, closing that gives
    // the program it back.
    f.shell.focus_program();
    assert!(f.shell.key(Key::Char('e'), Mods { logo: true, ..Mods::default() }));
    assert!(f.shell.key(Key::Char('i'), Mods { logo: true, ..Mods::default() }));
    f.shell.close_settings();
    assert!(f.shell.foreground_explorer());
    f.shell.execute(Command::Close, Place::Explorer);
    assert!(!f.shell.has_focus());
    // The program ended meanwhile: the desktop keeps the keyboard.
    assert!(f.shell.key(Key::Char('e'), Mods { logo: true, ..Mods::default() }));
    f.shell.program_exited(None);
    f.shell.execute(Command::Close, Place::Explorer);
    assert!(f.shell.has_focus() && f.shell.focus == Focus::Desktop);
}

/// #1832: on Windows a minimized window hands the activation to the next
/// window in Z order. The folder window in use is over the programs'
/// windows and Settings: minimized, it gives the program's window it was
/// opened over the keyboard back, else Settings (opened before it, under
/// it), else the desktop. Minimized while Settings is in use, it leaves
/// Settings in use.
#[test]
fn the_folder_window_minimized_hands_on_to_the_window_under_it() {
    use crate::shell::activation::{Activation, Change};
    let logo = |c| (Key::Char(c), Mods { logo: true, ..Mods::default() });
    let mut f = fixture("minimize-z");
    // Over the program in use.
    let program = (0x40, 0x1_0010);
    let mut a = Activation::default();
    f.shell.focus_program();
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::None);
    let (key, mods) = logo('e');
    assert!(f.shell.key(key, mods));
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::Deactivate);
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert!(!f.shell.has_focus());
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, (0, 0), 1), Change::GiveBack { pid: 0x40, hwnd: 0x1_0010 });
    f.shell.explorer = None;
    // From the desktop, Settings open: Settings.
    f.shell.focus_desktop();
    let (key, mods) = logo('i');
    assert!(f.shell.key(key, mods));
    let (key, mods) = logo('e');
    assert!(f.shell.key(key, mods));
    assert!(f.shell.foreground_explorer());
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert_eq!(f.shell.focus, Focus::Settings, "the next window down");
    assert!(f.shell.has_focus());
    // Minimized from its button while Settings is in use: Settings stays.
    f.shell.explorer.as_mut().unwrap().minimized = false;
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert_eq!(f.shell.focus, Focus::Settings);
    // Nothing else: the desktop.
    f.shell.close_settings();
    f.shell.explorer = None;
    f.shell.focus_desktop();
    let (key, mods) = logo('e');
    assert!(f.shell.key(key, mods));
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert_eq!(f.shell.focus, Focus::Desktop);
}

/// #1846: the folder window opened from the desktop while programs'
/// windows show: minimized, it hands the keyboard to the top window of
/// the desktop's Z order (the desktop activates it and gives it the
/// foreground), whichever program's, not to the desktop, nor to Settings
/// (under the programs' windows).
#[test]
fn the_folder_window_minimized_from_the_desktop_hands_on_to_the_top_program_window() {
    let logo = |c| (Key::Char(c), Mods { logo: true, ..Mods::default() });
    let mut f = fixture("minimize-desktop-z");
    let (a, b) = crate::win32::kobj::with(|k| (k.new_pid(0, false), k.new_pid(0, false)));
    let shown = |hwnd| crate::win32::zorder::Entry { hwnd, visible: true, activatable: true, rect: (0, 0, 300, 200), ..Default::default() };
    crate::win32::kobj::with(|k| {
        k.stack.publish(a, vec![shown(0x1_0010)]);
        k.stack.publish(b, vec![shown(0x2_0010), crate::win32::zorder::Entry { minimized: true, ..shown(0x2_0020) }]);
        k.stack.raise(a);
    });
    f.shell.focus_desktop();
    let (key, mods) = logo('i');
    assert!(f.shell.key(key, mods));
    let (key, mods) = logo('e');
    assert!(f.shell.key(key, mods));
    assert!(f.shell.foreground_explorer());
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert!(!f.shell.has_focus(), "a program's window is in use");
    assert_eq!(f.shell.take_handoff(), Some((a, 0x1_0010)), "the front program's");
    assert_eq!(f.shell.take_handoff(), None, "once");
    // With B in front, B's window on show (not its minimized one).
    crate::win32::kobj::with(|k| k.stack.raise(b));
    f.shell.explorer.as_mut().unwrap().minimized = false;
    f.shell.focus_desktop();
    assert!(f.shell.foreground_explorer());
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert_eq!(f.shell.take_handoff(), Some((b, 0x2_0010)));
    for pid in [a, b] {
        crate::win32::kobj::with(|k| k.end(pid, 0));
    }
}
