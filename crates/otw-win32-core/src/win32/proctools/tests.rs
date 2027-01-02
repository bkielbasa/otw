//! The filters and the layouts of TASKLIST.EXE, pinned to what Windows
//! printed (#3053; `scripts/windows-oracle/proctools3053.c`, kept as
//! testdata/proctools3053-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::api;
use super::filter::{self, Column, Op, Row};
use super::tasklist::{self, Format, Options};
use crate::win32::kobj::{self, Object};
use crate::win32::nt6::testing::Sparse;
use crate::win32::procs::{self, Info, Module, Window};
use crate::win32::security::{Sid, Token};
use crate::win32::ApiContext;

/// The arguments of a command line, its program's name taken off.
fn words(line: &str) -> Vec<String> {
    let mut words = crate::win32::services::sc::words(line);
    words.remove(0);
    words
}

fn row(image: &str, pid: u32, session: u32, mem_kb: u64) -> Row {
    Row {
        image: image.into(),
        pid,
        session,
        mem_kb,
        status: "running",
        user: "runnervm8z2it\\runneradmin".into(),
        cpu_secs: 0,
        title: String::new(),
        modules: Vec::new(),
        services: Vec::new(),
    }
}

#[test]
fn a_filter_is_name_operator_and_value_in_any_case() {
    let f = filter::parse("imagename EQ tkchild.exe").expect("a filter");
    assert_eq!((f.column, f.op, f.value.as_str()), (Column::ImageName, Op::Eq, "tkchild.exe"));
    assert_eq!(filter::parse("IMAGENAME").map(|f| f.column), None, "a name needs an operator and a value");
    assert_eq!(filter::parse("WINDOWTITLE ne Untitled - Notepad").map(|f| f.value), Some("Untitled - Notepad".to_string()), "a value keeps its spaces");
}

