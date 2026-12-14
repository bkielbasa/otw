//! ACPI: what the firmware's tables say about a machine's power hardware,
//! and the AML that drives it — powering off (S5) and sleeping (S3), the
//! reset register, the power and sleep buttons, the lid, batteries, AC
//! adapters and backlights.
//!
//! It needs only `core` and `alloc`, and reaches the hardware only through
//! [`aml::Host`]: the bare-metal kernel gives it the machine's ports and
//! memory; the tests give it recorded tables (QEMU's, and a laptop's
//! written for them) and pretend hardware.

pub mod aml;
pub mod backlight;
pub mod battery;
pub mod ec;
pub mod fadt;
#[cfg(test)]
mod tests;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use aml::{join, Aml, AmlError, Host, Object, PciAddress, Space};
use fadt::{pm1, Fadt, Gas};

/// What the platform tells the operating system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    PowerButton,
    SleepButton,
    /// The lid opened or closed (`_LID` says which).
    Lid,
    /// A battery's state or information changed.
    Battery,
    /// The AC adapter was plugged in or out.
    Ac,
    BrightnessUp,
    BrightnessDown,
    /// Something else: a `Notify` of this device with this value.
    Notify(String, u64),
}

/// Sleeping states.
pub const S3: u8 = 3;
pub const S4: u8 = 4;
pub const S5: u8 = 5;

/// The machine's ACPI: its fixed hardware and its namespace.
pub struct Platform {
    pub fadt: Fadt,
    pub aml: Aml,
    /// The embedded controller: its device, ports and GPE.
    pub ec: Option<EmbeddedController>,
    /// Devices' ids, looked up once.
    ids: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedController {
    pub path: String,
    pub ports: ec::Ports,
    pub gpe: Option<u32>,
}

/// The host AML runs over, with the embedded controller's space reached
/// through its ports and the `Notify`s collected.
struct Platformed<'a> {
    inner: &'a mut dyn Host,
    ec: Option<ec::Ports>,
    notes: Vec<(String, u64)>,
}

impl Host for Platformed<'_> {
    fn read(&mut self, space: Space, address: u64, bits: u8) -> Result<u64, AmlError> {
        match (space, self.ec) {
            (Space::EmbeddedControl, Some(ports)) => ec::read(self.inner, ports, address as u8).map(|v| v as u64),
            _ => self.inner.read(space, address, bits),
        }
    }
    fn write(&mut self, space: Space, address: u64, bits: u8, value: u64) -> Result<(), AmlError> {
        match (space, self.ec) {
            (Space::EmbeddedControl, Some(ports)) => ec::write(self.inner, ports, address as u8, value as u8),
            _ => self.inner.write(space, address, bits, value),
        }
    }
    fn read_pci(&mut self, at: PciAddress, offset: u64, bits: u8) -> u64 {
        self.inner.read_pci(at, offset, bits)
    }
    fn write_pci(&mut self, at: PciAddress, offset: u64, bits: u8, value: u64) {
        self.inner.write_pci(at, offset, bits, value)
    }
    fn sleep_ms(&mut self, ms: u64) {
        self.inner.sleep_ms(ms)
    }
    fn stall_us(&mut self, us: u64) {
        self.inner.stall_us(us)
    }
    fn notify(&mut self, path: &str, value: u64) {
        self.notes.push((String::from(path), value));
        self.inner.notify(path, value)
    }
    fn timer(&mut self) -> u64 {
        self.inner.timer()
    }
    fn debug(&mut self, text: &str) {
        self.inner.debug(text)
    }
}

/// Read a fixed-hardware register (I/O or memory) of `bits`.
pub fn read_register(host: &mut dyn Host, gas: &Gas, bits: u8) -> Result<u64, AmlError> {
    match gas.space {
        0 => host.read(Space::Memory, gas.address, bits),
        1 => host.read(Space::Io, gas.address, bits),
        other => aml::error(format!("a register in address space {other}")),
    }
}

pub fn write_register(host: &mut dyn Host, gas: &Gas, bits: u8, value: u64) -> Result<(), AmlError> {
    match gas.space {
        0 => host.write(Space::Memory, gas.address, bits, value),
        1 => host.write(Space::Io, gas.address, bits, value),
        // PCI configuration space of a function on bus 0: device in bits
        // 32-47, function in 16-31, offset in 0-15.
        2 => {
            let at = PciAddress { segment: 0, bus: 0, device: (gas.address >> 32) as u8, function: (gas.address >> 16) as u8 };
            host.write_pci(at, gas.address & 0xFFFF, bits, value);
            Ok(())
        }
        other => aml::error(format!("a register in address space {other}")),
    }
}

