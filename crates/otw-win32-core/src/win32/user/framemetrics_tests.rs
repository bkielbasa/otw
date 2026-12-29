//! #1538: GetSystemMetrics, AdjustWindowRectEx, the frames of the
//! windows there are and of those made afterwards, their menu bars and
//! scroll bars and WM_GETMINMAXINFO's defaults follow
//! SPI_SETNONCLIENTMETRICS as on Windows Server 2025
//! (`scripts/windows-oracle/ncm1538.c`, run 51284817955, kept as
//! `testdata/ncm1538-windows.txt`), replayed state by state.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{
        nt6::testing::{Calls, Sparse},
        ApiContext,
    },
};

const ORACLE: &str = include_str!("../testdata/ncm1538-windows.txt");
pub(super) const DATA: u32 = 0x2000;
const PROC: u32 = 0x7000;
/// The child's: DefWindowProc, which answers its WM_NCCALCSIZE (#2804).
const KID_PROC: u32 = 0x7010;
const MENU: u32 = 0x500;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const MAIN: u32 = WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL;
const TOOL: u32 = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME;
const KID: u32 = WS_CHILD | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_VSCROLL | WS_HSCROLL;
const OBJID_MENU: u32 = 0xFFFF_FFFD;
const OBJID_HSCROLL: u32 = 0xFFFF_FFFA;
const OBJID_VSCROLL: u32 = 0xFFFF_FFFB;

/// The GetSystemMetrics the frame's sizes make (not SM_CYFULLSCREEN and
/// SM_CYMAXIMIZED, which take the taskbar, 48 high on the runner).
const FRAME_INDICES: [u32; 29] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 21, 28, 29, 30, 31, 32, 33, 34, 35, 51, 52, 53, 54, 55, 58, 59, 60, 61];

/// A state of the probe: its heading's tag and its lines.
struct State {
    tag: &'static str,
    lines: Vec<&'static str>,
}

fn states() -> Vec<State> {
    let mut out: Vec<State> = Vec::new();
    for line in ORACLE.lines() {
        if let Some(rest) = line.strip_prefix("== ") {
            let rest = rest.strip_prefix("vary ").unwrap_or(rest);
            out.push(State { tag: rest.split(' ').next().unwrap(), lines: Vec::new() });
        } else if let Some(state) = out.last_mut() {
            state.lines.push(line);
        }
    }
    out
}

impl State {
    fn line(&self, prefix: &str) -> Option<&'static str> {
        self.lines.iter().find_map(|l| l.trim_start().strip_prefix(prefix))
    }

    /// iBorderWidth, iScrollWidth, iScrollHeight, iCaptionWidth,
    /// iCaptionHeight, iSmCaptionWidth, iSmCaptionHeight, iMenuWidth,
    /// iMenuHeight, iPaddedBorderWidth and the five fonts' heights, as
    /// SPI_GETNONCLIENTMETRICS answered.
    fn ncm(&self) -> Vec<i32> {
        numbers(self.line("ncm ").unwrap())
    }

    /// Whether the caption's, small caption's and menu's fonts are
    /// Windows' own (OTW does not measure fonts: #1580).
    fn own_fonts(&self) -> bool {
        self.ncm()[10..13] == [-12, -12, -12]
    }

    fn metric(&self, index: u32) -> i32 {
        let line = self.line("sm ").unwrap();
        line.split(' ').find_map(|pair| pair.strip_prefix(&format!("{index}="))).unwrap().parse().unwrap()
    }

    /// The iCaptionWidth the probe gave (SPI_GETNONCLIENTMETRICS answers
    /// it held: SM_CXMIN takes the one given).
    fn asked_caption_width(&self) -> i32 {
        match self.tag {
            "changed" | "changedtell" | "cw30" => 30,
            "cw50" => 50,
            _ => 36,
        }
    }
}

pub(super) fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse().ok()).collect()
}

