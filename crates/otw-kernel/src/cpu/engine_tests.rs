//! Tests of the engine itself: DEP, CPUID, faults, stores and rewritten code.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn dep_stops_a_block_for_its_own_page_or_the_next() {
    assert_eq!(denied_target(0x8013_f490, 0x8013_f000), Some(0x8013_f490));
    // A block that starts 0x76 bytes before its page's end and runs
    // into the next page (Firefox's JIT code).
    assert_eq!(denied_target(0x8013_ff8a, 0x8014_0000), Some(0x8014_0000));
    assert_eq!(denied_target(0x8013_f010, 0x8014_0000), Some(0x8014_0000));
    // Another page: a probe, not the block's.
    assert_eq!(denied_target(0x8013_f010, 0x8013_e000), None);
    assert_eq!(denied_target(0x8013_f010, 0x8015_0000), None);
}

/// How many guest stores took Unicorn's slow path for a page not
/// marked dirty in the TLB (`notdirty_write`, OTW's counter).
fn slow_writes(uc: &Unicorn<'_, ()>) -> u64 {
    unsafe extern "C" {
        fn otw_slow_writes(uc: *mut std::ffi::c_void) -> u64;
    }
    // SAFETY: the handle is a live engine.
    unsafe { otw_slow_writes(uc.get_handle() as *mut std::ffi::c_void) }
}

#[test]
fn a_32_bit_program_sees_cmov_sse2_and_sse42_in_cpuid() {
    // xul.dll (32-bit Firefox) asserts CPUID.1:EDX has CMOV before it
    // does anything else (#172), and needs SSE2. SSE4.2 was hidden while
    // the emulator's string compares were wrong (#2698).
    let mut uc = engine32(false);
    // mov eax, 1; xor ecx, ecx; cpuid
    uc.mem_write(0x1000, &[0xB8, 1, 0, 0, 0, 0x31, 0xC9, 0x0F, 0xA2]).unwrap();
    uc.emu_start(0x1000, 0x1009, 0, 0).unwrap();
    let (ecx, edx) = (uc.reg_read(Reg::ECX).unwrap() as u32, uc.reg_read(Reg::EDX).unwrap() as u32);
    assert_ne!(edx & (1 << 15), 0, "CMOV: edx {edx:#x}");
    assert_ne!(edx & (1 << 26), 0, "SSE2: edx {edx:#x}");
    assert_ne!(ecx & (1 << 20), 0, "SSE4.2: ecx {ecx:#x}");
}

/// A 32-bit engine set up as OTW runs a program: memory mapped for
/// every use (DEP off), the fault hook over the whole address space;
/// `dep`: DEP's TLB fill hook too. Code at 0x1000 and 0x2000, data at
/// 0x10000, the stack below 0x30000.
pub(super) fn engine32(dep: bool) -> Unicorn<'static, ()> {
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x10000, 0x10000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x2F000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.reg_write(Reg::ESP, 0x30000).unwrap();
    uc.add_mem_hook(
        HookType::MEM_READ_UNMAPPED
            | HookType::MEM_WRITE_UNMAPPED
            | HookType::MEM_FETCH_UNMAPPED
            | HookType::MEM_READ_PROT
            | HookType::MEM_WRITE_PROT
            | HookType::MEM_FETCH_PROT,
        0,
        u64::MAX,
        |_, _, _, _, _| false,
    )
    .unwrap();
    if dep {
        uc.ctl_set_tlb_type(unicorn_engine::TlbType::VIRTUAL).unwrap();
        uc.add_tlb_hook(0, u64::MAX, |_, address, _| Some(unicorn_engine::TlbEntry { paddr: address, perms: unicorn_engine::Prot::ALL }))
            .unwrap();
    }
    uc
}

