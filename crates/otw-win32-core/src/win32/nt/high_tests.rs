//! A 64-bit program's structures above 4 GiB with no low mirror reach
//! ntdll whole (#1919): the 64-bit MSYS2 runtime keeps its
//! UNICODE_STRINGs, OBJECT_ATTRIBUTES and outs in its heap at
//! 0x8_0000_0000, whose low half is 0. What a call gives is at the whole
//! address, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{memory::FullRegisters, pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> u64 {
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

/// A 64-bit thread whose stack is above 4 GiB (the MSYS2 runtime's at
/// 0x6_0000_0000): its registers at the call, where it goes on.
struct Thread {
    m: High,
    at_call: FullRegisters,
    resumed: Option<FullRegisters>,
}

const STACK: u64 = 0x6_0000_0F00;
const RETURN: u64 = 0x1_4000_1234;

impl Thread {
    fn new() -> Self {
        let mut m = High::new();
        let _ = m.write_u64_at(STACK, RETURN);
        let mut at_call = FullRegisters { rip: 0x7000_0010, eflags: 0x246, ..FullRegisters::default() };
        at_call.gpr[4] = STACK;
        Thread { m, at_call, resumed: None }
    }
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.at_call.clone())
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
}

#[test]
fn thread_contexts_and_process_queries_reach_outs_above_4_gib() {
    // GetThreadContext / SetThreadContext of the calling thread with the
    // CONTEXT on a heap above 4 GiB (#2007): Chromium's crash handler and
    // CoreCLR's suspension. Cut, ContextFlags was read at the low half.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = Thread::new();
    let context = HEAP + 0x1_0000;
    let _ = t.write_bytes_at(context, &[0xCC; 0x4D0]);
    let _ = t.write_u32_at(context + 0x30, 0x10_0003); // CONTEXT_CONTROL | CONTEXT_INTEGER
    let current = u64::MAX - 1;
    assert_eq!(call(&ctx, &mut t, "KERNEL32.dll", "GetThreadContext", &[current, context]), 1, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(t.read_u32_at(context + 0x30).unwrap() & 0x10_0003, 0x10_0003);
    // Rsp and Rip where the call returns: read off the stack above 4 GiB.
    assert_eq!(t.read_u64_at(context + 0x98), Some(STACK + 8));
    assert_eq!(t.read_u64_at(context + 0xF8), Some(RETURN));
    // SetThreadContext: the thread goes on at the CONTEXT's Rip.
    let _ = t.write_u64_at(context + 0xF8, 0x1_4000_5678);
    let _ = t.write_u32_at(context + 0x30, 0x10_0001);
    assert_eq!(call(&ctx, &mut t, "KERNEL32.dll", "SetThreadContext", &[current, context]), 1, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(t.resumed.as_ref().map(|r| r.rip), Some(0x1_4000_5678));
    low_half_untouched(&t.m);

    let (ctx, mut m) = x64();
    let process = u64::MAX;
    let kernel32 = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "KERNEL32.dll", name, args);
    // GetProcessTimes: four FILETIMEs, the exit time 0 while it runs.
    let times = HEAP + 0x100;
    let _ = m.write_bytes_at(times, &[0xEE; 32]);
    assert_eq!(kernel32(&mut m, "GetProcessTimes", &[process, times, times + 8, times + 16, times + 24]), 1);
    for out in [times, times + 16, times + 24] {
        assert_ne!(m.read_u64_at(out), Some(0xEEEE_EEEE_EEEE_EEEE), "{out:#x}");
    }
    assert_eq!(m.read_u64_at(times + 8), Some(0));
    // The flags, counts and numbers each written whole.
    for (name, args, out) in [
        ("GetThreadIOPendingFlag", [current, HEAP + 0x200], HEAP + 0x200),
        ("IsWow64Process", [process, HEAP + 0x210], HEAP + 0x210),
        ("GetProcessHandleCount", [process, HEAP + 0x220], HEAP + 0x220),
        ("GetThreadIdealProcessorEx", [current, HEAP + 0x230], HEAP + 0x230),
    ] {
        let _ = m.write_u32_at(out, 0xEEEE_EEEE);
        assert_eq!(kernel32(&mut m, name, &args), 1, "{name}");
        assert_ne!(m.read_u32_at(out), Some(0xEEEE_EEEE), "{name}");
    }
    let _ = m.write_u32_at(HEAP + 0x240, 0xEEEE_EEEE);
    kernel32(&mut m, "GetCurrentProcessorNumberEx", &[HEAP + 0x240]);
    assert_eq!(m.read_u32_at(HEAP + 0x240), Some(0));
    assert_eq!(kernel32(&mut m, "QueryUnbiasedInterruptTime", &[HEAP + 0x248]), 1);
    assert_eq!(kernel32(&mut m, "GetProcessHeaps", &[1, HEAP + 0x250]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x250), Some(0), "the heap");
    // The group affinity, the cycle times, the NUMA node (CoreCLR).
    let _ = m.write_bytes_at(HEAP + 0x300, &[0xEE; 16]);
    assert_eq!(kernel32(&mut m, "GetThreadGroupAffinity", &[current, HEAP + 0x300]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x300), Some(0xEEEE_EEEE_EEEE_EEEE), "the mask");
    assert_eq!(m.read_u16_at(HEAP + 0x308), Some(0), "group 0");
    let _ = m.write_bytes_at(HEAP + 0x320, &[0xEE; 16]);
    assert_eq!(kernel32(&mut m, "SetThreadGroupAffinity", &[current, HEAP + 0x300, HEAP + 0x320]), 1);
    assert_eq!(m.read_u16_at(HEAP + 0x328), Some(0), "the previous affinity's group");
    let _ = m.write_bytes_at(HEAP + 0x340, &4u16.to_le_bytes());
    assert_eq!(kernel32(&mut m, "GetProcessGroupAffinity", &[process, HEAP + 0x340, HEAP + 0x344]), 1);
    assert_eq!(m.read_u16_at(HEAP + 0x340), Some(1));
    for name in ["QueryThreadCycleTime", "QueryProcessCycleTime"] {
        let _ = m.write_u64_at(HEAP + 0x350, u64::MAX);
        assert_eq!(kernel32(&mut m, name, &[current, HEAP + 0x350]), 1, "{name}");
        assert_ne!(m.read_u64_at(HEAP + 0x350), Some(u64::MAX), "{name}");
    }
    let _ = m.write_u32_at(HEAP + 0x360, 0xEEEE_EEEE);
    assert_eq!(kernel32(&mut m, "GetNumaProcessorNodeEx", &[HEAP + 0x240, HEAP + 0x360]), 1);
    assert_eq!(m.read_u16_at(HEAP + 0x360), Some(0));
    // The processors: their records and CPU sets, the lengths whole.
    let _ = m.write_u32_at(HEAP + 0x400, 0x1000);
    assert_eq!(kernel32(&mut m, "GetLogicalProcessorInformationEx", &[0xFFFF, HEAP + 0x1000, HEAP + 0x400]), 1);
    let length = m.read_u32_at(HEAP + 0x400).unwrap();
    assert!(length > 0 && length < 0x1000);
    let record = m.read_u32_at(HEAP + 0x1004).unwrap();
    assert!(record > 0 && record <= length, "a record's size, {record}");
    assert_eq!(kernel32(&mut m, "GetSystemCpuSetInformation", &[0, 0, HEAP + 0x410, process, 0]), 0);
    let needed = m.read_u32_at(HEAP + 0x410).unwrap();
    assert!(needed >= 32);
    assert_eq!(kernel32(&mut m, "GetSystemCpuSetInformation", &[HEAP + 0x2000, u64::from(needed), HEAP + 0x410, process, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x2000), Some(32));
    // NtQueryInformationProcess: the basic information and the handles.
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryInformationProcess", &[process, 0, HEAP + 0x500, 48, HEAP + 0x5F0]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x500), Some(0x103), "STATUS_PENDING");
    assert_eq!(m.read_u64_at(HEAP + 0x520), Some(u64::from(ctx.shared.borrow().pid)));
    assert_eq!(m.read_u32_at(HEAP + 0x5F0), Some(48));
    let _ = m.write_u32_at(HEAP + 0x5F0, 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryInformationProcess", &[process, 58, HEAP + 0x600, 0x100, HEAP + 0x5F0]), 0);
    assert!(m.read_u32_at(HEAP + 0x5F0).is_some());
    // QueryFullProcessImageNameW: the path and its length.
    let _ = m.write_u32_at(HEAP + 0x700, 260);
    if kernel32(&mut m, "QueryFullProcessImageNameW", &[process, 0, HEAP + 0x800, HEAP + 0x700]) == 1 {
        let length = m.read_u32_at(HEAP + 0x700).unwrap() as usize;
        assert_eq!(wide(&mut m, HEAP + 0x800).len(), length);
    }
    low_half_untouched(&m);
}

#[test]
fn a_process_s_own_memory_is_read_written_and_queried_through_buffers_above_4_gib() {
    // ReadProcessMemory and its kin on the process itself (#2007): the
    // addresses, the buffers and the counts' outs whole.
    let (ctx, mut m) = x64();
    let process = u64::MAX;
    let _ = m.write_bytes_at(HEAP + 0x100, b"0123456789abcdef");
    for (name, from, to) in [("ReadProcessMemory", HEAP + 0x100, HEAP + 0x200), ("WriteProcessMemory", HEAP + 0x100, HEAP + 0x300)] {
        // (process, base, buffer, size, &done): read from base, written to it.
        let (base, buffer) = if name == "ReadProcessMemory" { (from, to) } else { (to, from) };
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", name, &[process, base, buffer, 16, HEAP + 0x400]), 1, "{name}");
        assert_eq!(m.read_bytes_at(to, 16).unwrap(), b"0123456789abcdef", "{name}");
        assert_eq!(m.read_u64_at(HEAP + 0x400), Some(16), "{name}");
        let _ = m.write_u64_at(HEAP + 0x400, 0);
    }
    assert_eq!(ntdll(&ctx, &mut m, "NtReadVirtualMemory", &[process, HEAP + 0x108, HEAP + 0x500, 8, HEAP + 0x400]), 0);
    assert_eq!(m.read_bytes_at(HEAP + 0x500, 8).unwrap(), b"89abcdef");
    assert_eq!(m.read_u64_at(HEAP + 0x400), Some(8));
    // A reservation above 4 GiB, queried, protected and freed through
    // the Ex and native forms, each out above 4 GiB.
    let region = 0x7_0000_0000u64;
    let _ = m.write_u64_at(HEAP + 0x800, region);
    let _ = m.write_u64_at(HEAP + 0x808, 0x1_0000);
    assert_eq!(ntdll(&ctx, &mut m, "NtAllocateVirtualMemory", &[process, HEAP + 0x800, 0, HEAP + 0x808, 0x2000, 4]), 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryVirtualMemory", &[process, region, 0, HEAP + 0xA00, 48, HEAP + 0xA40]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0xA00), Some(region), "BaseAddress");
    assert_eq!(m.read_u64_at(HEAP + 0xA40), Some(48), "the length returned");
    let _ = m.write_bytes_at(HEAP + 0xB00, &[0; 48]);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "VirtualQueryEx", &[process, region, HEAP + 0xB00, 48]), 48);
    assert_eq!(m.read_u64_at(HEAP + 0xB00), Some(region));
    let _ = m.write_u32_at(HEAP + 0xA50, 0xEEEE_EEEE);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "VirtualProtectEx", &[process, region, 0x1000, 2, HEAP + 0xA50]), 1);
    assert_ne!(m.read_u32_at(HEAP + 0xA50), Some(0xEEEE_EEEE), "the old protection");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "VirtualFreeEx", &[process, region, 0, 0x8000]), 1);
    low_half_untouched(&m);
}

