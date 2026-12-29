//! Media Foundation's start and stop, which Shotcut calls as it starts
//! (#2799), as Windows answered `mfstart2799.c`
//! (testdata/mfstart2799-windows.txt): MFStartup takes any version whose
//! high half (MF_SDK_VERSION) is at most 2, whatever the flags;
//! MFShutdown answers S_OK however often it is called.
//!
//! Nothing of OTW's MFPlat.DLL needs the platform started, so the starts
//! are not counted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const S_OK: u32 = 0;
const MF_E_BAD_STARTUP_VERSION: u32 = 0xC00D_36E3;
/// The MF_SDK_VERSION of Windows 7 and later.
const SDK_VERSION: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "MFStartup" => 2,
        "MFShutdown" => 0,
        _ => return None,
    })
}

pub fn call(name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        // (version, flags)
        "MFStartup" if args.first()? >> 16 > SDK_VERSION => MF_E_BAD_STARTUP_VERSION,
        "MFStartup" | "MFShutdown" => S_OK,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "mfplat_tests.rs"]
mod tests;