/// #565: a fault in 64-bit code above 4 GiB (SpiderMonkey's JIT code,
/// an image based high) is raised at its full address: the record's
/// ExceptionAddress, the context's Rip and the return address. They
/// were RIP's low 32 bits, an alias of the code or nothing.
#[test]
fn a_64_bit_fault_above_4_gib_is_raised_at_its_full_address() {
    let fault = Fault { code: crate::eh::STATUS_ACCESS_VIOLATION, pc: 0x348_c1de_16c1, address: 0x348_c1de_16c1, params: [0, 0xb4c_0000_02bf], param_count: 2 };
    let mut full = memory::FullRegisters::default();
    full.gpr[4] = 0x7_0000_1000;
    let frame = fault_frame64(&fault, full);
    assert!(frame.base < 0x7_0000_1000 && frame.base > 0x6_ffff_0000, "below the faulting frame, not cut to 32 bits: {:#x}", frame.base);
    let find = |at: u64| frame.writes.iter().find(|(where_, _)| *where_ == at).map(|(_, bytes)| bytes.clone()).unwrap();
    let record = find(frame.record);
    let word = |bytes: &[u8], at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    assert_eq!(u32::from_le_bytes(record[0..4].try_into().unwrap()), 0xC000_0005);
    assert_eq!(word(&record, 0x10), 0x348_c1de_16c1, "ExceptionAddress");
    assert_eq!(u32::from_le_bytes(record[0x18..0x1C].try_into().unwrap()), 2);
    assert_eq!(word(&record, 0x20), 0);
    assert_eq!(word(&record, 0x28), 0xb4c_0000_02bf, "ExceptionInformation[1]");
    assert_eq!(crate::context64::decode(&find(frame.context)).rip, 0x348_c1de_16c1, "CONTEXT.Rip");
    assert_eq!(crate::context64::decode(&find(frame.context)).gpr[4], 0x7_0000_1000, "CONTEXT.Rsp");
    assert_eq!(find(frame.base), 0x348_c1de_16c1u64.to_le_bytes(), "the return address");
}

/// #565: the hooks see where a fault is from RIP, all 64 bits of it,
/// for an access violation and a divide error in code above 4 GiB.
#[test]
fn a_fault_in_code_above_4_gib_is_seen_at_its_full_address() {
    let code_at = 0x348_c1de_1000u64;
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.mem_map(code_at, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    // mov rax, [rbx]  (RBX unmapped); then xor edx, edx; div rcx (RCX 0).
    let code = [0x48, 0x8B, 0x03, 0x31, 0xD2, 0x48, 0xF7, 0xF1];
    uc.mem_write(code_at, &code).unwrap();
    uc.reg_write(Reg::RBX, 0xb4c_0000_02bf).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    uc.add_mem_hook(HookType::MEM_READ_UNMAPPED, 0, u64::MAX, move |uc, _, _, _, _| {
        noted.borrow_mut().push(fault_pc(uc));
        false
    })
    .unwrap();
    assert!(uc.emu_start(code_at, code_at + code.len() as u64, 0, 0).is_err());
    let noted = seen.clone();
    uc.add_intr_hook(move |uc, _| {
        noted.borrow_mut().push(fault_pc(uc));
        let _ = uc.emu_stop();
    })
    .unwrap();
    uc.reg_write(Reg::RCX, 0).unwrap();
    let _ = uc.emu_start(code_at + 3, code_at + code.len() as u64, 0, 0);
    assert_eq!(*seen.borrow(), [code_at, code_at + 5]);
}

/// #284: each divide error reaches the interrupt hook as interrupt 0.
/// Unicorn's hook stood in for QEMU's delivery of the exception without
/// resetting what that resets (`old_exception`), so a program whose
/// handler mended one division by zero had its next one come as a
/// double fault (8) and the one after as a triple fault, the CPU halted.
#[test]
fn every_divide_error_is_interrupt_0() {
    let mut uc = engine32(false);
    // Three times: xor edx, edx; div ecx (ECX 0: a fault); xor ecx, ecx.
    let code = [0x31, 0xD2, 0xF7, 0xF1, 0x31, 0xC9].repeat(3);
    uc.mem_write(0x1000, &code).unwrap();
    uc.reg_write(Reg::EAX, 42).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    uc.add_intr_hook(move |uc, intno| {
        noted.borrow_mut().push(intno);
        // The handler mends the divisor; the division runs again.
        let _ = uc.reg_write(Reg::ECX, 1);
    })
    .unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    assert_eq!(*seen.borrow(), [0, 0, 0]);
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 42);
}