#[test]
fn objects_sections_descriptors_and_timers_reach_names_and_outs_above_4_gib() {
    // The handles and objects family (#2007): what is asked of an object
    // written whole, the names it is made and opened by read whole.
    let (ctx, mut m) = x64();
    let kernel32 = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "KERNEL32.dll", name, args);
    let advapi32 = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "ADVAPI32.dll", name, args);
    // NtQueryObject(event, ObjectBasicInformation, buffer, length, &returned).
    let event = kernel32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
    assert_ne!(event, 0);
    let _ = m.write_bytes_at(HEAP + 0x100, &[0xEE; 0x38]);
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryObject", &[event, 0, HEAP + 0x100, 0x38, HEAP + 0x180]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x180), Some(0x38));
    assert_eq!(m.read_u32_at(HEAP + 0x108), Some(1), "HandleCount");
    // ObjectTypeInformation: the type's name, its UNICODE_STRING pointing
    // past the header, above 4 GiB.
    let status = ntdll(&ctx, &mut m, "NtQueryObject", &[event, 2, HEAP + 0x200, 0x100, HEAP + 0x184]);
    if status == 0 {
        let (length, _, buffer) = read_counted(&mut m, HEAP + 0x200);
        assert!(length > 0 && buffer > HEAP + 0x200, "{buffer:#x}");
        assert_eq!(wide(&mut m, buffer), "Event");
    }
    // NtQuerySection(section, SectionBasicInformation, buffer, length,
    // &returned) of a section NtCreateSection made, its handle above 4 GiB.
    let _ = m.write_u64_at(HEAP + 0x300, 0x1_0000);
    assert_eq!(ntdll(&ctx, &mut m, "NtCreateSection", &[HEAP + 0x308, 0xF_001F, 0, HEAP + 0x300, 4, 0x800_0000, 0]), 0);
    let section = m.read_u64_at(HEAP + 0x308).unwrap();
    assert_eq!(ntdll(&ctx, &mut m, "NtQuerySection", &[section, 0, HEAP + 0x320, 24, HEAP + 0x340]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x340), Some(24));
    assert_eq!(m.read_u64_at(HEAP + 0x330), Some(0x1_0000), "the maximum size");
    // A security descriptor's control and revision; an ACL's header.
    let _ = m.write_bytes_at(HEAP + 0x400, &[1, 0, 0x04, 0x80]);
    assert_eq!(advapi32(&mut m, "GetSecurityDescriptorControl", &[HEAP + 0x400, HEAP + 0x410, HEAP + 0x414]), 1);
    assert_eq!(m.read_u16_at(HEAP + 0x410), Some(0x8004));
    assert_eq!(m.read_u32_at(HEAP + 0x414), Some(1));
    assert_eq!(advapi32(&mut m, "InitializeAcl", &[HEAP + 0x500, 64, 2]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x500, 4).unwrap(), [2, 0, 64, 0]);
    // GetSecurityInfo(event, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION,
    // &owner, .., &descriptor): the pointers written above 4 GiB.
    assert_eq!(advapi32(&mut m, "GetSecurityInfo", &[event, 6, 1, HEAP + 0x600, 0, 0, 0, HEAP + 0x608]), 0);
    assert_ne!(m.read_u64_at(HEAP + 0x600), Some(0), "the owner");
    assert_ne!(m.read_u64_at(HEAP + 0x608), Some(0), "the descriptor");
    // A waitable timer made and opened by a name above 4 GiB, set with a
    // due time there.
    let name = put_wide(&mut m, HEAP + 0x700, "otw2007timer");
    let timer = kernel32(&mut m, "CreateWaitableTimerExW", &[0, name, 0, 0x1F_0003]);
    assert_ne!(timer, 0);
    let opened = kernel32(&mut m, "OpenWaitableTimerW", &[0x1F_0003, 0, name]);
    assert_ne!(opened, 0, "opened by its name");
    let _ = m.write_u64_at(HEAP + 0x780, (-10_000_000i64) as u64);
    assert_eq!(kernel32(&mut m, "SetWaitableTimer", &[timer, HEAP + 0x780, 0, 0, 0, 0]), 1);
    // Event tracing's registration handles.
    assert_eq!(advapi32(&mut m, "EventRegister", &[HEAP + 0x800, 0, 0, HEAP + 0x810]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x810), Some(0x4554_5700));
    low_half_untouched(&m);
}

