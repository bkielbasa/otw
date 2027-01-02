//! The CPU's own tables: segments (GDT and TSS), interrupts and exceptions
//! (IDT), and the page tables, all the kernel's rather than the firmware's.

use alloc::boxed::Box;
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};

use crate::log;

pub mod msr;
mod switch;
// The kernel's own target (SSE on) only: #1698.
#[cfg(target_feature = "sse2")]
pub mod int_float;
#[allow(unused_imports)]
pub use switch::{otw_switch, otw_task_entry, init_task_stack};

// ── Segments ──

pub const KERNEL_CODE: u16 = 0x08;
pub const KERNEL_DATA: u16 = 0x10;
pub const USER_DATA: u16 = 0x18 | 3;
pub const USER_CODE64: u16 = 0x20 | 3;
const TSS_SELECTOR: u16 = 0x28;
pub const USER_CODE32: u16 = 0x38 | 3;

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp: [u64; 3],
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: u64,
}

/// A CPU's GDT (null, kernel code and data, user data and code, TSS) and
/// TSS, which gives exceptions that must not use the faulting stack (a
/// double fault) one of their own.
#[repr(C, align(16))]
pub struct CpuTables {
    gdt: [u64; 8],
    tss: Tss,
}


/// Each CPU's TSS rsp0 (where entries from user mode come in), by CPU
/// index.
static TSS_RSP0: [AtomicU64; crate::apic::MAX_CPUS] = [const { AtomicU64::new(0) }; crate::apic::MAX_CPUS];

/// Remember where this CPU's TSS keeps rsp0 (once its index is known).
pub fn register_tss(slot: u64) {
    TSS_RSP0[crate::apic::cpu_index().min(crate::apic::MAX_CPUS - 1)].store(slot, Ordering::SeqCst);
}

/// Load this CPU's GDT and TSS; returns where the TSS keeps rsp0.
pub fn load_cpu_tables() -> u64 {
    let fault_stack = Box::leak(alloc::vec![0u8; 64 * 1024].into_boxed_slice());
    let tables = Box::leak(Box::new(CpuTables {
        gdt: [
            0,
            0x00AF_9A00_0000_FFFF, // kernel code, 64-bit
            0x00CF_9200_0000_FFFF, // kernel data
            0x00CF_F200_0000_FFFF, // user data
            0x00AF_FA00_0000_FFFF, // user code, 64-bit
            0,
            0,
            0x00CF_FA00_0000_FFFF, // user code, 32-bit
        ],
        tss: Tss {
            reserved0: 0,
            rsp: [0; 3],
            reserved1: 0,
            ist: [0; 7],
            reserved2: 0,
            reserved3: 0,
            iomap_base: core::mem::size_of::<Tss>() as u16,
        },
    }));
    tables.tss.ist[0] = fault_stack.as_ptr() as u64 + fault_stack.len() as u64;
    let tss = &tables.tss as *const Tss as u64;
    let limit = core::mem::size_of::<Tss>() as u64 - 1;
    tables.gdt[5] = (limit & 0xFFFF) | (tss & 0xFF_FFFF) << 16 | 0x89 << 40 | (limit >> 16 & 0xF) << 48 | (tss >> 24 & 0xFF) << 56;
    tables.gdt[6] = tss >> 32;
    let rsp0 = core::ptr::addr_of_mut!(tables.tss.rsp) as *mut u64 as u64;
    let pointer = TablePointer { limit: (core::mem::size_of_val(&tables.gdt) - 1) as u16, base: tables.gdt.as_ptr() as u64 };
    unsafe {
        asm!(
            "lgdt [{pointer}]",
            // Reload CS with a far return, then the data segments.
            "push {code}",
            "lea {scratch}, [rip + 2f]",
            "push {scratch}",
            "retfq",
            "2:",
            "mov ds, {data:x}",
            "mov es, {data:x}",
            "mov ss, {data:x}",
            "mov fs, {data:x}",
            "mov gs, {data:x}",
            "ltr {tss:x}",
            pointer = in(reg) &pointer,
            code = in(reg) KERNEL_CODE as u64,
            scratch = out(reg) _,
            data = in(reg) KERNEL_DATA as u64,
            tss = in(reg) TSS_SELECTOR as u64,
        );
    }
    rsp0
}

