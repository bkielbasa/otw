//! COMDLG32's Font dialog: ChooseFontA/W (#2466), as Windows' behaves
//! (measured: `scripts/windows-oracle/font2466.c`, kept in
//! `testdata/font2466-windows.txt`).
//!
//! The dialog is a `#32770` window of real controls with Windows' ids, so
//! a hook or a program that subclasses them finds them: cmb1 the faces,
//! cmb2 the styles, cmb3 the sizes (simple combo boxes: an edit over a
//! list), cmb4 the colours and chx1/chx2 Strikeout and Underline (shown
//! with CF_EFFECTS), cmb5 the scripts, stc5 the sample, psh3 Apply (with
//! CF_APPLY), pshHelp (with CF_SHOWHELP), IDOK and IDCANCEL. What the
//! lists hold is `fontdlg_lists`; the controls' places `fontdlg_build`.
//!
//! * Without CF_INITTOLOGFONTSTRUCT no face is chosen, the style is
//!   Regular and the size 10, and lpLogFont is written so as the dialog
//!   comes up. With it the face is lfFaceName's (none when it is not
//!   listed), the style the nearest to lfWeight and lfItalic, the size
//!   |lfHeight| in points, the script lfCharSet's or the face's first.
//! * Another face keeps the style wanted (Bold Italic is Bold Oblique
//!   where the face has no italic), the size's text (unselected where the
//!   face has no such size) and the script when it has it.
//! * OK writes the LOGFONT (lfHeight -round(points * DPI / 72), lfItalic
//!   255, lfOutPrecision 3 or 1 for a raster font, lfClipPrecision 2,
//!   lfQuality 1), iPointSize in tenths, nFontType, rgbColors with
//!   CF_EFFECTS, the style's name with CF_USESTYLE, and answers TRUE. No
//!   face, style or size chosen does not keep it up: Flags gets
//!   CF_NOFACESEL, CF_NOSTYLESEL or CF_NOSIZESEL. A size that is no
//!   number or outside CF_LIMITSIZE's range, and with CF_FORCEFONTEXIST a
//!   typed face that is not listed, show a message and keep it up.
//! * A hook (CF_ENABLEHOOK) is the dialog's own procedure: WM_INITDIALOG
//!   with cmb1 and the CHOOSEFONT, every message first.
//!   WM_CHOOSEFONT_GETLOGFONT gives the font as it stands (0 when face,
//!   style and size are all chosen), WM_CHOOSEFONT_SETLOGFONT copies a
//!   LOGFONT into lpLogFont and picks its style, WM_CHOOSEFONT_SETFLAGS
//!   stores Flags and answers the old ones. pshHelp sends the owner
//!   HELPMSGSTRING with the dialog and the CHOOSEFONT.
//! * CF_ENABLETEMPLATE(HANDLE): the program's template is the dialog,
//!   its controls found by the same ids.
//!
//! Not as Windows: the combo boxes are not owner-drawn (the lists show
//! plain text, the colours no swatch), stc5 itself shows the sample (on
//! Windows it is hidden and the dialog paints in its place), and the
//! sample's text is OTW's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::controls::{self, DialogTemplate};
use crate::win32::fontdlg_lists::{self as lists, FaceInfo, Family, Style, CF_LIMITSIZE};
use crate::win32::gdi::{GdiObject, LogFont};
use crate::win32::x64::{Layout, View, F};
use crate::win32::{filedlg, unicode, user, ApiContext, GuestMemory};

pub const CF_SHOWHELP: u32 = 0x4;
pub const CF_ENABLEHOOK: u32 = 0x8;
pub const CF_ENABLETEMPLATE: u32 = 0x10;
pub const CF_ENABLETEMPLATEHANDLE: u32 = 0x20;
pub const CF_INITTOLOGFONTSTRUCT: u32 = 0x40;
pub const CF_USESTYLE: u32 = 0x80;
pub const CF_EFFECTS: u32 = 0x100;
pub const CF_APPLY: u32 = 0x200;
pub const CF_FORCEFONTEXIST: u32 = 0x1_0000;
pub const CF_NOFACESEL: u32 = 0x8_0000;
pub const CF_NOSTYLESEL: u32 = 0x10_0000;
pub const CF_NOSIZESEL: u32 = 0x20_0000;
pub const CF_NOSCRIPTSEL: u32 = 0x80_0000;

const CDERR_STRUCTSIZE: u32 = 0x0001;
const CDERR_FINDRESFAILURE: u32 = 0x0006;
const CDERR_LOCKRESFAILURE: u32 = 0x0008;
const CDERR_NOHOOK: u32 = 0x000B;
const CFERR_MAXLESSTHANMIN: u32 = 0x2002;

/// The controls' ids (dlgs.h's names).
pub const CMB1: u32 = 0x470;
pub const CMB2: u32 = 0x471;
pub const CMB3: u32 = 0x472;
pub const CMB4: u32 = 0x473;
pub const CMB5: u32 = 0x474;
pub const CHX1: u32 = 0x410;
pub const CHX2: u32 = 0x411;
pub const GRP1: u32 = 0x430;
pub const STC4: u32 = 0x443;
pub const STC5: u32 = 0x444;
pub const PSH3: u32 = 0x402;
pub const PSH_HELP: u32 = 0x40E;

