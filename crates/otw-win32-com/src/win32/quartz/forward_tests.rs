#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::super::tests::Program;
use super::*;

#[test]
fn the_volume_is_the_sound_renderers() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        // Without one: refused, and nothing written (round graph).
        p.world.put_u32(AT + 0x50, 77);
        for method in ["put_Volume", "get_Volume", "put_Balance", "get_Balance"] {
            assert_eq!(p.on(Iface::Audio, method, &[AT + 0x50]), E_NOTIMPL, "{method}");
        }
        assert_eq!(p.world.u32(AT + 0x50), 77);
        let ren = p.world.add(Filter { has_audio: true, ..filter("ren", true) });
        p.on(Iface::Graph, "AddFilter", &[ren, 0]);
        assert_eq!(p.on(Iface::Audio, "put_Volume", &[u64::from(-600i32 as u32)]), S_OK);
        assert_eq!(p.on(Iface::Audio, "get_Volume", &[AT + 0x50]), S_OK);
        assert_eq!(p.world.u32(AT + 0x50) as i32, -600);
        assert_eq!(p.world.filters[0].refs, 2, "held by the graph and the test");
    }
}

#[test]
fn a_graph_without_a_picture_has_no_video_interface_behind_it() {
    let ctx = context(8);
    let mut p = Program::new(&ctx, 8);
    assert_eq!(p.on(Iface::Video, "GetVideoSize", &[AT + 0x50, AT + 0x58]), E_NOINTERFACE);
    assert_eq!(p.on(Iface::Window, "put_Owner", &[WINDOW]), E_NOINTERFACE);
    assert_eq!(p.on(Iface::Window, "SetWindowPosition", &[0, 0, 10, 10]), E_NOINTERFACE);
    assert_eq!(p.on(Iface::Window, "NotifyOwnerMessage", &[WINDOW, 0x200, 0, 0]), S_OK);
}
