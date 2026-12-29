//! SetVolumeLabel as `label2694.c` calls it, against what Windows printed
//! (`testdata/label2694-windows.txt`, #2694).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, put, Sparse};
use super::accepted;
use crate::win32::security::sid::Sid;
use crate::win32::security::Token;
use crate::win32::{crt, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/label2694-windows.txt");
const K32: &str = "KERNEL32.dll";
const ROOT: u32 = 0x1_0000;
const LABEL: u32 = 0x1_1000;
const OUT: u32 = 0x1_2000;
const DEAD: u32 = 0xdead;

/// What the probe printed for `case`.
fn windows(case: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(case)?.strip_prefix(' ')).unwrap_or_else(|| panic!("{case}"))
}

/// `units` as the probe prints a label.
fn shown(units: &[u16]) -> String {
    units.iter().map(|&u| if (32..127).contains(&u) { char::from(u as u8).to_string() } else { format!("{{{u:x}}}") }).collect()
}

/// The labels of the probe's `labels`, by their cases.
fn label_of(case: &str) -> Vec<u16> {
    let text = match case {
        "start" => "FIRST",
        "mixed" => "Mixed Case",
        "eleven" => "ABCDEFGHIJK",
        "twelve" => "ABCDEFGHIJKL",
        "thirtytwo" => "ABCDEFGHIJKLMNOPQRSTUVWXYZ123456",
        "thirtythree" => "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567",
        "empty" | "null" => "",
        "back" => "BACK",
        "spaces" => " a b ",
        "only-space" => " ",
        "umlaut" => "\u{e4}\u{d6}x",
        "cyrillic" => "\u{416}\u{436}",
        "chinese" => "\u{4e2d}\u{6587}",
        "control" => "a\u{1}z",
        "before-odd" => "ODD",
        _ => {
            let odd = case.strip_prefix("odd-").unwrap_or_else(|| panic!("{case}"));
            return vec![u16::from(b'a'), u16::from_str_radix(odd, 16).unwrap(), u16::from(b'b')];
        }
    };
    text.encode_utf16().collect()
}

/// Each file system takes the labels Windows' does, as it keeps them.
#[test]
fn a_file_system_takes_the_labels_windows_does() {
    let mut seen = 0;
    for system in ["ntfs", "fat32", "exfat"] {
        let mut label = String::new();
        let cases = WINDOWS.lines().take_while(|line| *line != "# The A function.").filter_map(|line| line.strip_prefix(system)?.strip_prefix('-'));
        for line in cases {
            let (case, said) = line.split_once(' ').unwrap();
            let taken = accepted(system, &label_of(case));
            let (ret, error) = if taken.is_some() { (1, 234) } else { (0, 154) };
            if let Some(taken) = taken {
                label = shown(&taken.encode_utf16().collect::<Vec<_>>());
            }
            assert_eq!(format!("ret={ret} gle={error} label \"{label}\""), said, "{system}-{case}");
            seen += 1;
        }
    }
    assert!(seen > 80, "{seen} lines");
    assert_eq!(accepted("FAT", &label_of("mixed")).as_deref(), Some("MIXED CASE"), "FAT is FAT32's");
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    /// SetVolumeLabel in the W or A form, as the probe prints it.
    fn set(&mut self, root: Option<&str>, label: Option<&str>, wide: bool) -> String {
        let mut at = |text: Option<&str>, va| {
            text.map_or(0, |text| {
                put(&mut self.m, va, text, wide);
                va
            })
        };
        let args = [at(root, ROOT), at(label, LABEL)];
        self.ctx.shared.borrow_mut().last_error = DEAD;
        let ret = api(&self.ctx, &mut self.m, K32, if wide { "SetVolumeLabelW" } else { "SetVolumeLabelA" }, &args);
        let error = self.ctx.shared.borrow().last_error;
        format!("ret={ret} gle={error} label \"{}\"", self.label())
    }

    /// GetVolumeInformationW's label of drive C:.
    fn label(&mut self) -> String {
        put(&mut self.m, ROOT, "C:\\", true);
        assert_eq!(api(&self.ctx, &mut self.m, K32, "GetVolumeInformationW", &[ROOT, OUT, 64, 0, 0, 0, 0, 0]), 1);
        shown(&crate::win32::unicode::read_wstr(&mut self.m, OUT))
    }
}

/// A 32-bit and a 64-bit process, one after the other, C: a drive of the
/// test's own with the probe's folder.
fn processes(name: &str) -> (crt::TestDir, impl Iterator<Item = Process>) {
    let drive = crt::TestDir::drive(name);
    std::fs::create_dir_all(drive.join("folder")).unwrap();
    (drive, both().into_iter().map(|(ctx, m)| Process { ctx, m }))
}

