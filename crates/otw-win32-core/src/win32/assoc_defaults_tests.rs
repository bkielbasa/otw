//! The rules of `assoc_defaults`, on a registry and a drive of the test's
//! own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::assoc::Opens;

const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
const HKLM: &str = "HKEY_LOCAL_MACHINE";

fn drive(tag: &str) -> crate::win32::crt::TestDir {
    crate::win32::crt::TestDir::drive(&format!("defaults-{tag}"))
}

fn set(key: &str, name: &str, text: &str) {
    registry::set_string(key, name, text.as_bytes());
}

/// A class with an `open` command, in `root`'s classes.
fn class_in(root: &str, id: &str, command: &str) {
    let classes = if root == HKLM { "SOFTWARE\\Classes" } else { "Software\\Classes" };
    set(&format!("{root}\\{classes}\\{id}\\shell\\open\\command"), "", command);
}

/// A registered application of the machine's, under `Clients\CLIENT_KIND`,
/// with its capabilities: (kind, class) pairs, each class opening with
/// `program`.
fn application(client_kind: &str, app: &str, called: &str, program: &str, claims: &[(&str, &str)]) {
    let capabilities = format!("Software\\Clients\\{client_kind}\\{app}\\Capabilities");
    set(&format!("{HKLM}\\Software\\RegisteredApplications"), app, &capabilities);
    set(&format!("{HKLM}\\{capabilities}"), "ApplicationName", called);
    for (kind, class) in claims {
        let section = if kind.starts_with('.') { "FileAssociations" } else { "URLAssociations" };
        set(&format!("{HKLM}\\{capabilities}\\{section}"), kind, class);
        class_in(HKLM, class, &format!("\"{program}\" \"%1\""));
    }
}

fn firefox() {
    application("StartMenuInternet", "Firefox-1", "Firefox", "C:\\ff\\firefox.exe", &[("http", "FirefoxURL-1"), ("https", "FirefoxURL-1"), ("mailto", "FirefoxURL-1"), (".htm", "FirefoxHTML-1"), (".html", "FirefoxHTML-1")]);
}

fn thunderbird() {
    application("Mail", "Thunderbird", "Thunderbird", "C:\\tb\\thunderbird.exe", &[("mailto", "Thunderbird.Url.mailto"), (".eml", "ThunderbirdEML")]);
}

fn names(handlers: &[Handler]) -> Vec<&str> {
    handlers.iter().map(|handler| handler.name.as_str()).collect()
}

#[test]
fn what_is_opened_has_a_kind() {
    assert_eq!(kind_of("C:\\My Documents\\Read Me.TXT").as_deref(), Some(".txt"));
    assert_eq!(kind_of("MAILTO:ann@example.com").as_deref(), Some("mailto"));
    assert_eq!(kind_of("\"https://example.com/a.html\"").as_deref(), Some("https"));
    assert_eq!(kind_of("C:\\Makefile"), None);
    assert!(is_link("mailto") && !is_link(".txt"));
}

