#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn closing_a_shared_handle_gives_up_its_file_locks() {
    // A handle another process passed in (a kernel object) is closed
    // here, not in KERNEL32: its byte-range locks go with it, as with
    // any other handle.
    let ctx = ApiContext::default();
    let pid = ctx.shared.borrow().pid;
    let handle = kobj::with(|k| k.new_job(pid).unwrap());
    let file = "C:\\ipc-test\\inherited.db";
    crate::win32::locks::with(|locks| locks.lock(file, (pid, handle), 0, 10, true)).unwrap();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    assert!(call(&ctx, &mut memory, "CloseHandle", &[handle as u64]).is_some());
    let other = crate::win32::tid::next_id();
    assert_eq!(crate::win32::locks::with(|locks| locks.lock(file, (other, 0x10), 0, 10, true)), Ok(()));
    crate::win32::locks::with(|locks| locks.release(other, None));
}

type Piece = (std::sync::Arc<crate::kernel::memory::SharedMemory>, usize, u32);

/// A 64-bit process's memory where section views are real: what one
/// view writes, every view of the same memory reads.
#[derive(Default)]
struct Views {
    plain: std::collections::BTreeMap<u32, u8>,
    views: std::collections::BTreeMap<u32, Piece>,
    /// A 32-bit process (4-byte pointers).
    narrow: bool,
}

impl Views {
    fn free(&self, at: u32, size: u32) -> bool {
        let end = u64::from(at) + u64::from(size.max(1));
        !self.views.iter().any(|(&base, (_, _, length))| u64::from(at) < u64::from(base) + u64::from(*length) && u64::from(base) < end)
    }

    fn view_of(&self, va: u32) -> Option<*mut u8> {
        let (&base, (memory, offset, size)) = self.views.range(..=va).next_back()?;
        (va - base < *size).then(|| memory.pointer(offset + (va - base) as usize))
    }
}

impl GuestMemory for Views {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some(
            (0..len as u32)
                .map(|i| match self.view_of(va + i) {
                    // SAFETY: inside the view's memory.
                    Some(pointer) => unsafe { *pointer },
                    None => self.plain.get(&(va + i)).copied().unwrap_or(0),
                })
                .collect(),
        )
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            match self.view_of(va + i as u32) {
                // SAFETY: inside the view's memory.
                Some(pointer) => unsafe { *pointer = b },
                None => {
                    self.plain.insert(va + i as u32, b);
                }
            }
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.narrow { 4 } else { 8 }
    }
    // (Room is wherever no view is: the first free page from
    // 0x2000_1000, not on 64 KiB, as a back end may find it.)
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let mut at = 0x2000_1000;
        while !self.free(at, size) {
            at = at.checked_add(0x1000)?;
        }
        Some(at)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        self.free(va, size)
    }
    fn unmap(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_section(&mut self, memory: std::sync::Arc<crate::kernel::memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        // At `preferred` when it is free, else the first free page
        // above it, as the bare-metal back end finds room.
        let mut at = preferred & !0xFFF;
        while !self.free(at, size) {
            at = at.checked_add(0x1000)?;
        }
        self.views.insert(at, (memory, offset, size));
        Some(at)
    }
    fn unmap_section(&mut self, va: u32) -> bool {
        self.views.remove(&va).is_some()
    }
}

#[test]
fn a_32_bit_program_maps_a_paging_file_section_with_map_view_of_file_ex() {
    // 32-bit Firefox's shared memory (#172): CreateFileMappingW(-1,
    // 4 bytes), then MapViewOfFileEx(section, read/write, 0, 0, 4,
    // NULL), through the 32-bit dispatch.
    let ctx = ApiContext::default();
    let mut m = Views { narrow: true, ..Views::default() };
    // As the CPU back end calls a 32-bit import (MapViewOfFileEx went
    // to `misc`, which knew only `xp`'s mappings).
    let kernel32 = |m: &mut Views, name: &str, args: &[u32]| {
        use crate::kernel::syscall::{Args, SystemCalls};
        SystemCalls::call(&ctx, m, "kernel32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &Args::narrow(args), 0).map(|o| o.value)
    };
    let section = kernel32(&mut m, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 4, 0]).unwrap();
    assert_ne!(section, 0);
    let view = kernel32(&mut m, "MapViewOfFileEx", &[section, 6, 0, 0, 4, 0]).unwrap();
    assert_ne!(view, 0, "error {}", ctx.shared.borrow().last_error);
    m.write_bytes(view, b"ok").unwrap();
    let again = kernel32(&mut m, "MapViewOfFile", &[section, 6, 0, 0, 4]).unwrap();
    assert_eq!(m.read_bytes(again, 2).unwrap(), b"ok", "the same memory");
}

/// What NSIS's UAC plug-in does between an installer and the
/// elevated copy of itself it started (NotepadNext's installer, both
/// 32-bit): the unelevated one makes a section with no name, gives
/// the elevated one a handle to it with DuplicateHandle into that
/// process, and tells it the handle's number in a window message; the
/// elevated one maps that number and both have the same memory.
#[test]
fn a_32_bit_programs_unnamed_section_given_to_another_process_is_the_same_memory_there() {
    let outer_pid = crate::win32::tid::next_id();
    let inner_pid = crate::win32::tid::next_id();
    let outer = ApiContext::default();
    outer.shared.borrow_mut().pid = outer_pid;
    let inner = ApiContext::default();
    inner.shared.borrow_mut().pid = inner_pid;
    let (mut om, mut im) = (Views { narrow: true, ..Views::default() }, Views { narrow: true, ..Views::default() });
    let kernel32 = |ctx: &ApiContext, m: &mut Views, name: &str, args: &[u32]| {
        use crate::kernel::syscall::{Args, SystemCalls};
        SystemCalls::call(ctx, m, "kernel32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &Args::narrow(args), 0).map(|o| o.value)
    };
    let section = kernel32(&outer, &mut om, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x100, 0]).unwrap();
    assert_ne!(section, 0);
    let view = kernel32(&outer, &mut om, "MapViewOfFile", &[section, 6, 0, 0, 0]).unwrap();
    assert_ne!(view, 0);
    om.write_bytes(view, b"/UAC").unwrap();
    // Into the elevated copy (the process handle ShellExecuteEx gave).
    let process = crate::win32::sync::open_process(&outer, inner_pid);
    assert_eq!(kernel32(&outer, &mut om, "DuplicateHandle", &[u32::MAX, section, process, 0x200, 0, 0, 2]), Some(1));
    let given = om.read_u32(0x200).unwrap();
    assert_ne!(given, 0);
    assert!(kobj::with(|k| k.owns(inner_pid, given)), "the handle is the other process's");
    let there = kernel32(&inner, &mut im, "MapViewOfFile", &[given, 6, 0, 0, 0]).unwrap();
    assert_ne!(there, 0, "error {}", inner.shared.borrow().last_error);
    assert_eq!(im.read_bytes(there, 4).unwrap(), b"/UAC");
    im.write_bytes(there + 4, b"done").unwrap();
    assert_eq!(om.read_bytes(view + 4, 4).unwrap(), b"done", "the same memory both ways");
    // The outer one closing its handle leaves the other's view and handle.
    kernel32(&outer, &mut om, "CloseHandle", &[section]);
    assert!(kobj::with(|k| k.owns(inner_pid, given)));
    kernel32(&inner, &mut im, "CloseHandle", &[given]);
}

