//! FindNextStreamW (#2588): both widths have it, and with no search begun
//! (FindFirstStreamW finds no streams) there is none to go on with.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

#[test]
fn a_search_for_streams_ends_where_it_begins() {
    for (wide, invalid) in [(true, u64::MAX), (false, 0xFFFF_FFFF)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let mut m = Sparse::new(if wide { 8 } else { 4 });
        let call = |m: &mut Sparse, name: &str, args: &[u64]| {
            let import = ImportName::ByName(name.into());
            let outcome = SystemCalls::call(&ctx, m, "KERNEL32.dll", &import, &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(outcome.arg_count, args.len(), "{name}");
            (outcome.wide.unwrap_or(outcome.value.into()), ctx.shared.borrow().last_error)
        };
        assert_eq!(call(&mut m, "FindFirstStreamW", &[0x1000, 0, 0x2000, 0]), (invalid, 38));
        assert_eq!(call(&mut m, "FindNextStreamW", &[invalid, 0x2000]), (0, 6));
        assert!(!m.0.contains_key(&0x2000), "nothing written");
        assert_eq!(m.read_u32(0x2000), Some(0));
    }
}
