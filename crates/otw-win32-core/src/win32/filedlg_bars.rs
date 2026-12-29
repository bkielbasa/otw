//! What an Explorer-style file dialog has beside its standard controls
//! (#2345), as measured on Windows Server 2025 and 2022 at 96 DPI
//! (`scripts/windows-oracle/filedlg2345.c`, kept in
//! `testdata/filedlg2345-windows.txt`):
//!
//! * The bar of places: a `ToolbarWindow32`, id 0x4A0 (ctl1), at 6,36
//!   87 x 338, left of the list: five buttons of 87 x 52 one under the
//!   other (each but the last wraps), an image of 32 x 32 over its name,
//!   commands 41060 to 41064 - Home ("Quick access" on Server 2022),
//!   Desktop, Libraries, This PC, Network. A button's WM_COMMAND shows
//!   its place (the hook hears CDN_FOLDERCHANGE) and leaves it checked.
//!   Of Windows' places only Desktop is a folder of the disk; OTW's
//!   dialog shows folders only, so Home is the user's profile, Libraries
//!   the user's Documents, This PC the root of the drive shown, and
//!   Network stays where the dialog is.
//! * The toolbar right of Look in: a `ToolbarWindow32`, id 0x440, at
//!   372,7 120 x 23, over a hidden Static of the same id and place (stc1;
//!   `GetDlgItem` finds the Static): four buttons of 23 x 22 with images
//!   of 16 x 16 - 40971 back (greyed until a folder was left), 40961 up
//!   one level (greyed in a drive's root), 40962 a new folder ("New
//!   folder" made in the folder shown), 40970 the views (a button that
//!   is all drop-down, 32 wide; OTW's list has one view, the button does
//!   nothing).
//! * With OFN_ENABLESIZING a size grip: a `ScrollBar` (SBS_SIZEGRIP |
//!   SBS_SIZEBOXBOTTOMRIGHTALIGN, id -1) of 17 x 17 in the client area's
//!   lower right corner. When the dialog is sized the grip stays in the
//!   corner, the toolbar (and stc1) widen and the bar of places grows
//!   taller by as much as the dialog did.
//!
//! The images are OTW's own drawings.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The bar of places (ctl1).
pub const PLACES_ID: u32 = 0x4A0;
/// The toolbar right of Look in, and the hidden Static under it (stc1).
pub const TOOLBAR_ID: u32 = 0x440;
/// The size grip's id (-1).
pub const GRIP_ID: u32 = u32::MAX;

/// The places' commands, in the bar's order.
pub const PLACE_FIRST: u32 = 41060;
pub const PLACES: [&str; 5] = ["Home", "Desktop", "Libraries", "This PC", "Network"];
/// The toolbar's commands, in its order.
pub const BACK: u32 = 40971;
pub const UP: u32 = 40961;
pub const NEW_FOLDER: u32 = 40962;
pub const VIEWS: u32 = 40970;

/// Where the bars are in the dialog's client area.
pub const PLACES_RECT: (i32, i32, i32, i32) = (6, 36, 87, 338);
pub const TOOLBAR_RECT: (i32, i32, i32, i32) = (372, 7, 120, 23);
/// A place's button, and the grip's side.
const PLACE_BUTTON: (u32, u32) = (87, 52);
const GRIP: i32 = 17;

// The window styles there (GetWindowLong): TBSTYLE_TRANSPARENT |
// TBSTYLE_CUSTOMERASE | TBSTYLE_FLAT | TBSTYLE_WRAPABLE |
// TBSTYLE_TOOLTIPS | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE |
// CCS_TOP with WS_TABSTOP; the toolbar's without the wrapping and the
// erasing, with WS_GROUP.
const PLACES_STYLE: u32 = 0x5001_AB4D;
const TOOLBAR_STYLE: u32 = 0x5003_8945;
const GRIP_STYLE: u32 = 0x5602_0014;
const WS_EX_NOPARENTNOTIFY: u32 = 0x4;

