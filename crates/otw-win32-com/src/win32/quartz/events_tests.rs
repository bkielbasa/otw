#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::iface::Iface;
use super::super::test_support::*;
use super::super::tests::Program;
use super::*;

#[test]
fn a_graph_without_streams_tells_as_on_windows() {
    // Round graph, run 52491452954.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        assert_eq!(p.on(Iface::Event, "WaitForCompletion", &[100, AT + 0x50]), VFW_E_WRONG_STATE);
        assert_eq!(p.on(Iface::Event, "GetEvent", &[AT + 0x50, AT + 0x58, AT + 0x60, 0]), E_ABORT);
        assert_eq!(p.on(Iface::Event, "GetNotifyFlags", &[AT + 0x50]), S_OK);
        assert_eq!(p.world.u32(AT + 0x50), 0);
        assert_eq!(p.on(Iface::Event, "SetNotifyFlags", &[2]), E_INVALIDARG);
        assert_eq!(p.on(Iface::Event, "SetNotifyWindow", &[0x9999, 0x8000, 0]), E_INVALIDARG);
        assert_eq!(p.on(Iface::Event, "SetNotifyWindow", &[0, 0, 0]), S_OK);
        for method in ["CancelDefaultHandling", "RestoreDefaultHandling"] {
            assert_eq!(p.on(Iface::Event, method, &[u64::from(EC_COMPLETE)]), S_OK);
            assert_eq!(p.on(Iface::Event, method, &[u64::from(EC_COMPLETE)]), S_OK);
        }
        assert_eq!(p.on(Iface::Event, "CancelDefaultHandling", &[0x8000]), E_INVALIDARG);
        p.on(Iface::Control, "Run", &[]);
        assert_eq!(p.on(Iface::Event, "WaitForCompletion", &[100, AT + 0x50]), E_ABORT);
    }
}

#[test]
fn a_program_that_wants_no_events_gets_none() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    p.on(Iface::Event, "SetNotifyWindow", &[WINDOW, 0x8000, 1]);
    p.on(Iface::Sink, "Notify", &[0x8000, 1, 2]);
    assert_eq!(p.on(Iface::Event, "SetNotifyFlags", &[1]), S_OK);
    p.on(Iface::Sink, "Notify", &[0x8000, 1, 2]);
    assert_eq!(p.world.posted.len(), 1, "the one before");
    assert!(p.world.events.values().all(|(set, _)| !set));
    assert_eq!(p.on(Iface::Event, "GetEvent", &[AT + 0x50, AT + 0x58, AT + 0x60, 0]), E_ABORT);
}

#[test]
fn a_lost_picture_is_sent_again_unless_the_graph_runs() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    let ren = p.world.add(Filter { has_seek: true, ..filter("ren", true) });
    p.on(Iface::Graph, "AddFilter", &[ren, 0]);
    p.world.take_log();
    p.on(Iface::Sink, "Notify", &[u64::from(EC_REPAINT), 0, 0]);
    assert!(p.world.take_log().is_empty(), "not while the renderer tells");
    p.world.run_threads();
    assert_eq!(p.world.take_log(), ["    ren seek SetPositions 0 0x9 0 0"]);
    p.on(Iface::Control, "Run", &[]);
    p.world.take_log();
    p.on(Iface::Sink, "Notify", &[u64::from(EC_REPAINT), 0, 0]);
    p.world.run_threads();
    assert!(p.world.take_log().is_empty());
}
