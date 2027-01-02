//! A 32-bit exception's `ExtendedRegisters` in minidumps (#2861).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::ops::Range;

use super::*;
use crate::kernel::{
    eh,
    memory::{FullRegisters, Registers, Resume},
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::Sparse;

const THREAD: u32 = 1;
const TIB: u32 = 0x7_0000;
const DISPATCHER: u32 = 0x7700_1000;

/// A 32-bit process's memory with registers for `eh::raise` and an
/// optional unmapped range (`unmapped`) to model the end of a page.
struct Guest32 {
    inner: Sparse,
    unmapped: Range<u32>,
    registers: Registers,
    full: FullRegisters,
    resumed: Option<Resume>,
}

impl Guest32 {
    fn new() -> Self {
        let mut inner = Sparse::new(4);
        // NT_TIB.StackBase so stack reads stop at the top of the stack.
        let _ = inner.write_u32(TIB + 4, 0x20_0000);
        let _ = inner.write_u32(TIB + 8, 0x1E_0000);
        Self {
            inner,
            unmapped: 0..0,
            registers: Registers { esp: 0x1F_FF00, ebp: 0x1F_FF40, ..Registers::default() },
            full: FullRegisters { eflags: 0x246, ..FullRegisters::default() },
            resumed: None,
        }
    }

    fn touches_unmapped(&self, va: u32, len: usize) -> bool {
        if self.unmapped.is_empty() || len == 0 {
            return false;
        }
        let Some(end) = va.checked_add(len as u32) else { return true };
        va < self.unmapped.end && self.unmapped.start < end
    }
}

impl GuestMemory for Guest32 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        (!self.touches_unmapped(va, len)).then(|| self.inner.read_bytes(va, len)).flatten()
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        (!self.touches_unmapped(va, bytes.len())).then(|| self.inner.write_bytes(va, bytes)).flatten()
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn current_thread(&self) -> u32 {
        THREAD
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(self.registers)
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.full.clone())
    }
    fn exception_dispatcher(&self) -> Option<u32> {
        Some(DISPATCHER)
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resumed = Some(resume);
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn call32(ctx: &ApiContext, memory: &mut Guest32, dll: &str, name: &str, args: &[u32]) -> u32 {
    let import = ImportName::ByName(name.into());
    SystemCalls::call(ctx, memory, dll, &import, &Args::narrow(args), 0)
        .unwrap_or_else(|| panic!("{dll}!{name} not handled"))
        .value
}

fn stream(bytes: &[u8], kind: u32) -> &[u8] {
    let (count, dir) = (u32_at(bytes, 8) as usize, u32_at(bytes, 12) as usize);
    let at = (0..count).map(|i| dir + 12 * i).find(|&at| u32_at(bytes, at) == kind).expect("stream");
    let (size, rva) = (u32_at(bytes, at + 4) as usize, u32_at(bytes, at + 8) as usize);
    &bytes[rva..rva + size]
}

/// Call 32-bit `MiniDumpWriteDump` with `(record, context)` as the
/// exception on `THREAD` and read back the minidump written to a pipe.
fn mini_dump_32(ctx: &ApiContext, memory: &mut Guest32, record: u32, context: u32) -> Vec<u8> {
    const SCRATCH: u32 = 0x1_0000;
    let pid = ctx.shared.borrow().pid;
    assert_eq!(call32(ctx, memory, "KERNEL32.dll", "CreatePipe", &[SCRATCH, SCRATCH + 4, 0, 0x4_0000]), 1);
    let (read_pipe, write_pipe) = (memory.read_u32(SCRATCH).unwrap(), memory.read_u32(SCRATCH + 4).unwrap());
    // EXCEPTION_POINTERS at +0x10, MINIDUMP_EXCEPTION_INFORMATION at +0x20.
    let _ = memory.write_u32(SCRATCH + 0x10, record);
    let _ = memory.write_u32(SCRATCH + 0x14, context);
    let _ = memory.write_u32(SCRATCH + 0x20, THREAD);
    let _ = memory.write_u32(SCRATCH + 0x24, SCRATCH + 0x10);
    let _ = memory.write_u32(SCRATCH + 0x28, 0);
    let ok = call32(ctx, memory, "dbghelp.dll", "MiniDumpWriteDump", &[u32::MAX, pid, write_pipe, 0, SCRATCH + 0x20, 0, 0]);
    assert_eq!(ok, 1, "last_error {}", ctx.shared.borrow().last_error);
    assert_eq!(call32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[write_pipe]), 1);
    let out = SCRATCH + 0x1000;
    assert_eq!(call32(ctx, memory, "KERNEL32.dll", "ReadFile", &[read_pipe, out, 0x3_0000, SCRATCH + 0x30, 0]), 1);
    let n = memory.read_u32(SCRATCH + 0x30).unwrap() as usize;
    assert_eq!(call32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[read_pipe]), 1);
    memory.read_bytes(out, n).unwrap()
}

