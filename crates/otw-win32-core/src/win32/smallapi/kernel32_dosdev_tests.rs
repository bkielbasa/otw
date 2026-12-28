//! DefineDosDevice and SetVolumeMountPoint as `kern2260.c`'s section `dos`
//! calls them, against what Windows printed
//! (`testdata/kern2260-windows.txt`, #2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, get, put, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const K32: &str = "KERNEL32.dll";
const NAME: u32 = 0x1_0000;
const TARGET: u32 = 0x1_1000;
const OUT: u32 = 0x1_2000;
const INVALID: u32 = u32::MAX;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Process {
    /// Both kinds of process, each with the A and the W functions.
    fn all() -> Vec<Process> {
        [false, true].into_iter().flat_map(|wide| both().map(|(ctx, m)| Process { ctx, m, wide })).collect()
    }

    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xBEEF;
        let value = api(&self.ctx, &mut self.m, K32, name, args);
        (value, self.ctx.shared.borrow().last_error)
    }

    /// `name` with its texts, in the process's width.
    fn text_call(&mut self, name: &str, first: Option<&str>, second: Option<&str>, args: impl Fn(u32, u32) -> Vec<u32>) -> (u32, u32) {
        let mut at = |text: Option<&str>, va| {
            text.map_or(0, |text| {
                put(&mut self.m, va, text, self.wide);
                va
            })
        };
        let (a, b) = (at(first, NAME), at(second, TARGET));
        let name = format!("{name}{}", if self.wide { 'W' } else { 'A' });
        self.call(&name, &args(a, b))
    }

    fn define(&mut self, flags: u32, name: &str, target: Option<&str>) -> (u32, u32) {
        self.text_call("DefineDosDevice", Some(name), target, |a, b| vec![flags, a, b])
    }

    /// QueryDosDevice's answer, as the probe prints it.
    fn target(&mut self, name: &str) -> String {
        let (count, error) = self.text_call("QueryDosDevice", Some(name), None, |a, _| vec![a, OUT, 300]);
        let mut said = format!("[{count}/{error}:");
        // (But the last NUL, which ends the list.)
        let width = if self.wide { 2 } else { 1 };
        for i in 0..count.saturating_sub(1) {
            let byte = self.m.read_bytes(OUT + i * width, 1).unwrap()[0];
            said.push(if byte == 0 { '|' } else { byte as char });
        }
        said + "]"
    }

    fn mount(&mut self, folder: Option<&str>, volume: Option<&str>) -> String {
        let (value, error) = self.text_call("SetVolumeMountPoint", folder, volume, |a, b| vec![a, b]);
        format!("{value} error {error}")
    }

    /// What the probe says of drive Q:.
    fn drive(&mut self) -> String {
        let letters = self.call("GetLogicalDrives", &[]).0;
        put(&mut self.m, NAME, "Q:\\", false);
        let kind = self.call("GetDriveTypeA", &[NAME]).0;
        let or = |(value, error): (u32, u32)| format!("{}/{}", u32::from(value != 0), if value != 0 { 0 } else { error });
        let volume = or(self.call("GetVolumeInformationA", &[NAME, 0, 0, OUT, 0, 0, 0, 0]));
        let name = or(self.call("GetVolumeNameForVolumeMountPointA", &[NAME, OUT, 64]));
        let current = or(self.call("SetCurrentDirectoryA", &[NAME]));
        put(&mut self.m, TARGET, "C:\\", false);
        assert_eq!(self.call("SetCurrentDirectoryA", &[TARGET]).0, 1);
        put(&mut self.m, NAME, "Q:\\k2260.txt", false);
        let attributes = self.call("GetFileAttributesA", &[NAME]).0;
        let (file, error) = self.call("CreateFileA", &[NAME, 0x8000_0000, 7, 0, 3, 0, 0]);
        let opens = if file == INVALID { format!("0/{error}") } else { "1/0".into() };
        if file != INVALID {
            self.call("CloseHandle", &[file]);
        }
        put(&mut self.m, NAME, "Q:\\k2260.*", false);
        let (find, _) = self.call("FindFirstFileA", &[NAME, OUT]);
        if find != INVALID {
            self.call("FindClose", &[find]);
        }
        format!("bit {} type {kind} file {attributes:X} opens {opens} finds {} volume {volume} name {name} current {current}", letters >> 16 & 1, u32::from(find != INVALID))
    }
}