/// The roots: which are a volume's, and what the others are refused with,
/// before the label is looked at.
#[test]
fn the_roots_are_windows_roots() {
    let (_drive, processes) = processes("label2694roots");
    let volume = crate::win32::nt6::volume::volume_name(b'C');
    let long = "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567";
    for mut p in processes {
        for (case, root, label) in [
            ("roots", "C:\\", "ROOTS"),
            ("no-backslash", "C:", "R1"),
            ("slash", "C:/", "R2"),
            ("lower-case", "c:\\", "R3"),
            ("folder", "C:\\folder", "R4"),
            ("folder-backslash", "C:\\folder\\", "R5"),
            ("missing-drive", "Q:\\", "R6"),
            ("missing-drive-too-long", "Q:\\", long),
            ("empty-root", "", "R7"),
            ("nonsense", "nonsense", "R8"),
            ("nonsense-backslash", "nonsense\\", "R9"),
            ("long-prefix", "\\\\?\\C:\\", "R10"),
            ("device-prefix", "\\\\.\\C:\\", "R11"),
            ("volume-name", &volume, "R12"),
            ("volume-name-bare", volume.trim_end_matches('\\'), "R13"),
            ("no-share", "\\\\localhost\\none2694\\", "R15"),
        ] {
            assert_eq!(p.set(Some(root), Some(label), true), windows(&format!("ntfs-{case}")), "{root}");
        }
        assert_eq!(p.set(None, Some("R16"), true), windows("ntfs-null-root"));
        p.ctx.shared.borrow_mut().current_dir = b"C:\\folder".to_vec();
        assert_eq!(p.set(None, Some("R17"), true), windows("ntfs-null-root-in-folder"));
        assert_eq!(p.set(Some(".\\"), Some("R18"), true), windows("ntfs-dot"));
        assert_eq!(p.set(Some("\\"), Some("R19"), true), windows("ntfs-backslash"));
        crt::define_device("W:", "\\??\\C:\\folder".into());
        assert_eq!(p.set(Some("W:\\"), Some("R20"), true), windows("ntfs-defined-drive"));
        crt::undefine_device("W:", None, false).unwrap();
    }
}

/// The A form's text is the code page's, on OTW's FAT32 drive C:, and a
/// label is gone with NULL.
#[test]
fn the_a_form_sets_and_clears_the_label() {
    let (_drive, processes) = processes("label2694ansi");
    for mut p in processes {
        for (case, label) in [("ansi", Some("Ansi")), ("ansi-null", None), ("ansi-umlaut", Some("\u{e4}x"))] {
            assert_eq!(p.set(Some("C:\\"), label, false), windows(&format!("fat32-{case}")), "{case}");
        }
        // GetVolumeInformationA gives it in the code page, within the buffer.
        put(&mut p.m, ROOT, "C:\\", false);
        for (room, bytes) in [(64, &b"\xc4X\0"[..]), (2, &b"\xc4\0"[..])] {
            p.m.write_bytes(OUT, &[0xEE; 8]).unwrap();
            assert_eq!(api(&p.ctx, &mut p.m, K32, "GetVolumeInformationA", &[ROOT, OUT, room, 0, 0, 0, 0, 0]), 1);
            assert_eq!(p.m.read_bytes(OUT, bytes.len()).unwrap(), bytes);
            assert_eq!(p.m.read_bytes(OUT + bytes.len() as u32, 1).unwrap(), [0xEE]);
        }
    }
}

/// A label the code page lacks (an NTFS volume's) reaches
/// GetVolumeInformationW whole.
#[test]
fn a_label_outside_the_code_page_comes_back_whole() {
    let (_drive, processes) = processes("label2694wide");
    for mut p in processes {
        crt::set_drive_label(b'C', "\u{416}\u{436}".into());
        assert_eq!(p.label(), "{416}{436}");
    }
}

/// Only an administrator with full rights sets a label; a bad root is said
/// first.
#[test]
fn the_label_needs_elevation() {
    let (_drive, processes) = processes("label2694limited");
    let long = "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567";
    for mut p in processes {
        let sid = Sid::parse("S-1-5-21-1-2-3-1001").unwrap();
        let token = |elevated| Token::user("Bob", sid.clone(), true, "C:\\Users\\Bob", elevated);
        p.ctx.shared.borrow_mut().token = token(true);
        assert_eq!(p.set(Some("C:\\"), Some("ROOTS"), true), windows("ntfs-roots"));
        p.ctx.shared.borrow_mut().token = token(false);
        for (case, root, label) in
            [("set", "C:\\", Some("NOT")), ("same", "C:\\", Some("ROOTS")), ("clear", "C:\\", None), ("too-long", "C:\\", Some(long)), ("missing-drive", "Q:\\", Some("NOT"))]
        {
            assert_eq!(p.set(Some(root), label, true), windows(&format!("limited-{case}")), "{case}");
        }
    }
}
