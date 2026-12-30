//! The Z order of an owner and its owned windows (#2984), against what
//! Windows answered for the same calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::process_with_window;

const WINDOWS: &str = include_str!("testdata/ownerz2984-windows.txt");

const NAMES: [&str; 6] = ["O", "D", "E", "G", "X", "Y"];
const KEEP: u32 = 0x0001 | 0x0002 | 0x0010;
const NOOWNERZORDER: u32 = 0x0200;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const TOP: u32 = 0;
const BOTTOM: u32 = 1;

struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    windows: Vec<u32>,
}

impl Probe {
    /// The probe's windows as it makes them: O, D, E, G, X, Y, each on
    /// top of those before; D and E owned by O, G by D.
    fn fresh() -> Self {
        let (ctx, o) = process_with_window("OTW_Owners", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let mut windows = vec![o];
        for _ in 1..NAMES.len() {
            let params = CreateParams { class: "OTW_Owners".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, width: 300, height: 200, ..CreateParams::default() };
            windows.push(create_window(&ctx, &mut memory, params));
        }
        let mut probe = Probe { ctx, memory, windows };
        for (owned, owner) in [("D", "O"), ("E", "O"), ("G", "D")] {
            let (owned, owner) = (probe.window(owned), probe.window(owner));
            probe.ctx.shared.borrow_mut().gui.window_mut(owned).unwrap().owner = owner;
        }
        probe
    }

    fn window(&self, name: &str) -> u32 {
        self.windows[NAMES.iter().position(|n| *n == name).unwrap()]
    }

    fn call(&mut self, name: &str, args: &[u32]) {
        dispatch(&self.ctx, &mut self.memory, &ImportName::ByName(name.into()), args, 0).unwrap();
    }

    fn pos(&mut self, name: &str, after: u32, more: u32) {
        let hwnd = self.window(name);
        self.call("SetWindowPos", &[hwnd, after, 0, 0, 0, 0, KEEP | more]);
    }

    fn under(&mut self, name: &str, other: &str) {
        let after = self.window(other);
        self.pos(name, after, 0);
    }

    fn order(&self) -> String {
        let shared = self.ctx.shared.borrow();
        let names = shared.gui.windows.iter().rev().filter_map(|w| self.windows.iter().position(|&h| h == w.hwnd));
        names.map(|i| format!(" {}", NAMES[i])).collect()
    }
}

/// The calls of one of the probe's cases.
fn run(probe: &mut Probe, case: &str) {
    let w = |probe: &Probe, name| probe.window(name);
    match case {
        "setup" => {}
        "owner-top" => probe.pos("O", TOP, 0),
        "owner-top-noownerz" => probe.pos("O", TOP, NOOWNERZORDER),
        "owner-bottom" => probe.pos("O", BOTTOM, 0),
        "owned-top" => probe.pos("D", TOP, 0),
        "owned-top-noownerz" => probe.pos("D", TOP, NOOWNERZORDER),
        "owned-bottom" => probe.pos("D", BOTTOM, 0),
        "owned-bottom-noownerz" => probe.pos("D", BOTTOM, NOOWNERZORDER),
        "grandchild-top" => probe.pos("G", TOP, 0),
        "owner-top-first" => probe.pos("O", TOP, 0),
        "owner-under-x" => {
            probe.pos("O", TOP, 0);
            probe.under("O", "X");
        }
        "owned-under-y-from-below" => probe.under("D", "Y"),
        "owned-under-x-from-top" => {
            let o = w(probe, "O");
            probe.call("BringWindowToTop", &[o]);
            probe.under("D", "X");
        }
        "owned-under-its-owner" => probe.under("D", "O"),
        "owned-under-sibling" => probe.under("D", "E"),
        "owner-under-its-owned" => probe.under("O", "D"),
        "activate-owned" => {
            let d = w(probe, "D");
            probe.call("SetActiveWindow", &[d]);
        }
        "activate-owner" => {
            let o = w(probe, "O");
            probe.call("SetActiveWindow", &[o]);
        }
        "bring-owner" => {
            let o = w(probe, "O");
            probe.call("BringWindowToTop", &[o]);
        }
        "bring-owned" => {
            let d = w(probe, "D");
            probe.call("BringWindowToTop", &[d]);
        }
        "set-owner-x-under-y" | "set-owner-then-top-y" => {
            let (x, y) = (w(probe, "X"), w(probe, "Y"));
            probe.call("SetWindowLongA", &[x, -8i32 as u32, y]);
            if case == "set-owner-then-top-y" {
                probe.pos("Y", TOP, 0);
            }
        }
        other => panic!("a case the test does not know: {other}"),
    }
}

#[test]
fn owner_and_owned_windows_move_as_on_windows() {
    let mut wrong = Vec::new();
    let mut cases = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (case, order) = line.split_once(" [").unwrap();
        let order = order.trim_end_matches(" ]");
        let mut probe = Probe::fresh();
        run(&mut probe, case);
        if probe.order() != order {
            wrong.push(format!("{case}: [{} ] not [{order} ]", probe.order()));
        }
        cases += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(cases, 22);
}

/// A ring of owners, which a program can make, ends.
#[test]
fn a_ring_of_owners_is_followed_once() {
    let mut probe = Probe::fresh();
    let (o, g) = (probe.window("O"), probe.window("G"));
    probe.ctx.shared.borrow_mut().gui.window_mut(o).unwrap().owner = g;
    probe.pos("D", TOP, 0);
    assert_eq!(probe.order().split_whitespace().count(), NAMES.len());
}
