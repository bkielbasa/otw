//! PathRelativePathTo and PathUnExpandEnvStrings (#2540) against Windows'
//! answers to `shl2540.c` (testdata/shl2540-windows.txt), in both widths,
//! and for a 64-bit program whose strings are above 4 GiB.

use super::super::testing::{api, both, get, put, Sparse};
use super::*;

const KEPT: &str = include_str!("testdata/shl2540-windows.txt");
const FROM: u32 = 0x1_0000;
const TO: u32 = 0x2_0000;
const OUT: u32 = 0x3_0000;
const NAME: u32 = 0x4_0000;
const VALUE: u32 = 0x5_0000;
const SENTINEL: &str = "untouched";
const DIR: u32 = 0x10;
const FILE: u32 = 0x80;

/// The kept lines of `kind` ("rel ", "unexp ", "unexp-old "): id, answer,
/// length and text ("-" where the text is not kept).
fn kept(kind: &str) -> Vec<(u32, u32, usize, &'static str)> {
    KEPT.lines()
        .filter_map(|line| {
            let mut words = line.strip_prefix(kind)?.splitn(4, ' ');
            let id = words.next()?.parse().ok()?;
            let answer = words.next()?.parse().ok()?;
            let len = words.next()?.parse().ok()?;
            Some((id, answer, len, words.next().unwrap_or("-")))
        })
        .collect()
}

/// The probe's inputs of PathRelativePathTo by its id: from, its
/// attribute, to, its attribute.
fn relative_inputs(id: u32) -> (String, u32, String, u32) {
    let s = |text: &str| text.to_string();
    let long_from = format!("C:\\{}", "abcdef\\".repeat(50));
    match id {
        1 => (s("C:\\one\\two"), DIR, s("C:\\one\\three\\file.txt"), FILE),
        2 => (s("C:\\one\\two\\a.txt"), FILE, s("C:\\one\\two\\b.txt"), FILE),
        3 => (s("C:\\one\\two"), DIR, s("C:\\one\\two"), DIR),
        4 => (s("C:\\one\\two\\"), DIR, s("C:\\one\\two"), DIR),
        5 => (s("C:\\one\\two"), DIR, s("C:\\one\\two\\"), DIR),
        6 => (s("C:\\one\\two"), DIR, s("C:\\one\\two\\three\\four"), DIR),
        7 => (s("C:\\one\\two\\three"), DIR, s("C:\\one"), DIR),
        8 => (s("C:\\"), DIR, s("C:\\one\\two"), DIR),
        9 => (s("C:\\one"), DIR, s("D:\\one"), DIR),
        10 => (s("C:\\a.txt"), FILE, s("D:\\b.txt"), FILE),
        11 => (s("\\\\srv\\sh\\a"), DIR, s("\\\\srv\\sh\\a\\b"), DIR),
        12 => (s("\\\\srv\\sh1\\a"), DIR, s("\\\\srv\\sh2\\a"), DIR),
        13 => (s("\\\\srv\\sh\\a"), DIR, s("C:\\a"), DIR),
        14 => (s("C:\\one"), DIR, s(""), 0),
        15 => (s(""), 0, s("C:\\one"), DIR),
        16 => (s(""), 0, s(""), 0),
        17 => (s("C:/one/two"), DIR, s("C:/one/three"), FILE),
        18 => (s("one\\two"), DIR, s("one\\three"), FILE),
        19 => (s("one\\two"), DIR, s("C:\\x"), FILE),
        20 => (s("C:\\one\\two"), 0, s("C:\\one\\three\\f"), FILE),
        21 => (s("C:\\a\\b"), DIR, s("C:\\a\\b\\..\\c"), FILE),
        22 => (s("C:\\a\\"), DIR, s("C:\\a"), 0),
        23 => (s("C:\\a"), DIR, s("C:\\a\\"), 0),
        24 => (long_from, DIR, s("C:\\zz.txt"), FILE),
        25 => (s("C:\\a\\"), DIR, format!("C:\\{}", "abcdef\\".repeat(50)), FILE),
        26 => (s("C:\\"), DIR, format!("C:\\{}", "q".repeat(256)), FILE),
        27 => (s("C:\\"), DIR, format!("C:\\{}", "q".repeat(297)), FILE),
        28 => (s("C:\\a\\"), DIR, format!("X:\\{}f.txt", "ghijkl\\".repeat(40)), FILE),
        _ => panic!("no relative input {id}"),
    }
}

