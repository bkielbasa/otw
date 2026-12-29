//! COMDLG32's PageSetupDlgA/W (#2643): the paper, the orientation and the
//! margins, for the printer OTW has. As Windows' behaves (measured:
//! `scripts/windows-oracle/prndlg2643.c`, kept in
//! `testdata/prndlg2643-windows.txt`):
//!
//! * the margins are thousandths of an inch or hundredths of a
//!   millimetre; with neither flag the user's locale says which, and the
//!   flag is set; without PSD_MARGINS they are an inch or 25 mm;
//! * turned to landscape the margins turn with the page: the left one is
//!   what the bottom one was;
//! * margins that leave no page are made equal, with a little left
//!   between them; ones typed so are refused with a message;
//! * OK writes the paper's size as turned, the margins, the printer's own
//!   margins (none, or the caller's with PSD_MINMARGINS), the DEVMODE and
//!   the DEVNAMES. PSD_RETURNDEFAULT writes the same with no dialog.
//!
//! Not as Windows: the page paint hook is not called (the sample is a
//! blank page), and a program's template is not used.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::finddlg::{item, set_shown};
use crate::win32::fontdlg_build::{build, Control};
use crate::win32::gdi::printer::{Page, PAPERS};
use crate::win32::printdlg::*;
use crate::win32::printdlg_ui::{check, close, complain, help, is_checked, owner_top, set_text, tell_hook, text_of, wait};
use crate::win32::x64::{Layout, View, F};
use crate::win32::{controls, filedlg, fontdlg, user, ApiContext, GuestMemory};

pub const PSD_MINMARGINS: u32 = 0x1;
pub const PSD_MARGINS: u32 = 0x2;
pub const PSD_INTHOUSANDTHSOFINCHES: u32 = 0x4;
pub const PSD_INHUNDREDTHSOFMILLIMETERS: u32 = 0x8;
pub const PSD_DISABLEMARGINS: u32 = 0x10;
pub const PSD_DISABLEORIENTATION: u32 = 0x100;
pub const PSD_DISABLEPAPER: u32 = 0x200;
pub const PSD_RETURNDEFAULT: u32 = 0x400;
pub const PSD_SHOWHELP: u32 = 0x800;
pub const PSD_ENABLEPAGESETUPHOOK: u32 = 0x2000;
pub const PSD_ENABLEPAGEPAINTHOOK: u32 = 0x4_0000;

/// PAGESETUPDLG: lStructSize, hwndOwner, hDevMode, hDevNames, Flags,
/// ptPaperSize (2), rtMinMargin (4), rtMargin (4), hInstance, lCustData,
/// lpfnPageSetupHook, lpfnPagePaintHook, lpPageSetupTemplateName,
/// hPageSetupTemplate: 84 bytes, 128 in a 64-bit process.
#[rustfmt::skip]
const PAGESETUPDLG: Layout = Layout::sized(&[
    F::D, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D,
    F::P, F::P, F::P, F::P, F::P, F::P,
]);
const PAPER_AT: usize = 5;
const MIN_MARGIN_AT: usize = 7;
const MARGIN_AT: usize = 11;

pub const CMB2: u32 = 0x471;
pub const RAD1: u32 = 0x420;
pub const RAD2: u32 = 0x421;
/// Left, top, right and bottom: edt4, edt5, edt6, edt7.
pub const EDGES: [u32; 4] = [0x483, 0x484, 0x485, 0x486];
/// The margins' box and labels, left, top, right, bottom.
const EDGE_LABELS: [u32; 5] = [0x433, 0x44E, 0x450, 0x44F, 0x451];
/// The sample, a white page.
const RCT1: u32 = 0x438;
const PSH_HELP: u32 = 0x40E;
const TITLE: &str = "Page Setup";

const WM_COMMAND: u32 = 0x111;
const CBN_SELCHANGE: u32 = 1;
const EM_LIMITTEXT: u32 = 0xC5;