#[test]
fn a_file_s_information_renames_links_and_locks_reach_structures_above_4_gib() {
    // The files family (#2007): SetFileInformationByHandle's information,
    // CreateHardLink's names and LockFileEx's OVERLAPPED whole. Qt's
    // QSaveFile renames through the handle; Rust's std deletes so.
    let drive = crate::win32::crt::TestDir::drive("files_2007");
    let (ctx, mut m) = x64();
    let kernel32 = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "KERNEL32.dll", name, args);
    let name = put_wide(&mut m, HEAP, "C:\\Two.txt");
    let file = kernel32(&mut m, "CreateFile2", &[name, 0xC001_0000, 7, 2, 0]);
    assert_ne!(file as u32, u32::MAX, "made");
    // FileDispositionInfo's BOOLEAN: pending, then not.
    let deleting = |m: &mut High| {
        assert_eq!(kernel32(m, "GetFileInformationByHandleEx", &[file, 1, HEAP + 0x300, 24]), 1);
        m.read_bytes_at(HEAP + 0x314, 1).unwrap()[0]
    };
    for pending in [1u8, 0] {
        let _ = m.write_bytes_at(HEAP + 0x200, &[pending]);
        assert_eq!(kernel32(&mut m, "SetFileInformationByHandle", &[file, 4, HEAP + 0x200, 1]), 1);
        assert_eq!(deleting(&mut m), pending);
    }
    // FILE_RENAME_INFO: ReplaceIfExists, RootDirectory, FileNameLength,
    // FileName.
    let target: Vec<u16> = "C:\\Three.txt".encode_utf16().collect();
    let mut info = vec![0u8; 20];
    info[16..20].copy_from_slice(&(target.len() as u32 * 2).to_le_bytes());
    info.extend(target.iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
    let _ = m.write_bytes_at(HEAP + 0x400, &info);
    assert_eq!(kernel32(&mut m, "SetFileInformationByHandle", &[file, 3, HEAP + 0x400, info.len() as u64]), 1, "error {}", ctx.shared.borrow().last_error);
    assert!(drive.join("Three.txt").exists() && !drive.join("Two.txt").exists());
    // LockFileEx at the OVERLAPPED's offset 100: unlocked there only.
    let overlapped = |m: &mut High, at: u64, offset: u32| {
        let _ = m.write_bytes_at(at, &[0; 32]);
        let _ = m.write_u32_at(at + 16, offset);
        at
    };
    let locked_at = overlapped(&mut m, HEAP + 0x500, 100);
    assert_eq!(kernel32(&mut m, "LockFileEx", &[file, 2, 0, 1, 0, locked_at]), 1);
    let elsewhere = overlapped(&mut m, HEAP + 0x540, 0);
    assert_eq!(kernel32(&mut m, "UnlockFileEx", &[file, 0, 1, 0, elsewhere]), 0, "nothing locked at 0");
    assert_eq!(kernel32(&mut m, "UnlockFileEx", &[file, 0, 1, 0, locked_at]), 1);
    assert_eq!(kernel32(&mut m, "CloseHandle", &[file]), 1);
    // CreateHardLinkW(new, existing, security).
    let new = put_wide(&mut m, HEAP + 0x600, "C:\\Link.txt");
    let existing = put_wide(&mut m, HEAP + 0x700, "C:\\Three.txt");
    assert_eq!(kernel32(&mut m, "CreateHardLinkW", &[new, existing, 0]), 1, "error {}", ctx.shared.borrow().last_error);
    assert!(drive.join("Link.txt").exists());
    low_half_untouched(&m);
}

