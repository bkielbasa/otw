//! The engine's registers read, written and put back on a resume.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where the CPU is: all of RIP in a 64-bit process (code may run above
/// 4 GiB: a program mapped at its preferred base there, #129), EIP else.
pub(super) fn program_counter(uc: &Unicorn<'_, ()>, x64: bool) -> u64 {
    uc.reg_read(if x64 { Reg::RIP } else { Reg::EIP }).unwrap_or(0)
}

/// Whether the engine runs 64-bit code (Unicorn's own mode).
pub(super) fn engine_x64(uc: &Unicorn<'_, ()>) -> bool {
    uc.ctl_get_mode().is_ok_and(|mode| mode == Mode::MODE_64)
}

/// Where the stack is: RSP in a 64-bit engine, ESP in a 32-bit one.
/// Unicorn has no RSP in 32-bit mode: a read gives 0 and prints a
/// deprecation warning ("register accessing on id 44") on every call, a
/// million lines in a 32-bit Firefox run (#361).
pub(super) fn stack_pointer(uc: &Unicorn<'_, ()>) -> u64 {
    uc.reg_read(if engine_x64(uc) { Reg::RSP } else { Reg::ESP }).unwrap_or(0)
}

/// Write a resume target into the CPU registers.
const FULL_GPRS: [Reg; 16] = [
    Reg::RAX, Reg::RCX, Reg::RDX, Reg::RBX, Reg::RSP, Reg::RBP, Reg::RSI, Reg::RDI,
    Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::R13, Reg::R14, Reg::R15,
];
const XMMS: [Reg; 16] = [
    Reg::XMM0, Reg::XMM1, Reg::XMM2, Reg::XMM3, Reg::XMM4, Reg::XMM5, Reg::XMM6, Reg::XMM7,
    Reg::XMM8, Reg::XMM9, Reg::XMM10, Reg::XMM11, Reg::XMM12, Reg::XMM13, Reg::XMM14, Reg::XMM15,
];

pub(super) fn read_full(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in FULL_GPRS.iter().enumerate() {
        full.gpr[slot] = uc.reg_read(*register).unwrap_or(0);
    }
    full.rip = uc.reg_read(Reg::RIP).unwrap_or(0);
    full.eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202);
    full.mxcsr = uc.reg_read(Reg::MXCSR).unwrap_or(0x1F80) as u32;
    for (slot, register) in XMMS.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(16);
            full.xmm[slot][..n].copy_from_slice(&bytes[..n]);
        }
    }
    full.set_x87_image(&read_x87(uc));
    full
}

const STACK: [Reg; 8] = [Reg::ST0, Reg::ST1, Reg::ST2, Reg::ST3, Reg::ST4, Reg::ST5, Reg::ST6, Reg::ST7];

/// The engine's x87 state in [`memory::FullRegisters::x87`]'s form (an
/// FXSAVE image's first 160 bytes, #1106): Unicorn's full tag word made
/// the abridged one, ST0-ST7 from the top of the stack.
pub(super) fn read_x87(uc: &Unicorn<'_, ()>) -> [u8; 160] {
    let mut image = [0u8; 160];
    let word = |register: Reg| uc.reg_read(register).unwrap_or(0);
    image[0..2].copy_from_slice(&(word(Reg::FPCW) as u16).to_le_bytes());
    image[2..4].copy_from_slice(&(word(Reg::FPSW) as u16).to_le_bytes());
    let tags = word(Reg::FPTAG);
    image[4] = (0..8).filter(|i| (tags >> (2 * i)) & 3 != 3).fold(0u8, |bits, i| bits | 1 << i);
    image[6..8].copy_from_slice(&((word(Reg::FOP) & 0x7FF) as u16).to_le_bytes());
    image[8..12].copy_from_slice(&(word(Reg::FIP) as u32).to_le_bytes());
    image[12..14].copy_from_slice(&(word(Reg::FCS) as u16).to_le_bytes());
    image[16..20].copy_from_slice(&(word(Reg::FDP) as u32).to_le_bytes());
    image[20..22].copy_from_slice(&(word(Reg::FDS) as u16).to_le_bytes());
    for (i, register) in STACK.iter().enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(10);
            image[32 + 16 * i..32 + 16 * i + n].copy_from_slice(&bytes[..n]);
        }
    }
    image
}

/// The engine's x87 state from [`read_x87`]'s form (FSW first: its TOP
/// places ST0-ST7).
pub(super) fn write_x87(uc: &mut Unicorn<'_, ()>, image: &[u8; 160]) -> Result<(), uc_error> {
    let word = |at: usize| u64::from(u16::from_le_bytes([image[at], image[at + 1]]));
    let dword = |at: usize| u64::from(u32::from_le_bytes([image[at], image[at + 1], image[at + 2], image[at + 3]]));
    uc.reg_write(Reg::FPCW, word(0))?;
    uc.reg_write(Reg::FPSW, word(2))?;
    let tags = (0..8).fold(0u64, |tags, i| tags | if image[4] & (1 << i) == 0 { 3 << (2 * i) } else { 0 });
    uc.reg_write(Reg::FPTAG, tags)?;
    for (i, register) in STACK.iter().enumerate() {
        uc.reg_write_long(*register, &image[32 + 16 * i..32 + 16 * i + 10])?;
    }
    let _ = uc.reg_write(Reg::FOP, word(6) & 0x7FF);
    let _ = uc.reg_write(Reg::FIP, dword(8));
    let _ = uc.reg_write(Reg::FCS, word(12));
    let _ = uc.reg_write(Reg::FDP, dword(16));
    let _ = uc.reg_write(Reg::FDS, word(20));
    Ok(())
}

