//! NTDLL's named objects as the MSYS2 runtime makes them (#1894): in an
//! object directory of its own, through its handle, for 32- and 64-bit
//! processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const OUT: u32 = 0x1000;
const ATTRIBUTES: u32 = 0x1100;
const NAME: u32 = 0x1200;
const TEXT: u32 = 0x1300;
const PREVIOUS: u32 = 0x1800;
const SIZE: u32 = 0x1900;

/// A process of `ptr` bytes' pointers.
fn process(ptr: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    // (A 32-bit program for Windows NT, as msys-2.0.dll's 32-bit builds.)
    ctx.shared.borrow_mut().needs_nt = true;
    (ctx, Sparse::new(ptr))
}

/// OBJECT_ATTRIBUTES at ATTRIBUTES naming `name` (none: no name) under
/// `root`, with `flags`.
fn attributes(memory: &mut Sparse, root: u32, name: Option<&str>, flags: u32) -> u64 {
    let ptr = memory.ptr_size();
    let mut head = vec![0u8; 6 * ptr as usize];
    head[..4].copy_from_slice(&(6 * ptr).to_le_bytes());
    let put = |head: &mut Vec<u8>, at: u32, value: u64| head[at as usize..(at + ptr) as usize].copy_from_slice(&value.to_le_bytes()[..ptr as usize]);
    put(&mut head, ptr, u64::from(root));
    if let Some(name) = name {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(TEXT, &units).unwrap();
        let mut string = vec![0u8; 2 * ptr as usize];
        string[..2].copy_from_slice(&(units.len() as u16).to_le_bytes());
        string[2..4].copy_from_slice(&(units.len() as u16).to_le_bytes());
        string[ptr as usize..ptr as usize + 4].copy_from_slice(&TEXT.to_le_bytes());
        memory.write_bytes(NAME, &string).unwrap();
        put(&mut head, 2 * ptr, u64::from(NAME));
    }
    head[3 * ptr as usize..3 * ptr as usize + 4].copy_from_slice(&flags.to_le_bytes());
    memory.write_bytes(ATTRIBUTES, &head).unwrap();
    u64::from(ATTRIBUTES)
}

fn nt(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap() as u32
}

fn kernel32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

fn out(memory: &mut Sparse) -> u32 {
    memory.read_ptr(OUT).unwrap() as u32
}

/// NtCreateDirectoryObject of `path`: its handle.
fn directory(ctx: &ApiContext, memory: &mut Sparse, path: &str) -> u32 {
    let a = attributes(memory, 0, Some(path), OBJ_OPENIF);
    // (STATUS_OBJECT_NAME_EXISTS when it is there, #2334.)
    let status = nt(ctx, memory, "NtCreateDirectoryObject", &[u64::from(OUT), 0xF000F, a]);
    assert!(matches!(status, STATUS_SUCCESS | 0x4000_0000), "{status:#x}");
    out(memory)
}

const CYGWIN_DIR: &str = "\\BaseNamedObjects\\msys-2.0S5-1888ae32e00d56aa";

#[test]
fn native_names_are_win32_names() {
    assert_eq!(win32_name("\\BaseNamedObjects\\Foo"), "Global\\Foo");
    assert_eq!(win32_name("\\basenamedobjects\\Foo"), "Global\\Foo");
    assert_eq!(win32_name("\\Sessions\\1\\BaseNamedObjects\\Foo"), "Foo");
    // In a directory of its own: the whole path, which no Win32 name is.
    assert_eq!(win32_name(&format!("{CYGWIN_DIR}\\shared.5")), format!("{CYGWIN_DIR}\\shared.5"));
    assert_eq!(win32_name("\\Sessions\\BNOLINKS\\1\\x\\y"), "\\Sessions\\BNOLINKS\\1\\x\\y");
}

#[test]
fn rtl_get_nt_version_numbers_tells_the_real_version() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(nt(&ctx, &mut memory, "RtlGetNtVersionNumbers", &[0x100, 0x104, 0x108]), 0);
        assert_eq!(memory.read_u32(0x100), Some(10));
        assert_eq!(memory.read_u32(0x104), Some(0));
        assert_eq!(memory.read_u32(0x108).map(|b| b & 0xFFFF), Some(19045));
        assert_eq!(memory.read_u32(0x108).map(|b| b >> 28), Some(0xF));
    }
}

