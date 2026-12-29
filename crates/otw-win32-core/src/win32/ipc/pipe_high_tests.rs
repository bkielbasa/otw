//! A 64-bit program's pointers to the named-pipe calls take them whole
//! (#2103): a pipe name, its SECURITY_ATTRIBUTES, the mode, the counts
//! and the buffers of the pipe calls are in the program's heap above
//! 4 GiB, many with a low half of 0 that a cut argument read as NULL.
//! Nothing is read or written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{kobj, nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const NAME: u64 = HEAP + 0x100;
const ATTRIBUTES: u64 = HEAP + 0x400;
/// Pointers whose low half is 0: a cut one is NULL.
const A: u64 = 0x9_0000_0000;
const B: u64 = 0xA_0000_0000;
const C: u64 = 0xB_0000_0000;
const D: u64 = 0xC_0000_0000;
const E: u64 = 0xD_0000_0000;
const F: u64 = 0xE_0000_0000;

const PIPE_ACCESS_DUPLEX: u64 = 3;
const PIPE_MESSAGE: u64 = 4 | 2;
const PIPE_REJECT_REMOTE_CLIENTS: u64 = 8;
const GENERIC_RW: u64 = 0xC000_0000;
const OPEN_EXISTING: u64 = 3;
const ERROR_INVALID_PARAMETER: u32 = 87;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A SECURITY_ATTRIBUTES at `at` (x64: 24 bytes, bInheritHandle at 16).
fn attributes(m: &mut High, at: u64, inherit: bool) {
    let _ = m.write_bytes_at(at, &[0; 24]);
    let _ = m.write_u32_at(at, 24);
    let _ = m.write_u32_at(at + 16, u32::from(inherit));
}

fn inheritable(ctx: &ApiContext, handle: u64) -> bool {
    let me = ctx.shared.borrow().pid;
    kobj::with(|k| k.inheritable(me).contains(&(handle as u32)))
}

fn fill(m: &mut High, at: u64) {
    let _ = m.write_u32_at(at, 0xAAAA_AAAA);
}

#[test]
fn create_and_open_a_pipe_by_names_and_attributes_above_4_gib() {
    let (ctx, mut m) = x64();
    let name: Vec<u16> = "\\\\.\\pipe\\otw2103names".encode_utf16().collect();
    unicode::write_wide_at(&mut m, NAME, &name, true);
    attributes(&mut m, ATTRIBUTES, true);
    // The server end from a W name, its handle inheritable by the
    // attributes at the whole address.
    let server = call(&ctx, &mut m, "CreateNamedPipeW", &[NAME, PIPE_ACCESS_DUPLEX, PIPE_MESSAGE, 2, 4096, 4096, 0, ATTRIBUTES]);
    assert_ne!(server, u64::MAX, "error {}", error(&ctx));
    assert!(inheritable(&ctx, server), "the server end is inheritable");
    // Without the attributes: not (the same pipe, another instance).
    let plain = call(&ctx, &mut m, "CreateNamedPipeW", &[NAME, PIPE_ACCESS_DUPLEX, PIPE_MESSAGE, 2, 4096, 4096, 0, 0]);
    assert_ne!(plain, u64::MAX, "error {}", error(&ctx));
    assert!(!inheritable(&ctx, plain));
    // An ANSI name at a whole address with a low half of 0, waited for,
    // then opened with inheriting attributes.
    let ansi = A;
    let mut bytes = b"\\\\.\\pipe\\otw2103names".to_vec();
    bytes.push(0);
    let _ = m.write_bytes_at(ansi, &bytes);
    assert_eq!(call(&ctx, &mut m, "WaitNamedPipeA", &[ansi, 0]), 1, "a server listens");
    let wide_wait = call(&ctx, &mut m, "WaitNamedPipeW", &[NAME, 0]);
    assert_eq!(wide_wait, 1);
    attributes(&mut m, B, true);
    let client = call(&ctx, &mut m, "CreateFileA", &[ansi, GENERIC_RW, 0, B, OPEN_EXISTING, 0, 0]);
    assert_ne!(client, u64::MAX, "error {}", error(&ctx));
    assert!(inheritable(&ctx, client), "the client end is inheritable");
    let other = call(&ctx, &mut m, "CreateFileW", &[NAME, GENERIC_RW, 0, 0, OPEN_EXISTING, 0, 0]);
    assert_ne!(other, u64::MAX, "error {}", error(&ctx));
    assert!(!inheritable(&ctx, other));
    // The name of a pipe nobody serves, above 4 GiB: not found.
    let mut missing = b"\\\\.\\pipe\\otw2103none".to_vec();
    missing.push(0);
    let _ = m.write_bytes_at(C, &missing);
    assert_eq!(call(&ctx, &mut m, "CreateFileA", &[C, GENERIC_RW, 0, 0, OPEN_EXISTING, 0, 0]), u64::MAX);
    assert_eq!(error(&ctx), 2);
    // GetHandleInformation's flags go to the whole address.
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "GetHandleInformation", &[client, D]), 1);
    assert_eq!(m.read_u32_at(D), Some(1), "inheritable");
    low_half_untouched(&m);
}