pub const CLIENT: (i32, i32) = (360, 390);
/// The room the sample has.
const SAMPLE: (i32, i32, i32, i32) = (12, 8, 336, 140);

/// The controls, at Windows' places (96 DPI). The one paper tray there is
/// needs no list: Source is there, off.
const CONTROLS: [Control; 20] = [
    (RCT1, "Static", "", 0x5002_0006, (130, 13, 100, 130)),
    (0x431, "Button", "Paper", 0x5002_0007, (12, 156, 336, 91)),
    (0x441, "Static", "Si&ze:", 0x5002_0000, (24, 182, 54, 13)),
    (CMB2, "ComboBox", "", 0x5003_0203, (96, 179, 240, 141)),
    (0x442, "Static", "&Source:", 0x5802_0000, (24, 215, 54, 13)),
    (0x472, "ComboBox", "", 0x5803_0303, (96, 211, 240, 121)),
    (0x430, "Button", "Orientation", 0x5002_0007, (12, 254, 96, 91)),
    (RAD1, "Button", "P&ortrait", 0x5003_0009, (24, 276, 78, 20)),
    (RAD2, "Button", "L&andscape", 0x5000_0009, (24, 309, 78, 20)),
    (EDGE_LABELS[0], "Button", "Margins", 0x5002_0007, (120, 254, 228, 91)),
    (EDGE_LABELS[1], "Static", "&Left:", 0x5002_0000, (132, 280, 44, 13)),
    (EDGES[0], "Edit", "", 0x5003_0000, (177, 276, 48, 20)),
    (EDGE_LABELS[3], "Static", "&Right:", 0x5002_0000, (246, 280, 44, 13)),
    (EDGES[2], "Edit", "", 0x5003_0000, (291, 276, 48, 20)),
    (EDGE_LABELS[2], "Static", "&Top:", 0x5002_0000, (132, 312, 44, 13)),
    (EDGES[1], "Edit", "", 0x5003_0000, (177, 309, 48, 20)),
    (EDGE_LABELS[4], "Static", "&Bottom:", 0x5002_0000, (246, 312, 44, 13)),
    (EDGES[3], "Edit", "", 0x5003_0000, (291, 309, 48, 20)),
    (1, "Button", "OK", 0x5003_0001, (198, 358, 72, 23)),
    (2, "Button", "Cancel", 0x5001_0000, (276, 358, 72, 23)),
];
const HELP: Control = (PSH_HELP, "Button", "&Help", 0x5001_0000, (12, 358, 72, 23));

/// Left, top, right, bottom.
pub type Margins = [i32; 4];

/// What the dialog shows and gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub page: Page,
    /// Hundredths of a millimetre, not thousandths of an inch.
    pub metric: bool,
    pub margins: Margins,
}

impl Setup {
    /// The paper as turned, in the margins' unit.
    pub fn paper(&self) -> (i32, i32) {
        let (w, h) = self.page.size_mm10();
        let unit = |v: i32| if self.metric { v * 10 } else { (v * 1000 + 127) / 254 };
        (unit(w), unit(h))
    }

    /// The margins turned as the page is: to landscape a quarter turn,
    /// back the other way.
    pub fn turn(&mut self, landscape: bool) {
        if self.page.landscape == landscape {
            return;
        }
        self.page.landscape = landscape;
        let [left, top, right, bottom] = self.margins;
        self.margins = if landscape { [bottom, left, top, right] } else { [top, right, bottom, left] };
    }

    /// Whether the margins leave some of the page.
    pub fn fits(&self) -> bool {
        let (w, h) = self.paper();
        let [left, top, right, bottom] = self.margins;
        left + right < w && top + bottom < h
    }

    /// Margins that leave no page made equal.
    fn fit(&mut self) {
        let left_over = if self.metric { 645 } else { 254 };
        let (w, h) = self.paper();
        for (a, b, size) in [(0, 2, w), (1, 3, h)] {
            if self.margins[a].saturating_add(self.margins[b]) >= size {
                let each = ((size - left_over) / 2).max(0);
                (self.margins[a], self.margins[b]) = (each, each);
            }
        }
    }
}

