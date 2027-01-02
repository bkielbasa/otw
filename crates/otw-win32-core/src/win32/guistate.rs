//! The windows, classes, messages, hooks, timers and menus of a program, and the state that holds them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

mod arrive;
pub use arrive::{key_of, Arriving, Asleep, MessageWake};

/// A window created by the guest with `CreateWindowExA`.
///
/// Top-level windows store their position in screen coordinates; child
/// windows store it relative to their parent's client area. `width` and
/// `height` always describe the full window rectangle, including frame.
#[derive(Clone, Debug, Default)]
pub struct GuestWindow {
    pub hwnd: u32,
    /// The thread that created it, whose message loop gets its messages
    /// (0: any thread).
    pub thread: u32,
    pub class: String,
    /// The class it was made of (`GuestClass::id`; 0: a system class).
    pub class_id: u32,
    /// A combo box: of the ComboBox class, or of one a program made from
    /// it (WinForms' `WindowsForms10.COMBOBOX.app...` superclass, whose
    /// window procedure is the built-in combo's, #557, #558).
    pub combo: bool,
    /// The built-in class whose procedure made it, for a window of a class
    /// a program registered over that one ("" otherwise): the VCL's
    /// `TComboBoxEx` is a `ComboBoxEx32` ([`GuestWindow::is_control`],
    /// #2798).
    pub control_class: &'static str,
    pub title: String,
    pub parent: u32,
    /// A child in its WM_NCCREATE: its parent's walks do not find it yet
    /// (`user::linked_children`, #2797).
    pub unlinked: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub style: u32,
    pub wndproc: u32,
    pub text: Vec<u8>,
    pub visible: bool,
    /// WM_SETREDRAW FALSE took WS_VISIBLE from a window that is shown
    /// (`user::redraw`, #2303): it stays on the screen as it is, while its
    /// style and IsWindowVisible say it is not visible, until WM_SETREDRAW
    /// TRUE, ShowWindow or SetWindowLong gives the bit back.
    pub redraw_off: bool,
    pub ex_style: u32,
    pub owner: u32,
    /// Control id for child windows.
    pub id: u32,
    /// Menu bar for top-level windows.
    pub menu: u32,
    pub instance: u32,
    /// GWLP_USERDATA: pointer-sized (#283).
    pub user_data: u64,
    /// `cbWndExtra` bytes reachable through Get/SetWindowLongA.
    pub extra: Vec<u8>,
    pub disabled: bool,
    /// Pending update region in client coordinates.
    pub update: crate::win32::gfx::Region,
    /// The update region needs WM_ERASEBKGND before WM_PAINT.
    pub erase: bool,
    /// Non-client area must be redrawn.
    pub nc_dirty: bool,
    /// An internal WM_PAINT is pending (RedrawWindow's RDW_INTERNALPAINT):
    /// one WM_PAINT however empty the update region is (#2010).
    pub internal_paint: bool,
    /// The last WM_SIZE DefWindowProc sent it (wParam, lParam): a frame
    /// change that leaves the client area as it was says no other (#1080).
    pub size_told: Option<(u32, u32)>,
    /// The frame's insets (`nc_insets`) as the last SetWindowPos left
    /// them: a SWP_FRAMECHANGED that keeps them repaints no client area.
    pub frame_placed: Option<(i32, i32, i32, i32)>,
    /// The non-client insets (left, top, right, bottom) the program chose
    /// in WM_NCCALCSIZE, when not the standard frame: a program that draws
    /// its own title bar (Firefox) makes its client area cover the caption.
    pub nc_override: Option<(i32, i32, i32, i32)>,
    /// DefWindowProc had its last WM_NCACTIVATE or WM_NCPAINT: the frame
    /// is the DWM's, and what the program draws on it through a DC of the
    /// whole window does not show (`user::dwm_drawn`, #2602).
    pub frame_by_dwm: bool,
    /// DWMWA_NCRENDERING_POLICY took the frame from the DWM.
    pub dwm_frame_off: bool,
    /// DWMWA_USE_IMMERSIVE_DARK_MODE as the program set it (#2713). OTW's
    /// frames are in the user's look either way.
    pub dwm_dark_frame: bool,
    /// Rows a control's own WM_NCCALCSIZE takes from the top of its
    /// client area inside the standard frame: a toolbar's divider, 2
    /// without CCS_NODIVIDER (#1027).
    pub nc_extra_top: i32,
    /// What a child of the program's takes (left, top, right, bottom) of
    /// its client area inside the standard frame in WM_NCCALCSIZE, and
    /// draws itself: the virtual tree view's header, an MFC bar's gripper
    /// (#2804). The frame and the scroll bars are still the system's.
    pub nc_inside: (i32, i32, i32, i32),
    /// The system's frame sizes the window's frame is made of: the
    /// session's (`user::frame_metrics`), given it when made and again
    /// when SPI_SETNONCLIENTMETRICS changes them (#1538).
    pub metrics: crate::win32::user::FrameMetrics,
    pub props: Vec<(String, u32)>,
    /// The whole values of the properties a 64-bit program set that do not
    /// fit 32 bits (#283).
    pub wide_props: Vec<(String, u64)>,
    /// Horizontal and vertical scroll bar state: (min, max, pos, page).
    pub scroll: [(i32, i32, i32, u32); 2],
    /// Whether the window has scroll bar information (`pSBInfo`): false
    /// until made with WS_HSCROLL or WS_VSCROLL or given scroll bar
    /// state, and false again after ShowScrollBar(SB_BOTH, FALSE) or
    /// when an MDICLIENT needs neither bar (#2012).
    pub scroll_info: bool,
    /// The arrows EnableScrollBar disabled, of the horizontal and the
    /// vertical bar (a scroll bar control's in the first): ESB_DISABLE_LTUP
    /// 1, ESB_DISABLE_RTDN 2 (#859).
    pub scroll_disabled: [u8; 2],
    /// Where the thumb of the horizontal and the vertical bar is while it
    /// is dragged: GetScrollInfo's nTrackPos (the position itself stays
    /// until the window sets it), which a list view scrolls to (#898).
    /// None: not dragged, nTrackPos is the position.
    pub scroll_track: [Option<i32>; 2],
    /// The rows of its menu bar beyond the first: a bar too narrow for
    /// its items wraps (#897). Laid out when the window is sized, its
    /// menu is set and at DrawMenuBar (`menu::sync_bar_rows`).
    pub menu_rows: i32,
    pub font: u32,
    pub maximized: bool,
    pub minimized: bool,
    /// Built-in control state (EDIT text lives in `text`).
    pub control: ControlState,
    /// Made by a W function (CreateWindowExW, a dialog whose procedure is
    /// Unicode): a built-in control's IsWindowUnicode, and the form of an
    /// EDIT's EM_GETHANDLE buffer (UTF-16), #675, #678.
    pub wide_created: bool,
    /// Dialog procedure for dialog windows.
    pub dlg_proc: u32,
    pub dlg_result: Option<u32>,
    pub dlg_lparam: u32,
    /// A dialog's base units (horizontal, vertical): its template's
    /// font's, which MapDialogRect scales by. None: not a dialog.
    pub dlg_base_units: Option<(i32, i32)>,
    /// Its window region (`SetWindowRgn`), relative to the window's
    /// top-left corner (not the client area's): outside it the window
    /// neither shows nor takes the mouse. None: the whole rectangle.
    pub region: Option<crate::win32::gfx::Region>,
    /// What SetLayeredWindowAttributes or UpdateLayeredWindow last asked:
    /// in effect while the window is WS_EX_LAYERED (#288).
    pub layering: Option<see_through::Layering>,
    /// What GetLayeredWindowAttributes answers (#2393).
    pub layered_attributes: see_through::Attributes,
    /// DwmExtendFrameIntoClientArea's margins: its client area (or bands
    /// of it) is glass, composed with its pixels' alpha (#288, #338).
    pub glass: Option<see_through::Glass>,
    /// DwmEnableBlurBehindWindow's fEnable: composed with its pixels'
    /// alpha, as a sheet of glass is (#3020).
    pub blur_behind: bool,
    /// Where a layered window lets the mouse through (its key colour,
    /// alpha 0 per pixel), found when it is painted or updated (#337).
    pub holes: Option<std::sync::Arc<see_through::Holes>>,
    /// The icons WM_SETICON gave it (ICON_SMALL's, ICON_BIG's; 0: none,
    /// its class's): what its caption, the taskbar and Alt+Tab's switcher
    /// show it by (`icon::of_window`, #870, #875).
    pub icon_small: u32,
    pub icon_big: u32,
    /// What SetWindowDisplayAffinity gave it (WDA_NONE 0, WDA_MONITOR 1,
    /// WDA_EXCLUDEFROMCAPTURE 0x11, or any other value Windows takes):
    /// the program's own reads of the screen see it black (#2042).
    pub display_affinity: u32,
}

