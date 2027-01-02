//! SHELL32's SHBrowseForFolderA/W (#2264): the dialog in which the user
//! picks a folder. Here, beside the tree view it is made of. Measured
//! (`scripts/windows-oracle/shl2264.c`, part `browse`, the same on Windows
//! Server 2025 and 2022, 32-bit and 64-bit).
//!
//! * The dialog is a `#32770` window of real controls with Windows' ids
//!   and places: 14146 lpszTitle, 14147 the status text (shown with
//!   BIF_STATUSTEXT), 14148 the name to type (BIF_EDITBOX), 14145 the
//!   tree, IDOK, IDCANCEL; with BIF_NEWDIALOGSTYLE the tree is 100, the
//!   name's label 14152 and 14150 makes a new folder (hidden with
//!   BIF_NONEWFOLDERBUTTON).
//! * The callback hears BFFM_INITIALIZED before the dialog is shown,
//!   BFFM_SELCHANGED with the item list chosen, OK enabled or not by then
//!   (with BIF_RETURNONLYFSDIRS only a file-system folder enables it), and
//!   with BIF_VALIDATE BFFM_VALIDATEFAILED with a typed name that is
//!   nothing: 0 lets the dialog go, with no folder.
//! * The root is chosen before BFFM_INITIALIZED when it is the desktop
//!   (pidlRoot NULL) or the dialog is a new style one; else after it,
//!   unless the callback chose another or there is a name to type.
//! * BFFM_SETSELECTION of a path that is not there does nothing.
//! * OK gives the item list, its name in pszDisplayName and its icon's
//!   index in iImage (not with the new style); Cancel gives NULL and leaves
//!   them.
//!
//! Not as Windows: the new style's dialog has a fixed size, its tree no
//! window around it, no drag and drop, no shortcut menu, and a new folder
//! keeps the name it is made with; the first SELCHANGED comes once, not
//! twice; BFFM_IUNKNOWN is not sent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::security::FileOp;
use crate::win32::user::{self, CreateParams};
use crate::win32::x64::{Layout, View, F, NMHDR, TVITEM};
use crate::win32::{controls, shellfolder, unicode, ApiContext, GuestMemory};

const BIF_RETURNONLYFSDIRS: u32 = 0x1;
const BIF_STATUSTEXT: u32 = 0x4;
const BIF_EDITBOX: u32 = 0x10;
const BIF_VALIDATE: u32 = 0x20;
const BIF_NEWDIALOGSTYLE: u32 = 0x40;
const BIF_NONEWFOLDERBUTTON: u32 = 0x200;
const BIF_BROWSEINCLUDEFILES: u32 = 0x4000;

const BFFM_INITIALIZED: u64 = 1;
const BFFM_SELCHANGED: u64 = 2;
const BFFM_VALIDATEFAILEDA: u64 = 3;
const BFFM_VALIDATEFAILEDW: u64 = 4;
const BFFM_SETSTATUSTEXTA: u32 = 0x464;
const BFFM_ENABLEOK: u32 = 0x465;
const BFFM_SETSELECTIONA: u32 = 0x466;
const BFFM_SETSELECTIONW: u32 = 0x467;
const BFFM_SETSTATUSTEXTW: u32 = 0x468;
const BFFM_SETOKTEXT: u32 = 0x469;
const BFFM_SETEXPANDED: u32 = 0x46A;

const IDOK: u32 = 1;
const IDCANCEL: u32 = 2;
const TREE: u32 = 14145;
const NEW_STYLE_TREE: u32 = 100;
const TITLE: u32 = 14146;
const STATUS: u32 = 14147;
const NAME: u32 = 14148;
const NEW_FOLDER: u32 = 14150;
const NAME_LABEL: u32 = 14152;

const WM_NOTIFY: u32 = 0x004E;
const TVM_EXPAND: u32 = 0x1102;
const TVM_SETIMAGELIST: u32 = 0x1109;
const TVM_SELECTITEM: u32 = 0x110B;
const TVM_ENSUREVISIBLE: u32 = 0x1114;
const TVM_INSERTITEMW: u32 = 0x1132;
const TVM_SETITEMW: u32 = 0x113F;
const TVI_ROOT: u32 = 0xFFFF_0000;
const TVI_LAST: u32 = 0xFFFF_0002;
const TVIF_CHILDREN: u32 = 0x40;
const TVN_SELCHANGEDA: u32 = -402i32 as u32;
const TVN_SELCHANGEDW: u32 = -451i32 as u32;
const TVN_ITEMEXPANDINGA: u32 = -405i32 as u32;
const TVN_ITEMEXPANDINGW: u32 = -454i32 as u32;

