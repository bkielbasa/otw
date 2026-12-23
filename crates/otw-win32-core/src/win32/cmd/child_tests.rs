//! Pipes and `for /f` with sides in a cmd of their own, over pipes that
//! hold 4096 bytes as Windows' (memhost/procs.rs), as measured by
//! pipe1621.cmd (runs 51313589585, 51314087500; the kept answers are
//! testdata/pipe1621-windows.txt, replayed here line by line).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::host::{Handle, Host, StartInfo};
use super::super::memhost::{MemoryHost, CMD_EXE};
use super::super::parse;
use super::super::Cmd;
use super::{unparse, NONEXISTENT_PIPE};

const WINDOWS: &str = include_str!("../testdata/pipe1621-windows.txt");

/// The lines of a section of the kept Windows output.
fn windows(section: &str) -> Vec<&'static str> {
    let start = WINDOWS.find(&format!("== {section}\n")).unwrap_or_else(|| panic!("no section {section}"));
    let body = &WINDOWS[start + section.len() + 4..];
    let end = body.find("\n== ").map_or(body.len(), |end| end + 1);
    body[..end].lines().collect()
}

/// Run a batch file with these lines: what it printed, as lines.
fn batch(host: &mut MemoryHost, lines: &str) -> Vec<String> {
    host.file("C:\\work\\t.bat", &format!("@echo off\r\n{}", lines.replace('\n', "\r\n")));
    host.cwd = "C:\\work".into();
    host.clear_output();
    Cmd::new(host).main("/c C:\\work\\t.bat");
    host.screen().lines().map(str::to_string).collect()
}

fn batch_lines(lines: &str) -> Vec<String> {
    batch(&mut MemoryHost::new(), lines)
}

/// The command line the cmd of a side was started with (the first one
/// started with that program).
fn child_lines(host: &MemoryHost) -> Vec<String> {
    host.started.iter().filter(|s| s.program == CMD_EXE).map(|s| s.command_line.clone()).collect()
}

fn unparsed(line: &str) -> String {
    let node = parse::parse(line).unwrap();
    let parse::Node::Pipe(left, _) = node else { panic!("{line} is no pipe") };
    unparse(&left, &mut |text| text.to_string())
}

#[test]
fn a_side_is_written_out_as_windows_gives_it_to_its_cmd() {
    // cmdline-* sections: the child's /c text after `/c"`.
    assert_eq!(unparsed("echo %cmdcmdline% | findstr ."), "echo %cmdcmdline% ");
    assert_eq!(unparsed("echo %cmdcmdline% 2>nul | findstr ."), "echo %cmdcmdline%  2>nul");
    assert_eq!(unparsed("(echo %cmdcmdline%) | findstr ."), "( echo %cmdcmdline% )");
    assert_eq!(unparsed("(echo one & echo %cmdcmdline%) | findstr ."), "( echo one & echo %cmdcmdline% )");
    assert_eq!(unparsed("(ver >nul && echo %cmdcmdline% || echo no) | findstr ."), "( ver  1>nul && echo %cmdcmdline% || echo no )");
    assert_eq!(unparsed("echo %cmdcmdline% <nul >>app1621.txt 2>&1 | findstr ."), "echo %cmdcmdline%  0<nul 1>>app1621.txt 2>&1");
    assert_eq!(unparsed("(echo %cmdcmdline%) <nul 2>nul | findstr ."), "0<nul 2>nul ( echo %cmdcmdline% )");
    assert_eq!(unparsed("(echo %cmdcmdline%)>>app1621b.txt | findstr ."), "1>>app1621b.txt ( echo %cmdcmdline% )");
    // The carets are the parent's: the child gets `echo a&b`.
    assert_eq!(unparsed("echo a^&b | findstr ."), "echo a&b ");
}

