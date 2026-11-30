//! The FADT (signature "FACP"): where the machine's fixed ACPI hardware
//! is — the PM1 event and control registers (power and sleep buttons,
//! sleeping), the general-purpose event blocks, the reset register — and
//! how the SCI interrupt and the switch into ACPI mode work. And the FACS,
//! where the firmware wakes the machine from sleep.

/// A Generic Address Structure: a register in some address space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gas {
    /// 0 system memory, 1 system I/O, 2 PCI configuration space.
    pub space: u8,
    pub bit_width: u8,
    pub bit_offset: u8,
    /// 0 undefined (legacy), 1 byte, 2 word, 3 dword, 4 qword.
    pub access_size: u8,
    pub address: u64,
}

impl Gas {
    pub fn parse(bytes: &[u8]) -> Option<Gas> {
        let b = bytes.get(..12)?;
        Some(Gas { space: b[0], bit_width: b[1], bit_offset: b[2], access_size: b[3], address: u64::from_le_bytes(b[4..12].try_into().ok()?) })
    }

    pub fn present(&self) -> bool {
        self.address != 0
    }

    /// An I/O port register of `bits` from a 32-bit block address (the
    /// FADT's ACPI 1.0 fields).
    fn io(address: u32, bytes: u8) -> Gas {
        Gas { space: 1, bit_width: bytes.saturating_mul(8), bit_offset: 0, access_size: 0, address: address as u64 }
    }

    /// The same register `offset` bytes on, `bytes` wide (the enable half
    /// of an event block).
    pub fn at(&self, offset: u64, bytes: u8) -> Gas {
        Gas { address: self.address + offset, bit_width: bytes * 8, ..*self }
    }
}

/// PM1 status and enable register bits.
pub mod pm1 {
    pub const TMR: u16 = 1 << 0;
    pub const GBL: u16 = 1 << 5;
    pub const PWRBTN: u16 = 1 << 8;
    pub const SLPBTN: u16 = 1 << 9;
    pub const RTC: u16 = 1 << 10;
    pub const PCIEXP_WAKE: u16 = 1 << 14;
    pub const WAK: u16 = 1 << 15;
    /// Control: the SCI is on (the machine is in ACPI mode).
    pub const SCI_EN: u16 = 1 << 0;
    pub const SLP_TYP_SHIFT: u16 = 10;
    pub const SLP_TYP_MASK: u16 = 7 << 10;
    pub const SLP_EN: u16 = 1 << 13;
}

/// FADT flags.
pub mod flags {
    /// The power button is a control-method device (PNP0C0C), not the
    /// fixed one.
    pub const PWR_BUTTON: u32 = 1 << 4;
    pub const SLP_BUTTON: u32 = 1 << 5;
    pub const RESET_REG_SUP: u32 = 1 << 10;
    pub const HW_REDUCED_ACPI: u32 = 1 << 20;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fadt {
    pub revision: u8,
    pub facs: u64,
    pub dsdt: u64,
    /// 1 desktop, 2 mobile (a laptop), 8 tablet...
    pub pm_profile: u8,
    pub sci_interrupt: u16,
    pub smi_command: u32,
    pub acpi_enable: u8,
    pub acpi_disable: u8,
    pub pm1a_event: Gas,
    pub pm1b_event: Gas,
    pub pm1a_control: Gas,
    pub pm1b_control: Gas,
    pub pm_timer: Gas,
    pub gpe0: Gas,
    pub gpe1: Gas,
    pub pm1_event_length: u8,
    pub gpe0_length: u8,
    pub gpe1_length: u8,
    pub gpe1_base: u8,
    pub boot_flags: u16,
    pub flags: u32,
    pub reset: Gas,
    pub reset_value: u8,
    pub sleep_control: Gas,
    pub sleep_status: Gas,
}

fn u8_at(t: &[u8], at: usize) -> u8 {
    t.get(at).copied().unwrap_or(0)
}
fn u16_at(t: &[u8], at: usize) -> u16 {
    t.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0)
}
fn u32_at(t: &[u8], at: usize) -> u32 {
    t.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}