#[test]
fn a_second_process_finds_a_named_section_and_reads_what_the_first_wrote() {
    // #35: Qt's SingleApplication (QSharedMemory): the first NotepadNext
    // makes a named paging-file section and notes itself in it; the
    // second makes one of the same name, gets ERROR_ALREADY_EXISTS and
    // the same memory, and reads whom to hand its file to.
    let first = ApiContext::default();
    first.shared.borrow_mut().x64 = true;
    let first_pid = first.shared.borrow().pid;
    let second = ApiContext::default();
    second.shared.borrow_mut().x64 = true;
    let (mut fm, mut sm) = (Views::default(), Views::default());
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = "qipc_sharedmemory_otwtest35\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    fm.write_bytes(0x100, &name).unwrap();
    sm.write_bytes(0x100, &name).unwrap();
    let mine = wide(call(&first, &mut fm, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0x100]));
    assert_ne!(mine, 0);
    assert_eq!(first.shared.borrow().last_error, 0, "a new section");
    let view = wide(call(&first, &mut fm, "MapViewOfFile", &[mine, 6, 0, 0, 0])) as u32;
    fm.write_bytes(view, &first_pid.to_le_bytes()).unwrap();

    let theirs = wide(call(&second, &mut sm, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0x100]));
    assert_ne!(theirs, 0);
    assert_eq!(second.shared.borrow().last_error, ERROR_ALREADY_EXISTS);
    let there = wide(call(&second, &mut sm, "MapViewOfFile", &[theirs, 6, 0, 0, 0])) as u32;
    assert_eq!(sm.read_u32(there).unwrap(), first_pid, "the first one's note");
    // And OpenFileMappingW by the name finds it too.
    let opened = wide(call(&second, &mut sm, "OpenFileMappingW", &[6, 0, 0x100]));
    assert_ne!(opened, 0);
    sm.write_bytes(there + 8, b"ack").unwrap();
    assert_eq!(fm.read_bytes(view + 8, 3).unwrap(), b"ack", "the same memory both ways");
    let close = |ctx: &ApiContext, m: &mut Views, handle: u64| {
        let _ = crate::win32::dispatch_with_memory(ctx, m, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("CloseHandle".into()), &[handle as u32], 0);
    };
    close(&first, &mut fm, mine);
    close(&second, &mut sm, theirs);
    close(&second, &mut sm, opened);
}

#[test]
fn a_reserved_section_mapped_twice_is_the_same_memory_in_both_views() {
    // The .NET runtime's executable memory (W^X): a 2 TiB section made
    // with SEC_RESERVE, each piece mapped to run and to write.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Views::default();
    let wide = |outcome: Option<ApiOutcome>| outcome.and_then(|o| o.wide).unwrap();
    let section = wide(call(&ctx, &mut m, "CreateFileMappingA", &[u64::MAX, 0, 0x400_0040, 0x200, 0, 0]));
    assert_ne!(section, 0);
    let code = wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0, 0x1_0000, 0x5000_0000]));
    assert_eq!(code, 0x5000_0000, "where it was asked for");
    let writable = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 6, 0, 0, 0x1_0000])) as u32;
    assert_eq!(writable % 0x1_0000, 0, "on a 64 KiB boundary");
    assert_ne!(writable, 0x5000_0000);
    // Committing pages of a view: they are there already.
    assert_eq!(crate::win32::vmem::alloc(&ctx, &mut m, 0x5000_1000, 0x1000, 0x1000, 0x20), Ok(0x5000_1000));
    m.write_bytes(writable + 0x1234, b"jitted").unwrap();
    assert_eq!(m.read_bytes(0x5000_1234, 6).unwrap(), b"jitted");
    // The next piece is other memory.
    let next = wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0x1_0000, 0x1_0000, 0x5001_0000]));
    assert_eq!(next, 0x5001_0000);
    assert_eq!(m.read_bytes(0x5001_1234, 6).unwrap(), [0; 6]);
    // Asked for where a view is already: ERROR_INVALID_ADDRESS.
    assert_eq!(wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0, 0x1_0000, 0x5000_0000])), 0);
    assert_eq!(ctx.shared.borrow().last_error, 487);
    assert!(in_reserved_view(&ctx, 0x5000_8000));
    assert!(call(&ctx, &mut m, "UnmapViewOfFile", &[code]).is_some());
    assert!(!in_reserved_view(&ctx, 0x5000_8000));
    assert!(!m.views.contains_key(&0x5000_0000));
}

