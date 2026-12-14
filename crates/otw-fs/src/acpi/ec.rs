//! The embedded controller (`PNP0C09`): a laptop's battery, lid and hot
//! keys sit behind it. Its address space (256 bytes) is read and written
//! through a data and a command/status port, one byte at a time; it tells
//! of events by its GPE, and a query (`QR_EC`) says which `_Qxx` method to
//! run.

use alloc::vec::Vec;

use super::aml::{error, AmlError, Host, Space};

/// The status register's bits.
pub const OBF: u8 = 1 << 0;
pub const IBF: u8 = 1 << 1;
pub const SCI_EVT: u8 = 1 << 5;

pub const RD_EC: u8 = 0x80;
pub const WR_EC: u8 = 0x81;
pub const QR_EC: u8 = 0x84;

/// How long to wait for the controller (polls).
const PATIENCE: u32 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    pub data: u16,
    pub command: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Ports { data: 0x62, command: 0x66 }
    }
}

/// The ports from the EC device's `_CRS` (its first two I/O ranges: data,
/// then command), or from an ECDT.
pub fn ports_from_resources(crs: &[u8]) -> Option<Ports> {
    let mut ports = Vec::new();
    let mut at = 0;
    while at < crs.len() {
        let tag = crs[at];
        if tag & 0x80 == 0 {
            let kind = (tag >> 3) & 0x0F;
            let length = (tag & 7) as usize;
            match kind {
                // I/O port: decode, minimum, maximum, alignment, length.
                0x08 if length >= 7 && at + 4 < crs.len() => ports.push(u16::from_le_bytes([crs[at + 2], crs[at + 3]])),
                // Fixed I/O: base, length.
                0x09 if length >= 3 && at + 2 < crs.len() => ports.push(u16::from_le_bytes([crs[at + 1], crs[at + 2]]) & 0x3FF),
                0x0F => break,
                _ => {}
            }
            at += 1 + length;
        } else {
            if at + 2 >= crs.len() {
                break;
            }
            let length = u16::from_le_bytes([crs[at + 1], crs[at + 2]]) as usize;
            at += 3 + length;
        }
    }
    (ports.len() >= 2).then(|| Ports { data: ports[0], command: ports[1] })
}

/// The ECDT's ports (its command/status and data registers, two GASes).
pub fn ports_from_ecdt(table: &[u8]) -> Option<Ports> {
    if table.get(0..4)? != b"ECDT" {
        return None;
    }
    let command = super::fadt::Gas::parse(table.get(36..)?)?;
    let data = super::fadt::Gas::parse(table.get(48..)?)?;
    Some(Ports { data: data.address as u16, command: command.address as u16 })
}

fn status(io: &mut dyn Host, ports: Ports) -> Result<u8, AmlError> {
    io.read(Space::Io, ports.command as u64, 8).map(|v| v as u8)
}

fn wait_input_empty(io: &mut dyn Host, ports: Ports) -> Result<(), AmlError> {
    for _ in 0..PATIENCE {
        if status(io, ports)? & IBF == 0 {
            return Ok(());
        }
        io.stall_us(1);
    }
    error("the embedded controller does not take what is written")
}

fn wait_output_full(io: &mut dyn Host, ports: Ports) -> Result<(), AmlError> {
    for _ in 0..PATIENCE {
        if status(io, ports)? & OBF != 0 {
            return Ok(());
        }
        io.stall_us(1);
    }
    error("the embedded controller does not answer")
}

/// Read a byte of the controller's space.
pub fn read(io: &mut dyn Host, ports: Ports, address: u8) -> Result<u8, AmlError> {
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.command as u64, 8, RD_EC as u64)?;
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.data as u64, 8, address as u64)?;
    wait_output_full(io, ports)?;
    io.read(Space::Io, ports.data as u64, 8).map(|v| v as u8)
}

/// Write a byte of the controller's space.
pub fn write(io: &mut dyn Host, ports: Ports, address: u8, value: u8) -> Result<(), AmlError> {
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.command as u64, 8, WR_EC as u64)?;
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.data as u64, 8, address as u64)?;
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.data as u64, 8, value as u64)?;
    wait_input_empty(io, ports)
}