// ── Interrupts ──

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    kind: u8,
    offset_middle: u16,
    offset_high: u32,
    reserved: u32,
}

static mut IDT: [Gate; 256] = [Gate { offset_low: 0, selector: 0, ist: 0, kind: 0, offset_middle: 0, offset_high: 0, reserved: 0 }; 256];

/// The registers an interrupt stub saves, in push order reversed.
#[repr(C)]
pub struct Frame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

// One stub per vector: push a zero error code where the CPU pushes none,
// push the vector, and go to the common part, which saves the registers
// and calls `interrupt`.
macro_rules! stubs {
    ($($vector:literal $error:literal),* $(,)?) => {
        global_asm!(
            $(
                concat!(".global otw_vector_", $vector),
                concat!("otw_vector_", $vector, ":"),
                concat!(".if ", $error, " == 0"),
                "push 0",
                ".endif",
                concat!("push ", $vector),
                "jmp otw_interrupt_common",
            )*
        );
    };
}

global_asm!(
    "otw_interrupt_common:",
    "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
    "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
    "mov rdi, rsp",
    // Keep the old pointer; make room for the floating point and vector
    // registers (the handler may use them) and save them there.
    // XSAVE (with AVX's upper halves) where the CPU has it, else FXSAVE.
    "mov rbx, rsp",
    "sub rsp, {area}",
    "and rsp, -64",
    "cmp byte ptr [rip + {xsave}], 0",
    "je 2f",
    // The header must be zero (but for what XSAVE writes).
    "xor eax, eax",
    "mov [rsp + 512], rax", "mov [rsp + 520], rax", "mov [rsp + 528], rax", "mov [rsp + 536], rax",
    "mov [rsp + 544], rax", "mov [rsp + 552], rax", "mov [rsp + 560], rax", "mov [rsp + 568], rax",
    "mov eax, -1",
    "mov edx, -1",
    "xsave64 [rsp]",
    "jmp 3f",
    "2:",
    "fxsave64 [rsp]",
    "3:",
    // The kernel's own floating point (#289) runs with its own MXCSR
    // (all exceptions masked, round to nearest, no flush to zero), not
    // whatever the program set; the program's comes back with the rest.
    "ldmxcsr [rip + {mxcsr}]",
    "mov rsi, rsp",
    // Entering the kernel does not clear RFLAGS.AC (only IF, TF, NT, RF,
    // VM), and program code may set it (popf): with SMAP on, AC set would
    // let the kernel touch program pages unchecked. The kernel never sets
    // it itself, so clear it on every entry.
    "cmp byte ptr [rip + {smap}], 0",
    "je 6f",
    "clac",
    "6:",
    "cld",
    "call {handler}",
    "cmp byte ptr [rip + {xsave}], 0",
    "je 4f",
    "mov eax, -1",
    "mov edx, -1",
    "xrstor64 [rsp]",
    "jmp 5f",
    "4:",
    "fxrstor64 [rsp]",
    "5:",
    "mov rsp, rbx",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop r11", "pop r10", "pop r9", "pop r8",
    "pop rbp", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rbx", "pop rax",
    "add rsp, 16",
    "iretq",
    handler = sym interrupt,
    xsave = sym OTW_XSAVE,
    smap = sym OTW_SMAP,
    mxcsr = sym OTW_KERNEL_MXCSR,
    area = const VECTOR_STATE_SIZE,
);

/// MXCSR while the kernel runs: all exceptions masked, round to nearest,
/// denormals kept (the reset value).
#[no_mangle]
pub static OTW_KERNEL_MXCSR: u32 = 0x1F80;

