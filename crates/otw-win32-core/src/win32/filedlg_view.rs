//! The folder view of an Explorer-style file dialog (#2361), as measured
//! on Windows Server 2025 and 2022 at 96 DPI
//! (`scripts/windows-oracle/filedlg2361.c`, groups views, newdir and tips,
//! kept in `testdata/filedlg2361-windows.txt`):
//!
//! * Windows shows the folder in a list view (inside a
//!   `SHELLDLL_DefView`, id 0x461, where the list is); lst1, the list box,
//!   is there hidden. OTW's view is a `SysListView32` with that id over
//!   the hidden lst1, which stays what the dialog reads the selection
//!   from: the view tells it what is selected and what is opened.
//! * It comes up in Details: Name (272 wide), Date modified (144), Type
//!   (120) and Size (80, right-aligned), a file's size in KB rounded up.
//! * The toolbar's views button drops a menu at its left bottom corner:
//!   Extra large icons 30986, Large icons 30985, Medium icons 30984 (all
//!   LV_VIEW_ICON, with images of 256, 96 and 48), Small icons 30983
//!   (LV_VIEW_SMALLICON), List 30982 (LV_VIEW_LIST), Details 30981
//!   (LV_VIEW_DETAILS), Tiles 30980 (LV_VIEW_TILE), a separator, Auto
//!   arrange 30979 (LVS_AUTOARRANGE; on) and Align to grid 30978
//!   (LVS_EX_SNAPTOGRID; off), both greyed in List and Details. The view
//!   shown has a radio mark. The view chosen is the one the program's
//!   next dialog comes up in; the two switches are not kept. A
//!   WM_COMMAND of these ids to the dialog or to the view does nothing.
//! * New Folder makes "New folder" ("New folder (2)" and so on), selects
//!   it (the hook hears CDN_SELCHANGE) and starts typing its name in the
//!   list (an Edit in the list view, the name selected). Enter renames
//!   the folder and leaves it selected, the dialog up; Escape keeps the
//!   name.
//! * The toolbar's tooltips, asked of the dialog with TTN_GETDISPINFO
//!   (TBN_GETINFOTIP is not answered): Go To Last Folder Visited, Up One
//!   Level, Create New Folder, View Menu. Of the places Home and
//!   Libraries have none; Desktop, This PC and Network a sentence about
//!   the place (OTW's are its own).
//!
//! The list view of comctl32 version 5 has no LVM_SETVIEW (it answers 0,
//! #2433) and no tiles: in a program without a version 6 manifest the
//! dialog sets the view by the list's style, and Tiles are large icons
//! (`apply`).
//!
//! What OTW's list view does not have yet: images larger than the
//! system's 32 x 32 (the three icon views look the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// The folder view's id (lst2's, as Windows' SHELLDLL_DefView has it).
pub const VIEW_ID: u32 = 0x461;

/// The views' commands and names in the menu's order, with the list
/// view's view (LV_VIEW_*) each shows.
pub const VIEWS: [(u32, &str, u32); 7] = [
    (30986, "E&xtra large icons", LV_VIEW_ICON),
    (30985, "La&rge icons", LV_VIEW_ICON),
    (30984, "&Medium icons", LV_VIEW_ICON),
    (30983, "Small ico&ns", LV_VIEW_SMALLICON),
    (30982, "&List", LV_VIEW_LIST),
    (DETAILS, "&Details", LV_VIEW_DETAILS),
    (30980, "Tile&s", LV_VIEW_TILE),
];
pub const DETAILS: u32 = 30981;
pub const AUTO_ARRANGE: u32 = 30979;
pub const ALIGN_TO_GRID: u32 = 30978;

/// The columns of Details: name, width, LVCFMT_*.
pub const COLUMNS: [(&str, u32, u32); 4] = [("Name", 272, 0), ("Date modified", 144, 0), ("Type", 120, 0), ("Size", 80, 1)];
/// The column of `COLUMNS` a tile shows under the name.
const TYPE_COLUMN: u32 = 2;

const LV_VIEW_ICON: u32 = 0;
const LV_VIEW_DETAILS: u32 = 1;
const LV_VIEW_SMALLICON: u32 = 2;
const LV_VIEW_LIST: u32 = 3;
const LV_VIEW_TILE: u32 = 4;

// WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_TABSTOP,
// LVS_EDITLABELS | LVS_AUTOARRANGE | LVS_SHAREIMAGELISTS |
// LVS_SHOWSELALWAYS (Windows' 5610134c without its LVS_OWNERDATA: the
// items are kept by the list here), and LVS_SINGLESEL unless several
// files may be chosen.
const LIST_STYLE: u32 = 0x5601_0348;
/// The style's view: LVS_ICON, LVS_REPORT, LVS_SMALLICON and LVS_LIST are
/// the numbers of their LV_VIEW_*.
const LVS_TYPEMASK: u32 = 0x3;
const LVS_SINGLESEL: u32 = 0x4;
const LVS_AUTOARRANGE: u32 = 0x100;
const LVS_EX_SNAPTOGRID: u32 = 0x0008_0000;

const LVM_SETIMAGELIST: u32 = 0x1003;
const LVM_DELETEALLITEMS: u32 = 0x1009;
const LVM_GETNEXTITEM: u32 = 0x100C;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const LVM_SETITEMSTATE: u32 = 0x102B;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
const LVM_INSERTITEMW: u32 = 0x104D;
const LVM_INSERTCOLUMNW: u32 = 0x1061;
const LVM_SETITEMTEXTW: u32 = 0x1074;
const LVM_EDITLABELW: u32 = 0x1076;
const LVM_SETVIEW: u32 = 0x108E;
const LVM_SETTILEINFO: u32 = 0x10A4;
const LVIF_TEXT: u32 = 0x1;
const LVIF_IMAGE: u32 = 0x2;
const LVIF_PARAM: u32 = 0x4;
const LVIF_STATE: u32 = 0x8;
const LVIS_FOCUSED: u32 = 0x1;
const LVIS_SELECTED: u32 = 0x2;
const LVNI_FOCUSED: u32 = 0x1;
const LVNI_SELECTED: u32 = 0x2;
const LVN_ITEMCHANGED: u32 = -101i32 as u32;
const LVN_BEGINLABELEDITA: u32 = -105i32 as u32;
const LVN_ENDLABELEDITA: u32 = -106i32 as u32;
const LVN_BEGINLABELEDITW: u32 = -175i32 as u32;
const LVN_ENDLABELEDITW: u32 = -176i32 as u32;
const LVN_KEYDOWN: u32 = -155i32 as u32;
const VK_BACK: u32 = 0x08;
const NM_DBLCLK: u32 = -3i32 as u32;
const NM_RETURN: u32 = -4i32 as u32;
const TBN_DROPDOWN: u32 = -710i32 as u32;
const TTN_GETDISPINFOA: u32 = -520i32 as u32;
const TTN_GETDISPINFOW: u32 = -530i32 as u32;
const TB_GETRECT: u32 = 0x433;

const SHGFI_SMALLICON: u32 = 0x1;
const SHGFI_USEFILEATTRIBUTES: u32 = 0x10;
const SHGFI_DISPLAYNAME: u32 = 0x200;
const SHGFI_TYPENAME: u32 = 0x400;
const SHGFI_SYSICONINDEX: u32 = 0x4000;

/// What the folder view of a dialog keeps while it is up.
#[derive(Clone, Debug)]
struct Shown {
    /// The list view (0: none).
    list: u32,
    /// The view shown: one of `VIEWS`' commands.
    view: u32,
    auto_arrange: bool,
    align_to_grid: bool,
    /// The dialog itself is changing the list's selection: what the list
    /// says of it is not the user's doing.
    quiet: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Shown { list: 0, view: DETAILS, auto_arrange: true, align_to_grid: false, quiet: false }
    }
}

/// The views of the dialogs up, by dialog.
#[derive(Debug, Default)]
struct AllViews(std::collections::HashMap<u32, Shown>);

/// The view last chosen from the menu in this process: the one its next
/// dialog comes up in.
#[derive(Debug, Default)]
struct LastView(Option<u32>);

fn with_view<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut Shown) -> R) -> R {
    f(ctx.shared.borrow_mut().gui.ext.get_mut::<AllViews>().0.entry(dialog).or_default())
}