/// CLSID_MyComputer, the item list of This PC.
const CSIDL_DRIVES: u32 = 0x11;
const CSIDL_DESKTOPDIRECTORY: u32 = 0x10;

/// BROWSEINFO: hwndOwner, pidlRoot, pszDisplayName, lpszTitle, ulFlags,
/// lpfn, lParam, iImage.
const BROWSEINFO: Layout = Layout::new(&[F::P, F::P, F::P, F::P, F::D, F::P, F::P, F::D]);

/// The dialog's style and client area, a control's id, class, text, style
/// and place, as the probe printed them.
type Control = (u32, &'static str, &'static str, u32, (i32, i32, i32, i32));
const STYLE: u32 = 0x04C8_08CC;
const NEW_STYLE: u32 = 0x84CC_08CC;
const EX_STYLE: u32 = 0x0001_0101;
const CLIENT: (i32, i32) = (318, 306);
const NEW_CLIENT: (i32, i32) = (318, 288);
const VISIBLE: u32 = 0x1000_0000;
const DISABLED: u32 = 0x0800_0000;

fn controls_of(flags: u32) -> Vec<Control> {
    let named = flags & BIF_EDITBOX != 0;
    if flags & BIF_NEWDIALOGSTYLE != 0 {
        let for_name = 0x4000_0000 | if named { VISIBLE } else { DISABLED };
        let for_folder = 0x4001_0000 | if flags & BIF_NONEWFOLDERBUTTON == 0 { VISIBLE } else { 0 };
        return vec![
            (TITLE, "Static", "", 0x5002_0000, (15, 11, 288, 39)),
            // (WS_BORDER for the window Windows has around it.)
            (NEW_STYLE_TREE, "SysTreeView32", "", 0x5681_4E29, (15, 57, 288, if named { 148 } else { 184 })),
            (NAME_LABEL, "Static", "&Folder:", for_name | 0x2_0000, (15, 224, 45, 13)),
            (NAME, "Edit", "", for_name | 0x1_0080, (68, 218, 236, 23)),
            (NEW_FOLDER, "Button", "&Make New Folder", for_folder, (15, 254, 105, 23)),
            (IDOK, "Button", "OK", 0x5001_0001, (147, 254, 75, 23)),
            (IDCANCEL, "Button", "Cancel", 0x5001_0000, (228, 254, 75, 23)),
        ];
    }
    let status = flags & BIF_STATUSTEXT != 0;
    let mut controls = vec![(TITLE, "Static", "", 0x5002_0000, (11, 11, 296, 33)), (STATUS, "Static", "", 0x4002_0000 | if status { VISIBLE } else { 0 }, (11, 44, 296, 20))];
    if named {
        controls.push((NAME, "Edit", "", 0x5001_0080, (13, 44, 296, 20)));
    }
    let place = if named { (13, 68, 292, 180) } else if status { (11, 68, 296, 182) } else { (13, 44, 292, 204) };
    controls.push((TREE, "SysTreeView32", "", 0x5001_4001, place));
    controls.push((IDOK, "Button", "OK", 0x5003_0001, (150, 270, 75, 23)));
    controls.push((IDCANCEL, "Button", "Cancel", 0x5003_0000, (231, 270, 75, 23)));
    controls
}

/// What a tree's item stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Desktop,
    Computer,
    /// A drive, folder or file by its path.
    Path(String),
}

impl Place {
    fn path(&self) -> Option<&str> {
        match self {
            Place::Path(path) => Some(path),
            _ => None,
        }
    }

    /// Its item list, without the end.
    fn list(&self) -> Vec<u8> {
        match self {
            Place::Desktop => Vec::new(),
            Place::Computer => shellfolder::special_items(CSIDL_DRIVES).unwrap_or_default(),
            Place::Path(path) => shellfolder::path_items("", path).unwrap_or_default(),
        }
    }