/// Bytes kept for a program's floating point and vector registers: the
/// FXSAVE image, the XSAVE header, AVX's upper halves (832), rounded up.
pub const VECTOR_STATE_SIZE: usize = 1024;

/// Whether the vector registers are saved with XSAVE (x87, SSE and AVX
/// enabled in XCR0); FXSAVE (x87, SSE) without.
#[no_mangle]
pub static mut OTW_XSAVE: u8 = 0;

/// Let programs use AVX where the CPU has it: the OS saves its state
/// (CR4.OSXSAVE, XCR0 = x87 | SSE | AVX). Each CPU, before interrupts;
/// the boot CPU decides, the others follow.
pub fn enable_vector_state(boot: bool) {
    let features = core::arch::x86_64::__cpuid(1);
    let has = features.ecx & (1 << 26) != 0 && features.ecx & (1 << 28) != 0;
    if !has || (!boot && unsafe { (&raw const OTW_XSAVE).read() } == 0) {
        return;
    }
    unsafe {
        asm!("mov {0}, cr4", "or {0}, {1}", "mov cr4, {0}", out(reg) _, in(reg) 1u64 << 18);
        core::arch::x86_64::_xsetbv(0, 0b111);
    }
    let size = core::arch::x86_64::__cpuid_count(0xD, 0).ebx as usize;
    if size > VECTOR_STATE_SIZE {
        // Cannot happen with only these three; keep FXSAVE to be safe.
        return;
    }
    if boot {
        unsafe { (&raw mut OTW_XSAVE).write(1) };
        log!("OTW kernel: AVX on (XSAVE, {size} bytes)");
    }
}

/// Whether SMAP is on (every CPU, or none): interrupt entries clear AC.
#[no_mangle]
pub static mut OTW_SMAP: u8 = 0;

/// The CR4 protections the boot CPU turned on; the others follow.
static PROTECTION: AtomicU64 = AtomicU64::new(0);

