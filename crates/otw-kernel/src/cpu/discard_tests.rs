//! Memory a program decommits goes back to the host (`discard_at`, #2208),
//! and so does the code the CPU knew there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{GuestMemory, SharedMemory};

const AT: u64 = 0x40_0000;
/// The same memory at another address: what is written here the CPU does
/// not notice at `AT` by itself.
const OTHER: u64 = 0x80_0000;

/// `mov eax, value; jmp` to the next page.
fn mov_eax(value: u8) -> [u8; 10] {
    [0xB8, value, 0, 0, 0, 0xE9, 0xF6, 0x0F, 0, 0]
}

fn run_eax(uc: &mut Unicorn<'static, ()>) -> u64 {
    uc.emu_start(AT, AT + 0x1000, 0, 0).unwrap();
    uc.reg_read(Reg::RAX).unwrap()
}

#[test]
fn code_in_discarded_memory_is_gone_from_the_cpu_too() {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(true).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let mut cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let memory = SharedMemory::new(0x2000).unwrap();
    for at in [AT, OTHER] {
        assert!(process.space.map_memory(&mut uc, &mut cursor, at, 0x2000, memory.clone(), 0));
    }
    uc.mem_write(AT, &mov_eax(1)).unwrap();
    assert_eq!(run_eax(&mut uc), 1);
    {
        let mut guest = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        assert!(guest.discard_at(AT, 0x1000));
        assert_eq!(guest.read_bytes_at(AT, 10).unwrap(), [0; 10]);
        assert!(!guest.discard_at(AT, 0x3000), "past what is mapped: nothing done");
    }
    uc.mem_write(OTHER, &mov_eax(2)).unwrap();
    assert_eq!(run_eax(&mut uc), 2, "the code written there since, not what ran before");
    process.space.detach(cursor);
}
