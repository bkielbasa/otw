//! Apps and file associations.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Apps and file associations ───────────────────────────────────────────

#[test]
fn a_text_file_opens_in_the_program_the_user_chose() {
    let mut f = fixture("default-app");
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Editor", "C:\\Program Files\\Editor\\EDIT.EXE");
    std::fs::write(disk(&f, "My Documents/notes.txt"), b"hi").unwrap();
    // Windows 95's association first: Notepad.
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // Settings' Default apps: .txt with Editor.
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.show_kind(".txt");
    let kind = page.kinds.iter().find(|k| k.ext == ".txt").unwrap();
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["Notepad", "Edit"]);
    let at = center(page.choice_rect(1));
    click(&mut f.shell, at);
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Editor\\EDIT.EXE", "\"C:\\My Documents\\notes.txt\""));
    // Open with: Notepad this once, the choice stays.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    let items = f.shell.context_items(Place::Explorer);
    let open_with = items.iter().find(|i| i.label == "Open wit&h").expect("Open with");
    let popup::Kind::Submenu(programs) = &open_with.kind else { panic!("a submenu") };
    let notepad = programs.iter().find(|i| i.label == "Notepad").expect("Notepad among them");
    let popup::Kind::Command(command) = notepad.kind.clone() else { panic!("a command") };
    f.shell.execute(command, Place::Explorer);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Editor\\EDIT.EXE");
}

/// #726, #728: a program installed into a folder named in Polish, whose
/// association its installer wrote with RegSetValueExW (`"%1"`), opens a
/// document named in Polish, Japanese and an emoji: a double-click and
/// the Run box start it with both paths whole.
#[test]
fn a_document_named_in_any_language_opens_in_a_program_in_such_a_folder() {
    let mut f = fixture("unicode-open");
    let program = "C:\\Programy\\Żółw 漢字\\notepad++.exe";
    std::fs::create_dir_all(disk(&f, "Programy/Żółw 漢字")).unwrap();
    std::fs::write(disk(&f, "Programy/Żółw 漢字/notepad++.exe"), b"MZ").unwrap();
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    crate::win32::registry::set_string(&format!("{classes}\\.txt"), "", b"Notepad++_file");
    crate::win32::registry::set_string(&format!("{classes}\\Notepad++_file\\shell\\open\\command"), "", format!("\"{program}\" \"%1\"").as_bytes());
    std::fs::create_dir_all(disk(&f, "Dane")).unwrap();
    std::fs::write(disk(&f, "Dane/Zażółć 漢字 🐢.txt"), b"hi").unwrap();
    f.shell.open_path(parse_path("C:\\Dane\\Zażółć 漢字 🐢.txt"), 0);
    let launch = f.shell.take_launch().expect("it opens");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Programy\\Żółw 漢字\\notepad++.exe", "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
    // The command line it gets: the program quoted, the document whole.
    assert_eq!(crate::shell::launch::command_line(&launch.name, &launch.arguments), "notepad++.exe \"C:\\Dane\\Zażółć 漢字 🐢.txt\"");
    // Typed in the Run box.
    run_dialog(&mut f, &format!("\"{program}\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\""), Mods::default());
    let launch = f.shell.take_launch().expect("it runs");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Programy\\Żółw 漢字\\notepad++.exe", "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
    // The folder typed in the Run box opens in Explorer.
    run_dialog(&mut f, "C:\\Dane", Mods::default());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\Dane"), "{:?}", f.shell.dialog.as_ref().map(|d| d.lines.clone()));
}

#[test]
fn apps_uninstall_the_users_programs_at_once_and_everyones_with_an_administrator() {
    let mut f = fixture("uninstall");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let hkcu = f.shell.user_hkcu();
    installed_program(&f, &format!("{hkcu}\\Software"), "Mine", "C:\\Users\\Alice\\Mine\\MINE.EXE");
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Shared", "C:\\Program Files\\Shared\\SHARED.EXE");
    f.shell.open_settings(settings::Section::Apps);
    let names: Vec<String> = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap().shown().iter().map(|a| a.name.clone()).collect();
    assert_eq!(names, ["Mine", "Shared"]);
    // Hers: it starts as she is.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.key(Key::Home, Mods::default());
    let outcome = page.key(Key::Delete, Mods::default());
    f.shell.apps_outcome(outcome);
    let launch = f.shell.take_launch().expect("runs");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str(), launch.token.is_some()), ("\\Users\\Alice\\Mine\\uninstall.exe", "/S", false));
    // Everyone's: User Account Control first.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.key(Key::End, Mods::default());
    let outcome = page.key(Key::Delete, Mods::default());
    f.shell.apps_outcome(outcome);
    assert!(f.shell.take_launch().is_none());
    assert!(f.shell.elevation_shown().is_some());
    // The uninstaller removed its key: the page says so.
    press(&mut f.shell, Key::Char('n'));
    crate::win32::registry::delete_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Shared");
    f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap().read_at = None;
    f.shell.tick_settings();
    let page = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap();
    assert_eq!(page.shown().len(), 1);
    assert_eq!(page.message.as_ref().map(|m| m.0.as_str()), Some("Shared was uninstalled."));
    end_accounts();
}

