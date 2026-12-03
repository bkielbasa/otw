//! With UMIP on, program code may not read where the kernel's tables are:
//! `sgdt`, `sidt`, `sldt`, `str` and `smsw` fault in user mode. A few old
//! programs use them anyway (virtual machine checks, copy protection, old
//! compilers' CPU probes), so, as Windows and Linux do, the kernel answers
//! them with made-up values that say nothing about where it is.
//!
//! Plain decoding here (no hardware), so that it can be tested on the
//! host: `rustc --edition 2021 --test src/arch/x86_64/umip.rs`.

#[cfg(not(test))]
use alloc::vec::Vec;

/// What a program is shown: tables at the top of the address space, with
/// no entries; the machine status word of protected mode with paging.
pub const DUMMY_GDT_BASE: u64 = 0xFFFF_FFFF_FFFE_0000;
pub const DUMMY_IDT_BASE: u64 = 0xFFFF_FFFF_FFFF_0000;
/// PE | MP | ET | NE.
pub const DUMMY_MSW: u16 = 0x0033;

/// The instruction's effect, for the kernel to carry out: bytes to store,
/// or a register to set (index in rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi,
/// r8-r15 order, the value, and how many low bytes of it change: 2, or 8
/// for a whole register), and where execution goes on.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Store { address: u64, bytes: Vec<u8>, next: u64 },
    Register { index: usize, value: u64, width: u8, next: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Sgdt,
    Sidt,
    Smsw,
    Sldt,
    Str,
}

/// Emulate the instruction at `rip` (`code`: its bytes, up to 15), in
/// 64-bit code if `x64`; `regs` in rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi,
/// r8-r15 order; `fs_base`, `gs_base` for segment overrides. None if it is
/// not one of the five (or uses 16-bit addressing): a real fault.
pub fn emulate(code: &[u8], x64: bool, regs: &[u64; 16], rip: u64, fs_base: u64, gs_base: u64) -> Option<Effect> {
    let mut at = 0;
    let (mut op16, mut address_override, mut segment_base) = (false, false, 0u64);
    let mut rex = 0u8;
    loop {
        let byte = *code.get(at)?;
        match byte {
            0x66 => op16 = true,
            0x67 => address_override = true,
            0x64 => segment_base = fs_base,
            0x65 => segment_base = gs_base,
            // In 64-bit code these segments have no base; in 32-bit code,
            // flat ones.
            0x26 | 0x2E | 0x36 | 0x3E => segment_base = 0,
            0xF0 | 0xF2 | 0xF3 => {}
            0x40..=0x4F if x64 => {
                rex = byte;
                at += 1;
                break;
            }
            _ => break,
        }
        rex = 0;
        at += 1;
        if at >= 15 {
            return None;
        }
    }
    if !x64 && address_override {
        // 16-bit addressing in 32-bit code: no program does this.
        return None;
    }
    let addr32 = !x64 || address_override;
    if *code.get(at)? != 0x0F {
        return None;
    }
    let group = *code.get(at + 1)?;
    let modrm = *code.get(at + 2)?;
    at += 3;
    let (mode, reg, rm) = (modrm >> 6, (modrm >> 3) & 7, modrm & 7);
    let kind = match (group, reg) {
        (0x01, 0) if mode != 3 => Kind::Sgdt,
        (0x01, 1) if mode != 3 => Kind::Sidt,
        (0x01, 4) => Kind::Smsw,
        (0x00, 0) => Kind::Sldt,
        (0x00, 1) => Kind::Str,
        _ => return None,
    };
    let value16 = match kind {
        Kind::Smsw => DUMMY_MSW,
        _ => 0,
    };
    if mode == 3 {
        let index = (rm | (rex & 1) << 3) as usize;
        let next = advance(rip, at, x64);
        // A 16-bit operand keeps the register's upper bits; a 32- or
        // 64-bit one is the value, zero-extended.
        let width = if op16 { 2 } else { 8 };
        return Some(Effect::Register { index, value: value16 as u64, width, next });
    }
    let reg = |i: u8| regs[i as usize];
    let mut address: u64;
    let rip_relative;
    if rm == 4 {
        let sib = *code.get(at)?;
        at += 1;
        let (scale, index, base) = (sib >> 6, (sib >> 3) & 7 | (rex >> 1 & 1) << 3, sib & 7);
        address = if index == 4 { 0 } else { reg(index) << scale };
        if base == 5 && mode == 0 {
            address = address.wrapping_add(disp(code, &mut at, 4)?);
        } else {
            address = address.wrapping_add(reg(base | (rex & 1) << 3));
        }
        rip_relative = false;
    } else if rm == 5 && mode == 0 {
        address = disp(code, &mut at, 4)?;
        rip_relative = x64;
    } else {
        address = reg(rm | (rex & 1) << 3);
        rip_relative = false;
    }
    match mode {
        1 => address = address.wrapping_add(disp(code, &mut at, 1)?),
        2 => address = address.wrapping_add(disp(code, &mut at, 4)?),
        _ => {}
    }
    let next = advance(rip, at, x64);
    if rip_relative {
        address = address.wrapping_add(next);
    }
    if addr32 {
        address &= 0xFFFF_FFFF;
    }
    address = address.wrapping_add(segment_base);
    if !x64 {
        address &= 0xFFFF_FFFF;
    }
    let bytes = match kind {
        Kind::Sgdt | Kind::Sidt => {
            let base = if kind == Kind::Sgdt { DUMMY_GDT_BASE } else { DUMMY_IDT_BASE };
            let mut bytes = 0u16.to_le_bytes().to_vec();
            // The base: 8 bytes in 64-bit code, 4 in 32-bit code.
            bytes.extend_from_slice(&base.to_le_bytes()[..if x64 { 8 } else { 4 }]);
            bytes
        }
        _ => value16.to_le_bytes().to_vec(),
    };
    Some(Effect::Store { address, bytes, next })
}

