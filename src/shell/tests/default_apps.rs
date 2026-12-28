//! Settings' Default apps (#2440): its rows, a choice there, "Choose
//! another program", and the offer of a newly registered browser or mail
//! program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::open_with::{editor, highlight, pocket_mail};
use super::*;
use crate::shell::default_apps::{self, MAIL_PROGRAM};
use crate::win32::{assoc_defaults, registry};

/// A browser registered as Firefox registers (`RegisteredApplications`
/// and its capabilities), its program on the drive.
fn browser(f: &Fixture, client: &str, name: &str) {
    let program = format!("C:\\Program Files\\{name}\\{}.exe", name.to_ascii_lowercase());
    std::fs::create_dir_all(disk(f, &format!("Program Files/{name}"))).unwrap();
    std::fs::write(disk(f, &program[3..].replace('\\', "/")), b"MZ").unwrap();
    let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", name.as_bytes());
    for (kind, section, class) in [("http", "URLAssociations", "URL"), ("https", "URLAssociations", "URL"), (".htm", "FileAssociations", "HTML"), (".html", "FileAssociations", "HTML")] {
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\{section}"), kind, format!("{client}{class}").as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{client}{class}\\shell\\open\\command"), "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    }
}

fn row<'a>(page: &'a apps::Page, kind: &str) -> &'a apps::Kind {
    page.kinds.iter().find(|k| k.ext == kind).unwrap_or_else(|| panic!("a row for {kind}"))
}

#[test]
fn the_page_lists_the_browser_the_mail_program_then_links_then_files() {
    let mut f = fixture("default-apps-rows");
    browser(&f, "Firefox-1", "Firefox");
    pocket_mail(&f);
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    let kinds: Vec<&str> = page.kinds.iter().map(|k| k.ext.as_str()).collect();
    assert_eq!(kinds[..2], [apps::WEB_BROWSER, MAIL_PROGRAM]);
    let links: Vec<&str> = kinds[2..].iter().copied().take_while(|k| !k.starts_with('.')).collect();
    assert_eq!(links, ["http", "https", "mailto"], "the kinds of link, sorted");
    assert!(kinds[2 + links.len()..].iter().all(|k| k.starts_with('.')), "then the kinds of file: {kinds:?}");
    assert!(kinds.contains(&".txt") && kinds.contains(&".html"));
    // Each with the program that opens it now and those that can.
    let names = |kind: &str| row(page, kind).choices.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    assert_eq!((names(apps::WEB_BROWSER), names(MAIL_PROGRAM)), (vec!["Firefox".to_string()], vec!["Pocket Mail".to_string()]));
    assert_eq!((names("https"), names("mailto")), (vec!["Firefox".to_string()], vec!["Pocket Mail".to_string()]));
    assert!(row(page, MAIL_PROGRAM).current.is_none() && row(page, "mailto").current.is_none(), "none chosen yet");
    assert!(row(page, ".txt").current.is_some());
    // What the rows are called, and which have "Choose another program".
    assert_eq!((default_apps::label("mailto"), default_apps::label(".txt"), default_apps::label(MAIL_PROGRAM)), ("mailto links".to_string(), ".txt".to_string(), "Mail program".to_string()));
    assert_eq!((default_apps::title("mailto"), default_apps::title(".txt"), default_apps::title(MAIL_PROGRAM)), ("Open mailto links with".to_string(), "Open .txt files with".to_string(), "Write mail with".to_string()));
    assert_eq!(default_apps::picker_target(".txt").as_deref(), Some("*.txt"));
    assert_eq!(default_apps::picker_target("mailto").as_deref(), Some("mailto:"));
    assert_eq!(default_apps::picker_target(MAIL_PROGRAM), None);
    assert_eq!(assoc_defaults::kind_of("*.txt").as_deref(), Some(".txt"));
    assert_eq!(assoc_defaults::kind_of("mailto:").as_deref(), Some("mailto"));
    assert_eq!(default_apps::none_installed(MAIL_PROGRAM), Some("No mail program is installed."));
    assert_eq!(default_apps::none_installed("mailto"), None);
}