/// Keep the kernel out of programs' reach, and programs' pages out of the
/// kernel's way. Each CPU, before it runs program code; the boot CPU
/// decides, the others follow.
///
/// - SMEP: the kernel never runs code in a program's pages (a jump there
///   is a page fault, not the program's code in ring 0).
/// - SMAP: the kernel never reads or writes a program's pages through
///   their user addresses. It needs none: it reaches program memory
///   through the direct map (`AddressSpace::translate`, `read`, `write`),
///   and the CPU's own accesses on entry (the frame, rsp0, the IDT, GDT
///   and TSS) are all in kernel memory. So no `stac` anywhere.
/// - `syscall` off (and `sysenter` with a null selector, a fault): system
///   calls come through `int 0x80` only.
/// - NX: only the kernel's code may run in kernel memory (its data, the
///   heap and stacks never; `paging::protect_kernel_memory`), and WP: the
///   kernel's code and constants are read-only, to the kernel too.
/// - UMIP: program code cannot learn where the kernel's tables are
///   (`sgdt`, `sidt`, ... fault; `umip` answers the few old programs that
///   ask with made-up values, as Windows and Linux do).
pub fn protect_kernel(boot: bool) {
    use crate::protection::{cr4_protection, efer_without_syscall, CPUID81_EDX_NX, CR0_WP, CR4_SMAP, CR4_SMEP, CR4_UMIP, EFER_NXE};
    let has_nx = cpuid(0x8000_0000, 0)[0] >= 0x8000_0001 && cpuid(0x8000_0001, 0)[3] & CPUID81_EDX_NX != 0;
    let nx = if boot { has_nx } else { crate::paging::nx() };
    if nx && !has_nx {
        crate::fatal("a CPU lacks the boot CPU's no-execute bit");
    }
    let efer = efer_without_syscall(read_msr(0xC000_0080));
    write_msr(0xC000_0080, if nx { efer | EFER_NXE } else { efer });
    write_msr(0x174, 0);
    let has = if cpuid(0, 0)[0] >= 7 {
        let leaf = cpuid(7, 0);
        cr4_protection(leaf[1], leaf[2])
    } else {
        0
    };
    let bits = if boot { has } else { PROTECTION.load(Ordering::SeqCst) };
    if bits & !has != 0 {
        // CPUs of one machine are alike; were one not, its interrupt
        // entries could not run `clac`.
        crate::fatal("a CPU lacks the boot CPU's SMEP, SMAP or UMIP");
    }
    if boot {
        PROTECTION.store(bits, Ordering::SeqCst);
        if bits & CR4_SMAP != 0 {
            // Before SMAP is on anywhere: entries from now on clear AC.
            unsafe { (&raw mut OTW_SMAP).write(1) };
        }
        let (image, size, sections) = kernel_image();
        crate::paging::protect_kernel_memory(image, size, &sections, nx);
        // Check the result where it matters: the kernel's code, a constant,
        // the heap.
        let heap = Box::leak(Box::new(0u64)) as *const u64 as u64;
        let code = crate::paging::kernel_access(protect_kernel as *const () as u64);
        let constant = crate::paging::kernel_access(&VECTOR_STATE_SIZE as *const usize as u64);
        let data = crate::paging::kernel_access(heap);
        if code != Some((false, false)) || constant.is_none_or(|(w, _)| w) || data != Some((true, nx)) {
            log!("OTW kernel: kernel pages not as meant: code {code:?}, constant {constant:?}, heap {data:?}");
            crate::fatal("kernel memory protection");
        }
    }
    unsafe {
        asm!("mov {0}, cr4", "or {0}, {1}", "mov cr4, {0}", out(reg) _, in(reg) bits);
        asm!("mov {0}, cr0", "or {0}, {1}", "mov cr0, {0}", out(reg) _, in(reg) CR0_WP);
    }
    if boot {
        let on = |bit: bool| if bit { "on" } else { "not available" };
        log!(
            "OTW kernel: SMEP {}, SMAP {}, NX {}, UMIP {}, WP on; syscall off",
            on(bits & CR4_SMEP != 0),
            on(bits & CR4_SMAP != 0),
            on(nx),
            on(bits & CR4_UMIP != 0)
        );
    }
}

/// The kernel image in memory: where, its size, and its sections
/// (offset, size, kind), from its PE headers.
fn kernel_image() -> (u64, u64, alloc::vec::Vec<(u64, u64, crate::protection::KernelPage)>) {
    extern "C" {
        static __ImageBase: u8;
    }
    let base = core::ptr::addr_of!(__ImageBase) as u64;
    let u32_at = |a: u64| unsafe { core::ptr::read_unaligned(a as *const u32) };
    let u16_at = |a: u64| unsafe { core::ptr::read_unaligned(a as *const u16) };
    let pe = base + u32_at(base + 0x3C) as u64;
    let count = u16_at(pe + 6) as u64;
    let optional = pe + 24;
    let alignment = u32_at(optional + 32) as u64;
    let size = u32_at(optional + 56) as u64;
    let first = optional + u16_at(pe + 20) as u64;
    let mut sections = alloc::vec::Vec::new();
    for i in 0..count.min(96) {
        let header = first + i * 40;
        let (virtual_size, offset) = (u32_at(header + 8) as u64, u32_at(header + 12) as u64);
        sections.push((offset, virtual_size.div_ceil(4096) * 4096, crate::protection::section_page(u32_at(header + 36))));
    }
    if alignment % 4096 != 0 {
        // Code and data may share pages: all of it stays writable and runs.
        log!("OTW kernel: sections aligned to {alignment:#x}; the image stays writable and runnable");
        sections = alloc::vec![(0, size, crate::protection::KernelPage::Mixed)];
    }
    (base, size.div_ceil(4096) * 4096, sections)
}

