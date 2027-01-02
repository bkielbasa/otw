//! The style's parts as Windows measures them ([`super::metrics`], from
//! Windows Server 2022's Aero style, #488): which parts a class has, their
//! sizes, margins and fonts. Programs lay out by these (a check box's
//! size, a task dialog's margins, a heading's font), so OTW answers what
//! Windows answers; what the parts look like stays OTW's ([`super::look`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The rows of a class: a sub-application class's (`Explorer::TREEVIEW`,
/// [`super::subapps`]) or a base class's ([`super::metrics`]).
fn table(class: &str) -> &'static [Row] {
    if class.contains("::") { super::subapps::ROWS } else { super::metrics::ROWS }
}

/// What GetThemePartSize(TS_DRAW) gives: the rectangle's size (a part
/// that stretches), the part's own size, or E_INVALIDARG (a part with no
/// background of its own: text styles, panes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draw {
    Rect,
    True,
    Fails,
}

/// The role of a part's text colour in Windows' style: none, the text's
/// (black), a dimmed one (grey: secondary or disabled), the accent's
/// (blue: headings, links), or light on a dark face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    None,
    Text,
    Dim,
    Accent,
    OnDark,
}

/// The role of a part's fill colour: none, a field's (white), a face's,
/// or a dark one (a dark-mode sub-application's part, #1047).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    None,
    Field,
    Face,
    Dark,
}

/// One part (`state` 0) or one state of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub class: &'static str,
    pub part: u8,
    pub state: u8,
    /// IsThemePartDefined.
    pub defined: bool,
    /// GetThemePartSize: TS_MIN, TS_TRUE.
    pub min: (i16, i16),
    pub size: (i16, i16),
    pub draw: Draw,
    /// GetThemeMargins: TMT_SIZINGMARGINS, TMT_CONTENTMARGINS (left,
    /// right, top, bottom), if the part has them.
    pub sizing: Option<[i16; 4]>,
    pub content: Option<[i16; 4]>,
    /// GetThemeFont(TMT_FONT): Segoe UI's height, weight, italic.
    pub font: Option<(i16, i16, bool)>,
    pub ink: Ink,
    pub fill: Fill,
    /// GetThemeColor(TMT_BORDERCOLOR): the part has a border colour.
    pub border: bool,
    /// A dark-mode sub-application's part Windows draws dark.
    pub dark: bool,
    /// TMT_BORDERSIZE where TMT_BGTYPE is BT_BORDERFILL and
    /// TMT_CONTENTMARGINS is absent (GetThemeBackgroundContentRect, #3112).
    pub border_inset: i8,
}

#[allow(clippy::too_many_arguments)]
pub const fn r(
    class: &'static str,
    part: u8,
    state: u8,
    defined: bool,
    min: (i16, i16),
    size: (i16, i16),
    draw: Draw,
    sizing: Option<[i16; 4]>,
    content: Option<[i16; 4]>,
    font: Option<(i16, i16, bool)>,
    ink: Ink,
    fill: Fill,
    border: bool,
    dark: bool,
    border_inset: i8,
) -> Row {
    Row { class, part, state, defined, min, size, draw, sizing, content, font, ink, fill, border, dark, border_inset }
}

/// The face of every font Windows' style gives.
pub const FONT_FACE: &str = "Segoe UI";

/// The last state measured: higher ones answer as it.
pub const LAST_STATE: i32 = 20;

/// What Windows answers for `part` of `class` in `state`: the state's own
/// row, else the part's, else (a part the class has not) the class's own
/// (part 0). `None` for a class Windows' style has not.
pub fn find(class: &str, part: i32, state: i32) -> Option<&'static Row> {
    let rows = || table(class).iter().filter(move |row| row.class == class);
    let state = state.clamp(0, LAST_STATE);
    let of_part = |part: i32| {
        let mut rows = rows().filter(move |row| i32::from(row.part) == part);
        let first = rows.next()?;
        Some(if state >= 2 { rows.find(|row| i32::from(row.state) == state).unwrap_or(first) } else { first })
    };
    of_part(part).or_else(|| of_part(0))
}

/// IsThemePartDefined: whether Windows' style has the part.
pub fn defined(class: &str, part: i32) -> bool {
    table(class).iter().any(|row| row.class == class && i32::from(row.part) == part && row.state == 0 && row.defined)
}

/// GetThemePartSize: TS_MIN (0), TS_TRUE (1), TS_DRAW (2) in `rect`'s
/// size (width, height), or the HRESULT it fails with.
pub fn size(class: &str, part: i32, state: i32, kind: u32, rect: Option<(i32, i32)>) -> Result<(i32, i32), u32> {
    const E_INVALIDARG: u32 = 0x8007_0057;
    let row = find(class, part, state).ok_or(E_INVALIDARG)?;
    let wide = |(w, h): (i16, i16)| (i32::from(w), i32::from(h));
    match (kind, row.draw) {
        (0, _) => Ok(wide(row.min)),
        (1, _) | (2, Draw::True) => Ok(wide(row.size)),
        (2, Draw::Rect) => Ok(rect.unwrap_or(wide(row.size))),
        _ => Err(E_INVALIDARG),
    }
}