fn u64_at(t: &[u8], at: usize) -> u64 {
    t.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).unwrap_or(0)
}

impl Fadt {
    /// The FADT from its bytes (header and all). The 64-bit (X_) fields
    /// win over the old 32-bit ones where they are given.
    pub fn parse(table: &[u8]) -> Option<Fadt> {
        if table.get(0..4)? != b"FACP" {
            return None;
        }
        let length = (u32_at(table, 4) as usize).min(table.len());
        let t = &table[..length];
        let wide = |at: usize| if length >= at + 12 { Gas::parse(&t[at..]).filter(|g| g.present()) } else { None };
        let pm1_event_length = u8_at(t, 88);
        let pm1_control_length = u8_at(t, 89);
        let block = |x_at: usize, old_at: usize, bytes: u8| wide(x_at).unwrap_or_else(|| Gas::io(u32_at(t, old_at), bytes));
        let x_facs = if length >= 140 { u64_at(t, 132) } else { 0 };
        let x_dsdt = if length >= 148 { u64_at(t, 140) } else { 0 };
        Some(Fadt {
            revision: u8_at(t, 8),
            facs: if x_facs != 0 { x_facs } else { u32_at(t, 36) as u64 },
            dsdt: if x_dsdt != 0 { x_dsdt } else { u32_at(t, 40) as u64 },
            pm_profile: u8_at(t, 45),
            sci_interrupt: u16_at(t, 46),
            smi_command: u32_at(t, 48),
            acpi_enable: u8_at(t, 52),
            acpi_disable: u8_at(t, 53),
            pm1a_event: block(148, 56, pm1_event_length),
            pm1b_event: block(160, 60, pm1_event_length),
            pm1a_control: block(172, 64, pm1_control_length),
            pm1b_control: block(184, 68, pm1_control_length),
            pm_timer: block(208, 76, u8_at(t, 91)),
            gpe0: block(220, 80, u8_at(t, 92)),
            gpe1: block(232, 84, u8_at(t, 93)),
            pm1_event_length,
            gpe0_length: u8_at(t, 92),
            gpe1_length: u8_at(t, 93),
            gpe1_base: u8_at(t, 94),
            boot_flags: u16_at(t, 109),
            flags: u32_at(t, 112),
            reset: if length >= 129 { Gas::parse(&t[116..]).unwrap_or_default() } else { Gas::default() },
            reset_value: u8_at(t, 128),
            sleep_control: wide(244).unwrap_or_default(),
            sleep_status: wide(256).unwrap_or_default(),
        })
    }

    /// The power button is the fixed one (PM1's PWRBTN bits), not a
    /// device with AML.
    pub fn fixed_power_button(&self) -> bool {
        self.flags & flags::PWR_BUTTON == 0
    }

    pub fn reset_supported(&self) -> bool {
        self.flags & flags::RESET_REG_SUP != 0 && self.reset.present()
    }

    pub fn reduced_hardware(&self) -> bool {
        self.flags & flags::HW_REDUCED_ACPI != 0
    }

    /// A laptop (or tablet), by the firmware's preferred profile.
    pub fn mobile(&self) -> bool {
        matches!(self.pm_profile, 2 | 8)
    }

    /// Whether the PC has an 8042 keyboard controller (to reset through).
    pub fn has_8042(&self) -> bool {
        self.revision < 3 || self.boot_flags & 2 != 0
    }

    /// The enable half of PM1a's event block (status is the first half).
    pub fn pm1a_enable(&self) -> Gas {
        let half = (self.pm1_event_length / 2) as u64;
        self.pm1a_event.at(half, half as u8)
    }

    pub fn pm1a_status(&self) -> Gas {
        let half = self.pm1_event_length / 2;
        self.pm1a_event.at(0, half)
    }

    /// The number of general-purpose events in GPE0 (each a status and an
    /// enable bit).
    pub fn gpe0_count(&self) -> u32 {
        self.gpe0_length as u32 / 2 * 8
    }
}

