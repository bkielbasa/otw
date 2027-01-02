//! Commands echoed as Windows echoes them, replaying pipe1621.cmd round 4
//! (run 51331978802; testdata/pipe1621-windows.txt, sections echo-for and
//! echo-for-pipe).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::memhost::MemoryHost;
use super::super::parse;
use super::super::Cmd;
use super::echo_text;

const WINDOWS: &str = include_str!("../testdata/pipe1621-windows.txt");
const ECHO2930: &str = include_str!("../testdata/echo2930-windows.txt");

fn windows(section: &str) -> Vec<&'static str> {
    let start = WINDOWS.find(&format!("== {section}\n")).unwrap_or_else(|| panic!("no section {section}"));
    let body = &WINDOWS[start + section.len() + 4..];
    let end = body.find("\n== ").map_or(body.len(), |end| end + 1);
    body[..end].lines().collect()
}

/// What a batch file of these lines in `D:\run\work1621` (the runner's
/// folder as kept) printed, as lines.
fn batch(lines: &str) -> Vec<String> {
    let mut host = MemoryHost::new();
    host.mkdir("D:\\run\\work1621");
    host.file("D:\\run\\work1621\\t.bat", &format!("@echo off\r\n{}", lines.replace('\n', "\r\n")));
    host.cwd = "D:\\run\\work1621".into();
    host.clear_output();
    Cmd::new(&mut host).main("/c D:\\run\\work1621\\t.bat");
    host.screen().lines().map(str::to_string).collect()
}

const ECHO_FOR: &str = "echo on
echo top
if 1==1 echo topif
for %%i in (a b) do echo %%i
for %%i in (a b) do @echo q%%i
for %%i in (a b) do (echo %%i)
for %%i in (a) do (echo %%i & echo y)
for %%i in (a) do echo %%i >nul
for %%i in (a) do echo %%i 2>nul & echo z
for %%i in (a) do echo %%i && echo and
for %%i in (a) do if %%i==a echo yes
for %%i in (a) do if not %%i==b (echo yes) else echo no
for /l %%i in (1,1,2) do rem %%i
for %%i in (a) do for %%j in (b) do echo %%i%%j
for %%i in (a) do (
echo %%i
echo two
)
for /f \"delims=\" %%i in (\"x y\") do echo %%i
for %%i in (a) do   echo   spaced
for %%i in (a) do echo.%%i
for %%i in (nomatch1658*) do echo none
@for %%i in (a) do echo quietfor %%i
@echo off";

#[test]
fn a_for_body_is_echoed_each_round_after_the_prompt() {
    // #1658: the line and each round's body written out (blanks and all),
    // not a body starting with `@`.
    assert_eq!(batch(ECHO_FOR), windows("echo-for"));
}

#[test]
fn a_for_body_in_a_pipe_is_echoed_by_its_cmd() {
    // #1658: a body that is a pipe, and a for on a pipe's side, whose
    // cmd (`/S /D /c`) has echo on: findstr drops the blank lines.
    let printed = batch("echo on\nfor %%i in (a b) do echo %%i | findstr .\n(for %%i in (a) do echo %%i) | findstr .\n@echo off");
    assert_eq!(printed, windows("echo-for-pipe"));
}

#[test]
fn commands_are_written_out_as_windows_echoes_them() {
    let echoed = |line: &str| echo_text(&parse::parse(line).unwrap(), &mut |text| text.to_string());
    assert_eq!(echoed("echo top"), "echo top ");
    assert_eq!(echoed("echo.a"), "echo.a");
    assert_eq!(echoed("echo a >nul"), "echo a  1>nul ");
    assert_eq!(echoed("echo a 2>nul & echo z"), "echo a   2>nul  & echo z ");
    assert_eq!(echoed("(echo a & echo y)"), "(echo a   & echo y ) ");
    assert_eq!(echoed("if not a==b (echo yes) else echo no"), "if not a == b (echo yes )  else echo no ");
    assert_eq!(echoed("for /l %i in (1,1,2) do rem %i"), "for /L %i in (1 1 2) do rem %i ");
    assert_eq!(echoed("for %i in (a) do (\necho %i\necho two\n)"), "for %i in (a) do (\necho %i  \n echo two \n) ");
    assert_eq!(echoed("@echo q"), "");
    assert_eq!(echoed("for %i in (a) do @echo q"), "for %i in (a) do @echo q ");
    assert_eq!(echoed("for /d %i in (s*) do echo %i"), "for / %i in (s*) do echo %i ");
    assert_eq!(echoed("ver"), "ver");
}

