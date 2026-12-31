//! A 64-bit program's C heap calls take the short way and answer as the
//! usual way does (#2196).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, Sparse};
use crate::win32::{crt_heap64, native, ApiContext};

/// A 64-bit program's memory, the thread running in it chosen.
struct Threaded {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Threaded {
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
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

const HEAP: &str = "api-ms-win-crt-heap-l1-1-0.dll";
const RUNTIME: &str = "api-ms-win-crt-runtime-l1-1-0.dll";

fn program() -> (ApiContext, Threaded) {
    let (ctx, memory) = x64();
    (ctx, Threaded { memory, thread: 1 })
}

/// The program's call of `dll!name`, as the kernel makes it.
fn call(ctx: &ApiContext, memory: &mut Threaded, dll: &str, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let args = Args::from_wide(args, true);
    let outcome = SystemCalls::call(ctx, memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// The short way's own answer, if it takes the call.
fn short(ctx: &ApiContext, memory: &mut Threaded, dll: &str, name: &str, args: &[u64], is_x64: bool) -> Option<u64> {
    let import = ImportName::ByName(name.into());
    let args = Args::from_wide(args, is_x64);
    crt_heap64::call(ctx, memory, dll, &import, &args).map(|outcome| outcome.wide.unwrap_or(u64::from(outcome.value)))
}

#[test]
fn only_the_universal_c_runtimes_heap_calls_of_a_64_bit_program_are_taken() {
    for name in ["malloc", "free", "calloc", "realloc", "_errno"] {
        assert!(crt_heap64::serves(HEAP, name), "{name}");
        assert!(crt_heap64::serves("API-MS-WIN-CRT-RUNTIME-L1-1-0.DLL", name), "{name}");
        assert!(crt_heap64::serves("ucrtbase.dll", name), "{name}");
        // Another DLL's function of the name (MSVCRT's, a program's own).
        for dll in ["msvcrt.dll", "KERNEL32.dll", "libglib-2.0-0.dll", "api-ms-win-core-heap-l1-1-0.dll", ""] {
            assert!(!crt_heap64::serves(dll, name), "{dll}!{name}");
        }
    }
    for name in ["strlen", "_msize", "HeapAlloc", "_aligned_malloc", "mallocx", ""] {
        assert!(!crt_heap64::serves(HEAP, name), "{name}");
    }
    let (ctx, mut memory) = program();
    assert!(short(&ctx, &mut memory, HEAP, "malloc", &[64], true).is_some_and(|block| block != 0));
    // A 32-bit program's call, another DLL's, another function: the usual way.
    assert_eq!(short(&ctx, &mut memory, HEAP, "malloc", &[64], false), None);
    assert_eq!(short(&ctx, &mut memory, "msvcrt.dll", "malloc", &[64], true), None);
    assert_eq!(short(&ctx, &mut memory, HEAP, "_msize", &[0], true), None);
}

#[test]
fn the_blocks_are_the_c_runtimes() {
    let (ctx, mut memory) = program();
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[64]);
    assert_ne!(block, 0);
    let text: Vec<u8> = (1..=64).collect();
    memory.write_bytes(block as u32, &text).unwrap();
    // The usual way knows the block: its size, and its contents moved.
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), 64);
    let grown = call(&ctx, &mut memory, HEAP, "realloc", &[block, 0x2000]);
    assert_ne!(grown, 0);
    assert_eq!(memory.read_bytes(grown as u32, 64), Some(text));
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[grown]), 0x2000);
    call(&ctx, &mut memory, HEAP, "free", &[grown]);
    // calloc's block is zero, also where a freed block's bytes were.
    let dirty = call(&ctx, &mut memory, HEAP, "malloc", &[128]);
    memory.write_bytes(dirty as u32, &[0xFF; 128]).unwrap();
    call(&ctx, &mut memory, HEAP, "free", &[dirty]);
    let zeroed = call(&ctx, &mut memory, HEAP, "calloc", &[8, 16]);
    assert_ne!(zeroed, 0);
    assert_eq!(memory.read_bytes(zeroed as u32, 128), Some(vec![0; 128]));
    // free(NULL) and malloc(0) as before.
    call(&ctx, &mut memory, HEAP, "free", &[0]);
    assert_ne!(call(&ctx, &mut memory, HEAP, "malloc", &[0]), 0);
}