/// What Firefox's AudioIPC (audioipc2, over mio) does between the
/// parent's cubeb server and a sandboxed content process (#145): the
/// server makes an overlapped pipe (`FILE_FLAG_FIRST_PIPE_INSTANCE`),
/// opens its client end itself, passes that end to the content process
/// with `DuplicateHandle` and closes its own copy; both ends report to
/// completion ports, the client's read waits, and the server's write
/// finishes it in the other process, a packet for
/// `GetQueuedCompletionStatusEx`.
#[test]
fn a_pipe_end_passed_to_another_process_completes_its_reads_on_that_ones_port() {
    let server_pid = crate::win32::tid::next_id();
    let client_pid = crate::win32::tid::next_id();
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let (client, mut cm) = crate::win32::nt6::testing::x64();
    client.shared.borrow_mut().pid = client_pid;
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = "\\\\.\\pipe\\LOCAL\\cubeb-pipe-otw-test-0\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &name).unwrap();
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED
    let open_mode = 3 | 0x8_0000 | 0x4000_0000;
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])) as u32;
    assert_ne!(pipe, u32::MAX);
    // A second first instance of the name is refused.
    // (INVALID_HANDLE_VALUE whole, all ones in RAX: #1914.)
    assert_eq!(wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])), u64::MAX);
    // The client end, opened by the server (overlapped).
    let end = wide(call(&server, &mut sm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
    assert_ne!(end, u32::MAX);
    // To the content process, then closed here (DUPLICATE_SAME_ACCESS).
    let process = crate::win32::sync::open_process(&server, client_pid);
    assert_eq!(wide(call(&server, &mut sm, "DuplicateHandle", &[u64::MAX, end as u64, process as u64, 0x200, 0, 0, 2])), 1);
    let passed = sm.read_u32(0x200).unwrap();
    assert!(call(&server, &mut sm, "CloseHandle", &[end as u64]).is_some());
    assert!(kobj::with(|k| k.owns(client_pid, passed)));
    // Each end on its process's completion port.
    let client_port = wide(call(&client, &mut cm, "CreateIoCompletionPort", &[passed as u64, 0, 7, 0])) as u32;
    assert_ne!(client_port, 0);
    let server_port = wide(call(&server, &mut sm, "CreateIoCompletionPort", &[pipe as u64, 0, 9, 0])) as u32;
    assert_ne!(server_port, 0);
    // The client's read waits: nothing was written yet.
    let overlapped = 0x300;
    assert_eq!(wide(call(&client, &mut cm, "ReadFile", &[passed as u64, 0x400, 64, 0, overlapped])), 0);
    assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
    assert_eq!(cm.read_u64(overlapped as u32).unwrap(), STATUS_PENDING);
    // The server writes (ClientConnect): it finished at once, and its own
    // port has the packet for it.
    sm.write_bytes(0x500, b"ClientConnect").unwrap();
    assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x500, 13, 0x510, 0x600])), 1);
    assert_eq!(sm.read_u32(0x510), Some(13));
    assert_eq!(wide(call(&server, &mut sm, "GetQueuedCompletionStatus", &[server_port as u64, 0x700, 0x708, 0x710, 0])), 1);
    assert_eq!((sm.read_u32(0x700), sm.read_u64(0x708), sm.read_u64(0x710)), (Some(13), Some(9), Some(0x600)));
    // The client's port: the read, done, with the bytes in its buffer.
    // OVERLAPPED_ENTRY: key, overlapped, internal, bytes.
    assert_eq!(wide(call(&client, &mut cm, "GetQueuedCompletionStatusEx", &[client_port as u64, 0x800, 4, 0x880, 0, 0])), 1);
    assert_eq!(cm.read_u32(0x880), Some(1));
    assert_eq!((cm.read_u64(0x800), cm.read_u64(0x808), cm.read_u32(0x818)), (Some(7), Some(overlapped), Some(13)));
    assert_eq!(cm.read_bytes(0x400, 13).unwrap(), b"ClientConnect");
    assert_eq!(cm.read_u64(overlapped as u32), Some(STATUS_SUCCESS));
    // With FILE_SKIP_COMPLETION_PORT_ON_SUCCESS a write that finishes at
    // once posts nothing.
    assert_eq!(wide(call(&server, &mut sm, "SetFileCompletionNotificationModes", &[pipe as u64, 1])), 1);
    assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x500, 6, 0x510, 0x600])), 1);
    assert_eq!(wide(call(&server, &mut sm, "GetQueuedCompletionStatusEx", &[server_port as u64, 0x800, 4, 0x880, 0, 0])), 0);
    // The content process's end closed: the server's next read sees the
    // pipe broken (how a stream's pipe tells the server it is gone).
    assert!(call(&client, &mut cm, "CloseHandle", &[passed as u64]).is_some());
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x900, 64, 0, 0x980])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_BROKEN_PIPE);
    assert!(call(&server, &mut sm, "CloseHandle", &[pipe as u64]).is_some());
}

/// Two packets taken at once by a 32-bit program (#248): mio's selector
/// in Firefox's xul (AudioIPC, IPC) reads its `OVERLAPPED_ENTRY`s 16
/// bytes apart. They used to be written 20 apart, so the second entry's
/// `lpOverlapped` was the key of the packet after it: mio's waker, key
/// `usize::MAX`, and xul locked a mutex at 0xffffffff.
#[test]
fn a_32_bit_program_gets_its_completion_entries_16_bytes_apart() {
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut memory) = x86();
    let port = call32(&ctx, &mut memory, "KERNEL32.dll", "CreateIoCompletionPort", &[u32::MAX, 0, 0, 0]) as u32;
    assert_ne!(port, 0);
    // A socket's packet (an even key, its OVERLAPPED), then the waker's
    // (key usize::MAX, no OVERLAPPED).
    assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "PostQueuedCompletionStatus", &[port, 5, 2, 0x4000]), 1);
    assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "PostQueuedCompletionStatus", &[port, 0, u32::MAX, 0]), 1);
    memory.write_bytes(0x800, &[0xCC; 0x40]).unwrap();
    assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "GetQueuedCompletionStatusEx", &[port, 0x800, 4, 0x880, 0, 0]), 1);
    assert_eq!(memory.read_u32(0x880), Some(2));
    // key, overlapped, internal, bytes: 4 bytes each.
    let entry = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
        (0..4).map(|i| memory.read_u32(at + 4 * i).unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(entry(&mut memory, 0x800), [2, 0x4000, 0, 5]);
    assert_eq!(entry(&mut memory, 0x810), [u32::MAX, 0, 0, 0]);
    // Nothing past the two entries.
    assert_eq!(memory.read_u32(0x820), Some(0xCCCC_CCCC));
}

