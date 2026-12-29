//! A 64-bit program's locks above 4 GiB are set up at their whole
//! addresses: VS Code (Chromium) initialises its critical sections, slim
//! locks, condition variables and one-time initialisations in its heap
//! above 4 GiB, and each one written at the low half left the program's
//! own uninitialised and cleared other memory. They are waited for, given
//! back and woken at their whole addresses too (#1982).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};
use super::{use_up_slice, would_wake};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn locks_above_4_gib_are_initialised_at_their_whole_addresses() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x200]);
    // InitializeCriticalSectionEx(section, spin count, flags) and the
    // older forms: a CRITICAL_SECTION of 40 bytes, LockCount -1.
    assert_eq!(call(&ctx, &mut m, "InitializeCriticalSectionEx", &[HEAP, 4000, 0]), 1);
    call(&ctx, &mut m, "InitializeCriticalSection", &[HEAP + 0x40]);
    for section in [HEAP, HEAP + 0x40] {
        let bytes = m.read_bytes_at(section, 40).unwrap();
        assert_eq!(&bytes[..4], &[0; 4], "{section:#x}");
        assert_eq!(&bytes[4..8], &[0xFF; 4], "LockCount at {section:#x}");
        assert!(bytes[8..].iter().all(|&b| b == 0), "{section:#x}");
        assert_eq!(m.read_bytes_at(section + 40, 1).unwrap(), [0xAA], "nothing past it");
    }
    // InitializeSRWLock, InitializeConditionVariable, InitOnceInitialize:
    // a pointer-sized 0; InitializeSListHead: 16 bytes of 0.
    for (name, at) in [("InitializeSRWLock", HEAP + 0x80), ("InitializeConditionVariable", HEAP + 0x90), ("InitOnceInitialize", HEAP + 0xA0)] {
        call(&ctx, &mut m, name, &[at]);
        assert_eq!((m.read_u64_at(at), m.read_bytes_at(at + 8, 1).unwrap()), (Some(0), vec![0xAA]), "{name}");
    }
    call(&ctx, &mut m, "InitializeSListHead", &[HEAP + 0xC0]);
    assert_eq!(m.read_bytes_at(HEAP + 0xC0, 17).unwrap(), [&[0u8; 16][..], &[0xAA]].concat());
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// [`High`] as thread `thread` of the process sees it: a thread that
/// waits, or whose time slice is up (`sync::preempt`), comes off the
/// CPU, its call made again later, as one of Chromium's does.
struct OnThread {
    m: High,
    thread: u32,
    off_cpu: bool,
}

impl GuestMemory for OnThread {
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
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        self.off_cpu = true;
        true
    }
    fn create_thread(&mut self, _entry: u32, _param: u32, _stack_size: u32) -> Option<u32> {
        Some(0x701)
    }
}

impl OnThread {
    fn new() -> Self {
        Self { m: High::new(), thread: 1, off_cpu: false }
    }

    fn call(&mut self, ctx: &ApiContext, thread: u32, dll: &str, name: &str, args: &[u64]) -> u64 {
        self.thread = thread;
        {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(wait) = shared.sync.waits.remove(&thread) {
                shared.sync.resumed.insert(thread, wait);
                shared.sync.remaking.insert(thread);
            }
        }
        let import = ImportName::ByName(name.into());
        let args = Args::new(args.to_vec(), true);
        let mut remade = 0;
        let value = loop {
            self.off_cpu = false;
            let outcome = SystemCalls::call(ctx, self, dll, &import, &args, 0);
            let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
            // A call whose time slice was up (`sync::preempt`) came off
            // without a wait: the runner makes it again.
            if !self.off_cpu || ctx.shared.borrow().sync.waits_for_thread(thread) {
                break outcome.wide.unwrap_or(u64::from(outcome.value));
            }
            remade += 1;
            assert!(remade < 10_000, "{name} never gets the CPU");
        };
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.resumed.remove(&thread);
        shared.sync.remaking.remove(&thread);
        value
    }