const TB_SETSTATE: u32 = 0x411;
const TB_BUTTONSTRUCTSIZE: u32 = 0x41E;
const TB_SETBUTTONSIZE: u32 = 0x41F;
const TB_SETBITMAPSIZE: u32 = 0x420;
const TB_SETIMAGELIST: u32 = 0x430;
const TB_ADDBUTTONSW: u32 = 0x444;
const TB_SETEXTENDEDSTYLE: u32 = 0x454;
const WM_SETFONT: u32 = 0x0030;
const TBSTATE_CHECKED: u32 = 0x01;
const TBSTATE_ENABLED: u32 = 0x04;
const TBSTATE_WRAP: u32 = 0x20;
const BTNS_NOPREFIX: u8 = 0x20;
const BTNS_WHOLEDROPDOWN: u8 = 0x80;
const TBSTYLE_EX_DRAWDDARROWS: u32 = 0x01;
const TBSTYLE_EX_DOUBLEBUFFER: u32 = 0x80;
/// ILC_MASK | ILC_COLOR32.
const IMAGE_LIST_KIND: u32 = 0x21;

/// What the bars of a dialog keep while it is up.
#[derive(Clone, Debug, Default)]
struct Bars {
    /// The folders left, the latest last: where Back goes.
    left: Vec<String>,
    /// Back is taking the dialog to a folder: it is not a folder left.
    going_back: bool,
    /// The image lists of the bar of places and of the toolbar.
    images: [u32; 2],
}

/// The bars of the dialogs up, by dialog.
#[derive(Debug, Default)]
struct AllBars(std::collections::HashMap<u32, Bars>);

fn with_bars<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut Bars) -> R) -> R {
    f(ctx.shared.borrow_mut().gui.ext.get_mut::<AllBars>().0.entry(dialog).or_default())
}

// ── OTW's drawings (16 x 16, `icon::from_art`'s letters) ────────────────

