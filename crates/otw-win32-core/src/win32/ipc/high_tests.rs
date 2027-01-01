//! A 64-bit program's OVERLAPPED structures above 4 GiB reach the
//! overlapped calls whole, and the completion keys and OVERLAPPED
//! pointers it gives come back whole (#1961): the 64-bit MSYS2 runtime
//! does overlapped pipe I/O with OVERLAPPEDs in its heap at 0x8_0000_0000
//! and on its stacks at 0x6_0000_0000, whose low halves are 0, and a
//! program's completion key is often a pointer to its own object there.
//! Nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const STACK: u64 = 0x6_0000_0000;
/// Completion keys that are pointers above 4 GiB.
const KEY: u64 = 0x8_1234_5678;
const POSTED_KEY: u64 = 0x7_0000_0040;

const STATUS_PENDING: u64 = 0x103;
const ERROR_OPERATION_ABORTED: u32 = 995;
const ERROR_IO_INCOMPLETE: u32 = 996;
const ERROR_IO_PENDING: u32 = 997;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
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

/// A zeroed OVERLAPPED at `at` with `event` as its hEvent.
fn overlapped(m: &mut High, at: u64, event: u64) -> u64 {
    let _ = m.write_bytes_at(at, &[0; 32]);
    let _ = m.write_u64_at(at + 24, event);
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn a_pipes_overlapped_read_completes_through_overlapped_structures_and_keys_above_4_gib() {
    let (ctx, mut m) = x64();
    let name: Vec<u16> = "\\\\.\\pipe\\otw1961high".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x100, &name, true);
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, and the client end.
    let pipe = call(&ctx, &mut m, "CreateNamedPipeW", &[HEAP + 0x100, 3 | 0x4000_0000, 0, 1, 4096, 4096, 0, 0]);
    assert_ne!(pipe, u64::MAX);
    let end = call(&ctx, &mut m, "CreateFileW", &[HEAP + 0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0]);
    assert_ne!(end, u64::MAX, "error {}", error(&ctx));
    let port = call(&ctx, &mut m, "CreateIoCompletionPort", &[end, 0, KEY, 0]);
    assert_ne!(port, 0);
    // The client's read pends: Internal STATUS_PENDING at the whole address.
    let event = call(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]);
    let read = overlapped(&mut m, STACK + 0x300, event);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[end, HEAP + 0x400, 64, 0, read]), 0);
    assert_eq!(error(&ctx), ERROR_IO_PENDING);
    assert_eq!(m.read_u64_at(read), Some(STATUS_PENDING));
    // The server writes, overlapped too: done at once.
    let _ = m.write_bytes_at(HEAP + 0x500, b"ClientConnect");
    let write = overlapped(&mut m, STACK + 0x340, 0);
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[pipe, HEAP + 0x500, 13, HEAP + 0x510, write]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x510), Some(13));
    assert_eq!((m.read_u64_at(write), m.read_u64_at(write + 8)), (Some(0), Some(13)));
    // The packet: the key and the OVERLAPPED whole, the count at its
    // whole address.
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatus", &[port, HEAP + 0x700, HEAP + 0x708, HEAP + 0x710, 0]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x700), m.read_u64_at(HEAP + 0x708), m.read_u64_at(HEAP + 0x710)), (Some(13), Some(KEY), Some(read)));
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 13).unwrap(), b"ClientConnect");
    assert_eq!((m.read_u64_at(read), m.read_u64_at(read + 8)), (Some(0), Some(13)));
    // Its event, named at the whole address, was set.
    assert_eq!(call(&ctx, &mut m, "WaitForSingleObject", &[event, 0]), 0);
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[end, read, HEAP + 0x720, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x720), Some(13));
    // A packet posted with a key and an OVERLAPPED pointer above 4 GiB
    // comes back whole in an OVERLAPPED_ENTRY above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "PostQueuedCompletionStatus", &[port, 5, POSTED_KEY, STACK + 0x380]), 1);
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatusEx", &[port, HEAP + 0x800, 4, HEAP + 0x880, 0, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x880), Some(1));
    assert_eq!((m.read_u64_at(HEAP + 0x800), m.read_u64_at(HEAP + 0x808), m.read_u32_at(HEAP + 0x818)), (Some(POSTED_KEY), Some(STACK + 0x380), Some(5)));
    // A read that pends without an event: its OVERLAPPED above 4 GiB stays
    // STATUS_PENDING until GetQueuedCompletionStatus takes its packet (#2611).
    let no_event = overlapped(&mut m, STACK + 0x3A0, 0);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[end, HEAP + 0x440, 64, 0, no_event]), 0);
    let _ = m.write_bytes_at(HEAP + 0x520, b"after");
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[pipe, HEAP + 0x520, 5, HEAP + 0x510, write]), 1);
    let _ = m.write_u32_at(HEAP + 0x724, 77);
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[end, no_event, HEAP + 0x724, 0]), 0);
    assert_eq!((error(&ctx), m.read_u32_at(HEAP + 0x724), m.read_u64_at(no_event)), (ERROR_IO_INCOMPLETE, Some(77), Some(STATUS_PENDING)));
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatus", &[port, HEAP + 0x700, HEAP + 0x708, HEAP + 0x710, 0]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x700), m.read_u64_at(HEAP + 0x708), m.read_u64_at(HEAP + 0x710)), (Some(5), Some(KEY), Some(no_event)));
    assert_eq!((m.read_u64_at(no_event), m.read_u64_at(no_event + 8)), (Some(0), Some(5)));
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[end, no_event, HEAP + 0x724, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x724), Some(5));
    // A read that pends, cancelled by its whole OVERLAPPED.
    let again = overlapped(&mut m, STACK + 0x3C0, 0);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[end, HEAP + 0x400, 64, 0, again]), 0);
    assert_eq!(call(&ctx, &mut m, "CancelIoEx", &[end, again]), 1);
    let _ = m.write_u32_at(HEAP + 0x728, 77);
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[end, again, HEAP + 0x728, 0]), 0);
    assert_eq!((error(&ctx), m.read_u32_at(HEAP + 0x728)), (ERROR_IO_INCOMPLETE, Some(77)));
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatus", &[port, HEAP + 0x700, HEAP + 0x708, HEAP + 0x710, 0]), 0);
    assert_eq!((m.read_u64_at(HEAP + 0x708), m.read_u64_at(HEAP + 0x710)), (Some(KEY), Some(again)));
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[end, again, HEAP + 0x728, 0]), 0);
    assert_eq!((error(&ctx), m.read_u32_at(HEAP + 0x728)), (ERROR_OPERATION_ABORTED, Some(0)));
    for handle in [end, pipe, port, event] {
        call(&ctx, &mut m, "CloseHandle", &[handle]);
    }
    low_half_untouched(&m);
}

