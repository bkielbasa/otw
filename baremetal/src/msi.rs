//! Message-signalled interrupts, the pure part (#1768): finding a PCI
//! function's MSI and MSI-X capabilities in its configuration space, the
//! registers to write, the message a local APIC takes, and when the
//! network task looks at its card. No configuration space or registers
//! here (`pci::Device::enable_msi` does the writes, `nic_irq` the rest),
//! so the host tests run it on made-up configuration spaces
//! (`tests/baremetal_msi.rs`).
//!
//! Facts: the capability list and the MSI and MSI-X capability layouts
//! are the PCI Local Bus Specification 3.0's (6.7, 6.8); the message
//! address and data for x86 are Intel's SDM, volume 3, 11.11 ("Message
//! Signalled Interrupts": address 0xFEE in bits 31..20, the destination
//! APIC id in 19..12; data: the vector in 7..0, fixed delivery, edge).

use alloc::string::String;

pub const CAP_MSI: u8 = 0x05;
pub const CAP_MSIX: u8 = 0x11;

/// Where a function's MSI capability is and what it can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Msi {
    /// The capability's offset in configuration space.
    pub at: u8,
    /// 64-bit message address.
    pub wide: bool,
    /// Per-vector mask bits.
    pub maskable: bool,
}

/// Where a function's MSI-X capability is: its table's BAR and offset
/// into it, and how many entries it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MsiX {
    pub at: u8,
    pub bar: u8,
    pub offset: u32,
    pub entries: u16,
}

/// A function's MSI and MSI-X capabilities, from its configuration
/// space (`read`: the dword at an offset). None without a capability
/// list (Status bit 4) or in a list that loops.
pub fn find(read: impl Fn(u8) -> u32) -> (Option<Msi>, Option<MsiX>) {
    let (mut msi, mut msix) = (None, None);
    if read(0x04) >> 16 & 0x10 == 0 {
        return (None, None);
    }
    let mut at = (read(0x34) & 0xFC) as u8;
    // At most 48 capabilities fit in the 192 bytes after the header.
    for _ in 0..48 {
        if at < 0x40 {
            break;
        }
        let header = read(at);
        let control = (header >> 16) as u16;
        match header as u8 {
            CAP_MSI if msi.is_none() => msi = Some(Msi { at, wide: control & 1 << 7 != 0, maskable: control & 1 << 8 != 0 }),
            CAP_MSIX if msix.is_none() => {
                let table = read(at + 4);
                msix = Some(MsiX { at, bar: (table & 7) as u8, offset: table & !7, entries: (control & 0x7FF) + 1 });
            }
            _ => {}
        }
        at = (header >> 8 & 0xFC) as u8;
    }
    (msi, msix)
}

/// The message that delivers `vector` to the local APIC with id
/// `apic_id`: (address, data). None for an id past 255 (that takes
/// interrupt remapping) or a vector the CPU keeps for exceptions.
pub fn message(apic_id: u32, vector: u8) -> Option<(u64, u32)> {
    if apic_id > 0xFF || vector < 32 {
        return None;
    }
    // Physical destination, no redirection hint; fixed delivery, edge.
    Some((0xFEE0_0000 | (apic_id as u64) << 12, vector as u32))
}

/// The dword writes (offset, value) that point an MSI capability at
/// `message` and turn it on with one vector: the address, the data, the
/// vector unmasked, then the enable bit (`header`: the capability's first
/// dword as read). Message Control's Multiple Message Enable stays 0.
pub fn msi_writes(msi: &Msi, header: u32, message: (u64, u32)) -> alloc::vec::Vec<(u8, u32)> {
    let (address, data) = message;
    let mut writes = alloc::vec![(msi.at + 4, address as u32)];
    let data_at = if msi.wide {
        writes.push((msi.at + 8, (address >> 32) as u32));
        msi.at + 0x0C
    } else {
        msi.at + 8
    };
    // The data register is 16 bits; the dword's upper half is reserved
    // (or, extended message data, 0 here).
    writes.push((data_at, data & 0xFFFF));
    if msi.maskable {
        writes.push((data_at + 4, 0));
    }
    let control = (header >> 16) as u16;
    // Enabled; one message (bits 6..4 cleared).
    let control = (control & !(7 << 4)) | 1;
    writes.push((msi.at, (header & 0xFFFF) | (control as u32) << 16));
    writes
}

/// Message Control for MSI-X: on (bit 15), the function's mask (bit 14)
/// as asked, from the capability's first dword as read.
pub fn msix_control(header: u32, masked: bool) -> u32 {
    let control = (header >> 16) as u16 | 1 << 15;
    let control = if masked { control | 1 << 14 } else { control & !(1 << 14) };
    (header & 0xFFFF) | (control as u32) << 16
}