fn windows(start: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(start)).unwrap_or_else(|| panic!("{start}"))
}

/// A drive C: of the test's own with the probe's folder.
fn drive_c(name: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(name);
    std::fs::create_dir_all(drive.join("k2260dir")).unwrap();
    std::fs::write(drive.join("k2260dir/k2260.txt"), b"x").unwrap();
    drive
}

#[test]
fn names_are_defined_and_taken_back_as_on_windows() {
    let _drive = drive_c("dosdev2260");
    for mut p in Process::all() {
        // (The lines are in the probe's order, each from what those
        // before it left; it took a name back where the next line begins
        // afresh.)
        for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("dos define ")) {
            let (asked, said) = line.split_once(": ").unwrap();
            let mut parts = asked.splitn(3, ' ');
            let flags = u32::from_str_radix(parts.next().unwrap(), 16).unwrap();
            let (name, target) = (parts.next().unwrap(), parts.next().unwrap());
            let (value, error) = p.define(flags, name, (target != "-").then_some(target));
            assert_eq!(format!("{value} error {error} {}", p.target(name)), said, "{line}");
            if flags == 1 {
                p.define(2, name, None);
            }
        }
        // "dos subst 7: 0 error 2" and a target that is no full path.
        assert_eq!(p.define(7, "K2260", Some("\\??\\C:\\other")), (0, 2));
        assert_eq!(p.define(8, "K2260", Some("relative")), (1, 0xBEEF));
        assert_eq!(p.target("k2260"), "[17/48879:\\??\\C:\\relative|]");
        assert_eq!(p.define(2, "K2260", None), (1, 0xBEEF));
        // Every name is listed.
        p.define(0, "K2260", Some("C:\\one"));
        assert!(crate::win32::crt::dos_device_names().contains(&"K2260".to_string()));
        p.define(2, "K2260", None);
        assert!(!crate::win32::crt::dos_device_names().contains(&"K2260".to_string()));
    }
}

#[test]
fn a_drive_defined_as_a_folder_shows_it() {
    let _drive = drive_c("subst2260");
    let folder = windows("dos drive defined: ");
    for mut p in Process::all() {
        for (flags, target) in [(0, "C:\\k2260dir"), (0, "C:\\k2260dir\\"), (1, "\\??\\C:\\k2260dir")] {
            assert_eq!(p.define(flags, "Q:", Some(target)), (1, 0xBEEF));
            assert_eq!(p.drive(), folder, "{target}");
            assert_eq!(p.define(2, "Q:", None), (1, 0xBEEF));
        }
        p.define(0, "Q:", Some("C:\\k2260-none"));
        assert_eq!(p.drive(), windows("dos drive of nothing: "));
        p.define(2, "Q:", None);
        // (OTW gives any drive's volume, there or not; the rest is as on
        // Windows.)
        let without = |said: &str| said.split(" volume ").map(|part| part.trim_start_matches(|c: char| c.is_ascii_digit() || c == '/').to_string()).collect::<Vec<_>>();
        assert_eq!(without(&p.drive()), without(windows("dos drive removed: ")));
    }
}