pub const WM_CHOOSEFONT_GETLOGFONT: u32 = 0x0401;
pub const WM_CHOOSEFONT_SETLOGFONT: u32 = 0x0465;
pub const WM_CHOOSEFONT_SETFLAGS: u32 = 0x0466;

const HELPMSGSTRING: &str = "commdlg_help";
const CB_SETCURSEL: u32 = 0x014E;
const CBN_SELCHANGE: u32 = 1;
const CBN_EDITCHANGE: u32 = 5;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const WM_SETFONT: u32 = 0x0030;
const EM_SETSEL: u32 = 0x00B1;

/// What the sample says.
const SAMPLE: &str = "Abc Xyz 0123";

/// CHOOSEFONT: lStructSize, hwndOwner, hDC, lpLogFont, iPointSize, Flags,
/// rgbColors, lCustData, lpfnHook, lpTemplateName, hInstance, lpszStyle,
/// nFontType (a WORD and its padding), nSizeMin, nSizeMax: 60 bytes, 104
/// in a 64-bit process.
pub const CHOOSEFONT: Layout = Layout::sized(&[F::D, F::P, F::P, F::P, F::D, F::D, F::D, F::P, F::P, F::P, F::P, F::P, F::W, F::W, F::D, F::D]);

/// A LOGFONT's fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Font {
    pub height: i32,
    pub width: i32,
    pub escapement: i32,
    pub orientation: i32,
    pub weight: i32,
    pub italic: u8,
    pub underline: u8,
    pub strike: u8,
    pub charset: u8,
    pub out_precision: u8,
    pub clip_precision: u8,
    pub quality: u8,
    pub pitch: u8,
    pub face: String,
}

/// The LOGFONTW (92 bytes) or LOGFONTA (60) at `va`.
pub fn read_font(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<Font> {
    let head = memory.read_bytes_at(va, 28)?;
    let int = |at: usize| i32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let face = if wide {
        let bytes = memory.read_bytes_at(va + 28, 64)?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes = memory.read_bytes_at(va + 28, 32)?;
        unicode::ansi_to_string(&bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())])
    };
    Some(Font {
        height: int(0),
        width: int(4),
        escapement: int(8),
        orientation: int(12),
        weight: int(16),
        italic: head[20],
        underline: head[21],
        strike: head[22],
        charset: head[23],
        out_precision: head[24],
        clip_precision: head[25],
        quality: head[26],
        pitch: head[27],
        face,
    })
}

/// Write `font` at `va`: a LOGFONTW whole; a LOGFONTA's fields and its
/// face up to its NUL (as Windows' ANSI dialog copies it).
pub fn put_font(memory: &mut dyn GuestMemory, va: u64, font: &Font, wide: bool) {
    let mut bytes = Vec::with_capacity(92);
    for value in [font.height, font.width, font.escapement, font.orientation, font.weight] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[font.italic, font.underline, font.strike, font.charset, font.out_precision, font.clip_precision, font.quality, font.pitch]);
    if wide {
        let mut units: Vec<u16> = font.face.encode_utf16().take(31).collect();
        units.resize(32, 0);
        bytes.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    } else {
        let mut face = unicode::string_to_ansi(&font.face);
        face.truncate(31);
        bytes.extend_from_slice(&face);
        bytes.push(0);
    }
    let _ = memory.write_bytes_at(va, &bytes);
}

/// What a caller asks of the dialog.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub wide: bool,
    pub owner: u32,
    pub flags: u32,
    /// lpLogFont's font as the dialog comes up.
    pub font: Option<Font>,
    pub colour: u32,
    /// lpszStyle's text (CF_USESTYLE).
    pub style: Option<String>,
    /// nSizeMin and nSizeMax (CF_LIMITSIZE).
    pub limits: (i32, i32),
    pub hook: u32,
    /// lpTemplateName, or with CF_ENABLETEMPLATEHANDLE the template.
    pub template: u64,
    pub instance: u32,
    /// The CHOOSEFONT and its LOGFONT in the program's memory (0: a
    /// caller of OTW's own).
    pub cf: u64,
    pub lf: u64,
}

/// What was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub font: Font,
    /// iPointSize: tenths of a point.
    pub tenths: i32,
    pub font_type: u16,
    /// rgbColors (with CF_EFFECTS).
    pub colour: Option<u32>,
    /// Flags' CF_NOFACESEL, CF_NOSTYLESEL and CF_NOSIZESEL to add.
    pub flags: u32,
    /// The style's name ("" for none).
    pub style: String,
}

/// A dialog up.
#[derive(Clone, Debug, Default)]
struct State {
    wide: bool,
    flags: u32,
    owner: u32,
    limits: (i32, i32),
    cf: u64,
    lf: u64,
    families: Vec<Family>,
    /// What the face chosen offers (the lists of cmb2, cmb3 and cmb5).
    info: FaceInfo,
    /// The style wanted: lfWeight and italic. A face without it shows
    /// its nearest and the next face this one again.
    want: (i32, bool),
    colours: Vec<(u32, String)>,
    /// The sample's font (a GDI object of the dialog's).
    sample_font: u32,
    chosen: Option<Choice>,
}

/// The Font dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