/// The dialog's list view (0: it has none, an old-style dialog).
pub fn list_of(ctx: &ApiContext, dialog: u32) -> u32 {
    ctx.shared.borrow().gui.ext.find::<AllViews>().and_then(|all| all.0.get(&dialog)).map_or(0, |view| view.list)
}

/// The view a dialog shows (a command of `VIEWS`), and its two switches.
pub(super) fn shown(ctx: &ApiContext, dialog: u32) -> (u32, bool, bool) {
    with_view(ctx, dialog, |view| (view.view, view.auto_arrange, view.align_to_grid))
}

/// The dialog is gone.
pub(super) fn forget(ctx: &ApiContext, dialog: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<AllViews>().0.remove(&dialog);
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    let name = crate::kernel::pe::ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, dll, &name, args, 0).map(|o| o.value).unwrap_or(0)
}

/// Send the list `msg` with a structure of `layout` (an LVITEM or an
/// LVCOLUMN) holding `fields` and, at field `text_at`, `text`.
fn send_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, msg: u32, wparam: u32, layout: &crate::win32::x64::Layout, fields: &[(usize, u32)], text: Option<(usize, &str)>) -> u32 {
    let size = layout.size(memory.ptr_size() == 8);
    let units: Vec<u8> = text.map(|(_, text)| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()).unwrap_or_default();
    let block = user::scratch(ctx, size + units.len() as u32);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let view = Fields::new(memory, layout, block);
    for &(field, value) in fields {
        view.set(memory, field, value);
    }
    if let Some((field, _)) = text {
        let _ = memory.write_bytes(block + size, &units);
        view.set(memory, field, block + size);
    }
    let answer = user::send(ctx, memory, list, msg, wparam, block);
    user::free_scratch(ctx, block);
    answer
}

/// A structure's fields in the process's layout.
type Fields = crate::win32::x64::View;

/// What the shell says of a path (SHGetFileInfo by its name alone): the
/// system image list asked for, the path's image in it, the name it is
/// shown by and its type's name.
#[derive(Clone, Debug, Default)]
struct Info {
    images: u32,
    image: u32,
    shown: String,
    kind: String,
}

fn file_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, is_dir: bool, small: bool) -> Info {
    let ptr = memory.ptr_size();
    // SHFILEINFOW: hIcon, iIcon, dwAttributes, szDisplayName[260],
    // szTypeName[80].
    let size = ptr + 8 + 520 + 160;
    let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let block = user::scratch(ctx, size + units.len() as u32);
    if block == 0 {
        return Info::default();
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let _ = memory.write_bytes(block + size, &units);
    let flags = SHGFI_SYSICONINDEX | SHGFI_DISPLAYNAME | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES | if small { SHGFI_SMALLICON } else { 0 };
    // FILE_ATTRIBUTE_DIRECTORY or FILE_ATTRIBUTE_NORMAL.
    let attributes = if is_dir { 0x10 } else { 0x80 };
    let images = call(ctx, memory, "SHELL32.dll", "SHGetFileInfoW", &[block + size, attributes, block, size, flags]);
    let text = |memory: &mut dyn GuestMemory, at: u32| String::from_utf16_lossy(&unicode::read_wstr_at(memory, u64::from(at)));
    let info = Info { images, image: memory.read_u32(block + ptr).unwrap_or(0), shown: text(memory, block + ptr + 8), kind: text(memory, block + ptr + 8 + 520) };
    user::free_scratch(ctx, block);
    info
}

/// A file's size as Details shows it: in KB, rounded up.
pub(super) fn size_text(bytes: u64) -> String {
    format!("{} KB", bytes.div_ceil(1024))
}

/// When the host file behind a path was last written, as the user's
/// short date and time; empty when it cannot be told.
fn modified_text(ctx: &ApiContext, host: &std::path::Path) -> String {
    let Some(since) = std::fs::metadata(host).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) else {
        return String::new();
    };
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let format = crate::win32::clock::format::ClockFormat::load(&hkcu);
    modified_shown(&format, &crate::win32::clock::zone::current(), since.as_micros() as i64)
}