#[test]
fn the_bluetooth_icon_shows_with_an_adapter_and_opens_its_page() {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Prompt, Request, Status};
    let mut f = fixture("bluetooth");
    // No adapter: no icon, and the page says so.
    bt::set_test_status(None);
    bluetooth::forget_tray();
    assert!(f.shell.bluetooth_icon_rect().is_none());
    let width = f.shell.tray_rect().width();
    f.shell.open_settings(settings::Section::Bluetooth);
    let page = f.shell.settings().unwrap().bluetooth.as_ref().expect("the page");
    assert!(!page.status.present);
    let inside = center(page.rect);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, inside);
    assert!(bt::take_test_requests().is_empty());
    f.shell.close_settings();
    // An adapter: the icon takes a slot, and opens the page.
    let mouse = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Mouse".into(), kind: DeviceKind::Mouse, ..DeviceStatus::default() };
    let status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![mouse.clone()], ..Status::default() };
    bt::set_test_status(Some(status.clone()));
    bluetooth::forget_tray();
    let icon = f.shell.bluetooth_icon_rect().expect("an adapter: the icon shows");
    assert_eq!(f.shell.tray_rect().width(), width + TRAY_SLOT);
    f.shell.pointer_move(icon.left + 4, icon.top + 4);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(bluetooth::tray_tip(), "Bluetooth: on");
    click(&mut f.shell, center(icon));
    let link = center(quick_item(&f.shell, quick::Id::Link(settings::Section::Bluetooth)));
    click(&mut f.shell, link);
    let window = f.shell.settings().expect("Settings opened");
    assert_eq!(window.section, settings::Section::Bluetooth);
    let pair = window.bluetooth.as_ref().unwrap().action_rect(0).expect("a Pair button");
    click(&mut f.shell, center(pair));
    assert_eq!(bt::take_test_requests(), [Request::Pair { address: mouse.address, le: false }]);
    // The adapter asks: the open page shows it at its next reading.
    let prompt = Prompt::Confirm { address: mouse.address, name: "Mouse".into(), passkey: 12 };
    bt::set_test_status(Some(Status { prompt: Some(prompt), ..status.clone() }));
    f.shell.settings.as_mut().unwrap().bluetooth.as_mut().unwrap().read_at = None;
    assert!(f.shell.tick_settings());
    let yes = f.shell.settings().unwrap().bluetooth.as_ref().unwrap().answer_rect(true).expect("the pairing panel");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, center(yes));
    press(&mut f.shell, Key::Escape);
    assert_eq!(bt::take_test_requests(), [Request::Answer(true), Request::Answer(false)]);
    assert!(f.shell.settings().is_some(), "Escape answered the pairing, it did not close Settings");
    bt::set_test_status(None);
    bluetooth::forget_tray();
}

#[test]
fn the_bluetooth_panel_connects_a_device_and_notices_say_when_one_comes_by_itself() {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Request, Status};
    use bt_panel::Part;
    let mut f = fixture("bt-panel");
    let keys = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Keyboard".into(), kind: DeviceKind::Keyboard, paired: true, ..DeviceStatus::default() };
    let mut status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![keys.clone()], ..Status::default() };
    let report = |status: &Status| {
        bt::set_test_status(Some(status.clone()));
        bluetooth::forget_tray();
    };
    report(&status);
    // The icon: on, nothing connected (the rune on its oval).
    assert_eq!(bluetooth::tray_icon(&status), icons::Art::Bluetooth);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now()), "the first look is not news");
    // The panel from the icon; Connect asks the adapter, and what the user
    // asked is no notice.
    let icon = f.shell.bluetooth_icon_rect().expect("the icon");
    click(&mut f.shell, center(icon));
    let toggle = center(quick_item(&f.shell, quick::Id::Bt(Part::Toggle(0))));
    click(&mut f.shell, toggle);
    assert_eq!(bt::take_test_requests(), [Request::Connect(keys.address)]);
    status.devices[0].connected = true;
    report(&status);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now()));
    assert_eq!(bluetooth::tray_tip(), "Bluetooth: on, Keyboard connected");
    assert_eq!(bluetooth::tray_icon(&status), icons::Art::BluetoothConnected);
    press(&mut f.shell, Key::Escape);
    // It goes by itself: a short notice naming it, which opens Settings.
    status.devices[0].connected = false;
    report(&status);
    assert!(f.shell.tick_bluetooth_notices(crate::shell::now() + bt_panel::ASKED_FOR));
    f.shell.tick_notice(crate::shell::now());
    let card = f.shell.notices().banners[0].notice.clone();
    assert_eq!((card.title.as_str(), card.glyph, card.seconds, card.sound, card.app.id.as_str()), ("Keyboard disconnected", icons::Art::Keyboard, Some(updates::NOTICE_SECONDS), false, notice::BLUETOOTH));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let rect = f.shell.banner_rect(card.id).unwrap();
    click(&mut f.shell, (rect.left + 20, rect.top + 20));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.settings().expect("Settings").section, settings::Section::Bluetooth);
    // Settings' switch turns notices off, kept for the user.
    let switch = f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices_rect();
    assert!(f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices);
    click(&mut f.shell, center(switch));
    assert!(!f.shell.bt_notices_on());
    assert!(!f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices);
    status.devices[0].connected = true;
    report(&status);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now() + bt_panel::ASKED_FOR));
    f.shell.tick_notice(crate::shell::now());
    assert!(f.shell.notices().banners.is_empty());
    // The same switch as Bluetooth's among the senders of notices.
    assert!(!f.shell.app_prefs(notice::BLUETOOTH).enabled);
    f.shell.set_bt_notices(true);
    bt::set_test_status(None);
    bluetooth::forget_tray();
}