/// Each kept relative answer, both widths: the answer, the text it wrote
/// and its length; an answer of nothing leaves the buffer as it was.
#[test]
fn relative_answers_are_windows_answers_in_both_widths() {
    let rows = kept("rel ");
    assert_eq!(rows.len(), 34);
    for (ctx, mut m) in both() {
        for &(id, answer, len, text) in rows.iter().filter(|row| row.0 <= 28) {
            let (from, from_attr, to, to_attr) = relative_inputs(id);
            for (letter, wide) in [("A", false), ("W", true)] {
                put(&mut m, FROM, &from, wide);
                put(&mut m, TO, &to, wide);
                put(&mut m, OUT, SENTINEL, wide);
                let given = api(&ctx, &mut m, "SHLWAPI.dll", &format!("PathRelativePathTo{letter}"), &[OUT, FROM, from_attr, TO, to_attr]);
                let shown = get(&mut m, OUT, wide);
                assert_eq!(given, answer, "{letter} {id}");
                if answer == 0 {
                    assert_eq!(shown, SENTINEL, "{letter} {id}: written");
                } else if text == "-" {
                    // The long answers, not kept as text: 117 units for 24
                    // (37 levels up), 258 for 26.
                    let expect = if id == 24 { format!("{}zz.txt", "..\\".repeat(37)) } else { format!(".\\{}", "q".repeat(256)) };
                    assert_eq!((shown.len(), shown.as_str()), (len, expect.as_str()), "{letter} {id}");
                } else {
                    assert_eq!((shown.len(), shown.as_str()), (len, text), "{letter} {id}");
                }
            }
        }
    }
}

/// NULL arguments: FALSE, nothing written (Windows answered so, no fault).
#[test]
fn relative_null_arguments_are_false_and_write_nothing() {
    for (ctx, mut m) in both() {
        for (letter, wide) in [("A", false), ("W", true)] {
            let name = format!("PathRelativePathTo{letter}");
            put(&mut m, FROM, "C:\\a", wide);
            put(&mut m, TO, "C:\\b", wide);
            put(&mut m, OUT, SENTINEL, wide);
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[0, FROM, DIR, TO, FILE]), 0, "{letter} NULL out");
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[OUT, 0, DIR, TO, FILE]), 0, "{letter} NULL from");
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[OUT, FROM, DIR, 0, FILE]), 0, "{letter} NULL to");
            assert_eq!(get(&mut m, OUT, wide), SENTINEL, "{letter}");
        }
    }
}

/// The variables the probe set for an unexpand line (name and value), the
/// path, and the buffer count of the call.
fn unexpand_case(id: u32) -> (Vec<(String, String)>, String, u32) {
    // The probe's list, in its order (`variables` of shl2540.c).
    let names = [
        "USERPROFILE", "ALLUSERSPROFILE", "PROGRAMDATA", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "CommonProgramFiles",
        "CommonProgramW6432", "CommonProgramFiles(x86)", "SystemRoot", "WINDIR", "SystemDrive", "APPDATA", "LOCALAPPDATA", "TEMP",
        "TMP", "PUBLIC", "HOMEDRIVE", "HOMEPATH", "USERNAME", "COMPUTERNAME", "OneDrive", "ComSpec", "OTW2540A",
    ];
    let s = |text: &str| text.to_string();
    let pair = |user: &str, app: &str| vec![(s("USERPROFILE"), s(user)), (s("APPDATA"), s(app))];
    match id {
        100..=146 if id % 2 == 0 => {
            let k = ((id - 100) / 2) as usize;
            let value = format!("D:\\o2540\\v{k:02}");
            (vec![(s(names[k]), value.clone())], format!("{value}\\x2540.txt"), 2048)
        }
        300 => (pair("D:\\o2540\\pair\\long", "D:\\o2540\\pair"), s("D:\\o2540\\pair\\long\\x2540.txt"), 2048),
        301 => (pair("D:\\o2540\\pair", "D:\\o2540\\pair\\long"), s("D:\\o2540\\pair\\long\\x2540.txt"), 2048),
        320 => (vec![(s("USERPROFILE"), s("D:\\o2540\\case"))], s("d:\\O2540\\CASE\\f.txt"), 2048),
        321 => (vec![(s("USERPROFILE"), s("D:\\o2540\\slash\\"))], s("D:\\o2540\\slash\\x.txt"), 2048),
        322 => (vec![(s("USERPROFILE"), s("D:\\o2540\\slash\\"))], s("D:\\o2540\\slash"), 2048),
        323 => (vec![(s("USERPROFILE"), s("D:\\o2540\\pfx"))], s("D:\\o2540\\pfxtra\\f.txt"), 2048),
        340 => (Vec::new(), s("E:\\nothing\\here.txt"), 2048),
        341 => (Vec::new(), s("E:\\nothing\\here.txt"), 4),
        342 => (Vec::new(), s("nothing\\here.txt"), 2048),
        343 => (Vec::new(), s(""), 2048),
        _ => panic!("no unexpand input {id}"),
    }
}

