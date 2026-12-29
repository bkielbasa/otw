//! OTW's console host: the window that shows a console (as Windows'
//! `conhost.exe`). It runs as a program of its own, `CONHOST.EXE`, which
//! OTW carries out itself: a window whose text grid is the console's
//! active screen buffer, drawn in a monospace font, with the scrollback
//! (the wheel, the scroll bar, Shift+PgUp), selection with the mouse,
//! copy (Enter, Ctrl+C or the right button with a selection) and paste
//! (Ctrl+V, the right button), and resizing (the console's window and
//! buffer follow). The keys typed go to the console's input; Ctrl+C to
//! its processes. When the last process of the console ends, the window
//! closes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::input::{self, Key, Record};
use super::screen::{Cell, COMMON_LVB_REVERSE_VIDEO, COMMON_LVB_UNDERSCORE, PALETTE};
use crate::kernel::pe::ImportName;
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// Where OTW's console host lives on drive C:.
pub const PROGRAM: &[u8] = b"C:\\WINDOWS\\SYSTEM\\CONHOST.EXE";
const CLASS: &[u8] = b"OTW_ConsoleWindow";
pub const PROC: &str = "OTW_ConsoleProc";

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_TIMER: u32 = 0x0113;
const WM_VSCROLL: u32 = 0x0115;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MOUSEWHEEL: u32 = 0x020A;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const CW_USEDEFAULT: u32 = 0x8000_0000;

/// Start the host for `console`: a process of its own, as if started from
/// the desktop.
pub fn start(ctx: &ApiContext, console: u32) {
    // Without a launcher there is no host, and the console's text stays
    // with OTW's own output (`wants_host` would hide it).
    let Some(launcher) = ctx.shared.borrow().launcher.0.clone() else { return };
    super::with(|s| {
        if let Some(c) = s.consoles.get_mut(&console) {
            c.wants_host = true;
        }
    });
    let line = format!("CONHOST.EXE {console}");
    let options = crate::win32::LaunchOptions { detached: true, standalone: true, ..Default::default() };
    if let Err(error) = launcher.start(ctx, PROGRAM, line.as_bytes(), b"C:\\WINDOWS", options) {
        eprintln!("[console] the console host did not start: {error}");
        super::with(|s| {
            if let Some(c) = s.consoles.get_mut(&console) {
                c.wants_host = false;
            }
        });
    }
}

// ── The font ──

/// The console's font: a monospace TrueType face when the system has one,
/// else OTW's own bitmap font.
struct Font {
    cell: (i32, i32),
    face: Option<(Arc<crate::win32::fonts::FaceData>, f32, i32)>,
    glyphs: Mutex<HashMap<u32, Arc<Glyph>>>,
}

/// A character's picture: its coverage, `width` pixels a row, placed
/// from the left edge of the character's first cell.
#[derive(Debug, Default)]
struct Glyph {
    left: i32,
    top: i32,
    width: i32,
    coverage: Vec<u8>,
}

const FACES: &[&str] = &["Cascadia Mono", "Consolas", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Lucida Console", "Courier New"];
/// The font's size: pixels to the em.
const EM: f32 = 15.0;

fn font() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let db = crate::win32::fonts::db();
        let found = FACES.iter().find_map(|name| {
            let family = db.family_index(name)?;
            let face = db.best_match(family, 400, 5, 0)?;
            Some((face, db.face_data(face)))
        });
        match found {
            Some((index, data)) if data.units_per_em > 0 => {
                let info = &db.faces[index];
                let scale = EM / data.units_per_em as f32;
                let (ascent, descent) = if info.ascent > 0 {
                    (info.ascent as f32, info.descent as f32)
                } else {
                    (data.units_per_em as f32 * 0.8, data.units_per_em as f32 * 0.2)
                };
                let advance = data.glyph_metrics(data.glyph_index(b'M' as u32))[1] as f32;
                let width = ((advance * scale).round() as i32).max(1);
                let height = (((ascent + descent) * scale).ceil() as i32).max(1);
                let baseline = (ascent * scale).round() as i32;
                Font { cell: (width, height), face: Some((data, scale, baseline)), glyphs: Mutex::new(HashMap::new()) }
            }
            _ => {
                let face = crate::win32::gfx::pick_face(13, false);
                Font { cell: (face.max_width().max(6), face.height.max(8)), face: None, glyphs: Mutex::new(HashMap::new()) }
            }
        }
    })
}

/// The size of a character cell in pixels.
pub fn cell_size() -> (i32, i32) {
    font().cell
}

/// The face a character the console's own face lacks is drawn from:
/// the first of the faces a Latin face links to that has it
/// (`fontlink`: DejaVu Sans, then the Chinese and Japanese, the Korean
/// and the emoji face), as GDI fills such characters in.
fn linked_face(code: u32) -> Option<Arc<crate::win32::fonts::FaceData>> {
    let db = crate::win32::fonts::db();
    crate::win32::fontlink::LATIN.iter().find_map(|family| {
        let face = db.best_match(db.family_index(family)?, 400, 5, 0)?;
        let data = db.face_data(face);
        (data.units_per_em > 0 && crate::win32::fontlink::covers(family, &data, code)).then_some(data)
    })
}

/// The picture of the character `c`, which takes `cells` cells (two for
/// a double-width one, #837). From the console's face; a character it
/// lacks comes from a linked face, at the same size, in the middle of
/// its cells.
fn glyph(c: u32, cells: i32) -> Arc<Glyph> {
    let font = font();
    // (One picture for each number of cells: a double-width character
    // kept in one cell is not the one in the middle of two.)
    let key = c | if cells > 1 { 1 << 31 } else { 0 };
    if let Some(g) = font.glyphs.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
        return g.clone();
    }
    let glyph = Arc::new(match &font.face {
        Some((data, scale, baseline)) => {
            let index = data.glyph_index(c);
            let linked = if index == 0 { linked_face(c) } else { None };
            match linked {
                Some(other) => {
                    let scale = EM / other.units_per_em as f32;
                    let index = other.glyph_index(c);
                    let advance = other.glyph_metrics(index)[1] as f32 * scale;
                    let start = (((cells * font.cell.0) as f32 - advance) / 2.0).round().max(0.0);
                    let rendered = crate::win32::fonts::render(&other, &[(index, start, *baseline as f32)], [scale, 0.0, 0.0, scale]);
                    Glyph { left: rendered.left, top: rendered.top, width: rendered.right - rendered.left, coverage: rendered.coverage }
                }
                None => {
                    let rendered = crate::win32::fonts::render(data, &[(index, 0.0, *baseline as f32)], [*scale, 0.0, 0.0, *scale]);
                    Glyph { left: rendered.left, top: rendered.top, width: rendered.right - rendered.left, coverage: rendered.coverage }
                }
            }
        }
        None => {
            let face = crate::win32::gfx::pick_face(13, false);
            let byte = if c < 0x100 { c as u8 } else { b'?' };
            let advance = face.advance(byte);
            let (w, h) = (advance.max(1), face.height);
            let mut coverage = vec![0u8; (w * h) as usize];
            for y in 0..h {
                for x in 0..w {
                    if face.pixel(byte, x, y) {
                        coverage[(y * w + x) as usize] = 255;
                    }
                }
            }
            Glyph { left: (cells * font.cell.0 - w) / 2, top: 0, width: w, coverage }
        }
    });
    font.glyphs.lock().unwrap_or_else(|p| p.into_inner()).insert(key, glyph.clone());
    glyph
}