const HOME: &str = concat!(
    ".......kk.......",
    "......krrk......",
    ".....krrrrk.....",
    "....krrrrrrk....",
    "...krrrrrrrrk...",
    "..krrrrrrrrrrk..",
    ".kkkkkkkkkkkkkk.",
    "..kwwwwwwwwwwk..",
    "..kwwwwwwkkkwk..",
    "..kwbbwwwkgkwk..",
    "..kwbbwwwkgkwk..",
    "..kwwwwwwkgkwk..",
    "..kwwwwwwkgkwk..",
    "..kkkkkkkkkkkk..",
    "................",
    "................",
);
const DESKTOP: &str = concat!(
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kkkkkkkkkkkkkk.",
    "......kggk......",
    "......kggk......",
    "....kkkkkkkk....",
    "....kggggggk....",
    "....kkkkkkkk....",
    "................",
);
const LIBRARIES: &str = concat!(
    "................",
    "................",
    ".kkkkk..........",
    "kooooook........",
    "koooooookkkkkk..",
    "kooooooooooooook",
    "kooooooooooooook",
    "kowwwwwwwwwwwwok",
    "kooooooooooooook",
    "kowwwwwwwwwwwwok",
    "kooooooooooooook",
    "kooooooooooooook",
    "kkkkkkkkkkkkkkkk",
    "................",
    "................",
    "................",
);
const THIS_PC: &str = concat!(
    "................",
    "..kkkkkkkkkkkk..",
    "..kwwwwwwwwwwk..",
    "..kwbbbbbbbbwk..",
    "..kwbbbbbbbbwk..",
    "..kwbbbbbbbbwk..",
    "..kwbbbbbbbbwk..",
    "..kwwwwwwwwwwk..",
    "..kkkkkkkkkkkk..",
    ".....kggggk.....",
    ".kkkkkkkkkkkkkk.",
    ".kggggggggggGGk.",
    ".kggggggggggggk.",
    ".kkkkkkkkkkkkkk.",
    "................",
    "................",
);
const NETWORK: &str = concat!(
    "................",
    ".kkkkkkk........",
    ".kbbbbbk........",
    ".kbbbbbk........",
    ".kbbbbbk........",
    ".kkkkkkk........",
    "...kk...kkkkkkk.",
    "...kk...kbbbbbk.",
    "...kk...kbbbbbk.",
    "...kk...kbbbbbk.",
    "...kkkkkkkkkkkk.",
    "...kkkkkkkkkkkk.",
    "............kk..",
    "..........kkkkk.",
    "................",
    "................",
);
const BACK_ART: &str = concat!(
    "................",
    "................",
    "................",
    ".......k........",
    "......kGk.......",
    ".....kGGk.......",
    "....kGGGkkkkkk..",
    "...kGGGGGGGGGk..",
    "...kGGGGGGGGGk..",
    "....kGGGkkkkkk..",
    ".....kGGk.......",
    "......kGk.......",
    ".......k........",
    "................",
    "................",
    "................",
);
const UP_ART: &str = concat!(
    "................",
    "........k.......",
    ".......kGk......",
    "......kGGGk.....",
    ".....kkkGkkk....",
    ".kkkk..kGk......",
    "kooook.kGk......",
    "koooookkGkkkkk..",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "kkkkkkkkkkkkkkk.",
    "................",
    "................",
);
const NEW_FOLDER_ART: &str = concat!(
    "................",
    "............r...",
    "............r...",
    ".kkkk.....rrrrr.",
    "kooook......r...",
    "koooookkkkkkrk..",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "koooooooooooook.",
    "kkkkkkkkkkkkkkk.",
    "................",
    "................",
    "................",
);
const VIEWS_ART: &str = concat!(
    "................",
    "................",
    "..kkkk..kkkk....",
    "..kbbk..kbbk....",
    "..kbbk..kbbk....",
    "..kkkk..kkkk....",
    "................",
    "................",
    "..kkkk..kkkk....",
    "..kbbk..kbbk....",
    "..kbbk..kbbk....",
    "..kkkk..kkkk....",
    "................",
    "................",
    "................",
    "................",
);
/// The drawings: the places' in the bar's order, the toolbar's in its.
pub(super) const PLACE_ART: [&str; 5] = [HOME, DESKTOP, LIBRARIES, THIS_PC, NETWORK];
pub(super) const TOOLBAR_ART: [&str; 4] = [BACK_ART, UP_ART, NEW_FOLDER_ART, VIEWS_ART];

fn comctl(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let name = crate::kernel::pe::ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &name, args, 0).map(|o| o.value).unwrap_or(0)
}

/// An image list of `side` x `side` holding `arts` (0 where COMCTL32 is
/// not there to make one).
fn image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, side: u32, arts: &[&str]) -> u32 {
    let list = comctl(ctx, memory, "ImageList_Create", &[side, side, IMAGE_LIST_KIND, arts.len() as u32, 0]);
    if list == 0 {
        return 0;
    }
    for art in arts {
        let icon = {
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_user_handle();
            shared.gui.icons.insert(handle, crate::win32::icon::from_art(art));
            handle
        };
        comctl(ctx, memory, "ImageList_ReplaceIcon", &[list, u32::MAX, icon]);
        ctx.shared.borrow_mut().gui.icons.remove(&icon);
    }
    list
}

/// One TBBUTTON of TB_ADDBUTTONS.
struct Button<'a> {
    image: u32,
    command: u32,
    state: u32,
    style: u8,
    text: Option<&'a str>,
}