#[test]
fn each_side_but_a_program_runs_in_comspec_with_s_d_c() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\System32\\prog.exe", |run| {
        let text = run.read_stdin();
        run.print(&text);
        0
    });
    let printed = batch(
        &mut host,
        "echo %%cmdcmdline%% | prog\nfor %%i in (a) do @echo %%i %%cmdcmdline%% | prog\n(ver >nul && echo %%cmdcmdline%% || echo no) | prog\nset V1621=val\nsetlocal enabledelayedexpansion\necho !V1621! | prog\n(echo !V1621!) | prog",
    );
    // Windows' children printed their command line (and the space after
    // it in the echo); the `a ` is the for variable's.
    let lines = child_lines(&host);
    let windows_line = |section: &str| windows(section)[0].trim_start_matches("a ").replace("C:\\Windows\\system32\\cmd.exe", CMD_EXE);
    assert_eq!(format!("{} ", lines[0]), windows_line("cmdline-simple"));
    assert_eq!(format!("{} ", lines[1]).replace(" a %", " %"), windows_line("cmdline-for").replace(" a %", " %"));
    assert!(lines[1].contains("/c\" echo a %cmdcmdline% \""), "{}", lines[1]);
    assert_eq!(format!("{} ", lines[2]), windows_line("cmdline-cond"));
    // A single command's !var! is the parent's, a block's stays for the
    // child, which has no delayed expansion.
    assert_eq!(lines[3], format!("{CMD_EXE}  /S /D /c\" echo val \""));
    assert_eq!(lines[4], format!("{CMD_EXE}  /S /D /c\" ( echo !V1621! )\""));
    assert_eq!(printed[printed.len() - 2..], windows("delayed")[..2]);
    assert!(host.started.iter().filter(|s| s.program.ends_with("prog.exe")).all(|s| s.command_line == "prog"), "a program runs as it is");
}

#[test]
fn a_builtin_writes_100000_bytes_into_a_pipe_its_reader_reads_meanwhile() {
    let mut host = MemoryHost::new();
    host.file("C:\\work\\big.txt", &"123456789\r\n".repeat(10_000));
    let printed = batch(
        &mut host,
        "(for /l %%i in (1,1,10000) do @echo 123456789) | find /c \"1\"\ntype big.txt | find /c \"9\"\n(type big.txt & echo 123456789) | find /c \"5\"",
    );
    assert_eq!(printed, ["10000", "10000", "10001"]);
    assert_eq!(windows("big")[0], "20000");
}

#[test]
fn the_same_builtin_here_would_wait_for_good_as_before() {
    // Without a cmd.exe to start, the side runs in this interpreter and
    // writes everything before its reader starts: on a pipe of Windows'
    // size that never ends, which the memory host's pipe says.
    let mut host = MemoryHost::new();
    host.remove_cmd();
    host.file("C:\\work\\big.txt", &"x".repeat(5000));
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| batch(&mut host, "type big.txt | find /c \"x\"")));
    assert!(ran.is_err());
}

#[test]
fn a_three_stage_pipeline() {
    let printed = batch_lines("(for /l %%i in (1,1,3000) do @echo line %%i) | find \"1\" | find /c \"line\"");
    // 1, 10-19, 21, ..., the numbers up to 3000 with a 1 in them.
    let ones = (1..=3000).filter(|n| n.to_string().contains('1')).count();
    assert_eq!(printed, [ones.to_string()]);
    assert_eq!(windows("cmdline-three")[0], "C:\\Windows\\system32\\cmd.exe  /S /D /c\" echo %cmdcmdline% \" ");
}

#[test]
fn for_f_reads_a_builtins_output_while_its_cmd_runs() {
    let mut host = MemoryHost::new();
    for i in 0..1500 {
        host.file(&format!("C:\\work\\files\\file{i:04}.txt"), "");
    }
    let printed = batch(
        &mut host,
        "set n=0\nfor /f %%a in ('dir /b files') do @set /a n+=1 >nul\necho %n%\nfor /f %%a in ('for /l %%i in ^(1^,1^,10000^) do @echo %%i') do @set last=%%a\necho last %last%",
    );
    assert_eq!(printed, ["1500", "last 10000"]);
    assert_eq!(windows("big")[1], "last 20000");
    let lines = child_lines(&host);
    assert_eq!(lines[0], format!("{CMD_EXE} /c dir /b files"));
}

#[test]
fn for_f_runs_a_program_in_comspec_too_and_keeps_errorlevel() {
    let mut host = MemoryHost::new();
    let printed = batch(
        &mut host,
        "for /f \"delims=\" %%a in ('echo %%cmdcmdline%%') do echo [%%a]\ncmd /c exit 9\nfor /f %%a in ('cmd /c exit 5') do echo never\necho p %errorlevel%\ncmd /c exit 9\nfor /f %%a in ('echo z ^& cmd /c exit 5') do echo [%%a]\necho q %errorlevel%",
    );
    let windows_line = windows("cmdline-forf")[0].trim_start_matches('[').trim_end_matches(']').replace("C:\\Windows\\system32\\cmd.exe", CMD_EXE);
    assert_eq!(child_lines(&host)[0], windows_line);
    assert!(printed[0].starts_with('[') && printed[0].ends_with("/c echo %cmdcmdline%]"), "{}", printed[0]);
    let errorlevel: Vec<&str> = windows("errorlevel").into_iter().filter(|l| l.starts_with("p ") || l.starts_with("q ") || *l == "[z]").collect();
    assert_eq!(printed[1..], errorlevel[..]);
}

