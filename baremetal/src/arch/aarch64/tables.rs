//! ARMv8-A 4 KiB granule stage-1 translation descriptors, TCR/MAIR values,
//! GICv3 SGI target encoding, ESR syndrome decoding, and PSCI function IDs.
//! Kept free of inline assembly so all rules run as host unit tests:
//! `rustc --edition 2021 --test baremetal/src/arch/aarch64/tables.rs`.

#![cfg_attr(not(test), allow(dead_code))]

#[cfg(test)]
#[path = "../../protection.rs"]
#[allow(dead_code)]
mod protection;
#[cfg(test)]
use protection::KernelPage;
#[cfg(not(test))]
use crate::protection::KernelPage;

/// MAIR_EL1 attribute encodings:
/// - AttrIdx 0: Normal memory, Outer & Inner Write-Back Non-transient RW-Allocate.
/// - AttrIdx 1: Normal memory, Outer & Inner Non-cacheable (framebuffer / WC-like).
/// - AttrIdx 2: Device-nGnRnE (strongly ordered MMIO registers).
pub const MAIR_ATTR_NORMAL_WB: u64 = 0xFF;
pub const MAIR_ATTR_NORMAL_NC: u64 = 0x44;
pub const MAIR_ATTR_DEVICE_NGNRNE: u64 = 0x00;
pub const MAIR_VALUE: u64 =
    (MAIR_ATTR_DEVICE_NGNRNE << 16) | (MAIR_ATTR_NORMAL_NC << 8) | MAIR_ATTR_NORMAL_WB;

/// Descriptor type bits `[1:0]`.
pub const DESC_VALID: u64 = 1 << 0;
pub const DESC_TABLE: u64 = 1 << 1;
pub const DESC_PAGE: u64 = 1 << 1;
pub const DESC_BLOCK: u64 = 0;

/// Stage-1 block and page attribute bits (4 KiB granule).
pub const AF: u64 = 1 << 10;
pub const SH_INNER: u64 = 0b11 << 8;

/// Data access permissions `AP[2:1]` in bits `[7:6]`.
pub const AP_RW_EL1: u64 = 0b00 << 6;
pub const AP_RW_EL0: u64 = 0b01 << 6;
pub const AP_RO_EL1: u64 = 0b10 << 6;
pub const AP_RO_EL0: u64 = 0b11 << 6;

/// Execute-never bits.
pub const PXN: u64 = 1 << 53;
pub const UXN: u64 = 1 << 54;

/// OS-managed software bits in `[58:55]`.
pub const SOFTWARE_SHARED: u64 = 1 << 55;
pub const SOFTWARE_COW: u64 = 1 << 56;
/// The program's rights to the page are cut (a read-only or no-access
/// view, #1408): `otw_kernel::page_rights::aarch64`.
pub const SOFTWARE_RESTRICTED: u64 = 1 << 57;

/// Output physical address masks (48-bit OA).
pub const ADDR_MASK_4K: u64 = 0x0000_FFFF_FFFF_F000;
pub const ADDR_MASK_2M: u64 = 0x0000_FFFF_FFE0_0000;

/// PSCI 0.2+ SMC64 / HVC64 and 32-bit function IDs.
pub const PSCI_CPU_ON_64: u64 = 0xC400_0003;
pub const PSCI_SYSTEM_OFF: u64 = 0x8400_0008;
pub const PSCI_SYSTEM_RESET: u64 = 0x8400_0009;

/// TCR_EL1 for 48-bit lower (`TTBR0_EL1`) and upper (`TTBR1_EL1`) address
/// spaces using a 4 KiB translation granule and Inner Shareable WBWA walks.
pub fn tcr_el1(pa_range_bits: u64) -> u64 {
    let t0sz = 16u64;
    let irgn0 = 0b01u64 << 8;
    let orgn0 = 0b01u64 << 10;
    let sh0 = 0b11u64 << 12;
    let tg0 = 0b00u64 << 14; // 4 KiB
    let t1sz = 16u64 << 16;
    let irgn1 = 0b01u64 << 24;
    let orgn1 = 0b01u64 << 26;
    let sh1 = 0b11u64 << 28;
    let tg1 = 0b10u64 << 30; // 4 KiB (ARMv8 TG1 encoding)
    let ips = (pa_range_bits & 0b111) << 32;
    t0sz | irgn0 | orgn0 | sh0 | tg0 | t1sz | irgn1 | orgn1 | sh1 | tg1 | ips
}