#[test]
fn time_display_device_and_system_queries_write_their_outs_above_4_gib() {
    // The time and system information family (#2007): Qt 6 and Chromium
    // ask for the DPI, the displays, the computer's name and the locale
    // into buffers on their heaps.
    let (ctx, mut m) = x64();
    let out = |m: &mut High, dll: &str, name: &str, args: &[u64]| call(&ctx, m, dll, name, args);
    let _ = m.write_u64_at(HEAP + 0x100, u64::MAX);
    out(&mut m, "ntdll.dll", "RtlQueryPerformanceCounter", &[HEAP + 0x100]);
    assert_ne!(m.read_u64_at(HEAP + 0x100), Some(u64::MAX));
    assert_eq!(out(&mut m, "KERNEL32.dll", "GetUserDefaultLocaleName", &[HEAP + 0x200, 85]), 6);
    assert_eq!(wide(&mut m, HEAP + 0x200), "en-US");
    assert_eq!(out(&mut m, "KERNEL32.dll", "LCIDToLocaleName", &[0x409, HEAP + 0x240, 85, 0]), 6);
    assert_eq!(wide(&mut m, HEAP + 0x240), "en-US");
    // GetDpiForMonitor(monitor, type, &x, &y), GetProcessDpiAwareness.
    assert_eq!(out(&mut m, "SHCORE.dll", "GetDpiForMonitor", &[0x1_0001, 0, HEAP + 0x300, HEAP + 0x304]), 0);
    assert!(m.read_u32_at(HEAP + 0x300).unwrap() >= 96 && m.read_u32_at(HEAP + 0x304) == m.read_u32_at(HEAP + 0x300));
    let _ = m.write_u32_at(HEAP + 0x308, 0xEEEE_EEEE);
    assert_eq!(out(&mut m, "SHCORE.dll", "GetProcessDpiAwareness", &[0, HEAP + 0x308]), 0);
    assert!(m.read_u32_at(HEAP + 0x308).unwrap() <= 2);
    // DWM_TIMING_INFO: its size says how much; the rate 60 Hz.
    let _ = m.write_u32_at(HEAP + 0x400, 0x120);
    assert_eq!(out(&mut m, "dwmapi.dll", "DwmGetCompositionTimingInfo", &[0, HEAP + 0x400]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x404), Some(60));
    // EnumDisplayDevicesW(NULL, 0, &DISPLAY_DEVICEW, 0): one display.
    let _ = m.write_u32_at(HEAP + 0x1000, 840);
    assert_eq!(out(&mut m, "USER32.dll", "EnumDisplayDevicesW", &[0, 0, HEAP + 0x1000, 0]), 1);
    assert_eq!(wide(&mut m, HEAP + 0x1004), r"\\.\DISPLAY1");
    assert_eq!(m.read_u32_at(HEAP + 0x1000 + 324), Some(5));
    // The graphics adapter's device information and a property of it.
    put_wide(&mut m, HEAP + 0x4C0, "ROOT");
    let set = out(&mut m, "SETUPAPI.dll", "SetupDiGetClassDevsW", &[0, HEAP + 0x4C0, 0, 0x4]);
    assert_eq!(set, u64::from(crate::win32::devinfo::FIRST_SET));
    let _ = m.write_u32_at(HEAP + 0x500, 32);
    assert_eq!(out(&mut m, "SETUPAPI.dll", "SetupDiEnumDeviceInfo", &[set, 0, HEAP + 0x500]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x504, 16).unwrap(), crate::win32::gpu::class_guid());
    assert_eq!(m.read_u32_at(HEAP + 0x514), Some(1), "DevInst");
    if out(&mut m, "SETUPAPI.dll", "SetupDiGetDeviceRegistryPropertyW", &[set, HEAP + 0x500, 0, HEAP + 0x540, HEAP + 0x2000, 0x400, HEAP + 0x544]) == 1 {
        assert!(m.read_u32_at(HEAP + 0x544).unwrap() > 0, "the size");
        assert!(!wide(&mut m, HEAP + 0x2000).is_empty());
    }
    // GetComputerNameExW(ComputerNameNetBIOS, buffer, &size).
    let _ = m.write_u32_at(HEAP + 0x600, 64);
    assert_eq!(out(&mut m, "KERNEL32.dll", "GetComputerNameExW", &[0, HEAP + 0x640, HEAP + 0x600]), 1);
    assert_eq!(wide(&mut m, HEAP + 0x640).len() as u32, m.read_u32_at(HEAP + 0x600).unwrap());
    // timeGetDevCaps(&caps, size): 1 ms to 1,000,000 ms.
    assert_eq!(out(&mut m, "WINMM.dll", "timeGetDevCaps", &[HEAP + 0x700, 8]), 0);
    assert_eq!((m.read_u32_at(HEAP + 0x700), m.read_u32_at(HEAP + 0x704)), (Some(1), Some(1_000_000)));
    // CoGetApartmentType(&type, &qualifier) of a thread with no COM.
    out(&mut m, "ole32.dll", "CoGetApartmentType", &[HEAP + 0x710, HEAP + 0x714]);
    assert_eq!(m.read_u32_at(HEAP + 0x710), Some(u32::MAX));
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

#[test]
fn memory_bitmaps_hstrings_and_shell_strings_are_read_and_written_above_4_gib() {
    // The strings family (#2007): C++/WinRT's HSTRING references, the
    // C library's memcpy, RTL bitmaps and the shell's string copies on a
    // 64-bit heap above 4 GiB.
    let (ctx, mut m) = x64();
    let out = |m: &mut High, dll: &str, name: &str, args: &[u64]| call(&ctx, m, dll, name, args);
    // memcpy(to, from, n), memcmp, RtlCompareMemory.
    let _ = m.write_bytes_at(HEAP + 0x100, b"abcdef");
    assert_eq!(out(&mut m, "ntdll.dll", "memcpy", &[HEAP + 0x180, HEAP + 0x100, 6]), HEAP + 0x180);
    assert_eq!(m.read_bytes_at(HEAP + 0x180, 6).as_deref(), Some(&b"abcdef"[..]));
    assert_eq!(out(&mut m, "ntdll.dll", "memcmp", &[HEAP + 0x100, HEAP + 0x180, 6]), 0);
    let _ = m.write_bytes_at(HEAP + 0x184, b"X");
    assert_eq!(out(&mut m, "ntdll.dll", "RtlCompareMemory", &[HEAP + 0x100, HEAP + 0x180, 6]), 4);
    // RTL_BITMAP { size, buffer } with both above 4 GiB.
    let _ = m.write_bytes_at(HEAP + 0x240, &[0; 8]);
    out(&mut m, "ntdll.dll", "RtlInitializeBitMap", &[HEAP + 0x200, HEAP + 0x240, 64]);
    assert_eq!(m.read_u64_at(HEAP + 0x208), Some(HEAP + 0x240));
    out(&mut m, "ntdll.dll", "RtlSetBits", &[HEAP + 0x200, 3, 2]);
    assert_eq!(m.read_bytes_at(HEAP + 0x240, 1).as_deref(), Some(&[0x18u8][..]));
    assert_eq!(out(&mut m, "ntdll.dll", "RtlNumberOfSetBits", &[HEAP + 0x200]), 2);
    // An HSTRING reference: the text, the header and the out above 4 GiB.
    let text = put_wide(&mut m, HEAP + 0x300, "Windows.UI.ViewManagement.UISettings");
    assert_eq!(out(&mut m, "combase.dll", "WindowsCreateStringReference", &[text, 36, HEAP + 0x380, HEAP + 0x3C0]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x3C0), Some(HEAP + 0x380));
    assert_eq!(crate::win32::nt::hstring_text(&mut m, HEAP + 0x380), "Windows.UI.ViewManagement.UISettings");
    assert_eq!(out(&mut m, "combase.dll", "WindowsGetStringRawBuffer", &[HEAP + 0x380, HEAP + 0x3D0]), text);
    assert_eq!(m.read_u32_at(HEAP + 0x3D0), Some(36));
    // WindowsCreateString copies a text from above 4 GiB.
    assert_eq!(out(&mut m, "combase.dll", "WindowsCreateString", &[text, 7, HEAP + 0x3E0]), 0);
    let made = m.read_u64_at(HEAP + 0x3E0).unwrap();
    assert_eq!(crate::win32::nt::hstring_text(&mut m, made), "Windows");
    // SHStrDupW(text, &copy); the AppUserModelID kept and read back.
    let _ = m.write_u64_at(HEAP + 0x400, u64::MAX);
    let original = put_wide(&mut m, HEAP + 0x420, "copy me");
    assert_eq!(out(&mut m, "SHLWAPI.dll", "SHStrDupW", &[original, HEAP + 0x400]), 0);
    let copy = m.read_u64_at(HEAP + 0x400).unwrap();
    assert_eq!(wide(&mut m, copy), "copy me");
    let given = put_wide(&mut m, HEAP + 0x460, "OTW.High");
    assert_eq!(out(&mut m, "SHELL32.dll", "SetCurrentProcessExplicitAppUserModelID", &[given]), 0);
    assert_eq!(out(&mut m, "SHELL32.dll", "GetCurrentProcessExplicitAppUserModelID", &[HEAP + 0x4A0]), 0);
    let id = m.read_u64_at(HEAP + 0x4A0).unwrap();
    assert_eq!(wide(&mut m, id), "OTW.High");
    // CommandLineToArgvW(line, &count).
    let line = put_wide(&mut m, HEAP + 0x500, "prog.exe one");
    let argv = out(&mut m, "SHELL32.dll", "CommandLineToArgvW", &[line, HEAP + 0x580]);
    assert_eq!(m.read_u32_at(HEAP + 0x580), Some(2));
    let second = m.read_u64_at(argv + 8).unwrap();
    assert_eq!(wide(&mut m, second), "one");
    // The graphics and WinRT factories OTW has none of: their outs NULL.
    for (dll, name, args) in [
        ("dxgi.dll", "CreateDXGIFactory1", vec![HEAP + 0x600, HEAP + 0x700]),
        ("dxgi.dll", "CreateDXGIFactory2", vec![0, HEAP + 0x600, HEAP + 0x708]),
        ("d3d9.dll", "Direct3DCreate9Ex", vec![32, HEAP + 0x710]),
        ("combase.dll", "RoActivateInstance", vec![HEAP + 0x380, HEAP + 0x718]),
        ("SHELL32.dll", "SHGetPropertyStoreForWindow", vec![0, HEAP + 0x600, HEAP + 0x720]),
        ("SHELL32.dll", "SHGetPropertyStoreFromParsingName", vec![text, 0, 0, HEAP + 0x600, HEAP + 0x728]),
        ("d3d11.dll", "D3D11CreateDevice", vec![0, 1, 0, 0, 0, 0, 7, HEAP + 0x730, HEAP + 0x738, HEAP + 0x740]),
    ] {
        let at = *args.iter().max().unwrap();
        let _ = m.write_u64_at(at, u64::MAX);
        out(&mut m, dll, name, &args);
        assert_eq!(m.read_u64_at(at), Some(0), "{name}");
    }
    low_half_untouched(&m);
}

#[test]
fn display_modes_session_input_and_url_strings_reach_buffers_above_4_gib() {
    // `nt6::display` and `nt6::url` (#2007): Qt 6 asks for the display's
    // modes and the last input's time, the .NET loader canonicalizes its
    // code bases' URLs, all in a 64-bit heap above 4 GiB.
    let (ctx, mut m) = x64();
    let out = |m: &mut High, dll: &str, name: &str, args: &[u64]| call(&ctx, m, dll, name, args);
    // EnumDisplaySettingsW(NULL, ENUM_CURRENT_SETTINGS, &DEVMODEW): its
    // size kept; ChangeDisplaySettingsW(that mode, CDS_TEST) reads it
    // (cut, the low half was not there: DISP_CHANGE_BADPARAM).
    let devmode = HEAP + 0x1000;
    let _ = m.write_bytes_at(devmode + 68, &220u16.to_le_bytes());
    assert_eq!(out(&mut m, "USER32.dll", "EnumDisplaySettingsW", &[0, 0xFFFF_FFFF, devmode]), 1);
    assert_eq!(m.read_u16_at(devmode + 68), Some(220));
    assert_ne!(out(&mut m, "USER32.dll", "ChangeDisplaySettingsW", &[devmode, 2]) as u32 as i32, -5);
    // LASTINPUTINFO { cbSize 8, dwTime }.
    let _ = m.write_u32_at(HEAP + 0x100, 8);
    let _ = m.write_u32_at(HEAP + 0x104, 0xEEEE_EEEE);
    assert_eq!(out(&mut m, "USER32.dll", "GetLastInputInfo", &[HEAP + 0x100]), 1);
    assert_ne!(m.read_u32_at(HEAP + 0x104), Some(0xEEEE_EEEE));
    // WTSQuerySessionInformationW(server, session, WTSSessionId, &buffer, &bytes).
    assert_eq!(out(&mut m, "WTSAPI32.dll", "WTSQuerySessionInformationW", &[0, u64::from(u32::MAX), 4, HEAP + 0x200, HEAP + 0x208]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x200), Some(0));
    assert_eq!(m.read_u32_at(HEAP + 0x208), Some(4));
    // URLs: canonicalized into a buffer with its length above 4 GiB.
    let url = put_wide(&mut m, HEAP + 0x300, "file:///C:/a/../b.dll");
    let _ = m.write_u32_at(HEAP + 0x3F0, 128);
    assert_eq!(out(&mut m, "SHLWAPI.dll", "UrlCanonicalizeW", &[url, HEAP + 0x400, HEAP + 0x3F0, 0]), 0);
    let canonical = wide(&mut m, HEAP + 0x400);
    assert_eq!(m.read_u32_at(HEAP + 0x3F0), Some(canonical.encode_utf16().count() as u32));
    assert!(canonical.ends_with("b.dll") && !canonical.contains(".."), "{canonical}");
    let _ = m.write_u32_at(HEAP + 0x4F0, 128);
    let file_url = put_wide(&mut m, HEAP + 0x480, "file:///C:/b.dll");
    assert_eq!(out(&mut m, "SHLWAPI.dll", "PathCreateFromUrlW", &[file_url, HEAP + 0x500, HEAP + 0x4F0, 0]), 0);
    assert_eq!(wide(&mut m, HEAP + 0x500), r"C:\b.dll");
    // The string functions: addresses inside the strings, whole.
    let s = put_wide(&mut m, HEAP + 0x600, r"C:\dir\");
    assert_eq!(out(&mut m, "SHLWAPI.dll", "StrChrW", &[s, u64::from(b'd')]), s + 6);
    assert_eq!(out(&mut m, "SHLWAPI.dll", "StrRChrW", &[s, 0, u64::from(b'\\')]), s + 12);
    let same = put_wide(&mut m, HEAP + 0x680, r"c:\DIR\");
    assert_eq!(out(&mut m, "SHLWAPI.dll", "StrCmpIW", &[s, same]), 0);
    assert_eq!(out(&mut m, "SHLWAPI.dll", "PathRemoveBackslashW", &[s]), s + 12);
    assert_eq!(wide(&mut m, s), r"C:\dir");
    assert_eq!(out(&mut m, "SHLWAPI.dll", "PathIsURLW", &[url]), 1);
    low_half_untouched(&m);
}

#[test]
fn copy_file2_copy_file_ex_and_replace_file_take_paths_and_parameters_above_4_gib() {
    // CopyFile2 handed CopyFileW its paths cut, CopyFileExW and
    // ReplaceFileW theirs reordered (so never found whole), and
    // COPYFILE2_EXTENDED_PARAMETERS was not read (#2019).
    let drive = crate::win32::crt::TestDir::drive("copyfile2_2019");
    std::fs::write(drive.join("From.txt"), b"one").unwrap();
    let (ctx, mut m) = x64();
    let kernel32 = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "KERNEL32.dll", name, args);
    let from = put_wide(&mut m, HEAP, "C:\\From.txt");
    let to = put_wide(&mut m, HEAP + 0x100, "C:\\To.txt");
    assert_eq!(kernel32(&mut m, "CopyFile2", &[from, to, 0]), 0, "S_OK");
    assert_eq!(std::fs::read(drive.join("To.txt")).unwrap(), b"one");
    // COPYFILE2_EXTENDED_PARAMETERS { dwSize, dwCopyFlags, pfCancel,
    // pProgressRoutine, pvCallbackContext } above 4 GiB: with
    // COPY_FILE_FAIL_IF_EXISTS the copy is refused, without it made.
    std::fs::write(drive.join("From.txt"), b"two").unwrap();
    let params = HEAP + 0x200;
    m.write_bytes_at(params, &[0; 32]).unwrap();
    m.write_u32_at(params, 32).unwrap();
    m.write_u32_at(params + 4, 1).unwrap();
    assert_ne!(kernel32(&mut m, "CopyFile2", &[from, to, params]), 0, "a failure HRESULT");
    assert_eq!(std::fs::read(drive.join("To.txt")).unwrap(), b"one", "kept");
    m.write_u32_at(params + 4, 0).unwrap();
    assert_eq!(kernel32(&mut m, "CopyFile2", &[from, to, params]), 0);
    assert_eq!(std::fs::read(drive.join("To.txt")).unwrap(), b"two");
    // CopyFileExW(from, to, progress, data, &cancel, flags).
    let other = put_wide(&mut m, HEAP + 0x300, "C:\\Other.txt");
    assert_eq!(kernel32(&mut m, "CopyFileExW", &[from, other, 0, 0, 0, 0]), 1, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(std::fs::read(drive.join("Other.txt")).unwrap(), b"two");
    // ReplaceFileW(replaced, replacement, backup, flags, 0, 0).
    std::fs::write(drive.join("New.txt"), b"three").unwrap();
    let replacement = put_wide(&mut m, HEAP + 0x400, "C:\\New.txt");
    assert_eq!(kernel32(&mut m, "ReplaceFileW", &[other, replacement, 0, 0, 0, 0]), 1, "error {}", ctx.shared.borrow().last_error);
    assert_eq!(std::fs::read(drive.join("Other.txt")).unwrap(), b"three");
    assert!(!drive.join("New.txt").exists());
    low_half_untouched(&m);
}

#[test]
fn global_memory_status_ex_writes_a_64_bit_process_s_address_space_at_the_whole_address() {
    // VS Code (#1983): V8 sizes its code range from ullTotalVirtual.
    let (ctx, mut m) = x64();
    m.write_u32_at(HEAP + 0xA00, 64).unwrap();
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "GlobalMemoryStatusEx", &[HEAP + 0xA00]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0xA00), Some(64));
    assert_eq!(m.read_u64_at(HEAP + 0xA00 + 40), Some(0x7FFF_FFFE_0000), "ullTotalVirtual");
    low_half_untouched(&m);
}

#[test]
fn acl_functions_reach_an_acl_above_4_gib() {
    // VS Code's network sandbox (#1995) walks the ACL of a folder's
    // descriptor, in Chromium's heap, with GetAce; cut, it failed and the
    // program went on with no ACE.
    let (ctx, mut m) = x64();
    let acl = HEAP + 0xB00;
    // ACL revision 2, 28 bytes, one ACE: ACCESS_ALLOWED, 20 bytes,
    // GENERIC_ALL, S-1-1-0.
    let mut bytes = vec![2, 0, 28, 0, 1, 0, 0, 0, 0, 0, 20, 0];
    bytes.extend_from_slice(&0x1000_0000u32.to_le_bytes());
    bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    m.write_bytes_at(acl, &bytes).unwrap();
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "GetAce", &[acl, 0, HEAP + 0xC00]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0xC00), Some(acl + 8), "the ACE");
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "GetAclInformation", &[acl, HEAP + 0xC10, 12, 2]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0xC10), m.read_u32_at(HEAP + 0xC14)), (Some(1), Some(28)), "AclSizeInformation");
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "DeleteAce", &[acl, 0]), 1);
    assert_eq!(m.read_bytes_at(acl + 4, 2), Some(vec![0, 0]), "no ACE left");
    low_half_untouched(&m);
}

