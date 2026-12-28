//! A dialog and an edit control in MS Shell Dlg (DEFAULT_GUI_FONT's name)
//! and Microsoft Sans Serif at 8, 10 and 12 points, the ems 8 points are at
//! 100, 125 and 150 % (#1261): `testdata/controls1261-windows.txt`, what
//! scripts/windows-oracle/width1377.c round 1261 `controls` printed on
//! Windows Server 2025 (run 52391317710): the em a DS_SETFONT template's
//! points are and what MapDialogRect makes of 400 x 800 units; an edit
//! control's margins after WM_SETFONT and after EC_USEFONTINFO.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dialog::{font_base_units, map_dialog_units};
use super::edit_layout::{font_margins, EditFont};
use super::tests::font_handle;
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("testdata/controls1261-windows.txt");

#[test]
fn dialogs_and_edits_in_ms_shell_dlg_measure_as_on_windows() {
    let ctx = ApiContext::default();
    let (mut units, mut edits) = (0, 0);
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        let (kind, rest) = line.split_once(" \"").unwrap();
        let (face, rest) = rest.split_once('"').unwrap();
        let v: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|n| n.parse().ok()).collect();
        if kind == "units" {
            let em = v[1];
            let font = font_handle(&ctx, face, em);
            let base = font_base_units(&ctx.shared.borrow(), font);
            assert_eq!(map_dialog_units(400, 800, base), (v[2], v[3]), "{line}");
            units += 1;
        } else {
            let font = font_handle(&ctx, face, v[0]);
            let font = EditFont::of(&ctx.shared.borrow(), font);
            // (None: a raster font leaves the margins as they were, 0.)
            assert_eq!(font.truetype, face != "MS Sans Serif", "{line}");
            assert_eq!(font_margins(&font, Some(200), (0, 0)).unwrap_or((0, 0)), (v[1], v[2]), "{line}");
            assert_eq!((v[1], v[2]), (v[3], v[4]), "{line}");
            edits += 1;
        }
    }
    assert_eq!((units, edits), (9, 9));
}
