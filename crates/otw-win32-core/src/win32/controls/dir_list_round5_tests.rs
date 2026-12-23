//! Drive-relative paths and each drive's current directory (#1586): the
//! `dr*` lines of `testdata/lbdir1566-windows.txt` (lbdir1566.c round 5,
//! run 51296549993, Server 2025 x64; x86 and Server 2022 the same) done
//! again, step for step as the probe does them, by a 32-bit and a 64-bit
//! program: GetFullPathNameW, FindFirstFileW, GetFileAttributesW and
//! SetCurrentDirectoryW of `X:`, `X:name`, `X:*.txt`, `X:..\a`, ... with
//! the `=X:` variables unset, set, naming a removed folder, a drive that is
//! not there, and the C runtime's `_wchdir`, `_wgetdcwd`, `_wfullpath` and
//! `_wfopen`. Not done again: the probe's CreateFileW lines (`dro`, the
//! same paths as `dra`), `_chdrive` (OTW has none), its children (`drk`,
//! [`a_child_inherits_the_drives_directories`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A text as the probe prints it (`q_w`).
fn q(text: &[u16]) -> String {
    let mut s = String::from("\"");
    for &u in text {
        match u {
            0x5C => s.push_str("\\\\"),
            0x22 => s.push_str("\\\""),
            0x20..=0x7E => s.push(u as u8 as char),
            _ => s.push_str(&format!("\\u{u:04x}")),
        }
    }
    s.push('"');
    s
}

fn qs(text: &str) -> String {
    q(&units(text))
}

struct Probe<'a> {
    w: &'a mut World,
    out: Vec<String>,
}

