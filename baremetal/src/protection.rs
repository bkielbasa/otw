//! What keeps programs out of the kernel and away from each other, as
//! plain rules (no hardware here, so that they can be tested on the
//! host: `rustc --edition 2021 --test src/protection.rs`).

/// Program code calls the system (an import's thunk): `int 0x80`.
pub const SYSTEM_CALL_VECTOR: u8 = 0x80;
/// A callback into program code returned: `int 0x81` at its return address.
pub const CALLBACK_RETURN_VECTOR: u8 = 0x81;

/// Programs own the lower half of the address space, below this; the
/// kernel (the direct map) is in the upper half, which programs must never
/// have mapped for them.
pub const USER_END: u64 = 0x0000_8000_0000_0000;

/// Whether [address, address + size) lies wholly in the programs' half (and
/// does not wrap around).
pub fn is_user_range(address: u64, size: u64) -> bool {
    address < USER_END && size <= USER_END - address
}

/// The vectors program code may raise itself with `int n`: the system
/// call and the callback return, and, as on Windows, `int3` (breakpoints:
/// DebugBreak, compilers' traps; the program's own handlers get them) and
/// `into` (32-bit code's overflow check). Any other `int n` from user mode
/// is a general protection fault, as `int 0x29` (fast fail) must be.
pub fn user_may_raise(vector: u8) -> bool {
    matches!(vector, 3 | 4 | SYSTEM_CALL_VECTOR | CALLBACK_RETURN_VECTOR)
}

/// The error code of the general protection fault an `int n` through a
/// gate closed to user mode raises: the gate's IDT index (n << 3) with
/// the IDT bit (2) set.
pub const fn int_error_code(vector: u8) -> u64 {
    (vector as u64) << 3 | 2
}

/// `int 0x29` (`__fastfail`) from program code, as the #GP it arrives as.
pub const fn fast_fail_error_code() -> u64 {
    int_error_code(0x29)
}

/// An IDT gate's type byte: present, 64-bit interrupt gate (interrupts off
/// in the handler), at privilege 3 for what programs may raise, else 0.
pub fn gate_kind(vector: u8) -> u8 {
    if user_may_raise(vector) {
        0xEE
    } else {
        0x8E
    }
}

/// CPUID leaf 7 (subleaf 0) EBX: the CPU has SMEP / SMAP; ECX: UMIP.
pub const CPUID7_EBX_SMEP: u32 = 1 << 7;
pub const CPUID7_EBX_SMAP: u32 = 1 << 20;
pub const CPUID7_ECX_UMIP: u32 = 1 << 2;
/// CR4: the kernel may not run code in program pages (SMEP), nor touch
/// them (SMAP) but between `stac` and `clac`; program code may not read
/// the descriptor tables' addresses or the machine status word (UMIP:
/// `sgdt`, `sidt`, `sldt`, `str`, `smsw` fault in user mode).
pub const CR4_SMEP: u64 = 1 << 20;
pub const CR4_SMAP: u64 = 1 << 21;
pub const CR4_UMIP: u64 = 1 << 11;

/// The CR4 bits to set for what CPUID leaf 7 EBX and ECX say the CPU has.
pub fn cr4_protection(leaf7_ebx: u32, leaf7_ecx: u32) -> u64 {
    let mut bits = 0;
    if leaf7_ebx & CPUID7_EBX_SMEP != 0 {
        bits |= CR4_SMEP;
    }
    if leaf7_ebx & CPUID7_EBX_SMAP != 0 {
        bits |= CR4_SMAP;
    }
    if leaf7_ecx & CPUID7_ECX_UMIP != 0 {
        bits |= CR4_UMIP;
    }
    bits
}

/// CR0: the kernel too is refused writes to read-only pages (its own
/// code and constants).
pub const CR0_WP: u64 = 1 << 16;

/// CPUID leaf 0x8000_0001 EDX: the CPU has the no-execute page bit.
pub const CPUID81_EDX_NX: u32 = 1 << 20;
/// EFER: page table entries' bit 63 means "no code here".
pub const EFER_NXE: u64 = 1 << 11;
/// A page table entry's no-execute bit (with EFER.NXE; reserved without).
pub const NO_EXECUTE: u64 = 1 << 63;

/// The kernel's own memory, page by page: its code may run and not be
/// written, its constants may only be read, and everything else (data,
/// the heap, stacks, page tables, the framebuffer, devices' registers)
/// may be written but never run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KernelPage {
    Code,
    Constant,
    Data,
    /// Code and data in one page (an image not aligned to pages).
    Mixed,
}

