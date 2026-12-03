//! Sub-project 1 AArch64 user-mode execution stub.

#![allow(dead_code)]

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UserRegs {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
    pub esr: u64,
    pub far: u64,
    pub q: [[u64; 2]; 32],
}

impl UserRegs {
    pub fn new(_x64: bool, pc: u64, sp: u64) -> Self {
        Self {
            x: [0; 31],
            sp,
            pc,
            pstate: 0,
            esr: 0,
            far: 0,
            q: [[0; 2]; 32],
        }
    }
}

pub fn run(_regs: &mut UserRegs) {}