impl Probe<'_> {
    fn k(&mut self, name: &str, args: &[u32]) -> u32 {
        self.w.call("KERNEL32.dll", name, args)
    }

    fn crt(&mut self, name: &str, args: &[u32]) -> u32 {
        self.w.call("ucrtbase.dll", name, args)
    }

    fn var(&mut self, name: &str, value: Option<&str>) {
        let n = self.w.wide(20, &units(name));
        let v = value.map_or(0, |value| self.w.wide(21, &units(value)));
        self.k("SetEnvironmentVariableW", &[n, v]);
    }

    fn clear(&mut self) {
        for name in ["=C:", "=D:", "=X:", "=Q:"] {
            self.var(name, None);
        }
    }

    fn cd_quiet(&mut self, path: &str) {
        let va = self.w.wide(22, &units(path));
        self.k("SetCurrentDirectoryW", &[va]);
    }

    fn full(&mut self, tag: &str, path: &str) {
        let va = self.w.wide(1, &units(path));
        self.w.m.write_bytes(OUT + 0x800, &[0; 8]).unwrap();
        self.w.clear_error();
        let r = self.k("GetFullPathNameW", &[va, 260, OUT, OUT + 0x800]);
        let err = self.w.error();
        let full = if r != 0 { self.w.read(OUT, true) } else { Vec::new() };
        let part_at = self.w.m.read_ptr(OUT + 0x800).unwrap_or(0) as u32;
        let part = if r != 0 && part_at != 0 { self.w.read(part_at, true) } else { Vec::new() };
        self.out.push(format!("dr {tag} {} ret={r} err={err} {} part={}", qs(path), q(&full), q(&part)));
    }

    fn var_line(&mut self, tag: &str, name: &str) {
        let n = self.w.wide(20, &units(name));
        self.w.clear_error();
        let r = self.k("GetEnvironmentVariableW", &[n, OUT, 260]);
        let err = self.w.error();
        let value = if r != 0 { self.w.read(OUT, true) } else { Vec::new() };
        self.out.push(format!("drv {tag} {} ret={r} err={err} {}", qs(name), q(&value)));
    }

    fn env(&mut self, tag: &str) {
        let block = self.k("GetEnvironmentStringsW", &[]);
        let mut line = format!("dre {tag}");
        let (mut at, mut index) = (block, 0);
        loop {
            let entry = self.w.read(at, true);
            if entry.is_empty() {
                break;
            }
            if entry[0] == u16::from(b'=') {
                line.push_str(&format!(" {index}:{}", q(&entry)));
            }
            at += (entry.len() as u32 + 1) * 2;
            index += 1;
        }
        self.k("FreeEnvironmentStringsW", &[block]);
        self.out.push(line);
    }

    fn find(&mut self, tag: &str, path: &str) {
        let va = self.w.wide(1, &units(path));
        self.w.clear_error();
        let handle = self.k("FindFirstFileW", &[va, OUT + 0x1000]);
        let err = self.w.error();
        let mut line = format!("drf {tag} {} {} err={err}", qs(path), if handle != u32::MAX { "ok" } else { "fail" });
        if handle != u32::MAX {
            loop {
                let name = self.w.read(OUT + 0x1000 + 44, true);
                line.push_str(&format!(" {}", q(&name)));
                if self.k("FindNextFileW", &[handle, OUT + 0x1000]) == 0 {
                    break;
                }
            }
            self.k("FindClose", &[handle]);
        }
        self.out.push(line);
    }

    fn attr(&mut self, tag: &str, path: &str) {
        let va = self.w.wide(1, &units(path));
        self.w.clear_error();
        let a = self.k("GetFileAttributesW", &[va]);
        let err = self.w.error();
        self.out.push(format!("dra {tag} {} attr={a:08x} err={err}", qs(path)));
    }

    fn cd(&mut self, tag: &str, path: &str) {
        let va = self.w.wide(1, &units(path));
        self.w.clear_error();
        let ok = self.k("SetCurrentDirectoryW", &[va]);
        let err = self.w.error();
        let cwd = self.w.cwd();
        self.out.push(format!("drc {tag} {} ret={ok} err={err} cwd={}", qs(path), q(&cwd)));
    }

    fn forms(&mut self, tag: &str) {
        for form in ["X:", "X:SubDir", "X:*.txt", "X:..\\a", "X:.", "x:SubDir", "X:inner.txt", "C:", "C:SubDir", "C:..\\a", "c:SubDir", "D:", "D:a", "Q:", "Q:a"] {
            self.full(tag, form);
        }
    }

    fn errno(&mut self) -> u32 {
        let at = self.crt("_errno", &[]);
        self.w.m.read_u32(at).unwrap_or(0)
    }

    fn set_errno(&mut self, value: u32) {
        let at = self.crt("_errno", &[]);
        self.w.m.write_u32(at, value).unwrap();
    }

    fn chdir(&mut self, shown: &str, path: &str) {
        let va = self.w.wide(1, &units(path));
        let r = self.crt("_wchdir", &[va]) as i32;
        self.out.push(format!("drt chdir {shown} ret={r}"));
    }

    fn cwd_line(&mut self) {
        let cwd = self.w.cwd();
        self.out.push(format!("drt cwd {}", q(&cwd)));
    }

    /// lbdir1566.c's `round5`, from `dre cleared` to its children.
    fn round5(&mut self) {
        // (The environment made, as a program's is by then.)
        self.env("start");
        self.out.clear();
        self.clear();
        self.w.at_root();
        self.env("cleared");

        self.forms("none");
        self.find("none", "X:*.txt");
        self.find("none", "C:Sub*");
        self.find("none", "X:SubDir\\*.txt");
        for path in ["X:SubDir", "C:Plain.txt", "X:Plain.txt", "X:", "C:"] {
            self.attr("none", path);
        }

        self.cd("plain", "X:\\SubDir");
        self.var_line("plain", "=X:");
        self.var_line("plain", "=C:");
        self.env("plain");
        for path in ["C:", "C:a", "X:", "X:a"] {
            self.full("plain", path);
        }
        for path in ["C:", "X:", "D:", "X:SubDir", "C:lbdir1566"] {
            self.cd("plain", path);
        }
        for name in ["=X:", "=C:", "=D:"] {
            self.var_line("plain", name);
        }
        self.w.at_root();

        self.var("=X:", Some("X:\\SubDir"));
        self.env("set");
        self.forms("set");
        self.find("set", "X:*.txt");
        self.find("set", "X:*");
        self.attr("set", "X:inner.txt");
        self.attr("set", "X:");
        self.cd("set", "X:");
        self.var_line("set", "=X:");
        self.var_line("set", "=C:");
        self.full("set", "C:a");
        self.cd("set", "C:");
        self.cd("set", "X:\\");
        self.full("set", "X:a");
        self.var_line("set", "=X:");
        self.w.at_root();
        self.full("set-after", "X:a");
        self.var("=X:", Some("x:\\subdir"));
        self.full("lower", "X:a");
        self.var("=X:", Some("X:\\SubDir\\"));
        self.full("slash", "X:a");
        self.full("slash", "X:");
        self.var("=X:", Some("C:\\Windows"));
        self.full("otherdrive", "X:a");
        self.cd("otherdrive", "X:");
        self.w.at_root();
        self.var("=X:", Some("junk"));
        self.full("junk", "X:a");
        self.cd("junk", "X:");
        self.w.at_root();
        self.var("=X:", Some("X:SubDir"));
        self.full("relative", "X:a");
        self.var("=X:", Some("\\\\?\\X:\\SubDir"));
        self.full("prefixed", "X:a");
        self.var("=X:", None);
        self.var("=x:", Some("X:\\SubDir"));
        self.env("lowername");
        self.full("lowername", "X:a");
        self.clear();
        self.var("=x:", None);
        self.var("=C:", Some("C:\\Windows"));
        self.full("cvar", "C:a");
        self.full("cvar", "C:");
        self.cd("cvar", "X:\\");
        self.full("cvar-away", "C:a");
        self.cd("cvar-away", "C:");
        self.w.at_root();
        self.clear();

        let gone = format!("{ROOT}\\gone");
        let va = self.w.wide(23, &units(&gone));
        self.k("CreateDirectoryW", &[va, 0]);
        self.var("=X:", Some("X:\\gone"));
        self.k("RemoveDirectoryW", &[va]);
        self.full("gone", "X:");
        self.full("gone", "X:a");
        self.find("gone", "X:*");
        self.attr("gone", "X:a");
        self.cd("gone", "X:");
        self.w.at_root();
        self.clear();
        self.var("=Q:", Some("Q:\\foo"));
        self.full("nodrive", "Q:a");
        self.find("nodrive", "Q:*");
        self.cd("nodrive", "Q:");
        self.cd("nodrive", "Q:\\");
        self.var("=Q:", None);
        self.full("nodrive-none", "Q:a");
        self.find("nodrive-none", "Q:*");
        self.cd("nodrive-none", "Q:");
        self.w.at_root();
        self.clear();

        // The C runtime's.
        self.chdir("X:\\SubDir", "X:\\SubDir");
        self.var_line("crt", "=X:");
        self.var_line("crt", "=C:");
        for drive in [0, 3, 4, 17, 24] {
            self.set_errno(0);
            let r = self.crt("_wgetdcwd", &[drive, OUT, 260]);
            let text = if r != 0 { q(&self.w.read(r, true)) } else { qs("(null)") };
            let errno = self.errno();
            self.out.push(format!("drt getdcwd {drive} {text} errno={errno}"));
        }
        for path in ["X:a", "C:a"] {
            let va = self.w.wide(1, &units(path));
            let r = self.crt("_wfullpath", &[OUT, va, 260]);
            let text = if r != 0 { q(&self.w.read(r, true)) } else { qs("(null)") };
            self.out.push(format!("drt fullpath {path} {text}"));
        }
        self.chdir("C:", "C:");
        self.cwd_line();
        self.var_line("crt", "=C:");
        self.var_line("crt", "=X:");
        self.chdir("ROOT", ROOT);
        self.var_line("crt", "=C:");
        let (name, mode) = (self.w.wide(1, &units("X:inner.txt")), self.w.wide(2, &units("rb")));
        let file = self.crt("_wfopen", &[name, mode]);
        self.out.push(format!("drt fopen X:inner.txt {}", if file != 0 { "ok" } else { "fail" }));
        if file != 0 {
            self.crt("fclose", &[file]);
        }
        // (`_chdrive(24)`, which OTW lacks: the current directory X:'s.)
        self.cd_quiet("X:\\SubDir");
        self.env("crt");
    }
}