// Exceptions 8, 10-14, 17, 21, 29, 30 push an error code.
stubs!(
    0 0, 1 0, 2 0, 3 0, 4 0, 5 0, 6 0, 7 0, 8 1, 9 0, 10 1, 11 1, 12 1, 13 1, 14 1, 15 0,
    16 0, 17 1, 18 0, 19 0, 20 0, 21 1, 22 0, 23 0, 24 0, 25 0, 26 0, 27 0, 28 0, 29 1, 30 1, 31 0,
    32 0, 33 0, 34 0, 35 0, 36 0, 37 0, 38 0, 39 0, 40 0, 41 0, 42 0, 43 0, 44 0, 45 0, 46 0, 47 0,
    48 0, 49 0, 50 0, 51 0, 128 0, 129 0, 255 0,
);

extern "C" {
    fn otw_vector_0(); fn otw_vector_1(); fn otw_vector_2(); fn otw_vector_3(); fn otw_vector_4();
    fn otw_vector_5(); fn otw_vector_6(); fn otw_vector_7(); fn otw_vector_8(); fn otw_vector_9();
    fn otw_vector_10(); fn otw_vector_11(); fn otw_vector_12(); fn otw_vector_13(); fn otw_vector_14();
    fn otw_vector_15(); fn otw_vector_16(); fn otw_vector_17(); fn otw_vector_18(); fn otw_vector_19();
    fn otw_vector_20(); fn otw_vector_21(); fn otw_vector_22(); fn otw_vector_23(); fn otw_vector_24();
    fn otw_vector_25(); fn otw_vector_26(); fn otw_vector_27(); fn otw_vector_28(); fn otw_vector_29();
    fn otw_vector_30(); fn otw_vector_31(); fn otw_vector_32(); fn otw_vector_33(); fn otw_vector_34();
    fn otw_vector_35(); fn otw_vector_36(); fn otw_vector_37(); fn otw_vector_38(); fn otw_vector_39();
    fn otw_vector_40(); fn otw_vector_41(); fn otw_vector_42(); fn otw_vector_43(); fn otw_vector_44();
    fn otw_vector_45(); fn otw_vector_46(); fn otw_vector_47(); fn otw_vector_48(); fn otw_vector_49();
    fn otw_vector_50(); fn otw_vector_51(); fn otw_vector_128(); fn otw_vector_129(); fn otw_vector_255();
}

/// The vector of the local APIC timer.
pub const TIMER_VECTOR: u8 = 32;
/// Interrupts that wake a CPU from `hlt` (another CPU has work for it).
pub const WAKE_VECTOR: u8 = 33;
pub const SPURIOUS_VECTOR: u8 = 255;
/// Forget cached page translations (another CPU unmapped memory).
pub const FLUSH_VECTOR: u8 = 34;