/// Whether `hwnd` is a Font dialog.
pub fn is_font_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<Dialogs>().is_some_and(|d| d.0.contains_key(&hwnd))
}

// ── CHOOSEFONT in and out ────────────────────────────────────────────────

/// ChooseFontA/W: the CHOOSEFONT at `cf` (in the process's layout, at a
/// whole address: a 64-bit program's, its LOGFONT and its style's buffer
/// may be above 4 GiB) shown as a dialog; TRUE and the font written
/// back, or FALSE (CommDlgExtendedError says why, 0 when cancelled).
pub fn choose_font_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u64, wide: bool) -> u32 {
    filedlg::set_extended_error(ctx, 0);
    let view = View::new_at(memory, &CHOOSEFONT, cf);
    let fail = |code: u32| {
        filedlg::set_extended_error(ctx, code);
        0
    };
    if view.get32(memory, 0) != CHOOSEFONT.size(memory.ptr_size() == 8) {
        return fail(CDERR_STRUCTSIZE);
    }
    let flags = view.get32(memory, 5);
    if flags & CF_ENABLEHOOK != 0 && view.get(memory, 8) == 0 {
        return fail(CDERR_NOHOOK);
    }
    // (A 64-bit program's hook above 4 GiB is called through a thunk.)
    let hook = if flags & CF_ENABLEHOOK != 0 { view.get_code(ctx, memory, 8) } else { 0 };
    let lf = view.get(memory, 3);
    let style_at = view.get(memory, 11);
    let style = (flags & CF_USESTYLE != 0 && style_at != 0).then(|| {
        if wide {
            String::from_utf16_lossy(&unicode::read_wstr_at(memory, style_at))
        } else {
            unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, style_at))
        }
    });
    let request = Request {
        wide,
        owner: view.get32(memory, 1),
        flags,
        font: if lf != 0 { read_font(memory, lf, wide) } else { None },
        colour: view.get32(memory, 6),
        style,
        limits: (view.get32(memory, 14) as i32, view.get32(memory, 15) as i32),
        hook,
        template: view.get(memory, if flags & CF_ENABLETEMPLATEHANDLE != 0 { 10 } else { 9 }),
        instance: view.get32(memory, 10),
        cf,
        lf,
    };
    let Some(choice) = run(ctx, memory, &request) else {
        return 0;
    };
    if lf != 0 {
        put_font(memory, lf, &choice.font, wide);
    }
    view.set(memory, 4, choice.tenths as u32);
    // (Flags as they are by now: WM_CHOOSEFONT_SETFLAGS stored its own.)
    let flags = view.get32(memory, 5);
    view.set(memory, 5, flags | choice.flags);
    if let Some(colour) = choice.colour {
        view.set(memory, 6, colour);
    }
    view.set(memory, 12, u32::from(choice.font_type));
    if flags & CF_USESTYLE != 0 && style_at != 0 {
        if wide {
            unicode::write_wide_at(memory, style_at, &choice.style.encode_utf16().collect::<Vec<u16>>(), true);
        } else {
            let _ = memory.write_bytes_at(style_at, &[unicode::string_to_ansi(&choice.style), vec![0]].concat());
        }
    }
    1
}

/// Show the dialog for `request` and wait for the user: what was chosen,
/// or None (cancelled, no one to ask, or it failed: CommDlgExtendedError
/// says why).
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Option<Choice> {
    let owner_top = if request.owner != 0 { user::owner_top(ctx, request.owner) } else { ctx.shared.borrow().gui.active_hwnd };
    // (What is wrong with the request is said with no one to ask too.)
    let dialog = open(ctx, memory, request, owner_top)?;
    if !user::interactive(ctx, memory) {
        finish(ctx, dialog);
        user::destroy_window(ctx, memory, dialog);
        return None;
    }
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    user::show_window(ctx, memory, dialog, 5);
    // The faces have the focus, the face's name selected.
    let faces = item(ctx, dialog, CMB1);
    let edit = edit_of(ctx, faces);
    user::set_focus(ctx, memory, if edit != 0 { edit } else { faces });
    if edit != 0 {
        user::send(ctx, memory, edit, EM_SETSEL, 0, u32::MAX);
    }
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    let choice = finish(ctx, dialog);
    if !memory.stopping() {
        user::destroy_window(ctx, memory, dialog);
        if owner_top != 0 && user::is_window(ctx, owner_top) {
            user::activate(ctx, memory, owner_top, 1);
        }
    }
    choice.filter(|_| result == 1)
}

/// The dialog's outcome, its state let go.
pub fn finish(ctx: &ApiContext, dialog: u32) -> Option<Choice> {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.gui.ext.get_mut::<Dialogs>().0.remove(&dialog)?;
    shared.gdi.objects.remove(&state.sample_font);
    state.chosen
}