/// A kind of file: the user's choice, then their class, then the
/// machine's; the choice is honoured as written, without a hash.
#[test]
fn a_file_kinds_program_is_the_users_choice_then_their_class_then_the_machines() {
    let _drive = drive("file-order");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\.zzt"), "", "machinedoc");
    class_in(HKLM, "machinedoc", "\"C:\\m\\machine.exe\" \"%1\"");
    assert_eq!(current(".zzt", HKCU).unwrap().program(), "C:\\m\\machine.exe");
    assert_eq!(class(".ZZT", HKCU).as_deref(), Some("machinedoc"));
    set(&format!("{HKCU}\\Software\\Classes\\.zzt"), "", "userdoc");
    class_in(HKCU, "userdoc", "\"C:\\u\\user.exe\" \"%1\"");
    assert_eq!(current(".zzt", HKCU).unwrap().program(), "C:\\u\\user.exe");
    class_in(HKLM, "chosendoc", "\"C:\\c\\chosen.exe\" \"%1\"");
    set(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.zzt\\UserChoice"), "ProgId", "chosendoc");
    assert_eq!(current(".zzt", HKCU).unwrap().program(), "C:\\c\\chosen.exe");
    assert_eq!(class(".zzt", HKCU).as_deref(), Some("chosendoc"));
    assert_eq!(assoc::document_opens("C:\\a.zzt", "", HKCU), Opens::With("\"C:\\c\\chosen.exe\" \"%1\"".into()), "ShellExecute's");
    // A choice of a class that is not there does not count.
    set(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.zzt\\UserChoice"), "ProgId", "gonedoc");
    assert_eq!(current(".zzt", HKCU).unwrap().program(), "C:\\u\\user.exe");
}

/// A kind of link: the user's choice, then the protocol's own class, which
/// opens links only with its `URL Protocol`.
#[test]
fn a_link_kinds_program_is_the_users_choice_then_the_protocols_own_class() {
    let _drive = drive("link-order");
    assert_eq!(current("mailto", HKCU), None);
    class_in(HKLM, "mailto", "\"C:\\old\\mail.exe\" \"%1\"");
    assert_eq!(current("mailto", HKCU), None, "no URL Protocol");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\mailto"), "URL Protocol", "");
    assert_eq!(current("MailTo", HKCU).unwrap().program(), "C:\\old\\mail.exe");
    thunderbird();
    set(&format!("{HKCU}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\mailto\\UserChoice"), "ProgId", "Thunderbird.Url.mailto");
    let now = current("mailto", HKCU).unwrap();
    assert_eq!((now.name.as_str(), now.program().as_str()), ("Thunderbird", "C:\\tb\\thunderbird.exe"));
    assert_eq!(assoc::url_opens("mailto", "", HKCU), Opens::With("\"C:\\tb\\thunderbird.exe\" \"%1\"".into()), "ShellExecute's");
}

/// #2461 (measured, assoc2440 `a40link`): of a protocol with a class of
/// its own that exactly one registered application names a class for, the
/// application's opens it; with a second one the protocol's own (not
/// measured), and the user's choice over both. Every way to open a link
/// says the same.
#[test]
fn the_one_registered_applications_class_opens_a_protocol_before_its_own() {
    let _drive = drive("link-application");
    let opens = |program: &str| {
        let command = format!("\"{program}\" \"%1\"");
        assert_eq!(current("mailto", HKCU).unwrap().program(), program);
        for verb in ["", "open"] {
            assert_eq!(assoc::url_opens("MailTo", verb, HKCU), Opens::With(command.clone()), "verb {verb:?}");
            assert_eq!(assoc::open_command("mailto:ann@example.com", verb, "", HKCU), Some((program.to_string(), "\"mailto:ann@example.com\"".to_string())), "verb {verb:?}");
        }
    };
    thunderbird();
    // The capabilities alone, without a key of the protocol's: nothing.
    assert_eq!(assoc::url_opens("mailto", "", HKCU), Opens::Unknown);
    class_in(HKLM, "mailto", "\"C:\\old\\mail.exe\" \"%1\"");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\mailto"), "URL Protocol", "");
    opens("C:\\tb\\thunderbird.exe");
    assert_eq!(assoc::url_opens("mailto", "print", HKCU), Opens::NoVerb);
    firefox();
    opens("C:\\old\\mail.exe");
    set(&format!("{HKCU}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\mailto\\UserChoice"), "ProgId", "FirefoxURL-1");
    opens("C:\\ff\\firefox.exe");
    set(&format!("{HKCU}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\mailto\\UserChoice"), "ProgId", "mailto");
    opens("C:\\old\\mail.exe");
}

/// #2461 (measured, assoc2440 `.a43`): a kind of file only
/// `OpenWithProgids` names a class for opens with that class; not when the
/// class cannot open anything (the picker asks), and not when the kind
/// opens without any class (WIN.INI's program, the picture viewer).
#[test]
fn a_file_kind_with_only_openwithprogids_opens_with_the_class_named() {
    let root = drive("file-progids");
    let offer = |kind: &str, class: &str| registry::set(&format!("{HKLM}\\SOFTWARE\\Classes\\{kind}\\OpenWithProgids"), class, 0, &[]);
    class_in(HKLM, "anydoc", "\"C:\\a\\any.exe\" \"%1\"");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\baredoc"), "", "A class without a verb");
    offer(".zzo", "gonedoc");
    offer(".zzo", "anydoc");
    assert_eq!(opening_class(".ZZO", HKCU).as_deref(), Some("anydoc"));
    assert_eq!(current(".zzo", HKCU).unwrap().program(), "C:\\a\\any.exe");
    for verb in ["", "open"] {
        assert_eq!(assoc::document_opens("C:\\a.zzo", verb, HKCU), Opens::With("\"C:\\a\\any.exe\" \"%1\"".into()));
        assert_eq!(assoc::open_command("C:\\a.zzo", verb, "", HKCU), Some(("C:\\a\\any.exe".into(), "\"C:\\a.zzo\"".into())));
    }
    offer(".zzp", "baredoc");
    assert_eq!((class(".zzp", HKCU).as_deref(), opening_class(".zzp", HKCU)), (Some("baredoc"), None));
    assert_eq!(assoc::document_opens("C:\\a.zzp", "", HKCU), Opens::Unknown);
    // The extension's own class counts with no command too: no such verb.
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\.zzr"), "", "baredoc");
    assert_eq!(assoc::document_opens("C:\\a.zzr", "", HKCU), Opens::NoVerb);
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    std::fs::write(root.join("WINDOWS/WIN.INI"), b"[Extensions]\r\ntxt=notepad.exe ^.txt\r\n").unwrap();
    std::fs::write(root.join("WINDOWS/NOTEPAD.EXE"), b"MZ").unwrap();
    offer(".txt", "anydoc");
    offer(".png", "anydoc");
    assert_eq!(current(".txt", HKCU).unwrap().program(), "C:\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(assoc::document_opens("C:\\a.txt", "", HKCU), Opens::With("\"C:\\WINDOWS\\NOTEPAD.EXE\" %L".into()));
    assert_eq!((current(".png", HKCU), assoc::document_opens("C:\\a.png", "", HKCU)), (None, Opens::Unknown));
    // Chosen by the user, it opens them.
    userchoice::choose(HKCU, ".png", "anydoc");
    assert_eq!(current(".png", HKCU).unwrap().program(), "C:\\a\\any.exe");
}

/// The programs offered for a kind of file: the one that opens it, the
/// classes of OpenWithProgids, the programs of OpenWithList, the classes
/// registered applications name, then the other programs installed.
#[test]
fn a_file_kinds_candidates_are_the_registered_programs_then_the_installed() {
    let _drive = drive("file-candidates");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\.eml"), "", "emlfile");
    class_in(HKLM, "emlfile", "\"C:\\old\\mail.exe\" \"%1\"");
    registry::set(&format!("{HKLM}\\SOFTWARE\\Classes\\.eml\\OpenWithProgids"), "notesdoc", 0, &[]);
    class_in(HKLM, "notesdoc", "\"C:\\n\\notes.exe\" \"%1\"");
    registry::create_key(&format!("{HKLM}\\SOFTWARE\\Classes\\.eml\\OpenWithList\\pad.exe"));
    class_in(HKLM, "Applications\\pad.exe", "\"C:\\p\\pad.exe\" \"%1\"");
    thunderbird();
    class_in(HKLM, "Applications\\other.exe", "\"C:\\o\\other.exe\" \"%1\"");
    set(&format!("{HKLM}\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\tool.exe"), "", "C:\\t\\tool.exe");
    assert_eq!(names(&registered(".eml", HKCU)), ["Mail", "Notes", "Pad", "Thunderbird"]);
    assert_eq!(names(&candidates(".eml", HKCU)), ["Mail", "Notes", "Pad", "Thunderbird", "Other", "Tool"]);
    // A kind nothing is registered for: only the installed programs.
    assert_eq!(registered(".zzq", HKCU), []);
    assert_eq!(names(&candidates(".zzq", HKCU)), ["Other", "Pad", "Tool"]);
}

/// The programs offered for a kind of link: the registered applications
/// that name a class for it, the protocol's own class, and mail programs
/// registered as clients only. No other program is.
#[test]
fn a_link_kinds_candidates_are_the_programs_registered_for_its_protocol() {
    let _drive = drive("link-candidates");
    assert_eq!(candidates("mailto", HKCU), []);
    firefox();
    thunderbird();
    class_in(HKLM, "mailto", "\"C:\\old\\mail.exe\" \"%1\"");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\mailto"), "URL Protocol", "");
    let client = format!("{HKLM}\\Software\\Clients\\Mail\\Pocket Mail");
    set(&client, "", "Pocket Mail");
    set(&format!("{client}\\Protocols\\mailto\\shell\\open\\command"), "", "\"C:\\pm\\pocket.exe\" /mailto \"%1\"");
    class_in(HKLM, "Applications\\other.exe", "\"C:\\o\\other.exe\" \"%1\"");
    let offered = candidates("mailto", HKCU);
    assert_eq!(names(&offered), ["Mail", "Firefox", "Thunderbird", "Pocket Mail"]);
    assert_eq!(offered[3].prog_id, "PocketMail.Url.mailto");
    assert_eq!(names(&candidates("http", HKCU)), ["Firefox"]);
}

/// A choice is written where Windows keeps it and is what ShellExecute
/// opens with from then on, for a kind of file and for `mailto:` and
/// `http:`; a client without a class gets one in the user's classes.
#[test]
fn a_choice_is_kept_as_the_users_choice_and_opens_from_then_on() {
    let _drive = drive("choose");
    firefox();
    thunderbird();
    let client = format!("{HKLM}\\Software\\Clients\\Mail\\Pocket Mail");
    set(&format!("{client}\\Protocols\\mailto\\shell\\open\\command"), "", "\"C:\\pm\\pocket.exe\" /mailto \"%1\"");
    let pick = |kind: &str, name: &str| candidates(kind, HKCU).into_iter().find(|handler| handler.name == name).unwrap();
    assert_eq!(assoc::url_opens("mailto", "", HKCU), Opens::Unknown);
    choose("mailto", &pick("mailto", "Thunderbird"), HKCU);
    assert_eq!(userchoice::chosen(HKCU, "mailto").as_deref(), Some("Thunderbird.Url.mailto"));
    assert_eq!(assoc::open_command("mailto:ann@example.com", "open", "", HKCU), Some(("C:\\tb\\thunderbird.exe".into(), "\"mailto:ann@example.com\"".into())));
    choose("mailto", &pick("mailto", "Pocket Mail"), HKCU);
    assert_eq!(userchoice::chosen(HKCU, "mailto").as_deref(), Some("PocketMail.Url.mailto"));
    assert_eq!(assoc::url_opens("mailto", "", HKCU), Opens::With("\"C:\\pm\\pocket.exe\" /mailto \"%1\"".into()));
    assert_eq!(current("mailto", HKCU).unwrap().name, "Pocket Mail");
    choose("http", &pick("http", "Firefox"), HKCU);
    assert_eq!(assoc::open_command("http://example.com/", "open", "", HKCU), Some(("C:\\ff\\firefox.exe".into(), "\"http://example.com/\"".into())));
    assert_eq!(assoc::url_opens("https", "", HKCU), Opens::Unknown, "each protocol its own choice");
    choose(".EML", &pick(".eml", "Thunderbird"), HKCU);
    assert_eq!(userchoice::chosen(HKCU, ".eml").as_deref(), Some("ThunderbirdEML"));
    assert_eq!(assoc::document_opens("C:\\a.eml", "open", HKCU), Opens::With("\"C:\\tb\\thunderbird.exe\" \"%1\"".into()));
}

/// The web browser and the mail program: who can be it, who is, and what a
/// choice of one writes.
#[test]
fn the_browser_and_the_mail_program_are_chosen_as_a_whole() {
    let _drive = drive("roles");
    assert_eq!(programs(Role::Browser, HKCU), []);
    assert_eq!(default_program(Role::Mail, HKCU), None);
    firefox();
    thunderbird();
    // A browser of the old kind: a client with a command and nothing else.
    set(&format!("{HKLM}\\Software\\Clients\\StartMenuInternet\\OLDWEB.EXE"), "", "Old Web");
    set(&format!("{HKLM}\\Software\\Clients\\StartMenuInternet\\OLDWEB.EXE\\shell\\open\\command"), "", "\"C:\\ow\\oldweb.exe\"");
    let browsers = programs(Role::Browser, HKCU);
    assert_eq!(browsers.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Firefox", "Old Web"]);
    let mail = programs(Role::Mail, HKCU);
    assert_eq!(mail.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Firefox", "Thunderbird"]);
    assert_eq!(default_program(Role::Browser, HKCU), None);
    choose_role(Role::Browser, &browsers[0], HKCU);
    assert_eq!(default_program(Role::Browser, HKCU).unwrap().name, "Firefox");
    for (kind, class) in [("http", "FirefoxURL-1"), ("https", "FirefoxURL-1"), (".htm", "FirefoxHTML-1"), (".html", "FirefoxHTML-1")] {
        assert_eq!(userchoice::chosen(HKCU, kind).as_deref(), Some(class), "{kind}");
        assert!(userchoice::signed(HKCU, kind), "{kind}: signed, as Firefox checks");
    }
    assert_eq!(text(&format!("{HKCU}\\Software\\Clients\\StartMenuInternet"), "").as_deref(), Some("Firefox-1"));
    assert_eq!(userchoice::chosen(HKCU, "mailto"), None, "the browser is not the mail program by that");
    choose_role(Role::Mail, &mail[1], HKCU);
    assert_eq!(default_program(Role::Mail, HKCU).unwrap().name, "Thunderbird");
    assert_eq!(text(&format!("{HKCU}\\Software\\Clients\\Mail"), "").as_deref(), Some("Thunderbird"));
    // The old browser: classes of its own for the two protocols.
    choose_role(Role::Browser, &browsers[1], HKCU);
    assert_eq!(default_program(Role::Browser, HKCU).unwrap().name, "Old Web");
    assert_eq!(assoc::open_command("https://example.com/", "open", "", HKCU), Some(("C:\\ow\\oldweb.exe".into(), "\"https://example.com/\"".into())));
    assert_eq!(text(&format!("{HKCU}\\Software\\Clients\\StartMenuInternet"), "").as_deref(), Some("OLDWEB.EXE"));
}

/// A browser or mail program that registers is offered once, and not when
/// it is the default already; a browser is not offered for mail.
#[test]
fn a_newly_registered_browser_or_mail_program_is_offered_once() {
    let _drive = drive("offered");
    assert_eq!(newly_registered(HKCU), []);
    firefox();
    let offered = newly_registered(HKCU);
    assert_eq!(offered.iter().map(|(role, program)| (*role, program.name.as_str())).collect::<Vec<_>>(), [(Role::Browser, "Firefox")]);
    assert_eq!(newly_registered(HKCU), [], "once");
    // Already the mail program when it is first seen: not offered.
    thunderbird();
    choose_role(Role::Mail, &programs(Role::Mail, HKCU)[1], HKCU);
    assert_eq!(newly_registered(HKCU), []);
    // Another user is told on their own.
    let other = "HKEY_USERS\\S-1-5-21-1-2-3-1002";
    assert_eq!(newly_registered(other).len(), 2);
}

/// The kinds Default apps lists: the links some program opens or
/// registered for (http, https and mailto always), the files likewise.
#[test]
fn the_kinds_listed_are_those_some_program_opens_or_registered_for() {
    let _drive = drive("kinds");
    assert_eq!(link_kinds(HKCU), ["http", "https", "mailto"]);
    thunderbird();
    application("Chat", "Talk", "Talk", "C:\\talk\\talk.exe", &[("XMPP", "TalkURL")]);
    class_in(HKLM, "otwcall", "\"C:\\c\\call.exe\" \"%1\"");
    assert_eq!(link_kinds(HKCU), ["http", "https", "mailto", "xmpp"], "a class without URL Protocol is no protocol");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\otwcall"), "URL Protocol", "");
    assert_eq!(link_kinds(HKCU), ["http", "https", "mailto", "otwcall", "xmpp"]);
    assert!(file_kinds(HKCU).contains(&".eml".to_string()), "named by an application's capabilities only");
}

/// QueryCurrentDefault's levels (the rest is replayed against Windows'
/// lines in `appassoc`): the machine's classes alone, the user's choice
/// alone.
#[test]
fn the_levels_of_the_current_default_are_the_machines_and_the_users() {
    use userchoice::{AL_EFFECTIVE, AL_MACHINE, AL_USER, AT_FILEEXTENSION, AT_URLPROTOCOL};
    let _drive = drive("levels");
    set(&format!("{HKLM}\\SOFTWARE\\Classes\\.zzt"), "", "machinedoc");
    class_in(HKLM, "machinedoc", "\"C:\\m\\machine.exe\" \"%1\"");
    class_in(HKLM, "chosendoc", "\"C:\\c\\chosen.exe\" \"%1\"");
    userchoice::choose(HKCU, ".zzt", "chosendoc");
    assert_eq!(current_default(HKCU, ".ZZT", AT_FILEEXTENSION, AL_MACHINE).as_deref(), Ok("machinedoc"));
    assert_eq!(current_default(HKCU, ".zzt", AT_FILEEXTENSION, AL_USER).as_deref(), Ok("chosendoc"));
    assert_eq!(current_default(HKCU, ".zzt", AT_FILEEXTENSION, AL_EFFECTIVE).as_deref(), Ok("chosendoc"));
    assert_eq!(current_default(HKCU, "zzt", AT_FILEEXTENSION, AL_USER), Err(E_INVALIDARG));
    assert_eq!(current_default(HKCU, "otwnone", AT_URLPROTOCOL, AL_EFFECTIVE), Err(NO_ASSOCIATION));
    assert!(!is_registered(HKCU, "Nobody"));
}