/// TB_ADDBUTTONSW of `buttons` to `bar`: TBBUTTON is iBitmap, idCommand,
/// fsState, fsStyle, dwData and iString (20 bytes, 32 for a 64-bit
/// program), a button's name a string after them (none: -1).
fn add_buttons(ctx: &ApiContext, memory: &mut dyn GuestMemory, bar: u32, buttons: &[Button<'_>]) {
    let ptr = memory.ptr_size();
    let size = button_table(ptr, 0, buttons).len() as u32;
    let block = user::scratch(ctx, size);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &button_table(ptr, block, buttons));
    user::send(ctx, memory, bar, TB_BUTTONSTRUCTSIZE, button_size(ptr), 0);
    user::send(ctx, memory, bar, TB_ADDBUTTONSW, buttons.len() as u32, block);
    user::free_scratch(ctx, block);
}

/// sizeof(TBBUTTON) for a program whose pointers are `ptr` bytes.
fn button_size(ptr: u32) -> u32 {
    if ptr == 8 {
        32
    } else {
        20
    }
}

/// The TBBUTTONs of `buttons` and after them their names, as they are
/// in memory at `block`.
fn button_table(ptr: u32, block: u32, buttons: &[Button<'_>]) -> Vec<u8> {
    let size = button_size(ptr) as usize;
    let mut table = vec![0u8; size * buttons.len()];
    let mut texts: Vec<u8> = Vec::new();
    for (index, button) in buttons.iter().enumerate() {
        let at = size * index;
        table[at..at + 4].copy_from_slice(&button.image.to_le_bytes());
        table[at + 4..at + 8].copy_from_slice(&button.command.to_le_bytes());
        table[at + 8] = button.state as u8;
        table[at + 9] = button.style;
        let string = match button.text {
            Some(text) => {
                let va = u64::from(block) + (size * buttons.len() + texts.len()) as u64;
                texts.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
                va
            }
            None => u64::MAX,
        };
        let field = size - ptr as usize;
        table[field..][at..at + ptr as usize].copy_from_slice(&string.to_le_bytes()[..ptr as usize]);
    }
    [table, texts].concat()
}

fn window(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, wide: bool, class: &str, style: u32, ex_style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32) -> u32 {
    user::create_window(ctx, memory, CreateParams { ex_style, class: class.into(), style, x, y, width, height, parent: dialog, menu: id, wide, ..CreateParams::default() })
}

/// Make the dialog's toolbar (over its hidden Static) and its bar of
/// places, after Look in as Windows has them. The dialog without the
/// bar of places (#2359) has its toolbar at `toolbar_at` and no bar.
pub(super) fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, wide: bool, toolbar_at: Option<(i32, i32, i32, i32)>, bar_of_places: bool) {
    let toolbar_at = toolbar_at.unwrap_or(TOOLBAR_RECT);
    window(ctx, memory, dialog, wide, "Static", WS_CHILD, WS_EX_NOPARENTNOTIFY, toolbar_at, TOOLBAR_ID);
    let toolbar = window(ctx, memory, dialog, wide, "ToolbarWindow32", TOOLBAR_STYLE, 0, toolbar_at, TOOLBAR_ID);
    let places = if bar_of_places { window(ctx, memory, dialog, wide, "ToolbarWindow32", PLACES_STYLE, WS_EX_NOPARENTNOTIFY, PLACES_RECT, PLACES_ID) } else { 0 };
    let images = [if bar_of_places { image_list(ctx, memory, 32, &PLACE_ART) } else { 0 }, image_list(ctx, memory, 16, &TOOLBAR_ART)];
    with_bars(ctx, dialog, |b| b.images = images);

    user::send(ctx, memory, toolbar, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_DRAWDDARROWS);
    user::send(ctx, memory, toolbar, TB_SETBITMAPSIZE, 0, 16 | 16 << 16);
    user::send(ctx, memory, toolbar, TB_SETIMAGELIST, 0, images[1]);
    let button = |image: u32, command: u32, state: u32, style: u8| Button { image, command, state, style, text: None };
    add_buttons(ctx, memory, toolbar, &[button(0, BACK, 0, 0), button(1, UP, TBSTATE_ENABLED, 0), button(2, NEW_FOLDER, TBSTATE_ENABLED, 0), button(3, VIEWS, TBSTATE_ENABLED, BTNS_WHOLEDROPDOWN)]);

    if places == 0 {
        return;
    }
    // (The names are measured in the dialog's font.)
    let font = controls::shell_dialog_font(ctx);
    user::send(ctx, memory, places, WM_SETFONT, font, 0);
    user::send(ctx, memory, places, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_DOUBLEBUFFER);
    user::send(ctx, memory, places, TB_SETBITMAPSIZE, 0, 32 | 32 << 16);
    user::send(ctx, memory, places, TB_SETIMAGELIST, 0, images[0]);
    let all: Vec<Button<'_>> = PLACES
        .iter()
        .enumerate()
        .map(|(index, name)| Button { image: index as u32, command: PLACE_FIRST + index as u32, state: place_state(index, false), style: BTNS_NOPREFIX, text: Some(name) })
        .collect();
    add_buttons(ctx, memory, places, &all);
    user::send(ctx, memory, places, TB_SETBUTTONSIZE, 0, PLACE_BUTTON.0 | PLACE_BUTTON.1 << 16);
}