pub(super) fn call(ctx: &ApiContext, memory: &mut Calls, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// SPI_SETNONCLIENTMETRICS (A) of OTW's own metrics with the sizes of
/// `state` and the caption width it gave.
fn set(ctx: &ApiContext, memory: &mut Calls, state: &State) {
    let own = ApiContext::default();
    let mut ansi = nonclient_metrics(&own.shared.borrow().gui);
    let ncm = state.ncm();
    for (at, value) in [4usize, 8, 12, 16, 20, 84, 88, 152, 156, 340].iter().zip(ncm[..10].iter()) {
        ansi[*at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    ansi[16..20].copy_from_slice(&state.asked_caption_width().to_le_bytes());
    memory.write_bytes(DATA, &ansi).unwrap();
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[0x2A, 344, DATA, 0]), 1, "{}", state.tag);
}

pub(super) fn context() -> (ApiContext, Calls) {
    let ctx = ApiContext { procs: std::rc::Rc::new([(KID_PROC, "DefWindowProcA".to_string())].into_iter().collect()), ..ApiContext::default() };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        for (name, wndproc, atom) in [("ncm1538", PROC, 0xC538), ("ncm1538kid", KID_PROC, 0xC539)] {
            shared.gui.classes.push(crate::win32::GuestClass { name: name.into(), wndproc, atom, ..Default::default() });
        }
        let item = |label: &&str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
        shared.gui.menus.insert(MENU, crate::win32::GuestMenu { items: ["&File", "&Edit"].iter().map(item).collect(), popup: false });
    }
    let mut memory = Calls::new(Sparse::new(4));
    // (The window procedure answers 1: WM_NCCREATE goes on.)
    memory.result = 1;
    (ctx, memory)
}

/// The probe's three windows, made as it made them: (main, tool, kid).
pub(super) fn make(ctx: &ApiContext, memory: &mut Calls) -> [u32; 3] {
    let made = |memory: &mut Calls, ex_style: u32, style: u32, (x, y, width, height): (i32, i32, i32, i32), parent: u32, menu: u32| {
        let class = if parent == 0 { "ncm1538" } else { "ncm1538kid" };
        let params = CreateParams { class: class.into(), ex_style, style, x, y, width, height, parent, menu, title: b"w".to_vec(), ..CreateParams::default() };
        let hwnd = create_window(ctx, memory, params);
        assert_ne!(hwnd, 0);
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.visible = true;
        }
        hwnd
    };
    let main = made(memory, 0, MAIN, (100, 100, 400, 300), 0, MENU);
    let tool = made(memory, WS_EX_TOOLWINDOW, TOOL, (520, 100, 300, 200), 0, 0);
    let kid = made(memory, 0, KID, (10, 10, 200, 150), main, 0);
    crate::win32::menu::sync_bar_rows(&mut ctx.shared.borrow_mut(), main);
    [main, tool, kid]
}

/// A window as the probe prints it, the parts OTW draws: its rectangle
/// on the screen, its client area and where it starts in the window, its
/// menu bar and its scroll bars with their arrows' length (not the
/// caption's buttons, which Windows' DWM draws its own size).
pub(super) fn shown(ctx: &ApiContext, memory: &mut Calls, hwnd: u32) -> String {
    let window = ctx.shared.borrow().gui.window(hwnd).unwrap().clone();
    let screen = window_screen_rect(&ctx.shared.borrow().gui, hwnd);
    let (cw, ch) = client_size(&window);
    let (l, t, _, _) = nc_insets(&window);
    let mut out = format!("window={},{} {}x{} client={cw}x{ch} at={l},{t}", screen.left, screen.top, screen.width(), screen.height());
    if window.menu != 0 {
        memory.write_u32(DATA, 32).unwrap();
        assert_eq!(call(ctx, memory, "GetMenuBarInfo", &[hwnd, OBJID_MENU, 0, DATA]), 1);
        let bar: Vec<i32> = (0..4).map(|i| memory.read_u32(DATA + 4 + 4 * i).unwrap() as i32).collect();
        out += &format!(" menubar={},{} {}x{}", bar[0] - screen.left, bar[1] - screen.top, bar[2] - bar[0], bar[3] - bar[1]);
    }
    for (name, object) in [("vscroll", OBJID_VSCROLL), ("hscroll", OBJID_HSCROLL)] {
        let info = scrollinfo::bar_info(&window, (0, 0), object).unwrap();
        let (x, y, r, b) = info.rect;
        if r > x {
            out += &format!(" {name}={x},{y} {}x{} arrow={}", r - x, b - y, info.line_button);
        }
    }
    out
}

