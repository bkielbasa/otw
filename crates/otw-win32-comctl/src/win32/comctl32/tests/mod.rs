
/// #822, as Windows (run 50310332519 of the MIRROR guest):
/// PSH_RTLREADING makes the sheet WS_EX_RTLREADING, not mirrored.
#[test]
fn psh_rtlreading_makes_the_sheet_read_right_to_left_and_does_not_mirror_it() {
    assert_eq!(super::sheet_ex_style(0), 0x0001_0000);
    assert_eq!(super::sheet_ex_style(0x800), 0x0001_2000);
    assert_eq!(super::sheet_ex_style(0x800) & 0x0040_0000, 0, "no WS_EX_LAYOUTRTL");
}
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::datetime::{
    DATETIMEPICKERINFO, DTM_CLOSEMONTHCAL, DTM_GETDATETIMEPICKERINFO, DTM_GETIDEALSIZE, DTM_GETMCCOLOR, DTM_GETMCFONT, DTM_GETMCSTYLE, DTM_GETMONTHCAL, DTM_GETRANGE, DTM_GETSYSTEMTIME, DTM_SETFORMATA, DTM_SETFORMATW, DTM_SETMCCOLOR, DTM_SETMCFONT, DTM_SETMCSTYLE, DTM_SETRANGE, DTM_SETSYSTEMTIME, DTS_APPCANPARSE, DTS_LONGDATEFORMAT, DTS_SHOWNONE, DTS_TIMEFORMAT, GDT_ERROR, GDT_NONE, GDT_VALID,
};
use crate::win32::monthcal::{
    month_cal_proc, GDTR_MAX, GDTR_MIN, GMR_DAYSTATE, GMR_VISIBLE, MCHITTESTINFO_V1_SIZE, MCHT_CALENDARDATE, MCHT_CALENDARDATEPREV, MCHT_CALENDARDAY, MCHT_TITLE, MCHT_TITLEBTNNEXT, MCHT_TITLEBTNPREV, MCHT_TODAYLINK, MCM_GETCALENDARBORDER, MCM_GETCALENDARCOUNT, MCM_GETCOLOR, MCM_GETCURSEL, MCM_GETFIRSTDAYOFWEEK, MCM_GETMAXSELCOUNT, MCM_GETMINREQRECT, MCM_GETMONTHDELTA, MCM_GETMONTHRANGE, MCM_GETSELRANGE, MCM_GETTODAY, MCM_HITTEST, MCM_SETCALENDARBORDER, MCM_SETCOLOR, MCM_SETCURSEL, MCM_SETDAYSTATE, MCM_SETFIRSTDAYOFWEEK, MCM_SETMAXSELCOUNT, MCM_SETMONTHDELTA, MCM_SETSELRANGE, MCM_SETTODAY, MCM_SIZERECTTOMIN, MCSC_TEXT, MCSC_TITLEBK, MCS_DAYSTATE, MCS_MULTISELECT, MCS_WEEKNUMBERS,
};

mod list_items;
mod list_image_callback;
mod list_image_views;
mod list_header_edit;
mod list_selection;
mod list_columns;
mod header_filters;
mod header_filter_row;
mod header_height;
mod datetime;
mod updown;
mod monthcal;
mod list_scroll;
mod list_bar_colours;
mod list_scroll_steps;
mod list_icons;
mod list_icon_arrange;
mod list_icon_line;
mod list_icon_rows;
mod list_icon_bar_across;
mod list_origin_bar;
mod list_checks;
mod list_changing;
mod list_insert_state;
mod list_deleting;
mod list_report_labels;
mod list_focus_rect;
mod list_hit_outside;
mod list_row_clicks;
mod list_189;
mod list_drags;
mod list_label_hits;
mod list_rows_gap;
mod list_row_height;
mod list_selection_look;
mod list_custom_colours;
mod list_view_rect;
mod list_view_column;
mod list_icon_bounds;
mod list_icon_fit;
mod list_sort;
mod propsheet;
mod labels_guest;
mod guests_lists;
mod list_loops;
mod vis2303;
mod list_paint_dc;
mod paint_dc;
// The three-way comparison's list view (#2222).
mod list_2222;
mod list_2234;
mod list_2306;
mod list_2325;
mod list_2356;
mod list_2378;
mod list_2377;
mod list_2394;
mod list_2395;
mod list_2396;
mod list_2398;
mod list_2407;
mod list_2407_tile;
mod list_filedlg_view;
mod list_2410;
mod list_2411;
mod list_2845;
// ComboBoxEx32's item images (#2214).
mod combo_ex_images;
// What a ComboBoxEx32 draws of its ComboBox's items (#2423).
mod combo_ex_draw;
mod dlg_code;
mod lparam_high;
mod handle_high;
// The A or W notifications a control's parent asked for (#2240).
mod notify_format;
use self::list_items::{selected_ranges, font_handle, dejavu};
use self::list_header_edit::{label, type_into};
use self::list_selection::{selection, set_item_state, press, key};
use self::list_columns::{header_to_program, list_pixel};
use self::header_filters::{N_FILTERCHANGE, N_FILTERBTNCLICK, N_BEGINFILTEREDIT, N_ENDFILTEREDIT, N_ITEMSTATEICONCLICK, styled_header, dark_pixels, N_ITEMKEYDOWN, N_DROPDOWN, N_OVERFLOWCLICK};
use self::datetime::{day4, program_control, ST, put_st, get_st};
use self::list_scroll::{small_list, list_bars, list_bar, wheel, drag_thumb};
use self::list_icons::{lv_rect, sized_list, lv_position, set_position, lv_origin, image_list_of};
use self::list_sort::{insert_item, set_item_text, rows, labels_of};

