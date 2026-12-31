//! The interpreter over [`MemoryHost`]: built-ins, batch files, pipes,
//! redirections and programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::memhost::MemoryHost;
use super::Cmd;

/// Run `cmd /c line`: the exit code.
fn run(host: &mut MemoryHost, line: &str) -> u32 {
    Cmd::new(host).main(&format!("/c {line}"))
}

/// Run a line and give its standard output.
fn out(line: &str) -> String {
    let mut host = MemoryHost::new();
    run(&mut host, line);
    host.out()
}

/// Run a batch file with these lines and arguments: its exit code.
fn batch(host: &mut MemoryHost, lines: &str, args: &str) -> u32 {
    host.file("C:\\test.bat", &lines.replace('\n', "\r\n"));
    run(host, &format!("C:\\test.bat {args}"))
}

fn batch_out(lines: &str) -> String {
    let mut host = MemoryHost::new();
    batch(&mut host, lines, "");
    host.out()
}

#[test]
fn echo_prints_its_text() {
    assert_eq!(out("echo hello world"), "hello world\r\n");
    assert_eq!(out("echo."), "\r\n");
    assert_eq!(out("echo"), "ECHO is on.\r\n");
}

#[test]
fn echo_keeps_spacing_and_switches_state() {
    assert_eq!(out("echo   two  spaces "), "  two  spaces \r\n");
    assert_eq!(out("echo:x"), "x\r\n");
    assert_eq!(out("echo off & echo"), "ECHO is off.\r\n");
    assert_eq!(out("echo a^&b \"c & d\""), "a&b \"c & d\"\r\n");
}

#[test]
fn sequences_and_conditions() {
    assert_eq!(out("echo a & echo b"), "a \r\nb\r\n");
    assert_eq!(out("echo a && echo b"), "a \r\nb\r\n");
    assert_eq!(out("nosuch 2>nul && echo yes || echo no"), "no\r\n");
    assert_eq!(out("(echo a) || echo b"), "a\r\n");
}

#[test]
fn a_program_that_needs_elevation_gives_windows_message_and_740() {
    // CreateProcess refuses it (its manifest asks for requireAdministrator,
    // the prompt is not elevated): Windows' cmd prints the system message
    // and leaves 740 in ERRORLEVEL (#144).
    let mut host = MemoryHost::new();
    host.refuse("C:\\MS\\maintenanceservice.exe", super::host::Error::system(740));
    assert_eq!(run(&mut host, "C:\\MS\\maintenanceservice.exe install"), 740);
    assert_eq!(host.err(), "The requested operation requires elevation.\r\n");
    host.clear_output();
    host.file("C:\\t.bat", "@echo off\r\nC:\\MS\\maintenanceservice.exe install\r\necho %ERRORLEVEL%\r\n");
    run(&mut host, "C:\\t.bat");
    assert_eq!(host.out(), "740\r\n");
    // Another refusal: its own text and code, not 9009 (which is for a
    // command that is not found).
    let mut host = MemoryHost::new();
    host.refuse("C:\\Windows\\System32\\bad.exe", super::host::Error::NotExecutable);
    assert_eq!(run(&mut host, "bad"), 193);
    assert_eq!(host.err(), "The system cannot execute the specified program.\r\n");
}

#[test]
fn unknown_commands_set_9009() {
    let mut host = MemoryHost::new();
    // cmd /c's exit code is 1, ERRORLEVEL 9009 (pipe1621.cmd round 6,
    // not-found-exit, #1661).
    assert_eq!(run(&mut host, "frobnicate x"), 1);
    assert_eq!(
        host.err(),
        "'frobnicate' is not recognized as an internal or external command,\r\noperable program or batch file.\r\n"
    );
    assert_eq!(batch_out("@echo off\nfrobnicate 2>nul\necho %ERRORLEVEL%"), "9009\r\n");
}

#[test]
fn variables_set_and_expand() {
    let text = "@echo off\nset name=World\necho Hello %name%!\nset name\nset \"q=a b\" ignored\necho [%q%]\nset name=\necho [%name%]";
    assert_eq!(batch_out(text), "Hello World!\r\nname=World\r\n[a b]\r\n[]\r\n");
}

#[test]
fn undefined_variables_on_the_command_line_stay() {
    assert_eq!(out("echo %nosuch%"), "%nosuch%\r\n");
    assert_eq!(out("echo 100%"), "100%\r\n");
    assert_eq!(batch_out("@echo %nosuch%x 100%"), "x 100\r\n");
}

#[test]
fn substrings_and_replacements() {
    let text = "@echo off\nset v=Hello World\necho %v:~0,5%/%v:~-5%/%v:~6%/%v:o=0%/%v:*o=%/%v: =%";
    assert_eq!(batch_out(text), "Hello/World/World/Hell0 W0rld/ World/HelloWorld\r\n");
}

#[test]
fn set_lists_and_reports_missing_prefixes() {
    let mut host = MemoryHost::new();
    host.env = vec![("ZB".into(), "2".into()), ("za".into(), "1".into())];
    run(&mut host, "set z");
    assert_eq!(host.out(), "za=1\r\nZB=2\r\n");
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "set nothinglikethis"), 1);
    assert_eq!(host.err(), "Environment variable nothinglikethis not defined\r\n");
}

#[test]
fn set_a_computes_and_prints_only_at_the_prompt() {
    assert_eq!(out("set /a 2+3*4"), "14");
    let text = "@echo off\nset /a x=7, y=x*2\necho %x% %y%\nset /a \"z=(y+1)%%5\"\necho %z%";
    assert_eq!(batch_out(text), "7 14\r\n0\r\n");
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "set /a 1/0"), 1073750993);
    assert_eq!(host.err(), "Divide by zero error.\r\n");
}

#[test]
fn set_p_reads_a_line() {
    let mut host = MemoryHost::new();
    host.type_input("Alice\r\n");
    batch(&mut host, "@echo off\nset /p who=Name? \necho Hi %who%", "");
    assert_eq!(host.out(), "Name? Hi Alice\r\n");
}

#[test]
fn dynamic_variables() {
    assert_eq!(out("echo %CD%"), "C:\\\r\n");
    assert_eq!(out("echo %DATE% %TIME%"), "Mon 11/30/2026 10:15:30.45\r\n");
    let n: u32 = out("echo %RANDOM%").trim().parse().unwrap();
    assert!(n < 32768);
    assert_eq!(out("echo %CMDEXTVERSION%"), "2\r\n");
}

#[test]
fn errorlevel_expands_and_tests() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\System32\\fail.exe", |_| 3);
    let text = "@echo off\nfail\necho %ERRORLEVEL%\nif errorlevel 3 echo ge3\nif errorlevel 4 echo ge4\nif not errorlevel 4 echo lt4";
    batch(&mut host, text, "");
    assert_eq!(host.out(), "3\r\nge3\r\nlt4\r\n");
}

#[test]
fn programs_are_found_on_the_path_with_pathext() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\System32\\hello.exe", |run| {
        let line = run.command_line.clone();
        run.print(&format!("args=[{line}]\r\n"));
        0
    });
    run(&mut host, "hello  a \"b c\"");
    // The word, a blank, the rest as typed (#1631).
    assert_eq!(host.out(), "args=[hello   a \"b c\"]\r\n");
    assert_eq!(host.started[0].program, "C:\\Windows\\System32\\hello.exe");
    assert_eq!(host.started[0].directory, "C:\\");
    host.clear_output();
    run(&mut host, "HELLO.EXE x");
    assert_eq!(host.out(), "args=[HELLO.EXE  x]\r\n");
}

#[test]
fn the_current_directory_comes_before_the_path() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\tool.exe", |run| {
        run.print("path\r\n");
        0
    });
    host.program("C:\\work\\tool.com", |run| {
        run.print("here\r\n");
        0
    });
    run(&mut host, "tool & cd work & tool");
    assert_eq!(host.out(), "path\r\nhere\r\n");
}

#[test]
fn pathext_order_decides() {
    let mut host = MemoryHost::new();
    host.program("C:\\x.exe", |run| {
        run.print("exe\r\n");
        0
    });
    host.file("C:\\x.bat", "@echo bat");
    run(&mut host, "x");
    assert_eq!(host.out(), "exe\r\n");
    host.clear_output();
    run(&mut host, "set PATHEXT=.BAT;.EXE& x");
    assert_eq!(host.out(), "bat\r\n");
}

#[test]
fn programs_get_the_environment_and_redirected_streams() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\env.exe", |run| {
        let value = run.var("GREETING").unwrap_or("none").to_string();
        run.print(&format!("{value}\r\n"));
        run.eprint("oops\r\n");
        0
    });
    run(&mut host, "set GREETING=hi& env > C:\\o.txt 2>&1");
    assert_eq!(host.read_file("C:\\o.txt").unwrap(), "hi\r\noops\r\n");
    assert_eq!(host.out(), "");
}

#[test]
fn redirections() {
    let mut host = MemoryHost::new();
    // The space before `&` is part of what echo prints, as in cmd.
    run(&mut host, "echo one> C:\\f.txt & echo two>>C:\\f.txt& type C:\\f.txt");
    assert_eq!(host.read_file("C:\\f.txt").unwrap(), "one \r\ntwo\r\n");
    assert_eq!(host.out(), "one \r\ntwo\r\n");
    let mut host = MemoryHost::new();
    run(&mut host, "(echo a & echo b) > C:\\g.txt");
    assert_eq!(host.read_file("C:\\g.txt").unwrap(), "a \r\nb\r\n");
    let mut host = MemoryHost::new();
    run(&mut host, "echo to-err 1>&2");
    assert_eq!((host.out(), host.err()), (String::new(), "to-err \r\n".to_string()));
    let mut host = MemoryHost::new();
    run(&mut host, "echo gone >nul & echo also > NUL: & type nosuch.txt 2>nul");
    assert_eq!((host.out(), host.err()), (String::new(), String::new()));
}

#[test]
fn redirection_errors() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "sort < C:\\missing.txt"), 1);
    assert_eq!(host.err(), "The system cannot find the file specified.\r\n");
    let mut host = MemoryHost::new();
    run(&mut host, "echo x > C:\\no\\dir\\f.txt");
    assert_eq!(host.err(), "The system cannot find the path specified.\r\n");
}

#[test]
fn input_redirection_feeds_tools() {
    let mut host = MemoryHost::new();
    host.file("C:\\in.txt", "pear\r\napple\r\nfig\r\n");
    run(&mut host, "sort < C:\\in.txt");
    assert_eq!(host.out(), "apple\r\nfig\r\npear\r\n");
}