#[test]
fn a_file_made_on_a_defined_drive_is_in_its_folder() {
    let drive = drive_c("substmade2260");
    for mut p in Process::all() {
        p.define(0, "Q:", Some("C:\\k2260dir"));
        put(&mut p.m, NAME, "Q:\\made.txt", false);
        let (file, _) = p.call("CreateFileA", &[NAME, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        assert_ne!(file, INVALID);
        p.call("CloseHandle", &[file]);
        assert!(drive.join("k2260dir/made.txt").is_file());
        assert_eq!(p.call("DeleteFileA", &[NAME]).0, 1);
        assert!(!drive.join("k2260dir/made.txt").exists());
        // (A folder's path stays the drive's.)
        put(&mut p.m, NAME, "Q:\\", false);
        p.call("SetCurrentDirectoryA", &[NAME]);
        p.call("GetCurrentDirectoryA", &[64, OUT]);
        assert_eq!(get(&mut p.m, OUT, false), "Q:\\");
        p.define(2, "Q:", None);
    }
}

#[test]
fn a_name_for_the_null_device_opens_it() {
    let _drive = drive_c("dosnull2260");
    for mut p in Process::all() {
        let open = |p: &mut Process| {
            put(&mut p.m, NAME, "\\\\.\\K2260", false);
            p.call("CreateFileA", &[NAME, 0x4000_0000, 3, 0, 3, 0, 0])
        };
        assert_eq!(open(&mut p).0, INVALID);
        p.define(1, "K2260", Some("\\Device\\Null"));
        // "dos device opens 1 type 2"
        let (file, _) = open(&mut p);
        assert_ne!(file, INVALID);
        assert_eq!(p.call("GetFileType", &[file]).0, 2);
        p.call("CloseHandle", &[file]);
        p.define(2, "K2260", None);
        // One OTW has no such device for.
        p.define(1, "K2260", Some("\\Device\\Other"));
        assert_eq!(open(&mut p).0, INVALID);
        p.define(2, "K2260", None);
    }
}

#[test]
fn what_is_there_already_is_not_defined_anew() {
    let _drive = drive_c("dosown2260");
    for mut p in Process::all() {
        for name in ["C:", "c:", "NUL", "con"] {
            assert_eq!(p.define(0, name, Some("C:\\k2260dir")), (0, 50), "{name}");
            assert_eq!(p.define(2, name, None), (0, 50), "{name}");
        }
        p.ctx.shared.borrow_mut().token.set_integrity(0x1000);
        assert_eq!(p.define(0, "Q:", Some("C:\\k2260dir")), (0, 5));
    }
}

#[test]
fn a_volume_is_not_mounted_and_the_error_says_why() {
    let drive = drive_c("mount2260");
    std::fs::create_dir_all(drive.join("empty")).unwrap();
    let there = crate::win32::nt6::volume::volume_name(b'C');
    for mut p in Process::all() {
        for (name, folder) in [
            ("C:\\", "C:\\"),
            ("none", "C:\\none"),
            ("none\\", "C:\\none\\"),
            ("C:", "C:"),
            ("folder", "C:\\k2260dir"),
            ("folder\\", "C:\\k2260dir\\"),
            ("file\\", "C:\\k2260dir\\k2260.txt\\"),
        ] {
            let said = format!(
                "{} no volume {} drive {} unended {}",
                p.mount(Some(folder), Some(&there)),
                p.mount(Some(folder), Some("\\\\?\\Volume{00000000-0000-0000-0000-000000000001}\\")),
                p.mount(Some(folder), Some("D:\\")),
                p.mount(Some(folder), Some(there.trim_end_matches('\\'))),
            );
            assert_eq!(said, windows(&format!("mount {name}: ")), "{name}");
        }
        assert_eq!(p.mount(None, Some(&there)), windows("mount null: "));
        assert_eq!(p.mount(Some("Q:\\"), None), windows("mount to null: "));
        // Where Windows would mount it: not done here, and said so.
        for folder in ["C:\\empty\\", "Q:\\"] {
            assert_eq!(p.mount(Some(folder), Some(&there)), "0 error 50", "{folder}");
        }
        assert_eq!(p.text_call("DeleteVolumeMountPoint", Some("C:\\empty\\"), None, |a, _| vec![a]), (0, 4390));
    }
}