#[test]
fn what_a_side_sets_does_not_stay() {
    let printed = batch_lines(
        "set X1621=before\nset X1621=left| findstr .\necho [%X1621%]\n(set X1621=block& echo in-block) | findstr .\necho [%X1621%]\nset R1621=before\necho right| set /p R1621=\necho [%R1621%]\necho x | set R1621=rset\necho [%R1621%]\nset F1621=before\nfor /f %%a in ('set F1621^=forf ^& echo y') do echo [%%a]\necho [%F1621%]",
    );
    let expected: Vec<&str> = [windows("set-left"), windows("set-right"), windows("set-forf")].concat();
    assert_eq!(printed, expected);
}

#[test]
fn cd_exit_and_labels_on_a_side_stay_there() {
    let printed = batch_lines("(echo e1 & exit 3 & echo e2) | findstr .\necho still here %errorlevel%\ncall :sub1621 | findstr .\necho after-call %errorlevel%\ngoto :eof\n:sub1621\necho in sub");
    let expected: Vec<&str> = [windows("exit-left"), windows("label-left")].concat();
    assert_eq!(printed, expected);
}

#[test]
fn errorlevel_after_a_pipeline_is_the_right_sides_exit_code() {
    let mut host = MemoryHost::new();
    host.file("C:\\work\\x", "");
    let printed = batch(
        &mut host,
        "cmd /c exit 7 | cmd /c exit 0\necho a %errorlevel%\ncmd /c exit 0 | cmd /c exit 6\necho b %errorlevel%\ncmd /c exit 9\necho x | echo y\necho d %errorlevel%\ncmd /c exit 9\necho x | ver >nul\necho e %errorlevel%\ncmd /c exit 9\necho x | (cmd /c exit 4)\necho f %errorlevel%\ncmd /c exit 9\necho x | dir nonexist1621 2>nul\necho h %errorlevel%\ncmd /c exit 9\necho x | set /a 5+0 >nul\necho k %errorlevel%\ncmd /c exit 9\necho x | (exit /b 5)\necho l %errorlevel%\ncmd /c exit 9\necho x | exit 6\necho m %errorlevel%\ncmd /c exit 9\necho x | set R1621=z\necho n %errorlevel%\ncmd /c exit 9\necho x | findstr nomatch\necho o %errorlevel%",
    );
    // dir's header lines of h are left out here (this host's volume).
    let keep = |l: &&str| ["a ", "b ", "d ", "e ", "f ", "h ", "k ", "l ", "m ", "n ", "o "].iter().any(|p| l.starts_with(p)) || *l == "y";
    let expected: Vec<&str> = windows("errorlevel").into_iter().filter(keep).collect();
    let printed: Vec<&str> = printed.iter().map(String::as_str).filter(keep).collect();
    assert_eq!(printed, expected);
}

/// Start this host's cmd.exe with `line`, its output into a pipe whose
/// reader is already gone: its exit code.
fn into_a_pipe_nobody_reads(host: &mut MemoryHost, line: &str) -> u32 {
    let (reader, writer) = host.pipe().unwrap();
    host.close(reader);
    let environment = host.env.clone();
    let info = StartInfo {
        program: CMD_EXE,
        command_line: line,
        directory: "C:\\work",
        environment: &environment,
        stdin: Handle(1),
        stdout: writer,
        stderr: Handle(3),
        new_console: false,
        title: None,
    };
    let process = host.start(&info).unwrap();
    host.close(writer);
    host.wait(process)
}