#[test]
fn pipes_between_builtins_and_tools() {
    let mut host = MemoryHost::new();
    batch(&mut host, "@echo off\necho hello | find \"hell\" > C:\\out.txt\ntype C:\\out.txt", "");
    assert_eq!(host.out(), "hello \r\n");
    // The block runs in a cmd of its own as ` ( echo b & echo a & echo c )`,
    // so the last echo has a blank too, as on Windows (pipe1621.cmd, #1621).
    assert_eq!(out("(echo b & echo a & echo c) | sort"), "a \r\nb \r\nc \r\n");
    assert_eq!(out("echo x | find \"y\" || echo none"), "none\r\n");
}

#[test]
fn pipes_with_programs_on_either_side() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\gen.exe", |run| {
        run.print("one\r\ntwo\r\nthree\r\n");
        0
    });
    host.program("C:\\Windows\\upper.exe", |run| {
        let text = run.read_stdin().to_uppercase();
        run.print(&text);
        7
    });
    assert_eq!(run(&mut host, "gen | find \"t\""), 0);
    assert_eq!(host.out(), "two\r\nthree\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "echo quiet | upper"), 7);
    assert_eq!(host.out(), "QUIET \r\n");
    host.clear_output();
    run(&mut host, "gen | upper | sort /r");
    assert_eq!(host.out(), "TWO\r\nTHREE\r\nONE\r\n");
}

#[test]
fn pipe_sides_do_not_change_the_environment() {
    assert_eq!(batch_out("@echo off\nset x=1\nset x=2 | more\necho %x%"), "1\r\n");
}

#[test]
fn cd_and_drives() {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\Users\\Me");
    run(&mut host, "cd users\\me & cd");
    assert_eq!(host.out(), "C:\\Users\\Me\r\n");
    assert_eq!(host.reported_cwd.as_deref(), Some("C:\\Users\\Me"));
    host.clear_output();
    run(&mut host, "cd \\Users & cd .. & cd");
    assert_eq!(host.out(), "C:\\\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "cd nowhere"), 1);
    assert_eq!(host.err(), "The system cannot find the path specified.\r\n");
    host.mkdir("D:\\data");
    host.clear_output();
    run(&mut host, "cd D:\\data & cd & D: & cd & cd /d C:\\Users & cd");
    assert_eq!(host.out(), "C:\\\r\nD:\\data\r\nC:\\Users\r\n");
    host.clear_output();
    run(&mut host, "Q:");
    assert_eq!(host.err(), "The system cannot find the drive specified.\r\n");
}

#[test]
fn pushd_and_popd() {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\a\\b");
    run(&mut host, "pushd C:\\a\\b & cd & popd & cd");
    assert_eq!(host.out(), "C:\\a\\b\r\nC:\\\r\n");
}

#[test]
fn md_and_rd() {
    let mut host = MemoryHost::new();
    run(&mut host, "md C:\\x\\y\\z");
    assert!(host.exists("C:\\x\\y\\z"));
    assert_eq!(run(&mut host, "md C:\\x"), 1);
    assert_eq!(host.err(), "A subdirectory or file C:\\x already exists.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "rd C:\\x"), 1);
    assert_eq!(host.err(), "The directory is not empty.\r\n");
    run(&mut host, "rd /s /q C:\\x");
    assert!(!host.exists("C:\\x"));
    host.clear_output();
    run(&mut host, "rd C:\\x");
    assert_eq!(host.err(), "The system cannot find the file specified.\r\n");
    host.mkdir("C:\\y");
    host.type_input("y\r\n");
    host.clear_output();
    run(&mut host, "rd /s C:\\y");
    assert_eq!(host.out(), "C:\\y, Are you sure (Y/N)? ");
    assert!(!host.exists("C:\\y"));
}

#[test]
fn dir_lists_like_windows() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "hello");
    host.file("C:\\d\\big.bin", &"x".repeat(1234));
    host.mkdir("C:\\d\\sub");
    run(&mut host, "dir C:\\d");
    let stamp = "11/30/2026  10:15 AM";
    let expected = [
        " Volume in drive C is OTW".to_string(),
        " Volume Serial Number is 1234-ABCD".to_string(),
        String::new(),
        " Directory of C:\\d".to_string(),
        String::new(),
        format!("{stamp}    <DIR>          ."),
        format!("{stamp}    <DIR>          .."),
        format!("{stamp} {:>17} a.txt", "5"),
        format!("{stamp} {:>17} big.bin", "1,234"),
        format!("{stamp}    <DIR>          sub"),
        format!("{:>16} File(s) {:>14} bytes", 2, "1,239"),
        format!("{:>16} Dir(s) {:>15} bytes free", 3, "1,000,000"),
        String::new(),
    ]
    .join("\r\n");
    assert_eq!(host.out(), expected);
}

#[test]
fn dir_bare_recursive_wildcards_and_attributes() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "");
    host.file("C:\\d\\b.log", "");
    host.file("C:\\d\\sub\\c.txt", "");
    host.file("C:\\d\\h.txt", "");
    host.nodes.get_mut("c:\\d\\h.txt").unwrap().attributes |= super::attr::HIDDEN;
    run(&mut host, "dir /b C:\\d\\*.txt");
    assert_eq!(host.out(), "a.txt\r\n");
    host.clear_output();
    run(&mut host, "dir /s /b C:\\d\\*.txt");
    assert_eq!(host.out(), "C:\\d\\a.txt\r\nC:\\d\\sub\\c.txt\r\n");
    host.clear_output();
    run(&mut host, "dir /b /a:h C:\\d");
    assert_eq!(host.out(), "h.txt\r\n");
    host.clear_output();
    run(&mut host, "dir /b /ad C:\\d");
    assert_eq!(host.out(), "sub\r\n");
    host.clear_output();
    run(&mut host, "dir /b /o:-n C:\\d");
    assert_eq!(host.out(), "sub\r\nb.log\r\na.txt\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "dir C:\\d\\*.zip"), 1);
    assert_eq!(host.err(), "File Not Found\r\n");
}

#[test]
fn dir_s_totals() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "12");
    host.file("C:\\d\\sub\\b.txt", "345");
    run(&mut host, "dir /s C:\\d\\*.txt");
    let text = host.out();
    assert!(text.contains(" Directory of C:\\d\r\n"), "{text}");
    assert!(text.contains(" Directory of C:\\d\\sub\r\n"), "{text}");
    let total = format!("     Total Files Listed:\r\n{:>16} File(s) {:>14} bytes\r\n", 2, 5);
    assert!(text.contains(&total), "{text}");
}

#[test]
fn type_shows_files() {
    let mut host = MemoryHost::new();
    host.file("C:\\a.txt", "AAA\r\n");
    host.file("C:\\b.txt", "BBB\r\n");
    run(&mut host, "type C:\\a.txt");
    assert_eq!(host.out(), "AAA\r\n");
    host.clear_output();
    run(&mut host, "type C:\\*.txt");
    assert_eq!(host.out(), "AAA\r\nBBB\r\n");
    assert_eq!(host.err(), "\r\na.txt\r\n\r\n\r\n\r\nb.txt\r\n\r\n\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "type C:\\nope.txt"), 1);
    assert_eq!(host.err(), "The system cannot find the file specified.\r\n");
}

#[test]
fn copy_files() {
    let mut host = MemoryHost::new();
    host.file("C:\\a.txt", "A");
    host.file("C:\\b.txt", "B");
    host.mkdir("C:\\dest");
    run(&mut host, "copy C:\\a.txt C:\\dest");
    assert_eq!(host.out(), "        1 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\dest\\a.txt").unwrap(), "A");
    run(&mut host, "copy C:\\a.txt+C:\\b.txt C:\\ab.txt");
    assert_eq!(host.read_file("C:\\ab.txt").unwrap(), "AB");
    host.clear_output();
    run(&mut host, "copy /y C:\\?.txt C:\\dest");
    assert_eq!(host.out(), "a.txt\r\nb.txt\r\n        2 file(s) copied.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "copy C:\\none.txt C:\\dest"), 1);
    assert_eq!(host.err(), "The system cannot find the file specified.\r\n");
    assert_eq!(host.out(), "        0 file(s) copied.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "copy C:\\a.txt C:\\"), 1);
    assert_eq!(host.err(), "The file cannot be copied onto itself.\r\n");
}

#[test]
fn del_files() {
    let mut host = MemoryHost::new();
    host.file("C:\\t\\a.tmp", "");
    host.file("C:\\t\\b.tmp", "");
    host.file("C:\\t\\keep.txt", "");
    host.file("C:\\t\\s\\c.tmp", "");
    run(&mut host, "del C:\\t\\*.tmp");
    assert!(!host.exists("C:\\t\\a.tmp") && !host.exists("C:\\t\\b.tmp"));
    assert!(host.exists("C:\\t\\keep.txt") && host.exists("C:\\t\\s\\c.tmp"));
    run(&mut host, "del /s /q C:\\t\\*.tmp");
    assert!(!host.exists("C:\\t\\s\\c.tmp"));
    host.clear_output();
    run(&mut host, "del C:\\t\\x.tmp");
    assert_eq!(host.err(), "Could Not Find C:\\t\\x.tmp\r\n");
    host.clear_output();
    host.type_input("n\r\n");
    run(&mut host, "del C:\\t");
    assert_eq!(host.out(), "C:\\t\\*, Are you sure (Y/N)? ");
    assert!(host.exists("C:\\t\\keep.txt"));
    run(&mut host, "erase /q C:\\t\\*");
    assert!(!host.exists("C:\\t\\keep.txt"));
}

#[test]
fn ren_and_move() {
    let mut host = MemoryHost::new();
    host.file("C:\\a.txt", "A");
    host.file("C:\\b.txt", "B");
    run(&mut host, "ren C:\\a.txt c.txt");
    assert!(host.exists("C:\\c.txt") && !host.exists("C:\\a.txt"));
    run(&mut host, "ren C:\\*.txt *.bak");
    assert!(host.exists("C:\\b.bak") && host.exists("C:\\c.bak"));
    host.file("C:\\d.txt", "");
    host.clear_output();
    assert_eq!(run(&mut host, "rename C:\\d.txt b.bak"), 1);
    assert_eq!(host.err(), "A duplicate file name exists, or the file\r\ncannot be found.\r\n");
    host.mkdir("C:\\m");
    host.clear_output();
    run(&mut host, "move C:\\b.bak C:\\m");
    assert_eq!(host.out(), "        1 file(s) moved.\r\n");
    assert_eq!(host.read_file("C:\\m\\b.bak").unwrap(), "B");
    host.clear_output();
    run(&mut host, "move C:\\m C:\\n");
    assert_eq!(host.out(), "        1 dir(s) moved.\r\n");
    assert!(host.exists("C:\\n\\b.bak"));
}

#[test]
fn small_builtins() {
    let mut host = MemoryHost::new();
    run(&mut host, "title My Window & cls & ver");
    assert_eq!(host.title, "My Window");
    assert_eq!(host.cleared, 1);
    assert_eq!(host.out(), "\r\nOTW [Version 1.0]\r\n");
    host.clear_output();
    run(&mut host, "vol");
    assert_eq!(host.out(), " Volume in drive C is OTW\r\n Volume Serial Number is 1234-ABCD\r\n");
    host.clear_output();
    run(&mut host, "path & path C:\\bin& path");
    assert_eq!(host.out(), "PATH=C:\\Windows\\System32;C:\\Windows\r\nPATH=C:\\bin\r\n");
    host.clear_output();
    run(&mut host, "hostname & whoami");
    assert_eq!(host.out(), "OTWBOX\r\notwbox\\user\r\n");
    host.clear_output();
    host.type_input("\r\n");
    run(&mut host, "pause");
    assert_eq!(host.out(), "Press any key to continue . . . \r\n");
    assert_eq!(out("rem nothing & echo x"), "");
    assert_eq!(out(":: label"), "");
}

#[test]
fn exit_codes() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "exit 5"), 5);
    assert_eq!(run(&mut host, "exit /b 6"), 6);
    assert_eq!(batch(&mut host, "@exit /b 4\necho not here", ""), 4);
    assert_eq!(host.out(), "");
}