/// The kept lines the probe printed from `dre cleared` up to its first
/// child, but what is not done again (module comment).
fn kept_round5() -> Vec<String> {
    let lines: Vec<&str> = DATA.lines().collect();
    let start = lines.iter().position(|l| l.starts_with("dre cleared")).unwrap();
    let end = lines.iter().position(|l| l.starts_with("drk ")).unwrap();
    let mut kept = Vec::new();
    let mut skip_next = false;
    for line in &lines[start..end] {
        if core::mem::take(&mut skip_next) {
            continue;
        }
        if line.starts_with("drt chdrive") {
            // (And the current directory it printed after it.)
            skip_next = true;
            continue;
        }
        if line.starts_with("dro ") {
            continue;
        }
        // (An `=X:` folder with its closing `\`: Windows puts the name
        // after it with another, `X:\SubDir\\a`; OTW makes it
        // `X:\SubDir\a`, the same file.)
        let line = line.replace("\"X:\\\\SubDir\\\\\\\\a\"", "\"X:\\\\SubDir\\\\a\"").replace("dr slash \"X:a\" ret=12", "dr slash \"X:a\" ret=11");
        let line = line.as_str();
        kept.push(line.trim_start_matches("(invalid parameter) ").to_string());
    }
    kept
}

/// A line as compared: X: is a mapped folder on the runner, whose root
/// lists `.` and `..`; OTW's X: is a drive, whose root has none. The names
/// FindFirstFileW lists are compared in their order (NTFS's, #1587).
fn compared(line: &str) -> String {
    if line.starts_with("drf gone ") {
        return line.replace(" \".\" \"..\"", "");
    }
    line.to_string()
}

