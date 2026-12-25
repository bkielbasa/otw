//! The machine's time zone in the registry of a drive that never had one
//! set (#2196): `Control\TimeZoneInformation` with UTC's values, the
//! zone OTW's own functions take such a machine to be in
//! (`clock::zone::load`).
//!
//! Every Windows has the key and its `TimeZoneKeyName`. GLib reads the
//! name there for the local zone (`g_time_zone_new_local`) and, without
//! it, makes a zone with no name from GetTimeZoneInformation and stops on
//! its own assertion (`g_time_zone_new_identifier: assertion failed:
//! (tz->name != NULL)`): GIMP 3.2.8 ended so when its New Image dialog's
//! OK made the image.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const REG_BINARY: u32 = 3;

impl Registry {
    /// The zone's key as `clock::zone::save` writes it, for UTC, unless
    /// the drive has a zone already (its `Bias`: what `load` goes by).
    pub(super) fn seed_time_zone(&mut self) {
        let path = split(crate::win32::clock::zone::KEY);
        if self.root.find(&path).is_some_and(|key| key.value("Bias").is_some()) {
            return;
        }
        let zone = crate::win32::clock::zone::utc();
        let dword = |v: i32| v.to_le_bytes().to_vec();
        self.root.create(&path);
        let key = self.root.find_mut(&path).expect("created");
        for (name, kind, data) in [
            ("Bias", REG_DWORD, dword(zone.tzi.bias)),
            ("StandardBias", REG_DWORD, dword(zone.tzi.standard_bias)),
            ("DaylightBias", REG_DWORD, dword(zone.tzi.daylight_bias)),
            ("ActiveTimeBias", REG_DWORD, dword(zone.tzi.bias)),
            ("DynamicDaylightTimeDisabled", REG_DWORD, dword(0)),
            // The CMOS clock keeps UTC.
            ("RealTimeIsUniversal", REG_DWORD, dword(1)),
            ("StandardStart", REG_BINARY, zone.tzi.standard.to_bytes().to_vec()),
            ("DaylightStart", REG_BINARY, zone.tzi.daylight.to_bytes().to_vec()),
            ("StandardName", REG_SZ, sz(zone.standard_name.as_bytes())),
            ("DaylightName", REG_SZ, sz(zone.daylight_name.as_bytes())),
            ("TimeZoneKeyName", REG_SZ, sz(zone.key.as_bytes())),
        ] {
            if key.value(name).is_none() {
                key.set_value(name, kind, data);
            }
        }
    }
}