#[test]
fn batch_arguments_and_modifiers() {
    let mut host = MemoryHost::new();
    let text = "@echo off\r\necho 0=%0 1=%1 2=%~2 all=%*\r\necho %~dp0 %~n0 %~x0 %~nx1 %~f1\r\nshift\r\necho %1\r\n";
    host.file("C:\\scripts\\args.bat", text);
    run(&mut host, "C:\\scripts\\args.bat first \"se cond\" third");
    assert_eq!(
        host.out(),
        "0=C:\\scripts\\args.bat 1=first 2=se cond all=first \"se cond\" third\r\nC:\\scripts\\ args .bat first C:\\first\r\n\"se cond\"\r\n"
    );
}

#[test]
fn batch_echo_shows_the_commands() {
    let mut host = MemoryHost::new();
    batch(&mut host, "echo hi\n@echo quiet", "");
    assert_eq!(host.out(), "\r\nC:\\>echo hi \r\nhi\r\nquiet\r\n");
}

#[test]
fn goto_and_labels() {
    let text = "@echo off\nset n=0\n:loop\nset /a n+=1\nif %n% lss 3 goto loop\necho n=%n%\ngoto :end\necho skipped\n:end\necho done";
    assert_eq!(batch_out(text), "n=3\r\ndone\r\n");
    let mut host = MemoryHost::new();
    batch(&mut host, "@echo off\ngoto nowhere\necho after", "");
    assert_eq!(host.err(), "The system cannot find the batch label specified - nowhere\r\n");
    assert_eq!(host.out(), "");
}

#[test]
fn call_labels_with_arguments() {
    let text = "@echo off\ncall :add 2 3\necho result=%sum% el=%errorlevel%\ngoto :eof\n:add\nset /a sum=%1+%2\nexit /b 9";
    assert_eq!(batch_out(text), "result=5 el=9\r\n");
}

#[test]
fn call_batch_files_and_return() {
    let mut host = MemoryHost::new();
    host.file("C:\\inner.bat", "@echo inner %1\r\n@exit /b 2");
    batch(&mut host, "@echo off\ncall C:\\inner.bat x\necho back %errorlevel%\nC:\\inner.bat y\necho never", "");
    assert_eq!(host.out(), "inner x\r\nback 2\r\ninner y\r\n");
}

#[test]
fn call_expands_twice() {
    assert_eq!(batch_out("@echo off\nset a=b\nset b=deep\ncall echo %%%a%%%"), "deep\r\n");
}

#[test]
fn setlocal_and_endlocal() {
    let text = "@echo off\nset x=outer\nsetlocal\nset x=inner\nmd C:\\sl\ncd C:\\sl\necho %x% %cd%\nendlocal\necho %x% %cd%";
    assert_eq!(batch_out(text), "inner C:\\sl\r\nouter C:\\\r\n");
    // What a called batch file leaves open ends with it.
    let mut host = MemoryHost::new();
    host.file("C:\\inner.bat", "@setlocal\r\n@set leak=yes");
    batch(&mut host, "@echo off\ncall C:\\inner.bat\necho [%leak%]", "");
    assert_eq!(host.out(), "[]\r\n");
}

#[test]
fn delayed_expansion() {
    let text = "@echo off\nsetlocal enabledelayedexpansion\nset x=1\nfor %%i in (a b) do (\n set x=%%i\n echo !x! %x%\n)\necho !x:b=z!";
    assert_eq!(batch_out(text), "a 1\r\nb 1\r\nz\r\n");
    let mut host = MemoryHost::new();
    host.env.push(("v".into(), "set".into()));
    Cmd::new(&mut host).main("/v:on /c echo !v!");
    assert_eq!(host.out(), "set\r\n");
}

#[test]
fn if_comparisons_and_else() {
    let text = "@echo off\nset a=Yes\nif \"%a%\"==\"Yes\" (echo eq) else (echo ne)\nif /i %a%==yes echo ieq\nif %a%==yes (echo bad) else echo case\nif 10 gtr 9 echo num\nif not defined nosuch echo undef\nif defined a echo def";
    assert_eq!(batch_out(text), "eq\r\nieq\r\ncase\r\nnum\r\nundef\r\ndef\r\n");
}

#[test]
fn if_exist() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\f.txt", "");
    let text = "@echo off\nif exist C:\\d\\f.txt echo f\nif exist C:\\d\\ echo d\nif exist C:\\d\\nul echo n\nif exist C:\\d\\*.txt echo w\nif not exist C:\\x echo none\nif exist C:\\d\\g.txt echo bad";
    batch(&mut host, text, "");
    assert_eq!(host.out(), "f\r\nd\r\nn\r\nw\r\nnone\r\n");
}

#[test]
fn multi_line_blocks_with_if_else() {
    let text = "@echo off\nif 1==1 (\n  echo one\n  echo two\n) else (\n  echo three\n)\necho end";
    assert_eq!(batch_out(text), "one\r\ntwo\r\nend\r\n");
}

#[test]
fn for_over_items_and_files() {
    let mut host = MemoryHost::new();
    host.file("C:\\f\\a.txt", "");
    host.file("C:\\f\\b.txt", "");
    host.file("C:\\f\\c.log", "");
    host.mkdir("C:\\f\\sub");
    run(&mut host, "for %i in (x \"y z\" C:\\f\\*.txt) do @echo [%i] %~ni");
    assert_eq!(host.out(), "[x] x\r\n[\"y z\"] y z\r\n[C:\\f\\a.txt] a\r\n[C:\\f\\b.txt] b\r\n");
    host.clear_output();
    run(&mut host, "cd C:\\f & for /d %d in (*) do @echo %d");
    assert_eq!(host.out(), "sub\r\n");
    host.clear_output();
    run(&mut host, "for /r C:\\f %x in (*.txt) do @echo %x");
    assert_eq!(host.out(), "C:\\f\\a.txt\r\nC:\\f\\b.txt\r\n");
}

#[test]
fn for_l_counts() {
    assert_eq!(out("for /l %n in (1,2,7) do @echo %n"), "1\r\n3\r\n5\r\n7\r\n");
    assert_eq!(out("for /l %n in (3,-1,1) do @echo %n"), "3\r\n2\r\n1\r\n");
}

#[test]
fn for_f_over_files_strings_and_commands() {
    let mut host = MemoryHost::new();
    host.file("C:\\data.csv", "# header\r\nname,age,city,country\r\n\r\nbob,42,Oslo,NO\r\n");
    let text = [
        "@echo off",
        "for /f \"tokens=1,3* delims=, eol=#\" %%a in (C:\\data.csv) do echo %%a/%%b/%%c",
        "for /f \"skip=2 delims=\" %%l in (C:\\data.csv) do echo line=%%l",
        "for /f %%w in (\"first second\") do echo %%w",
        "for /f \"tokens=*\" %%o in ('echo   spaced out') do echo [%%o]",
        "for /f \"usebackq tokens=2\" %%t in (`echo a b c`) do echo %%t",
    ]
    .join("\n");
    batch(&mut host, &text, "");
    assert_eq!(
        host.out(),
        "name/city/country\r\nbob/Oslo/NO\r\nline=bob,42,Oslo,NO\r\nfirst\r\n[spaced out]\r\nb\r\n"
    );
}

#[test]
fn for_f_runs_programs() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\list.exe", |run| {
        run.print("alpha\r\nbeta\r\n");
        0
    });
    run(&mut host, "for /f %l in ('list') do @echo got %l");
    assert_eq!(host.out(), "got alpha\r\ngot beta\r\n");
}

#[test]
fn goto_leaves_a_for_loop() {
    let text = "@echo off\nfor %%i in (1 2 3) do (\n echo %%i\n if %%i==2 goto out\n)\n:out\necho out";
    assert_eq!(batch_out(text), "1\r\n2\r\nout\r\n");
}