    fn of_list(memory: &mut dyn GuestMemory, list: u64) -> Option<Place> {
        let items = shellfolder::read_items_at(memory, list);
        if items.is_empty() {
            return Some(Place::Desktop);
        }
        match shellfolder::items_path("", &items) {
            Some(path) => Some(Place::Path(path)),
            None if items.len() == 1 => Some(Place::Computer),
            None => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Node {
    place: Place,
    name: String,
    icon: u32,
    children: Vec<u32>,
    /// Its folders are in the tree.
    filled: bool,
}

/// A dialog up.
#[derive(Debug, Default)]
struct State {
    wide: bool,
    flags: u32,
    callback: u64,
    data: u64,
    root: u32,
    nodes: std::collections::HashMap<u32, Node>,
    selected: u32,
    /// What OK chose.
    chosen: Option<(Place, String, u32)>,
}

/// The dialogs up, by window.
#[derive(Debug, Default)]
struct Dialogs(std::collections::HashMap<u32, State>);

fn with_state<R>(ctx: &ApiContext, dialog: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.get_mut(&dialog).map(f)
}

fn is_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<Dialogs>().is_some_and(|dialogs| dialogs.0.contains_key(&hwnd))
}

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "SHBrowseForFolder" | "SHBrowseForFolderA" | "SHBrowseForFolderW").then_some(1)
}

/// SHBrowseForFolder(&BROWSEINFO): the item list chosen, or NULL.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    if a[0] == 0 {
        return Some(0);
    }
    let wide = name.ends_with('W');
    let info = View::new_at(memory, &BROWSEINFO, a[0]);
    let [owner, root, display, title] = [0, 1, 2, 3].map(|field| info.get(memory, field));
    let flags = info.get32(memory, 4);
    let state = State { wide, flags, callback: info.get(memory, 5), data: info.get(memory, 6), ..State::default() };
    let title = if title == 0 { Vec::new() } else { text_at(memory, title, wide) };
    let root = if root == 0 { Some(Place::Desktop) } else { Place::of_list(memory, root) };
    let Some((place, name, icon)) = root.and_then(|root| run(ctx, memory, owner as u32, state, root, &title)) else {
        return Some(0);
    };
    if display != 0 {
        let units: Vec<u16> = name.encode_utf16().take(259).collect();
        write_text(memory, display, &units, wide);
    }
    if flags & BIF_NEWDIALOGSTYLE == 0 {
        info.set(memory, 7, icon);
    }
    Some(shellfolder::alloc_list(ctx, memory, &place.list()).into())
}

fn text_at(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Vec<u16> {
    if wide {
        unicode::read_wstr_at(memory, at)
    } else {
        unicode::cp_to_wide(unicode::ACP, &crate::win32::read_cstr_at(memory, at))
    }
}

fn write_text(memory: &mut dyn GuestMemory, at: u64, units: &[u16], wide: bool) {
    if wide {
        unicode::write_wide_at(memory, at, units, true);
    } else {
        let _ = memory.write_bytes_at(at, &[unicode::wide_to_cp(unicode::ACP, units), vec![0]].concat());
    }
}

/// Show the dialog and wait for the user.
fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, state: State, root: Place, title: &[u16]) -> Option<(Place, String, u32)> {
    if !user::interactive(ctx, memory) {
        return None;
    }
    let owner_top = if owner != 0 { user::owner_top(ctx, owner) } else { ctx.shared.borrow().gui.active_hwnd };
    let dialog = open(ctx, memory, owner_top, state, root, title)?;
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    if user::is_window(ctx, dialog) {
        user::show_window(ctx, memory, dialog, 5);
        // (The old style's edit comes before its tree.)
        let edit = with_state(ctx, dialog, |state| state.flags & (BIF_EDITBOX | BIF_NEWDIALOGSTYLE) == BIF_EDITBOX) == Some(true);
        let first = if edit { item(ctx, dialog, NAME) } else { tree_of(ctx, dialog) };
        user::set_focus(ctx, memory, first);
    }
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    close(ctx, memory, dialog, owner_top, result)
}