/// The same in a 64-bit process: entries 32 bytes apart (8-byte key,
/// overlapped and internal, a DWORD and its padding).
#[test]
fn a_64_bit_program_gets_its_completion_entries_32_bytes_apart() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let port = wide(crate::win32::nt::call(&ctx, &mut memory, "CreateIoCompletionPort", &[u64::MAX, 0, 0, 0]));
    for (bytes, key, overlapped) in [(5, 2, 0x4000), (0, u64::MAX, 0)] {
        assert_eq!(wide(crate::win32::nt::call(&ctx, &mut memory, "PostQueuedCompletionStatus", &[port, bytes, key, overlapped])), 1);
    }
    assert_eq!(wide(call(&ctx, &mut memory, "GetQueuedCompletionStatusEx", &[port, 0x800, 4, 0x880, 0, 0])), 1);
    assert_eq!(memory.read_u32(0x880), Some(2));
    assert_eq!((memory.read_u64(0x800), memory.read_u64(0x808), memory.read_u32(0x818)), (Some(2), Some(0x4000), Some(5)));
    assert_eq!((memory.read_u64(0x820), memory.read_u64(0x828), memory.read_u32(0x838)), (Some(u64::MAX), Some(0), Some(0)));
    assert_eq!((overlapped_entry_size(4), overlapped_entry_size(8)), (16, 32));
}

/// The memory of a process whose only thread waits: `meanwhile` is
/// done at each look (another process, outside it).
struct Lone {
    memory: crate::win32::nt6::testing::Sparse,
    meanwhile: Box<dyn Fn()>,
}
impl GuestMemory for Lone {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn stopping(&self) -> bool {
        (self.meanwhile)();
        false
    }
}

#[test]
fn a_lone_threads_endless_wait_on_an_overlapped_read_waits_for_the_other_end() {
    // #281: a process's only thread reads a pipe from another process
    // overlapped, then waits for good on the read's event. Nothing
    // else of the process can run, but the other end may still write:
    // the wait got WAIT_OBJECT_0 at once, the read not done.
    let server_pid = crate::win32::tid::next_id();
    let client_pid = crate::win32::tid::next_id();
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let (client, mut cm) = crate::win32::nt6::testing::x64();
    client.shared.borrow_mut().pid = client_pid;
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = "\\\\.\\pipe\\otw-test-281\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &name).unwrap();
    let open_mode = 3 | 0x8_0000 | 0x4000_0000;
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])) as u32;
    let end = wide(call(&server, &mut sm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
    let process = crate::win32::sync::open_process(&server, client_pid);
    assert_eq!(wide(call(&server, &mut sm, "DuplicateHandle", &[u64::MAX, end as u64, process as u64, 0x200, 0, 0, 2])), 1);
    let passed = sm.read_u32(0x200).unwrap();
    // The client's read, with an event in its OVERLAPPED, waits.
    let event = crate::win32::sync::dispatch(&client, &mut cm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
    let overlapped = 0x300;
    cm.write_u64(overlapped + 24, event as u64).unwrap();
    assert_eq!(wide(call(&client, &mut cm, "ReadFile", &[passed as u64, 0x400, 64, 0, overlapped as u64])), 0);
    assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
    // The server writes 50 ms later.
    let at = std::time::Instant::now() + std::time::Duration::from_millis(50);
    let server_memory = core::cell::RefCell::new(sm);
    let meanwhile = move || {
        if std::time::Instant::now() >= at && server_memory.borrow_mut().read_u32(0x510) != Some(5) {
            let mut sm = server_memory.borrow_mut();
            sm.write_bytes(0x500, b"hello").unwrap();
            assert_eq!(wide(call(&server, &mut *sm, "WriteFile", &[pipe as u64, 0x500, 5, 0x510, 0x600])), 1);
        }
    };
    let mut lone = Lone { memory: cm, meanwhile: Box::new(meanwhile) };
    let start = std::time::Instant::now();
    assert_eq!(crate::win32::sync::dispatch(&client, &mut lone, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
    assert!(start.elapsed() >= std::time::Duration::from_millis(50), "it succeeded at once, the read not done");
    assert_eq!(lone.memory.read_u64(overlapped), Some(STATUS_SUCCESS));
    assert_eq!(lone.memory.read_bytes(0x400, 5).unwrap(), b"hello");
}

#[test]
fn another_process_connecting_sets_the_event_of_an_overlapped_connect() {
    // #35: Qt's QLocalServer (NotepadNext's single-instance server)
    // waits for clients with ConnectNamedPipe, overlapped, on a manual
    // event a thread-pool wait watches. A second NotepadNext opened the
    // pipe, the connect completed, and the event stayed unset: it was
    // handle 0x20d, and the low bit of an OVERLAPPED's hEvent means "no
    // completion packet", so 0x20c was set instead. Kernel object
    // handles are multiples of 4 now, as Windows' are.
    let server_pid = crate::win32::tid::next_id();
    let client_pid = crate::win32::tid::next_id();
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let (client, mut cm) = crate::win32::nt6::testing::x64();
    client.shared.borrow_mut().pid = client_pid;
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    // Something else of the process took an odd number first.
    let odd = server.shared.borrow_mut().alloc_handle() | 1;
    server.shared.borrow_mut().next_handle = odd;
    server.shared.borrow_mut().kernel_handles.reserve_through(odd);
    let event = crate::win32::sync::dispatch(&server, &mut sm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
    assert_eq!(event & 3, 0, "{event:#x}: its low bits are the program's");
    let name: Vec<u8> = "\\\\.\\pipe\\otw-test-35\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &name).unwrap();
    cm.write_bytes(0x100, &name).unwrap();
    let open_mode = 3 | 0x4000_0000;
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 255, 0, 0, 3000, 0])) as u32;
    let overlapped = 0x300;
    sm.write_u64(overlapped + 24, event as u64).unwrap();
    assert_eq!(wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe as u64, overlapped as u64])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
    let signalled = |sm: &mut dyn GuestMemory| crate::win32::sync::dispatch(&server, sm, "WaitForSingleObject", &[event, 0]).unwrap().value == 0;
    assert!(!signalled(&mut sm));
    // The second copy opens the pipe.
    let end = wide(call(&client, &mut cm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
    assert_ne!(end, u32::MAX);
    // The server's threads look: the connect is done, its event set.
    assert!(poll(&server, &mut sm));
    assert_eq!(sm.read_u64(overlapped), Some(STATUS_SUCCESS));
    assert!(signalled(&mut sm), "the event of the connect is set");
    assert_eq!(wide(call(&server, &mut sm, "GetOverlappedResult", &[pipe as u64, overlapped as u64, 0x380, 0])), 1);
    // What the client writes, overlapped as Qt's pipe writer does, the
    // server reads. (The pipe's buffers are 0 bytes: the write is done
    // once it was read, `pipe1518.c q-size0-*`, #1542.)
    cm.write_bytes(0x500, b"init").unwrap();
    assert_eq!(wide(call(&client, &mut cm, "WriteFile", &[end as u64, 0x500, 4, 0x510, 0x520])), 0);
    assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 16, 0x610, 0])), 1);
    assert_eq!(sm.read_bytes(0x600, 4).unwrap(), b"init");
    assert_eq!(wide(call(&client, &mut cm, "GetOverlappedResult", &[end as u64, 0x520, 0x580, 0])), 1);
    assert_eq!(cm.read_u32(0x580), Some(4));
}

