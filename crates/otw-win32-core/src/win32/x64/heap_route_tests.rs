//! KERNEL32's heap functions straight to KERNEL32 (`heap_call`, #2203):
//! no module the other calls go past serves them, and what they answer
//! is what the whole way answered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{heap_call, x64_function};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{last_error, x64, Sparse};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory as _};

const HEAP: u32 = 0x1234;

/// A 64-bit process with room in its heap.
fn process() -> (ApiContext, Sparse) {
    let (ctx, memory) = x64();
    let extra = (crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
    ctx.shared.borrow_mut().heap.add_range(extra.0, extra.1);
    (ctx, memory)
}

/// The calls of a program's allocations: one zeroed, one written, grown,
/// sized, freed, one too big for any heap, and the size of a block freed.
fn calls(block: u32, other: u32) -> Vec<(&'static str, Vec<u32>)> {
    vec![
        ("HeapAlloc", vec![HEAP, 0x8, 40]),
        ("HeapAlloc", vec![HEAP, 0, 24]),
        ("HeapSize", vec![HEAP, 0, block]),
        ("HeapReAlloc", vec![HEAP, 0x8, block, 100]),
        ("HeapReAlloc", vec![HEAP, 0x10, other, 0x10_0000]),
        ("HeapFree", vec![HEAP, 0, other]),
        ("HeapAlloc", vec![HEAP, 0, 0xFFFF_FFF0]),
        ("HeapSize", vec![HEAP, 0, other]),
        ("HeapFree", vec![HEAP, 0, 0]),
    ]
}

fn answer(outcome: Option<ApiOutcome>) -> (u32, usize) {
    let outcome = outcome.expect("handled");
    (outcome.value, outcome.arg_count)
}

#[test]
fn heap_functions_are_kernel32s_alone() {
    let (ctx, mut memory) = process();
    let block = u64::from(crate::win32::vmem::heap_alloc(&ctx, &mut memory, 16).unwrap());
    for name in ["HeapAlloc", "HeapFree", "HeapReAlloc", "HeapSize"] {
        let args = [u64::from(HEAP), 0, block, 32];
        assert!(crate::win32::console::call_any(&ctx, &mut memory, name, &args).is_none(), "console: {name}");
        assert!(crate::win32::procs::api::call(&ctx, &mut memory, name, &args).is_none(), "procs: {name}");
        assert!(crate::win32::ipc::call(&ctx, &mut memory, name, &args).is_none(), "ipc: {name}");
        assert!(crate::win32::seh64::call(&ctx, &mut memory, name, &args).is_none(), "seh64: {name}");
        assert!(crate::win32::nt::call(&ctx, &mut memory, name, &args).is_none(), "nt: {name}");
        assert!(crate::win32::nt6::call(&ctx, &mut memory, name, &args).is_none(), "nt6: {name}");
        assert!(x64_function(&ctx, &mut memory, name, &args).is_none(), "x64_function: {name}");
        // Its argument count is KERNEL32's own, and no leaf's.
        let import = ImportName::ByName(name.into());
        assert!(crate::win32::dlls::registry::arg_count64("KERNEL32.dll", &import).is_none(), "a leaf: {name}");
        let count = SystemCalls::arg_count64(&ctx, "KERNEL32.dll", &import);
        assert!(count.is_some(), "{name}");
        assert_eq!(count, crate::win32::kernel32::arg_count(name), "{name}");
        assert_eq!(count, SystemCalls::arg_count(&ctx, "KERNEL32.dll", &import), "{name}");
    }
    // And the 32-bit dispatch's modules: the whole way and the straight
    // one answer each call alike, the heaps they leave alike.
    let (whole, mut whole_memory) = process();
    let (straight, mut straight_memory) = process();
    let first = |ctx: &ApiContext, memory: &mut Sparse| {
        let a = crate::win32::vmem::heap_alloc(ctx, memory, 8).unwrap();
        let b = crate::win32::vmem::heap_alloc(ctx, memory, 8).unwrap();
        (a, b)
    };
    let (block, other) = first(&whole, &mut whole_memory);
    assert_eq!(first(&straight, &mut straight_memory), (block, other));
    for (name, args) in calls(block, other) {
        let import = ImportName::ByName(name.into());
        whole.shared.borrow_mut().last_error = 0;
        straight.shared.borrow_mut().last_error = 0;
        let by_all = answer(crate::win32::dispatch_program(&whole, &mut whole_memory, "KERNEL32.dll", &import, &args, 0));
        let by_kernel32 = answer(crate::win32::heap_program(&straight, &mut straight_memory, &import, &args));
        assert_eq!(by_kernel32, by_all, "{name}{args:x?}");
        assert_eq!(last_error(&straight), last_error(&whole), "{name}{args:x?}: last error");
    }
}

#[test]
fn heap_calls_of_kernel32_kernelbase_and_the_heap_api_set_go_straight() {
    for dll in ["KERNEL32.dll", "kernel32.dll", "KERNELBASE.dll", "api-ms-win-core-heap-l1-1-0.dll", "api-ms-win-core-heap-l2-1-0.dll"] {
        for name in ["HeapAlloc", "HeapFree", "HeapReAlloc", "HeapSize"] {
            assert!(heap_call(dll, name), "{dll}!{name}");
        }
    }
    // Others' functions of the same names, and KERNEL32's other heap
    // functions, the whole way.
    assert!(!heap_call("msvcrt.dll", "HeapAlloc"));
    assert!(!heap_call("USER32.dll", "HeapFree"));
    for name in ["HeapCreate", "HeapDestroy", "HeapValidate", "HeapWalk", "GetProcessHeap", "RtlAllocateHeap"] {
        assert!(!heap_call("KERNEL32.dll", name), "{name}");
    }
}

#[test]
fn a_64_bit_programs_heap_calls_answer_as_kernel32s() {
    let (ctx, mut memory) = process();
    let call = |memory: &mut Sparse, name: &str, args: &[u64]| {
        let import = ImportName::ByName(name.into());
        SystemCalls::call(&ctx, memory, "api-ms-win-core-heap-l1-1-0.dll", &import, &Args::new(args.to_vec(), true), 0).expect(name)
    };
    let heap = u64::from(HEAP);
    let block = call(&mut memory, "HeapAlloc", &[heap, 0x8, 40]);
    assert_eq!(block.arg_count, 3);
    let block = block.wide.unwrap();
    assert_ne!(block, 0);
    assert_eq!(memory.read_bytes_at(block, 40).unwrap(), vec![0; 40], "HEAP_ZERO_MEMORY");
    memory.write_bytes_at(block, b"kept across").unwrap();
    assert_eq!(call(&mut memory, "HeapSize", &[heap, 0, block]).wide, Some(40));
    let grown = call(&mut memory, "HeapReAlloc", &[heap, 0, block, 4000]).wide.unwrap();
    assert_ne!(grown, 0);
    assert_eq!(memory.read_bytes_at(grown, 11).unwrap(), b"kept across");
    assert_eq!(call(&mut memory, "HeapSize", &[heap, 0, grown]).wide, Some(4000));
    assert_eq!(call(&mut memory, "HeapFree", &[heap, 0, grown]).wide, Some(1));
    // Too big for any heap: NULL, and ERROR_NOT_ENOUGH_MEMORY for the
    // thread's GetLastError.
    assert_eq!(call(&mut memory, "HeapAlloc", &[heap, 0, 0xFFFF_FFF0]).wide, Some(0));
    assert_eq!(last_error(&ctx), 8);
}
