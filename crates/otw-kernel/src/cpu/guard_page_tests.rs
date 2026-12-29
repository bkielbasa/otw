//! A read of a page the program may not touch, asked of the subsystem as
//! a guard page (#2073, `SystemCalls::guard_page`): made again when the
//! stack grew, raised with the guard page's own code otherwise.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{ApiOutcome, GuestMemoryAt, PageAccess};
use crate::pe::ImportName;
use crate::syscall::Args;

/// A stack above 4 GiB, as the MSYS2 runtime makes one; its guard page
/// right under it.
const STACK: u64 = 0x6_0010_0000;
const GUARD: u64 = STACK - 0x1000;
const CODE: u64 = 0x0040_0000;
/// `mov rax, [GUARD + 0x10]; ret`.
const READS: [u8; 11] = {
    let address = (GUARD + 0x10).to_le_bytes();
    [0x48, 0xA1, address[0], address[1], address[2], address[3], address[4], address[5], address[6], address[7], 0xC3]
};
const FAULTS: u64 = CODE + 0x100;
/// `sub rsp, 0x28; mov rax, [GUARD + 0x10]; add rsp, 0x28; mov eax,
/// 0x77; ret`: its handler resumes at [`LANDING`].
const FAULTING: [u8; 24] = {
    let a = (GUARD + 0x10).to_le_bytes();
    [
        0x48, 0x83, 0xEC, 0x28, 0x48, 0xA1, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], 0x48, 0x83, 0xC4, 0x28, 0xB8,
        0x77, 0, 0, 0, 0xC3,
    ]
};
const LANDING: u64 = FAULTS + 14;
const VALUE: u64 = 0x1122_3344_5566_7788;

#[derive(Default)]
struct Seen {
    /// What `guard_page` answers.
    answer: Option<u32>,
    asked: Vec<u64>,
    /// The code the exception dispatcher got.
    dispatched: Option<u32>,
}

struct Calls(Rc<RefCell<Seen>>);

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
        None
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        if name.as_str()? != "OTW_DispatchException64" {
            return None;
        }
        let (record, context) = (args.wide(0), args.wide(1));
        self.0.borrow_mut().dispatched = memory.read_u32_at(record);
        let rsp = memory.read_ptr_at(context + u64::from(crate::context64::RSP))?;
        let mut full = memory.full_registers()?;
        full.rip = LANDING;
        full.gpr[4] = rsp;
        memory.request_resume_full(full);
        Some(ApiOutcome::wide(0, 0))
    }

    fn guard_page(&self, memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
        let mut seen = self.0.borrow_mut();
        seen.asked.push(va);
        if seen.answer == Some(0) {
            // The stack grew: the page is the program's now.
            memory.set_page_access(va & !0xFFF, 0x1000, PageAccess::ReadWrite);
        }
        seen.answer
    }
}

/// A 64-bit CPU with its stack at [`STACK`] and a page the program may
/// not touch under it.
fn guarded_cpu(seen: &Rc<RefCell<Seen>>) -> (Arc<ProcessShared>, Unicorn<'static, ()>, Rc<RefCell<RunState<'static>>>, Cursor) {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(true).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    state.borrow_mut().x64 = true;
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, GUARD, 0x1_1000).unwrap();
    map_in(&mut uc, &state, THUNK_BASE as u64, 0x1000).unwrap();
    uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::X64.page()).unwrap();
    uc.mem_write(CODE, &READS).unwrap();
    uc.mem_write(FAULTS, &FAULTING).unwrap();
    uc.mem_write(GUARD + 0x10, &VALUE.to_le_bytes()).unwrap();
    let entry = |dll: &str, name: &str, thunk_va: u32| iat::IatEntry { dll: dll.into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
    let iat = iat::Iat::from_entries(vec![entry(KERNEL_DLL, EXCEPTION_DISPATCHER, THUNK_BASE)]);
    state.borrow_mut().dispatcher = THUNK_BASE;
    let calls: Rc<dyn SystemCalls> = Rc::new(Calls(seen.clone()));
    state.borrow_mut().subsystem = Some(calls.clone());
    install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
    {
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        assert!(memory.set_page_access(GUARD, 0x1000, PageAccess::NoAccess));
    }
    uc.reg_write(Reg::RSP, STACK + 0x8000).unwrap();
    (process, uc, state, cursor)
}

#[test]
fn a_read_of_a_guard_page_the_stack_grew_through_is_made_again() {
    let seen = Rc::new(RefCell::new(Seen { answer: Some(0), ..Seen::default() }));
    let (process, mut uc, state, cursor) = guarded_cpu(&seen);
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(CODE, &[], None, None);
    assert_eq!(state.borrow().error, None);
    assert_eq!(result, Some(VALUE), "the read made, no exception raised");
    assert_eq!(seen.borrow().asked, [GUARD + 0x10]);
    assert_eq!(seen.borrow().dispatched, None);
    process.space.detach(cursor);
}

#[test]
fn a_read_of_a_guard_page_elsewhere_raises_the_guard_pages_exception() {
    let seen = Rc::new(RefCell::new(Seen { answer: Some(0x8000_0001), ..Seen::default() }));
    let (process, mut uc, state, cursor) = guarded_cpu(&seen);
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    let result = memory.call_guest_full(FAULTS, &[], None, None);
    assert_eq!(state.borrow().error, None);
    assert_eq!(result, Some(0x77), "its handler resumed past the read");
    assert_eq!(seen.borrow().dispatched, Some(0x8000_0001), "STATUS_GUARD_PAGE_VIOLATION");
    process.space.detach(cursor);
}

#[test]
fn a_read_of_no_guard_page_is_an_access_violation() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (process, mut uc, state, cursor) = guarded_cpu(&seen);
    let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    assert_eq!(memory.call_guest_full(FAULTS, &[], None, None), Some(0x77));
    assert_eq!(seen.borrow().dispatched, Some(crate::eh::STATUS_ACCESS_VIOLATION));
    process.space.detach(cursor);
}
