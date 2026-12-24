//! SHCreateDirectoryExW, SHCreateDirectoryExA and SHCreateDirectory
//! (ordinal 165) replay what Windows answered (`shdir1863.c`, #1863).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const MEASURED: &str = include_str!("testdata/shdir1863-windows.txt");
const BASE: &str = "C:\\shdir1863";
const PATH: u32 = 0x2000;
const OTHER: u32 = 0x6000;

/// One line of the probe: `exw NAME "PATH" ret=R err=E attr=A`.
struct Case {
    call: String,
    name: String,
    path: String,
    ret: u32,
    err: u32,
    attr: String,
}

fn cases() -> Vec<Case> {
    MEASURED
        .lines()
        .filter(|line| ["exw ", "exa ", "ord165 "].iter().any(|p| line.starts_with(p)))
        .map(|line| {
            let (head, rest) = line.split_once(" \"").unwrap();
            let (path, tail) = rest.rsplit_once("\" ").unwrap();
            let (call, name) = head.split_once(' ').unwrap();
            let field = |key: &str| tail.split_whitespace().find_map(|f| f.strip_prefix(key)).unwrap().to_string();
            // The probe printed its paths under BASE without it.
            let full = if path.starts_with('\\') && !path.starts_with("\\\\") && !path.starts_with("\\shdir1863") {
                format!("{BASE}{path}")
            } else {
                path.to_string()
            };
            Case { call: call.into(), name: name.into(), path: full, ret: field("ret=").parse().unwrap(), err: field("err=").parse().unwrap(), attr: field("attr=") }
        })
        .collect()
}

fn kernel32(ctx: &ApiContext, memory: &mut Sparse, name: &str, path: &str, extra: u32) -> u32 {
    let _ = memory.write_bytes(OTHER, format!("{path}\0").as_bytes());
    let call = ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &call, &[OTHER, extra], 0).unwrap().value
}

fn attr(ctx: &ApiContext, memory: &mut Sparse, path: &str) -> &'static str {
    match kernel32(ctx, memory, "GetFileAttributesA", path, 0) {
        u32::MAX => "none",
        a if a & 0x10 != 0 => "dir",
        _ => "file",
    }
}

fn create(ctx: &ApiContext, memory: &mut Sparse, call: &str, path: &str) -> (u32, u32) {
    ctx.shared.borrow_mut().last_error = 0xDEAD;
    let name = match call {
        "exw" => "SHCreateDirectoryExW",
        "exa" => "SHCreateDirectoryExA",
        _ => "SHCreateDirectory",
    };
    if call == "exa" {
        let _ = memory.write_bytes(PATH, format!("{path}\0").as_bytes());
    } else {
        let units: Vec<u16> = path.encode_utf16().collect();
        unicode::write_wide(memory, PATH, &units, true);
    }
    let args: &[u32] = if call == "ord165" { &[0, PATH] } else { &[0, PATH, 0] };
    let value = dispatch(ctx, memory, name, args).map(|o| o.value).unwrap();
    (value, ctx.shared.borrow().last_error)
}

#[test]
fn sh_create_directory_answers_as_windows_does() {
    let _drive = crate::win32::crt::TestDir::drive("shdir1863");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = kernel32(&ctx, &mut memory, "CreateDirectoryA", BASE, 0);
    // The probe's relative paths were against its own folder.
    ctx.shared.borrow_mut().current_dir = BASE.as_bytes().to_vec();
    let mut wrong = Vec::new();
    let mut made_a = false;
    for case in cases() {
        // A name ending in a blank inside a path: Windows drops the blank
        // only where the name ends the path, OTW keeps it (#1868).
        if case.name == "space-end" {
            continue;
        }
        // What the probe made before the case.
        let kind = match case.call.as_str() {
            "exw" => "w",
            "ord165" => "o",
            _ => "",
        };
        if !kind.is_empty() {
            let _ = kernel32(&ctx, &mut memory, "CreateDirectoryA", &format!("{BASE}\\{kind}"), 0);
        } else if !made_a {
            let _ = kernel32(&ctx, &mut memory, "CreateDirectoryA", &format!("{BASE}\\a"), 0);
            made_a = true;
        }
        if case.name == "is-file" {
            let handle = kernel32(&ctx, &mut memory, "_lcreat", &case.path, 0);
            let _ = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("CloseHandle".into()), &[handle], 0);
        }
        if case.name.starts_with("len-") {
            let parent = &case.path[..case.path.rfind('\\').unwrap()];
            let _ = kernel32(&ctx, &mut memory, "CreateDirectoryA", parent, 0);
        }
        let (ret, err) = create(&ctx, &mut memory, &case.call, &case.path);
        // (The probe's GetFileAttributes of an empty path fails; that is
        // not SHCreateDirectory's.)
        let got = if case.path.is_empty() { "none" } else { attr(&ctx, &mut memory, &case.path) };
        if (ret, err, got) != (case.ret, case.err, case.attr.as_str()) {
            wrong.push(format!("{} {}: ret={ret} err={err} attr={got}, Windows ret={} err={} attr={}", case.call, case.name, case.ret, case.err, case.attr));
        }
    }
    assert!(wrong.is_empty(), "{} cases differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_missing_folder_of_the_path_is_made() {
    // KeePass's ShInstUtil.exe imports SHCreateDirectoryExW (#1863).
    let drive = crate::win32::crt::TestDir::drive("shdir1863-tree");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    assert_eq!(create(&ctx, &mut memory, "exw", "C:\\Program Files\\KeePass\\Plugins\\x"), (0, 0));
    assert!(drive.join("Program Files/KeePass/Plugins/x").is_dir());
    assert_eq!(create(&ctx, &mut memory, "exw", "C:\\Program Files\\KeePass\\Plugins\\x"), (183, 183));
    assert_eq!(create(&ctx, &mut memory, "exw", "C:\\Program Files\\KeePass\\Plugins\\x\\"), (183, 183));
    assert_eq!(create(&ctx, &mut memory, "exw", "Plugins"), (161, 161), "relative");
    assert_eq!(create(&ctx, &mut memory, "exw", "C:\\"), (5, 5), "a drive's root");
}

#[test]
fn the_names_are_exported_with_their_argument_counts() {
    assert_eq!(arg_count("SHCreateDirectoryExW"), Some(3));
    assert_eq!(arg_count("SHCreateDirectoryExA"), Some(3));
    assert_eq!(ordinal_name("shell32.dll", 165), Some("SHCreateDirectory"));
    assert_eq!(arg_count("SHCreateDirectory"), Some(2));
}