/// The event the controller has (SCI_EVT set): its query value, the xx of
/// the `_Qxx` method to run; None when there is none.
pub fn query(io: &mut dyn Host, ports: Ports) -> Result<Option<u8>, AmlError> {
    if status(io, ports)? & SCI_EVT == 0 {
        return Ok(None);
    }
    wait_input_empty(io, ports)?;
    io.write(Space::Io, ports.command as u64, 8, QR_EC as u64)?;
    wait_output_full(io, ports)?;
    let value = io.read(Space::Io, ports.data as u64, 8)? as u8;
    Ok((value != 0).then_some(value))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::acpi::aml::PciAddress;

    /// An embedded controller behind its two ports, as the hardware
    /// behaves: a command, then its bytes, an answer in the data port.
    pub struct FakeEc {
        pub space: [u8; 256],
        pub ports: Ports,
        pending: Vec<u8>,
        command: Option<u8>,
        output: Option<u8>,
        pub queries: Vec<u8>,
        pub log: Vec<(bool, u16, u8)>,
    }

    impl FakeEc {
        pub fn new() -> Self {
            FakeEc { space: [0; 256], ports: Ports::default(), pending: Vec::new(), command: None, output: None, queries: Vec::new(), log: Vec::new() }
        }
    }

    impl Host for FakeEc {
        fn read(&mut self, _space: Space, address: u64, _bits: u8) -> Result<u64, AmlError> {
            let port = address as u16;
            if port == self.ports.command {
                let mut s = 0;
                if self.output.is_some() {
                    s |= OBF;
                }
                if !self.queries.is_empty() {
                    s |= SCI_EVT;
                }
                return Ok(s as u64);
            }
            let value = self.output.take().unwrap_or(0);
            self.log.push((false, port, value));
            Ok(value as u64)
        }

        fn write(&mut self, _space: Space, address: u64, _bits: u8, value: u64) -> Result<(), AmlError> {
            let (port, value) = (address as u16, value as u8);
            self.log.push((true, port, value));
            if port == self.ports.command {
                self.command = Some(value);
                self.pending.clear();
                if value == QR_EC {
                    self.output = Some(if self.queries.is_empty() { 0 } else { self.queries.remove(0) });
                    self.command = None;
                }
                return Ok(());
            }
            self.pending.push(value);
            match (self.command, self.pending.as_slice()) {
                (Some(RD_EC), [address]) => {
                    self.output = Some(self.space[*address as usize]);
                    self.command = None;
                }
                (Some(WR_EC), [address, value]) => {
                    self.space[*address as usize] = *value;
                    self.command = None;
                }
                _ => {}
            }
            Ok(())
        }

        fn read_pci(&mut self, _at: PciAddress, _offset: u64, _bits: u8) -> u64 {
            0
        }
        fn write_pci(&mut self, _at: PciAddress, _offset: u64, _bits: u8, _value: u64) {}
    }

    #[test]
    fn reads_writes_and_queries_through_the_ports() {
        let mut ec = FakeEc::new();
        ec.space[0x30] = 0x5A;
        assert_eq!(read(&mut ec, Ports::default(), 0x30).unwrap(), 0x5A);
        write(&mut ec, Ports::default(), 0x31, 0x99).unwrap();
        assert_eq!(ec.space[0x31], 0x99);
        assert_eq!(query(&mut ec, Ports::default()).unwrap(), None);
        ec.queries.push(0x1A);
        assert_eq!(query(&mut ec, Ports::default()).unwrap(), Some(0x1A));
        // The command port, then the address in the data port.
        assert_eq!(&ec.log[..2], &[(true, 0x66, RD_EC), (true, 0x62, 0x30)]);
    }

    #[test]
    fn ports_from_crs() {
        // IO (Decode16, 0x62, 0x62, 0, 1), IO (Decode16, 0x66, 0x66, 0, 1), end.
        let crs = [0x47, 0x01, 0x62, 0x00, 0x62, 0x00, 0x00, 0x01, 0x47, 0x01, 0x66, 0x00, 0x66, 0x00, 0x00, 0x01, 0x79, 0x00];
        assert_eq!(ports_from_resources(&crs), Some(Ports { data: 0x62, command: 0x66 }));
        assert_eq!(ports_from_resources(&crs[..8]), None);
    }
}
