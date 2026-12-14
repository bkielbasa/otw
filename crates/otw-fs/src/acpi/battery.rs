//! Batteries (`PNP0C0A` devices) and AC adapters (`ACPI0003`): what
//! `_BIF`/`_BIX` say a battery is, what `_BST` says it is doing, and the
//! charge and time left worked out from them.

use alloc::string::String;
use alloc::vec::Vec;

use super::aml::{Aml, Host, Object};

/// ACPI's "unknown" value in battery packages.
pub const UNKNOWN: u32 = 0xFFFF_FFFF;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatteryInfo {
    /// Capacities in mAh (true) or mWh (false).
    pub milliamp_hours: bool,
    pub design_capacity: u32,
    pub full_capacity: u32,
    /// Rechargeable (true) or primary.
    pub rechargeable: bool,
    pub design_voltage: u32,
    pub warning_capacity: u32,
    pub low_capacity: u32,
    pub cycle_count: Option<u32>,
    pub model: String,
    pub serial: String,
    pub kind: String,
    pub oem: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryState {
    pub discharging: bool,
    pub charging: bool,
    pub critical: bool,
    /// mA or mW (UNKNOWN when not known).
    pub rate: u32,
    pub remaining: u32,
    pub voltage: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub path: String,
    pub present: bool,
    pub info: BatteryInfo,
    pub state: BatteryState,
}

fn number(element: Option<&Object>) -> u32 {
    match element {
        Some(Object::Integer(v)) => *v as u32,
        Some(Object::Buffer(b)) => {
            let b = b.borrow();
            let mut v = 0u32;
            for (i, byte) in b.iter().take(4).enumerate() {
                v |= (*byte as u32) << (8 * i);
            }
            v
        }
        _ => UNKNOWN,
    }
}

fn text(element: Option<&Object>) -> String {
    match element {
        Some(Object::String(s)) => String::from(s.trim_end_matches('\0').trim()),
        Some(Object::Buffer(b)) => {
            let b = b.borrow();
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            String::from(String::from_utf8_lossy(&b[..end]).trim())
        }
        _ => String::new(),
    }
}

/// `_BIF`'s package (13 elements).
pub fn parse_bif(package: &[Object]) -> Option<BatteryInfo> {
    if package.len() < 9 {
        return None;
    }
    let n = |i: usize| number(package.get(i));
    Some(BatteryInfo {
        milliamp_hours: n(0) == 1,
        design_capacity: n(1),
        full_capacity: n(2),
        rechargeable: n(3) == 1,
        design_voltage: n(4),
        warning_capacity: n(5),
        low_capacity: n(6),
        cycle_count: None,
        model: text(package.get(9)),
        serial: text(package.get(10)),
        kind: text(package.get(11)),
        oem: text(package.get(12)),
    })
}

/// `_BIX`'s package (revision 0: 20 elements, 1: 21), which adds the
/// cycle count and the sampling times.
pub fn parse_bix(package: &[Object]) -> Option<BatteryInfo> {
    if package.len() < 20 {
        return None;
    }
    let n = |i: usize| number(package.get(i));
    let cycles = n(8);
    Some(BatteryInfo {
        milliamp_hours: n(1) == 1,
        design_capacity: n(2),
        full_capacity: n(3),
        rechargeable: n(4) == 1,
        design_voltage: n(5),
        warning_capacity: n(6),
        low_capacity: n(7),
        cycle_count: (cycles != UNKNOWN).then_some(cycles),
        model: text(package.get(16)),
        serial: text(package.get(17)),
        kind: text(package.get(18)),
        oem: text(package.get(19)),
    })
}

/// `_BST`'s package: state, present rate, remaining capacity, voltage.
pub fn parse_bst(package: &[Object]) -> Option<BatteryState> {
    if package.len() < 4 {
        return None;
    }
    let state = number(package.first());
    Some(BatteryState {
        discharging: state & 1 != 0,
        charging: state & 2 != 0,
        critical: state & 4 != 0,
        rate: number(package.get(1)),
        remaining: number(package.get(2)),
        voltage: number(package.get(3)),
    })
}

impl Battery {
    /// How full it is (0 to 100), if known.
    pub fn percent(&self) -> Option<u8> {
        let full = match self.info.full_capacity {
            0 | UNKNOWN => self.info.design_capacity,
            v => v,
        };
        if !self.present || full == 0 || full == UNKNOWN || self.state.remaining == UNKNOWN {
            return None;
        }
        Some(((self.state.remaining as u64 * 100 + full as u64 / 2) / full as u64).min(100) as u8)
    }

    /// Seconds left at the present rate, when discharging and known.
    pub fn seconds_left(&self) -> Option<u32> {
        let s = &self.state;
        if !self.present || !s.discharging || s.rate == 0 || s.rate == UNKNOWN || s.remaining == UNKNOWN {
            return None;
        }
        Some((s.remaining as u64 * 3600 / s.rate as u64).min(u32::MAX as u64 - 1) as u32)
    }

    /// Seconds a full battery lasts at the present rate.
    pub fn seconds_full(&self) -> Option<u32> {
        let s = &self.state;
        let full = self.info.full_capacity;
        if !self.present || !s.discharging || s.rate == 0 || s.rate == UNKNOWN || full == 0 || full == UNKNOWN {
            return None;
        }
        Some((full as u64 * 3600 / s.rate as u64).min(u32::MAX as u64 - 1) as u32)
    }
}

/// What the machine runs on: AC, and each battery.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PowerSource {
    /// None: no AC adapter device (a desktop: always on AC).
    pub ac_online: Option<bool>,
    pub batteries: Vec<Battery>,
}

