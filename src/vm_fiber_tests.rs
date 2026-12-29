//! 32-bit fibers on the Unicorn CPU (#2184): `FIBER_FLAG_FLOAT_SWITCH`
//! gives an x86 fiber its own MXCSR (0x1F80) and x87 control word (0x027F)
//! across `SwitchToFiber`, an empty x87 stack and the XMM registers the
//! fiber before left (`rev2806.c fpu`), while a fiber made without the
//! flag leaves the processor's floating-point state as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;

const OPTIONAL: usize = 0x58;
const SECTION: usize = OPTIONAL + 0xE0;
const BASE: u32 = 0x0040_0000;
const ENTRY: u32 = 0x1200;
const CHILD_FLOAT: u32 = 0x1500;
const CHILD_PLAIN: u32 = 0x1700;
const DATA: u32 = 0x1800;

const IMPORTS: [&str; 7] = [
    "ExitProcess",
    "ConvertThreadToFiberEx",
    "CreateFiberEx",
    "CreateFiber",
    "SwitchToFiber",
    "DeleteFiber",
    "ConvertFiberToThread",
];

#[derive(Default)]
struct Asm(Vec<u8>);

impl Asm {
    fn b(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }
    fn imm32(self, value: u32) -> Self {
        self.b(&value.to_le_bytes())
    }
    fn call_iat(self, slots: u32, index: usize) -> Self {
        self.b(&[0xFF, 0x15]).imm32(BASE + slots + 4 * index as u32)
    }
    /// If `dword [edi + offset] == expected`, set `bit` in `ebx`.
    fn check(self, offset: u32, expected: u32, bit: u32) -> Self {
        self.b(&[0x81, 0xBF]) // cmp dword [edi + offset], expected
            .imm32(offset)
            .imm32(expected)
            .b(&[0x75, 0x06]) // jne +6
            .b(&[0x81, 0xCB]) // or ebx, 1 << bit
            .imm32(1 << bit)
    }
    /// `fnstenv [edi + at]`, and set `bit` in `ebx` later by
    /// [`Self::check_empty`] if every x87 register was empty.
    fn store_env(self, at: u32) -> Self {
        self.b(&[0xD9, 0xB7]).imm32(at)
    }
    fn check_empty(self, at: u32, bit: u32) -> Self {
        self.b(&[0x66, 0x81, 0xBF]) // cmp word [edi + at + 8], 0xFFFF
            .imm32(at + 8)
            .b(&[0xFF, 0xFF])
            .b(&[0x75, 0x06]) // jne +6
            .b(&[0x81, 0xCB]) // or ebx, 1 << bit
            .imm32(1 << bit)
    }
    fn done(self) -> Vec<u8> {
        self.0
    }
}