/// A client's blocking write into the server's 0-byte buffer: done once
/// the server, here another process on another thread, has read it
/// (`pipe1518.c q-size0-*`, #1542), its count all of it.
fn blocking_client_write(name: &str, bytes: &'static [u8], close: bool) -> ::std::thread::JoinHandle<(u64, u32, u32)> {
    let name: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    ::std::thread::spawn(move || {
        let (client, mut cm) = crate::win32::nt6::testing::x64();
        client.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        cm.write_bytes(0x100, &name).unwrap();
        let end = wide(call(&client, &mut cm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0, 0]));
        assert_ne!(end as u32, u32::MAX);
        cm.write_bytes(0x500, bytes).unwrap();
        let ret = wide(call(&client, &mut cm, "WriteFile", &[end, 0x500, bytes.len() as u64, 0x510, 0]));
        let result = (ret, client.shared.borrow().last_error, cm.read_u32(0x510).unwrap());
        if close {
            call(&client, &mut cm, "CloseHandle", &[end]);
        }
        result
    })
}

#[test]
fn a_blocking_client_write_is_done_once_the_server_reads_it() {
    // The blocking form of the overlapped write above.
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = crate::win32::tid::next_id();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name = format!("\\\\.\\pipe\\otw-test-35-blocking-{}", server.shared.borrow().pid);
    let wname: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &wname).unwrap();
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, 3, 0, 255, 0, 0, 3000, 0]));
    let client = blocking_client_write(&name, b"init", true);
    // (Done, or ERROR_PIPE_CONNECTED if the client came first.)
    let connected = wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe, 0]));
    assert!(connected == 1 || server.shared.borrow().last_error == ERROR_PIPE_CONNECTED);
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe, 0x600, 16, 0x610, 0])), 1);
    assert_eq!(sm.read_bytes(0x600, 4).unwrap(), b"init");
    let (ret, _, n) = client.join().unwrap();
    assert_eq!((ret, n), (1, 4));
    call(&server, &mut sm, "CloseHandle", &[pipe]);
}

/// A process that is ending (its first thread called ExitProcess)
/// on the bare-metal kernel: its threads cannot come off the CPU, and
/// every wait returns at once. Looked at more than `limit` times, the
/// call went round for good (it held the process's lock all along).
struct Ending {
    memory: crate::win32::nt6::testing::Sparse,
    looks: std::cell::Cell<u32>,
    limit: u32,
}

impl GuestMemory for Ending {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn stopping(&self) -> bool {
        self.looks.set(self.looks.get() + 1);
        assert!(self.looks.get() < self.limit, "the call never left its loop while the process ended");
        true
    }
}

#[test]
fn a_blocking_pipe_call_ends_when_its_process_does() {
    // #472: ILSpy's single-instance server waits in a blocking
    // ConnectNamedPipe on a thread of its own. After Alt+F4 the first
    // thread ends the process; the call naps (Sleep(1)) until a client
    // comes, each nap returning at once without giving the lock up,
    // so it went round for good holding it, and the process never
    // ended. A blocking ReadFile and a GetOverlappedResult that waits
    // nap so too: each gives up once the process ends.
    let server_pid = crate::win32::tid::next_id();
    let (server, sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let mut memory = Ending { memory: sm, looks: std::cell::Cell::new(0), limit: u32::MAX };
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = "\\\\.\\pipe\\otw-test-472\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &name).unwrap();
    // Blocking (no FILE_FLAG_OVERLAPPED).
    let pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3, 0, 255, 0, 0, 3000, 0])) as u32;
    assert_ne!(pipe, u32::MAX);
    memory.limit = 1000;
    assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[pipe as u64, 0])), 0, "the connect gave up");
    assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
    // (A client, so that the read waits: a listening end refuses it at
    // once, #2300.)
    assert_ne!(wide(call(&server, &mut memory, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0, 0])) as u32, u32::MAX);
    memory.looks.set(0);
    assert_eq!(wide(call(&server, &mut memory, "ReadFile", &[pipe as u64, 0x600, 16, 0x610, 0])), 0, "the read gave up");
    assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
    // An overlapped connect, waited for.
    memory.limit = u32::MAX;
    let overlapped_pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
    assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[overlapped_pipe as u64, 0x300])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
    memory.looks.set(0);
    memory.limit = 1000;
    assert_eq!(wide(call(&server, &mut memory, "GetOverlappedResult", &[overlapped_pipe as u64, 0x300, 0x380, 1])), 0, "the wait gave up");
    assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
}

/// Memory of a thread that can come off the CPU (another runs under
/// it).
struct Switching(crate::win32::nt6::testing::Sparse);