#[test]
fn an_event_made_in_a_directory_is_named_in_it() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        let dir = directory(&ctx, &mut memory, CYGWIN_DIR);
        let a = attributes(&mut memory, dir, Some("cygpid.7"), OBJ_OPENIF | 0x40);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, 0, 0]), STATUS_SUCCESS, "{ptr}");
        let first = out(&mut memory);
        // Again: the same event, OBJ_OPENIF's STATUS_OBJECT_NAME_EXISTS.
        assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, 0, 0]), STATUS_OBJECT_NAME_EXISTS);
        let second = out(&mut memory);
        assert_ne!(first, second);
        assert_eq!(nt(&ctx, &mut memory, "NtSetEvent", &[u64::from(first), u64::from(PREVIOUS)]), STATUS_SUCCESS);
        assert_eq!(memory.read_u32(PREVIOUS), Some(0), "not set before");
        assert_eq!(kernel32(&ctx, &mut memory, "WaitForSingleObject", &[second, 0]), 0, "one event");
        // Without OBJ_OPENIF: a collision, no handle.
        let a = attributes(&mut memory, dir, Some("cygpid.7"), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, 0, 0]), STATUS_OBJECT_NAME_COLLISION);
        // Opened through the directory, and by its whole name.
        assert_eq!(nt(&ctx, &mut memory, "NtOpenEvent", &[u64::from(OUT), 0x1F0003, a]), STATUS_SUCCESS);
        let text = 0x2000;
        memory.write_bytes(text, &crate::win32::nt6::testing::guest_string("OpenEventW", &format!("{CYGWIN_DIR}\\cygpid.7"))).unwrap();
        assert_ne!(kernel32(&ctx, &mut memory, "OpenEventW", &[0x1F0003, 0, text]), 0);
        // Not in the session's namespace under the short name.
        memory.write_bytes(text, &crate::win32::nt6::testing::guest_string("OpenEventW", "cygpid.7")).unwrap();
        assert_eq!(kernel32(&ctx, &mut memory, "OpenEventW", &[0x1F0003, 0, text]), 0);
        let a = attributes(&mut memory, dir, Some("nothere"), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenEvent", &[u64::from(OUT), 0x1F0003, a]), STATUS_OBJECT_NAME_NOT_FOUND);
        // A root that is no directory.
        let a = attributes(&mut memory, first, Some("x"), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, 0, 0]), STATUS_INVALID_HANDLE);
    }
}

#[test]
fn an_events_type_is_how_it_resets() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        for (kind, again) in [(0u64, 0u32), (1, 0x102)] {
            let a = attributes(&mut memory, 0, None, 0);
            assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, kind, 1]), STATUS_SUCCESS);
            let event = out(&mut memory);
            assert_eq!(kernel32(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0);
            assert_eq!(kernel32(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), again, "type {kind}");
            assert_eq!(nt(&ctx, &mut memory, "NtSetEvent", &[u64::from(event), 0]), STATUS_SUCCESS);
            assert_eq!(nt(&ctx, &mut memory, "NtResetEvent", &[u64::from(event), u64::from(PREVIOUS)]), STATUS_SUCCESS);
            assert_eq!(memory.read_u32(PREVIOUS), Some(1));
            assert_eq!(nt(&ctx, &mut memory, "NtClearEvent", &[u64::from(event)]), STATUS_SUCCESS);
            assert_eq!(kernel32(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0x102);
        }
    }
}

#[test]
fn a_mutant_and_a_semaphore_are_released_as_the_kernel_says() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        let dir = directory(&ctx, &mut memory, CYGWIN_DIR);
        let a = attributes(&mut memory, dir, Some("tty.1"), OBJ_OPENIF);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateMutant", &[u64::from(OUT), 0x1F0001, a, 1]), STATUS_SUCCESS);
        let mutant = out(&mut memory);
        assert_eq!(nt(&ctx, &mut memory, "NtReleaseMutant", &[u64::from(mutant), 0]), STATUS_SUCCESS);
        assert_eq!(nt(&ctx, &mut memory, "NtReleaseMutant", &[u64::from(mutant), 0]), STATUS_MUTANT_NOT_OWNED);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenMutant", &[u64::from(OUT), 0x1F0001, a]), STATUS_SUCCESS);
        // The name is the mutant's: an event of it is the wrong type.
        assert_eq!(nt(&ctx, &mut memory, "NtCreateEvent", &[u64::from(OUT), 0x1F0003, a, 0, 0]), STATUS_OBJECT_TYPE_MISMATCH);

        let a = attributes(&mut memory, dir, Some("sem"), OBJ_OPENIF);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSemaphore", &[u64::from(OUT), 0x1F0003, a, 0, 1]), STATUS_SUCCESS);
        let semaphore = out(&mut memory);
        assert_eq!(nt(&ctx, &mut memory, "NtReleaseSemaphore", &[u64::from(semaphore), 1, u64::from(PREVIOUS)]), STATUS_SUCCESS);
        assert_eq!(memory.read_u32(PREVIOUS), Some(0));
        assert_eq!(nt(&ctx, &mut memory, "NtReleaseSemaphore", &[u64::from(semaphore), 1, 0]), STATUS_SEMAPHORE_LIMIT_EXCEEDED);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenSemaphore", &[u64::from(OUT), 0x1F0003, a]), STATUS_SUCCESS);
        // A count above the maximum.
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSemaphore", &[u64::from(OUT), 0x1F0003, a, 2, 1]), STATUS_INVALID_PARAMETER);
    }
}