/// #147: a program's stores to a page that holds no code take the fast
/// path after the first. Unicorn kept every such store on its slow path
/// (a helper call, a region lookup, a page lock) once any memory hook
/// was installed, and for every page code may run in: OTW has a fault
/// hook over the whole address space and, DEP off, maps memory for
/// every use. 7-Zip's LZMA decoder in Firefox's installer crawled so.
/// #1562: the trap flag a resume sets (NtContinue, a handler's continue)
/// makes Unicorn stop after one instruction with interrupt 1, EIP after
/// it, raised as EXCEPTION_SINGLE_STEP; the delivery clears the flag, so
/// the code after runs on as the handler left it (`rtl1445.c` round 3,
/// r3_step_ntc: steps after +1 and +6).
#[test]
fn the_trap_flag_stops_after_one_instruction_with_interrupt_1() {
    let mut uc = engine32(false);
    // nop; mov eax, 1; add eax, eax; nop
    let code = [0x90, 0xB8, 1, 0, 0, 0, 0x01, 0xC0, 0x90];
    uc.mem_write(0x1000, &code).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = seen.clone();
    uc.add_intr_hook(move |uc, intno| {
        noted.borrow_mut().push((intno, fault_pc(uc)));
        // The handler keeps the flag for the first step only.
        if noted.borrow().len() > 1 {
            let eflags = uc.reg_read(Reg::EFLAGS).unwrap();
            uc.reg_write(Reg::EFLAGS, eflags & !u64::from(memory::EFLAGS_TF)).unwrap();
        }
    })
    .unwrap();
    let eflags = uc.reg_read(Reg::EFLAGS).unwrap();
    uc.reg_write(Reg::EFLAGS, eflags | u64::from(memory::EFLAGS_TF)).unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    assert_eq!(*seen.borrow(), [(1, 0x1001), (1, 0x1006)]);
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 2);
}

#[test]
fn stores_to_a_page_without_code_take_the_fast_path() {
    for dep in [false, true] {
        let mut uc = engine32(dep);
        // mov ecx, 100000; again: mov [0x10000], ecx; loop again
        let code = [0xB9, 0xA0, 0x86, 0x01, 0x00, 0x89, 0x0D, 0x00, 0x00, 0x01, 0x00, 0xE2, 0xF8];
        uc.mem_write(0x1000, &code).unwrap();
        uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
        let mut stored = [0u8; 4];
        uc.mem_read(0x10000, &mut stored).unwrap();
        assert_eq!(u32::from_le_bytes(stored), 1);
        let slow = slow_writes(&uc);
        assert!(slow <= 2, "{slow} of 100000 stores took the slow path (DEP's TLB hook: {dep})");
    }
}

/// Code written on a page, run, and written again runs as last
/// written: a page that holds translated code keeps its stores on the
/// slow path, also after stores made it dirty before the code there
/// was translated, and after stores to data beside the code
/// (self-modifying code, unpackers).
#[test]
fn code_rewritten_after_it_ran_runs_as_rewritten() {
    for dep in [false, true] {
        let mut uc = engine32(dep);
        // 0x1000: mov eax, 0; ret
        uc.mem_write(0x1000, &[0xB8, 0, 0, 0, 0, 0xC3]).unwrap();
        // 0x2000: mov byte [0x1001], cl; call 0x1000; mov ebx, eax;
        //         mov [0x1800], eax (data beside the code: the page
        //         still holds it and must not become dirty);
        //         mov byte [0x1001], 7; call 0x1000
        let mut code = vec![0x88, 0x0D, 0x01, 0x10, 0x00, 0x00];
        code.push(0xE8);
        code.extend((0x1000i32 - 0x200B).to_le_bytes());
        code.extend([0x89, 0xC3]);
        code.extend([0xA3, 0x00, 0x18, 0x00, 0x00]);
        code.extend([0xC6, 0x05, 0x01, 0x10, 0x00, 0x00, 0x07]);
        code.push(0xE8);
        code.extend((0x1000i32 - 0x201E).to_le_bytes());
        uc.mem_write(0x2000, &code).unwrap();
        uc.reg_write(Reg::ECX, 5).unwrap();
        uc.emu_start(0x2000, 0x2000 + code.len() as u64, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 5, "DEP's TLB hook: {dep}");
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "DEP's TLB hook: {dep}");
        // Again with another first value: the code there was
        // translated and rewritten before.
        uc.reg_write(Reg::ECX, 9).unwrap();
        uc.reg_write(Reg::ESP, 0x30000).unwrap();
        uc.emu_start(0x2000, 0x2000 + code.len() as u64, 0, 0).unwrap();
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 9, "DEP's TLB hook: {dep}");
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "DEP's TLB hook: {dep}");
    }
}

