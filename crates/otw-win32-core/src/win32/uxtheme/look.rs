//! The built-in visual style's classes, parts and states, and what each
//! looks like: fill, border, corner radius, glyph and text colour, its
//! size and content margins. OTW's look on a program's light client area:
//! flat faces with one-pixel outlines and slightly rounded corners, the
//! accent ([`theme::accent()`]) for hover, focus and checked marks; scroll
//! bars and window parts as OTW draws its own (dark).
//!
//! Part and state numbers are vssym32.h's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Rgb;
use crate::win32::theme;

/// The theme classes (window classes and others) the style has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Button,
    Edit,
    ScrollBar,
    Tab,
    Progress,
    Toolbar,
    Rebar,
    Header,
    ListView,
    TreeView,
    ComboBox,
    Status,
    Spin,
    TrackBar,
    Window,
    Tooltip,
    ListBox,
    // The classes Windows' style has besides (#488): their parts measure
    // as Windows' (`parts`) and look as their roles say.
    Menu,
    TextStyle,
    TaskDialog,
    AeroWizard,
    Navigation,
    Link,
    ExplorerBar,
    Flyout,
    MonthCal,
    DatePicker,
    ControlPanel,
    Globals,
    DragDrop,
    StartPanel,
    TaskBand,
    EmptyMarkup,
    Taskbar,
    Static,
    SearchEditBox,
    BreadcrumbBar,
    ListViewPopup,
    ItemsView,
    PreviewPane,
    DwmWindow,
}

pub const CLASSES: [Class; 41] = [
    Class::Button,
    Class::Edit,
    Class::ScrollBar,
    Class::Tab,
    Class::Progress,
    Class::Toolbar,
    Class::Rebar,
    Class::Header,
    Class::ListView,
    Class::TreeView,
    Class::ComboBox,
    Class::Status,
    Class::Spin,
    Class::TrackBar,
    Class::Window,
    Class::Tooltip,
    Class::ListBox,
    Class::Menu,
    Class::TextStyle,
    Class::TaskDialog,
    Class::AeroWizard,
    Class::Navigation,
    Class::Link,
    Class::ExplorerBar,
    Class::Flyout,
    Class::MonthCal,
    Class::DatePicker,
    Class::ControlPanel,
    Class::Globals,
    Class::DragDrop,
    Class::StartPanel,
    Class::TaskBand,
    Class::EmptyMarkup,
    Class::Taskbar,
    Class::Static,
    Class::SearchEditBox,
    Class::BreadcrumbBar,
    Class::ListViewPopup,
    Class::ItemsView,
    Class::PreviewPane,
    Class::DwmWindow,
];

impl Class {
    /// The class named in an `OpenThemeData` list entry: a class name,
    /// any case, maybe after a sub-application (`Explorer::TreeView`).
    pub fn named(name: &str) -> Option<Class> {
        let name = name.trim();
        let name = name.rsplit("::").next().unwrap_or(name);
        let name = name.to_ascii_uppercase();
        CLASSES.iter().copied().find(|class| class.name() == name)
    }

    /// The class's name, as Windows' style (and OpenThemeData) has it.
    pub fn name(self) -> &'static str {
        super::metrics::CLASSES[self.index() as usize]
    }

    /// Whether the class is one OTW's style had before #488, whose parts
    /// have looks of their own; the others look as their roles say.
    pub fn own_look(self) -> bool {
        self.index() < 17
    }

    pub fn index(self) -> u32 {
        CLASSES.iter().position(|c| *c == self).unwrap_or(0) as u32
    }
}

// ── Colours (the light client area) ──────────────────────────────────────

/// A push button's face, and its face under the pointer and pressed.
pub const FACE: Rgb = 0xFBFBFC;
pub const FACE_HOT: Rgb = 0xEAF1FD;
pub const FACE_PRESSED: Rgb = 0xD5E2F8;
/// A disabled control's face: the button face colour.
pub const FACE_DISABLED: Rgb = 0xF0F0F0;
/// Outlines of buttons and fields; hovered fields; disabled outlines.
pub const LINE: Rgb = 0xADADB5;
pub const LINE_HOT: Rgb = 0x7E7E88;
pub const LINE_DISABLED: Rgb = 0xD0D0D5;
/// Fields: edit boxes, check boxes.
pub const FIELD: Rgb = 0xFFFFFF;
/// Ink on the light faces.
pub const INK: Rgb = 0x000000;
pub const INK_DISABLED: Rgb = 0x6D6D6D;
/// Small glyphs (chevrons, sort arrows) on light faces.
pub const GLYPH: Rgb = 0x5C5C64;
pub const GLYPH_DISABLED: Rgb = 0xA0A0A6;
/// Selected list and tree items: light accent tints, ink stays black.
pub const ITEM_HOT: Rgb = 0xE5EEFC;
pub const ITEM_SELECTED: Rgb = 0xCCDDF8;
pub const ITEM_HOT_SELECTED: Rgb = 0xBBD2F6;
pub const ITEM_SELECTED_INACTIVE: Rgb = 0xE3E3E8;
/// Tabs that are not selected; the track of progress and track bars.
pub const TAB: Rgb = 0xEDEDF0;
pub const TRACK: Rgb = 0xE3E3E8;
/// The accent pressed.
pub const ACCENT_PRESSED: Rgb = 0x2457AD;
/// A progress bar in error, paused.
pub const PROGRESS_ERROR: Rgb = 0xD13438;
pub const PROGRESS_PAUSED: Rgb = 0xC88A10;

/// The scroll bar's thumb under the pointer and dragged (on the light
/// track a program's bars have, #2252; [`dark`] turns them round).
pub const THUMB_HOT: Rgb = 0x74747C;
pub const THUMB_PRESSED: Rgb = 0x5A5A63;

// ── What a part looks like ───────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    None,
    /// A check mark, a dash (mixed), a dot (radio button).
    Check,
    Dash,
    Dot,
    /// A chevron: 0 up, 1 down, 2 left, 3 right.
    Chevron(u8),
    /// A small solid triangle (an up-down's arrow), the same directions.
    Triangle(u8),
    /// A box with a plus or a minus (tree glyphs: closed, opened).
    Plus,
    Minus,
    /// A two-pixel accent line along the top (the selected tab).
    TopLine,
    /// A one-pixel line across the middle: vertical (true) or horizontal.
    Separator(bool),
    /// Dots: a gripper (vertical column or horizontal row), a size grip.
    Gripper(bool),
    SizeGrip,
    /// The scroll bar thumb: a slim rounded bar inside, vertical or not.
    Thumb(bool),
    /// A caption button (theme::GLYPH_*).
    Caption(u8),
}