#[test]
fn a_shortcut_shows_the_icon_it_names_or_its_targets() {
    let f = fixture("link-icon");
    // A 64-bit program with two icons: red first, green second.
    let mut resources = icons::tests::icon_resources(1, 1, 0xFF0000);
    resources.extend(icons::tests::icon_resources(2, 2, 0x00FF00));
    std::fs::create_dir_all(disk(&f, "Firefox")).unwrap();
    std::fs::write(disk(&f, "Firefox/firefox.exe"), crate::kernel::resources::testing::image_with(true, &resources)).unwrap();
    let target = "C:\\Firefox\\firefox.exe".to_string();
    let plain = lnk::ShellLink { target: target.clone(), ..Default::default() };
    let named = lnk::ShellLink { target: target.clone(), icon_location: target.clone(), icon_index: 1, ..Default::default() };
    // A location that is not there: the target's icon after all.
    let missing = lnk::ShellLink { target, icon_location: "C:\\gone.dll".into(), ..Default::default() };
    for (name, link, color) in [("plain", plain, 0xFF0000), ("named", named, 0x00FF00), ("missing", missing, 0xFF0000)] {
        std::fs::write(disk(&f, &format!("{name}.lnk")), lnk::write(&link)).unwrap();
        let (icon, shortcut) = f.shell.icon_for(&parse_path(&format!("\\{name}.lnk")), false, 32, 0);
        assert!(shortcut);
        let icon = icon.bitmap().cloned().expect("the program's own icon");
        assert_eq!((icon.width, icon.pixels[0]), (32, Some(color)), "{name}");
    }
}

/// #1845: a shortcut the shell starts (the desktop, a folder window, the
/// Menu and the launcher all open it as a file) gives its target the
/// shortcut's show command and its whole path, as Explorer starts it
/// (measured, scripts/windows-oracle/notes/pic1015-1820.md: the
/// shortcut's SW_SHOWMAXIMIZED, STARTF_USESHOWWINDOW |
/// STARTF_TITLEISLINKNAME); the program's own file, nothing. The program
/// is given them before it runs (`StartInfo::give`).
#[test]
fn a_shortcut_the_shell_starts_gives_its_show_command_and_path() {
    use crate::shell::launch::StartInfo;
    let mut f = fixture("link-start");
    std::fs::create_dir_all(disk(&f, "Tools")).unwrap();
    std::fs::write(disk(&f, "Tools/tool.exe"), b"MZ").unwrap();
    for (name, show, expected) in [("Big", 3, 3), ("Small", 7, 7), ("Plain", 0, 1)] {
        let link = lnk::ShellLink { target: "C:\\Tools\\tool.exe".into(), show_command: show, ..Default::default() };
        std::fs::write(disk(&f, &format!("{name}.lnk")), lnk::write(&link)).unwrap();
        let path = parse_path(&format!("\\{name}.lnk"));
        let guest = f.shell.volume.as_ref().unwrap().guest_path(&path);
        assert!(guest.starts_with("C:\\") && guest.ends_with(&format!("{name}.lnk")), "{guest}");
        f.shell.open_path(path, 0);
        let request = f.shell.take_launch().expect("started");
        assert!(request.path.ends_with("tool.exe"), "{}", request.path);
        assert_eq!(request.start, StartInfo { show: Some(expected), link: Some(guest) }, "{name}");
        let mut state = crate::win32::SharedState::default();
        request.start.give(&mut state);
        assert_eq!((state.startup_show, state.startup_link.clone()), (Some(expected), request.start.link.clone()));
    }
    f.shell.open_path(parse_path("\\Tools\\tool.exe"), 0);
    assert_eq!(f.shell.take_launch().expect("started").start, StartInfo::default());
}

/// What has no icon of its own shows OTW's for its kind, drawn at the size
/// asked for (#1822): never a small bitmap made larger. A program without
/// one shows the set's window.
#[test]
fn a_file_without_an_icon_of_its_own_shows_otws_for_its_kind_at_any_size() {
    let f = fixture("kind-icons");
    for (name, body) in [("notes.txt", &b"hello"[..]), ("photo.bmp", b"BM"), ("pack.zip", b"PK"), ("data.xyz", b"?"), ("empty.exe", b"MZ")] {
        std::fs::write(disk(&f, name), body).unwrap();
    }
    std::fs::create_dir_all(disk(&f, "Folder")).unwrap();
    std::fs::write(disk(&f, "gone.lnk"), lnk::write(&lnk::ShellLink { target: "C:\\gone.exe".into(), ..Default::default() })).unwrap();
    let expected = [
        ("notes.txt", false, Art::Document),
        ("photo.bmp", false, Art::Picture),
        ("pack.zip", false, Art::Archive),
        ("data.xyz", false, Art::File),
        ("empty.exe", false, Art::Program),
        ("Folder", true, Art::Folder),
    ];
    for size in [16, 20, 24, 32, 40, 48] {
        for (name, dir, art) in expected {
            assert_eq!(f.shell.icon_for(&parse_path(&format!("\\{name}")), dir, size, 0), (Picture::Art(art), false), "{name} at {size}");
        }
        // A shortcut to a program that is not there: the set's window,
        // with the arrow.
        assert_eq!(f.shell.icon_for(&parse_path("\\gone.lnk"), false, size, 0), (Picture::Art(Art::Program), true));
    }
}

