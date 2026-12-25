//! `_pipe` (#2083): GLib's g_spawn makes its helper's pipes with it and
//! GIMP its plug-ins'. Two descriptors, read end first, that carry what
//! is written; inheritable handles unless `_O_NOINHERIT`; the text mode
//! asked for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{x64, Sparse};
use crate::win32::{kobj, ApiContext, GuestMemory};

const O_BINARY: u64 = 0x8000;
const O_TEXT: u64 = 0x4000;
const O_NOINHERIT: u64 = 0x80;
const FDS: u32 = 0x1000;
const BUF: u32 = 0x2000;
const INFO: u32 = 0x3000;

fn process() -> (ApiContext, Sparse) {
    let (ctx, memory) = x64();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    (ctx, memory)
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let count = crate::win32::ucrt::arg_count(name).unwrap();
    let mut all = args.to_vec();
    all.resize(all.len().max(count), 0);
    crate::win32::ucrt::call(ctx, memory, name, &all).unwrap().wide.unwrap()
}

fn kernel(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    super::kernel(ctx, memory, name, args)
}

/// `_pipe(FDS, 4096, textmode)`: its result and the two descriptors.
fn pipe(ctx: &ApiContext, memory: &mut Sparse, textmode: u64) -> (u64, [u32; 2]) {
    memory.write_bytes(FDS, &[0xCC; 8]).unwrap();
    let result = call(ctx, memory, "_pipe", &[u64::from(FDS), 4096, textmode]);
    (result, [memory.read_u32(FDS).unwrap(), memory.read_u32(FDS + 4).unwrap()])
}

/// Whether the handle of descriptor `fd` is inherited (HANDLE_FLAG_INHERIT).
fn inherited(ctx: &ApiContext, memory: &mut Sparse, fd: u32) -> bool {
    let handle = call(ctx, memory, "_get_osfhandle", &[u64::from(fd)]) as u32;
    assert_eq!(kernel(ctx, memory, "GetHandleInformation", &[handle, INFO]), 1);
    memory.read_u32(INFO).unwrap() & 1 != 0
}

#[test]
fn a_pipe_is_two_descriptors_and_carries_what_is_written() {
    let (ctx, mut m) = process();
    assert_eq!(crate::win32::ucrt::arg_count("_pipe"), Some(3));
    let (result, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert_eq!(result, 0);
    assert!(read >= 3 && write >= 3 && read != write, "{read} {write}");
    m.write_bytes(BUF, b"plug-in").unwrap();
    assert_eq!(call(&ctx, &mut m, "_write", &[u64::from(write), u64::from(BUF), 7]), 7);
    m.write_bytes(BUF, &[0; 7]).unwrap();
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 7]), 7);
    assert_eq!(m.read_bytes(BUF, 7).unwrap(), b"plug-in");
    // The write end closed: the end of the data.
    assert_eq!(call(&ctx, &mut m, "_close", &[u64::from(write)]), 0);
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 7]), 0);
    assert_eq!(call(&ctx, &mut m, "_close", &[u64::from(read)]), 0);
}

#[test]
fn a_pipes_handles_are_inherited_unless_noinherit() {
    let (ctx, mut m) = process();
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert!(inherited(&ctx, &mut m, read) && inherited(&ctx, &mut m, write));
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY | O_NOINHERIT);
    assert!(!inherited(&ctx, &mut m, read) && !inherited(&ctx, &mut m, write));
}

#[test]
fn a_pipes_descriptors_are_in_the_text_mode_asked_for() {
    let (ctx, mut m) = process();
    // _setmode answers the mode it replaces.
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(read), O_TEXT]), O_BINARY);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(write), O_TEXT]), O_BINARY);
    let (_, [read, _]) = pipe(&ctx, &mut m, O_TEXT);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(read), O_BINARY]), O_TEXT);
}

#[test]
fn a_pipe_without_its_array_is_einval() {
    let (ctx, mut m) = process();
    assert_eq!(call(&ctx, &mut m, "_pipe", &[0, 4096, O_BINARY]) as i32, -1);
    let at = call(&ctx, &mut m, "_errno", &[]) as u32;
    assert_eq!(m.read_u32(at).unwrap(), 22);
}