/// One part in one state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub fill: Option<Rgb>,
    pub border: Option<Rgb>,
    /// Corner radius (0: square).
    pub radius: i32,
    /// Which sides the border has: left, top, right, bottom.
    pub sides: [bool; 4],
    pub glyph: Glyph,
    pub glyph_color: Rgb,
    /// A circle instead of a box (radio buttons).
    pub round: bool,
    /// The fill lets the ground through ([`Look::overlay`]): it is the
    /// colour the part has on white.
    pub through: bool,
    pub text: Rgb,
}

impl Look {
    const fn new() -> Look {
        Look {
            fill: None,
            border: None,
            radius: 0,
            sides: [true; 4],
            glyph: Glyph::None,
            glyph_color: GLYPH,
            round: false,
            through: false,
            text: INK,
        }
    }

    /// The fill as what goes over the ground: the thinnest premultiplied
    /// colour, and its alpha, that makes `fill` of white. On a dark
    /// ground it hardly shows, as the menu bar's parts on Windows.
    pub fn overlay(fill: Rgb) -> (Rgb, u8) {
        let least = [16, 8, 0].map(|shift| fill >> shift & 0xFF).into_iter().min().unwrap_or(0);
        (fill - least * 0x01_0101, 255 - least as u8)
    }

    fn through(mut self) -> Look {
        self.through = true;
        self
    }

    fn fill(mut self, color: Rgb) -> Look {
        self.fill = Some(color);
        self
    }

    fn border(mut self, color: Rgb) -> Look {
        self.border = Some(color);
        self
    }

    fn radius(mut self, radius: i32) -> Look {
        self.radius = radius;
        self
    }

    fn sides(mut self, sides: [bool; 4]) -> Look {
        self.sides = sides;
        self
    }

    fn glyph(mut self, glyph: Glyph, color: Rgb) -> Look {
        self.glyph = glyph;
        self.glyph_color = color;
        self
    }

    fn text(mut self, color: Rgb) -> Look {
        self.text = color;
        self
    }

    fn round(mut self) -> Look {
        self.round = true;
        self
    }

    /// Whether the part leaves some of its rectangle undrawn (what is
    /// behind shows through): no fill, rounded corners, a circle.
    pub fn partly_transparent(&self) -> bool {
        self.fill.is_none() || self.radius > 0 || self.round || self.through
    }
}

/// Normal, hot, pressed, disabled: the four states most parts have
/// (1..=4), as an index 0..=3; anything else counts as normal.
fn basic(state: i32) -> usize {
    match state {
        2 => 1,
        3 => 2,
        4 => 3,
        _ => 0,
    }
}

/// A push-button-like face in state 0..=3 (normal, hot, pressed,
/// disabled).
fn button_face(index: usize) -> Look {
    let (fill, border, text) = [
        (FACE, LINE, INK),
        (FACE_HOT, theme::accent(), INK),
        (FACE_PRESSED, theme::accent_strong(), INK),
        (FACE_DISABLED, LINE_DISABLED, INK_DISABLED),
    ][index.min(3)];
    Look::new().fill(fill).border(border).radius(3).text(text)
}

/// A field (edit box, combo box border) in state normal, hot, focused,
/// disabled, read-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Normal,
    Hot,
    Focused,
    Disabled,
    ReadOnly,
}

pub fn field(state: Field) -> Look {
    let (fill, border, text) = match state {
        Field::Normal => (FIELD, LINE, INK),
        Field::Hot => (FIELD, LINE_HOT, INK),
        Field::Focused => (FIELD, theme::accent(), INK),
        Field::Disabled => (FACE_DISABLED, LINE_DISABLED, INK_DISABLED),
        Field::ReadOnly => (FACE_DISABLED, LINE, INK),
    };
    Look::new().fill(fill).border(border).text(text)
}

/// A check box or radio button's box: `checked` 0 no, 1 yes, 2 mixed;
/// `index` normal, hot, pressed, disabled.
fn check_box(checked: u8, index: usize, radio: bool) -> Look {
    let look = if checked == 0 {
        let (fill, border) = [
            (FIELD, LINE),
            (FIELD, theme::accent()),
            (FACE_PRESSED, theme::accent_strong()),
            (FACE_DISABLED, LINE_DISABLED),
        ][index.min(3)];
        Look::new().fill(fill).border(border)
    } else if radio {
        // A ring in the accent and a dot inside.
        let color = [theme::accent_strong(), theme::accent(), ACCENT_PRESSED, LINE_DISABLED][index.min(3)];
        let fill = if index == 2 { FACE_PRESSED } else if index == 3 { FACE_DISABLED } else { FIELD };
        Look::new().fill(fill).border(color).glyph(Glyph::Dot, color)
    } else {
        let color = [theme::accent_strong(), theme::accent(), ACCENT_PRESSED, LINE_DISABLED][index.min(3)];
        let mark = if checked == 2 { Glyph::Dash } else { Glyph::Check };
        Look::new().fill(color).border(color).glyph(mark, FIELD)
    };
    let look = look.text(if index == 3 { INK_DISABLED } else { INK });
    if radio {
        look.round()
    } else {
        look.radius(2)
    }
}

/// A list or tree item: normal, hot, selected, disabled, selected without
/// the focus, hot and selected.
fn item(state: i32) -> Look {
    match state {
        2 => Look::new().fill(ITEM_HOT),
        3 => Look::new().fill(ITEM_SELECTED).border(0x99BCEF),
        4 => Look::new().text(INK_DISABLED),
        5 => Look::new().fill(ITEM_SELECTED_INACTIVE),
        6 => Look::new().fill(ITEM_HOT_SELECTED).border(0x7FA9EB),
        _ => Look::new(),
    }
}