impl GuestMemory for Switching {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        7
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

#[test]
fn a_thread_waiting_for_an_overlapped_connect_comes_off_the_cpu() {
    // #482: LibreOffice's pipe thread starts an overlapped
    // ConnectNamedPipe, then waits in GetOverlappedResult(.., TRUE)
    // for a second copy of LibreOffice to connect. The call napped in
    // a loop of its own, keeping the CPU, and the main thread never
    // ran again. It comes off the CPU, to be made again.
    let server_pid = crate::win32::tid::next_id();
    let (server, sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let mut memory = Switching(sm);
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = "\\\\.\\pipe\\otw-test-482\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &name).unwrap();
    let pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
    assert_ne!(pipe, u32::MAX);
    assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[pipe as u64, 0x300])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
    assert_eq!(wide(call(&server, &mut memory, "GetOverlappedResult", &[pipe as u64, 0x300, 0x380, 1])), 0);
    assert!(server.shared.borrow().sync.waits.contains_key(&7), "the thread came off the CPU, to wait a while");
}

#[test]
fn get_overlapped_result_reads_the_overlapped_of_any_handle() {
    // #482: LibreOffice's pipe thread was waiting in
    // GetOverlappedResult when its pipe was closed; the call, made
    // again, found no pipe and the process failed ("API dispatch
    // failed"). A handle that is no pipe end has what its OVERLAPPED
    // says; I/O under way on it will not complete.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let (internal, high, _) = overlapped_fields(&m, 0x300);
    m.write_ptr_at(internal, STATUS_SUCCESS).unwrap();
    m.write_ptr_at(high, 12).unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 1);
    assert_eq!(m.read_u32(0x380), Some(12));
    m.write_ptr_at(internal, STATUS_END_OF_FILE).unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_HANDLE_EOF);
    m.write_ptr_at(internal, STATUS_PENDING).unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 0])), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_IO_INCOMPLETE);
    assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 0, "no waiting for good");
    assert_eq!(ctx.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
}

#[test]
fn what_a_client_wrote_before_it_left_is_read_by_a_server_that_looks_later() {
    // #446: a second NotepadNext that runs while the first is still
    // drawing its window connects, writes its first frame, waits
    // 100 ms for an answer and leaves. The first copy's server looks
    // only when its event loop runs: as on Windows, the connection is
    // there, the frame can be read, the answer finds nobody
    // (ERROR_NO_DATA) and the next read sees the pipe broken.
    let server_pid = crate::win32::tid::next_id();
    let client_pid = crate::win32::tid::next_id();
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = server_pid;
    let (client, mut cm) = crate::win32::nt6::testing::x64();
    client.shared.borrow_mut().pid = client_pid;
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let event = crate::win32::sync::dispatch(&server, &mut sm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
    let name: Vec<u8> = "\\\\.\\pipe\\otw-test-446\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &name).unwrap();
    cm.write_bytes(0x100, &name).unwrap();
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
    let overlapped = 0x300;
    sm.write_u64(overlapped + 24, event as u64).unwrap();
    assert_eq!(wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe as u64, overlapped as u64])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
    // The client comes, writes (overlapped, as Qt's pipe writer does:
    // into the server's 0-byte buffer it pends, `pipe1518.c q-size0-*`,
    // #1542) and goes, its write pending, before the server looks. (Its
    // handle closed, a pending write's bytes are still read, `q-ovw-*`.)
    let end = wide(call(&client, &mut cm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
    assert_ne!(end, u32::MAX);
    cm.write_bytes(0x500, b"\x07\0\0\0\0\0\0\0init!!!").unwrap();
    assert_eq!(wide(call(&client, &mut cm, "WriteFile", &[end as u64, 0x500, 15, 0x510, 0x520])), 0);
    assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
    assert!(call(&client, &mut cm, "CloseHandle", &[end as u64]).is_some());
    // The server's event loop runs: the connection is there...
    assert_eq!(wide(call(&server, &mut sm, "GetOverlappedResult", &[pipe as u64, overlapped as u64, 0x380, 0])), 1);
    assert_eq!(crate::win32::sync::dispatch(&server, &mut sm, "WaitForSingleObject", &[event, 0]).unwrap().value, 0);
    // ...with all the client wrote.
    let read = 0x340;
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 0x1000, 0x610, read])), 1);
    assert_eq!(sm.read_u32(0x610), Some(15));
    assert_eq!(sm.read_bytes(0x600, 15).unwrap(), b"\x07\0\0\0\0\0\0\0init!!!");
    // Its answer finds nobody; then the pipe is broken.
    sm.write_bytes(0x700, b"\x01").unwrap();
    assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x700, 1, 0x710, 0])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_NO_DATA);
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 0x1000, 0x610, read])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_BROKEN_PIPE);
    assert!(call(&server, &mut sm, "CloseHandle", &[pipe as u64]).is_some());
}

#[test]
fn a_client_whose_blocking_write_was_read_leaves_and_the_answer_finds_nobody() {
    // The blocking form of the client above: its write into the 0-byte
    // buffer is done once the server read it; then it goes, and the
    // server's answer gets ERROR_NO_DATA, its next read ERROR_BROKEN_PIPE.
    let (server, mut sm) = crate::win32::nt6::testing::x64();
    server.shared.borrow_mut().pid = crate::win32::tid::next_id();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let event = crate::win32::sync::dispatch(&server, &mut sm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u64;
    let name = format!("\\\\.\\pipe\\otw-test-446-blocking-{}", server.shared.borrow().pid);
    let wname: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    sm.write_bytes(0x100, &wname).unwrap();
    let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0]));
    sm.write_u64(0x300 + 24, event).unwrap();
    assert_eq!(wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe, 0x300])), 0);
    let client = blocking_client_write(&name, b"\x07\0\0\0\0\0\0\0init!!!", true);
    assert_eq!(wide(call(&server, &mut sm, "GetOverlappedResult", &[pipe, 0x300, 0x380, 1])), 1);
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe, 0x600, 0x1000, 0x610, 0])), 1);
    assert_eq!(sm.read_bytes(0x600, 15).unwrap(), b"\x07\0\0\0\0\0\0\0init!!!");
    let (ret, _, n) = client.join().unwrap();
    assert_eq!((ret, n), (1, 15));
    sm.write_bytes(0x700, b"\x01").unwrap();
    assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe, 0x700, 1, 0x710, 0])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_NO_DATA);
    assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe, 0x600, 0x1000, 0x610, 0])), 0);
    assert_eq!(server.shared.borrow().last_error, ERROR_BROKEN_PIPE);
    call(&server, &mut sm, "CloseHandle", &[pipe]);
}