#[test]
fn mini_dump_write_dump_keeps_a_32_bit_exception_s_extended_registers() {
    let (ctx, _) = crate::win32::nt6::testing::x86();
    ctx.shared.borrow_mut().main_thread = THREAD;
    let mut memory = Guest32::new();
    // Return address for the faulting call, and populated x87 + MXCSR + XMM0-XMM7.
    let _ = memory.write_u32(0x1F_FF00, 0x40_1234);
    memory.registers.eax = 0xCAFE_BABE;
    let mut x87 = [0u8; 160];
    x87[0..2].copy_from_slice(&0x037Fu16.to_le_bytes()); // FCW
    x87[2..4].copy_from_slice(&0x3800u16.to_le_bytes()); // FSW
    x87[4] = 0x80; // ST0 valid
    x87[32..42].copy_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0xFF, 0x3F]); // 1.0
    memory.full.set_x87_image(&x87);
    memory.full.mxcsr = 0x1FC0;
    for i in 0..8 {
        memory.full.xmm[i] = core::array::from_fn(|j| ((i + 1) * 0x11 + j) as u8);
    }

    // Raise a 32-bit exception through `eh` so the dispatcher frame gets
    // the real 0x2CC CONTEXT (#2618) and its debug-register flag.
    let _ = eh::raise(&mut memory, 0xC000_0090, 0, &[], 0);
    let frame = memory.resumed.expect("dispatched").esp;
    let (record, context_va) = (memory.read_u32(frame + 4).unwrap(), memory.read_u32(frame + 8).unwrap());
    crate::kernel::debugregs::into_context(&mut memory, context_va.into(), false, 0xC000_0090);
    let expected = memory.read_bytes(context_va, 0x2CC).unwrap();
    assert_eq!(u32_at(&expected, 0), 0x0001_007F);

    for bytes in [
        mini_dump_32(&ctx, &mut memory, record, context_va),
        crash_dump(&ctx, &mut memory, record, context_va),
    ] {
        let exc = stream(&bytes, EXCEPTION);
        assert_eq!(u32_at(exc, 8), 0xC000_0090);
        let (size, rva) = (u32_at(exc, 160) as usize, u32_at(exc, 164) as usize);
        assert_eq!(size, 0x2CC);
        let dumped = &bytes[rva..rva + size];
        assert_eq!(u32_at(dumped, 0), 0x0001_007F, "CONTEXT_EXTENDED_REGISTERS kept");
        assert_eq!(u32_at(dumped, 0xCC + 24), 0x1FC0, "MXCSR in ExtendedRegisters");
        for i in 0..8 {
            let slot = 0xCC + 160 + 16 * i;
            assert_eq!(dumped[slot..slot + 16], memory.full.xmm[i], "XMM{i}");
        }
        assert_eq!(dumped, &expected[..]);
        // The faulting thread's entry in THREAD_LIST points at the same full context.
        let threads = stream(&bytes, THREAD_LIST);
        assert_eq!((u32_at(threads, 4 + 40) as usize, u32_at(threads, 4 + 44) as usize), (0x2CC, rva));
    }
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.close_all(pid));
}