/// An MSI-X table entry's four dwords: address, its upper half, data,
/// and vector control (0: not masked).
pub fn msix_entry(message: (u64, u32)) -> [u32; 4] {
    [message.0 as u32, (message.0 >> 32) as u32, message.1, 0]
}

/// How the network task learns of frames.
#[derive(Clone, Debug, PartialEq)]
pub enum Wakeup {
    /// Polled: why (no capability, no APIC id that fits, not on this
    /// architecture, the driver does not).
    Polled(&'static str),
    /// The card's message-signalled interrupt (`msix`: MSI-X).
    Interrupts { vector: u8, msix: bool, cpu_apic: u32 },
    /// Set up, but none came while frames did: polled since.
    Silent { vector: u8, msix: bool },
}

/// Polls with frames after which an interrupt that never came counts as
/// not working.
pub const SILENT_AFTER: u64 = 200;
/// The poll while frames come, and with interrupts on, the longest sleep
/// with none (a lost interrupt is served this late at most).
pub const POLL_US: u64 = 1_000;
pub const IDLE_US: u64 = 10_000;

impl Wakeup {
    /// How long the network task sleeps after a poll (`busy`: it found
    /// frames, so more may come before the card says so).
    pub fn wait_us(&self, busy: bool) -> u64 {
        match self {
            Wakeup::Interrupts { .. } if !busy => IDLE_US,
            _ => POLL_US,
        }
    }

    /// After a poll: interrupts on whose `taken` stayed 0 over
    /// `busy_polls` polls that found frames are given up.
    pub fn check(&mut self, busy_polls: u64, taken: u64) -> bool {
        if let Wakeup::Interrupts { vector, msix, .. } = *self {
            if taken == 0 && busy_polls >= SILENT_AFTER {
                *self = Wakeup::Silent { vector, msix };
                return true;
            }
        }
        false
    }