#[test]
fn a_read_that_waits_unsets_the_event_a_read_done_at_once_set() {
    // #35: Qt's pipe reader reads what is there with an overlapped
    // ReadFile that completes at once (its event set), then starts one
    // that waits, on the same OVERLAPPED. Windows unsets the event as
    // an operation starts; OTW left it set, the reader's thread-pool
    // wait fired, GetOverlappedResult said ERROR_IO_INCOMPLETE and Qt
    // took the pipe for broken.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "CreatePipe", &[0x100, 0x108, 0, 0])), 1);
    let (read, write) = (m.read_u32(0x100).unwrap(), m.read_u32(0x108).unwrap());
    let event = crate::win32::sync::dispatch(&ctx, &mut m, "CreateEventW", &[0, 0, 0, 0]).unwrap().value as u32;
    let signalled = |m: &mut dyn GuestMemory| crate::win32::sync::dispatch(&ctx, m, "WaitForSingleObject", &[event, 0]).unwrap().value == 0;
    let overlapped = 0x300;
    m.write_u64(overlapped + 24, event as u64).unwrap();
    m.write_bytes(0x500, b"header!!").unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[write as u64, 0x500, 8, 0x510, 0])), 1);
    // Done at once: its event is set (and nobody takes it).
    assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[read as u64, 0x600, 0x1000, 0x610, overlapped as u64])), 1);
    // The next waits: the event is unset until data comes.
    assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[read as u64, 0x600, 0x1000, 0x610, overlapped as u64])), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_IO_PENDING);
    assert!(!signalled(&mut m), "the event of the read that waits is unset");
    m.write_bytes(0x500, b"body").unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[write as u64, 0x500, 4, 0x510, 0])), 1);
    assert!(poll(&ctx, &mut m));
    assert!(signalled(&mut m));
    assert_eq!(m.read_bytes(0x600, 4).unwrap(), b"body");
}

#[test]
fn an_overlapped_event_with_its_low_bit_set_is_set_without_a_packet() {
    // The other half of the rule: a program that sets bit 0 of hEvent
    // still gets its event (the handle without the bit) set.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let event = crate::win32::sync::dispatch(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
    let overlapped = 0x300;
    m.write_u64(overlapped + 24, (event | 1) as u64).unwrap();
    complete(&ctx, &mut m, 0x1234, u64::from(overlapped), STATUS_SUCCESS, 0, true);
    assert_eq!(crate::win32::sync::dispatch(&ctx, &mut m, "WaitForSingleObject", &[event, 0]).unwrap().value, 0);
}

#[test]
fn waiting_for_a_pipe_by_its_ansi_name() {
    // Firefox's background tasks (firefox.exe --backgroundtask, run by
    // its installer) look for their remote server with
    // WaitNamedPipeA: none listens, so none is there.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let _ = memory.write_bytes(0x100, b"\\\\.\\pipe\\otw-test-nobody-listens\0");
    let outcome = call(&ctx, &mut memory, "WaitNamedPipeA", &[0x100, 1000]).unwrap();
    assert_eq!(outcome.wide.unwrap_or(outcome.value as u64), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_FILE_NOT_FOUND);
    // Not a pipe name at all.
    let _ = memory.write_bytes(0x200, b"C:\\file\0");
    let outcome = call(&ctx, &mut memory, "WaitNamedPipeA", &[0x200, 0]).unwrap();
    assert_eq!(outcome.wide.unwrap_or(outcome.value as u64), 0);
}

/// A process of its own (`pid`, 32-bit if `narrow`) on a thread of
/// its own, doing what others ask of its memory (`remote`) until the
/// flag is set, as a process created suspended does.
fn serving_process(pid: u32, narrow: bool) -> (std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<()>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (ready, started) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().x64 = !narrow;
        let mut m = Views { narrow, ..Views::default() };
        crate::win32::remote::open(pid);
        let _ = ready.send(());
        while !flag.load(Ordering::Relaxed) {
            crate::win32::remote::serve(&ctx, &mut m);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        crate::win32::remote::close(pid);
    });
    started.recv().unwrap();
    (stop, thread)
}

fn stop_serving(process: (std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<()>)) {
    process.0.store(true, std::sync::atomic::Ordering::Relaxed);
    process.1.join().unwrap();
}

#[test]
fn nt_map_view_of_section_maps_the_view_in_another_process() {
    // Firefox's launcher (#208): a 64 KiB SEC_RESERVE section mapped
    // here to write its trampolines, and in the browser process it
    // started suspended to run them (NtMapViewOfSection with the
    // child's handle, ViewUnmap, PAGE_EXECUTE_READ).
    let launcher_pid = crate::win32::tid::next_id();
    let browser_pid = crate::win32::tid::next_id();
    let browser = serving_process(browser_pid, false);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = launcher_pid;
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Views::default();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let section = wide(call(&ctx, &mut m, "CreateFileMappingW", &[u64::MAX, 0, 0x0400_0040, 0, 0x1_0000, 0]));
    assert_ne!(section, 0);
    let mine = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 2, 0, 0, 0])) as u32;
    assert_ne!(mine, 0);
    m.write_bytes(mine + 0x10, b"trampoline").unwrap();
    let process = crate::win32::sync::open_process(&ctx, browser_pid) as u64;
    let (base, offset, size) = (0x300u32, 0x308u32, 0x310u32);
    m.write_bytes(base, &[0; 24]).unwrap();
    let nt = |ctx: &ApiContext, m: &mut Views, name: &str, args: &[u64]| wide(crate::win32::nt::call(ctx, m, name, args)) as u32;
    let status = nt(&ctx, &mut m, "NtMapViewOfSection", &[section, process, base as u64, 0, 0, offset as u64, size as u64, 2, 0, 0x20]);
    assert_eq!(status, 0);
    let view = m.read_u64(base).unwrap();
    assert_ne!(view, 0);
    assert_eq!(m.read_u64(size).unwrap(), 0x1_0000, "the whole section");
    // The same memory: what the launcher wrote, the browser reads, and
    // the other way round.
    assert_eq!(nt(&ctx, &mut m, "NtReadVirtualMemory", &[process, view + 0x10, 0x400, 10, 0]), 0);
    assert_eq!(m.read_bytes(0x400, 10).unwrap(), b"trampoline");
    m.write_bytes(0x500, b"hook").unwrap();
    assert_eq!(nt(&ctx, &mut m, "NtWriteVirtualMemory", &[process, view + 0x40, 0x500, 4, 0]), 0);
    assert_eq!(m.read_bytes(mine + 0x40, 4).unwrap(), b"hook");
    // The handle the browser was given for the mapping is gone again.
    assert!(!kobj::with(|k| k.handles_of(browser_pid).into_iter().any(|h| matches!(k.get(browser_pid, h), Some(Object::ReservedSection { .. })))));
    // Unmapped there; a second time, there is no such view.
    assert_eq!(nt(&ctx, &mut m, "NtUnmapViewOfSection", &[process, view]), 0);
    assert_eq!(nt(&ctx, &mut m, "NtUnmapViewOfSection", &[process, view]), 0xC000_0019);
    // A handle that names no process.
    assert_eq!(nt(&ctx, &mut m, "NtMapViewOfSection", &[section, 0x1234, base as u64, 0, 0, 0, 0, 2, 0, 0x20]), 0xC000_0008);
    stop_serving(browser);
    // The launcher's own view is still there.
    assert_eq!(m.read_bytes(mine + 0x10, 10).unwrap(), b"trampoline");
}