/// Round 5's echo-forms lines (run 51343220558).
const ECHO_FORMS: &str = r##"echo on
if /I a==A echo ia
if /i not a==b echo nb
if exist c1660.cmd echo ex
if not exist nofile1662 echo nex
if defined PATH echo def
if not defined NOPE1662 echo ndef
if errorlevel 0 echo el0
if not errorlevel 1 echo nel1
if cmdextversion 2 echo cev
if 1 EQU 1 echo equ
if 1 neq 2 echo neq
if 1 LSS 2 echo lss
if /i a GEQ A echo geq
if not 1 GTR 2 echo ngtr
if "a b"=="a b" echo q
if exist c1660.cmd (echo ex2) else echo no
for /D %%d in (s16*) do echo %%d
for /R s1660 %%f in (*.cmd) do echo %%~nxf
for /F "tokens=1,2 delims=," %%a in ("x,y") do echo %%a %%b
for /F "usebackq delims=" %%a in (`echo z`) do echo %%a
for /f %%a in ('echo w') do echo %%a
for /f "eol=; tokens=2*" %%a in ("p q r s") do echo %%a %%b
(echo blk) >nul
(echo blk2) 2>nul >nul
(echo blk3
echo blk4) >nul
(echo l1
echo l2
)
ver
echo
rem
rem   spaced
setlocal
endlocal
cd
verify
set X1662=1
call echo c
   echo   lead
echo x>nul
@echo off"##;

#[test]
fn if_tests_for_switches_block_redirections_and_bare_commands_are_echoed_as_on_windows() {
    // #1662, echo-forms: `if /I`, exist, defined, errorlevel,
    // cmdextversion, EQU...; `for /D` as `for / `, /R, /F with options;
    // a block's redirections; `ver` and `cd` without a blank. The
    // version `ver` prints is left out.
    let mut host = MemoryHost::new();
    host.mkdir("D:\\run\\work1621\\s1660");
    host.file("D:\\run\\work1621\\c1660.cmd", "@echo c\r\n");
    host.file("D:\\run\\work1621\\s1660\\c1660.cmd", "@echo s\r\n");
    host.env.push(("PATH".into(), "C:\\Windows\\system32".into()));
    host.cwd = "D:\\run\\work1621".into();
    // ERRORLEVEL 1 as there (from the exit-code section's last `set`).
    host.file("D:\\run\\work1621\\t.bat", &format!("@echo off\r\nset =ExitCode 2>nul\r\n{}", ECHO_FORMS.replace('\n', "\r\n")));
    host.clear_output();
    Cmd::new(&mut host).main("/c D:\\run\\work1621\\t.bat");
    let not_version = |line: &&str| !line.contains("[Version");
    let printed = host.screen();
    let printed: Vec<&str> = printed.lines().filter(not_version).collect();
    let expected: Vec<&str> = windows("echo-forms").into_iter().filter(not_version).collect();
    assert_eq!(printed, expected);
}