#[test]
fn the_pipe_state_and_info_calls_read_and_write_their_pointers_whole() {
    let (ctx, mut m) = x64();
    let name: Vec<u16> = "\\\\.\\pipe\\otw2103state".encode_utf16().collect();
    unicode::write_wide_at(&mut m, NAME, &name, true);
    let server = call(&ctx, &mut m, "CreateNamedPipeW", &[NAME, PIPE_ACCESS_DUPLEX, PIPE_MESSAGE, 1, 8192, 4096, 0, 0]);
    let client = call(&ctx, &mut m, "CreateFileW", &[NAME, GENERIC_RW, 0, 0, OPEN_EXISTING, 0, 0]);
    assert_ne!(client, u64::MAX, "error {}", error(&ctx));
    // GetNamedPipeInfo: flags, out size, in size, instances; every out
    // with a low half of 0.
    for at in [A, B, C, D] {
        fill(&mut m, at);
    }
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeInfo", &[server, A, B, C, D]), 1);
    assert_eq!(m.read_u32_at(A), Some(1 | 4), "server end, message pipe");
    assert_eq!(m.read_u32_at(B), Some(8192));
    assert_eq!(m.read_u32_at(C), Some(4096));
    assert_eq!(m.read_u32_at(D), Some(1));
    // GetNamedPipeHandleState: the state and the instances.
    fill(&mut m, A);
    fill(&mut m, B);
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeHandleStateW", &[client, A, B, 0, 0, 0, 0]), 1);
    assert_eq!(m.read_u32_at(A), Some(0), "a client opens in byte read mode");
    assert_eq!(m.read_u32_at(B), Some(1));
    // The collection count (a remote client's) at a whole address that is
    // not NULL is refused, as at a low one.
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeHandleStateW", &[client, 0, 0, E, 0, 0, 0]), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    // SetNamedPipeHandleState: the mode read from the whole address, the
    // collection pointers refused as NULL-or-not whole.
    let _ = m.write_u32_at(E, 1);
    assert_eq!(call(&ctx, &mut m, "SetNamedPipeHandleState", &[client, E, 0, 0]), 1, "error {}", error(&ctx));
    fill(&mut m, A);
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeHandleStateW", &[client, A, 0, 0, 0, 0, 0]), 1);
    assert_eq!(m.read_u32_at(A), Some(1), "no-wait now");
    assert_eq!(call(&ctx, &mut m, "SetNamedPipeHandleState", &[client, 0, F, 0]), 0, "a collection count at a pointer with a low half of 0 is not NULL");
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    assert_eq!(call(&ctx, &mut m, "SetNamedPipeHandleState", &[client, 0, 0, F]), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    // PIPE_REJECT_REMOTE_CLIENTS shows at whole out pointers on both ends (#2186).
    let local: Vec<u16> = "\\\\.\\pipe\\otw2186high".encode_utf16().collect();
    unicode::write_wide_at(&mut m, NAME + 0x80, &local, true);
    let local_srv = call(&ctx, &mut m, "CreateNamedPipeW", &[NAME + 0x80, PIPE_ACCESS_DUPLEX, PIPE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS, 1, 2048, 1024, 0, 0]);
    let local_cli = call(&ctx, &mut m, "CreateFileW", &[NAME + 0x80, GENERIC_RW, 0, 0, OPEN_EXISTING, 0, 0]);
    assert_ne!(local_cli, u64::MAX);
    fill(&mut m, A);
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeInfo", &[local_srv, A, 0, 0, 0]), 1);
    assert_eq!(m.read_u32_at(A), Some(1 | 4 | 8));
    fill(&mut m, B);
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeInfo", &[local_cli, B, 0, 0, 0]), 1);
    assert_eq!(m.read_u32_at(B), Some(4 | 8));
    low_half_untouched(&m);
}

#[test]
fn peek_read_and_write_use_buffers_and_counts_above_4_gib() {
    let (ctx, mut m) = x64();
    let name: Vec<u16> = "\\\\.\\pipe\\otw2103data".encode_utf16().collect();
    unicode::write_wide_at(&mut m, NAME, &name, true);
    let server = call(&ctx, &mut m, "CreateNamedPipeW", &[NAME, PIPE_ACCESS_DUPLEX, PIPE_MESSAGE, 1, 4096, 4096, 0, 0]);
    let client = call(&ctx, &mut m, "CreateFileW", &[NAME, GENERIC_RW, 0, 0, OPEN_EXISTING, 0, 0]);
    assert_ne!(client, u64::MAX, "error {}", error(&ctx));
    // The client writes "hello"; its count lands at the whole address.
    let _ = m.write_bytes_at(A, b"hello");
    fill(&mut m, B);
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[client, A, 5, B, 0]), 1);
    assert_eq!(m.read_u32_at(B), Some(5));
    // The server peeks: the bytes, the read count, what is available and
    // what is left of the message, each at its own whole address.
    for at in [D, E, F, HEAP + 0x1_0000_0000] {
        fill(&mut m, at);
    }
    assert_eq!(call(&ctx, &mut m, "PeekNamedPipe", &[server, C, 16, D, E, F]), 1);
    assert_eq!(m.read_bytes_at(C, 5).unwrap(), b"hello");
    assert_eq!(m.read_u32_at(D), Some(5));
    assert_eq!(m.read_u32_at(E), Some(5));
    assert_eq!(m.read_u32_at(F), Some(0));
    // A peek with only the count asked for: the others NULL.
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "PeekNamedPipe", &[server, 0, 0, 0, E, 0]), 1);
    // The server reads it whole, then answers.
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[server, F, 16, D, 0]), 1);
    assert_eq!(m.read_bytes_at(F, 5).unwrap(), b"hello");
    assert_eq!(m.read_u32_at(D), Some(5));
    low_half_untouched(&m);
}
