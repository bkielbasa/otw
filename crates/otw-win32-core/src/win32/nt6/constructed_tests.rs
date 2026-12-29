//! GetLocaleInfo's LOCALE_ICONSTRUCTEDLOCALE against what Windows
//! answered scripts/windows-oracle/constructed2890.c
//! (testdata/constructed2890-windows.txt, #2890). wxWidgets takes no
//! locale without an answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{call32, wide, x86};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/constructed2890-windows.txt");
const NAME: u32 = 0x1000;
const OUT: u32 = 0x2000;
const RETURN_NUMBER: u32 = 0x2000_0000;

#[test]
fn a_locale_is_constructed_as_windows_says() {
    let (ctx, mut m) = x86();
    let mut asked = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        let (how, label) = (words[0], words[1]);
        let lctype = if how == "text" { 0x7D } else { 0x7D | RETURN_NUMBER };
        let _ = m.write_u32(OUT, 0xDEAD);
        let _ = m.write_u32(0x10, 0);
        let ret = if how == "lcid" {
            let lcid = u32::from_str_radix(label, 16).unwrap();
            call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoW", &[lcid, lctype, OUT, 2])
        } else {
            let name = match label {
                "null" => 0,
                _ => {
                    let _ = m.write_bytes(NAME, &wide(if label == "empty" { "" } else { label }));
                    NAME
                }
            };
            call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoEx", &[name, lctype, OUT, if how == "text" { 16 } else { 2 }])
        };
        let value = match ret {
            0 => 0xDEAD,
            _ if how == "text" => m.read_u32(OUT).unwrap() - u32::from('0'),
            _ => m.read_u32(OUT).unwrap(),
        };
        let error = if ret == 0 { ctx.shared.borrow().last_error } else { 0 };
        assert_eq!(format!("{how} {label} ret={ret} value={value} error={error}"), line);
        asked += 1;
    }
    assert_eq!(asked, 31);
}