/// A margin as shown: inches with three places, millimetres with two, no
/// zeros at the end.
pub fn margin_text(value: i32, metric: bool) -> String {
    let places = if metric { 2 } else { 3 };
    let one = 10i32.pow(places as u32);
    let text = format!("{}.{:0places$}", value / one, value % one);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// [`margin_text`]'s value; what is no number is 0, as on Windows.
pub fn parse_margin(text: &str, metric: bool) -> i32 {
    let places = if metric { 2 } else { 3 };
    let (whole, part) = text.trim().split_once(['.', ',']).unwrap_or((text.trim(), ""));
    if !whole.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit()) || whole.len() > 5 {
        return 0;
    }
    let part: String = part.chars().chain("000".chars()).take(places).collect();
    whole.parse::<i32>().unwrap_or(0) * 10i32.pow(places as u32) + part.parse::<i32>().unwrap_or(0)
}

/// Whether the user's locale measures in millimetres (LOCALE_IMEASURE 0).
fn locale_is_metric(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let room = user::scratch(ctx, 8);
    let _ = memory.write_bytes(room, &[0; 8]);
    crate::win32::modern::get_locale_info(ctx, memory, 0x400, 0xD, u64::from(room), 4, false);
    let answer = memory.read_bytes(room, 1).is_none_or(|b| b[0] != b'1');
    user::free_scratch(ctx, room);
    answer
}

/// PageSetupDlgA/W: the PAGESETUPDLG at `psd` (whole) shown as a dialog,
/// or with PSD_RETURNDEFAULT filled with the printer's defaults. TRUE, or
/// FALSE (CommDlgExtendedError says why, 0 when cancelled).
pub fn page_setup_dlg(ctx: &ApiContext, memory: &mut dyn GuestMemory, psd: u64, wide: bool) -> u32 {
    filedlg::set_extended_error(ctx, 0);
    let fail = |code: u32| {
        filedlg::set_extended_error(ctx, code);
        0
    };
    if psd == 0 {
        return fail(CDERR_INITIALIZATION);
    }
    let view = View::new_at(memory, &PAGESETUPDLG, psd);
    if view.get32(memory, 0) != PAGESETUPDLG.size(memory.ptr_size() == 8) {
        return fail(CDERR_STRUCTSIZE);
    }
    let owner = view.get32(memory, 1);
    let mut flags = view.get32(memory, 4);
    let blocks = (view.get32(memory, 2), view.get32(memory, 3));
    if owner != 0 && !user::is_window(ctx, owner) {
        return fail(CDERR_DIALOGFAILURE);
    }
    if flags & PSD_ENABLEPAGESETUPHOOK != 0 && view.get(memory, 17) == 0 || flags & PSD_ENABLEPAGEPAINTHOOK != 0 && view.get(memory, 18) == 0 {
        return fail(CDERR_NOHOOK);
    }
    if flags & PSD_RETURNDEFAULT != 0 && blocks != (0, 0) {
        return fail(PDERR_RETDEFFAILURE);
    }
    if flags & (PSD_INTHOUSANDTHSOFINCHES | PSD_INHUNDREDTHSOFMILLIMETERS) == 0 {
        flags |= if locale_is_metric(ctx, memory) { PSD_INHUNDREDTHSOFMILLIMETERS } else { PSD_INTHOUSANDTHSOFINCHES };
    }
    let metric = flags & PSD_INHUNDREDTHSOFMILLIMETERS != 0;
    let rect = |memory: &mut dyn GuestMemory, at: usize| -> Margins { core::array::from_fn(|i| view.get32(memory, at + i) as i32) };
    let least = if flags & PSD_MINMARGINS != 0 { rect(memory, MIN_MARGIN_AT) } else { [0; 4] };
    let margins = if flags & PSD_MARGINS != 0 { rect(memory, MARGIN_AT) } else { [if metric { 2500 } else { 1000 }; 4] };
    if flags & PSD_MARGINS != 0 && margins.iter().zip(least).any(|(&margin, least)| margin < least) {
        return fail(PDERR_INITFAILURE);
    }
    let mut setup = Setup { page: page_of(ctx, memory, blocks.0, wide).0, metric, margins };
    setup.fit();
    if flags & PSD_RETURNDEFAULT == 0 {
        let hook = if flags & PSD_ENABLEPAGESETUPHOOK != 0 { view.get_code(ctx, memory, 17) } else { 0 };
        let request = Request { wide, owner, flags, setup, least, hook, structure: psd };
        match ask(ctx, memory, &request) {
            Some(chosen) => setup = chosen,
            None => return 0,
        }
    }
    let Some((mode, names)) = give_blocks(ctx, memory, blocks, wide, setup.page, false) else {
        return fail(PDERR_INITFAILURE);
    };
    view.set(memory, 2, mode);
    view.set(memory, 3, names);
    view.set(memory, 4, flags);
    let (w, h) = setup.paper();
    for (at, values) in [(PAPER_AT, &[w, h][..]), (MIN_MARGIN_AT, &least), (MARGIN_AT, &setup.margins)] {
        for (index, &value) in values.iter().enumerate() {
            view.set(memory, at + index, value as u32);
        }
    }
    1
}