/// A place's button state: each but the last ends its row.
fn place_state(index: usize, checked: bool) -> u32 {
    TBSTATE_ENABLED | if index + 1 < PLACES.len() { TBSTATE_WRAP } else { 0 } | if checked { TBSTATE_CHECKED } else { 0 }
}

/// The size grip of a dialog that can be sized, in its client area's
/// lower right corner.
pub(super) fn make_grip(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, wide: bool) {
    let (cw, ch) = client(ctx, dialog);
    window(ctx, memory, dialog, wide, "ScrollBar", GRIP_STYLE, 0, (cw - GRIP, ch - GRIP, GRIP, GRIP), GRIP_ID);
}

/// One of the dialog's controls as the dialog grew by `dx`, `dy`: the
/// toolbar and its Static widen, the bar of places grows taller, the grip
/// stays in the corner. False for a control that is none of these.
pub(super) fn sized(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, (dx, dy): (i32, i32)) -> bool {
    let Some((id, class)) = ctx.shared.borrow().gui.window(control).map(|w| (w.id, w.class.clone())) else {
        return false;
    };
    let (x, y, w, h) = place(ctx, control);
    let (x, y, w, h) = match (id, class.as_str()) {
        (TOOLBAR_ID, "Static" | "ToolbarWindow32") => (x, y, w + dx, h),
        (PLACES_ID, "ToolbarWindow32") => (x, y, w, h + dy),
        (GRIP_ID, "ScrollBar") => (x + dx, y + dy, w, h),
        _ => return false,
    };
    user::set_window_pos(ctx, memory, control, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    true
}

/// The dialog's toolbar and its bar of places (0: none).
fn bars_of(ctx: &ApiContext, dialog: u32) -> (u32, u32) {
    let shared = ctx.shared.borrow();
    let find = |id: u32| shared.gui.windows.iter().find(|w| w.parent == dialog && w.id == id && w.class == "ToolbarWindow32").map_or(0, |w| w.hwnd);
    (find(TOOLBAR_ID), find(PLACES_ID))
}

/// What place `index` shows: none of them a folder of the disk, each a
/// place of the shell's (`shell`; windows-oracle filedlg2361.c, group
/// places).
pub(super) fn place_folder(index: usize) -> Option<&'static str> {
    [shell::HOME, shell::DESKTOP, shell::LIBRARIES, shell::THIS_PC, shell::NETWORK].get(index).copied()
}

/// What is above `folder`: a folder's parent, This PC above a drive's
/// root, the Desktop above the other places; nothing above the Desktop.
pub(super) fn above(folder: &str) -> Option<String> {
    shell::above(folder)
}