/// LVP_GROUPHEADER's background in each state, as Windows Server 2022
/// draws it (#1957, `scripts/windows-oracle/lvgroup1957.c`, run
/// 51646767007): nothing in the odd states up to 9 (open, closed and not
/// hot), a pale blue in the hot ones, deeper ones selected, a blue frame
/// round the selected-hot ones (12, 14), grey selected and not focused
/// (13). Total Commander draws its file panels' cursor as state 12.
fn group_header(state: i32) -> Look {
    let look = Look::new().text(theme::accent_strong());
    match state {
        2 | 4 | 6 | 8 | 10 => look.fill(0xE5F3FF),
        11 | 16 => look.fill(0xCDE8FF),
        12 | 14 => look.fill(0xCCE8FF).border(0x99D1FF),
        13 => look.fill(0xD9D9D9),
        15 => look.fill(0xCCE8FF),
        _ => look,
    }
}

/// A flat toolbar-like button: nothing until hovered, pressed or checked.
fn flat_button(state: i32) -> Look {
    match state {
        2 | 7 | 8 => Look::new().fill(FACE_HOT).border(0xA9C4F5).radius(2),
        3 => Look::new().fill(FACE_PRESSED).border(theme::accent_strong()).radius(2),
        4 => Look::new().text(INK_DISABLED),
        5 => Look::new().fill(FACE_PRESSED).border(theme::accent()).radius(2),
        6 => Look::new().fill(ITEM_HOT_SELECTED).border(theme::accent_strong()).radius(2),
        _ => Look::new(),
    }
}

/// A small chevron button (spin buttons, a combo box's drop-down button).
fn chevron_button(direction: u8, index: usize, framed: bool) -> Look {
    let glyph_color = if index == 3 { GLYPH_DISABLED } else { GLYPH };
    let look = if framed {
        button_face(index).radius(0)
    } else {
        match index {
            1 => Look::new().fill(FACE_HOT),
            2 => Look::new().fill(FACE_PRESSED),
            _ => Look::new(),
        }
    };
    look.glyph(Glyph::Chevron(direction), glyph_color)
}