fn echo2930_case(section: &str, index: usize) -> (&'static str, String) {
    let header = format!("== {section}\n");
    let start = ECHO2930.find(&header).unwrap_or_else(|| panic!("no section {section}")) + header.len();
    let rest = &ECHO2930[start..];
    let section_end = rest.find("\n== ").map_or(rest.len(), |i| i + 1);
    let body = &rest[..section_end];
    let marker = format!("-- [{index}] ");
    let case_start = body.find(&marker).unwrap_or_else(|| panic!("no case {index} in {section}"));
    let after_marker = &body[case_start + marker.len()..];
    let nl = after_marker.find('\n').unwrap();
    let label = &after_marker[..nl];
    let content = &after_marker[nl + 1..];
    let content_end = if content.starts_with("-- [") {
        0
    } else {
        content.find("\n-- [").map_or(content.len(), |i| i + 1)
    };
    (label, content[..content_end].to_string())
}

fn host2930() -> MemoryHost {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\work2930");
    host.cwd = "C:\\work2930".into();
    host.env.push(("PROMPT".into(), "$P$G".into()));
    host.program("C:\\work2930\\echo2930.exe", |run| {
        let arg = run.command_line.split_once("-e").map(|(_, r)| r.trim().trim_matches('"')).unwrap_or("");
        run.print(&format!("sql=[{arg}]\r\n"));
        0
    });
    host
}

const CASES_2930_SINGLE: &[usize] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
    32, 33, 34, 35, 36, 37, 38, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62,
    63, 64, 65, 66, 67, 68, 70, 71,
];

const CASES_2930_MULTILINE: &[usize] = &[73, 74, 75, 76, 77];

#[test]
fn at_suppresses_echoing_at_the_interactive_prompt() {
    // #2930: at the console prompt, `@` on a `for` body (program, built-in,
    // block, `if`, nested `for`, sequence or pipe) keeps each round from
    // echoing the prompt and command; without `@` on the outer node (as in
    // `(@echo a%i & echo b%i)`), each round is echoed as on Windows.
    let run_prompt = |line: &str| {
        let mut host = host2930();
        host.type_input(&format!("{line}\r\nexit\r\n"));
        Cmd::new(&mut host).main("");
        let screen = host.screen().replace("\r\n", "\n");
        let after_banner = screen.splitn(3, '\n').nth(2).unwrap_or("");
        after_banner.strip_prefix("\nC:\\work2930>").unwrap_or(after_banner).to_string()
    };
    assert_eq!(
        run_prompt("for /l %i in (1,1,3) do @echo2930.exe -e \"select %i\""),
        "sql=[select 1]\nsql=[select 2]\nsql=[select 3]\n\nC:\\work2930>"
    );
    assert_eq!(
        run_prompt("for /l %i in (1,1,3) do echo2930.exe -e \"select %i\""),
        "\nC:\\work2930>echo2930.exe -e \"select 1\" \nsql=[select 1]\n\nC:\\work2930>echo2930.exe -e \"select 2\" \nsql=[select 2]\n\nC:\\work2930>echo2930.exe -e \"select 3\" \nsql=[select 3]\n\nC:\\work2930>"
    );
    assert_eq!(
        run_prompt("for /l %i in (1,1,2) do @(echo a%i & echo b%i)"),
        "a1 \nb1\na2 \nb2\n\nC:\\work2930>"
    );
    assert_eq!(
        run_prompt("for /l %i in (1,1,2) do (@echo a%i & echo b%i)"),
        "\nC:\\work2930>() \na1 \nb1\n\nC:\\work2930>() \na2 \nb2\n\nC:\\work2930>"
    );
    assert_eq!(run_prompt("for /l %i in (1,1,2) do @if %i==1 echo %i"), "1\n\nC:\\work2930>");
    assert_eq!(run_prompt("for %i in (a b) do @for %j in (1 2) do @echo %i%j"), "a1\na2\nb1\nb2\n\nC:\\work2930>");

    // Redirected stdin (`pipe-stdin` in echo2930-windows.txt): every
    // single-line case matches Windows Server 2025/2022 byte-for-byte.
    for &idx in CASES_2930_SINGLE {
        let (raw, expected) = echo2930_case("pipe-stdin", idx);
        let line = raw.replace("\\n", "\n");
        let mut host = host2930();
        let (read, write) = super::super::host::Host::pipe(&mut host).unwrap();
        super::super::host::Host::write(&mut host, write, format!("{line}\r\n").as_bytes()).unwrap();
        super::super::host::Host::close(&mut host, write);
        let [_, stdout, stderr] = super::super::host::Host::std_handles(&mut host);
        host.clear_output();
        {
            let mut cmd = Cmd::new(&mut host);
            cmd.io = super::super::Io { stdin: read, stdout, stderr };
            cmd.main("/d");
        }
        super::super::host::Host::close(&mut host, read);
        let screen = host.screen().replace("\r\n", "\n");
        let mut actual = screen.splitn(3, '\n').nth(2).unwrap_or("").to_string();
        if !actual.is_empty() && !actual.ends_with('\n') {
            actual.push('\n');
        }
        assert_eq!(actual, expected, "pipe-stdin case [{idx}] {raw}");
    }
}

