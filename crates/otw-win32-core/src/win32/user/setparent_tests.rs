//! Tests of where SetParent puts a window in its new parent's Z order
//! (#1957).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};

/// What Windows printed (`scripts/windows-oracle/zorder1957.c`, run
/// 51632648176: Server 2025 and 2022, x86 and x64, the same output).
const WINDOWS: &str = include_str!("testdata/zorder1957-windows.txt");

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

fn windows_order(step: &str) -> String {
    let prefix = format!("order-{step}:");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix} in the Windows output")).trim().to_string()
}

/// #1957, as Windows: a new child goes to the bottom of its siblings;
/// SetParent puts the window at the top of its new parent's children,
/// whether that is its parent already or another, the window shown or
/// hidden, and takes it out of its old parent's; showing a child with
/// SWP_NOZORDER leaves it where it is. Total Commander makes each control
/// a child of its main window and SetParent's it to that window again:
/// its file lists, made after the panels under them, show above them (in
/// OTW they stayed under the panels, clipped away, and drew no row). In
/// a 32-bit and a 64-bit program.
#[test]
fn set_parent_puts_the_window_at_the_top_of_its_new_parents_z_order() {
    for x64 in [false, true] {
        let (ctx, top) = process_with_window("OTW_Z1957", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 0, "");
        ctx.shared.borrow_mut().x64 = x64;
        let pid = ctx.shared.borrow().pid;
        let mut named: Vec<u32> = Vec::new();
        let make = |ctx: &ApiContext, parent: u32, style: u32| {
            let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
            let params = CreateParams { class: "OTW_Z1957".into(), style: WS_CHILD | WS_CLIPSIBLINGS | style, parent, width: 50, height: 50, ..CreateParams::default() };
            create_window(ctx, &mut memory, params)
        };
        let other = {
            let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
            create_window(&ctx, &mut memory, CreateParams { class: "OTW_Z1957".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, width: 300, height: 300, ..CreateParams::default() })
        };
        let order = |ctx: &ApiContext, named: &[u32], parent: u32| {
            let gui = &ctx.shared.borrow().gui;
            let letters: Vec<String> = children(gui, parent).iter().rev().map(|h| named.iter().position(|n| n == h).map_or('?', |i| (b'A' + i as u8) as char).to_string()).collect();
            letters.join(" ")
        };
        let check = |ctx: &ApiContext, named: &[u32], step: &str, parent: u32| {
            assert_eq!(order(ctx, named, parent), windows_order(step), "{step} (x64 {x64})");
        };
        named.push(make(&ctx, top, WS_VISIBLE));
        check(&ctx, &named, "created-a", top);
        named.push(make(&ctx, top, WS_VISIBLE));
        named.push(make(&ctx, top, WS_VISIBLE));
        check(&ctx, &named, "created-abc", top);
        let call = |name: &str, args: &[u32]| {
            let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
            dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap()
        };
        assert_eq!(call("SetParent", &[named[1], top]), top, "the old parent, as Windows' setparent-same-result=1");
        check(&ctx, &named, "setparent-b-same", top);
        call("SetParent", &[named[0], top]);
        check(&ctx, &named, "setparent-a-same", top);
        call("ShowWindow", &[named[2], 0]);
        call("SetParent", &[named[2], top]);
        check(&ctx, &named, "setparent-c-hidden-same", top);
        call("ShowWindow", &[named[2], 5]);
        named.push(make(&ctx, other, WS_VISIBLE));
        named.push(make(&ctx, other, WS_VISIBLE));
        check(&ctx, &named, "other-created-de", other);
        call("SetParent", &[named[4], top]);
        check(&ctx, &named, "setparent-e-moved", top);
        check(&ctx, &named, "setparent-e-moved-other", other);
        call("SetParent", &[named[3], top]);
        check(&ctx, &named, "setparent-d-moved", top);
        named.push(make(&ctx, top, 0));
        check(&ctx, &named, "created-f-hidden", top);
        call("SetWindowPos", &[named[5], 0, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0040]);
        check(&ctx, &named, "shown-f-nozorder", top);
        // Total Commander's: a panel, a list over it, then SetParent(list,
        // its own parent).
        named.push(make(&ctx, top, WS_VISIBLE));
        named.push(make(&ctx, top, WS_VISIBLE));
        check(&ctx, &named, "created-panel-list", top);
        call("SetParent", &[named[7], top]);
        check(&ctx, &named, "setparent-list-same", top);
        end_process(&ctx);
    }
}