    pub fn describe(&self, taken: u64) -> String {
        let kind = |msix: bool| if msix { "MSI-X" } else { "MSI" };
        match self {
            Wakeup::Polled(why) => alloc::format!("interrupts: none, polled every {} ms ({why})", POLL_US / 1000),
            Wakeup::Interrupts { vector, msix, cpu_apic } => alloc::format!(
                "interrupts: {} vector {vector} to APIC {cpu_apic}, {taken} taken (and polled every {} ms while frames come)",
                kind(*msix),
                POLL_US / 1000
            ),
            Wakeup::Silent { vector, msix } => alloc::format!(
                "interrupts: {} vector {vector} set up but none came in {SILENT_AFTER} polls with frames; polled every {} ms",
                kind(*msix),
                POLL_US / 1000
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A configuration space of 256 bytes.
    struct Space([u8; 256]);

    impl Space {
        fn new() -> Self {
            let mut s = Space([0; 256]);
            s.0[0x06] = 0x10; // Status: capability list
            s
        }
        fn put(&mut self, at: u8, bytes: &[u8]) {
            self.0[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
        }
        fn read(&self, at: u8) -> u32 {
            let at = (at & 0xFC) as usize;
            u32::from_le_bytes(self.0[at..at + 4].try_into().unwrap())
        }
    }

    /// A list in the shape of an Intel 82574's: power management at 0xC8,
    /// MSI (64-bit, no masking) at 0xD0, PCI Express at 0xE0, MSI-X (5
    /// entries, table in BAR 3 at 0) at 0xA0 (made up, not dumped).
    fn e1000e() -> Space {
        let mut s = Space::new();
        s.0[0x34] = 0xC8;
        s.put(0xC8, &[0x01, 0xD0, 0x22, 0xC8]);
        s.put(0xD0, &[0x05, 0xE0, 0x80, 0x00]);
        s.put(0xE0, &[0x10, 0xA0, 0x02, 0x00]);
        s.put(0xA0, &[0x11, 0x00, 0x04, 0x80]);
        s.put(0xA4, &[0x03, 0x00, 0x00, 0x00]);
        s.put(0xA8, &[0x03, 0x08, 0x00, 0x00]);
        s
    }

    #[test]
    fn both_capabilities_are_found_along_the_list() {
        let s = e1000e();
        let (msi, msix) = find(|at| s.read(at));
        assert_eq!(msi, Some(Msi { at: 0xD0, wide: true, maskable: false }));
        assert_eq!(msix, Some(MsiX { at: 0xA0, bar: 3, offset: 0, entries: 5 }));
    }

    #[test]
    fn no_list_or_a_looping_list_finds_nothing_or_stops() {
        let mut s = Space::new();
        s.0[0x06] = 0;
        s.0[0x34] = 0x40;
        s.put(0x40, &[0x05, 0x00, 0x00, 0x00]);
        assert_eq!(find(|at| s.read(at)), (None, None), "Status says no list");
        let mut s = Space::new();
        s.0[0x34] = 0x40;
        s.put(0x40, &[0x01, 0x40, 0x00, 0x00]);
        assert_eq!(find(|at| s.read(at)), (None, None), "a loop ends");
        // A 32-bit, maskable MSI and an MSI-X table at 0x4000 of BAR 4
        // (the shape of a Realtek 8168's; made up).
        let mut s = Space::new();
        s.0[0x34] = 0x40;
        s.put(0x40, &[0x01, 0x50, 0x03, 0x7E]);
        s.put(0x50, &[0x05, 0x70, 0x00, 0x01]);
        s.put(0x70, &[0x11, 0x00, 0x03, 0x00]);
        s.put(0x74, &[0x04, 0x40, 0x00, 0x00]);
        let (msi, msix) = find(|at| s.read(at));
        assert_eq!(msi, Some(Msi { at: 0x50, wide: false, maskable: true }));
        assert_eq!(msix, Some(MsiX { at: 0x70, bar: 4, offset: 0x4000, entries: 4 }));
    }

    #[test]
    fn the_message_names_the_apic_and_the_vector() {
        assert_eq!(message(0, 48), Some((0xFEE0_0000, 48)));
        assert_eq!(message(3, 0x30), Some((0xFEE0_3000, 0x30)));
        assert_eq!(message(255, 48), Some((0xFEEF_F000, 48)));
        assert_eq!(message(256, 48), None, "needs interrupt remapping");
        assert_eq!(message(0, 14), None, "an exception's vector");
    }

    #[test]
    fn msi_writes_address_data_mask_then_enable() {
        let message = (0xFEE0_1000, 48);
        // 64-bit, 4 messages capable, 2 enabled by someone: one now.
        let wide = Msi { at: 0xD0, wide: true, maskable: false };
        let header = 0x0084_E005 | 0x0010_0000;
        assert_eq!(
            msi_writes(&wide, header, message),
            [(0xD4, 0xFEE0_1000), (0xD8, 0), (0xDC, 48), (0xD0, 0x0085_E005)]
        );
        let narrow = Msi { at: 0x50, wide: false, maskable: true };
        let writes = msi_writes(&narrow, 0x0100_7005, message);
        assert_eq!(writes, [(0x54, 0xFEE0_1000), (0x58, 48), (0x5C, 0), (0x50, 0x0101_7005)]);
        assert_eq!(writes.last().unwrap().1 & 0xFFFF, 0x7005, "the capability's id and next pointer kept");
    }

    #[test]
    fn msix_control_and_entry() {
        assert_eq!(msix_control(0x0004_0011, true), 0xC004_0011);
        assert_eq!(msix_control(0xC004_0011, false), 0x8004_0011);
        assert_eq!(msix_entry((0xFEE0_0000, 48)), [0xFEE0_0000, 0, 48, 0]);
    }

    #[test]
    fn the_task_sleeps_long_only_with_interrupts_and_no_frames() {
        let on = Wakeup::Interrupts { vector: 48, msix: false, cpu_apic: 0 };
        assert_eq!(on.wait_us(false), IDLE_US);
        assert_eq!(on.wait_us(true), POLL_US);
        let polled = Wakeup::Polled("no MSI capability");
        assert_eq!([polled.wait_us(false), polled.wait_us(true)], [POLL_US; 2]);
        assert_eq!(Wakeup::Silent { vector: 48, msix: false }.wait_us(false), POLL_US);
    }

    #[test]
    fn interrupts_that_never_come_are_given_up() {
        let mut w = Wakeup::Interrupts { vector: 48, msix: true, cpu_apic: 0 };
        assert!(!w.check(SILENT_AFTER - 1, 0));
        assert!(!w.check(SILENT_AFTER * 10, 1), "one came: they work");
        assert!(w.check(SILENT_AFTER, 0));
        assert_eq!(w, Wakeup::Silent { vector: 48, msix: true });
        assert!(!w.check(SILENT_AFTER * 2, 0), "once");
        let mut polled = Wakeup::Polled("x");
        assert!(!polled.check(1000, 0));
    }

    #[test]
    fn each_mode_reads_as_a_line() {
        let lines: Vec<String> = [
            Wakeup::Interrupts { vector: 48, msix: false, cpu_apic: 0 }.describe(1234),
            Wakeup::Polled("no MSI or MSI-X capability").describe(0),
            Wakeup::Silent { vector: 48, msix: false }.describe(0),
        ]
        .into();
        assert_eq!(lines[0], "interrupts: MSI vector 48 to APIC 0, 1234 taken (and polled every 1 ms while frames come)");
        assert_eq!(lines[1], "interrupts: none, polled every 1 ms (no MSI or MSI-X capability)");
        assert_eq!(lines[2], "interrupts: MSI vector 48 set up but none came in 200 polls with frames; polled every 1 ms");
    }
}