/// A file time (microseconds since 1970, UTC) as Date modified shows it
/// in `zone`: the user's short date, a space, their short time
/// ("3/5/2024 2:07 PM" for Windows' M/d/yyyy and h:mm tt; filedlg2408.c,
/// group lookin. Windows puts marks of the text's direction, U+200E and
/// U+200F, before each number, which are not shown and are left out).
pub(super) fn modified_shown(format: &crate::win32::clock::format::ClockFormat, zone: &crate::win32::clock::zone::Zone, utc_us: i64) -> String {
    let seconds = crate::win32::clock::zone::to_local_us(zone, utc_us).div_euclid(1_000_000);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = crate::win32::clock::civil_from_days(days);
    format!("{} {}", format.short_date(day as i32, month as i32, year as i32), format.time((rest / 3600) as i32, (rest % 3600 / 60) as i32))
}

/// Make the dialog's folder view at `rect`: the list view, its image
/// lists (the system's), its columns, in the view the program's last
/// dialog was left in (Details at first).
pub fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, wide: bool, (x, y, width, height): (i32, i32, i32, i32), several: bool) {
    let style = LIST_STYLE | if several { 0 } else { LVS_SINGLESEL };
    let list = user::create_window(ctx, memory, CreateParams { class: "SysListView32".into(), style, x, y, width, height, parent: dialog, menu: VIEW_ID, wide, ..CreateParams::default() });
    if list == 0 {
        return;
    }
    let view = ctx.shared.borrow().ext.find::<LastView>().and_then(|last| last.0).unwrap_or(DETAILS);
    with_view(ctx, dialog, |v| *v = Shown { list, view, ..Shown::default() });
    // LVSIL_NORMAL and LVSIL_SMALL.
    for (which, small) in [(0, false), (1, true)] {
        let images = file_info(ctx, memory, "C:\\", true, small).images;
        if images != 0 {
            user::send(ctx, memory, list, LVM_SETIMAGELIST, which, images);
        }
    }
    for (index, (name, width, format)) in COLUMNS.iter().enumerate() {
        // LVCF_FMT | LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM.
        send_with(ctx, memory, list, LVM_INSERTCOLUMNW, index as u32, &crate::win32::x64::LVCOLUMN, &[(0, 0xF), (1, *format), (2, *width), (5, index as u32)], Some((3, name)));
    }
    apply(ctx, memory, dialog);
}

/// Put the list view in the dialog's view: by LVM_SETVIEW, which answers
/// 1 in comctl32 version 6. Version 5 has no such message and answers 0
/// (#2433): its view is its style's, and tiles, which it does not have,
/// are large icons.
fn apply(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let (list, command) = with_view(ctx, dialog, |v| (v.list, v.view));
    let view = VIEWS.iter().find(|v| v.0 == command).map_or(LV_VIEW_DETAILS, |v| v.2);
    if list != 0 && user::send(ctx, memory, list, LVM_SETVIEW, view, 0) == 0 {
        restyle(ctx, memory, list, LVS_TYPEMASK, if view == LV_VIEW_TILE { LV_VIEW_ICON } else { view });
    }
}

/// The list's style with `bits` in place of what it has of `mask`, by
/// SetWindowLong(GWL_STYLE): the list hears WM_STYLECHANGED. The style is
/// the one GetWindowLong says, WS_VISIBLE in it (without it the list
/// would leave the screen).
fn restyle(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, mask: u32, bits: u32) {
    const GWL_STYLE: u32 = -16i32 as u32;
    let style = call(ctx, memory, "USER32.dll", "GetWindowLongW", &[list, GWL_STYLE]);
    call(ctx, memory, "USER32.dll", "SetWindowLongW", &[list, GWL_STYLE, style & !mask | bits]);
}

/// What `item`'s tile shows under its name: its type, the subitem of that
/// column (LVM_SETTILEINFO). A tile has room for one such line as the
/// list is made, so no LVM_SETTILEVIEWINFO is needed. Version 5 answers 0
/// and changes nothing.
pub fn tile_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, item: u32) {
    let layout = &crate::win32::x64::LVTILEINFO;
    let size = layout.size(memory.ptr_size() == 8);
    // The structure, then its puColumns' one column.
    let block = user::scratch(ctx, size + 4);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let _ = memory.write_u32(block + size, TYPE_COLUMN);
    let info = Fields::new(memory, layout, block);
    for (field, value) in [(0, size), (1, item), (2, 1), (3, block + size)] {
        info.set(memory, field, value);
    }
    user::send(ctx, memory, list, LVM_SETTILEINFO, 0, block);
    user::free_scratch(ctx, block);
}

