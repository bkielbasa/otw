//! `_lock_locales` and `_unlock_locales` (#2981) keep out whom Windows'
//! keep out (`loclock2981.c`, Windows Server 2025 and 2022), wherever the
//! lock is: the PEB's tail in a 64-bit program, where its own code takes
//! it, or a block of the runtime's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::native::{CS_OWNER, CS_RECURSION};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory, GuestMemoryAt};

use super::locale_lock::PEB_SECTION;

const UCRT: &str = "api-ms-win-crt-locale-l1-1-0.dll";
const PEB: u32 = 0x7000_0000;

/// The program's memory as its running thread has it: one that waits
/// comes off the CPU (`off`), its call made again later.
struct Running {
    m: Sparse,
    thread: u32,
    off: bool,
}

impl GuestMemory for Running {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        self.off = true;
        true
    }
}

struct Program {
    ctx: ApiContext,
    memory: Running,
}

impl Program {
    /// A 32-bit program, a 64-bit one, or one with a PEB.
    fn new(ptr_size: u32, peb: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut memory = Running { m: Sparse::new(ptr_size), thread: 1, off: false };
        if peb {
            let teb = memory.current_tib();
            memory.write_u64(teb + 0x60, u64::from(PEB)).unwrap();
        }
        memory.write_bytes(0x1000, b"C\0\0\0").unwrap();
        memory.write_bytes(0x1100, b"1.5\0").unwrap();
        Self { ctx, memory }
    }

    /// `thread`'s call: None when it waits (it is to be made again).
    fn call(&mut self, thread: u32, name: &str, args: &[u64]) -> Option<u64> {
        self.ctx.shared.borrow_mut().sync.waits.remove(&thread);
        (self.memory.thread, self.memory.off) = (thread, false);
        // (A 32-bit caller's stack slots after the arguments.)
        let x64 = self.memory.ptr_size() == 8;
        let slots = args.iter().copied().chain([0; 24]).take(args.len().max(24)).collect();
        let args = if x64 { Args::new(args.to_vec(), true) } else { Args::new(slots, false) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, UCRT, &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        (!self.memory.off).then(|| outcome.wide.unwrap_or(u64::from(outcome.value)))
    }

    fn goes_on(&mut self, thread: u32, name: &str, args: &[u64]) -> bool {
        self.call(thread, name, args).is_some()
    }
}

const PROGRAMS: [(u32, bool); 3] = [(4, false), (8, false), (8, true)];

#[test]
fn the_lock_counts_and_keeps_other_threads_out() {
    for (ptr_size, peb) in PROGRAMS {
        let mut p = Program::new(ptr_size, peb);
        assert!(p.goes_on(1, "_lock_locales", &[]));
        assert!(!p.goes_on(2, "_lock_locales", &[]));
        assert!(p.goes_on(1, "_lock_locales", &[]));
        assert!(p.goes_on(1, "_unlock_locales", &[]));
        assert!(!p.goes_on(2, "_lock_locales", &[]), "in twice, out once");
        assert!(p.goes_on(1, "_unlock_locales", &[]));
        assert!(p.goes_on(2, "_lock_locales", &[]));
        // Another thread's is not given back.
        assert!(p.goes_on(1, "_unlock_locales", &[]));
        assert!(!p.goes_on(1, "_lock_locales", &[]));
        assert!(p.goes_on(2, "_unlock_locales", &[]));
        assert!(p.goes_on(1, "_lock_locales", &[]));
    }
}

#[test]
fn setlocale_waits_for_it_and_what_only_reads_the_locale_does_not() {
    for (ptr_size, peb) in PROGRAMS {
        let mut p = Program::new(ptr_size, peb);
        assert!(p.goes_on(1, "_lock_locales", &[]));
        let waiting: [(&str, &[u64]); 4] = [("setlocale", &[0, 0]), ("setlocale", &[0, 0x1000]), ("_wsetlocale", &[0, 0x1000]), ("_get_current_locale", &[])];
        for (name, args) in waiting {
            assert!(!p.goes_on(2, name, args), "{name}");
            assert!(p.goes_on(1, name, args), "{name}: its own");
        }
        let others: [(&str, &[u64]); 7] = [
            ("_create_locale", &[0, 0x1000]),
            ("localeconv", &[]),
            ("strtod", &[0x1100, 0]),
            ("tolower", &[0x41]),
            ("isspace", &[0x20]),
            ("malloc", &[16]),
            ("_configthreadlocale", &[0]),
        ];
        for (name, args) in others {
            assert!(p.goes_on(2, name, args), "{name}");
        }
        assert!(p.goes_on(1, "_unlock_locales", &[]));
        for (name, args) in waiting {
            assert!(p.goes_on(2, name, args), "{name}");
        }
        // They gave it back.
        assert!(p.goes_on(1, "_lock_locales", &[]));
    }
}

#[test]
fn a_64_bit_programs_lock_is_where_its_own_code_takes_it() {
    let mut p = Program::new(8, true);
    let section = u64::from(PEB + PEB_SECTION);
    let mut held = |p: &mut Program| [CS_OWNER, CS_RECURSION].map(|field| p.memory.read_u32_at(section + u64::from(field)));
    assert!(p.goes_on(3, "_lock_locales", &[]));
    assert_eq!(held(&mut p), [Some(3), Some(1)]);
    assert!(p.goes_on(3, "_unlock_locales", &[]));
    assert_eq!(held(&mut p), [Some(0), Some(0)]);
    // Taken there by the program's code: waited for here.
    p.memory.write_u32_at(section + u64::from(CS_RECURSION), 1).unwrap();
    p.memory.write_u32_at(section + u64::from(CS_OWNER), 5).unwrap();
    assert!(!p.goes_on(3, "setlocale", &[0, 0]));
    // Given back there, the waiting thread woken here.
    p.memory.write_u32_at(section + u64::from(CS_RECURSION), 0).unwrap();
    p.memory.write_u32_at(section + u64::from(CS_OWNER), 0).unwrap();
    assert!(p.goes_on(5, "_unlock_locales", &[]));
    assert!(p.goes_on(3, "setlocale", &[0, 0]));
}
