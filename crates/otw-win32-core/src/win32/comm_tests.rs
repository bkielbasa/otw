//! The Comm functions on handles that are no serial port, against
//! Windows Server 2025 and 2022 (`comm1999.c`, the same on both, 32- and
//! 64-bit; #1999).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
#[allow(unused_imports)]
use crate::win32::GuestMemory as _;

const WINDOWS: &str = include_str!("testdata/comm1999-windows.txt");
const DCB: u32 = 0x0002_0000;
const OUT: u32 = 0x0002_1000;
const TEXT: u32 = 0x0002_2000;

/// The (function, returned, error) lines of the section about `handle`.
fn measured(handle: &str) -> Vec<(String, u32, u32)> {
    let section = WINDOWS.split("== ").find(|s| s.starts_with(&format!("{handle} type="))).unwrap();
    section
        .lines()
        .filter_map(|line| {
            let (call, rest) = line.split_once("): ")?;
            let (value, error) = rest.split_once(" error=")?;
            Some((call.split('(').next()?.to_string(), value.parse().ok()?, error.parse().ok()?))
        })
        .collect()
}

fn call(ctx: &ApiContext, memory: &mut Sparse, x64: bool, name: &str, args: &[u32]) -> u32 {
    let import = ImportName::ByName(name.into());
    let args = if x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn comm_functions_fail_for_handles_that_are_no_serial_port_as_windows() {
    for x64 in [false, true] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("comm1999-{x64}"));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let wide = |memory: &mut Sparse, text: &str| {
            crate::win32::unicode::write_wide(memory, TEXT, &text.encode_utf16().collect::<Vec<_>>(), true);
            TEXT
        };
        let file = wide(&mut memory, "C:\\comm.tmp");
        let file = call(&ctx, &mut memory, x64, "CreateFileW", &[file, 0xC000_0000, 0, 0, 2, 0x80, 0]);
        let nul = wide(&mut memory, "NUL");
        let nul = call(&ctx, &mut memory, x64, "CreateFileW", &[nul, 0xC000_0000, 3, 0, 3, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, x64, "CreatePipe", &[OUT, OUT + 8, 0, 0]), 1);
        let (read, write) = (memory.read_ptr(OUT).unwrap() as u32, memory.read_ptr(OUT + 8).unwrap() as u32);
        for (name, handle) in [("disk file", file), ("NUL", nul), ("pipe read end", read), ("pipe write end", write), ("INVALID_HANDLE_VALUE", u32::MAX), ("NULL", 0)] {
            let answers = measured(name);
            assert_eq!(answers.len(), 16, "{name}");
            for (function, returned, error) in answers {
                let _ = memory.write_bytes(DCB, &[0xAB; DCB_SIZE]);
                let rest: &[u32] = match function.as_str() {
                    "SetCommBreak" | "ClearCommBreak" => &[],
                    "ClearCommError" => &[OUT, OUT + 8],
                    "SetupComm" => &[4096, 4096],
                    "GetCommState" | "SetCommState" => &[DCB],
                    _ => &[OUT],
                };
                let args: Vec<u32> = [handle].into_iter().chain(rest.iter().copied()).collect();
                assert_eq!(call(&ctx, &mut memory, x64, &function, &args), returned, "{function} of {name}");
                assert_eq!(ctx.shared.borrow().last_error, error, "{function} of {name}, x64 {x64}");
                if function == "GetCommState" {
                    assert_eq!(memory.read_u32(DCB + 4), Some(0), "the DCB's BaudRate cleared");
                }
            }
        }
    }
}
