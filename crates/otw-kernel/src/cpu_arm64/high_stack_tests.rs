//! Tests of an ARM64 program whose stack is above 4 GiB (#2059): callbacks,
//! their stack arguments, fault frames and resumes, with nothing mapped at
//! the stack's low 4 GiB alias.

use super::*;

const STACK: u64 = 0x8_0000_0000;
const CODE: u64 = 0x0040_0000;

#[test]
fn a_callback_on_a_stack_above_4_gib_reads_its_stack_arguments_there() {
    let process = ProcessShared::new(false);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    // The ninth argument (on the stack) plus the second: ldr x0, [sp];
    // add x0, x0, x1; ret
    let code: Vec<u8> = [0xF940_03E0u32, 0x8B01_0000, 0xD65F_03C0].iter().flat_map(|w| w.to_le_bytes()).collect();
    uc.mem_write(CODE, &code).unwrap();
    uc.reg_write(Reg::SP, STACK + 0x8000).unwrap();
    uc.reg_write(Reg::X19, 0x5555).unwrap();
    let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
    let args = [0, 7, 0, 0, 0, 0, 0, 0, 0x100, 0x200];
    assert_eq!(memory.call_guest_full(CODE, &args), Some(0x107));
    assert_eq!(state.borrow().error, None);
    assert_eq!((uc.reg_read(Reg::SP).unwrap(), uc.reg_read(Reg::X19).unwrap()), (STACK + 0x8000, 0x5555));
    // The caller's frame record under the level, on the high stack.
    let mut record = [0u8; 16];
    uc.mem_read(levels::arm64_level_record(STACK + 0x8000), &mut record).unwrap();
    process.space.detach(cursor);
}

#[test]
fn frames_and_resumes_keep_the_stack_pointers_high_half() {
    // A callback's frame: the arguments past the eighth, 16-byte aligned.
    assert_eq!(arm64_call_frame(0x8_0000_8000, 10), 0x8_0000_7F70);
    assert_eq!(arm64_call_frame(0x8_0000_8000, 2), 0x8_0000_7F80);
    // A fault's frame below the faulting SP.
    let (base, record, context) = fault_frame_arm64(0x8_0000_7000);
    assert_eq!(base >> 32, 8);
    assert!(base < record && record < context && context < 0x8_0000_7000);
    // A resume by its whole SP: one at 0x9_0000_7000 is an outer level's
    // (by its low half, 0x7000, it seemed to be this one's).
    let mut state = RunState::new(ProcessShared::new(false));
    state.levels.push(0x8_0000_8000);
    let resume = memory::Resume { eip: SENTINEL_BASE, esp: 0x7000, ebp: 0, regs: None, eflags: None };
    let full = |sp: u64| memory::FullRegisters { arm64_sp: sp, ..Default::default() };
    state.resume_full = Some(full(0x8_0000_7000));
    assert!(resume_belongs_here(&state, &resume));
    state.resume_full = Some(full(0x9_0000_7000));
    assert!(!resume_belongs_here(&state, &resume));
}
