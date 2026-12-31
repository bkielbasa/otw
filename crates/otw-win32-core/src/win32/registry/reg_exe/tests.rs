//! reg.exe: the measured command lines replayed (`reg2848.ps1`,
//! testdata/reg2848-windows.txt), and what the runs could not show.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::registry::testing::{drive, user};
use std::collections::{HashMap, VecDeque};

const WINDOWS: &str = include_str!("../../testdata/reg2848-windows.txt");

/// reg.exe's process in memory: what it printed, what it may read.
#[derive(Default)]
struct Mock {
    out: String,
    err: String,
    input: VecDeque<String>,
    files: HashMap<String, Vec<u8>>,
}

impl Io for Mock {
    fn out(&mut self, text: &str) {
        self.out.push_str(text);
    }
    fn err(&mut self, text: &str) {
        self.err.push_str(text);
    }
    fn line(&mut self) -> Option<String> {
        self.input.pop_front()
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, u32> {
        self.files.get(path).cloned().ok_or(NOT_FOUND)
    }
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), u32> {
        self.files.insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.files.contains_key(path)
    }
}

fn who(x86: bool, elevated: bool) -> Who {
    Who { token: user(500, elevated), x86, computer: "OTW".into() }
}

/// Run a command line (without `reg`): the exit code and what it printed.
fn reg(mock: &mut Mock, who: &Who, line: &str) -> (u32, String) {
    let units: Vec<u16> = format!("reg {line}").encode_utf16().collect();
    let words: Vec<String> = crate::win32::crt_base::split_command_line(&units).iter().skip(1).map(|w| String::from_utf16_lossy(w)).collect();
    mock.out.clear();
    mock.err.clear();
    let code = run(mock, who, &words);
    (code, mock.out.clone())
}

fn wide(text: &str) -> Vec<u8> {
    [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

/// The files the probe's script wrote for `import`.
fn probe_files() -> HashMap<String, Vec<u8>> {
    let v5 = "Windows Registry Editor Version 5.00\r\n\r\n; a comment\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Imp]\r\n@=\"def\"\r\n\"s\"=\"a\\\\b\\\"c\"\r\n\"d\"=dword:0000002a\r\n\"b\"=hex:01,02,\\\r\n  03\r\n\"e\"=hex(2):25,00,41,00,25,00,00,00\r\n\"m\"=hex(7):61,00,00,00,62,00,00,00,00,00\r\n\"q\"=hex(b):01,00,00,00,00,00,00,00\r\n\"odd\"=hex(100):01\r\n\"gone\"=\"x\"\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Imp\\Kill\\Under]\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Imp]\r\n\"gone\"=-\r\n\r\n[-HKEY_CURRENT_USER\\Software\\OtwReg\\Imp\\Kill]\r\n[-HKEY_CURRENT_USER\\Software\\OtwReg\\NeverThere]\r\n";
    let v4 = "REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Imp4]\r\n\"s\"=\"four\"\r\n\"e\"=hex(2):25,41,25,00\r\n\"m\"=hex(7):61,00,62,00,00\r\n";
    let bad = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Bad]\r\n\"ok\"=\"1\"\r\nrubbish line\r\n\"bad\"=dword:zz\r\n\"ok2\"=\"2\"\r\n";
    HashMap::from([
        ("v5.reg".to_owned(), wide(v5)),
        ("v4.reg".to_owned(), v4.as_bytes().to_vec()),
        ("noheader.reg".to_owned(), b"[HKEY_CURRENT_USER\\Software\\OtwReg\\NoHeader]\r\n".to_vec()),
        ("v5ansi.reg".to_owned(), b"Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\V5Ansi]\r\n\"s\"=\"x\"\r\n".to_vec()),
        ("bad.reg".to_owned(), wide(bad)),
        ("short.reg".to_owned(), wide("Windows Registry Editor Version 5.00\r\n\r\n[HKCU\\Software\\OtwReg\\Short]\r\n\"ok\"=\"1\"\r\n")),
    ])
}

/// The second round's `short.reg`.
fn short_second() -> Vec<u8> {
    wide("Windows Registry Editor Version 5.00\r\n\r\n[HKCU\\Software\\OtwReg\\Short]\r\n\"ok\"=\"1\"\r\n\r\n[HKEY_CURRENT_USER\\Software\\OtwReg\\Long]\r\n  \"sp\" = \"1\"\r\n\"trail\"=\"2\"   \r\n;c\r\n")
}

/// A command of the measured run.
struct Measured<'a> {
    line: &'a str,
    input: VecDeque<String>,
    exit: u32,
    output: Vec<&'a str>,
    /// The exported file shown after it.
    file: Option<(&'a str, Vec<&'a str>)>,
}

