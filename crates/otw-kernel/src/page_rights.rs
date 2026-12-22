//! A program page's rights in the bare-metal kernel's page tables (#1408):
//! what `GuestMemory::set_page_access` makes of a page's entry on x86_64
//! and on aarch64, and what a copy-on-write page becomes when copied.
//!
//! A page the program may only read (a view mapped read-only, or made
//! read-only or no-access by VirtualProtect) carries the kernel's own
//! RESTRICTED bit: the program's write (or, no-access, any access) faults
//! and is its access violation, never a copy-on-write copy; the kernel
//! itself writes it as before (through its own map of the frame), copying
//! a shared frame first and keeping the copy restricted. The bits are the
//! kernel's (`baremetal/src/protection.rs`, `arch/aarch64/tables.rs`,
//! which check they are the same); the arithmetic is here, where unit
//! tests run.

use crate::memory::PageAccess;

/// x86_64 page table entries.
pub mod x86_64 {
    use super::PageAccess;

    pub const PRESENT: u64 = 1;
    pub const WRITABLE: u64 = 2;
    pub const USER: u64 = 4;
    /// A frame owned elsewhere (not freed when unmapped).
    pub const SHARED: u64 = 1 << 9;
    /// A frame shared copy-on-write.
    pub const COPY_ON_WRITE: u64 = 1 << 10;
    /// The program's rights to the page are cut (`set_page_access`).
    pub const RESTRICTED: u64 = 1 << 11;
    pub const NO_EXECUTE: u64 = 1 << 63;

    /// Whether the page of `entry` must be copied before it is written.
    pub fn needs_copy(entry: u64) -> bool {
        entry & (PRESENT | COPY_ON_WRITE) == PRESENT | COPY_ON_WRITE
    }

    /// A present page's entry given `access` for the program.
    pub fn with_access(entry: u64, access: PageAccess) -> u64 {
        if entry & PRESENT == 0 {
            return entry;
        }
        match access {
            PageAccess::ReadWrite if entry & RESTRICTED == 0 => entry,
            // A shared copy-on-write frame stays read-only until written.
            PageAccess::ReadWrite => (entry & !RESTRICTED) | USER | if needs_copy(entry) { 0 } else { WRITABLE },
            PageAccess::ReadOnly => (entry & !WRITABLE) | USER | RESTRICTED,
            PageAccess::NoAccess => (entry & !(WRITABLE | USER)) | RESTRICTED,
        }
    }

    /// Whether the program's write fault on the page of `entry` is a
    /// copy-on-write copy to make (else its access violation).
    pub fn program_copies(entry: u64) -> bool {
        needs_copy(entry) && entry & RESTRICTED == 0
    }

    /// Whether the kernel may write the present page of `entry` once any
    /// shared frame is copied: every present page (a restricted one too).
    pub fn kernel_writes(entry: u64) -> bool {
        entry & PRESENT != 0
    }

    /// The entry of a copy-on-write page (`old`) once copied to
    /// `physical`: the process's own frame, as executable as it was;
    /// writable by the program unless its rights were cut.
    pub fn copied(old: u64, physical: u64) -> u64 {
        let rights = if old & RESTRICTED != 0 { old & (USER | RESTRICTED) } else { USER | WRITABLE };
        physical | PRESENT | rights | (old & NO_EXECUTE)
    }
}

/// aarch64 stage-1 L3 page descriptors.
pub mod aarch64 {
    use super::PageAccess;

    pub const DESC_VALID: u64 = 1 << 0;
    pub const DESC_PAGE: u64 = 1 << 1;
    const AP: u64 = 0b11 << 6;
    pub const AP_RW_EL1: u64 = 0b00 << 6;
    pub const AP_RW_EL0: u64 = 0b01 << 6;
    pub const AP_RO_EL1: u64 = 0b10 << 6;
    pub const AP_RO_EL0: u64 = 0b11 << 6;
    pub const UXN: u64 = 1 << 54;
    pub const SOFTWARE_COW: u64 = 1 << 56;
    /// The program's rights to the page are cut (`set_page_access`).
    pub const SOFTWARE_RESTRICTED: u64 = 1 << 57;

    fn page(desc: u64) -> bool {
        desc & (DESC_VALID | DESC_PAGE) == DESC_VALID | DESC_PAGE
    }

    fn needs_cow(desc: u64) -> bool {
        page(desc) && desc & SOFTWARE_COW != 0
    }

    /// A page's descriptor given `access` for EL0. A shared copy-on-write
    /// frame stays read-only at EL1 too (the first write from either
    /// faults); a no-access page is EL1's only.
    pub fn with_access(desc: u64, access: PageAccess) -> u64 {
        if !page(desc) {
            return desc;
        }
        let cow = needs_cow(desc);
        let (ap, restricted) = match access {
            PageAccess::ReadWrite if desc & SOFTWARE_RESTRICTED == 0 => return desc,
            PageAccess::ReadWrite => (if cow { AP_RO_EL0 } else { AP_RW_EL0 }, 0),
            PageAccess::ReadOnly => (AP_RO_EL0, SOFTWARE_RESTRICTED),
            PageAccess::NoAccess => (if cow { AP_RO_EL1 } else { AP_RW_EL1 }, SOFTWARE_RESTRICTED),
        };
        (desc & !(AP | SOFTWARE_RESTRICTED)) | ap | restricted
    }

    /// Whether EL0's write fault on the page of `desc` is a copy-on-write
    /// copy to make (else its access violation).
    pub fn program_copies(desc: u64) -> bool {
        needs_cow(desc) && desc & SOFTWARE_RESTRICTED == 0
    }