/// A PE section's characteristics: what its pages are to the kernel.
pub fn section_page(characteristics: u32) -> KernelPage {
    const EXECUTE: u32 = 0x2000_0000;
    const WRITE: u32 = 0x8000_0000;
    if characteristics & EXECUTE != 0 && characteristics & WRITE == 0 {
        KernelPage::Code
    } else if characteristics & WRITE != 0 {
        // Writable code too (none is linked so): writable, never run.
        KernelPage::Data
    } else {
        KernelPage::Constant
    }
}

/// The entry bits for a kernel page of that kind (`nx`: the CPU has the
/// no-execute bit). Never the user bit.
pub fn kernel_page_bits(kind: KernelPage, nx: bool) -> u64 {
    let no_execute = if nx { NO_EXECUTE } else { 0 };
    match kind {
        KernelPage::Code => PRESENT,
        KernelPage::Constant => PRESENT | no_execute,
        KernelPage::Data => PRESENT | WRITABLE | no_execute,
        KernelPage::Mixed => PRESENT | WRITABLE,
    }
}

/// EFER's "system call extensions": `syscall` and `sysret` work.
pub const EFER_SCE: u64 = 1;

/// EFER without `syscall`: the kernel takes system calls through `int
/// 0x80` only. Were `syscall` on (the firmware may leave it so), a program
/// would enter ring 0 at whatever IA32_LSTAR holds, on its own stack.
pub fn efer_without_syscall(efer: u64) -> u64 {
    efer & !EFER_SCE
}

/// Page table entry bits.
pub const PRESENT: u64 = 1;
pub const WRITABLE: u64 = 2;
pub const USER: u64 = 4;
/// A global translation survives CR3 loads: never for program pages,
/// which must go when another program's tables are loaded.
#[cfg_attr(not(test), allow(dead_code))]
pub const GLOBAL: u64 = 1 << 8;
/// Ours: a frame owned elsewhere (not freed when unmapped).
pub const SHARED: u64 = 1 << 9;

/// The entry for a program's page at `physical` (a frame of its own, or
/// one `shared` with others).
pub fn user_page_entry(physical: u64, shared: bool) -> u64 {
    physical | PRESENT | WRITABLE | USER | if shared { SHARED } else { 0 }
}

/// Ours: a frame shared copy-on-write (a DLL's image, a read-only view of
/// a file, which every process maps): mapped read-only, and the first
/// write to it, by the program or by the kernel for it, gives the process
/// a copy of its own.
pub const COPY_ON_WRITE: u64 = 1 << 10;

/// The entry for a page of `physical` shared copy-on-write.
pub fn copy_on_write_entry(physical: u64) -> u64 {
    physical | PRESENT | USER | SHARED | COPY_ON_WRITE
}

/// Whether the page of `entry` must be copied before it is written.
pub fn needs_copy(entry: u64) -> bool {
    entry & (PRESENT | COPY_ON_WRITE) == PRESENT | COPY_ON_WRITE
}