/// State kept by the built-in control classes.
#[derive(Clone, Debug, Default)]
pub struct ControlState {
    /// Button check state (BST_*), static icon handle, etc.
    pub check: u32,
    /// STATIC: the premultiplied copy it made of the bitmap with alpha it
    /// was given (`check` then names it), or 0 (#2994).
    pub static_copy: u32,
    pub pressed: bool,
    /// BUTTON in a themed program: the pointer is over it (PBS_HOT,
    /// CBS_*HOT) until WM_MOUSELEAVE.
    pub hot: bool,
    /// EDIT: caret byte offset and selection anchor.
    pub caret: usize,
    pub anchor: usize,
    pub scroll_line: i32,
    /// EDIT: how far a single-line edit's text is scrolled sideways, in
    /// pixels (`controls::edit_scroll_to_caret`, #965); LISTBOX: its
    /// horizontal scroll offset in pixels, or columns (`LBS_MULTICOLUMN`,
    /// #2736).
    pub scroll_x: i32,
    /// EDIT: its left and right margins (EM_SETMARGINS, or a TrueType
    /// WM_SETFONT font's); None: none.
    pub margins: Option<(i32, i32)>,
    /// EDIT: the client area's width at its last WM_SIZE that gave it
    /// one; a single-line edit whose client area is empty keeps its
    /// formatting rectangle that wide (#1000). None: never had one.
    pub format_width: Option<i32>,
    /// EDIT: a multiline one's formatting rectangle as EM_SETRECT or
    /// EM_SETRECTNP set it (inside its border's inset), until a WM_SIZE
    /// or a NULL rectangle; None: its client area's (#1878).
    pub format_rect: Option<crate::win32::gfx::Rect>,
    /// EDIT: made with WS_BORDER (and no WS_EX_CLIENTEDGE), it dropped
    /// the style and draws the border itself, inside its client area
    /// (#862).
    pub border: bool,
    /// LISTBOX / COMBOBOX items with their item data, and their text as
    /// UTF-16 when it says more than its ANSI form (a unit for each of
    /// its bytes; empty: the ANSI text is all), #677. The item data is
    /// pointer-sized: a 64-bit program's is kept whole (#2082).
    pub items: Vec<(Vec<u8>, u64, Vec<u16>)>,
    pub selected: i32,
    /// LISTBOX with LBS_MULTIPLESEL or LBS_EXTENDEDSEL: the items
    /// selected, in order (`selected` is then the caret item).
    pub marked: Vec<usize>,
    /// LISTBOX of single selection: its caret item while none is
    /// selected (LB_GETCARETINDEX; the selected item is the caret), #939.
    pub caret_item: i32,
    pub top: i32,
    pub limit: u32,
    pub modified: bool,
    /// EDIT: its undo, password character and soft line breaks (#2261).
    pub edit: crate::win32::edit_fonts::EditExtras,
    pub dropped: bool,
    /// LISTBOX: its items' height (LB_SETITEMHEIGHT; 0: the font's), and
    /// whether it was made with a vertical scroll bar, which it shows only
    /// while its items do not fit.
    pub item_height: i32,
    /// LISTBOX with LBS_OWNERDRAWVARIABLE: each item's height, as its
    /// parent answered WM_MEASUREITEM or LB_SETITEMHEIGHT set it, by the
    /// items' order (0, or none: `item_height`), #997.
    pub row_heights: Vec<i32>,
    pub wants_vscroll: bool,
    pub wants_hscroll: bool,
    pub scroll_init: bool,
    /// LISTBOX: LB_SETHORIZONTALEXTENT's width in pixels (#2736).
    pub horizontal_extent: i32,
    /// LISTBOX with LBS_MULTICOLUMN: LB_SETCOLUMNWIDTH's width (#2736).
    pub column_width: i32,
    /// COMBOBOX: its field's height (CB_SETITEMHEIGHT -1; 0: its font's,
    /// #569).
    pub field_height: i32,
    /// COMBOBOX: its rows' height (CB_SETITEMHEIGHT 0, or what an
    /// owner-drawn combo's parent answered WM_MEASUREITEM; 0: its
    /// font's), #941.
    pub row_height: i32,
    /// COMBOBOX: its list window (class ComboLBox, GetComboBoxInfo's
    /// hwndList), which holds its items and selection, and its edit
    /// control (hwndItem; 0: a CBS_DROPDOWNLIST has none), made with the
    /// combo's first message (`combo_parts`), #861.
    pub combo_list: u32,
    pub combo_edit: u32,
    pub combo_parts: bool,
    /// A combo box's ComboLBox and Edit: the combo box (0: a window of
    /// its own).
    pub combo_of: u32,
    /// COMBOBOX: the height its list may take, what it was made or last
    /// sized with less its closed height then (#861).
    pub drop_height: i32,
    /// COMBOBOX: the width CB_SETDROPPEDWIDTH set (0: none), #2261.
    pub dropped_width: i32,
    /// LISTBOX: LB_GETANCHORINDEX's item, one more (0: none), #2261.
    pub anchor_item: i32,
    /// A combo box's list: the selection it had as the combo dropped
    /// it, which it has again when the drop is cancelled (#861).
    pub drop_selected: i32,
    /// COMBOBOX with comctl32 6: the rows its list drops at most
    /// (CB_SETMINVISIBLE; 0: 30), #938.
    pub min_visible: i32,
    /// EDIT and COMBOBOX: its text as UTF-16, one unit for each byte of
    /// the window's ANSI `text` (which holds '?' where the code page lacks
    /// the character), #668, #677. Stale (and not used) once `text` was
    /// changed without it: `controls::edit_units`.
    pub wide: Vec<u16>,
    /// EDIT made by an ANSI function: the code page of its ANSI `text`
    /// (the input code page it was last typed in; 0: the ANSI code page),
    /// #696.
    pub code_page: u32,
    /// BUTTON: what comctl32 version 6's button keeps beside its label
    /// (#959).
    pub button: ButtonExtras,
}

