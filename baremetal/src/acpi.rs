//! What the firmware's ACPI tables say about the machine: its CPUs (MADT),
//! and where the other tables are (the FADT, and the DSDT and SSDTs whose
//! AML `crate::power` runs).

use alloc::vec::Vec;

#[derive(Default)]
pub struct Machine {
    /// APIC ids of the CPUs that can run.
    pub cpus: Vec<u32>,
    /// I/O APICs: registers' address and first interrupt line.
    pub io_apics: Vec<(u64, u32)>,
    /// ISA interrupts wired differently: (IRQ, interrupt line, flags).
    pub overrides: Vec<(u8, u32, u16)>,
    /// Every table: its signature, physical address and length (the DSDT
    /// and FACS too, which the FADT points to).
    pub tables: Vec<Table>,
}

#[derive(Clone, Copy, Debug)]
pub struct Table {
    pub signature: [u8; 4],
    pub address: u64,
    pub length: u32,
}

impl Machine {
    /// The first table with this signature.
    pub fn table(&self, signature: &[u8; 4]) -> Option<Table> {
        self.tables.iter().find(|t| &t.signature == signature).copied()
    }

    /// The tables with this signature (the SSDTs).
    pub fn all(&self, signature: &[u8; 4]) -> impl Iterator<Item = Table> + '_ {
        let signature = *signature;
        self.tables.iter().filter(move |t| t.signature == signature).copied()
    }
}

impl Table {
    /// The table's bytes, copied out of the firmware's memory.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = alloc::vec![0u8; self.length as usize];
        unsafe { core::ptr::copy_nonoverlapping(crate::paging::to_virtual(self.address) as *const u8, out.as_mut_ptr(), out.len()) };
        out
    }

    fn name(&self) -> &str {
        core::str::from_utf8(&self.signature).unwrap_or("????")
    }
}

unsafe fn read<T: Copy>(address: u64) -> T {
    core::ptr::read_unaligned(crate::paging::to_virtual(address) as *const T)
}

/// The table at `address` (its header's signature and length; the FACS
/// has them in the same place).
unsafe fn table_at(address: u64) -> Table {
    Table { signature: read(address), address, length: read::<u32>(address + 4).min(4 << 20) }
}

/// Find the tables from the root pointer (RSDP) the firmware gave.
pub fn parse(rsdp: u64) -> Machine {
    let mut machine = Machine::default();
    if rsdp == 0 {
        return machine;
    }
    unsafe {
        if &read::<[u8; 8]>(rsdp) != b"RSD PTR " {
            return machine;
        }
        let revision: u8 = read(rsdp + 15);
        let (root, entry_size) = if revision >= 2 {
            (read::<u64>(rsdp + 24), 8)
        } else {
            (read::<u32>(rsdp + 16) as u64, 4)
        };
        let length: u32 = read(root + 4);
        let mut at = root + 36;
        while at < root + length as u64 {
            let table = if entry_size == 8 { read::<u64>(at) } else { read::<u32>(at) as u64 };
            at += entry_size;
            if table == 0 {
                continue;
            }
            machine.tables.push(table_at(table));
            if &read::<[u8; 4]>(table) == b"APIC" {
                madt(table, &mut machine);
            }
            // The FADT points to the DSDT and the FACS (64-bit addresses
            // when given, else the 32-bit ones).
            if &read::<[u8; 4]>(table) == b"FACP" {
                let length = read::<u32>(table + 4) as u64;
                let pick = |wide_at: u64, narrow_at: u64| -> u64 {
                    let wide = if length >= wide_at + 8 { read::<u64>(table + wide_at) } else { 0 };
                    if wide != 0 {
                        wide
                    } else {
                        read::<u32>(table + narrow_at) as u64
                    }
                };
                let dsdt = pick(140, 40);
                if dsdt != 0 {
                    machine.tables.push(table_at(dsdt));
                }
                let facs = pick(132, 36);
                if facs != 0 {
                    machine.tables.push(table_at(facs));
                }
            }
        }
    }
    for t in &machine.tables {
        crate::log!("OTW kernel: ACPI table {} at {:#x}, {} bytes", t.name(), t.address, t.length);
    }
    // A kernel built with OTW_KERNEL_ENV=OTW_ACPI_DUMP=1 writes every table
    // to the log in hex (scripts/acpi-tables.py makes files of them): to
    // record a machine's tables for the AML interpreter's tests.
    if option_env!("OTW_KERNEL_ENV").is_some_and(|e| e.split(',').any(|p| p == "OTW_ACPI_DUMP=1")) {
        for t in &machine.tables {
            dump(t);
        }
    }
    machine
}

fn dump(table: &Table) {
    let bytes = table.bytes();
    for (index, chunk) in bytes.chunks(64).enumerate() {
        let mut line = alloc::string::String::with_capacity(130);
        for b in chunk {
            let _ = core::fmt::write(&mut line, format_args!("{b:02x}"));
        }
        crate::log!("[acpi-dump] {} {:#x} {:06x} {line}", table.name(), table.address, index * 64);
    }
}

unsafe fn madt(table: u64, machine: &mut Machine) {
    let length: u32 = read(table + 4);
    let mut at = table + 44;
    while at + 2 <= table + length as u64 {
        let kind: u8 = read(at);
        let size: u8 = read(at + 1);
        if size < 2 {
            break;
        }
        match kind {
            // Local APIC: processor id, APIC id, flags (enabled, or can be).
            0 => {
                let id: u8 = read(at + 3);
                let flags: u32 = read(at + 4);
                if flags & 3 != 0 && !machine.cpus.contains(&(id as u32)) {
                    machine.cpus.push(id as u32);
                }
            }
            1 => machine.io_apics.push((read::<u32>(at + 4) as u64, read::<u32>(at + 8))),
            2 => machine.overrides.push((read::<u8>(at + 3), read::<u32>(at + 4), read::<u16>(at + 8))),
            // Local x2APIC: APIC id, flags.
            9 => {
                let id: u32 = read(at + 4);
                let flags: u32 = read(at + 8);
                if flags & 3 != 0 && !machine.cpus.contains(&id) {
                    machine.cpus.push(id);
                }
            }
            _ => {}
        }
        at += size as u64;
    }
}
