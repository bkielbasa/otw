//! An import detoured by an ARM64 program (#2530), as
//! `cpu::detour_tests` does for x86 and x64 ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{ApiOutcome, GuestMemory};
use crate::pe::ImportName;
use crate::syscall::Args;
use crate::thunk::{testing::detour, Width};

const CODE: u32 = 0x0040_0000;
const HOOK: u32 = CODE + 0x400;
const TRAMPOLINE: u32 = CODE + 0x800;
const STACK: u64 = 0x0050_0000;
const FUNCTION: u32 = THUNK_BASE + iat::THUNK_STRIDE;

/// The subsystem: `Double`, and its neighbours.
struct Calls;

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        Some(1)
    }

    fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        let factor = [("Before", 10), ("Double", 2), ("After", 20)].into_iter().find(|(n, _)| Some(*n) == name.as_str())?.1;
        Some(ApiOutcome::new(args.wide(0) as u32 * factor, 1))
    }
}

#[test]
fn a_detoured_import_runs_the_hook_and_works_through_the_trampoline() {
    let process = ProcessShared::new(false);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    for (at, size) in [(CODE.into(), 0x1000), (STACK, 0x1_0000), (THUNK_BASE.into(), 0x1000)] {
        map_in(&mut uc, &state, at, size).unwrap();
    }
    uc.mem_write(THUNK_BASE.into(), &Width::Arm64.page()).unwrap();
    let entry = |(index, name): (u32, &str)| iat::IatEntry {
        dll: "TEST.dll".into(),
        name: ImportName::ByName(name.into()),
        slot_va: 0,
        thunk_va: THUNK_BASE + index * iat::THUNK_STRIDE,
    };
    let iat = iat::Iat::from_entries([(0, "Before"), (1, "Double"), (2, "After")].map(entry).into());
    install_hooks(&mut uc, &state, &iat, Rc::new(Calls), THUNK_BASE + 0x1000).unwrap();
    uc.reg_write(Reg::SP, STACK + 0x8000).unwrap();
    let call = |uc: &mut Unicorn<'static, ()>, at: u32| {
        let result = Arm64GuestMemory { uc, run: Some(&state) }.call_guest_full(at.into(), &[5]);
        assert_eq!(state.borrow().error, None);
        result
    };
    assert_eq!(call(&mut uc, FUNCTION), Some(10), "as OTW has it");
    // stp x29, x30, [sp, #-16]!; ldr x16, #20; blr x16; add x0, x0,
    // #0x100; ldp x29, x30, [sp], #16; ret; the trampoline's address
    let mut hook: Vec<u8> =
        [0xA9BF_7BFDu32, 0x5800_00B0, 0xD63F_0200, 0x9104_0000, 0xA8C1_7BFD, 0xD65F_03C0].iter().flat_map(|w| w.to_le_bytes()).collect();
    hook.extend(u64::from(TRAMPOLINE).to_le_bytes());
    uc.mem_write(HOOK.into(), &hook).unwrap();
    let code = uc.mem_read_as_vec(FUNCTION.into(), 32).unwrap();
    let detour = detour(Width::Arm64, &code, FUNCTION.into(), HOOK.into(), TRAMPOLINE.into()).expect("a detour");
    uc.mem_write(TRAMPOLINE.into(), &detour.trampoline).unwrap();
    uc.mem_write(FUNCTION.into(), &detour.patch).unwrap();
    // (FlushInstructionCache.)
    Arm64GuestMemory { uc: &mut uc, run: Some(&state) }.flush_instruction_cache(FUNCTION.into(), detour.patch.len() as u64);
    assert_eq!(call(&mut uc, FUNCTION), Some(0x100 + 10), "hooked");
    assert_eq!(call(&mut uc, TRAMPOLINE), Some(10), "past the hook");
    assert_eq!(call(&mut uc, THUNK_BASE), Some(50), "the import before it");
    assert_eq!(call(&mut uc, FUNCTION + iat::THUNK_STRIDE), Some(100), "and after it");
    process.space.detach(cursor);
}