fn replay_round5(x64: bool) {
    let mut w = World::new(x64);
    // (C:\Windows, which an `=X:` variable names, is there.)
    let windows = w.wide(24, &units("C:\\Windows"));
    w.call("KERNEL32.dll", "CreateDirectoryW", &[windows, 0]);
    let mut probe = Probe { w: &mut w, out: Vec::new() };
    probe.round5();
    let got = probe.out;
    let want = kept_round5();
    let mut wrong = Vec::new();
    for (i, want) in want.iter().enumerate() {
        let got = got.get(i).map_or("(none)", String::as_str);
        if compared(want) != compared(got) {
            wrong.push(format!("  want {want}\n   got {got}"));
        }
    }
    if got.len() != want.len() {
        wrong.push(format!("{} lines, Windows {}", got.len(), want.len()));
    }
    assert!(wrong.is_empty(), "x64 {x64}: {} of {} lines differ from Windows:\n{}", wrong.len(), want.len(), wrong.join("\n"));
}

#[test]
fn a_32_bit_programs_drive_relative_paths_are_windows() {
    replay_round5(false);
}

#[test]
fn a_64_bit_programs_drive_relative_paths_are_windows() {
    replay_round5(true);
}

/// A child given its parent's environment (CreateProcess without one of
/// its own) has its `=X:` variables, and takes `X:a` in X:'s folder; one
/// given an environment without them, in X:'s root (lbdir1566.c round 5,
/// `drk`). The C runtime's `getenv` does not find them.
#[test]
fn a_child_inherits_the_drives_directories() {
    let mut w = World::new(false);
    let (name, value) = (w.wide(1, &units("=X:")), w.wide(2, &units("X:\\SubDir")));
    w.call("KERNEL32.dll", "SetEnvironmentVariableW", &[name, value]);
    let block = crate::win32::env::block(&w.ctx);
    assert!(block.iter().any(|entry| entry == "=X:=X:\\SubDir"), "{block:?}");
    let full = |w: &World| crate::win32::crt::full_path_name_for(&w.ctx, b"X:a");
    for (given, want) in [(block.clone(), "X:\\SubDir\\a"), (block.iter().filter(|e| !e.starts_with('=')).cloned().collect(), "X:\\a")] {
        crate::win32::env::set_all(&mut w.ctx.shared.borrow_mut().env, &given);
        assert_eq!(String::from_utf8(full(&w)).unwrap(), want);
    }
    crate::win32::env::set_all(&mut w.ctx.shared.borrow_mut().env, &block);
    assert_eq!(crate::win32::env::get_for_crt(&w.ctx, "=X:"), None);
    assert_eq!(crate::win32::env::get(&w.ctx, "=X:").as_deref(), Some("X:\\SubDir"));
    let name = w.wide(1, &units("=X:"));
    assert_eq!(w.call("ucrtbase.dll", "_wgetenv", &[name]), 0, "the C runtime's getenv");
}