#[test]
fn the_common_controls_reach_it_through_the_dll_registry() {
    // The common controls register with the core (#401): COMCTL32's
    // functions by name from any DLL and by ordinal, its image lists
    // in the process's leaf state, its window classes' procedures.
    use crate::kernel::{memory::AsDyn, pe::ImportName};
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut m) = x86();
    assert_eq!(crate::win32::arg_count("COMCTL32.dll", &ImportName::Ordinal(17)), Some(0));
    assert_eq!(crate::win32::arg_count("comctl32.dll", &ImportName::ByName("ImageList_Create".into())), Some(5));
    assert_eq!(crate::win32::arg_count("COMCTL32.dll", &ImportName::ByName("PropertySheetA".into())), Some(1));
    // Windows Forms on the .NET Framework looks ImageList_WriteEx up
    // with GetProcAddress to tell comctl32 6 (visual styles) from 5
    // (#458): found by a 32-bit program and a 64-bit one, with
    // ImageList_ReadEx; a function comctl32 has not got is not.
    for (name, count) in [("ImageList_WriteEx", 3), ("ImageList_ReadEx", 4)] {
        let import = ImportName::ByName(name.into());
        assert_eq!(crate::win32::arg_count("comctl32.dll", &import), Some(count), "{name}");
        assert_eq!(crate::win32::x64::arg_count(&ctx, "comctl32.dll", &import), Some(count), "{name} (64-bit)");
        assert!(crate::win32::has_implementation("comctl32.dll", &import), "{name}");
    }
    assert_eq!(crate::win32::arg_count("comctl32.dll", &ImportName::ByName("ImageList_NoSuchFunction".into())), None);
    let list = call32(&ctx, &mut m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0, 1, 1]) as u32;
    assert_ne!(list, 0);
    assert!(ctx.shared.borrow().ext.find::<crate::win32::commctrl::ImageLists>().is_some_and(|lists| lists.contains_key(&list)));
    assert_eq!(call32(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[list]), 0);
    assert!(crate::win32::dlls::registry::window_proc(&ctx, &mut AsDyn(&mut m), "OTW_NoSuchProc", 0, 0, 0, 0).is_none());
    assert!(ctx.shared.borrow().gui.ext.find::<Controls>().is_none(), "no control yet");
}

/// #510: a sheet's frame takes its first page's font (and DS_SHELLFONT
/// with it), so that the frame is measured in the pages' dialog units;
/// a first page naming no font leaves the frame in MS Sans Serif 8.
#[test]
fn a_property_sheet_frame_takes_its_first_pages_font() {
    let page = |style: u32, font: Option<(u16, &str)>| DialogTemplate {
        style,
        ex_style: 0,
        x: 0,
        y: 0,
        cx: 100,
        cy: 50,
        class: None,
        title: Vec::new(),
        title_wide: Vec::new(),
        font: font.map(|(points, face)| TemplateFont { point_size: points, weight: 0, italic: false, charset: 1, face: face.as_bytes().to_vec() }),
        items: Vec::new(),
    };
    let (style, font) = frame_font(Some(&page(0x4000_0000 | controls::DS_SHELLFONT, Some((8, "MS Shell Dlg")))));
    let font = font.unwrap();
    assert_eq!((style, font.point_size, font.face.as_slice()), (controls::DS_SHELLFONT, 8, &b"MS Shell Dlg"[..]));
    let (style, font) = frame_font(Some(&page(controls::DS_SETFONT, Some((8, "MS Sans Serif")))));
    assert_eq!((style, font.unwrap().face.as_slice()), (controls::DS_SETFONT, &b"MS Sans Serif"[..]));
    // #545: a page in the system font (no DS_SETFONT) has its frame in
    // it too, so both take the system font's base units.
    let (style, font) = frame_font(Some(&page(0, None)));
    assert_eq!((style, font.is_none()), (0, true));
    assert_eq!(frame_font(None).1.unwrap().face, b"MS Sans Serif");
}

#[derive(Default)]
struct Sparse(std::collections::BTreeMap<u32, u8>);
impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

fn list(ctx: &ApiContext, style: u32) -> u32 {
    let hwnd = 0x200;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "SysListView32".into(),
        style,
        width: 300,
        height: 200,
        ..Default::default()
    });
    hwnd
}
// ── The header (#534) and label editing (#532), as a program sees them ──