/// The dialog gone: what was chosen, when it ended with OK.
fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner_top: u32, result: u32) -> Option<(Place, String, u32)> {
    let state = ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.remove(&dialog);
    if !memory.stopping() {
        user::destroy_window(ctx, memory, dialog);
        if owner_top != 0 && user::is_window(ctx, owner_top) {
            user::activate(ctx, memory, owner_top, 1);
        }
    }
    state.and_then(|state| state.chosen).filter(|_| result == IDOK)
}

/// Make the dialog, its tree with `root` in it, and tell the callback.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner_top: u32, state: State, root: Place, title: &[u16]) -> Option<u32> {
    let (flags, wide) = (state.flags, state.wide);
    let new_style = flags & BIF_NEWDIALOGSTYLE != 0;
    let (style, client) = if new_style { (NEW_STYLE, NEW_CLIENT) } else { (STYLE, CLIENT) };
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, EX_STYLE, false);
    let (width, height) = (client.0 + l + r, client.1 + t + b);
    let area = user::work_area(&ctx.shared.borrow().gui);
    let (x, y) = ((area.left + area.right - width) / 2, (area.top + area.bottom - height) / 2);
    let titled = |text: &[u16]| (unicode::ansi_per_unit(text), Some(text.to_vec()));
    let (caption, caption_wide) = titled(&"Browse For Folder".encode_utf16().collect::<Vec<_>>());
    let dialog = user::create_window(
        ctx,
        memory,
        CreateParams { ex_style: EX_STYLE, class: "#32770".into(), title: caption, title_wide: caption_wide, style, x, y, width, height, parent: owner_top, wide, ..CreateParams::default() },
    );
    if dialog == 0 {
        return None;
    }
    // DLGWINDOWEXTRA: DWLP_MSGRESULT, DWLP_DLGPROC, DWLP_USER.
    let extra = if ctx.shared.borrow().x64 { 48 } else { 12 };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(extra, 0);
    }
    ctx.shared.borrow_mut().gui.ext.get_mut::<Dialogs>().0.insert(dialog, state);
    for (id, class, text, style, (x, y, width, height)) in controls_of(flags) {
        let units: Vec<u16> = if id == TITLE { title.to_vec() } else { text.encode_utf16().collect() };
        let (title, title_wide) = titled(&units);
        // WS_EX_CLIENTEDGE for the edit, else WS_EX_NOPARENTNOTIFY.
        let ex_style = if class == "Edit" { 0x204 } else { 4 };
        user::create_window(ctx, memory, CreateParams { ex_style, class: class.into(), title, title_wide, style, x, y, width, height, parent: dialog, menu: id, wide, ..CreateParams::default() });
    }
    controls::use_shell_font(ctx, dialog);
    let tree = tree_of(ctx, dialog);
    let first = root == Place::Desktop || new_style;
    let node = node_of(ctx, memory, root);
    let images = file_info(ctx, memory, "C:\\", true).images;
    user::send(ctx, memory, tree, TVM_SETIMAGELIST, 0, images);
    let root = insert(ctx, memory, dialog, 0, node);
    with_state(ctx, dialog, |state| state.root = root);
    expand(ctx, memory, dialog, root);
    if first {
        choose(ctx, memory, dialog, root);
    }
    tell(ctx, memory, dialog, BFFM_INITIALIZED, 0);
    if flags & BIF_EDITBOX == 0 && with_state(ctx, dialog, |state| state.selected) == Some(0) {
        choose(ctx, memory, dialog, root);
    }
    Some(dialog)
}

fn item(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    controls::dialog_item_of(ctx, dialog, id)
}

fn tree_of(ctx: &ApiContext, dialog: u32) -> u32 {
    match item(ctx, dialog, TREE) {
        0 => item(ctx, dialog, NEW_STYLE_TREE),
        tree => tree,
    }
}

/// The callback's answer, 0 without one.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message: u64, value: u64) -> u32 {
    match with_state(ctx, dialog, |state| (state.callback, state.data)) {
        Some((callback, data)) if callback != 0 => memory.call_guest_at(callback, &[dialog.into(), message, value, data]).unwrap_or(0) as u32,
        _ => 0,
    }
}

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |outcome| outcome.value)
}

