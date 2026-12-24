//! A 64-bit program's structures above 4 GiB with no low mirror reach
//! ntdll whole (#1919): the 64-bit MSYS2 runtime keeps its
//! UNICODE_STRINGs, OBJECT_ATTRIBUTES and outs in its heap at
//! 0x8_0000_0000, whose low half is 0. What a call gives is at the whole
//! address, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ntdll(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "ntdll.dll", name, args)
}

fn put_wide(m: &mut High, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

/// A UNICODE_STRING at `at` for the text at `buffer`.
fn counted(m: &mut High, at: u64, buffer: u64, text: &str) -> u64 {
    put_wide(m, buffer, text);
    let length = (text.encode_utf16().count() * 2) as u16;
    let mut head = length.to_le_bytes().to_vec();
    head.extend_from_slice(&(length + 2).to_le_bytes());
    head.extend_from_slice(&[0; 4]);
    head.extend_from_slice(&buffer.to_le_bytes());
    let _ = m.write_bytes_at(at, &head);
    at
}

/// The UNICODE_STRING at `at`: its length, room and buffer.
fn read_counted(m: &mut High, at: u64) -> (u16, u16, u64) {
    let head = m.read_bytes_at(at, 16).unwrap();
    (u16::from_le_bytes([head[0], head[1]]), u16::from_le_bytes([head[2], head[3]]), u64::from_le_bytes(head[8..16].try_into().unwrap()))
}

fn wide(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

/// Nothing was written in the low 64 KiB, where the high addresses' low
/// halves are.
fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn rtl_strings_objects_memory_and_times_reach_structures_above_4_gib() {
    let (ctx, mut m) = x64();
    // RtlInitUnicodeString(&string, text): the string points at the text.
    put_wide(&mut m, HEAP + 0x200, "C:\\msys64");
    let _ = ntdll(&ctx, &mut m, "RtlInitUnicodeString", &[HEAP + 0x100, HEAP + 0x200]);
    assert_eq!(read_counted(&mut m, HEAP + 0x100), (18, 20, HEAP + 0x200));
    // RtlAppendUnicodeToString into its own buffer, above 4 GiB.
    counted(&mut m, HEAP + 0x300, HEAP + 0x340, "usr");
    let _ = m.write_bytes_at(HEAP + 0x302, &64u16.to_le_bytes());
    put_wide(&mut m, HEAP + 0x3C0, "\\bin");
    assert_eq!(ntdll(&ctx, &mut m, "RtlAppendUnicodeToString", &[HEAP + 0x300, HEAP + 0x3C0]), 0);
    assert_eq!(read_counted(&mut m, HEAP + 0x300).0, 14);
    assert_eq!(wide(&mut m, HEAP + 0x340), "usr\\bin");
    // RtlCreateUnicodeStringFromAsciiz: from ANSI text above 4 GiB.
    let _ = m.write_bytes_at(HEAP + 0x400, b"cygwin1\0");
    assert_eq!(ntdll(&ctx, &mut m, "RtlCreateUnicodeStringFromAsciiz", &[HEAP + 0x440, HEAP + 0x400]), 1);
    let (length, _, buffer) = read_counted(&mut m, HEAP + 0x440);
    assert_eq!(length, 14);
    assert_eq!(wide(&mut m, buffer), "cygwin1");
    // NtCreateEvent / NtOpenEvent: OBJECT_ATTRIBUTES and its name above
    // 4 GiB, the handle written there.
    let name = counted(&mut m, HEAP + 0x500, HEAP + 0x540, "\\BaseNamedObjects\\otw1919high");
    let mut attributes = vec![0u8; 48];
    attributes[..4].copy_from_slice(&48u32.to_le_bytes());
    attributes[16..24].copy_from_slice(&name.to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x600, &attributes);
    assert_eq!(ntdll(&ctx, &mut m, "NtCreateEvent", &[HEAP + 0x700, 0x1F_0003, HEAP + 0x600, 0, 0]), 0);
    assert_ne!(m.read_u64_at(HEAP + 0x700).unwrap(), 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtOpenEvent", &[HEAP + 0x708, 0x1F_0003, HEAP + 0x600]), 0);
    assert_ne!(m.read_u64_at(HEAP + 0x708).unwrap(), 0);
    // NtAllocateVirtualMemory(process, &base, zero bits, &size, type,
    // protection): both outs above 4 GiB, and the base asked for there
    // too (as the MSYS2 runtime reserves its heap), whole.
    let _ = m.write_u64_at(HEAP + 0x800, 0x7_0000_0000);
    let _ = m.write_u64_at(HEAP + 0x808, 0x1_0000);
    let status = ntdll(&ctx, &mut m, "NtAllocateVirtualMemory", &[u64::MAX, HEAP + 0x800, 0, HEAP + 0x808, 0x2000, 4]);
    assert_eq!(status, 0, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(m.read_u64_at(HEAP + 0x800), Some(0x7_0000_0000));
    assert_eq!(m.read_u64_at(HEAP + 0x808), Some(0x1_0000));
    // NtQuerySystemTime and RtlGetNtVersionNumbers.
    assert_eq!(ntdll(&ctx, &mut m, "NtQuerySystemTime", &[HEAP + 0x900]), 0);
    assert_ne!(m.read_u64_at(HEAP + 0x900).unwrap(), 0);
    let _ = ntdll(&ctx, &mut m, "RtlGetNtVersionNumbers", &[HEAP + 0x910, HEAP + 0x914, HEAP + 0x918]);
    assert_ne!(m.read_u32_at(HEAP + 0x910).unwrap(), 0);
    assert_ne!(m.read_u32_at(HEAP + 0x918).unwrap(), 0);
    low_half_untouched(&m);
}

#[test]
fn create_file2_opens_a_name_and_parameters_above_4_gib() {
    // CreateFile2(name, access, share, disposition, &parameters) hands
    // CreateFileW its own call's arguments (#1963): the name was cut.
    let drive = crate::win32::crt::TestDir::drive("createfile2_1963");
    std::fs::write(drive.join("High.txt"), b"x").unwrap();
    let (ctx, mut m) = x64();
    let name = put_wide(&mut m, HEAP, "C:\\High.txt");
    // CREATEFILE2_EXTENDED_PARAMETERS: size, attributes, flags, QoS flags,
    // security attributes, template.
    let params = HEAP + 0x200;
    m.write_bytes_at(params, &[0; 0x28]).unwrap();
    m.write_u32_at(params, 0x28).unwrap();
    m.write_u32_at(params + 4, 0x80).unwrap();
    for parameters in [0, params] {
        let handle = call(&ctx, &mut m, "KERNEL32.dll", "CreateFile2", &[name, 0x8000_0000, 7, 3, parameters]);
        assert_ne!(handle as u32, u32::MAX, "opened, parameters {parameters:#x}");
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "CloseHandle", &[handle]), 1);
    }
    let missing = put_wide(&mut m, HEAP + 0x100, "C:\\Missing.txt");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "CreateFile2", &[missing, 0x8000_0000, 7, 3, 0]) as u32, u32::MAX);
    low_half_untouched(&m);
}

#[test]
fn an_slist_above_4_gib_pushes_and_pops_its_entries_whole() {
    // The header and the entries in a heap above 4 GiB (#1963): cut, the
    // header was read at the low half and the entries' addresses lost
    // their high halves.
    let (ctx, mut m) = x64();
    let head = HEAP + 0x100;
    let (one, two) = (HEAP + 0x200, 0x9_0000_0010u64);
    call(&ctx, &mut m, "KERNEL32.dll", "InitializeSListHead", &[head]);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InterlockedPushEntrySList", &[head, one]), 0, "was empty");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InterlockedPushEntrySList", &[head, two]), one);
    assert_eq!(m.read_u64_at(two), Some(one), "the new entry links to the old");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "QueryDepthSList", &[head]), 2);
    assert_eq!(ntdll(&ctx, &mut m, "RtlInterlockedPopEntrySList", &[head]), two);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InterlockedPopEntrySList", &[head]), one);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InterlockedPopEntrySList", &[head]), 0, "empty again");
    call(&ctx, &mut m, "KERNEL32.dll", "InterlockedPushEntrySList", &[head, two]);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InterlockedFlushSList", &[head]), two);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "QueryDepthSList", &[head]), 0);
    low_half_untouched(&m);
}