/// What a comctl32 version 6 button keeps beside its label (#959).
#[derive(Clone, Debug, Default)]
pub struct ButtonExtras {
    /// BM_SETIMAGE's image: IMAGE_BITMAP (0) or IMAGE_ICON (1), and its
    /// handle (0: none).
    pub image: (u32, u32),
    /// BCM_SETIMAGELIST's list.
    pub list: Option<ButtonImageList>,
    /// A command link's note (BCM_SETNOTE).
    pub note: Vec<u16>,
    /// BCM_SETSHIELD: the shield shown.
    pub shield: bool,
    /// A command link drawn without its arrow: a task dialog's with
    /// TDF_USE_COMMAND_LINKS_NO_ICON.
    pub no_glyph: bool,
    /// BCM_SETSPLITINFO's (None: the defaults, #1867).
    pub split: Option<SplitInfo>,
    /// BCM_SETDROPDOWNSTATE, or the drop-down part held down
    /// (BST_DROPDOWNPUSHED).
    pub dropdown: bool,
    /// BCM_SETTEXTMARGIN's RECT, as given (None: Windows' default,
    /// 1 on each side, #2091).
    pub text_margin: Option<[i32; 4]>,
    /// WM_SETFOCUS came and no WM_KILLFOCUS since (BST_FOCUS).
    pub focused: bool,
    /// A radio button the focus reaches does not say it was clicked:
    /// BM_SETDONTCLICK's, #2717.
    pub dont_click: bool,
    /// The same while a mouse press gives it the focus.
    pub pressing: bool,
    /// A mouse press holds the capture for the button (#2723).
    pub held: bool,
    /// `BM_CLICK` is sending its mouse messages (#2723).
    pub clicking: bool,
}

/// A split button's BUTTON_SPLITINFO: the glyph's image list, its
/// BCSS_* style and the drop-down part's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitInfo {
    pub glyph: u32,
    pub style: u32,
    pub size: (i32, i32),
}

impl Default for SplitInfo {
    /// What Windows' buttons answer before any BCM_SETSPLITINFO
    /// (`split1867.c`): BCSS_STRETCH, 15 wide.
    fn default() -> Self {
        Self { glyph: 0, style: 2, size: (15, 0) }
    }
}

/// BCM_SETIMAGELIST's BUTTON_IMAGELIST, with the size of the list's
/// images when it was given.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ButtonImageList {
    pub list: u32,
    pub size: (i32, i32),
    /// Left, top, right, bottom.
    pub margins: [i32; 4],
    /// BUTTON_IMAGELIST_ALIGN_*: left, right, top, bottom, centre.
    pub align: u32,
}

/// A classic Win32 `MSG` structure as the guest sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestMessage {
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
}

/// Where the messages posted to a thread's windows (`GuiState::posted`)
/// and to the thread itself (`GuiState::thread_posted`) wait, each in the
/// order posted and numbered across both: the thread takes them in the
/// order they came, as from Windows' one queue of posted messages (#1687,
/// ncmouse1600.c rounds r1664 and r1696). One put back in front comes
/// before all.
#[derive(Clone, Debug)]
pub struct PostQueue<T> {
    /// Each with its place in that order and when it came (the same
    /// number but for one put back in front).
    items: VecDeque<((u64, u64), T)>,
    /// Who sleeps for the process's messages: a message posted wakes
    /// them (#2319).
    wake: MessageWake,
}

/// The number the next message posted gets (any queue of any process).
static POSTED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

impl<T> Default for PostQueue<T> {
    fn default() -> Self {
        Self { items: VecDeque::new(), wake: MessageWake::default() }
    }
}

impl<T> PostQueue<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty queue whose messages wake the threads `wake` knows to
    /// sleep for them.
    pub fn waking(wake: &MessageWake) -> Self {
        Self { items: VecDeque::new(), wake: wake.clone() }
    }

    pub fn push_back(&mut self, item: T) {
        let came = POSTED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        self.items.push_back(((came, came), item));
        self.wake.arrived();
    }

    /// Put back first: before every message waiting in either queue.
    pub fn push_front(&mut self, item: T) {
        let came = POSTED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        self.items.push_front(((0, came), item));
        self.wake.arrived();
    }

    /// When the message at `index` was posted, against the other queue's.
    pub fn seq(&self, index: usize) -> u64 {
        self.items.get(index).map_or(u64::MAX, |((seq, _), _)| *seq)
    }

    /// When the message at `index` came, put in front or not: later ones
    /// have a higher number (`user::queuestatus`: what is new, #2497).
    pub fn came(&self, index: usize) -> u64 {
        self.items.get(index).map_or(0, |((_, came), _)| *came)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + ExactSizeIterator + Clone + '_ {
        self.items.iter().map(|(_, item)| item)
    }

    pub fn remove(&mut self, index: usize) -> Option<T> {
        self.items.remove(index).map(|(_, item)| item)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.items.retain(|(_, item)| keep(item));
    }

    pub fn drain<R: core::ops::RangeBounds<usize>>(&mut self, range: R) -> impl Iterator<Item = T> + '_ {
        self.items.drain(range).map(|(_, item)| item)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn front(&self) -> Option<&T> {
        self.items.front().map(|(_, item)| item)
    }

    pub fn back(&self) -> Option<&T> {
        self.items.back().map(|(_, item)| item)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.items.get_mut(index).map(|(_, item)| item)
    }
}

impl<T> core::ops::Index<usize> for PostQueue<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        &self.items[index].1
    }
}

impl<'a, T> IntoIterator for &'a PostQueue<T> {
    type Item = &'a T;
    type IntoIter = core::iter::Map<std::collections::vec_deque::Iter<'a, ((u64, u64), T)>, fn(&'a ((u64, u64), T)) -> &'a T>;

    fn into_iter(self) -> Self::IntoIter {
        let item: fn(&'a ((u64, u64), T)) -> &'a T = |(_, item)| item;
        self.items.iter().map(item)
    }
}

/// A message one thread sent to a window of another (SendMessage across
/// threads): the receiving thread's message loop delivers it, while the
/// sender waits for the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SentMessage {
    /// Which one it is (`GuiState::next_sent`): the sender may take it
    /// away, and the receiver answer it, while it is being carried out.
    pub id: u64,
    /// The sending thread.
    pub from: u32,
    /// The window's thread when it was sent (0: another process sent it).
    pub to: u32,
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
    /// Sent with SendMessageW.
    pub wide: bool,
    /// The receiving thread is delivering it.
    pub taken: bool,
    /// What the window procedure returned, once delivered.
    pub result: Option<u32>,
    /// A 64-bit program's wParam and lParam and, once delivered, its
    /// result, whole (#839): the values above are their low halves.
    pub whole: (u64, u64, u64),
    /// When it was sent (ticks).
    pub since: u64,
    /// Sent by another process: its id there (see `xmsg`), 0 otherwise.
    pub remote: u64,
    /// Sent with SendMessageCallback: the callback (as the subsystem keeps
    /// code) and its data, whole. The sender does not wait; it is called
    /// back with the result on its next message retrieval (#309).
    pub callback: Option<(u32, u64)>,
    /// Sent with SendNotifyMessage: nobody waits for its result (#847).
    pub notify: bool,
    /// The WM_NCDESTROY of a window whose parent's thread ended (#856):
    /// the window is gone once its own thread has carried it out.
    pub destroys: bool,
}

/// A SendMessage or SendMessageTimeout to HWND_BROADCAST in progress
/// (#871): the windows it has still to go to, one after another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Broadcast {
    /// The thread that sends it.
    pub thread: u32,
    pub message: u32,
    /// Each window still to get it, with its process (0: this one); the
    /// first is the one the thread waits for.
    pub targets: VecDeque<(u32, u32)>,
    /// What the last window so far answered (0: nothing in time).
    pub result: u64,
}

/// A message from another thread (or process) that a thread is carrying
/// out (#847): what InSendMessageEx tells of and ReplyMessage answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receiving {
    /// The thread carrying it out.
    pub thread: u32,
    /// The message (`SentMessage::id`; 0 for another process's).
    pub id: u64,
    /// Another process's message (`SentMessage::remote`), 0 otherwise.
    pub remote: u64,
    /// InSendMessageEx's answer: ISMEX_SEND, ISMEX_NOTIFY or
    /// ISMEX_CALLBACK, with ISMEX_REPLIED once the sender has its result
    /// (ReplyMessage) or has stopped waiting (SendMessageTimeout).
    pub flags: u32,
}