impl PowerSource {
    /// The charge of all batteries together.
    pub fn percent(&self) -> Option<u8> {
        let present: Vec<&Battery> = self.batteries.iter().filter(|b| b.present).collect();
        match present.len() {
            0 => None,
            1 => present[0].percent(),
            _ => {
                let (mut remaining, mut full) = (0u64, 0u64);
                for b in &present {
                    let f = match b.info.full_capacity {
                        0 | UNKNOWN => b.info.design_capacity,
                        v => v,
                    };
                    if f == UNKNOWN || b.state.remaining == UNKNOWN {
                        return None;
                    }
                    remaining += b.state.remaining as u64;
                    full += f as u64;
                }
                (full > 0).then(|| ((remaining * 100 + full / 2) / full).min(100) as u8)
            }
        }
    }

    pub fn charging(&self) -> bool {
        self.batteries.iter().any(|b| b.present && b.state.charging)
    }

    pub fn has_battery(&self) -> bool {
        self.batteries.iter().any(|b| b.present)
    }

    /// On AC: an adapter says so, or there is no battery to run on.
    pub fn on_ac(&self) -> bool {
        match self.ac_online {
            Some(online) => online,
            None => !self.batteries.iter().any(|b| b.present && b.state.discharging),
        }
    }

    pub fn seconds_left(&self) -> Option<u32> {
        let mut total = 0u32;
        let mut any = false;
        for b in self.batteries.iter().filter(|b| b.present) {
            if let Some(s) = b.seconds_left() {
                total = total.saturating_add(s);
                any = true;
            }
        }
        any.then_some(total)
    }
}

/// Read every battery and AC adapter in the namespace.
pub fn read(aml: &mut Aml, host: &mut dyn Host) -> PowerSource {
    let mut source = PowerSource::default();
    for path in aml.devices_with_id("ACPI0003", host) {
        if let Ok(Some(value)) = aml.evaluate_optional(&super::aml::join(&path, "_PSR"), Vec::new(), host) {
            let online = value.as_integer().unwrap_or(0) != 0;
            source.ac_online = Some(source.ac_online.unwrap_or(false) || online);
        }
    }
    for path in aml.devices_with_id("PNP0C0A", host) {
        source.batteries.push(read_battery(aml, host, &path));
    }
    source
}