/// Fill the view with the dialog's entries: each its name as the shell
/// shows it, its image, and for Details when it was written, its type
/// and (a file's) size; Tiles show the type under the name.
pub(super) fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let list = list_of(ctx, dialog);
    let Some((entries, targets)) = with_state(ctx, dialog, |s| (s.entries.clone(), s.targets.clone())).filter(|_| list != 0) else {
        return;
    };
    with_view(ctx, dialog, |v| v.quiet = true);
    user::send(ctx, memory, list, LVM_DELETEALLITEMS, 0, 0);
    for (index, (name, is_dir)) in entries.iter().enumerate() {
        let target = targets.get(index).map(String::as_str).unwrap_or_default();
        let host = Some(target).filter(|t| !t.is_empty() && !shell::is_place(t)).and_then(|t| host_folder(ctx, t));
        let info = file_info(ctx, memory, if host.is_some() { target } else { name }, *is_dir, true);
        let shown = if *is_dir || info.shown.is_empty() { name.clone() } else { info.shown.clone() };
        let item = index as u32;
        send_with(ctx, memory, list, LVM_INSERTITEMW, 0, &crate::win32::x64::LVITEM, &[(0, LVIF_TEXT | LVIF_IMAGE | LVIF_PARAM), (1, item), (7, info.image), (8, item)], Some((5, &shown)));
        let modified = host.as_deref().map(|host| modified_text(ctx, host)).unwrap_or_default();
        let size = host.as_deref().filter(|_| !*is_dir).and_then(|host| std::fs::metadata(host).ok()).map(|m| size_text(m.len())).unwrap_or_default();
        for (column, text) in [(1, &modified), (TYPE_COLUMN, &info.kind), (3, &size)] {
            if !text.is_empty() {
                send_with(ctx, memory, list, LVM_SETITEMTEXTW, item, &crate::win32::x64::LVITEM, &[(2, column)], Some((5, text)));
            }
        }
        tile_line(ctx, memory, list, item);
    }
    with_view(ctx, dialog, |v| v.quiet = false);
}

/// Select entry `index` alone, in lst1 (what the dialog reads) and in
/// the view, where it is brought into sight. The hook is not told.
pub(super) fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, index: usize) {
    let lst1 = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(lst1) {
        window.control.selected = index as i32;
        window.control.marked = vec![index];
    }
    let list = list_of(ctx, dialog);
    if list == 0 {
        return;
    }
    with_view(ctx, dialog, |v| v.quiet = true);
    let both = LVIS_SELECTED | LVIS_FOCUSED;
    send_with(ctx, memory, list, LVM_SETITEMSTATE, u32::MAX, &crate::win32::x64::LVITEM, &[(3, 0), (4, both)], None);
    send_with(ctx, memory, list, LVM_SETITEMSTATE, index as u32, &crate::win32::x64::LVITEM, &[(3, both), (4, both)], None);
    user::send(ctx, memory, list, LVM_ENSUREVISIBLE, index as u32, 0);
    with_view(ctx, dialog, |v| v.quiet = false);
}

/// The user changed the view's selection: lst1 takes it (the caret's
/// item, and every selected one where several may be), and the dialog
/// does what a change of its list's selection does.
fn selection_taken(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let list = list_of(ctx, dialog);
    let mut marked = Vec::new();
    let mut from = u32::MAX;
    loop {
        from = user::send(ctx, memory, list, LVM_GETNEXTITEM, from, LVNI_SELECTED);
        if from == u32::MAX || marked.len() > 0xFFFF {
            break;
        }
        marked.push(from as usize);
    }
    let caret = user::send(ctx, memory, list, LVM_GETNEXTITEM, u32::MAX, LVNI_FOCUSED) as i32;
    let selected = if marked.contains(&(caret as usize)) { caret } else { marked.last().map_or(-1, |&last| last as i32) };
    let lst1 = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(lst1) {
        window.control.selected = selected;
        window.control.marked = marked;
    }
    selection_changed(ctx, memory, dialog);
}

