//! A window dragged, from the mouse's reports to the frames (#2272), on
//! the host: the kernel's own rules (`baremetal/src/desktop/moves.rs`: the
//! kernel crate itself only builds for bare metal).

#[path = "../baremetal/src/desktop/moves.rs"]
mod moves;

use moves::Waiting;

const SCREEN: (i32, i32) = (1920, 1080);

#[test]
fn the_reports_waiting_are_one_move_to_the_last_ones_place() {
    let mut waiting = Waiting::new();
    let pointer = (100, 100);
    // Eight relative reports of a 1000 Hz mouse, read in one step.
    for n in 1..=8 {
        let from = waiting.pointer(pointer);
        assert!(waiting.join((from.0 + n, from.1 - 1), SCREEN, true, true));
    }
    assert_eq!(waiting.take(), Some((136, 92)), "the sum of all eight");
    assert_eq!(waiting.take(), None, "carried out once");
    // Kept on the screen report by report: back from the edge at once.
    for (dx, expected) in [(-500, 0), (-500, 0), (30, 30)] {
        let from = waiting.pointer(pointer);
        assert!(waiting.join((from.0 + dx, from.1), SCREEN, true, true));
        assert_eq!(waiting.pointer(pointer).0, expected);
    }
    // The button let go: carried out now, from where the moves got to, in
    // their place.
    assert_eq!(waiting.pointer(pointer), (30, 100));
    assert!(!waiting.join((31, 100), SCREEN, true, false));
    assert_eq!(waiting.take(), None);
    // No window held (a pen's line): each move is carried out.
    assert!((0..100).all(|n| !waiting.join((n, n), SCREEN, false, true)));
    assert_eq!(waiting.take(), None);
}