#[test]
fn find_and_findstr() {
    let mut host = MemoryHost::new();
    host.file("C:\\t.txt", "apple pie\r\nBanana\r\ncherry\r\n");
    run(&mut host, "find \"an\" C:\\t.txt");
    assert_eq!(host.out(), "\r\n---------- C:\\T.TXT\r\nBanana\r\n");
    host.clear_output();
    run(&mut host, "find /i /c \"A\" C:\\t.txt");
    assert_eq!(host.out(), "\r\n---------- C:\\T.TXT: 2\r\n");
    host.clear_output();
    run(&mut host, "type C:\\t.txt | find /v /n \"e\"");
    assert_eq!(host.out(), "[2]Banana\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "find apple C:\\t.txt"), 2);
    assert_eq!(host.err(), "FIND: Parameter format not correct\r\n");
    host.clear_output();
    run(&mut host, "findstr /n \"^ch pie$\" C:\\t.txt");
    assert_eq!(host.out(), "1:apple pie\r\n3:cherry\r\n");
    host.clear_output();
    run(&mut host, "findstr /i /c:\"APPLE PIE\" C:\\t.txt");
    assert_eq!(host.out(), "apple pie\r\n");
    host.clear_output();
    host.file("C:\\u.txt", "cherry tree\r\n");
    run(&mut host, "findstr cherry C:\\t.txt C:\\u.txt");
    assert_eq!(host.out(), "C:\\t.txt:cherry\r\nC:\\u.txt:cherry tree\r\n");
    assert_eq!(run(&mut host, "findstr /x cherr C:\\t.txt"), 1);
    assert_eq!(run(&mut host, "findstr \"B.n.n\" C:\\t.txt"), 0);
}

#[test]
fn more_and_where() {
    let mut host = MemoryHost::new();
    host.file("C:\\m.txt", "a\nb");
    run(&mut host, "more C:\\m.txt");
    assert_eq!(host.out(), "a\r\nb\r\n");
    host.program("C:\\Windows\\System32\\tool.exe", |_| 0);
    host.clear_output();
    run(&mut host, "where tool");
    assert_eq!(host.out(), "C:\\Windows\\System32\\tool.exe\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "where nothing"), 1);
    assert_eq!(host.err(), "INFO: Could not find files for the given pattern(s).\r\n");
}

#[test]
fn start_runs_without_waiting_in_a_new_console() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\app.exe", |_| 0);
    run(&mut host, "start \"My App\" /d C:\\Windows app -x");
    let started = &host.started[0];
    assert_eq!(started.program, "C:\\Windows\\app.exe");
    assert_eq!(started.command_line, "app -x");
    assert_eq!(started.directory, "C:\\Windows");
    assert!(started.new_console);
    assert_eq!(started.title.as_deref(), Some("My App"));
}

#[test]
fn start_opens_a_url_through_the_shell() {
    let mut host = MemoryHost::new();
    host.associations.insert("https".into(), 0);
    assert_eq!(run(&mut host, "start https://example.com/"), 0);
    assert!(host.started.is_empty(), "a URL is not a program to start");
    assert_eq!(host.opened[0].file, "https://example.com/");
    assert_eq!(host.opened[0].directory, "C:\\");
    assert_eq!(host.err(), "");
}

#[test]
fn start_opens_a_document_in_its_program() {
    let mut host = MemoryHost::new();
    host.file("C:\\Docs\\notes.txt", "hello");
    host.associations.insert(".txt".into(), 0);
    host.cwd = "C:\\Docs".into();
    assert_eq!(run(&mut host, "start notes.txt"), 0);
    assert!(host.started.is_empty());
    // Found in the current directory: opened by its full path.
    assert_eq!(host.opened[0].file, "C:\\Docs\\notes.txt");
    assert_eq!(host.opened[0].directory, "C:\\Docs");
}

#[test]
fn start_takes_a_title_switches_and_quotes_before_what_it_opens() {
    let mut host = MemoryHost::new();
    host.file("C:\\My Docs\\read me.txt", "hello");
    host.associations.insert(".txt".into(), 7);
    // The first quoted word is the title; /d is the directory; /wait waits
    // for the program that opened the document and gives its exit code.
    assert_eq!(run(&mut host, "start \"Notes\" /d C:\\Windows /wait \"C:\\My Docs\\read me.txt\" -x \"y z\""), 7);
    let opened = &host.opened[0];
    assert_eq!(opened.file, "C:\\My Docs\\read me.txt");
    assert_eq!(opened.parameters, "-x \"y z\"");
    assert_eq!(opened.directory, "C:\\Windows");
    // A URL with /wait and without a title.
    host.associations.insert("http".into(), 4);
    assert_eq!(run(&mut host, "start /wait http://example.com/a?b=c"), 4);
    assert_eq!(host.opened[1].file, "http://example.com/a?b=c");
}

#[test]
fn start_says_what_it_cannot_open() {
    let mut host = MemoryHost::new();
    host.file("C:\\a.xyz", "");
    assert_eq!(run(&mut host, "start nothing-here.txt"), 9059);
    assert_eq!(host.err(), "The system cannot find the file nothing-here.txt.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "start a.xyz"), 9059);
    assert_eq!(host.err(), "No application is associated with the specified file for this operation.\r\n");
    host.clear_output();
    // Nothing opens the scheme.
    assert_eq!(run(&mut host, "start ftp://example.com/"), 9059);
    assert!(host.started.is_empty());
}

#[test]
fn start_opens_a_folder() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "start C:\\Windows"), 0);
    assert_eq!(host.opened[0].file, "C:\\Windows");
    assert!(host.started.is_empty());
    assert_eq!(host.err(), "");
}

#[test]
fn start_still_starts_programs_and_batch_files() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\System32\\cmd.exe", |_| 0);
    host.program("C:\\tool.com", |_| 0);
    host.file("C:\\go.bat", "@echo off");
    run(&mut host, "start tool");
    run(&mut host, "start go.bat x");
    assert!(host.opened.is_empty());
    assert_eq!(host.started[0].program, "C:\\tool.com");
    assert_eq!(host.started[1].program, "C:\\Windows\\System32\\cmd.exe");
    assert_eq!(host.started[1].command_line, "cmd /K go.bat x");
}

#[test]
fn nested_cmd_without_a_program() {
    assert_eq!(out("cmd /c echo inner"), "inner\r\n");
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "cmd /c exit 3"), 3);
}

#[test]
fn cmd_c_quote_rules() {
    let mut host = MemoryHost::new();
    host.program("C:\\My Tools\\go.exe", |run| {
        let line = run.command_line.clone();
        run.print(&format!("{line}\r\n"));
        0
    });
    Cmd::new(&mut host).main("/c \"C:\\My Tools\\go.exe\"");
    assert_eq!(host.out(), "\"C:\\My Tools\\go.exe\"\r\n");
    host.clear_output();
    Cmd::new(&mut host).main("/c \"\"C:\\My Tools\\go.exe\" a\"");
    assert_eq!(host.out(), "\"C:\\My Tools\\go.exe\"  a\r\n");
    host.clear_output();
    Cmd::new(&mut host).main("/c \"echo x & echo y\"");
    assert_eq!(host.out(), "x \r\ny\r\n");
}

#[test]
fn interactive_prompt_runs_until_exit() {
    let mut host = MemoryHost::new();
    host.mkdir("C:\\w");
    host.type_input("cd w\r\necho hi\r\n\r\nprompt $N$G\r\nexit 4\r\n");
    let code = Cmd::new(&mut host).main("");
    assert_eq!(code, 4);
    assert_eq!(
        host.out(),
        "OTW [Version 1.0]\r\nOTW Command Prompt. Type HELP for a list of commands.\r\n\r\nC:\\>\r\nC:\\w>hi\r\n\r\nC:\\w>C:\\w>\r\nC>"
    );
}

#[test]
fn interactive_blocks_ask_for_more() {
    let mut host = MemoryHost::new();
    host.type_input("(echo a\r\necho b)\r\n");
    let code = Cmd::new(&mut host).main("/q /k");
    assert_eq!(code, 0);
    assert_eq!(host.out(), "More? a\r\nb\r\n");
}

#[test]
fn k_runs_then_prompts() {
    let mut host = MemoryHost::new();
    host.type_input("echo second\r\n");
    Cmd::new(&mut host).main("/k echo first");
    assert_eq!(host.out(), "first\r\n\r\nC:\\>second\r\n\r\nC:\\>");
}

#[test]
fn syntax_errors() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "& echo"), 255);
    assert_eq!(host.err(), "& was unexpected at this time.\r\n");
    let mut host = MemoryHost::new();
    run(&mut host, "if a echo b");
    // No operator after the operand: the word there was unexpected (as
    // the child cmd of a piped `if exist` says, pipe1621.cmd, #1632).
    assert_eq!(host.err(), "echo was unexpected at this time.\r\n");
}

#[test]
fn caret_continues_lines_in_batch_files() {
    assert_eq!(batch_out("@echo off\necho one ^\ntwo"), "one two\r\n");
}

#[test]
fn run_batch_entry_point() {
    let mut host = MemoryHost::new();
    host.file("C:\\b.bat", "@echo off\r\necho %1 %2\r\nexit /b 3");
    let code = Cmd::new(&mut host).run_batch("C:\\b.bat", "x y");
    assert_eq!(code, 3);
    assert_eq!(host.out(), "x y\r\n");
}

#[test]
fn path_search_modifier() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\System32\\ping.exe", |_| 0);
    batch(&mut host, "@echo off\necho [%~$PATH:1] [%~$PATH:2]", "ping.exe nothing.exe");
    assert_eq!(host.out(), "[C:\\Windows\\System32\\ping.exe] []\r\n");
}

#[test]
fn shift_inside_a_called_label() {
    let text = "@echo off\ncall :show a b c\ngoto :eof\n:show\n:next\nif \"%~1\"==\"\" goto :eof\necho %1\nshift\ngoto next";
    assert_eq!(batch_out(text), "a\r\nb\r\nc\r\n");
}

#[test]
fn else_if_chains() {
    let text = "@echo off\nset n=2\nif %n%==1 (echo one) else if %n%==2 (echo two) else (echo many)";
    assert_eq!(batch_out(text), "two\r\n");
}

#[test]
fn builtin_output_into_a_program() {
    let mut host = MemoryHost::new();
    host.program("C:\\Windows\\count.exe", |run| {
        let lines = run.read_stdin().lines().count();
        run.print(&format!("{lines}\r\n"));
        0
    });
    batch(&mut host, "@echo off\n(\n echo a\n echo b\n echo c\n) | count", "");
    assert_eq!(host.out(), "3\r\n");
}

#[test]
fn sort_to_a_file_and_findstr_file_names() {
    let mut host = MemoryHost::new();
    host.file("C:\\s.txt", "b\r\nA\r\nc\r\n");
    run(&mut host, "sort /r C:\\s.txt /o C:\\r.txt");
    assert_eq!(host.read_file("C:\\r.txt").unwrap(), "c\r\nb\r\nA\r\n");
    run(&mut host, "findstr /m c C:\\s.txt C:\\r.txt");
    assert_eq!(host.out(), "C:\\s.txt\r\nC:\\r.txt\r\n");
}

#[test]
fn date_and_time_show() {
    assert_eq!(out("date /t"), "Mon 11/30/2026\r\n");
    assert_eq!(out("time /t"), "10:15\r\n");
}

#[test]
fn setlocal_at_the_prompt_does_nothing() {
    assert_eq!(out("setlocal & set q=1 & endlocal"), "");
    let mut host = MemoryHost::new();
    let mut cmd = Cmd::new(&mut host);
    cmd.execute("setlocal");
    cmd.execute("set q=1");
    cmd.execute("endlocal");
    assert_eq!(cmd.var("q"), Some("1"));
}

fn two_files() -> MemoryHost {
    let mut host = MemoryHost::new();
    host.file("C:\\a.txt", "NEW");
    host.file("C:\\b.txt", "OLD");
    host
}

