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
    assert_eq!(echoed("@echo q"), "@echo q ");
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