/// Ask for the printer's paper and orientation alone (the Print dialog's
/// Properties); None: cancelled.
pub fn ask_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, page: Page) -> Option<Page> {
    let setup = Setup { page, metric: true, margins: [0; 4] };
    let request = Request { wide: true, owner, flags: PSD_DISABLEMARGINS, setup, least: [0; 4], hook: 0, structure: 0 };
    ask(ctx, memory, &request).map(|setup| setup.page)
}

// ── The dialog ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
struct Request {
    wide: bool,
    owner: u32,
    flags: u32,
    setup: Setup,
    least: Margins,
    hook: u32,
    structure: u64,
}

/// A dialog up: what was asked, what it shows, what OK gave.
#[derive(Clone, Copy, Debug)]
struct State {
    request: Request,
    setup: Setup,
    chosen: Option<Setup>,
}

/// The Page Setup dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

fn forget(ctx: &ApiContext, dialog: u32) -> Option<State> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog)
}

fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Option<Setup> {
    let owner = owner_top(ctx, request.owner);
    let mut table = CONTROLS.to_vec();
    table.push(HELP);
    let dialog = build(ctx, memory, TITLE, CLIENT, &table, request.wide, owner);
    if dialog == 0 {
        return None;
    }
    let flags = request.flags;
    // The papers; one the printer has not is shown as its A4.
    let papers = item(ctx, dialog, CMB2);
    let list: Vec<(String, u64)> = PAPERS.iter().map(|&paper| (Page { paper, landscape: false }.form().to_string(), 0)).collect();
    fontdlg::fill(ctx, memory, papers, &list);
    let form = request.setup.page.form();
    fontdlg::select(ctx, memory, papers, list.iter().position(|(name, _)| name == form));
    check(ctx, memory, dialog, if request.setup.page.landscape { RAD2 } else { RAD1 }, true);
    let margins_off = flags & PSD_DISABLEMARGINS != 0;
    for id in EDGES {
        user::send(ctx, memory, item(ctx, dialog, id), EM_LIMITTEXT, 6, 0);
        set_shown(ctx, memory, dialog, id, margins_off, false);
    }
    for id in &EDGE_LABELS[1..] {
        set_shown(ctx, memory, dialog, *id, margins_off, false);
    }
    for id in [RAD1, RAD2] {
        set_shown(ctx, memory, dialog, id, flags & PSD_DISABLEORIENTATION != 0, false);
    }
    set_shown(ctx, memory, dialog, CMB2, flags & PSD_DISABLEPAPER != 0, false);
    set_shown(ctx, memory, dialog, PSH_HELP, false, flags & PSD_SHOWHELP == 0);
    show_margins(ctx, dialog, &request.setup);
    show_sample(ctx, memory, dialog, &request.setup);
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, State { request: *request, setup: request.setup, chosen: None });
    if !tell_hook(ctx, memory, dialog, request.hook, request.wide, CMB2, request.structure) {
        forget(ctx, dialog);
        return None;
    }
    let pressed = wait(ctx, memory, dialog, owner, CMB2);
    close(ctx, memory, dialog, owner);
    forget(ctx, dialog)?.chosen.filter(|_| pressed)
}