/// What part `part` of `class` looks like in `state`; `None` if the style
/// has no such part. Part 0 is the class's background where it has one.
pub fn look(class: Class, part: i32, state: i32) -> Option<Look> {
    let index = basic(state);
    // (A program's scroll bars' colours.)
    let bars = theme::bars(false);
    Some(match (class, part) {
        // ── BUTTON ──
        // BP_PUSHBUTTON: normal, hot, pressed, disabled, defaulted,
        // defaulted (animating).
        (Class::Button, 1) | (Class::Button, 11) => match state {
            5 | 6 => button_face(0).border(theme::accent_strong()),
            _ => button_face(index),
        },
        // BP_RADIOBUTTON: unchecked 1-4, checked 5-8.
        (Class::Button, 2) | (Class::Button, 8) => {
            let state = state.clamp(1, 8) - 1;
            check_box((state / 4) as u8, (state % 4) as usize, true)
        }
        // BP_CHECKBOX: unchecked, checked, mixed, implicit (shown
        // unchecked), excluded (unchecked), four states each.
        (Class::Button, 3) | (Class::Button, 9) => {
            let state = state.clamp(1, 20) - 1;
            let checked = match state / 4 {
                1 => 1,
                2 => 2,
                _ => 0,
            };
            check_box(checked, (state % 4) as usize, false)
        }
        // BP_GROUPBOX: normal, disabled.
        (Class::Button, 4) | (Class::Button, 10) => {
            let (border, text) = if state == 2 { (LINE_DISABLED, INK_DISABLED) } else { (LINE, INK) };
            Look::new().border(border).radius(3).text(text)
        }
        // BP_USERBUTTON, BP_COMMANDLINK: a flat face.
        (Class::Button, 5) | (Class::Button, 6) => {
            let look = flat_button(state.min(4));
            if part == 6 {
                look.text(if state == 4 || state >= 7 { INK_DISABLED } else { theme::accent_strong() })
            } else {
                look
            }
        }
        // BP_COMMANDLINKGLYPH: an arrow.
        (Class::Button, 7) => Look::new().glyph(Glyph::Chevron(3), if state == 4 { GLYPH_DISABLED } else { theme::accent_strong() }),

        // ── EDIT ──
        // EP_EDITTEXT: normal, hot, selected, disabled, focused,
        // read-only, assist, cue banner.
        (Class::Edit, 1) => match state {
            2 => field(Field::Hot),
            3 | 5 => field(Field::Focused),
            4 => field(Field::Disabled),
            6 => field(Field::ReadOnly),
            8 => field(Field::Normal).text(INK_DISABLED),
            _ => field(Field::Normal),
        },
        // EP_CARET, EP_PASSWORD: drawn by the control.
        (Class::Edit, 2) | (Class::Edit, 4) => Look::new(),
        // EP_BACKGROUND: normal, hot, disabled, focused, read-only, assist
        // (no border).
        (Class::Edit, 3) => {
            let fill = match state {
                3 | 5 => FACE_DISABLED,
                _ => FIELD,
            };
            Look::new().fill(fill).text(if state == 3 { INK_DISABLED } else { INK })
        }
        // EP_BACKGROUNDWITHBORDER: normal, hot, disabled, focused.
        (Class::Edit, 5) => field(match state {
            2 => Field::Hot,
            3 => Field::Disabled,
            4 => Field::Focused,
            _ => Field::Normal,
        }),
        // EP_EDITBORDER_*: normal, hot, focused, disabled.
        (Class::Edit, 6..=9) => field(match state {
            2 => Field::Hot,
            3 => Field::Focused,
            4 => Field::Disabled,
            _ => Field::Normal,
        }),

        // ── SCROLLBAR (a program's bars: light, `theme::bars`; a dark-mode
        // variant's turned round by `dark`, #2252) ──
        // SBP_ARROWBTN: up, down, left, right x normal/hot/pressed/
        // disabled (1-16), then up/down/left/right hover (17-20).
        (Class::ScrollBar, 1) => {
            let (direction, index) = match state {
                17..=20 => ((state - 17) as u8, 1),
                _ => {
                    let s = state.clamp(1, 16) - 1;
                    ((s / 4) as u8, (s % 4) as usize)
                }
            };
            let fill = if index == 2 { bars.button_pressed } else { bars.scroll_track };
            let color = [bars.text_dim, bars.text, bars.text, bars.text_disabled][index];
            Look::new().fill(fill).glyph(Glyph::Chevron(direction), color)
        }
        // SBP_THUMBBTNHORZ, SBP_THUMBBTNVERT: normal, hot, pressed,
        // disabled, hover.
        (Class::ScrollBar, 2) | (Class::ScrollBar, 3) => {
            let color = match state {
                2 => THUMB_HOT,
                3 => THUMB_PRESSED,
                4 => bars.scroll_track,
                _ => bars.scroll_thumb,
            };
            Look::new().fill(bars.scroll_track).glyph(Glyph::Thumb(part == 3), color)
        }
        // The tracks: normal, hot, pressed, disabled, hover.
        (Class::ScrollBar, 4..=7) => Look::new().fill(if state == 3 { bars.button_pressed } else { bars.scroll_track }),
        // SBP_GRIPPERHORZ/VERT: no gripper on the slim thumb.
        (Class::ScrollBar, 8) | (Class::ScrollBar, 9) => Look::new(),
        // SBP_SIZEBOX.
        (Class::ScrollBar, 10) => Look::new().fill(bars.scroll_track).glyph(Glyph::SizeGrip, bars.text_dim),

        // ── TAB ──
        // The tab items (TABP_TABITEM.. TABP_TOPTABITEMBOTHEDGE): normal,
        // hot, selected, disabled, focused.
        (Class::Tab, 1..=8) => {
            let sides = [true, true, true, false];
            match state {
                2 => Look::new().fill(FACE_HOT).border(LINE).sides(sides),
                3 | 5 => Look::new().fill(FIELD).border(LINE).sides(sides).glyph(Glyph::TopLine, theme::accent()),
                4 => Look::new().fill(FACE_DISABLED).border(LINE_DISABLED).sides(sides).text(INK_DISABLED),
                _ => Look::new().fill(TAB).border(LINE).sides(sides),
            }
        }
        // TABP_PANE: the page's frame.
        (Class::Tab, 9) => Look::new().fill(FIELD).border(LINE),
        // TABP_BODY, TABP_AEROWIZARDBODY.
        (Class::Tab, 10) | (Class::Tab, 11) => Look::new().fill(FIELD),

        // ── PROGRESS ──
        // PP_BAR, PP_BARVERT, PP_TRANSPARENTBAR(VERT): the track.
        (Class::Progress, 1) | (Class::Progress, 2) => Look::new().fill(TRACK).border(LINE_DISABLED),
        (Class::Progress, 11) | (Class::Progress, 12) => Look::new().border(LINE_DISABLED),
        // PP_CHUNK(VERT), PP_FILL(VERT): normal, error, paused, partial.
        (Class::Progress, 3..=6) => {
            let color = match state {
                2 => PROGRESS_ERROR,
                3 => PROGRESS_PAUSED,
                _ => theme::accent_strong(),
            };
            Look::new().fill(color)
        }
        // The pulse and move overlays: none.
        (Class::Progress, 7..=10) => Look::new(),

        // ── TOOLBAR ──
        (Class::Toolbar, 0) => Look::new().fill(FACE_DISABLED),
        // TP_BUTTON, TP_DROPDOWNBUTTON, TP_SPLITBUTTON,
        // TP_SPLITBUTTONDROPDOWN: normal, hot, pressed, disabled, checked,
        // hot checked, near hot, other side hot.
        // They let the bar through: LibreOffice draws them on its own dark
        // toolbar under light icons (lo2953-office.ps1's pictures: a
        // checked one is 262626 on 191919 on Server 2025, 19354c on 202020
        // on 2022), and opaque light ones hid the icon (#2953).
        (Class::Toolbar, 1..=3) => flat_button(state).through(),
        (Class::Toolbar, 4) => {
            let color = if state == 4 { GLYPH_DISABLED } else { GLYPH };
            flat_button(state).through().glyph(Glyph::Chevron(1), color)
        }
        // TP_SEPARATOR, TP_SEPARATORVERT.
        (Class::Toolbar, 5) => Look::new().glyph(Glyph::Separator(true), LINE).text(if state == 4 { INK_DISABLED } else { INK }),
        (Class::Toolbar, 6) => Look::new().glyph(Glyph::Separator(false), LINE).text(if state == 4 { INK_DISABLED } else { INK }),
        // TP_DROPDOWNBUTTONGLYPH.
        (Class::Toolbar, 7) => Look::new().glyph(Glyph::Chevron(1), if state == 4 { GLYPH_DISABLED } else { GLYPH }).text(if state == 4 { INK_DISABLED } else { INK }),
        // The rest of Windows' toolbar parts: the bar's face, in every state
        // (theme488).
        (Class::Toolbar, 8..=40) => Look::new().fill(FACE_DISABLED).text(if state == 4 { INK_DISABLED } else { INK }),

        // ── REBAR ──
        (Class::Rebar, 0) | (Class::Rebar, 6) => Look::new().fill(FACE_DISABLED),
        // RP_GRIPPER, RP_GRIPPERVERT.
        (Class::Rebar, 1) => Look::new().glyph(Glyph::Gripper(true), LINE_HOT),
        (Class::Rebar, 2) => Look::new().glyph(Glyph::Gripper(false), LINE_HOT),
        // RP_BAND.
        (Class::Rebar, 3) => Look::new(),
        // RP_CHEVRON, RP_CHEVRONVERT: normal, hot, pressed.
        (Class::Rebar, 4) => flat_button(state).glyph(Glyph::Chevron(3), GLYPH),
        (Class::Rebar, 5) => flat_button(state).glyph(Glyph::Chevron(1), GLYPH),
        // RP_SPLITTER, RP_SPLITTERVERT.
        (Class::Rebar, 7) => Look::new().glyph(Glyph::Separator(true), LINE),
        (Class::Rebar, 8) => Look::new().glyph(Glyph::Separator(false), LINE),

        // ── HEADER ──
        (Class::Header, 0) => Look::new().fill(FIELD),
        // HP_HEADERITEM(LEFT/RIGHT): normal, hot, pressed, sorted
        // normal/hot/pressed, icon normal/hot/pressed, icon sorted
        // normal/hot/pressed: a white cell with a line on its right and
        // below.
        (Class::Header, 1..=3) => {
            let fill = match (state - 1).rem_euclid(3) {
                1 => FACE_HOT,
                2 => FACE_PRESSED,
                _ => FIELD,
            };
            Look::new().fill(fill).border(0xE0E0E5).sides([false, false, true, true])
        }
        // HP_HEADERSORTARROW: sorted up, sorted down.
        (Class::Header, 4) => Look::new().glyph(Glyph::Chevron(if state == 2 { 1 } else { 0 }), GLYPH),
        // HP_HEADERDROPDOWN(FILTER): normal, soft hot, hot.
        (Class::Header, 5) | (Class::Header, 6) => {
            let look = if state > 1 { Look::new().fill(FACE_HOT) } else { Look::new() };
            look.glyph(Glyph::Chevron(1), GLYPH)
        }
        // HP_HEADEROVERFLOW: normal, hot.
        (Class::Header, 7) => {
            let look = if state == 2 { Look::new().fill(FACE_HOT) } else { Look::new() };
            look.glyph(Glyph::Chevron(1), GLYPH)
        }

        // ── LISTVIEW ──
        (Class::ListView, 0) => Look::new().fill(FIELD),
        // LVP_LISTITEM.
        (Class::ListView, 1) => item(state),
        // LVP_LISTGROUP, LISTDETAIL, LISTSORTEDDETAIL, COLUMNDETAIL.
        (Class::ListView, 2..=4) | (Class::ListView, 10) => Look::new(),
        // LVP_EMPTYTEXT.
        (Class::ListView, 5) => Look::new().text(INK_DISABLED),
        // LVP_GROUPHEADER: its text in the accent.
        (Class::ListView, 6) => group_header(state),
        // LVP_GROUPHEADERLINE.
        (Class::ListView, 7) => Look::new().glyph(Glyph::Separator(false), LINE),
        // LVP_EXPANDBUTTON, LVP_COLLAPSEBUTTON: normal, hover, pushed.
        (Class::ListView, 8) => chevron_button(1, index, false),
        (Class::ListView, 9) => chevron_button(0, index, false),

        // ── TREEVIEW ──
        (Class::TreeView, 0) => Look::new().fill(FIELD),
        // TVP_TREEITEM.
        (Class::TreeView, 1) => item(state),
        // TVP_GLYPH, TVP_HOTGLYPH: closed, opened.
        (Class::TreeView, 2) | (Class::TreeView, 4) => {
            let border = if part == 4 { theme::accent() } else { LINE };
            let glyph = if state == 2 { Glyph::Minus } else { Glyph::Plus };
            Look::new().fill(FIELD).border(border).radius(1).glyph(glyph, GLYPH)
        }
        // TVP_BRANCH: the lines (none).
        (Class::TreeView, 3) => Look::new(),

        // ── COMBOBOX ──
        // CP_DROPDOWNBUTTON(RIGHT/LEFT): normal, hot, pressed, disabled.
        (Class::ComboBox, 1) | (Class::ComboBox, 6) | (Class::ComboBox, 7) => chevron_button(1, index, false),
        // CP_BACKGROUND, CP_TRANSPARENTBACKGROUND.
        (Class::ComboBox, 2) => Look::new().fill(FIELD),
        (Class::ComboBox, 3) => match index {
            1 => Look::new().fill(FACE_HOT),
            2 => Look::new().fill(FACE_PRESSED),
            3 => Look::new().text(INK_DISABLED),
            _ => Look::new(),
        },
        // CP_BORDER: normal, hot, focused, disabled.
        (Class::ComboBox, 4) => field(match state {
            2 => Field::Hot,
            3 => Field::Focused,
            4 => Field::Disabled,
            _ => Field::Normal,
        }),
        // CP_READONLY: normal, hot, pressed, disabled: a button face.
        (Class::ComboBox, 5) => button_face(index).radius(0),
        // CP_CUEBANNER.
        (Class::ComboBox, 8) => Look::new().text(INK_DISABLED),
        // An item: 1 plain, 2 selected (white on the accent), the others
        // an outline alone (theme488).
        (Class::ComboBox, 9) => match state {
            1 => Look::new().fill(FIELD).border(LINE),
            2 => Look::new().fill(theme::accent_strong()).border(LINE).text(FIELD),
            _ => Look::new().border(LINE),
        },

        // ── STATUS ──
        (Class::Status, 0) => Look::new().fill(FACE_DISABLED).border(0xD8D8DD).sides([false, true, false, false]),
        // SP_PANE, SP_GRIPPERPANE: no frame.
        (Class::Status, 1) | (Class::Status, 2) => Look::new(),
        // SP_GRIPPER.
        (Class::Status, 3) => Look::new().glyph(Glyph::SizeGrip, LINE_HOT),

        // ── SPIN ──
        // SPNP_UP, DOWN, UPHORZ (right), DOWNHORZ (left).
        // Windows' arrows are solid triangles in black, #6D6D6D disabled,
        // in every state (spin1080, Server 2022 and 2025).
        (Class::Spin, 1..=4) => {
            let color = if index == 3 { INK_DISABLED } else { INK };
            button_face(index).radius(0).glyph(Glyph::Triangle([0, 1, 3, 2][(part - 1) as usize]), color)
        }

        // ── TRACKBAR ──
        (Class::TrackBar, 0) => Look::new(),
        // TKP_TRACK, TKP_TRACKVERT.
        (Class::TrackBar, 1) | (Class::TrackBar, 2) => Look::new().fill(TRACK).border(LINE_DISABLED).radius(2),
        // The thumbs: normal, hot, pressed, focused, disabled.
        (Class::TrackBar, 3..=8) => {
            let color = match state {
                2 => theme::accent(),
                3 => ACCENT_PRESSED,
                // (Not the channel's outline: a disabled thumb shows on it.)
                5 => GLYPH_DISABLED,
                _ => theme::accent_strong(),
            };
            Look::new().fill(color).border(color).radius(3)
        }
        // TKP_TICS, TKP_TICSVERT.
        (Class::TrackBar, 9) => Look::new().fill(LINE),
        (Class::TrackBar, 10) => Look::new().fill(LINE),

        // ── WINDOW (OTW's own frames: dark) ──
        // The captions: active, inactive, disabled (maximized/minimized
        // ones the same).
        (Class::Window, 1..=6) => {
            let active = state == 1;
            Look::new().fill(theme::caption(active)).text(theme::caption_text(active))
        }
        // The frames: active, inactive.
        (Class::Window, 7..=12) => Look::new().fill(theme::frame_outline(state == 1)),
        // The caption buttons: normal, hot, pushed, disabled (inactive
        // ones 5-8 on Vista: the same).
        (Class::Window, 13..=24) => {
            let glyph = match part {
                15 | 16 => theme::GLYPH_MINIMIZE,
                17 => theme::GLYPH_MAXIMIZE,
                21 | 22 => theme::GLYPH_RESTORE,
                // The system menu and help buttons draw a cross-less box.
                _ => theme::GLYPH_CLOSE,
            };
            let fill = if state == 3 { theme::button_pressed() } else { theme::caption_active() };
            Look::new().fill(fill).glyph(Glyph::Caption(glyph), theme::caption_text_active())
        }
        // WP_HORZSCROLL, WP_VERTSCROLL, and their thumbs.
        (Class::Window, 25) | (Class::Window, 27) => Look::new().fill(bars.scroll_track),
        (Class::Window, 26) | (Class::Window, 28) => Look::new().fill(bars.scroll_track).glyph(Glyph::Thumb(part == 28), bars.scroll_thumb),
        // WP_DIALOG: a dialog's face.
        (Class::Window, 29) => Look::new().fill(FACE_DISABLED),

        // ── TOOLTIP (as OTW's own tooltips: the palette in use, high
        // contrast's too) ──
        (Class::Tooltip, 1..=7) => tooltip_look(theme::palette(), part)?,

        // ── LISTBOX ──
        // LBCP_BORDER_*: normal, focused, hot, disabled.
        (Class::ListBox, 1..=4) => field(match state {
            2 => Field::Focused,
            3 => Field::Hot,
            4 => Field::Disabled,
            _ => Field::Normal,
        }),
        // LBCP_ITEM: hot, hot selected, selected, selected without focus.
        (Class::ListBox, 5) => match state {
            1 => item(2),
            2 => item(6),
            3 => item(3),
            _ => item(5),
        },

        // ── MENU (a program's own: light, #2654) ──
        (Class::Menu, 7..=20) => menu_look(theme::menus(false), part, state)?,
        // The other classes new to the style: as Windows' parts' roles.
        (class, _) if !class.own_look() => role_look(class.name(), part, state)?,
        _ => return None,
    })
}

