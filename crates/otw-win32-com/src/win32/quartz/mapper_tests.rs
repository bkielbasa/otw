#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::*;

#[test]
fn a_search_finds_no_filter() {
    // Round mapper, run 52491452954: a search nothing matches.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let mapper = world.create("CDA42200-BD88-11D0-BD4E-00A0C911CE86", 0, "B79BB0B0-33C1-11D1-ABE1-00A0C905F375").unwrap();
        let mut args = [0; 15];
        assert_eq!(world.call(mapper, Iface::Mapper, "EnumMatchingFilters", &args), E_POINTER);
        args[0] = AT + 0x50;
        assert_eq!(world.call(mapper, Iface::Mapper, "EnumMatchingFilters", &args), S_OK);
        let list = world.ptr_at(AT + 0x50);
        world.put_u64(AT + 0x50, 77);
        world.put_u32(AT + 0x58, 77);
        assert_eq!(world.call(list, Iface::EnumMoniker, "Next", &[1, AT + 0x50, AT + 0x58]), S_FALSE);
        assert_eq!((world.u64(AT + 0x50), world.u32(AT + 0x58)), (77, 0));
        assert_eq!(world.call(list, Iface::EnumMoniker, "Reset", &[]), S_OK);
        assert_eq!(world.call(list, Iface::EnumMoniker, "Skip", &[1]), E_NOTIMPL);
        assert_eq!(world.call(list, Iface::EnumMoniker, "Clone", &[AT + 0x50]), E_NOTIMPL);
        assert_eq!(world.ptr_at(AT + 0x50), 0);
        assert_eq!(world.call(list, Iface::EnumMoniker, "Release", &[]), 0);
        assert_eq!(world.call(mapper, Iface::Mapper, "UnregisterFilter", &[0, 0, AT]), S_OK);
    }
}
