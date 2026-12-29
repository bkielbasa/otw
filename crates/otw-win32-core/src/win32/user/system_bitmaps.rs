//! The system's own bitmaps, which LoadBitmap gives for the instance NULL
//! and an OBM_ number (`scripts/windows-oracle/obm2717.c`, #2717).
//!
//! OBM_CHECKBOXES only: Delphi's and Inno Setup's lists of check boxes
//! take the size of a box from it, a quarter of its width and a third of
//! its height. With no bitmap a box was 0 wide and its row's text started
//! where the box should be.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const OBM_CHECKBOXES: u32 = 32759;
/// A box's side at 96 dots an inch.
const BOX: i32 = 13;
const DFC_BUTTON: u32 = 4;

/// The DrawFrameControl states of its cells: check boxes, radio buttons,
/// and a row Windows draws no control's states in. The second and the
/// fourth of that row are none that was tried; they are plain boxes here.
const CELLS: [[u32; 4]; 3] = [[0, 0x400, 0x200, 0x600], [4, 0x404, 0x204, 0x604], [0x504, 8, 0x508, 8]];

/// The picture `name` of the system's, if it is one OTW has.
pub(super) fn picture(name: &ResName) -> Option<Surface> {
    if !matches!(name, ResName::Id(OBM_CHECKBOXES)) {
        return None;
    }
    let mut picture = Surface::new(BOX * 4, BOX * 3, 32);
    for (row, states) in CELLS.iter().enumerate() {
        for (column, &state) in states.iter().enumerate() {
            let (x, y) = (column as i32 * BOX, row as i32 * BOX);
            for (rect, colour) in crate::win32::xp_user::frame_control_colours(Rect::new(x, y, x + BOX, y + BOX), DFC_BUTTON, state) {
                for y in rect.top..rect.bottom {
                    for x in rect.left..rect.right {
                        picture.put(x, y, colour);
                    }
                }
            }
        }
    }
    Some(picture)
}