    /// The rights a copied copy-on-write page (`old`) keeps on its new
    /// descriptor `fresh` (the process's own frame, writable at EL0): a
    /// restricted page stays as restricted.
    pub fn copied(old: u64, fresh: u64) -> u64 {
        if old & SOFTWARE_RESTRICTED == 0 {
            return fresh;
        }
        let ap = if old & AP == AP_RO_EL1 { AP_RW_EL1 } else { AP_RO_EL0 };
        (fresh & !AP) | ap | SOFTWARE_RESTRICTED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod x64 {
        use super::super::x86_64::*;
        use super::PageAccess::*;

        const FRAME: u64 = 0x1234_5000;
        const OWN: u64 = FRAME | PRESENT | WRITABLE | USER;
        const COW: u64 = FRAME | PRESENT | USER | SHARED | COPY_ON_WRITE;

        #[test]
        fn a_read_only_page_faults_on_the_programs_write_and_not_on_the_kernels() {
            let read_only = with_access(OWN, ReadOnly);
            assert_eq!(read_only & (PRESENT | WRITABLE | USER), PRESENT | USER, "readable, a write faults");
            assert!(!program_copies(read_only), "the fault is the program's");
            assert!(kernel_writes(read_only), "the kernel fills it and writes it back");
            assert_eq!(with_access(read_only, ReadWrite), OWN, "made writable again: as it was");
        }

        #[test]
        fn a_no_access_page_is_the_kernels_only_and_stays_mapped() {
            let none = with_access(OWN | NO_EXECUTE, NoAccess);
            assert_eq!(none & (PRESENT | WRITABLE | USER), PRESENT, "present (no page is made there), the program's access faults");
            assert_ne!(none & NO_EXECUTE, 0);
            assert!(kernel_writes(none));
            assert_eq!(with_access(none, ReadWrite), OWN | NO_EXECUTE);
            assert_eq!(with_access(with_access(none, ReadOnly), ReadWrite), OWN | NO_EXECUTE);
        }

        #[test]
        fn a_shared_page_made_read_only_is_copied_by_the_kernel_and_stays_read_only() {
            let read_only = with_access(COW, ReadOnly);
            assert!(needs_copy(read_only), "the kernel copies it before writing");
            assert!(!program_copies(read_only), "the program's write is its access violation");
            let own = copied(read_only, 0x6789_A000);
            assert_eq!(own & 0x000F_FFFF_FFFF_F000, 0x6789_A000);
            assert_eq!(own & (PRESENT | WRITABLE | USER | SHARED | COPY_ON_WRITE), PRESENT | USER);
            assert_eq!(with_access(own, ReadWrite) & (WRITABLE | RESTRICTED), WRITABLE);
            // Made writable again before any write: copy-on-write as before.
            let back = with_access(read_only, ReadWrite);
            assert_eq!(back, COW);
            assert!(program_copies(back));
            assert_eq!(copied(back, 0x6789_A000) & (WRITABLE | USER), WRITABLE | USER);
            // No access: neither the program reads it nor is it copied for it.
            let none = with_access(COW, NoAccess);
            assert_eq!(none & (USER | WRITABLE), 0);
            assert_eq!(copied(none, 0x6789_A000) & (USER | WRITABLE), 0);
        }

        #[test]
        fn an_unmapped_entry_is_left_alone() {
            assert_eq!(with_access(0, ReadOnly), 0);
            assert_eq!(with_access(0, NoAccess), 0);
        }
    }

    mod arm {
        use super::super::aarch64::*;
        use super::PageAccess::*;

        const BASE: u64 = 0x1234_5000 | DESC_VALID | DESC_PAGE | (1 << 10);
        const OWN: u64 = BASE | AP_RW_EL0;
        const COW: u64 = BASE | AP_RO_EL0 | SOFTWARE_COW | (1 << 55);
        const AP: u64 = 0b11 << 6;

        #[test]
        fn a_read_only_page_is_read_only_at_el0_and_comes_back_writable() {
            let read_only = with_access(OWN | UXN, ReadOnly);
            assert_eq!(read_only & AP, AP_RO_EL0);
            assert_ne!(read_only & UXN, 0);
            assert!(!program_copies(read_only));
            assert_eq!(with_access(read_only, ReadWrite), OWN | UXN);
        }

        #[test]
        fn a_no_access_page_is_el1s_only() {
            let none = with_access(OWN, NoAccess);
            assert_eq!(none & AP, AP_RW_EL1, "EL0 neither reads nor writes it");
            assert_eq!(with_access(none, ReadWrite), OWN);
            // A shared frame stays read-only at EL1 too.
            assert_eq!(with_access(COW, NoAccess) & AP, AP_RO_EL1);
        }

        #[test]
        fn a_shared_page_made_read_only_is_no_copy_for_el0_and_stays_read_only_copied() {
            let read_only = with_access(COW, ReadOnly);
            assert!(!program_copies(read_only));
            assert!(program_copies(COW));
            let fresh = 0x6789_A000 | DESC_VALID | DESC_PAGE | AP_RW_EL0;
            assert_eq!(copied(read_only, fresh) & AP, AP_RO_EL0);
            assert_eq!(copied(with_access(COW, NoAccess), fresh) & AP, AP_RW_EL1);
            assert_eq!(copied(COW, fresh), fresh, "an unrestricted copy is the program's to write");
            assert_eq!(with_access(read_only, ReadWrite), COW);
        }
    }
}