#[test]
fn an_overlapped_files_read_and_write_complete_through_overlapped_structures_above_4_gib() {
    let (ctx, mut m) = x64();
    let _root = crate::win32::crt::TestDir::drive("high1961").kept();
    let name: Vec<u16> = "C:\\overlapped.txt".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x100, &name, true);
    // CREATE_ALWAYS, FILE_FLAG_OVERLAPPED.
    let file = call(&ctx, &mut m, "CreateFileW", &[HEAP + 0x100, 0xC000_0000, 0, 0, 2, 0x4000_0000, 0]);
    assert_ne!(file, u64::MAX, "error {}", error(&ctx));
    let port = call(&ctx, &mut m, "CreateIoCompletionPort", &[file, 0, KEY, 0]);
    assert_ne!(port, 0);
    // A write at offset 0: done in the call, its packet on the port.
    let _ = m.write_bytes_at(HEAP + 0x500, b"hello");
    let write = overlapped(&mut m, STACK + 0x300, 0);
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[file, HEAP + 0x500, 5, 0, write]), 1);
    assert_eq!((m.read_u64_at(write), m.read_u64_at(write + 8)), (Some(0), Some(5)));
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatus", &[port, HEAP + 0x700, HEAP + 0x708, HEAP + 0x710, 0]), 1);
    assert_eq!((m.read_u64_at(HEAP + 0x708), m.read_u64_at(HEAP + 0x710)), (Some(KEY), Some(write)));
    // A read at offset 1 (the OVERLAPPED's Offset, at its whole address)
    // pends; its packet gives it its status and count.
    let read = overlapped(&mut m, STACK + 0x340, 0);
    let _ = m.write_u32_at(read + 16, 1);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[file, HEAP + 0x400, 64, HEAP + 0x600, read]), 0);
    assert_eq!(error(&ctx), ERROR_IO_PENDING);
    assert_eq!(call(&ctx, &mut m, "GetQueuedCompletionStatus", &[port, HEAP + 0x700, HEAP + 0x708, HEAP + 0x710, 0]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x700), m.read_u64_at(HEAP + 0x710)), (Some(4), Some(read)));
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 4).unwrap(), b"ello");
    assert_eq!(call(&ctx, &mut m, "GetOverlappedResult", &[file, read, HEAP + 0x720, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x720), Some(4));
    call(&ctx, &mut m, "CloseHandle", &[file]);
    call(&ctx, &mut m, "CloseHandle", &[port]);
    low_half_untouched(&m);
}

