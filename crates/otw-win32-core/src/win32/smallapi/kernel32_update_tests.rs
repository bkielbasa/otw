//! The three calls on files of a drive C: of the test's own, against what
//! Windows answered (`testdata/kern2260-upd-windows.txt`, #2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::peresources::tests::{cases, fnv, line, with_windows_mistakes, Base, WINDOWS};
use super::super::testing::{api, both, put, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const PATH: u32 = 0x1_0000;
// (Names, not numbers: above 0xFFFF.)
const KIND: u32 = 0x2_0000;
const NAME: u32 = 0x3_0000;
const DATA: u32 = 0x4_0000;

/// `both`, each a process of its own: the share modes are kept for all
/// processes, and other tests' have the same number and handles.
fn processes() -> [(ApiContext, Sparse); 2] {
    let processes = both();
    for (ctx, _) in &processes {
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
    }
    processes
}

/// The call's result and the last error after it, as the probe prints
/// them, and the result.
fn tried(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> (String, u32) {
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let value = api(ctx, m, K32, name, args);
    (format!("{}/{}", u32::from(value != 0), ctx.shared.borrow().last_error), value)
}

fn id(m: &mut Sparse, text: &str, va: u32) -> u32 {
    text.parse::<u16>().map_or_else(
        |_| {
            put(m, va, text, true);
            va
        },
        u32::from,
    )
}

/// One `+TYPE/NAME/LANG:SIZE`, as the probe makes the call.
fn operate(ctx: &ApiContext, m: &mut Sparse, update: u32, op: &str) -> String {
    let (what, size) = op[1..].split_once(':').unwrap_or((&op[1..], "0"));
    let parts: Vec<&str> = what.split('/').collect();
    let size = size.strip_prefix("0x").map_or_else(|| size.parse().unwrap(), |hex| u32::from_str_radix(hex, 16).unwrap());
    let (kind, name) = (id(m, parts[0], KIND), id(m, parts[1], NAME));
    let bytes: Vec<u8> = (0..size).map(|i| (u32::from(parts[1].as_bytes()[0]) + i) as u8).collect();
    m.write_bytes(DATA, &bytes).unwrap();
    let data = if op.starts_with('+') { DATA } else { 0 };
    tried(ctx, m, "UpdateResourceW", &[update, kind, name, u32::from_str_radix(parts[2], 16).unwrap(), data, size]).0
}

#[test]
fn the_calls_answer_as_windows_and_leave_its_file() {
    for (ctx, mut m) in processes() {
        let drive = crate::win32::crt::TestDir::drive("update2260");
        let file = drive.join("k.dll");
        put(&mut m, PATH, "C:\\k.dll", true);
        // (A case of each kind; every case's bytes are peresources' test.)
        for name in cases().into_iter().filter(|name| ["new32", "relocpage64", "deleteflag", "order", "sizes", "twice", "absent", "nodata", "zero", "middleagain", "shrinklast"].contains(name)) {
            let base = Base::of(line(name, "built"));
            std::fs::write(&file, base.build()).unwrap();
            let mut update = 0;
            let mut printed: Vec<String> = Vec::new();
            for word in line(name, "ops").split(' ') {
                let answer = match word.split_once('=').map_or(word, |(call, _)| call) {
                    "begin" => {
                        let (answer, handle) = tried(&ctx, &mut m, "BeginUpdateResourceW", &[PATH, base.field("del")]);
                        update = handle;
                        format!("begin={answer}")
                    }
                    "end" => format!("end={}", tried(&ctx, &mut m, "EndUpdateResourceW", &[update, 0]).0),
                    "|" => {
                        update = tried(&ctx, &mut m, "BeginUpdateResourceW", &[PATH, 0]).1;
                        "|".into()
                    }
                    op => {
                        let op = word.rsplit_once('=').map_or(op, |(op, _)| op);
                        format!("{op}={}", operate(&ctx, &mut m, update, op))
                    }
                };
                printed.push(answer);
            }
            assert_eq!(printed.join(" "), line(name, "ops"), "{name}");
            let mut after = std::fs::read(&file).unwrap();
            with_windows_mistakes(name, &mut after);
            let wanted: Vec<&str> = line(name, "size").split(' ').collect();
            assert_eq!(format!("{:X} {:08X}", after.len(), fnv(&after)), format!("{} {}", wanted[0], wanted[4]), "{name}");
        }
    }
}

fn windows(case: &str) -> &'static str {
    let start = format!("err {case} ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("{case}"))
}

#[test]
fn begin_refuses_what_windows_refuses() {
    for (ctx, mut m) in processes() {
        let drive = crate::win32::crt::TestDir::drive("update2260-begin");
        let mut begin = |name: &str| {
            put(&mut m, PATH, &format!("C:\\{name}"), false);
            format!("begin={}", tried(&ctx, &mut m, "BeginUpdateResourceA", &[PATH, 0]).0)
        };
        let mut ne = vec![0u8; 0x400];
        ne[..2].copy_from_slice(b"MZ");
        ne[0x3C] = 0x80;
        ne[0x80..0x82].copy_from_slice(b"NE");
        for (case, bytes) in [("dos 0", &ne[..0]), ("dos 1", &ne[..1]), ("dos 400", &[0x4D; 0x400][..]), ("ne", &ne)] {
            std::fs::write(drive.join("k.dll"), bytes).unwrap();
            assert_eq!(begin("k.dll"), windows(case), "{case}");
        }
        std::fs::create_dir(drive.join("folder")).unwrap();
        assert_eq!(begin("folder"), windows("folder"));
        assert_eq!(begin("absent.dll"), "begin=0/2");
        assert_eq!(format!("begin={}", tried(&ctx, &mut m, "BeginUpdateResourceA", &[0, 0]).0), windows("noname"));
        assert_eq!(tried(&ctx, &mut m, "EndUpdateResourceA", &[0, 0]).0, "0/87");
        assert_eq!(tried(&ctx, &mut m, "UpdateResourceA", &[0, 10, 1, 0, DATA, 4]).0, "0/87");
    }
}

#[test]
fn end_says_why_the_file_was_not_written() {
    for (ctx, mut m) in processes() {
        let drive = crate::win32::crt::TestDir::drive("update2260-end");
        let file = drive.join("k.dll");
        let built = Base::of(line("new32", "built")).build();
        put(&mut m, PATH, "C:\\k.dll", true);
        let mut round = |bytes: &[u8], meanwhile: &mut dyn FnMut(&ApiContext, &mut Sparse)| {
            std::fs::write(&file, bytes).unwrap();
            let (begin, update) = tried(&ctx, &mut m, "BeginUpdateResourceW", &[PATH, 0]);
            let put = operate(&ctx, &mut m, update, "+10/2/0:2");
            meanwhile(&ctx, &mut m);
            format!("begin={begin} update={put} end={}", tried(&ctx, &mut m, "EndUpdateResourceW", &[update, 0]).0)
        };
        // MZ and PE\0\0 and nothing more.
        let mut empty = vec![0u8; 0x400];
        empty[..2].copy_from_slice(b"MZ");
        empty[0x3C] = 0x80;
        empty[0x80..0x82].copy_from_slice(b"PE");
        assert_eq!(round(&empty, &mut |_, _| ()), windows("emptype"));
        assert!(round(&built, &mut |_, _| std::fs::remove_file(&file).unwrap()).ends_with("end=0/2"));
        assert!(windows("gone").contains("end=0/2"));
        // Open for reading, shared for reading only.
        let mut open = 0;
        let answer = round(&built, &mut |ctx, m| {
            open = api(ctx, m, K32, "CreateFileW", &[PATH, 0x8000_0000, 1, 0, 3, 0, 0]);
            assert_ne!(open, u32::MAX, "error {}", ctx.shared.borrow().last_error);
        });
        assert_eq!(answer, windows("read-open"));
        assert_eq!(api(&ctx, &mut m, K32, "CloseHandle", &[open]), 1);
        assert_eq!(std::fs::read(&file).unwrap(), built, "untouched");
    }
}

#[test]
fn a_discarded_update_and_a_satellites_leave_the_file() {
    for (ctx, mut m) in processes() {
        let drive = crate::win32::crt::TestDir::drive("update2260-discard");
        let file = drive.join("k.dll.mui");
        let built = Base::of(line("new32", "built")).build();
        std::fs::write(&file, &built).unwrap();
        put(&mut m, PATH, "C:\\k.dll.mui", true);
        let update = tried(&ctx, &mut m, "BeginUpdateResourceW", &[PATH, 0]).1;
        assert_eq!(operate(&ctx, &mut m, update, "+10/2/0:2"), "1/0");
        assert_eq!(tried(&ctx, &mut m, "EndUpdateResourceW", &[update, 1]).0, "1/0");
        assert_eq!(std::fs::read(&file).unwrap(), built);
        assert_eq!(tried(&ctx, &mut m, "EndUpdateResourceW", &[update, 1]).0, "0/87", "ended");
        // A "MUI" resource of a satellite's kind (0x12, as Windows' own).
        let mut resources = super::Resources::default();
        let mui: Vec<u8> = [0xFECD_FECDu32, 0xB0, 0x10000, 0, 0x12, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        resources.set(super::Id::Name("MUI".encode_utf16().collect()), super::Id::Number(1), 0x409, mui);
        let satellite = super::peresources::write(&built, &resources).unwrap();
        std::fs::write(&file, &satellite).unwrap();
        let update = tried(&ctx, &mut m, "BeginUpdateResourceW", &[PATH, 0]).1;
        assert_eq!(operate(&ctx, &mut m, update, "+10/2/0:2"), "0/50");
        assert_eq!(tried(&ctx, &mut m, "EndUpdateResourceW", &[update, 0]).0, "1/0");
        assert_eq!(std::fs::read(&file).unwrap(), satellite);
    }
}
