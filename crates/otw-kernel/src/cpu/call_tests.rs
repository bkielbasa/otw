//! Tests of calls into guest code, reads of guest memory and return addresses on the stack.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::engine_tests::engine32;

/// #610: a call OTW makes into 64-bit code with `double` and `float`
/// arguments (ITypeInfo::Invoke of VLC's IVLCInput::put_rate): each in
/// the XMM register of its position, the integers in theirs, and a
/// `double` result back from XMM0.
#[test]
fn a_64_bit_call_passes_floats_in_xmm_registers_and_takes_xmm0_back() {
    const CODE: u64 = 0x0040_0000;
    const STACK: u64 = 0x0050_0000;
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(true).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    state.borrow_mut().x64 = true;
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    // double f(void *this, double by, long n, float plus): by * n +
    // plus; RAX = this. cvtsi2sd xmm0, r8d; mulsd xmm0, xmm1;
    // cvtss2sd xmm3, xmm3; addsd xmm0, xmm3; mov rax, rcx; ret
    let code = [0xF2, 0x41, 0x0F, 0x2A, 0xC0, 0xF2, 0x0F, 0x59, 0xC1, 0xF3, 0x0F, 0x5A, 0xDB, 0xF2, 0x0F, 0x58, 0xC3, 0x48, 0x89, 0xC8, 0xC3];
    uc.mem_write(CODE, &code).unwrap();
    uc.reg_write(Reg::RSP, STACK + 0x8000).unwrap();
    uc.reg_write(Reg::RBX, 0x5555).unwrap();
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let args = [0x1234, 2.5f64.to_bits(), 3, u64::from(0.5f32.to_bits())];
    assert_eq!(memory.call_guest_float(CODE, &args, &[false, true, false, true]), Some((0x1234, 8.0f64.to_bits())));
    // The caller's registers as they were.
    assert_eq!((uc.reg_read(Reg::RSP).unwrap(), uc.reg_read(Reg::RBX).unwrap()), (STACK + 0x8000, 0x5555));
    process.space.detach(cursor);
}

/// #623: a call OTW makes into 32-bit code that returns a `double`
/// (ITypeInfo::Invoke of an automation method without an HRESULT):
/// the arguments on the stack, the result on the x87 stack, read from
/// ST0 and popped, so that nine calls in a row (past the stack's eight
/// registers) each give it back.
#[test]
fn a_32_bit_call_gives_back_st0_and_leaves_the_x87_stack_as_it_was() {
    const CODE: u64 = 0x0040_0000;
    const STACK: u64 = 0x0050_0000;
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(false).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    // double __stdcall f(void *this, double by, long n, float plus):
    // by * n + plus, EAX = this. fld qword [esp+8]; fild dword
    // [esp+16]; fmulp; fadd dword [esp+20]; mov eax, [esp+4]; ret 20
    let code = [0xDD, 0x44, 0x24, 0x08, 0xDB, 0x44, 0x24, 0x10, 0xDE, 0xC9, 0xD8, 0x44, 0x24, 0x14, 0x8B, 0x44, 0x24, 0x04, 0xC2, 0x14, 0x00];
    uc.mem_write(CODE, &code).unwrap();
    uc.reg_write(Reg::ESP, STACK + 0x8000).unwrap();
    uc.reg_write(Reg::EBX, 0x5555).unwrap();
    // The x87 stack empty, as FNINIT leaves it (a program's start).
    uc.reg_write(Reg::FPTAG, 0xFFFF).unwrap();
    let before = (uc.reg_read(Reg::FPSW).unwrap(), uc.reg_read(Reg::FPTAG).unwrap());
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let by = 2.5f64.to_bits();
    for n in 1..=9u64 {
        let args = [0x1234, by & 0xFFFF_FFFF, by >> 32, n, u64::from(0.5f32.to_bits())];
        let expected = 2.5 * n as f64 + 0.5;
        assert_eq!(memory.call_guest_float(CODE, &args, &[]), Some((0x1234, expected.to_bits())), "call {n}");
    }
    // The caller's registers and x87 stack as they were: its top
    // where it was, every register empty again.
    assert_eq!((uc.reg_read(Reg::ESP).unwrap(), uc.reg_read(Reg::EBX).unwrap()), (STACK + 0x8000, 0x5555));
    assert_eq!((uc.reg_read(Reg::FPSW).unwrap() & 0x3800, uc.reg_read(Reg::FPTAG).unwrap()), (before.0 & 0x3800, before.1));
    process.space.detach(cursor);
}

#[test]
fn a_read_of_gigabytes_fails_under_the_runner_as_on_bare_metal() {
    // #336/#348: a length a program got wrong (Paint's 8,570,923,464
    // bytes) fails the read, with no buffer that big made; a read
    // past the memory mapped fails too; one within it is read.
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_write(0x1FFE, &[1, 2, 3, 4]).unwrap();
    assert_eq!(read_guest(&uc, 0x1FFE, 4), Some(vec![1, 2, 3, 4]));
    assert_eq!(read_guest(&uc, 0x1000, 8_570_923_464), None);
    assert_eq!(read_guest(&uc, 0x1000, 0x7000_0000), None);
    assert_eq!(read_guest(&uc, 0x2FFF, 2), None);
    assert_eq!(read_guest(&uc, 0x2000, 0), Some(vec![]));
}

#[test]
fn the_stack_and_code_are_read_from_the_registers_of_the_engines_mode() {
    // #361: a 32-bit engine has no RSP or RIP. Reading them gave 0 (a
    // fault reported "rsp 0x0") and printed Unicorn's deprecation
    // warning on every call; ESP and EIP hold the values.
    let mut uc = engine32(false);
    uc.reg_write(Reg::EIP, 0x1004).unwrap();
    assert!(!engine_x64(&uc));
    assert_eq!(uc.reg_read(Reg::RSP).unwrap_or(0), 0, "the register the old code read");
    assert_eq!(stack_pointer(&uc), 0x30000);
    assert_eq!(uc.pc_read().unwrap(), 0x1004);
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.reg_write(Reg::RSP, 0x1_2345_6780).unwrap();
    uc.reg_write(Reg::RIP, 0x1_4000_1000).unwrap();
    assert!(engine_x64(&uc));
    assert_eq!(stack_pointer(&uc), 0x1_2345_6780);
    assert_eq!(uc.pc_read().unwrap(), 0x1_4000_1000);
}

#[test]
fn a_32_bit_stack_is_read_as_32_bit_return_addresses() {
    // A call rel32 at 0x400100 returns to 0x400105. On a 32-bit stack
    // its return addresses are 4 bytes each: read as 8-byte words, two
    // of them side by side made one value above 4 GiB, and none showed.
    let mut uc = engine32(false);
    uc.mem_map(0x40_0000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_write(0x40_0100, &[0xE8, 0, 0, 0, 0]).unwrap();
    uc.mem_write(0x2FF00, &[0x05, 0x01, 0x40, 0x00, 0x05, 0x01, 0x40, 0x00]).unwrap();
    uc.reg_write(Reg::ESP, 0x2FF00).unwrap();
    assert_eq!(stack_returns(&uc), "0x400105 0x400105");
}