impl GuiState {
    /// The small image of an icon handle.
    pub fn small_icon(&self, handle: u32) -> Option<&icon::IconImage> {
        self.icons.get(&handle).map(|icon| &icon.small)
    }
}

impl GuestWindow {
    /// Whether it is a control of the built-in class `class`: a window of
    /// that class, or of one a program registered over it, whatever its
    /// name (#2798).
    pub fn is_control(&self, class: &str) -> bool {
        self.class.eq_ignore_ascii_case(class) || self.control_class.eq_ignore_ascii_case(class)
    }

    /// Give the window scroll bar information (`pSBInfo`) if it has
    /// none yet: both bars start at 0..100, page 0, position 0 (#2012).
    pub fn ensure_scroll_info(&mut self) {
        if !self.scroll_info {
            self.scroll = [(0, 100, 0, 0); 2];
            self.scroll_disabled = [0; 2];
            self.scroll_info = true;
        }
    }

    /// Drop the window's scroll bar information (`pSBInfo`).
    pub fn clear_scroll_info(&mut self) {
        self.scroll = Default::default();
        self.scroll_disabled = [0; 2];
        self.scroll_track = [None; 2];
        self.scroll_info = false;
    }
}

/// Whose a window class is (#2716).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClassScope {
    /// OTW's own: a USER32 or COMCTL32 class.
    #[default]
    System,
    /// Every module's (CS_GLOBALCLASS).
    Global,
    /// The module's that registered it (`GuestClass::instance`).
    Local,
}

/// A registered window class.
#[derive(Clone, Debug, Default)]
pub struct GuestClass {
    pub name: String,
    pub scope: ClassScope,
    /// Its number, which its windows keep (`GuestWindow::class_id`): two
    /// modules' classes can have one name. 0: none (the system's classes).
    pub id: u32,
    pub wndproc: u32,
    pub style: u32,
    pub cls_extra: u32,
    pub wnd_extra: u32,
    pub instance: u32,
    /// `hIcon`.
    pub icon: u32,
    /// `hIconSm` (RegisterClassEx's, or SetClassLongPtr(GCLP_HICONSM)'s;
    /// 0: none given, #875).
    pub icon_small: u32,
    pub cursor: u32,
    pub background: u32,
    /// `lpszMenuName`, the class's own copy (#2709).
    pub menu: crate::win32::user::classmenu::MenuName,
    pub atom: u32,
    /// The class's extra bytes (`cbClsExtra` of them, zeroed), read and
    /// written by Get/SetClassLong(Ptr) at a non-negative index (#308).
    pub extra: Vec<u8>,
}

impl GuestClass {
    /// The class's small icon, as GetClassLongPtr(GCLP_HICONSM) and
    /// GetClassInfoEx answer it (#875): `hIconSm`, else the one Windows
    /// makes of `hIcon` when none was given (here `hIcon`'s own handle:
    /// an icon keeps its small image with its large one).
    pub fn small_icon(&self) -> u32 {
        if self.icon_small != 0 { self.icon_small } else { self.icon }
    }
}

/// One raw host input event, in desktop (screen) coordinates. USER converts
/// these into window messages when the guest reads its queue, the same way
/// the Windows raw input thread feeds application queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawInput {
    Move {
        x: i32,
        y: i32,
    },
    /// `button`: 0 left, 1 right, 2 middle.
    Button {
        x: i32,
        y: i32,
        button: u8,
        down: bool,
    },
    /// Virtual key transition plus an optional translated character.
    /// `origin`: the key and the layout the desktop translated it in, for
    /// a program whose layout is another one by the time it takes it
    /// (#702).
    Key {
        vk: u32,
        down: bool,
        ch: Option<u32>,
        origin: Option<KeyOrigin>,
        /// The scan code (wScan's low byte, 0 when it gave none) and
        /// KEYEVENTF_EXTENDEDKEY a program typed it with (SendInput,
        /// keybd_event): its key message's lParam has those, not the
        /// key's own in the layout, and GetKeyState tells the left key
        /// from the right by that flag (#848). None: the keyboard's.
        given: Option<(u8, bool)>,
    },
    /// The mouse wheel turned with the pointer at (x, y): `delta` in
    /// WHEEL_DELTA (120) units a notch, positive away from the user (or to
    /// the right, `horizontal`).
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
        horizontal: bool,
    },
    /// The user switched the keyboard layout (#505): the window with the
    /// keyboard gets WM_INPUTLANGCHANGEREQUEST (`flags`, the HKL). `from`
    /// is the layout the desktop typed in for the program until then (0:
    /// unknown, the system's): the one it keeps if it refuses (#692).
    Layout {
        hkl: u32,
        flags: u32,
        from: u32,
    },
}

/// `TrackMouseEvent` TME_HOVER: once the pointer rests on the window
/// (within the hover rectangle of where it was) for the hover time, it
/// gets WM_MOUSEHOVER (WM_NCMOUSEHOVER for its non-client area) once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseHover {
    pub hwnd: u32,
    pub nonclient: bool,
    /// The hover time (ms).
    pub time: u32,
    /// Where the pointer rests (screen), and the hit-test code there.
    pub at: (i32, i32),
    pub hit: i32,
    /// When the message is due (ticks).
    pub due: u64,
}

/// A key message in the input queue with what its lParam does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedKey {
    pub message: GuestMessage,
    /// The left or right Shift, Ctrl or Alt GetKeyState takes it for
    /// (VK_LSHIFT ... VK_RMENU), where a program gave the key's lParam.
    pub side: Option<u32>,
    /// A key-down's key press (`GuiState::key_presses` then); 0: none.
    pub press: u32,
}

/// A character a key typed, waiting for TranslateMessage of its
/// key-down (WM_CHAR, WM_DEADCHAR and their SYS forms), and which key
/// press typed it (`GuiState::key_presses` then): the characters of one
/// key go together, and two keys' are told apart by it, not by the scan
/// code in their lParam, which a program's SendInput may give both the
/// same (0 when it gives none, #848).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingChar {
    pub msg: GuestMessage,
    pub key: u32,
}

impl core::ops::Deref for PendingChar {
    type Target = GuestMessage;
    fn deref(&self) -> &GuestMessage {
        &self.msg
    }
}

impl From<GuestMessage> for PendingChar {
    /// (A character queued without its key: the tests'.)
    fn from(msg: GuestMessage) -> Self {
        Self { msg, key: 0 }
    }
}

/// Where a typed key's virtual key and character came from (#702): the
/// key (a set 1 scan code of the main block or the keypad, not extended),
/// the modifiers that chose its character, and the layout the desktop
/// translated it in. The desktop types ahead in the layout the user
/// switched to; a program that refused the switch has its own layout when
/// it takes the key, and the key is translated again in that one, as
/// Windows translates each key on the program's thread with its layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyOrigin {
    pub hkl: u32,
    pub scan: u8,
    pub shift: bool,
    pub ctrl: bool,
    /// AltGr (or Ctrl+Alt) in a layout that has it.
    pub altgr: bool,
    pub caps: bool,
}

/// A `SetWindowsHookExA` registration.
#[derive(Clone, Copy, Debug)]
pub struct GuestHook {
    pub handle: u32,
    pub kind: i32,
    /// Its procedure (0: unhooked while it runs, kept until it returns so
    /// the chain goes on past it, #793).
    pub proc_va: u32,
    /// The thread it hooks (0: every thread of the program).
    pub thread: u32,
    /// The thread that set it: where a low-level hook is called (#801).
    pub owner: u32,
}

/// A hook being called (#793): CallNextHookEx goes on from the calling
/// thread's innermost one, as Windows' does (its hook handle argument is
/// ignored), with the structure the chain was started with when the hook
/// hands on the copy it was given in its own form (A or W).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunningHook {
    pub thread: u32,
    pub handle: u32,
    pub kind: i32,
    /// The lParam the hook was given, and the one the chain started with
    /// (whole: a 64-bit program's may be above 4 GiB, #2062).
    pub handed: u64,
    pub original: u64,
}