fn set_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: u32, units: &[u16]) {
    let block = user::scratch(ctx, units.len() as u32 * 2 + 2);
    if window != 0 && block != 0 {
        unicode::write_wide(memory, block, units, true);
        api(ctx, memory, "USER32.dll", "SetWindowTextW", &[window, block]);
    }
    user::free_scratch(ctx, block);
}

// ── The tree ─────────────────────────────────────────────────────────────

struct Info {
    images: u32,
    icon: u32,
}

/// The system's small images and the index of a path's in them.
fn file_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, folder: bool) -> Info {
    // SHFILEINFOW: hIcon, iIcon, dwAttributes, two names.
    let size = memory.ptr_size() + 8 + 520 + 160;
    let units: Vec<u16> = path.encode_utf16().collect();
    let block = user::scratch(ctx, size + units.len() as u32 * 2 + 2);
    if block == 0 {
        return Info { images: 0, icon: 0 };
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    unicode::write_wide(memory, block + size, &units, true);
    // SHGFI_SYSICONINDEX, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES.
    let images = api(ctx, memory, "SHELL32.dll", "SHGetFileInfoW", &[block + size, if folder { 0x10 } else { 0x80 }, block, size, 0x4011]);
    let icon = memory.read_u32(block + memory.ptr_size()).unwrap_or(0);
    user::free_scratch(ctx, block);
    Info { images, icon }
}

fn host(ctx: &ApiContext, path: &str) -> Option<std::path::PathBuf> {
    crate::win32::crt::resolve(ctx, path.as_bytes(), FileOp::Read).ok()
}

fn is_folder(ctx: &ApiContext, path: &str) -> bool {
    host(ctx, path).is_some_and(|host| host.is_dir())
}

fn node_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, place: Place) -> Node {
    let name = match &place {
        Place::Desktop => "Desktop".into(),
        Place::Computer => "This PC".into(),
        Place::Path(path) => {
            let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
            shellfolder::display_name(path, is_folder(ctx, path), &hkcu)
        }
    };
    let icon = place.path().map_or(0, |path| file_info(ctx, memory, path, is_folder(ctx, path)).icon);
    Node { place, name, icon, children: Vec::new(), filled: false }
}

/// The folder whose files are on the user's desktop.
fn desktop_folder(ctx: &ApiContext) -> Option<String> {
    crate::win32::security::profile::special_folder(&ctx.shared.borrow().token, CSIDL_DESKTOPDIRECTORY)
}

/// What is below `place`, in Explorer's order.
fn below(ctx: &ApiContext, place: &Place, files: bool) -> Vec<Place> {
    match place {
        Place::Desktop => {
            let desktop = desktop_folder(ctx).map(|path| below(ctx, &Place::Path(path), files)).unwrap_or_default();
            [vec![Place::Computer], desktop].concat()
        }
        Place::Computer => {
            let letters = crate::win32::crt::drive_letters();
            (0..26u8).filter(|bit| letters & 1 << bit != 0).map(|bit| Place::Path(format!("{}:\\", char::from(b'A' + bit)))).collect()
        }
        Place::Path(path) => {
            let Some(entries) = host(ctx, path).and_then(|host| std::fs::read_dir(host).ok()) else {
                return Vec::new();
            };
            let mut names: Vec<(bool, String)> = entries.flatten().map(|entry| (entry.path().is_dir(), entry.file_name().to_string_lossy().into_owned())).filter(|(folder, _)| *folder || files).collect();
            names.sort_by_cached_key(|(folder, name)| (!*folder, crate::win32::collate::sort_key(name)));
            names.into_iter().map(|(_, name)| Place::Path(joined(path, &name))).collect()
        }
    }
}

fn joined(folder: &str, name: &str) -> String {
    format!("{}\\{name}", folder.trim_end_matches('\\'))
}

