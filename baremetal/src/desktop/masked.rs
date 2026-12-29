//! What captures of the screen show black: the windows with a display
//! affinity (SetWindowDisplayAffinity), where no other window is over them
//! (#2754). What the shell draws over such a window is black with it.

use otw_vm::win32::gdi::duplicate::Masks;
use otw_vm::win32::gfx::Region;

use super::Shot;

/// The region of the screen the windows of `shots` (back to front) mask.
pub(super) fn region(shots: &[Shot]) -> Region {
    let mut masks = Masks::default();
    if shots.iter().all(|s| s.shot.masked().is_none()) {
        return masks.region();
    }
    for s in shots {
        let part = s.shot.masked().map(|part| match s.stretch {
            // (Stretched: all of it, not to the line of its frame.)
            Some(_) => s.place.iter().fold(part.offset(s.x, s.y), |all, r| all.union(r)),
            None => part.offset(s.x, s.y),
        });
        masks.window(&s.place, part, !s.shot.shows_behind());
    }
    masks.region()
}