/// A `SetTimer` registration.
#[derive(Clone, Copy, Debug)]
pub struct GuestTimer {
    pub hwnd: u32,
    /// The thread that set it (0: any).
    pub thread: u32,
    /// Its id, a UINT_PTR: a 64-bit program's whole (#307).
    pub id: u64,
    pub interval: u32,
    pub proc_va: u32,
    pub due: u64,
}

/// One menu item.
#[derive(Clone, Debug, Default)]
pub struct MenuItem {
    pub flags: u32,
    pub id: u32,
    /// The item's text, UTF-16 (#771).
    pub text: Vec<u16>,
    pub submenu: u32,
    /// hbmpItem: a bitmap or an HBMMENU_* value (#1557).
    pub bitmap: u64,
    /// dwItemData: the program's value for the item, whole (#1557).
    pub data: u64,
    /// The size its owner answered WM_MEASUREITEM with, for an item the
    /// program draws (`menu::owner_draw`, #2814); None: not asked yet.
    pub measured: Option<(i32, i32)>,
}

/// A menu bar or popup menu.
#[derive(Clone, Debug, Default)]
pub struct GuestMenu {
    pub items: Vec<MenuItem>,
    pub popup: bool,
}

/// A menu loop under way, as the rest of USER sees it (its open popups
/// are `GuiState::open_menus`): what ending it from DestroyWindow needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuLoop {
    pub owner: u32,
    /// The window whose bar is tracked (0: a popup tracked alone).
    pub bar_hwnd: u32,
    pub bar_menu: u32,
    pub bar_hot: i32,
    pub sys_menu: u32,
    /// The owner is told (not TPM_NONOTIFY).
    pub notify: bool,
    /// Ended already (its owner destroyed): the loop sends nothing more.
    pub closed: bool,
}

