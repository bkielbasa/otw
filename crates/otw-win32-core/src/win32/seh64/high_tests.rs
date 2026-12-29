//! A 64-bit program's CONTEXTs and outs above 4 GiB reach the unwinding
//! calls whole (#1963): Chromium walks its stacks with RtlCaptureContext,
//! RtlLookupFunctionEntry and RtlVirtualUnwind on a CONTEXT on its stack,
//! and the 64-bit MSYS2 runtime's thread stacks are at 0x6_0000_0000,
//! whose low half is 0. Cut, the context was read from and written to the
//! low half and the image base, handler data and frame went there too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::{module_with_a_handler, BASE};
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::High;

/// A thread stack above 4 GiB with a low half of 0.
const STACK: u64 = 0x6_0000_0000;

fn program() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "chrome.dll".into(), image_base: BASE as u32, size: 0x1_0000, ..Default::default() });
    let mut m = High::new();
    module_with_a_handler(&mut m);
    let _ = m.write_bytes_at(STACK, &[0xAA; 0x800]);
    (ctx, m)
}

fn api(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn written_low(m: &High) -> Vec<u32> {
    (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect()
}

#[test]
fn a_stack_walk_with_its_context_and_outs_above_4_gib_is_whole() {
    let (ctx, mut m) = program();
    let context = STACK;
    // RtlCaptureContext(context): ContextFlags to EFlags and the registers.
    call(&ctx, &mut m, "RtlCaptureContext", &[context]).unwrap();
    assert_eq!(m.read_bytes_at(context, 0x30).unwrap(), [0xAA; 0x30], "before ContextFlags: left alone");
    assert_ne!(m.read_bytes_at(context + 0x78, 8).unwrap(), [0xAA; 8], "the registers written");
    // RtlLookupFunctionEntry(pc, &image base, history).
    let pc = BASE + 0x1050;
    let entry = call(&ctx, &mut m, "RtlLookupFunctionEntry", &[pc, STACK + 0x500, 0]).unwrap().wide.unwrap();
    assert_eq!(entry, BASE + 0x3000);
    assert_eq!(m.read_u64_at(STACK + 0x500), Some(BASE));
    // RtlVirtualUnwind(UNW_FLAG_EHANDLER, base, pc, entry, context,
    // &handler data, &establisher frame, context pointers) from inside the
    // function: its 0x28 bytes, then the return address.
    let sp = STACK + 0x1000;
    m.write_u64_at(sp + 0x28, 0x40_1234).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = pc;
    regs.gpr[4] = sp;
    m.write_bytes_at(context, &context64::encode(&regs)).unwrap();
    let args = [1, BASE, pc, entry, context, STACK + 0x510, STACK + 0x518, STACK + 0x600];
    let handler = call(&ctx, &mut m, "RtlVirtualUnwind", &args).unwrap().wide.unwrap();
    assert_eq!(handler, BASE + 0x1800, "the language handler");
    assert_eq!(m.read_u64_at(STACK + 0x510), Some(BASE + 0x200C), "its data, past its RVA");
    assert_eq!(m.read_u64_at(STACK + 0x518), Some(sp), "the establisher frame");
    let unwound = context64::decode(&m.read_bytes_at(context, context64::CONTEXT_SIZE as usize).unwrap());
    assert_eq!((unwound.rip, unwound.gpr[4]), (0x40_1234, sp + 0x30), "one frame up, in the context above 4 GiB");
    assert!(written_low(&m).is_empty(), "written at the low halves: {:x?}", written_low(&m));
}

#[test]
fn contexts_and_tables_handed_out_above_4_gib_are_whole() {
    let (ctx, mut m) = program();
    // InitializeContext(buffer, CONTEXT_FULL, &context, &length).
    let buffer = STACK + 0x8;
    m.write_u32_at(STACK + 0x700, 0x1000).unwrap();
    assert_eq!(api(&ctx, &mut m, "InitializeContext", &[buffer, 0x10_000B, STACK + 0x708, STACK + 0x700]), 1);
    let context = m.read_u64_at(STACK + 0x708).unwrap();
    assert_eq!(context, STACK + 0x10, "aligned to 16 in the buffer");
    assert_eq!(m.read_u32_at(context + 0x30), Some(0x10_000B), "ContextFlags");
    // CopyContext(destination, flags, source).
    let source = STACK + 0x800;
    let mut regs = FullRegisters::default();
    regs.rip = 0x7FF6_0000_1234;
    let mut bytes = context64::encode(&regs);
    bytes[0x30..0x34].copy_from_slice(&0x10_000Bu32.to_le_bytes());
    bytes.resize(crate::win32::nt6::clr::CONTEXT_SIZE as usize, 0);
    m.write_bytes_at(source, &bytes).unwrap();
    assert_eq!(api(&ctx, &mut m, "CopyContext", &[context, 0x10_000B, source]), 1);
    assert_eq!(m.read_u64_at(context + 0xF8), Some(0x7FF6_0000_1234), "Rip copied");
    // RtlAddGrowableFunctionTable(&handle, table, count, maximum, base, limit).
    let table = STACK + 0x400;
    for (i, value) in [0x5000u32, 0x5100, 0x2000].into_iter().enumerate() {
        m.write_u32_at(table + 4 * i as u64, value).unwrap();
    }
    let status = SystemCalls::call(&ctx, &mut m, "ntdll.dll", &ImportName::ByName("RtlAddGrowableFunctionTable".into()), &Args::new(vec![STACK + 0x710, table, 1, 1, BASE, BASE + 0x1_0000], true), 0);
    assert_eq!(status.map(|o| o.value), Some(0));
    assert_ne!(m.read_u64_at(STACK + 0x710), Some(0xAAAA_AAAA_AAAA_AAAA), "the handle handed out");
    assert!(written_low(&m).is_empty(), "written at the low halves: {:x?}", written_low(&m));
}

/// OTW_TRACE_EH's names of what a DLL above 4 GiB throws (#2246): its
/// ThrowInfo, the array of types, the type and its descriptor.
#[test]
fn the_types_a_module_above_4_gib_throws_are_named() {
    let mut m = High::new();
    let module = 0x7FF6_0000_0000u64;
    for (rva, value) in [(0x100 + 12, 0x200u32), (0x200, 1), (0x204, 0x300), (0x304, 0x400)] {
        m.write_u32_at(module + rva, value).unwrap();
    }
    m.write_bytes_at(module + 0x410, b".?AVbad_alloc@std@@\0").unwrap();
    assert_eq!(c_handler::thrown_types(&mut m, module + 0x100, module), [".?AVbad_alloc@std@@"]);
}
