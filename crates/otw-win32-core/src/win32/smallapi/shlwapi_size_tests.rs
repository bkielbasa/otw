//! The measured testdata/strbyte2909-windows.txt (#2909) replayed through
//! the functions of a 32-bit and a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api as call, both, get, put};
use super::arg_count;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::Sparse;
use crate::win32::ApiContext;

const MEASURED: &str = include_str!("testdata/strbyte2909-windows.txt");
const SHLWAPI: &str = "SHLWAPI.dll";
const OUT: u32 = 0x2_2000;
const HKCU: u32 = 0x8000_0001;
const KEY: u32 = 0x2_1000;
const NAME: u32 = 0x2_1800;
const DATA: u32 = 0x2_1c00;
const UNTOUCHED: &str = "~~~~~~~~~~~~~~~~~~~~";

/// The text in quotes after `label`.
fn quoted<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    line.split_once(&format!(" {label} \""))?.1.split_once('"').map(|(text, _)| text)
}

/// The function called as its program calls it: a 64-bit one passes the
/// size in one register, a 32-bit one (but for the DWORD's) in two slots.
fn size_as(ctx: &ApiContext, m: &mut Sparse, function: &str, size: i64, room: u32) -> u32 {
    if m.1 == 8 {
        let wide = Args::new(vec![size as u64, OUT.into(), room.into()], true);
        let import = ImportName::ByName(function.into());
        return crate::win32::x64::call(ctx, m, SHLWAPI, &import, &wide, 0).unwrap().value;
    }
    let args = match arg_count(function) {
        Some(3) => vec![size as u32, OUT, room],
        _ => vec![size as u32, (size >> 32) as u32, OUT, room],
    };
    call(ctx, m, SHLWAPI, function, &args)
}

/// The user's decimal and thousands separators and grouping.
fn set_separators(ctx: &ApiContext, m: &mut Sparse, values: &[&str]) {
    put(m, KEY, "Control Panel\\International", true);
    for (name, value) in ["sDecimal", "sThousand", "sGrouping"].into_iter().zip(values) {
        put(m, NAME, name, true);
        put(m, DATA, value, true);
        let bytes = (value.len() as u32 + 1) * 2;
        assert_eq!(call(ctx, m, "ADVAPI32.dll", "RegSetKeyValueW", &[HKCU, KEY, NAME, 1, DATA, bytes]), 0);
    }
}

#[test]
fn every_measured_size_reads_as_on_windows() {
    let _drive = TestDir::drive("strbyte2909");
    for (ctx, mut m) in both() {
        // en-US's to begin with, whatever the run before left.
        set_separators(&ctx, &mut m, &[".", ",", "3;0"]);
        for line in MEASURED.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words[0] {
                "locale" => set_separators(&ctx, &mut m, &words[2..]),
                "n" => {
                    let size: i64 = words[1].parse().unwrap();
                    let mut cases = vec![("StrFormatByteSizeW", "W"), ("StrFormatByteSize64A", "A64")];
                    if quoted(line, "A").is_some() {
                        cases.push(("StrFormatByteSizeA", "A"));
                    }
                    for (function, label) in cases {
                        let wide = label == "W";
                        put(&mut m, OUT, UNTOUCHED, wide);
                        assert_eq!(size_as(&ctx, &mut m, function, size, 64), OUT, "{line}");
                        assert_eq!(get(&mut m, OUT, wide), quoted(line, label).unwrap(), "{function} {line}");
                    }
                }
                "size" => {
                    let (size, room): (i64, u32) = (words[1].parse().unwrap(), words[2].parse().unwrap());
                    let errors: Vec<u32> = line.rsplit_once("error ").unwrap().1.split(' ').map(|e| e.parse().unwrap()).collect();
                    for (function, label, error) in [("StrFormatByteSizeW", "W", errors[0]), ("StrFormatByteSize64A", "A64", errors[1])] {
                        let wide = label == "W";
                        put(&mut m, OUT, UNTOUCHED, wide);
                        ctx.shared.borrow_mut().last_error = 1234;
                        assert_eq!(size_as(&ctx, &mut m, function, size, room), OUT, "{line}");
                        assert_eq!(get(&mut m, OUT, wide), quoted(line, label).unwrap(), "{function} {line}");
                        assert_eq!(ctx.shared.borrow().last_error, error, "{function} {line}");
                    }
                }
                _ => {}
            }
        }
    }
}