#[test]
fn copy_asks_before_overwriting() {
    let mut host = two_files();
    host.type_input("y\r\n");
    assert_eq!(run(&mut host, "copy C:\\a.txt C:\\b.txt"), 0);
    assert_eq!(host.out(), "Overwrite C:\\b.txt? (Yes/No/All):         1 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "NEW");
}

#[test]
fn copy_answered_no_leaves_the_file() {
    let mut host = two_files();
    host.type_input("n\r\n");
    assert_eq!(run(&mut host, "copy C:\\a.txt C:\\b.txt"), 1);
    assert_eq!(host.out(), "Overwrite C:\\b.txt? (Yes/No/All):         0 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "OLD");
}

#[test]
fn copy_y_and_copycmd_do_not_ask() {
    let mut host = two_files();
    run(&mut host, "copy /y C:\\a.txt C:\\b.txt");
    assert_eq!(host.out(), "        1 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "NEW");
    let mut host = two_files();
    run(&mut host, "set COPYCMD=/Y& copy C:\\a.txt C:\\b.txt");
    assert_eq!(host.out(), "        1 file(s) copied.\r\n");
    // /-Y on the line overrides COPYCMD.
    let mut host = two_files();
    host.type_input("n\r\n");
    run(&mut host, "set COPYCMD=/Y& copy /-y C:\\a.txt C:\\b.txt");
    assert!(host.out().starts_with("Overwrite C:\\b.txt? (Yes/No/All): "), "{}", host.out());
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "OLD");
}

#[test]
fn copy_in_a_batch_file_asks_only_with_minus_y() {
    let mut host = two_files();
    batch(&mut host, "@copy C:\\a.txt C:\\b.txt\n", "");
    assert_eq!(host.out(), "        1 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "NEW");
    let mut host = two_files();
    host.type_input("n\r\n");
    batch(&mut host, "@copy /-y C:\\a.txt C:\\b.txt\n", "");
    assert!(host.out().starts_with("Overwrite C:\\b.txt? (Yes/No/All): "), "{}", host.out());
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "OLD");
}

#[test]
fn copy_all_answers_the_rest() {
    let mut host = MemoryHost::new();
    host.file("C:\\s\\1.txt", "N1");
    host.file("C:\\s\\2.txt", "N2");
    host.file("C:\\d\\1.txt", "O1");
    host.file("C:\\d\\2.txt", "O2");
    host.type_input("a\r\n");
    run(&mut host, "copy C:\\s\\*.txt C:\\d");
    assert_eq!(
        host.out(),
        "1.txt\r\nOverwrite C:\\d\\1.txt? (Yes/No/All): 2.txt\r\n        2 file(s) copied.\r\n"
    );
    assert_eq!(host.read_file("C:\\d\\2.txt").unwrap(), "N2");
}

#[test]
fn move_asks_before_overwriting() {
    let mut host = two_files();
    host.type_input("n\r\n");
    assert_eq!(run(&mut host, "move C:\\a.txt C:\\b.txt"), 1);
    assert_eq!(host.out(), "Overwrite C:\\b.txt? (Yes/No/All):         0 file(s) moved.\r\n");
    assert!(host.exists("C:\\a.txt"));
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "OLD");
    host.clear_output();
    host.type_input("Y\r\n");
    assert_eq!(run(&mut host, "move C:\\a.txt C:\\b.txt"), 0);
    assert_eq!(host.out(), "Overwrite C:\\b.txt? (Yes/No/All):         1 file(s) moved.\r\n");
    assert!(!host.exists("C:\\a.txt"));
    assert_eq!(host.read_file("C:\\b.txt").unwrap(), "NEW");
    let mut host = two_files();
    run(&mut host, "move /y C:\\a.txt C:\\b.txt");
    assert_eq!(host.out(), "        1 file(s) moved.\r\n");
    let mut host = two_files();
    batch(&mut host, "@move C:\\a.txt C:\\b.txt\n", "");
    assert_eq!(host.out(), "        1 file(s) moved.\r\n");
}

#[test]
fn dir_w_lists_names_across_the_screen() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "hello");
    host.file("C:\\d\\big.bin", &"x".repeat(1234));
    host.mkdir("C:\\d\\sub");
    run(&mut host, "dir /w C:\\d");
    let expected = [
        " Volume in drive C is OTW".to_string(),
        " Volume Serial Number is 1234-ABCD".to_string(),
        String::new(),
        " Directory of C:\\d".to_string(),
        String::new(),
        "[.]      [..]     a.txt    big.bin  [sub]".to_string(),
        format!("{:>16} File(s) {:>14} bytes", 2, "1,239"),
        format!("{:>16} Dir(s) {:>15} bytes free", 3, "1,000,000"),
        String::new(),
    ]
    .join("\r\n");
    assert_eq!(host.out(), expected);
}

#[test]
fn dir_w_wraps_at_the_console_width() {
    let mut host = MemoryHost::new();
    for i in 0..10 {
        host.file(&format!("C:\\d\\file{i:02}.txt"), "");
    }
    run(&mut host, "dir /w C:\\d\\*.txt");
    // 10 characters and 2 apart: 6 columns fit in 80.
    let text = host.out();
    assert!(
        text.contains("file00.txt  file01.txt  file02.txt  file03.txt  file04.txt  file05.txt\r\nfile06.txt  file07.txt  file08.txt  file09.txt\r\n"),
        "{text}"
    );
}

#[test]
fn dir_x_shows_short_names() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\Long File Name.txt", "12");
    host.file("C:\\d\\a.txt", "1");
    host.mkdir("C:\\d\\Program Files");
    run(&mut host, "dir /x /b C:\\d");
    assert_eq!(host.out(), "a.txt\r\nLong File Name.txt\r\nProgram Files\r\n");
    host.clear_output();
    run(&mut host, "dir /x C:\\d");
    let stamp = "11/30/2026  10:15 AM";
    let text = host.out();
    assert!(text.contains(&format!("{stamp}    <DIR>          PROGRA~1     Program Files\r\n")), "{text}");
    assert!(text.contains(&format!("{stamp} {:>17} LONGFI~1.TXT Long File Name.txt\r\n", "2")), "{text}");
    assert!(text.contains(&format!("{stamp} {:>17}              a.txt\r\n", "1")), "{text}");
    assert!(text.contains(&format!("{stamp}    <DIR>                       .\r\n")), "{text}");
}

#[test]
fn dir_q_shows_the_owner() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "1");
    host.mkdir("C:\\d\\sub");
    host.env.push(("USERDOMAIN".into(), "OTWBOX".into()));
    run(&mut host, "dir /q C:\\d");
    let stamp = "11/30/2026  10:15 AM";
    let text = host.out();
    assert!(text.contains(&format!("{stamp} {:>17} {:<22} a.txt\r\n", "1", "OTWBOX\\User")), "{text}");
    assert!(text.contains(&format!("{stamp}    <DIR>          {:<22} sub\r\n", "OTWBOX\\User")), "{text}");
}

#[test]
fn dir_p_pauses_after_each_screenful() {
    let mut host = MemoryHost::new();
    for i in 0..30 {
        host.file(&format!("C:\\d\\f{i:02}.txt"), "");
    }
    host.type_input("\r\n\r\n");
    run(&mut host, "dir /p /b C:\\d");
    let text = host.out();
    let lines: Vec<&str> = text.split("\r\n").collect();
    // 24 lines, then the prompt, which ends in a line break.
    assert_eq!(lines[23], "f23.txt");
    assert_eq!(lines[24], "Press any key to continue . . . ");
    assert_eq!(lines[25], "f24.txt");
    assert_eq!(text.matches("Press any key").count(), 1, "{text}");
    // Without /p, nothing pauses.
    host.clear_output();
    run(&mut host, "dir /b C:\\d");
    assert!(!host.out().contains("Press any key"));
}

#[test]
fn timeout_counts_down_and_any_key_ends_it() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "timeout /t 2"), 0);
    assert_eq!(
        host.out(),
        "\r\nWaiting for 2 seconds, press a key to continue ...\rWaiting for 1 seconds, press a key to continue ...\rWaiting for 0 seconds, press a key to continue ...\r\n"
    );
    assert_eq!(host.slept, vec![1000, 1000]);
    host.clear_output();
    host.slept.clear();
    host.type_input("x\r\n");
    run(&mut host, "timeout 5");
    assert_eq!(host.out(), "\r\nWaiting for 5 seconds, press a key to continue ...\r\n");
    assert!(host.slept.is_empty());
}

#[test]
fn timeout_nobreak_ignores_keys() {
    let mut host = MemoryHost::new();
    host.type_input("x\r\n");
    assert_eq!(run(&mut host, "timeout /t 1 /nobreak"), 0);
    assert_eq!(
        host.out(),
        "\r\nWaiting for 1 seconds, press CTRL+C to quit ...\rWaiting for 0 seconds, press CTRL+C to quit ...\r\n"
    );
    assert_eq!(host.slept, vec![1000]);
}

#[test]
fn timeout_checks_its_arguments() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "timeout /t abc"), 1);
    assert_eq!(host.err(), "ERROR: Invalid value for timeout (/T) specified. Valid range is -1 to 99999.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "timeout /t 100000"), 1);
    assert_eq!(host.err(), "ERROR: Invalid value for timeout (/T) specified. Valid range is -1 to 99999.\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "timeout"), 1);
    assert_eq!(host.err(), "ERROR: Invalid syntax. Value expected for '/T'.\r\nType \"TIMEOUT /?\" for usage.\r\n");
    host.clear_output();
    host.file("C:\\in.txt", "");
    assert_eq!(run(&mut host, "timeout /t 1 < C:\\in.txt"), 1);
    assert_eq!(host.err(), "ERROR: Input redirection is not supported, exiting the process immediately.\r\n");
}

#[test]
fn timeout_minus_one_waits_for_a_key() {
    let mut host = MemoryHost::new();
    host.type_input("\r\n");
    assert_eq!(run(&mut host, "timeout /t -1"), 0);
    assert_eq!(host.out(), "\r\nWaiting indefinitely, press a key to continue ...\r\n");
}

#[test]
fn choice_sets_the_errorlevel_to_the_key() {
    let mut host = MemoryHost::new();
    host.type_input("y\r\n");
    assert_eq!(run(&mut host, "choice"), 1);
    assert_eq!(host.out(), "[Y,N]?Y\r\n");
    host.clear_output();
    host.type_input("n\r\n");
    batch(&mut host, "@choice\n@echo level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "[Y,N]?N\r\nlevel 2\r\n");
    host.clear_output();
    host.type_input("x\r\nB\r\n");
    assert_eq!(run(&mut host, "choice /c abc /m \"Pick one\""), 2);
    assert_eq!(host.out(), "Pick one [A,B,C]?B\r\n");
}

#[test]
fn choice_n_and_case_sensitivity() {
    let mut host = MemoryHost::new();
    host.type_input("2\r\n");
    assert_eq!(run(&mut host, "choice /c 123 /n /m \"Number: \""), 2);
    assert_eq!(host.out(), "Number: 2\r\n");
    host.clear_output();
    // /cs: `y` is not `Y`.
    host.type_input("y\r\nY\r\n");
    assert_eq!(run(&mut host, "choice /c Yn /cs"), 1);
    assert_eq!(host.out(), "[Y,n]?Y\r\n");
}

#[test]
fn choice_takes_its_default_after_the_timeout() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "choice /t 5 /d n"), 2);
    assert_eq!(host.out(), "[Y,N]?N\r\n");
    assert_eq!(host.slept, vec![5000]);
    host.clear_output();
    assert_eq!(run(&mut host, "choice /t 5"), 255);
    assert_eq!(
        host.err(),
        "ERROR: Invalid syntax. The timeout (/T) and the default choice (/D) must be given together.\r\nType \"CHOICE /?\" for usage.\r\n"
    );
}