#[test]
fn map_view_of_file_numa2_from_a_32_bit_launcher_maps_in_the_other_process() {
    // mozglue's out-of-process interceptor takes KERNELBASE's
    // MapViewOfFileNuma2 when it is there (#208). From 32-bit code
    // the offset (a ULONG64) takes two stack slots: nine in all.
    let launcher_pid = crate::win32::tid::next_id();
    let browser_pid = crate::win32::tid::next_id();
    let browser = serving_process(browser_pid, true);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = launcher_pid;
    let mut m = Views { narrow: true, ..Views::default() };
    let call32 = |m: &mut Views, dll: &str, name: &str, args: &[u32]| {
        use crate::kernel::syscall::{Args, SystemCalls};
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        assert_eq!(SystemCalls::arg_count(&ctx, dll, &import), Some(args.len()), "{name}'s slots");
        let outcome = SystemCalls::call(&ctx, m, dll, &import, &Args::narrow(args), 0).unwrap();
        assert_eq!(outcome.arg_count, args.len(), "{name} removes its slots");
        outcome.value
    };
    let section = call32(&mut m, "kernel32.dll", "CreateFileMappingW", &[u32::MAX, 0, 0x0400_0040, 0, 0x2_0000, 0]);
    assert_ne!(section, 0);
    let mine = call32(&mut m, "kernel32.dll", "MapViewOfFile", &[section, 2, 0, 0, 0]);
    m.write_bytes(mine + 0x1_0000, b"second piece").unwrap();
    let process = crate::win32::sync::open_process(&ctx, browser_pid);
    // (section, process, offset low, offset high, base, size, type,
    // protection, node): the second 64 KiB of the section.
    let view = call32(&mut m, "KERNELBASE.dll", "MapViewOfFileNuma2", &[section, process, 0x1_0000, 0, 0, 0x1_0000, 0, 0x20, u32::MAX]);
    assert_ne!(view, 0, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(view % 0x1_0000, 0);
    assert_eq!(call32(&mut m, "kernel32.dll", "ReadProcessMemory", &[process, view, 0x600, 12, 0]), 1);
    assert_eq!(m.read_bytes(0x600, 12).unwrap(), b"second piece");
    // UnmapViewOfFile2(process, base, flags).
    assert_eq!(call32(&mut m, "KERNELBASE.dll", "UnmapViewOfFile2", &[process, view, 0]), 1);
    assert_eq!(call32(&mut m, "KERNELBASE.dll", "UnmapViewOfFile2", &[process, view, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 487);
    stop_serving(browser);
}

#[test]
fn map_view_of_file_numa2_maps_here_for_the_current_process() {
    // A 64-bit caller, the current-process pseudo handle: the view is
    // the caller's own, unmapped again with UnmapViewOfFile2.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Views::default();
    let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    assert_eq!(crate::win32::x64::arg_count(&ctx, "KERNELBASE.dll", &crate::kernel::pe::ImportName::ByName("MapViewOfFileNuma2".into())), Some(8));
    let section = wide(call(&ctx, &mut m, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0]));
    let view = wide(crate::win32::nt::call(&ctx, &mut m, "MapViewOfFileNuma2", &[section, u64::MAX, 0, 0, 0, 0, 4, u64::from(u32::MAX)]));
    assert_ne!(view, 0);
    let again = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 6, 0, 0, 0]));
    m.write_bytes(view as u32, b"here").unwrap();
    assert_eq!(m.read_bytes(again as u32, 4).unwrap(), b"here");
    assert_eq!(wide(crate::win32::nt::call(&ctx, &mut m, "UnmapViewOfFile2", &[u64::MAX, view, 0])), 1);
    assert!(!m.views.contains_key(&(view as u32)));
    // Not a section that processes share: ERROR_INVALID_HANDLE, NULL.
    let other = crate::win32::sync::open_process(&ctx, crate::win32::tid::next_id()) as u64;
    assert_eq!(wide(crate::win32::nt::call(&ctx, &mut m, "MapViewOfFileNuma2", &[0x4242, other, 0, 0, 0, 0, 4, 0])), 0);
    assert_eq!(ctx.shared.borrow().last_error, 6);
}

#[test]
fn kernelbase_has_map_view_of_file_numa2_and_kernel32_does_not() {
    // mozglue looks for MapViewOfFileNuma2 and UnmapViewOfFile2 in
    // KERNELBASE (#208); Windows' KERNEL32 does not export them.
    for name in ["MapViewOfFileNuma2", "UnmapViewOfFile2"] {
        assert!(crate::win32::kernel32::exports("KERNELBASE.dll", name));
        assert!(!crate::win32::kernel32::exports("KERNEL32.dll", name));
    }
}