/// The pixels of `glyph` that lie in one cell of `cell` pixels, with
/// their coverage, from the cell's corner: the character's first cell,
/// or (`second`) the second cell of a double-width character, which
/// shows the part of the picture one cell further right.
fn cell_pixels(glyph: &Glyph, cell: (i32, i32), second: bool) -> Vec<(i32, i32, u8)> {
    let shift = if second { cell.0 } else { 0 };
    let mut out = Vec::new();
    if glyph.width <= 0 {
        return out;
    }
    for (i, &coverage) in glyph.coverage.iter().enumerate() {
        let (gx, gy) = (glyph.left + i as i32 % glyph.width - shift, glyph.top + i as i32 / glyph.width);
        if coverage != 0 && gx >= 0 && gy >= 0 && gx < cell.0 && gy < cell.1 {
            out.push((gx, gy, coverage));
        }
    }
    out
}

fn rgb(index: u16) -> Rgb {
    let (r, g, b) = PALETTE[(index & 15) as usize];
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

fn blend(fg: Rgb, bg: Rgb, coverage: u8) -> Rgb {
    let c = coverage as u32;
    let mix = |shift: u32| {
        let (f, b) = ((fg >> shift) & 0xFF, (bg >> shift) & 0xFF);
        ((f * c + b * (255 - c)) / 255) << shift
    };
    mix(16) | mix(8) | mix(0)
}

/// A cell's colours: foreground and background (reverse video swaps
/// them, and so does being selected).
pub fn colors(attr: u16, selected: bool) -> (Rgb, Rgb) {
    let (mut fg, mut bg) = (rgb(attr & 0x0F), rgb((attr >> 4) & 0x0F));
    if (attr & COMMON_LVB_REVERSE_VIDEO != 0) != selected {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

// ── What the window shows ──

/// The host window's own state.
#[derive(Debug, Default)]
struct View {
    console: u32,
    /// The first buffer row shown when scrolled back (`None`: the
    /// console's window, following the output).
    top: Option<i32>,
    /// Selection, from where the button went down to where it is (buffer
    /// cells).
    selection: Option<((i32, i32), (i32, i32))>,
    selecting: bool,
    /// What was painted: the cells, their size in cells, the first row,
    /// the cursor, and the title.
    painted: Vec<(Cell, bool)>,
    painted_size: (i32, i32),
    painted_origin: (i32, i32),
    painted_cursor: Option<(i32, i32, u32)>,
    painted_generation: u64,
    title: Vec<u16>,
    /// The key that went down last, for the character that follows it.
    last_key: (u16, u16, u32),
    swallow_char: bool,
    closing: bool,
}

fn views() -> std::sync::MutexGuard<'static, HashMap<(u32, u32), View>> {
    static VIEWS: OnceLock<Mutex<HashMap<(u32, u32), View>>> = OnceLock::new();
    VIEWS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|p| p.into_inner())
}

fn with_view<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut View) -> R) -> Option<R> {
    let pid = ctx.shared.borrow().pid;
    views().get_mut(&(pid, hwnd)).map(f)
}

/// What a frame needs of the console.
struct Snapshot {
    cells: Vec<Cell>,
    columns: i32,
    lines: i32,
    origin: (i32, i32),
    cursor: Option<(i32, i32, u32)>,
    generation: u64,
    title: Vec<u16>,
    /// The rows in use (for the scroll bar), and the console's own first
    /// row.
    used: i32,
    window_top: i32,
}

fn snapshot(console: u32, top: Option<i32>) -> Option<Snapshot> {
    super::with(|s| {
        let c = s.consoles.get(&console)?;
        let screen = c.screen();
        let (left, window_top, columns, lines) = screen.window;
        let (_, height) = screen.size();
        let first = top.unwrap_or(window_top).clamp(0, (height - lines).max(0));
        let mut cells = Vec::with_capacity((columns * lines) as usize);
        for y in first..first + lines {
            let row = screen.row(y);
            for x in left..left + columns {
                cells.push(row.get(x as usize).copied().unwrap_or(Cell::blank(7)));
            }
        }
        let (cx, cy) = screen.cursor;
        let cursor = (screen.cursor_visible && cy >= first && cy < first + lines && cx >= left && cx < left + columns)
            .then_some((cx - left, cy - first, screen.cursor_size));
        Some(Snapshot {
            cells,
            columns,
            lines,
            origin: (left, first),
            cursor,
            generation: screen.generation,
            title: c.title.clone(),
            used: (window_top + lines).max(cy + 1),
            window_top,
        })
    })
}

fn selected(selection: Option<((i32, i32), (i32, i32))>, x: i32, y: i32) -> bool {
    let Some((a, b)) = selection else { return false };
    let (start, end) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
    (y, x) >= (start.1, start.0) && (y, x) <= (end.1, end.0)
}

