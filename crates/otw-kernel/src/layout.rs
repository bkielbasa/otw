//! Where things are in a process's address space (shared by the CPU
//! backend and the subsystem). The constants here are a 32-bit process's;
//! a 64-bit one has the sentinel and the thread block at the same places.
//!
//! A 64-bit process, whose modules OTW knows by 32-bit bases:
//!
//! | from | what |
//! |---|---|
//! | `0x0010_0000` | the first thread's stack ([`STACK_BASE`]) |
//! | `0x0040_0000` | the program, unless linked elsewhere without relocations (`link_base`) |
//! | `0x0080_0000` | the heap, to `0x0800_0000` (`memory::HEAP_BASE`) |
//! | `0x1000_0000` | DLLs linked below 4 GiB without a better place, ARM64 DLLs, DLLs of resources only |
//! | `0x2000_0000` | views of sections, the low view of a program linked above 4 GiB, the low windows of reservations above 4 GiB (`memory::SEPARATE_BASE`) |
//! | `0x4000_0000` | allocations and thread stacks (`memory::POOL_BASE`) |
//! | `0x5000_0000` | the larger heap, to `0x6000_0000`; allocations go on behind it |
//! | `0x6FFF_0000` | the sentinel, then the import thunks (`iat::THUNK_BASE`) |
//! | `0x7FFE_0000` | KUSER_SHARED_DATA, then the first thread's TEB and the PEB |
//! | `0x8000_0000` | reservations of 256 MiB and more, and allocations the pool below has no room for |
//! | `0xBE00_0000` | the handles of system DLLs without an image, to `0xC000_0000`: numbers, no memory (`memory::SYSTEM_SPAN32`) |
//! | `0xC000_0000` | x64 DLLs the window above has no room for |
//! | `0xF000_0000` | x64 DLLs linked above 4 GiB, from here up (`dll_base::DLL_WINDOW`, #2739); a runtime's code next to its DLL |
//! | `0xFFF0_0000` | the images of NTDLL, KERNEL32, KERNELBASE, win32u and USER32 |
//! | above 4 GiB | a program linked there without relocations, reservations of 4 GiB and more or asked for there |
//!
//! A DLL in the window is more than 2 GiB from everything below the
//! import thunks, and its address does not fit a signed 32-bit number:
//! what a JIT works out from the distance to its runtime's DLL comes out
//! as on Windows (`dll_base` says why). An address there is a `u32` with
//! its top bit set: never to be compared or widened as an `i32`
//! (`syscall::widen` keeps it as it is).

#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The place of the first thread's stack when it is of the size linkers
/// ask for, 1 MiB (`stack::FirstStack::place`: a smaller one has the top
/// of it, a larger one goes elsewhere, #2587).
pub const STACK_BASE: u32 = 0x0010_0000;

/// The first thread's NT_TIB.StackBase there: the stack's high end, as
/// Windows has it (not the first stack pointer, `FirstStack::top`).
/// 32-bit Firefox takes StackBase minus the stack's allocation base as
/// the stack's size and asserts it is over 1 MiB - 1 (#172).
pub const STACK_END: u32 = STACK_BASE + 0x0010_0000;

/// Synthetic Win95 pages sit above genuine high-based DLLs. OLE32 loads at
/// `0x7ff60000` with a `0x86000` image, ending at `0x7ffe6000`, so the TIB,
/// loader state and GDT must stay above that range.
///
/// Minimal Win95-style thread information block. MSVC CRT startup code reads
/// and writes `FS:[0]` to install its structured exception handler chain.
pub const TIB_BASE: u32 = 0x7FFF_0000;

/// A single `ret` instruction used as the return address for synthetic
/// DllMain calls. Unicorn stops before executing it.
pub const SENTINEL_BASE: u32 = 0x6FFF_0000;

/// Where a 32-bit TEB keeps NT's ClientId: UniqueProcess at 0x20,
/// UniqueThread at 0x24 (`mov eax, fs:[0x24]` is NT's GetCurrentThreadId,
/// and MSVC's runtimes read it inline). Windows 95's thread block has
/// other things there (a debug context, a pointer to the priority), so
/// only NT-flavoured programs get it.
pub const TIB32_CLIENT_ID: usize = 0x20;

/// Where a 32-bit TEB keeps the thread's last error (LastErrorValue):
/// code that has GetLastError and SetLastError inline reads and writes
/// `fs:[0x34]` (#2494). As the ClientId, NT's alone.
pub const TIB32_LAST_ERROR: usize = 0x34;