impl Platform {
    pub fn new(fadt: Fadt) -> Self {
        Platform { fadt, aml: Aml::new(), ec: None, ids: BTreeMap::new() }
    }

    fn host<'a>(&self, inner: &'a mut dyn Host) -> Platformed<'a> {
        Platformed { inner, ec: self.ec.as_ref().map(|e| e.ports), notes: Vec::new() }
    }

    /// Load a DSDT or SSDT.
    pub fn load(&mut self, table: &[u8], host: &mut dyn Host) -> Result<(), AmlError> {
        let mut host = self.host(host);
        self.aml.load(table, &mut host)
    }

    /// After the tables are loaded: find the embedded controller, tell
    /// AML its space and PCI's can be used (`_REG`), and run the devices'
    /// `_INI`s.
    pub fn start(&mut self, host: &mut dyn Host) {
        let mut plain = self.host(host);
        if let Some(path) = self.aml.devices_with_id("PNP0C09", &mut plain).into_iter().next() {
            let ports = match self.aml.evaluate_optional(&join(&path, "_CRS"), Vec::new(), &mut plain) {
                Ok(Some(Object::Buffer(b))) => ec::ports_from_resources(&b.borrow()),
                _ => None,
            };
            let gpe = match self.aml.evaluate_optional(&join(&path, "_GPE"), Vec::new(), &mut plain) {
                Ok(Some(Object::Integer(n))) => Some(n as u32),
                _ => None,
            };
            self.ec = Some(EmbeddedController { path, ports: ports.unwrap_or_default(), gpe });
        }
        let mut host = self.host(plain.inner);
        self.aml.connect_space(Space::PciConfig, &mut host);
        if self.ec.is_some() {
            self.aml.connect_space(Space::EmbeddedControl, &mut host);
        }
        // \_SB._INI, then each present device's.
        if self.aml.exists("\\_SB._INI") {
            if let Err(e) = self.aml.evaluate("\\_SB._INI", Vec::new(), &mut host) {
                self.aml.warnings.push(format!("\\_SB._INI: {e}"));
            }
        }
        for device in self.aml.devices() {
            let ini = join(&device, "_INI");
            if !matches!(self.aml.get(&ini), Some(Object::Method(_))) || device == "\\_SB_" {
                continue;
            }
            if self.aml.status(&device, &mut host) & 1 == 0 {
                continue;
            }
            if let Err(e) = self.aml.evaluate(&ini, Vec::new(), &mut host) {
                self.aml.warnings.push(format!("{ini}: {e}"));
            }
        }
    }

    /// Switch the machine from its firmware's handling into ACPI mode (the
    /// SCI on), if it is not there already.
    pub fn enable_acpi_mode(&mut self, host: &mut dyn Host) -> Result<bool, AmlError> {
        if self.fadt.reduced_hardware() {
            return Ok(true);
        }
        let control = read_register(host, &self.fadt.pm1a_control, 16)? as u16;
        if control & pm1::SCI_EN != 0 {
            return Ok(true);
        }
        if self.fadt.smi_command == 0 || self.fadt.acpi_enable == 0 {
            return Ok(false);
        }
        host.write(Space::Io, self.fadt.smi_command as u64, 8, self.fadt.acpi_enable as u64)?;
        for _ in 0..3000 {
            if read_register(host, &self.fadt.pm1a_control, 16)? as u16 & pm1::SCI_EN != 0 {
                return Ok(true);
            }
            host.sleep_ms(1);
        }
        Ok(false)
    }

    /// The SLP_TYP values (for PM1a and PM1b) of a sleeping state, from
    /// `\_Sx`; None when the machine has no such state.
    pub fn sleep_types(&mut self, state: u8, host: &mut dyn Host) -> Option<(u8, u8)> {
        let name = format!("\\_S{state}_");
        let mut host = self.host(host);
        let value = self.aml.evaluate_optional(&name, Vec::new(), &mut host).ok().flatten()?;
        let package = value.as_package()?;
        let a = package.first()?.as_integer()? as u8;
        // ACPI 1.0's single element held both: PM1a's in bits 0-2, PM1b's
        // in 4-6... firmware of that time put them in two bytes too.
        let b = match package.get(1).and_then(Object::as_integer) {
            Some(b) => b as u8,
            None => a >> 4,
        };
        Some((a & 7, b & 7))
    }

    /// Prepare to sleep in `state` and go: `_PTS(state)`, `_SST`, clear
    /// the wake status, then SLP_TYP and SLP_EN into the PM1 control
    /// registers. For S5 the machine is off after this; for S3 it sleeps
    /// (and returns from here only on hardware that does not).
    pub fn enter_sleep_state(&mut self, state: u8, host: &mut dyn Host) -> Result<(), AmlError> {
        let Some((type_a, type_b)) = self.sleep_types(state, host) else {
            return aml::error(format!("the machine has no S{state}"));
        };
        {
            let mut host = self.host(host);
            if let Err(e) = self.aml.evaluate_optional("\\_PTS", vec![Object::Integer(state as u64)], &mut host) {
                self.aml.warnings.push(format!("\\_PTS: {e}"));
            }
            // The system indicator: 3 sleeping, 4 sleeping with context
            // saved (S4), 1 working (on waking).
            let indicator = if state == S5 { 0 } else { 3 };
            if self.aml.exists("\\_SI._SST") {
                let _ = self.aml.evaluate("\\_SI._SST", vec![Object::Integer(indicator)], &mut host);
            }
        }
        if self.fadt.reduced_hardware() {
            if self.fadt.sleep_status.present() {
                write_register(host, &self.fadt.sleep_status, 8, 0x80)?;
            }
            return write_register(host, &self.fadt.sleep_control, 8, fadt::reduced_sleep_control(type_a) as u64);
        }
        // WAK_STS is cleared by writing it.
        write_register(host, &self.fadt.pm1a_status(), 16, pm1::WAK as u64)?;
        if self.fadt.pm1b_event.present() {
            let half = self.fadt.pm1_event_length / 2;
            write_register(host, &self.fadt.pm1b_event.at(0, half), 16, pm1::WAK as u64)?;
        }
        let current_a = read_register(host, &self.fadt.pm1a_control, 16)? as u16;
        let (a, a_go) = fadt::sleep_control(current_a, type_a);
        let b = if self.fadt.pm1b_control.present() {
            let current_b = read_register(host, &self.fadt.pm1b_control, 16)? as u16;
            Some(fadt::sleep_control(current_b, type_b))
        } else {
            None
        };
        write_register(host, &self.fadt.pm1a_control, 16, a as u64)?;
        if let Some((b, _)) = b {
            write_register(host, &self.fadt.pm1b_control, 16, b as u64)?;
        }
        write_register(host, &self.fadt.pm1a_control, 16, a_go as u64)?;
        if let Some((_, b_go)) = b {
            write_register(host, &self.fadt.pm1b_control, 16, b_go as u64)?;
        }
        Ok(())
    }

    /// After waking from `state`: `_SST(1)` (working) and `_WAK`.
    pub fn after_waking(&mut self, state: u8, host: &mut dyn Host) -> Vec<Event> {
        let notes = {
            let mut h = self.host(host);
            if self.aml.exists("\\_SI._SST") {
                let _ = self.aml.evaluate("\\_SI._SST", vec![Object::Integer(1)], &mut h);
            }
            if let Err(e) = self.aml.evaluate_optional("\\_WAK", vec![Object::Integer(state as u64)], &mut h) {
                self.aml.warnings.push(format!("\\_WAK: {e}"));
            }
            core::mem::take(&mut h.notes)
        };
        self.events_of(notes, host)
    }

    /// Restart the machine through the FADT's reset register; false if it
    /// has none (the caller tries the keyboard controller, then a triple
    /// fault).
    pub fn reset(&self, host: &mut dyn Host) -> bool {
        if !self.fadt.reset_supported() {
            return false;
        }
        write_register(host, &self.fadt.reset, 8, self.fadt.reset_value as u64).is_ok()
    }

    /// The GPEs with a handler: their numbers and whether each is
    /// level-triggered (`_Lxx`) or edge (`_Exx`).
    pub fn gpe_handlers(&self) -> Vec<(u32, bool)> {
        let mut found = Vec::new();
        for path in self.aml.children("\\_GPE") {
            let name = aml::last_segment(&path);
            let bytes = name.as_bytes();
            if bytes.len() == 4 && bytes[0] == b'_' && (bytes[1] == b'L' || bytes[1] == b'E') {
                if let Ok(n) = u32::from_str_radix(&name[2..], 16) {
                    found.push((n, bytes[1] == b'L'));
                }
            }
        }
        found
    }

    /// Where GPE `n`'s status and enable bits are: (status register,
    /// enable register, bit).
    fn gpe_register(&self, n: u32) -> Option<(Gas, Gas, u8)> {
        let (block, length, base) = if n < self.fadt.gpe0_count() {
            (self.fadt.gpe0, self.fadt.gpe0_length, 0)
        } else {
            let base = self.fadt.gpe1_base as u32;
            if !self.fadt.gpe1.present() || n < base || n >= base + self.fadt.gpe1_length as u32 / 2 * 8 {
                return None;
            }
            (self.fadt.gpe1, self.fadt.gpe1_length, base)
        };
        if !block.present() {
            return None;
        }
        let index = (n - base) / 8;
        let half = (length / 2) as u64;
        Some((block.at(index as u64, 1), block.at(half + index as u64, 1), ((n - base) % 8) as u8))
    }

    /// Let the power and sleep buttons, the GPEs with handlers and the
    /// embedded controller's GPE raise the SCI.
    pub fn enable_events(&mut self, host: &mut dyn Host) -> Result<(), AmlError> {
        if self.fadt.reduced_hardware() {
            return Ok(());
        }
        let status = self.fadt.pm1a_status();
        let enable = self.fadt.pm1a_enable();
        // Clear what is pending, then enable the fixed buttons.
        write_register(host, &status, 16, (pm1::PWRBTN | pm1::SLPBTN | pm1::RTC | pm1::WAK) as u64)?;
        let mut bits = 0u16;
        if self.fadt.fixed_power_button() {
            bits |= pm1::PWRBTN;
        }
        if self.fadt.flags & fadt::flags::SLP_BUTTON == 0 {
            bits |= pm1::SLPBTN;
        }
        let current = read_register(host, &enable, 16)? as u16;
        write_register(host, &enable, 16, (current | bits) as u64)?;
        let mut gpes: Vec<u32> = self.gpe_handlers().into_iter().map(|(n, _)| n).collect();
        if let Some(n) = self.ec.as_ref().and_then(|e| e.gpe) {
            gpes.push(n);
        }
        for n in gpes {
            if let Some((status, enable, bit)) = self.gpe_register(n) {
                write_register(host, &status, 8, 1 << bit)?;
                let current = read_register(host, &enable, 8)?;
                write_register(host, &enable, 8, current | 1 << bit)?;
            }
        }
        Ok(())
    }

    /// The SCI came: see which fixed events and GPEs are pending, run
    /// their methods (and the embedded controller's queries), clear them,
    /// and say what happened.
    pub fn handle_sci(&mut self, host: &mut dyn Host) -> Vec<Event> {
        let mut events = Vec::new();
        if !self.fadt.reduced_hardware() {
            let status = self.fadt.pm1a_status();
            let enable = self.fadt.pm1a_enable();
            if let (Ok(s), Ok(e)) = (read_register(host, &status, 16), read_register(host, &enable, 16)) {
                let pending = (s & e) as u16;
                if pending & pm1::PWRBTN != 0 {
                    let _ = write_register(host, &status, 16, pm1::PWRBTN as u64);
                    events.push(Event::PowerButton);
                }
                if pending & pm1::SLPBTN != 0 {
                    let _ = write_register(host, &status, 16, pm1::SLPBTN as u64);
                    events.push(Event::SleepButton);
                }
            }
        }
        let mut notes = Vec::new();
        let ec_gpe = self.ec.as_ref().and_then(|e| e.gpe);
        let mut handlers = self.gpe_handlers();
        if let Some(n) = ec_gpe {
            handlers.retain(|(h, _)| *h != n);
            handlers.push((n, false));
        }
        for (n, level) in handlers {
            let Some((status, enable, bit)) = self.gpe_register(n) else { continue };
            let (Ok(s), Ok(e)) = (read_register(host, &status, 8), read_register(host, &enable, 8)) else { continue };
            if s & e & (1 << bit) == 0 {
                continue;
            }
            if !level {
                let _ = write_register(host, &status, 8, 1 << bit);
            }
            if Some(n) == ec_gpe {
                notes.extend(self.run_ec_queries(host));
            } else {
                let method = format!("\\_GPE._{}{n:02X}", if level { 'L' } else { 'E' });
                let mut h = self.host(host);
                if let Err(e) = self.aml.evaluate(&method, Vec::new(), &mut h) {
                    self.aml.warnings.push(format!("{method}: {e}"));
                }
                notes.extend(core::mem::take(&mut h.notes));
            }
            if level {
                let _ = write_register(host, &status, 8, 1 << bit);
            }
        }
        events.extend(self.events_of(notes, host));
        events
    }

    /// Run the `_Qxx` methods of the embedded controller's pending events.
    fn run_ec_queries(&mut self, host: &mut dyn Host) -> Vec<(String, u64)> {
        let Some(controller) = self.ec.clone() else { return Vec::new() };
        let mut notes = Vec::new();
        for _ in 0..16 {
            let Ok(Some(query)) = ec::query(host, controller.ports) else { break };
            let method = join(&controller.path, &format!("_Q{query:02X}"));
            if !self.aml.exists(&method) {
                continue;
            }
            let mut h = self.host(host);
            if let Err(e) = self.aml.evaluate(&method, Vec::new(), &mut h) {
                self.aml.warnings.push(format!("{method}: {e}"));
            }
            notes.extend(core::mem::take(&mut h.notes));
        }
        notes
    }

    fn ids_of(&mut self, path: &str, host: &mut dyn Host) -> Vec<String> {
        if let Some(ids) = self.ids.get(path) {
            return ids.clone();
        }
        let mut h = self.host(host);
        let ids = self.aml.ids(path, &mut h);
        self.ids.insert(String::from(path), ids.clone());
        ids
    }

    /// What the `Notify`s AML made mean.
    fn events_of(&mut self, notes: Vec<(String, u64)>, host: &mut dyn Host) -> Vec<Event> {
        let mut events = Vec::new();
        for (path, value) in notes {
            let ids = self.ids_of(&path, host);
            let has = |id: &str| ids.iter().any(|i| i == id);
            let is_backlight = self.aml.exists(&join(&path, "_BCL"));
            let event = if has("PNP0C0C") && value == 0x80 {
                Event::PowerButton
            } else if has("PNP0C0E") && value == 0x80 {
                Event::SleepButton
            } else if has("PNP0C0D") && value == 0x80 {
                Event::Lid
            } else if has("PNP0C0A") && (value == 0x80 || value == 0x81) {
                Event::Battery
            } else if has("ACPI0003") && value == 0x80 {
                Event::Ac
            } else if is_backlight && value == 0x86 {
                Event::BrightnessUp
            } else if is_backlight && value == 0x87 {
                Event::BrightnessDown
            } else {
                Event::Notify(path, value)
            };
            if !events.contains(&event) {
                events.push(event);
            }
        }
        events
    }

    /// Whether the lid is open (None: no lid).
    pub fn lid_open(&mut self, host: &mut dyn Host) -> Option<bool> {
        let mut h = self.host(host);
        let lid = self.aml.devices_with_id("PNP0C0D", &mut h).into_iter().next()?;
        let value = self.aml.integer(&join(&lid, "_LID"), &mut h).ok()?;
        Some(value != 0)
    }

    /// The AC adapter and batteries.
    pub fn power_source(&mut self, host: &mut dyn Host) -> battery::PowerSource {
        let mut h = self.host(host);
        battery::read(&mut self.aml, &mut h)
    }

    pub fn backlights(&mut self, host: &mut dyn Host) -> Vec<backlight::Backlight> {
        let mut h = self.host(host);
        backlight::find(&mut self.aml, &mut h)
    }

    pub fn brightness(&mut self, host: &mut dyn Host, light: &backlight::Backlight) -> Option<u8> {
        let mut h = self.host(host);
        backlight::current(&mut self.aml, &mut h, light)
    }

    pub fn set_brightness(&mut self, host: &mut dyn Host, light: &backlight::Backlight, percent: u8) -> Result<u8, AmlError> {
        let mut h = self.host(host);
        backlight::set(&mut self.aml, &mut h, light, percent)
    }
}