/// A name for a new folder in `folder`: "New folder", then "New folder
/// (2)" and so on, the first that is not there.
fn new_folder_name(ctx: &ApiContext, folder: &str) -> String {
    (1..)
        .map(|n| if n == 1 { "New folder".to_string() } else { format!("New folder ({n})") })
        .find(|name| !exists(ctx, &join(folder, name)))
        .unwrap_or_default()
}

/// A WM_COMMAND of one of the bars' buttons: true when `id` is one.
pub(super) fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32) -> bool {
    let folder = with_state(ctx, dialog, |s| s.folder.clone()).unwrap_or_default();
    match id {
        BACK => {
            let Some(to) = with_bars(ctx, dialog, |b| b.left.pop()) else {
                return true;
            };
            with_bars(ctx, dialog, |b| b.going_back = true);
            enter_folder(ctx, memory, dialog, to);
            with_bars(ctx, dialog, |b| b.going_back = false);
            shown(ctx, memory, dialog);
        }
        // Up: the folder left is selected where the dialog came to, and
        // the hook hears CDN_SELCHANGE after CDN_FOLDERCHANGE (when the
        // one left is listed there: Home is not on the Desktop), and
        // CDN_FOLDERCHANGE once more when no dialog of the user's had
        // shown the folder before (`seen`; into the user's Documents and
        // its folders never).
        UP => {
            let documents = look::documents(ctx, dialog);
            if let Some(up) = look::above(&folder, documents.as_deref()) {
                let in_documents = documents.is_some_and(|documents| look::beneath(&up, &documents).is_some());
                let first = !in_documents && !seen::known(ctx, &up);
                enter_folder(ctx, memory, dialog, up);
                let came = with_state(ctx, dialog, |s| s.targets.iter().position(|target| same_folder(target, &folder))).flatten();
                if let Some(index) = came.filter(|_| with_state(ctx, dialog, |s| s.folder != folder).unwrap_or(false)) {
                    view::select(ctx, memory, dialog, index);
                    notify(ctx, memory, dialog, CDN_SELCHANGE);
                    if first {
                        notify_file(ctx, memory, dialog, CDN_FOLDERCHANGE, None);
                    }
                }
            }
        }
        // New Folder: the folder is made, selected (CDN_SELCHANGE) and
        // its name is typed in the list. Not in a place that is no
        // folder of the disk (the button is greyed there).
        NEW_FOLDER => {
            let Some(folder) = shell::disk(ctx, &folder) else {
                return true;
            };
            let name = new_folder_name(ctx, &folder);
            let path = join(&folder, &name);
            if let Some(host) = host_folder(ctx, &path) {
                if std::fs::create_dir(host).is_ok() {
                    fill_list(ctx, memory, dialog);
                    if let Some(index) = with_state(ctx, dialog, |s| s.targets.iter().position(|target| same_folder(target, &path))).flatten() {
                        view::select(ctx, memory, dialog, index);
                        notify(ctx, memory, dialog, CDN_SELCHANGE);
                        view::rename(ctx, memory, dialog, index);
                    }
                }
            }
        }
        // (The views' menu drops on the button's TBN_DROPDOWN, `view`:
        // the command itself does nothing.)
        VIEWS => {}
        _ if (PLACE_FIRST..PLACE_FIRST + PLACES.len() as u32).contains(&id) => {
            if let Some(to) = place_folder((id - PLACE_FIRST) as usize) {
                enter_folder(ctx, memory, dialog, to.to_string());
                // (A place above the folder left comes up with what
                // leads to that folder selected - This PC on the Desktop,
                // filedlg2408.c, group lookin - and This PC always with
                // a drive, its first when it was not above the folder,
                // filedlg2361.c; the hook hears of it.)
                let chain = look::chain(&folder, look::documents(ctx, dialog).as_deref());
                let child = chain.iter().position(|node| node.target == to).and_then(|at| chain.get(at + 1));
                let listed = |s: &mut State| {
                    let leading = child.and_then(|child| s.targets.iter().position(|target| same_folder(target, &child.target)));
                    leading.or((to == shell::THIS_PC && !s.entries.is_empty()).then_some(0)).filter(|_| s.folder == to)
                };
                if let Some(index) = with_state(ctx, dialog, listed).flatten() {
                    view::select(ctx, memory, dialog, index);
                    notify(ctx, memory, dialog, CDN_SELCHANGE);
                }
            }
        }
        _ => return false,
    }
    true
}

