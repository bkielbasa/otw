//! BCRYPT's random number generator providers (#2890): Boost.UUID opens
//! one before it makes an identifier.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{wide, x86};

#[test]
fn the_random_generators_open_and_close() {
    let (ctx, mut memory) = x86();
    for id in ["RNG", "FIPS186DSARNG", "DUALECRNG"] {
        let _ = memory.write_bytes(0x400, &wide(id));
        let mut call = |name: &str, args: &[u32]| dispatch_for(&ctx, &mut memory, "bcrypt.dll", name, args).unwrap().value;
        assert_eq!(call("BCryptOpenAlgorithmProvider", &[0x100, 0x400, 0, 0]), 0, "{id}");
        let handle = memory.read_u32(0x100).unwrap();
        let mut call = |name: &str, args: &[u32]| dispatch_for(&ctx, &mut memory, "bcrypt.dll", name, args).unwrap().value;
        assert_eq!(call("BCryptCloseAlgorithmProvider", &[handle, 0]), 0, "{id}");
    }
}