fn attributes(host: &MemoryHost, path: &str) -> u32 {
    host.nodes.get(&path.to_lowercase()).unwrap().attributes
}

#[test]
fn attrib_shows_attributes() {
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "");
    host.file("C:\\d\\h.sys", "");
    host.nodes.get_mut("c:\\d\\h.sys").unwrap().attributes = super::attr::ARCHIVE | super::attr::SYSTEM | super::attr::HIDDEN;
    host.file("C:\\d\\r.txt", "");
    host.nodes.get_mut("c:\\d\\r.txt").unwrap().attributes = super::attr::READONLY;
    run(&mut host, "attrib C:\\d\\*");
    let expected = format!(
        "{:<12}C:\\d\\a.txt\r\n{:<12}C:\\d\\h.sys\r\n{:<12}C:\\d\\r.txt\r\n",
        "A", "A  SH", "     R"
    );
    assert_eq!(host.out(), expected);
    host.clear_output();
    assert_eq!(run(&mut host, "attrib C:\\d\\none.txt"), 1);
    assert_eq!(host.err(), "File not found - C:\\d\\none.txt\r\n");
}

#[test]
fn attrib_sets_and_clears_attributes() {
    use super::attr;
    let mut host = MemoryHost::new();
    host.file("C:\\d\\a.txt", "");
    host.file("C:\\d\\b.txt", "");
    host.file("C:\\d\\sub\\c.txt", "");
    assert_eq!(run(&mut host, "attrib +r +h -a C:\\d\\*.txt"), 0);
    assert_eq!(host.out(), "");
    assert_eq!(attributes(&host, "C:\\d\\a.txt"), attr::READONLY | attr::HIDDEN);
    assert_eq!(attributes(&host, "C:\\d\\b.txt"), attr::READONLY | attr::HIDDEN);
    assert_eq!(attributes(&host, "C:\\d\\sub\\c.txt"), attr::ARCHIVE);
    run(&mut host, "attrib -r -h C:\\d\\a.txt");
    assert_eq!(attributes(&host, "C:\\d\\a.txt"), 0);
    // /s goes into the subdirectories, /d includes the directories.
    run(&mut host, "attrib +s /s C:\\d\\*.txt");
    assert_eq!(attributes(&host, "C:\\d\\sub\\c.txt"), attr::ARCHIVE | attr::SYSTEM);
    assert_eq!(attributes(&host, "C:\\d\\sub"), attr::DIRECTORY);
    run(&mut host, "attrib +r /s /d C:\\d\\sub");
    assert_eq!(attributes(&host, "C:\\d\\sub"), attr::DIRECTORY | attr::READONLY);
}

#[test]
fn attrib_does_not_reset_hidden_and_system_files_unasked() {
    use super::attr;
    let mut host = MemoryHost::new();
    host.file("C:\\h.txt", "");
    host.nodes.get_mut("c:\\h.txt").unwrap().attributes = attr::HIDDEN | attr::ARCHIVE;
    assert_eq!(run(&mut host, "attrib +r C:\\h.txt"), 0);
    assert_eq!(host.err(), "Not resetting hidden file - C:\\h.txt\r\n");
    assert_eq!(attributes(&host, "C:\\h.txt"), attr::HIDDEN | attr::ARCHIVE);
    host.clear_output();
    run(&mut host, "attrib -h +r C:\\h.txt");
    assert_eq!(host.err(), "");
    assert_eq!(attributes(&host, "C:\\h.txt"), attr::ARCHIVE | attr::READONLY);
}

fn xcopy_tree() -> MemoryHost {
    let mut host = MemoryHost::new();
    host.file("C:\\src\\a.txt", "A");
    host.file("C:\\src\\b.log", "B");
    host.file("C:\\src\\sub\\c.txt", "C");
    host.mkdir("C:\\src\\empty");
    host
}

#[test]
fn xcopy_copies_the_files_of_a_directory() {
    let mut host = xcopy_tree();
    assert_eq!(run(&mut host, "xcopy C:\\src C:\\dst /i"), 0);
    assert_eq!(host.out(), "C:\\src\\a.txt\r\nC:\\src\\b.log\r\n2 File(s) copied\r\n");
    assert_eq!(host.read_file("C:\\dst\\a.txt").unwrap(), "A");
    assert!(!host.exists("C:\\dst\\sub"));
    host.clear_output();
    run(&mut host, "xcopy C:\\src\\*.txt C:\\dst2 /i /q");
    assert_eq!(host.out(), "1 File(s) copied\r\n");
    assert!(host.exists("C:\\dst2\\a.txt") && !host.exists("C:\\dst2\\b.log"));
}

#[test]
fn xcopy_s_and_e_go_into_subdirectories() {
    let mut host = xcopy_tree();
    run(&mut host, "xcopy C:\\src C:\\dst /i /s");
    assert_eq!(host.out(), "C:\\src\\a.txt\r\nC:\\src\\b.log\r\nC:\\src\\sub\\c.txt\r\n3 File(s) copied\r\n");
    assert_eq!(host.read_file("C:\\dst\\sub\\c.txt").unwrap(), "C");
    assert!(!host.exists("C:\\dst\\empty"), "/s leaves the empty directories out");
    run(&mut host, "xcopy C:\\src C:\\dst3 /i /e /q");
    assert!(host.exists("C:\\dst3\\empty") && host.exists("C:\\dst3\\sub\\c.txt"));
    run(&mut host, "xcopy C:\\src C:\\dst4 /i /t /e /q");
    assert!(host.exists("C:\\dst4\\empty") && host.exists("C:\\dst4\\sub") && !host.exists("C:\\dst4\\a.txt"));
}

#[test]
fn xcopy_asks_what_a_new_destination_is() {
    let mut host = xcopy_tree();
    host.type_input("d\r\n");
    run(&mut host, "xcopy C:\\src\\a.txt C:\\dst");
    assert_eq!(
        host.out(),
        "Does C:\\dst specify a file name\r\nor directory name on the target\r\n(F = file, D = directory)? C:\\src\\a.txt\r\n1 File(s) copied\r\n"
    );
    assert_eq!(host.read_file("C:\\dst\\a.txt").unwrap(), "A");
    let mut host = xcopy_tree();
    host.type_input("f\r\n");
    run(&mut host, "xcopy C:\\src\\a.txt C:\\new.txt /q");
    assert_eq!(host.read_file("C:\\new.txt").unwrap(), "A");
}

#[test]
fn xcopy_asks_before_overwriting() {
    let mut host = xcopy_tree();
    host.file("C:\\dst\\a.txt", "OLD");
    host.type_input("n\r\n");
    assert_eq!(run(&mut host, "xcopy C:\\src\\a.txt C:\\dst\\"), 0);
    assert_eq!(host.out(), "C:\\src\\a.txt\r\nOverwrite C:\\dst\\a.txt (Yes/No/All)? 0 File(s) copied\r\n");
    assert_eq!(host.read_file("C:\\dst\\a.txt").unwrap(), "OLD");
    host.clear_output();
    run(&mut host, "xcopy /y C:\\src\\a.txt C:\\dst\\");
    assert_eq!(host.out(), "C:\\src\\a.txt\r\n1 File(s) copied\r\n");
    assert_eq!(host.read_file("C:\\dst\\a.txt").unwrap(), "A");
    // COPYCMD=/Y; xcopy asks in batch files too without it.
    host.file("C:\\dst\\a.txt", "OLD");
    host.clear_output();
    run(&mut host, "set COPYCMD=/Y& xcopy C:\\src\\a.txt C:\\dst\\ /q");
    assert_eq!(host.read_file("C:\\dst\\a.txt").unwrap(), "A");
}

#[test]
fn xcopy_reports_missing_files_and_lists_with_l_and_f() {
    let mut host = xcopy_tree();
    assert_eq!(run(&mut host, "xcopy C:\\src\\nope.txt C:\\dst\\"), 1);
    assert_eq!(host.err(), "File not found - C:\\src\\nope.txt\r\n");
    assert_eq!(host.out(), "0 File(s) copied\r\n");
    host.clear_output();
    run(&mut host, "xcopy C:\\src\\*.txt C:\\dst\\ /l");
    assert_eq!(host.out(), "C:\\src\\a.txt\r\n1 File(s)\r\n");
    assert!(!host.exists("C:\\dst\\a.txt"));
    host.clear_output();
    run(&mut host, "xcopy C:\\src\\*.txt C:\\dst\\ /f");
    assert_eq!(host.out(), "C:\\src\\a.txt -> C:\\dst\\a.txt\r\n1 File(s) copied\r\n");
}

#[test]
fn xcopy_skips_hidden_files_unless_asked_and_copies_newer_with_d() {
    use super::attr;
    let mut host = xcopy_tree();
    host.nodes.get_mut("c:\\src\\b.log").unwrap().attributes |= attr::HIDDEN;
    run(&mut host, "xcopy C:\\src C:\\dst /i /q");
    assert_eq!(host.out(), "1 File(s) copied\r\n");
    host.clear_output();
    run(&mut host, "xcopy C:\\src C:\\dst /i /q /h /y");
    assert_eq!(host.out(), "2 File(s) copied\r\n");
    // /d: only the files newer than those at the destination.
    host.clear_output();
    run(&mut host, "xcopy C:\\src C:\\dst /i /q /h /d");
    assert_eq!(host.out(), "0 File(s) copied\r\n");
    host.nodes.get_mut("c:\\src\\a.txt").unwrap().modified.year = 2027;
    host.clear_output();
    run(&mut host, "xcopy C:\\src C:\\dst /i /q /h /d /y");
    assert_eq!(host.out(), "1 File(s) copied\r\n");
}

