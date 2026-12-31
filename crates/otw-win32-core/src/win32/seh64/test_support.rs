//! What the tests of the 64-bit exception handling share: recorded guest memory and a module with a handler.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Memory anywhere, and the guest calls made.
#[derive(Default)]
pub struct Recorded {
    pub bytes: std::collections::BTreeMap<u32, u8>,
    pub calls: Vec<(u64, Vec<u64>)>,
    pub verdict: u64,
    /// Functions that return EXCEPTION_CONTINUE_EXECUTION instead.
    pub continuing: Vec<u64>,
}

impl GuestMemory for Recorded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        Some(if self.continuing.contains(&func) { 0xFFFF_FFFF } else { self.verdict })
    }
}

pub const BASE: u64 = 0x40_0000;
/// Code above 4 GiB: JIT code, a DLL placed high in a 64-bit process
/// (#271). Its low half is code of its own (0x2345_6780), so a call
/// cut to it goes somewhere else.
pub const HIGH: u64 = 0x1_2345_6780;
pub const RECORD: u32 = 0x1000;
pub const DC: u32 = 0x2000;
const TABLE: u32 = 0x3000;

/// A dispatcher context at `pc` (an RVA) over one scope.
pub fn setup<M: GuestMemory>(memory: &mut M, pc: u32, scope: CScope, flags: u32) {
    memory.write_u32(RECORD + 4, flags).unwrap();
    memory.write_u64(DC, BASE + pc as u64).unwrap();
    memory.write_u64(DC + 8, BASE).unwrap();
    memory.write_u64(DC + 0x38, TABLE as u64).unwrap();
    memory.write_u32(DC + 0x48, 0).unwrap();
    memory.write_u32(TABLE, 1).unwrap();
    for (i, value) in [scope.begin, scope.end, scope.handler, scope.jump].into_iter().enumerate() {
        memory.write_u32(TABLE + 4 + i as u32 * 4, value).unwrap();
    }
}

/// An x64 module at `BASE` with one function (0x1000..0x1100) that
/// reserves 0x28 bytes and has a language handler at 0x1800.
pub fn module_with_a_handler(memory: &mut dyn GuestMemory) {
    let base = BASE as u32;
    memory.write_bytes(base, b"MZ").unwrap();
    memory.write_u32(base + 0x3C, 0x80).unwrap();
    let pe = base + 0x80;
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
    let optional = pe + 24;
    memory.write_bytes(optional, &0x020Bu16.to_le_bytes()).unwrap();
    memory.write_u32(optional + 56, 0x1_0000).unwrap();
    memory.write_u32(optional + 112 + 3 * 8, 0x3000).unwrap();
    memory.write_u32(optional + 112 + 3 * 8 + 4, 12).unwrap();
    for (i, value) in [0x1000u32, 0x1100, 0x2000].into_iter().enumerate() {
        memory.write_u32(base + 0x3000 + 4 * i as u32, value).unwrap();
    }
    // UNWIND_INFO: version 1 with UNW_FLAG_EHANDLER, a prologue of 4
    // bytes, one slot (sub rsp, 0x28: UWOP_ALLOC_SMALL 4), padded to
    // two; the handler's RVA.
    memory.write_bytes(base + 0x2000, &[0x09, 0x04, 0x01, 0x00, 0x04, 0x42, 0x00, 0x00]).unwrap();
    memory.write_u32(base + 0x2008, 0x1800).unwrap();
}

std::thread_local! {
    pub static SHARED_TEST_CTX: core::cell::RefCell<Option<ApiContext>> = const { core::cell::RefCell::new(None) };
}

#[derive(Default)]
pub struct Arm64Recorded {
    pub bytes: std::collections::BTreeMap<u32, u8>,
    pub regs: FullRegisters,
    pub resumed: Option<FullRegisters>,
    pub calls: Vec<(u32, Vec<u64>)>,
    pub levels: Vec<u64>,
    pub handler_fn: u32,
    pub filter_fn: u32,
    /// The program's vectored handler, whether it continues, and the
    /// record and the context (their bytes) of each call of it.
    pub vectored_fn: u32,
    pub continues: bool,
    pub seen: Vec<(Vec<u8>, Vec<u8>)>,
}

impl GuestMemory for Arm64Recorded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va.wrapping_add(i as u32), b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn is_arm64(&self) -> bool {
        true
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.regs = registers.clone();
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        if func == self.handler_fn {
            let saved_regs = self.regs.clone();
            let sp_at_call = self.regs.arm64_sp;
            self.levels.push(sp_at_call);
            self.regs.arm64_sp = sp_at_call - 0x80;
            self.regs.arm64_x[30] = SENTINEL_BASE as u64;
            let ctx = SHARED_TEST_CTX.with(|c| c.borrow().clone().unwrap());
            let res = c_specific_handler(&ctx, self, args[0], args[1], args[2], args[3]);
            self.levels.pop();
            self.regs = saved_regs;
            if self.resumed.is_some() {
                return None;
            }
            return Some(res);
        }
        if func == self.filter_fn {
            let fp = args[1];
            let local = self.read_u32((fp - 4) as u32).unwrap_or(0);
            return Some(if local == 17 { 1 } else { 0 });
        }
        if func == self.vectored_fn {
            let (record, context) = (rd64(self, args[0]), rd64(self, args[0] + 8));
            let record = rd_bytes(self, record, context_arm64::RECORD_SIZE as usize).unwrap();
            let context = rd_bytes(self, context, context_arm64::CONTEXT_SIZE as usize).unwrap();
            self.seen.push((record, context));
            return Some(if self.continues { 0xFFFF_FFFF } else { 0 });
        }
        Some(0)
    }
}