/// A TVITEM (and what is before it, `head`) with `fields` and a text sent
/// to the tree.
fn send_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, tree: u32, message: u32, head: &[u32], fields: &[(usize, u32)], text: &str) -> u32 {
    let pointer = memory.ptr_size();
    let size = head.len() as u32 * pointer + TVITEM.size(pointer == 8);
    let units: Vec<u16> = text.encode_utf16().collect();
    let block = user::scratch(ctx, size + units.len() as u32 * 2 + 2);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    for (at, value) in (0..).zip(head) {
        let _ = memory.write_u32(block + at * pointer, *value);
    }
    let view = View::new(memory, &TVITEM, block + head.len() as u32 * pointer);
    for &(field, value) in fields {
        view.set(memory, field, value);
    }
    unicode::write_wide(memory, block + size, &units, true);
    view.set(memory, 4, block + size);
    let answer = user::send(ctx, memory, tree, message, 0, block);
    user::free_scratch(ctx, block);
    answer
}

/// `node` as the last below the item `parent` (0: the root).
fn insert(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, parent: u32, node: Node) -> u32 {
    let files = with_state(ctx, dialog, |state| state.flags & BIF_BROWSEINCLUDEFILES != 0).unwrap_or(false);
    let more = !below(ctx, &node.place, files).is_empty();
    // TVIF_TEXT, TVIF_IMAGE, TVIF_SELECTEDIMAGE, TVIF_CHILDREN.
    let fields = [(0, 0x23 | TVIF_CHILDREN), (6, node.icon), (7, node.icon), (8, more.into())];
    let head = [if parent == 0 { TVI_ROOT } else { parent }, TVI_LAST];
    let handle = send_item(ctx, memory, tree_of(ctx, dialog), TVM_INSERTITEMW, &head, &fields, &node.name);
    with_state(ctx, dialog, |state| {
        state.nodes.insert(handle, node);
        if let Some(parent) = state.nodes.get_mut(&parent) {
            parent.children.push(handle);
        }
    });
    handle
}

/// The item's folders put in the tree, once.
fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, handle: u32) {
    let asked = with_state(ctx, dialog, |state| {
        let files = state.flags & BIF_BROWSEINCLUDEFILES != 0;
        let node = state.nodes.get_mut(&handle).filter(|node| !node.filled)?;
        node.filled = true;
        Some((node.place.clone(), files))
    });
    let Some((place, files)) = asked.flatten() else { return };
    for place in below(ctx, &place, files) {
        let node = node_of(ctx, memory, place);
        insert(ctx, memory, dialog, handle, node);
    }
}

fn expand(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, handle: u32) {
    fill(ctx, memory, dialog, handle);
    user::send(ctx, memory, tree_of(ctx, dialog), TVM_EXPAND, 2, handle);
}

fn choose(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, handle: u32) {
    let tree = tree_of(ctx, dialog);
    user::send(ctx, memory, tree, TVM_SELECTITEM, 9, handle);
    user::send(ctx, memory, tree, TVM_ENSUREVISIBLE, 0, handle);
}

/// The item of `place`, every folder on the way to it filled and
/// expanded; None when it is not in the tree.
fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, place: &Place) -> Option<u32> {
    let same = |a: &str, b: &str| a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase();
    // (The desktop's own folder is the desktop.)
    let desktop = desktop_folder(ctx);
    let is = |at: &Place| match (at, place) {
        (Place::Path(at), Place::Path(place)) => same(at, place),
        (Place::Desktop, Place::Path(place)) => desktop.as_deref().is_some_and(|desktop| same(desktop, place)),
        _ => at == place,
    };
    let holds = |at: &Place| match (at, place) {
        (Place::Path(at), Place::Path(place)) => {
            let at = at.trim_end_matches('\\').to_lowercase() + "\\";
            place.to_lowercase().starts_with(&at)
        }
        (Place::Computer, Place::Path(place)) => place.get(1..2) == Some(":"),
        _ => false,
    };
    let mut at = with_state(ctx, dialog, |state| state.root)?;
    for _ in 0..128 {
        let node = with_state(ctx, dialog, |state| state.nodes.get(&at).cloned())??;
        if is(&node.place) {
            return Some(at);
        }
        expand(ctx, memory, dialog, at);
        let children: Vec<(u32, Place)> = with_state(ctx, dialog, |state| {
            let children = state.nodes.get(&at).map(|node| node.children.clone()).unwrap_or_default();
            children.into_iter().filter_map(|child| Some((child, state.nodes.get(&child)?.place.clone()))).collect()
        })?;
        // (A folder on the desktop before the drive it is on.)
        let next = |wanted: &dyn Fn(&Place) -> bool| children.iter().filter(|(_, place)| wanted(place)).max_by_key(|(_, place)| place.path().map_or(0, str::len)).map(|(child, _)| *child);
        at = next(&is).or_else(|| next(&holds))?;
    }
    None
}