/// The text of a selection: rows joined with `\r\n`, without the blanks
/// at their ends.
pub fn selection_text(rows: &[Vec<Cell>], first_row: i32, selection: ((i32, i32), (i32, i32))) -> Vec<u16> {
    let (a, b) = selection;
    let (start, end) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
    let mut out: Vec<u16> = Vec::new();
    for y in start.1..=end.1 {
        let Some(row) = rows.get((y - first_row) as usize) else { continue };
        let from = if y == start.1 { start.0.max(0) as usize } else { 0 };
        let to = if y == end.1 { (end.0 as usize + 1).min(row.len()) } else { row.len() };
        let mut line: Vec<u16> = super::screen::cells_shown(row.get(from..to.max(from)).unwrap_or(&[]));
        while line.last() == Some(&(b' ' as u16)) {
            line.pop();
        }
        out.extend(line);
        if y != end.1 {
            out.extend_from_slice(&[0x0D, 0x0A]);
        }
    }
    out
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, full: bool) {
    let Some((console, top, selection)) = with_view(ctx, hwnd, |v| (v.console, v.top, v.selection)) else { return };
    let Some(snap) = snapshot(console, top) else { return };
    let (cw, ch) = cell_size();
    let size = (snap.columns, snap.lines);
    let grid: Vec<(Cell, bool)> = snap
        .cells
        .iter()
        .enumerate()
        .map(|(i, &cell)| {
            let (x, y) = (i as i32 % snap.columns, i as i32 / snap.columns);
            (cell, selected(selection, x + snap.origin.0, y + snap.origin.1))
        })
        .collect();
    let previous = with_view(ctx, hwnd, |v| {
        let same = !full && v.painted_size == size && v.painted_origin == snap.origin && v.painted.len() == grid.len();
        let painted = if same { std::mem::take(&mut v.painted) } else { Vec::new() };
        (same, painted, v.painted_cursor)
    });
    let Some((same, painted, painted_cursor)) = previous else { return };
    let client = ctx.shared.borrow().gui.window(hwnd).map(crate::win32::user::client_size).unwrap_or((0, 0));
    {
        let mut shared = ctx.shared.borrow_mut();
        crate::win32::user::with_painter(&mut shared, hwnd, true, |p| {
            if !same {
                // Around the grid.
                p.fill(Rect::new(snap.columns * cw, 0, client.0.max(snap.columns * cw), client.1.max(0)), rgb(0));
                p.fill(Rect::new(0, snap.lines * ch, client.0.max(0), client.1.max(snap.lines * ch)), rgb(0));
            }
            for (i, &(cell, sel)) in grid.iter().enumerate() {
                let (x, y) = (i as i32 % snap.columns, i as i32 / snap.columns);
                let cursor_here = snap.cursor.is_some_and(|(cx, cy, _)| (cx, cy) == (x, y));
                let cursor_was = painted_cursor.is_some_and(|(cx, cy, _)| (cx, cy) == (x, y));
                if same && painted.get(i) == Some(&(cell, sel)) && !cursor_here && !cursor_was {
                    continue;
                }
                draw_cell(p, x * cw, y * ch, cell, sel, if cursor_here { snap.cursor.map(|c| c.2) } else { None });
            }
        });
    }
    let title_changed = with_view(ctx, hwnd, |v| {
        v.painted = grid;
        v.painted_size = size;
        v.painted_origin = snap.origin;
        v.painted_cursor = snap.cursor;
        v.painted_generation = snap.generation;
        let changed = v.title != snap.title;
        v.title = snap.title.clone();
        changed
    })
    .unwrap_or(false);
    if title_changed {
        let title = crate::win32::unicode::wide_to_ansi(&snap.title);
        let text = guest_bytes(ctx, memory, &title);
        call(ctx, memory, "USER32.dll", "SetWindowTextA", &[hwnd, text]);
        crate::win32::user::free_scratch(ctx, text);
    }
}

fn draw_cell(p: &mut crate::win32::user::Painter<'_>, x: i32, y: i32, cell: Cell, selected: bool, cursor: Option<u32>) {
    let (cw, ch) = cell_size();
    let (fg, bg) = colors(cell.attr, selected);
    p.fill(Rect::new(x, y, x + cw, y + ch), bg);
    // A double-width character is drawn across its two cells: each of
    // them shows its half of the picture (#837).
    if cell.ch > b' ' as u16 && cell.ch != 0xA0 {
        let wide = cell.attr & super::screen::LVB_HALVES != 0;
        let g = glyph(cell.code(), if wide { 2 } else { 1 });
        for (gx, gy, coverage) in cell_pixels(&g, (cw, ch), cell.trailing()) {
            p.pixel(x + gx, y + gy, blend(fg, bg, coverage));
        }
    }
    if cell.attr & COMMON_LVB_UNDERSCORE != 0 {
        p.fill(Rect::new(x, y + ch - 1, x + cw, y + ch), fg);
    }
    if let Some(size) = cursor {
        let height = ((ch * size.clamp(1, 100) as i32) / 100).max(2);
        p.fill(Rect::new(x, y + ch - height, x + cw, y + ch), fg);
    }
}

// ── The host program ──

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, function: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(function.into()), args, 0).map(|o| o.value).unwrap_or(0)
}

/// The console window's message loop, one message: false when it ends.
/// W functions: a typed character comes as UTF-16, not in the code page
/// (GetMessageA's, #691), so ż reaches the console as itself.
fn pump_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, msg: u32) -> bool {
    let got = call(ctx, memory, "USER32.dll", "GetMessageW", &[msg, 0, 0, 0]);
    if got == 0 || got == u32::MAX {
        return false;
    }
    call(ctx, memory, "USER32.dll", "TranslateMessage", &[msg]);
    call(ctx, memory, "USER32.dll", "DispatchMessageW", &[msg]);
    true
}

fn guest_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let va = crate::win32::user::scratch(ctx, bytes.len() as u32 + 1);
    let _ = memory.write_bytes(va, bytes);
    let _ = memory.write_bytes(va + bytes.len() as u32, &[0]);
    va
}

/// The console window's class.
fn register_class(ctx: &ApiContext) {
    let wndproc = ctx.builtin_proc(PROC);
    crate::win32::user::ensure_builtin_classes(ctx);
    let mut shared = ctx.shared.borrow_mut();
    let atom = 0xC000 + shared.gui.classes.len() as u32;
    shared.gui.classes.push(crate::win32::GuestClass {
        name: String::from_utf8_lossy(CLASS).into_owned(),
        wndproc,
        style: 0x0008 | 0x0003,
        atom,
        ..Default::default()
    });
}

