//! KERNEL32's heap functions straight to KERNEL32 (`heap_call`, #2203):
//! no module the other calls go past serves them, and what they answer
//! is what the whole way answered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::heap_call;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{last_error, x64, Sparse};
use crate::win32::{ApiContext, GuestMemory as _};

const HEAP: u32 = 0x1234;

/// A 64-bit process with room in its heap.
fn process() -> (ApiContext, Sparse) {
    let (ctx, memory) = x64();
    let extra = (crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
    ctx.shared.borrow_mut().heap.add_range(extra.0, extra.1);
    (ctx, memory)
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
