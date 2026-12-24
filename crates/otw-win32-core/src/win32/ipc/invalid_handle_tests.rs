//! A failed open of a pipe or mailslot gives INVALID_HANDLE_VALUE whole
//! (#1914): all ones in a 64-bit program's RAX, 0xFFFFFFFF in a 32-bit
//! one's EAX. Sublime Text compares CreateFileA's result with
//! 0xFFFFFFFFFFFFFFFF; zero-extended, a pipe nobody served looked open.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::ApiContext;

const NAME: u32 = 0x1000;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_PATH_NOT_FOUND: u32 = 3;

fn put(m: &mut Sparse, text: &str, wide: bool) {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().chain([0]).collect() };
    m.write_bytes(NAME, &bytes).unwrap();
}

/// A 64-bit program's call as `x64::call` answers it: RAX and the last error.
fn call64(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> (u64, u32) {
    ctx.shared.borrow_mut().last_error = 0xdead;
    let outcome = crate::win32::x64::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    (outcome.wide.unwrap_or_else(|| crate::kernel::syscall::widen(outcome.value)), ctx.shared.borrow().last_error)
}

#[test]
fn a_64_bit_open_of_a_pipe_nobody_serves_is_all_ones() {
    let (ctx, mut m) = x64();
    for (name, wide) in [("CreateFileA", false), ("CreateFileW", true)] {
        put(&mut m, &format!("\\\\.\\pipe\\otw-1914-nobody-{name}"), wide);
        // (name, GENERIC_READ | GENERIC_WRITE, share, attributes, OPEN_EXISTING, normal, template), as Sublime Text opens it.
        let got = call64(&ctx, &mut m, name, &[u64::from(NAME), 0xC000_0000, 3, 0, 3, 0x80, 0]);
        assert_eq!(got, (u64::MAX, ERROR_FILE_NOT_FOUND), "{name}");
    }
}

#[test]
fn a_64_bit_create_named_pipe_that_fails_is_all_ones() {
    let (ctx, mut m) = x64();
    put(&mut m, "\\\\.\\pipe\\otw-1914-bad-mode", true);
    // PIPE_READMODE_MESSAGE on a byte pipe.
    let got = call64(&ctx, &mut m, "CreateNamedPipeW", &[u64::from(NAME), 3, 2, 1, 512, 512, 0, 0]);
    assert_eq!(got, (u64::MAX, ERROR_INVALID_PARAMETER));
    // A first instance of a name already there.
    put(&mut m, "\\\\.\\pipe\\otw-1914-first", true);
    let (made, _) = call64(&ctx, &mut m, "CreateNamedPipeW", &[u64::from(NAME), 3 | 0x8_0000, 0, 2, 512, 512, 0, 0]);
    assert_ne!(made, u64::MAX);
    assert_eq!(call64(&ctx, &mut m, "CreateNamedPipeW", &[u64::from(NAME), 3 | 0x8_0000, 0, 2, 512, 512, 0, 0]).0, u64::MAX);
    assert_eq!(call64(&ctx, &mut m, "CloseHandle", &[made]).0, 1);
}

#[test]
fn a_64_bit_create_mailslot_that_fails_is_all_ones() {
    let (ctx, mut m) = x64();
    assert_eq!(call64(&ctx, &mut m, "CreateMailslotW", &[0, 0, 0, 0]), (u64::MAX, ERROR_PATH_NOT_FOUND));
}

#[test]
fn a_32_bit_open_of_a_pipe_nobody_serves_is_ffffffff() {
    let (ctx, mut m) = x86();
    for (name, wide) in [("CreateFileA", false), ("CreateFileW", true)] {
        put(&mut m, &format!("\\\\.\\pipe\\otw-1914-nobody32-{name}"), wide);
        ctx.shared.borrow_mut().last_error = 0xdead;
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", name, &[NAME, 0xC000_0000, 3, 0, 3, 0x80, 0]) as u32, u32::MAX, "{name}");
        assert_eq!(ctx.shared.borrow().last_error, ERROR_FILE_NOT_FOUND, "{name}");
    }
}
