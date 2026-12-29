//! StrFormatByteSizeEx (#2911) against what Windows answered to
//! `scripts/windows-oracle/start2911.c`, in a 32-bit program and in a
//! 64-bit one whose buffer is above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{unicode, ApiContext, GuestMemory};

const MEASURED: &str = include_str!("testdata/start2911-size-windows.txt");

/// The HRESULT and the buffer's text, "zz" before the call.
fn format(x64: bool, size: u64, flags: u64, room: u64) -> (u32, String) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let (mut high, mut low) = (High::new(), Sparse::new(4));
    let (memory, at): (&mut dyn GuestMemory, u64) = if x64 { (&mut high, 0x8_0000_0000) } else { (&mut low, 0x5000) };
    unicode::write_wide_at(memory, at, &[0x7A, 0x7A], true);
    let args = if x64 { vec![size, flags, at, room] } else { vec![size & 0xFFFF_FFFF, size >> 32, flags, at, room] };
    let mut call = |dll: &str, name: &str, args: Vec<u64>| {
        let name = ImportName::ByName(name.into());
        SystemCalls::call(&ctx, memory, dll, &name, &Args::new(args, x64), 0).expect("handled").value
    };
    call("KERNEL32.dll", "SetLastError", vec![0xBEEF]);
    let answer = call("SHLWAPI.dll", "StrFormatByteSizeEx", args);
    assert_eq!(call("KERNEL32.dll", "GetLastError", vec![]), 0xBEEF);
    (answer,String::from_utf16_lossy(&unicode::read_wstr_at(memory, at)))
}

#[test]
fn a_size_is_rounded_or_cut_off_to_three_digits_as_on_windows() {
    for x64 in [false, true] {
        let mut calls = 0;
        for line in MEASURED.lines().filter(|line| !line.starts_with('#')) {
            let (call, answer) = line.split_once(": ").unwrap();
            let words: Vec<&str> = call.split(' ').collect();
            let number = |at: usize| words[at].parse::<u64>().unwrap();
            let (size, flags, room) = match words[0] {
                "size" => (number(1), number(3), 64),
                "flags" => (2047, number(1), 64),
                "room" => (2047, 2, number(1)),
                _ => (532, 2, number(2)),
            };
            let (hr, text) = answer.split_once(" [").unwrap();
            let expected = (u32::from_str_radix(hr, 16).unwrap(), text.split(']').next().unwrap().to_owned());
            assert_eq!(format(x64, size, flags, room), expected, "x64 {x64}: {line}");
            calls += 1;
        }
        assert_eq!(calls, 46);
        // (With no room there is nothing written.)
        assert_eq!(format(x64, 2047, 2, 0), (0x8007_0057, "zz".to_owned()));
    }
}