/// A TOOLTIP part (1 to 7) in `palette`'s colours.
pub fn tooltip_look(palette: &theme::Palette, part: i32) -> Option<Look> {
    Some(match part {
        // TTP_STANDARD, STANDARDTITLE, BALLOON, BALLOONTITLE.
        1..=4 => Look::new().fill(palette.surface).border(palette.border).text(palette.text),
        // TTP_CLOSE: normal, hot, pressed.
        5 => Look::new().glyph(Glyph::Caption(theme::GLYPH_CLOSE), palette.text).text(palette.text),
        // TTP_BALLOONSTEM, TTP_WRENCH.
        6 | 7 => Look::new().text(palette.text),
        _ => return None,
    })
}

/// A MENU part (7 to 20) in `palette`'s colours: its grounds, texts and
/// glyphs together (#2654).
pub fn menu_look(palette: &theme::Palette, part: i32, state: i32) -> Option<Look> {
    let ink = |disabled: bool| if disabled { palette.text_disabled } else { palette.text };
    let item = |hot: bool| if hot { Look::new().fill(palette.menu_hot).radius(2) } else { Look::new() };
    Some(match part {
        // MENU_BARBACKGROUND, MENU_POPUPBACKGROUND.
        7 | 9 => Look::new().fill(palette.surface).text(palette.text),
        // MENU_BARITEM: normal, hot, pushed, disabled, disabled hot,
        // disabled pushed. The highlight lets the bar through (lo2953.c,
        // group bar: 5 of 255 darker on white, nothing on black):
        // LibreOffice draws it on its own dark bar, under its own light
        // text (#2953).
        8 => item(matches!(state, 2 | 3)).through().text(ink(state >= 4)),
        // MENU_POPUPBORDERS.
        10 => Look::new().border(palette.border).text(palette.text),
        // MENU_POPUPCHECK: a check mark or a bullet, normal or disabled.
        11 => Look::new().glyph(if state >= 3 { Glyph::Dot } else { Glyph::Check }, ink(state % 2 == 0)),
        // MENU_POPUPCHECKBACKGROUND, MENU_POPUPGUTTER: none (OTW's
        // menus have no gutter).
        12 | 13 => Look::new(),
        // MENU_POPUPITEM: normal, hot, disabled, disabled hot.
        14 => item(matches!(state, 2 | 4)).text(ink(state >= 3)),
        // MENU_POPUPSEPARATOR.
        15 => Look::new().glyph(Glyph::Separator(false), palette.border),
        // MENU_POPUPSUBMENU: normal, disabled.
        16 => Look::new().glyph(Glyph::Chevron(3), ink(state == 2)),
        // MENU_SYSTEMCLOSE, MAXIMIZE, MINIMIZE, RESTORE: normal, disabled.
        17..=20 => {
            let glyph = [theme::GLYPH_CLOSE, theme::GLYPH_MAXIMIZE, theme::GLYPH_MINIMIZE, theme::GLYPH_RESTORE][(part - 17) as usize];
            Look::new().glyph(Glyph::Caption(glyph), ink(state == 2))
        }
        _ => return None,
    })
}

