//! What a question about the process itself costs: its memory is counted
//! only for the question that asks for it (#2860).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const OUT: u64 = 0x2_0000;
const BUFFER: u64 = 0x3_0000;
/// The pseudo handle of the process that asks.
const ITSELF: u64 = u64::MAX;

/// A program's memory that notes how often all that is mapped in it was
/// listed: once for each count of the working set.
struct Counting {
    memory: Sparse,
    counts: usize,
}

impl GuestMemory for Counting {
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
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.counts += 1;
        Vec::new()
    }
}

fn process() -> (ApiContext, Counting) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = true;
        shared.program_path = b"C:\\SHOTCUT.EXE".to_vec();
    }
    (ctx, Counting { memory: Sparse::new(8), counts: 0 })
}

fn ended(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    kobj::with(|k| k.end(pid, 0));
    forget(pid);
}

#[test]
fn a_programs_modules_names_times_and_handles_are_told_without_counting_its_memory() {
    let (ctx, mut memory) = process();
    for (name, args) in [
        ("K32EnumProcessModules", vec![ITSELF, BUFFER, 64, OUT]),
        ("K32EnumProcessModulesEx", vec![ITSELF, BUFFER, 64, OUT, 3]),
        ("K32GetModuleFileNameExW", vec![ITSELF, 0, BUFFER, 260]),
        ("K32GetModuleBaseNameW", vec![ITSELF, 0, BUFFER, 260]),
        ("K32GetProcessImageFileNameW", vec![ITSELF, BUFFER, 260]),
        ("GetProcessTimes", vec![ITSELF, OUT, OUT + 8, OUT + 16, OUT + 24]),
        ("GetProcessHandleCount", vec![ITSELF, OUT]),
    ] {
        let answer = api::call(&ctx, &mut memory, name, &args).and_then(|outcome| outcome.wide);
        assert!(answer.is_some_and(|value| value != 0), "{name} answers {answer:?}");
        assert_eq!(memory.counts, 0, "{name} counted the program's memory");
    }
    ended(&ctx);
}

#[test]
fn a_programs_memory_is_counted_when_it_is_asked_for_and_the_table_keeps_it() {
    let (ctx, mut memory) = process();
    let pid = ctx.shared.borrow().pid;
    let block = ctx.shared.borrow().heap.alloc(0x3000).unwrap();
    assert_eq!(api::call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[ITSELF, BUFFER, 80]).and_then(|o| o.wide), Some(1));
    assert_eq!(memory.counts, 1);
    let told = memory.read_u64(BUFFER as u32 + 16).unwrap();
    assert!(told >= 0x3000, "{told:#x}");
    // A question about its modules leaves what others read of its memory.
    assert_eq!(api::call(&ctx, &mut memory, "K32EnumProcessModules", &[ITSELF, BUFFER, 64, OUT]).and_then(|o| o.wide), Some(1));
    assert_eq!(find(pid).map(|info| info.working_set), Some(told));
    ctx.shared.borrow().heap.free(block);
    ended(&ctx);
}