const PARENT_PROC: u32 = 0x40_9000;
const PARENT: u32 = 0x100;
/// OTW's procedures' addresses here.
const PROCS: [(u32, &str); 10] = [
    (0x7000_0300, "OTW_ListViewProc"),
    (0x7000_0304, "OTW_HeaderProc"),
    (0x7000_0308, "OTW_EditProc"),
    (0x7000_030C, "OTW_LabelEditProc"),
    (0x7000_0310, "OTW_DateTimeProc"),
    (0x7000_0314, "OTW_MonthCalProc"),
    (0x7000_0318, "OTW_UpDownProc"),
    (0x7000_031C, "OTW_UpDownBuddyProc"),
    (0x7000_0320, "OTW_SubclassProc"),
    (0x7000_0324, "OTW_TreeViewProc"),
];

/// A notification as the parent read it: its code, then for
/// NMLISTVIEW iItem and iSubItem, for NMHEADER iItem and its HDITEM's
/// width (-1 without one), for NMLVDISPINFO iItem and lParam and its
/// text (None for a NULL pszText).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen(i32, i32, i32, Option<String>);

/// The memory of a program whose window (`PARENT`) holds the list: its
/// procedure records the WM_NOTIFYs it is sent, reading them in the
/// process's layout, and answers `answers[code]` (else 0).
struct Program {
    memory: crate::win32::nt6::testing::Sparse,
    seen: Vec<Seen>,
    answers: std::collections::HashMap<i32, u32>,
    /// What the parent does when told a code: (code, what) run with
    /// the window's own memory (none: nothing).
    commands: Vec<(u32, u32, u32, u32)>,
    /// NM_CUSTOMDRAW's answers by draw stage (#607).
    draw_answers: std::collections::HashMap<u32, u32>,
    /// A list's NM_CUSTOMDRAW (#609): the colours (clrText,
    /// clrTextBk) the parent sets at a stage and subitem, and the
    /// stages, items and subitems whose answer is CDRF_SKIPDEFAULT.
    draw_colours: std::collections::HashMap<(u32, u32), (u32, u32)>,
    draw_skips: Vec<(u32, i32, u32)>,
    /// The colours a list's item and subitem stages arrived with (#1329):
    /// stage, item, subitem, clrText, clrTextBk. `KEEP` as a stage's
    /// clrText in `draw_colours` leaves it as it came.
    draw_seen: Vec<(u32, i32, u32, u32, u32)>,
    /// HDN_GETDISPINFO's answer: the text, image and mask flags added.
    dispinfo: (String, i32, u32),
    /// NM_CUSTOMDRAW: the uItemState the parent leaves at a stage
    /// (#620).
    draw_states: std::collections::HashMap<u32, u32>,
    /// The WM_DRAWITEMs seen: CtlType, CtlID, itemID, itemState,
    /// hwndItem, rcItem, itemData.
    drawn: Vec<(u32, u32, u32, u32, u32, crate::win32::gfx::Rect, u32)>,
    /// The WM_VSCROLLs and WM_HSCROLLs seen: the message, wParam,
    /// lParam (an up-down's, #635).
    scrolls: Vec<(u32, u32, u32)>,
    /// LVM_SORTITEMS(EX)'s calls of `COMPARE_PROC` (#712): its
    /// arguments; it answers by `compare` (else 0) and fails (None)
    /// from call `compare_fails_at` on.
    compares: Vec<(u32, u32, u32)>,
    compare: Option<fn(u32, u32, u32) -> i32>,
    compare_fails_at: usize,
    /// A desktop is attached (modal loops wait for input, #741), and
    /// how often they waited.
    host: bool,
    waits: u32,
    /// The WM_CONTEXTMENUs the parent was sent: wParam, lParam.
    context_menus: Vec<(u32, u32)>,
    /// LVN_ITEMCHANGING answered by its iItem, uNewState and uOldState
    /// (#1243; else by `answers`).
    refuse_changing: Option<fn(i32, u32, u32) -> bool>,
    /// LVN_INSERTITEM, LVN_DELETEITEM and LVN_DELETEALLITEMS: the parent
    /// asks the list (through this context) for its LVM_GETITEMCOUNT and
    /// LVM_GETITEMW's answer and lParam of the item named, as lv1066.c's
    /// round lv1524 (#1524; none: not asked).
    asks_list: Option<ApiContext>,
    /// #1696: what the parent's procedure (WM_APP+n, WM_TIMER) and the
    /// thread's WH_MSGFILTER hook (`FILTER_PROC`) were given, in order;
    /// what each wait of a loop brings next (posted to the parent, or
    /// input), through this context.
    loop_log: Vec<String>,
    on_wait: Option<(ApiContext, std::collections::VecDeque<list_loops::Brought>)>,
    /// The LVN_GETDISPINFOs seen, as lv2222.c prints them (#2306):
    /// iItem, iSubItem, mask and cchTextMax (-1 without LVIF_TEXT).
    asked: Vec<(i32, i32, u32, i32)>,
    /// Each of those asks' stateMask (0 without LVIF_STATE; lv2325.c
    /// "asks", #2326).
    asked_states: Vec<u32>,
    /// LVN_GETDISPINFO's LVIF_STATE answered: the state of item
    /// `iItem & 7`, every bit of it whatever the stateMask, as lv2356.c's
    /// parent (#2356).
    item_states: [u32; 8],
    /// That state answered for subitem 0 alone, 0 for the others
    /// (lv2398.c's "-sub0" parents, #2396).
    first_states: bool,
    /// LVN_ODFINDITEM's answer, and those seen: iStart, the flags and
    /// the text (#2357).
    found: u32,
    finds: Vec<(i32, u32, Option<String>)>,
    /// What the parent leaves in LVN_INCREMENTALSEARCH's lParam, if
    /// anything (#2377).
    search_answer: Option<i32>,
    /// The WM_MEASUREITEMs seen (CtlType, CtlID, itemHeight), and the
    /// itemHeight the parent leaves, if another (#2845).
    measured: Vec<(u32, u32, u32)>,
    measure_to: Option<u32>,
}