#[test]
fn a_32_bit_exception_context_at_a_page_end_falls_back_to_its_short_registers() {
    let (ctx, _) = crate::win32::nt6::testing::x86();
    ctx.shared.borrow_mut().main_thread = THREAD;
    let mut memory = Guest32::new();
    memory.unmapped = 0x4000..0x5000;
    let record = 0x2000;
    let _ = memory.write_u32(record, 0xC000_0005);
    let _ = memory.write_u32(record + 12, 0x40_1234);
    // Only 0xCC bytes sit before the unmapped page at 0x4000, even though
    // ContextFlags has CONTEXT_EXTENDED_REGISTERS.
    let short_va = 0x4000 - X86_CONTEXT_REGISTERS as u32;
    let _ = memory.write_u32(short_va, 0x0001_003F);
    let _ = memory.write_u32(short_va + 0x1C, 0x037F);
    let _ = memory.write_u32(short_va + 0xB0, 0x42);
    let _ = memory.write_u32(short_va + 0xB8, 0x40_1234);
    let _ = memory.write_u32(short_va + 0xC4, 0x1F_FE00);

    for bytes in [
        mini_dump_32(&ctx, &mut memory, record, short_va),
        crash_dump(&ctx, &mut memory, record, short_va),
    ] {
        let exc = stream(&bytes, EXCEPTION);
        let (size, rva) = (u32_at(exc, 160) as usize, u32_at(exc, 164) as usize);
        assert_eq!(size, 0x2CC);
        let dumped = &bytes[rva..rva + size];
        assert_eq!(u32_at(dumped, 0), 0x0001_001F, "CONTEXT_EXTENDED_REGISTERS cleared");
        assert_eq!((u32_at(dumped, 0x1C), u32_at(dumped, 0xB0), u32_at(dumped, 0xB8), u32_at(dumped, 0xC4)), (0x037F, 0x42, 0x40_1234, 0x1F_FE00));
        assert_eq!(&dumped[0xCC..], &[0u8; 0x200][..]);
    }
    // Fewer than 0xCC bytes readable: cannot read the context at all.
    let _ = memory.write_u32(0x1800, record);
    let _ = memory.write_u32(0x1804, 0x4000 - 0x80);
    assert!(exception_of(&mut memory, 0x1800, false).is_none());

    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.close_all(pid));
}

#[test]
fn a_32_bit_exception_context_without_the_extended_registers_flag_leaves_them_zero() {
    let (ctx, _) = crate::win32::nt6::testing::x86();
    ctx.shared.borrow_mut().main_thread = THREAD;
    let mut memory = Guest32::new();
    let record = 0x2000;
    let _ = memory.write_u32(record, 0x8000_0003);
    let _ = memory.write_u32(record + 12, 0x40_2000);
    // A caller's own 0xCC-byte context (CONTEXT_FULL / without 0x20),
    // followed by non-zero bytes on its stack.
    for flags in [0x0001_0007u32, 0x0001_001F] {
        let context_va = 0x3000;
        let _ = memory.write_bytes(context_va, &[0; X86_CONTEXT_REGISTERS]);
        let _ = memory.write_u32(context_va, flags);
        let _ = memory.write_u32(context_va + 0xB8, 0x40_2000);
        let _ = memory.write_u32(context_va + 0xC4, 0x1F_FE00);
        let _ = memory.write_bytes(context_va + X86_CONTEXT_REGISTERS as u32, &[0xEE; 0x200]);

        let bytes = mini_dump_32(&ctx, &mut memory, record, context_va);
        let exc = stream(&bytes, EXCEPTION);
        let (size, rva) = (u32_at(exc, 160) as usize, u32_at(exc, 164) as usize);
        assert_eq!(size, 0x2CC);
        let dumped = &bytes[rva..rva + size];
        assert_eq!(u32_at(dumped, 0), flags);
        assert_eq!((u32_at(dumped, 0xB8), u32_at(dumped, 0xC4)), (0x40_2000, 0x1F_FE00));
        assert_eq!(&dumped[0xCC..], &[0u8; 0x200][..]);
    }
    // Right before an unmapped page without CONTEXT_EXTENDED_REGISTERS:
    // the 0x200 tail is not touched and the flags stay as given.
    memory.unmapped = 0x4000..0x5000;
    let edge_va = 0x4000 - X86_CONTEXT_REGISTERS as u32;
    let _ = memory.write_u32(edge_va, 0x0001_0007);
    let _ = memory.write_u32(0x1800, record);
    let _ = memory.write_u32(0x1804, edge_va);
    let (_, edge) = exception_of(&mut memory, 0x1800, false).unwrap();
    assert_eq!(u32_at(&edge, 0), 0x0001_0007);
    assert_eq!(&edge[0xCC..], &[0u8; 0x200][..]);

    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.close_all(pid));
}