/// The program's template (CF_ENABLETEMPLATE: lpTemplateName in
/// hInstance; CF_ENABLETEMPLATEHANDLE: hInstance is the template), None
/// without either; Err with CommDlgExtendedError's code.
fn program_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request) -> Result<Option<DialogTemplate>, u32> {
    if request.flags & CF_ENABLETEMPLATEHANDLE != 0 {
        if request.template == 0 {
            return Err(CDERR_LOCKRESFAILURE);
        }
        return controls::parse_template_at(memory, request.template).map(Some).ok_or(CDERR_LOCKRESFAILURE);
    }
    if request.flags & CF_ENABLETEMPLATE == 0 {
        return Ok(None);
    }
    let name = if request.template < 0x10000 {
        user::ResName::Id(request.template as u32)
    } else if request.wide {
        let text = String::from_utf16_lossy(&unicode::read_wstr_at(memory, request.template));
        match text.strip_prefix('#').and_then(|id| id.parse().ok()) {
            Some(id) => user::ResName::Id(id),
            None => user::ResName::Name(text.to_ascii_uppercase()),
        }
    } else {
        user::res_name_at(memory, request.template)
    };
    let (va, _) = user::find_resource_any(ctx, memory, request.instance, &user::ResName::Id(5), &name).ok_or(CDERR_FINDRESFAILURE)?;
    controls::parse_template(memory, va).map(Some).ok_or(CDERR_LOCKRESFAILURE)
}

/// Make the dialog for `request`, its lists filled and its controls set
/// as it comes up, and tell its hook (WM_INITDIALOG). None when the
/// request is wrong (CommDlgExtendedError says how).
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, owner_top: u32) -> Option<u32> {
    let fail = |code: u32| {
        filedlg::set_extended_error(ctx, code);
        None
    };
    let template = match program_template(ctx, memory, request) {
        Ok(template) => template,
        Err(code) => return fail(code),
    };
    if request.flags & CF_LIMITSIZE != 0 && request.limits.1 < request.limits.0 {
        return fail(CFERR_MAXLESSTHANMIN);
    }
    let dialog = match template {
        Some(template) => crate::win32::fontdlg_build::from_template(ctx, memory, request, template, owner_top),
        None => crate::win32::fontdlg_build::standard(ctx, memory, request.wide, owner_top),
    };
    if dialog == 0 {
        return None;
    }
    let state = State { wide: request.wide, flags: request.flags, owner: request.owner, limits: request.limits, cf: request.cf, lf: request.lf, ..State::default() };
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    set_up(ctx, memory, dialog, request);
    if request.hook != 0 {
        // The hook is the dialog's own procedure, told of it with
        // WM_INITDIALOG (wParam cmb1, lParam the CHOOSEFONT whole).
        if request.wide {
            unicode::mark_unicode(ctx, request.hook);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            let x64 = shared.x64;
            if let Some(w) = shared.gui.window_mut(dialog) {
                w.dlg_proc = request.hook;
                if !x64 && w.extra.len() >= 8 {
                    w.extra[4..8].copy_from_slice(&request.hook.to_le_bytes());
                }
            }
        }
        let faces = item(ctx, dialog, CMB1);
        let whole = [u64::from(user::WM_INITDIALOG), u64::from(faces), request.cf];
        crate::win32::x64::as_call(ctx, &whole, || user::send(ctx, memory, dialog, user::WM_INITDIALOG, faces, request.cf as u32));
        if !user::is_window(ctx, dialog) {
            finish(ctx, dialog);
            return None;
        }
    }
    refresh_sample(ctx, memory, dialog);
    Some(dialog)
}

// ── The controls ─────────────────────────────────────────────────────────

fn item(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    controls::dialog_item_of(ctx, dialog, id)
}

/// A combo box's edit (0: it has none).
fn edit_of(ctx: &ApiContext, combo: u32) -> u32 {
    ctx.shared.borrow().gui.window(combo).map_or(0, |w| w.control.combo_edit)
}

/// The index selected in a combo box's list.
pub(super) fn selected(ctx: &ApiContext, combo: u32) -> Option<usize> {
    if combo == 0 {
        return None;
    }
    let list = controls::list_of(ctx, combo);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(list)?;
    usize::try_from(window.control.selected).ok().filter(|i| *i < window.control.items.len())
}

/// A combo box's list anew, nothing selected, its field empty.
pub(super) fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, combo: u32, items: &[(String, u64)]) {
    if combo == 0 {
        return;
    }
    let list = controls::list_of(ctx, combo);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.control.items = items.iter().map(|(text, data)| controls::list_item(text.encode_utf16().collect(), *data)).collect();
    }
    select(ctx, memory, combo, None);
}

pub(super) fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, combo: u32, index: Option<usize>) {
    if combo != 0 {
        user::send(ctx, memory, combo, CB_SETCURSEL, index.map_or(u32::MAX, |i| i as u32), 0);
        user::invalidate(&mut ctx.shared.borrow_mut().gui, combo, None, true, false);
    }
}

/// What a combo box's field says.
fn text(ctx: &ApiContext, combo: u32) -> String {
    let edit = edit_of(ctx, combo);
    let index = selected(ctx, combo);
    let list = controls::list_of(ctx, combo);
    let shared = ctx.shared.borrow();
    if edit != 0 {
        return shared.gui.window(edit).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default();
    }
    index.and_then(|i| shared.gui.window(list).and_then(|w| w.control.items.get(i).map(|item| String::from_utf16_lossy(&controls::item_units(item))))).unwrap_or_default()
}