#[test]
fn a_writer_whose_reader_is_gone_says_so_and_ends() {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\work");
    for i in 0..300 {
        host.file(&format!("C:\\work\\f{i}.txt"), "");
    }
    host.file("C:\\work\\big1621.txt", &"line\r\n".repeat(2000));
    // echo: the message for each write, and the loop goes on to its end.
    let code = into_a_pipe_nobody_reads(&mut host, "cmd /c for /l %i in (1,1,3000) do @(echo line %i& echo %i>last1621.txt)");
    assert_eq!(code, 0);
    assert_eq!(host.read_file("C:\\work\\last1621.txt").as_deref(), Some("3000\r\n"));
    assert_eq!(host.err(), format!("{NONEXISTENT_PIPE}\r\n").repeat(3000));
    assert_eq!(windows("reader-gone")[1].trim_end(), "3000");
    assert_eq!(windows("reader-gone")[3], format!("[1:{NONEXISTENT_PIPE}]"));
    // type: once, and the line goes on.
    host.clear_output();
    into_a_pipe_nobody_reads(&mut host, "cmd /c type big1621.txt & echo after-type>t1621.txt");
    assert_eq!(host.err(), format!("{NONEXISTENT_PIPE}\r\n"));
    assert_eq!(host.read_file("C:\\work\\t1621.txt").as_deref(), Some("after-type\r\n"));
    assert_eq!(windows("reader-gone-type-then"), ["after-type  ", NONEXISTENT_PIPE]);
    // dir: silently, and the rest of the line does not run.
    host.clear_output();
    into_a_pipe_nobody_reads(&mut host, "cmd /c dir /s & echo after-dir>d1621.txt");
    into_a_pipe_nobody_reads(&mut host, "cmd /c dir || echo dir-failed>d1621b.txt");
    assert_eq!(host.err(), "");
    assert!(!host.exists("C:\\work\\d1621.txt") && !host.exists("C:\\work\\d1621b.txt"));
    assert_eq!(windows("reader-gone-dir-or"), ["The system cannot find the file specified."]);
    // set: the message for each variable's line.
    host.clear_output();
    into_a_pipe_nobody_reads(&mut host, "cmd /c set & echo after-set>s1621.txt");
    let lines = host.err().lines().count();
    assert!(lines > 3 && host.err().lines().all(|l| l == NONEXISTENT_PIPE), "{}", host.err());
    assert_eq!(host.read_file("C:\\work\\s1621.txt").as_deref(), Some("after-set\r\n"));
    // A failed echo still counts as done for ||.
    host.clear_output();
    into_a_pipe_nobody_reads(&mut host, "cmd /c echo b|| echo or>o1621.txt");
    assert!(!host.exists("C:\\work\\o1621.txt"));
}

/// pipe1621.cmd's lines of the prec-* sections (round 3), as in the
/// batch file.
const PRECEDENCE: &str = "if 1==1 (echo then) | findstr /n .
if 1==1 echo then | findstr /n .
if 1==2 echo then | findstr /n .
if 1==2 (echo t) else echo e | findstr /n .
if 1==1 (echo t) else echo e | findstr /n .
if 1==2 (echo a) else if 1==1 (echo b) else (echo c) | findstr /n .
if 1==1 (echo a) else if 1==1 (echo b) else (echo c) | findstr /n .
if 1==1 (echo t) else (echo e) & echo after1
if 1==2 (echo t) else (echo e) & echo after2
if 1==1 (echo t) & echo after3
if 1==2 (echo t) & echo after4
if 1==2 echo t & echo after5
if 1==1 echo t & echo after6
if 1==1 (echo t) else (echo e) && echo and1
if 1==2 (echo t) else (echo e) && echo and2
if 1==1 (echo t) && echo and3
if 1==2 (echo t) && echo and4
if 1==2 (echo t) || echo or5
if 1==2 (echo t) else (dir nonexist1621 2>nul) || echo or6
if 1==1 (dir nonexist1621 2>nul) else (echo e) || echo or7
if 1==2 echo t || echo or8
if 1==1 dir nonexist1621 2>nul || echo or9
if 1==1 (echo t1) else (echo e1) >r1630a.txt
type r1630a.txt
if 1==2 (echo t2) else (echo e2) >r1630b.txt
type r1630b.txt
if 1==1 (echo t3) >r1630c.txt
type r1630c.txt
for %%i in (a b) do (echo %%i) | findstr /n .
for %%i in (a b) do (echo %%i) & echo after-for1
for %%i in (a b) do echo %%i & echo after-for2
for %%i in (a b) do (echo %%i) && echo and-for3
for %%i in (a b) do (dir nonexist1621 2>nul) || echo or-for4
for %%i in (nomatch1630*) do (echo %%i) & echo after-for5
for %%i in (a b) do (echo %%i) >r1630d.txt
type r1630d.txt";

#[test]
fn a_pipe_or_operator_after_an_if_or_for_body_is_the_bodys() {
    // #1630: `if x (a) else (b) | c` pipes the else part only, `if 1==2
    // (a) & b` runs nothing, a for body takes its `| c` each round.
    let mut host = MemoryHost::new();
    host.mkdir("C:\\work");
    let printed = batch(&mut host, PRECEDENCE);
    // dir's header (this host's volume, not the runner's) left out.
    let keep = |l: &&str| !l.is_empty() && !l.starts_with(' ');
    let printed: Vec<&str> = printed.iter().map(String::as_str).filter(keep).collect();
    let sections = ["prec-if-noelse", "prec-if-else-simple", "prec-if-else-if", "prec-if-amp", "prec-if-andor", "prec-if-redirect", "prec-for"];
    let expected: Vec<&str> = sections.iter().flat_map(|s| windows(s)).filter(keep).collect();
    assert_eq!(printed, expected);
}

