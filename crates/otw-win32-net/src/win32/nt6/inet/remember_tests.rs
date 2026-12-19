//! The Remember box's entries against Windows' (#1022,
//! `testdata/auth1022-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;
use crate::win32::security::credman::ENUMERATE_ALL_CREDENTIALS;
use crate::win32::security::sid::Sid;

pub(crate) const MEASURED: &str = include_str!("testdata/auth1022-windows.txt");

pub(crate) fn alice() -> Token {
    Token::user("alice", Sid::new(5, &[21, 11, 22, 33, 1001]), false, "C:\\Users\\alice", false)
}

/// An entry as the probe's "k" lines print it (from CredEnumerateW with
/// CRED_ENUMERATE_ALL_CREDENTIALS); the secret's size left out.
fn as_printed(c: &Credential) -> String {
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    format!(
        "target \"{}\" type {} persist {} flags 0x{:x} user \"{}\" alias \"{}\" comment \"{}\"",
        c.target,
        c.kind,
        c.persist,
        c.flags,
        text(&c.user),
        text(&c.alias),
        text(&c.comment)
    )
}

/// What Windows printed for a round: its entry line without the size.
fn measured(round: &str) -> String {
    let start = MEASURED.find(&format!("r 1022 {round}\n")).unwrap_or_else(|| panic!("{round}"));
    let line = MEASURED[start..].lines().find(|l| l.starts_with("k 1022 after target")).unwrap();
    let line = line.strip_prefix("k 1022 after ").unwrap();
    line[..line.find(" blob ").unwrap()].to_string()
}

/// Keep what a round typed (Windows' port in the name) and give the
/// entry as CRED_ENUMERATE_ALL_CREDENTIALS lists it.
fn kept_after(token: &Token, asker: &Asker, remember: bool) -> Vec<String> {
    keep(token, asker, "Domain\\User", "SecREt01", remember);
    let list = credman::enumerate(token, None, ENUMERATE_ALL_CREDENTIALS).unwrap_or_default();
    for c in &list {
        let target = c.target.split_once("target=").map_or(c.target.as_str(), |(_, t)| t);
        credman::delete(token, target, c.kind).unwrap();
    }
    list.iter().map(as_printed).collect()
}

#[test]
fn the_entries_are_windows() {
    let _drive = TestDir::drive("remember-entries");
    let alice = alice();
    let server = |port, realm| Asker::Server { host: "localhost", port, realm: Some(realm) };
    let rounds: [(&str, Asker, bool); 6] = [
        ("dialog basic, remember", server(63970, "otw1005"), true),
        ("dialog digest, remember", server(64043, "otw1022"), true),
        // The proxy's box is checked at first: clicking it clears it.
        ("dialog proxy basic, remember (the box cleared)", Asker::Proxy { host: "127.0.0.1" }, false),
        ("dialog proxy basic, not remembered (the box left checked)", Asker::Proxy { host: "127.0.0.1" }, true),
        ("dialog ntlm 127.0.0.1, remember", Asker::Server { host: "127.0.0.1", port: 64031, realm: None }, true),
        ("dialog basic, not remembered", server(63970, "otw1005"), false),
    ];
    for (round, asker, remember) in rounds {
        let ours = kept_after(&alice, &asker, remember);
        if round.ends_with("not remembered") {
            assert!(MEASURED.contains(&format!("r 1022 {round}\nk 1022 after no new entries")));
            assert!(ours.is_empty(), "{round}: {ours:?}");
        } else {
            assert_eq!(ours, [measured(round)], "{round}");
        }
    }
}

#[test]
fn a_servers_entry_seals_the_name_and_password() {
    // Windows' blob is DPAPI's (its head measured); OTW's is its own
    // inside, sealed for the user: the password is not readable in it.
    let _drive = TestDir::drive("remember-blob");
    let alice = alice();
    let asker = Asker::Server { host: "localhost", port: 49536, realm: Some("otw1005") };
    let entry = entry(&alice, &asker, "Domain\\User", "SecREt01", true).unwrap();
    let head = MEASURED.lines().find_map(|l| l.strip_prefix("k 1022 after blob starts ")).unwrap();
    let provider: String = entry.blob[..24].iter().map(|b| format!("{b:02x}")).collect();
    assert!(head.starts_with(&provider), "DPAPI's version and provider");
    let password = utf16("SecREt01");
    assert!(!entry.blob.windows(password.len()).any(|w| w == password));
    // A later dialog: the name, the password, the box checked.
    keep(&alice, &asker, "Domain\\User", "SecREt01", true);
    assert!(MEASURED.contains("later dialog: User name \"Domain\\User\", Remember toggle 1"));
    assert_eq!(filled_in(&alice, &asker), Some(("Domain\\User".into(), "SecREt01".into(), true)));
    // Another realm, port or host: nothing.
    assert_eq!(filled_in(&alice, &Asker::Server { host: "localhost", port: 49536, realm: Some("other") }), None);
    assert_eq!(filled_in(&alice, &Asker::Server { host: "localhost", port: 49537, realm: Some("otw1005") }), None);
    // Another user of the machine: nothing.
    let bob = Token::user("bob", Sid::new(5, &[21, 11, 22, 33, 1002]), false, "C:\\Users\\bob", false);
    assert_eq!(filled_in(&bob, &asker), None);
}

#[test]
fn ntlms_entry_gives_a_later_dialog_the_name_only() {
    // Measured: the later process's dialog shows the name, the password
    // empty, the box cleared; nothing is sent by itself.
    let _drive = TestDir::drive("remember-ntlm");
    let alice = alice();
    let asker = Asker::Server { host: "127.0.0.1", port: 64031, realm: None };
    assert_eq!(filled_in(&alice, &asker), None);
    keep(&alice, &asker, "Domain\\User", "SecREt01", true);
    assert!(MEASURED.contains("later dialog: User name shown as text \"Domain\\User\", password empty, Remember toggle 0"));
    assert_eq!(filled_in(&alice, &asker), Some(("Domain\\User".into(), String::new(), false)));
    // The box cleared: nothing new kept.
    let other = Asker::Server { host: "localhost", port: 1, realm: None };
    keep(&alice, &other, "Domain\\User", "SecREt01", false);
    assert_eq!(filled_in(&alice, &other), None);
}

#[test]
fn a_proxys_entry_answers_its_407() {
    let _drive = TestDir::drive("remember-proxy");
    let alice = alice();
    assert_eq!(proxy(&alice, "127.0.0.1"), None);
    for remember in [false, true] {
        keep(&alice, &Asker::Proxy { host: "127.0.0.1" }, "Domain\\User", "SecREt01", remember);
        let found = proxy(&alice, "127.0.0.1").unwrap();
        // Not at once: after the 407 (measured: the later process's
        // first request goes bare).
        assert_eq!((found.user.as_str(), found.password.as_str(), found.scheme), ("Domain\\User", "SecREt01", None));
        assert!(proxy(&alice, "127.0.0.2").is_none());
    }
    // Typed with no name: nothing kept.
    keep(&alice, &Asker::Proxy { host: "10.0.0.1" }, "", "x", true);
    assert_eq!(proxy(&alice, "10.0.0.1"), None);
}