#[test]
fn default_apps_choose_the_web_browser_links_open_with() {
    // Issue #118: Default apps had kinds of file only, no web browser.
    use crate::win32::registry;
    let mut f = fixture("default-browser");
    let hkcu = f.shell.user_hkcu();
    for (client, name, folder) in [("Firefox-1", "Firefox", "Mozilla Firefox"), ("Brave-1", "Brave", "Brave")] {
        let program = format!("C:\\Program Files\\{folder}\\{}.exe", name.to_ascii_lowercase());
        std::fs::create_dir_all(disk(&f, &format!("Program Files/{folder}"))).unwrap();
        std::fs::write(disk(&f, &program[3..].replace('\\', "/")), b"MZ").unwrap();
        let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", name.as_bytes());
        for (assoc, section, class) in [("http", "URLAssociations", "URL"), ("https", "URLAssociations", "URL"), (".htm", "FileAssociations", "HTML"), (".html", "FileAssociations", "HTML")] {
            registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\{section}"), assoc, format!("{client}{class}").as_bytes());
            registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{client}{class}\\shell\\open\\command"), "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
        }
    }
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.show_kind(apps::WEB_BROWSER);
    assert_eq!(page.kind, Some(0), "the first row");
    let kind = &page.kinds[0];
    assert_eq!(kind.current, None, "none chosen yet");
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["Brave", "Firefox"]);
    let at = center(page.choice_rect(1));
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, at);
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https").as_deref(), Some("Firefox-1URL"));
    assert!(crate::win32::userchoice::signed(&hkcu, ".html"));
    let page = f.shell.apps_page().unwrap();
    assert_eq!(page.kinds[0].current.as_ref().map(|h| h.name.as_str()), Some("Firefox"));
    assert_eq!(page.message.as_ref().map(|(m, _)| m.as_str()), Some("Web links open with Firefox from now on."));
    // A link opens with it.
    let (program, _) = f.shell.url_handler("https://example.com/").unwrap();
    assert_eq!(program.last().map(String::as_str), Some("firefox.exe"));
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

#[test]
fn a_program_opens_a_folder_in_the_folder_window_with_its_items_selected() {
    use crate::win32::explorer::{self, Request};
    // Issue #122: `start C:\WINDOWS` in cmd (ShellExecuteEx of a folder)
    // succeeded and opened nothing.
    let mut f = fixture("open-folder");
    crate::win32::prompt::attach_host();
    assert!(explorer::ask(Request::Folder { path: "c:\\windows".into(), select: Vec::new() }));
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"), "its own spelling");
    assert!(f.shell.foreground_explorer(), "in front, the keyboard's");
    let selected = |shell: &Shell| {
        let e = shell.explorer.as_ref().unwrap();
        let mut names: Vec<String> = e.marked.iter().map(|&i| e.entries[i].name.clone()).collect();
        if names.is_empty() {
            names.extend(e.selected.map(|i| e.entries[i].name.clone()));
        }
        names
    };
    assert!(selected(&f.shell).is_empty());
    // SHOpenFolderAndSelectItems of one file (Firefox's "Show in
    // Folder"): its folder, the file selected.
    explorer::ask(explorer::select_items("C:\\WINDOWS\\notepad.exe", &[]));
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    assert_eq!(selected(&f.shell), ["NOTEPAD.EXE"]);
    // Several items of a folder.
    explorer::ask(explorer::select_items("C:\\WINDOWS", &["C:\\WINDOWS\\NOTEPAD.EXE".into(), "MSPAINT.EXE".into()]));
    f.shell.poll_prompts();
    let mut both = selected(&f.shell);
    both.sort();
    assert_eq!(both, ["MSPAINT.EXE", "NOTEPAD.EXE"]);
    // The drive's root; then a folder that is not there changes nothing.
    explorer::ask(Request::Folder { path: "C:\\".into(), select: Vec::new() });
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    explorer::ask(Request::Folder { path: "C:\\Nowhere".into(), select: Vec::new() });
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    // ms-settings:defaultapps: Settings, on Default apps.
    explorer::ask(Request::Settings("defaultapps".into()));
    f.shell.poll_prompts();
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).expect("the Apps page");
    assert_eq!(page.tab, apps::Tab::Defaults);
    assert_eq!(page.kind.and_then(|k| page.kinds.get(k)).map(|k| k.ext.as_str()), Some(apps::WEB_BROWSER));
    assert_eq!(settings::section_of_page("network-proxy"), (Some(settings::Section::Network), false));
    assert_eq!(settings::section_of_page("nosuchpage"), (None, false));
    assert_eq!(volume::from_guest("D:\\setup\\x"), ["D:", "setup", "x"]);
    assert_eq!(volume::from_guest("C:\\WINDOWS"), ["WINDOWS"]);
}

#[test]
fn scheduled_tasks_start_from_the_session_when_their_time_comes() {
    // #73: a task registered with the Task Scheduler (here a logon task
    // and one asked to run now) is started as programs are, as the user
    // on the desktop (the legacy user: no accounts).
    use crate::win32::taskschd::{runner, store, task};
    let mut f = fixture("tasks");
    let mut def = task::TaskDef::default();
    def.triggers.push(task::Trigger { kind: task::LOGON, props: task::Props::default() });
    let mut action = task::Action::default();
    action.props.set("Path", Some("C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe".into()));
    action.props.set("Arguments", Some("do-task \"308046B0AF4A39CB\"".into()));
    def.actions.push(action);
    assert!(store::create_folder("\\Mozilla"));
    assert!(store::write("\\Mozilla\\Agent", &def, 0));
    // Not without a session.
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_none());
    f.shell.enable_tasks();
    f.shell.poll_prompts();
    let run = f.shell.take_launch().expect("the logon task runs");
    assert_eq!(run.path, "C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe");
    assert_eq!(run.name, "default-browser-agent.exe");
    assert_eq!(run.arguments, "do-task \"308046B0AF4A39CB\"");
    assert!(run.token.is_none(), "as the user, unelevated");
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_none(), "once per logon");
    runner::request("\\Mozilla\\Agent");
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_some());
}