/// One item of the views' menu, as GetMenuItemInfo would say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MenuItem {
    pub id: u32,
    pub text: &'static str,
    pub separator: bool,
    /// A view's radio mark, a switch's check mark.
    pub checked: bool,
    pub greyed: bool,
}

/// The views' menu for the dialog as it is: the views, the one shown
/// marked; a separator; the two switches, greyed in List and Details.
pub(super) fn menu_items(ctx: &ApiContext, dialog: u32) -> Vec<MenuItem> {
    let (view, auto_arrange, align_to_grid) = shown(ctx, dialog);
    let rows = VIEWS.iter().any(|v| v.0 == view && matches!(v.2, LV_VIEW_LIST | LV_VIEW_DETAILS));
    let item = |id: u32, text: &'static str, checked: bool, greyed: bool| MenuItem { id, text, separator: false, checked, greyed };
    VIEWS
        .iter()
        .map(|&(id, text, _)| item(id, text, id == view, false))
        .chain([MenuItem { id: u32::MAX, text: "", separator: true, checked: false, greyed: true }])
        .chain([item(AUTO_ARRANGE, "&Auto arrange", auto_arrange && !rows, rows), item(ALIGN_TO_GRID, "Al&ign to grid", align_to_grid && !rows, rows)])
        .collect()
}

/// The views button was pressed: its menu drops at the button's left
/// bottom corner, and what is chosen is done.
fn drop_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, toolbar: u32) {
    let menu = call(ctx, memory, "USER32.dll", "CreatePopupMenu", &[]);
    if menu == 0 {
        return;
    }
    let items = menu_items(ctx, dialog);
    for item in &items {
        // MF_SEPARATOR; MF_CHECKED, MF_GRAYED.
        let flags = if item.separator { 0x800 } else { 0 } | if item.checked { 0x8 } else { 0 } | if item.greyed { 0x1 } else { 0 };
        let units: Vec<u8> = item.text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let block = user::scratch(ctx, units.len() as u32);
        if block != 0 {
            let _ = memory.write_bytes(block, &units);
            call(ctx, memory, "USER32.dll", "AppendMenuW", &[menu, flags, item.id, block]);
            user::free_scratch(ctx, block);
        }
    }
    if let Some(marked) = items.iter().find(|item| item.checked && VIEWS.iter().any(|v| v.0 == item.id)) {
        // (By command: the views' ids go down from the first.)
        call(ctx, memory, "USER32.dll", "CheckMenuRadioItem", &[menu, VIEWS[VIEWS.len() - 1].0, VIEWS[0].0, marked.id, 0]);
    }
    // The button's left bottom corner on the screen.
    let rect = user::scratch(ctx, 16);
    let (mut x, mut y) = user::window_screen_origin(&ctx.shared.borrow().gui, toolbar);
    if rect != 0 {
        let _ = memory.write_bytes(rect, &[0; 16]);
        user::send(ctx, memory, toolbar, TB_GETRECT, bars::VIEWS, rect);
        x += memory.read_u32(rect).unwrap_or(0) as i32;
        y += memory.read_u32(rect + 12).unwrap_or(0) as i32;
        user::free_scratch(ctx, rect);
    }
    // TPM_RETURNCMD | TPM_NONOTIFY.
    let chosen = call(ctx, memory, "USER32.dll", "TrackPopupMenu", &[menu, 0x180, x as u32, y as u32, 0, dialog, 0]);
    call(ctx, memory, "USER32.dll", "DestroyMenu", &[menu]);
    if chosen != 0 && user::is_window(ctx, dialog) {
        choose(ctx, memory, dialog, chosen);
    }
}

