#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::super::tests::Program;
use super::*;

/// A source and a renderer with a clock, connected.
fn stream(p: &mut Program) {
    let src = p.world.add(filter("src", false));
    let ren = p.world.add(Filter { has_seek: true, has_clock: true, ..filter("ren", true) });
    for filter in [src, ren] {
        p.on(Iface::Graph, "AddFilter", &[filter, 0]);
    }
    let pins = [p.world.face(0, Kinds::Pin), p.world.face(1, Kinds::Pin), 0];
    assert_eq!(p.on(Iface::Graph, "ConnectDirect", &pins), S_OK);
    p.world.take_log();
}

#[test]
fn a_run_goes_on_from_the_stream_time_of_the_pause() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        stream(&mut p);
        p.on(Iface::Control, "Run", &[]);
        // (Every filter is given one time, 10 ms from now.)
        let start = p.world.now + LEAD;
        assert_eq!((p.world.filters[0].ran, p.world.filters[1].ran), (start, start));
        // 3 s played, then 5 s paused.
        p.world.now += LEAD + 30_000_000;
        p.on(Iface::Control, "Pause", &[]);
        p.world.now += 50_000_000;
        p.on(Iface::Control, "Run", &[]);
        assert_eq!(p.world.filters[0].ran, p.world.now + LEAD - 30_000_000);
        // From stopped the stream time starts again.
        p.on(Iface::Control, "Stop", &[]);
        p.on(Iface::Control, "Run", &[]);
        assert_eq!(p.world.filters[0].ran, p.world.now + LEAD);
    }
}

#[test]
fn a_seek_while_a_filter_is_not_ready_runs_the_graph_when_it_is() {
    // A renderer that has no picture yet after a seek: the graph's thread
    // runs it, not the seek.
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    stream(&mut p);
    p.on(Iface::Control, "Run", &[]);
    p.world.filters[1].state_answer = VFW_S_STATE_INTERMEDIATE;
    p.world.filters[1].pause_answer = S_FALSE;
    p.world.take_log();
    p.world.put_u64(AT + 0x50, 20_000_000);
    assert_eq!(p.on(Iface::Seeking, "SetPositions", &[AT + 0x50, 1, 0, 0]), S_OK);
    let log = p.world.take_log();
    assert!(!log.iter().any(|line| line.ends_with("Run")), "{log:#?}");
    p.on(Iface::Seeking, "GetCurrentPosition", &[AT + 0x50]);
    assert_eq!(p.world.u64(AT + 0x50), 20_000_000, "it stands there until then");
    p.world.filters[1].state_answer = S_OK;
    p.world.run_threads();
    assert_eq!(p.world.take_log(), ["    ren Run", "    src Run"]);
    assert_eq!(p.world.filters[1].ran, p.world.now + LEAD);
}

#[test]
fn a_pause_takes_back_a_run_that_has_not_begun() {
    let ctx = context(4);
    let mut p = Program::new(&ctx, 4);
    stream(&mut p);
    p.world.filters[1].state_answer = VFW_S_STATE_INTERMEDIATE;
    p.world.filters[1].pause_answer = S_FALSE;
    assert_eq!(p.on(Iface::Control, "Run", &[]), S_FALSE);
    assert_eq!(p.on(Iface::Control, "Pause", &[]), S_FALSE);
    p.world.filters[1].state_answer = S_OK;
    p.world.run_threads();
    let log = p.world.take_log();
    assert!(!log.iter().any(|line| line.ends_with("Run")), "{log:#?}");
    assert_eq!(p.on(Iface::Control, "GetState", &[0, AT + 0x50]), S_OK);
    assert_eq!(p.world.u32(AT + 0x50), PAUSED);
}

#[test]
fn a_clock_the_program_chose_is_kept() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    stream(&mut p);
    // None: the graph runs as fast as it can.
    assert_eq!(p.on(Iface::MediaFilter, "SetSyncSource", &[0]), S_OK);
    p.on(Iface::Control, "Pause", &[]);
    assert_eq!((p.world.filters[0].sync, p.world.filters[1].sync), (0, 0));
    p.world.put_u64(AT + 0x50, 77);
    assert_eq!(p.on(Iface::MediaFilter, "GetSyncSource", &[AT + 0x50]), S_OK);
    assert_eq!(p.world.ptr_at(AT + 0x50), 0);
}

#[test]
fn a_filter_that_fails_to_pause_leaves_the_graph_stopped() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    stream(&mut p);
    p.world.filters[1].pause_answer = E_FAIL;
    assert_eq!(p.on(Iface::Control, "Run", &[]), E_FAIL);
    assert_eq!((p.world.filters[0].state, p.world.filters[1].state), (0, 0));
    p.on(Iface::Control, "GetState", &[0, AT + 0x50]);
    assert_eq!(p.world.u32(AT + 0x50), STOPPED);
}