#[test]
fn filters_windows_refuses_are_refused() {
    for bad in ["PID eq abc", "BOGUS eq x", "STATUS eq bogus", "IMAGENAME gt x", "IMAGENAME eq tkchi*.exe", "WINDOWTITLE eq *Notepad", "WINDOWTITLE eq *", "WINDOWTITLE eq *Notepad*", "MEMUSAGE eq 1.5", "CPUTIME eq 1:60:00"] {
        assert_eq!(filter::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_trailing_star_is_a_wildcard_after_some_text() {
    assert!(filter::parse("IMAGENAME eq tkc*").is_some());
    assert!(filter::parse("WINDOWTITLE eq TKPROBE-*").is_some());
    assert!(filter::wild_equal("tkc*", "tkchild.exe"));
    assert!(filter::wild_equal("tkc*", "TKCHILD.EXE"), "case does not count");
    assert!(!filter::wild_equal("tkc*", "dwm.exe"));
    assert!(!filter::wild_equal("tkchild", "tkchild.exe"), "the extension is part of the name");
    assert!(filter::wild_equal("tkprobe-win-a", "TKPROBE-WIN-A"), "window titles compare without case (measured)");
}

#[test]
fn numbers_compare_with_all_six_operators() {
    let r = row("a.exe", 3272, 2, 7784);
    let m = |text: &str| filter::all_match(&[filter::parse(text).unwrap()], &r);
    assert!(m("PID eq 3272") && !m("PID ne 3272"));
    assert!(m("PID gt 3271") && !m("PID gt 3272") && m("PID ge 3272") && m("PID le 3272") && m("PID lt 3273"));
    assert!(m("SESSION eq 2") && !m("SESSION eq 0"), "SESSION 0 is Services (measured)");
    assert!(m("MEMUSAGE gt 1") && !m("MEMUSAGE gt 100000000"));
}

#[test]
fn text_filters_and_several_filters_all_have_to_hold() {
    let mut r = row("tkchild.exe", 3272, 2, 7784);
    r.title = "TKPROBE-WIN-A".into();
    r.status = "not responding";
    r.modules = vec!["KERNEL32.DLL".into()];
    let m = |text: &str| filter::all_match(&[filter::parse(text).unwrap()], &r);
    assert!(m("WINDOWTITLE eq TKPROBE-WIN-A") && m("WINDOWTITLE eq tkprobe-*") && !m("WINDOWTITLE ne TKPROBE-WIN-A"));
    assert!(m("STATUS eq not responding") && m("STATUS ne running") && !m("STATUS eq running"));
    assert!(m("USERNAME ne nobody") && m("MODULES eq kernel32.dll") && !m("MODULES ne kernel32.dll"));
    let both = [filter::parse("IMAGENAME eq tkchild.exe").unwrap(), filter::parse("STATUS eq running").unwrap()];
    assert!(!filter::all_match(&both, &r), "the status is not running");
}

#[test]
fn the_clock_and_thousands_are_as_shown() {
    assert_eq!(tasklist::thousands(7784), "7,784");
    assert_eq!(tasklist::thousands(168), "168");
    assert_eq!(tasklist::thousands(1234567), "1,234,567");
    assert_eq!(tasklist::clock(0), "0:00:00");
    assert_eq!(tasklist::clock(3725), "1:02:05");
    assert_eq!(filter::cpu_seconds("00:00:00"), Some(0));
}

#[test]
fn no_process_matching_is_the_info_line_alone() {
    assert_eq!(tasklist::run(&Options::default(), &[], 0), format!("{}\r\n", tasklist::NONE_MATCH));
    assert_eq!(tasklist::NONE_MATCH, "INFO: No tasks are running which match the specified criteria.");
}

/// The table of one process as Windows printed it (session 2, the probe's
/// values): the blank line, the header, the separator and the row.
#[test]
fn the_table_is_the_measured_one() {
    let table = "\r\nImage Name                     PID Session Name        Session#    Mem Usage\r\n========================= ======== ================ =========== ============\r\ntkchild.exe                   3272 Console                    2      7,784 K\r\n";
    let rows = vec![row("tkchild.exe", 3272, 2, 7784)];
    assert_eq!(tasklist::render(&rows, &Options::default()), table);
    let no_header = "\r\ntkchild.exe                   3272 Console                    2      7,784 K\r\n";
    assert_eq!(tasklist::render(&rows, &Options { header: false, ..Options::default() }), no_header);
}

#[test]
fn the_list_and_csv_are_the_measured_ones() {
    let rows = vec![row("tkchild.exe", 3272, 2, 7784), row("tkchild.exe", 7880, 2, 7208)];
    let list = "\r\nImage Name:   tkchild.exe\r\nPID:          3272\r\nSession Name: Console\r\nSession#:     2\r\nMem Usage:    7,784 K\r\n\r\nImage Name:   tkchild.exe\r\nPID:          7880\r\nSession Name: Console\r\nSession#:     2\r\nMem Usage:    7,208 K\r\n";
    assert_eq!(tasklist::render(&rows, &Options { format: Format::List, ..Options::default() }), list);
    let csv = "\"Image Name\",\"PID\",\"Session Name\",\"Session#\",\"Mem Usage\"\r\n\"tkchild.exe\",\"3272\",\"Console\",\"2\",\"7,784 K\"\r\n\"tkchild.exe\",\"7880\",\"Console\",\"2\",\"7,208 K\"\r\n";
    assert_eq!(tasklist::render(&rows, &Options { format: Format::Csv, ..Options::default() }), csv);
}

#[test]
fn the_verbose_columns_have_their_measured_widths() {
    let mut r = row("tkchild.exe", 3272, 2, 7784);
    r.status = "running";
    r.title = "TKPROBE-WIN-A".into();
    let got = tasklist::render(&[r], &Options { verbose: true, ..Options::default() });
    let lines: Vec<&str> = got.split("\r\n").collect();
    // The header, then the separator row: widths 25, 8, 16, 11, 12, 15, 50,
    // 12 and 72, a space between.
    assert_eq!(lines[2], "========================= ======== ================ =========== ============ =============== ================================================== ============ ========================================================================");
    assert_eq!(lines[2].len(), 25 + 8 + 16 + 11 + 12 + 15 + 50 + 12 + 72 + 8);
    assert_eq!(lines[3], format!("{:<25} {:>8} {:<16} {:>11} {:>12} {:<15} {:<50} {:>12} {:<72}", "tkchild.exe", 3272, "Console", 2, "7,784 K", "Running", "runnervm8z2it\\runneradmin", "0:00:00", "TKPROBE-WIN-A"));
}

#[test]
fn a_module_list_wraps_at_44_with_35_columns_of_indent() {
    let names: Vec<String> = ["ntdll.dll", "KERNEL32.DLL", "KERNELBASE.dll", "apphelp.dll", "USER32.dll", "win32u.dll", "GDI32.dll", "gdi32full.dll", "msvcp_win.dll", "ucrtbase.dll", "ADVAPI32.dll", "msvcrt.dll", "sechost.dll", "RPCRT4.dll", "IMM32.DLL", "uxtheme.dll", "combase.dll", "MSCTF.dll"].map(String::from).to_vec();
    assert_eq!(
        tasklist::wrap_modules(&names, 44),
        ["ntdll.dll, KERNEL32.DLL, KERNELBASE.dll,", "apphelp.dll, USER32.dll, win32u.dll,", "GDI32.dll, gdi32full.dll, msvcp_win.dll,", "ucrtbase.dll, ADVAPI32.dll, msvcrt.dll,", "sechost.dll, RPCRT4.dll, IMM32.DLL,", "uxtheme.dll, combase.dll, MSCTF.dll"]
    );
    let names: Vec<String> = ["ntdll.dll", "KERNEL32.DLL", "KERNELBASE.dll", "USER32.dll", "win32u.dll", "GDI32.dll", "gdi32full.dll", "msvcp_win.dll", "ucrtbase.dll", "ADVAPI32.dll", "msvcrt.dll", "sechost.dll", "RPCRT4.dll", "IMM32.DLL", "uxtheme.dll", "combase.dll", "MSCTF.dll"].map(String::from).to_vec();
    assert_eq!(
        tasklist::wrap_modules(&names, 44),
        ["ntdll.dll, KERNEL32.DLL, KERNELBASE.dll,", "USER32.dll, win32u.dll, GDI32.dll,", "gdi32full.dll, msvcp_win.dll, ucrtbase.dll,", "ADVAPI32.dll, msvcrt.dll, sechost.dll,", "RPCRT4.dll, IMM32.DLL, uxtheme.dll,", "combase.dll, MSCTF.dll"]
    );
}

fn process(pid: u32, name: &str, modules: &[&str]) -> Info {
    let modules = modules.iter().map(|&name| Module { name: name.into(), path: name.into(), base: 0, size: 0 }).collect();
    Info { pid, path: format!("C:\\{name}"), token: Token::user("ann", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\ann", false), modules, ..Info::default() }
}

#[test]
fn a_module_filter_keeps_the_processes_that_have_it_and_shows_only_it() {
    let infos = [process(1001, "a.exe", &["ntdll.dll", "KERNEL32.DLL"]), process(1002, "b.exe", &["ntdll.dll"])];
    let opts = Options { modules: true, module: Some("kernel32.dll".into()), ..Options::default() };
    let got = tasklist::run(&opts, &infos, 0);
    assert!(got.contains("a.exe") && got.contains("KERNEL32.DLL") && !got.contains("ntdll.dll"));
    assert!(!got.contains("b.exe"));
}

/// tasklist tells no more of a process than its caller could find out:
/// no modules of one it may not open, no windows of one its sandbox keeps
/// it from.
#[test]
fn what_the_caller_may_not_see_is_left_out() {
    let window = Window { hwnd: 1, thread: 1, title: "Secret".into(), visible: true };
    let whole = Info { windows: vec![window], ..process(1001, "a.exe", &["ntdll.dll"]) };
    let bob = Token::user("bob", Sid::new(5, &[21, 1, 2, 3, 1002]), false, "C:\\Users\\bob", false);
    let seen = |actor: &Token, reaches: bool| {
        let mut info = whole.clone();
        api::seen_by(actor, reaches, &mut info);
        (info.modules.len(), info.windows.len())
    };
    assert_eq!(seen(&whole.token, true), (1, 1), "its own");
    assert_eq!(seen(&bob, true), (0, 1), "another user's");
    assert_eq!(seen(&whole.token, false), (1, 0), "outside its sandbox");
}

/// The widths the kept output has are the separator rows'.
#[test]
fn the_separator_rows_have_the_measured_widths() {
    let kept = include_str!("testdata/proctools3053-windows.txt");
    for (name, options) in [
        ("tasklist.table.widths ", Options::default()),
        ("tasklist.verbose.widths ", Options { verbose: true, ..Options::default() }),
        ("tasklist.services.widths ", Options { services: true, ..Options::default() }),
    ] {
        let widths: Vec<usize> = kept.lines().find_map(|line| line.strip_prefix(name)).unwrap().split(' ').map(|n| n.trim().parse().unwrap()).collect();
        let table = tasklist::render(&[row("a.exe", 1, 1, 1)], &options);
        let separator: Vec<usize> = table.split("\r\n").nth(2).unwrap().split(' ').map(str::len).collect();
        assert_eq!(separator, widths, "{name}");
    }
}

/// A name that is not ASCII matches in any case too.
#[test]
fn a_title_in_another_script_matches_in_any_case() {
    assert!(filter::wild_equal("ŻÓŁW*", "żółw - Notepad"));
    assert!(!filter::wild_equal("ż", "z"));
}

/// The entries, run as a program's: a line of the standard error, one of
/// the standard output, the exit code.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
    out: (u64, u32),
    err: (u64, u32),
}

/// A process whose standard output and error are pipes with room for
/// `size` unread bytes.
fn program(line: &str, size: u32) -> Program {
    let (ctx, memory) = crate::win32::nt6::testing::x86();
    let pid = kobj::with(|k| k.new_pid(0, false));
    let pipe = || {
        kobj::with(|k| {
            let pipe = k.new_pipe("");
            let p = k.pipes.get_mut(&pipe).unwrap();
            p.connected = true;
            p.sizes = [size; 2];
            // (The reader's end, kept by another process.)
            let reader = k.new_pid(0, false);
            k.create(reader, Object::PipeEnd { pipe, side: 0 }).unwrap();
            (pipe, k.create(pid, Object::PipeEnd { pipe, side: 1 }).unwrap())
        })
    };
    let (out, err) = (pipe(), pipe());
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.command_line = line.into();
        shared.std_handles = [0, out.1, err.1];
    }
    Program { ctx, memory, out, err }
}

/// What waits in a pipe, up to 64 KiB.
fn unread((pipe, _): (u64, u32)) -> String {
    String::from_utf8(crate::win32::ipc::runtime_write::pseudo_console_read((pipe, 0))).unwrap()
}

/// `cmd /c taskkill /im NAME 2>nul` shows nothing and still gets 128; a
/// list's `INFO:` line is no error, as `tasklist ... | find ":"` needs.
#[test]
fn errors_go_to_the_standard_error_and_the_rest_to_the_output() {
    let mut p = program("taskkill /f /im nosuch.exe", 4096);
    let outcome = api::dispatch(&p.ctx, &mut p.memory, api::TASKKILL, &[]).unwrap();
    assert_eq!(outcome.exit_code, Some(128));
    assert_eq!((unread(p.out).as_str(), unread(p.err).as_str()), ("", "ERROR: The process \"nosuch.exe\" not found.\r\n"));

    let mut p = program("\"C:\\WINDOWS\\SYSTEM\\tasklist.exe\" /fi \"IMAGENAME eq nosuch.exe\"", 4096);
    let outcome = api::dispatch(&p.ctx, &mut p.memory, api::TASKLIST, &[]).unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert_eq!((unread(p.out), unread(p.err).as_str()), (format!("{}\r\n", tasklist::NONE_MATCH), ""));

    let mut p = program("tasklist /bogus", 4096);
    let outcome = api::dispatch(&p.ctx, &mut p.memory, api::TASKLIST, &[]).unwrap();
    assert_eq!(outcome.exit_code, Some(1));
    assert!(unread(p.out).is_empty() && unread(p.err).starts_with("ERROR:"));
}

/// `/f` ends the process with exit code 1; without the right to end it,
/// it stays.
#[test]
fn taskkill_ends_a_process_only_with_the_callers_own_rights() {
    let mut p = program("", 4096);
    let mut victim = process(kobj::with(|k| k.new_pid(0, false)), "victim.exe", &[]);
    victim.token.elevated = true;
    let pid = victim.pid;
    procs::put(victim.clone());
    p.ctx.shared.borrow_mut().command_line = format!("taskkill /pid {pid} /f");
    let mut run = |token: Token| {
        p.ctx.shared.borrow_mut().token = token;
        api::dispatch(&p.ctx, &mut p.memory, api::TASKKILL, &[]).unwrap().exit_code
    };
    let unelevated = Token { elevated: false, ..victim.token.clone() };
    assert_eq!(run(unelevated), Some(1));
    assert_eq!(kobj::exit_code(pid), None, "it runs on");
    assert_eq!(run(victim.token.clone()), Some(0));
    assert_eq!(kobj::exit_code(pid), Some(1));
}

/// A list longer than the pipe holds (`tasklist /m | find ...`) goes
/// whole: the write waits for the reader.
#[test]
fn a_list_longer_than_the_pipe_holds_arrives_whole() {
    let mut p = program("tasklist /?", 100);
    let pipe = p.out.0;
    let reader = std::thread::spawn(move || {
        let mut got = String::new();
        for _ in 0..10_000 {
            let generation = kobj::generation();
            let more = unread((pipe, 0));
            if more.is_empty() {
                kobj::wait_change(generation, std::time::Duration::from_secs(1));
            }
            got.push_str(&more);
            if got.len() >= tasklist::USAGE.len() {
                break;
            }
        }
        got
    });
    let outcome = api::dispatch(&p.ctx, &mut p.memory, api::TASKLIST, &[]).unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert_eq!(reader.join().unwrap(), tasklist::USAGE);
}

/// The programs are there for CreateProcess in both system folders, console
/// programs that run these entries.
#[test]
fn both_are_built_in_console_programs() {
    for (file, entry) in [("tasklist.exe", api::TASKLIST), ("taskkill.exe", api::TASKKILL)] {
        for folder in ["SYSTEM", "SysWOW64"] {
            let path = format!("C:\\WINDOWS\\{folder}\\{file}");
            let program = crate::win32::spawn::builtin_program_for(path.as_bytes(), file.as_bytes(), b"C:\\", true).unwrap();
            let image = crate::kernel::pe::PeImage::parse(program).unwrap();
            assert_eq!((image.subsystem(), image.imports[0].names[0].as_str()), (3, Some(entry)), "{path}");
        }
    }
}

#[test]
fn options_are_read_and_wrong_ones_are_refused() {
    let ok = tasklist::parse(&words("tasklist.exe /fi \"IMAGENAME eq tkchild.exe\" /fo csv /nh")).unwrap();
    assert_eq!((ok.format, ok.header, ok.filters.len()), (Format::Csv, false, 1));
    assert!(tasklist::parse(&words("tasklist.exe /m kernel32.dll /v")).is_err(), "/m and /v are not together");
    let m = tasklist::parse(&words("tasklist.exe /m /fi \"PID eq 1\"")).unwrap();
    assert!(m.modules && m.module.is_none(), "/m with no name lists every module");
    assert!(tasklist::parse(&words("tasklist.exe /fo xml")).is_err());
    assert!(tasklist::parse(&words("tasklist.exe /bogus")).is_err());
    assert!(tasklist::parse(&words("tasklist.exe /fi")).is_err());
    assert!(tasklist::parse(&words("tasklist.exe /fi \"BOGUS eq x\"")).is_err());
    assert!(tasklist::parse(&words("tasklist.exe /?")).unwrap().help);
}

#[test]
fn tasklist_m_lists_another_processs_system_dlls_and_finds_kernel32() {
    use crate::kernel::image::Image;
    use crate::kernel::pe::{testing::pe, PeImage};
    use crate::win32::{entry_points, SharedState, SystemCalls as _, Win32Imports};
    use std::{cell::RefCell, rc::Rc};

    let pid = kobj::with(|k| k.new_pid(0, false));
    let shared = Rc::new(RefCell::new(SharedState::default()));
    shared.borrow_mut().pid = pid;
    let imports: &[(&str, &[&str])] = &[("KERNEL32.dll", &["Sleep"]), ("USER32.dll", &["GetDesktopWindow"])];
    let inputs = vec![
        ("prusa-slicer.exe".into(), PeImage::parse(pe(true, false, imports, &[])).unwrap()),
        ("MSVCP140.dll".into(), PeImage::parse(pe(true, true, &[], &["f"])).unwrap()),
    ];
    let image = Image::load(inputs, "C:\\PrusaSlicer\\prusa-slicer.exe", &Win32Imports, &entry_points()).unwrap();
    let target = ApiContext::for_image(&image, shared);
    target.shared.borrow_mut().program_path = b"C:\\PrusaSlicer\\prusa-slicer.exe".to_vec();
    for m in target.modules.borrow_mut().iter_mut().filter(|m| m.name == "MSVCP140.dll") {
        m.path = b"C:\\WINDOWS\\SYSTEM\\MSVCP140.dll".to_vec();
    }
    let mut mem = Sparse::new(8);
    assert_eq!(target.starting(&mut mem), None);

    let mut p = program("tasklist /fi \"IMAGENAME eq prusa-slicer.exe\" /m", 8192);
    p.ctx.shared.borrow_mut().token = target.shared.borrow().token.clone();
    assert_eq!(api::dispatch(&p.ctx, &mut p.memory, api::TASKLIST, &[]).unwrap().exit_code, Some(0));
    let all_mods = unread(p.out);
    for wanted in ["prusa-slicer.exe", "ntdll.dll", "KERNEL32.dll", "KERNELBASE.dll", "USER32.dll", "MSVCP140.dll"] {
        assert!(all_mods.contains(wanted), "missing {wanted} in:\n{all_mods}");
    }

    for query in ["tasklist /m kernel32.dll", "tasklist /m KERNEL32.DLL"] {
        let mut p = program(query, 8192);
        p.ctx.shared.borrow_mut().token = target.shared.borrow().token.clone();
        assert_eq!(api::dispatch(&p.ctx, &mut p.memory, api::TASKLIST, &[]).unwrap().exit_code, Some(0));
        let by_k32 = unread(p.out);
        assert!(by_k32.contains("prusa-slicer.exe") && by_k32.contains("KERNEL32.dll"), "{query}:\n{by_k32}");
        assert!(!by_k32.contains(tasklist::NONE_MATCH));
    }

    kobj::with(|k| k.end(pid, 0));
    procs::forget(pid);
}