#[test]
fn the_speaker_in_the_tray_changes_the_volume_and_a_restart_keeps_it() {
    // The test's own mixer (`fixture`), at full volume.
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    let mut f = fixture("speaker");
    assert_eq!(master(), (1.0, false), "nothing kept yet: the volume as it was");
    let icon = f.shell.speaker_icon_rect().expect("the speaker shows");
    let (x, y) = center(icon);
    // Its tooltip.
    f.shell.pointer_move(x, y);
    assert_eq!(f.shell.hover_target(), Some(sound::TRAY_HOVER));
    // The wheel over it: three notches down.
    assert!(f.shell.wheel(x, y, -3));
    assert_eq!(master(), (0.94, false));
    // A click opens the quick settings above it; their slider sets the
    // volume.
    click(&mut f.shell, (x, y));
    let quick = f.shell.quick.clone().expect("the panel is open");
    assert_eq!(quick.view, quick::View::Main);
    assert!(quick.rect.bottom < f.shell.screen.1 - TASKBAR_HEIGHT);
    let item = |f: &Fixture, id: quick::Id| f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).expect("shown").rect;
    let slider = item(&f, quick::Id::Volume);
    click(&mut f.shell, (slider.left + (slider.width() - 1) / 2, slider.top + 4));
    assert!((master().0 - 0.5).abs() < 0.01, "{:?}", master());
    // The knob dragged to the left.
    f.shell.pointer_down(slider.left + (slider.width() - 1) / 2, slider.top + 4, Button::Left, false, &[]);
    f.shell.pointer_move(slider.left + (slider.width() - 1) / 5, slider.top + 4);
    f.shell.pointer_up(slider.left + (slider.width() - 1) / 5, slider.top + 4, Button::Left, false);
    assert!((master().0 - 0.2).abs() < 0.01, "{:?}", master());
    f.shell.pointer_move(slider.right, slider.top + 4);
    assert!((master().0 - 0.2).abs() < 0.01, "let go: the knob stays");
    // The speaker button mutes; the wheel over the slider unmutes.
    let at = center(item(&f, quick::Id::Mute));
    click(&mut f.shell, at);
    assert!(master().1);
    assert_eq!(sound::tray_icon(master().0, master().1), icons::Art::SpeakerMuted);
    assert!(f.shell.wheel(slider.left + 4, slider.top + 4, 1));
    assert!(!master().1);
    let volume = master().0;
    assert!((volume - 0.22).abs() < 0.011, "{volume}");
    // A click elsewhere closes the panel; so does the speaker again.
    click(&mut f.shell, (300, 200));
    assert!(f.shell.quick.is_none());
    click(&mut f.shell, (x, y));
    assert!(f.shell.quick.is_some());
    click(&mut f.shell, (x, y));
    assert!(f.shell.quick.is_none());
    // Escape closes it too.
    click(&mut f.shell, (x, y));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.quick.is_none());
    // The arrow by the volume: the sound page, and its link the Sound page
    // of Settings.
    click(&mut f.shell, (x, y));
    let at = center(item(&f, quick::Id::SoundMore));
    click(&mut f.shell, at);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Sound);
    let at = center(item(&f, quick::Id::Link(settings::Section::Sound)));
    click(&mut f.shell, at);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Sound));
    // Kept once it has stayed still a moment, in the registry.
    let now = crate::shell::now();
    assert_eq!(f.shell.keep_volume(now), None, "not while it may still move");
    let kept = f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    assert_eq!(kept, master());
    assert_eq!(f.shell.keep_volume(now + 2 * sound::SAVE_AFTER), None, "once");
    let percent = (volume * 100.0).round() as u32;
    assert_eq!(crate::win32::registry::query(sound::SAVED, "MasterVolume").unwrap().1, percent.to_le_bytes());
    // Muted and kept, then a restart: the mixer starts at full volume
    // again, and the desktop sets what was kept.
    crate::audio::mixer::with(|m| m.set_master(m.volume, true));
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER);
    crate::audio::mixer::with(|m| m.set_master(1.0, false));
    let _again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(master(), (percent as f32 / 100.0, true));
}

#[test]
fn another_tests_microphone_level_does_not_keep_the_mute_from_being_saved() {
    // The fixture gives the test a recorder of its own (#1176): the
    // system's, set from another thread as a parallel test does, reaches
    // neither its level nor the saving of the volume.
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    let mut f = fixture("speaker-mic");
    let (x, y) = center(f.shell.speaker_icon_rect().expect("the speaker shows"));
    assert!(f.shell.wheel(x, y, -3));
    let now = crate::shell::now();
    f.shell.keep_volume(now);
    assert_eq!(f.shell.keep_volume(now + sound::SAVE_AFTER), Some((0.94, false)));
    let generation = crate::audio::input::with(|r| r.generation);
    // (The level as it was: only its generation moves, as the desktop
    // sees a change.)
    std::thread::spawn(|| crate::audio::input::with(|r| r.set_level(r.volume, r.muted))).join().unwrap();
    assert_eq!(crate::audio::input::with(|r| r.generation), generation);
    // A later look sees nothing changed; then the mute, kept once still.
    assert_eq!(f.shell.keep_volume(now + 2 * sound::SAVE_AFTER), None);
    crate::audio::mixer::with(|m| m.set_master(m.volume, true));
    f.shell.keep_volume(now);
    assert_eq!(f.shell.keep_volume(now + sound::SAVE_AFTER), Some((0.94, true)));
    assert_eq!(sound::saved(), Some(master()));
}