// ── What it is told ──────────────────────────────────────────────────────

fn selection_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, handle: u32) {
    let node = with_state(ctx, dialog, |state| {
        state.selected = handle;
        state.nodes.get(&handle).cloned().map(|node| (node, state.flags))
    });
    let Some((node, flags)) = node.flatten() else { return };
    let allowed = flags & BIF_RETURNONLYFSDIRS == 0 || node.place.path().is_some();
    user::enable_window(ctx, memory, item(ctx, dialog, IDOK), allowed);
    if flags & BIF_NEWDIALOGSTYLE != 0 {
        let folder = node.place.path().is_some_and(|path| is_folder(ctx, path));
        user::enable_window(ctx, memory, item(ctx, dialog, NEW_FOLDER), folder || node.place == Place::Desktop);
        set_text(ctx, memory, item(ctx, dialog, NAME), &node.name.encode_utf16().collect::<Vec<_>>());
    }
    let list = shellfolder::alloc_list(ctx, memory, &node.place.list());
    tell(ctx, memory, dialog, BFFM_SELCHANGED, list.into());
    ctx.shared.borrow().heap.free(list);
}

/// A new folder in the one selected, selected in its turn.
fn make_folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some((parent, Some(place))) = with_state(ctx, dialog, |state| (state.selected, state.nodes.get(&state.selected).map(|node| node.place.clone()))) else {
        return;
    };
    let folder = match place {
        Place::Path(path) => path,
        Place::Desktop => match desktop_folder(ctx) {
            Some(path) => path,
            None => return,
        },
        Place::Computer => return,
    };
    let names = (1..1000).map(|n| if n == 1 { "New folder".to_string() } else { format!("New folder ({n})") });
    let Some(path) = names.map(|name| joined(&folder, &name)).find(|path| host(ctx, path).is_none_or(|host| !host.exists())) else {
        return;
    };
    fill(ctx, memory, dialog, parent);
    let units: Vec<u16> = path.encode_utf16().collect();
    let block = user::scratch(ctx, units.len() as u32 * 2 + 2);
    unicode::write_wide(memory, block, &units, true);
    let made = api(ctx, memory, "KERNEL32.dll", "CreateDirectoryW", &[block, 0]);
    user::free_scratch(ctx, block);
    if made == 0 {
        return;
    }
    let node = node_of(ctx, memory, Place::Path(path));
    // (The parent may have had none.)
    send_item(ctx, memory, tree_of(ctx, dialog), TVM_SETITEMW, &[], &[(0, TVIF_CHILDREN), (1, parent), (8, 1)], "");
    let handle = insert(ctx, memory, dialog, parent, node);
    user::send(ctx, memory, tree_of(ctx, dialog), TVM_EXPAND, 2, parent);
    choose(ctx, memory, dialog, handle);
}

/// OK: the item selected, or the name typed.
fn accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some((flags, wide, node)) = with_state(ctx, dialog, |state| (state.flags, state.wide, state.nodes.get(&state.selected).cloned())) else {
        return;
    };
    let mut chosen = node.clone().map(|node| (node.place, node.name, node.icon));
    let edit = item(ctx, dialog, NAME);
    if flags & BIF_EDITBOX != 0 && edit != 0 {
        let units = ctx.shared.borrow().gui.window(edit).map(controls::edit_units).unwrap_or_default();
        let typed = String::from_utf16_lossy(&units).trim().to_string();
        if !typed.is_empty() && node.as_ref().is_none_or(|node| node.name != typed) {
            let below = node.as_ref().and_then(|node| node.place.path()).map(|folder| joined(folder, &typed));
            let whole = typed.get(1..2) == Some(":") || typed.starts_with("\\\\");
            let found = if whole { Some(typed.clone()) } else { below }.filter(|path| host(ctx, path).is_some_and(|host| host.is_dir() || (host.is_file() && flags & BIF_BROWSEINCLUDEFILES != 0)));
            if let Some(path) = found {
                let node = node_of(ctx, memory, Place::Path(path));
                chosen = Some((node.place, node.name, node.icon));
            } else if flags & BIF_VALIDATE != 0 {
                let block = user::scratch(ctx, units.len() as u32 * 2 + 2);
                write_text(memory, block.into(), &units, wide);
                let stays = tell(ctx, memory, dialog, if wide { BFFM_VALIDATEFAILEDW } else { BFFM_VALIDATEFAILEDA }, block.into()) != 0;
                user::free_scratch(ctx, block);
                if stays {
                    return;
                }
                chosen = None;
            }
        }
    }
    with_state(ctx, dialog, |state| state.chosen = chosen);
    controls::end_dialog_with(ctx, dialog, IDOK);
}