/// Put `text` in a combo box's field, its list's selection as it is.
fn set_text(ctx: &ApiContext, combo: u32, text: &str) {
    let edit = edit_of(ctx, combo);
    if edit != 0 {
        controls::edit_set_text(ctx, edit, text.encode_utf16().collect());
        user::invalidate(&mut ctx.shared.borrow_mut().gui, edit, None, true, false);
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn dpi(ctx: &ApiContext) -> i32 {
    user::frame_metrics(&ctx.shared.borrow().gui).dpi as i32
}

/// The style of `styles` nearest to a weight and italic wanted: among
/// those as italic, the nearest weight (the lighter of two as near).
fn nearest(styles: &[Style], (weight, italic): (i32, bool)) -> Option<usize> {
    let weight = if weight == 0 { 400 } else { weight };
    styles.iter().enumerate().filter(|(_, style)| style.italic == italic).min_by_key(|(_, style)| (style.weight - weight).abs()).map(|(index, _)| index)
}

/// Show or hide a control, enabled as it is shown.
fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, shown: bool) {
    let hwnd = item(ctx, dialog, id);
    if hwnd != 0 {
        user::enable_window(ctx, memory, hwnd, shown);
        user::show_window(ctx, memory, hwnd, if shown { 5 } else { 0 });
    }
}

/// The dialog as it comes up: the faces, the colours, what lpLogFont and
/// Flags choose, the controls Flags show.
fn set_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, request: &Request) {
    let flags = request.flags;
    let effects = flags & CF_EFFECTS != 0;
    for id in [GRP1, CHX1, CHX2, STC4, CMB4] {
        show(ctx, memory, dialog, id, effects);
    }
    show(ctx, memory, dialog, PSH3, flags & CF_APPLY != 0);
    show(ctx, memory, dialog, PSH_HELP, flags & CF_SHOWHELP != 0);
    let sample = item(ctx, dialog, STC5);
    if sample != 0 {
        let empty = ctx.shared.borrow().gui.window(sample).is_some_and(|w| w.title.is_empty());
        if empty {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(sample) {
                w.title = SAMPLE.into();
                w.text = SAMPLE.as_bytes().to_vec();
            }
        }
        user::show_window(ctx, memory, sample, 5);
    }

    let given = request.font.clone().filter(|_| flags & CF_INITTOLOGFONTSTRUCT != 0);
    let families = lists::families(ctx, flags, request.font.as_ref().map_or(0, |font| font.charset));
    let names: Vec<(String, u64)> = families.iter().map(|family| (family.name.clone(), 0)).collect();
    fill(ctx, memory, item(ctx, dialog, CMB1), &names);
    let face = given.as_ref().filter(|_| flags & CF_NOFACESEL == 0).and_then(|font| families.iter().position(|family| same(&family.name, &font.face)));
    let want = given.as_ref().map_or((400, false), |font| (font.weight, font.italic != 0));
    with_state(ctx, dialog, |s| {
        s.families = families;
        s.want = want;
    });
    select(ctx, memory, item(ctx, dialog, CMB1), face);

    if effects {
        let mut colours: Vec<(u32, String)> = lists::COLOURS.iter().map(|(colour, name)| (*colour, name.to_string())).collect();
        let colour = request.colour & 0xFF_FFFF;
        let index = colours.iter().position(|(c, _)| *c == colour).unwrap_or_else(|| {
            colours.push((colour, "Custom".into()));
            colours.len() - 1
        });
        let items: Vec<(String, u64)> = colours.iter().map(|(colour, name)| (name.clone(), u64::from(*colour))).collect();
        fill(ctx, memory, item(ctx, dialog, CMB4), &items);
        select(ctx, memory, item(ctx, dialog, CMB4), Some(index));
        with_state(ctx, dialog, |s| s.colours = colours);
        if let Some(font) = &given {
            for (id, on) in [(CHX1, font.strike), (CHX2, font.underline)] {
                user::send(ctx, memory, item(ctx, dialog, id), BM_SETCHECK, u32::from(on != 0), 0);
            }
        }
    }

    // The size: lfHeight's in points (none for 0), else 10.
    let size = match &given {
        _ if flags & CF_NOSIZESEL != 0 => String::new(),
        Some(font) if font.height == 0 => String::new(),
        Some(font) => lists::mul_div(font.height.abs(), 72, dpi(ctx)).to_string(),
        None => "10".into(),
    };
    face_lists(ctx, memory, dialog, face, &size, given.as_ref().map(|font| font.charset));
    let styles = with_state(ctx, dialog, |s| s.info.styles.clone()).unwrap_or_default();
    let style = if flags & CF_USESTYLE != 0 {
        request.style.as_ref().and_then(|name| styles.iter().position(|style| same(&style.name, name)))
    } else if flags & CF_NOSTYLESEL != 0 {
        None
    } else {
        nearest(&styles, want)
    };
    select(ctx, memory, item(ctx, dialog, CMB2), style);
    if let (Some(index), true) = (style, flags & CF_USESTYLE != 0) {
        with_state(ctx, dialog, |s| s.want = (styles[index].weight, styles[index].italic));
    }
    // Without CF_INITTOLOGFONTSTRUCT lpLogFont says what the dialog
    // shows from the start.
    if given.is_none() && request.lf != 0 {
        if let Some(now) = current(ctx, memory, dialog) {
            put_font(memory, request.lf, &now.font, request.wide);
        }
    }
}

