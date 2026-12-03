//! Pure byte-slice parsers for ACPI system description tables used across
//! `x86_64` and `aarch64` (`MADT`/`APIC`, `FADT` `ARM_BOOT_ARCH`, `MCFG`,
//! `GTDT`, and `SPCR`). Kept free of hardware pointers so all parsers run
//! as host unit tests: `rustc --edition 2021 --test baremetal/src/acpi_tables.rs`.

extern crate alloc;

use alloc::vec::Vec;

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GiccEntry {
    pub uid: u32,
    pub mpidr: u64,
    pub enabled: bool,
    pub gicc_base: u64,
    pub gicr_base: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GicdInfo {
    pub base: u64,
    pub version: u8,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GicrRange {
    pub base: u64,
    pub length: u32,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EcamSegment {
    pub base: u64,
    pub segment: u16,
    pub start_bus: u8,
    pub end_bus: u8,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialKind {
    Pl011,
    Sbsa,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerialPort {
    pub kind: SerialKind,
    pub base: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerInfo {
    pub virtual_gsiv: u32,
    pub virtual_flags: u32,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmBootArch {
    pub psci_compliant: bool,
    pub psci_use_hvc: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MadtParsed {
    pub cpus: Vec<u32>,
    pub io_apics: Vec<(u64, u32)>,
    pub overrides: Vec<(u8, u32, u16)>,
    pub gicc: Vec<GiccEntry>,
    pub gicd: Option<GicdInfo>,
    pub gicr: Vec<GicrRange>,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .unwrap_or(0)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    bytes
        .get(at..at + 8)
        .and_then(|b| b.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

fn table_slice<'a>(bytes: &'a [u8], signature: &[u8; 4], min_len: usize) -> Option<&'a [u8]> {
    if bytes.get(0..4)? != signature {
        return None;
    }
    let len = (u32_at(bytes, 4) as usize).min(bytes.len());
    if len < min_len {
        return None;
    }
    Some(&bytes[..len])
}

/// Parse MADT (`"APIC"`) interrupt controller structures starting at offset 44:
/// - `0x00`: Processor Local APIC
/// - `0x01`: I/O APIC
/// - `0x02`: Interrupt Source Override
/// - `0x09`: Processor Local x2APIC
/// - `0x0B`: GIC CPU Interface (`GICC`, ACPI 6.x layout: UID `+8`, Flags `+12`,
///   GICC Physical Base `+32`, GICR Base `+60`, MPIDR `+68`)
/// - `0x0C`: GIC Distributor (`GICD`, Base `+8`, Version `+20`)
/// - `0x0E`: GIC Redistributor (`GICR`, Discovery Base `+4`, Length `+12`)
pub fn parse_madt(bytes: &[u8]) -> MadtParsed {
    let mut out = MadtParsed::default();
    let Some(t) = table_slice(bytes, b"APIC", 44) else {
        return out;
    };
    let mut at = 44;
    while at + 2 <= t.len() {
        let kind = t[at];
        let size = t[at + 1] as usize;
        if size < 2 || at + size > t.len() {
            break;
        }
        let entry = &t[at..at + size];
        match kind {
            0x00 if size >= 8 => {
                let id = entry[3] as u32;
                let flags = u32_at(entry, 4);
                if flags & 3 != 0 && !out.cpus.contains(&id) {
                    out.cpus.push(id);
                }
            }
            0x01 if size >= 12 => {
                out.io_apics.push((u32_at(entry, 4) as u64, u32_at(entry, 8)));
            }
            0x02 if size >= 10 => {
                out.overrides.push((entry[3], u32_at(entry, 4), u16_at(entry, 8)));
            }
            0x09 if size >= 12 => {
                let id = u32_at(entry, 4);
                let flags = u32_at(entry, 8);
                if flags & 3 != 0 && !out.cpus.contains(&id) {
                    out.cpus.push(id);
                }
            }
            0x0B if size >= 76 => {
                out.gicc.push(GiccEntry {
                    uid: u32_at(entry, 8),
                    enabled: u32_at(entry, 12) & 1 != 0,
                    gicc_base: u64_at(entry, 32),
                    gicr_base: u64_at(entry, 60),
                    mpidr: u64_at(entry, 68),
                });
            }
            0x0C if size >= 24 => {
                out.gicd = Some(GicdInfo {
                    base: u64_at(entry, 8),
                    version: entry[20],
                });
            }
            0x0E if size >= 16 => {
                out.gicr.push(GicrRange {
                    base: u64_at(entry, 4),
                    length: u32_at(entry, 12),
                });
            }
            _ => {}
        }
        at += size;
    }
    out
}

/// Parse FADT (`"FACP"`) `ARM_BOOT_ARCH` (`u16` at offset `+129`).
pub fn parse_fadt_arm_boot(bytes: &[u8]) -> ArmBootArch {
    let Some(t) = table_slice(bytes, b"FACP", 131) else {
        return ArmBootArch::default();
    };
    let flags = u16_at(t, 129);
    ArmBootArch {
        psci_compliant: flags & (1 << 0) != 0,
        psci_use_hvc: flags & (1 << 1) != 0,
    }
}

/// Parse PCIe ECAM allocation structures from `"MCFG"` (16-byte entries from `+44`).
pub fn parse_mcfg(bytes: &[u8]) -> Vec<EcamSegment> {
    let Some(t) = table_slice(bytes, b"MCFG", 44) else {
        return Vec::new();
    };
    let mut segments = Vec::new();
    let mut at = 44;
    while at + 16 <= t.len() {
        segments.push(EcamSegment {
            base: u64_at(t, at),
            segment: u16_at(t, at + 8),
            start_bus: t[at + 10],
            end_bus: t[at + 11],
        });
        at += 16;
    }
    segments
}

/// Parse `"GTDT"` Virtual EL1 Timer GSIV (`+64`) and Flags (`+68`) per ACPI 6.x Table 5.118.
pub fn parse_gtdt(bytes: &[u8]) -> Option<TimerInfo> {
    let t = table_slice(bytes, b"GTDT", 72)?;
    Some(TimerInfo {
        virtual_gsiv: u32_at(t, 64),
        virtual_flags: u32_at(t, 68),
    })
}

/// Parse `"SPCR"` MMIO serial port (`0x03` PL011, `0x0D`/`0x0E` ARM SBSA; System Memory GAS at `+40`).
pub fn parse_spcr(bytes: &[u8]) -> Option<SerialPort> {
    let t = table_slice(bytes, b"SPCR", 52)?;
    let kind = match t[36] {
        0x03 => SerialKind::Pl011,
        0x0D | 0x0E => SerialKind::Sbsa,
        _ => return None,
    };
    if t[40] != 0 {
        return None;
    }
    let base = u64_at(t, 44);
    if base == 0 {
        return None;
    }
    Some(SerialPort { kind, base })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn make_table(sig: &[u8; 4], total_len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; total_len];
        buf[0..4].copy_from_slice(sig);
        buf[4..8].copy_from_slice(&(total_len as u32).to_le_bytes());
        buf[8] = 3;
        buf
    }

    fn put_u16(buf: &mut [u8], at: usize, val: u16) {
        buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
    }

    fn put_u32(buf: &mut [u8], at: usize, val: u32) {
        buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn put_u64(buf: &mut [u8], at: usize, val: u64) {
        buf[at..at + 8].copy_from_slice(&val.to_le_bytes());
    }

    #[test]
    fn madt_parses_x86_apic_ioapic_overrides_and_x2apic() {
        let mut madt = make_table(b"APIC", 44);
        // Type 0: Local APIC (enabled, id 0).
        madt.extend_from_slice(&[0, 8, 0, 0, 1, 0, 0, 0]);
        // Type 0: Local APIC (online-capable bit 1, id 2).
        madt.extend_from_slice(&[0, 8, 1, 2, 2, 0, 0, 0]);
        // Type 0: Local APIC (disabled, id 7 -> ignored).
        madt.extend_from_slice(&[0, 8, 2, 7, 0, 0, 0, 0]);
        // Type 0: Duplicate id 0 -> deduplicated.
        madt.extend_from_slice(&[0, 8, 3, 0, 1, 0, 0, 0]);
        // Type 1: I/O APIC at 0xFEC0_0000, GSI base 0.
        let mut ioapic = [0u8; 12];
        ioapic[0] = 1;
        ioapic[1] = 12;
        put_u32(&mut ioapic, 4, 0xFEC0_0000);
        put_u32(&mut ioapic, 8, 0);
        madt.extend_from_slice(&ioapic);
        // Type 2: Interrupt Source Override (IRQ 0 -> GSI 2, flags 0x000F).
        let mut iso = [0u8; 10];
        iso[0] = 2;
        iso[1] = 10;
        iso[3] = 0;
        put_u32(&mut iso, 4, 2);
        put_u16(&mut iso, 8, 0x000F);
        madt.extend_from_slice(&iso);
        // Type 9: Local x2APIC (id 0x104, enabled).
        let mut x2 = [0u8; 16];
        x2[0] = 9;
        x2[1] = 16;
        put_u32(&mut x2, 4, 0x104);
        put_u32(&mut x2, 8, 1);
        madt.extend_from_slice(&x2);

        let len = madt.len() as u32;
        put_u32(&mut madt, 4, len);

        let parsed = parse_madt(&madt);
        assert_eq!(parsed.cpus, vec![0, 2, 0x104]);
        assert_eq!(parsed.io_apics, vec![(0xFEC0_0000, 0)]);
        assert_eq!(parsed.overrides, vec![(0, 2, 0x000F)]);
        assert!(parsed.gicc.is_empty());
        assert_eq!(parsed.gicd, None);
        assert!(parsed.gicr.is_empty());
    }

    #[test]
    fn madt_parses_arm64_gicc_gicd_and_gicr() {
        let mut madt = make_table(b"APIC", 44);

        // ACPI 6.x Type 0x0B GICC (80 bytes): CPU 0 enabled.
        let mut gicc0 = [0u8; 80];
        gicc0[0] = 0x0B;
        gicc0[1] = 80;
        put_u32(&mut gicc0, 4, 0); // CPU Interface Number
        put_u32(&mut gicc0, 8, 10); // ACPI Processor UID
        put_u32(&mut gicc0, 12, 1); // Flags: Enabled
        put_u64(&mut gicc0, 32, 0x0801_0000); // GICC Physical Base Address
        put_u64(&mut gicc0, 60, 0x080A_0000); // GICR Base Address
        put_u64(&mut gicc0, 68, 0x8000_0000); // MPIDR
        madt.extend_from_slice(&gicc0);

        // ACPI 5.0 Type 0x0B GICC (76 bytes): CPU 1 disabled (bit 1 perf mode set, bit 0 clear).
        let mut gicc1 = [0u8; 76];
        gicc1[0] = 0x0B;
        gicc1[1] = 76;
        put_u32(&mut gicc1, 8, 11);
        put_u32(&mut gicc1, 12, 0b10);
        put_u64(&mut gicc1, 32, 0x0801_0000);
        put_u64(&mut gicc1, 60, 0x080C_0000);
        put_u64(&mut gicc1, 68, 0x8000_0001);
        madt.extend_from_slice(&gicc1);

        // Type 0x0C GICD (24 bytes): base 0x0800_0000, version 3.
        let mut gicd = [0u8; 24];
        gicd[0] = 0x0C;
        gicd[1] = 24;
        put_u64(&mut gicd, 8, 0x0800_0000);
        gicd[20] = 3;
        madt.extend_from_slice(&gicd);

        // Type 0x0E GICR (16 bytes): discovery range 0x080A_0000, length 0x00F6_0000.
        let mut gicr = [0u8; 16];
        gicr[0] = 0x0E;
        gicr[1] = 16;
        put_u64(&mut gicr, 4, 0x080A_0000);
        put_u32(&mut gicr, 12, 0x00F6_0000);
        madt.extend_from_slice(&gicr);

        let len = madt.len() as u32;
        put_u32(&mut madt, 4, len);

        let parsed = parse_madt(&madt);
        assert_eq!(
            parsed.gicc,
            vec![
                GiccEntry {
                    uid: 10,
                    mpidr: 0x8000_0000,
                    enabled: true,
                    gicc_base: 0x0801_0000,
                    gicr_base: 0x080A_0000,
                },
                GiccEntry {
                    uid: 11,
                    mpidr: 0x8000_0001,
                    enabled: false,
                    gicc_base: 0x0801_0000,
                    gicr_base: 0x080C_0000,
                },
            ]
        );
        assert_eq!(parsed.gicd, Some(GicdInfo { base: 0x0800_0000, version: 3 }));
        assert_eq!(parsed.gicr, vec![GicrRange { base: 0x080A_0000, length: 0x00F6_0000 }]);
    }

    #[test]
    fn fadt_arm_boot_arch_parses_psci_and_hvc_flags() {
        let mut fadt = make_table(b"FACP", 268);
        put_u16(&mut fadt, 129, 0x0001);
        assert_eq!(
            parse_fadt_arm_boot(&fadt),
            ArmBootArch { psci_compliant: true, psci_use_hvc: false }
        );

        put_u16(&mut fadt, 129, 0x0003);
        assert_eq!(
            parse_fadt_arm_boot(&fadt),
            ArmBootArch { psci_compliant: true, psci_use_hvc: true }
        );

        let short_fadt = make_table(b"FACP", 116);
        assert_eq!(parse_fadt_arm_boot(&short_fadt), ArmBootArch::default());
        assert_eq!(parse_fadt_arm_boot(&make_table(b"DSDT", 268)), ArmBootArch::default());
    }

    #[test]
    fn mcfg_parses_multiple_ecam_segments() {
        let mut mcfg = make_table(b"MCFG", 44 + 32);
        put_u64(&mut mcfg, 44, 0x40_1000_0000);
        put_u16(&mut mcfg, 44 + 8, 0);
        mcfg[44 + 10] = 0;
        mcfg[44 + 11] = 0xFF;

        put_u64(&mut mcfg, 60, 0x50_0000_0000);
        put_u16(&mut mcfg, 60 + 8, 1);
        mcfg[60 + 10] = 0x10;
        mcfg[60 + 11] = 0x7F;

        assert_eq!(
            parse_mcfg(&mcfg),
            vec![
                EcamSegment { base: 0x40_1000_0000, segment: 0, start_bus: 0, end_bus: 0xFF },
                EcamSegment { base: 0x50_0000_0000, segment: 1, start_bus: 0x10, end_bus: 0x7F },
            ]
        );
        assert!(parse_mcfg(&make_table(b"MCFG", 40)).is_empty());
        assert!(parse_mcfg(&make_table(b"APIC", 60)).is_empty());
    }

    #[test]
    fn gtdt_parses_virtual_timer_gsiv_and_flags() {
        let mut gtdt = make_table(b"GTDT", 96);
        put_u64(&mut gtdt, 36, u64::MAX); // CntControlBase
        put_u32(&mut gtdt, 48, 29); // Secure EL1 Timer GSIV
        put_u32(&mut gtdt, 52, 1);
        put_u32(&mut gtdt, 56, 30); // Non-Secure EL1 Timer GSIV
        put_u32(&mut gtdt, 60, 1);
        put_u32(&mut gtdt, 64, 27); // Virtual EL1 Timer GSIV
        put_u32(&mut gtdt, 68, 0x04); // Virtual EL1 Timer Flags (active-low level)
        put_u32(&mut gtdt, 72, 26); // EL2 Timer GSIV
        put_u32(&mut gtdt, 76, 1);

        assert_eq!(
            parse_gtdt(&gtdt),
            Some(TimerInfo { virtual_gsiv: 27, virtual_flags: 0x04 })
        );
        assert_eq!(parse_gtdt(&gtdt[..68]), None);
        assert_eq!(parse_gtdt(&make_table(b"FACP", 96)), None);
    }

    #[test]
    fn spcr_parses_pl011_and_sbsa_mmio_and_rejects_others() {
        let mut spcr = make_table(b"SPCR", 80);
        spcr[36] = 0x03; // PL011
        spcr[40] = 0; // System Memory
        put_u64(&mut spcr, 44, 0x0900_0000);
        assert_eq!(parse_spcr(&spcr), Some(SerialPort { kind: SerialKind::Pl011, base: 0x0900_0000 }));

        spcr[36] = 0x0D; // ARM SBSA (2.x)
        assert_eq!(parse_spcr(&spcr), Some(SerialPort { kind: SerialKind::Sbsa, base: 0x0900_0000 }));

        spcr[36] = 0x0E; // ARM SBSA Generic UART
        assert_eq!(parse_spcr(&spcr), Some(SerialPort { kind: SerialKind::Sbsa, base: 0x0900_0000 }));

        // System I/O space (1) instead of MMIO (0) -> None.
        spcr[40] = 1;
        assert_eq!(parse_spcr(&spcr), None);

        // x86 16550 UART (0) -> None.
        spcr[40] = 0;
        spcr[36] = 0x00;
        assert_eq!(parse_spcr(&spcr), None);

        // Zero base address -> None.
        spcr[36] = 0x03;
        put_u64(&mut spcr, 44, 0);
        assert_eq!(parse_spcr(&spcr), None);

        assert_eq!(parse_spcr(&spcr[..50]), None);
    }

    #[test]
    fn malformed_and_truncated_tables_never_panic() {
        assert_eq!(parse_madt(&[]), MadtParsed::default());
        assert_eq!(parse_fadt_arm_boot(&[]), ArmBootArch::default());
        assert!(parse_mcfg(&[]).is_empty());
        assert_eq!(parse_gtdt(&[]), None);
        assert_eq!(parse_spcr(&[]), None);

        // MADT with bogus header length > slice len, truncated entry, and size=0 loop trap.
        let mut madt = make_table(b"APIC", 44);
        madt.extend_from_slice(&[0x0B, 80, 0, 0]); // claims 80 bytes, only 4 left
        put_u32(&mut madt, 4, 9999);
        assert_eq!(parse_madt(&madt), MadtParsed::default());

        let mut zero_size = make_table(b"APIC", 44);
        zero_size.extend_from_slice(&[0, 0, 0, 0]);
        let len = zero_size.len() as u32;
        put_u32(&mut zero_size, 4, len);
        assert_eq!(parse_madt(&zero_size), MadtParsed::default());
    }
}
