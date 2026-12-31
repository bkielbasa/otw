//! `mklink` and `net session` replayed against what Windows printed for
//! mklink1895.cmd (run 51551537169; testdata/mklink1895-windows.txt as an
//! elevated administrator, mklink1895-user-windows.txt as a standard
//! user), section by section, in one folder as the probe ran them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::host::{attr, Host};
use super::super::memhost::MemoryHost;
use super::super::Cmd;

const ADMIN: &str = include_str!("../testdata/mklink1895-windows.txt");
const USER: &str = include_str!("../testdata/mklink1895-user-windows.txt");

/// The lines of a section of kept Windows output.
fn windows(kept: &'static str, section: &str) -> Vec<&'static str> {
    let start = kept.find(&format!("== {section}\n")).unwrap_or_else(|| panic!("no section {section}"));
    let body = &kept[start + section.len() + 4..];
    let end = body.find("\n== ").map_or(body.len(), |end| end + 1);
    body[..end].lines().collect()
}

/// The probe's folder: target.txt ("hello") and targetdir.
fn probe_host() -> MemoryHost {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\work\\targetdir");
    host.file("C:\\work\\target.txt", "hello\r\n");
    host.cwd = "C:\\work".into();
    host
}

/// Run a batch file with these lines: what it printed, as lines.
fn batch(host: &mut MemoryHost, lines: &str) -> Vec<String> {
    host.file("C:\\t.bat", &format!("@echo off\r\n{}", lines.replace('\n', "\r\n")));
    host.clear_output();
    Cmd::new(host).main("/c C:\\t.bat");
    host.screen().lines().map(str::to_string).collect()
}

/// The probe's sections that list no folder, in its order, with their
/// commands.
const SECTIONS: &[(&str, &str)] = &[
    ("usage", "mklink\necho errorlevel=%errorlevel%"),
    ("one-arg", "mklink only\necho errorlevel=%errorlevel%"),
    ("three-args", "mklink a b c\necho errorlevel=%errorlevel%"),
    ("bad-switch", "mklink /x a target.txt\necho errorlevel=%errorlevel%"),
    ("help", "mklink /?\necho errorlevel=%errorlevel%"),
    ("file-again", "mklink file.lnk target.txt\necho errorlevel=%errorlevel%"),
    ("file-missing-target", "mklink dangling.lnk nothere.txt\necho errorlevel=%errorlevel%"),
    ("dir", "mklink /d dir.lnk targetdir\necho errorlevel=%errorlevel%"),
    ("hard", "mklink /h hard.txt target.txt\necho errorlevel=%errorlevel%\ntype hard.txt"),
    ("hard-again", "mklink /h hard.txt target.txt\necho errorlevel=%errorlevel%"),
    ("hard-missing", "mklink /h hard2.txt nothere.txt\necho errorlevel=%errorlevel%"),
    ("hard-dir", "mklink /h hard3 targetdir\necho errorlevel=%errorlevel%"),
    ("hard-no-folder", "mklink /h nofolder\\hard4.txt target.txt\necho errorlevel=%errorlevel%"),
    ("junction", "mklink /j junc targetdir\necho errorlevel=%errorlevel%"),
    ("junction-again", "mklink /j junc targetdir\necho errorlevel=%errorlevel%"),
    ("junction-missing", "mklink /j junc2 nothere\necho errorlevel=%errorlevel%\nif exist junc2 echo junc2 exists"),
    ("two-switches", "mklink /d /h both target.txt\necho errorlevel=%errorlevel%"),
    ("switch-after", "mklink after.lnk target.txt /d\necho errorlevel=%errorlevel%"),
    (
        "relative-target-in-folder",
        "md sub\nmklink sub\\rel.lnk ..\\target.txt\necho errorlevel=%errorlevel%\nmklink /h sub\\relh.txt target.txt\necho errorlevel=%errorlevel%\ntype sub\\relh.txt",
    ),
    ("quoted-switch", "mklink \"/d\" q.lnk targetdir\necho errorlevel=%errorlevel%"),
    ("net-session", "net session\necho errorlevel=%errorlevel%"),
    ("net-nothing", "net\necho errorlevel=%errorlevel%"),
    ("net-bogus", "net bogus\necho errorlevel=%errorlevel%"),
    ("net-session-extra", "net session \\\\nothere\necho errorlevel=%errorlevel%"),
    ("net-session-delete", "net session /delete /y\necho errorlevel=%errorlevel%"),
];

#[test]
fn mklink_and_net_session_print_and_return_what_windows_does() {
    let mut host = probe_host();
    // The `file` section ends with a listing of the links (`dir /a:l`).
    assert_eq!(batch(&mut host, "mklink file.lnk target.txt\necho errorlevel=%errorlevel%"), windows(ADMIN, "file")[..2]);
    for (section, lines) in SECTIONS {
        assert_eq!(batch(&mut host, lines), windows(ADMIN, section), "section {section}");
    }
}

#[test]
fn what_mklink_makes_is_a_link_a_hard_link_or_a_junction() {
    let mut host = probe_host();
    batch(&mut host, "mklink /d dir.lnk targetdir\nmklink file.lnk ..\\target.txt\nmklink /h hard.txt target.txt\nmklink /j junc targetdir");
    let dir = &host.nodes[&"c:\\work\\dir.lnk".to_string()];
    assert!(dir.dir && dir.attributes & attr::REPARSE_POINT != 0);
    // A symbolic link's target as typed, a junction's in full.
    assert_eq!(host.nodes[&"c:\\work\\file.lnk".to_string()].data, b"..\\target.txt");
    assert_eq!(host.nodes[&"c:\\work\\junc".to_string()].data, b"C:\\work\\targetdir");
    assert_eq!(host.read_file("C:\\work\\hard.txt").as_deref(), Some("hello\r\n"));
}

#[test]
fn mklink_writes_its_report_to_stdout_and_its_complaints_to_stderr() {
    // `streams`: each of these redirected on its own.
    let mut host = probe_host();
    for (args, out, err) in [
        ("   ", "", "The syntax of the command is incorrect.\r\n"),
        ("only", "", "The syntax of the command is incorrect.\r\n"),
        ("/x a target.txt", "", "Invalid switch - \"x\".\r\n"),
        ("s1.lnk target.txt", "symbolic link created for s1.lnk <<===>> target.txt\r\n", ""),
        ("s1.lnk target.txt", "", "Cannot create a file when that file already exists.\r\n"),
        ("/h s2.txt nothere.txt", "", "The system cannot find the file specified.\r\n"),
        ("\"(x).lnk\" target.txt", "symbolic link created for (x).lnk <<===>> target.txt\r\n", ""),
    ] {
        host.clear_output();
        let [stdin, stdout, stderr] = host.std_handles();
        let code = Cmd::new(&mut host).mklink(args, super::super::Io { stdin, stdout, stderr });
        let (stdout, stderr) = (String::from_utf8_lossy(&host.stdout).into_owned(), String::from_utf8_lossy(&host.stderr).into_owned());
        assert_eq!(stdout, out, "mklink {args}");
        assert!(stderr.starts_with(err), "mklink {args}: {stderr:?}");
        assert_eq!(code, if out.is_empty() { 1 } else { 0 }, "mklink {args}");
    }
}

#[test]
fn a_standard_user_is_told_net_session_is_denied() {
    let mut host = probe_host();
    host.elevated = false;
    let lines = batch(&mut host, "net session > ns.txt 2> ns-err.txt\necho errorlevel=%errorlevel%\necho [out]\ntype ns.txt\necho [err]\ntype ns-err.txt");
    assert_eq!(lines, windows(USER, "net-session-redirected"));
}

#[test]
fn a_link_the_file_layer_cannot_make_is_reported_with_the_system_text() {
    // OTW's file layer: symbolic links and junctions are not supported.
    let mut host = probe_host();
    host.links = false;
    assert_eq!(batch(&mut host, "mklink a.lnk target.txt\necho errorlevel=%errorlevel%"), ["The request is not supported.", "errorlevel=1"]);
    assert!(host.read_file("C:\\work\\a.lnk").is_none());
}