/// `CONHOST.EXE <console>`: show the console in a window until its last
/// process ends.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let line = crate::win32::command_line_text(ctx, memory);
    let Some(console) = line.split_whitespace().last().and_then(|id| id.parse::<u32>().ok()) else { return 1 };
    let me = ctx.shared.borrow().pid;
    let known = super::with(|s| match s.consoles.get_mut(&console) {
        Some(c) => {
            c.host = Some(me);
            Some(c.title.clone())
        }
        None => None,
    });
    let Some(title) = known else { return 1 };
    register_class(ctx);
    // As big as the console's window, if the screen has room.
    let (cw, ch) = cell_size();
    let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
    let (columns, lines) = super::with(|s| s.consoles.get(&console).map(|c| (c.screen().window.2, c.screen().window.3))).unwrap_or((80, 25));
    let rect = crate::win32::user::scratch(ctx, 16);
    let fit = |columns: i32, lines: i32, memory: &mut dyn GuestMemory| {
        for (i, v) in [0, 0, columns * cw + 17, lines * ch].iter().enumerate() {
            let _ = memory.write_u32(rect + 4 * i as u32, *v as u32);
        }
        call(ctx, memory, "USER32.dll", "AdjustWindowRectEx", &[rect, WS_OVERLAPPEDWINDOW | WS_VSCROLL, 0, 0]);
        let r: Vec<i32> = (0..4).map(|i| memory.read_u32(rect + 4 * i).unwrap_or(0) as i32).collect();
        (r[2] - r[0], r[3] - r[1])
    };
    let (mut columns, mut lines) = (columns, lines);
    let (mut width, mut height) = fit(columns, lines, memory);
    if screen_w > 0 && width > screen_w - 40 {
        columns = ((columns * (screen_w - 40)) / width.max(1)).max(20);
    }
    if screen_h > 0 && height > screen_h - 80 {
        lines = ((lines * (screen_h - 80)) / height.max(1)).max(5);
    }
    if (columns, lines) != super::with(|s| s.consoles.get(&console).map(|c| (c.screen().window.2, c.screen().window.3))).unwrap_or_default() {
        super::with(|s| {
            if let Some(c) = s.consoles.get_mut(&console) {
                for screen in c.screens.values_mut() {
                    screen.fit_window(columns, lines);
                }
            }
        });
        (width, height) = fit(columns, lines, memory);
    }
    let class = guest_bytes(ctx, memory, CLASS);
    let caption = guest_bytes(ctx, memory, &crate::win32::unicode::wide_to_ansi(&title));
    let hwnd = call(
        ctx,
        memory,
        "USER32.dll",
        "CreateWindowExA",
        &[0, class, caption, WS_OVERLAPPEDWINDOW | WS_VSCROLL, CW_USEDEFAULT, CW_USEDEFAULT, width as u32, height as u32, 0, 0, 0, 0],
    );
    if hwnd == 0 {
        return 1;
    }
    // (OTW's own dark window: its scroll bar stays dark beside the black screen, #2252.)
    ctx.shared.borrow_mut().uxtheme.window_names.insert(hwnd, (Some(crate::win32::user::bar_colours::DARK_BARS.into()), None));
    views().insert((me, hwnd), View { console, title: title.clone(), ..View::default() });
    super::with(|s| {
        if let Some(c) = s.consoles.get_mut(&console) {
            c.window = hwnd;
        }
    });
    call(ctx, memory, "USER32.dll", "ShowWindow", &[hwnd, 1]);
    call(ctx, memory, "USER32.dll", "SetForegroundWindow", &[hwnd]);
    crate::win32::foreground::console_shown(me, &super::with(|s| s.processes_of(console)));
    call(ctx, memory, "USER32.dll", "SetTimer", &[hwnd, 1, 25, 0]);
    let msg = crate::win32::user::scratch(ctx, 48);
    while pump_one(ctx, memory, msg) {}
    views().remove(&(me, hwnd));
    super::with(|s| {
        let empty = s.processes_of(console).is_empty();
        if let Some(c) = s.consoles.get_mut(&console) {
            c.host = None;
            c.window = 0;
            if !c.ever_attached || empty {
                c.closed = true;
            }
        }
    });
    0
}

/// The key states the window's thread sees.
fn key_state(ctx: &ApiContext) -> u32 {
    let shared = ctx.shared.borrow();
    let down = |vk: usize| shared.gui.keys.get(vk).is_some_and(|k| k & 0x80 != 0);
    let mut state = 0;
    if down(0x10) {
        state |= input::SHIFT_PRESSED;
    }
    if down(0x11) {
        state |= input::LEFT_CTRL_PRESSED;
    }
    if down(0x12) {
        state |= input::LEFT_ALT_PRESSED;
    }
    state
}

/// Whether a key types a character (which WM_CHAR brings).
fn types_character(vk: u16) -> bool {
    matches!(vk, 0x08 | 0x09 | 0x0D | 0x1B | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

/// `key` typed as many times as its message (`lparam`) counts: a key held
/// while the window was busy comes as one message (`user::repeats`).
fn type_repeated(ctx: &ApiContext, hwnd: u32, key: Key, lparam: u32) {
    for _ in 0..(lparam & 0xFFFF).max(1) {
        type_key(ctx, hwnd, key);
    }
}

fn type_key(ctx: &ApiContext, hwnd: u32, key: Key) {
    let Some(console) = with_view(ctx, hwnd, |v| {
        v.top = None;
        v.selection = None;
        v.console
    }) else {
        return;
    };
    let event = super::with(|s| s.consoles.get_mut(&console).and_then(|c| c.type_key(key)));
    if let Some(event) = event {
        super::raise(console, event);
    }
    super::input_came(console);
}

fn copy_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let Some((console, selection)) = with_view(ctx, hwnd, |v| (v.console, v.selection.take())) else { return false };
    let Some(selection) = selection else { return false };
    let first = selection.0 .1.min(selection.1 .1);
    let last = selection.0 .1.max(selection.1 .1);
    let rows: Vec<Vec<Cell>> = super::with(|s| {
        let c = s.consoles.get(&console)?;
        Some((first..=last).map(|y| c.screen().row(y).to_vec()).collect())
    })
    .unwrap_or_default();
    let text = selection_text(&rows, first, selection);
    crate::win32::clipboard::set_unicode_text(ctx, memory, hwnd, &text);
    true
}

fn paste(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(mut units) = crate::win32::clipboard::get_unicode_text(ctx, memory) else { return };
    while units.last() == Some(&0) {
        units.pop();
    }
    // `\r\n` types one Enter.
    let units: Vec<u16> = units.iter().copied().filter(|&u| u != 0x0A).collect();
    let Some(console) = with_view(ctx, hwnd, |v| {
        v.top = None;
        v.console
    }) else {
        return;
    };
    super::with(|s| {
        if let Some(c) = s.consoles.get_mut(&console) {
            c.type_text(&units);
        }
    });
    super::input_came(console);
}

/// The buffer cell under a point of the client area.
fn cell_at(ctx: &ApiContext, hwnd: u32, lparam: u32) -> Option<(i32, i32)> {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    let (cw, ch) = cell_size();
    let (console, top) = with_view(ctx, hwnd, |v| (v.console, v.top))?;
    let snap = snapshot(console, top)?;
    let cx = (x / cw).clamp(0, snap.columns - 1) + snap.origin.0;
    let cy = (y / ch).clamp(0, snap.lines - 1) + snap.origin.1;
    Some((cx, cy))
}

/// Scroll the view by `rows` (up when negative).
fn scroll(ctx: &ApiContext, hwnd: u32, rows: i32) {
    let Some((console, top)) = with_view(ctx, hwnd, |v| (v.console, v.top)) else { return };
    let Some(snap) = snapshot(console, top) else { return };
    let current = top.unwrap_or(snap.window_top);
    let next = (current + rows).clamp(0, snap.window_top);
    with_view(ctx, hwnd, |v| v.top = (next < snap.window_top).then_some(next));
}

fn update_scroll_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((console, top)) = with_view(ctx, hwnd, |v| (v.console, v.top)) else { return };
    let Some(snap) = snapshot(console, top) else { return };
    let info = crate::win32::user::scratch(ctx, 28);
    let pos = top.unwrap_or(snap.window_top);
    for (i, v) in [28u32, 0x7, 0, (snap.used - 1).max(0) as u32, snap.lines as u32, pos as u32, 0].iter().enumerate() {
        let _ = memory.write_u32(info + 4 * i as u32, *v);
    }
    call(ctx, memory, "USER32.dll", "SetScrollInfo", &[hwnd, 1, info, 1]);
    crate::win32::user::free_scratch(ctx, info);
}