/// The probe's line of a window, the parts `shown` gives.
pub(super) fn windows_shown(line: &str) -> String {
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for token in line.split(' ').skip(2) {
        if token.contains('=') {
            groups.push(vec![token]);
        } else if let Some(group) = groups.last_mut() {
            group.push(token);
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut skip_arrow = false;
    for group in groups {
        let key = group[0].split('=').next().unwrap();
        match key {
            "vscroll" | "hscroll" if group.get(1) == Some(&"0x0") => skip_arrow = true,
            "arrow" if skip_arrow => skip_arrow = false,
            "window" | "client" | "at" | "menubar" | "vscroll" | "hscroll" | "arrow" => out.push(group.join(" ")),
            _ => {}
        }
    }
    out.join(" ")
}

fn adjust_case(name: &str) -> (u32, u32, u32) {
    match name {
        "overlapped" => (WS_OVERLAPPEDWINDOW, 0, 0),
        "overlapped+menu" => (WS_OVERLAPPEDWINDOW, 0, 1),
        "caption" => (WS_CAPTION, 0, 0),
        "caption+menu" => (WS_CAPTION | WS_SYSMENU, 0, 1),
        "tool" => (TOOL, WS_EX_TOOLWINDOW, 0),
        "thick" => (WS_POPUP | WS_THICKFRAME, 0, 0),
        "thick+border" => (WS_POPUP | WS_THICKFRAME | WS_BORDER, 0, 0),
        "dlgframe" => (WS_POPUP | WS_DLGFRAME, 0, 0),
        "modal" => (WS_POPUP, WS_EX_DLGMODALFRAME, 0),
        "border" => (WS_POPUP | WS_BORDER, 0, 0),
        "client" => (WS_POPUP, WS_EX_CLIENTEDGE, 0),
        "scroll" => (MAIN, 0, 0),
        "childcap" => (WS_CHILD | WS_CAPTION, 0, 0),
        _ => panic!("{name}"),
    }
}

/// What a state says of the metrics, AdjustWindowRectEx, the windows
/// there were (`existing`), those made then and WM_GETMINMAXINFO.
fn replay_state(ctx: &ApiContext, memory: &mut Calls, state: &State, existing: &[u32; 3]) {
    let tag = state.tag;
    for index in FRAME_INDICES {
        assert_eq!(call(ctx, memory, "GetSystemMetrics", &[index]) as i32, state.metric(index), "{tag}: GetSystemMetrics({index})");
    }
    for line in state.lines.iter().filter_map(|l| l.trim_start().strip_prefix("adjust ")) {
        let (name, rest) = line.split_once(' ').unwrap();
        let (style, ex_style, menu) = adjust_case(name);
        for (at, value) in [(DATA, 0), (DATA + 4, 0), (DATA + 8, 0), (DATA + 12, 0)] {
            memory.write_u32(at, value).unwrap();
        }
        assert_eq!(call(ctx, memory, "AdjustWindowRectEx", &[DATA, style, menu, ex_style]), 1);
        let got: Vec<i32> = (0..4).map(|i| memory.read_u32(DATA + 4 * i).unwrap() as i32).collect();
        assert_eq!(vec![-got[0], -got[1], got[2], got[3]], numbers(rest), "{tag}: AdjustWindowRectEx {name}");
    }
    let names = ["main", "tool", "kid"];
    for (hwnd, name) in existing.iter().zip(names) {
        if let Some(line) = state.line(&format!("before {name} ")) {
            assert_eq!(shown(ctx, memory, *hwnd), windows_shown(&format!("  before {name} {line}")), "{tag}: the {name} made before");
        }
    }
    if state.line("made main ").is_some() {
        let made = make(ctx, memory);
        for (hwnd, name) in made.iter().zip(names) {
            let line = state.line(&format!("made {name} ")).unwrap();
            assert_eq!(shown(ctx, memory, *hwnd), windows_shown(&format!("  made {name} {line}")), "{tag}: the {name} made then");
        }
        let info = min_max_info(ctx, memory, made[0]).unwrap();
        let said = format!(
            "maxsize={}x{} maxpos={},{} mintrack={}x{} maxtrack={}x{}",
            info.max_size.0, info.max_size.1, info.max_position.0, info.max_position.1, info.min_track.0, info.min_track.1, info.max_track.0, info.max_track.1
        );
        assert_eq!(said, state.line("minmax ").unwrap(), "{tag}: WM_GETMINMAXINFO");
        ctx.shared.borrow_mut().gui.windows.retain(|w| !made.contains(&w.hwnd));
    }
}

/// #1538: before any SET the metrics are Windows' own, every one OTW
/// had (SM_CXMIN 136); after each the metrics, AdjustWindowRectEx, the
/// windows there were (placed again as Windows placed them: their client
/// areas kept, the window growing or shrinking round them; the scroll
/// bars' change taken from the client area), those made then and
/// WM_GETMINMAXINFO are Windows'. Every state of the probe whose fonts
/// are Windows' own (the windows there were up to the first that is
/// not).
#[test]
fn the_frames_follow_the_nonclient_metrics_set_as_on_windows() {
    let (ctx, mut memory) = context();
    let memory = &mut memory;
    let existing = make(&ctx, memory);
    let mut replayed = 0;
    let mut windows_kept = true;
    for state in states() {
        if !state.own_fonts() || state.tag == "bigfonts" {
            // (Its windows were placed for fonts OTW does not measure.)
            windows_kept = false;
            continue;
        }
        if state.tag != "default" {
            set(&ctx, memory, &state);
        }
        let state = if windows_kept {
            state
        } else {
            State { tag: state.tag, lines: state.lines.into_iter().filter(|l| !l.trim_start().starts_with("before ")).collect() }
        };
        replay_state(&ctx, memory, &state, &existing);
        replayed += 1;
    }
    assert!(replayed >= 30, "{replayed}");
}

/// #1538: with Windows' own sizes nothing is other than it was: the
/// default FrameMetrics is the constants, and OTW's SPI_GETNONCLIENTMETRICS
/// is the runner's.
#[test]
fn the_default_metrics_are_the_frames_constants() {
    let own = FrameMetrics::default();
    assert_eq!(
        (own.caption(), own.small_caption(), own.menu(), own.menu_row(), own.size_frame(), own.system_frame(), own.scroll_width(), own.scroll_arrow()),
        (CAPTION_HEIGHT, CAPTION_HEIGHT, MENU_HEIGHT, MENU_BUTTON, SIZE_FRAME, SYSTEM_FRAME, SCROLL_SIZE, SCROLL_SIZE)
    );
    assert_eq!((own.caption_button, own.small_button(), own.min_track()), (CAPTION_BUTTON, SMALL_CAPTION_BUTTON, min_track_metric(SYSTEM_FRAME)));
    let ctx = ApiContext::default();
    let ansi = nonclient_metrics(&ctx.shared.borrow().gui);
    let runner = states().into_iter().find(|s| s.tag == "default").unwrap().ncm();
    let at = |i: usize| i32::from_le_bytes([ansi[i], ansi[i + 1], ansi[i + 2], ansi[i + 3]]);
    assert_eq!([4, 8, 12, 16, 20, 84, 88, 152, 156, 340].map(at).to_vec(), runner[..10].to_vec());
    assert_eq!(FrameMetrics::from_nonclient(&ansi, 36, [SYSTEM_FONT_MEASURE; 3]), FrameMetrics { asked_caption_width: Some(36), ..own });
}

/// #1772: a DPI aware window's caption icon is SM_CXSMICON at its DPI
/// (16, 20, 24), and the system menu's hit test ends where the title
/// starts: 3 beside the icon, scaled.
#[test]
fn the_caption_icon_and_its_hit_test_follow_the_windows_dpi() {
    for (dpi, icon) in [(96, 16), (120, 20), (144, 24)] {
        let metrics = FrameMetrics::at_dpi(dpi);
        assert_eq!(metrics.caption_icon(), icon);
        assert_eq!(metrics.caption_icon_width(), crate::win32::dpi::scale(CAPTION_ICON_WIDTH, dpi));
        let window = crate::win32::GuestWindow { hwnd: 0x40, style: WS_OVERLAPPEDWINDOW, width: 600, height: 400, visible: true, metrics, ..Default::default() };
        let frame = window.metrics.frame_width(window.style, window.ex_style);
        let y = frame + window.metrics.caption_button.1 / 2;
        let end = frame + window.metrics.caption_icon_width();
        assert_eq!(nc_hit_test(&window, end - 1, y), HTSYSMENU, "{dpi}");
        assert_eq!(nc_hit_test(&window, end, y), HTCAPTION, "{dpi}");
    }
}