/// OTW's text colour for a Windows [`super::parts::Ink`] role.
pub fn ink_of(ink: super::parts::Ink, on_dark: bool) -> Rgb {
    use super::parts::Ink;
    match ink {
        Ink::Dim if on_dark => dark(Look::new().text(INK_DISABLED)).text,
        Ink::Dim => INK_DISABLED,
        Ink::Accent => theme::accent_strong(),
        Ink::OnDark => FIELD,
        Ink::None | Ink::Text if on_dark => theme::DARK.text,
        Ink::None | Ink::Text => INK,
    }
}

/// A part of a class new to the style (#488), from the roles of
/// Windows' colours for it: its text in OTW's ink, dimmed ink or accent;
/// a field's or a face's fill where Windows fills it; nothing else drawn
/// (Windows draws images there).
pub fn role_look(name: &str, part: i32, state: i32) -> Option<Look> {
    use super::parts::{self, Fill};
    let row = parts::find(name, part, state)?;
    let look = Look::new().text(ink_of(row.ink, row.dark));
    let look = if row.border { look.border(if row.dark { theme::DARK.border } else { LINE }) } else { look };
    Some(match row.fill {
        Fill::Field => look.fill(FIELD),
        Fill::Face => look.fill(FACE_DISABLED),
        Fill::Dark => look.fill(theme::DARK.surface),
        Fill::None if row.dark => look.fill(theme::DARK.surface),
        Fill::None => look,
    })
}

impl Default for Look {
    fn default() -> Look {
        Look::new()
    }
}