#[test]
fn locale_string_functions_reach_strings_in_a_dotnet_gc_heap_above_4_gib() {
    // A .NET program's strings are in its GC heap, above 4 GiB (#1995).
    // WPF's XAML reader compares type names with CompareStringEx and
    // looks for prefixes with FindNLSStringEx; cut, ILSpy's own
    // "viewModel:DebugStepsPaneModel" was not found and it stopped.
    let (ctx, mut m) = x64();
    let (a, b, c) = (put_wide(&mut m, HEAP + 0x100, "viewModel"), put_wide(&mut m, HEAP + 0x200, "VIEWMODEL"), put_wide(&mut m, HEAP + 0x300, "Model"));
    let k32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "KERNEL32.dll", name, args);
    let ignore_case = 1; // NORM_IGNORECASE
    assert_eq!(k32(&ctx, &mut m, "CompareStringEx", &[0, ignore_case, a, u64::from(u32::MAX), b, u64::from(u32::MAX), 0, 0, 0]), 2, "CSTR_EQUAL");
    assert_eq!(k32(&ctx, &mut m, "CompareStringEx", &[0, 0, a, 9, c, 5, 0, 0, 0]), 3, "CSTR_GREATER_THAN");
    // LCMAP_UPPERCASE into a buffer in the heap.
    assert_eq!(k32(&ctx, &mut m, "LCMapStringEx", &[0, 0x200, a, 9, HEAP + 0x400, 9, 0, 0, 0]), 9);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wide_n_at(&mut m, HEAP + 0x400, 9)), "VIEWMODEL");
    // FIND_FROMSTART: "Model" at 4, its length out in the heap.
    assert_eq!(k32(&ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, a, u64::from(u32::MAX), c, u64::from(u32::MAX), HEAP + 0x500, 0, 0, 0]), 4);
    assert_eq!(m.read_u32_at(HEAP + 0x500), Some(5), "the found length");
    // GetLocaleInfoEx reads the locale's name in the heap (LOCALE_SNAME).
    let name = put_wide(&mut m, HEAP + 0x600, "de-DE");
    assert_eq!(k32(&ctx, &mut m, "GetLocaleInfoEx", &[name, 0x5C, 0x3_0000, 16]), 6);
    assert_eq!(wide(&mut m, 0x3_0000), "de-DE");
    // wcscpy_s copies from and to the heap.
    assert_eq!(call(&ctx, &mut m, "ucrtbase.dll", "wcscpy_s", &[HEAP + 0x700, 16, a]), 0);
    assert_eq!(wide(&mut m, HEAP + 0x700), "viewModel");
    low_half_untouched(&m);
}