/// `draw_colours`' clrText that leaves the structure's own.
const KEEP: u32 = 0xFFFE_FFFF;

/// A program's PFNLVCOMPARE (#712).
const COMPARE_PROC: u32 = 0x40_9800;

impl Program {
    fn new(ptr_size: u32) -> Self {
        Self { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), seen: Vec::new(), answers: Default::default(), commands: Vec::new(), draw_answers: Default::default(), draw_colours: Default::default(), draw_skips: Vec::new(), draw_seen: Vec::new(), dispinfo: Default::default(), drawn: Vec::new(), draw_states: Default::default(), scrolls: Vec::new(), compares: Vec::new(), compare: None, compare_fails_at: usize::MAX, host: false, waits: 0, context_menus: Vec::new(), refuse_changing: None, asks_list: None, loop_log: Vec::new(), on_wait: None, asked: Vec::new(), asked_states: Vec::new(), item_states: [0; 8], first_states: false, found: 0, finds: Vec::new(), search_answer: None, measured: Vec::new(), measure_to: None }
    }

    /// The NM_CUSTOMDRAWs seen, and forget all (#609).
    fn take_drawn(&mut self) -> Vec<Seen> {
        self.take().into_iter().filter(|s| s.0 == -12).collect()
    }

    /// The notifications seen but LVN_ITEMCHANGING and LVN_ITEMCHANGED
    /// (the selection's, pinned by list_changing.rs) and LVN_INSERTITEM,
    /// LVN_DELETEITEM and LVN_DELETEALLITEMS (list_deleting.rs), and
    /// forget them.
    fn take(&mut self) -> Vec<Seen> {
        let seen = core::mem::take(&mut self.seen);
        seen.into_iter().filter(|s| s.0 != LVN_ITEMCHANGED as i32 && !(-104..=-100).contains(&s.0)).collect()
    }
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn has_host(&self) -> bool {
        self.host
    }
    fn pump(&mut self, _block: bool) {
        self.waits += 1;
        assert!(self.waits < 100, "waited for input that will not come");
        if let Some((ctx, brought)) = self.on_wait.as_mut() {
            list_loops::bring(ctx, brought);
        }
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        if func == COMPARE_PROC {
            assert_eq!(args.len(), 3, "compare(lParam1, lParam2, lParamSort)");
            if self.compares.len() >= self.compare_fails_at {
                return None;
            }
            self.compares.push((args[0], args[1], args[2]));
            return Some(self.compare.map_or(0, |f| f(args[0], args[1], args[2])) as u32);
        }
        if func == list_loops::FILTER_PROC {
            let message = self.memory.read_u32(args[2] + 4).unwrap();
            self.loop_log.push(format!("filter {:x} {message:x}", args[0]));
            return Some(0);
        }
        if func == updown::WIDE_EDIT_PROC {
            return Some(updown::wide_edit(&mut self.memory, &mut self.loop_log, args));
        }
        assert_eq!(func, PARENT_PROC);
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        if msg >= 0x8000 || msg == 0x0113 {
            self.loop_log.push(format!("msg {msg:x}"));
        }
        if msg == WM_COMMAND {
            self.commands.push((args[0], msg, wparam, lparam));
        }
        if msg == 0x0114 || msg == 0x0115 {
            self.scrolls.push((msg, wparam, lparam));
        }
        if msg == 0x007B {
            self.context_menus.push((wparam, lparam));
        }
        use crate::win32::x64::{View, LVITEM, NMHDR, NMLISTVIEW};
        if msg == 0x002C {
            let view = View::new(&self.memory, &crate::win32::x64::MEASUREITEMSTRUCT, lparam);
            let seen = [0, 1, 4].map(|f| view.get32(self, f));
            self.measured.push((seen[0], seen[1], seen[2]));
            if let Some(height) = self.measure_to {
                view.set(self, 4, height);
            }
            return Some(1);
        }
        if msg == 0x002B {
            let dis = View::new(&self.memory, &crate::win32::x64::DRAWITEMSTRUCT, lparam);
            let rect = crate::win32::gdi::read_rect(self, dis.at(7)).unwrap();
            let fields: Vec<u32> = [0, 1, 2, 4, 5, 8].iter().map(|&f| dis.get32(self, f)).collect();
            self.drawn.push((fields[0], fields[1], fields[2], fields[3], fields[4], rect, fields[5]));
            return Some(1);
        }
        if msg != WM_NOTIFY {
            return Some(0);
        }
        let x64 = self.memory.ptr_size() == 8;
        let code = View::new(&self.memory, &NMHDR, lparam).get32(self, 2) as i32;
        let seen = match code {
            // NM_CUSTOMDRAW: the stage, the item, and its rectangle,
            // state and lParam; answered by stage.
            -12 => {
                use crate::win32::header::{NMCUSTOMDRAW, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
                let view = View::new(&self.memory, &NMCUSTOMDRAW, lparam);
                let stage = view.get32(self, NMCD_STAGE);
                let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
                let more = format!("{} {} {} {} {} {:x}", r.left, r.top, r.right, r.bottom, view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM));
                let item = view.get32(self, NMCD_ITEM) as i32;
                // A list's subitem stages: iSubItem too (#609).
                let lv = View::new(&self.memory, &NMLVCUSTOMDRAW, lparam);
                let sub = if stage & CDDS_SUBITEM != 0 { lv.get32(self, NMLV_SUBITEM) } else { 0 };
                let more = if stage & CDDS_SUBITEM != 0 { format!("{more} sub {sub}") } else { more };
                self.seen.push(Seen(code, stage as i32, item, Some(more)));
                let came = (lv.get32(self, NMLV_TEXT), lv.get32(self, NMLV_TEXTBK));
                self.draw_seen.push((stage, item, sub, came.0, came.1));
                if let Some(&(text, back)) = self.draw_colours.get(&(stage, sub)) {
                    if text != KEEP {
                        lv.set(self, NMLV_TEXT, text);
                    }
                    lv.set(self, NMLV_TEXTBK, back);
                }
                if let Some(&state) = self.draw_states.get(&stage) {
                    view.set(self, NMCD_STATE, state);
                }
                let skip = if self.draw_skips.contains(&(stage, item, sub)) { crate::win32::header::CDRF_SKIPDEFAULT } else { 0 };
                return Some(self.draw_answers.get(&stage).copied().unwrap_or(0) | skip);
            }
            // HDN_FILTERBTNCLICK (#608): the item and the button's
            // rectangle (NMHDFILTERBTNCLICK).
            -313 => {
                let view = View::new(&self.memory, &crate::win32::header::NMHDFILTERBTNCLICK, lparam);
                let r = crate::win32::gdi::read_rect(self, view.at(5)).unwrap();
                let item = view.get32(self, 4) as i32;
                self.seen.push(Seen(code, item, r.left, Some(format!("{} {} {} {}", r.left, r.top, r.right, r.bottom))));
                return Some(self.answers.get(&code).copied().unwrap_or(0));
            }
            // HDN_GETDISPINFO: answered with `dispinfo`.
            -309 | -329 => {
                use crate::win32::header::{NMHDDISPINFO, NMHDI_IMAGE, NMHDI_ITEM, NMHDI_MASK, NMHDI_TEXT, NMHDI_CCH};
                let view = View::new(&self.memory, &NMHDDISPINFO, lparam);
                let (item, mask) = (view.get32(self, NMHDI_ITEM) as i32, view.get32(self, NMHDI_MASK));
                let (text, image, extra) = self.dispinfo.clone();
                let (at, capacity) = (view.get32(self, NMHDI_TEXT), view.get32(self, NMHDI_CCH));
                assert!(capacity as usize > text.len());
                if code == -329 {
                    self.memory.write_bytes(at, &crate::win32::nt6::testing::wide(&text)).unwrap();
                } else {
                    self.memory.write_bytes(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
                }
                view.set(self, NMHDI_IMAGE, image as u32);
                view.set(self, NMHDI_MASK, mask | extra);
                Seen(code, item, mask as i32, None)
            }
            // HDN_ITEMKEYDOWN (#619): the item and the key (iButton).
            -317 => {
                let view = View::new(&self.memory, &crate::win32::header::NMHEADER, lparam);
                Seen(code, view.get32(self, crate::win32::header::NMH_ITEM) as i32, view.get32(self, crate::win32::header::NMH_BUTTON) as i32, None)
            }
            -399..=-300 => {
                let view = View::new(&self.memory, &crate::win32::header::NMHEADER, lparam);
                let item = view.get32(self, crate::win32::header::NMH_ITEM) as i32;
                let pitem = view.get32(self, crate::win32::header::NMH_PITEM);
                let width = if pitem == 0 {
                    -1
                } else {
                    // The width, or the order (HDN_ENDDRAG).
                    let hditem = View::new(&self.memory, &crate::win32::header::HDITEM, pitem);
                    let mask = hditem.get32(self, 0);
                    if mask & 1 != 0 {
                        hditem.get32(self, 1) as i32
                    } else if mask & 0x80 != 0 {
                        hditem.get32(self, 8) as i32
                    } else if mask == 0x4 {
                        // The format (HDN_ITEMSTATEICONCLICK, #608).
                        hditem.get32(self, 5) as i32
                    } else {
                        -1
                    }
                };
                Seen(code, item, width, None)
            }
            // NM_RELEASEDCAPTURE, NM_SETFOCUS, NM_KILLFOCUS,
            // DTN_DROPDOWN, DTN_CLOSEUP: a plain NMHDR.
            -16 | -7 | -8 | -754 | -753 => Seen(code, 0, 0, None),
            // DTN_DATETIMECHANGE (#626): dwFlags and the date and time.
            -759 => {
                let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMECHANGE, lparam);
                let st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                let flags = view.get32(self, 4);
                Seen(code, flags as i32, i32::from(st[2]), (flags == 0).then(|| st_text(&st)))
            }
            // MCN_SELCHANGE, MCN_SELECT: the first and last day.
            -749 | -746 => {
                let view = View::new(&self.memory, &crate::win32::monthcal::NMSELCHANGE, lparam);
                let (a, b) = (crate::win32::monthcal::read_st(self, view.at(4)).unwrap(), crate::win32::monthcal::read_st(self, view.at(5)).unwrap());
                Seen(code, 0, 0, Some(format!("{}..{}", st_text(&a), st_text(&b))))
            }
            // MCN_GETDAYSTATE: answered with day 5 of every month bold.
            -747 => {
                let view = View::new(&self.memory, &crate::win32::monthcal::NMDAYSTATE, lparam);
                let start = crate::win32::monthcal::read_st(self, view.at(4)).unwrap();
                let (count, states) = (view.get32(self, 5), view.get32(self, 6));
                assert_ne!(states, 0, "a buffer for the states");
                for i in 0..count {
                    let _ = self.memory.write_u32(states + 4 * i, 1 << 4);
                }
                Seen(code, count as i32, 0, Some(st_text(&start)))
            }
            // DTN_FORMATQUERY: the callback field 60 wide.
            -742 | -755 => {
                let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMATQUERY, lparam);
                let at = view.get32(self, 4);
                let format = crate::win32::nt6::read_text(self, at, code == -742);
                let _ = self.memory.write_u32(view.at(5), 60);
                Seen(code, 0, 0, Some(format))
            }
            // DTN_FORMAT: "<letters:year>".
            -743 | -756 => {
                let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMAT, lparam);
                let at = view.get32(self, 4);
                let format = crate::win32::nt6::read_text(self, at, code == -743);
                let st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                let at = view.get32(self, 6);
                assert_eq!(at, view.at(7), "pszDisplay: szDisplay");
                crate::win32::nt6::write_text(self, at, &format!("<{format}:{}>", st[0]), code == -743);
                Seen(code, 0, 0, Some(format))
            }
            // DTN_WMKEYDOWN: the year one on.
            -744 | -757 => {
                let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEWMKEYDOWN, lparam);
                let at = view.get32(self, 5);
                let format = crate::win32::nt6::read_text(self, at, code == -744);
                let mut st = crate::win32::monthcal::read_st(self, view.at(6)).unwrap();
                st[0] += 1;
                crate::win32::monthcal::write_st(self, view.at(6), &st);
                Seen(code, view.get32(self, 4) as i32, 0, Some(format))
            }
            // DTN_USERSTRING: "next year" is the year one on, "none"
            // no date; else nothing taken.
            -745 | -758 => {
                let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMESTRING, lparam);
                let at = view.get32(self, 4);
                let typed = crate::win32::nt6::read_text(self, at, code == -745);
                let mut st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                match typed.as_str() {
                    "next year" => {
                        st[0] += 1;
                        crate::win32::monthcal::write_st(self, view.at(5), &st);
                    }
                    "none" => view.set(self, 6, 1),
                    _ => view.set(self, 6, u32::MAX),
                }
                Seen(code, 0, 0, Some(typed))
            }
            -105 | -106 | -175 | -176 => {
                let item = NMHDR.size(x64) + lparam;
                let lvitem = View::new(&self.memory, &LVITEM, item);
                let text = lvitem.get32(self, 5);
                let wide = code < -150;
                let text = (text != 0).then(|| crate::win32::nt6::read_text(self, text, wide));
                Seen(code, lvitem.get32(self, 1) as i32, lvitem.get32(self, 8) as i32, text)
            }
            // LVN_BEGINDRAG, LVN_BEGINRDRAG, NM_RCLICK: ptAction too
            // (#741).
            -109 | -111 | -5 => {
                let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                let at = format!("{} {}", view.get32(self, 9) as i32, view.get32(self, 10) as i32);
                Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, Some(at))
            }
            // LVN_ITEMCHANGED (and LVN_ITEMCHANGING): uNewState and uOldState too;
            // LVN_ODSTATECHANGED (NMLVODSTATECHANGE, laid out as
            // NMLISTVIEW's first fields): iFrom, iTo and the states
            // (#765).
            -100 | -101 | -115 => {
                let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                let (new, old) = (view.get32(self, 6), view.get32(self, 7));
                let seen = Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, Some(format!("{new:x} {old:x}")));
                if let (-100, Some(refuse)) = (code, self.refuse_changing) {
                    let refused = refuse(seen.1, new, old);
                    self.seen.push(seen);
                    return Some(u32::from(refused));
                }
                seen
            }
            // LVN_INSERTITEM, LVN_DELETEITEM, LVN_DELETEALLITEMS (#1524):
            // the rest of NMLISTVIEW, and what the list answers then.
            -104..=-102 => {
                let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                let f: Vec<u32> = (4..=11).map(|i| view.get32(self, i)).collect();
                let (item, list) = (f[0] as i32, View::new(&self.memory, &NMHDR, lparam).get32(self, 0));
                let mut more = format!("changed {:x} new {:x} old {:x} at {},{} param {:x}", f[4], f[2], f[3], f[5] as i32, f[6] as i32, f[7]);
                if let Some(ctx) = self.asks_list.clone() {
                    let count = listview_proc(&ctx, self, list, 0x1004, 0, 0) as i32;
                    let asked = 0x5_9000;
                    let lvitem = View::new(&self.memory, &LVITEM, asked);
                    for (field, value) in [(0, 4), (1, item as u32), (8, 0xEEEE)] {
                        lvitem.set(self, field, value);
                    }
                    let got = if item >= 0 { listview_proc(&ctx, self, list, 0x104B, 0, asked) as i32 } else { -1 };
                    more += &format!(" count {count} get {got} {:x}", lvitem.get32(self, 8));
                }
                Seen(code, item, f[1] as i32, Some(more))
            }
            // LVN_GETDISPINFOA/W: recorded as the other list codes are
            // (where NMLISTVIEW has iItem and iSubItem, the LVITEM's mask
            // and iItem); answered with `dispinfo` when one is set: the
            // text (LVIF_TEXT), the image (LVIF_IMAGE) and the mask flags
            // added (#1920).
            -150 | -177 => {
                let lvitem = View::new(&self.memory, &LVITEM, NMHDR.size(x64) + lparam);
                let (mask, index) = (lvitem.get32(self, 0), lvitem.get32(self, 1));
                let max = if mask & 1 != 0 { lvitem.get32(self, 6) as i32 } else { -1 };
                let sub = lvitem.get32(self, 2) as i32;
                self.asked.push((index as i32, sub, mask, max));
                let state_mask = if mask & 8 != 0 { lvitem.get32(self, 4) } else { 0 };
                self.asked_states.push(state_mask);
                if mask & 8 != 0 {
                    let state = if self.first_states && sub != 0 { 0 } else { self.item_states[index as usize & 7] };
                    lvitem.set(self, 3, state);
                }
                let (text, image, extra) = self.dispinfo.clone();
                if !text.is_empty() || image != 0 || extra != 0 {
                    if mask & 1 != 0 {
                        let at = lvitem.get32(self, 5);
                        let bytes = if code == -177 { crate::win32::nt6::testing::wide(&text) } else { [text.as_bytes(), b"\0"].concat() };
                        self.memory.write_bytes(at, &bytes).unwrap();
                    }
                    if mask & 2 != 0 {
                        lvitem.set(self, 7, image as u32);
                    }
                    lvitem.set(self, 0, mask | extra);
                }
                Seen(code, mask as i32, index as i32, None)
            }
            // LVN_ODFINDITEMA/W (NMLVFINDITEM: iStart after the header,
            // then the LVFINDINFO where a pointer goes): answered with
            // `found` (#2357).
            -152 | -179 => {
                let ptr = if x64 { 8 } else { 4 };
                let start = self.memory.read_u32(NMHDR.size(x64) + lparam).unwrap() as i32;
                let find = (NMHDR.size(x64) + 4).next_multiple_of(ptr) + lparam;
                let flags = self.memory.read_u32(find).unwrap();
                let text = self.memory.read_u32(find + ptr).unwrap();
                let text = (text != 0).then(|| crate::win32::nt6::read_text(self, text, code == -179));
                self.finds.push((start, flags, text.clone()));
                self.seen.push(Seen(code, start, flags as i32, text));
                return Some(self.found);
            }
            // LVN_INCREMENTALSEARCHA/W (an NMLVFINDITEM too): seen with
            // its iStart, flags, text and lParam as lv2377.c prints
            // them; `search_answer` left in its lParam (#2377).
            -162 | -163 => {
                let ptr = if x64 { 8 } else { 4 };
                let start = self.memory.read_u32(NMHDR.size(x64) + lparam).unwrap() as i32;
                let find = (NMHDR.size(x64) + 4).next_multiple_of(ptr) + lparam;
                let flags = self.memory.read_u32(find).unwrap();
                let text = self.memory.read_u32(find + ptr).unwrap();
                let text = crate::win32::nt6::read_text(self, text, code == -163);
                let param = self.memory.read_u32(find + 2 * ptr).unwrap() as i32;
                self.seen.push(Seen(code, start, flags as i32, Some(format!("text \"{text}\" lparam {param}"))));
                if let Some(answer) = self.search_answer {
                    self.memory.write_u32(find + 2 * ptr, answer as u32).unwrap();
                    if x64 {
                        self.memory.write_u32(find + 2 * ptr + 4, (answer >> 31) as u32).unwrap();
                    }
                }
                return Some(0);
            }
            // Version 6's code -189 (#1525): the DWORD after the header,
            // idFrom, and hwndFrom as text.
            -189 => {
                let header = View::new(&self.memory, &NMHDR, lparam);
                let (from, id) = (header.get32(self, 0), header.get32(self, 1));
                let kind = self.memory.read_u32(NMHDR.size(x64) + lparam).unwrap();
                Seen(code, kind as i32, id as i32, Some(format!("{from:x}")))
            }
            _ => {
                let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, None)
            }
        };
        self.seen.push(seen);
        Some(self.answers.get(&code).copied().unwrap_or(0))
    }
}