/// A fault hook that handles an access (maps the memory, as OTW's does
/// for memory another thread mapped) and asks to stop: emulation stops
/// at that instruction, the code after it does not run. Unicorn checked
/// after every access; since #147 the access's slow path, where the
/// hooks run, checks.
#[test]
fn a_hook_stopping_on_an_access_stops_there() {
    let mut uc = engine32(false);
    uc.add_mem_hook(HookType::MEM_READ_UNMAPPED, 0x50000, 0x50FFF, |uc, _, _, _, _| {
        uc.mem_map(0x50000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
        uc.emu_stop().unwrap();
        true
    })
    .unwrap();
    // mov eax, [0x50000]; mov ebx, 1; mov ecx, 2
    let code = [0xA1, 0x00, 0x00, 0x05, 0x00, 0xBB, 0x01, 0x00, 0x00, 0x00, 0xB9, 0x02, 0x00, 0x00, 0x00];
    uc.mem_write(0x1000, &code).unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0);
    assert_eq!(uc.reg_read(Reg::ECX).unwrap(), 0);
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000);
}

/// #455: a stop asked for before an instruction's store, seen on the
/// store's slow path, leaves before the store, as a fault there would:
/// the instruction then runs once. Unicorn stored and only then left,
/// with the PC put back to the instruction, which ran again: an
/// `add [m], r` added twice. 32-bit Firefox's Snappy compressor added
/// its input's base to a match candidate twice and read 0x95bf0763.
///
/// The stop comes from a hook on `out` (I/O hooks do not look for
/// exits after them); the `add` after it loads on the fast path and
/// stores on the slow one (its data shares a page with translated
/// code). As OTW does, the CPU is started again where it stopped until
/// it reaches the end.
#[test]
fn a_stop_seen_at_a_store_leaves_before_it_and_the_instruction_runs_once() {
    let mut uc = engine32(false);
    uc.add_insn_out_hook(|uc, _, _, _| {
        uc.emu_stop().unwrap();
    })
    .unwrap();
    let code = [
        0xE6, 0x80, // out 0x80, al
        0x83, 0x05, 0x00, 0x18, 0x00, 0x00, 0x05, // add dword [0x1800], 5
        0xBE, 0x01, 0x00, 0x00, 0x00, // mov esi, 1
    ];
    uc.mem_write(0x1000, &code).unwrap();
    let end = 0x1000 + code.len() as u64;
    let mut starts = 0;
    let mut pc = 0x1000;
    while pc != end && starts < 10 {
        uc.emu_start(pc, end, 0, 0).unwrap();
        pc = uc.reg_read(Reg::EIP).unwrap();
        starts += 1;
    }
    assert_eq!(pc, end);
    assert!(starts > 1, "the hook's stop stopped the CPU");
    let mut word = [0u8; 4];
    uc.mem_read(0x1800, &mut word).unwrap();
    assert_eq!(u32::from_le_bytes(word), 5, "the add ran once");
    assert_eq!(uc.reg_read(Reg::ESI).unwrap(), 1);
}