/// An item of the views' menu was chosen: the view is shown (and is the
/// one the program's next dialog comes up in), or a switch is turned.
/// False for a command that is none of the menu's, or greyed.
pub fn choose(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, command: u32) -> bool {
    if !menu_items(ctx, dialog).iter().any(|item| item.id == command && !item.separator && !item.greyed) {
        return false;
    }
    let list = list_of(ctx, dialog);
    match command {
        AUTO_ARRANGE => {
            let on = with_view(ctx, dialog, |v| {
                v.auto_arrange = !v.auto_arrange;
                v.auto_arrange
            });
            restyle(ctx, memory, list, LVS_AUTOARRANGE, if on { LVS_AUTOARRANGE } else { 0 });
        }
        ALIGN_TO_GRID => {
            let on = with_view(ctx, dialog, |v| {
                v.align_to_grid = !v.align_to_grid;
                v.align_to_grid
            });
            user::send(ctx, memory, list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_SNAPTOGRID, if on { LVS_EX_SNAPTOGRID } else { 0 });
        }
        view => {
            with_view(ctx, dialog, |v| v.view = view);
            ctx.shared.borrow_mut().ext.get_mut::<LastView>().0 = Some(view);
            apply(ctx, memory, dialog);
        }
    }
    true
}

/// Start typing entry `index`'s name in the list (LVM_EDITLABEL).
pub(super) fn rename(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, index: usize) {
    let list = list_of(ctx, dialog);
    if list != 0 {
        user::set_focus(ctx, memory, list);
        user::send(ctx, memory, list, LVM_EDITLABELW, index as u32, 0);
    }
}

/// Whether entry `index` can be renamed: something of the disk.
fn renamable(ctx: &ApiContext, dialog: u32, index: usize) -> bool {
    with_state(ctx, dialog, |s| match (s.entries.get(index), s.targets.get(index)) {
        // (What a place lists goes by the place's name for it.)
        (Some(_), Some(target)) => !shell::is_place(&s.folder) && !shell::is_place(target) && target.trim_end_matches('\\').len() > 2,
        _ => false,
    })
    .unwrap_or(false)
}

/// A name was typed for entry `index`: the file or folder is renamed on
/// the disk (a file whose extension the list does not show keeps it),
/// and the entry is that name. False when it cannot be: no name, a
/// character no name has or a name that is there already (each said in
/// a box, `filedlg_rename`).
pub(super) fn renamed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, index: usize, typed: &str) -> bool {
    let typed = typed.trim();
    if typed.is_empty() || !renamable(ctx, dialog, index) {
        return false;
    }
    if typed.contains(naming::NOT_IN_A_NAME) {
        naming::refused(ctx, memory, dialog);
        return false;
    }
    let Some(((old, is_dir), target)) = with_state(ctx, dialog, |s| (s.entries[index].clone(), s.targets[index].clone())) else {
        return false;
    };
    // (What the list shows of a file: its name, perhaps without its
    // extension.)
    let hidden = if is_dir { None } else { Some(file_info(ctx, memory, &target, false, true).shown).filter(|shown| !shown.is_empty() && *shown != old).and_then(|_| extension_of(&old).map(str::to_string)) };
    let name = match hidden {
        Some(extension) => format!("{typed}.{extension}"),
        None => typed.to_string(),
    };
    let to = join(folder_of(&target).unwrap_or("C:\\"), &name);
    let (Some(from_host), Some(to_host)) = (host_folder(ctx, &target), host_folder(ctx, &to)) else {
        return false;
    };
    // (A name that is there: Windows asks in a box, `filedlg_rename`.)
    if to_host.exists() && !naming::taken(ctx, memory, dialog, is_dir, &name, (&from_host, &to_host), &to) {
        return false;
    }
    if std::fs::rename(from_host, to_host).is_err() {
        return false;
    }
    with_state(ctx, dialog, |s| {
        s.entries[index].0 = name.clone();
        s.targets[index] = to;
    });
    let lst1 = controls::dialog_item_of(ctx, dialog, FILE_LIST_ID);
    let text = super::shown(&(name, is_dir));
    if let Some(item) = ctx.shared.borrow_mut().gui.window_mut(lst1).and_then(|w| w.control.items.get_mut(index)) {
        *item = controls::list_item(text.encode_utf16().collect(), u64::from(is_dir));
    }
    true
}

/// The tooltip of one of the bars' buttons (None: it has none).
pub(super) fn tip(command: u32) -> Option<&'static str> {
    Some(match command {
        bars::BACK => "Go To Last Folder Visited",
        bars::UP => "Up One Level",
        bars::NEW_FOLDER => "Create New Folder",
        bars::VIEWS => "View Menu",
        // (Desktop, This PC, Network: OTW's own words.)
        41061 => "The files and folders on the desktop.",
        41063 => "The drives of this computer.",
        41064 => "The computers and devices on the network.",
        _ => return None,
    })
}