#[test]
fn the_mail_program_chosen_on_the_page_opens_mailto_links() {
    let mut f = fixture("default-apps-mail");
    pocket_mail(&f);
    let hkcu = f.shell.user_hkcu();
    assert!(f.shell.url_handler("mailto:ann@example.com").is_none());
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.show_kind(MAIL_PROGRAM);
    assert_eq!(page.kind, Some(1), "the second row");
    assert!(page.another_rect().is_none(), "chosen among the mail programs only");
    let at = center(page.choice_rect(0));
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, at);
    let page = f.shell.apps_page().unwrap();
    assert_eq!(page.message.as_ref().map(|(m, _)| m.as_str()), Some("Mail is written with Pocket Mail from now on."));
    assert_eq!(row(page, MAIL_PROGRAM).current.as_ref().map(|h| h.name.as_str()), Some("Pocket Mail"));
    assert_eq!(row(page, "mailto").current.as_ref().map(|h| h.name.as_str()), Some("Pocket Mail"));
    assert!(crate::win32::userchoice::chosen(&hkcu, "mailto").is_some());
    let (program, arguments) = f.shell.url_handler("mailto:ann@example.com").expect("mailto opens");
    assert_eq!((program.last().map(String::as_str), arguments.as_str()), (Some("pocket.exe"), "/mailto \"mailto:ann@example.com\""));
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

#[test]
fn choose_another_program_is_the_picker_and_changes_the_kind() {
    let mut f = fixture("default-apps-another");
    editor(&f);
    let hkcu = f.shell.user_hkcu();
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.show_kind(".txt");
    let before = row(page, ".txt").current.clone().expect(".txt opens");
    let another = page.another_rect().expect("Choose another program");
    let below = page.choice_rect(row(page, ".txt").choices.len().saturating_sub(1));
    assert!(another.top >= below.bottom, "under the kind's programs");
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, center(another));
    let picker = f.shell.open_with_picker().expect("the picker");
    assert_eq!((picker.kind.as_deref(), picker.exec, picker.shows_always()), (Some(".txt"), false, false));
    assert!(f.shell.dialog.as_ref().unwrap().lines.join(" ").contains("Choose the program that opens .txt files."));
    f.shell.paint(&mut surface, Layer::Top, &[]);
    highlight(&mut f, "C:\\Program Files\\Editor\\EDIT.EXE");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none(), "the choice only");
    let now = assoc_defaults::current(".txt", &hkcu).unwrap();
    assert!(now.program().eq_ignore_ascii_case("C:\\Program Files\\Editor\\EDIT.EXE") && !now.program().eq_ignore_ascii_case(&before.program()));
    let page = f.shell.apps_page().unwrap();
    assert!(row(page, ".txt").current.as_ref().is_some_and(|h| h.program().eq_ignore_ascii_case(&now.program())), "the page shows it");
    // A kind of link the same way.
    pocket_mail(&f);
    f.shell.show_apps();
    let page = f.shell.apps_page().unwrap();
    page.show_kind("mailto");
    let another = page.another_rect().unwrap();
    click(&mut f.shell, center(another));
    let picker = f.shell.open_with_picker().expect("the picker");
    assert_eq!(picker.choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Pocket Mail"]);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().is_none());
    assert!(f.shell.url_handler("mailto:ann@example.com").is_some());
}

#[test]
fn a_newly_registered_browser_or_mail_program_is_offered_once() {
    let mut f = fixture("default-apps-offer");
    let offered = |shell: &Shell| -> Vec<notice::Notice> { shell.notices().list.iter().filter(|n| n.app.id == "otw.defaultapps").cloned().collect() };
    assert!(!f.shell.offer_default_apps(), "nothing registered");
    browser(&f, "Firefox-1", "Firefox");
    pocket_mail(&f);
    assert!(f.shell.offer_default_apps());
    let told = offered(&f.shell);
    let mut titles: Vec<&str> = told.iter().map(|n| n.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Firefox can be your web browser", "Pocket Mail can be your mail program"]);
    assert!(!f.shell.offer_default_apps(), "once");
    assert_eq!(offered(&f.shell).len(), 2);
    assert!(f.shell.url_handler("https://example.com/").is_none(), "nothing is the default unasked");
    // Another browser later: it alone.
    browser(&f, "Brave-1", "Brave");
    assert!(f.shell.offer_default_apps());
    assert_eq!(offered(&f.shell).len(), 3);
    // The notice opens Default apps.
    assert_eq!(told[0].action, notice::Action::Open("ms-settings:defaultapps".into()));
    f.shell.run_command("ms-settings:defaultapps", false);
    assert!(f.shell.dialog.is_none());
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Apps));
    assert_eq!(f.shell.apps_page().unwrap().tab, apps::Tab::Defaults);
}