fn measured(round: &str) -> Vec<Measured<'static>> {
    let start = WINDOWS.find(&format!("#### round {round}\n")).unwrap();
    let text = &WINDOWS[start..];
    let end = text[5..].find("#### round").map_or(text.len(), |n| n + 5);
    let mut commands: Vec<Measured> = Vec::new();
    for line in text[..end].lines() {
        if let Some(line) = line.strip_prefix("==== ") {
            commands.push(Measured { line, input: VecDeque::new(), exit: 0, output: Vec::new(), file: None });
        } else if let Some(name) = line.strip_prefix("---- file ") {
            commands.last_mut().unwrap().file = Some((name, Vec::new()));
        } else if let Some(command) = commands.last_mut() {
            if let Some(input) = line.strip_prefix("stdin ") {
                command.input = input.split("\\r\\n").filter(|s| !s.is_empty()).map(str::to_owned).collect();
            } else if let Some(code) = line.strip_prefix("exit ") {
                command.exit = code.parse().unwrap();
            } else if let Some(out) = line.strip_prefix("O|") {
                command.output.push(out);
            } else if let Some(out) = line.strip_prefix("F|") {
                command.file.as_mut().unwrap().1.push(out);
            }
        }
    }
    commands
}

/// The lines of `out` that are not messages (OTW's words) or prompts.
fn lines_of(out: &str) -> Vec<&str> {
    out.split_terminator('\n')
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.starts_with("The operation"))
        .collect()
}