/// Observable state of the emulated window system.
#[derive(Debug)]
pub struct GuiState {
    /// The thread `user::made_call` last made a GUI thread (0: none): it
    /// need not be told again.
    pub gui_thread_seen: u32,
    pub windows: Vec<GuestWindow>,
    pub classes: Vec<GuestClass>,
    /// The number given to the class registered last (`GuestClass::id`).
    pub last_class_id: u32,
    /// The threads of the process that sleep waiting for messages: what
    /// comes for a message loop wakes them (`arrive`, #2319). The queues
    /// below tell it themselves; [`GuiState::arrived`] for the rest.
    pub sleepers: MessageWake,
    pub queue: Arriving<VecDeque<GuestMessage>>,
    /// What the key messages in `queue` do not say themselves, in the
    /// queue's order (`keystate::queued`, `taken`): which key press a
    /// WM_KEYDOWN is (its characters wait in `pending_chars` under it),
    /// and for a key a program typed which Shift, Ctrl or Alt
    /// GetKeyState takes it for (#848).
    pub queued_keys: VecDeque<QueuedKey>,
    /// The key-downs taken from the queue whose characters were not
    /// asked for yet (TranslateMessage), the latest last, each with its
    /// key press.
    pub taken_presses: VecDeque<(GuestMessage, u32)>,
    pub next_hwnd: u32,
    /// The high bits of this process's window handles (its slot among the
    /// processes, so that a window handle names one window of one process
    /// across the system): found on the first window.
    pub hwnd_high: Option<u32>,
    pub quit: bool,
    pub quit_code: u32,
    /// The thread that posted the quit (0: any).
    pub quit_thread: u32,
    /// What the desktop reads without the lock (#270): whether something
    /// changed that it should draw again (`mark_dirty`), and the pointer
    /// SetCursor and ShowCursor asked for.
    pub shown: published::Published,
    pub main_hwnd: u32,
    pub edit_hwnd: u32,
    /// Top-level window currently activated by the host window manager.
    pub active_hwnd: u32,
    /// Window currently receiving keyboard input (usually an EDIT child).
    pub focus_hwnd: u32,
    /// Messages posted with PostMessageA that the guest has not fetched yet.
    pub posted: PostQueue<GuestMessage>,
    /// Messages posted to a thread (PostThreadMessage): the thread and the
    /// message, for that thread's loop only.
    pub thread_posted: PostQueue<(u32, GuestMessage)>,
    /// Messages sent to windows of another thread, not yet answered.
    pub sent: Arriving<Vec<SentMessage>>,
    /// The last `SentMessage::id` given.
    pub next_sent: u64,
    /// The messages of other threads being carried out, innermost last.
    pub receiving: Vec<Receiving>,
    /// What this process keeps about messages other processes sent it,
    /// by id (`SentMessage::remote`).
    pub remote: HashMap<u64, crate::win32::xmsg::Incoming>,
    /// Messages this process's threads sent to other processes and wait
    /// for.
    pub remote_sends: Vec<crate::win32::xmsg::Pending>,
    /// The broadcasts this process's threads are waiting in (#871).
    pub broadcasts: Vec<Broadcast>,
    /// Hooks other threads set for a thread that ended since (#856):
    /// UnhookWindowsHookEx refuses each once, without an error code, as
    /// measured on Windows (threadend.c).
    pub dead_hooks: Vec<u32>,
    /// Raw host input waiting to be turned into messages.
    pub input: Arriving<VecDeque<RawInput>>,
    /// When `input` last went from empty to not (how long input waits
    /// for the program, `input_delay_take`).
    pub input_since: Option<std::time::Instant>,
    /// Input held while the low-level hooks are asked about it (#803):
    /// the script's and SendInput's, without a desktop to hold it.
    pub held: VecDeque<(RawInput, crate::win32::llhook::Info)>,
    /// The asking about `held`'s first.
    pub held_asking: Option<crate::win32::llhook::Asking>,
    /// When the last input came (GetTickCount's milliseconds).
    pub last_input: u64,
    /// Last known cursor position in screen coordinates.
    pub cursor: (i32, i32),
    /// Virtual key state as GetKeyState gives it (as of the key messages
    /// taken from the queue), bit 0x80 = down, bit 0x01 = toggled.
    pub keys: Vec<u8>,
    /// The keyboard's state as its keys went down and up
    /// (GetAsyncKeyState; `keystate`).
    pub async_keys: Vec<u8>,
    pub capture: u32,
    /// The window ShowWindow is maximizing (#954): once its
    /// WM_WINDOWPOSCHANGING is answered, a rectangle from the screen's
    /// corner or above and as large as the screen becomes the work area
    /// and its frame.
    pub fit_maximized: u32,
    /// SPI_SETDRAGFULLWINDOWS FALSE: the move/size loop places the
    /// window once, at its end, and not with each move (#994). Off: the
    /// window follows the pointer, as on a Windows desktop.
    pub drag_outline: bool,
    pub hooks: Vec<GuestHook>,
    /// The hooks being called now, innermost last (#793).
    pub running_hooks: Vec<RunningHook>,
    /// The thread delivering a message another thread (or process) sent
    /// it: the WH_CALLWNDPROC hooks of the SendMessage it makes are told
    /// the message is not the thread's own (#793).
    pub foreign_send: u32,
    /// (A new timer wakes the threads that sleep for messages: the sleep
    /// of the timer's thread ends when it is due.)
    pub timers: Arriving<Vec<GuestTimer>>,
    /// The next id to try for a `SetTimer(NULL, ...)` call (#2624).
    pub next_timer_id: u32,
    pub menus: std::collections::HashMap<u32, GuestMenu>,
    pub next_menu: u32,
    pub atoms: Vec<String>,
    /// Screen position and time stamp of the message last retrieved.
    pub message_pos: (i32, i32),
    pub message_time: u32,
    /// Window and point of the last button press, for double-click detection.
    pub last_click: (u32, u32, i32, i32, u64),
    /// The window `TrackMouseEvent` (TME_LEAVE) watches: it gets
    /// WM_MOUSELEAVE when the pointer moves to another window (0: none).
    pub mouse_leave: u32,
    /// The window whose non-client area `TrackMouseEvent` (TME_LEAVE |
    /// TME_NONCLIENT) watches: it gets WM_NCMOUSELEAVE when the pointer
    /// moves off its frame (0: none).
    pub mouse_leave_nc: u32,
    /// Hover tracking (`TrackMouseEvent` TME_HOVER), if asked for.
    pub mouse_hover: Option<MouseHover>,
    /// The window and hit-test code the pointer was last routed to (0: the
    /// pointer is over none of this program's windows: it went to the
    /// shell or another program); `None` before the first.
    pub pointer_over: Option<(u32, i32)>,
    /// Desktop size reported to the guest (the host window's size).
    pub screen: (i32, i32),
    /// Set while a modal loop (menu tracking, window move) owns input.
    pub modal: u32,
    /// Open popup menus while a menu loop runs: (menu, popup hwnd, hot item).
    pub open_menus: Vec<(u32, u32, i32)>,
    /// Menu bar item highlighted during menu tracking.
    pub menu_bar_hot: Option<(u32, i32)>,
    /// A menu loop runs (`menu::run_loop`).
    pub menu_tracking: bool,
    /// EndMenu was called: the menu loop ends when it next looks.
    pub menu_end: bool,
    /// The menu loop under way as DestroyWindow ends it when its owner
    /// goes (#1651; `menu::end_for_destroy`).
    pub menu_loop: Option<MenuLoop>,
    /// The system caret (CreateCaret): its window, its place in that
    /// window's client area, its size, and whether it shows (ShowCaret as
    /// often as HideCaret, and once after CreateCaret).
    pub caret: (u32, i32, i32, i32, i32, bool),
    /// HideCaret's count: the caret shows when it is 0.
    pub caret_hides: u32,
    /// What CreateCaret's bitmap made the caret (#630).
    pub caret_look: caret::Look,
    /// When its blink last began (created, moved or shown: on for a
    /// period from then), on `caret::now_us`'s clock.
    pub caret_since: u64,
    /// GetCaretBlinkTime (SetCaretBlinkTime): its blink's half period.
    pub caret_blink: u32,
    /// The window whose BeginPaint hid the caret, which its EndPaint
    /// shows again (Windows hides the caret while its window paints).
    pub caret_paint: u32,
    /// WM_CHAR messages waiting for TranslateMessage of their key-down.
    pub pending_chars: VecDeque<PendingChar>,
    /// The key-downs that came without characters, whose characters
    /// TranslateMessage makes of the key state as it is asked
    /// (`user::CHARS_LATER`, `user::CTRL_CHAR_LATER`, #2136).
    pub later_chars: VecDeque<PendingChar>,
    /// The key presses that became messages so far (`PendingChar::key`).
    pub key_presses: u32,
    /// The raw input the last key message was made of, a key-down's
    /// (None: a key-up's, or it made none): the same again while that
    /// message waits is counted in it (`user::repeats`, #2287).
    pub last_key_down: Option<RawInput>,
    /// Activation requested by the host shell (taskbar click), or by
    /// another process (`SetForegroundWindow`).
    pub pending_activate: Option<u32>,
    /// Whether that activation brings the window back if it is minimized:
    /// only the taskbar's does (#698); activating a minimized window
    /// otherwise leaves it minimized, as on Windows.
    pub pending_restore: bool,
    /// Another program became the foreground: deactivate this one.
    pub pending_deactivate: bool,
    /// Top-level windows whose taskbar buttons flash (`FlashWindowEx`, a
    /// `SetForegroundWindow` the foreground rules refused) until they are
    /// activated.
    pub flashing: Vec<u32>,
    /// The active window, when it was activated without the foreground
    /// (the rules refused it; 0: none): its frame looks inactive until it
    /// has the foreground (#3081).
    pub refused_active: u32,
    /// The screen changed size (`user::screen_changed`): these top-level
    /// windows are yet to hear of it, each from its own thread.
    pub display_pending: Vec<u32>,
    /// Images behind icon handles (`LoadIconA`).
    pub icons: HashMap<u32, icon::Icon>,
    /// This program's icons in the taskbar notification area
    /// (`Shell_NotifyIconA`/`W`), in the order they were added.
    pub tray: Vec<TrayIcon>,
    /// Balloons and `NIM_SETFOCUS` for the desktop (`notifyicon`).
    pub tray_requests: notifyicon::Requests,
    /// WinRT toasts shown and taken back, for the desktop, and what
    /// became of them, for the program (`toasts`, #584).
    pub toast_requests: Vec<toasts::Request>,
    pub toast_events: Vec<toasts::Event>,
    /// Window and dialog procedures that expect UTF-16 messages.
    pub unicode_procs: std::collections::HashSet<u32>,
    /// The UTF-16 text behind an ANSI string a W function or message is
    /// passing on to an ANSI one (its ANSI form, the text), while the call
    /// lasts: an EDIT control keeps the characters the code page lacks
    /// (#668). `unicode::wide_arg`.
    pub wide_arg: Option<(Vec<u8>, Vec<u16>)>,
    /// The UTF-16 text behind the ANSI text a window just answered
    /// WM_GETTEXT or EM_GETLINE with, for the W caller it goes back to
    /// (#668). `unicode::wide_reply`.
    pub wide_reply: Option<(Vec<u8>, Vec<u16>)>,
    /// SendMessageW or SendDlgItemMessageW is passing a message counted in
    /// the sender's form (`unicode::counted_in_form`) on as SendMessageA:
    /// its sender is a W one (#1588). Taken as the message is sent.
    pub wide_sender: bool,
    /// CreateWindowExW is calling CreateWindowExA: the window it makes is
    /// a Unicode one (#675). Taken as CreateWindowExA starts.
    pub creating_wide: bool,
    /// GetMessageW or PeekMessageW is calling the A function: a character
    /// message comes out as UTF-16, not in the code page (#691). Taken as
    /// GetMessageA or PeekMessageA starts.
    pub fetching_wide: bool,
    /// HPROPSHEETPAGEs made by CreatePropertySheetPageW.
    pub unicode_pages: std::collections::HashSet<u32>,
    /// The leaves' state that goes with the windows (the common
    /// controls', `comctl32::Controls`).
    pub ext: dlls::Ext,
    /// BeginDeferWindowPos batches.
    pub deferred: std::collections::HashMap<u32, Vec<[u32; 7]>>,
    /// Accelerator tables: (fVirt flags, key, command).
    pub accelerators: std::collections::HashMap<u32, Vec<(u32, u32, u32)>>,
    pub idle_exits: u32,
    /// Rounds a headless 64-bit thread has sat in an endless wait for its
    /// messages (`MsgWaitForMultipleObjectsEx`) with nothing to do since
    /// the last input, counted across calls: its own timers end such a
    /// wait every so often (Qt's caret blinks every 500 ms), yet it is
    /// idle (#412). `user::idle_wait_round`.
    pub wait_idle_rounds: u32,
    /// `OTW_IDLE_EXIT` as `user::idle_limit` read it (None: not read yet).
    pub idle_limit: Option<Option<u32>>,
    /// Scripted headless input (OTW_INPUT), parsed on first use.
    pub script: Option<VecDeque<String>>,
    pub script_wait: u32,
    /// The end of a scripted wait in seconds (`t n`): the script goes on
    /// then even while the program is busy.
    pub script_until: Option<std::time::Instant>,
    /// The screen as the script's last `s` step saw it: what its `c` step
    /// (wait until a part of the screen changes) compares with (#476).
    pub script_mark: Option<crate::win32::gfx::Surface>,
    /// The script is lent to a program this one started, until it ends
    /// (see `spawn`): meanwhile this one has no input and does not exit
    /// for being idle.
    pub script_lent: bool,
    /// The brush DefWindowProc answers WM_CTLCOLORSCROLLBAR with, once
    /// made (`user::bar_colours`, #2245); 0: not yet.
    pub scroll_bar_brush: u32,
    /// Alt (or F10) was pressed with no other key since: its release
    /// activates the menu bar.
    pub alt_alone: bool,
    /// Another key went down since Alt did, as the keys routed here
    /// tell (`keystate::held::alt_with_key`): Alt's release is WM_KEYUP
    /// then, not WM_SYSKEYUP (#2077).
    pub alt_with_key: bool,
    /// The foreground's count of changes when this process's keys were
    /// last made the keyboard's (`keystate::held::foreground_taken`).
    pub keyboard_generation: u64,
    /// The keyboard's count of changes (`keystate::held::Held::changes`)
    /// when this process's keys were last made the keyboard's; None:
    /// never yet (its first take is a new thread's, `held::take`, #2097).
    pub keyboard_seen: Option<u64>,
    /// The program's keyboard layout (an HKL; 0: the system's), as it
    /// took it (`kbdapi`).
    pub keyboard_layout: u32,
    /// The accent of a dead key `ToUnicode`/`ToAscii` was last given,
    /// waiting for the next key (0: none), as Windows keeps it for a
    /// thread (#694).
    pub dead_key: u16,
    /// The accent of a dead key the desktop typed ahead in a layout the
    /// program refused, typed again in its own (`kbdapi::retype`),
    /// waiting for its next key (0: none), #715.
    pub retyped_dead: u16,
    /// The windows' geometry as last published for other processes
    /// (`embed::publish`).
    pub published: Vec<(u32, embed::Geometry)>,
    /// The top-level windows as last told to the kernel's desktop Z order
    /// (`zorder::publish`, #1846).
    pub stacked: Vec<crate::win32::zorder::Entry>,
    /// How its windows on show are hit, as last told to it (#1859).
    pub stacked_hits: Vec<crate::win32::zorder::Hit>,
    /// What each thread's last look at its queue saw, per source of
    /// messages and QS_* bit (`user::queuestatus`: GetQueueStatus's
    /// kinds new since then, #2204).
    pub queue_seen: std::collections::HashMap<(u32, u8, u8), u64>,
}