/// The console window's procedure.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let def = |memory: &mut dyn GuestMemory| crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    match msg {
        WM_CREATE => 0,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let ps = crate::win32::user::scratch(ctx, 80);
            let hdc = crate::win32::user::begin_paint(ctx, memory, hwnd, ps);
            paint(ctx, memory, hwnd, true);
            crate::win32::user::end_paint(ctx, hwnd, hdc);
            crate::win32::user::free_scratch(ctx, ps);
            0
        }
        WM_TIMER => {
            let Some((console, generation, closing)) = with_view(ctx, hwnd, |v| (v.console, v.painted_generation, v.closing)) else { return 0 };
            let alive = super::has_processes(console);
            let closed = super::with(|s| s.consoles.get(&console).is_none_or(|c| c.closed));
            if (!alive || closed) && !closing {
                with_view(ctx, hwnd, |v| v.closing = true);
                call(ctx, memory, "USER32.dll", "DestroyWindow", &[hwnd]);
                return 0;
            }
            let now = super::with(|s| s.consoles.get(&console).map(|c| c.screen().generation)).unwrap_or(0);
            if now != generation {
                paint(ctx, memory, hwnd, false);
                update_scroll_bar(ctx, memory, hwnd);
            }
            0
        }
        WM_SIZE => {
            let (cw, ch) = cell_size();
            let (w, h) = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            if w > 0 && h > 0 {
                let (columns, lines) = ((w / cw).max(1), (h / ch).max(1));
                if let Some(console) = with_view(ctx, hwnd, |v| v.console) {
                    super::with(|s| {
                        if let Some(c) = s.consoles.get_mut(&console) {
                            let window = c.screen().window;
                            if (window.2, window.3) != (columns, lines) {
                                c.screen_mut().fit_window(columns, lines);
                                if c.input_mode & input::ENABLE_WINDOW_INPUT != 0 {
                                    let (bw, bh) = c.screen().size();
                                    c.input.push_back(Record::Size(bw as i16, bh as i16));
                                }
                            }
                        }
                    });
                    super::input_came(console);
                }
                paint(ctx, memory, hwnd, true);
                update_scroll_bar(ctx, memory, hwnd);
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u16;
            let scan = ((lparam >> 16) & 0xFF) as u16;
            let extended = if lparam & (1 << 24) != 0 { input::ENHANCED_KEY } else { 0 };
            let state = key_state(ctx) | extended;
            let ctrl = state & input::LEFT_CTRL_PRESSED != 0;
            let shift = state & input::SHIFT_PRESSED != 0;
            let alt = state & input::LEFT_ALT_PRESSED != 0;
            // A swallow left by a key with no character to follow (Alt+0xE8,
            // the mask key the desktop sends when a shortcut takes the
            // keyboard, #507) must not eat this key's character.
            let has_selection = with_view(ctx, hwnd, |v| {
                v.swallow_char = false;
                v.selection.is_some()
            })
            .unwrap_or(false);
            // The window's own keys.
            match vk {
                0x43 if ctrl && (shift || has_selection) => {
                    copy_selection(ctx, memory, hwnd);
                    paint(ctx, memory, hwnd, false);
                    with_view(ctx, hwnd, |v| v.swallow_char = true);
                    return 0;
                }
                0x56 if ctrl => {
                    paste(ctx, memory, hwnd);
                    with_view(ctx, hwnd, |v| v.swallow_char = true);
                    return 0;
                }
                0x0D if has_selection => {
                    copy_selection(ctx, memory, hwnd);
                    paint(ctx, memory, hwnd, false);
                    with_view(ctx, hwnd, |v| v.swallow_char = true);
                    return 0;
                }
                0x21 | 0x22 if shift => {
                    let lines = snapshot(with_view(ctx, hwnd, |v| v.console).unwrap_or(0), None).map_or(10, |s| s.lines);
                    scroll(ctx, hwnd, if vk == 0x21 { -lines } else { lines });
                    paint(ctx, memory, hwnd, true);
                    update_scroll_bar(ctx, memory, hwnd);
                    return 0;
                }
                0x1B if has_selection => {
                    with_view(ctx, hwnd, |v| {
                        v.selection = None;
                        v.swallow_char = true;
                    });
                    paint(ctx, memory, hwnd, false);
                    return 0;
                }
                _ => {}
            }
            if msg == WM_SYSKEYDOWN && vk == 0x73 {
                // Alt+F4 closes the window.
                return def(memory);
            }
            with_view(ctx, hwnd, |v| v.last_key = (vk, scan, state));
            if types_character(vk) && !ctrl && !alt {
                // The character comes with WM_CHAR.
                return 0;
            }
            let ch = match vk {
                0x41..=0x5A if ctrl => vk - 0x40,
                0x08 | 0x09 | 0x0D | 0x1B | 0x20 if ctrl => vk,
                _ => 0,
            };
            if ch != 0 || ctrl || alt {
                with_view(ctx, hwnd, |v| v.swallow_char = true);
            }
            type_repeated(ctx, hwnd, Key { down: true, repeat: 1, vk, scan, ch, state }, lparam);
            0
        }
        WM_CHAR => {
            let swallow = with_view(ctx, hwnd, |v| std::mem::replace(&mut v.swallow_char, false)).unwrap_or(false);
            if swallow {
                return 0;
            }
            let (vk, scan, state) = with_view(ctx, hwnd, |v| v.last_key).unwrap_or_default();
            let ch = crate::win32::unicode::char_unit_in(wparam, crate::win32::unicode::input_code_page(ctx));
            let vk = if vk == 0 { Key::char(ch).vk } else { vk };
            type_repeated(ctx, hwnd, Key { down: true, repeat: 1, vk, scan, ch, state }, lparam);
            0
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = wparam as u16;
            let scan = ((lparam >> 16) & 0xFF) as u16;
            let console = with_view(ctx, hwnd, |v| v.console);
            if let Some(console) = console {
                let state = key_state(ctx);
                super::with(|s| {
                    if let Some(c) = s.consoles.get_mut(&console) {
                        if !(state & input::LEFT_CTRL_PRESSED != 0 && vk == b'C' as u16) {
                            c.input.push_back(Record::Key(Key { down: false, repeat: 1, vk, scan, ch: 0, state }));
                        }
                    }
                });
                super::input_came(console);
            }
            if msg == WM_SYSKEYUP {
                return def(memory);
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(cell) = cell_at(ctx, hwnd, lparam) {
                with_view(ctx, hwnd, |v| {
                    v.selection = Some((cell, cell));
                    v.selecting = true;
                });
                call(ctx, memory, "USER32.dll", "SetCapture", &[hwnd]);
                paint(ctx, memory, hwnd, false);
            }
            0
        }
        WM_MOUSEMOVE => {
            if with_view(ctx, hwnd, |v| v.selecting).unwrap_or(false) {
                if let Some(cell) = cell_at(ctx, hwnd, lparam) {
                    with_view(ctx, hwnd, |v| {
                        if let Some((start, _)) = v.selection {
                            v.selection = Some((start, cell));
                        }
                    });
                    paint(ctx, memory, hwnd, false);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let single = with_view(ctx, hwnd, |v| {
                v.selecting = false;
                v.selection.is_some_and(|(a, b)| a == b)
            })
            .unwrap_or(false);
            if single {
                with_view(ctx, hwnd, |v| v.selection = None);
                paint(ctx, memory, hwnd, false);
            }
            call(ctx, memory, "USER32.dll", "ReleaseCapture", &[]);
            0
        }
        WM_LBUTTONDBLCLK => {
            // The word under the pointer.
            if let Some((x, y)) = cell_at(ctx, hwnd, lparam) {
                let console = with_view(ctx, hwnd, |v| v.console).unwrap_or(0);
                let row = super::with(|s| s.consoles.get(&console).map(|c| c.screen().row(y).to_vec())).unwrap_or_default();
                let word = |c: Option<&Cell>| c.is_some_and(|c| c.ch != b' ' as u16);
                let (mut start, mut end) = (x, x);
                while start > 0 && word(row.get(start as usize - 1)) {
                    start -= 1;
                }
                while word(row.get(end as usize + 1)) {
                    end += 1;
                }
                with_view(ctx, hwnd, |v| v.selection = Some(((start, y), (end, y))));
                paint(ctx, memory, hwnd, false);
            }
            0
        }
        WM_RBUTTONDOWN => {
            if !copy_selection(ctx, memory, hwnd) {
                paste(ctx, memory, hwnd);
            }
            paint(ctx, memory, hwnd, false);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam >> 16) as i16 as i32;
            let page = with_view(ctx, hwnd, |v| (v.console, v.top)).and_then(|(c, t)| snapshot(c, t)).map_or(25, |s| s.lines);
            scroll(ctx, hwnd, -crate::win32::user::wheel_lines(ctx, hwnd, delta, page));
            paint(ctx, memory, hwnd, true);
            update_scroll_bar(ctx, memory, hwnd);
            0
        }
        WM_VSCROLL => {
            let Some((console, top)) = with_view(ctx, hwnd, |v| (v.console, v.top)) else { return 0 };
            let Some(snap) = snapshot(console, top) else { return 0 };
            let current = top.unwrap_or(snap.window_top);
            let target = match wparam & 0xFFFF {
                0 => current - 1,
                1 => current + 1,
                2 => current - snap.lines,
                3 => current + snap.lines,
                4 | 5 => (wparam >> 16) as i32,
                6 => 0,
                7 => snap.window_top,
                _ => current,
            };
            scroll(ctx, hwnd, target - current);
            paint(ctx, memory, hwnd, true);
            update_scroll_bar(ctx, memory, hwnd);
            0
        }
        WM_CLOSE => {
            // The console's processes are told, then ended (as Windows
            // ends them when its console window closes).
            let Some(console) = with_view(ctx, hwnd, |v| v.console) else { return def(memory) };
            super::raise(console, super::CTRL_CLOSE_EVENT);
            let pids = super::with(|s| {
                if let Some(c) = s.consoles.get_mut(&console) {
                    c.closed = true;
                }
                s.processes_of(console)
            });
            for pid in pids {
                crate::win32::kobj::with(|k| {
                    if let Some(process) = k.processes.get_mut(&pid) {
                        process.terminated = true;
                    }
                    k.end(pid, super::STATUS_CONTROL_C_EXIT);
                });
            }
            crate::win32::kobj::notify();
            call(ctx, memory, "USER32.dll", "DestroyWindow", &[hwnd]);
            0
        }
        WM_DESTROY => {
            call(ctx, memory, "USER32.dll", "PostQuitMessage", &[0]);
            0
        }
        _ => def(memory),
    }
}

/// `CONHOST.EXE`'s program.
pub fn program(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> ApiOutcome {
    let code = run(ctx, memory);
    ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn row(text: &str) -> Vec<Cell> {
        let mut cells: Vec<Cell> = text.encode_utf16().map(|ch| Cell::new(ch, 7)).collect();
        cells.resize(10, Cell::blank(7));
        cells
    }

    #[test]
    fn a_selection_copies_as_lines() {
        let rows = vec![row("hello"), row("big world"), row("end")];
        let text = selection_text(&rows, 5, ((2, 5), (2, 7)));
        assert_eq!(String::from_utf16_lossy(&text), "llo\r\nbig world\r\nend");
        // Backwards, from the end to the start.
        let text = selection_text(&rows, 5, ((3, 6), (0, 6)));
        assert_eq!(String::from_utf16_lossy(&text), "big");
    }

    #[test]
    fn selection_covers_the_cells_between() {
        let sel = Some(((5, 1), (2, 3)));
        assert!(selected(sel, 5, 1));
        assert!(selected(sel, 0, 2));
        assert!(selected(sel, 2, 3));
        assert!(!selected(sel, 3, 3));
        assert!(!selected(sel, 4, 1));
    }

    #[test]
    fn colours_and_reverse_video() {
        let (fg, bg) = colors(0x1E, false);
        assert_eq!(fg, rgb(0xE));
        assert_eq!(bg, rgb(0x1));
        assert_eq!(colors(0x1E | COMMON_LVB_REVERSE_VIDEO, false), (bg, fg));
        assert_eq!(colors(0x1E, true), (bg, fg));
        assert_eq!(blend(0xFFFFFF, 0, 255), 0xFFFFFF);
        assert_eq!(blend(0xFFFFFF, 0, 0), 0);
    }

    /// A console with `text` on its screen, and a window showing a
    /// selection over the first `len` cells of its first row (#48).
    fn copied(text: &str) -> (ApiContext, crate::win32::nt6::testing::Sparse) {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = crate::win32::console::with(|s| {
            let id = s.create("test");
            s.attach(pid, id);
            let units: Vec<u16> = text.encode_utf16().collect();
            s.consoles.get_mut(&id).unwrap().screen_mut().write(&units);
            id
        });
        let hwnd = 0x5000;
        views().insert((pid, hwnd), View { console, selection: Some(((0, 0), (text.chars().count() as i32 - 1, 0))), ..View::default() });
        copy_selection(&ctx, &mut memory, hwnd);
        (ctx, memory)
    }

    /// The input records of `console`, emptied.
    fn typed(console: u32) -> Vec<(bool, u16, u16)> {
        crate::win32::console::with(|s| {
            let c = s.consoles.get_mut(&console).unwrap();
            c.input
                .drain(..)
                .filter_map(|r| match r {
                    super::super::input::Record::Key(k) => Some((k.down, k.vk, k.ch)),
                    _ => None,
                })
                .collect()
        })
    }

    #[test]
    fn a_key_without_a_character_under_alt_does_not_eat_the_next_character() {
        // Alt+Space opened the launcher over the console: the desktop gave
        // the window 0xE8 down and up and Alt up; Esc closed the launcher.
        // The next letter typed must reach the console (it was lost: "cho"
        // for "echo").
        let (ctx, mut memory, hwnd, console) = window();
        ctx.shared.borrow_mut().gui.keys.resize(256, 0);
        ctx.shared.borrow_mut().gui.keys[0x12] = 0x80;
        window_proc(&ctx, &mut memory, hwnd, WM_SYSKEYDOWN, 0xE8, 0);
        window_proc(&ctx, &mut memory, hwnd, WM_SYSKEYUP, 0xE8, 0);
        ctx.shared.borrow_mut().gui.keys[0x12] = 0;
        window_proc(&ctx, &mut memory, hwnd, WM_KEYUP, 0x12, 0);
        typed(console);
        window_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x45, 0x12 << 16);
        window_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(b'e'), 0x12 << 16);
        let keys = typed(console);
        assert!(keys.contains(&(true, 0x45, u16::from(b'e'))), "{keys:?}");
        // Ctrl+V still swallows its own character.
        ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
        window_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x56, 0);
        window_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x16, 0);
        ctx.shared.borrow_mut().gui.keys[0x11] = 0;
        assert!(!typed(console).iter().any(|&(_, _, ch)| ch == 0x16));
    }

    /// #2287: a key held while the window was busy comes as one message
    /// with a count: the console gets it as often, a letter and an arrow.
    #[test]
    fn a_key_with_a_repeat_count_is_typed_as_often() {
        let (ctx, mut memory, hwnd, console) = window();
        ctx.shared.borrow_mut().gui.keys.resize(256, 0);
        typed(console);
        window_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x45, 0x12_0003);
        window_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(b'e'), 0x12_0003);
        assert_eq!(typed(console), [(true, 0x45, u16::from(b'e')); 3]);
        window_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x25, 0x14B_0002);
        assert_eq!(typed(console), [(true, 0x25, 0); 2]);
    }

    /// #691: the console window's loop is a W one: a typed letter the
    /// code page lacks reaches the console as itself, not as GetMessageA's
    /// '?'; an ANSI program's posted byte as its UTF-16 character.
    #[test]
    fn the_console_window_gets_typed_characters_as_utf16() {
        let (ctx, mut memory, hwnd, console) = window();
        ctx.shared.borrow_mut().gui.keys.resize(256, 0);
        typed(console);
        let msg = crate::win32::user::scratch(&ctx, 48);
        for wparam in [0x017C, 0x92] {
            ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd, message: WM_CHAR, wparam, lparam: 1 });
            assert!(pump_one(&ctx, &mut memory, msg));
        }
        let chars: Vec<u16> = typed(console).into_iter().filter(|k| k.0).map(|k| k.2).collect();
        assert_eq!(chars, [0x017C, 0x2019]);
    }

    #[test]
    fn a_console_copy_keeps_the_text_as_unicode() {
        let (ctx, mut memory) = copied("Zażółć");
        let copied = crate::win32::clipboard::get_unicode_text(&ctx, &mut memory).expect("copied");
        assert_eq!(String::from_utf16_lossy(&copied), "Zażółć");
    }

    /// A console window of a new console, painted nowhere yet.
    fn window() -> (ApiContext, crate::win32::nt6::testing::Sparse, u32, u32) {
        // The window procedure's address, as the image gives it.
        const PROC_VA: u32 = 0x6F00_0100;
        let ctx = ApiContext {
            procs: std::rc::Rc::new([(PROC_VA, PROC.to_string())].into_iter().collect()),
            builtin: std::rc::Rc::new([(PROC.to_string(), PROC_VA)].into_iter().collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = crate::win32::console::with(|s| s.create("paint"));
        register_class(&ctx);
        let class = guest_bytes(&ctx, &mut memory, CLASS);
        let caption = guest_bytes(&ctx, &mut memory, b"paint");
        let hwnd = call(&ctx, &mut memory, "USER32.dll", "CreateWindowExA", &[0, class, caption, WS_OVERLAPPEDWINDOW | WS_VSCROLL, CW_USEDEFAULT, CW_USEDEFAULT, 640, 480, 0, 0, 0, 0]);
        call(&ctx, &mut memory, "USER32.dll", "ShowWindow", &[hwnd, 1]);
        views().insert((pid, hwnd), View { console, ..View::default() });
        (ctx, memory, hwnd, console)
    }

    /// The colour of the window's client pixel (x, y).
    fn pixel(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, x: i32, y: i32) -> Rgb {
        let hdc = call(ctx, memory, "USER32.dll", "GetDC", &[hwnd]);
        crate::win32::gfx::colorref_to_rgb(call(ctx, memory, "GDI32.dll", "GetPixel", &[hdc, x as u32, y as u32]))
    }

    fn screen_of(console: u32, f: impl FnOnce(&mut super::super::screen::Screen)) {
        crate::win32::console::with(|s| f(s.consoles.get_mut(&console).unwrap().screen_mut()));
    }

    #[test]
    fn the_grid_paints_each_cell_in_its_place() {
        let (ctx, mut memory, hwnd, console) = window();
        screen_of(console, |screen| {
            screen.write_attrs_at(4, 1, &[0x1E]);
        });
        paint(&ctx, &mut memory, hwnd, true);
        let (cw, ch) = cell_size();
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 4 * cw, ch), colors(0x1E, false).1, "the blue cell");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 3 * cw, ch), colors(7, false).1, "a blank cell beside it");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 4 * cw, 0), colors(7, false).1, "the cell above");
    }

    /// #837: a picture wider than a cell is cut where the cells meet: the
    /// character's first cell shows its left part, the second cell of a
    /// double-width character the part one cell further right.
    #[test]
    fn a_double_width_characters_picture_is_split_between_its_cells() {
        // 6 x 2 pixels from one pixel left of the cell's edge, each
        // pixel's coverage its column (1-6) plus ten times its row.
        let glyph = Glyph { left: 1, top: 3, width: 6, coverage: (0..12).map(|i| (i % 6 + 1 + 10 * (i / 6)) as u8).collect() };
        let cell = (4, 8);
        assert_eq!(cell_pixels(&glyph, cell, false), [(1, 3, 1), (2, 3, 2), (3, 3, 3), (1, 4, 11), (2, 4, 12), (3, 4, 13)]);
        assert_eq!(cell_pixels(&glyph, cell, true), [(0, 3, 4), (1, 3, 5), (2, 3, 6), (0, 4, 14), (1, 4, 15), (2, 4, 16)]);
        // A one-cell character's picture ends at its cell.
        let narrow = Glyph { left: 0, top: 0, width: 2, coverage: vec![9, 9] };
        assert_eq!(cell_pixels(&narrow, cell, false), [(0, 0, 9), (1, 0, 9)]);
        assert!(cell_pixels(&narrow, cell, true).is_empty());
        assert!(cell_pixels(&Glyph::default(), cell, false).is_empty());
    }

    /// #837: a double-width character is drawn in both its cells (中 from
    /// the linked face that has it, the console's own face having none),
    /// a character outside the Basic Multilingual Plane too; the cell of
    /// a one-cell character beside them stays its own.
    #[test]
    fn a_double_width_character_paints_across_both_cells() {
        let (ctx, mut memory, hwnd, console) = window();
        screen_of(console, |screen| {
            screen.write_chars_at(0, 1, &[0x4E2D]);
            screen.write_chars_at(4, 1, &[0xD840, 0xDC00]);
        });
        paint(&ctx, &mut memory, hwnd, true);
        let (cw, ch) = cell_size();
        let background = colors(7, false).1;
        let mut inked = |column: i32| {
            let mut count = 0;
            for y in ch..2 * ch {
                for x in column * cw..(column + 1) * cw {
                    count += usize::from(pixel(&ctx, &mut memory, hwnd, x, y) != background);
                }
            }
            count
        };
        // (With no font at all there is nothing to tell apart.)
        if font().face.is_none() || linked_face(0x4E2D).is_none() {
            return;
        }
        let (first, second) = (inked(0), inked(1));
        assert!(first > 0 && second > 0, "both cells of U+4E2D: {first}, {second}");
        assert_eq!(inked(2), 0, "the blank cell after it");
        if linked_face(0x20000).is_some() {
            let (first, second) = (inked(4), inked(5));
            assert!(first > 0 && second > 0, "both cells of U+20000: {first}, {second}");
        }
        assert_eq!(inked(6), 0);
    }

    /// #837: a character outside the Basic Multilingual Plane is copied
    /// as its surrogate pair, once for its two cells.
    #[test]
    fn a_selection_copies_a_character_outside_the_plane() {
        let mut screen = super::super::screen::Screen::new(10, 2, 10, 2);
        screen.write_chars_at(0, 0, &[0x41, 0xD83D, 0xDE00, 0x42]);
        let rows = vec![screen.row(0).to_vec()];
        assert_eq!(selection_text(&rows, 0, ((0, 0), (3, 0))), [0x41, 0xD83D, 0xDE00, 0x42]);
        assert_eq!(screen.line_text(0), "A\u{1F600}B");
    }

    #[test]
    fn a_selection_paints_its_cells_reversed() {
        let (ctx, mut memory, hwnd, _) = window();
        let pid = ctx.shared.borrow().pid;
        views().get_mut(&(pid, hwnd)).unwrap().selection = Some(((2, 2), (3, 2)));
        paint(&ctx, &mut memory, hwnd, true);
        let (cw, ch) = cell_size();
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 2 * cw, 2 * ch), colors(7, true).1, "selected");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 3 * cw, 2 * ch), colors(7, true).1, "selected to its end");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 4 * cw, 2 * ch), colors(7, false).1, "past the selection");
    }

    #[test]
    fn the_cursor_paints_a_bar_and_its_old_cell_is_repainted() {
        let (ctx, mut memory, hwnd, console) = window();
        screen_of(console, |screen| {
            screen.cursor = (5, 3);
        });
        paint(&ctx, &mut memory, hwnd, true);
        let (cw, ch) = cell_size();
        let (fg, bg) = colors(7, false);
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 5 * cw, 3 * ch + ch - 1), fg, "the bar at the bottom of the cell");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 5 * cw, 3 * ch), bg, "not at its top");
        // The cursor moves: the cell it left is painted as a blank again,
        // on a repaint that only paints what changed.
        screen_of(console, |screen| {
            screen.cursor = (6, 3);
        });
        paint(&ctx, &mut memory, hwnd, false);
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 5 * cw, 3 * ch + ch - 1), bg, "the old cell is blank");
        assert_eq!(pixel(&ctx, &mut memory, hwnd, 6 * cw, 3 * ch + ch - 1), fg, "the new one has the bar");
    }

    /// A console with 40 numbered rows and its window on rows 20 to 44.
    fn scrolled() -> u32 {
        crate::win32::console::with(|s| {
            let id = s.create("scroll");
            let screen = s.consoles.get_mut(&id).unwrap().screen_mut();
            for n in 0..40 {
                let text: Vec<u16> = format!("row {n}\r\n").encode_utf16().collect();
                screen.write(&text);
            }
            screen.set_window(0, 20, 79, 44);
            id
        })
    }

    fn first_row(snap: &Snapshot) -> String {
        snap.cells[..snap.columns as usize].iter().map(|c| char::from_u32(u32::from(c.ch)).unwrap_or(' ')).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn the_window_shows_its_rows_and_scrolls_back_to_the_rows_above() {
        let console = scrolled();
        let live = snapshot(console, None).unwrap();
        assert_eq!(live.window_top, 20);
        assert_eq!(first_row(&live), "row 20", "the window's first row");
        let back = snapshot(console, Some(0)).unwrap();
        assert_eq!(first_row(&back), "row 0", "scrolled back to the top");
        assert_eq!(back.origin, (0, 0));
    }

    #[test]
    fn the_cursor_shows_only_while_it_is_in_the_rows_shown() {
        let console = scrolled();
        // (Not set_cursor: it brings the window to the cursor.)
        screen_of(console, |screen| {
            screen.cursor = (0, 5);
        });
        assert_eq!(snapshot(console, None).unwrap().cursor, None, "above the window");
        let back = snapshot(console, Some(0)).unwrap();
        let size = super::super::with(|s| s.consoles[&console].screen().cursor_size);
        assert_eq!(back.cursor, Some((0, 5, size)), "in the rows scrolled back to");
    }

    #[test]
    fn character_keys_wait_for_their_character() {
        assert!(types_character(0x41));
        assert!(types_character(0x0D));
        assert!(!types_character(0x25), "arrows type nothing");
        assert!(!types_character(0x70), "nor do function keys");
    }
}