/// A 32-bit thread's registers in [`memory::FullRegisters`]' places
/// (CONTEXT order, EIP as RIP): Unicorn's x86 mode has no 64-bit
/// registers to read (#508).
pub(super) fn read_full32(uc: &Unicorn<'_, ()>) -> memory::FullRegisters {
    let mut full = memory::FullRegisters::default();
    for (slot, register) in [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI].into_iter().enumerate() {
        full.gpr[slot] = uc.reg_read(register).unwrap_or(0) & 0xFFFF_FFFF;
    }
    full.rip = uc.reg_read(Reg::EIP).unwrap_or(0) & 0xFFFF_FFFF;
    full.eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202) & 0xFFFF_FFFF;
    // (Its x87 and SSE state, #1106.)
    full.set_x87_image(&read_x87(uc));
    full.mxcsr = uc.reg_read(Reg::MXCSR).unwrap_or(0x1F80) as u32;
    for (slot, register) in XMMS.iter().take(8).enumerate() {
        if let Ok(bytes) = uc.reg_read_long(*register) {
            let n = bytes.len().min(16);
            full.xmm[slot][..n].copy_from_slice(&bytes[..n]);
        }
    }
    full
}

/// [`write_full`] for a 32-bit thread (#642: SetThreadContext): the
/// registers [`read_full32`] reads.
pub(super) fn write_full32(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters) -> Result<(), uc_error> {
    for (slot, register) in [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI].into_iter().enumerate() {
        uc.reg_write(register, full.gpr[slot] & 0xFFFF_FFFF)?;
    }
    uc.reg_write(Reg::EFLAGS, (full.eflags & 0xFFFF_FFFF) | 0x2)?;
    if full.has_x87() {
        write_x87(uc, &full.x87_image())?;
        let _ = uc.reg_write(Reg::MXCSR, u64::from(full.mxcsr));
        for (slot, register) in XMMS.iter().take(8).enumerate() {
            uc.reg_write_long(*register, &full.xmm[slot])?;
        }
    }
    uc.reg_write(Reg::EIP, full.rip & 0xFFFF_FFFF)
}

pub(super) fn write_full(uc: &mut Unicorn<'_, ()>, full: &memory::FullRegisters) -> Result<(), uc_error> {
    for (slot, register) in FULL_GPRS.iter().enumerate() {
        uc.reg_write(*register, full.gpr[slot])?;
    }
    uc.reg_write(Reg::EFLAGS, full.eflags | 0x2)?;
    let _ = uc.reg_write(Reg::MXCSR, full.mxcsr as u64);
    for (slot, register) in XMMS.iter().enumerate() {
        uc.reg_write_long(*register, &full.xmm[slot])?;
    }
    if full.has_x87() {
        write_x87(uc, &full.x87_image())?;
    }
    uc.reg_write(Reg::RIP, full.rip)
}

pub(super) fn apply_resume_full(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, resume: &memory::Resume) -> Result<(), uc_error> {
    let full = state.borrow_mut().resume_full.take();
    match full {
        // The flags a context sets on Windows (an x64 one's: not NT or
        // AC; #1562), the others as they are.
        Some(mut full) => {
            let current = uc.reg_read(Reg::EFLAGS).unwrap_or(0x202) as u32;
            let mask = if engine_x64(uc) { memory::USER_EFLAGS_64 } else { memory::USER_EFLAGS_32 };
            full.eflags = memory::merge_eflags(current, full.eflags as u32, mask).into();
            state.borrow_mut().stepping = full.eflags & u64::from(memory::EFLAGS_TF) != 0;
            // (A 32-bit thread's, with its x87 and SSE state, #1722.)
            if engine_x64(uc) {
                write_full(uc, &full)
            } else {
                write_full32(uc, &full)
            }
        }
        None => {
            state.borrow_mut().stepping = resume.eflags.is_some_and(|eflags| eflags & memory::EFLAGS_TF != 0);
            apply_resume(uc, resume)
        }
    }
}

fn apply_resume(uc: &mut Unicorn<'_, ()>, resume: &memory::Resume) -> Result<(), uc_error> {
    if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
        for (register, value) in [
            (Reg::EAX, eax),
            (Reg::EBX, ebx),
            (Reg::ECX, ecx),
            (Reg::EDX, edx),
            (Reg::ESI, esi),
            (Reg::EDI, edi),
        ] {
            uc.reg_write(register, value as u64)?;
        }
    }
    if let Some(eflags) = resume.eflags {
        let current = uc.reg_read(Reg::EFLAGS)? as u32;
        let merged = memory::merge_eflags(current, eflags, memory::USER_EFLAGS_32);
        if merged != current {
            uc.reg_write(Reg::EFLAGS, merged as u64)?;
        }
    }
    uc.reg_write(Reg::ESP, resume.esp as u64)?;
    uc.reg_write(Reg::EBP, resume.ebp as u64)?;
    uc.reg_write(Reg::EIP, resume.eip as u64)
}
