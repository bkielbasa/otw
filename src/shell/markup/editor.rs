//! The markup window: its parts, the view and its zoom, the pointer and the keys, what a screen reader hears, and the painting.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

// ── The window ───────────────────────────────────────────────────────────

// Sizes at 100 %.
const CAPTION: i32 = 34;
const BAR: i32 = 44;
const BUTTON_H: i32 = 32;
const PAD: i32 = 8;
const GAP: i32 = 4;
const SWATCH: i32 = 26;
const HANDLE: i32 = 4;
const GRAB: i32 = 8;
/// A drag shorter than this (both ways, on the screen) is a click.
const CLICK: i32 = 3;
/// What the keys move with Ctrl.
const BIG_STEP: i32 = 10;
const MARGIN: i32 = 24;
/// The smallest block a blur pixelates in.
const BLOCK: i32 = 16;

/// A part of the window the pointer and the keyboard use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Tool(Tool),
    Undo,
    Redo,
    Colour(u8),
    Thinner,
    /// The width, in words (not focused).
    Width,
    Thicker,
    /// Blur's: pixelate or black out.
    BlurStyle,
    ApplyCrop,
    /// The zoom: out, the level (in words, not focused), in, and fit.
    ZoomOut,
    ZoomLevel,
    ZoomIn,
    Fit,
    Copy,
    Save,
    SaveAs,
    Close,
    /// The question on closing with changes.
    Ask(Answer),
}

/// The answers to "Save the changes?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

/// What a step of the editor comes to, for the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Put the picture on the clipboard.
    Copy,
    /// Write it over its file ([`Editor::closing`]: then close).
    Save,
    /// Ask where to save it.
    SaveAs,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// The caption, grabbed at this offset from the window's corner.
    Window((i32, i32)),
    /// A pen or highlighter line.
    Stroke,
    /// A new shape (or crop) from `anchor`; `started` once it has moved
    /// further than a click.
    Draw { anchor: Point, down: (i32, i32), started: bool },
    /// A shape (or the crop) adjusted by a grip, from `from`.
    Adjust { grip: Grip, from: Point, start: Geometry },
    /// The eraser, taking out each mark it passes over.
    Erase,
}

/// The markup window.
#[derive(Clone, Debug)]
pub struct Editor {
    pub doc: Doc,
    /// The file it edits (a guest path) and its name.
    pub path: String,
    pub rect: Rect,
    pub prefs: Prefs,
    /// The tool before Crop (Crop goes back to it once applied).
    before_crop: Tool,
    /// The crop being chosen (in Crop), over the whole picture.
    pub crop: Option<Rect>,
    /// A pen or highlighter line being drawn.
    live: Option<Mark>,
    /// The last mark (an arrow, a rectangle, a blur) can be adjusted.
    pub selected: bool,
    /// The keyboard's pen: where it is, and whether it is down.
    pub pen: Option<Point>,
    pub pen_down: bool,
    /// A text is being typed (it is `live`).
    pub typing: bool,
    /// The mark the eraser's keys picked (its number).
    pub pick: Option<u32>,
    /// How large the picture shows, and how far it is scrolled (in the
    /// view's pixels) when larger than the window.
    pub zoom: Zoom,
    scroll: (i32, i32),
    drag: Drag,
    pub focus: Focus<Part>,
    /// The picture has the keyboard and shows it (after a key).
    canvas_ring: bool,
    hot: Option<Part>,
    /// "Save the changes?" is asked (closing with changes).
    pub asking: bool,
    /// Close once saved (Save in the question).
    pub closing: bool,
    /// What just happened, shown under the picture and said first.
    pub message: Option<String>,
    pointer: (i32, i32),
    mods: Mods,
    scale: Scale,
}

impl Editor {
    /// The window over `picture` (the file at `path`), on a screen of
    /// `screen` with a taskbar `taskbar` tall, with the user's `prefs`.
    pub fn new(picture: Surface, path: &str, prefs: Prefs, screen: (i32, i32), taskbar: i32, scale: Scale) -> Self {
        let mut editor = Self {
            doc: Doc::new(picture),
            path: path.into(),
            rect: window_rect(screen, taskbar, scale),
            prefs,
            before_crop: Tool::Pen,
            crop: None,
            live: None,
            selected: false,
            pen: None,
            pen_down: false,
            typing: false,
            pick: None,
            zoom: Zoom::Fit,
            scroll: (0, 0),
            drag: Drag::None,
            focus: Focus::default(),
            canvas_ring: false,
            hot: None,
            asking: false,
            closing: false,
            message: None,
            pointer: (0, 0),
            mods: Mods::default(),
            scale,
        };
        if editor.prefs.tool == Tool::Crop {
            editor.prefs.tool = Tool::Pen;
        }
        editor
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    pub fn tool(&self) -> Tool {
        self.prefs.tool
    }

    /// The file's name.
    pub fn name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }

    pub fn title(&self) -> String {
        format!("{}{} - Markup", if self.doc.dirty() { "*" } else { "" }, self.name())
    }

    /// The picture as it is to be copied or saved: what is being drawn
    /// goes in first, and a crop chosen is applied.
    pub fn finished(&mut self) -> &Surface {
        self.settle();
        self.doc.picture()
    }

    /// Saved where it was (or, after Save as, at `path`).
    pub fn saved(&mut self, path: Option<&str>) {
        if let Some(path) = path {
            self.path = path.into();
        }
        self.doc.mark_saved();
        self.message = Some("Saved.".into());
    }

    /// The modifiers now (Shift constrains a drag while it goes on).
    pub fn set_mods(&mut self, mods: Mods) -> bool {
        let changed = self.mods.shift != mods.shift;
        self.mods = mods;
        if changed && !matches!(self.drag, Drag::None | Drag::Window(_)) {
            let (x, y) = self.pointer;
            self.drag_to(x, y);
            return true;
        }
        false
    }

    // ── Where things are ─────────────────────────────────────────────────