/// One battery: present (`_STA` bit 4), what it is, what it does.
pub fn read_battery(aml: &mut Aml, host: &mut dyn Host, path: &str) -> Battery {
    let status = aml.status(path, host);
    let mut battery = Battery { path: String::from(path), present: status & 0x10 != 0, ..Default::default() };
    if !battery.present {
        return battery;
    }
    let info = aml
        .evaluate_optional(&super::aml::join(path, "_BIX"), Vec::new(), host)
        .ok()
        .flatten()
        .and_then(|v| v.as_package())
        .and_then(|p| parse_bix(&p))
        .or_else(|| {
            aml.evaluate_optional(&super::aml::join(path, "_BIF"), Vec::new(), host)
                .ok()
                .flatten()
                .and_then(|v| v.as_package())
                .and_then(|p| parse_bif(&p))
        });
    battery.info = info.unwrap_or_default();
    if let Some(state) = aml
        .evaluate_optional(&super::aml::join(path, "_BST"), Vec::new(), host)
        .ok()
        .flatten()
        .and_then(|v| v.as_package())
        .and_then(|p| parse_bst(&p))
    {
        battery.state = state;
    } else {
        battery.state.remaining = UNKNOWN;
        battery.state.rate = UNKNOWN;
    }
    battery
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(values: &[u64]) -> Vec<Object> {
        values.iter().map(|&v| Object::Integer(v)).collect()
    }

    #[test]
    fn bif_and_bst_give_the_charge_and_time_left() {
        let mut bif = ints(&[1, 5000, 4500, 1, 11100, 450, 150, 10, 10]);
        bif.extend([Object::string("DELL 1234"), Object::string("42"), Object::string("LION"), Object::string("SMP")]);
        let info = parse_bif(&bif).unwrap();
        assert!(info.milliamp_hours);
        assert_eq!(info.full_capacity, 4500);
        assert_eq!(info.model, "DELL 1234");
        let state = parse_bst(&ints(&[1, 1500, 2250, 11800])).unwrap();
        assert!(state.discharging && !state.charging);
        let battery = Battery { path: String::from("\\_SB_.BAT0"), present: true, info, state };
        assert_eq!(battery.percent(), Some(50));
        // 2250 mAh at 1500 mA: an hour and a half.
        assert_eq!(battery.seconds_left(), Some(5400));
        assert_eq!(battery.seconds_full(), Some(10800));
    }

    #[test]
    fn unknown_values_give_nothing() {
        let state = parse_bst(&ints(&[2, UNKNOWN as u64, UNKNOWN as u64, 12000])).unwrap();
        let battery = Battery { path: String::new(), present: true, info: BatteryInfo { full_capacity: 4000, ..Default::default() }, state };
        assert_eq!(battery.percent(), None);
        assert_eq!(battery.seconds_left(), None);
        assert!(battery.state.charging);
    }

    #[test]
    fn bix_has_the_cycle_count() {
        let mut bix = ints(&[0, 0, 50000, 48000, 1, 15000, 4800, 1000, 312, 95000, 1000, 1000, 500, 500, 100, 100]);
        bix.extend([Object::string("Model"), Object::string("S1"), Object::string("LiP"), Object::string("Acme")]);
        let info = parse_bix(&bix).unwrap();
        assert!(!info.milliamp_hours);
        assert_eq!(info.full_capacity, 48000);
        assert_eq!(info.cycle_count, Some(312));
        assert_eq!(info.oem, "Acme");
        assert!(parse_bix(&bix[..19]).is_none());
    }

    #[test]
    fn two_batteries_add_up() {
        let make = |full, remaining| Battery {
            path: String::new(),
            present: true,
            info: BatteryInfo { full_capacity: full, ..Default::default() },
            state: BatteryState { discharging: true, remaining, rate: 1000, ..Default::default() },
        };
        let source = PowerSource { ac_online: Some(false), batteries: vec![make(4000, 4000), make(4000, 0)] };
        assert_eq!(source.percent(), Some(50));
        assert!(!source.on_ac());
        assert_eq!(source.seconds_left(), Some(4 * 3600));
        let desktop = PowerSource::default();
        assert!(desktop.on_ac() && !desktop.has_battery() && desktop.percent().is_none());
    }
}
