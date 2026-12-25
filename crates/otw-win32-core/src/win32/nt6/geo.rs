//! KERNEL32's geographical locations. OTW's user is in the United States,
//! as its locale (en-US) says.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_FLAGS: u32 = 1004;

/// The United States' GEOID.
pub const UNITED_STATES: u32 = 244;
const GEOID_NOT_AVAILABLE: u64 = u32::MAX as u64;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetUserGeoID" => 1,
        "GetUserDefaultGeoName" => 2,
        "GetGeoInfoW" | "GetGeoInfoA" => 5,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // GEOCLASS_NATION 16; GEOCLASS_REGION 14 (the United States lie in
        // Northern America, 23); others are not classes.
        "GetUserGeoID" => match p(0) {
            16 => UNITED_STATES as u64,
            14 => 23,
            _ => GEOID_NOT_AVAILABLE,
        },
        // (buffer, length): the ISO name, with its length.
        "GetUserDefaultGeoName" => {
            let needed = 3u64;
            if p(1) == 0 {
                return Some(needed);
            }
            if p(1) < 3 {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            // (The buffer whole, #2028.)
            super::write_text_at(memory, a[0], "US", true);
            needed
        }
        // (location, type, buffer, length, language): characters written
        // with the terminator, or needed when the length is 0.
        "GetGeoInfoW" | "GetGeoInfoA" => {
            let wide = name.ends_with('W');
            let Some(text) = geo_info(p(0), p(1)) else {
                let code = if p(0) == UNITED_STATES { ERROR_INVALID_FLAGS } else { ERROR_INVALID_PARAMETER };
                return Some(fail(ctx, code));
            };
            let needed = super::text_units(&text, wide) + 1;
            if p(3) == 0 {
                return Some(needed as u64);
            }
            // (The buffer whole: one whose low half is 0 is no NULL, #2028.)
            if p(3) < needed || a[2] == 0 {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            super::write_text_at(memory, a[2], &text, wide);
            needed as u64
        }
        _ => return None,
    })
}

/// A SYSGEOTYPE of a location OTW knows (the United States).
pub fn geo_info(location: u32, kind: u32) -> Option<String> {
    if location != UNITED_STATES {
        return None;
    }
    Some(
        match kind {
            1 => "244",                      // GEO_NATION
            2 => "39.76",                    // GEO_LATITUDE
            3 => "-98.5",                    // GEO_LONGITUDE
            4 => "US",                       // GEO_ISO2
            5 => "USA",                      // GEO_ISO3
            6 => "en-US",                    // GEO_RFC1766
            7 => "0409",                     // GEO_LCID
            8 => "United States",            // GEO_FRIENDLYNAME
            9 => "United States of America", // GEO_OFFICIALNAME
            12 => "840",                     // GEO_ISO_UN_NUMBER
            13 => "23",                      // GEO_PARENT
            14 => "1",                       // GEO_DIALINGCODE
            15 => "USD",                     // GEO_CURRENCYCODE
            16 => "$",                       // GEO_CURRENCYSYMBOL
            17 => "US",                      // GEO_NAME
            18 => "244",                     // GEO_ID
            _ => return None,
        }
        .to_owned(),
    )
}

#[cfg(test)]
#[path = "geo_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, read_wide, x64};
    use super::*;

    #[test]
    fn the_user_is_in_the_united_states() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "GetUserGeoID", &[16]), 244);
        assert_eq!(call(&ctx, &mut memory, "GetUserGeoID", &[99]), GEOID_NOT_AVAILABLE);
    }

    #[test]
    fn geo_info_asks_size_then_fills() {
        let (ctx, mut memory) = x64();
        // GEO_ISO2: "US" and its terminator.
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoW", &[244, 4, 0, 0, 0]), 3);
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoW", &[244, 4, 0x100, 3, 0]), 3);
        assert_eq!(read_wide(&mut memory, 0x100), "US");
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoW", &[244, 8, 0x100, 3, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoA", &[244, 5, 0x200, 10, 0]), 4);
        assert_eq!(memory.read_bytes(0x200, 4).unwrap(), b"USA\0");
        // Somewhere else; a type there is not.
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoW", &[94, 4, 0x100, 10, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "GetGeoInfoW", &[244, 99, 0x100, 10, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_FLAGS);
    }
}
