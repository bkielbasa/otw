//! What a caption dragged costs a program (#2272), counted: the desktop's
//! reports as they come to its move loop, how many steps the loop makes of
//! them, and what the desktop must copy again for each.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::capture_tests::{context, PROC, TOP};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::virtualized::push_routed;

/// A program whose window is dragged: each time its loop waits, the next
/// batch of reports has come from the desktop.
struct Dragged<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    batches: std::collections::VecDeque<Vec<RawInput>>,
    waits: usize,
    /// At each WM_MOVING: whether the desktop is told the loop has the
    /// mouse, and the count of changes to the window's pixels.
    steps: Vec<(bool, u64)>,
}

impl GuestMemory for Dragged<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, block: bool) {
        assert!(block);
        self.waits += 1;
        let batch = self.batches.pop_front().expect("waited for input that will not come");
        for event in batch {
            push_routed(&mut self.ctx.shared.borrow_mut().gui, event);
        }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        if args[1] == WM_MOVING {
            let shared = self.ctx.shared.borrow();
            self.steps.push((shared.gui.shown.share().moves_window(), shared.gui.drawn()));
        }
        Some(def_window_proc(self.ctx, self, args[0], args[1], args[2], args[3]))
    }
}

fn place(ctx: &ApiContext) -> (i32, i32) {
    ctx.shared.borrow().gui.window(TOP).map(|w| (w.x, w.y)).unwrap()
}

#[test]
fn a_dragged_window_takes_one_step_for_the_reports_that_came_together() {
    let ctx = context(0x00CF_0000);
    // (Placed once: its surface is made.)
    let mut placing = Dragged { ctx: &ctx, memory: Sparse::new(4), batches: Default::default(), waits: 0, steps: Vec::new() };
    set_window_pos(&ctx, &mut placing, TOP, 0, 110, 110, 400, 300, 0x4 | 0x10);
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    let begun = place(&ctx);
    // 60 reports from the press at 300,110, two to the right and one down
    // each, three at a time; then the release where the last one was.
    let at = |n: i32| (300 + 2 * n, 110 + n);
    let mut batches: std::collections::VecDeque<Vec<RawInput>> = (0..20)
        .map(|batch| {
            (1..=3)
                .map(|n| {
                    let (x, y) = at(batch * 3 + n);
                    RawInput::Move { x, y }
                })
                .collect()
        })
        .collect();
    let (x, y) = at(60);
    batches.push_back(vec![RawInput::Button { x, y, button: 0, down: false }]);
    let shown = ctx.shared.borrow().gui.shown.share();
    assert!(!shown.moves_window());
    let mut program = Dragged { ctx: &ctx, memory: Sparse::new(4), batches, waits: 0, steps: Vec::new() };
    move_size_loop(&ctx, &mut program, TOP, HTCAPTION, 300, 110);
    // One wait and one step for each batch: 60 reports, 20 steps, and the
    // wait the release ends.
    assert_eq!((program.steps.len(), program.waits), (20, 21));
    // The last report's place, none lost.
    assert_eq!(place(&ctx), (begun.0 + 120, begun.1 + 60));
    // All the while the desktop gives the loop the mouse, and not after.
    assert!(program.steps.iter().all(|&(moves, _)| moves), "{:?}", program.steps);
    assert!(!shown.moves_window());
    // No step changed the window's pixels: the desktop copies none again.
    let (_, before) = program.steps[0];
    assert!(program.steps.iter().all(|&(_, drawn)| drawn == before), "{:?}", program.steps);
}

#[test]
fn a_window_moved_is_drawn_again_from_the_copy_and_one_sized_is_copied() {
    let ctx = context(0x00CF_0000);
    let mut program = Dragged { ctx: &ctx, memory: Sparse::new(4), batches: Default::default(), waits: 0, steps: Vec::new() };
    let shown = ctx.shared.borrow().gui.shown.share();
    // (Placed once: its surface is made.)
    set_window_pos(&ctx, &mut program, TOP, 0, 110, 110, 400, 300, 0x4 | 0x10);
    let mut placed = |x: i32, cx: i32, flags: u32| {
        shown.take_changed();
        let before = ctx.shared.borrow().gui.drawn();
        set_window_pos(&ctx, &mut program, TOP, 0, x, 110, cx, 300, 0x4 | 0x10 | flags);
        (shown.take_changed(), ctx.shared.borrow().gui.drawn() != before)
    };
    // (Told the desktop, the pixels' count went on.)
    assert_eq!(placed(120, 400, 0), (true, false), "moved");
    assert_eq!(placed(130, 420, 0), (true, true), "sized");
    assert_eq!(placed(140, 420, 0x20), (true, true), "its frame changed");
}

#[test]
fn a_routed_move_takes_the_place_of_the_one_still_waiting() {
    let mut gui = GuiState::default();
    let release = RawInput::Button { x: 9, y: 9, button: 0, down: false };
    for n in 0..100 {
        push_routed(&mut gui, RawInput::Move { x: n, y: 1 });
    }
    push_routed(&mut gui, release);
    push_routed(&mut gui, RawInput::Move { x: 5, y: 5 });
    push_routed(&mut gui, RawInput::Move { x: 6, y: 6 });
    let queued: Vec<RawInput> = gui.input.iter().copied().collect();
    assert_eq!(queued, [RawInput::Move { x: 99, y: 1 }, release, RawInput::Move { x: 6, y: 6 }]);
}