/// #455: a store to memory nobody maps (the fault hook says no) stops
/// at the store, as a fault: nothing after it runs, the PC is the
/// store's. Unicorn refuses such a store by asking for an exit and
/// returning without storing; once stores looked for exits only before
/// they stored, the rest of the block ran on, and a SEH filter that
/// repaired the faulting write (eh_vm's check 256) saw the fault come
/// back unrepaired.
#[test]
fn a_store_to_unmapped_memory_stops_at_the_store() {
    let mut uc = engine32(false);
    let code = [
        0xC7, 0x05, 0x00, 0x00, 0x05, 0x00, 0x05, 0x00, 0x00, 0x00, // mov dword [0x50000], 5
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx, 1
        0x83, 0x05, 0x00, 0x00, 0x01, 0x00, 0x01, // add dword [0x10000], 1
    ];
    uc.mem_write(0x1000, &code).unwrap();
    let result = uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0);
    assert_eq!(result, Err(unicorn_engine::uc_error::WRITE_UNMAPPED));
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000);
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0);
    let mut word = [0u8; 4];
    uc.mem_read(0x10000, &mut word).unwrap();
    assert_eq!(u32::from_le_bytes(word), 0);
}

/// #456: with an access hook installed (`OTW_WATCH`), Unicorn looks
/// for an exit after every guest load and store in the translated
/// code too. After a store, leaving put the PC back to the start of the
/// instruction, which ran again: here a write hook's own stop, in OTW
/// another thread's stop for an unmap, made `add [m], 5` add 10. The
/// look is now before a store, so the stop is seen at the next access
/// (the load after the add), before that instruction takes effect.
#[test]
fn with_a_write_hook_a_stop_at_a_store_runs_the_instruction_once() {
    let mut uc = engine32(false);
    let writes = Rc::new(std::cell::Cell::new(0));
    let seen = writes.clone();
    uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
        seen.set(seen.get() + 1);
        if seen.get() == 1 {
            uc.emu_stop().unwrap();
        }
        true
    })
    .unwrap();
    let code = [
        0x83, 0x05, 0x00, 0x00, 0x01, 0x00, 0x05, // add dword [0x10000], 5
        0x8B, 0x0D, 0x04, 0x00, 0x01, 0x00, // mov ecx, [0x10004]
        0xBE, 0x01, 0x00, 0x00, 0x00, // mov esi, 1
    ];
    uc.mem_write(0x1000, &code).unwrap();
    let end = 0x1000 + code.len() as u64;
    uc.emu_start(0x1000, end, 0, 0).unwrap();
    let mut word = [0u8; 4];
    uc.mem_read(0x10000, &mut word).unwrap();
    assert_eq!(u32::from_le_bytes(word), 5);
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1007, "stopped at the next access, after the add");
    uc.emu_start(0x1007, end, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), end);
    uc.mem_read(0x10000, &mut word).unwrap();
    assert_eq!(u32::from_le_bytes(word), 5, "the add ran once");
    assert_eq!(writes.get(), 1);
    assert_eq!(uc.reg_read(Reg::ESI).unwrap(), 1);
}

/// Data next to code on one page (as in a packed program's single
/// section): the loop storing there sees its stores.
#[test]
fn a_loop_storing_into_its_own_page_sees_its_stores() {
    let mut uc = engine32(false);
    // mov ecx, 1000; again: mov [0x1800], ecx; loop again;
    // mov eax, [0x1800]
    let code = [0xB9, 0xE8, 0x03, 0x00, 0x00, 0x89, 0x0D, 0x00, 0x18, 0x00, 0x00, 0xE2, 0xF8, 0xA1, 0x00, 0x18, 0x00, 0x00];
    uc.mem_write(0x1000, &code).unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 1);
}

