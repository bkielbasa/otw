//! The PEB's fields a program reads itself (#2908: System Informer's own
//! GetProcessHeap is the PEB's ProcessHeap).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
#[allow(unused_imports)]
use crate::win32::GuestMemory as _;

const PEB: u32 = 0x7FFD_E000;

/// A starting process of either width, its PEB at PEB in the TEB.
fn process(x64: bool, nt: bool) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = nt;
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    let tib = memory.current_tib();
    if x64 {
        memory.write_u64(tib + 0x60, u64::from(PEB)).unwrap();
    } else {
        memory.write_u32(tib + 0x30, PEB).unwrap();
    }
    (ctx, memory)
}

fn get_process_heap(ctx: &ApiContext, memory: &mut Sparse, x64: bool) -> u64 {
    let import = crate::kernel::pe::ImportName::ByName("GetProcessHeap".into());
    let args = if x64 { Args::new(Vec::new(), true) } else { Args::narrow(&[]) };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &args, 0).expect("GetProcessHeap").value.into()
}

#[test]
fn the_pebs_process_heap_is_the_one_get_process_heap_names() {
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, true);
        install(&ctx, &mut memory);
        let heap = memory.read_ptr(PEB + process_heap_offset(x64)).unwrap();
        assert_ne!(heap, 0, "x64 {x64}");
        assert_eq!(heap, get_process_heap(&ctx, &mut memory, x64), "x64 {x64}");
        assert_eq!(heap, u64::from(PROCESS_HEAP));
    }
    assert_eq!((process_heap_offset(false), process_heap_offset(true)), (0x18, 0x30));
}

/// What System Informer checks before it takes its processors from the
/// basic system information: one group, 1..=64 processors.
#[test]
fn the_shared_page_says_one_group_of_the_processors_the_process_is_told() {
    let page = crate::kernel::memory::SHARED_USER_DATA;
    for (x64, machine, told) in [(true, 8, 8), (true, 200, 64), (false, 48, 32), (true, 0, 1)] {
        let (ctx, mut memory) = process(x64, true);
        ctx.shared.borrow_mut().processors = machine;
        install(&ctx, &mut memory);
        assert_eq!(memory.read_u32(page + ACTIVE_PROCESSOR_COUNT), Some(told), "x64 {x64}, {machine} processors");
        assert_eq!(told, crate::win32::processors::processor_count(&ctx, x64));
        assert_eq!(memory.read_bytes(page + ACTIVE_GROUP_COUNT, 2).as_deref(), Some(&[1u8, 0][..]));
    }
    assert_eq!((ACTIVE_PROCESSOR_COUNT, ACTIVE_GROUP_COUNT), (0x3C0, 0x3C4));
}

#[test]
fn a_windows_95_program_has_no_nt_peb_to_fill() {
    let (ctx, mut memory) = process(false, false);
    memory.write_u32(PEB + 0x18, 0x1234_5678).unwrap();
    install(&ctx, &mut memory);
    assert_eq!(memory.read_u32(PEB + 0x18), Some(0x1234_5678));
}