pub fn load_idt() {
    let handlers: [(u8, unsafe extern "C" fn()); 55] = [
        (0, otw_vector_0), (1, otw_vector_1), (2, otw_vector_2), (3, otw_vector_3), (4, otw_vector_4),
        (5, otw_vector_5), (6, otw_vector_6), (7, otw_vector_7), (8, otw_vector_8), (9, otw_vector_9),
        (10, otw_vector_10), (11, otw_vector_11), (12, otw_vector_12), (13, otw_vector_13), (14, otw_vector_14),
        (15, otw_vector_15), (16, otw_vector_16), (17, otw_vector_17), (18, otw_vector_18), (19, otw_vector_19),
        (20, otw_vector_20), (21, otw_vector_21), (22, otw_vector_22), (23, otw_vector_23), (24, otw_vector_24),
        (25, otw_vector_25), (26, otw_vector_26), (27, otw_vector_27), (28, otw_vector_28), (29, otw_vector_29),
        (30, otw_vector_30), (31, otw_vector_31), (32, otw_vector_32), (33, otw_vector_33), (34, otw_vector_34),
        (35, otw_vector_35), (36, otw_vector_36), (37, otw_vector_37), (38, otw_vector_38), (39, otw_vector_39),
        (40, otw_vector_40), (41, otw_vector_41), (42, otw_vector_42), (43, otw_vector_43), (44, otw_vector_44),
        (45, otw_vector_45), (46, otw_vector_46), (47, otw_vector_47), (48, otw_vector_48), (49, otw_vector_49),
        (50, otw_vector_50), (51, otw_vector_51), (128, otw_vector_128), (129, otw_vector_129), (255, otw_vector_255),
    ];
    unsafe {
        let idt = &mut *core::ptr::addr_of_mut!(IDT);
        for (vector, handler) in handlers {
            let address = handler as usize as u64;
            idt[vector as usize] = Gate {
                offset_low: address as u16,
                selector: KERNEL_CODE,
                // A double fault runs on its own stack (IST 1).
                ist: if vector == 8 { 1 } else { 0 },
                // Programs may raise the system call vectors themselves,
                // and int3 and into (breakpoints, overflow checks); no
                // other (`protection::user_may_raise`).
                kind: crate::protection::gate_kind(vector),
                offset_middle: (address >> 16) as u16,
                offset_high: (address >> 32) as u32,
                reserved: 0,
            };
        }
    }
    load_idt_on_this_cpu();
}

pub fn load_idt_on_this_cpu() {
    let pointer = TablePointer { limit: (256 * 16 - 1) as u16, base: core::ptr::addr_of!(IDT) as u64 };
    unsafe { asm!("lidt [{}]", in(reg) &pointer) };
}

/// `kobj::TERMINATIONS` as each CPU last saw it.
static SEEN_TERMINATIONS: [AtomicU64; crate::apic::MAX_CPUS] = [const { AtomicU64::new(0) }; crate::apic::MAX_CPUS];

/// Timer interrupts so far, on the first CPU.
pub static TICKS: AtomicU64 = AtomicU64::new(0);


pub use crate::protection::{CALLBACK_RETURN_VECTOR, SYSTEM_CALL_VECTOR};

/// Entries from user mode come in on this stack.
pub fn set_user_entry_stack(rsp0: u64) {
    let slot = TSS_RSP0[crate::apic::cpu_index().min(crate::apic::MAX_CPUS - 1)].load(Ordering::Relaxed) as *mut u64;
    unsafe { core::ptr::write_unaligned(slot, rsp0) };
}