impl Default for GuiState {
    fn default() -> Self {
        let sleepers = MessageWake::default();
        Self {
            gui_thread_seen: 0,
            windows: Vec::new(),
            classes: Vec::new(),
            last_class_id: 0,
            sleepers: sleepers.clone(),
            queue: Arriving::waking(&sleepers),
            queued_keys: VecDeque::new(),
            taken_presses: VecDeque::new(),
            next_hwnd: 0x1000,
            hwnd_high: None,
            quit: false,
            quit_thread: 0,
            quit_code: 0,
            shown: published::Published::default(),
            main_hwnd: 0,
            edit_hwnd: 0,
            active_hwnd: 0,
            focus_hwnd: 0,
            posted: PostQueue::waking(&sleepers),
            thread_posted: PostQueue::waking(&sleepers),
            sent: Arriving::waking(&sleepers),
            next_sent: 0,
            receiving: Vec::new(),
            remote: HashMap::new(),
            remote_sends: Vec::new(),
            broadcasts: Vec::new(),
            dead_hooks: Vec::new(),
            input: Arriving::waking(&sleepers),
            input_since: None,
            held: VecDeque::new(),
            held_asking: None,
            last_input: 0,
            cursor: (0, 0),
            keys: vec![0; 256],
            async_keys: vec![0; 256],
            capture: 0,
            fit_maximized: 0,
            drag_outline: false,
            hooks: Vec::new(),
            running_hooks: Vec::new(),
            foreign_send: 0,
            timers: Arriving::waking(&sleepers),
            next_timer_id: 0x0000_7000,
            menus: std::collections::HashMap::new(),
            next_menu: 0x0000_6000,
            atoms: Vec::new(),
            message_pos: (0, 0),
            message_time: 0,
            last_click: (0, 0, 0, 0, 0),
            mouse_leave: 0,
            mouse_leave_nc: 0,
            mouse_hover: None,
            pointer_over: None,
            screen: (1024, 700),
            modal: 0,
            open_menus: Vec::new(),
            menu_bar_hot: None,
            menu_tracking: false,
            menu_end: false,
            menu_loop: None,
            caret: (0, 0, 0, 0, 0, false),
            caret_hides: 0,
            caret_look: caret::Look::Solid,
            caret_since: 0,
            caret_blink: caret::BLINK_MS,
            caret_paint: 0,
            pending_chars: VecDeque::new(),
            later_chars: VecDeque::new(),
            key_presses: 0,
            last_key_down: None,
            pending_activate: None,
            pending_restore: false,
            display_pending: Vec::new(),
            pending_deactivate: false,
            flashing: Vec::new(),
            refused_active: 0,
            icons: HashMap::new(),
            tray: Vec::new(),
            tray_requests: Default::default(),
            toast_requests: Vec::new(),
            toast_events: Vec::new(),
            unicode_procs: std::collections::HashSet::new(),
            wide_arg: None,
            wide_reply: None,
            wide_sender: false,
            creating_wide: false,
            fetching_wide: false,
            unicode_pages: std::collections::HashSet::new(),
            ext: dlls::Ext::default(),
            deferred: std::collections::HashMap::new(),
            accelerators: std::collections::HashMap::new(),
            idle_exits: 0,
            wait_idle_rounds: 0,
            idle_limit: None,
            script: None,
            script_wait: 0,
            script_until: None,
            script_mark: None,
            script_lent: false,
            scroll_bar_brush: 0,
            alt_alone: false,
            alt_with_key: false,
            keyboard_generation: 0,
            keyboard_seen: None,
            keyboard_layout: 0,
            dead_key: 0,
            retyped_dead: 0,
            published: Vec::new(),
            stacked: Vec::new(),
            stacked_hits: Vec::new(),
            queue_seen: std::collections::HashMap::new(),
        }
    }
}

impl GuiState {
    /// Something changed that the desktop should draw again (it sees it
    /// without taking the program's lock, `shown`).
    pub fn mark_dirty(&self) {
        self.shown.mark_changed();
    }

    /// [`mark_dirty`](Self::mark_dirty) for drawing on a window's surface:
    /// what [`drawn`](Self::drawn) counts now, with this change.
    pub fn mark_drawn(&self) -> u64 {
        self.shown.mark_drawn()
    }

    /// Only a layer over a window changed (a GL frame, another process's
    /// frame), or a window's place: the desktop draws again, its copies of
    /// the windows' surfaces still good (#277, #2272).
    pub fn mark_layer_dirty(&self) {
        self.shown.mark_layer_changed();
    }

    /// Counts what may have changed a window surface's pixels: the
    /// desktop's copy of one is good while this stays the same (#277).
    pub fn drawn(&self) -> u64 {
        self.shown.drawn()
    }

    /// The program's notification-area icons changed (`notifyicon`).
    pub fn mark_tray_changed(&self) {
        self.shown.mark_tray_changed();
    }

    /// See [`published::Shown::tray`].
    pub fn tray_generation(&self) -> u64 {
        self.shown.share().tray()
    }

    pub fn is_dirty(&self) -> bool {
        self.shown.changed()
    }

    /// Whether something changed since the last call (and no longer).
    pub fn take_dirty(&self) -> bool {
        self.shown.take_changed()
    }

    pub fn window(&self, hwnd: u32) -> Option<&GuestWindow> {
        self.windows.iter().find(|window| window.hwnd == hwnd)
    }