/// A SYSTEMTIME's date as yyyy-mm-dd.
fn st_text(st: &crate::win32::monthcal::St) -> String {
    format!("{:04}-{:02}-{:02}", st[0], st[1], st[3])
}

/// A context whose OTW procedures are reachable, with the program's
/// top-level window, and a list in it (`style` and LVS_REPORT's view).
fn program_list(ptr_size: u32, style: u32) -> (ApiContext, Program, u32) {
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
    let mut program = Program::new(ptr_size);
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, parent: PARENT, width: 300, height: 200, ..Default::default() };
    let list = user::create_window(&ctx, &mut program, params);
    assert_ne!(list, 0);
    (ctx, program, list)
}

/// LVM_INSERTCOLUMNW and LVM_INSERTITEMW, in the program's layout.
fn fill(ctx: &ApiContext, program: &mut Program, list: u32, columns: &[(&str, i32)], items: &[&str]) {
    use crate::win32::nt6::testing::wide;
    for (index, (title, width)) in columns.iter().enumerate() {
        let text = 0x6_0000 + 0x100 * index as u32;
        program.write_bytes(text, &wide(title)).unwrap();
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x7), (1, 0), (2, *width as u32), (3, text)] {
            view.set(program, field, value);
        }
        assert_eq!(listview_proc(ctx, program, list, 0x1061, index as u32, column), index as u32);
    }
    for (index, label) in items.iter().enumerate() {
        let text = 0x6_8000 + 0x100 * index as u32;
        program.write_bytes(text, &wide(label)).unwrap();
        let item = 0x5_1000;
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, 1 | 4), (1, index as u32), (5, text), (8, 0x50 + index as u32)] {
            view.set(program, field, value);
        }
        assert_eq!(listview_proc(ctx, program, list, 0x104D, 0, item), index as u32);
    }
}