/// The lists of the face `face` (none: the plain styles and sizes, no
/// script), the size's text `size` kept (selected where the face has
/// it), the script `charset` when the face has it, else its first.
fn face_lists(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, face: Option<usize>, size: &str, charset: Option<u8>) {
    let Some((flags, limits, family)) = with_state(ctx, dialog, |s| (s.flags, s.limits, face.and_then(|i| s.families.get(i).cloned()))) else {
        return;
    };
    let mut info = match &family {
        Some(family) => lists::face_info(ctx, family, flags, limits, dpi(ctx)),
        None => FaceInfo { styles: lists::plain_styles(), sizes: lists::limited(&lists::SIZES, flags, limits), scripts: Vec::new() },
    };
    if flags & CF_NOSCRIPTSEL != 0 {
        info.scripts.truncate(1);
    }
    let plain = |texts: Vec<String>| texts.into_iter().map(|text| (text, 0)).collect::<Vec<(String, u64)>>();
    fill(ctx, memory, item(ctx, dialog, CMB2), &plain(info.styles.iter().map(|style| style.name.clone()).collect()));
    let sizes = item(ctx, dialog, CMB3);
    fill(ctx, memory, sizes, &plain(info.sizes.iter().map(|size| size.to_string()).collect()));
    match info.sizes.iter().position(|points| points.to_string() == size.trim()) {
        Some(index) => select(ctx, memory, sizes, Some(index)),
        None => set_text(ctx, sizes, size),
    }
    let scripts = item(ctx, dialog, CMB5);
    fill(ctx, memory, scripts, &info.scripts.iter().map(|(charset, name)| (name.clone(), u64::from(*charset))).collect::<Vec<_>>());
    if flags & CF_NOSCRIPTSEL == 0 && !info.scripts.is_empty() {
        let index = charset.and_then(|charset| info.scripts.iter().position(|(c, _)| *c == charset)).unwrap_or(0);
        select(ctx, memory, scripts, Some(index));
    }
    with_state(ctx, dialog, |s| s.info = info);
}

/// The size the size's field says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    Empty,
    Points(i32),
    /// No number.
    Bad,
}

fn size_of(text: &str) -> Size {
    let text = text.trim();
    if text.is_empty() {
        Size::Empty
    } else if text.len() <= 6 && text.bytes().all(|b| b.is_ascii_digit()) {
        Size::Points(text.parse().unwrap_or(0))
    } else {
        Size::Bad
    }
}

/// The font the dialog shows now.
struct Now {
    font: Font,
    /// A face is selected, and the field says its name.
    family: Option<Family>,
    face_typed: String,
    face_ok: bool,
    style: Option<Style>,
    size: Size,
    colour: Option<u32>,
}

impl Now {
    /// Face, style and size are all chosen.
    fn whole(&self) -> bool {
        self.face_ok && self.style.is_some() && matches!(self.size, Size::Points(points) if points > 0)
    }

    fn tenths(&self) -> i32 {
        match self.size {
            Size::Points(points) => points.saturating_mul(10),
            _ => 100,
        }
    }

    /// nFontType: SCREEN_FONTTYPE and PRINTER_FONTTYPE of a face chosen,
    /// the style's REGULAR, BOLD or ITALIC bits, SIMULATED_FONTTYPE, and
    /// the face's RASTER or TRUETYPE bit.
    fn font_type(&self) -> u16 {
        let (bold, italic) = self.style.as_ref().map_or((self.font.weight >= 600, self.font.italic != 0), |style| (style.bold(), style.italic));
        let mut kind = match (bold, italic) {
            (true, true) => 0x300,
            (true, false) => 0x100,
            (false, true) => 0x200,
            (false, false) => 0x400,
        };
        if let Some(family) = &self.family {
            kind |= 0x6000 | (family.kind & 5) as u16;
        }
        if self.style.as_ref().is_some_and(|style| style.simulated) {
            kind |= 0x8000;
        }
        kind
    }
}

fn current(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) -> Option<Now> {
    let (flags, families, info) = with_state(ctx, dialog, |s| (s.flags, s.families.clone(), s.info.clone()))?;
    let faces = item(ctx, dialog, CMB1);
    let family = selected(ctx, faces).and_then(|index| families.get(index).cloned());
    let face_typed = text(ctx, faces).trim().to_string();
    let face_ok = family.as_ref().is_some_and(|family| same(&family.name, &face_typed));
    let style = selected(ctx, item(ctx, dialog, CMB2)).and_then(|index| info.styles.get(index).cloned());
    let size = size_of(&text(ctx, item(ctx, dialog, CMB3)));
    let points = match size {
        Size::Points(points) if points > 0 => points,
        _ => 10,
    };
    let charset = match selected(ctx, item(ctx, dialog, CMB5)).and_then(|index| info.scripts.get(index)) {
        Some((charset, _)) => *charset,
        None if family.is_some() && flags & CF_NOSCRIPTSEL != 0 => 1,
        None => 0,
    };
    let effects = flags & CF_EFFECTS != 0;
    let checked = |memory: &mut dyn GuestMemory, id: u32| u8::from(effects && user::send(ctx, memory, item(ctx, dialog, id), BM_GETCHECK, 0, 0) == 1);
    let colour = if effects { selected(ctx, item(ctx, dialog, CMB4)).and_then(|index| with_state(ctx, dialog, |s| s.colours.get(index).map(|c| c.0)).flatten()) } else { None };
    // (With no face the style's italic is the caller's own 1, weight
    // and italic the ones wanted.)
    let (weight, italic) = match (&style, &family) {
        (Some(style), Some(_)) => (style.weight, if style.italic { 255 } else { 0 }),
        (Some(style), None) => (style.weight, u8::from(style.italic)),
        (None, _) => (400, 0),
    };
    let font = Font {
        height: -lists::mul_div(points, dpi(ctx), 72),
        weight,
        italic,
        underline: checked(memory, CHX2),
        strike: checked(memory, CHX1),
        charset,
        out_precision: family.as_ref().map_or(0, |family| if family.kind == 1 { 1 } else { 3 }),
        clip_precision: if family.is_some() { 2 } else { 0 },
        quality: u8::from(family.is_some()),
        pitch: family.as_ref().map_or(0, |family| family.pitch),
        face: family.as_ref().map_or(String::new(), |family| family.name.clone()),
        ..Font::default()
    };
    Some(Now { font, family, face_typed, face_ok, style, size, colour })
}