    pub fn caption_rect(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.top, self.rect.right, self.rect.top + self.scale.px(CAPTION))
    }

    fn tools_row(&self) -> Rect {
        let top = self.caption_rect().bottom;
        Rect::new(self.rect.left, top, self.rect.right, top + self.scale.px(BAR))
    }

    fn options_row(&self) -> Rect {
        let top = self.tools_row().bottom;
        Rect::new(self.rect.left, top, self.rect.right, top + self.scale.px(BAR))
    }

    fn bottom_row(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.bottom - self.scale.px(BAR), self.rect.right, self.rect.bottom)
    }

    /// Where the picture is shown, round it a margin.
    pub fn canvas(&self) -> Rect {
        let pad = self.scale.px(PAD);
        Rect::new(self.rect.left + pad, self.options_row().bottom, self.rect.right - pad, self.bottom_row().top)
    }

    /// The room the picture has: the canvas less its margin.
    pub(super) fn room(&self) -> Rect {
        self.canvas().inflate(-self.scale.px(PAD), -self.scale.px(PAD))
    }

    fn size(&self) -> (i32, i32) {
        (self.doc.picture().width, self.doc.picture().height)
    }

    /// Where the picture is: fitted in the room, centred, never larger
    /// than its own pixels; or at the zoom asked, scrolled.
    pub fn view(&self) -> Rect {
        zoom::place(self.size(), self.room(), self.zoom, self.scroll)
    }

    /// How large the picture shows, in percent.
    pub fn zoom(&self) -> i32 {
        zoom::percent(self.doc.picture().width, self.view().width())
    }

    /// The picture's pixel under the screen's (x, y) (outside it too).
    pub fn to_picture(&self, x: i32, y: i32) -> Point {
        zoom::to_picture(self.view(), self.size(), x, y)
    }

    /// Where the picture's pixel `p` (its top left) is on the screen.
    pub fn to_screen(&self, p: Point) -> (i32, i32) {
        zoom::to_screen(self.view(), self.size(), p)
    }

    /// Zoom to `to` (Ctrl+plus, Ctrl+minus, Ctrl+0, Ctrl+wheel): about
    /// the screen's `at` when given, else about what is being drawn or
    /// the room's middle.
    pub fn set_zoom(&mut self, to: Zoom, at: Option<(i32, i32)>) -> Outcome {
        let before = self.view();
        let room = self.room();
        let at = at.unwrap_or((room.left + room.width() / 2, room.top + room.height() / 2));
        self.scroll = zoom::anchored(self.size(), room, before, to, at);
        self.zoom = to;
        self.follow();
        self.message = Some(format!("Zoom {} %.", self.zoom()));
        Outcome::Redraw
    }

    fn zoom_step(&mut self, up: bool, at: Option<(i32, i32)>) -> Outcome {
        let to = zoom::step(self.zoom(), up);
        self.set_zoom(Zoom::Percent(to), at)
    }

    /// The view scrolled by `lines` of the wheel (down when positive:
    /// toward the user), across with Shift.
    fn scroll_by(&mut self, lines: i32, across: bool) -> Outcome {
        let step = self.scale.px(48) * lines;
        let room = self.room();
        let v = self.view();
        let want = if across { (self.scroll.0 + step, self.scroll.1) } else { (self.scroll.0, self.scroll.1 + step) };
        let now = zoom::clamp_scroll((v.width(), v.height()), (room.width(), room.height()), want);
        if now == zoom::clamp_scroll((v.width(), v.height()), (room.width(), room.height()), self.scroll) {
            return Outcome::Nothing;
        }
        self.scroll = now;
        Outcome::Redraw
    }

    /// The wheel over the window: Ctrl zooms at the pointer, else the
    /// picture scrolls (Shift: across) when it is larger than the room.
    pub fn wheel(&mut self, x: i32, y: i32, lines: i32, mods: Mods) -> Outcome {
        if self.asking || lines == 0 {
            return Outcome::Nothing;
        }
        if mods.ctrl {
            // Away from the user: larger.
            let at = self.room().contains(x, y).then_some((x, y));
            return self.zoom_step(lines > 0, at);
        }
        self.scroll_by(-lines, mods.shift)
    }

    /// What the keyboard draws or adjusts is kept in sight.
    fn follow(&mut self) {
        let target = if let Some(p) = self.pen.filter(|_| matches!(self.prefs.tool, Tool::Pen | Tool::Highlighter | Tool::Text)) {
            Some(Rect::new(p.0, p.1, p.0 + 1, p.1 + 1))
        } else if let Some(id) = self.pick.filter(|_| self.prefs.tool == Tool::Eraser) {
            self.doc.shown().into_iter().find(|(i, _)| *i == id).map(|(_, r)| r)
        } else {
            match self.adjustable() {
                Some(Geometry::Box(r)) => Some(r),
                Some(Geometry::Line(a, b)) => Some(Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1, a.1.max(b.1) + 1)),
                None => None,
            }
        };
        let room = self.room();
        let v = self.view();
        self.scroll = zoom::clamp_scroll((v.width(), v.height()), (room.width(), room.height()), self.scroll);
        if let Some(r) = target {
            let (l, t) = self.to_screen((r.left, r.top));
            let (rr, b) = self.to_screen((r.right, r.bottom));
            self.scroll = zoom::reveal(v, room, self.scroll, Rect::new(l, t, rr.max(l + 1), b.max(t + 1)));
        }
    }

    fn bounds(&self) -> Rect {
        self.doc.picture().bounds()
    }

    fn clamp(&self, p: Point) -> Point {
        let b = self.bounds();
        (p.0.clamp(b.left, (b.right - 1).max(b.left)), p.1.clamp(b.top, (b.bottom - 1).max(b.top)))
    }

    /// A screen distance in the picture's pixels (at least one).
    fn picture_px(&self, screen: i32) -> i32 {
        let v = self.view();
        ((screen as i64 * self.doc.picture().width as i64 + v.width() as i64 - 1) / v.width().max(1) as i64).max(1) as i32
    }

    /// The width of the current tool, in the picture's pixels.
    fn width_px(&self, style: Style) -> i32 {
        self.scale.px(style.width).max(1)
    }

    fn style(&self) -> Option<Style> {
        self.prefs.tool.style_index().map(|i| self.prefs.styles[i])
    }

    pub(super) fn block(&self, rect: Rect) -> i32 {
        self.scale.px(BLOCK).max(rect.width().min(rect.height()) / 4).max(1)
    }

    /// The adjustable shape now: the crop, or the last mark when selected.
    pub fn adjustable(&self) -> Option<Geometry> {
        if let Some(crop) = self.crop {
            return Some(Geometry::Box(crop));
        }
        self.selected.then(|| self.doc.last().and_then(Mark::geometry)).flatten()
    }

    fn set_adjustable(&mut self, g: Geometry) {
        if self.crop.is_some() {
            if let Geometry::Box(r) = g {
                self.crop = Some(r);
            }
            return;
        }
        if let Some(mark) = self.doc.last().filter(|_| self.selected).cloned() {
            let mut mark = mark.with_geometry(g);
            if let Mark::Blur { rect, block, .. } = &mut mark {
                *block = self.scale.px(BLOCK).max(rect.width().min(rect.height()) / 4).max(1);
            }
            self.doc.amend(mark);
        }
    }

    /// A new shape of the tool's, `g`.
    fn shape(&self, g: Geometry) -> Option<Mark> {
        let style = self.style();
        match (self.prefs.tool, g) {
            (Tool::Arrow, Geometry::Line(from, to)) => Some(Mark::Arrow { from, to, colour: style?.rgb(), width: self.width_px(style?) }),
            (Tool::Rectangle, Geometry::Box(rect)) => Some(Mark::Rectangle { rect, colour: style?.rgb(), width: self.width_px(style?) }),
            (Tool::Oval, Geometry::Box(rect)) => Some(Mark::Oval { rect, colour: style?.rgb(), width: self.width_px(style?) }),
            (Tool::Blur, Geometry::Box(rect)) => Some(Mark::Blur { rect, solid: self.prefs.solid, block: self.block(rect) }),
            _ => None,
        }
    }

    /// The labels' tier: 0 with the keys, 1 without, 2 the tools by
    /// letter (a narrow window, or a large scale).
    pub(super) fn tier(&self) -> u8 {
        let s = self.scale;
        let room = self.rect.width() - 2 * s.px(PAD);
        for tier in 0..3u8 {
            let tools: i32 = Tool::ALL.iter().map(|t| button_width(t.name(), &t.letter().to_string(), tier, s)).sum();
            let rest = button_width("Undo", "Ctrl+Z", tier.min(1), s) + button_width("Redo", "Ctrl+Y", tier.min(1), s);
            if tools + rest + s.px(GAP) * 8 + s.px(16) <= room {
                return tier;
            }
        }
        2
    }

    /// The parts, in reading order.
    pub fn items(&self) -> Vec<Item<Part>> {
        let s = self.scale;
        let mut items = Vec::new();
        if self.asking {
            let ask = self.ask_rect();
            let labels = [(Answer::Save, "Save", "S"), (Answer::Discard, "Don't save", "N"), (Answer::Cancel, "Cancel", "Esc")];
            let widths: Vec<i32> = labels.iter().map(|(_, l, k)| button_width(l, k, 0, s)).collect();
            let total: i32 = widths.iter().sum::<i32>() + s.px(GAP) * 2;
            let mut x = ask.left + (ask.width() - total) / 2;
            let top = ask.bottom - s.px(PAD + BUTTON_H + PAD);
            for ((answer, label, key), w) in labels.into_iter().zip(widths) {
                items.push(Item::new(Part::Ask(answer), Rect::sized(x, top, w, s.px(BUTTON_H)), Role::Button, label, format!("shortcut {key}")));
                x += w + s.px(GAP);
            }
            return items;
        }
        let tier = self.tier();
        let pad = s.px(PAD);
        let gap = s.px(GAP);
        let h = s.px(BUTTON_H);
        // The tools; Undo and Redo at the right.
        let row = self.tools_row();
        let top = row.top + (row.height() - h) / 2;
        let mut x = self.rect.left + pad;
        for tool in Tool::ALL {
            let w = button_width(tool.name(), &tool.letter().to_string(), tier, s);
            let on = self.prefs.tool == tool;
            items.push(Item::new(Part::Tool(tool), Rect::sized(x, top, w, h), Role::Toggle, tool.name(), format!("{}, shortcut {}", if on { "On" } else { "Off" }, tool.letter())));
            x += w + gap;
        }
        let redo_w = button_width("Redo", "Ctrl+Y", tier.min(1), s);
        let undo_w = button_width("Undo", "Ctrl+Z", tier.min(1), s);
        let right = self.rect.right - pad;
        items.push(Item::new(Part::Undo, Rect::sized(right - redo_w - gap - undo_w, top, undo_w, h), Role::Button, "Undo", "shortcut Ctrl+Z").disabled(!self.doc.can_undo() && !self.has_live()));
        items.push(Item::new(Part::Redo, Rect::sized(right - redo_w, top, redo_w, h), Role::Button, "Redo", "shortcut Ctrl+Y").disabled(!self.doc.can_redo()));
        // The tool's options.
        let row = self.options_row();
        let top = row.top + (row.height() - h) / 2;
        let mut x = self.rect.left + pad;
        match self.prefs.tool {
            Tool::Crop => {
                let w = button_width("Apply crop", "Enter", tier.min(1), s);
                items.push(Item::new(Part::ApplyCrop, Rect::sized(x, top, w, h), Role::Button, "Apply crop", "shortcut Enter"));
            }
            Tool::Blur => {
                let label = if self.prefs.solid { "Black box" } else { "Pixelate" };
                let w = button_width("Black box", "B", tier.min(1), s).max(button_width("Pixelate", "B", tier.min(1), s));
                items.push(Item::new(Part::BlurStyle, Rect::sized(x, top, w, h), Role::Button, "Blur style", format!("{label}, shortcut B")));
            }
            // (It takes out whole marks: nothing to choose.)
            Tool::Eraser => {}
            tool => {
                let style = self.style().expect("a styled tool");
                let widths = tool.widths();
                let (less, more) = if tool == Tool::Text { ("Smaller", "Larger") } else { ("Thinner", "Thicker") };
                let side = s.px(SWATCH);
                let sy = row.top + (row.height() - side) / 2;
                for (i, (_, name)) in COLOURS.iter().enumerate() {
                    let on = style.colour == i;
                    items.push(Item::new(Part::Colour(i as u8), Rect::sized(x, sy, side, side), Role::Toggle, *name, format!("{}, shortcut {}", if on { "On" } else { "Off" }, i + 1)));
                    x += side + s.px(6);
                }
                x += s.px(12);
                let words = format!("{} pixels", style.width);
                items.push(Item::new(Part::Thinner, Rect::sized(x, top, h, h), Role::Button, less, format!("{words}, shortcut [")).disabled(style.width <= widths[0]));
                x += h + gap;
                let w = panel::width("32 px", false, TEXT, s) + s.px(8);
                items.push(Item::new(Part::Width, Rect::sized(x, top, w, h), Role::Text, format!("{} px", style.width), ""));
                x += w + gap;
                items.push(Item::new(Part::Thicker, Rect::sized(x, top, h, h), Role::Button, more, format!("{words}, shortcut ]")).disabled(style.width >= widths[widths.len() - 1]));
            }
        }
        // The zoom, at the right of the options.
        let fit_w = button_width("Fit", "Ctrl+0", tier.min(1), s);
        let level_w = panel::width("1600 %", false, TEXT, s) + s.px(8);
        let mut x = self.rect.right - pad - fit_w - gap - h - gap - level_w - gap - h;
        let level = format!("{} %", self.zoom());
        let percent = self.zoom();
        items.push(Item::new(Part::ZoomOut, Rect::sized(x, top, h, h), Role::Button, "Zoom out", format!("{level}, shortcut Ctrl+minus")).disabled(percent <= zoom::STEPS[0]));
        x += h + gap;
        items.push(Item::new(Part::ZoomLevel, Rect::sized(x, top, level_w, h), Role::Text, level.clone(), ""));
        x += level_w + gap;
        items.push(Item::new(Part::ZoomIn, Rect::sized(x, top, h, h), Role::Button, "Zoom in", format!("{level}, shortcut Ctrl+plus")).disabled(percent >= zoom::STEPS[zoom::STEPS.len() - 1]));
        x += h + gap;
        items.push(Item::new(Part::Fit, Rect::sized(x, top, fit_w, h), Role::Toggle, "Fit", format!("{}, shortcut Ctrl+0", if self.zoom == Zoom::Fit { "On" } else { "Off" })));
        // Copy and save, at the bottom right; the window's ×.
        let row = self.bottom_row();
        let top = row.top + (row.height() - h) / 2;
        let actions = [(Part::Copy, "Copy", "Ctrl+C"), (Part::Save, "Save", "Ctrl+S"), (Part::SaveAs, "Save as...", "Ctrl+Shift+S")];
        let widths: Vec<i32> = actions.iter().map(|(_, l, k)| button_width(l, k, tier.min(1), s)).collect();
        let mut x = self.rect.right - pad - widths.iter().sum::<i32>() - gap * 2;
        for ((part, label, key), w) in actions.into_iter().zip(widths) {
            items.push(Item::new(part, Rect::sized(x, top, w, h), Role::Button, label, format!("shortcut {key}")));
            x += w + gap;
        }
        let cap = self.caption_rect();
        let close = s.px(CAPTION - 8);
        items.push(Item::new(Part::Close, Rect::sized(cap.right - s.px(4) - close, cap.top + (cap.height() - close) / 2, close, close), Role::Button, "Close", "shortcut Escape"));
        items
    }

    /// The question's box, over the picture.
    fn ask_rect(&self) -> Rect {
        let s = self.scale;
        let c = self.canvas();
        let w = s.px(420).min(c.width());
        let h = s.px(PAD * 3 + 20 + BUTTON_H + PAD * 2);
        Rect::sized(c.left + (c.width() - w) / 2, c.top + (c.height() - h) / 2, w, h)
    }

    fn ask_text(&self) -> String {
        format!("Save the changes to {}?", self.name())
    }

    fn has_live(&self) -> bool {
        self.live.is_some() || self.crop.is_some_and(|c| c != self.bounds())
    }

    /// A text being typed, at `at`, in the text tool's colour and size.
    fn start_text(&mut self, at: Point) {
        let style = self.prefs.styles[Tool::Text.style_index().expect("styled")];
        self.selected = false;
        self.pen = Some(at);
        self.live = Some(Mark::Text { at, text: String::new(), colour: style.rgb(), size: self.width_px(style) });
        self.typing = true;
    }

    /// The text typed goes in (and stays adjustable); an empty one is
    /// dropped.
    fn finish_text(&mut self) {
        self.typing = false;
        match self.live.take() {
            Some(Mark::Text { text, .. }) if text.is_empty() => {}
            Some(mark) => {
                self.doc.push(mark);
                self.selected = true;
            }
            None => {}
        }
    }

    /// Take out the mark at the picture's `p` (the eraser): whether one was.
    fn erase_at(&mut self, p: Point) -> bool {
        let Some(id) = self.doc.mark_at(p, self.picture_px(self.scale.px(4))) else { return false };
        self.erase(id);
        true
    }

    fn erase(&mut self, id: u32) {
        let name = self.doc.mark(id).map_or("mark", Mark::name);
        self.doc.push(Mark::Erase { id });
        self.selected = false;
        self.message = Some(format!("Erased: {name}."));
        // The pick moves to the mark before it (or the first left).
        let shown = self.doc.shown();
        self.pick = shown.iter().rev().find(|(i, _)| *i < id).or(shown.first()).map(|(i, _)| *i);
    }

    // ── Doing things ─────────────────────────────────────────────────────

    /// What is being drawn goes in, a crop chosen is applied.
    fn settle(&mut self) {
        if self.typing {
            self.finish_text();
        }
        if let Some(mark) = self.live.take() {
            self.doc.push(mark);
        }
        self.pen_down = false;
        if self.crop.is_some() {
            self.apply_crop();
        }
    }

    pub fn set_tool(&mut self, tool: Tool) -> Outcome {
        if tool == self.prefs.tool {
            // Blur again: pixelate or black out.
            if tool == Tool::Blur {
                return self.toggle_blur();
            }
            return Outcome::Redraw;
        }
        self.settle();
        self.selected = false;
        self.pick = None;
        if tool == Tool::Crop {
            self.before_crop = self.prefs.tool;
            self.crop = Some(self.bounds());
        }
        self.prefs.tool = tool;
        self.message = None;
        Outcome::Redraw
    }

    fn toggle_blur(&mut self) -> Outcome {
        self.prefs.solid = !self.prefs.solid;
        if let Some(Mark::Blur { rect, block, .. }) = self.doc.last().filter(|_| self.selected).cloned() {
            self.doc.amend(Mark::Blur { rect, block, solid: self.prefs.solid });
        }
        Outcome::Redraw
    }

    fn apply_crop(&mut self) -> Outcome {
        let Some(rect) = self.crop.take() else { return Outcome::Nothing };
        let tool = core::mem::replace(&mut self.prefs.tool, self.before_crop);
        debug_assert_eq!(tool, Tool::Crop);
        if rect != self.bounds() && !rect.is_empty() {
            self.doc.push(Mark::Crop(rect));
            self.message = Some(format!("Cropped to {} by {} pixels.", rect.width(), rect.height()));
            self.pen = None;
        }
        Outcome::Redraw
    }

    /// A colour (1 to 6), for the tool and the shape just drawn.
    fn set_colour(&mut self, colour: usize) -> Outcome {
        let Some(index) = self.prefs.tool.style_index() else { return Outcome::Nothing };
        self.prefs.styles[index].colour = colour;
        self.restyle_selected();
        Outcome::Redraw
    }

    fn step_width(&mut self, by: i32) -> Outcome {
        let Some(index) = self.prefs.tool.style_index() else { return Outcome::Nothing };
        let widths = self.prefs.tool.widths();
        let at = widths.iter().position(|&w| w == self.prefs.styles[index].width).unwrap_or(2) as i32;
        let to = (at + by).clamp(0, widths.len() as i32 - 1) as usize;
        self.prefs.styles[index].width = widths[to];
        self.restyle_selected();
        Outcome::Redraw
    }

    /// The shape just drawn takes the tool's colour and width (macOS).
    fn restyle_selected(&mut self) {
        let Some(style) = self.style() else { return };
        let (colour, width) = (style.rgb(), self.width_px(style));
        let mark = match self.doc.last().filter(|_| self.selected).cloned() {
            Some(Mark::Arrow { from, to, .. }) => Mark::Arrow { from, to, colour, width },
            Some(Mark::Rectangle { rect, .. }) => Mark::Rectangle { rect, colour, width },
            Some(Mark::Oval { rect, .. }) => Mark::Oval { rect, colour, width },
            Some(Mark::Text { at, text, .. }) => Mark::Text { at, text, colour, size: width },
            _ => {
                // The text being typed takes them too.
                if let Some(Mark::Text { colour: c, size, .. }) = self.live.as_mut().filter(|_| self.typing) {
                    (*c, *size) = (colour, width);
                }
                return;
            }
        };
        self.doc.amend(mark);
    }

    pub fn undo(&mut self) -> Outcome {
        // What is being drawn goes first.
        if self.live.take().is_some() {
            self.pen_down = false;
            self.typing = false;
            return Outcome::Redraw;
        }
        if self.crop.is_some_and(|c| c != self.bounds()) {
            self.crop = Some(self.bounds());
            return Outcome::Redraw;
        }
        self.selected = false;
        self.message = Some(match self.doc.undo() {
            Some(name) => format!("Undone: {name}."),
            None => "Nothing to undo.".into(),
        });
        self.after_history();
        Outcome::Redraw
    }

    pub fn redo(&mut self) -> Outcome {
        self.live = None;
        self.pen_down = false;
        self.typing = false;
        self.selected = false;
        self.message = Some(match self.doc.redo() {
            Some(name) => format!("Redone: {name}."),
            None => "Nothing to redo.".into(),
        });
        self.after_history();
        Outcome::Redraw
    }

    /// The picture may have changed size: the crop and the pen stay on it.
    fn after_history(&mut self) {
        if self.pick.is_some_and(|id| !self.doc.shown().iter().any(|(i, _)| *i == id)) {
            self.pick = None;
        }
        if self.crop.is_some() {
            self.crop = Some(self.bounds());
        }
        if let Some(p) = self.pen {
            self.pen = Some(self.clamp(p));
        }
    }

    /// Esc, or the ×: close, asking first when there are changes.
    pub fn request_close(&mut self) -> Outcome {
        self.settle();
        if self.doc.dirty() {
            self.asking = true;
            self.focus = Focus { id: Some(Part::Ask(Answer::Save)), ring: true };
            return Outcome::Redraw;
        }
        Outcome::Close
    }

    fn answer(&mut self, answer: Answer) -> Outcome {
        self.asking = false;
        self.focus = Focus::default();
        match answer {
            Answer::Save => {
                self.closing = true;
                Outcome::Save
            }
            Answer::Discard => Outcome::Close,
            Answer::Cancel => Outcome::Redraw,
        }
    }

    fn activate(&mut self, part: Part) -> Outcome {
        match part {
            Part::Tool(tool) => self.set_tool(tool),
            Part::Undo => self.undo(),
            Part::Redo => self.redo(),
            Part::Colour(i) => self.set_colour(i as usize),
            Part::Thinner => self.step_width(-1),
            Part::Thicker => self.step_width(1),
            Part::Width => Outcome::Nothing,
            Part::BlurStyle => self.toggle_blur(),
            Part::ApplyCrop => self.apply_crop(),
            Part::ZoomOut => self.zoom_step(false, None),
            Part::ZoomIn => self.zoom_step(true, None),
            Part::Fit => self.set_zoom(Zoom::Fit, None),
            Part::ZoomLevel => Outcome::Nothing,
            Part::Copy => {
                self.settle();
                self.message = Some("Copied to the clipboard.".into());
                Outcome::Copy
            }
            Part::Save => {
                self.settle();
                Outcome::Save
            }
            Part::SaveAs => {
                self.settle();
                Outcome::SaveAs
            }
            Part::Close => self.request_close(),
            Part::Ask(answer) => self.answer(answer),
        }
    }

    // ── The pointer ──────────────────────────────────────────────────────

    /// The pointer's shape at (x, y).
    pub fn cursor(&self, x: i32, y: i32) -> Shape {
        match self.drag {
            Drag::Adjust { grip, .. } => return grip_shape(grip),
            Drag::Stroke | Drag::Draw { .. } | Drag::Erase => return Shape::Cross,
            _ => {}
        }
        if self.asking || !self.canvas().contains(x, y) || panel::hit(&self.items(), x, y).is_some() {
            return Shape::Arrow;
        }
        let p = self.to_picture(x, y);
        if let Some(grip) = self.grip_at(p) {
            return grip_shape(grip);
        }
        match self.prefs.tool {
            Tool::Text => Shape::IBeam,
            // Over a mark it would take out: the hand.
            Tool::Eraser if self.doc.mark_at(p, self.picture_px(self.scale.px(4))).is_some() => Shape::Hand,
            _ => Shape::Cross,
        }
    }

    /// The grip of what can be adjusted at the picture's `p` (a text
    /// only moves).
    fn grip_at(&self, p: Point) -> Option<Grip> {
        let grip = self.adjustable()?.grip_at(p, self.picture_px(self.scale.px(GRAB)))?;
        let text = self.crop.is_none() && matches!(self.doc.last(), Some(Mark::Text { .. }));
        Some(if text { Grip::Body } else { grip })
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) -> Outcome {
        self.pointer = (x, y);
        let hot = if self.asking || matches!(self.drag, Drag::None) { panel::hit(&self.items(), x, y) } else { None };
        let changed = core::mem::replace(&mut self.hot, hot) != hot;
        if matches!(self.drag, Drag::None) {
            return if changed { Outcome::Redraw } else { Outcome::Nothing };
        }
        self.drag_to(x, y);
        Outcome::Redraw
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let p = self.to_picture(x, y);
        let shift = self.mods.shift;
        match self.drag {
            Drag::None => {}
            Drag::Window((gx, gy)) => {
                let (w, h) = (self.rect.width(), self.rect.height());
                self.rect = Rect::sized(x - gx, (y - gy).max(0), w, h);
            }
            Drag::Stroke => {
                if let Some(Mark::Stroke { points, .. }) = &mut self.live {
                    if shift {
                        // Straight, from where it began.
                        points.truncate(1);
                        points.push(p);
                    } else if points.last() != Some(&p) {
                        points.push(p);
                    }
                }
            }
            Drag::Draw { anchor, down, started } => {
                if !started && (x - down.0).abs() < self.scale.px(CLICK) && (y - down.1).abs() < self.scale.px(CLICK) {
                    return;
                }
                let p = self.clamp(p);
                let g = match self.prefs.tool {
                    Tool::Arrow => Geometry::Line(anchor, if shift { self.clamp(constrain_line(anchor, p)) } else { p }),
                    _ => Geometry::Box(box_of(anchor, p, shift).intersect(&self.bounds())),
                };
                if self.prefs.tool == Tool::Crop {
                    self.crop = match g {
                        Geometry::Box(r) if !r.is_empty() => Some(r),
                        _ => self.crop,
                    };
                } else if !started {
                    if let Some(mark) = self.shape(g) {
                        self.doc.push(mark);
                        self.selected = true;
                    }
                } else {
                    self.set_adjustable(g);
                }
                self.drag = Drag::Draw { anchor, down, started: true };
            }
            Drag::Adjust { grip, from, start } => {
                let g = Geometry::dragged(start, grip, (p.0 - from.0, p.1 - from.1), shift, self.bounds());
                self.set_adjustable(g);
            }
            Drag::Erase => {
                self.erase_at(p);
            }
        }
    }

    /// The left button down at (x, y) (the right one does nothing).
    pub fn pointer_down(&mut self, x: i32, y: i32, left: bool) -> Outcome {
        self.pointer = (x, y);
        if !left {
            return Outcome::Nothing;
        }
        self.focus.ring = false;
        self.canvas_ring = false;
        if let Some(part) = panel::hit(&self.items(), x, y) {
            self.hot = Some(part);
            if self.items().iter().any(|i| i.id == part && !i.enabled) {
                return Outcome::Nothing;
            }
            self.focus.id = None;
            return self.activate(part);
        }
        if self.asking {
            return Outcome::Nothing;
        }
        if self.caption_rect().contains(x, y) {
            self.drag = Drag::Window((x - self.rect.left, y - self.rect.top));
            return Outcome::Nothing;
        }
        if !self.canvas().contains(x, y) {
            return Outcome::Nothing;
        }
        self.focus.id = None;
        self.message = None;
        let p = self.to_picture(x, y);
        let tool = self.prefs.tool;
        // A click away from a text being typed puts it in.
        if self.typing {
            self.finish_text();
        }
        // A grip of the shape just drawn (or of the crop).
        if let (Some(g), Some(grip)) = (self.adjustable(), self.grip_at(p)) {
            self.drag = Drag::Adjust { grip, from: p, start: g };
            return Outcome::Redraw;
        }
        match tool {
            Tool::Text => {
                self.start_text(self.clamp(p));
            }
            Tool::Eraser => {
                self.selected = false;
                if !self.erase_at(p) {
                    self.message = Some("Nothing there to erase: press on a line, a shape or a text.".into());
                }
                self.drag = Drag::Erase;
            }
            Tool::Pen | Tool::Highlighter => {
                self.selected = false;
                if let Some(mark) = self.live.take() {
                    self.doc.push(mark);
                }
                self.pen_down = false;
                let style = self.style().expect("styled");
                self.live = Some(Mark::Stroke { points: vec![p], colour: style.rgb(), width: self.width_px(style), highlight: tool == Tool::Highlighter });
                self.drag = Drag::Stroke;
            }
            _ => {
                self.selected = false;
                self.drag = Drag::Draw { anchor: self.clamp(p), down: (x, y), started: false };
            }
        }
        Outcome::Redraw
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> Outcome {
        self.drag_to(x, y);
        match core::mem::replace(&mut self.drag, Drag::None) {
            Drag::Stroke => {
                if let Some(mark) = self.live.take() {
                    self.doc.push(mark);
                }
                Outcome::Redraw
            }
            Drag::None | Drag::Window(_) => Outcome::Nothing,
            // A text dropped where it is keeps the keyboard's spot there.
            Drag::Adjust { .. } => {
                if let Some(Mark::Text { at, .. }) = self.doc.last().filter(|_| self.selected) {
                    self.pen = Some(*at);
                }
                Outcome::Redraw
            }
            _ => Outcome::Redraw,
        }
    }

    /// Whether a drag goes on (the pointer is the window's until it ends).
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    /// Whether it is the window itself that goes with the pointer.
    pub(in crate::shell) fn moving_window(&self) -> bool {
        matches!(self.drag, Drag::Window(_))
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        self.mods = mods;
        if self.asking {
            return self.ask_key(key, mods);
        }
        if self.typing {
            if let Some(outcome) = self.text_key(key, mods) {
                return outcome;
            }
        }
        let letter = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        if mods.ctrl && !mods.alt {
            match letter {
                Some('=' | '+') => return self.zoom_step(true, None),
                Some('-' | '_') => return self.zoom_step(false, None),
                Some('0') => return self.set_zoom(Zoom::Fit, None),
                Some('z') if mods.shift => return self.redo(),
                Some('z') => return self.undo(),
                Some('y') => return self.redo(),
                Some('c') => return self.activate(Part::Copy),
                Some('s') if mods.shift => return self.activate(Part::SaveAs),
                Some('s') => return self.activate(Part::Save),
                Some('w') => return self.request_close(),
                _ => {}
            }
        }
        if key == Key::Tab && self.typing {
            self.finish_text();
        }
        let items = self.items();
        if key == Key::Tab {
            // Through the parts, and from the last back to the picture.
            let current = self.focus.index(&items);
            let next = panel::tab(&items, current, mods.shift);
            let wrapped = match (current, next) {
                (Some(c), Some(n)) => if mods.shift { n > c } else { n < c },
                _ => false,
            };
            self.focus = if wrapped { Focus::default() } else { Focus { id: next.map(|n| items[n].id), ring: true } };
            self.canvas_ring = self.focus.id.is_none();
            return Outcome::Redraw;
        }
        if let Some(part) = self.focus.id {
            match key {
                Key::Enter | Key::Char(' ') => {
                    self.focus.ring = true;
                    if items.iter().any(|i| i.id == part && !i.enabled) {
                        return Outcome::Nothing;
                    }
                    return self.activate(part);
                }
                Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => {
                    let stops: Vec<usize> = (0..items.len()).filter(|&i| items[i].stops()).collect();
                    let at = self.focus.index(&items).and_then(|i| stops.iter().position(|&s| s == i)).unwrap_or(0);
                    let to = match key {
                        Key::Left | Key::Up => at.checked_sub(1).unwrap_or(stops.len() - 1),
                        Key::Right | Key::Down => (at + 1) % stops.len(),
                        Key::Home => 0,
                        _ => stops.len() - 1,
                    };
                    self.focus = Focus { id: Some(items[stops[to]].id), ring: true };
                    return Outcome::Redraw;
                }
                _ => {}
            }
        }
        if !mods.ctrl && !mods.alt {
            if let Some(c) = letter {
                if let Some(tool) = Tool::of_letter(c) {
                    return self.set_tool(tool);
                }
                match c {
                    '1'..='6' => return self.set_colour(c as usize - '1' as usize),
                    '[' | '-' => return self.step_width(-1),
                    ']' | '=' | '+' => return self.step_width(1),
                    _ => {}
                }
            }
        }
        if key == Key::Escape {
            return self.escape();
        }
        self.canvas_key(key, mods)
    }

    /// A key while a text is typed: a letter goes into it, Backspace
    /// takes the last one out, Shift+Enter starts a line, Enter puts it in,
    /// Esc drops it. None: the key is not the text's (Ctrl's shortcuts,
    /// Tab).
    fn text_key(&mut self, key: Key, mods: Mods) -> Option<Outcome> {
        let Some(Mark::Text { text, .. }) = self.live.as_mut() else {
            self.typing = false;
            return None;
        };
        match key {
            Key::Char(c) if !mods.ctrl && !mods.alt && !c.is_control() => text.push(c),
            Key::Enter if mods.shift => text.push('\n'),
            Key::Backspace => {
                text.pop();
            }
            Key::Enter => {
                self.finish_text();
                self.canvas_ring = true;
            }
            Key::Escape => {
                self.live = None;
                self.typing = false;
            }
            Key::Tab => return None,
            _ if mods.ctrl => return None,
            // (The arrows and the rest: nothing, the text keeps them.)
            _ => return Some(Outcome::Nothing),
        }
        self.message = None;
        Some(Outcome::Redraw)
    }

    fn ask_key(&mut self, key: Key, mods: Mods) -> Outcome {
        let items = self.items();
        match key {
            Key::Escape => self.answer(Answer::Cancel),
            Key::Char('s' | 'S') => self.answer(Answer::Save),
            Key::Char('n' | 'N' | 'd' | 'D') => self.answer(Answer::Discard),
            _ => match panel::key(&items, &mut self.focus, key, mods) {
                panel::KeyAct::Activate(part) => self.activate(part),
                panel::KeyAct::Moved => Outcome::Redraw,
                _ => Outcome::Nothing,
            },
        }
    }

    /// Esc: what is being done is let go, else the window closes.
    fn escape(&mut self) -> Outcome {
        // From the toolbar: back to the picture.
        if self.focus.id.is_some() {
            self.focus = Focus::default();
            self.canvas_ring = true;
            return Outcome::Redraw;
        }
        if self.live.take().is_some() {
            self.pen_down = false;
            return Outcome::Redraw;
        }
        if let Some(crop) = self.crop {
            if crop != self.bounds() {
                self.crop = Some(self.bounds());
            } else {
                self.crop = None;
                self.prefs.tool = self.before_crop;
            }
            return Outcome::Redraw;
        }
        if self.selected {
            self.selected = false;
            return Outcome::Redraw;
        }
        if self.pick.take().is_some() {
            return Outcome::Redraw;
        }
        self.request_close()
    }

    /// A key with the picture having the keyboard; what it draws or
    /// adjusts is kept in sight.
    fn canvas_key(&mut self, key: Key, mods: Mods) -> Outcome {
        let outcome = self.canvas_key_now(key, mods);
        if outcome == Outcome::Redraw {
            self.follow();
        }
        outcome
    }

    fn canvas_key_now(&mut self, key: Key, mods: Mods) -> Outcome {
        let arrow = match key {
            Key::Left => Some((-1, 0)),
            Key::Right => Some((1, 0)),
            Key::Up => Some((0, -1)),
            Key::Down => Some((0, 1)),
            _ => None,
        };
        if arrow.is_none() && !matches!(key, Key::Enter | Key::Delete | Key::Backspace) {
            return Outcome::Nothing;
        }
        self.canvas_ring = true;
        self.message = None;
        let step = if mods.ctrl { self.scale.px(BIG_STEP).max(BIG_STEP) } else { 1 };
        let b = self.bounds();
        let (w, h) = (b.width(), b.height());
        let text_selected = self.adjustable().is_some() && self.crop.is_none() && matches!(self.doc.last(), Some(Mark::Text { .. }));
        match self.prefs.tool {
            Tool::Eraser => {
                // The arrows go through the marks that show, Enter or
                // Delete takes the one picked out.
                let shown = self.doc.shown();
                if shown.is_empty() {
                    self.message = Some("Nothing to erase.".into());
                    return Outcome::Redraw;
                }
                let at = self.pick.and_then(|id| shown.iter().position(|(i, _)| *i == id));
                match (key, arrow, at) {
                    (_, Some((dx, dy)), at) => {
                        let back = dx < 0 || dy < 0;
                        let to = match at {
                            None => shown.len() - 1,
                            Some(i) if back => i.checked_sub(1).unwrap_or(shown.len() - 1),
                            Some(i) => (i + 1) % shown.len(),
                        };
                        self.pick = Some(shown[to].0);
                    }
                    (Key::Enter | Key::Delete | Key::Backspace, _, Some(i)) => self.erase(shown[i].0),
                    (Key::Enter | Key::Delete | Key::Backspace, _, None) => {
                        // The last mark first, as Delete takes a shape.
                        self.pick = Some(shown[shown.len() - 1].0);
                    }
                    _ => return Outcome::Nothing,
                }
                Outcome::Redraw
            }
            Tool::Text if !text_selected => {
                let at = self.pen.unwrap_or((w / 4, h / 4));
                match (key, arrow) {
                    (_, Some((dx, dy))) => self.pen = Some(self.clamp((at.0 + dx * step, at.1 + dy * step))),
                    (Key::Enter, _) => self.start_text(at),
                    _ => return Outcome::Nothing,
                }
                Outcome::Redraw
            }
            Tool::Pen | Tool::Highlighter => {
                let at = self.pen.unwrap_or((w / 2, h / 2));
                match (key, arrow) {
                    (_, Some((dx, dy))) => {
                        let to = self.clamp((at.0 + dx * step, at.1 + dy * step));
                        self.pen = Some(to);
                        if let (true, Some(Mark::Stroke { points, .. })) = (self.pen_down, &mut self.live) {
                            points.push(to);
                        }
                    }
                    (Key::Enter, _) if self.pen_down => {
                        if let Some(mark) = self.live.take() {
                            self.doc.push(mark);
                        }
                        self.pen_down = false;
                    }
                    (Key::Enter, _) => {
                        let style = self.style().expect("styled");
                        self.pen = Some(at);
                        self.selected = false;
                        self.live = Some(Mark::Stroke { points: vec![at], colour: style.rgb(), width: self.width_px(style), highlight: self.prefs.tool == Tool::Highlighter });
                        self.pen_down = true;
                    }
                    _ => return Outcome::Nothing,
                }
                Outcome::Redraw
            }
            Tool::Crop => {
                let crop = self.crop.unwrap_or(b);
                match (key, arrow) {
                    (Key::Enter, _) => self.apply_crop(),
                    (_, Some((dx, dy))) => {
                        let g = Geometry::Box(crop);
                        let g = if mods.shift { g.sized(dx * step, dy * step, false, b) } else if mods.alt { g.sized(dx * step, dy * step, true, b) } else { g.moved(dx * step, dy * step, b) };
                        if let Geometry::Box(r) = g {
                            self.crop = Some(r);
                        }
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
            _ => {
                let current = self.adjustable();
                match (key, arrow, current) {
                    (Key::Delete | Key::Backspace, _, Some(_)) => {
                        self.selected = false;
                        self.doc.undo();
                        self.message = Some("Removed.".into());
                        Outcome::Redraw
                    }
                    (Key::Enter, _, Some(_)) => {
                        // Kept: the next arrow makes another.
                        self.selected = false;
                        Outcome::Redraw
                    }
                    (Key::Enter, _, None) | (_, Some(_), None) => {
                        let g = if self.prefs.tool == Tool::Arrow {
                            Geometry::Line((w / 4, h / 4), ((w / 2).max(w / 4 + 1).min(w - 1), (h / 2).max(h / 4 + 1).min(h - 1)))
                        } else {
                            Geometry::Box(Rect::sized(w / 4, h / 4, (w / 2).max(1), (h / 2).max(1)))
                        };
                        if let Some(mark) = self.shape(g) {
                            self.doc.push(mark);
                            self.selected = true;
                        }
                        Outcome::Redraw
                    }
                    (_, Some((dx, dy)), Some(g)) => {
                        let g = if text_selected || !(mods.shift || mods.alt) { g.moved(dx * step, dy * step, b) } else { g.sized(dx * step, dy * step, !mods.shift, b) };
                        self.set_adjustable(g);
                        if let Some(Mark::Text { at, .. }) = self.doc.last().filter(|_| text_selected) {
                            self.pen = Some(*at);
                        }
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
        }
    }

    // ── Words ────────────────────────────────────────────────────────────

    /// What a screen reader says now: the part with the keyboard, else
    /// the picture, the tool, what is being drawn and the keys.
    pub fn spoken(&self) -> String {
        let items = self.items();
        if self.asking {
            let part = self.focus.item(&items).map(panel::describe).unwrap_or_default();
            return format!("{} {part}. S saves, N closes without saving, Escape goes back.", self.ask_text());
        }
        if let Some(item) = self.focus.item(&items) {
            return panel::describe(item);
        }
        let mut words = String::new();
        if let Some(message) = &self.message {
            words.push_str(message);
            words.push(' ');
        }
        let picture = self.doc.picture();
        words.push_str(&format!("Markup, {}, {} by {} pixels", self.name(), picture.width, picture.height));
        let changes = self.doc.marks().count();
        if changes > 0 {
            words.push_str(&format!(", {changes} {}", if changes == 1 { "change" } else { "changes" }));
        }
        words.push_str(if self.doc.dirty() { ", not saved. " } else { ". " });
        words.push_str(&self.tool_words());
        words.push_str(". ");
        if let Some(now) = self.now_words() {
            words.push_str(&now);
            words.push(' ');
        }
        words.push_str(self.keys_words());
        words.push_str(" Tab for the toolbar, Escape closes.");
        words
    }

    fn tool_words(&self) -> String {
        let tool = self.prefs.tool;
        match self.style() {
            Some(style) if tool == Tool::Text => format!("Text, {}, {} pixels tall", COLOURS[style.colour].1.to_ascii_lowercase(), style.width),
            Some(style) => format!("{}, {}, {} pixels", tool.name(), COLOURS[style.colour].1.to_ascii_lowercase(), style.width),
            None if tool == Tool::Blur => format!("Blur, {}", if self.prefs.solid { "black box" } else { "pixelate" }),
            None => tool.name().into(),
        }
    }

    /// What is being drawn or adjusted, in words.
    fn now_words(&self) -> Option<String> {
        if let Some(r) = self.crop {
            return Some(format!("Crop to {} by {} pixels at {}, {}.", r.width(), r.height(), r.left, r.top));
        }
        if let (true, Some(Mark::Text { at, text, .. })) = (self.typing, &self.live) {
            return Some(format!("Typing at {}, {}: {}.", at.0, at.1, if text.is_empty() { "nothing yet".into() } else { text.replace('\n', ", new line, ") }));
        }
        if let Some(p) = self.pen.filter(|_| matches!(self.prefs.tool, Tool::Pen | Tool::Highlighter)) {
            return Some(format!("{} at {}, {}, {}.", self.prefs.tool.name(), p.0, p.1, if self.pen_down { "drawing" } else { "lifted" }));
        }
        if self.prefs.tool == Tool::Eraser {
            let shown = self.doc.shown();
            let at = self.pick.and_then(|id| shown.iter().position(|(i, _)| *i == id))?;
            let (id, r) = shown[at];
            let name = self.doc.mark(id).map_or("mark", Mark::name);
            return Some(format!("Picked: {name} at {}, {}, {} of {}.", r.left, r.top, at + 1, shown.len()));
        }
        if !self.selected {
            if let Some(p) = self.pen.filter(|_| self.prefs.tool == Tool::Text) {
                return Some(format!("Text goes at {}, {}.", p.0, p.1));
            }
            return None;
        }
        match self.doc.last()? {
            Mark::Oval { rect, .. } => Some(format!("Oval {} by {} pixels at {}, {}.", rect.width(), rect.height(), rect.left, rect.top)),
            Mark::Text { at, text, .. } => Some(format!("Text \"{}\" at {}, {}.", text.replace('\n', " "), at.0, at.1)),
            Mark::Arrow { from, to, .. } => Some(format!("Arrow from {}, {} to {}, {}.", from.0, from.1, to.0, to.1)),
            Mark::Rectangle { rect, .. } => Some(format!("Rectangle {} by {} pixels at {}, {}.", rect.width(), rect.height(), rect.left, rect.top)),
            Mark::Blur { rect, .. } => Some(format!("Blur {} by {} pixels at {}, {}.", rect.width(), rect.height(), rect.left, rect.top)),
            _ => None,
        }
    }

    fn keys_words(&self) -> &'static str {
        if self.typing {
            return "Type the text; Shift and Enter start a new line, Enter puts it in, Escape drops it.";
        }
        match (self.prefs.tool, self.adjustable().is_some() && self.crop.is_none()) {
            (Tool::Eraser, _) if self.pick.is_some() => "The arrow keys pick another mark, Enter or Delete erases it.",
            (Tool::Eraser, _) => "Press on a mark to erase it whole, or an arrow key to pick one with the keys.",
            (Tool::Text, true) => "The arrow keys move it, Enter keeps it, Delete removes it.",
            (Tool::Text, false) => "Click where the text goes, or move the spot with the arrow keys and press Enter, then type.",
            (Tool::Pen | Tool::Highlighter, _) if self.pen_down => "The arrow keys draw, Enter lifts the pen.",
            (Tool::Pen | Tool::Highlighter, _) => "Drag to draw, or press Enter to put the pen down and the arrow keys to draw.",
            (Tool::Crop, _) => "The arrow keys move it, Shift and the arrow keys size it, Alt and the arrow keys move its top left corner, Enter applies it.",
            (_, true) => "The arrow keys move it, Shift and the arrow keys move its end, Alt and the arrow keys its start, Enter keeps it, Delete removes it.",
            (Tool::Arrow, false) => "Drag to draw an arrow, or press an arrow key for one to move with the keys.",
            (Tool::Rectangle, false) => "Drag to draw a rectangle, or press an arrow key for one to move with the keys.",
            (Tool::Oval, false) => "Drag to draw an oval, or press an arrow key for one to move with the keys.",
            (_, false) => "Drag over what to hide, or press an arrow key for an area to move with the keys. B again: pixelate or black box.",
        }
    }

    /// The line under the picture: what just happened, else the keys.
    pub fn hint(&self) -> String {
        if let Some(message) = &self.message {
            return message.clone();
        }
        if self.typing {
            return "Type · Shift+Enter new line · Enter puts it in · Esc drops it · 1-6 and [ ] after".into();
        }
        match (self.prefs.tool, self.adjustable().is_some() && self.crop.is_none()) {
            (Tool::Eraser, _) if self.pick.is_some() => "Arrows pick another · Enter or Delete erases it · Esc lets go".into(),
            (Tool::Eraser, _) => "Press or drag over a mark to erase it whole · arrows pick one · Ctrl+Z brings it back".into(),
            (Tool::Text, true) => "Drag or arrows move it · 1-6 colour · [ ] size · Enter keeps · Delete removes".into(),
            (Tool::Text, false) => "Click where it goes, or arrows and Enter · then type · 1-6 colour · [ ] size".into(),
            (Tool::Pen | Tool::Highlighter, _) if self.pen_down => "Arrows draw · Enter lifts the pen · Esc cancels".into(),
            (Tool::Pen | Tool::Highlighter, _) => "Drag to draw (Shift: straight) · Enter: pen down, arrows draw · 1-6 colour · [ ] width".into(),
            (Tool::Crop, _) => "Drag the handles · arrows move · Shift+arrows size · Alt+arrows top left · Enter applies · Esc resets".into(),
            (_, true) => "Drag the handles · arrows move · Shift+arrows end · Alt+arrows start · Enter keeps · Delete removes".into(),
            (Tool::Blur, false) => "Drag over what to hide: pixelated for good · B: pixelate or black box · arrows for the keys".into(),
            (_, false) => "Drag to draw (Shift: 45° or square) · arrows for the keys · 1-6 colour · [ ] width".into(),
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>, active: bool) {
        let s = self.scale;
        let r = self.rect;
        theme::rounded_box(p, r, s.px(8), theme::surface(), if active { theme::accent() } else { theme::border() });
        let cap = self.caption_rect();
        let items = self.items();
        let close_left = items.iter().find(|i| i.id == Part::Close).map_or(cap.right, |i| i.rect.left);
        let title = panel::fit(&self.title(), close_left - cap.left - s.px(20), true, TEXT, s);
        panel::text_in(p, cap, cap.left + s.px(12), &title, if active { theme::text() } else { theme::text_secondary() }, true, s);
        // The picture, in its well.
        let canvas = self.canvas();
        p.fill(canvas, theme::well());
        // The picture and its handles stay in the canvas (zoomed in, they
        // reach past it).
        let clip = p.clip.clone();
        p.clip = clip.intersect_rect(&p.device(canvas));
        self.paint_picture(p);
        self.paint_adjust(p);
        p.clip = clip;
        // The parts.
        for item in &items {
            if self.asking {
                break;
            }
            self.paint_item(p, item);
        }
        // The hint, and the picture's size, under it.
        let row = self.bottom_row();
        let first_action = items.iter().filter(|i| i.id == Part::Copy).map(|i| i.rect.left).next().unwrap_or(row.right);
        let picture = self.doc.picture();
        let size = format!("{} \u{d7} {}  {} %", picture.width, picture.height, self.zoom());
        let size_w = panel::width(&size, false, TEXT, s);
        let hint_room = first_action - row.left - s.px(PAD * 3) - size_w - s.px(16);
        panel::text_in(p, row, row.left + s.px(PAD + 4), &panel::fit(&self.hint(), hint_room, false, TEXT, s), if self.message.is_some() { theme::text() } else { theme::text_secondary() }, false, s);
        panel::text_in(p, row, first_action - s.px(16) - size_w, &size, theme::text_secondary(), false, s);
        if self.asking {
            self.paint_ask(p, &items);
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, s);
        } else if self.canvas_ring && self.focus.id.is_none() && active && !self.asking {
            panel::ring(p, canvas.inflate(-s.px(3) - 1, -s.px(3) - 1), s);
        }
    }

    fn paint_item(&self, p: &mut Painter<'_>, item: &Item<Part>) {
        let s = self.scale;
        let hot = self.hot == Some(item.id);
        match item.id {
            Part::Close => super::super::banner::paint_close(p, item.rect, hot, s),
            Part::Colour(i) => {
                let colour = COLOURS[i as usize].0;
                let on = self.style().is_some_and(|st| st.colour == i as usize);
                if on {
                    p.fill(item.rect.inflate(s.px(3), s.px(3)), theme::accent());
                }
                p.fill(item.rect, colour);
                p.outline(item.rect, if hot { 0xFFFFFF } else { theme::border() });
            }
            Part::Width | Part::ZoomLevel => panel::text_in(p, item.rect, item.rect.left + s.px(4), &item.name, theme::text(), false, s),
            Part::Thinner | Part::Thicker | Part::ZoomOut | Part::ZoomIn => {
                panel::face(p, item.rect, false, hot && item.enabled, s);
                let colour = if item.enabled { theme::text() } else { theme::text_disabled() };
                let (cx, cy) = (item.rect.left + item.rect.width() / 2, item.rect.top + item.rect.height() / 2);
                let arm = s.px(5);
                let thick = s.px(1).max(1);
                p.fill(Rect::new(cx - arm, cy - thick / 2, cx + arm + 1, cy - thick / 2 + thick), colour);
                if matches!(item.id, Part::Thicker | Part::ZoomIn) {
                    p.fill(Rect::new(cx - thick / 2, cy - arm, cx - thick / 2 + thick, cy + arm + 1), colour);
                }
            }
            _ => {
                let on = matches!(item.id, Part::Tool(t) if t == self.prefs.tool) || (item.id == Part::Fit && self.zoom == Zoom::Fit);
                panel::face(p, item.rect, on, hot && item.enabled, s);
                let (label, key) = self.label(item.id);
                let tier = if matches!(item.id, Part::Tool(_)) { self.tier() } else { self.tier().min(1) };
                let colour = if !item.enabled { theme::text_disabled() } else if on { theme::on_accent() } else { theme::text() };
                let shown = if tier == 2 { key.clone() } else { label.clone() };
                let mut x = item.rect.left + s.px(10);
                panel::text_in(p, item.rect, x, &shown, colour, false, s);
                if tier == 0 {
                    x += panel::width(&shown, false, TEXT, s) + s.px(8);
                    panel::text_in(p, item.rect, x, &key, if on { 0xD8E4FF } else { theme::text_secondary() }, false, s);
                }
            }
        }
    }

    /// A button's label and its key.
    fn label(&self, part: Part) -> (String, String) {
        match part {
            Part::Tool(t) => (t.name().into(), t.letter().to_string()),
            Part::Undo => ("Undo".into(), "Ctrl+Z".into()),
            Part::Redo => ("Redo".into(), "Ctrl+Y".into()),
            Part::BlurStyle => ((if self.prefs.solid { "Black box" } else { "Pixelate" }).into(), "B".into()),
            Part::ApplyCrop => ("Apply crop".into(), "Enter".into()),
            Part::Fit => ("Fit".into(), "Ctrl+0".into()),
            Part::Copy => ("Copy".into(), "Ctrl+C".into()),
            Part::Save => ("Save".into(), "Ctrl+S".into()),
            Part::SaveAs => ("Save as...".into(), "Ctrl+Shift+S".into()),
            Part::Ask(Answer::Save) => ("Save".into(), "S".into()),
            Part::Ask(Answer::Discard) => ("Don't save".into(), "N".into()),
            Part::Ask(Answer::Cancel) => ("Cancel".into(), "Esc".into()),
            _ => (String::new(), String::new()),
        }
    }

    /// The picture, fitted: each pixel of the view the average of those
    /// it covers; what is being drawn over it.
    fn paint_picture(&self, p: &mut Painter<'_>) {
        let drawn;
        let picture = match &self.live {
            Some(mark) => {
                let mut copy = self.doc.picture().clone();
                mark.apply(&mut copy);
                drawn = copy;
                &drawn
            }
            None => self.doc.picture(),
        };
        let view = self.view();
        let (sw, sh) = (picture.width.max(1) as i64, picture.height.max(1) as i64);
        let (vw, vh) = (view.width(), view.height());
        let crop = self.crop.filter(|c| *c != self.bounds());
        // Only what shows in the canvas (zoomed in, the view is larger).
        let shown = view.intersect(&self.canvas());
        for sy in shown.top..shown.bottom {
            let vy = sy - view.top;
            let y0 = (vy as i64 * sh / vh.max(1) as i64) as i32;
            for sx in shown.left..shown.right {
                let vx = sx - view.left;
                let colour = zoom::sample(picture, (vw, vh), vx, vy);
                // Outside a crop being chosen: dimmed, as the overlay.
                let x0 = (vx as i64 * sw / vw.max(1) as i64) as i32;
                let colour = if crop.is_some_and(|c| !c.contains(x0, y0)) { super::super::capture::dim(colour) } else { colour };
                p.pixel(sx, sy, colour);
            }
        }
        p.outline(view.inflate(1, 1), theme::border());
    }

    /// The handles of what can be adjusted, and the keyboard's pen.
    fn paint_adjust(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let h = s.px(HANDLE);
        let handle = |p: &mut Painter<'_>, (x, y): (i32, i32)| {
            let square = Rect::new(x - h, y - h, x + h + 1, y + h + 1);
            p.fill(square, theme::accent());
            p.outline(square, 0xFFFFFF);
        };
        match self.adjustable() {
            Some(Geometry::Box(r)) => {
                let (l, t) = self.to_screen((r.left, r.top));
                let (rr, b) = self.to_screen((r.right, r.bottom));
                let screen = Rect::new(l, t, rr.max(l + 1), b.max(t + 1));
                p.outline(screen.inflate(1, 1), 0xFFFFFF);
                p.outline(screen.inflate(2, 2), 0x000000);
                for at in super::super::capture::handles(screen) {
                    handle(p, at);
                }
            }
            Some(Geometry::Line(a, b)) => {
                for end in [a, b] {
                    let (x, y) = self.to_screen(end);
                    handle(p, (x, y));
                }
            }
            None => {}
        }
        let spot = matches!(self.prefs.tool, Tool::Pen | Tool::Highlighter) || (self.prefs.tool == Tool::Text && !self.typing && !self.selected);
        if let Some(pen) = self.pen.filter(|_| spot) {
            let (x, y) = self.to_screen(pen);
            let arm = s.px(8);
            for (colour, d) in [(0x000000, 1), (0xFFFFFF, 0)] {
                p.fill(Rect::new(x - arm, y - d, x + arm + 1, y + 1 + d), colour);
                p.fill(Rect::new(x - d, y - arm, x + 1 + d, y + arm + 1), colour);
            }
        }
        // The text's caret, after its last letter, and its box.
        if let (true, Some(Mark::Text { at, text, size, .. })) = (self.typing, &self.live) {
            let last = text.rsplit('\n').next().unwrap_or("");
            let lines = text.split('\n').count() as i32;
            let line = crate::win32::user::face_height(*size, false);
            let x = at.0 + super::super::glyphs::width_sized(last, false, *size);
            let (sx, top) = self.to_screen((x, at.1 + (lines - 1) * line));
            let (_, bottom) = self.to_screen((x, at.1 + lines * line));
            let w = s.px(1).max(1);
            p.fill(Rect::new(sx - w, top, sx + w, bottom.max(top + 1)), 0x000000);
            p.fill(Rect::new(sx, top, sx + w, bottom.max(top + 1)), 0xFFFFFF);
            let (bw, bh) = text_size(text, *size);
            let (l, t) = self.to_screen(*at);
            let (r, b) = self.to_screen((at.0 + bw, at.1 + bh));
            p.outline(Rect::new(l, t, r.max(l + 1), b.max(t + 1)).inflate(s.px(3), s.px(2)), theme::accent());
        }
        // The mark the eraser's keys picked.
        if let Some(r) = self.pick.filter(|_| self.prefs.tool == Tool::Eraser).and_then(|id| self.doc.shown().into_iter().find(|(i, _)| *i == id)).map(|(_, r)| r) {
            let (l, t) = self.to_screen((r.left, r.top));
            let (rr, b) = self.to_screen((r.right, r.bottom));
            let screen = Rect::new(l, t, rr.max(l + 1), b.max(t + 1));
            p.outline(screen.inflate(2, 2), 0xFFFFFF);
            p.outline(screen.inflate(3, 3), theme::error());
            p.outline(screen.inflate(4, 4), 0x000000);
        }
    }

    fn paint_ask(&self, p: &mut Painter<'_>, items: &[Item<Part>]) {
        let s = self.scale;
        let ask = self.ask_rect();
        theme::rounded_box(p, ask, s.px(8), theme::surface(), theme::accent());
        panel::text(p, ask.left + s.px(PAD * 2), ask.top + s.px(PAD * 2), &panel::fit(&self.ask_text(), ask.width() - s.px(PAD * 4), true, TEXT, s), theme::text(), true, TEXT, s);
        for item in items {
            let on = item.id == Part::Ask(Answer::Save);
            panel::face(p, item.rect, on, self.hot == Some(item.id), s);
            let (label, key) = self.label(item.id);
            let x = item.rect.left + s.px(10);
            panel::text_in(p, item.rect, x, &label, if on { theme::on_accent() } else { theme::text() }, false, s);
            panel::text_in(p, item.rect, x + panel::width(&label, false, TEXT, s) + s.px(8), &key, if on { 0xD8E4FF } else { theme::text_secondary() }, false, s);
        }
    }
}

/// A button `label` wide with its `key` (tier 0), without it (1), or
/// only the key (2).
fn button_width(label: &str, key: &str, tier: u8, s: Scale) -> i32 {
    match tier {
        0 => panel::width(label, false, TEXT, s) + s.px(8) + panel::width(key, false, TEXT, s) + s.px(20),
        1 => panel::width(label, false, TEXT, s) + s.px(20),
        _ => panel::width(key, false, TEXT, s).max(s.px(12)) + s.px(20),
    }
}

/// The window on a screen of `screen` (a taskbar `taskbar` tall): as
/// large as fits up to 1000 by 720 at 100 %, in the middle.
pub fn window_rect(screen: (i32, i32), taskbar: i32, scale: Scale) -> Rect {
    let m = scale.px(MARGIN);
    let work = screen.1 - taskbar;
    let w = (screen.0 - 2 * m).min(scale.px(1000)).max(scale.px(320).min(screen.0));
    let h = (work - 2 * m).min(scale.px(720)).max(scale.px(240).min(work));
    Rect::sized((screen.0 - w) / 2, ((work - h) / 2).max(0), w, h)
}

fn grip_shape(grip: Grip) -> Shape {
    match grip {
        Grip::Body => Shape::SizeAll,
        Grip::Start | Grip::End => Shape::Cross,
        Grip::Edges(edges) => super::super::capture::edge_shape(edges),
    }
}
