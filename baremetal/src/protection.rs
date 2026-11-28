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

/// An IDT gate's type byte: present, 64-bit interrupt gate (interrupts off
/// in the handler), at privilege 3 for what programs may raise, else 0.
pub fn gate_kind(vector: u8) -> u8 {
    if user_may_raise(vector) {
        0xEE
    } else {
        0x8E
    }
}

/// CPUID leaf 7 (subleaf 0) EBX: the CPU has SMEP / SMAP.
pub const CPUID7_EBX_SMEP: u32 = 1 << 7;
pub const CPUID7_EBX_SMAP: u32 = 1 << 20;
/// CR4: the kernel may not run code in program pages (SMEP), nor touch
/// them (SMAP) but between `stac` and `clac`.
pub const CR4_SMEP: u64 = 1 << 20;
pub const CR4_SMAP: u64 = 1 << 21;

/// The CR4 bits to set for what CPUID leaf 7 EBX says the CPU has.
pub fn cr4_protection(leaf7_ebx: u32) -> u64 {
    let mut bits = 0;
    if leaf7_ebx & CPUID7_EBX_SMEP != 0 {
        bits |= CR4_SMEP;
    }
    if leaf7_ebx & CPUID7_EBX_SMAP != 0 {
        bits |= CR4_SMAP;
    }
    bits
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // Fast fail must arrive as #GP.
        assert_eq!(gate_kind(0x29) >> 5 & 3, 0);
        assert_eq!(gate_kind(0x80) >> 5 & 3, 3);
    }

    #[test]
    fn cr4_bits_follow_cpuid() {
        assert_eq!(cr4_protection(0), 0);
        assert_eq!(cr4_protection(1 << 7), CR4_SMEP);
        assert_eq!(cr4_protection(1 << 20), CR4_SMAP);
        assert_eq!(cr4_protection(u32::MAX), CR4_SMEP | CR4_SMAP);
        assert_eq!(CR4_SMEP, 0x10_0000);
        assert_eq!(CR4_SMAP, 0x20_0000);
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