/// The (offset, value) pairs a 32-bit program's first thread block gets
/// for its ids: the process and thread id when the program is told it
/// runs on NT (`nt`), none for a Windows 95 program.
pub fn tib32_client_id(nt: bool, pid: u32, thread: u32) -> Option<[(usize, u32); 2]> {
    nt.then_some([(TIB32_CLIENT_ID, pid), (TIB32_CLIENT_ID + 4, thread)])
}

/// A new 32-bit thread's information block: a copy of the first thread's
/// (`first`), with its own exception chain (none yet), stack bounds, self
/// pointer and, for NT-flavoured programs, ClientId naming it. Its TLS
/// slots (`TlsSlots`, [`TIB32_TLS_SLOTS`]) start empty, as a new thread's
/// do on Windows: the first thread's values are its own (#444).
pub fn thread_tib32(first: &[u8], top: u32, bottom: u32, tib: u32, client_id: Option<[(usize, u32); 2]>) -> Vec<u8> {
    let mut page = first.to_vec();
    let fields = [(0usize, u32::MAX), (4, top), (8, bottom), (0x18, tib), (TIB32_DEALLOCATION_STACK, bottom)];
    // (Its last error is its own, 0 at first, #2494.)
    let last_error = client_id.map(|_| (TIB32_LAST_ERROR, 0));
    for (offset, value) in fields.into_iter().chain(client_id.into_iter().flatten()).chain(last_error) {
        if let Some(slot) = page.get_mut(offset..offset + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }
    if let Some(slots) = page.get_mut(TIB32_TLS_SLOTS..TIB32_TLS_SLOTS + 64 * 4) {
        slots.fill(0);
    }
    page
}

/// Where a TEB keeps DeallocationStack: the allocation base of the
/// thread's stack, which Windows fills for every thread (`stack2073.c`,
/// #2073; OTW's stacks are mapped whole, from StackLimit). The MSYS2
/// runtime releases the stack it moves its first thread off through it,
/// and a guard page counts as the stack's from there up (`vmem::guard`).
pub const TIB32_DEALLOCATION_STACK: usize = 0xE0C;
pub const TEB64_DEALLOCATION_STACK: u32 = 0x1478;

/// Where a 32-bit TEB keeps its first 64 TLS slots (fs:[0xE10]).
pub const TIB32_TLS_SLOTS: usize = 0xE10;

/// A 64-bit PEB's LoaderLock: the pointer to the loader's critical
/// section.
pub const PEB64_LOADER_LOCK: u64 = 0x110;
/// Where in the PEB's tail OTW keeps that critical section: after the
/// RTL_USER_PROCESS_PARAMETERS at 0x400 (0x440 bytes), before the clock
/// at 0xC00.
pub const PEB64_LOADER_LOCK_SECTION: u64 = 0x900;

/// The (offset in the PEB, value) pairs that give a 64-bit PEB at `peb`
/// its LoaderLock: an RTL_CRITICAL_SECTION nobody holds (LockCount -1,
/// RecursionCount 0, no OwningThread at +0x10). OTW's loader takes no lock
/// a program can see; code that asks whether its thread holds the loader
/// lock (Audacity 4's, as it starts, reads the section's OwningThread)
/// found a NULL pointer (#1851).
pub fn peb64_loader_lock(peb: u64) -> [(u64, u64); 2] {
    [(PEB64_LOADER_LOCK, peb + PEB64_LOADER_LOCK_SECTION), (PEB64_LOADER_LOCK_SECTION + 8, u64::from(u32::MAX))]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(page: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(page[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn the_first_threads_stack_base_is_its_stacks_high_end() {
        // 32-bit xul.dll: StackBase - AllocationBase(esp) > 0xFFFFF (#172).
        let stack = crate::stack::FirstStack::place(Default::default(), false, false, &[]).unwrap();
        assert_eq!((stack.low, stack.end), (STACK_BASE, STACK_END));
        assert!(STACK_END - STACK_BASE > 0xF_FFFF);
        assert!(stack.top() < STACK_END, "the first ESP is inside the stack");
    }

    #[test]
    fn an_nt_programs_new_thread_block_names_its_process_and_itself() {
        // Issue #112: 32-bit thread blocks had nothing at fs:[0x20] and
        // fs:[0x24], so code reading its ids inline got 0; and a new thread
        // copied the first thread's block, ids included.
        let mut first = vec![0u8; 0x1000];
        first[0x2C..0x30].copy_from_slice(&0x1234u32.to_le_bytes()); // TLS slots
        first[0x30..0x34].copy_from_slice(&0x7FFF_0800u32.to_le_bytes()); // PEB
        first[0x34..0x38].copy_from_slice(&997u32.to_le_bytes()); // LastErrorValue
        for (offset, value) in tib32_client_id(true, 0x1008, 0x100C).unwrap() {
            first[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!((word(&first, 0x20), word(&first, 0x24)), (0x1008, 0x100C));
        let page = thread_tib32(&first, 0x2001_0000, 0x2000_0000, 0x1000_0000, tib32_client_id(true, 0x1008, 0x1010));
        assert_eq!(word(&page, 0), u32::MAX, "no exception handler yet");
        assert_eq!((word(&page, 4), word(&page, 8)), (0x2001_0000, 0x2000_0000));
        // DeallocationStack: the stack's allocation base, as Windows
        // fills it for every thread (#2073).
        assert_eq!(word(&page, TIB32_DEALLOCATION_STACK), 0x2000_0000);
        assert_eq!(word(&page, 0x18), 0x1000_0000, "its own self pointer");
        assert_eq!((word(&page, 0x20), word(&page, 0x24)), (0x1008, 0x1010), "its process, and its own id");
        assert_eq!((word(&page, 0x2C), word(&page, 0x30)), (0x1234, 0x7FFF_0800), "the rest copied");
        assert_eq!(word(&page, 0x34), 0, "not the first thread's last error (#2494)");
    }

    #[test]
    fn a_new_threads_tls_slots_start_empty() {
        // The first thread's TLS values are in its TEB (#444: clr.dll
        // reads its Thread object at fs:[0xE10 + 4 * index]); a new
        // thread's block is a copy of the first's, but not those.
        let mut first = vec![0u8; 0x1000];
        first[TIB32_TLS_SLOTS + 8 * 4..TIB32_TLS_SLOTS + 9 * 4].copy_from_slice(&0x0080_B9F0u32.to_le_bytes());
        first[TIB32_TLS_SLOTS + 64 * 4..TIB32_TLS_SLOTS + 65 * 4].copy_from_slice(&7u32.to_le_bytes());
        let page = thread_tib32(&first, 0x2001_0000, 0x2000_0000, 0x1000_0000, None);
        assert_eq!(word(&page, TIB32_TLS_SLOTS + 8 * 4), 0);
        assert!(page[TIB32_TLS_SLOTS..TIB32_TLS_SLOTS + 64 * 4].iter().all(|&b| b == 0));
        assert_eq!(word(&page, TIB32_TLS_SLOTS + 64 * 4), 7, "past the slots: copied");
    }

    #[test]
    fn a_64_bit_pebs_loader_lock_is_a_critical_section_nobody_holds() {
        let peb = 0x7FFF_2000u64;
        let mut block = vec![0u8; 0x1000];
        for (offset, value) in peb64_loader_lock(peb) {
            block[offset as usize..offset as usize + 8].copy_from_slice(&value.to_le_bytes());
        }
        let qword = |at: u64| u64::from_le_bytes(block[at as usize..at as usize + 8].try_into().unwrap());
        let section = qword(0x110) - peb;
        assert_eq!(section, PEB64_LOADER_LOCK_SECTION);
        assert!(section >= 0x400 + 0x440 && section + 0x28 <= 0xC00, "between the process parameters and the clock");
        assert_eq!(qword(section), 0, "no DebugInfo");
        assert_eq!(word(&block, section as usize + 8) as i32, -1, "LockCount: not held");
        assert_eq!(word(&block, section as usize + 0xC), 0, "RecursionCount");
        assert_eq!(qword(section + 0x10), 0, "no OwningThread");
    }

    #[test]
    fn a_windows_95_programs_thread_block_keeps_its_own_fields() {
        assert_eq!(tib32_client_id(false, 0x1008, 0x100C), None);
        let mut first = vec![0u8; 0x1000];
        first[0x20..0x28].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let page = thread_tib32(&first, 0x2001_0000, 0x2000_0000, 0x1000_0000, None);
        assert_eq!(&page[0x20..0x28], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }
}