/// The sample in the font the dialog shows now.
fn refresh_sample(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let sample = item(ctx, dialog, STC5);
    let Some(now) = current(ctx, memory, dialog) else { return };
    if sample == 0 {
        return;
    }
    let font = LogFont {
        height: now.font.height,
        width: 0,
        escapement: 0,
        weight: now.font.weight,
        italic: now.font.italic != 0,
        underline: now.font.underline != 0,
        strike: now.font.strike != 0,
        charset: if now.family.is_some() { now.font.charset } else { 1 },
        pitch: now.font.pitch,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: if now.family.is_some() { unicode::string_to_ansi(&now.font.face) } else { b"MS Shell Dlg 2".to_vec() },
    };
    let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(font));
    let old = with_state(ctx, dialog, |s| std::mem::replace(&mut s.sample_font, handle)).unwrap_or(0);
    user::send(ctx, memory, sample, WM_SETFONT, handle, 1);
    if old != 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&old);
    }
    user::invalidate(&mut ctx.shared.borrow_mut().gui, sample, None, true, false);
}

/// WM_CTLCOLORSTATIC of the dialog: the sample's text is in the colour
/// chosen (with CF_EFFECTS).
pub fn colour_sample(ctx: &ApiContext, dialog: u32, hdc: u32, control: u32) {
    if control == 0 || control != item(ctx, dialog, STC5) {
        return;
    }
    let colour = selected(ctx, item(ctx, dialog, CMB4)).and_then(|index| with_state(ctx, dialog, |s| if s.flags & CF_EFFECTS != 0 { s.colours.get(index).map(|c| c.0) } else { None }).flatten());
    if let Some(colour) = colour {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.text_color = colour;
        }
    }
}

// ── What the user and the hook do ────────────────────────────────────────

/// A WM_COMMAND to the dialog from one of its controls.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) {
    match (id, code) {
        (1, _) => accept(ctx, memory, dialog),
        (2, _) => controls::end_dialog_with(ctx, dialog, 2),
        (CMB1, CBN_SELCHANGE) => face_changed(ctx, memory, dialog),
        (CMB1, CBN_EDITCHANGE) => {
            // A listed face's name typed whole chooses it.
            let faces = item(ctx, dialog, CMB1);
            let typed = text(ctx, faces).trim().to_string();
            let found = with_state(ctx, dialog, |s| s.families.iter().position(|family| same(&family.name, &typed))).flatten();
            if let Some(index) = found.filter(|index| selected(ctx, faces) != Some(*index)) {
                let list = controls::list_of(ctx, faces);
                if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
                    window.control.selected = index as i32;
                }
                user::invalidate(&mut ctx.shared.borrow_mut().gui, list, None, true, false);
                face_changed(ctx, memory, dialog);
            }
        }
        (CMB2, CBN_SELCHANGE) => {
            let picked = selected(ctx, item(ctx, dialog, CMB2));
            with_state(ctx, dialog, |s| {
                if let Some(style) = picked.and_then(|index| s.info.styles.get(index)) {
                    s.want = (style.weight, style.italic);
                }
            });
            refresh_sample(ctx, memory, dialog);
        }
        (CMB3, CBN_SELCHANGE) => {
            // (The field says the size picked by now.)
            let sizes = item(ctx, dialog, CMB3);
            let picked = selected(ctx, sizes).and_then(|index| with_state(ctx, dialog, |s| s.info.sizes.get(index).copied()).flatten());
            if let Some(points) = picked {
                set_text(ctx, sizes, &points.to_string());
            }
            refresh_sample(ctx, memory, dialog);
        }
        (CMB3, CBN_EDITCHANGE) | (CMB4 | CMB5, CBN_SELCHANGE) | (CHX1 | CHX2, 0) => refresh_sample(ctx, memory, dialog),
        (PSH_HELP, _) => {
            // HELPMSGSTRING to the owner: the dialog, the CHOOSEFONT.
            if let Some((owner, cf)) = with_state(ctx, dialog, |s| (s.owner, s.cf)).filter(|(owner, _)| *owner != 0) {
                let message = user::register_message(ctx, HELPMSGSTRING);
                crate::win32::x64::as_call(ctx, &[u64::from(message), u64::from(dialog), cf], || user::send(ctx, memory, owner, message, dialog, cf as u32));
            }
        }
        _ => {}
    }
}