fn show_margins(ctx: &ApiContext, dialog: u32, setup: &Setup) {
    for (id, value) in EDGES.into_iter().zip(setup.margins) {
        set_text(ctx, dialog, id, &margin_text(value, setup.metric));
        let edit = item(ctx, dialog, id);
        user::invalidate(&mut ctx.shared.borrow_mut().gui, edit, None, true, false);
    }
}

/// The sample in the paper's proportions.
fn show_sample(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, setup: &Setup) {
    let (w, h) = setup.page.size_mm10();
    let longest = w.max(h).max(1);
    let (w, h) = (w * 130 / longest, h * 130 / longest);
    let (x, y, room_w, room_h) = SAMPLE;
    // SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, item(ctx, dialog, RCT1), 0, x + (room_w - w) / 2, y + (room_h - h) / 2, w, h, 0x14);
}

/// The margins as typed.
fn typed(ctx: &ApiContext, dialog: u32, metric: bool) -> Margins {
    EDGES.map(|id| parse_margin(&text_of(ctx, dialog, id), metric))
}

/// A message to a Page Setup dialog its hook did not take; None: not
/// one's, or nothing of its own.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32) -> Option<u32> {
    if msg != WM_COMMAND {
        return None;
    }
    let State { request, mut setup, .. } = with_state(ctx, dialog, |s| *s)?;
    let margins_off = request.flags & PSD_DISABLEMARGINS != 0;
    match (wparam & 0xFFFF, wparam >> 16) {
        (1, 0) => {
            if !margins_off {
                setup.margins = typed(ctx, dialog, setup.metric);
                if !setup.fits() || setup.margins.iter().zip(request.least).any(|(&margin, least)| margin < least) {
                    complain(ctx, memory, dialog, EDGES[0], TITLE, "These margins do not fit the page. Type other ones.");
                    return Some(0);
                }
            }
            with_state(ctx, dialog, |s| s.chosen = Some(setup));
            controls::end_dialog_with(ctx, dialog, 1);
        }
        (2, 0) => controls::end_dialog_with(ctx, dialog, 2),
        (RAD1 | RAD2, 0) => {
            if !margins_off {
                setup.margins = typed(ctx, dialog, setup.metric);
            }
            setup.turn(is_checked(ctx, memory, dialog, RAD2));
            changed(ctx, memory, dialog, setup, !margins_off);
        }
        (CMB2, CBN_SELCHANGE) => {
            if let Some(&paper) = fontdlg::selected(ctx, item(ctx, dialog, CMB2)).and_then(|index| PAPERS.get(index)) {
                setup.page.paper = paper;
                changed(ctx, memory, dialog, setup, false);
            }
        }
        (PSH_HELP, 0) if request.owner != 0 => help(ctx, memory, dialog, request.owner, request.structure),
        _ => {}
    }
    Some(0)
}

/// Another page: the sample, and the margins that turned with it.
fn changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, setup: Setup, margins: bool) {
    with_state(ctx, dialog, |s| s.setup = setup);
    if margins {
        show_margins(ctx, dialog, &setup);
    }
    show_sample(ctx, memory, dialog, &setup);
}

#[cfg(test)]
#[path = "pagesetup_tests.rs"]
mod tests;