    fn written_low(&self) -> Vec<u32> {
        (0..0x1_0000u32).filter(|a| self.m.low.memory.0.contains_key(a)).take(4).collect()
    }
}

#[test]
fn a_contended_critical_section_above_4_gib_is_waited_for_and_given_back_at_its_whole_address() {
    // Chromium's CRITICAL_SECTIONs are in its heap above 4 GiB (#1982):
    // its own code takes a free one; a thread that finds it taken comes
    // to EnterCriticalSection, which used the low half of its address,
    // never saw the owner and changed other memory.
    use crate::win32::native::{CS_OWNER, CS_RECURSION};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = OnThread::new();
    let section = 0x1984_000d_4018u64;
    let waiters = section + 24;
    t.call(&ctx, 1, "KERNEL32.dll", "InitializeCriticalSection", &[section]);
    // Thread 1 owns it (as its own code takes it), also when its time
    // slice is up as the call begins.
    use_up_slice(&ctx);
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "EnterCriticalSection", &[section]), 1);
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(1));
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "EnterCriticalSection", &[section]), 1, "again, recursively");
    assert_eq!(t.read_u32_at(section + u64::from(CS_RECURSION)), Some(2));
    // Thread 2 cannot try it, and waits for it off the CPU.
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "TryEnterCriticalSection", &[section]), 0);
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "EnterCriticalSection", &[section]), 0);
    assert_eq!(ctx.shared.borrow().sync.waits[&2].section, section, "the wait is on the whole address");
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(1), "still thread 1's");
    // A waiter counted (as the program's own LeaveCriticalSection looks)
    // is counted at the whole address.
    t.write_u32_at(waiters, 1).unwrap();
    // Thread 1 gives it back twice; the second time it is free.
    t.call(&ctx, 1, "KERNEL32.dll", "LeaveCriticalSection", &[section]);
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(1));
    t.call(&ctx, 1, "KERNEL32.dll", "LeaveCriticalSection", &[section]);
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(0));
    // Thread 2's call made again takes it.
    t.write_u32_at(waiters, 0).unwrap();
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "EnterCriticalSection", &[section]), 1);
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(2));
    assert_eq!(t.read_u32_at(section + u64::from(CS_RECURSION)), Some(1));
    assert_eq!(t.written_low(), Vec::<u32>::new(), "nothing written at the low halves");
}

#[test]
fn a_condition_variable_above_4_gib_sleeps_and_wakes_at_its_whole_address() {
    // SleepConditionVariableCS [1984000d4040, 1984000d4018, ffffffff]
    // reached OTW as [d4040, d4018, ffffffff] (#1982).
    use crate::win32::native::CS_OWNER;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = OnThread::new();
    let (cv, section) = (0x1984_000d_4040u64, 0x1984_000d_4018u64);
    t.call(&ctx, 2, "KERNEL32.dll", "InitializeCriticalSection", &[section]);
    t.call(&ctx, 2, "KERNEL32.dll", "InitializeConditionVariable", &[cv]);
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "EnterCriticalSection", &[section]), 1);
    // Thread 2 sleeps on it, giving the section up; off the CPU.
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "SleepConditionVariableCS", &[cv, section, u64::from(u32::MAX)]), 0);
    assert_eq!(ctx.shared.borrow().sync.waits[&2].wake_key, cv, "asleep on the whole address");
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(0), "the section given up");
    // Thread 1 takes the section and wakes it.
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "EnterCriticalSection", &[section]), 1);
    t.call(&ctx, 1, "KERNEL32.dll", "WakeConditionVariable", &[cv]);
    assert!(would_wake(&ctx.shared.borrow().sync, &ctx.shared.borrow().sync.waits[&2]), "woken at the whole address");
    t.call(&ctx, 1, "KERNEL32.dll", "LeaveCriticalSection", &[section]);
    // Thread 2's call made again is woken and has the section back.
    assert_eq!(t.call(&ctx, 2, "KERNEL32.dll", "SleepConditionVariableCS", &[cv, section, u64::from(u32::MAX)]), 1);
    assert_eq!(t.read_u32_at(section + u64::from(CS_OWNER)), Some(2));
    assert_eq!(t.written_low(), Vec::<u32>::new(), "nothing written at the low halves");
}