/// RtlFreeHeap and RtlReAllocateHeap of a block above 4 GiB whose low
/// half is one of the heap's (Round 18 of #2028): HeapFree and HeapReAlloc
/// were handed the low half and freed or moved that block.
#[test]
fn rtl_heap_calls_hand_on_a_block_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let heap = call(&ctx, &mut m, "KERNEL32.dll", "GetProcessHeap", &[]);
    let block = ntdll(&ctx, &mut m, "RtlAllocateHeap", &[heap, 0, 24]);
    assert!(block != 0 && block < 1 << 32);
    m.write_bytes_at(block, b"kept").unwrap();
    let alias = (1 << 32) | block;
    ntdll(&ctx, &mut m, "RtlFreeHeap", &[heap, 0, alias]);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "HeapSize", &[heap, 0, block]), 24, "the heap's block is still there");
    let moved = ntdll(&ctx, &mut m, "RtlReAllocateHeap", &[heap, 0, alias, 64]);
    assert_ne!(moved, block, "not the heap's block");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "HeapSize", &[heap, 0, block]), 24, "not moved");
    assert_eq!(m.read_bytes_at(block, 4).unwrap(), b"kept");
    assert_eq!(ntdll(&ctx, &mut m, "RtlFreeHeap", &[heap, 0, block]), 1);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "HeapSize", &[heap, 0, block]) as u32, u32::MAX, "freed");
}
