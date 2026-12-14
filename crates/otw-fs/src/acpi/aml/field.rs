//! Fields: bits of an operation region (read and written a whole access
//! width at a time, as the field's access type says), of an index/data
//! register pair, of a banked region, or of a buffer.

use alloc::format;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use super::object::{BufferField, FieldKind, FieldUnit, Object, Region, Space};
use super::{error, Aml, AmlError, Host};

type R<T> = Result<T, AmlError>;

fn get_bit(bytes: &[u8], bit: u64) -> bool {
    bytes.get((bit / 8) as usize).is_some_and(|b| b >> (bit % 8) & 1 != 0)
}

fn set_bit(bytes: &mut [u8], bit: u64, on: bool) {
    if let Some(b) = bytes.get_mut((bit / 8) as usize) {
        if on {
            *b |= 1 << (bit % 8);
        } else {
            *b &= !(1 << (bit % 8));
        }
    }
}

impl Aml {
    /// The value of bits read: an integer when they fit in one.
    fn bits_value(&self, bytes: Vec<u8>, bits: u64) -> Object {
        if bits <= self.integer_bits as u64 {
            let mut v = 0u64;
            for (i, b) in bytes.iter().take(8).enumerate() {
                v |= (*b as u64) << (8 * i);
            }
            Object::Integer(v)
        } else {
            Object::buffer(bytes)
        }
    }

    pub(crate) fn read_buffer_field(&self, field: &BufferField) -> Object {
        let buffer = field.buffer.borrow();
        let mut out = vec![0u8; field.bit_length.div_ceil(8) as usize];
        for i in 0..field.bit_length {
            if get_bit(&buffer, field.bit_offset + i) {
                set_bit(&mut out, i, true);
            }
        }
        drop(buffer);
        self.bits_value(out, field.bit_length)
    }

    pub(crate) fn write_buffer_field(&self, field: &BufferField, value: &[u8]) {
        let mut buffer = field.buffer.borrow_mut();
        for i in 0..field.bit_length {
            set_bit(&mut buffer, field.bit_offset + i, get_bit(value, i));
        }
    }

    pub(crate) fn read_field(&mut self, host: &mut dyn Host, unit: &FieldUnit) -> R<Object> {
        if unit.bit_length > 1 << 20 {
            return error("a field too long to read");
        }
        let width = unit.access_bytes();
        let width_bits = width * 8;
        let mut out = vec![0u8; unit.bit_length.div_ceil(8) as usize];
        let first = unit.bit_offset / width_bits;
        let last = (unit.bit_offset + unit.bit_length.max(1) - 1) / width_bits;
        let mut out_bit = 0;
        for index in first..=last {
            let raw = self.access(host, unit, index * width, width, None)?;
            let base = index * width_bits;
            let lo = unit.bit_offset.max(base) - base;
            let hi = (unit.bit_offset + unit.bit_length).min(base + width_bits) - base;
            for bit in lo..hi {
                set_bit(&mut out, out_bit, raw >> bit & 1 != 0);
                out_bit += 1;
            }
        }
        Ok(self.bits_value(out, unit.bit_length))
    }

    pub(crate) fn write_field(&mut self, host: &mut dyn Host, unit: &FieldUnit, value: &Object) -> R<()> {
        let mut bytes = self.value_bytes(host, value)?;
        bytes.resize(unit.bit_length.div_ceil(8) as usize, 0);
        let width = unit.access_bytes();
        let width_bits = width * 8;
        let first = unit.bit_offset / width_bits;
        let last = (unit.bit_offset + unit.bit_length.max(1) - 1) / width_bits;
        let mut in_bit = 0;
        let mask_all = if width_bits == 64 { u64::MAX } else { (1u64 << width_bits) - 1 };
        for index in first..=last {
            let base = index * width_bits;
            let lo = unit.bit_offset.max(base) - base;
            let hi = (unit.bit_offset + unit.bit_length).min(base + width_bits) - base;
            let whole = lo == 0 && hi == width_bits;
            let mut raw = if whole {
                0
            } else {
                match unit.update {
                    1 => mask_all,
                    2 => 0,
                    _ => self.access(host, unit, index * width, width, None)?,
                }
            };
            for bit in lo..hi {
                if get_bit(&bytes, in_bit) {
                    raw |= 1 << bit;
                } else {
                    raw &= !(1 << bit);
                }
                in_bit += 1;
            }
            self.access(host, unit, index * width, width, Some(raw))?;
        }
        Ok(())
    }