/// Stage-1 L3 4 KiB page descriptor for a kernel Normal Write-Back page.
/// EL0 never receives access (`UXN` is always set; `AP` is EL1-only).
pub fn kernel_page_desc(phys: u64, kind: KernelPage) -> u64 {
    let base = (phys & ADDR_MASK_4K) | DESC_VALID | DESC_PAGE | AF | SH_INNER | UXN;
    match kind {
        KernelPage::Code => base | AP_RO_EL1,
        KernelPage::Constant => base | AP_RO_EL1 | PXN,
        KernelPage::Data => base | AP_RW_EL1 | PXN,
        KernelPage::Mixed => base | AP_RW_EL1,
    }
}

/// Stage-1 L2 2 MiB block descriptor (`attr_index`: 0 = Normal WB,
/// 1 = Normal NC, 2 = Device-nGnRnE).
pub fn block_2m_desc(phys: u64, attr_index: u64, executable_el1: bool) -> u64 {
    let attr = (attr_index & 0b111) << 2;
    let sh = if attr_index == 2 { 0 } else { SH_INNER };
    let pxn = if executable_el1 { 0 } else { PXN };
    (phys & ADDR_MASK_2M) | DESC_VALID | DESC_BLOCK | attr | sh | AF | AP_RW_EL1 | pxn | UXN
}

/// Stage-1 L3 4 KiB page descriptor for MMIO device registers (`Device-nGnRnE`).
pub fn device_page_desc(phys: u64) -> u64 {
    (phys & ADDR_MASK_4K) | DESC_VALID | DESC_PAGE | (2 << 2) | AF | AP_RW_EL1 | PXN | UXN
}

/// Stage-1 L3 4 KiB page descriptor for a user page (Normal WB, RW at EL0+EL1,
/// never executable at EL1).
pub fn user_page_desc(phys: u64, shared: bool, executable: bool) -> u64 {
    (phys & ADDR_MASK_4K)
        | DESC_VALID
        | DESC_PAGE
        | AF
        | SH_INNER
        | AP_RW_EL0
        | PXN
        | if executable { 0 } else { UXN }
        | if shared { SOFTWARE_SHARED } else { 0 }
}

/// Stage-1 L3 4 KiB page descriptor for a copy-on-write user page: mapped
/// read-only at both EL0 and EL1 so the first write from either faults.
pub fn cow_page_desc(phys: u64, executable: bool) -> u64 {
    (phys & ADDR_MASK_4K)
        | DESC_VALID
        | DESC_PAGE
        | AF
        | SH_INNER
        | AP_RO_EL0
        | PXN
        | if executable { 0 } else { UXN }
        | SOFTWARE_SHARED
        | SOFTWARE_COW
}

/// Whether `desc` is a valid L3 page marked copy-on-write.
pub fn needs_cow(desc: u64) -> bool {
    let required = DESC_VALID | DESC_PAGE | SOFTWARE_COW;
    desc & required == required
}

/// Updated descriptor after copying a CoW frame to `new_phys`: private to the
/// process (`SOFTWARE_SHARED` and `SOFTWARE_COW` cleared), writable, preserving
/// user executability (`UXN`).
pub fn copied_cow_desc(old_desc: u64, new_phys: u64) -> u64 {
    user_page_desc(new_phys, false, old_desc & UXN == 0)
}

/// Whether `ICC_SGI1R_EL1` can name the PE with `mpidr`: its target list has
/// 16 bits, and a GIC with `range_selector` (`RSS`) picks which 16 of the
/// `Aff0` values they are.
pub fn sgi1r_reaches(mpidr: u64, range_selector: bool) -> bool {
    range_selector || mpidr & 0xFF < 16
}

/// GICv3 `ICC_SGI1R_EL1` value targeting the single PE with `mpidr`, one
/// `sgi1r_reaches`.
pub fn sgi1r_for_mpidr(mpidr: u64, intid: u8) -> u64 {
    let aff3 = ((mpidr >> 32) & 0xFF) << 48;
    let range = ((mpidr >> 4) & 0xF) << 44;
    let aff2 = ((mpidr >> 16) & 0xFF) << 32;
    let intid_bits = ((intid as u64) & 0xF) << 24;
    let aff1 = ((mpidr >> 8) & 0xFF) << 16;
    let target_list = 1u64 << (mpidr & 0xF);
    aff3 | range | aff2 | intid_bits | aff1 | target_list
}