/// A WM_NOTIFY to the dialog (its NMHDR whole at `header`): the views
/// button's TBN_DROPDOWN, a bar's TTN_GETDISPINFO, and what the folder
/// view tells. None for a notification that is none of these.
pub(super) fn notified(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, header: u64) -> Option<u32> {
    let ptr = u64::from(memory.ptr_size());
    let hdr = Fields::new_at(memory, &crate::win32::x64::NMHDR, header);
    let (from, id, code) = (hdr.get32(memory, 0), hdr.get32(memory, 1), hdr.get32(memory, 2));
    // What follows the NMHDR, aligned to a pointer.
    let after = header + 3 * ptr;
    match code {
        TBN_DROPDOWN => {
            let is_bar = ctx.shared.borrow().gui.window(from).is_some_and(|w| w.parent == dialog && w.id == bars::TOOLBAR_ID && w.class == "ToolbarWindow32");
            // NMTOOLBAR.iItem.
            if !is_bar || memory.read_u32_at(after) != Some(bars::VIEWS) {
                return None;
            }
            drop_menu(ctx, memory, dialog, from);
            Some(0)
        }
        // NMTTDISPINFO: lpszText, szText[80], hinst, uFlags, lParam. The
        // text goes into szText, lpszText pointing to it.
        TTN_GETDISPINFOW | TTN_GETDISPINFOA => {
            let text = tip(id)?;
            let bytes: Vec<u8> = if code == TTN_GETDISPINFOW { text.encode_utf16().take(79).chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().take(79).chain([0]).collect() };
            let _ = memory.write_bytes_at(after + ptr, &bytes);
            let _ = memory.write_ptr_at(after, after + ptr);
            Some(0)
        }
        _ if from == 0 || from != list_of(ctx, dialog) => None,
        LVN_ITEMCHANGED => {
            let item = Fields::new_at(memory, &crate::win32::x64::NMLISTVIEW, header);
            let (new, old, changed) = (item.get32(memory, 6), item.get32(memory, 7), item.get32(memory, 8));
            if changed & LVIF_STATE != 0 && (new ^ old) & LVIS_SELECTED != 0 && !with_view(ctx, dialog, |v| v.quiet) {
                selection_taken(ctx, memory, dialog);
            }
            Some(0)
        }
        // NMLVKEYDOWN.wVKey: Backspace goes up as the Up button does
        // (filedlg2408.c, group more).
        LVN_KEYDOWN if memory.read_u32_at(after).map(|key| key & 0xFFFF) == Some(VK_BACK) => {
            command(ctx, memory, dialog, bars::UP, 0);
            Some(0)
        }
        // (NMITEMACTIVATE.iItem: -1 for a double click on no item.)
        NM_DBLCLK if memory.read_u32_at(after) == Some(u32::MAX) => Some(0),
        NM_DBLCLK | NM_RETURN => {
            command(ctx, memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
            Some(0)
        }
        // NMLVDISPINFO: the LVITEM after the header. TRUE refuses the
        // edit.
        LVN_BEGINLABELEDITW | LVN_BEGINLABELEDITA => {
            let index = Fields::new_at(memory, &crate::win32::x64::LVITEM, after).get32(memory, 1);
            Some(u32::from(!renamable(ctx, dialog, index as usize)))
        }
        // TRUE takes the name typed (pszText; none when it was given up).
        LVN_ENDLABELEDITW | LVN_ENDLABELEDITA => {
            let item = Fields::new_at(memory, &crate::win32::x64::LVITEM, after);
            let (index, text) = (item.get32(memory, 1), item.get(memory, 5));
            if text == 0 {
                return Some(0);
            }
            let typed = read_text_at(memory, text, code == LVN_ENDLABELEDITW);
            Some(u32::from(renamed(ctx, memory, dialog, index as usize, &typed)))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "filedlg_view_tests.rs"]
mod tests;

/// (The boxes of `filedlg_rename` and Backspace, with the list view of
/// the tests above.)
#[cfg(test)]
#[path = "filedlg_rename_tests.rs"]
mod rename_tests;