fn replay(round: &str, extra: &[(&str, Vec<u8>)]) {
    drive(&format!("reg-exe-{round}"));
    let who = who(false, true);
    let mut mock = Mock { files: probe_files(), ..Mock::default() };
    for (name, bytes) in extra {
        mock.files.insert((*name).to_owned(), bytes.clone());
    }
    let mut wrong = Vec::new();
    for command in measured(round) {
        mock.input = command.input.clone();
        let (code, out) = reg(&mut mock, &who, command.line);
        if code != command.exit {
            wrong.push(format!("{}: exit {code}, Windows {} ({})", command.line, command.exit, mock.err));
        }
        let verb = command.line.split(' ').next().unwrap();
        if matches!(verb, "query" | "compare") && lines_of(&out) != command.output {
            wrong.push(format!("{}:\n  OTW     {:?}\n  Windows {:?}", command.line, lines_of(&out), command.output));
        }
        if let Some((name, lines)) = &command.file {
            let written = mock.files.get(*name).map(|b| {
                assert_eq!(&b[..2], [0xFF, 0xFE]);
                String::from_utf16(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
            });
            let written: Vec<&str> = written.as_deref().map_or(Vec::new(), |t| t.split_terminator("\r\n").collect());
            if written != *lines {
                wrong.push(format!("{name}:\n  OTW     {written:?}\n  Windows {lines:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_measured_command_lines_print_and_end_as_on_windows() {
    replay("1", &[]);
}

#[test]
fn the_second_rounds_command_lines_print_and_end_as_on_windows() {
    replay("2", &[("short.reg", short_second())]);
}

#[test]
fn an_exported_key_is_imported_as_it_was() {
    drive("reg-exe-round-trip");
    let who = who(false, true);
    let mut mock = Mock::default();
    for line in [
        "add HKCU\\Software\\T /v s /d \"a \\\"b\\\" \\c\" /f",
        "add HKCU\\Software\\T /v long /t REG_BINARY /d 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f /f",
        "add HKCU\\Software\\T\\Sub /v m /t REG_MULTI_SZ /d one\\0two /f",
        "add HKCU\\Software\\T\\Sub /ve /t REG_EXPAND_SZ /d %x% /f",
        "export HKCU\\Software\\T t.reg",
    ] {
        assert_eq!(reg(&mut mock, &who, line).0, 0, "{line}: {}", mock.err);
    }
    let before = reg(&mut mock, &who, "query HKCU\\Software\\T /s").1;
    assert_eq!(reg(&mut mock, &who, "delete HKCU\\Software\\T /f").0, 0);
    assert_eq!(reg(&mut mock, &who, "import t.reg").0, 0, "{}", mock.err);
    assert_eq!(reg(&mut mock, &who, "query HKCU\\Software\\T /s").1, before);
}

#[test]
fn a_prompt_at_the_end_of_the_input_is_answered_no() {
    drive("reg-exe-eof");
    let who = who(false, true);
    let mut mock = Mock::default();
    assert_eq!(reg(&mut mock, &who, "add HKCU\\Software\\E /v a /d 1").0, 0);
    let (code, out) = reg(&mut mock, &who, "add HKCU\\Software\\E /v a /d 2");
    assert_eq!(code, 0);
    assert_eq!(out.matches('?').count(), 1, "{out}");
    assert_eq!(reg(&mut mock, &who, "delete HKCU\\Software\\E /v a").0, 1);
    assert!(reg(&mut mock, &who, "query HKCU\\Software\\E /v a").1.contains("    a    REG_SZ    1\r\n"));
}

#[test]
fn what_the_token_may_not_do_fails_with_exit_code_1() {
    drive("reg-exe-denied");
    let standard = who(false, false);
    let mut mock = Mock::default();
    assert_eq!(reg(&mut mock, &standard, "add HKLM\\SOFTWARE\\Denied /f").0, 1);
    assert!(mock.err.starts_with("ERROR: "), "{}", mock.err);
    assert!(mock.out.is_empty());
}

#[test]
fn a_32_bit_reg_sees_the_32_bit_view_unless_asked_for_the_other() {
    drive("reg-exe-view");
    let mut mock = Mock::default();
    let (native, narrow) = (who(false, true), who(true, true));
    assert_eq!(reg(&mut mock, &narrow, "add HKLM\\SOFTWARE\\V /v where /d narrow /f").0, 0);
    assert_eq!(reg(&mut mock, &native, "query HKLM\\SOFTWARE\\V").0, 1);
    assert_eq!(reg(&mut mock, &native, "query HKLM\\SOFTWARE\\WOW6432Node\\V /v where").0, 0);
    assert_eq!(reg(&mut mock, &native, "query HKLM\\SOFTWARE\\V /reg:32").0, 0);
    assert_eq!(reg(&mut mock, &narrow, "query HKLM\\SOFTWARE\\V /reg:64").0, 1);
}

#[test]
fn save_and_load_check_their_arguments_and_then_want_a_privilege() {
    drive("reg-exe-hive");
    let who = who(false, true);
    let mut mock = Mock::default();
    assert_eq!(reg(&mut mock, &who, "add HKCU\\Software\\H /f").0, 0);
    for (line, says) in [
        ("save HKCU\\Software\\H h.hiv /y", "privilege"),
        ("restore HKCU\\Software\\H h.hiv", "privilege"),
        ("load HKLM\\H h.hiv", "privilege"),
        ("unload HKU\\H", "privilege"),
        ("load HKCU\\H h.hiv", "HKLM or HKU"),
        ("save HKCU\\Software\\None h.hiv", "not found"),
        ("save HKCU\\Software\\H", "command line"),
        ("flags HKLM\\SOFTWARE QUERY", "not supported"),
        ("frob", "Unknown"),
    ] {
        assert_eq!(reg(&mut mock, &who, line).0, 1, "{line}");
        assert!(mock.err.contains(says), "{line}: {}", mock.err);
    }
}

#[test]
fn help_is_printed_with_exit_code_0() {
    drive("reg-exe-help");
    let who = who(false, false);
    let mut mock = Mock::default();
    for line in ["/?", "query /?", "add HKCU /?", "import -?"] {
        let (code, out) = reg(&mut mock, &who, line);
        assert_eq!(code, 0, "{line}");
        assert!(out.contains("REG"), "{line}: {out}");
    }
    assert_eq!(reg(&mut mock, &who, "").0, 1);
}

#[test]
fn a_reg_files_changes_are_read_as_written() {
    let bytes = wide("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\a]\r\n\"x\"=\"two\r\nlines\"\r\n@=-\r\n[HKLM\\short]\r\n\"y\"=\"1\"\r\n[-HKEY_USERS\\gone]\r\n");
    let key = "HKEY_CURRENT_USER\\a".to_owned();
    assert_eq!(
        files::parse(&bytes).unwrap(),
        vec![
            files::Change::Key(key.clone()),
            files::Change::Set(key.clone(), "x".into(), REG_SZ, sz(b"two\r\nlines")),
            files::Change::DeleteValue(key, String::new()),
            files::Change::DeleteKey("HKEY_USERS\\gone".into()),
        ]
    );
    assert_eq!(files::parse(b"not one\r\n"), None);
    assert_eq!(files::parse(b""), None);
}
