//! The measured testdata/search2538-windows.txt (#2538) replayed step by
//! step through SearchPathW and SearchPathA in a 32-bit and a 64-bit
//! program, and what the probe's machine could not show.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, fill, get, put};
use super::{default_folders, find, parts};
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::crt::{resolve, TestDir};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::security::FileOp;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const MEASURED: &str = include_str!("testdata/search2538-windows.txt");
const K32: &str = "KERNEL32.dll";
// (Above 64 KiB: KERNEL32's W functions take less for no pointer.)
const PATH: u32 = 0x2_1000;
const NAME: u32 = 0x2_1800;
const EXTENSION: u32 = 0x2_2000;
const OUT: u32 = 0x2_3000;
const PART: u32 = 0x2_4000;
const UNTOUCHED: u64 = 0x5A5A_5A5A;

const FOLDERS: [&str; 17] = [
    "app/sub", "cur/sub", "cur/dir.tst", "p1/sub", "p2", "dll", "a/sub", "a/dir.tst", "a/sub.d", "b/sub", "with blank", "semi;colon",
    "../WINDOWS/SYSTEM", "../WINDOWS/SYSTEM32/drivers/etc", "../WINDOWS/SysWOW64/drivers", "../WINDOWS/SYSTEM/drivers", "../TEMP",
];
const FILES: [&str; 34] = [
    "cur/here.tst", "cur/one.tst", "cur/sub/in.tst", "app/only.tst", "app/sub/inapp.tst", "p1/onp1.tst", "p1/sub/inp1.tst", "p2/onp2.tst",
    "a/one.tst", "a/plain", "a/both", "a/both.tst", "a/late.tst", "a/x.y", "a/x.y.tst", "a/v.w.tst", "a/q.r.tst", "a/Mixed.TsT", "a/caf\u{e9}.tst",
    "a/.dot", "a/.dot.tst", "a/nodottst", "a/sub/ina.tst", "a/sub.d/deep.tst", "a/sub.d/bare", "b/one.tst", "b/two.tst", "b/q.r",
    "with blank/blank.tst", "semi;colon/semi.tst", "../WINDOWS/SYSTEM/kernel32.dll", "../WINDOWS/SYSTEM32/kernel32.dll",
    "../WINDOWS/SysWOW64/kernel32.dll", "../WINDOWS/SYSTEM32/drivers/etc/hosts",
];