#[test]
fn each_output_keeps_its_volume_the_choice_survives_a_restart_and_the_microphone_names_who_records() {
    use crate::audio::outputs::{Kind, Output, Outputs};
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    let offer = || {
        crate::audio::mixer::with(|m| {
            m.outputs = Outputs::new();
            m.set_master(1.0, false);
            m.add_output(Output::new("hda:0:14", "Speakers", "HD Audio", Kind::Speakers, true));
            m.add_output(Output::new("hda:0:21", "Headphones", "HD Audio", Kind::Headphones, true));
        })
    };
    // The fixture gives the test a mixer of its own (#1055); the outputs
    // are offered on that one.
    let mut f = fixture("outputs");
    offer();
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    let item = |f: &Fixture, id: quick::Id| f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?}")).rect;
    // The arrow by the volume: the outputs; the headphones chosen.
    click(&mut f.shell, center(speaker));
    let at = center(item(&f, quick::Id::SoundMore));
    click(&mut f.shell, at);
    let at = center(item(&f, quick::Id::Output(1)));
    click(&mut f.shell, at);
    assert_eq!(crate::audio::mixer::with(|m| m.outputs.current_id().map(str::to_owned)).as_deref(), Some("hda:0:21"));
    // Turned down there; back on the speakers, their own volume.
    let slider = item(&f, quick::Id::Volume);
    click(&mut f.shell, (slider.left + (slider.width() - 1) * 3 / 10, slider.top + 4));
    assert!((master().0 - 0.3).abs() < 0.011, "{:?}", master());
    let at = center(item(&f, quick::Id::Output(0)));
    click(&mut f.shell, at);
    assert_eq!(master(), (1.0, false));
    // Kept once still: each output's level and the one chosen.
    let now = crate::shell::now();
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    let kept = sound::kept();
    assert_eq!(kept.chosen.as_deref(), Some("hda:0:14"));
    assert!(kept.levels.iter().any(|(id, v, m)| id == "hda:0:21" && (v - 0.3).abs() < 0.011 && !m), "{kept:?}");
    // A restart: the driver offers its outputs again; the desktop sets
    // what was kept. The headphones chosen and kept, then restarted.
    let at = center(item(&f, quick::Id::Output(1)));
    click(&mut f.shell, at);
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    offer();
    let _again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(crate::audio::mixer::with(|m| m.outputs.current_id().map(str::to_owned)).as_deref(), Some("hda:0:21"));
    assert!((master().0 - 0.3).abs() < 0.011, "the headphones at their own level: {:?}", master());
    f.shell.close_panel(false);

    // The microphone: nothing in the notification area while unused.
    let stream = crate::audio::input::with(|r| {
        r.attach_hardware("HD Audio");
        r.set_level(0.8, false);
        r.open(42, 48_000, "firefox.exe")
    });
    f.shell.tick();
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).is_none());
    // A program records: the icon shows and names it.
    crate::audio::input::with(|r| r.set_running(stream, true));
    assert!(f.shell.tick(), "the taskbar changes");
    let mic = f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).expect("the microphone shows");
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "firefox.exe is using your microphone");
    f.shell.pointer_move(center(mic).0, center(mic).1);
    assert_eq!(f.shell.hover_target(), Some(sound::MIC_HOVER));
    // Its panel: the program, a way to it, and the mute.
    click(&mut f.shell, center(mic));
    assert_eq!(f.shell.quick.as_ref().map(|q| q.view), Some(quick::View::Microphone));
    let at = center(item(&f, quick::Id::MicMute));
    click(&mut f.shell, at);
    assert!(crate::audio::input::with(|r| r.muted));
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "firefox.exe is using your microphone\nMicrophone muted");
    let at = center(item(&f, quick::Id::OpenProgram(0)));
    click(&mut f.shell, at);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.take_switch(), Some((42, 0)), "the desktop brings the program forward");
    // It stops: the icon stays while muted, and goes once unmuted.
    crate::audio::input::with(|r| r.set_running(stream, false));
    f.shell.tick();
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "Microphone muted");
    crate::audio::input::with(|r| r.set_level(0.8, false));
    assert!(f.shell.tick());
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).is_none());
    // (The mixer and the recorder were the test's own: nothing to put
    // back for the other tests, #1176.)
}

#[test]
fn the_system_offers_a_file_and_yes_opens_it() {
    // The report of the kernel's last stop (#28): copied to C:\OTW, and
    // offered at the next start.
    let mut f = fixture("offer-file");
    std::fs::create_dir_all(f.root.join("C/OTW")).unwrap();
    std::fs::write(f.root.join("C/OTW/CRASH.TXT"), b"OTW has stopped.").unwrap();
    let path = vec![String::from("OTW"), String::from("CRASH.TXT")];
    f.shell.offer_to_open("OTW stopped unexpectedly", "Show its report?", path.clone());
    assert_eq!(f.shell.dialog_title(), Some("OTW stopped unexpectedly"));
    let no = f.shell.dialog_button_rect("No").unwrap();
    click(&mut f.shell, center(no));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(f.shell.take_launch().is_none(), "No opens nothing");
    f.shell.offer_to_open("OTW stopped unexpectedly", "Show its report?", path);
    let yes = f.shell.dialog_button_rect("Yes").unwrap();
    click(&mut f.shell, center(yes));
    let launch = f.shell.take_launch().expect("the report opens");
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(launch.arguments.contains("CRASH.TXT"), "{}", launch.arguments);
}

