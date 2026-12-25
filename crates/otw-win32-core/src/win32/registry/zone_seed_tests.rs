//! A drive with no time zone set has UTC's key (#2196): what GLib's
//! `g_time_zone_new_local` reads (`TimeZoneKeyName`), without which GIMP
//! 3.2.8 stopped on GLib's assertion as it made a new image.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::clock::zone;

fn empty() -> Registry {
    Registry {
        file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: false,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    }
}

fn value(registry: &Registry, name: &str) -> Option<(u32, Vec<u8>)> {
    registry.root.find(&split(zone::KEY))?.value(name).map(|v| (v.kind, v.data.clone()))
}

#[test]
fn a_drive_without_a_zone_names_utc_as_the_functions_take_it_to_be() {
    let mut registry = empty();
    assert_eq!(value(&registry, "TimeZoneKeyName"), None);
    registry.seed_time_zone();
    let utc = zone::utc();
    assert_eq!(utc.key, "UTC");
    assert_eq!(value(&registry, "TimeZoneKeyName"), Some((REG_SZ, sz(b"UTC"))));
    assert_eq!(value(&registry, "StandardName"), Some((REG_SZ, sz(utc.standard_name.as_bytes()))));
    assert_eq!(value(&registry, "DaylightName"), Some((REG_SZ, sz(utc.daylight_name.as_bytes()))));
    for name in ["Bias", "StandardBias", "DaylightBias", "ActiveTimeBias", "DynamicDaylightTimeDisabled"] {
        assert_eq!(value(&registry, name), Some((REG_DWORD, vec![0; 4])), "{name}");
    }
    assert_eq!(value(&registry, "RealTimeIsUniversal"), Some((REG_DWORD, 1u32.to_le_bytes().to_vec())));
    // No daylight time: both dates empty (month 0).
    assert_eq!(value(&registry, "StandardStart"), Some((3, vec![0; 16])));
    assert_eq!(value(&registry, "DaylightStart"), Some((3, vec![0; 16])));
}

#[test]
fn a_drive_with_a_zone_keeps_it() {
    let mut registry = empty();
    let path = split(zone::KEY);
    registry.root.create(&path);
    let key = registry.root.find_mut(&path).unwrap();
    key.set_value("Bias", REG_DWORD, (-60i32).to_le_bytes().to_vec());
    key.set_value("TimeZoneKeyName", REG_SZ, sz(b"Central European Standard Time"));
    let before = registry.root.find(&path).unwrap().values.len();
    registry.seed_time_zone();
    assert_eq!(value(&registry, "Bias"), Some((REG_DWORD, (-60i32).to_le_bytes().to_vec())));
    assert_eq!(value(&registry, "TimeZoneKeyName"), Some((REG_SZ, sz(b"Central European Standard Time"))));
    assert_eq!(registry.root.find(&path).unwrap().values.len(), before);
    // Seeding again changes nothing either.
    let mut fresh = empty();
    fresh.seed_time_zone();
    let once = fresh.root.find(&path).unwrap().values.len();
    fresh.seed_time_zone();
    assert_eq!(fresh.root.find(&path).unwrap().values.len(), once);
}