/// A part in OTW's dark look (#1047: a dark-mode sub-application's part
/// Windows draws dark): its light greys turned round into dark ones, a
/// hotter or pressed face lighter as it was darker; light text; the
/// accent's colours kept. A part with no fill gets the dark surface.
pub fn dark(look: Look) -> Look {
    let level = |c: Rgb| ((c >> 16 & 0xFF) * 299 + (c >> 8 & 0xFF) * 587 + (c & 0xFF) * 114) / 1000;
    let accent = |c: Rgb| {
        let (r, g, b) = (c >> 16 & 0xFF, c >> 8 & 0xFF, c & 0xFF);
        r.max(g).max(b) - r.min(g).min(b) > 0x30
    };
    let grey = |v: u32| v.min(0xFF) * 0x01_0101;
    let face = |c: Rgb| if accent(c) { c } else { grey((theme::DARK.surface & 0xFF) + (0xFF - level(c)) * 13 / 10) };
    let line = |c: Rgb| if accent(c) { c } else { grey((theme::DARK.border & 0xFF) + (0xFF - level(c)) / 2) };
    let ink = |c: Rgb| if accent(c) { c } else { grey((theme::DARK.text & 0xFF).saturating_sub(level(c) * 85 / 100)) };
    Look {
        fill: Some(look.fill.map_or(theme::DARK.surface, face)),
        border: look.border.map(line),
        glyph_color: ink(look.glyph_color),
        text: ink(look.text),
        through: false,
        ..look
    }
}

/// The width of the part's outline (TMT_BORDERSIZE): 1 where it has one.
pub fn border_size(class: Class, part: i32, state: i32) -> i32 {
    look(class, part, state.max(1)).map_or(0, |look| i32::from(look.border.is_some()))
}

