//! GetFileMUIInfo of files made here, with and without a "MUI" resource
//! laid out as those the probe read, against what Windows printed
//! (`testdata/kern2260-windows.txt`, #2260).

use super::super::peresources::tests::{cases, line, Base};
use super::super::testing::{api, both, put, Sparse};
use super::*;

const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const PATH: u32 = 0x1_0000;
const INFO: u32 = 0x1_1000;
const ROOM: u32 = 0x1_8000;

fn windows(case: &str) -> &'static str {
    let start = format!("mui {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("{case}"))
}

struct Asked {
    said: String,
    size: u32,
}

/// The call with `room` said for the structure (none: no structure).
fn ask(ctx: &ApiContext, m: &mut Sparse, flags: u32, path: &str, room: u32, info: Option<u32>) -> Asked {
    put(m, PATH, path, true);
    m.write_bytes(INFO, &[0; 0x100]).unwrap();
    m.write_u32(INFO, info.unwrap_or(0)).unwrap();
    m.write_u32(INFO + 4, 0x100).unwrap();
    m.write_u32(ROOM, room).unwrap();
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let value = api(ctx, m, "KERNEL32.dll", "GetFileMUIInfo", &[flags, PATH, if info.is_some() { INFO } else { 0 }, ROOM]);
    Asked { said: format!("{value} error {}", ctx.shared.borrow().last_error), size: m.read_u32(ROOM).unwrap() }
}

fn image() -> Vec<u8> {
    Base::of(line(cases()[0], "built")).build()
}

/// A "MUI" resource: a main file's (its language "en-US", its last
/// resort's "pl-PL") or a satellite's.
fn mui(main: bool) -> Vec<u8> {
    let mut data = vec![0u8; 0xA0];
    let mut set = |at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    set(0, SIGNATURE);
    set(4, 0xA0);
    set(RESOURCE_TYPE, if main { 0x11 } else { 0x12 });
    set(RESOURCE_LANGUAGE, 0x84);
    set(RESOURCE_LANGUAGE + 4, 12);
    if main {
        set(RESOURCE_LAST_RESORT, 0x90);
        set(RESOURCE_LAST_RESORT + 4, 12);
    }
    data[RESOURCE_SERVICE_CHECKSUM..RESOURCE_SERVICE_CHECKSUM + 16].fill(0x11);
    data[RESOURCE_CHECKSUM..RESOURCE_CHECKSUM + 16].fill(0x22);
    for (at, text) in [(0x84, "en-US"), (0x90, "pl-PL")] {
        for (i, unit) in text.encode_utf16().enumerate() {
            data[at + i * 2..at + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
    }
    data
}

fn with_mui(main: bool) -> Vec<u8> {
    let file = image();
    let mut resources = peresources::read(&file).unwrap();
    resources.set(Id::Name("MUI".encode_utf16().collect()), Id::Number(1), 0x409, mui(main));
    peresources::write(&file, &resources).unwrap()
}

#[test]
fn a_file_without_the_resource_is_neither() {
    let drive = crate::win32::crt::TestDir::drive("mui2260");
    std::fs::write(drive.join("k.exe"), image()).unwrap();
    std::fs::write(drive.join("k.txt"), b"no image").unwrap();
    for (ctx, mut m) in both() {
        let own = "C:\\k.exe";
        for flags in [1, 2, 4, 7, 0, 8] {
            let asked = ask(&ctx, &mut m, flags, own, 0x4000, Some(0x4000));
            let kind = m.read_u32(INFO + 8).unwrap();
            assert_eq!(format!("{} size {:X} type {kind:X}", asked.said, asked.size), windows(&format!("own flags {flags:X}")));
        }
        let size = ask(&ctx, &mut m, 1, own, 0, None);
        assert_eq!(format!("{} size {:X}", size.said, size.size), windows("own size"));
        let small = ask(&ctx, &mut m, 1, own, 0, Some(0x4000));
        assert_eq!(format!("{} size {:X}", small.said, small.size), windows("own small"));
        assert_eq!(ask(&ctx, &mut m, 1, own, 0x4000, Some(4)).said, windows("own struct 4"));
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GetFileMUIInfo", &[1, PATH, INFO, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
        // "mui 4 flags 1: 0 error 193 size 0"
        let text = ask(&ctx, &mut m, 1, "C:\\k.txt", 0x4000, Some(0x4000));
        assert_eq!((text.said.as_str(), text.size), ("0 error 193", 0));
        assert_eq!(ask(&ctx, &mut m, 1, "C:\\none.exe", 0x4000, Some(0x4000)).said, "0 error 2");
    }
}

#[test]
fn the_resource_says_what_the_file_is() {
    let drive = crate::win32::crt::TestDir::drive("muires2260");
    for (main, kind, language) in [(true, 2, "pl-PL"), (false, 4, "en-US")] {
        std::fs::write(drive.join("k.dll"), with_mui(main)).unwrap();
        for (ctx, mut m) in both() {
            // As "mui 0 flags 1", "2", "4" and "7" have them: what is not
            // asked for is not written, the size stays.
            for flags in [1, 2, 4, 7] {
                let asked = ask(&ctx, &mut m, flags, "C:\\k.dll", 0x4000, Some(0x4000));
                assert_eq!((asked.said.as_str(), asked.size), ("1 error 0", 0x4000), "{flags}");
                assert_eq!(m.read_u32(INFO + 8), Some(if flags & 1 != 0 { kind } else { 0 }));
                let sums = m.read_bytes(INFO + 0xC, 32).unwrap();
                let wanted = if flags & 2 != 0 { [[0x22; 16], [0x11; 16]].concat() } else { vec![0; 32] };
                assert_eq!(sums, wanted, "{flags}");
                assert_eq!(m.read_u32(INFO + 0x2C), Some(if flags & 4 != 0 { 0x48 } else { 0 }));
                assert_eq!(super::super::testing::get(&mut m, INFO + 0x48, true), if flags & 4 != 0 { language } else { "" });
            }
            // The name's room is asked for too.
            let size = ask(&ctx, &mut m, 7, "C:\\k.dll", 0, None);
            assert_eq!((size.said.as_str(), size.size), ("1 error 0", 0x54));
            let small = ask(&ctx, &mut m, 7, "C:\\k.dll", 0x50, Some(0x50));
            assert_eq!((small.said.as_str(), small.size), ("0 error 122", 0x54));
            // The types of the resources: not done.
            assert_eq!(ask(&ctx, &mut m, 8, "C:\\k.dll", 0x4000, Some(0x4000)).said, "0 error 50");
        }
    }
}