#[test]
fn at_suppresses_and_formats_echoing_in_batch_files_with_echo_on() {
    // #2930: replay `batch-echo-on` from echo2930-windows.txt (run 53284818993).
    for &idx in CASES_2930_SINGLE.iter().chain(CASES_2930_MULTILINE) {
        let (raw, expected) = echo2930_case("batch-echo-on", idx);
        let body = raw.replace('%', "%%").replace("\\n", "\r\n");
        let mut host = host2930();
        host.file("C:\\work2930\\t2930.bat", &format!("@echo off\r\necho on\r\n{body}\r\n@echo off\r\n"));
        host.clear_output();
        Cmd::new(&mut host).main("/d /c C:\\work2930\\t2930.bat");
        let actual = host.screen().replace("\r\n", "\n");
        assert_eq!(actual, expected, "batch-echo-on case [{idx}] {raw}");
    }
}

#[test]
fn at_suppresses_echoing_in_cmd_c() {
    // #2930: replay `cmd-c` from echo2930-windows.txt (run 53284818993).
    for &idx in CASES_2930_SINGLE {
        let (raw, expected) = echo2930_case("cmd-c", idx);
        let mut host = host2930();
        host.clear_output();
        Cmd::new(&mut host).main(&format!("/d /c {raw}"));
        let actual = host.screen().replace("\r\n", "\n");
        assert_eq!(actual, expected, "cmd-c case [{idx}] {raw}");
    }
}

#[test]
fn at_on_blocks_if_and_for_is_handed_to_a_pipes_child_cmd() {
    // #2930: replay `pipe-child` from echo2930-windows.txt (run 53284818993).
    let mut host = host2930();
    let script = concat!(
        "@echo off\r\n",
        "(@if 1==1 echo %cmdcmdline%) | findstr .\r\n",
        "(if 1==1 @echo %cmdcmdline%) | findstr .\r\n",
        "(@for %%i in (a) do echo %cmdcmdline%) | findstr .\r\n",
        "(for %%i in (a) do @(echo %cmdcmdline%)) | findstr .\r\n",
        "(for %%i in (a) do (@echo %cmdcmdline%)) | findstr .\r\n",
        "(for %%i in (a) do @if 1==1 echo %cmdcmdline%) | findstr .\r\n",
        "@(echo %cmdcmdline%) | findstr .\r\n",
    );
    host.file("C:\\work2930\\p2930.bat", script);
    host.clear_output();
    Cmd::new(&mut host).main_as("cmd.exe /d /c C:\\work2930\\p2930.bat");
    let actual = host.screen().replace("\r\n", "\n");
    let start = ECHO2930.find("== pipe-child\n").unwrap() + "== pipe-child\n".len();
    let end = ECHO2930[start..].find("\n== ").unwrap() + start + 1;
    assert_eq!(actual, &ECHO2930[start..end]);
}