#[test]
fn a_program_that_stopped_working_is_told_with_one_answer_to_close_it() {
    let mut f = fixture("stopped");
    let crash = crate::win32::werfault::Crash {
        program: String::from("CRASH.EXE"),
        code: 0xC000_0005,
        address: 0x40_1234,
        place: Some(String::from("CRASH.EXE+0x1234")),
        dump: None,
        ui: true,
    };
    let (title, text) = crate::win32::werfault::dialog(&crash);
    f.shell.show_stopped(&title, &text);
    assert_eq!(f.shell.dialog_title(), Some("CRASH.EXE"));
    let lines = &f.shell.dialog.as_ref().unwrap().lines;
    assert_eq!(lines[0], "CRASH.EXE has stopped working");
    assert!(lines.iter().any(|l| l.contains("0xc0000005")), "{lines:?}");
    assert!(f.shell.dialog_button_rect("Yes").is_none());
    let close = f.shell.dialog_button_rect("Close program").expect("its one answer");
    click(&mut f.shell, center(close));
    assert_eq!(f.shell.dialog_title(), None);
    // Enter closes it too.
    f.shell.show_stopped(&title, &text);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), None);
}

/// An adapter with a mouse connected, and a cable with an address.
fn radios_and_cable() -> crate::platform::bluetooth::Status {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Status};
    use crate::platform::netcard::CardStatus;
    let mouse = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Mouse".into(), kind: DeviceKind::Mouse, paired: true, connected: true, ..DeviceStatus::default() };
    let status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![mouse], ..Status::default() };
    bt::set_test_status(Some(status.clone()));
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    bluetooth::forget_tray();
    network::forget_tray();
    status
}

#[test]
fn each_tray_icon_opens_its_panel_one_at_a_time_right_aligned_and_closing_as_windows_does() {
    let mut f = fixture("tray-panels");
    radios_and_cable();
    let network = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).expect("a card: the network icon");
    let bluetooth = f.shell.tray_icon_rect_of(tray::TrayIcon::Bluetooth).expect("an adapter: its icon");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    let clock = f.shell.tray_icon_rect_of(tray::TrayIcon::Clock).expect("the clock");
    // The network icon: the quick settings' network list, right-aligned
    // to the icon, above the taskbar.
    click(&mut f.shell, center(network));
    let quick = f.shell.quick.as_ref().expect("open");
    assert_eq!(quick.view, quick::View::Network);
    assert_eq!(quick.rect.right, network.right + panel::MARGIN);
    assert_eq!(quick.rect.bottom, 700 - TASKBAR_HEIGHT - panel::MARGIN);
    assert!(quick.items().iter().any(|i| i.name == "Ethernet" && i.state == "Connected"));
    // The Bluetooth icon: that panel instead, the other gone.
    click(&mut f.shell, center(bluetooth));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Bluetooth);
    // Its second click closes it.
    click(&mut f.shell, center(bluetooth));
    assert!(f.shell.quick.is_none());
    // The clock: its own panel; a click on the desktop closes it.
    click(&mut f.shell, center(clock));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Clock);
    assert!(f.shell.quick.as_ref().unwrap().rect.right <= 1024 - panel::MARGIN);
    click(&mut f.shell, (300, 200));
    assert!(f.shell.quick.is_none());
    // The speaker: the quick settings, with the tiles the computer has.
    click(&mut f.shell, center(speaker));
    let ids: Vec<_> = f.shell.quick.as_ref().unwrap().items().iter().map(|i| i.id).collect();
    for id in [quick::Id::Tile(quick::Tile::Network), quick::Id::Tile(quick::Tile::Bluetooth), quick::Id::Tile(quick::Tile::Airplane), quick::Id::Volume, quick::Id::AllSettings] {
        assert!(ids.contains(&id), "{id:?} in {ids:?}");
    }
    // Opening the Menu button's menu closes it.
    let start = center(f.shell.start_rect());
    click(&mut f.shell, start);
    assert!(f.shell.quick.is_none() && f.shell.menu_open());
    press(&mut f.shell, Key::Escape);
    // The right button: the icon's Settings page.
    right_click(&mut f.shell, center(bluetooth));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Bluetooth));
    // The gear: Settings at its start.
    f.shell.close_settings();
    click(&mut f.shell, center(speaker));
    let gear = center(quick_item(&f.shell, quick::Id::AllSettings));
    click(&mut f.shell, gear);
    assert!(f.shell.quick.is_none() && f.shell.settings().is_some());
    // Painted over everything, with each page.
    let mut surface = Surface::new(1024, 700, 24);
    for icon in [network, bluetooth, speaker, clock] {
        click(&mut f.shell, center(icon));
        f.shell.paint(&mut surface, Layer::Top, &[]);
        let r = f.shell.quick.as_ref().unwrap().rect;
        assert_eq!(surface.get(r.left + r.width() / 2, r.top), Some(theme::border()), "the panel's outline is drawn");
    }
    no_radios();
}