extern "sysv64" fn interrupt(frame: &mut Frame, fx: *const u8) {
    // The kernel is stopping on another CPU (#28): this one halts.
    if crate::crash::STOPPED.load(Ordering::Relaxed) && frame.vector >= 32 {
        halt_forever();
    }
    if frame.vector == TIMER_VECTOR as u64 {
        crate::sched::tick_shared_clock();
        crate::profile::sample(frame.cs & 3 == 3, frame.rip);
        let (idle, pid) = crate::sched::charged();
        crate::load::tick(crate::apic::cpu_index(), idle, frame.cs & 3 == 3, pid);
        crate::cpu_speed::tick(crate::apic::cpu_index());
    }
    if frame.cs & 3 == 3 {
        // From a program: a system call, a callback's return, or a fault
        // go to the kernel code that ran it; interrupts are handled here
        // and the program goes on.
        let vector = frame.vector;
        if vector == SYSTEM_CALL_VECTOR as u64 || vector == CALLBACK_RETURN_VECTOR as u64 || vector < 32 {
            crate::user::leave(frame, fx);
        }
        // Another task waits for this CPU, or this program is told to
        // stop: back to the kernel (after acknowledging the interrupt).
        // A process was ended from outside: the program code here may be
        // its, so the kernel looks (once per CPU and termination).
        let ended = vector == TIMER_VECTOR as u64 && {
            let now = otw_vm::win32::kobj::TERMINATIONS.load(Ordering::Relaxed);
            let seen = &SEEN_TERMINATIONS[crate::apic::cpu_index().min(crate::apic::MAX_CPUS - 1)];
            seen.swap(now, Ordering::Relaxed) != now
        };
        if vector == WAKE_VECTOR as u64 || ended || (vector == TIMER_VECTOR as u64 && crate::sched::tick_gives_way()) {
            if vector == TIMER_VECTOR as u64 && crate::apic::cpu_index() == 0 {
                TICKS.fetch_add(1, Ordering::Relaxed);
            }
            crate::apic::end_of_interrupt();
            crate::user::leave(frame, fx);
        }
    }
    // A register the CPU refused, asked where that may be (#2271): the
    // asking function answers "faulted".
    if frame.vector == 13 && msr::recover(frame) {
        return;
    }
    match frame.vector {
        v if v == TIMER_VECTOR as u64 => {
            if crate::apic::cpu_index() == 0 {
                TICKS.fetch_add(1, Ordering::Relaxed);
            }
            crate::apic::end_of_interrupt();
            // In OTW's code (a program's call): a thread of a process given
            // up stops here rather than go on (#572).
            stop_if_given_up(frame);
        }
        v if v == WAKE_VECTOR as u64 => crate::apic::end_of_interrupt(),
        v if v == FLUSH_VECTOR as u64 => {
            // Another CPU unmapped program memory: forget what this CPU's
            // translation cache holds.
            unsafe { asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _) };
            crate::paging::flush_done();
            crate::apic::end_of_interrupt();
        }
        v if v == crate::io::KEYBOARD_VECTOR as u64 || v == crate::io::MOUSE_VECTOR as u64 => {
            crate::io::ps2_interrupt();
            crate::apic::end_of_interrupt();
        }
        v if v == crate::power::SCI_VECTOR as u64 => {
            crate::power::sci_interrupt();
            crate::apic::end_of_interrupt();
        }
        // The network card's message (#1768): masked and acknowledged,
        // the network task woken; from a program's code too, which goes on.
        v if v == crate::nic_irq::VECTOR as u64 => {
            crate::nic_irq::interrupt();
            crate::apic::end_of_interrupt();
        }
        // A USB controller's message (#2272): its task woken.
        v if v == crate::usb::irq::VECTOR as u64 => {
            crate::usb::irq::interrupt();
            crate::apic::end_of_interrupt();
        }
        v if v == SPURIOUS_VECTOR as u64 => {}
        v if v < 32 => exception(frame),
        _ => crate::apic::end_of_interrupt(),
    }
}

/// A timer interrupt in kernel code: if the running task is a thread of a
/// process given up that may stop where it stands
/// (`runner::stops_where_interrupted`), the interrupt returns into
/// `runner::stop_interrupted` instead, on the same stack below what the
/// interrupted code was using (the kernel has no red zone; the area the
/// handler saved registers in is no longer needed once it has returned),
/// with interrupts on as they were, and no direction, alignment-check or
/// trap flag. Nothing is written to the stack here: the saved registers
/// are restored first.
fn stop_if_given_up(frame: &mut Frame) {
    const IF: u64 = 1 << 9;
    const TF: u64 = 1 << 8;
    const DF: u64 = 1 << 10;
    const AC: u64 = 1 << 18;
    if frame.cs & 3 != 0 || !crate::runner::stops_where_interrupted(frame.rsp, frame.rflags & IF != 0) {
        return;
    }
    frame.rip = crate::runner::stop_interrupted as *const () as u64;
    // As at a function's entry: a return address's slot below a 16-byte
    // boundary (and the caller's home space above it, past the frames).
    frame.rsp = ((frame.rsp - 512) & !15) - 8;
    frame.rflags &= !(TF | DF | AC);
}