#[test]
fn xcopy_m_copies_the_changed_files_and_clears_the_archive_bit() {
    use super::attr;
    let mut host = xcopy_tree();
    host.nodes.get_mut("c:\\src\\b.log").unwrap().attributes = 0;
    run(&mut host, "xcopy C:\\src C:\\dst /i /q /m");
    assert_eq!(host.out(), "1 File(s) copied\r\n");
    assert_eq!(attributes(&host, "C:\\src\\a.txt") & attr::ARCHIVE, 0);
    host.clear_output();
    run(&mut host, "xcopy C:\\src C:\\dst /i /q /m");
    assert_eq!(host.out(), "0 File(s) copied\r\n");
}

fn numbered(count: usize) -> String {
    (1..=count).map(|i| format!("l{i:02}\r\n")).collect()
}

#[test]
fn more_pauses_a_full_screen_on_the_console() {
    let mut host = MemoryHost::new();
    host.file("C:\\f.txt", &numbered(30));
    host.type_input("\r\n");
    run(&mut host, "more C:\\f.txt");
    let prompt = "-- More (80%) --";
    let expected = format!("{}{prompt}\r{}\r{}", numbered(24), " ".repeat(prompt.len()), &numbered(30)[24 * 5..]);
    assert_eq!(host.out(), expected);
    // `q` quits.
    host.clear_output();
    host.type_input("q\r\n");
    run(&mut host, "more C:\\f.txt");
    assert_eq!(host.out(), format!("{}{prompt}\r{}\r", numbered(24), " ".repeat(prompt.len())));
}

#[test]
fn more_does_not_pause_into_a_file_or_a_pipe() {
    let mut host = MemoryHost::new();
    host.file("C:\\f.txt", &numbered(30));
    run(&mut host, "more C:\\f.txt > C:\\out.txt");
    assert_eq!(host.read_file("C:\\out.txt").unwrap(), numbered(30));
    run(&mut host, "more C:\\f.txt | find /c \"l\"");
    assert_eq!(host.out(), "30\r\n");
}

#[test]
fn more_skips_lines_and_squeezes_blank_ones() {
    let mut host = MemoryHost::new();
    host.file("C:\\f.txt", "a\r\n\r\n\r\n\r\nb\r\nc\r\n");
    run(&mut host, "more /s C:\\f.txt");
    assert_eq!(host.out(), "a\r\n\r\nb\r\nc\r\n");
    host.clear_output();
    run(&mut host, "more +2 C:\\f.txt");
    assert_eq!(host.out(), "\r\n\r\n\r\nb\r\nc\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "more C:\\nope.txt"), 1);
    assert_eq!(host.err(), "Cannot access file C:\\nope.txt\r\n");
}

#[test]
fn copy_con_writes_the_typed_lines_up_to_ctrl_z() {
    let mut host = MemoryHost::new();
    host.type_input("hello\r\nworld\r\n\x1a\r\n");
    assert_eq!(run(&mut host, "copy con C:\\out.txt"), 0);
    assert_eq!(host.out(), "        1 file(s) copied.\r\n");
    assert_eq!(host.read_file("C:\\out.txt").unwrap(), "hello\r\nworld\r\n");
    // Ctrl+Z ends a line too: what comes before it is kept.
    host.clear_output();
    host.type_input("abc\x1a\r\nignored\r\n");
    run(&mut host, "COPY CON C:\\two.txt");
    assert_eq!(host.read_file("C:\\two.txt").unwrap(), "abc\r\n");
}

#[test]
fn copy_con_without_a_destination_is_a_syntax_error() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "copy con"), 1);
    assert_eq!(host.err(), "The syntax of the command is incorrect.\r\n");
}

#[test]
fn copy_con_asks_before_replacing_a_file() {
    let mut host = MemoryHost::new();
    host.file("C:\\out.txt", "OLD");
    host.type_input("n\r\n");
    assert_eq!(run(&mut host, "copy con C:\\out.txt"), 1);
    assert_eq!(host.read_file("C:\\out.txt").unwrap(), "OLD");
    assert!(host.out().starts_with("Overwrite C:\\out.txt? (Yes/No/All): "));
}

#[test]
fn copy_to_con_shows_the_file() {
    let mut host = MemoryHost::new();
    host.file("C:\\a.txt", "text\r\n");
    run(&mut host, "copy C:\\a.txt con");
    assert_eq!(host.out(), "text\r\n        1 file(s) copied.\r\n");
}

fn delayed(lines: &str) -> String {
    batch_out(&format!("@echo off\nsetlocal enabledelayedexpansion\n{lines}"))
}

#[test]
fn delayed_expansion_substrings_and_replacements() {
    assert_eq!(delayed("set s=hello world\necho !s:~1,3! !s:~-5! !s:~0,-6! !s:o=0! !s:*o=!"), "ell world hello hell0 w0rld  world\r\n");
    assert_eq!(delayed("set a=1\nset b=2\necho !a!!b! !a!-!b!"), "12 1-2\r\n");
}

#[test]
fn delayed_expansion_of_undefined_variables_and_lone_marks() {
    // A variable that is not set expands to nothing in a batch file; a
    // single `!` is dropped.
    assert_eq!(delayed("echo [!nosuch!]"), "[]\r\n");
    assert_eq!(delayed("echo wow!"), "wow\r\n");
    assert_eq!(delayed("echo [!!]"), "[]\r\n");
    assert_eq!(delayed("set x=1\necho !x"), "x\r\n");
}

#[test]
fn delayed_expansion_caret_escapes_the_mark() {
    // An unquoted `!` needs two carets: the first pass takes one, the
    // delayed expansion the other. With one, the `!` is a lone mark.
    assert_eq!(delayed("echo a^^!b"), "a!b\r\n");
    assert_eq!(delayed("echo a^!b"), "ab\r\n");
    assert_eq!(delayed("set v=1\necho ^^!v^^!"), "!v!\r\n");
    assert_eq!(delayed("set v=1\necho ^^^^!v!"), "^1\r\n");
}

#[test]
fn delayed_expansion_follows_assignments_inside_blocks() {
    let text = "set n=0\nfor %%i in (a b c) do (\n  set /a n+=1\n  echo %%i !n! %n%\n)\nif !n!==3 (set r=ok) else (set r=bad)\necho !r!";
    assert_eq!(delayed(text), "a 1 0\r\nb 2 0\r\nc 3 0\r\nok\r\n");
}

#[test]
fn delayed_expansion_with_percents_and_exclamations_together() {
    assert_eq!(delayed("set v=x\nset w=!v!!v!\necho %w% !w!"), "xx xx\r\n");
    assert_eq!(delayed("set \"p=50%%\"\necho !p!"), "50%\r\n");
    assert_eq!(delayed("set t=a!b\necho !t!"), "ab\r\n");
}

#[test]
fn delayed_expansion_is_off_by_default_and_after_endlocal() {
    assert_eq!(batch_out("@echo off\nset v=1\necho !v!"), "!v!\r\n");
    assert_eq!(batch_out("@echo off\nsetlocal enabledelayedexpansion\nendlocal\nset v=1\necho !v!"), "!v!\r\n");
    assert_eq!(batch_out("@echo off\nsetlocal enabledelayedexpansion\nsetlocal disabledelayedexpansion\nset v=1\necho !v!"), "!v!\r\n");
}

#[test]
fn batch_name_modifiers_in_every_form() {
    let mut host = MemoryHost::new();
    host.file("C:\\bat\\sub dir\\tool.cmd", "@echo off\r\necho %~dp0^|%~nx0^|%~f0^|%~d0^|%~p0^|%~n0^|%~x0\r\n");
    run(&mut host, "\"C:\\bat\\sub dir\\tool.cmd\"");
    assert_eq!(
        host.out(),
        "C:\\bat\\sub dir\\|tool.cmd|C:\\bat\\sub dir\\tool.cmd|C:|\\bat\\sub dir\\|tool|.cmd\r\n"
    );
}

#[test]
fn batch_name_modifiers_in_a_called_label() {
    // In a `call :label`, %0 is the label but `%~dp0`, `%~f0`, `%~nx0` still
    // name the batch file.
    let text = "@echo off\ncall :sub arg\\one.txt\ngoto :eof\n:sub\necho %0 %~0 %~dp0 %~nx0 %~f0 %~n1%~x1 %~dp1\n";
    let mut host = MemoryHost::new();
    host.file("C:\\bat\\x.bat", &text.replace('\n', "\r\n"));
    run(&mut host, "cd /d C:\\bat & x.bat");
    assert_eq!(host.out(), ":sub :sub C:\\bat\\ x.bat C:\\bat\\x.bat one.txt C:\\bat\\arg\\\r\n");
}

#[test]
fn argument_modifiers_in_combination() {
    let mut host = MemoryHost::new();
    host.file("C:\\data\\Report.TXT", "12345");
    let text = "@echo off\necho %~z1^|%~a1^|%~dpnx1^|%~snx1^|%~$PATH:2^|%~1^|%~nx1";
    host.file("C:\\Windows\\tool.exe", "");
    batch(&mut host, text, "\"C:\\data\\Report.TXT\" tool.exe");
    assert_eq!(
        host.out(),
        "5|--a------|C:\\data\\Report.TXT|Report.TXT|C:\\Windows\\tool.exe|C:\\data\\Report.TXT|Report.TXT\r\n"
    );
}

#[test]
fn pushd_to_a_unc_path_maps_a_drive_until_popd() {
    let mut host = MemoryHost::new();
    host.share_file("\\\\srv\\data", "inside\\f.txt", "");
    run(&mut host, "pushd \\\\srv\\data\\inside & cd & dir /b & popd & cd");
    assert_eq!(host.out(), "Z:\\inside\r\nf.txt\r\nC:\\\r\n");
    assert!(!host.exists("Z:\\"), "the mapped drive is gone after popd");
}

#[test]
fn cd_refuses_a_unc_path() {
    // Windows' text (#479: measured); the current directory stays.
    let mut host = MemoryHost::new();
    host.share("\\\\srv\\data");
    assert_eq!(run(&mut host, "cd /d \\\\srv\\data"), 1);
    assert_eq!(host.err(), "'\\\\srv\\data'\r\nCMD does not support UNC paths as current directories.\r\n");
}

