//! Emulator test of `_lock_locales` / `_unlock_locales` extracted from `otw-win32-core::win32::native`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{placed, Native};
use crate::win32::ucrt::{native_x64, native_x64_slow};
use unicorn_engine::{
    unicorn_const::{Arch, Mode},
    Prot, RegisterX86 as Reg, Unicorn,
};

const CODE: u64 = 0x1_0000;
const THUNK: u64 = 0x1_E000;
const RETURN: u64 = 0x1_F000;
const DATA: u64 = 0x2_0000;
const TEB: u64 = 0x3_0000;
const STACK: u64 = 0x4_0000;
const TEB_THREAD_ID: u32 = 0x48;

#[derive(Debug, PartialEq, Eq)]
enum Ran {
    Returned(u64),
    SystemCall,
}

struct Cpu(Unicorn<'static, ()>, u64);

impl Cpu {
    fn new(thread: u32) -> Self {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        for (base, size) in [(CODE, 0x10000), (DATA, 0x1000), (TEB, 0x3000), (STACK, 0x1000)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        uc.mem_write(THUNK, &[0xF4]).unwrap();
        uc.mem_write(RETURN, &[0xF4]).unwrap();
        uc.reg_write(Reg::GS_BASE, TEB).unwrap();
        uc.mem_write(TEB + u64::from(TEB_THREAD_ID), &(u64::from(thread)).to_le_bytes()).unwrap();
        Cpu(uc, CODE)
    }

    fn call(&mut self, name: &str, args: [u64; 4]) -> Ran {
        let native = Native { code: native_x64(name).unwrap(), slow: native_x64_slow(name) };
        let at = self.1;
        let code = placed(native, at, THUNK);
        self.1 += (code.len() as u64 + 15) & !15;
        assert!(self.1 < THUNK);
        self.0.mem_write(at, &code).unwrap();
        self.0.mem_write(STACK + 0x800, &RETURN.to_le_bytes()).unwrap();
        for (reg, value) in [(Reg::RSP, STACK + 0x800), (Reg::RCX, args[0]), (Reg::RDX, args[1]), (Reg::R8, args[2]), (Reg::R9, args[3])] {
            self.0.reg_write(reg, value).unwrap();
        }
        let _ = self.0.emu_start(at, 0, 0, 10_000);
        let rip = self.0.reg_read(Reg::RIP).unwrap();
        if rip == THUNK + 1 || rip == THUNK {
            assert_eq!(self.0.reg_read(Reg::RSP).unwrap(), STACK + 0x800);
            return Ran::SystemCall;
        }
        assert!(rip == RETURN || rip == RETURN + 1, "{name} stopped at {rip:#x}");
        Ran::Returned(self.0.reg_read(Reg::RAX).unwrap())
    }

    fn u32_at(&self, va: u64) -> u32 {
        let mut bytes = [0u8; 4];
        self.0.mem_read(va, &mut bytes).unwrap();
        u32::from_le_bytes(bytes)
    }

    fn set_u32(&mut self, va: u64, value: u32) {
        self.0.mem_write(va, &value.to_le_bytes()).unwrap();
    }
}

#[test]
fn the_c_runtimes_locale_lock_is_taken_and_given_back_in_the_program() {
    let mut cpu = Cpu::new(4);
    let peb = TEB + 0x2000;
    cpu.0.mem_write(TEB + 0x60, &peb.to_le_bytes()).unwrap();
    let lock = peb + 0xC40;
    for count in 1..=2 {
        assert!(matches!(cpu.call("_lock_locales", [0; 4]), Ran::Returned(_)));
        assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (count, 4));
    }
    for (count, owner) in [(1, 4), (0, 0)] {
        assert!(matches!(cpu.call("_unlock_locales", [0; 4]), Ran::Returned(_)));
        assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (count, owner));
    }
    cpu.set_u32(lock + 12, 9);
    cpu.set_u32(lock + 8, 1);
    assert_eq!(cpu.call("_lock_locales", [0; 4]), Ran::SystemCall);
    assert!(matches!(cpu.call("_unlock_locales", [0; 4]), Ran::Returned(_)));
    assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (1, 9));
    cpu.set_u32(lock + 12, 4);
    cpu.set_u32(lock + 24, 1);
    assert_eq!(cpu.call("_unlock_locales", [0; 4]), Ran::SystemCall);
    assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (0, 0));
}