/// The PM1 control value to sleep in a state whose SLP_TYP is `sleep_type`:
/// first written without SLP_EN, then with it (as ACPI says).
pub fn sleep_control(current: u16, sleep_type: u8) -> (u16, u16) {
    let value = (current & !(pm1::SLP_TYP_MASK | pm1::SLP_EN)) | ((sleep_type as u16 & 7) << pm1::SLP_TYP_SHIFT);
    (value, value | pm1::SLP_EN)
}

/// The value of a reduced-hardware machine's sleep control register.
pub fn reduced_sleep_control(sleep_type: u8) -> u8 {
    ((sleep_type & 7) << 2) | 1 << 5
}

/// The FACS: the firmware's waking vector (where it jumps on waking from
/// S3) and the global lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facs {
    pub length: u32,
    pub hardware_signature: u32,
    pub waking_vector: u32,
    pub x_waking_vector: u64,
    pub flags: u32,
    pub version: u8,
}

impl Facs {
    pub const WAKING_VECTOR: usize = 12;
    pub const X_WAKING_VECTOR: usize = 24;
    pub const OSPM_FLAGS: usize = 36;

    pub fn parse(table: &[u8]) -> Option<Facs> {
        if table.get(0..4)? != b"FACS" {
            return None;
        }
        Some(Facs {
            length: u32_at(table, 4),
            hardware_signature: u32_at(table, 8),
            waking_vector: u32_at(table, 12),
            x_waking_vector: u64_at(table, 24),
            flags: u32_at(table, 20),
            version: u8_at(table, 32),
        })
    }

    /// The firmware can start a 64-bit waking vector in long mode.
    pub fn wakes_in_64_bit(&self) -> bool {
        self.version >= 1 && self.flags & 2 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q35: &[u8] = include_bytes!("testdata/q35-FACP.aml");
    const Q35_FACS: &[u8] = include_bytes!("testdata/q35-FACS.aml");

    #[test]
    fn qemu_q35_fadt() {
        let fadt = Fadt::parse(Q35).unwrap();
        assert_eq!(fadt.sci_interrupt, 9);
        assert_eq!(fadt.smi_command, 0xB2);
        assert_eq!(fadt.acpi_enable, 2);
        assert_eq!(fadt.pm1a_event, Gas { space: 1, bit_width: 32, bit_offset: 0, access_size: 0, address: 0x600 });
        assert_eq!(fadt.pm1a_status().address, 0x600);
        assert_eq!(fadt.pm1a_enable().address, 0x602);
        assert_eq!(fadt.pm1a_enable().bit_width, 16);
        assert_eq!(fadt.pm1a_control.address, 0x604);
        assert!(!fadt.pm1b_control.present());
        assert_eq!(fadt.gpe0.address, 0x620);
        assert_eq!(fadt.gpe0_count(), 64);
        assert!(fadt.fixed_power_button());
        assert!(fadt.reset_supported());
        assert_eq!((fadt.reset.space, fadt.reset.address, fadt.reset_value), (1, 0xCF9, 0x0F));
        assert!(fadt.has_8042());
        assert!(!fadt.reduced_hardware());
        assert!(!fadt.mobile());
        assert_ne!(fadt.dsdt, 0);
    }

    #[test]
    fn sleep_control_sets_the_type_then_enables() {
        // S5 on q35 is SLP_TYP 0; SCI_EN stays as it was.
        assert_eq!(sleep_control(0x0001, 0), (0x0001, 0x2001));
        // S3 (SLP_TYP 1), over an old SLP_TYP.
        assert_eq!(sleep_control(0x1C01, 1), (0x0401, 0x2401));
        assert_eq!(reduced_sleep_control(5), 0x34);
    }

    #[test]
    fn facs_of_q35() {
        let facs = Facs::parse(Q35_FACS).unwrap();
        assert_eq!(facs.length, 64);
        assert_eq!(facs.waking_vector, 0);
    }

    #[test]
    fn gas_parse() {
        let bytes = [1, 8, 0, 1, 0xF9, 0x0C, 0, 0, 0, 0, 0, 0];
        assert_eq!(Gas::parse(&bytes), Some(Gas { space: 1, bit_width: 8, bit_offset: 0, access_size: 1, address: 0xCF9 }));
        assert_eq!(Gas::parse(&bytes[..11]), None);
    }
}
