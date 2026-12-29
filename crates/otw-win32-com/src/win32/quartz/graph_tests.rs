#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::{Filter, *};
use super::super::tests::Program;
use super::*;

/// A source and a renderer in the graph, connected.
fn connected(p: &mut Program) -> (u64, u64) {
    let src = p.world.add(filter("src", false));
    let ren = p.world.add(filter("ren", true));
    for filter in [src, ren] {
        assert_eq!(p.on(Iface::Graph, "AddFilter", &[filter, 0]), S_OK);
    }
    let pins = (p.world.face(0, Kinds::Pin), p.world.face(1, Kinds::Pin));
    assert_eq!(p.on(Iface::Graph, "ConnectDirect", &[pins.0, pins.1, 0]), S_OK);
    p.world.take_log();
    pins
}

#[test]
fn a_filter_comes_after_all_it_feeds() {
    // Source 0 feeds splitter 1, which feeds two decoders and their
    // renderers.
    let fed = [vec![1], vec![2, 3], vec![4], vec![5], vec![], vec![]];
    let order = downstream_first(&fed);
    for (from, to) in fed.iter().enumerate().flat_map(|(from, to)| to.iter().map(move |to| (from, to))) {
        let place = |filter| order.iter().position(|&f| f == filter);
        assert!(place(*to) < place(from), "{from} before {to}: {order:?}");
    }
    assert_eq!(downstream_first(&[vec![], vec![], vec![]]), [0, 1, 2], "as they were");
    assert_eq!(downstream_first(&[vec![1], vec![0]]).len(), 2, "a ring ends too");
}

#[test]
fn a_reconnect_waits_for_the_connection_it_was_asked_in() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        let (from, to) = connected(&mut p);
        let id = Mem::new(&ctx, &mut p.world).ours(p.graph).unwrap();
        // Asked of the input pin: the output pin connects.
        assert_eq!(p.on(Iface::Graph, "Reconnect", &[to]), S_OK);
        assert_eq!(p.world.take_log(), Vec::<String>::new(), "nothing yet");
        let mem = &mut Mem::new(&ctx, &mut p.world);
        mem.with_graph(id, |graph| graph.connecting = 1);
        assert!(reconnect_next(mem, id), "still being connected");
        mem.with_graph(id, |graph| graph.connecting = 0);
        p.world.run_threads();
        let lines = ["src.pin Disconnect", "ren.pin Disconnect", "src.pin Connect type=NULL", "ren.pin ReceiveConnection"];
        assert_eq!(p.world.take_log(), lines.map(|line| format!("    {line}")));
        assert_eq!((p.world.filters[0].peer, p.world.filters[1].peer), (to, from));
        // Not while the graph is paused.
        p.on(Iface::Control, "Pause", &[]);
        assert_eq!(p.on(Iface::Graph, "Reconnect", &[from]), VFW_E_NOT_STOPPED);
    }
}

#[test]
fn a_filter_that_leaves_takes_its_clock_along() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    let ren = p.world.add(Filter { has_clock: true, ..filter("ren", true) });
    let src = p.world.add(filter("src", false));
    for filter in [src, ren] {
        p.on(Iface::Graph, "AddFilter", &[filter, 0]);
    }
    let pins = [p.world.face(1, Kinds::Pin), p.world.face(0, Kinds::Pin), 0];
    p.on(Iface::Graph, "ConnectDirect", &pins);
    p.on(Iface::Control, "Pause", &[]);
    assert_eq!(p.world.filters[1].sync, p.world.face(0, Kinds::Clock));
    p.on(Iface::Control, "Stop", &[]);
    assert_eq!(p.on(Iface::Graph, "RemoveFilter", &[ren]), S_OK);
    assert_eq!(p.world.filters[1].sync, 0);
    assert_eq!(p.world.filters[0].refs, 1, "nothing of the graph holds it");
}

#[test]
fn a_filter_added_to_a_graph_with_a_clock_is_given_it() {
    let ctx = context(4);
    let mut p = Program::new(&ctx, 4);
    assert_eq!(p.on(Iface::Graph, "SetDefaultSyncSource", &[]), S_OK);
    let ren = p.world.add(filter("ren", true));
    p.on(Iface::Graph, "AddFilter", &[ren, 0]);
    assert_ne!(p.world.filters[0].sync, 0);
}

#[test]
fn an_empty_graph_answers_as_on_windows() {
    // Round graph, run 52491452954.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        assert_eq!(p.on(Iface::Graph, "AddFilter", &[0, 0]), E_POINTER);
        assert_eq!(p.on(Iface::Graph, "RemoveFilter", &[0]), E_POINTER);
        let name = p.world.text(AT + 0x100, "Nobody");
        assert_eq!(p.on(Iface::Graph, "FindFilterByName", &[name, AT + 0x50]), VFW_E_NOT_FOUND);
        assert_eq!(p.world.ptr_at(AT + 0x50), 0);
        assert_eq!(p.on(Iface::Graph, "Abort", &[]), S_OK);
        assert_eq!(p.on(Iface::Graph, "ShouldOperationContinue", &[]), S_OK);
        p.world.put_u32(AT + 0x50, 77);
        assert_eq!(p.on(Iface::Version, "QueryVersion", &[AT + 0x50]), S_OK);
        assert_eq!(p.world.u32(AT + 0x50), 0);
        assert_eq!(p.on(Iface::Graph, "EnumFilters", &[AT + 0x50]), S_OK);
        let list = p.world.ptr_at(AT + 0x50);
        assert_eq!(p.world.call(list, Iface::EnumFilters, "Next", &[1, AT + 0x58, AT + 0x60]), S_FALSE);
        assert_eq!(p.world.u32(AT + 0x60), 0);
    }
}

#[test]
fn a_filter_in_the_cache_is_out_of_the_graph_until_it_is_taken_back() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    let ren = p.world.add(filter("ren", true));
    p.on(Iface::Graph, "AddFilter", &[ren, 0]);
    assert_eq!(p.on(Iface::Config, "AddFilterToCache", &[ren]), S_OK);
    assert_eq!(p.world.filters[0].refs, 2, "the cache holds it");
    p.on(Iface::Config, "EnumCacheFilter", &[AT + 0x50]);
    let list = p.world.ptr_at(AT + 0x50);
    assert_eq!(p.world.call(list, Iface::EnumFilters, "Next", &[1, AT + 0x58, 0]), S_OK);
    assert_eq!(p.world.ptr_at(AT + 0x58), ren);
    p.world.filters[0].refs -= 1;
    p.world.call(list, Iface::EnumFilters, "Release", &[]);
    assert_eq!(p.on(Iface::Config, "RemoveFilterFromCache", &[ren]), S_OK);
    assert_eq!(p.on(Iface::Config, "RemoveFilterFromCache", &[ren]), S_FALSE);
    assert_eq!(p.world.filters[0].refs, 2, "the graph holds it");
}
