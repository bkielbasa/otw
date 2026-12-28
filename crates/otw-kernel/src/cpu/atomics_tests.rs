//! Tests of locked instructions on memory two processes share.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// #2418: two processes, each an engine on a host thread of its own (as
/// the runner starts a program's child), with one section mapped in
/// both. Each adds to a word of it by compare-and-swap, as a lock-free
/// allocator in shared memory does, and to another by `lock inc`. No
/// `OTW_PARALLEL_THREADS`: their threads take turns, the processes do
/// not. Translated as a load and a store, both processes' swaps
/// succeeded on the same value and additions were lost.
#[test]
fn two_processes_lose_no_locked_update_of_a_section_they_share() {
    const CODE: u64 = 0x1000;
    const VIEWS: [u64; 2] = [0x20000, 0x7_0000_0000];
    const ROUNDS: u32 = 300_000;
    host_atomics();
    let section = crate::memory::SharedMemory::new(0x1000).unwrap();
    // mov ecx, ROUNDS
    // again: mov eax, [rdi]; lea edx, [rax+1]; lock cmpxchg [rdi], edx; jne again
    //        lock inc dword [rdi+8]; dec ecx; jnz again
    let mut code = vec![0xB9];
    code.extend_from_slice(&ROUNDS.to_le_bytes());
    code.extend_from_slice(&[0x8B, 0x07, 0x8D, 0x50, 0x01, 0xF0, 0x0F, 0xB1, 0x17, 0x75, 0xF5]);
    code.extend_from_slice(&[0xF0, 0xFF, 0x47, 0x08, 0xFF, 0xC9, 0x75, 0xED]);
    let end = CODE + code.len() as u64;
    let together = Arc::new(std::sync::Barrier::new(2));
    let processes: Vec<_> = VIEWS
        .into_iter()
        .map(|view| {
            let (section, together, code) = (section.clone(), together.clone(), code.clone());
            std::thread::spawn(move || {
                let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
                uc.mem_map(CODE, 0x1000, unicorn_engine::Prot::ALL).unwrap();
                uc.mem_write(CODE, &code).unwrap();
                // SAFETY: a page of the section, which outlives the engine.
                unsafe { uc.mem_map_ptr(view, 0x1000, unicorn_engine::Prot::ALL, section.pointer(0) as *mut std::ffi::c_void) }.unwrap();
                uc.reg_write(Reg::RDI, view).unwrap();
                together.wait();
                let ran = uc.emu_start(CODE, end, 60 * SECOND_SCALE, 0);
                (ran, uc.reg_read(Reg::RIP).unwrap())
            })
        })
        .collect();
    for process in processes {
        let (ran, rip) = process.join().unwrap();
        ran.unwrap();
        assert_eq!(rip, end, "a process stopped short");
    }
    let word = |at: usize| {
        // SAFETY: within the section's page; both engines are gone.
        unsafe { core::ptr::read_volatile(section.pointer(at) as *const u32) }
    };
    assert_eq!(word(0), 2 * ROUNDS, "`lock cmpxchg` on shared memory lost additions");
    assert_eq!(word(8), 2 * ROUNDS, "`lock inc` on shared memory lost additions");
}

/// What the runner does before a process's first engine: the flag
/// Unicorn translates locked instructions by is set, and stays set.
#[test]
fn the_runner_asks_for_host_atomics_before_its_first_engine() {
    unsafe extern "C" {
        static otw_parallel_cpus: i32;
    }
    host_atomics();
    // SAFETY: an int stored whole.
    assert_eq!(unsafe { core::ptr::read_volatile(&raw const otw_parallel_cpus) }, 1);
}
