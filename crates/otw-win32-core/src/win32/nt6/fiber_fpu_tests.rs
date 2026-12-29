//! `rev2806.c fpu` (#2184): what FIBER_FLAG_FLOAT_SWITCH keeps of an x86
//! fiber's floating-point state, for each pair of flags of the main fiber
//! and of the one it makes, replayed on the interpreter.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const MEASURED: &str = include_str!("../testdata/rev2806-windows.txt");

const CHILD: u64 = 0x0040_2400;
/// The first of the four FXSAVE images in the data block, 0x200 apart.
const IMAGES: u32 = 0x200;

/// What the probe sets in main, in the child and in main again: the x87
/// control word, MXCSR and XMM2.
const SETS: [(u16, u32, u32); 3] = [(0x067F, 0x3F80, 0x1111_1111), (0x0A7F, 0x5F80, 0x2222_2222), (0x0E7F, 0x7F80, 0x3333_3333)];

fn asm() -> Asm {
    Asm::default().b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
}

impl Asm {
    fn set(self, which: u8) -> Self {
        self.b(&[0xD9, 0x6F, which * 4]) // fldcw [edi + ...]
            .b(&[0x0F, 0xAE, 0x57, 0x10 + which * 4]) // ldmxcsr [edi + ...]
            .b(&[0x0F, 0x10, 0x57, 0x40 + which * 16]) // movups xmm2, [edi + ...]
    }
    fn save(self, image: u32) -> Self {
        self.b(&[0x0F, 0xAE, 0x87]).imm32(IMAGES + image * 0x200) // fxsave [edi + ...]
    }
    fn switch(self, fiber: u8) -> Self {
        self.b(&[0xFF, 0x77, fiber]).call32("SwitchToFiber") // push [edi + fiber]
    }
}

/// An 80-bit number the probe loads, as printed.
fn extended(bytes: &[u8]) -> f64 {
    let mantissa = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let exponent = i32::from(u16::from_le_bytes([bytes[8], bytes[9]]) & 0x7FFF);
    mantissa as f64 * 2f64.powi(exponent - 16383 - 63)
}

fn lines(main_flag: u8, child_flag: u8) -> Vec<String> {
    let mut data = vec![0u8; IMAGES as usize + 4 * 0x200];
    for (i, (control, mxcsr, xmm)) in SETS.into_iter().enumerate() {
        data[i * 4..i * 4 + 2].copy_from_slice(&control.to_le_bytes());
        data[0x10 + i * 4..0x14 + i * 4].copy_from_slice(&mxcsr.to_le_bytes());
        for lane in data[0x40 + i * 16..0x50 + i * 16].chunks_mut(4) {
            lane.copy_from_slice(&xmm.to_le_bytes());
        }
    }
    for (at, value) in [(0x20, 2.5f64), (0x28, 7.25), (0x30, 3.0)] {
        data[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    let main = asm()
        .b(&[0x6A, main_flag, 0x6A, 0x00])
        .call32("ConvertThreadToFiberEx")
        .store32(0x70, 0)
        .b(&[0x6A, 0x00, 0x68]).imm32(CHILD as u32)
        .b(&[0x6A, child_flag, 0x6A, 0x00, 0x6A, 0x00])
        .call32("CreateFiberEx")
        .store32(0x74, 0)
        .b(&[0xDB, 0xE3]) // fninit
        .set(0)
        .b(&[0xDD, 0x47, 0x20]) // fld qword [edi + 0x20]
        .b(&[0xD9, 0xE8]) // fld1
        .b(&[0xDC, 0x77, 0x30]) // fdiv qword [edi + 0x30]
        .b(&[0xDD, 0xD8]) // fstp st(0)
        .switch(0x74)
        .save(1)
        .set(2)
        .switch(0x74)
        .save(3)
        .b(&[0xB8]).imm32(DONE as u32).b(&[0xFF, 0xE0])
        .done();
    let child = asm()
        .save(0)
        .set(1)
        .b(&[0xDD, 0x47, 0x28]) // fld qword [edi + 0x28]
        .switch(0x70)
        .save(2)
        .switch(0x70)
        .b(&[0xCC])
        .done();
    let ctx = process(false);
    let mut ran = run(&ctx, false, &[(MAIN, main), (CHILD, child), (DATA, data)]);
    assert_eq!(ran.exit, None);
    ["child-start", "main-back", "child-again", "main-back-again"]
        .into_iter()
        .enumerate()
        .map(|(i, what)| {
            let image = ran.run.read_bytes_at(DATA + u64::from(IMAGES) + i as u64 * 0x200, 512).unwrap();
            let word = |at: usize| u16::from_le_bytes([image[at], image[at + 1]]);
            let dword = |at: usize| u32::from_le_bytes(image[at..at + 4].try_into().unwrap());
            let top = if image[4] == 0 { 0.0 } else { extended(&image[32..42]) };
            format!(
                "fpu main {main_flag} child {child_flag} {what}: cw {:04x} sw {:04x} tags {:02x} st0 {top} mxcsr {:04x} xmm2 {:08x}",
                word(0),
                word(2),
                image[4],
                dword(24) & 0xFFFF,
                dword(160 + 32)
            )
        })
        .collect()
}

#[test]
fn an_x86_fiber_keeps_the_floating_point_words_and_no_registers_as_on_windows() {
    let windows: Vec<&str> = MEASURED.lines().filter(|line| line.starts_with("fpu ")).collect();
    assert_eq!(windows.len(), 16);
    let ours: Vec<String> = [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().flat_map(|(main, child)| lines(main, child)).collect();
    assert_eq!(ours, windows);
}