/// A system colour index (COLOR_*): the theme gives programs the system
/// colours (the light client area and OTW's dark frames).
pub fn sys_color(index: u32) -> Rgb {
    crate::win32::gdi::sys_color(index)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn class_lists_name_classes_in_any_case_and_with_sub_applications() {
        assert_eq!(Class::named("BUTTON"), Some(Class::Button));
        assert_eq!(Class::named("button"), Some(Class::Button));
        assert_eq!(Class::named("Explorer::TreeView"), Some(Class::TreeView));
        assert_eq!(Class::named(" Edit "), Some(Class::Edit));
        assert_eq!(Class::named("NoSuchClass"), None);
        for class in CLASSES {
            assert_eq!(CLASSES[class.index() as usize], class);
        }
    }

    #[test]
    fn every_class_has_its_common_parts() {
        // (class, the parts WinForms and the common controls draw)
        let parts: [(Class, &[i32]); 17] = [
            (Class::Button, &[1, 2, 3, 4, 5]),
            (Class::Edit, &[1, 3, 5, 6, 7, 8, 9]),
            (Class::ScrollBar, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
            (Class::Tab, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
            (Class::Progress, &[1, 2, 3, 4, 5, 6]),
            (Class::Toolbar, &[1, 2, 3, 4, 5, 6, 7]),
            (Class::Rebar, &[1, 2, 3, 4, 5, 6]),
            (Class::Header, &[1, 2, 3, 4]),
            (Class::ListView, &[1, 6, 7]),
            (Class::TreeView, &[1, 2, 3]),
            (Class::ComboBox, &[1, 2, 4, 5]),
            (Class::Status, &[1, 2, 3]),
            (Class::Spin, &[1, 2, 3, 4]),
            (Class::TrackBar, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
            (Class::Window, &[1, 7, 15, 17, 18, 29]),
            (Class::Tooltip, &[1, 2]),
            (Class::ListBox, &[1, 2, 3, 4, 5]),
        ];
        for (class, list) in parts {
            for &part in list {
                assert!(look(class, part, 1).is_some(), "{class:?} part {part} state 1");
            }
            assert!(look(class, 99, 1).is_none(), "{class:?} has no part 99");
        }
    }

    #[test]
    fn push_buttons_show_hover_press_default_and_disabled() {
        let normal = look(Class::Button, 1, 1).unwrap();
        let hot = look(Class::Button, 1, 2).unwrap();
        let pressed = look(Class::Button, 1, 3).unwrap();
        let disabled = look(Class::Button, 1, 4).unwrap();
        let default = look(Class::Button, 1, 5).unwrap();
        assert_eq!((normal.fill, normal.border), (Some(FACE), Some(LINE)));
        assert_eq!(hot.border, Some(theme::accent()));
        assert_eq!(pressed.fill, Some(FACE_PRESSED));
        assert_eq!(disabled.text, INK_DISABLED);
        assert_eq!(normal.text, INK);
        assert_eq!((default.fill, default.border), (Some(FACE), Some(theme::accent_strong())));
        assert!(normal.partly_transparent(), "rounded corners");
    }

    #[test]
    fn check_boxes_and_radio_buttons_fill_with_the_accent_when_checked() {
        let unchecked = look(Class::Button, 3, 1).unwrap();
        assert_eq!((unchecked.fill, unchecked.glyph), (Some(FIELD), Glyph::None));
        let checked = look(Class::Button, 3, 5).unwrap();
        assert_eq!((checked.fill, checked.glyph, checked.glyph_color), (Some(theme::accent_strong()), Glyph::Check, FIELD));
        assert_eq!(look(Class::Button, 3, 9).unwrap().glyph, Glyph::Dash, "mixed");
        assert_eq!(look(Class::Button, 3, 8).unwrap().fill, Some(LINE_DISABLED), "checked disabled");
        assert_eq!(look(Class::Button, 3, 13).unwrap().glyph, Glyph::None, "implicit");
        let radio = look(Class::Button, 2, 5).unwrap();
        assert!(radio.round);
        assert_eq!((radio.fill, radio.border, radio.glyph), (Some(FIELD), Some(theme::accent_strong()), Glyph::Dot));
        assert_eq!(look(Class::Button, 2, 2).unwrap().border, Some(theme::accent()), "hot");
    }

    #[test]
    fn edit_fields_outline_in_the_accent_when_focused() {
        assert_eq!(look(Class::Edit, 1, 1).unwrap().border, Some(LINE));
        assert_eq!(look(Class::Edit, 1, 5).unwrap().border, Some(theme::accent()));
        assert_eq!(look(Class::Edit, 6, 3).unwrap().border, Some(theme::accent()), "EP_EDITBORDER_NOSCROLL focused");
        assert_eq!(look(Class::Edit, 1, 4).unwrap().fill, Some(FACE_DISABLED));
        assert_eq!(look(Class::Edit, 3, 1).unwrap().border, None, "the background has no border");
        assert_eq!(look(Class::ComboBox, 4, 3).unwrap().border, Some(theme::accent()));
    }

    #[test]
    fn scroll_bars_are_light_and_windows_keep_otws_look() {
        // (#2252: a program's scroll bar parts are light while the
        // shell is dark; a dark-mode variant's are turned round.)
        assert_eq!(theme::mode(), theme::Mode::Dark);
        assert_eq!(look(Class::ScrollBar, 6, 1).unwrap().fill, Some(theme::LIGHT.scroll_track));
        let thumb = look(Class::ScrollBar, 3, 1).unwrap();
        assert_eq!((thumb.glyph, thumb.glyph_color), (Glyph::Thumb(true), theme::LIGHT.scroll_thumb));
        assert_eq!(look(Class::Window, 25, 1).unwrap().fill, Some(theme::LIGHT.scroll_track), "WP_HORZSCROLL");
        let level = |c: Rgb| c >> 8 & 0xFF;
        let turned = dark(look(Class::ScrollBar, 3, 1).unwrap());
        assert!(level(turned.fill.unwrap()) < 0x50 && level(turned.glyph_color) > level(turned.fill.unwrap()) + 0x30, "{turned:?}");
        let hot = dark(look(Class::ScrollBar, 3, 2).unwrap());
        let pressed = dark(look(Class::ScrollBar, 3, 3).unwrap());
        assert!(level(turned.glyph_color) < level(hot.glyph_color) && level(hot.glyph_color) < level(pressed.glyph_color), "lighter when hot, more when dragged");
        assert_eq!(look(Class::ScrollBar, 1, 5).unwrap().glyph, Glyph::Chevron(1), "down");
        assert_eq!(look(Class::ScrollBar, 1, 13).unwrap().glyph, Glyph::Chevron(3), "right");
        assert_eq!(look(Class::ScrollBar, 1, 20).unwrap().glyph, Glyph::Chevron(3), "right hover");
        assert_eq!(look(Class::Window, 1, 1).unwrap().fill, Some(theme::caption_active()));
        assert_eq!(look(Class::Window, 1, 2).unwrap().fill, Some(theme::caption_inactive()));
        assert_eq!(look(Class::Window, 18, 1).unwrap().glyph, Glyph::Caption(theme::GLYPH_CLOSE));
    }

    #[test]
    fn tabs_items_and_bars_have_their_states() {
        let selected = look(Class::Tab, 1, 3).unwrap();
        assert_eq!((selected.fill, selected.glyph), (Some(FIELD), Glyph::TopLine));
        assert_eq!(selected.sides, [true, true, true, false], "open towards the page");
        assert_eq!(look(Class::Tab, 1, 1).unwrap().fill, Some(TAB));
        assert_eq!(look(Class::Progress, 5, 1).unwrap().fill, Some(theme::accent_strong()));
        assert_eq!(look(Class::Progress, 5, 2).unwrap().fill, Some(PROGRESS_ERROR));
        assert_eq!(look(Class::ListView, 1, 3).unwrap().fill, Some(ITEM_SELECTED));
        assert_eq!(look(Class::TreeView, 1, 5).unwrap().fill, Some(ITEM_SELECTED_INACTIVE));
        assert_eq!(look(Class::TreeView, 2, 1).unwrap().glyph, Glyph::Plus);
        assert_eq!(look(Class::TreeView, 2, 2).unwrap().glyph, Glyph::Minus);
        assert_eq!(look(Class::Toolbar, 1, 1).unwrap().fill, None, "flat until hovered");
        assert_eq!(look(Class::Toolbar, 1, 2).unwrap().fill, Some(FACE_HOT));
        assert_eq!(look(Class::Header, 1, 2).unwrap().fill, Some(FACE_HOT));
        assert_eq!(look(Class::Header, 4, 2).unwrap().glyph, Glyph::Chevron(1), "sorted down");
        assert_eq!(look(Class::Spin, 1, 1).unwrap().glyph, Glyph::Triangle(0));
        assert_eq!(look(Class::Spin, 2, 1).unwrap().glyph, Glyph::Triangle(1));
        assert_eq!(look(Class::TrackBar, 3, 2).unwrap().fill, Some(theme::accent()));
        assert_eq!(look(Class::ComboBox, 1, 4).unwrap().glyph_color, GLYPH_DISABLED);
    }

    #[test]
    fn border_sizes() {
        assert_eq!(border_size(Class::Button, 1, 1), 1);
        assert_eq!(border_size(Class::Progress, 5, 1), 0);
    }

    /// WCAG contrast ratio of two colours.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let luminance = |rgb: Rgb| {
            let channel = |shift: u32| {
                let c = ((rgb >> shift) & 0xFF) as f64 / 255.0;
                if c <= 0.03928 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn text_stays_readable_on_every_part_that_has_a_face() {
        // The parts with text on their face.
        let parts: [(Class, &[i32]); 13] = [
            (Class::Button, &[1, 5]),
            (Class::Edit, &[1, 3, 5]),
            (Class::Tab, &[1, 2, 3, 4, 5, 6, 7, 8, 9]),
            (Class::Header, &[1, 2, 3]),
            (Class::ListView, &[1]),
            (Class::TreeView, &[1]),
            (Class::ComboBox, &[2, 3, 4, 5]),
            (Class::Toolbar, &[1, 2, 3, 4]),
            (Class::Tooltip, &[1, 2, 3, 4]),
            (Class::Window, &[1, 2, 3, 4, 5, 6]),
            (Class::ListBox, &[5]),
            (Class::Status, &[0]),
            (Class::Rebar, &[0]),
        ];
        for (class, list) in parts {
            for &part in list {
                for state in 1..=20 {
                    let Some(look) = look(class, part, state) else { continue };
                    let Some(fill) = look.fill else { continue };
                    let ratio = contrast(fill, look.text);
                    // (An inactive caption: OTW's own pair, dimmed on purpose.)
                    let least = if class == Class::Window { 4.0 } else { 4.5 };
                    assert!(ratio >= least, "{class:?} {part}/{state}: {ratio:.2}");
                }
            }
        }
        // A check mark on the accent.
        assert!(contrast(theme::accent_strong(), FIELD) >= 4.5);
    }
}