#[test]
fn cmdcmdline_is_the_command_line_as_started() {
    // #1631: the whole line, its program as written and its blanks; cmd
    // starts a program with its word, a blank and the rest as typed.
    let mut host = MemoryHost::new();
    let printed = batch(
        &mut host,
        "cmd /c echo [%%cmdcmdline%%]\ncmd.exe   /d   /c   \"echo [%%cmdcmdline%%]\"\n\"%ComSpec%\" /c echo [%%cmdcmdline%%]\n%ComSpec% /c echo [%%cmdcmdline%%]\ncmd/c echo [%%cmdcmdline%%]\nset CMDCMDLINE=mine1631\necho [%CMDCMDLINE%]",
    );
    let expected: Vec<String> = windows("cmdline-started")
        .into_iter()
        // (the batch file's own line is the runner's)
        .filter(|l| !l.starts_with("[\"C:\\Windows\\system32\\cmd.exe\" /d"))
        .map(|l| l.replace("C:\\Windows\\system32\\cmd.exe", CMD_EXE))
        .collect();
    assert_eq!(printed, expected);
    // The cmd a program starts with this line says it whole.
    let mut host = MemoryHost::new();
    host.clear_output();
    let line = "\"C:\\Windows\\system32\\cmd.exe\" /d /c \"echo [%cmdcmdline%]\"";
    Cmd::new(&mut host).main_as(line, "/d /c \"echo [%cmdcmdline%]\"");
    assert_eq!(host.screen().trim_end(), format!("[{line}]"));
    assert_eq!(windows("cmdline-started")[0], "[\"C:\\Windows\\system32\\cmd.exe\" /d /c \"out\\pipe1621.cmd > out\\pipe1621.txt 2>&1\"]");
}

/// The text a pipe's left side is written out as for its cmd (the else
/// part's when the pipe is in an else).
fn side_text(line: &str) -> String {
    let node = parse::parse(line).unwrap();
    let left = match node {
        parse::Node::Pipe(left, _) => left,
        parse::Node::If(node) => match node.otherwise {
            Some(parse::Node::Pipe(left, _)) => left,
            _ => panic!("{line} pipes no else"),
        },
        _ => panic!("{line} is no pipe"),
    };
    unparse(&left, &mut |text| text.to_string())
}

/// The /c text of Windows' child command lines in a section (the lines
/// it printed with `echo %cmdcmdline%`).
fn windows_children(section: &str) -> Vec<String> {
    windows(section)
        .into_iter()
        .filter_map(|l| l.strip_prefix("C:\\Windows\\system32\\cmd.exe  /S /D /c\" "))
        .map(|l| l.trim_end().strip_suffix('"').unwrap().to_string())
        .collect()
}

#[test]
fn if_and_for_are_written_out_as_windows_writes_them() {
    // #1632: cmdline-if-child, the lines whose child ran.
    let ifs = [
        "(if 1==1 echo %cmdcmdline%) | findstr .",
        "(if 1==1 (echo %cmdcmdline%) else (echo no)) | findstr .",
        "(if 1==2 (echo no) else echo %cmdcmdline%) | findstr .",
        "(if /i not \"a\"==\"B\" echo %cmdcmdline%) | findstr .",
        "(if 1==1 echo %cmdcmdline% 2>nul) | findstr .",
        "(if 1==1 (echo %cmdcmdline%) 2>nul) | findstr .",
        "(if 1==1 (echo %cmdcmdline% & echo two)) | findstr .",
        "if 1==2 (echo no) else (echo %cmdcmdline%) | findstr .",
        "if 1==2 (echo no) else echo %cmdcmdline% | findstr .",
    ];
    let written: Vec<String> = ifs.iter().map(|l| side_text(l)).collect();
    assert_eq!(written, windows_children("cmdline-if-child"));
    // cmdline-for-child: Windows' child printed its line with the for
    // variable's value in place of `%i`.
    let fors = [
        ("(for %i in (@@) do echo %cmdcmdline%) | findstr .", "@@"),
        ("(for %i in (@@) do (echo %cmdcmdline%)) | findstr .", "@@"),
        ("(for %i in (@@) do @echo %cmdcmdline%) | findstr .", "@@"),
        ("(for /l %i in (7,1,7) do echo %cmdcmdline%) | findstr .", "7"),
        ("(for /f \"delims=\" %i in (\"@@\") do echo %cmdcmdline%) | findstr .", "@@"),
        ("(for /f %i in (\"@@\") do echo %cmdcmdline%) | findstr .", "@@"),
        ("(for /d %i in (sub1621) do echo %cmdcmdline%) | findstr .", "sub1621"),
        ("(for /r sub1621 %i in (@@) do echo %cmdcmdline%) | findstr .", "D:\\run\\work1621\\sub1621\\@@"),
        ("(for %i in (@@) do echo %cmdcmdline% 2>nul) | findstr .", "@@"),
        ("(@echo %cmdcmdline%) | findstr .", ""),
    ];
    let written: Vec<String> = fors.iter().map(|(l, value)| side_text(l).replace("%i", value)).collect();
    assert_eq!(written, windows_children("cmdline-for-child"));
}

