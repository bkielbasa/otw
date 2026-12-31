//! The memory and string leaves run on the x86 interpreter, against what
//! the calls they replace answered (`crt::text`) and left in memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::leaf_native;
use crate::kernel::syscall::placed;
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory};
use crate::win32::nt6::testing::{x86, Sparse};
use crate::win32::{crt, GuestMemory};

const CODE: u32 = 0x100;
const HLT: u32 = 0x80;
const DATA: u32 = 0x1000;
const STACK: u32 = 0x3F00;
const END: u32 = 0x4000;
/// What the registers a function keeps hold.
const KEPT: [(usize, u64); 4] = [(reg::EBX, 0x1111), (reg::ESI, 0x2222), (reg::EDI, 0x3333), (reg::EBP, 0x4444)];
const DF: u32 = 0x400;

struct Flat(Vec<u8>);

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get(at..at + buf.len()).ok_or(Fault { address, access: Access::Read })?;
        buf.copy_from_slice(bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get_mut(at..at + data.len()).ok_or(Fault { address, access: Access::Write })?;
        bytes.copy_from_slice(data);
        Ok(())
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let at = address as usize;
        let count = buf.len().min(self.0.len().saturating_sub(at));
        if count == 0 {
            return Err(Fault { address, access: Access::Execute });
        }
        buf[..count].copy_from_slice(&self.0[at..at + count]);
        Ok(count)
    }
}

/// The text the data page holds before each call.
fn data() -> Vec<u8> {
    let mut data = b"abcdefghijklmnopqrstuvwxyz\0abcdefgh\0abcdefgX\0\0\xE9z\0abc\0".to_vec();
    data.resize(0x200, 0x55);
    data
}

/// `name(args)` as machine code and as the call: the result and the data
/// page after it must be the same.
fn both(name: &str, args: [u32; 3]) -> u32 {
    let native = leaf_native("msvcrt.dll", name).unwrap_or_else(|| panic!("no code for {name}"));
    let mut memory = Flat(vec![0; END as usize]);
    let start = data();
    memory.0[DATA as usize..][..start.len()].copy_from_slice(&start);
    memory.0[HLT as usize] = 0xF4;
    let code = placed(native, CODE.into(), HLT.into());
    memory.0[CODE as usize..][..code.len()].copy_from_slice(&code);
    for (index, value) in [HLT].iter().chain(&args).enumerate() {
        memory.0[STACK as usize + 4 * index..][..4].copy_from_slice(&value.to_le_bytes());
    }
    let mut cpu = Cpu::new();
    cpu.gpr[reg::ESP] = STACK.into();
    for (register, value) in KEPT {
        cpu.gpr[register] = value;
    }
    cpu.rip = CODE.into();
    assert_eq!(cpu.run(&mut memory, 10_000), Exit::Halt, "{name}{args:x?}");
    assert_eq!(cpu.gpr[reg::ESP], u64::from(STACK) + 4, "{name}: cdecl");
    for (register, value) in KEPT {
        assert_eq!(cpu.gpr[register], value, "{name}: register {register} kept");
    }
    assert_eq!(cpu.eflags & DF, 0, "{name}: direction flag");

    let (_ctx, mut called): (_, Sparse) = x86();
    called.write_bytes(DATA, &start).unwrap();
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let expected = crt::text::call(&mut called, name, &wide).unwrap() as u32;
    let got = cpu.gpr[reg::EAX] as u32;
    assert_eq!(got, expected, "{name}{args:x?}");
    let after = called.read_bytes(DATA, start.len()).unwrap();
    assert_eq!(&memory.0[DATA as usize..][..start.len()], after.as_slice(), "{name}{args:x?}: memory");
    got
}

#[test]
fn memory_functions_answer_as_the_calls_did() {
    for length in [0, 1, 3, 4, 5, 8, 17] {
        // Apart, the destination below the source, inside it, and the same.
        for (to, from) in [(0x100, 0), (0, 3), (3, 0), (1, 0), (0, 1), (8, 8)] {
            both("memcpy", [DATA + to, DATA + from, length]);
            both("memmove", [DATA + to, DATA + from, length]);
        }
        both("memset", [DATA + 1, 0x1AB, length]);
    }
    let (first, second, third) = (DATA, DATA + 27, DATA + 36);
    assert_eq!(both("memcmp", [second, third, 9]) as i32, i32::from(b'h') - i32::from(b'X'));
    assert_eq!(both("memcmp", [third, second, 9]) as i32, i32::from(b'X') - i32::from(b'h'));
    assert_eq!(both("memcmp", [first, second, 8]), 0);
    assert_eq!(both("memcmp", [first, third, 0]), 0);
}

#[test]
fn string_functions_answer_as_the_calls_did() {
    // "abc...z", "abcdefgh", "abcdefgX", "", "\xE9z", "abc".
    let strings = [0, 27, 36, 45, 46, 49].map(|at| DATA + at);
    for a in strings {
        both("strlen", [a, 0, 0]);
        for b in strings {
            both("strcmp", [a, b, 0]);
            for count in [0, 1, 3, 4, 8, 9, 100] {
                both("strncmp", [a, b, count]);
            }
        }
        for byte in [0, u32::from(b'a'), u32::from(b'h'), u32::from(b'z'), 0x1E9, u32::from(b'!')] {
            both("strchr", [a, byte, 0]);
        }
    }
    assert_eq!(both("strlen", [DATA, 0, 0]), 26);
    // Bytes compare unsigned.
    assert_eq!(both("strcmp", [DATA + 46, DATA, 0]), 1);
}

#[test]
fn only_msvcrt_imports_are_this_code() {
    for dll in ["MSVCRT.DLL", "msvcrt.dll"] {
        assert!(leaf_native(dll, "strlen").is_some());
    }
    assert!(leaf_native("kernel32.dll", "strlen").is_none());
    assert!(leaf_native("msvcrt.dll", "fread").is_some_and(|n| n.slow));
    assert!(leaf_native("msvcrt.dll", "fwrite").is_none());
}

#[test]
fn a_32_bit_import_is_bound_to_the_code() {
    use crate::kernel::syscall::SystemCalls;
    let (ctx, _): (_, Sparse) = x86();
    let name = crate::kernel::pe::ImportName::ByName("memcmp".into());
    assert_eq!(ctx.native_x86("msvcrt.dll", &name), leaf_native("msvcrt.dll", "memcmp"));
}
