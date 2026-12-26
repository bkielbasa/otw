//! Where the standard controls of OTW's own file dialog are (#2359): the
//! Explorer-style dialog with the bar of places (and the old-style one
//! laid out the same), and the smaller one without it, as measured on
//! Windows Server 2025 at 96 DPI.
//!
//! The dialog with the bar of places (`filedlg2314.c`, kept in
//! `testdata/filedlg2316-windows.txt`): a client area of 555 x 385 (382
//! with the Read only box and no Help under it); with a third row (the
//! Read only box or Help shown) the list is 29 lower and File name and
//! the types 29 higher.
//!
//! The dialog without it (`filedlg2345.c` rounds b2, b7, p1 to p5 and
//! `filedlg2361.c` rounds h1 to h5, kept in
//! `testdata/filedlg2359-windows.txt`) is what OFN_EX_NOPLACESBAR asks
//! for - with no hook too, where it can be sized whatever
//! OFN_ENABLESIZING says - and what a program that gives the short
//! OPENFILENAME (lStructSize 76, 136 for a 64-bit program) with a hook
//! or a template gets (with no hook the short structure is the item
//! dialog still):
//!
//! * its client area is 420 wide; 267 high with Help, 265 with the Read
//!   only box alone, and with neither 239 for the short structure and
//!   267 for the whole one, whose list is then 28 higher (166) and whose
//!   File name, types, Open and Cancel are 28 lower;
//! * Look in's label is at 11,10 (41 x 13, not right-aligned), Look in
//!   at 54,5 (222 wide), the toolbar and its hidden Static at 279,5
//!   (132 x 26), the list at 6,33 (408 x 138), the labels at 8,182 and
//!   8,213 (72 x 13), File name at 81,180 and the types at 81,210 (233
//!   wide), Open at 333,179 and Cancel at 333,208 (not WS_GROUP), the
//!   Read only box at 81,241 (111 x 16) and Help at 333,236;
//! * File name is cmb13, a ComboBoxEx32, with the whole structure; with
//!   the short one it is edt1, an Edit of 233 x 20;
//! * there is no bar of places;
//! * sized, its controls follow as the other dialog's do, and it is
//!   never smaller than it came up.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

type Rect = (i32, i32, i32, i32);

/// The places of the standard controls in the dialog's client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Places {
    /// The client area's size.
    pub client: (i32, i32),
    pub look_label: Rect,
    /// SS_RIGHT for Look in's label, or 0.
    pub look_label_right: u32,
    /// (A combo box's height is its field's and its list's room.)
    pub look_in: Rect,
    /// The toolbar and its Static, where they are not the wide
    /// dialog's own.
    pub toolbar: Option<Rect>,
    /// Whether the dialog has the bar of places.
    pub bar_of_places: bool,
    pub list: Rect,
    pub file_label: Rect,
    /// File name's place; as a ComboBoxEx32 its height is its list's
    /// room too, as an Edit `edit_height`.
    pub file: Rect,
    pub edit_height: i32,
    pub type_label: Rect,
    pub types: Rect,
    pub read_only: Rect,
    pub open: Rect,
    pub cancel: Rect,
    pub help: Rect,
    /// WS_GROUP for Open, Cancel and Help, or 0.
    pub button_group: u32,
}

const SS_RIGHT: u32 = 0x2;
const WS_GROUP: u32 = 0x0002_0000;

/// The dialog with the bar of places: `read_only` and `help` say which
/// of the third row's controls are shown.
pub(super) fn wide(read_only: bool, help: bool) -> Places {
    let up = if read_only || help { 29 } else { 0 };
    Places {
        client: (555, if read_only && !help { 382 } else { 385 }),
        look_label: (6, 11, 86, 13),
        look_label_right: SS_RIGHT,
        look_in: (99, 7, 261, 488),
        toolbar: None,
        bar_of_places: true,
        list: (99, 36, 450, 283 - up),
        file_label: (101, 333 - up, 87, 13),
        file: (195, 328 - up, 246, 241),
        edit_height: 22,
        type_label: (101, 359 - up, 87, 13),
        types: (195, 356 - up, 246, 160),
        read_only: (195, 353, 240, 13),
        open: (474, 328 - up, 75, 23),
        cancel: (474, 354 - up, 75, 23),
        help: (474, 354, 75, 23),
        button_group: WS_GROUP,
    }
}

/// The dialog without the bar of places; `short`: asked for with the
/// short OPENFILENAME.
pub(super) fn small(read_only: bool, help: bool, short: bool) -> Places {
    let third_row = read_only || help;
    let down = if short || third_row { 0 } else { 28 };
    let height = match (help, read_only, short) {
        (true, _, _) => 267,
        (false, true, _) => 265,
        (false, false, true) => 239,
        (false, false, false) => 267,
    };
    Places {
        client: (420, height),
        look_label: (11, 10, 41, 13),
        look_label_right: 0,
        look_in: (54, 5, 222, 488),
        toolbar: Some((279, 5, 132, 26)),
        bar_of_places: false,
        list: (6, 33, 408, 138 + down),
        file_label: (8, 182 + down, 72, 13),
        file: (81, 180 + down, 233, 241),
        edit_height: 20,
        type_label: (8, 213 + down, 72, 13),
        types: (81, 210 + down, 233, 160),
        read_only: (81, 241, 111, 16),
        open: (333, 179 + down, 75, 23),
        cancel: (333, 208 + down, 75, 23),
        help: (333, 236, 75, 23),
        button_group: 0,
    }
}

#[cfg(test)]
#[path = "filedlg_small_tests.rs"]
mod tests;