/// WM_COMMAND: whether `dialog` is one of these.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
    if !is_dialog(ctx, dialog) {
        return false;
    }
    match (id, code) {
        (IDOK, 0) => {
            let enabled = ctx.shared.borrow().gui.window(item(ctx, dialog, IDOK)).is_some_and(|ok| !ok.disabled);
            if enabled {
                accept(ctx, memory, dialog);
            }
        }
        (IDCANCEL, 0) => controls::end_dialog_with(ctx, dialog, IDCANCEL),
        (NEW_FOLDER, 0) => make_folder(ctx, memory, dialog),
        _ => {}
    }
    true
}

/// WM_NOTIFY from the tree and the BFFM_ messages, `lparam` whole. None:
/// not one of these dialogs, or none of these messages.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message: u32, wparam: u64, lparam: u64) -> Option<u32> {
    if !is_dialog(ctx, dialog) {
        return None;
    }
    match message {
        WM_NOTIFY => {
            let header = View::new_at(memory, &NMHDR, lparam);
            if header.get32(memory, 0) != tree_of(ctx, dialog) {
                return None;
            }
            // NMTREEVIEW: action, itemOld, itemNew after the NMHDR.
            let x64 = memory.ptr_size() == 8;
            let new = lparam + if x64 { 32 } else { 16 } + u64::from(TVITEM.size(x64));
            let handle = View::new_at(memory, &TVITEM, new).get32(memory, 1);
            match header.get32(memory, 2) {
                TVN_SELCHANGEDA | TVN_SELCHANGEDW => selection_changed(ctx, memory, dialog, handle),
                TVN_ITEMEXPANDINGA | TVN_ITEMEXPANDINGW => fill(ctx, memory, dialog, handle),
                _ => return None,
            }
        }
        BFFM_SETSTATUSTEXTA | BFFM_SETSTATUSTEXTW => {
            let text = if lparam == 0 { Vec::new() } else { text_at(memory, lparam, message == BFFM_SETSTATUSTEXTW) };
            set_text(ctx, memory, item(ctx, dialog, STATUS), &text);
        }
        BFFM_ENABLEOK => {
            user::enable_window(ctx, memory, item(ctx, dialog, IDOK), lparam as u32 != 0);
        }
        BFFM_SETOKTEXT => {
            let text = text_at(memory, lparam, true);
            set_text(ctx, memory, item(ctx, dialog, IDOK), &text);
        }
        // (wParam: a path, else an item list.)
        BFFM_SETSELECTIONA | BFFM_SETSELECTIONW | BFFM_SETEXPANDED => {
            let place = if lparam == 0 {
                None
            } else if wparam as u32 != 0 {
                let path = String::from_utf16_lossy(&text_at(memory, lparam, message != BFFM_SETSELECTIONA));
                Some(Place::Path(path))
            } else {
                Place::of_list(memory, lparam)
            };
            let there = place.filter(|place| place.path().is_none_or(|path| host(ctx, path).is_some_and(|host| host.exists())));
            if let Some(handle) = there.and_then(|place| find(ctx, memory, dialog, &place)) {
                if message == BFFM_SETEXPANDED {
                    expand(ctx, memory, dialog, handle);
                } else {
                    choose(ctx, memory, dialog, handle);
                }
            }
        }
        _ => return None,
    }
    Some(0)
}

#[cfg(test)]
#[path = "browsefolder_tests.rs"]
mod tests;