/// A sign-extended displacement of `size` bytes.
fn disp(code: &[u8], at: &mut usize, size: usize) -> Option<u64> {
    let bytes = code.get(*at..*at + size)?;
    *at += size;
    Some(if size == 1 { bytes[0] as i8 as i64 as u64 } else { i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as i64 as u64 })
}

fn advance(rip: u64, length: usize, x64: bool) -> u64 {
    let next = rip.wrapping_add(length as u64);
    if x64 {
        next
    } else {
        next & 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs() -> [u64; 16] {
        let mut r = [0u64; 16];
        for (i, v) in r.iter_mut().enumerate() {
            *v = 0x1000 * (i as u64 + 1);
        }
        r
    }

    #[test]
    fn sidt_in_32_bit_code_stores_a_made_up_table() {
        // sidt [eax+8]
        let e = emulate(&[0x0F, 0x01, 0x48, 0x08], false, &regs(), 0x40_1000, 0x7FFD_E000, 0).unwrap();
        assert_eq!(e, Effect::Store { address: 0x1008, bytes: vec![0, 0, 0x00, 0x00, 0xFF, 0xFF], next: 0x40_1004 });
        // sgdt [0x500000] (disp32, no base)
        let e = emulate(&[0x0F, 0x01, 0x05, 0, 0, 0x50, 0], false, &regs(), 0x40_1000, 0, 0).unwrap();
        assert_eq!(e, Effect::Store { address: 0x50_0000, bytes: vec![0, 0, 0x00, 0x00, 0xFE, 0xFF], next: 0x40_1007 });
    }

    #[test]
    fn sgdt_in_64_bit_code_is_rip_relative_and_eight_bytes() {
        // sgdt [rip+0x10]
        let e = emulate(&[0x0F, 0x01, 0x05, 0x10, 0, 0, 0], true, &regs(), 0x1_4000_1000, 0, 0).unwrap();
        let mut bytes = vec![0, 0];
        bytes.extend_from_slice(&DUMMY_GDT_BASE.to_le_bytes());
        assert_eq!(e, Effect::Store { address: 0x1_4000_1017, bytes, next: 0x1_4000_1007 });
    }

    #[test]
    fn sib_rex_and_segment_overrides_are_followed() {
        // sidt [r9 + r10*4 - 8] : REX.XB, SIB, disp8
        let e = emulate(&[0x43, 0x0F, 0x01, 0x4C, 0x91, 0xF8], true, &regs(), 0x1000, 0, 0).unwrap();
        let Effect::Store { address, next, .. } = e else { panic!() };
        assert_eq!(address, regs()[9] + regs()[10] * 4 - 8);
        assert_eq!(next, 0x1006);
        // sgdt fs:[0x30] in 32-bit code: the thread block.
        let e = emulate(&[0x64, 0x0F, 0x01, 0x05, 0x30, 0, 0, 0], false, &regs(), 0x1000, 0x7FFD_E000, 0).unwrap();
        let Effect::Store { address, next, .. } = e else { panic!() };
        assert_eq!((address, next), (0x7FFD_E030, 0x1008));
        // [esp] needs a SIB with no index.
        let e = emulate(&[0x0F, 0x01, 0x0C, 0x24], false, &regs(), 0x1000, 0, 0).unwrap();
        let Effect::Store { address, .. } = e else { panic!() };
        assert_eq!(address, regs()[4]);
    }

    #[test]
    fn smsw_sldt_and_str_give_a_word() {
        // smsw eax
        assert_eq!(emulate(&[0x0F, 0x01, 0xE0], false, &regs(), 0x10, 0, 0), Some(Effect::Register { index: 0, value: 0x33, width: 8, next: 0x13 }));
        // smsw r11w (66 REX.B)
        assert_eq!(emulate(&[0x66, 0x41, 0x0F, 0x01, 0xE3], true, &regs(), 0x10, 0, 0), Some(Effect::Register { index: 11, value: 0x33, width: 2, next: 0x15 }));
        // str ax / sldt [ebx]
        assert_eq!(emulate(&[0x66, 0x0F, 0x00, 0xC8], false, &regs(), 0, 0, 0), Some(Effect::Register { index: 0, value: 0, width: 2, next: 4 }));
        assert_eq!(emulate(&[0x0F, 0x00, 0x03], false, &regs(), 0, 0, 0), Some(Effect::Store { address: regs()[3], bytes: vec![0, 0], next: 3 }));
        // smsw [ecx]
        assert_eq!(emulate(&[0x0F, 0x01, 0x21], false, &regs(), 0, 0, 0), Some(Effect::Store { address: regs()[1], bytes: vec![0x33, 0], next: 3 }));
    }

    #[test]
    fn anything_else_is_a_real_fault() {
        for code in [
            &[0x0F, 0x01, 0xC1][..],  // vmcall (0F 01 /0 with a register)
            &[0x0F, 0x01, 0xD0],      // xgetbv
            &[0x0F, 0x01, 0x10],      // lgdt [eax]
            &[0x0F, 0x00, 0x10],      // lldt [eax]
            &[0xFA],                  // cli
            &[0x0F, 0x01],            // cut short
            &[0x66; 20],              // prefixes only
            &[],
        ] {
            assert_eq!(emulate(code, false, &regs(), 0, 0, 0), None, "{code:x?}");
            assert_eq!(emulate(code, true, &regs(), 0, 0, 0), None, "{code:x?}");
        }
        // 16-bit addressing in 32-bit code.
        assert_eq!(emulate(&[0x67, 0x0F, 0x01, 0x07], false, &regs(), 0, 0, 0), None);
    }

    #[test]
    fn addresses_wrap_in_32_bit_code() {
        let mut r = regs();
        r[0] = 0xFFFF_FFF0;
        let e = emulate(&[0x0F, 0x01, 0x48, 0x20], false, &r, 0xFFFF_FFFE, 0, 0).unwrap();
        let Effect::Store { address, next, .. } = e else { panic!() };
        assert_eq!((address, next), (0x10, 2));
    }
}