/// The lines of the probe's first run: its SystemDrive is "C:".
fn unexpand_old_case(id: u32) -> (Vec<(String, String)>, String, u32) {
    let drive = vec![(String::from("SystemDrive"), String::from("C:"))];
    let gamma = "C:\\o2540\\alpha\\beta\\gamma.txt";
    match id {
        204 => (drive, gamma.to_string(), 2048),
        208 => (drive, gamma.to_string(), 8),
        210 => (drive, gamma.to_string(), 1),
        211 => (drive, gamma.to_string(), 0),
        213 => (drive, "C:\\o2540".to_string(), 5),
        _ => panic!("no old unexpand input {id}"),
    }
}

/// Sets the six variables PathUnExpandEnvStrings reads: the ones in
/// `values` to their value, the others unset.
fn set_environment(ctx: &ApiContext, m: &mut Sparse, values: &[(String, String)]) {
    for name in VARIABLES {
        put(m, NAME, name, true);
        match values.iter().find(|(set, _)| set == name) {
            Some((_, value)) => {
                put(m, VALUE, value, true);
                api(ctx, m, "KERNEL32.dll", "SetEnvironmentVariableW", &[NAME, VALUE]);
            }
            None => {
                api(ctx, m, "KERNEL32.dll", "SetEnvironmentVariableW", &[NAME, 0]);
            }
        }
    }
}

/// Each kept unexpand answer, both widths, under the variables the probe
/// set: the replaced prefix and the rest of the path, or FALSE with
/// nothing written.
#[test]
fn unexpand_answers_are_windows_answers_in_both_widths() {
    let rows = kept("unexp ");
    assert_eq!(rows.len(), 36);
    let old = kept("unexp-old ");
    assert_eq!(old.len(), 5);
    for (ctx, mut m) in both() {
        let cases = rows.iter().filter(|row| row.0 < 350).map(|&(id, answer, len, text)| (unexpand_case(id), answer, len, text, id));
        let earlier = old.iter().map(|&(id, answer, len, text)| (unexpand_old_case(id), answer, len, text, id));
        for ((values, path, cch), answer, len, text, id) in cases.chain(earlier) {
            set_environment(&ctx, &mut m, &values);
            for (letter, wide) in [("A", false), ("W", true)] {
                put(&mut m, FROM, &path, wide);
                put(&mut m, OUT, SENTINEL, wide);
                let given = api(&ctx, &mut m, "SHLWAPI.dll", &format!("PathUnExpandEnvStrings{letter}"), &[FROM, OUT, cch]);
                assert_eq!(given, answer, "{letter} {id}");
                let shown = get(&mut m, OUT, wide);
                if answer == 0 {
                    assert_eq!(shown, SENTINEL, "{letter} {id}: written");
                } else {
                    assert_eq!((shown.len(), shown.as_str()), (len, text), "{letter} {id}");
                }
            }
        }
    }
}

/// NULL path or buffer: FALSE (Windows answered so).
#[test]
fn unexpand_null_arguments_are_false() {
    for (ctx, mut m) in both() {
        for (letter, wide) in [("A", false), ("W", true)] {
            let name = format!("PathUnExpandEnvStrings{letter}");
            put(&mut m, FROM, "C:\\o2540\\alpha\\f", wide);
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[0, OUT, 2048]), 0, "{letter} NULL path");
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[FROM, 0, 2048]), 0, "{letter} NULL buffer");
        }
    }
}

/// A 64-bit program's strings above 4 GiB: the relative path read and
/// written whole, and the variable's value read whole.
#[test]
fn a_64_bit_program_s_paths_above_4_gib_are_read_and_written_whole() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::High, ApiContext};
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let call = |ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]| -> u64 {
        let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let put_w = |m: &mut High, at: u64, text: &str| {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes_at(at, &units).unwrap();
    };
    let text_w = |m: &mut High, at: u64| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at));

    let (from, to, out) = (HEAP + 0x1_0000, HEAP + 0x1_1000, HEAP + 0x2_0000);
    put_w(&mut m, from, "C:\\one\\two");
    put_w(&mut m, to, "C:\\one\\three\\file.txt");
    assert_eq!(call(&ctx, &mut m, "SHLWAPI.dll", "PathRelativePathToW", &[out, from, u64::from(DIR), to, u64::from(FILE)]), 1);
    assert_eq!(text_w(&mut m, out), "..\\three\\file.txt");

    // USERPROFILE set to a value above 4 GiB, and a path under it.
    let (name, value, path) = (HEAP + 0x3_0000, HEAP + 0x3_1000, HEAP + 0x3_2000);
    put_w(&mut m, name, "USERPROFILE");
    put_w(&mut m, value, "D:\\o2540\\hi");
    put_w(&mut m, path, "D:\\o2540\\hi\\x.txt");
    call(&ctx, &mut m, "KERNEL32.dll", "SetEnvironmentVariableW", &[name, value]);
    assert_eq!(call(&ctx, &mut m, "SHLWAPI.dll", "PathUnExpandEnvStringsW", &[path, out, 2048]), 1);
    assert_eq!(text_w(&mut m, out), "%USERPROFILE%\\x.txt");
}