/// The list (and its header) in OTW's bitmap face, as a list with no
/// font set was before it had a font of its own (#1123): for the tests
/// whose numbers need that face. Replays of Windows whose labels were
/// given Windows' widths in it ("i", "x", "item 29x": Selawik's letters
/// are not as wide as Segoe UI's, so a label's rectangle and a view's
/// extent would be a pixel or two off), and tests that look for a text's
/// pixels in its colour or measure it with `user::text_width`. (The
/// cell is Segoe UI's 15 in the list's own font since #1083, so the
/// replays that depend on the rows alone run in it.)
fn faced(ctx: &ApiContext, list: u32) -> u32 {
    drop_own_font(ctx, list);
    for hwnd in [list, header_of(ctx, list)] {
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.font = 0;
        }
    }
    list
}

fn send(ctx: &ApiContext, program: &mut Program, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    user::send(ctx, program, hwnd, msg, wparam, lparam)
}

/// A list's view made `view` as a program makes it: version 6's by
/// LVM_SETVIEW; version 5's, which has no such message (#2433), by its
/// window style's view bits and the WM_STYLECHANGED that follows.
fn set_list_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, view: u32) {
    if ctx.shared.borrow().uxtheme.themed {
        assert_eq!(listview_proc(ctx, memory, list, 0x108E, view, 0), 1, "LVM_SETVIEW");
        return;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(list) {
        window.style = window.style & !3 | view;
    }
    listview_proc(ctx, memory, list, 0x007D, -16i32 as u32, 0);
}

fn at(x: i32, y: i32) -> u32 {
    (x as u32 & 0xFFFF) | (y as u32) << 16
}

const HDN_ITEMCHANGING: i32 = -300;
const HDN_ITEMCHANGED: i32 = -301;
const HDN_ITEMCLICK: i32 = -302;
const HDN_DIVIDERDBLCLICK: i32 = -305;
const HDN_BEGINTRACK: i32 = -306;
const HDN_ENDTRACK: i32 = -307;
const HDN_TRACK: i32 = -308;