/// Another face was picked: its lists, the style wanted (its nearest,
/// else its first), the size's text and the script kept.
fn face_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let faces = item(ctx, dialog, CMB1);
    let face = selected(ctx, faces);
    let Some((name, want, flags)) = with_state(ctx, dialog, |s| (face.and_then(|i| s.families.get(i)).map(|f| f.name.clone()), s.want, s.flags)) else {
        return;
    };
    if let Some(name) = &name {
        if !same(name, text(ctx, faces).trim()) {
            set_text(ctx, faces, name);
        }
    }
    let size = text(ctx, item(ctx, dialog, CMB3));
    let charset = current(ctx, memory, dialog).map(|now| now.font.charset);
    let had_style = selected(ctx, item(ctx, dialog, CMB2)).is_some();
    face_lists(ctx, memory, dialog, face, &size, charset);
    let styles = with_state(ctx, dialog, |s| s.info.styles.clone()).unwrap_or_default();
    if had_style || flags & CF_NOSTYLESEL == 0 {
        let index = nearest(&styles, want).or(if styles.is_empty() { None } else { Some(0) });
        select(ctx, memory, item(ctx, dialog, CMB2), index);
    }
    refresh_sample(ctx, memory, dialog);
}

/// OK: the font chosen, unless the size or (CF_FORCEFONTEXIST) the face
/// typed is wrong: a message says so and the dialog stays.
fn accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some((flags, limits)) = with_state(ctx, dialog, |s| (s.flags, s.limits)) else { return };
    let Some(now) = current(ctx, memory, dialog) else { return };
    let complaint = match now.size {
        Size::Bad => Some("Size must be a number.".to_string()),
        Size::Points(points) if flags & CF_LIMITSIZE != 0 && !(limits.0..=limits.1).contains(&points) => Some(format!("Size must be between {} and {} points.", limits.0, limits.1)),
        _ if !now.face_ok && !now.face_typed.is_empty() && flags & CF_FORCEFONTEXIST != 0 => Some("There is no font with that name.\nChoose a font from the list of fonts.".to_string()),
        _ => None,
    };
    if let Some(text) = complaint {
        controls::message_box_text(ctx, memory, dialog, &text, "Font", 0x30);
        return;
    }
    let mut missing = 0;
    if !now.face_ok {
        missing |= CF_NOFACESEL;
    }
    if now.style.is_none() {
        missing |= CF_NOSTYLESEL;
    }
    if !matches!(now.size, Size::Points(points) if points > 0) {
        missing |= CF_NOSIZESEL;
    }
    let choice = Choice { tenths: now.tenths(), font_type: now.font_type(), colour: now.colour, flags: missing, style: now.style.as_ref().map_or(String::new(), |style| style.name.clone()), font: now.font };
    with_state(ctx, dialog, |s| s.chosen = Some(choice));
    controls::end_dialog_with(ctx, dialog, 1);
}

/// WM_CHOOSEFONT_GETLOGFONT, WM_CHOOSEFONT_SETLOGFONT and
/// WM_CHOOSEFONT_SETFLAGS to the dialog; `lparam` whole.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, lparam: u64) -> u32 {
    let Some((wide, lf, cf)) = with_state(ctx, dialog, |s| (s.wide, s.lf, s.cf)) else { return 0 };
    match msg {
        WM_CHOOSEFONT_GETLOGFONT => {
            let Some(now) = current(ctx, memory, dialog) else { return 0 };
            if lparam != 0 {
                put_font(memory, lparam, &now.font, wide);
            }
            u32::from(!now.whole())
        }
        WM_CHOOSEFONT_SETLOGFONT => {
            // The LOGFONT goes into lpLogFont as it is, and its weight
            // and italic pick the style; face and size stay.
            let Some(font) = read_font(memory, lparam, wide) else { return 0 };
            if lf != 0 && lf != lparam {
                if let Some(bytes) = memory.read_bytes_at(lparam, if wide { 92 } else { 60 }) {
                    let _ = memory.write_bytes_at(lf, &bytes);
                }
            }
            let want = (font.weight, font.italic != 0);
            let styles = with_state(ctx, dialog, |s| {
                s.want = want;
                s.info.styles.clone()
            })
            .unwrap_or_default();
            if let Some(index) = nearest(&styles, want) {
                select(ctx, memory, item(ctx, dialog, CMB2), Some(index));
            }
            refresh_sample(ctx, memory, dialog);
            0
        }
        WM_CHOOSEFONT_SETFLAGS => {
            // Flags from now on (the controls stay as they are).
            let flags = lparam as u32;
            let old = with_state(ctx, dialog, |s| std::mem::replace(&mut s.flags, flags)).unwrap_or(0);
            if cf != 0 {
                View::new_at(memory, &CHOOSEFONT, cf).set(memory, 5, flags);
            }
            old
        }
        _ => 0,
    }
}

#[cfg(test)]
#[path = "fontdlg_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "fontdlg_high_tests.rs"]
mod high_tests;

#[cfg(test)]
#[path = "fontdlg_layout_tests.rs"]
mod layout_tests;