/// Decode `ESR_EL1` into `(description, ec, iss)`.
pub fn esr_summary(esr: u64) -> (&'static str, u8, u32) {
    let ec = ((esr >> 26) & 0x3F) as u8;
    let iss = (esr & 0x01FF_FFFF) as u32;
    let kind = match ec {
        0x00 => "unknown reason",
        0x01 => "trapped WF* instruction",
        0x07 => "access to SVE, Advanced SIMD or FP",
        0x0E => "illegal execution state",
        0x11 => "SVC in AArch32",
        0x15 => "SVC in AArch64",
        0x18 => "trapped MSR, MRS or system instruction",
        0x19 => "access to SVE",
        0x1C => "pointer authentication failure",
        0x20 => "instruction abort from lower EL",
        0x21 => "instruction abort from current EL",
        0x22 => "PC alignment fault",
        0x24 => "data abort from lower EL",
        0x25 => "data abort from current EL",
        0x26 => "SP alignment fault",
        0x28 => "trapped FP exception in AArch32",
        0x2C => "trapped FP exception in AArch64",
        0x2F => "SError interrupt",
        0x30 => "breakpoint from lower EL",
        0x31 => "breakpoint from current EL",
        0x32 => "software step from lower EL",
        0x33 => "software step from current EL",
        0x34 => "watchpoint from lower EL",
        0x35 => "watchpoint from current EL",
        0x38 => "BKPT instruction in AArch32",
        0x3C => "BRK instruction in AArch64",
        _ => "unrecognized exception class",
    };
    (kind, ec, iss)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AP_MASK: u64 = 0b11 << 6;
    const SH_MASK: u64 = 0b11 << 8;
    const ATTR_MASK: u64 = 0b111 << 2;

    #[test]
    fn mair_psci_and_descriptor_constants_match_armv8() {
        assert_eq!(MAIR_VALUE, 0x00_44_FF);
        assert_eq!(MAIR_VALUE & 0xFF, MAIR_ATTR_NORMAL_WB);
        assert_eq!((MAIR_VALUE >> 8) & 0xFF, MAIR_ATTR_NORMAL_NC);
        assert_eq!((MAIR_VALUE >> 16) & 0xFF, MAIR_ATTR_DEVICE_NGNRNE);

        assert_eq!(DESC_VALID | DESC_TABLE, 0b11);
        assert_eq!(DESC_VALID | DESC_PAGE, 0b11);
        assert_eq!(DESC_VALID | DESC_BLOCK, 0b01);

        assert_eq!(ADDR_MASK_4K, 0x0000_FFFF_FFFF_F000);
        assert_eq!(ADDR_MASK_2M, 0x0000_FFFF_FFE0_0000);

        assert_eq!(PSCI_CPU_ON_64, 0xC400_0003);
        assert_eq!(PSCI_SYSTEM_OFF, 0x8400_0008);
        assert_eq!(PSCI_SYSTEM_RESET, 0x8400_0009);
    }

    #[test]
    fn tcr_el1_configures_48bit_4k_both_halves_and_ips() {
        let tcr = tcr_el1(0b101);
        assert_eq!(tcr & 0x3F, 16, "T0SZ = 16 (48-bit lower half)");
        assert_eq!((tcr >> 8) & 0b11, 0b01, "IRGN0 = WBWA");
        assert_eq!((tcr >> 10) & 0b11, 0b01, "ORGN0 = WBWA");
        assert_eq!((tcr >> 12) & 0b11, 0b11, "SH0 = Inner Shareable");
        assert_eq!((tcr >> 14) & 0b11, 0b00, "TG0 = 4 KiB");
        assert_eq!((tcr >> 16) & 0x3F, 16, "T1SZ = 16 (48-bit upper half)");
        assert_eq!((tcr >> 24) & 0b11, 0b01, "IRGN1 = WBWA");
        assert_eq!((tcr >> 26) & 0b11, 0b01, "ORGN1 = WBWA");
        assert_eq!((tcr >> 28) & 0b11, 0b11, "SH1 = Inner Shareable");
        assert_eq!((tcr >> 30) & 0b11, 0b10, "TG1 = 4 KiB (0b10 in ARMv8)");
        assert_eq!((tcr >> 32) & 0b111, 0b101, "IPS = 48-bit PA");

        // Upper garbage bits in pa_range_bits are masked to 3 bits.
        assert_eq!((tcr_el1(0xFA) >> 32) & 0xFF, 0xFA & 0b111);
        assert_eq!((tcr_el1(0) >> 32) & 0b111, 0);
    }

    #[test]
    fn kernel_pages_enforce_wx_and_keep_el0_out() {
        let raw_phys = 0xFFFF_0001_2345_6FFF;
        let expected_phys = 0x0000_0001_2345_6000;

        let code = kernel_page_desc(raw_phys, KernelPage::Code);
        let constant = kernel_page_desc(raw_phys, KernelPage::Constant);
        let data = kernel_page_desc(raw_phys, KernelPage::Data);
        let mixed = kernel_page_desc(raw_phys, KernelPage::Mixed);

        for desc in [code, constant, data, mixed] {
            assert_eq!(desc & ADDR_MASK_4K, expected_phys);
            assert_eq!(desc & 0b11, DESC_VALID | DESC_PAGE);
            assert_ne!(desc & AF, 0);
            assert_eq!(desc & SH_MASK, SH_INNER);
            assert_eq!(desc & ATTR_MASK, 0, "Normal WB (AttrIdx 0)");
            assert_ne!(desc & UXN, 0, "EL0 may never execute kernel pages");
            assert_eq!(desc & (1 << 6), 0, "EL0 has no data access");
        }

        assert_eq!(code & AP_MASK, AP_RO_EL1);
        assert_eq!(code & PXN, 0, "kernel code executes at EL1");

        assert_eq!(constant & AP_MASK, AP_RO_EL1);
        assert_ne!(constant & PXN, 0, "constants never execute");

        assert_eq!(data & AP_MASK, AP_RW_EL1);
        assert_ne!(data & PXN, 0, "data never executes");

        assert_eq!(mixed & AP_MASK, AP_RW_EL1);
        assert_eq!(mixed & PXN, 0, "mixed image page may execute at EL1");
    }

    #[test]
    fn block_2m_and_device_pages_encode_attributes_and_shareability() {
        let exec_wb = block_2m_desc(0x403F_FFFF, 0, true);
        assert_eq!(exec_wb & ADDR_MASK_2M, 0x4020_0000);
        assert_eq!(exec_wb & 0b11, DESC_VALID | DESC_BLOCK);
        assert_eq!(exec_wb & ATTR_MASK, 0 << 2);
        assert_eq!(exec_wb & SH_MASK, SH_INNER);
        assert_ne!(exec_wb & AF, 0);
        assert_eq!(exec_wb & AP_MASK, AP_RW_EL1);
        assert_eq!(exec_wb & PXN, 0);
        assert_ne!(exec_wb & UXN, 0);

        let data_wb = block_2m_desc(0x4020_0000, 0, false);
        assert_ne!(data_wb & PXN, 0);
        assert_ne!(data_wb & UXN, 0);

        let fb_nc = block_2m_desc(0x8040_0000, 1, false);
        assert_eq!(fb_nc & ATTR_MASK, 1 << 2);
        assert_eq!(fb_nc & SH_MASK, SH_INNER);
        assert_ne!(fb_nc & PXN, 0);

        let dev_2m = block_2m_desc(0x0800_0000, 2, false);
        assert_eq!(dev_2m & ATTR_MASK, 2 << 2);
        assert_eq!(dev_2m & SH_MASK, 0, "Device memory must not set Inner Shareable");
        assert_ne!(dev_2m & (PXN | UXN), 0);

        let dev_4k = device_page_desc(0x0900_0ABC);
        assert_eq!(dev_4k & ADDR_MASK_4K, 0x0900_0000);
        assert_eq!(dev_4k & 0b11, DESC_VALID | DESC_PAGE);
        assert_eq!(dev_4k & ATTR_MASK, 2 << 2);
        assert_eq!(dev_4k & SH_MASK, 0);
        assert_ne!(dev_4k & AF, 0);
        assert_eq!(dev_4k & AP_MASK, AP_RW_EL1);
        assert_eq!(dev_4k & (PXN | UXN), PXN | UXN);
    }

    #[test]
    fn user_and_cow_pages_round_trip_permissions_and_ownership() {
        for shared in [false, true] {
            for executable in [false, true] {
                let d = user_page_desc(0x1234_5000, shared, executable);
                assert_eq!(d & ADDR_MASK_4K, 0x1234_5000);
                assert_eq!(d & 0b11, DESC_VALID | DESC_PAGE);
                assert_ne!(d & AF, 0);
                assert_eq!(d & SH_MASK, SH_INNER);
                assert_eq!(d & AP_MASK, AP_RW_EL0);
                assert_ne!(d & PXN, 0, "kernel never executes user pages");
                assert_eq!(d & UXN == 0, executable);
                assert_eq!(d & SOFTWARE_SHARED != 0, shared);
                assert_eq!(d & SOFTWARE_COW, 0);
                assert!(!needs_cow(d));
            }
        }

        let cow_rx = cow_page_desc(0x2222_3000, true);
        let cow_ro = cow_page_desc(0x2222_3000, false);
        for (cow, exec) in [(cow_rx, true), (cow_ro, false)] {
            assert_eq!(cow & ADDR_MASK_4K, 0x2222_3000);
            assert_eq!(cow & 0b11, DESC_VALID | DESC_PAGE);
            assert_eq!(cow & AP_MASK, AP_RO_EL0, "read-only to both EL0 and EL1");
            assert_ne!(cow & PXN, 0);
            assert_eq!(cow & UXN == 0, exec);
            assert_ne!(cow & SOFTWARE_SHARED, 0);
            assert_ne!(cow & SOFTWARE_COW, 0);
            assert!(needs_cow(cow));

            let copied = copied_cow_desc(cow, 0x9876_5000);
            assert_eq!(copied & ADDR_MASK_4K, 0x9876_5000);
            assert_eq!(copied & AP_MASK, AP_RW_EL0, "writable after copy");
            assert_eq!(copied & (SOFTWARE_SHARED | SOFTWARE_COW), 0);
            assert!(!needs_cow(copied));
            assert_ne!(copied & PXN, 0);
            assert_eq!(copied & UXN == 0, exec);
        }

        assert!(!needs_cow(0));
        assert!(!needs_cow(SOFTWARE_COW));
    }

    #[test]
    fn sgi1r_encodes_affinity_levels_target_list_and_intid() {
        assert_eq!(sgi1r_for_mpidr(0x8000_0000, 0), 1);

        // Aff3 = 0xAA, RES1/MT in [31:24] = 0xC1 (ignored), Aff2 = 0xBB, Aff1 = 0xCC, Aff0 = 5.
        let mpidr = (0xAAu64 << 32) | (0xC1u64 << 24) | (0xBBu64 << 16) | (0xCCu64 << 8) | 5;
        let sgi = sgi1r_for_mpidr(mpidr, 7);
        assert_eq!((sgi >> 48) & 0xFF, 0xAA);
        assert_eq!((sgi >> 40) & 0xFF, 0, "IRM = 0, RS = 0");
        assert_eq!((sgi >> 32) & 0xFF, 0xBB);
        assert_eq!((sgi >> 24) & 0xF, 7);
        assert_eq!((sgi >> 16) & 0xFF, 0xCC);
        assert_eq!(sgi & 0xFFFF, 1 << 5);
    }

    #[test]
    fn sgi1r_names_each_of_256_cpus_of_one_cluster_apart() {
        let mut values: Vec<u64> = (0..256).map(|aff0| sgi1r_for_mpidr(aff0, 0)).collect();
        assert_eq!(values[0x25], 2 << 44 | 1 << 5);
        values.sort();
        values.dedup();
        assert_eq!(values.len(), 256);
        // Without the range selector only the first 16 can be named: the
        // others must not be taken for one of them.
        assert_eq!((0..256).filter(|&aff0| sgi1r_reaches(aff0, false)).collect::<Vec<_>>(), (0..16).collect::<Vec<_>>());
        assert!((0..256).all(|aff0| sgi1r_reaches(aff0, true)));
    }

    #[test]
    fn esr_summary_extracts_ec_iss_and_labels() {
        let svc = (0x15u64 << 26) | (1 << 25) | 0x0080;
        let (label, ec, iss) = esr_summary(svc);
        assert_eq!(ec, 0x15);
        assert_eq!(iss, 0x0080);
        assert!(label.contains("SVC"));

        let dabort = (0x24u64 << 26) | (1 << 25) | 0x0047;
        let (label, ec, iss) = esr_summary(dabort);
        assert_eq!(ec, 0x24);
        assert_eq!(iss, 0x0047);
        assert!(label.contains("data abort"));

        let brk = (0x3Cu64 << 26) | 0xF000;
        let (label, ec, iss) = esr_summary(brk);
        assert_eq!(ec, 0x3C);
        assert_eq!(iss, 0xF000);
        assert!(label.contains("BRK"));

        let (label, ec, iss) = esr_summary((0x3Fu64 << 26) | 0x01FF_FFFF);
        assert_eq!(ec, 0x3F);
        assert_eq!(iss, 0x01FF_FFFF);
        assert!(!label.is_empty());
    }
}
