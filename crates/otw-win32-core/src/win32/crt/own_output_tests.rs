//! Copies of OTW's own output and of the NUL device are handles of their
//! own (#1894). The MSYS2 runtime's bash, run by the headless runner (no
//! console: the standard values -11 and -12 are OTW's output), keeps its
//! output while a redirection holds: `echo hi >/dev/null` copies it
//! (DuplicateHandle of -11), closes the value, makes /dev/null the
//! standard output (SetStdHandle) and later copies the copy back. The
//! copy was the value itself, closed with it, and every later write
//! failed ("10: Bad file descriptor", "write error").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const OUT: u32 = 0x2000;
const BUFFER: u32 = 0x2100;
const WRITTEN: u32 = 0x2200;
const ME: u64 = u64::MAX;
const STD_OUTPUT: u64 = 0xFFFF_FFFF_FFFF_FFF5;

/// `name` as a 64-bit program calls it (the standard values taken as
/// the program's calls take them).
fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let args = Args::new(args.to_vec(), true);
    let outcome = SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn duplicate(ctx: &ApiContext, memory: &mut Sparse, handle: u64) -> u64 {
    memory.write_bytes(OUT, &[0; 8]).unwrap();
    assert_eq!(call(ctx, memory, "DuplicateHandle", &[ME, handle, ME, u64::from(OUT), 0, 0, 2]), 1, "DuplicateHandle({handle:#x})");
    memory.read_ptr(OUT).unwrap()
}

fn write(ctx: &ApiContext, memory: &mut Sparse, handle: u64) -> (u64, u32) {
    memory.write_bytes(BUFFER, b"x").unwrap();
    memory.write_bytes(WRITTEN, &[0; 4]).unwrap();
    let done = call(ctx, memory, "WriteFile", &[handle, u64::from(BUFFER), 1, u64::from(WRITTEN), 0]);
    (done, memory.read_u32(WRITTEN).unwrap())
}

fn x64() -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, Sparse::new(8))
}

#[test]
fn a_copy_of_the_standard_output_outlives_the_value_closed_and_replaced() {
    let (ctx, mut memory) = x64();
    // `exec 10>&1`
    let saved = duplicate(&ctx, &mut memory, STD_OUTPUT);
    assert!(saved != 0 && saved != STD_OUTPUT, "a handle of its own: {saved:#x}");
    // `exec 1>/dev/null`: the value closed, NUL in its place.
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[STD_OUTPUT]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetStdHandle", &[STD_OUTPUT]), 0);
    let nul = u64::from(super::register_null_device(&ctx).unwrap());
    assert_eq!(call(&ctx, &mut memory, "SetStdHandle", &[STD_OUTPUT, nul]), 1);
    assert_eq!(write(&ctx, &mut memory, STD_OUTPUT), (1, 1), "to NUL");
    // `exec 1>&10 10>&-`: the copy copied back, the copy closed.
    let back = duplicate(&ctx, &mut memory, saved);
    assert!(back != saved && back != 0, "a copy's copy is a handle of its own: {back:#x}");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[nul]), 1);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[saved]), 1);
    assert_eq!(call(&ctx, &mut memory, "SetStdHandle", &[STD_OUTPUT, back]), 1);
    assert_eq!(write(&ctx, &mut memory, back), (1, 1));
    assert_eq!(write(&ctx, &mut memory, STD_OUTPUT), (1, 1));
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[back]), 1);
    assert_eq!(write(&ctx, &mut memory, back).0, 0, "closed");
}

#[test]
fn a_copy_of_the_nul_device_is_a_handle_of_its_own() {
    let (ctx, mut memory) = x64();
    let nul = u64::from(super::register_null_device(&ctx).unwrap());
    let copy = duplicate(&ctx, &mut memory, nul);
    assert_ne!(copy, nul);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[nul]), 1);
    assert_eq!(write(&ctx, &mut memory, copy), (1, 1), "the copy still writes");
}

#[test]
fn closing_a_copy_with_duplicate_close_source_closes_the_value() {
    let (ctx, mut memory) = x64();
    memory.write_bytes(OUT, &[0; 8]).unwrap();
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[ME, STD_OUTPUT, ME, u64::from(OUT), 0, 0, 3]), 1);
    let copy = memory.read_ptr(OUT).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetStdHandle", &[STD_OUTPUT]), 0, "DUPLICATE_CLOSE_SOURCE closed it");
    assert_eq!(write(&ctx, &mut memory, copy), (1, 1));
}

#[test]
fn a_child_that_gets_a_copy_of_the_output_by_number_writes_there_too() {
    // (The MSYS2 runtime's children inherit its descriptors' handles.)
    let (parent, mut memory) = x64();
    let copy = duplicate(&parent, &mut memory, STD_OUTPUT) as u32;
    let nul = super::register_null_device(&parent).unwrap();
    let (child, _) = x64();
    for handle in [copy, nul] {
        let record = super::null_device_record(&parent, handle).unwrap();
        super::inherit_null_device(&mut child.shared.borrow_mut(), handle, record);
        assert!(super::is_null_handle(&child, handle), "{handle:#x} is a character device there too");
    }
    assert_eq!(super::own_output_of(&child, copy), Some(1));
    assert_eq!(super::own_output_of(&child, nul), None, "NUL stays NUL");
}