#[test]
fn slim_locks_and_address_waits_above_4_gib_use_their_whole_addresses() {
    use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = OnThread::new();
    let (lock, cv) = (0x1984_000d_5000u64, 0x1984_000d_5008u64);
    t.call(&ctx, 1, "KERNEL32.dll", "InitializeSRWLock", &[lock]);
    // Shared twice, then exclusive refused while read.
    t.call(&ctx, 1, "KERNEL32.dll", "AcquireSRWLockShared", &[lock]);
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "TryAcquireSRWLockShared", &[lock]), 1);
    assert_eq!(t.read_u32_at(lock), Some(2 * SRW_READER));
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "TryAcquireSRWLockExclusive", &[lock]), 0);
    t.call(&ctx, 1, "KERNEL32.dll", "ReleaseSRWLockShared", &[lock]);
    t.call(&ctx, 1, "KERNEL32.dll", "ReleaseSRWLockShared", &[lock]);
    assert_eq!(t.read_u32_at(lock), Some(0));
    // Thread 1 holds it exclusively; thread 2 waits for it off the CPU.
    t.call(&ctx, 1, "KERNEL32.dll", "AcquireSRWLockExclusive", &[lock]);
    assert_eq!(t.read_u32_at(lock), Some(SRW_EXCLUSIVE));
    t.call(&ctx, 2, "KERNEL32.dll", "AcquireSRWLockExclusive", &[lock]);
    assert_eq!(ctx.shared.borrow().sync.waits[&2].srw, lock);
    // SleepConditionVariableSRW gives it up at its whole address.
    assert_eq!(t.call(&ctx, 1, "KERNEL32.dll", "SleepConditionVariableSRW", &[cv, lock, u64::from(u32::MAX), 0]), 0);
    assert_eq!(t.read_u32_at(lock), Some(0));
    assert_eq!(ctx.shared.borrow().sync.waits[&1].wake_key, cv);
    // ntdll's forms too.
    t.call(&ctx, 2, "ntdll.dll", "RtlAcquireSRWLockShared", &[lock]);
    assert_eq!(t.read_u32_at(lock), Some(SRW_READER));
    t.call(&ctx, 2, "ntdll.dll", "RtlReleaseSRWLockShared", &[lock]);
    assert_eq!(t.read_u32_at(lock), Some(0));
    t.call(&ctx, 2, "ntdll.dll", "RtlWakeAllConditionVariable", &[cv]);
    assert_eq!(ctx.shared.borrow().sync.wakes[&cv].all, 1);
    // WaitOnAddress / WakeByAddressSingle on a word above 4 GiB.
    let (word, compare) = (0x1984_000d_6000u64, 0x1984_000d_6008u64);
    t.write_u32_at(word, 5).unwrap();
    t.write_u32_at(compare, 5).unwrap();
    let synch = "api-ms-win-core-synch-l1-2-0.dll";
    t.call(&ctx, 2, synch, "WaitOnAddress", &[word, compare, 4, u64::from(u32::MAX)]);
    assert_eq!(ctx.shared.borrow().sync.waits[&2].address, word);
    t.call(&ctx, 1, synch, "WakeByAddressSingle", &[word]);
    assert!(would_wake(&ctx.shared.borrow().sync, &ctx.shared.borrow().sync.waits[&2]), "woken at the whole address");
    // A different value: no wait.
    t.write_u32_at(compare, 6).unwrap();
    assert_eq!(t.call(&ctx, 2, synch, "WaitOnAddress", &[word, compare, 4, u64::from(u32::MAX)]), 1);
    assert_eq!(t.written_low(), Vec::<u32>::new(), "nothing written at the low halves");
}

