//! Reading and writing the full ARM64 register set of an engine.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn read_full(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in X_REGS.iter().enumerate() {
        full.arm64_x[slot] = uc.reg_read(*register).unwrap_or(0);
    }
    full.arm64_sp = uc.reg_read(Reg::SP).unwrap_or(0);
    full.arm64_pc = uc.reg_read(Reg::PC).unwrap_or(0);
    full.cpsr = uc.reg_read(Reg::NZCV).unwrap_or(0) as u32;
    full.fpcr = uc.reg_read(Reg::FPCR).unwrap_or(0) as u32;
    full.fpsr = uc.reg_read(Reg::FPSR).unwrap_or(0) as u32;
    for (slot, register) in Q_REGS.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(16);
            full.v[slot][..n].copy_from_slice(&bytes[..n]);
        }
    }
    full
}

pub(super) fn write_full(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters, current_teb: u32) -> Result<(), uc_error> {
    for (slot, register) in X_REGS.iter().enumerate() {
        let value = if slot == 18 { current_teb as u64 } else { full.arm64_x[slot] };
        uc.reg_write(*register, value)?;
    }
    uc.reg_write(Reg::SP, full.arm64_sp)?;
    uc.reg_write(Reg::NZCV, (full.cpsr & 0xF000_0000) as u64)?;
    let _ = uc.reg_write(Reg::FPCR, full.fpcr as u64);
    let _ = uc.reg_write(Reg::FPSR, full.fpsr as u64);
    for (slot, register) in Q_REGS.iter().enumerate() {
        uc.reg_write_long(*register, &full.v[slot])?;
    }
    uc.reg_write(Reg::PC, full.arm64_pc)
}
