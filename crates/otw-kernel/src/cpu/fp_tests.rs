//! Tests of a thread's floating-point control words on the runner's CPU
//! (#2385): the rounding a thread set is the rounding its arithmetic has,
//! it is its own across the switches to other threads, and a new thread
//! starts with Windows' words, not with its maker's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const CODE: u64 = 0x1000;
const DATA: u64 = 0x10000;

/// `ldmxcsr [rbx]; fldcw [rbx+4]`.
const SET: [u8; 6] = [0x0F, 0xAE, 0x13, 0xD9, 0x6B, 0x04];
/// 1.0f / 3.0f with SSE into [rbx+0x10], and on the x87 into the double
/// at [rbx+0x18]:
/// `movss xmm0, [rbx+8]; divss xmm0, [rbx+0xC]; movss [rbx+0x10], xmm0;
/// fld dword [rbx+8]; fdiv dword [rbx+0xC]; fstp qword [rbx+0x18]`.
const DIVIDE: [u8; 24] = [
    0xF3, 0x0F, 0x10, 0x43, 0x08, 0xF3, 0x0F, 0x5E, 0x43, 0x0C, 0xF3, 0x0F, 0x11, 0x43, 0x10, 0xD9, 0x43, 0x08, 0xD8, 0x73, 0x0C,
    0xDD, 0x5B, 0x18,
];

/// A third to the nearest: the single SSE made, the double the x87 made.
const NEAREST: (u32, u64) = (0x3EAA_AAAB, 0x3FD5_5555_5555_5555);
/// Toward zero in SSE (MXCSR 0x7F80), upward on the x87 (0x0A7F).
const CHOPPED_AND_UP: (u32, u64) = (0x3EAA_AAAA, 0x3FD5_5555_5555_5556);

fn cpu() -> Unicorn<'static, ()> {
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.mem_map(CODE, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(DATA, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_write(CODE, &SET).unwrap();
    uc.mem_write(CODE + 0x100, &DIVIDE).unwrap();
    let mut data = Vec::new();
    data.extend_from_slice(&0x7F80u32.to_le_bytes());
    data.extend_from_slice(&0x0A7Fu32.to_le_bytes());
    data.extend_from_slice(&1.0f32.to_le_bytes());
    data.extend_from_slice(&3.0f32.to_le_bytes());
    uc.mem_write(DATA, &data).unwrap();
    uc.reg_write(Reg::RBX, DATA).unwrap();
    uc
}

/// The running thread divides: what SSE and the x87 gave.
fn divide(uc: &mut Unicorn<'static, ()>) -> (u32, u64) {
    uc.emu_start(CODE + 0x100, CODE + 0x100 + DIVIDE.len() as u64, 0, 0).unwrap();
    let mut bytes = [0u8; 16];
    uc.mem_read(DATA + 0x10, &mut bytes).unwrap();
    (u32::from_le_bytes(bytes[..4].try_into().unwrap()), u64::from_le_bytes(bytes[8..].try_into().unwrap()))
}

#[test]
fn a_thread_keeps_the_rounding_it_set_across_switches_and_a_new_thread_starts_with_windows_words() {
    let mut uc = cpu();
    start_floating_point(&mut uc).unwrap();
    assert_eq!(divide(&mut uc), NEAREST, "as a thread starts");
    // The first thread sets its rounding; its own code rounds so.
    uc.emu_start(CODE, CODE + SET.len() as u64, 0, 0).unwrap();
    assert_eq!(divide(&mut uc), CHOPPED_AND_UP);
    let mut first = uc.context_alloc().unwrap();
    uc.context_save(&mut first).unwrap();

    // It makes a thread, on its CPU (`create_thread`): a copy of its
    // registers but for those a thread starts with.
    start_floating_point(&mut uc).unwrap();
    assert_eq!((uc.reg_read(Reg::MXCSR).unwrap(), uc.reg_read(Reg::FPCW).unwrap()), (0x1F80, 0x027F));
    let mut second = uc.context_alloc().unwrap();
    uc.context_save(&mut second).unwrap();

    // They take turns, as the runner switches them (`run_slot`): each
    // divides with its own rounding every time.
    for turn in 0..3 {
        uc.context_restore(&second).unwrap();
        assert_eq!(divide(&mut uc), NEAREST, "the second thread, turn {turn}");
        uc.context_save(&mut second).unwrap();
        uc.context_restore(&first).unwrap();
        assert_eq!(divide(&mut uc), CHOPPED_AND_UP, "the first thread, turn {turn}");
        assert_eq!((uc.reg_read(Reg::MXCSR).unwrap() & 0xFFC0, uc.reg_read(Reg::FPCW).unwrap()), (0x7F80, 0x0A7F));
        uc.context_save(&mut first).unwrap();
    }
}

/// A thread on a CPU of its own (`start_registers`) starts the same way.
#[test]
fn a_thread_on_a_cpu_of_its_own_starts_with_windows_words() {
    let mut uc = cpu();
    uc.emu_start(CODE, CODE + SET.len() as u64, 0, 0).unwrap();
    start_registers(&mut uc, true, WorkerStart { id: 2, entry: CODE as u32, param: 0, sp: (DATA + 0x800) as u32, teb: DATA as u32, gdt: 0 }).unwrap();
    uc.reg_write(Reg::RBX, DATA).unwrap();
    assert_eq!((uc.reg_read(Reg::MXCSR).unwrap(), uc.reg_read(Reg::FPCW).unwrap()), (0x1F80, 0x027F));
    assert_eq!(divide(&mut uc), NEAREST);
}