#[test]
fn the_keyboard_alone_opens_every_panel_moves_in_it_and_gives_the_focus_back() {
    let mut f = fixture("tray-keys");
    radios_and_cable();
    // Win+A: the quick settings, the first tile focused and spoken.
    assert!(logo(&mut f.shell, 'a', false));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Main);
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Network, button, Connected"));
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.spoken().as_deref(), Some("Bluetooth, toggle button, On, 1 connected"));
    // Space turns the radio off: asked, and "Turning off…" until it is.
    press(&mut f.shell, Key::Char(' '));
    assert_eq!(crate::platform::bluetooth::take_test_requests(), [crate::platform::bluetooth::Request::Power(false)]);
    assert_eq!(f.shell.spoken().as_deref(), Some("Bluetooth, toggle button, Turning off…, unavailable"));
    // Win+A again closes it, and the keyboard is the program's again.
    assert!(logo(&mut f.shell, 'A', false));
    assert!(f.shell.quick.is_none());
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    // Win+Alt+D: the clock's panel, and again to close.
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Clock);
    assert!(logo(&mut f.shell, 'd', true));
    assert!(f.shell.quick.is_none());
    // Win+B: the first icon, its tip spoken; the arrows move along.
    assert!(logo(&mut f.shell, 'b', false));
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Network));
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Ethernet (10.0.2.15), notification area icon"));
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bluetooth));
    // Enter opens its panel with the focus in it; Esc closes it and the
    // focus is back on the icon; Esc again leaves the notification area.
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Bluetooth);
    assert_eq!(f.shell.spoken().as_deref(), Some("Back to quick settings, back button"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bluetooth));
    press(&mut f.shell, Key::End);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bell), "the bell is last");
    // Enter on the bell opens the notification centre, Esc comes back.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.centre().is_some());
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.centre().is_none());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bell));
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Clock));
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.tray_focus, None);
    assert!(!f.shell.wants_keyboard());
    // The focused icon is painted with its ring.
    logo(&mut f.shell, 'b', false);
    let icon = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).unwrap();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(icon.left - 3, icon.top + 8), Some(theme::ring()));
    // The logo key alone closes it all and opens the Menu button's menu.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.quick.is_some());
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.quick.is_none() && f.shell.tray_focus.is_none() && f.shell.menu_open());
    // A click anywhere ends Win+B.
    press(&mut f.shell, Key::Escape);
    logo(&mut f.shell, 'b', false);
    click(&mut f.shell, (300, 200));
    assert_eq!(f.shell.tray_focus, None);
    no_radios();
}

#[test]
fn airplane_mode_turns_bluetooth_off_and_back_and_is_kept_in_the_users_profile() {
    use crate::platform::bluetooth::{self as bt, Request, Status};
    let mut f = fixture("airplane");
    let status = radios_and_cable();
    logo(&mut f.shell, 'a', false);
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::Airplane));
    click(&mut f.shell, center(tile));
    assert_eq!(bt::take_test_requests(), [Request::Power(false)]);
    assert_eq!(f.shell.airplane_saved(), (true, true));
    let spoken: Vec<_> = f.shell.quick.as_ref().unwrap().items().iter().map(panel::describe).collect();
    assert!(spoken.contains(&"Airplane mode, toggle button, On".to_owned()), "{spoken:?}");
    // The adapter follows.
    bt::set_test_status(Some(Status { powered: false, ..status.clone() }));
    // A restart: still on, from the registry.
    let mut again = Shell::new(f.shell.volume().cloned(), Vec::new());
    again.set_screen(1024, 700);
    assert_eq!(again.airplane_saved(), (true, true));
    logo(&mut again, 'a', false);
    let tile = quick_item(&again, quick::Id::Tile(quick::Tile::Airplane));
    click(&mut again, center(tile));
    assert_eq!(bt::take_test_requests(), [Request::Power(true)], "back as it was");
    assert_eq!(again.airplane_saved(), (false, false));
    no_radios();
}

#[test]
fn panels_follow_the_users_scale_and_stay_on_small_screens() {
    let mut f = fixture("panel-scale");
    radios_and_cable();
    logo(&mut f.shell, 'a', false);
    let normal = f.shell.quick.as_ref().unwrap().rect;
    press(&mut f.shell, Key::Escape);
    let desktop = format!("{}\\Control Panel\\Desktop", Token::legacy().hkcu().join("\\"));
    crate::win32::registry::set(&desktop, "LogPixels", 4, &144u32.to_le_bytes());
    logo(&mut f.shell, 'a', false);
    let large = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(large.width(), normal.width() * 3 / 2);
    assert_eq!(large.bottom, 700 - TASKBAR_HEIGHT - panel::Scale(150).px(panel::MARGIN));
    // A small screen at 200 %: still all on it.
    crate::win32::registry::set(&desktop, "LogPixels", 4, &192u32.to_le_bytes());
    f.shell.set_screen(640, 480);
    assert!(f.shell.quick.is_none(), "a new screen closes the panel");
    for (ch, alt) in [('a', false), ('d', true)] {
        logo(&mut f.shell, ch, alt);
        let r = f.shell.quick.as_ref().unwrap().rect;
        assert!(r.left >= 0 && r.right <= 640 && r.top >= 0 && r.bottom <= 480 - TASKBAR_HEIGHT, "{r:?}");
        press(&mut f.shell, Key::Escape);
    }
    crate::win32::registry::delete_value(&desktop, "LogPixels");
    no_radios();
}
