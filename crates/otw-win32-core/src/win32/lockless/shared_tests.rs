//! What the subsystem hands the hosted runner to answer calls without
//! its process's lock (#2372): the calls it names, their arguments for
//! 32-bit and 64-bit programs, and a wake-up that goes without the lock
//! only while no thread waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::lockless::{Answer, Memory, NOT_HANDLED};
use crate::kernel::{pe::ImportName, syscall::SystemCalls};
use crate::win32::lockless::{code, name_of};
use crate::win32::{clock, ApiContext};
use std::collections::BTreeMap;

/// The program's memory as the kernel hands it over.
#[derive(Default)]
struct Bytes(BTreeMap<u64, u8>);

impl Memory for Bytes {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u64, b);
        }
        Some(())
    }
}

impl Bytes {
    fn u64(&mut self, va: u64) -> u64 {
        u64::from_le_bytes(self.read(va, 8).unwrap().try_into().unwrap())
    }
}

fn import(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

#[test]
fn the_subsystem_names_its_calls_and_answers_them_with_no_lock() {
    clock::hold_uptime();
    clock::pass(7_000);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let calls = ctx.lockless_calls().expect("an answerer");
    let counter = ctx.lockless_code("KERNEL32.dll", &import("QueryPerformanceCounter"));
    assert_eq!(counter, code("KERNEL32.dll!QueryPerformanceCounter"));
    assert_eq!((calls.name(counter), name_of(counter)), (Some("QueryPerformanceCounter"), Some("QueryPerformanceCounter")));
    assert_eq!(ctx.lockless_code("USER32.dll", &import("PeekMessageW")), NOT_HANDLED);
    // By ordinal, as Firefox imports WinSock's.
    let is_set = ctx.lockless_code("WSOCK32.dll", &ImportName::Ordinal(151));
    assert_eq!(calls.name(is_set), Some("__WSAFDIsSet"));
    // Answered on another thread, with nothing of the context: what is
    // handed over is the kernel's to use from any of them.
    let at = 0x1984_000d_4018;
    let (value, written) = std::thread::spawn(move || {
        clock::hold_uptime();
        let mut memory = Bytes::default();
        let answer = calls.answer(counter, true, &[at], &mut memory);
        (answer, memory.u64(at) == clock::uptime_us())
    })
    .join()
    .unwrap();
    assert_eq!(value, Some(Answer { value: 1, wide: false }));
    assert!(written, "the counter, above 4 GiB");
}

#[test]
fn each_call_takes_its_arguments_as_a_32_bit_or_64_bit_program_gives_them() {
    let ctx = ApiContext::default();
    let calls = ctx.lockless_calls().unwrap();
    let of = |name: &str| code(&format!("KERNEL32.dll!{name}"));
    for (name, narrow) in [("GetTickCount", 0), ("GetTickCount64", 0), ("QueryPerformanceCounter", 1), ("GetSystemTimeAsFileTime", 1), ("SystemTimeToFileTime", 2)] {
        assert_eq!(calls.arg_count(of(name), false), Some(narrow), "{name}");
        assert_eq!(calls.arg_count(of(name), true), Some(4), "{name}: the registers");
    }
    assert_eq!(calls.arg_count(code("ws2_32.dll!__WSAFDIsSet"), false), Some(2));
    // A 64-bit result goes to a 32-bit program in EDX:EAX.
    clock::hold_uptime();
    clock::pass(5_000_000_000);
    let mut memory = Bytes::default();
    let ticks = calls.answer(of("GetTickCount64"), false, &[], &mut memory).unwrap();
    assert!(ticks.wide && ticks.value == clock::uptime_ms() && ticks.value >> 32 != 0, "{ticks:x?}");
    let low = calls.answer(of("GetTickCount"), false, &[], &mut memory).unwrap();
    assert_eq!(low, Answer { value: clock::uptime_ms() & 0xFFFF_FFFF, wide: false });
    // The calls only the bare-metal kernel answers (it keeps their
    // state), and those that are none: the usual way, for both.
    for name in ["malloc", "free", "realloc", "_errno", "getenv", "fputc", "MultiByteToWideChar", "OutputDebugStringA", "ProcessPrng", "FlushProcessWriteBuffers"] {
        let code = code(&format!("ucrtbase.dll!{name}"));
        assert_ne!(code, NOT_HANDLED, "{name}");
        for x64 in [false, true] {
            assert_eq!(calls.arg_count(code, x64), None, "{name}");
            assert_eq!(calls.answer(code, x64, &[0x1000, 16, 0, 0, 0, 0], &mut memory), None, "{name}");
        }
    }
    for code in [0, NOT_HANDLED, 200] {
        assert_eq!((calls.arg_count(code, true), calls.answer(code, true, &[0; 4], &mut memory)), (None, None), "{code}");
    }
    assert!(memory.0.is_empty(), "nothing was written");
}

#[test]
fn a_wake_up_goes_without_the_lock_only_while_no_thread_of_the_process_waits() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let calls = ctx.lockless_calls().unwrap();
    let mut memory = Bytes::default();
    let address = 0x1984_000d_4018u64;
    for name in ["WakeByAddressSingle", "WakeByAddressAll"] {
        let wake = ctx.lockless_code("api-ms-win-core-synch-l1-2-0.dll", &import(name));
        assert_eq!(calls.arg_count(wake, true), Some(4), "{name}");
        assert_eq!(calls.answer(wake, true, &[address], &mut memory), Some(Answer { value: 0, wide: false }), "{name}: no one waits");
        // A thread of the process counted as waiting there (`sync::wait`
        // counts it before it looks at the address): the usual way,
        // where it is woken.
        let waiters = ctx.shared.borrow().sync.address_waiters.clone();
        waiters.enter(address);
        assert_eq!(calls.answer(wake, true, &[address], &mut memory), None, "{name}: a thread waits");
        assert_eq!(calls.answer(wake, true, &[address + 0x40], &mut memory), Some(Answer { value: 0, wide: false }), "{name}: another address");
        waiters.leave(address);
        assert_eq!(calls.answer(wake, true, &[address], &mut memory), Some(Answer { value: 0, wide: false }), "{name}: it has left");
        // A 32-bit program's wake-up always takes the lock.
        assert_eq!(calls.arg_count(wake, false), None, "{name}");
        assert_eq!(calls.answer(wake, false, &[0x1000], &mut memory), None, "{name}");
    }
}