/// DuplicateHandle's new handle goes to its whole address: Chromium
/// duplicates GetCurrentThread's pseudo handle into its heap above 4 GiB
/// at start, and a handle written at the low half left it garbage.
#[test]
fn duplicate_handle_writes_the_new_handle_above_4_gib() {
    let (ctx, mut m) = x64();
    const DUPLICATE_SAME_ACCESS: u64 = 2;
    let me = u64::MAX;
    // GetCurrentThread's pseudo handle, then an event's.
    assert_eq!(call(&ctx, &mut m, "DuplicateHandle", &[me, u64::MAX - 1, me, HEAP + 0x900, 0, 0, DUPLICATE_SAME_ACCESS]), 1);
    let thread = m.read_u64_at(HEAP + 0x900).unwrap();
    assert!(thread != 0 && thread < 0x1_0000_0000, "{thread:#x}");
    let event = call(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]);
    assert_ne!(event, 0);
    assert_eq!(call(&ctx, &mut m, "DuplicateHandle", &[me, event, me, STACK + 0x908, 0, 0, DUPLICATE_SAME_ACCESS]), 1);
    let copy = m.read_u64_at(STACK + 0x908).unwrap();
    assert!(copy != 0 && copy != event, "{copy:#x}");
    assert_eq!(call(&ctx, &mut m, "SetEvent", &[copy]), 1);
    assert_eq!(call(&ctx, &mut m, "WaitForSingleObject", &[event, 0]), 0, "the same event");
    low_half_untouched(&m);
}

#[test]
fn a_pipe_ends_file_information_and_process_ids_are_written_at_whole_addresses() {
    // GetFileInformationByHandleEx and GetNamedPipeServerProcessId of a
    // pipe end wrote their buffer's low half (#2020: the buffer was bound
    // to a cut argument first, which the guard did not see).
    let (ctx, mut m) = x64();
    let name: Vec<u16> = "\\\\.\\pipe\\otw2020info".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x100, &name, true);
    let pipe = call(&ctx, &mut m, "CreateNamedPipeW", &[HEAP + 0x100, 3, 0, 1, 4096, 4096, 0, 0]);
    assert_ne!(pipe, u64::MAX);
    // FileStandardInfo (24 bytes) and FileNameInfo (the length, `\otw2020info`).
    let _ = m.write_bytes_at(HEAP + 0x200, &[0xAA; 0x100]);
    assert_eq!(call(&ctx, &mut m, "GetFileInformationByHandleEx", &[pipe, 1, HEAP + 0x200, 24]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x200 + 24, 1).unwrap(), [0xAA], "nothing past it");
    assert_eq!(m.read_u32_at(HEAP + 0x200 + 16), Some(1), "one link");
    assert_eq!(call(&ctx, &mut m, "GetFileInformationByHandleEx", &[pipe, 2, HEAP + 0x240, 64]), 1);
    let shown: Vec<u8> = "\\otw2020info".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(m.read_u32_at(HEAP + 0x240), Some(shown.len() as u32));
    assert_eq!(m.read_bytes_at(HEAP + 0x244, shown.len()).unwrap(), shown);
    // The server's process id at the whole address.
    let _ = m.write_u32_at(HEAP + 0x300, 0xAAAA_AAAA);
    assert_eq!(call(&ctx, &mut m, "GetNamedPipeServerProcessId", &[pipe, HEAP + 0x300]), 1);
    assert_ne!(m.read_u32_at(HEAP + 0x300), Some(0xAAAA_AAAA));
    low_half_untouched(&m);
}