#[test]
fn an_if_test_windows_writes_out_without_its_keyword_fails_in_the_child() {
    // #1632: if exist/defined/errorlevel/cmdextversion and EQU, LSS, NEQ
    // on a pipe's side: the child cannot read its line.
    let printed = batch_lines(
        "set P1621=pct\n(if exist nul echo %%cmdcmdline%%) | findstr .\n(if defined P1621 echo %%cmdcmdline%%) | findstr .\n(if not errorlevel 1 echo %%cmdcmdline%%) | findstr .\n(if cmdextversion 1 echo %%cmdcmdline%%) | findstr .\n(if 1 equ 1 echo %%cmdcmdline%%) | findstr .\n(if 1 lss 2 echo %%cmdcmdline%%) | findstr .\n(if \"a\" neq \"b\" echo %%cmdcmdline%%) | findstr .",
    );
    let expected: Vec<&str> = windows("cmdline-if-child").into_iter().filter(|l| l.ends_with("was unexpected at this time.")).collect();
    assert_eq!(printed, expected);
}

#[test]
fn type_into_a_pipe_nobody_reads_fails_for_or_and_sets_errorlevel_0() {
    // #1632, reader-gone-type-errorlevel.
    let mut host = MemoryHost::new();
    host.mkdir("C:\\work");
    host.file("C:\\work\\big1621.txt", &"line\r\n".repeat(2000));
    for (line, file) in [
        ("cmd /c exit 7& type big1621.txt|| call echo tor7=%^errorlevel%>el1632a.txt", "el1632a.txt"),
        ("cmd /c exit 7& type big1621.txt& call echo tafter7=%^errorlevel%>el1632b.txt", "el1632b.txt"),
        ("type big1621.txt&& echo tand>el1632c.txt|| echo tor>el1632c.txt", "el1632c.txt"),
        ("cmd /c exit 7& type big1621.txt nonexist1632|| call echo tor2=%^errorlevel%>el1632d.txt", "el1632d.txt"),
        ("cmd /c exit 7& type nonexist1632 big1621.txt|| call echo tor3=%^errorlevel%>el1632e.txt", "el1632e.txt"),
    ] {
        into_a_pipe_nobody_reads(&mut host, &format!("cmd /c {line}"));
        let written = host.read_file(&format!("C:\\work\\{file}")).unwrap_or_default();
        // (Windows' lines end in the blanks its pipe's side kept.)
        assert!(windows("reader-gone-type-errorlevel").iter().any(|l| l.trim_end() == written.trim_end()), "{line}: {written:?}");
    }
}

/// What a batch file of these lines in `D:\run` printed, run in
/// `D:\run\work1621` (the runner's folders as kept), as lines.
fn batch_in_run(host: &mut MemoryHost, lines: &str) -> Vec<String> {
    host.mkdir("D:\\run\\work1621");
    host.file("D:\\run\\pipe.bat", &format!("@echo off\r\n{}", lines.replace('\n', "\r\n")));
    host.cwd = "D:\\run\\work1621".into();
    host.clear_output();
    Cmd::new(host).main("/c D:\\run\\pipe.bat");
    host.screen().lines().map(str::to_string).collect()
}

const B1656: &str = "> b1656.cmd echo @echo [%%0] [%%1] [%%*]\n";

#[test]
fn a_programs_word_ends_at_a_slash() {
    // #1656, slash-word-program: `cmd/c x` starts `cmd /c x`; a word
    // starting with a drive is not cut (`%ComSpec%/c`: cmd.exe is no
    // folder). Left out: the four `C:/...` lines, whose cmd.exe (started
    // whole) finds `/c` in `/cmd.exe` of its own command line.
    let mut host = MemoryHost::new();
    let printed = batch_in_run(
        &mut host,
        &format!(
            "{B1656}cmd/c echo [%%cmdcmdline%%]\ncmd.exe/c echo [%%cmdcmdline%%]\n\"cmd\"/c echo [%%cmdcmdline%%]\n\"cmd.exe\"/c echo [%%cmdcmdline%%]\n%ComSpec%/c echo [%%cmdcmdline%%]\n\"%ComSpec%\"/c echo [%%cmdcmdline%%]\nC:\\Windows\\system32\\cmd/c echo [%%cmdcmdline%%]\ncmd/c/d echo [%%cmdcmdline%%]"
        ),
    );
    let expected: Vec<String> = windows("slash-word-program")
        .into_iter()
        .filter(|l| *l != "The syntax of the command is incorrect.")
        .map(|l| l.replace("C:\\Windows\\system32\\cmd.exe", CMD_EXE))
        .collect();
    assert_eq!(printed, expected);
}