#[test]
fn a_section_made_in_a_directory_is_opened_through_it() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        let dir = directory(&ctx, &mut memory, CYGWIN_DIR);
        let a = attributes(&mut memory, dir, Some("shared.5"), OBJ_OPENIF | 0x40);
        memory.write_bytes(SIZE, &0x1_0000u64.to_le_bytes()).unwrap();
        // (PAGE_READWRITE, SEC_COMMIT, the paging file's.)
        let args = [u64::from(OUT), 0xF001F, a, u64::from(SIZE), 4, 0x800_0000, 0];
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSection", &args), STATUS_SUCCESS, "{ptr}");
        assert_ne!(out(&mut memory), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSection", &args), STATUS_OBJECT_NAME_EXISTS);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenSection", &[u64::from(OUT), 0xF001F, a]), STATUS_SUCCESS);
        let a = attributes(&mut memory, dir, Some("user.5"), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenSection", &[u64::from(OUT), 0xF001F, a]), STATUS_OBJECT_NAME_NOT_FOUND);
        // An executable's section is not made here.
        let a = attributes(&mut memory, 0, None, 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSection", &[u64::from(OUT), 0xF001F, a, 0, 2, SEC_IMAGE.into(), 0x44]), 0xC000_0002);
    }
}

#[test]
fn nt_query_system_time_is_the_system_time() {
    // Cygwin's spinlock gives up waiting after 15 seconds of it.
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        let before = crate::win32::clock::now_filetime();
        assert_eq!(nt(&ctx, &mut memory, "NtQuerySystemTime", &[0x100]), STATUS_SUCCESS);
        let time = memory.read_u64(0x100).unwrap();
        assert!(time >= before && time < before + 10_000_000 * 60, "{time} {before}");
    }
}

#[test]
fn a_symbolic_link_made_in_a_directory_is_opened_and_read_back() {
    // The MSYS2 runtime's `winpid.<id>` link to its pid (pinfo.cc,
    // #1999), 32- and 64-bit; another process opens it too.
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        let dir = directory(&ctx, &mut memory, &format!("{CYGWIN_DIR}-{ptr}"));
        const TARGET: u32 = 0x2000;
        const TARGET_TEXT: u32 = 0x2100;
        let put_string = |memory: &mut Sparse, text: &str, maximum: u16| {
            let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TARGET_TEXT, &units).unwrap();
            let mut string = vec![0u8; 2 * ptr as usize];
            string[..2].copy_from_slice(&(units.len() as u16).to_le_bytes());
            string[2..4].copy_from_slice(&maximum.to_le_bytes());
            string[ptr as usize..ptr as usize + 4].copy_from_slice(&TARGET_TEXT.to_le_bytes());
            memory.write_bytes(TARGET, &string).unwrap();
        };
        put_string(&mut memory, "4711", 8);
        let a = attributes(&mut memory, dir, Some("winpid.1234"), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSymbolicLinkObject", &[u64::from(OUT), 0xF0001, a, u64::from(TARGET)]), STATUS_SUCCESS);
        assert_ne!(out(&mut memory), 0);
        assert_eq!(nt(&ctx, &mut memory, "NtCreateSymbolicLinkObject", &[u64::from(OUT), 0xF0001, a, u64::from(TARGET)]), STATUS_OBJECT_NAME_COLLISION, "made twice");
        // Another process opens it by its name, in any case, and reads it.
        let (other, mut theirs) = process(ptr);
        let theirs_dir = directory(&other, &mut theirs, &format!("{CYGWIN_DIR}-{ptr}"));
        let a = attributes(&mut theirs, theirs_dir, Some("WINPID.1234"), 0);
        assert_eq!(nt(&other, &mut theirs, "NtOpenSymbolicLinkObject", &[u64::from(OUT), 1, a]), STATUS_SUCCESS);
        let link = out(&mut theirs);
        put_string(&mut theirs, "", 2);
        assert_eq!(nt(&other, &mut theirs, "NtQuerySymbolicLinkObject", &[u64::from(link), u64::from(TARGET), u64::from(SIZE)]), STATUS_BUFFER_TOO_SMALL);
        assert_eq!(theirs.read_u32(SIZE), Some(8), "the bytes it needs");
        put_string(&mut theirs, "", 64);
        assert_eq!(nt(&other, &mut theirs, "NtQuerySymbolicLinkObject", &[u64::from(link), u64::from(TARGET), 0]), STATUS_SUCCESS);
        assert_eq!(crate::win32::ntnative::unicode_string_at(&mut theirs, u64::from(TARGET)), "4711");
        // No such link; a handle that is none.
        let a = attributes(&mut theirs, theirs_dir, Some("winpid.9999"), 0);
        assert_eq!(nt(&other, &mut theirs, "NtOpenSymbolicLinkObject", &[u64::from(OUT), 1, a]), STATUS_OBJECT_NAME_NOT_FOUND);
        assert_eq!(nt(&other, &mut theirs, "NtQuerySymbolicLinkObject", &[0x7777, u64::from(TARGET), 0]), STATUS_INVALID_HANDLE);
    }
}