/// The headers of the program's image; the system's images as an ARM64
/// process has them (KERNELBASE's has RaiseException's frame, #1703).
pub fn write_arm64_pe_header(mem: &mut Arm64Recorded, base: u32, image_size: u32, pdata_rva: u32, pdata_size: u32) {
    for (at, _, image) in crate::kernel::memory::system_images64_for(crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64) {
        mem.write_bytes(at, &image).unwrap();
    }
    mem.write_bytes(base, b"MZ").unwrap();
    mem.write_u32(base + 0x3C, 0x80).unwrap();
    let pe = base + 0x80;
    mem.write_bytes(pe, b"PE\0\0").unwrap();
    mem.write_bytes(pe + 4, &0xAA64u16.to_le_bytes()).unwrap();
    let opt = pe + 24;
    mem.write_bytes(opt, &0x020Bu16.to_le_bytes()).unwrap();
    mem.write_u64(opt + 24, base as u64).unwrap();
    mem.write_u32(opt + 56, image_size).unwrap();
    mem.write_u32(opt + 108, 16).unwrap();
    mem.write_u32(opt + 112 + 3 * 8, pdata_rva).unwrap();
    mem.write_u32(opt + 112 + 3 * 8 + 4, pdata_size).unwrap();
}

/// `main_fn`'s __try (its filter answering EXCEPTION_EXECUTE_HANDLER when
/// `local` is 17) round a call of `inner_fn`, whose __finally round its
/// call of RaiseException; the thread at that call. The context, the
/// memory, and main's SP and FP and inner's FP.
pub fn arm64_finally_program(local: u32) -> (ApiContext, Arm64Recorded, u64, u64, u64) {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;

    let mut mem = Arm64Recorded::default();
    mem.handler_fn = (BASE + 0x8000) as u32;
    mem.filter_fn = (BASE + 0x8100) as u32;
    write_arm64_pe_header(&mut mem, BASE as u32, 0x10000, 0x5000, 16);

    mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
    mem.write_u32(BASE as u32 + 0x5004, 0x6000).unwrap();
    mem.write_u32(BASE as u32 + 0x6000, 32 | (1 << 20) | (1 << 21) | (2 << 27)).unwrap();
    mem.write_bytes(BASE as u32 + 0x6004, &[0xE2, 0x02, 0x42, 0x03, 0xE4, 0xE3, 0xE3, 0xE3]).unwrap();
    mem.write_u32(BASE as u32 + 0x600C, 0x8000).unwrap();
    mem.write_u32(BASE as u32 + 0x6010, 1).unwrap();
    mem.write_u32(BASE as u32 + 0x6014, 0x1018).unwrap();
    mem.write_u32(BASE as u32 + 0x6018, 0x1030).unwrap();
    mem.write_u32(BASE as u32 + 0x601C, 0x8100).unwrap();
    mem.write_u32(BASE as u32 + 0x6020, 0x1060).unwrap();

    mem.write_u32(BASE as u32 + 0x5008, 0x2000).unwrap();
    mem.write_u32(BASE as u32 + 0x500C, 0x6100).unwrap();
    mem.write_u32(BASE as u32 + 0x6100, 24 | (1 << 20) | (1 << 21) | (3 << 27)).unwrap();
    mem.write_bytes(
        BASE as u32 + 0x6104,
        &[
            0xE2, 0x02, // add fp, sp, #16
            0xDC, 0x04, // str d8, [sp, #32]
            0x42,       // stp x29, x30, [sp, #16]
            0xC8, 0x00, // stp x19, x20, [sp, #0]
            0x04,       // sub sp, #64
            0xE4, 0xE3, 0xE3, 0xE3,
        ],
    )
    .unwrap();
    mem.write_u32(BASE as u32 + 0x6110, 0x8000).unwrap();
    mem.write_u32(BASE as u32 + 0x6114, 1).unwrap();
    mem.write_u32(BASE as u32 + 0x6118, 0x2018).unwrap();
    mem.write_u32(BASE as u32 + 0x611C, 0x2030).unwrap();
    mem.write_u32(BASE as u32 + 0x6120, 0x8200).unwrap();
    mem.write_u32(BASE as u32 + 0x6124, 0).unwrap();

    let caller_sp = 0x0070_F000u64;
    let main_sp = caller_sp - 48;
    let main_fp = main_sp + 16;
    let inner_sp = main_sp - 64;
    let inner_fp = inner_sp + 16;

    mem.write_u64(main_sp as u32 + 16, 0x0070_F900).unwrap();
    mem.write_u64(main_sp as u32 + 24, BASE + 0x0900).unwrap();
    mem.write_u32((main_fp - 4) as u32, local).unwrap();

    mem.write_u64(inner_sp as u32, 0x7777_1919).unwrap();
    mem.write_u64(inner_sp as u32 + 8, 0x7777_2020).unwrap();
    mem.write_u64(inner_sp as u32 + 16, main_fp).unwrap();
    mem.write_u64(inner_sp as u32 + 24, BASE + 0x1024).unwrap();
    mem.write_u64(inner_sp as u32 + 32, 0x8888_D8D8).unwrap();

    mem.regs.arm64_sp = inner_sp;
    mem.regs.arm64_x[29] = inner_fp;
    mem.regs.arm64_x[30] = BASE + 0x2030;
    mem.regs.arm64_x[19] = 0xDEAD;
    (ctx, mem, main_sp, main_fp, inner_fp)
}
