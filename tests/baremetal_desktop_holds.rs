//! Which program gets the mouse while a button is held (#2510), on the
//! host: the kernel's own rule (`baremetal/src/desktop/holds.rs`; the
//! kernel crate itself only builds for bare metal), against what Windows
//! Server 2022 and 2025 did (scripts/windows-oracle/capture2510.c, runs
//! 52350542925 and 52351052093; each test names its section).

#[path = "../baremetal/src/desktop/holds.rs"]
mod holds;

use holds::Press;

const LEFT: u8 = 1;
const RIGHT: u8 = 2;

/// Programs A and B with a window each, the pointer over one, the other or
/// neither, as the desktop routes to them.
#[derive(Default)]
struct Mouse {
    press: Press,
    held: u8,
    /// The programs whose window is gone, and the one in a move loop.
    gone: Vec<u64>,
    mover: Option<u64>,
}

const A: u64 = 1;
const B: u64 = 2;
const NEITHER: Option<u64> = None;

/// A program's window (its handle).
fn window(program: u64) -> u32 {
    0x100 * program as u32
}

impl Mouse {
    /// Who gets an event with the pointer over `under`.
    fn target(&self, under: Option<u64>) -> Option<u64> {
        self.press
            .holder(self.held, self.mover, |program, hwnd| {
                assert_eq!(hwnd, window(program), "the window pressed is asked about");
                !self.gone.contains(&program)
            })
            .or(under)
    }

    fn moves(&self, under: Option<u64>) -> Option<u64> {
        self.target(under)
    }

    fn down(&mut self, button: u8, under: Option<u64>) -> Option<u64> {
        let target = self.target(under);
        if let Some(program) = target {
            self.press.begin(self.held, program, window(program));
        }
        self.held |= button;
        self.press.buttons(self.held);
        target
    }

    fn up(&mut self, button: u8, under: Option<u64>) -> Option<u64> {
        let target = self.target(under);
        self.held &= !button;
        self.press.buttons(self.held);
        target
    }
}

/// "A captures on the press": the drag of a scroll bar, a selection, a
/// splitter over another program's window and over none, and its release.
#[test]
fn a_drag_over_another_programs_window_stays_the_pressed_programs() {
    let mut mouse = Mouse::default();
    assert_eq!(mouse.down(LEFT, Some(A)), Some(A));
    for under in [Some(A), Some(B), NEITHER, Some(B)] {
        assert_eq!(mouse.moves(under), Some(A), "over {under:?}");
    }
    assert_eq!(mouse.up(LEFT, Some(B)), Some(A), "the release over B");
    assert_eq!(mouse.moves(Some(B)), Some(B), "no button down: whoever has a capture");
    assert_eq!(mouse.moves(NEITHER), None);
}

/// "A has the capture and no button is down, then a press on B": the next
/// press is the window's under the pointer, and the drag B's, whether A
/// still has a capture or not (also one that hangs with it).
#[test]
fn the_next_press_is_the_other_programs() {
    let mut mouse = Mouse::default();
    mouse.down(LEFT, Some(A));
    mouse.up(LEFT, Some(B));
    assert_eq!(mouse.down(LEFT, Some(B)), Some(B));
    assert_eq!(mouse.moves(Some(A)), Some(B));
    assert_eq!(mouse.up(LEFT, Some(A)), Some(B));
    assert_eq!(mouse.moves(Some(A)), Some(A));
}

/// "two buttons, the first one up first" and "no capture: the left button
/// pressed on A, the right one on B": A's until the last one is up.
#[test]
fn a_second_button_is_the_first_ones_until_both_are_up() {
    let mut mouse = Mouse::default();
    mouse.down(LEFT, Some(A));
    assert_eq!(mouse.down(RIGHT, Some(B)), Some(A));
    assert_eq!(mouse.up(LEFT, Some(B)), Some(A));
    assert_eq!(mouse.moves(Some(B)), Some(A));
    assert_eq!(mouse.up(RIGHT, Some(B)), Some(A));
    assert_eq!(mouse.moves(Some(B)), Some(B));
}

/// "A's window destroyed" and "A's process ends, the pointer over B": B
/// gets the moves and the release, and A does not get the mouse again
/// though a new window or program has the old one's handle.
#[test]
fn a_window_or_program_gone_gives_the_mouse_back() {
    let mut mouse = Mouse::default();
    mouse.down(LEFT, Some(A));
    assert_eq!(mouse.moves(Some(B)), Some(A));
    mouse.gone.push(A);
    assert_eq!(mouse.moves(Some(B)), Some(B));
    mouse.gone.clear();
    assert_eq!(mouse.moves(Some(B)), Some(B));
    assert_eq!(mouse.up(LEFT, Some(B)), Some(B));
    assert_eq!(mouse.down(LEFT, Some(A)), Some(A), "and is pressed as ever");
    assert_eq!(mouse.moves(Some(B)), Some(A));
}

/// A press that went to the shell (nobody here): a program pressed with
/// another button meanwhile does not take the shell's drag.
#[test]
fn a_press_on_the_shell_is_not_a_programs() {
    let mut mouse = Mouse::default();
    assert_eq!(mouse.down(LEFT, NEITHER), None);
    assert_eq!(mouse.down(RIGHT, Some(A)), Some(A));
    assert_eq!(mouse.moves(NEITHER), None);
    assert_eq!(mouse.up(LEFT, NEITHER), None);
}

/// A window's move loop has the mouse (#2272), by the same rule: also when
/// the press was another program's, or its window is gone (a tab torn off
/// its window), and only while a button is down.
#[test]
fn a_move_loop_has_the_mouse_while_a_button_is_held() {
    let mut mouse = Mouse::default();
    mouse.down(LEFT, Some(B));
    mouse.mover = Some(A);
    assert_eq!(mouse.moves(Some(B)), Some(A));
    mouse.gone.push(B);
    assert_eq!(mouse.up(LEFT, Some(B)), Some(A));
    // (The loop has not heard of the release yet.)
    assert_eq!(mouse.moves(Some(B)), Some(B));
    assert_eq!(mouse.down(LEFT, Some(B)), Some(B));
}