#[test]
fn a_builtins_word_ends_at_a_slash() {
    // #1656, slash-word-builtin: `echo/` prints its rest (`echo/on` too),
    // `dir/b`, `cd/d`, `set/a` (nothing printed in a batch file).
    let mut host = MemoryHost::new();
    host.mkdir("C:\\Windows");
    let printed = batch_in_run(
        &mut host,
        &format!(
            "{B1656}echo/\necho/x\necho/ x\necho//x\necho/on\necho.\ndir/b b1656.cmd\ndir/b/a-d b1656.cmd\ncd/d C:\\Windows\ncd\ncd/d \"%~dp0work1621\"\ncd\nset/a 1+2\necho.\nrem/ nothing"
        ),
    );
    assert_eq!(printed, windows("slash-word-builtin"));
}

#[test]
fn a_batch_files_and_a_paths_word_end_at_a_slash() {
    // #1656, slash-word-call and slash-word-path: `call b1656/x y` gives
    // %0 `b1656` and %1 `/x`; `x1656\p1656/c` starts `x1656\p1656 /c`;
    // `x1656/p1656.exe` is `x1656`; a quoted word is cut after its quote
    // only. (The `el=` lines, cmd /c's exit codes, are left out.)
    let mut host = MemoryHost::new();
    host.install_cmd("D:\\run\\work1621\\x1656\\p1656.exe");
    host.env.retain(|(name, _)| !name.eq_ignore_ascii_case("ComSpec"));
    host.env.push(("ComSpec".into(), CMD_EXE.into()));
    let lines = [
        "call b1656/x y",
        "call b1656.cmd/x y",
        "call \"b1656\"/x y",
        "call .\\b1656/x",
        "call ..\\work1621\\b1656/x",
        "call b1656 /x y",
        "nofound1656/x",
        "sub1656\\nofound/x",
        "findstr/b @echo b1656.cmd",
        ".\\b1656/x y",
        "x1656\\p1656/c echo [%%^cmdcmdline%%]",
        "x1656\\p1656.exe/c echo [%%^cmdcmdline%%]",
        ".\\x1656\\p1656 /c echo [%%^cmdcmdline%%]",
        "x1656/p1656.exe /c echo [%%^cmdcmdline%%]",
        "\"x1656\\p1656.exe\"/c echo [%%^cmdcmdline%%]",
        "\"x1656/p1656.exe\" /c echo [%%^cmdcmdline%%]",
        "\"x1656\\p1656/c\" echo [%%^cmdcmdline%%]",
        "call %ComSpec%/c echo [%%^cmdcmdline%%]",
        "call x1656\\p1656/c echo [%%^cmdcmdline%%]",
        "%ComSpec%/c echo x",
        "p1656/c echo [%%^cmdcmdline%%]",
        "x1656\\nofound1656/x",
    ];
    let mut text = String::from(B1656);
    for line in lines {
        text.push_str(&format!("cmd /d /c \"{line}\" & call echo el=%%^errorlevel%%\n"));
    }
    text.push_str("set \"PATH=%PATH%;%CD%\\x1656\"\ncmd /d /c \"p1656/c echo [%%^cmdcmdline%%]\" & call echo el=%%^errorlevel%%");
    let printed = batch_in_run(&mut host, &text);
    let printed: Vec<&str> = printed.iter().map(String::as_str).filter(|l| !l.starts_with("el=")).collect();
    let expected: Vec<&str> =
        windows("slash-word-call").into_iter().chain(windows("slash-word-path")).filter(|l| !l.starts_with("el=")).collect();
    assert_eq!(printed, expected);
}