/// The entry of a copy-on-write page (`old`) once copied to `physical`:
/// the process's own frame, writable, as executable as it was.
pub fn copied_entry(old: u64, physical: u64) -> u64 {
    physical | PRESENT | WRITABLE | USER | (old & NO_EXECUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS_BITS: u64 = 0x000F_FFFF_FFFF_F000;

    #[test]
    fn a_shared_page_is_read_only_until_written_then_the_processs_own() {
        let shared = copy_on_write_entry(0x1234_5000);
        assert_eq!(shared & WRITABLE, 0, "a write faults");
        assert_ne!(shared & SHARED, 0, "unmapping it frees no frame others map");
        assert_ne!(shared & USER, 0);
        assert!(needs_copy(shared));
        assert!(needs_copy(shared | NO_EXECUTE));
        // Copied, it is a writable frame of the process's own (freed with
        // it), executable or not as before.
        let copied = copied_entry(shared, 0x6789_A000);
        assert_eq!(copied & ADDRESS_BITS, 0x6789_A000);
        assert_ne!(copied & WRITABLE, 0);
        assert_eq!(copied & (SHARED | COPY_ON_WRITE), 0);
        assert!(!needs_copy(copied));
        assert_eq!(copied & NO_EXECUTE, 0);
        assert_ne!(copied_entry(shared | NO_EXECUTE, 0x6789_A000) & NO_EXECUTE, 0);
        // Pages of the process's own and other shared memory never are.
        assert!(!needs_copy(user_page_entry(0x1000, false)));
        assert!(!needs_copy(user_page_entry(0x1000, true)));
        assert!(!needs_copy(0));
    }

    #[test]
    fn user_ranges_stay_in_the_lower_half() {
        assert!(is_user_range(0x1_0000, 0x1000));
        assert!(is_user_range(0, USER_END));
        assert!(is_user_range(USER_END - 0x1000, 0x1000));
        assert!(!is_user_range(USER_END - 0x1000, 0x1001));
        assert!(!is_user_range(USER_END, 1));
        assert!(!is_user_range(USER_END, 0));
        // The direct map, and a range that would wrap past the top.
        assert!(!is_user_range(0xFFFF_8000_0010_0000, 0x1000));
        assert!(!is_user_range(0x1000, u64::MAX));
        assert!(!is_user_range(u64::MAX, 2));
    }

    #[test]
    fn only_the_system_call_vectors_and_breakpoints_are_open_to_programs() {
        for vector in 0..=255u8 {
            let open = gate_kind(vector) == 0xEE;
            assert_eq!(open, matches!(vector, 3 | 4 | 0x80 | 0x81), "vector {vector:#x}");
            // Present, interrupt gate (not a trap gate) either way.
            assert_eq!(gate_kind(vector) & 0x8F, 0x8E);
        }
        // Fast fail must arrive as #GP, naming its gate (#436).
        assert_eq!(gate_kind(0x29) >> 5 & 3, 0);
        assert_eq!(fast_fail_error_code(), 0x14A);
        assert_ne!(fast_fail_error_code(), int_error_code(0x2A));
        assert_eq!(gate_kind(0x80) >> 5 & 3, 3);
    }

    #[test]
    fn cr4_bits_follow_cpuid() {
        assert_eq!(cr4_protection(0, 0), 0);
        assert_eq!(cr4_protection(1 << 7, 0), CR4_SMEP);
        assert_eq!(cr4_protection(1 << 20, 0), CR4_SMAP);
        assert_eq!(cr4_protection(0, 1 << 2), CR4_UMIP);
        assert_eq!(cr4_protection(u32::MAX, u32::MAX), CR4_SMEP | CR4_SMAP | CR4_UMIP);
        assert_eq!(CR4_SMEP, 0x10_0000);
        assert_eq!(CR4_SMAP, 0x20_0000);
        assert_eq!(CR4_UMIP, 0x800);
    }

    #[test]
    fn kernel_code_runs_read_only_and_nothing_else_runs() {
        // .text, .rdata, .data as the linker marks them.
        assert_eq!(section_page(0x6000_0020), KernelPage::Code);
        assert_eq!(section_page(0x4000_0040), KernelPage::Constant);
        assert_eq!(section_page(0xC000_0040), KernelPage::Data);
        assert_eq!(section_page(0xE000_0020), KernelPage::Data);
        for nx in [false, true] {
            let code = kernel_page_bits(KernelPage::Code, nx);
            assert_eq!(code, PRESENT);
            let constant = kernel_page_bits(KernelPage::Constant, nx);
            assert_eq!(constant & WRITABLE, 0);
            let data = kernel_page_bits(KernelPage::Data, nx);
            assert_ne!(data & WRITABLE, 0);
            for bits in [constant, data] {
                assert_eq!(bits & NO_EXECUTE != 0, nx);
            }
            for bits in [code, constant, data] {
                assert_eq!(bits & USER, 0);
            }
        }
        assert_eq!(NO_EXECUTE, 0x8000_0000_0000_0000);
        assert_eq!(EFER_NXE, 0x800);
    }

    #[test]
    fn syscall_is_switched_off() {
        // LME | LMA | NXE | SCE.
        assert_eq!(efer_without_syscall(0xD01), 0xD00);
        assert_eq!(efer_without_syscall(0xD00), 0xD00);
    }

    #[test]
    fn program_pages_are_user_and_never_global() {
        for shared in [false, true] {
            let entry = user_page_entry(0x1234_5000, shared);
            assert_eq!(entry & 0x000F_FFFF_FFFF_F000, 0x1234_5000);
            assert_eq!(entry & (PRESENT | WRITABLE | USER), PRESENT | WRITABLE | USER);
            assert_eq!(entry & GLOBAL, 0);
            assert_eq!(entry & SHARED != 0, shared);
        }
    }
}
