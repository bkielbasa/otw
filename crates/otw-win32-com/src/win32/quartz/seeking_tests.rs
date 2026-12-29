#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::super::tests::Program;
use super::*;

const TIME_FORMAT_FRAME: &str = "7B785570-8C82-11CF-BC0C-00AA00AC74F6";

#[test]
fn a_graph_with_nothing_to_seek_answers_as_on_windows() {
    // Round graph, run 52491452954.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        let media = p.world.guid(AT + 0x80, TIME_FORMAT_MEDIA_TIME);
        let frame = p.world.guid(AT + 0x90, TIME_FORMAT_FRAME);
        for (method, hr, left) in [
            ("GetCapabilities", S_OK, 0),
            ("CheckCapabilities", E_FAIL, 0),
            ("GetDuration", E_NOTIMPL, 0),
            ("GetStopPosition", E_NOTIMPL, 0),
            ("GetPreroll", E_NOTIMPL, 0),
            ("GetCurrentPosition", S_OK, 0),
        ] {
            p.world.put_u64(AT + 0x50, 0x21);
            assert_eq!(p.on(Iface::Seeking, method, &[AT + 0x50]), hr, "{method}");
            assert_eq!(p.world.u32(AT + 0x50), left, "{method}");
        }
        for (method, format, hr) in [
            ("IsFormatSupported", media, E_NOTIMPL),
            ("IsUsingTimeFormat", media, S_OK),
            ("IsUsingTimeFormat", frame, S_FALSE),
            ("SetTimeFormat", media, S_OK),
            ("SetTimeFormat", frame, E_NOTIMPL),
        ] {
            assert_eq!(p.on(Iface::Seeking, method, &[format]), hr, "{method}");
        }
        p.world.put_u64(AT + 0x50, 77);
        assert_eq!(p.on(Iface::Seeking, "GetAvailable", &[AT + 0x50, AT + 0x58]), E_NOTIMPL);
        assert_eq!(p.world.u64(AT + 0x50), 77, "left as it was");
        p.on(Iface::Seeking, "GetRate", &[AT + 0x50]);
        assert_eq!(f64::from_bits(p.world.u64(AT + 0x50)), 1.0);
        assert_eq!(p.on(Iface::Position, "CanSeekForward", &[AT + 0x50]), S_OK);
        assert_eq!(p.world.u32(AT + 0x50), 0);
    }
}

#[test]
fn only_renderers_are_sought_and_asked() {
    // A splitter has IMediaSeeking too (round play: the source was not
    // asked).
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    let ren = p.world.add(Filter { has_seek: true, duration: 30, stop: 30, ..filter("ren", true) });
    let src = p.world.add(Filter { has_seek: true, duration: 90, ..filter("src", false) });
    for filter in [src, ren] {
        p.on(Iface::Graph, "AddFilter", &[filter, 0]);
    }
    assert_eq!(p.on(Iface::Seeking, "GetDuration", &[AT + 0x50]), S_OK);
    assert_eq!(p.world.u64(AT + 0x50), 30);
    let frame = p.world.guid(AT + 0x90, TIME_FORMAT_FRAME);
    assert_eq!(p.on(Iface::Seeking, "IsFormatSupported", &[frame]), S_FALSE);
}

#[test]
fn a_program_that_asks_for_the_time_back_gets_the_graphs() {
    let ctx = context(4);
    let mut p = Program::new(&ctx, 4);
    let ren = p.world.add(Filter { has_seek: true, ..filter("ren", true) });
    p.on(Iface::Graph, "AddFilter", &[ren, 0]);
    let mut seek = |to: u64, flags: u32| {
        p.world.put_u64(AT + 0x50, to);
        assert_eq!(p.on(Iface::Seeking, "SetPositions", &[AT + 0x50, u64::from(flags), 0, 0]), S_OK);
        let back = p.world.u64(AT + 0x50);
        p.on(Iface::Seeking, "GetCurrentPosition", &[AT + 0x50]);
        (back, p.world.u64(AT + 0x50))
    };
    assert_eq!(seek(20_000_000, ABSOLUTE), (20_000_000, 20_000_000));
    // 1 s on from there: the position, not the distance, comes back.
    assert_eq!(seek(10_000_000, RELATIVE | RETURN_TIME), (30_000_000, 30_000_000));
    assert_eq!(p.on(Iface::Seeking, "SetPositions", &[0, u64::from(ABSOLUTE), 0, 0]), E_POINTER);
}