#[test]
fn create_process_reads_a_startupinfoex_and_environment_above_4_gib_whole() {
    // Chromium (VS Code, #1983) starts its GPU and utility processes with
    // the command line, the environment block, a STARTUPINFOEX and its
    // attribute list (the handles to inherit) in its heap above 4 GiB.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let base = 0x1984_000d_9000u64;
    let (environment, info, list, handles, title) = (base, base + 0x200, base + 0x300, base + 0x400, base + 0x500);
    let block: Vec<u8> = "A=1\0B=2\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(environment, &block).unwrap();
    let units: Vec<u16> = "Chromium".encode_utf16().collect();
    crate::win32::unicode::write_wide_at(&mut m, title, &units, true);
    // STARTUPINFOEX (112 bytes): cb, lpTitle (the 3rd pointer), dwFlags
    // at 60 (STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES), wShowWindow at
    // 64, the standard handles from 80, the attribute list at 104.
    m.write_u32_at(info, 112).unwrap();
    m.write_u64_at(info + 24, title).unwrap();
    m.write_u32_at(info + 60, 0x101).unwrap();
    m.write_bytes_at(info + 64, &[3, 0]).unwrap();
    for (index, handle) in [0x11u64, 0x22, 0x33].into_iter().enumerate() {
        m.write_u64_at(info + 80 + 8 * index as u64, handle).unwrap();
    }
    m.write_u64_at(info + 104, list).unwrap();
    // The attribute list as InitializeProcThreadAttributeList makes it:
    // its mark, one entry, PROC_THREAD_ATTRIBUTE_HANDLE_LIST of two.
    m.write_u32_at(list, 0x4C57_544F).unwrap();
    m.write_u32_at(list + 4, 1).unwrap();
    m.write_u64_at(list + 8, 0x2_0002).unwrap();
    m.write_u64_at(list + 16, handles).unwrap();
    m.write_u64_at(list + 24, 16).unwrap();
    m.write_u64_at(handles, 0x44).unwrap();
    m.write_u64_at(handles + 8, 0x48).unwrap();
    let wide = [0, 0, 0, 0, 1, 0x8_0400, environment, 0, info, 0];
    let narrow: Vec<u32> = wide.iter().map(|&a| a as u32).collect();
    let options = crate::win32::x64::as_call(&ctx, &wide, || super::launch_options(&ctx, &mut m, &narrow, true));
    assert_eq!(options.environment, Some(vec!["A=1".to_string(), "B=2".to_string()]));
    assert_eq!(options.handles, Some(vec![0x44, 0x48]));
    assert_eq!(options.std_handles, Some([0x11, 0x22, 0x33]));
    assert_eq!(options.show, Some(3));
    assert_eq!(options.title.as_deref(), Some("Chromium"));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn proc_thread_attribute_lists_above_4_gib_are_made_at_their_whole_addresses() {
    // VS Code's main process (#2173) makes the list of each child it
    // starts in its heap above 4 GiB, its low half inside Code.exe's
    // image: zeroed and written there, its code was the list's entries.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (list, size, policy, handles) = (0x12d4_0043_f250u64, 0x12d4_0043_f200u64, 0x12d4_0043_f400u64, 0x12d4_0043_f500u64);
    m.write_bytes_at(list, &[0xAA; 0x100]).unwrap();
    // The size first (ERROR_INSUFFICIENT_BUFFER), at its whole address.
    assert_eq!(call(&ctx, &mut m, "InitializeProcThreadAttributeList", &[0, 2, 0, size]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 122);
    let needed = m.read_u64_at(size).unwrap();
    assert!((48..0x100).contains(&needed), "{needed}");
    assert_eq!(call(&ctx, &mut m, "InitializeProcThreadAttributeList", &[list, 2, 0, size]), 1);
    assert_eq!(m.read_bytes_at(list, needed as usize), Some(vec![0; needed as usize]), "the list zeroed whole");
    // Chromium's two: the mitigation policy, the handles to inherit.
    m.write_u64_at(handles, 0x44).unwrap();
    m.write_u64_at(handles + 8, 0x48).unwrap();
    assert_eq!(call(&ctx, &mut m, "UpdateProcThreadAttribute", &[list, 0, 0x2_0007, policy, 16, 0, 0]), 1);
    assert_eq!(call(&ctx, &mut m, "UpdateProcThreadAttribute", &[list, 0, 0x2_0002, handles, 16, 0, 0]), 1);
    assert_eq!(m.read_u32_at(list + 4), Some(2));
    assert_eq!(m.read_u64_at(list + 8), Some(0x2_0007));
    assert_eq!(m.read_u64_at(list + 16), Some(policy));
    assert_eq!(m.read_u64_at(list + 32), Some(0x2_0002));
    assert_eq!(m.read_u64_at(list + 40), Some(handles));
    // CreateProcess finds the handles in it.
    let info = 0x12d4_0043_f600u64;
    m.write_u32_at(info, 112).unwrap();
    m.write_u64_at(info + 104, list).unwrap();
    let wide = [0, 0, 0, 0, 1, 0x8_0000, 0, 0, info, 0];
    let narrow: Vec<u32> = wide.iter().map(|&a| a as u32).collect();
    let options = crate::win32::x64::as_call(&ctx, &wide, || super::launch_options(&ctx, &mut m, &narrow, true));
    assert_eq!(options.handles, Some(vec![0x44, 0x48]));
    let low = list as u32;
    let written: Vec<u32> = (low - 0x100..low + 0x500).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn create_thread_writes_its_id_at_the_whole_address() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut t = OnThread::new();
    let (parameter, id_out) = (0x1984_000d_7000u64, 0x1984_000d_7100u64);
    t.write_u32_at(id_out, 0xAAAA_AAAA).unwrap();
    let handle = t.call(&ctx, 1, "KERNEL32.dll", "CreateThread", &[0, 0, 0x0040_1000, parameter, 0, id_out]);
    assert_ne!(handle, 0);
    assert_eq!(ctx.shared.borrow().sync.starts.values().next().map(|s| s.1), Some(parameter), "the parameter whole");
    assert_eq!(t.read_u32_at(id_out), Some(0x701), "the id at the whole address");
    assert_eq!(t.written_low(), Vec::<u32>::new(), "nothing written at the low halves");
    // No parameter, and flags (32 bits wide) with something left in their
    // upper half, as OpenConsole.exe starts its request thread (#2307):
    // the parameter is none, not the flags.
    ctx.shared.borrow_mut().sync.starts.clear();
    assert_ne!(t.call(&ctx, 1, "KERNEL32.dll", "CreateThread", &[0, 0, 0x0040_1000, 0, 0x5348_0000_0000, 0]), 0);
    assert_eq!(ctx.shared.borrow().sync.starts.values().next().map(|s| s.1), Some(0));
}

/// SECURITY_ATTRIBUTES at `at` (a 64-bit program's: length, the
/// descriptor's pointer at 8, bInheritHandle at 16), its descriptor at
/// `descriptor` (0: none).
fn attributes(m: &mut High, at: u64, descriptor: u64, inherit: bool) -> u64 {
    let _ = m.write_u32_at(at, 24);
    let _ = m.write_u64_at(at + 8, descriptor);
    let _ = m.write_u32_at(at + 16, u32::from(inherit));
    at
}

/// A self-relative security descriptor at `at` whose DACL is empty: no
/// one may open the object.
fn empty_dacl(m: &mut High, at: u64) -> u64 {
    // Revision 1, SE_SELF_RELATIVE | SE_DACL_PRESENT, the DACL at 20.
    let mut bytes = vec![1, 0, 0x04, 0x80];
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&20u32.to_le_bytes());
    // ACL revision 2, 8 bytes, no ACE.
    bytes.extend_from_slice(&[2, 0, 8, 0, 0, 0, 0, 0]);
    let _ = m.write_bytes_at(at, &bytes);
    at
}

fn name_at(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::win32::unicode::write_wide_at(m, at, &units, true);
    at
}

#[test]
fn named_objects_take_their_names_and_security_attributes_above_4_gib_whole() {
    // CreateEventW/CreateMutexW/CreateSemaphoreW and their Ex and Open
    // forms read the name and the SECURITY_ATTRIBUTES (and its
    // descriptor) at their low halves (#2019): a 64-bit program whose
    // name string is in its heap above 4 GiB got an unnamed object.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    const EVENT_MODIFY_STATE: u64 = 2;
    const SYNCHRONIZE: u64 = 0x10_0000;
    let mut cases = Vec::new();
    for (i, (create, open)) in [
        ("CreateEventW", "OpenEventW"),
        ("CreateEventExW", "OpenEventW"),
        ("CreateMutexW", "OpenMutexW"),
        ("CreateMutexExW", "OpenMutexW"),
        ("CreateSemaphoreW", "OpenSemaphoreW"),
        ("CreateSemaphoreExW", "OpenSemaphoreW"),
    ]
    .into_iter()
    .enumerate()
    {
        let base = HEAP + 0x1000 * i as u64;
        let name = name_at(&mut m, base, &format!("otw2019-{i}"));
        let sa = attributes(&mut m, base + 0x100, 0, true);
        let handle = match create {
            "CreateEventW" => call(&ctx, &mut m, create, &[sa, 1, 0, name]),
            "CreateEventExW" => call(&ctx, &mut m, create, &[sa, name, 1, 0x1F_0003]),
            "CreateMutexW" => call(&ctx, &mut m, create, &[sa, 0, name]),
            "CreateMutexExW" => call(&ctx, &mut m, create, &[sa, name, 0, 0x1F_0001]),
            "CreateSemaphoreW" => call(&ctx, &mut m, create, &[sa, 1, 2, name]),
            _ => call(&ctx, &mut m, create, &[sa, 1, 2, name, 0, 0x1F_0003]),
        };
        assert_ne!(handle, 0, "{create}");
        // The same name, a second copy above 4 GiB, opens it: it was named.
        let again = name_at(&mut m, base + 0x200, &format!("otw2019-{i}"));
        let opened = call(&ctx, &mut m, open, &[SYNCHRONIZE, 0, again]);
        assert_ne!(opened, 0, "{create}'s object opened by {open}: named");
        cases.push((create, handle));
    }
    // bInheritHandle at the whole address: the handle is inheritable.
    for (create, handle) in cases {
        let _ = m.write_u32_at(0x2_0000, 0);
        assert_eq!(call(&ctx, &mut m, "GetHandleInformation", &[handle, 0x2_0000]), 1);
        assert_eq!(m.read_u32_at(0x2_0000).map(|flags| flags & 1), Some(1), "{create}: HANDLE_FLAG_INHERIT");
    }
    // The descriptor's (empty) DACL is the object's: opening it is denied.
    let name = name_at(&mut m, HEAP + 0x8000, "otw2019-guarded");
    let descriptor = empty_dacl(&mut m, HEAP + 0x8100);
    let sa = attributes(&mut m, HEAP + 0x8200, descriptor, false);
    assert_ne!(call(&ctx, &mut m, "CreateEventW", &[sa, 1, 0, name]), 0);
    assert_eq!(call(&ctx, &mut m, "OpenEventW", &[EVENT_MODIFY_STATE, 0, name]), 0, "the empty DACL denies it");
    assert_eq!(ctx.shared.borrow().last_error, 5, "ERROR_ACCESS_DENIED");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn file_mappings_and_jobs_take_their_names_and_attributes_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // CreateFileMappingW(INVALID_HANDLE_VALUE, sa, PAGE_READWRITE, 0, 4 KiB, name).
    let name = name_at(&mut m, HEAP, "otw2019-section");
    let sa = attributes(&mut m, HEAP + 0x100, 0, true);
    let section = call(&ctx, &mut m, "CreateFileMappingW", &[u64::MAX, sa, 4, 0, 0x1000, name]);
    assert_ne!(section, 0);
    let _ = m.write_u32_at(0x2_0000, 0);
    assert_eq!(call(&ctx, &mut m, "GetHandleInformation", &[section, 0x2_0000]), 1);
    assert_eq!(m.read_u32_at(0x2_0000).map(|flags| flags & 1), Some(1), "HANDLE_FLAG_INHERIT");
    // FILE_MAP_READ by the name.
    assert_ne!(call(&ctx, &mut m, "OpenFileMappingW", &[4, 0, name]), 0);
    // CreateJobObjectW(sa, name), OpenJobObjectW(JOB_OBJECT_QUERY, FALSE, name).
    let job_name = name_at(&mut m, HEAP + 0x200, "otw2019-job");
    assert_ne!(call(&ctx, &mut m, "CreateJobObjectW", &[0, job_name]), 0);
    let again = name_at(&mut m, HEAP + 0x300, "otw2019-job");
    assert_ne!(call(&ctx, &mut m, "OpenJobObjectW", &[4, 0, again]), 0, "named");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn waits_read_their_handles_arrays_above_4_gib_whole() {
    // WaitForMultipleObjects(Ex) and CoWaitForMultipleHandles read the
    // handles' array at its low half (#2019): a 64-bit program's array on
    // a stack above 4 GiB waited for other handles, or none.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let first = call(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]);
    let second = call(&ctx, &mut m, "CreateEventW", &[0, 1, 1, 0]);
    let array = HEAP + 0x100;
    m.write_u64_at(array, first).unwrap();
    m.write_u64_at(array + 8, second).unwrap();
    // The second is set: WAIT_OBJECT_0 + 1, at once.
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[2, array, 0, 0]), 1);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjectsEx", &[2, array, 0, 0, 0]), 1);
    // Both, for all: WAIT_TIMEOUT.
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[2, array, 1, 0]), 0x102);
    // CoWaitForMultipleHandles(flags, timeout, count, handles, &index).
    let index = HEAP + 0x200;
    m.write_u32_at(index, 0xAAAA_AAAA).unwrap();
    let outcome = SystemCalls::call(&ctx, &mut m, "ole32.dll", &ImportName::ByName("CoWaitForMultipleHandles".into()), &Args::new(vec![0, 0, 2, array, index], true), 0);
    let outcome = outcome.expect("CoWaitForMultipleHandles handled");
    assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), 0, "S_OK");
    assert_eq!(m.read_u32_at(index), Some(1), "the second, at the whole address");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn semaphore_and_exit_code_outs_above_4_gib_are_written_whole() {
    // ReleaseSemaphore's previous count and GetExitCodeThread's and
    // GetExitCodeProcess's code were written at the outs' low halves in
    // the arm a 64-bit program reaches first (#2065).
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let sync = |ctx: &ApiContext, m: &mut High, name: &str, wide: &[u64]| {
        let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
        let outcome = crate::win32::x64::as_call(ctx, wide, || super::dispatch::dispatch(ctx, m, name, &narrow));
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    };
    let semaphore = sync(&ctx, &mut m, "CreateSemaphoreW", &[0, 2, 5, 0]);
    assert_ne!(semaphore, 0);
    let (previous, thread_code, process_code) = (HEAP + 0x10, HEAP + 0x20, HEAP + 0x30);
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x40]);
    assert_eq!(sync(&ctx, &mut m, "ReleaseSemaphore", &[u64::from(semaphore), 1, previous]), 1);
    assert_eq!(m.read_u32_at(previous), Some(2));
    assert_eq!(sync(&ctx, &mut m, "ReleaseSemaphore", &[u64::from(semaphore), 1, previous]), 1);
    assert_eq!(m.read_u32_at(previous), Some(3));
    // The current thread and process (pseudo handles): still active.
    assert_eq!(sync(&ctx, &mut m, "GetExitCodeThread", &[0xFFFF_FFFE, thread_code]), 1);
    assert_eq!(m.read_u32_at(thread_code), Some(259));
    assert_eq!(sync(&ctx, &mut m, "GetExitCodeProcess", &[0xFFFF_FFFF, process_code]), 1);
    assert_ne!(m.read_u32_at(process_code), Some(0xAAAA_AAAA));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