/// #1106: what the execute breakpoints' hooks (`hwbreak`) rely on. A
/// code hook added at an address whose code already ran is called there
/// once its translation is dropped; RF set in EFlags reads set there.
/// The engine does not clear RF after an instruction as a CPU does: the
/// hook clears it as it lets the instruction through.
#[test]
fn a_hook_added_after_the_code_ran_is_called_and_rf_lasts_one_instruction() {
    let mut uc = engine32(false);
    // nop; nop; nop
    uc.mem_write(0x1000, &[0x90, 0x90, 0x90]).unwrap();
    uc.emu_start(0x1000, 0x1003, 0, 0).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    for address in [0x1000, 0x1001] {
        let noted = seen.clone();
        uc.add_code_hook(address, address, move |uc, at, _| {
            let eflags = uc.reg_read(Reg::EFLAGS).unwrap();
            let rf = eflags & crate::debugregs::EFLAGS_RF != 0;
            noted.borrow_mut().push((at, rf));
            uc.reg_write(Reg::EFLAGS, eflags & !crate::debugregs::EFLAGS_RF).unwrap();
        })
        .unwrap();
        uc.ctl_remove_cache(address, address + 1).unwrap();
    }
    let eflags = uc.reg_read(Reg::EFLAGS).unwrap();
    uc.reg_write(Reg::EFLAGS, eflags | crate::debugregs::EFLAGS_RF).unwrap();
    uc.emu_start(0x1000, 0x1003, 0, 0).unwrap();
    assert_eq!(*seen.borrow(), [(0x1000, true), (0x1001, false)]);
    assert_eq!(super::hwbreak::context_flags(true), 0x10_005F);
    assert_eq!(super::hwbreak::context_flags(false), 0x1_007F);
}

/// #1106: a thread's x87 state read from the engine and written back
/// whole (GetThreadContext, SetThreadContext): `fninit; fld1; fldpi;
/// fldz` read as an FXSAVE image's first bytes (FCW 0x37F, FSW 0x2800,
/// abridged tags 0xE0, ST0 0.0, ST1 pi, ST2 1.0), and an image written
/// reads back so, its TOP placing ST0-ST7.
#[test]
fn the_x87_state_reads_as_an_fxsave_image_and_writes_back_whole() {
    let mut uc = engine32(false);
    // fninit; fld1; fldpi; fldz
    let code = [0xDB, 0xE3, 0xD9, 0xE8, 0xD9, 0xEB, 0xD9, 0xEE];
    uc.mem_write(0x1000, &code).unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    let image = super::registers::read_x87(&uc);
    assert_eq!((u16::from_le_bytes([image[0], image[1]]), u16::from_le_bytes([image[2], image[3]]), image[4]), (0x37F, 0x2800, 0xE0));
    assert_eq!(image[32..42], [0; 10]);
    assert_eq!(image[48..58], [0x35, 0xC2, 0x68, 0x21, 0xA2, 0xDA, 0x0F, 0xC9, 0x00, 0x40]);
    assert_eq!(image[64..74], [0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x3F]);
    let mut other = [0u8; 160];
    other[0..2].copy_from_slice(&0xE7Fu16.to_le_bytes());
    other[2..4].copy_from_slice(&0x0001u16.to_le_bytes());
    other[4] = 0x03;
    other[32..42].fill(0x11);
    other[48..58].copy_from_slice(&image[48..58]);
    super::registers::write_x87(&mut uc, &other).unwrap();
    let back = super::registers::read_x87(&uc);
    assert_eq!(back[..6], other[..6]);
    assert_eq!(back[32..58], other[32..58]);
}

/// #2755: the time slice may be the first thing an engine is asked for.
/// On Apple silicon the thread may not write translated code then, and the
/// engine wrote its own first (SIGBUS); each on a thread of its own, as a
/// run's engines are.
#[test]
fn an_engine_may_be_given_its_time_slice_first() {
    for _ in 0..2 {
        std::thread::spawn(|| {
            for _ in 0..2 {
                let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
                super::host_stack::start_slice(&uc, 1_000);
                uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
                uc.mem_write(0x1000, &[0xFF, 0xC0]).unwrap(); // inc eax
                uc.emu_start(0x1000, 0x1002, 0, 0).unwrap();
                assert_eq!(uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap(), 1);
            }
        })
        .join()
        .unwrap();
    }
}