#[test]
fn each_thread_has_its_own_errno_the_one_the_other_calls_set() {
    let (ctx, mut memory) = program();
    let first = call(&ctx, &mut memory, RUNTIME, "_errno", &[]);
    assert_ne!(first, 0);
    assert_eq!(call(&ctx, &mut memory, RUNTIME, "_errno", &[]), first);
    memory.thread = 2;
    let second = call(&ctx, &mut memory, RUNTIME, "_errno", &[]);
    assert_ne!(second, first);
    // What the usual way's _set_errno writes for a thread is read there.
    call(&ctx, &mut memory, RUNTIME, "_set_errno", &[34]);
    assert_eq!(memory.read_u32(second as u32), Some(34));
    assert_eq!(memory.read_u32(first as u32), Some(0));
    memory.thread = 1;
    assert_eq!(call(&ctx, &mut memory, RUNTIME, "_errno", &[]), first);
}

#[test]
fn reading_a_number_takes_the_short_way_too() {
    // (#2981.) Each answers as the usual way, which ucrt::call is.
    const CONVERT: &str = "api-ms-win-crt-convert-l1-1-0.dll";
    let (ctx, mut memory) = program();
    memory.write_bytes(0x1000, b"1.5x\0").unwrap();
    memory.write_bytes(0x1100, b"1e999\0").unwrap();
    for (name, args) in [("tolower", [0x41]), ("tolower", [0x141]), ("toupper", [0x7A]), ("isspace", [0x0B]), ("isspace", [0x41]), ("isdigit", [0x39]), ("localeconv", [0])] {
        let usual = crate::win32::ucrt::call(&ctx, &mut memory, name, &args).and_then(|o| o.wide);
        assert!(usual.is_some());
        assert_eq!(short(&ctx, &mut memory, CONVERT, name, &args, true), usual, "{name}({args:x?})");
        // Not another runtime's, nor a 32-bit program's.
        assert_eq!(short(&ctx, &mut memory, "msvcrt.dll", name, &args, true), None);
        assert_eq!(short(&ctx, &mut memory, CONVERT, name, &args, false), None);
    }
    let errno = call(&ctx, &mut memory, RUNTIME, "_errno", &[]) as u32;
    assert!(short(&ctx, &mut memory, CONVERT, "strtod", &[0x1000, 0x1200], true).is_some());
    assert_eq!((memory.read_u32(0x1200), memory.read_u32(errno)), (Some(0x1003), Some(0)));
    // Out of range: errno, the running thread's.
    assert!(short(&ctx, &mut memory, CONVERT, "strtod", &[0x1100, 0x1200], true).is_some());
    assert_eq!((memory.read_u32(0x1200), memory.read_u32(errno)), (Some(0x1105), Some(34)));
    // No text: the invalid parameter handler's, the usual way.
    assert_eq!(short(&ctx, &mut memory, CONVERT, "strtod", &[0, 0], true), None);
}

#[test]
fn a_heap_call_leaves_the_threads_last_error_alone() {
    let (ctx, mut memory) = program();
    let teb = memory.current_tib();
    memory.write_u32(teb + native::TEB_LAST_ERROR, 1234).unwrap();
    ctx.shared.borrow_mut().last_error = 77;
    for (dll, name, args) in [(HEAP, "malloc", vec![32u64]), (HEAP, "calloc", vec![4, 4]), (HEAP, "free", vec![0]), (RUNTIME, "_errno", vec![])] {
        call(&ctx, &mut memory, dll, name, &args);
        assert_eq!(memory.read_u32(teb + native::TEB_LAST_ERROR), Some(1234), "{name}");
        // (The usual way takes the TEB's for the process's first.)
        assert_eq!(ctx.shared.borrow().last_error, 77, "{name}");
    }
    // Any other call still does.
    call(&ctx, &mut memory, HEAP, "_msize", &[0]);
    assert_eq!(ctx.shared.borrow().last_error, 1234);
}
