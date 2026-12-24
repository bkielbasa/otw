//! GetSystemWindowsDirectoryW and A against what Windows answered
//! (crtlocale.c's `mui` round, run 51506597992,
//! testdata/mui1850-windows.txt) in a 32-bit and a 64-bit process: the
//! returns exactly, the folder OTW's C:\WINDOWS for Windows' C:\Windows
//! (the same length).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/mui1850-windows.txt");

#[test]
fn the_shared_windows_folder_is_the_windows_folder() {
    for (ctx, mut memory) in [super::super::testing::x86(), super::super::testing::x64()] {
        let x64 = ctx.shared.borrow().x64;
        let mut lines = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("GetSystemWindowsDirectory")) {
            let (call_text, expected) = line.split_once(" => ").unwrap();
            let (function, inputs) = call_text.split_once(' ').unwrap();
            let size: u64 = inputs.strip_prefix("size=").unwrap().parse().unwrap();
            let wide = function.ends_with('W');
            memory.write_bytes(0x1000, &[0xCC; 64]).unwrap();
            let import = ImportName::ByName(function.into());
            let buffer = if size == 0 { 0 } else { 0x1000 };
            let value = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &import, &Args::from_wide(&[buffer, size], x64), 0).unwrap().value;
            let expected_value: u32 = expected.split(' ').next().unwrap().strip_prefix("ret=").unwrap().parse().unwrap();
            assert_eq!(value, expected_value, "{line} ({} bits)", if x64 { 64 } else { 32 });
            let bytes = memory.read_bytes(0x1000, if wide { 28 } else { 14 }).unwrap();
            if u64::from(value) < size {
                let text: Vec<u8> = if wide { "C:\\WINDOWS".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { b"C:\\WINDOWS\0".to_vec() };
                assert_eq!(&bytes[..text.len()], text.as_slice(), "{line}");
                assert!(bytes[text.len()..].iter().all(|&b| b == 0xCC), "{line}: nothing after the NUL");
            } else {
                assert!(bytes.iter().all(|&b| b == 0xCC), "{line}: the buffer untouched");
            }
            lines += 1;
        }
        assert_eq!(lines, 12);
    }
}