/// The dialog left `folder` for another: Back goes there again.
pub(super) fn left(ctx: &ApiContext, dialog: u32, folder: &str) {
    with_bars(ctx, dialog, |b| {
        if !b.going_back && !folder.is_empty() {
            b.left.push(folder.to_string());
        }
    });
}

/// The folders Back goes through, the latest last.
#[cfg(test)]
pub(super) fn folders_left(ctx: &ApiContext, dialog: u32) -> Vec<String> {
    with_bars(ctx, dialog, |b| b.left.clone())
}

/// Whether two folders (or places) are the same one.
fn same_folder(a: &str, b: &str) -> bool {
    let trimmed = |path: &str| path.trim_end_matches('\\').to_ascii_lowercase();
    trimmed(a) == trimmed(b)
}

/// The buttons as the folder shown has them: Back greyed with no folder
/// left, Up on the Desktop, New Folder in a place that is no folder of
/// the disk; the place shown, checked (the Desktop folder reached by its
/// path is not the Desktop place).
pub(super) fn shown(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let (toolbar, places) = bars_of(ctx, dialog);
    if toolbar == 0 && places == 0 {
        return;
    }
    let (of_places, of_toolbar) = states(ctx, dialog);
    for (command, state) in of_toolbar {
        user::send(ctx, memory, toolbar, TB_SETSTATE, command, state);
    }
    for (command, state) in of_places.into_iter().filter(|_| places != 0) {
        user::send(ctx, memory, places, TB_SETSTATE, command, state);
    }
}

/// The buttons' states (TB_GETSTATE) for the folder the dialog shows:
/// the places', then the toolbar's, each with its command.
pub(super) fn states(ctx: &ApiContext, dialog: u32) -> (Vec<(u32, u32)>, Vec<(u32, u32)>) {
    let folder = with_state(ctx, dialog, |s| s.folder.clone()).unwrap_or_default();
    let back = with_bars(ctx, dialog, |b| !b.left.is_empty());
    let enabled = |on: bool| if on { TBSTATE_ENABLED } else { 0 };
    let places = (0..PLACES.len()).map(|index| (PLACE_FIRST + index as u32, place_state(index, place_folder(index) == Some(folder.as_str())))).collect();
    let toolbar = vec![(BACK, enabled(back)), (UP, enabled(above(&folder).is_some())), (NEW_FOLDER, enabled(shell::disk(ctx, &folder).is_some())), (VIEWS, TBSTATE_ENABLED)];
    (places, toolbar)
}

/// The dialog is gone: its image lists with it.
pub(super) fn forget(ctx: &ApiContext, dialog: u32) {
    let Some(bars) = ctx.shared.borrow_mut().gui.ext.get_mut::<AllBars>().0.remove(&dialog) else {
        return;
    };
    ctx.shared.borrow_mut().gui.ext.get_mut::<LeftLists>().0.extend(bars.images.into_iter().filter(|&list| list != 0));
}

/// Image lists of dialogs that are gone, destroyed when the next dialog
/// is made (`finish` has no memory to call COMCTL32 with).
#[derive(Debug, Default)]
struct LeftLists(Vec<u32>);

/// Destroy the image lists of the dialogs that are gone.
pub(super) fn sweep(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let lists = core::mem::take(&mut ctx.shared.borrow_mut().gui.ext.get_mut::<LeftLists>().0);
    for list in lists {
        comctl(ctx, memory, "ImageList_Destroy", &[list]);
    }
}

#[cfg(test)]
#[path = "filedlg_bars_tests.rs"]
mod tests;