    /// (A window changed by another thread while its own sleeps in
    /// GetMessage may need painting: that thread looks again, #2319.)
    pub fn window_mut(&mut self, hwnd: u32) -> Option<&mut GuestWindow> {
        let window = self.windows.iter_mut().find(|window| window.hwnd == hwnd)?;
        self.sleepers.touched(window.thread);
        Some(window)
    }

    /// Something came that a message loop takes and no queue told of (a
    /// quit, an activation, a timer set anew, the screen's new size):
    /// the threads that sleep for messages look again (#2319).
    pub fn arrived(&self) {
        self.sleepers.arrived();
    }

    pub fn wndproc_for(&self, hwnd: u32) -> Option<u32> {
        let window = self.window(hwnd)?;
        if window.wndproc != 0 {
            return Some(window.wndproc);
        }
        self.classes
            .iter()
            .find(|class| class.name.eq_ignore_ascii_case(&window.class))
            .map(|class| class.wndproc)
            .filter(|wndproc| *wndproc != 0)
    }

    pub fn is_edit_control(&self, hwnd: u32) -> bool {
        self.window(hwnd)
            .map(|window| window.class.eq_ignore_ascii_case("edit"))
            .unwrap_or(false)
    }

    /// Walk up the parent chain to find the top-level owner of `hwnd`.
    pub fn top_level_for(&self, hwnd: u32) -> Option<u32> {
        let mut current = self.window(hwnd)?;
        for _ in 0..16 {
            if current.parent == 0 {
                return Some(current.hwnd);
            }
            current = self.window(current.parent)?;
        }
        None
    }

    /// Find the EDIT control that belongs to a top-level window.
    pub fn child_edit_for(&self, hwnd: u32) -> Option<u32> {
        self.find_edit_child(hwnd, 8)
    }

    /// Text rendered in a top-level window's client area.
    pub fn client_text_for(&self, hwnd: u32) -> Option<&[u8]> {
        let edit = self.child_edit_for(hwnd)?;
        self.window(edit).map(|window| window.text.as_slice())
    }

    fn find_edit_child(&self, parent: u32, depth: usize) -> Option<u32> {
        if depth == 0 {
            return None;
        }
        for window in &self.windows {
            if window.parent == parent && window.class.eq_ignore_ascii_case("edit") {
                return Some(window.hwnd);
            }
        }
        for window in &self.windows {
            if window.parent == parent {
                if let Some(hwnd) = self.find_edit_child(window.hwnd, depth - 1) {
                    return Some(hwnd);
                }
            }
        }
        None
    }

    /// The window Windows activates when the foreground window's program
    /// ends: the top one in the z-order (the last) of the visible
    /// top-level windows that are not minimized. A minimized one is never
    /// brought back by it (#698).
    pub fn window_to_activate_next(&self) -> Option<u32> {
        self.windows
            .iter()
            .rev()
            .find(|w| w.parent == 0 && w.style & 0x4000_0000 == 0 && w.visible && !w.minimized && w.width > 0 && w.height > 0)
            .map(|w| w.hwnd)
    }

    pub fn first_visible_top_level(&self) -> Option<u32> {
        self.windows
            .iter()
            .find(|window| window.parent == 0 && window.visible)
            .map(|window| window.hwnd)
    }

    /// Change keyboard focus, notifying both the old and new focus windows.
    pub fn set_focus(&mut self, hwnd: u32) {
        if self.focus_hwnd == hwnd {
            return;
        }
        let previous = self.focus_hwnd;
        self.focus_hwnd = hwnd;
        if previous != 0 {
            self.enqueue(GuestMessage {
                hwnd: previous,
                message: 0x0008, // WM_KILLFOCUS
                wparam: hwnd,
                lparam: 0,
            });
        }
        if hwnd != 0 {
            self.enqueue(GuestMessage {
                hwnd,
                message: 0x0007, // WM_SETFOCUS
                wparam: previous,
                lparam: 0,
            });
        }
        self.mark_dirty();
    }

    /// Activate a top-level window, update z-order, and move focus to its EDIT
    /// child when it has one.
    pub fn activate_window(&mut self, hwnd: u32) {
        let Some(top) = self.top_level_for(hwnd) else {
            return;
        };
        if self.active_hwnd == top {
            return;
        }
        let previous = self.active_hwnd;
        if previous != 0 {
            self.enqueue(GuestMessage {
                hwnd: previous,
                message: 0x0006, // WM_ACTIVATE
                wparam: 0,       // WA_INACTIVE
                lparam: 0,
            });
            if self.top_level_for(self.focus_hwnd) == Some(previous) {
                self.set_focus(0);
            }
        }
        self.active_hwnd = top;
        if let Some(index) = self.windows.iter().position(|window| window.hwnd == top) {
            let mut window = self.windows.remove(index);
            // (At the top: no longer at the bottom, #1858.)
            crate::win32::zorder::set_lowered(&mut window, false);
            self.windows.push(window);
        }
        // (Activated: given the activation back later, #1832.)
        crate::win32::user::note_activated(self, top);
        self.enqueue(GuestMessage {
            hwnd: top,
            message: 0x0006, // WM_ACTIVATE
            wparam: 1,       // WA_ACTIVE
            lparam: 0,
        });
        let focus = self.child_edit_for(top).unwrap_or(top);
        self.set_focus(focus);
        self.mark_dirty();
    }

    pub fn enqueue(&mut self, message: GuestMessage) {
        self.queue.push_back(message);
    }

    /// The id `SetTimer(NULL, id, ...)` uses (#2624, `msg2392.c` `timers`):
    /// `id` itself when a window-less timer already has it, else a fresh
    /// non-zero id no window-less timer is using (nor `id`, which no timer
    /// had).
    pub fn windowless_timer_id(&mut self, id: u64) -> u64 {
        if id != 0 && self.timers.iter().any(|t| t.hwnd == 0 && t.id == id) {
            return id;
        }
        loop {
            let next = u64::from(self.next_timer_id);
            self.next_timer_id = match self.next_timer_id.wrapping_add(1) {
                0 => 0x0000_7000,
                n => n,
            };
            if next != 0 && next != id && !self.timers.iter().any(|t| t.hwnd == 0 && t.id == next) {
                return next;
            }
        }
    }
}

/// Guest-callable entry points Win32 needs besides imports: built-in window
/// procedures, COM methods, and `GetProcAddress` slots.
/// How long raw input waited in programs' queues: count, total and
/// longest microseconds since the last `input_delay_take`.
static INPUT_DELAY: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

impl GuiState {
    /// Give the program an input event (the desktop, the window system).
    pub fn push_input(&mut self, event: RawInput) {
        if self.input.is_empty() {
            self.input_since = Some(std::time::Instant::now());
        }
        self.input.push_back(event);
    }

    /// The next input event, noting how long the queue waited for it.
    pub fn pop_input(&mut self) -> Option<RawInput> {
        let event = self.input.pop_front()?;
        if let Some(since) = self.input_since.take() {
            use std::sync::atomic::Ordering::Relaxed;
            let us = since.elapsed().as_micros() as u64;
            INPUT_DELAY[0].fetch_add(1, Relaxed);
            INPUT_DELAY[1].fetch_add(us, Relaxed);
            INPUT_DELAY[2].fetch_max(us, Relaxed);
        }
        if !self.input.is_empty() {
            self.input_since = Some(std::time::Instant::now());
        }
        Some(event)
    }
}

/// How long raw input waited for programs since the last call: count,
/// total and longest microseconds.
pub fn input_delay_take() -> (u64, u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (INPUT_DELAY[0].swap(0, Relaxed), INPUT_DELAY[1].swap(0, Relaxed), INPUT_DELAY[2].swap(0, Relaxed))
}