#[test]
fn net_use_maps_lists_and_deletes_drives() {
    let mut host = MemoryHost::new();
    host.share_file("\\\\srv\\data", "f.txt", "x");
    assert_eq!(run(&mut host, "net use"), 0);
    assert_eq!(host.out(), "New connections will be remembered.\r\n\r\nThere are no entries in the list.\r\n\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "net use * \\\\srv\\data & type Z:\\f.txt"), 0);
    assert_eq!(host.out(), "Drive Z: is now connected to \\\\srv\\data.\r\n\r\nThe command completed successfully.\r\n\r\nx");
    host.clear_output();
    assert_eq!(run(&mut host, "net use Z: /delete"), 0);
    assert_eq!(host.out(), "Z: was deleted successfully.\r\n\r\n");
    assert_eq!(run(&mut host, "net use Z: /delete"), 2);
    assert_eq!(host.err(), "The network connection could not be found.\r\n\r\nMore help is available by typing NET HELPMSG 2250.\r\n\r\n");
    host.clear_output();
    assert_eq!(run(&mut host, "net use Y: \\\\srv\\nosuch"), 2);
    assert_eq!(host.err(), "System error 67 has occurred.\r\n\r\nThe network name cannot be found.\r\n\r\n");
}

#[test]
fn pushd_to_a_missing_unc_path_fails() {
    let mut host = MemoryHost::new();
    assert_eq!(run(&mut host, "pushd \\\\nowhere\\share"), 1);
    assert_eq!(host.err(), "The network name cannot be found.\r\n");
    host.clear_output();
    run(&mut host, "pushd & cd");
    assert_eq!(host.out(), "C:\\\r\n");
}

#[test]
fn short_name_modifier_uses_8_3_names() {
    let mut host = MemoryHost::new();
    host.file("C:\\Program Files\\Long File Name.txt", "");
    batch(&mut host, "@echo off\necho %~s1^|%~snx1^|%~dps1", "\"C:\\Program Files\\Long File Name.txt\"");
    assert_eq!(host.out(), "C:\\PROGRA~1\\LONGFI~1.TXT|LONGFI~1.TXT|C:\\PROGRA~1\\\r\n");
}

#[test]
fn ctrl_c_in_a_batch_file_asks_to_terminate_it() {
    // Y ends the batch job.
    let mut host = MemoryHost::new();
    host.interrupts = 1;
    host.type_input("y\r\n");
    batch(&mut host, "@echo off\necho a\necho b\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? ");
    // N goes on with it.
    let mut host = MemoryHost::new();
    host.interrupts = 1;
    host.type_input("n\r\n");
    batch(&mut host, "@echo off\necho a\necho b\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? a\r\nb\r\n");
}

#[test]
fn terminate_batch_job_asks_until_y_or_n() {
    let mut host = MemoryHost::new();
    host.interrupts = 1;
    host.type_input("x\r\nN\r\n");
    batch(&mut host, "@echo off\necho a\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? Terminate batch job (Y/N)? a\r\n");
    // The end of the input is a yes.
    let mut host = MemoryHost::new();
    host.interrupts = 1;
    batch(&mut host, "@echo off\necho a\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? ");
}

#[test]
fn ctrl_c_in_a_for_loop_of_a_batch_file_asks_too() {
    // Ctrl+C during the first `pause`; N goes on with the loop.
    let lines = "@echo off\nfor %%i in (a b c) do (echo %%i& pause >nul)\necho done\n";
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("n\r\n\r\n\r\n");
    batch(&mut host, lines, "");
    assert_eq!(host.out(), "a\r\n^CTerminate batch job (Y/N)? b\r\nc\r\ndone\r\n");
    // Y ends the loop and the batch file.
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, lines, "");
    assert_eq!(host.out(), "a\r\n^CTerminate batch job (Y/N)? ");
}

#[test]
fn ctrl_c_at_the_prompt_stops_a_for_loop() {
    let mut host = MemoryHost::new();
    host.interrupts = 1;
    run(&mut host, "for %i in (a b c) do @echo %i");
    assert_eq!(host.out(), "");
}

#[test]
fn terminating_a_called_batch_file_ends_its_callers_too() {
    let mut host = MemoryHost::new();
    host.file("C:\\inner.bat", "@echo off\r\npause >nul\r\necho inner\r\n");
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@echo off\ncall C:\\inner.bat\necho outer\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? ");
    // A called label too.
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@echo off\ncall :sub\necho outer\ngoto :eof\n:sub\npause >nul\necho sub\n", "");
    assert_eq!(host.out(), "^CTerminate batch job (Y/N)? ");
}

#[test]
fn ctrl_c_ends_timeout_and_the_batch_file_asks() {
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("n\r\n");
    batch(&mut host, "@echo off\ntimeout /t 5\necho level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "\r\nWaiting for 5 seconds, press a key to continue ...^CTerminate batch job (Y/N)? level -1073741510\r\n");
    // /nobreak: only Ctrl+C ends it.
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@echo off\ntimeout /t 5 /nobreak\necho after\n", "");
    assert_eq!(host.out(), "\r\nWaiting for 5 seconds, press CTRL+C to quit ...^CTerminate batch job (Y/N)? ");
    // -1 waits for the Ctrl+C.
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@echo off\ntimeout /t -1 /nobreak\necho after\n", "");
    assert_eq!(host.out(), "\r\nWaiting indefinitely, press CTRL+C to quit ...^CTerminate batch job (Y/N)? ");
}

#[test]
fn timeout_keeps_the_width_of_its_count() {
    let mut host = MemoryHost::new();
    run(&mut host, "timeout /t 10 /nobreak");
    let text = host.out();
    assert!(text.starts_with("\r\nWaiting for 10 seconds, press CTRL+C to quit ...\rWaiting for  9 seconds,"), "{text}");
    assert!(text.ends_with("\rWaiting for  0 seconds, press CTRL+C to quit ...\r\n"), "{text}");
}

#[test]
fn ctrl_c_in_choice_gives_errorlevel_0() {
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@choice\n@echo level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "[Y,N]?\r\n^CTerminate batch job (Y/N)? ");
    let mut host = MemoryHost::new();
    host.ctrl_c_in_wait = true;
    host.type_input("n\r\n");
    batch(&mut host, "@choice /t 5 /d y\n@echo level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "[Y,N]?\r\n^CTerminate batch job (Y/N)? level 0\r\n");
}

#[test]
fn dir_d_lists_wide_down_the_columns() {
    let mut host = MemoryHost::new();
    host.window = (30, 25);
    for name in ["a1.txt", "a2.txt", "a3.txt", "a4.txt", "a5.txt"] {
        host.file(&format!("C:\\d\\{name}"), "");
    }
    // 8 characters a column: 3 columns in 30, 2 rows.
    run(&mut host, "dir /d C:\\d\\*.txt");
    let text = host.out();
    assert!(text.contains("\r\n\r\na1.txt  a3.txt  a5.txt\r\na2.txt  a4.txt\r\n"), "{text}");
    host.clear_output();
    run(&mut host, "dir /w C:\\d\\*.txt");
    let text = host.out();
    assert!(text.contains("\r\n\r\na1.txt  a2.txt  a3.txt\r\na4.txt  a5.txt\r\n"), "{text}");
    // /n is the long format there is anyway.
    host.clear_output();
    run(&mut host, "dir /n C:\\d\\*.txt");
    assert!(host.out().contains(&format!("11/30/2026  10:15 AM {:>17} a1.txt\r\n", "0")), "{}", host.out());
}

#[test]
fn xcopy_exclude_leaves_out_paths_containing_a_string() {
    let mut host = xcopy_tree();
    host.file("C:\\ex1.txt", "\\sub\\\r\n");
    host.file("C:\\ex2.txt", ".LOG\r\n");
    run(&mut host, "xcopy C:\\src C:\\dst /i /s /exclude:C:\\ex1.txt+C:\\ex2.txt");
    assert_eq!(host.out(), "C:\\src\\a.txt\r\n1 File(s) copied\r\n");
    assert!(!host.exists("C:\\dst\\sub") && !host.exists("C:\\dst\\b.log"));
    // A list that cannot be read stops it.
    host.clear_output();
    assert_eq!(run(&mut host, "xcopy C:\\src C:\\dst /i /exclude:nolist.txt"), 4);
    assert_eq!(host.err(), "Can't read file: nolist.txt\r\n");
    assert_eq!(host.out(), "0 File(s) copied\r\n");
}

#[test]
fn xcopy_u_updates_only_files_already_there() {
    let mut host = xcopy_tree();
    host.file("C:\\dst\\b.log", "OLD");
    run(&mut host, "xcopy C:\\src C:\\dst /u /y");
    assert_eq!(host.out(), "C:\\src\\b.log\r\n1 File(s) copied\r\n");
    assert_eq!(host.read_file("C:\\dst\\b.log").unwrap(), "B");
    assert!(!host.exists("C:\\dst\\a.txt"));
}

#[test]
fn xcopy_p_asks_for_each_file_and_w_waits_first() {
    let mut host = xcopy_tree();
    host.type_input("x\r\nn\r\ny\r\n");
    run(&mut host, "xcopy C:\\src C:\\dst /i /p");
    assert_eq!(host.out(), "C:\\src\\a.txt (Y/N)? N\r\nC:\\src\\b.log (Y/N)? Y\r\n1 File(s) copied\r\n");
    assert!(!host.exists("C:\\dst\\a.txt") && host.exists("C:\\dst\\b.log"));
    let mut host = xcopy_tree();
    host.type_input("\r\n");
    run(&mut host, "xcopy C:\\src\\a.txt C:\\dst\\ /w /z");
    assert_eq!(host.out(), "Press any key to begin copying file(s)\r\nC:\\src\\a.txt\r\n1 File(s) copied\r\n");
}

#[test]
fn ctrl_c_ends_xcopy_with_errorlevel_2() {
    let mut host = xcopy_tree();
    host.ctrl_c_in_wait = true;
    host.type_input("y\r\n");
    batch(&mut host, "@xcopy C:\\src C:\\dst /i /p\n@echo level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "C:\\src\\a.txt (Y/N)? \r\n^CTerminate batch job (Y/N)? ");
    assert!(!host.exists("C:\\dst\\a.txt"));
    let mut host = xcopy_tree();
    host.ctrl_c_in_wait = true;
    host.type_input("n\r\n");
    batch(&mut host, "@xcopy C:\\src C:\\dst /i /p\n@echo level %ERRORLEVEL%\n", "");
    assert_eq!(host.out(), "C:\\src\\a.txt (Y/N)? \r\n^CTerminate batch job (Y/N)? level 2\r\n");
}
