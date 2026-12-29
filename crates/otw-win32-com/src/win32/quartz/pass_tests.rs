#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::super::E_NOINTERFACE;
use super::*;

#[test]
fn a_renderers_seeking_goes_to_the_pin_it_is_connected_to() {
    // Round pass, run 52491452954.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        world.add(Filter { has_seek: true, ..filter("src", false) });
        world.add(filter("ren", true));
        let (out, into) = (world.face(0, Kinds::Pin), world.face(1, Kinds::Pin));
        let pass = world.create("060AF76C-68DD-11D0-8FC1-00C04FD9189D", 0, "36B73883-C2C8-11CF-8B46-00805F6CEF60").unwrap();
        assert_eq!(world.query(pass, Iface::PassThru, iface::IID_IMEDIA_SEEKING), Err(E_NOINTERFACE), "not before Init");
        assert_eq!(world.call(pass, Iface::PassThru, "Init", &[1, into]), S_OK);
        assert_eq!(world.call(pass, Iface::PassThru, "Init", &[1, into]), E_FAIL);
        let seeking = world.query(pass, Iface::PassThru, iface::IID_IMEDIA_SEEKING).unwrap();
        assert!(world.query(pass, Iface::PassThru, iface::IID_IMEDIA_POSITION).is_ok());

        // Not connected: refused, and nothing written.
        world.put_u64(AT + 0x50, 77);
        assert_eq!(world.call(seeking, Iface::Seeking, "GetDuration", &[AT + 0x50]), E_NOTIMPL);
        assert_eq!(world.u64(AT + 0x50), 77);

        Mem::new(&ctx, &mut world).method(out, 3, "pp", &[into, 0]);
        world.take_log();
        let refs: Vec<i64> = world.filters.iter().map(|f| f.refs).collect();
        assert_eq!(world.call(seeking, Iface::Seeking, "GetDuration", &[AT + 0x50]), S_OK);
        assert_eq!(world.u64(AT + 0x50), 50_000_000);
        world.put_u64(AT + 0x50, 10_000_000);
        world.put_u64(AT + 0x58, 0);
        assert_eq!(world.call(seeking, Iface::Seeking, "SetPositions", &[AT + 0x50, 1, AT + 0x58, 0]), S_OK);
        assert_eq!(world.call(seeking, Iface::Seeking, "SetRate", &[1.5f64.to_bits()]), S_OK);
        assert_eq!(world.take_log(), ["    src seek SetPositions 10000000 0x1 0 0", "    src seek SetRate 1.5"]);
        assert_eq!(world.filters.iter().map(|f| f.refs).collect::<Vec<_>>(), refs, "nothing is kept");

        // A source that cannot be sought.
        world.filters[0].has_seek = false;
        assert_eq!(world.call(seeking, Iface::Seeking, "GetDuration", &[AT + 0x50]), E_NOTIMPL);
    }
}