    /// One access of `width` bytes at byte `offset` of the field's space:
    /// a read (`write` None) or a write.
    fn access(&mut self, host: &mut dyn Host, unit: &FieldUnit, offset: u64, width: u64, write: Option<u64>) -> R<u64> {
        match &unit.kind {
            FieldKind::Region(path) => {
                let region = self.region(path)?;
                self.region_access(host, &region, offset, width, write)
            }
            FieldKind::Index { index, data } => {
                let (index, data) = (index.clone(), data.clone());
                self.store_named(host, &index, Object::Integer(offset))?;
                match write {
                    Some(value) => {
                        self.store_named(host, &data, Object::Integer(value))?;
                        Ok(0)
                    }
                    None => {
                        let object = self.names.get(&data).cloned().unwrap_or_default();
                        let value = self.read_value(host, object)?;
                        self.to_integer(host, &value, false)
                    }
                }
            }
            FieldKind::Bank { region, bank, value } => {
                let (region, bank, value) = (region.clone(), bank.clone(), *value);
                self.store_named(host, &bank, Object::Integer(value))?;
                let region = self.region(&region)?;
                self.region_access(host, &region, offset, width, write)
            }
        }
    }

    fn region(&self, path: &str) -> R<Rc<Region>> {
        match self.names.get(path) {
            Some(Object::OpRegion(region)) => Ok(region.clone()),
            _ => error(format!("{path} is not an operation region")),
        }
    }

    fn region_access(&mut self, host: &mut dyn Host, region: &Region, offset: u64, width: u64, write: Option<u64>) -> R<u64> {
        if region.length != 0 && offset >= region.length {
            return error(format!("an access at {offset:#x} past a region of {:#x} bytes", region.length));
        }
        let address = region.offset + offset;
        let bits = (width * 8) as u8;
        match region.space {
            Space::Memory | Space::Io | Space::Cmos => match write {
                Some(value) => host.write(region.space, address, bits, value).map(|_| 0),
                None => host.read(region.space, address, bits),
            },
            // The embedded controller is read and written a byte at a time.
            Space::EmbeddedControl => {
                let mut result = 0u64;
                for i in 0..width {
                    match write {
                        Some(value) => host.write(Space::EmbeddedControl, address + i, 8, value >> (8 * i) & 0xFF)?,
                        None => result |= (host.read(Space::EmbeddedControl, address + i, 8)? & 0xFF) << (8 * i),
                    }
                }
                Ok(result)
            }
            Space::PciConfig => {
                let known = *region.pci.borrow();
                let at = match known {
                    Some(at) => at,
                    None => {
                        let at = self.pci_address(host, &region.scope);
                        *region.pci.borrow_mut() = Some(at);
                        at
                    }
                };
                // Wider than 32 bits: two accesses.
                let mut result = 0u64;
                let step = width.min(4);
                let mut done = 0;
                while done < width {
                    let bits = (step * 8) as u8;
                    match write {
                        Some(value) => host.write_pci(at, address + done, bits, value >> (8 * done)),
                        None => result |= host.read_pci(at, address + done, bits) << (8 * done),
                    }
                    done += step;
                }
                Ok(result)
            }
            other => error(format!("operation regions in space {} are not supported", other.number())),
        }
    }
}