fn program() -> Vec<u8> {
    let mut file = pe(false, false, &[("KERNEL32.dll", &IMPORTS)], &[]);
    let slots = PeImage::parse(file.clone()).unwrap().imports[0].first_thunk_rva;
    // Grow `.data` to a full 4 KiB page (0x1000..0x2000) for code and data.
    file.resize(0x200 + 0x1000, 0);
    file[OPTIONAL + 16..OPTIONAL + 20].copy_from_slice(&ENTRY.to_le_bytes());
    file[OPTIONAL + 56..OPTIONAL + 60].copy_from_slice(&0x2000u32.to_le_bytes());
    file[SECTION + 8..SECTION + 12].copy_from_slice(&0x1000u32.to_le_bytes());
    file[SECTION + 16..SECTION + 20].copy_from_slice(&0x1000u32.to_le_bytes());

    let main_xmm: u128 = 0x1122_3344_5566_7788_99AA_BBCC_DDEE_FF00;
    let child_xmm: u128 = 0xCAFE_BABE_DEAD_BEEF_0123_4567_89AB_CDEF;
    let mut init = vec![0u8; 0x100];
    init[0x00..0x04].copy_from_slice(&0x3F80u32.to_le_bytes());
    init[0x04..0x08].copy_from_slice(&0x5F80u32.to_le_bytes());
    init[0x08..0x0C].copy_from_slice(&0x7F80u32.to_le_bytes());
    init[0x0C..0x0E].copy_from_slice(&0x067Fu16.to_le_bytes());
    init[0x0E..0x10].copy_from_slice(&0x0A7Fu16.to_le_bytes());
    init[0x10..0x12].copy_from_slice(&0x0E7Fu16.to_le_bytes());
    init[0x18..0x20].copy_from_slice(&2.5f64.to_bits().to_le_bytes());
    init[0x20..0x28].copy_from_slice(&7.25f64.to_bits().to_le_bytes());
    init[0x30..0x40].copy_from_slice(&main_xmm.to_le_bytes());
    init[0x40..0x50].copy_from_slice(&child_xmm.to_le_bytes());

    let main = Asm::default()
        .b(&[0xBF]).imm32(BASE + DATA) // mov edi, DATA
        .b(&[0x6A, 0x01]) // push FIBER_FLAG_FLOAT_SWITCH
        .b(&[0x68]).imm32(0x1234)
        .call_iat(slots, 1) // ConvertThreadToFiberEx
        .b(&[0x89, 0x47, 0x50]) // mov [edi + 0x50], eax
        .b(&[0x6A, 0x00])
        .b(&[0x68]).imm32(BASE + CHILD_FLOAT)
        .b(&[0x6A, 0x01]) // FIBER_FLAG_FLOAT_SWITCH
        .b(&[0x6A, 0x00])
        .b(&[0x6A, 0x00])
        .call_iat(slots, 2) // CreateFiberEx
        .b(&[0x89, 0x47, 0x54]) // mov [edi + 0x54], eax
        .b(&[0x0F, 0xAE, 0x57, 0x00]) // ldmxcsr [edi + 0x00] (0x3F80)
        .b(&[0xD9, 0x6F, 0x0C]) // fldcw [edi + 0x0C] (0x067F)
        .b(&[0xDD, 0x47, 0x18]) // fld qword [edi + 0x18] (2.5)
        .b(&[0x0F, 0x10, 0x57, 0x30]) // movups xmm2, [edi + 0x30]
        .b(&[0xFF, 0x77, 0x54])
        .call_iat(slots, 4) // SwitchToFiber(child_float)
        .b(&[0x0F, 0xAE, 0x5F, 0x60]) // stmxcsr [edi + 0x60]
        .b(&[0xD9, 0x7F, 0x64]) // fnstcw [edi + 0x64]
        .b(&[0x0F, 0x11, 0x57, 0x70]) // movups [edi + 0x70], xmm2
        .b(&[0xFF, 0x77, 0x54])
        .call_iat(slots, 4) // SwitchToFiber(child_float) second time
        .store_env(0x120)
        // Plain (flags 0) child.
        .b(&[0x6A, 0x00])
        .b(&[0x68]).imm32(BASE + CHILD_PLAIN)
        .b(&[0x6A, 0x00])
        .call_iat(slots, 3) // CreateFiber
        .b(&[0x89, 0x47, 0x58])
        .b(&[0xFF, 0x77, 0x58])
        .call_iat(slots, 4) // SwitchToFiber(child_plain)
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xC0) // stmxcsr [edi + 0xC0]
        .b(&[0xD9, 0xBF]).imm32(0xC4) // fnstcw [edi + 0xC4]
        .b(&[0xFF, 0x77, 0x58])
        .call_iat(slots, 5) // DeleteFiber(child_plain)
        .b(&[0xFF, 0x77, 0x54])
        .call_iat(slots, 5) // DeleteFiber(child_float)
        .call_iat(slots, 6) // ConvertFiberToThread
        // Build 12-bit verification mask in EBX.
        .b(&[0x31, 0xDB]) // xor ebx, ebx
        .check(0x80, 0x1F80, 0) // float child initial MXCSR
        .check(0x84, 0x027F, 1) // float child initial FCW
        .check(0x88, 0, 2) // float child initial FSW
        .check(0x90, 0xDDEE_FF00, 3) // float child XMM2 low as main left it
        .check(0x60, 0x3F80, 4) // main MXCSR restored
        .check(0x64, 0x067F, 5) // main FCW restored
        .check(0x70, 0x89AB_CDEF, 6) // main XMM2 low as the child left it
        .check_empty(0x120, 7) // main x87 stack empty (it held 2.5)
        .check(0xA0, 0x5F80, 8) // float child MXCSR restored on second entry
        .check(0xA4, 0x0A7F, 9) // float child FCW restored on second entry
        .check_empty(0x140, 10) // float child x87 stack empty (it held 7.25)
        .check(0xB0, 0x89AB_CDEF, 11) // float child XMM2 low as main left it
        .check(0xD0, 0x3F80, 12) // plain child inherited main MXCSR
        .check(0xD4, 0x067F, 13) // plain child inherited main FCW
        .check(0xC0, 0x3F80, 14) // main MXCSR restored after plain child clobbered it
        .check(0xC4, 0x067F, 15) // main FCW restored after plain child clobbered it
        .b(&[0x53]) // push ebx
        .call_iat(slots, 0) // ExitProcess(ebx)
        .done();

    let float_child = Asm::default()
        .b(&[0xBF]).imm32(BASE + DATA)
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0x80) // stmxcsr [edi + 0x80]
        .b(&[0xD9, 0xBF]).imm32(0x84) // fnstcw [edi + 0x84]
        .b(&[0x31, 0xC0]) // xor eax, eax
        .b(&[0xDF, 0xE0]) // fnstsw ax
        .b(&[0x89, 0x87]).imm32(0x88) // mov [edi + 0x88], eax
        .b(&[0x0F, 0x11, 0x97]).imm32(0x90) // movups [edi + 0x90], xmm2
        .b(&[0x0F, 0xAE, 0x57, 0x04]) // ldmxcsr [edi + 0x04] (0x5F80)
        .b(&[0xD9, 0x6F, 0x0E]) // fldcw [edi + 0x0E] (0x0A7F)
        .b(&[0xDD, 0x47, 0x20]) // fld qword [edi + 0x20] (7.25)
        .b(&[0x0F, 0x10, 0x57, 0x40]) // movups xmm2, [edi + 0x40]
        .b(&[0xFF, 0x77, 0x50])
        .call_iat(slots, 4) // SwitchToFiber(main)
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xA0) // stmxcsr [edi + 0xA0]
        .b(&[0xD9, 0xBF]).imm32(0xA4) // fnstcw [edi + 0xA4]
        .store_env(0x140)
        .b(&[0x0F, 0x11, 0x97]).imm32(0xB0) // movups [edi + 0xB0], xmm2
        .b(&[0xFF, 0x77, 0x50])
        .call_iat(slots, 4) // SwitchToFiber(main)
        .b(&[0xCC])
        .done();

    let plain_child = Asm::default()
        .b(&[0xBF]).imm32(BASE + DATA)
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xD0) // stmxcsr [edi + 0xD0]
        .b(&[0xD9, 0xBF]).imm32(0xD4) // fnstcw [edi + 0xD4]
        .b(&[0x0F, 0xAE, 0x57, 0x08]) // ldmxcsr [edi + 0x08] (0x7F80)
        .b(&[0xD9, 0x6F, 0x10]) // fldcw [edi + 0x10] (0x0E7F)
        .b(&[0xFF, 0x77, 0x50])
        .call_iat(slots, 4) // SwitchToFiber(main)
        .b(&[0xCC])
        .done();

    for (rva, bytes) in [(ENTRY, &main), (CHILD_FLOAT, &float_child), (CHILD_PLAIN, &plain_child), (DATA, &init)] {
        let at = 0x200 + (rva - 0x1000) as usize;
        assert!(file[at..at + bytes.len()].iter().all(|&b| b == 0), "room at {rva:#x}");
        file[at..at + bytes.len()].copy_from_slice(bytes);
    }
    file
}

#[test]
fn a_32_bit_program_on_unicorn_switches_floating_point_state_for_float_switch_fibers() {
    let image = PeImage::parse(program()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![("fib32.exe".to_owned(), image)], shared, "fib32.exe".to_owned()).unwrap();
    let mut process = vm.into_process().unwrap();
    let result = loop {
        if let Some(result) = process.resume().unwrap() {
            break result;
        }
    };
    assert_eq!(result.exit_code, 0xFFFF, "passed checks mask: {:#06x}", result.exit_code);
}
