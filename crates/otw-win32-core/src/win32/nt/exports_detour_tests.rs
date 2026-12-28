//! NTDLL's functions can be detoured at their exports, as Firefox's
//! launcher process detours LdrLoadDll in the browser process it has
//! created suspended (#2522).
//!
//! Its patcher (mozilla-firefox/firefox, toolkit/xre/dllservices/mozglue/
//! interceptor: `ResolveRedirectedAddress`, then `CreateTrampoline`), step
//! by step, on the bytes OTW writes: the export found in NTDLL's table, a
//! jump there followed to where it goes, whole instructions decoded until
//! 13 bytes are free, those copied to a trampoline, `mov r11, hook; jmp
//! r11` written over them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exports::{function_stub, DETOUR_SIZE, STUB_SIZE};
use super::exports_tests::{export_rva, with_thunks};
use crate::kernel::abi32::THUNK_CODE;
use crate::kernel::memory::NTDLL_HANDLE;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemory;

/// The address `stub` jumps to when it begins `jmp [rip+0]`.
fn jump_target(code: &[u8]) -> Option<u64> {
    (code[..6] == [0xFF, 0x25, 0, 0, 0, 0]).then(|| u64::from_le_bytes(code[6..14].try_into().unwrap()))
}

/// The length of the instruction at the start of `code`, of those the
/// patcher decodes and OTW's stubs and thunks could begin with; None: its
/// "Unrecognized opcode sequence", and the detour fails.
fn length(code: &[u8]) -> Option<usize> {
    match code {
        // nop dword [base + index + disp8]: the one long form it takes.
        [0x0F, 0x1F, modrm, ..] if modrm & 0xC0 == 0x40 && modrm & 7 == 4 => Some(5),
        [0x0F, 0x05, ..] => Some(2),       // syscall
        [0x4C, 0x8B, 0xD1, ..] => Some(3), // mov r10, rcx
        [0xB8, ..] => Some(5),             // mov eax, imm32
        // nop, ret, int 3; an operand size prefix, copied as it is.
        [0x90 | 0xC3 | 0xCC | 0x66, ..] => Some(1),
        _ => None,
    }
}

/// How many bytes at `at` a detour takes (whole instructions, 13 bytes or
/// more), or None when it cannot be made.
fn detoured(memory: &mut Sparse, at: u32) -> Option<usize> {
    let code = memory.read_bytes(at, 32)?;
    let mut taken = 0;
    while taken < DETOUR_SIZE {
        taken += length(&code[taken..])?;
    }
    Some(taken)
}

fn ntdll() -> Sparse {
    let (ctx, mut memory) = with_thunks(true);
    for (base, _, headers) in crate::kernel::memory::system_images64() {
        memory.write_bytes(base, &headers).unwrap();
    }
    super::ntdll_exports(&ctx, &mut memory);
    memory
}

#[test]
fn ldr_load_dll_is_detoured_in_ntdll_and_goes_on_to_its_thunk() {
    let mut memory = ntdll();
    let at = NTDLL_HANDLE + export_rva(&mut memory, NTDLL_HANDLE, "LdrLoadDll").expect("exported");
    let before = memory.read_bytes(at, STUB_SIZE as usize).unwrap();
    // No forwarder (jmp [rip], jmp rel32, jmp rel8): it is patched here,
    // not at its thunk.
    assert!(before[0] != 0xFF && before[0] != 0xE9 && before[0] != 0xEB, "{before:02x?}");
    assert_eq!(detoured(&mut memory, at), Some(DETOUR_SIZE));
    // The hook written over what was copied; the trampoline (the copy, then
    // a jump past it) finds the jump to the thunk as it was.
    let next = memory.read_bytes(at + STUB_SIZE, STUB_SIZE as usize).unwrap();
    let mut hook = vec![0x49, 0xBB];
    hook.extend_from_slice(&0x0040_1234u64.to_le_bytes());
    hook.extend_from_slice(&[0x41, 0xFF, 0xE3]);
    assert_eq!(hook.len(), DETOUR_SIZE);
    memory.write_bytes(at, &hook).unwrap();
    let rest = memory.read_bytes(at + DETOUR_SIZE as u32, 14).unwrap();
    assert!(jump_target(&rest).is_some_and(|thunk| thunk >= 0x7000_0000), "{rest:02x?}");
    assert_eq!(memory.read_bytes(at + STUB_SIZE, STUB_SIZE as usize).unwrap(), next, "the next export's stub");
}

#[test]
fn every_64_bit_ntdll_export_can_be_detoured() {
    let mut memory = ntdll();
    let mut functions = 0;
    for name in super::NTDLL_EXPORTS {
        let Some(rva) = export_rva(&mut memory, NTDLL_HANDLE, name) else { continue };
        assert!(detoured(&mut memory, NTDLL_HANDLE + rva).is_some_and(|taken| taken <= STUB_SIZE as usize), "{name}");
        functions += 1;
    }
    assert!(functions > 50, "{functions}");
}

/// Why a stub that is only a jump is not enough: the patcher follows it to
/// the thunk, and the kernel's is no place for a detour.
#[test]
fn a_kernel_thunk_cannot_be_detoured() {
    assert!(THUNK_CODE.len() < DETOUR_SIZE);
    assert_eq!(length(&THUNK_CODE), None);
}

/// The stub run from its start and from past a detour: at the thunk with
/// the caller's registers and stack.
#[cfg(feature = "emulator")]
#[test]
fn the_stub_reaches_the_thunk_with_every_register_as_it_was() {
    use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
    const STUB: u64 = 0x1_0000;
    const THUNK: u64 = 0x7000_4000;
    const REGISTERS: [Reg; 16] = [
        Reg::RAX, Reg::RBX, Reg::RCX, Reg::RDX, Reg::RSI, Reg::RDI, Reg::RBP, Reg::RSP,
        Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::R13, Reg::R14, Reg::R15,
    ];
    for start in [STUB, STUB + DETOUR_SIZE as u64] {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        for base in [STUB, THUNK] {
            uc.mem_map(base, 0x1000, Prot::ALL).unwrap();
        }
        uc.mem_write(STUB, &function_stub(THUNK as u32)).unwrap();
        for (index, register) in REGISTERS.into_iter().enumerate() {
            uc.reg_write(register, 0x1234_5678_0000 + index as u64 * 16).unwrap();
        }
        uc.emu_start(start, THUNK, 0, 100).unwrap();
        assert_eq!(uc.reg_read(Reg::RIP).unwrap(), THUNK);
        for (index, register) in REGISTERS.into_iter().enumerate() {
            assert_eq!(uc.reg_read(register).unwrap(), 0x1234_5678_0000 + index as u64 * 16, "{register:?}");
        }
    }
}
