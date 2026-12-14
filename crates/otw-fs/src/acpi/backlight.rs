//! Screen brightness through ACPI's video extensions: a display output
//! device lists its levels (`_BCL`), sets one (`_BCM`) and says which is
//! set (`_BQC`).

use alloc::string::String;
use alloc::vec::Vec;

use super::aml::{join, Aml, Host, Object};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlight {
    /// The output device (an LCD panel's) with the methods.
    pub path: String,
    /// The levels it can be set to, lowest first (0 to 100).
    pub levels: Vec<u8>,
    /// What the firmware suggests on AC and on battery.
    pub on_ac: Option<u8>,
    pub on_battery: Option<u8>,
}

/// `_BCL`'s package: the level for full power, the level on battery, then
/// the levels (in any order; some firmware repeats them).
pub fn parse_bcl(package: &[Object]) -> Option<(Option<u8>, Option<u8>, Vec<u8>)> {
    let values: Vec<u8> = package.iter().filter_map(|o| o.as_integer()).map(|v| v.min(100) as u8).collect();
    if values.len() < 3 {
        return None;
    }
    let mut levels = values[2..].to_vec();
    levels.sort_unstable();
    levels.dedup();
    Some((Some(values[0]), Some(values[1]), levels))
}

impl Backlight {
    /// The level nearest `percent`.
    pub fn nearest(&self, percent: u8) -> u8 {
        *self.levels.iter().min_by_key(|&&l| (l as i32 - percent as i32).abs()).unwrap_or(&percent)
    }

    /// The next level up (or down) from `current`.
    pub fn step(&self, current: u8, up: bool) -> u8 {
        let next = if up { self.levels.iter().find(|&&l| l > current) } else { self.levels.iter().rev().find(|&&l| l < current) };
        next.copied().unwrap_or(current)
    }
}

/// The backlights in the namespace: output devices with all three methods.
pub fn find(aml: &mut Aml, host: &mut dyn Host) -> Vec<Backlight> {
    let mut found = Vec::new();
    for device in aml.devices() {
        if !(aml.exists(&join(&device, "_BCL")) && aml.exists(&join(&device, "_BCM"))) {
            continue;
        }
        let Ok(value) = aml.evaluate(&join(&device, "_BCL"), Vec::new(), host) else { continue };
        let Some((on_ac, on_battery, levels)) = value.as_package().and_then(|p| parse_bcl(&p)) else { continue };
        found.push(Backlight { path: device, levels, on_ac, on_battery });
    }
    found
}

/// The level set now (`_BQC`), if the device says.
pub fn current(aml: &mut Aml, host: &mut dyn Host, backlight: &Backlight) -> Option<u8> {
    let path = join(&backlight.path, "_BQC");
    let value = aml.evaluate_optional(&path, Vec::new(), host).ok().flatten()?;
    value.as_integer().filter(|&v| v <= 100).map(|v| v as u8)
}

/// Set the level nearest `percent` (`_BCM`); the level set.
pub fn set(aml: &mut Aml, host: &mut dyn Host, backlight: &Backlight, percent: u8) -> Result<u8, super::aml::AmlError> {
    let level = backlight.nearest(percent);
    aml.evaluate(&join(&backlight.path, "_BCM"), alloc::vec![Object::Integer(level as u64)], host)?;
    Ok(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bcl_levels_are_sorted_and_the_nearest_is_found() {
        let package: Vec<Object> = [100u64, 40, 10, 40, 100, 70, 10].iter().map(|&v| Object::Integer(v)).collect();
        let (ac, battery, levels) = parse_bcl(&package).unwrap();
        assert_eq!((ac, battery), (Some(100), Some(40)));
        assert_eq!(levels, vec![10, 40, 70, 100]);
        let b = Backlight { path: String::new(), levels, on_ac: ac, on_battery: battery };
        assert_eq!(b.nearest(50), 40);
        assert_eq!(b.nearest(60), 70);
        assert_eq!(b.step(40, true), 70);
        assert_eq!(b.step(40, false), 10);
        assert_eq!(b.step(100, true), 100);
        assert!(parse_bcl(&package[..2]).is_none());
    }
}