/// The probe's drive, its program running from `C:\t2538\app`.
fn drive(ctx: &ApiContext) -> TestDir {
    let drive = TestDir::drive("search2538");
    std::fs::create_dir_all(drive.join("t2538")).unwrap();
    std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    for folder in FOLDERS {
        std::fs::create_dir_all(drive.join("t2538").join(folder)).unwrap();
    }
    for file in FILES {
        std::fs::write(drive.join("t2538").join(file), b"x").unwrap();
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.needs_nt = true;
    shared.program_path = b"C:\\t2538\\app\\search2538.exe".to_vec();
    shared.current_dir = b"C:\\t2538\\cur".to_vec();
    drive
}

/// A field: `<text>` or NULL.
fn text(field: &str) -> Option<String> {
    (field != "NULL").then(|| field.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or_else(|| panic!("{field}")).replace("\\u00E9", "\u{e9}"))
}

/// The call of a `search` line's fields, its answer as the probe shows it.
fn search(ctx: &ApiContext, m: &mut Sparse, fields: &[&str], wide: bool) -> String {
    let mut args = [0; 6];
    for (i, at) in [PATH, NAME, EXTENSION].into_iter().enumerate() {
        if let Some(text) = text(fields[i]) {
            put(m, at, &text, wide);
            args[i] = at;
        }
    }
    let (room, no_part) = fields[3].strip_suffix(":nopart").map_or((fields[3], false), |room| (room, true));
    let (room, no_buffer) = room.strip_prefix("null:").map_or((room, false), |room| (room, true));
    args[3] = room.parse().unwrap();
    args[4] = if no_buffer { 0 } else { OUT };
    args[5] = if no_part { 0 } else { PART };
    fill(m, OUT, 300, wide);
    m.write_ptr(PART, UNTOUCHED).unwrap();
    let x64 = m.1 == 8;
    ctx.set_thread_error(m, x64, 57005);
    let ret = api(ctx, m, K32, if wide { "SearchPathW" } else { "SearchPathA" }, &args);
    let error = ctx.shared.borrow().last_error;
    let part = match m.read_ptr(PART).unwrap() {
        UNTOUCHED => "kept".to_string(),
        0 => "NULL".to_string(),
        at => ((at - u64::from(OUT)) / if wide { 2 } else { 1 }).to_string(),
    };
    let given = get(m, OUT, wide);
    let given = if given.starts_with('#') { "kept".to_string() } else { format!("<{}>", given.replace('\u{e9}', "\\u00E9")) };
    format!("{ret} {error} {part} {given}")
}

/// A line's step: its call's answer checked, or what it changes changed.
fn step(ctx: &ApiContext, m: &mut Sparse, line: &str) {
    let fields: Vec<&str> = line.split('\t').collect();
    let argument = if fields[1].starts_with('<') { text(fields[1]) } else { None };
    let host = |op| resolve(ctx, argument.as_deref().unwrap().as_bytes(), op).unwrap();
    match fields[0] {
        "file" => std::fs::write(host(FileOp::Write), b"x").unwrap(),
        "delete" => std::fs::remove_file(host(FileOp::Delete)).unwrap(),
        "cd" => ctx.shared.borrow_mut().current_dir = argument.unwrap().into_bytes(),
        "env" => crate::win32::env::set(ctx, &argument.unwrap(), text(fields[2]).as_deref()),
        "mode" => {
            let mode = u32::from_str_radix(fields[1].trim_start_matches("0x"), 16).unwrap();
            assert_eq!(api(ctx, m, K32, "SetSearchPathMode", &[mode]).to_string(), fields[2]);
        }
        "dlldir" => {
            put(m, NAME, argument.as_deref().unwrap_or(""), true);
            assert_eq!(api(ctx, m, K32, "SetDllDirectoryW", &[if argument.is_some() { NAME } else { 0 }]), 1);
        }
        "redirect" => {
            let mut shared = ctx.shared.borrow_mut();
            let thread = shared.current_thread;
            if fields[1] == "off" { shared.fs_redirection_off.insert(thread) } else { shared.fs_redirection_off.remove(&thread) };
        }
        "search" => {
            let w = fields[5].strip_prefix("-> ").unwrap();
            let a = fields.get(6).map_or(w, |a| a.strip_prefix("A: ").unwrap());
            for (wide, expected) in [(true, w), (false, a)] {
                let given = search(ctx, m, &fields[1..5], wide);
                // (OTW spells the Windows folder in capitals.)
                let as_windows = given.replace("C:\\WINDOWS\\", "C:\\Windows\\");
                assert_eq!(as_windows, expected, "64-bit {}, wide {wide}: {line}", m.1 == 8);
            }
        }
        other => panic!("{other}"),
    }
}

#[test]
fn a_file_is_searched_for_as_on_windows() {
    for (ctx, mut m) in both() {
        let _drive = drive(&ctx);
        let own = if m.1 == 8 { "[64-bit]" } else { "[32-bit]" };
        let (mut section, mut searches) = ("", 0);
        for line in MEASURED.lines().filter(|line| !line.starts_with("# ")) {
            if line.starts_with('[') {
                section = line;
            } else if section == "[both]" || section == own {
                step(&ctx, &mut m, line);
                searches += u32::from(line.starts_with("search"));
            }
        }
        assert!(searches > 170, "{searches}");
    }
}

/// The folders in order. OTW's SYSTEM and System32 show each other's files,
/// so the replay cannot tell them apart; the probe found System32 first and
/// SYSTEM after it.
#[test]
fn the_folders_searched_are_windows_in_its_order() {
    let texts = |ctx: &ApiContext| default_folders(ctx).into_iter().map(|f| String::from_utf8(f).unwrap()).collect::<Vec<_>>();
    for (ctx, mut m) in both() {
        let _drive = drive(&ctx);
        crate::win32::env::set(&ctx, "PATH", Some("D:\\x;;D:\\y;"));
        let (app, system32, system, windows) = ("C:\\t2538\\app\\", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS");
        assert_eq!(texts(&ctx), [app, "", system32, system, windows, "D:\\x", "", "D:\\y"]);
        assert_eq!(api(&ctx, &mut m, K32, "SetSearchPathMode", &[1]), 1);
        assert_eq!(texts(&ctx), [app, system32, system, windows, "", "D:\\x", "", "D:\\y"]);
        assert_eq!(api(&ctx, &mut m, K32, "SetSearchPathMode", &[0x10000]), 1);
        assert_eq!(texts(&ctx)[1], "");
        // A Windows 95 program knows no System32.
        ctx.shared.borrow_mut().needs_nt = false;
        assert_eq!(texts(&ctx).contains(&system32.to_string()), m.1 == 8);
        assert!(texts(&ctx).contains(&system.to_string()));
    }
}

#[test]
fn a_search_path_ends_at_its_last_folder() {
    let texts = |path: &str| parts(path.as_bytes()).into_iter().map(|f| String::from_utf8(f).unwrap()).collect::<Vec<_>>();
    assert_eq!(texts(""), [""; 0]);
    assert_eq!(texts(";"), [""]);
    assert_eq!(texts("a;"), ["a"]);
    assert_eq!(texts("a;;"), ["a", ""]);
    assert_eq!(texts(" a;\"b\""), [" a", "\"b\""]);
}

/// One whose attributes may not be read (here the account store): the
/// probe's `shut.tst`, ERROR_ACCESS_DENIED to GetFileAttributes, was found by
/// its path and passed over in a folder searched.
#[test]
fn a_file_the_program_may_not_look_at_is_found_by_its_path_only() {
    for (ctx, mut m) in both() {
        let drive = drive(&ctx);
        // (Not redirected: the store is the 64-bit System32's.)
        let thread = ctx.shared.borrow().current_thread;
        ctx.shared.borrow_mut().fs_redirection_off.insert(thread);
        std::fs::create_dir_all(drive.join("WINDOWS/SYSTEM32/config")).unwrap();
        std::fs::write(drive.join("WINDOWS/SYSTEM32/config/SAM"), b"x").unwrap();
        ctx.shared.borrow_mut().last_error = 57005;
        let sam = b"C:\\WINDOWS\\SYSTEM32\\config\\SAM";
        assert_eq!(find(&ctx, &mut m, None, sam, b"").as_deref(), Some(sam.as_slice()));
        assert_eq!(find(&ctx, &mut m, Some(b"C:\\WINDOWS\\SYSTEM32\\config".as_slice()), b"SAM", b""), None);
        assert_eq!(find(&ctx, &mut m, None, b"config\\SAM", b""), None);
        assert_eq!(ctx.shared.borrow().last_error, 57005, "looking is no failure of the caller's");
    }
}

/// Every pointer above 4 GiB, *lpFilePart too.
#[test]
fn a_64_bit_programs_pointers_are_taken_whole() {
    let (ctx, sparse) = crate::win32::nt6::testing::x64();
    let _drive = drive(&ctx);
    let mut m = High::new();
    m.low.memory = sparse;
    const H: u64 = 0x2_F000_0000;
    let [path, file, extension, out, part] = [H + 0x1000, H + 0x1200, H + 0x1400, H + 0x1600, H + 0x1A00];
    for wide in [true, false] {
        for (at, text) in [(path, "C:\\t2538\\none;C:\\t2538\\a"), (file, "one"), (extension, ".tst")] {
            super::super::write_text_at(&mut m, at, &text.encode_utf16().collect::<Vec<_>>(), wide, true);
        }
        let name = if wide { "SearchPathW" } else { "SearchPathA" };
        let args = Args::new(vec![path, file, extension, 260, out, part], true);
        let given = crate::win32::x64::call(&ctx, &mut m, K32, &ImportName::ByName(name.into()), &args, 0).unwrap();
        assert_eq!(given.value, 18, "{name}");
        assert_eq!(String::from_utf16_lossy(&super::super::read_text_at(&mut m, out, wide)), "C:\\t2538\\a\\one.tst");
        assert_eq!(m.read_u64_at(part), Some(out + if wide { 22 } else { 11 }));
    }
}
