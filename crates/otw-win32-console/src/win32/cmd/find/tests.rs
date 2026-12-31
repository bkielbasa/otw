//! `find` replaying what Windows printed (`pipe1621.cmd` round 7, #1842;
//! the kept answers are `testdata/pipe1621-windows.txt`, sections
//! `find-empty-string` and `find-lf`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::memhost::MemoryHost;
use super::super::Cmd;
use super::{Line, Lines};

const WINDOWS: &str = include_str!("../../testdata/pipe1621-windows.txt");

/// The lines of a section of the kept Windows output.
fn windows(section: &str) -> Vec<&'static str> {
    let start = WINDOWS.find(&format!("== {section}\n")).unwrap_or_else(|| panic!("no section {section}"));
    let body = &WINDOWS[start + section.len() + 4..];
    let end = body.find("\n== ").map_or(body.len(), |end| end + 1);
    body[..end].lines().collect()
}

/// Run a batch file with these lines in C:\work: what it printed.
fn batch(host: &mut MemoryHost, lines: &str) -> Vec<String> {
    host.file("C:\\work\\t.bat", &format!("@echo off\r\n{}", lines.replace('\n', "\r\n")));
    host.cwd = "C:\\work".into();
    host.clear_output();
    Cmd::new(host).main("/c C:\\work\\t.bat");
    host.screen().lines().map(str::to_string).collect()
}

/// The files the round makes (with certutil there).
fn files(host: &mut MemoryHost) {
    let made: [(&str, &[u8]); 15] = [
        ("f0.txt", b""),
        ("f1.txt", b"a\r\nb\r\nc"),
        ("f2.txt", b"a\nb\nc\n"),
        ("f3.dat", b"MZ\0\0\x90\0\n\0\0\x1a\0xyz\r\n\0AB"),
        ("f4.txt", b"a\r\n\x1a\r\nb\r\n"),
        ("f6.dat", b"x\0y\r\nz\r\n"),
        ("f7.txt", b"a\rb\rc"),
        ("g1.txt", b"a\nb\nc"),
        ("g2.txt", b"ab\ncd\nef\n"),
        ("g3.txt", b"abcd\nefgh\n"),
        ("g4.txt", b"a\nb\nc\nd\n"),
        ("g5.txt", b"\xff\xfea\0\r\0\n\0b\0\r\0\n\0"),
        ("g6.txt", b"a\0\r\0\n\0b\0\r\0\n\0"),
        ("g7.txt", b"a\0\n\0b\0"),
        ("g8.txt", b"AB\n\0CD\n"),
    ];
    for (name, data) in made {
        host.file_bytes(&format!("C:\\work\\{name}"), data);
    }
    let mut long = "x".repeat(5120).into_bytes();
    long.extend_from_slice(b"\r\nend\r\n");
    host.file_bytes("C:\\work\\f5.txt", &long);
}

#[test]
fn find_counts_and_prints_the_lines_windows_does() {
    // #1842: `find /c /v ""` printed 0 for every file ("" was in every
    // line); and a file's NULs end lines as its LFs do.
    let mut host = MemoryHost::new();
    files(&mut host);
    let round = "for %%f in (f0.txt f1.txt f2.txt f3.dat f4.txt f5.txt f6.dat f7.txt) do (\n  echo -- %%f\n  find /c /v \"\" %%f\n  call echo el=%%^errorlevel%%\n  find /c \"\" %%f\n  call echo el=%%^errorlevel%%\n)\n\
        echo -- lines\nfind /v \"\" f3.dat\nfind /v \"\" f4.txt\nfind /v \"\" f7.txt\nfind /n /v \"\" f6.dat\n\
        echo -- hits\nfind /c \"AB\" f3.dat\nfind /c \"xyz\" f3.dat\nfind /c \"y\" f6.dat\nfind /c \"b\" f4.txt\nfind /c \"end\" f5.txt\nfind /c \"c\" f7.txt\n\
        echo -- stdin\nfind /c /v \"\" < f3.dat\ntype f3.dat | find /c /v \"\"\nfind /c /v \"\" < f4.txt";
    let mut expected = windows("find-empty-string");
    // (Not the system's notepad.exe.)
    expected.truncate(expected.iter().position(|l| *l == "-- exe").unwrap());
    // (A file Windows reads as UTF-16, guessing as IsTextUnicode does: not
    // done here, see the module.)
    let f2 = expected.iter().position(|l| *l == "-- f2.txt").unwrap();
    assert_eq!(expected[f2 + 2], "---------- F2.TXT: 1");
    expected[f2 + 2] = "---------- F2.TXT: 3";
    assert_eq!(batch(&mut host, round), expected);
}

#[test]
fn find_reads_a_file_with_the_utf_16_mark_as_utf_16() {
    let mut host = MemoryHost::new();
    files(&mut host);
    let round = "for %%f in (g1.txt g2.txt g3.txt g5.txt g8.txt) do (\n  echo -- %%f\n  find /c /v \"\" %%f\n  find /n /v \"\" %%f\n  find /c /v \"\" < %%f\n)";
    // g4, g6 and g7 Windows takes for UTF-16 without the mark (guessed).
    let mut expected: Vec<&str> = Vec::new();
    let mut skip = false;
    for line in windows("find-lf") {
        if let Some(name) = line.strip_prefix("-- ") {
            skip = ["g4.txt", "g6.txt", "g7.txt"].contains(&name);
        }
        if !skip {
            expected.push(line);
        }
    }
    assert_eq!(batch(&mut host, round), expected);
}

/// The lines `parts` make, given one part at a time.
fn lines_of(parts: &[&[u8]]) -> Vec<String> {
    let mut lines = Lines::default();
    let mut found = Vec::new();
    let mut each = |line: Line<'_>| {
        found.push(match line {
            Line::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            Line::Wide(units) => format!("w:{}", String::from_utf16_lossy(units)),
        })
    };
    for part in parts {
        lines.feed(part, &mut each);
    }
    lines.finish(&mut each);
    found
}

#[test]
fn a_line_split_between_two_reads_is_one_line() {
    // A file read 64 KiB at a time: a CR LF, a line, the UTF-16 mark and
    // a UTF-16 unit cut between two reads.
    assert_eq!(lines_of(&[b"one\r", b"\ntw", b"o\r\n", b"\r"]), ["one", "two", "\r"]);
    assert_eq!(lines_of(&[b"\xff", b"\xfea", b"\0\n", b"\0b\0"]), ["w:a", "w:b"]);
    assert_eq!(lines_of(&[b"x"]), ["x"]);
    assert!(lines_of(&[b""]).is_empty());
    assert_eq!(lines_of(&[b"\0"]), [""]);
}