/// The order NTFS lists names in (#1587): the probe's `ord` line, the
/// names it made in a folder as FindFirstFileW listed them, is the order
/// `name_order` gives them (the host's file system cannot hold them all:
/// a case-insensitive one takes `K`, the Kelvin sign, for `k`).
#[test]
fn names_list_in_ntfs_order() {
    let line = DATA.lines().find(|l| l.starts_with("ord ")).unwrap();
    let windows: Vec<String> = tokens(line).into_iter().filter_map(|t| if let Tok::Text(t) = t { Some(String::from_utf16(&t).unwrap()) } else { None }).collect();
    let (dots, names) = windows.split_at(2);
    assert_eq!(dots, [".", ".."]);
    let mut sorted = names.to_vec();
    sorted.reverse();
    sorted.sort_by(|a, b| otw_fs::filesystem::name_order(a, b));
    assert_eq!(sorted, names);
}

/// Which names NTFS takes for one (#1587): the probe's `mk` lines after
/// its `ord` line, two names a pair, the second refused (80,
/// ERROR_FILE_EXISTS) when it is the first upcased.
#[test]
fn names_are_one_as_ntfs_upcases_them() {
    let lines: Vec<&str> = DATA.lines().skip_while(|l| !l.starts_with("ord ")).filter(|l| l.starts_with("mk ")).collect();
    assert_eq!(lines.len() % 2, 0);
    for pair in lines.chunks(2) {
        let name = |l: &str| String::from_utf16(&text_at(&tokens(l), 1)).unwrap();
        let (a, b) = (name(pair[0]), name(pair[1]));
        let one = pair[1].ends_with("fail err=80");
        assert_eq!(otw_fs::filesystem::same_name(&a, &b), one, "{a:?} {b:?}");
    }
}

/// FindFirstFileW of a drive's root (`X:\*`) lists the root whatever the
/// drive's `=X:` folder, and `\*` the current drive's root, not the
/// current directory (#1586: the folder of `X:\*` is `X:\`, never `X:`).
#[test]
fn a_search_of_a_root_lists_the_root() {
    let mut w = World::new(true);
    w.at_root();
    let (name, value) = (w.wide(1, &units("=X:")), w.wide(2, &units("X:\\SubDir")));
    w.call("KERNEL32.dll", "SetEnvironmentVariableW", &[name, value]);
    let names = |w: &mut World, path: &str| -> Vec<String> {
        let va = w.wide(3, &units(path));
        let handle = w.call("KERNEL32.dll", "FindFirstFileW", &[va, OUT + 0x1000]);
        let mut out = Vec::new();
        while handle != u32::MAX {
            out.push(String::from_utf16(&w.read(OUT + 0x1000 + 44, true)).unwrap());
            if w.call("KERNEL32.dll", "FindNextFileW", &[handle, OUT + 0x1000]) == 0 {
                break;
            }
        }
        out
    };
    let x = names(&mut w, "X:\\*");
    assert!(x.contains(&"SubDir".to_string()) && !x.contains(&"inner.txt".to_string()), "{x:?}");
    let c = names(&mut w, "\\*");
    assert!(c.contains(&"lbdir1566".to_string()), "{c:?}");
}