#[test]
fn the_object_manager_ignores_case() {
    // Cygwin's test: \SYSTEMROOT, asked for no access, is there.
    let (ctx, mut memory) = process(8);
    let a = attributes(&mut memory, 0, Some("\\SYSTEMROOT"), 0);
    assert_eq!(nt(&ctx, &mut memory, "NtOpenSymbolicLinkObject", &[u64::from(OUT), 0, a]), STATUS_ACCESS_DENIED);
    let a = attributes(&mut memory, 0, Some("\\NoSuchLink"), 0);
    assert_eq!(nt(&ctx, &mut memory, "NtOpenSymbolicLinkObject", &[u64::from(OUT), 0, a]), STATUS_OBJECT_NAME_NOT_FOUND);
}

#[test]
fn a_token_is_queried_and_adjusted_through_ntdll() {
    // cygheap_user::init: NtQueryInformationToken(TokenUser,
    // TokenPrimaryGroup); its privileges through NtAdjustPrivilegesToken.
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        assert_eq!(nt(&ctx, &mut memory, "NtOpenProcessToken", &[u64::MAX >> (64 - 8 * u64::from(ptr)), 0x28, u64::from(OUT)]), STATUS_SUCCESS);
        let token = out(&mut memory);
        for class in [1u64, 5] {
            assert_eq!(nt(&ctx, &mut memory, "NtQueryInformationToken", &[u64::from(token), class, 0x3000, 0x200, 0x2F00]), STATUS_SUCCESS, "class {class}");
            let needed = memory.read_u32(0x2F00).unwrap();
            assert!(needed > 8 && needed <= 0x200, "{needed}");
            assert_eq!(nt(&ctx, &mut memory, "NtQueryInformationToken", &[u64::from(token), class, 0x3000, 4, 0x2F00]), 0xC000_0023);
        }
        // TOKEN_PRIVILEGES: one, SeBackupPrivilege (17), enabled.
        memory.write_bytes(0x3400, &[1, 0, 0, 0, 17, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]).unwrap();
        let status = nt(&ctx, &mut memory, "NtAdjustPrivilegesToken", &[u64::from(token), 0, 0x3400, 0, 0, 0]);
        assert!(status == STATUS_SUCCESS || status == 0x106, "{status:#x}");
        assert_eq!(nt(&ctx, &mut memory, "NtQueryInformationToken", &[0x7770, 1, 0x3000, 0x200, 0x2F00]), STATUS_INVALID_HANDLE);
    }
}

#[test]
fn every_status_maps_back_to_its_error() {
    let (ctx, mut memory) = process(8);
    let mut dos = |status: u32| nt(&ctx, &mut memory, "RtlNtStatusToDosError", &[u64::from(status)]);
    for (error, status) in [(2, STATUS_OBJECT_NAME_NOT_FOUND), (6, STATUS_OBJECT_TYPE_MISMATCH), (183, STATUS_OBJECT_NAME_COLLISION)] {
        assert_eq!(status_of(error), status);
        assert_eq!(dos(status), error);
    }
    assert_eq!(dos(STATUS_MUTANT_NOT_OWNED), 288);
    assert_eq!(dos(STATUS_SEMAPHORE_LIMIT_EXCEEDED), 298);
}