fn exception(frame: &Frame) -> ! {
    const NAMES: [&str; 32] = [
        "divide error", "debug", "NMI", "breakpoint", "overflow", "bound range", "invalid opcode",
        "device not available", "double fault", "coprocessor segment", "invalid TSS", "segment not present",
        "stack fault", "general protection", "page fault", "reserved", "x87 floating point", "alignment check",
        "machine check", "SIMD floating point", "virtualization", "control protection", "reserved", "reserved",
        "reserved", "reserved", "reserved", "reserved", "hypervisor injection", "VMM communication", "security",
        "reserved",
    ];
    let cr2: u64;
    unsafe { asm!("mov {}, cr2", out(reg) cr2) };
    log!(
        "OTW kernel: CPU {} exception {} ({}), error {:#x}, at {:#x}, address {:#x}, stack {:#x}",
        crate::apic::cpu_index(),
        frame.vector,
        NAMES[frame.vector as usize & 31],
        frame.error,
        frame.rip,
        cr2,
        frame.rsp
    );
    log!(
        "  rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rbp {:#x}",
        frame.rax, frame.rbx, frame.rcx, frame.rdx, frame.rsi, frame.rdi, frame.rbp
    );
    let gpr = [
        frame.rax, frame.rcx, frame.rdx, frame.rbx, frame.rsp, frame.rbp, frame.rsi, frame.rdi, frame.r8, frame.r9, frame.r10, frame.r11, frame.r12,
        frame.r13, frame.r14, frame.r15,
    ];
    crate::fatal_at(
        &alloc::format!("{} at {:#x} (address {:#x})", NAMES[frame.vector as usize & 31], frame.rip, cr2),
        crate::crash::Where::X64 { gpr, rip: frame.rip, rflags: frame.rflags, cr2, error: frame.error },
    )
}

pub fn enable_interrupts() {
    unsafe { asm!("sti") };
}

pub fn disable_interrupts() {
    unsafe { asm!("cli") };
}

/// Whether interrupts are on (RFLAGS.IF).
pub fn interrupts_enabled() -> bool {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(nomem, preserves_flags)) };
    flags & (1 << 9) != 0
}

/// Sleep until an interrupt.
pub fn wait_for_interrupt() {
    unsafe { asm!("sti; hlt", options(nomem, nostack)) };
}

pub fn halt_forever() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

pub fn read_msr(msr: u32) -> u64 {
    let (low, high): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack)) };
    (high as u64) << 32 | low as u64
}

pub fn write_msr(msr: u32, value: u64) {
    unsafe { asm!("wrmsr", in("ecx") msr, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nomem, nostack)) };
}

pub fn cpuid(leaf: u32, subleaf: u32) -> [u32; 4] {
    let r = core::arch::x86_64::__cpuid_count(leaf, subleaf);
    [r.eax, r.ebx, r.ecx, r.edx]
}

pub fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

pub use crate::paging::{load_page_attributes, map_device, page_table_root};

#[allow(dead_code)]
pub fn dma_wmb() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
}

#[allow(dead_code)]
pub fn dma_rmb() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
}

/// Wait `ms` milliseconds by the time-stamp counter (interrupts may be
/// off).
pub fn spin_ms(ms: u64) {
    let start = rdtsc();
    let ticks = crate::apic::tsc_mhz().max(1) * 1000 * ms;
    while rdtsc().wrapping_sub(start) < ticks {
        core::hint::spin_loop();
    }
}

/// Restart the machine: the chipset's reset control register (0xCF9, a
/// full reset), else the keyboard controller's reset line, else a triple
/// fault.
pub fn reset() -> ! {
    disable_interrupts();
    unsafe {
        crate::io::outb(0xCF9, 0x02);
        spin_ms(1);
        crate::io::outb(0xCF9, 0x0E);
        spin_ms(50);
        for _ in 0..100_000 {
            if crate::io::inb(0x64) & 0x02 == 0 {
                break;
            }
        }
        crate::io::outb(0x64, 0xFE);
        spin_ms(50);
        // No interrupt table: the next exception is a triple fault.
        let empty = [0u16; 5];
        asm!("lidt [{}]", "int3", in(reg) empty.as_ptr(), options(noreturn));
    }
}