#[test]
fn the_drives_folders_are_inherited_kept_and_handed_on() {
    // #1619, drive-dirs: a cmd started with `=C:=C:\Windows` keeps it
    // (`%=C:%`, `C:`, its own cmds), `cd C:\Users` on D: changes C:'s,
    // a folder gone is its drive's root, a drive with none expands to
    // nothing. Left out: `%=ExitCode%` (#1659).
    let mut host = MemoryHost::new();
    host.mkdir("C:\\Windows");
    host.mkdir("C:\\Users");
    host.env.push(("=C:".into(), "C:\\Windows".into()));
    let lines = "cd /d \"%~dp0work1621\"
if exist gone1619 rd gone1619
echo [%=C:%] [%=Q:%]
cd /d C:\\Windows
cd /d \"%~dp0work1621\"
echo [%=C:%] [%=D:%]
cmd /c echo [%%=C:%%] [%%=D:%%]
cmd /c \"C: & cd\"
cd C:\\Users
cd
echo [%=C:%]
cmd /c \"cd C:\"
cmd /c cmd /c \"C: & cd\"
C:
cd
D:
cd
md gone1619
cd gone1619
C:
rd \"%~dp0work1621\\gone1619\"
D:
cd
echo [%=D:%]
cd /d \"%~dp0work1621\"
C:
md C:\\gone1619b
cd C:\\gone1619b
cd /d \"%~dp0work1621\"
rd C:\\gone1619b
cmd /c \"C: & cd\"
cd /d \"%~dp0work1621\"
Q:
echo el=%errorlevel%
set | findstr /b \"=\"";
    let printed = batch_in_run(&mut host, lines);
    let mut expected = windows("drive-dirs");
    assert_eq!(expected.pop(), Some("[00000007] []"));
    assert_eq!(printed, expected);
}

/// pipe1621.cmd round 5's batch files (run 51343220558).
const R1660: &str = "> c1660.cmd (echo @echo c [%%0] [%%1] [%%*]& echo @echo c-second)
> d1660.bat (echo @echo d [%%0] [%%1] [%%*]& echo @echo d-second)
> e1660.cmd echo @exit /b 5
if not exist s1660 md s1660
> s1660\\c1660.cmd echo @echo s [%%0] [%%1]
";

#[test]
fn a_batch_file_called_by_a_name_cut_at_a_slash_ends_its_caller() {
    // #1660, call-slash: `call c1660.cmd/x y` runs c1660.cmd and comes
    // back, but the file (or `call :label`) that called it ends after the
    // line: the rest of the line and a for's rounds run, its setlocal is
    // undone, its caller goes on, the callee's exit code stays.
    let mut host = MemoryHost::new();
    let mut text = String::from(R1660);
    text.push_str("echo == call-slash\n");
    for case in [
        "call c1660.cmd/x y",
        "call c1660/x y",
        "call d1660.bat/x y",
        "call d1660/x y",
        "call .\\c1660.cmd/x y",
        "call s1660\\c1660/x",
        "call c1660.cmd/",
        "call c1660.cmd /x y",
        "call c1660.cmd,x y",
        "c1660.cmd/x y",
        "c1660.cmd /x y",
        "call e1660/x",
        "call echo/x",
        "call findstr/b @exit e1660.cmd",
    ] {
        text.push_str(&format!("call :w1660 \"{case}\"\n"));
    }
    text.push_str(
        "> w1660.cmd (echo @call \"c1660.cmd\"/x y& echo @echo after-w)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o el=%%errorlevel%%)
echo -- quoted
cmd /d /c o1660.cmd
> w1660.cmd (echo @setlocal& echo @set V1660=in& echo @call c1660/x& echo @echo after-w)
> o1660.cmd (echo @set V1660=out& echo @call w1660.cmd& echo @echo back-o V=%%V1660%%)
echo -- setlocal
cmd /d /c o1660.cmd
> w1660.cmd (echo @call :sub& echo @echo after-sub& echo @goto :eof& echo :sub& echo @call c1660/x& echo @echo after-in-sub)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o)
echo -- label
cmd /d /c o1660.cmd
> w1660.cmd (echo @call c1660/x& echo @echo after-w)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o& echo @call w1660.cmd& echo @echo back-o2)
echo -- twice
cmd /d /c o1660.cmd
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o)
> p1660.cmd (echo @call o1660.cmd& echo @echo back-p)
echo -- nested
cmd /d /c p1660.cmd
> w1660.cmd (echo @for %%%%i in (1 2^) do @call c1660/x%%%%i& echo @echo after-w)
echo -- for
cmd /d /c o1660.cmd
> w1660.cmd (echo @call c1660/x ^& echo same-line& echo @echo after-w)
echo -- same-line
cmd /d /c o1660.cmd
goto :eof

:w1660
> w1660.cmd (echo @%~1& echo @echo after-w el=%%errorlevel%%)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o el=%%errorlevel%%)
echo -- %~1
cmd /d /c o1660.cmd
goto :eof",
    );
    let printed = batch_in_run(&mut host, &text);
    let mut expected = vec!["== call-slash"];
    expected.extend(windows("call-slash"));
    assert_eq!(printed, expected);
}
