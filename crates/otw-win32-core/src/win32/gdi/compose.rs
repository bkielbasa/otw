//! What the screen shows: OpenGL layers, the desktop's copies of window surfaces, frames presented and what the screen DC reads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A window's last OpenGL frame, kept beside its top-level window's
/// surface rather than copied into it (#214): SwapBuffers of a 1080p
/// video copied 8 MB into the surface with the process's lock held, 100
/// ms of each 5 seconds of vlc.exe's. The frame is copied into a buffer
/// of the layer's own with the lock given up (`back`, lent out while it
/// is), then made the one shown (`front`) with it. The desktop and the
/// screenshots draw `front` over the surface; a call that reads the
/// window's pixels, or draws on the GL window itself, puts it into the
/// surface first (`flatten_layer`).
///
/// A frame another process drew for a window of this one (Firefox's GPU
/// process for its compositor window, a child of a browser window, #206)
/// is a layer too (`hosted`, #266): the child is above its parent, so
/// what the parent draws stays under it, as on Windows.
#[derive(Debug, Default)]
pub struct GlLayer {
    /// The window whose DC it was drawn through (for a hosted frame: the
    /// window of ours the other process's window is a child of).
    pub window: u32,
    /// Another process's window whose frame this is (0: drawn here).
    pub hosted: u32,
    /// Where it is on the top-level window's surface, and where it shows.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub clip: Region,
    /// 0x00RRGGBB, top row first (0xAARRGGBB, premultiplied, with
    /// `alpha`). Shared: the desktop keeps the frame it shows (`shot`)
    /// while it draws it, without the process's lock (#219).
    pub front: std::sync::Arc<Vec<u32>>,
    pub(super) back: Option<Vec<u32>>,
    /// The frame's top byte is its alpha (a DirectComposition picture of
    /// another process): a see-through window is composed with it (#288).
    pub alpha: bool,
    /// With `alpha`, some of its pixels are not opaque: it is composed
    /// over its window's own pixels, in any window (#338), as the DWM
    /// composes a child's DirectComposition visual over its parent.
    pub translucent: bool,
    /// What each of its last frames changed (#2995).
    pub changes: dress::LayerChanges,
}

impl GlLayer {
    /// Draw it onto `surface` (its top-level window's), or at `(ox, oy)`
    /// of a bigger one (the screen's), inside `within` (the window's
    /// surface's bounds, which may have shrunk since the frame).
    pub fn draw_on(&self, surface: &mut Surface, ox: i32, oy: i32, within: Rect) {
        self.shot(within).draw_on(surface, ox, oy, &Region::empty());
    }

    /// What it shows inside `within` (its top-level window's surface's
    /// bounds): its frame (shared, not copied), and where on the surface.
    pub fn shot(&self, within: Rect) -> LayerShot {
        let dest = Rect::new(self.x, self.y, self.x + self.width, self.y + self.height);
        LayerShot {
            pixels: self.front.clone(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            region: self.clip.intersect_rect(&dest.intersect(&within)),
            alpha: self.alpha,
            translucent: self.translucent,
            changes: self.changes.clone(),
        }
    }

    /// `back` is its next frame, shown now; the one shown so far is the
    /// buffer the one after it goes into, unless the desktop is drawing it
    /// just now (that one then makes a buffer of its own). `part`: where
    /// the two differ.
    fn turn(&mut self, back: Vec<u32>, part: Rect) {
        let shown = core::mem::replace(&mut self.front, std::sync::Arc::new(back));
        self.back = std::sync::Arc::try_unwrap(shown).ok();
        self.changes.frame(part);
    }
}

/// Where a layer's frame `new` differs from the one before, `old`, both
/// `width` x `height` (all of it when `old` was of another size).
fn frame_part(old: &[u32], new: &[u32], width: i32, height: i32) -> Rect {
    if old.len() != new.len() {
        return Rect::new(0, 0, width, height);
    }
    dress::changed_box(old, new, width.max(0) as usize).unwrap_or_default()
}

/// A GL layer's frame as the desktop shows it (`GlLayer::shot`): taken
/// with the program's lock, drawn without it (#219). Composing VLC's 1080p
/// window drew the 8 MB layer with vlc.exe's lock held, 30 times a second.
#[derive(Clone, Debug)]
pub struct LayerShot {
    pub(super) pixels: std::sync::Arc<Vec<u32>>,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    /// Where it shows, on its top-level window's surface.
    pub region: Region,
    /// Its top byte is its alpha, premultiplied.
    pub(super) alpha: bool,
    /// Some of its pixels are not opaque: composed over what is under it.
    pub(super) translucent: bool,
    pub(super) changes: dress::LayerChanges,
}

impl LayerShot {
    /// Draw it at `(ox, oy)` of `surface` (the top-level window's place on
    /// it), except where `hidden` (in `surface`'s coordinates: windows in
    /// front of it).
    pub fn draw_on(&self, surface: &mut Surface, ox: i32, oy: i32, hidden: &Region) {
        let mut hidden = hidden.clone();
        hidden.offset(-ox, -oy);
        self.draw_in(surface, ox, oy, &self.region.subtract(&hidden));
    }

    /// Draw `part` of what it shows (its top-level window's coordinates)
    /// at `(ox, oy)` of `surface`.
    fn draw_in(&self, surface: &mut Surface, ox: i32, oy: i32, part: &Region) {
        if self.pixels.len() < (self.width.max(0) as usize) * (self.height.max(0) as usize) {
            return;
        }
        let mut clip = part.clone();
        clip.offset(ox, oy);
        if self.translucent {
            // Over the window's own pixels, put there by compose_window
            // (#338).
            crate::win32::see_through::blend_frame(surface, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, true, &crate::win32::see_through::Look::Opaque);
            return;
        }
        copy_frame(surface, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, self.alpha);
    }

    /// What shows at (x, y) of its top-level window's surface, whose own
    /// pixel there is `under`: the layer's where it shows (over `under`
    /// where it is not opaque), else `under`.
    pub(super) fn over(&self, x: i32, y: i32, under: Rgb) -> Rgb {
        let (lx, ly) = (x - self.x, y - self.y);
        let pixel = (lx >= 0 && ly >= 0 && lx < self.width && ly < self.height && self.region.contains(x, y)).then(|| self.pixels.get((ly * self.width + lx) as usize)).flatten();
        match pixel {
            None => under & 0xFF_FFFF,
            Some(&pixel) if !self.translucent => pixel & 0xFF_FFFF,
            // (Premultiplied: its own part is in its colours already.)
            Some(&pixel) => {
                let keep = 255 - (pixel >> 24);
                let part = |shift: u32| (((pixel >> shift) & 0xFF) + ((under >> shift) & 0xFF) * keep / 255).min(255) << shift;
                part(16) | part(8) | part(0)
            }
        }
    }

    /// Compose it at `(ox, oy)` of `frame` (the window's place) over what
    /// is there, as a see-through window's (`look`, #288) layer, inside
    /// `within` (the window's coordinates).
    fn blend_on(&self, frame: &mut Surface, ox: i32, oy: i32, look: &crate::win32::see_through::Look, within: &Region) {
        let mut clip = self.region.intersect(within);
        clip.offset(ox, oy);
        crate::win32::see_through::blend_frame(frame, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, self.alpha, look);
    }
}

/// Compose top-level window `top`'s surface at `(x, y)` of `frame` (the
/// screen's), as the desktop does with the program's lock held. Where its
/// GL layer shows, the surface is not copied (the layer covers it), and
/// the layer is given back (`LayerShot`) to be drawn once the lock is
/// given up (#219). With `with_layer` false (a window washed out as not
/// responding next) the layer is drawn here, over the surface.
///
/// A window region (`SetWindowRgn`, #259) clips both: the surface is
/// copied, and the layer shows, only inside it.
///
/// A window that shows what is behind it (layered, or a sheet of DWM
/// glass: [`see_through`](crate::win32::see_through), #288) is blended over
/// what `frame` has there, its layer with it: what is behind it must be
/// in `frame` already ([`see_through()`] tells the desktop so).
pub fn compose_window(shared: &SharedState, top: u32, frame: &mut Surface, x: i32, y: i32, with_layer: bool) -> Option<LayerShot> {
    let surface = shared.gdi.surfaces.get(&top)?;
    shoot_window(shared, top)?.compose(surface, frame, x, y, with_layer)
}

/// What composing top-level window `top` needs besides its surface's
/// pixels, taken with the program's lock held: how it is composed, its
/// window region and its layer. The desktop composes it later, without
/// the lock, from its own copy of the surface (#277). None without a
/// surface.
pub fn shoot_window(shared: &SharedState, top: u32) -> Option<WindowShot> {
    shoot_window_at(shared, top, crate::win32::caret::now_us())
}

/// [`shoot_window`] at `now_us` (`caret::now_us`'s clock): the caret
/// shows in it or not by its blink then (#630).
pub fn shoot_window_at(shared: &SharedState, top: u32, now_us: u64) -> Option<WindowShot> {
    let surface = shared.gdi.surfaces.get(&top)?;
    // (Its window region and its frame's invisible border, #896.)
    let shape = shared.gui.window(top).and_then(|window| crate::win32::user::shown_shape(window, surface.width, surface.height));
    let mut look = shared.gui.window(top).map_or(crate::win32::see_through::Look::Opaque, crate::win32::see_through::look);
    if let crate::win32::see_through::Look::Glass { backdrop: Some(colour), .. } = &mut look {
        // (The frame's colour as it is drawn: active or not.)
        *colour = crate::win32::theme::caption(shared.gui.active_hwnd == top);
    }
    let layer = shown_layer(shared, top).map(|layer| {
        let mut shot = layer.shot(surface.bounds());
        if let Some(region) = &shape {
            shot.region = shot.region.intersect(region);
        }
        shot
    });
    let (caret, caret_due) = crate::win32::caret::shoot(&shared.gui, top, now_us);
    // (The caption buttons the DWM draws on its glass, #2004.)
    let dwm = shared.gui.window(top).and_then(|window| crate::win32::dwmcaption::shoot(window, shared.gui.active_hwnd == top));
    let masked = shared.gui.window(top).and_then(super::screen::masked_part);
    Some(WindowShot { look, shape, layer, caret, caret_due, dwm, masked })
}

/// A top-level window as [`shoot_window`] took it, to compose with its
/// surface's pixels ([`WindowShot::compose`]).
#[derive(Clone, Debug)]
pub struct WindowShot {
    pub(super) look: crate::win32::see_through::Look,
    /// Its window region (SetWindowRgn), in its surface's coordinates.
    shape: Option<Region>,
    pub(super) layer: Option<LayerShot>,
    /// The system caret, when it is in this window and in its blink's on
    /// phase (#630).
    caret: Option<crate::win32::caret::Shot>,
    /// When the caret in it next blinks (None: none shows, or it does not
    /// blink).
    caret_due: Option<u64>,
    /// The caption buttons the DWM draws over its glass (#2004).
    pub(super) dwm: Option<crate::win32::dwmcaption::Shot>,
    /// What of it captures of the screen show black (#2754).
    masked: Option<Rect>,
}

impl WindowShot {
    /// The part of it, in its own coordinates, that captures of the screen
    /// show black (`screen::masked_part`).
    pub fn masked(&self) -> Option<Rect> {
        self.masked
    }

    /// When the frame should be composed again for the caret's blink
    /// (`caret::now_us`'s clock).
    pub fn caret_due(&self) -> Option<u64> {
        self.caret_due
    }

    /// Whether it shows what is behind it (as [`see_through()`]).
    pub fn shows_behind(&self) -> bool {
        self.look.shows_behind()
    }

    /// What the window shows at (x, y) of its surface, whose pixel there
    /// (or the desktop's copy's) is `under`: its layer's where one shows.
    /// A video's frame and a GL scene are layers over the surface, not in
    /// it, and the desktop's copy leaves out what an opaque layer covers:
    /// a small picture of the window (Alt+Tab's, #870) is made of both.
    pub fn pixel(&self, x: i32, y: i32, under: Rgb) -> Rgb {
        match &self.layer {
            Some(layer) => layer.over(x, y, under),
            None => under & 0xFF_FFFF,
        }
    }

    /// The part of a surface with `bounds` that [`compose`](Self::compose)
    /// reads: the surface inside its window region, less what an opaque
    /// layer covers when the layer is drawn over it (`with_layer`). VLC's
    /// window surface under its video is never shown (#277).
    pub fn reads(&self, bounds: Rect, with_layer: bool) -> Region {
        let whole = match &self.shape {
            Some(region) => region.intersect_rect(&bounds),
            None => Region::from_rect(bounds),
        };
        match &self.layer {
            Some(shot) if with_layer && self.look.is_opaque() && !shot.translucent => whole.subtract(&shot.region),
            _ => whole,
        }
    }

    /// Whether composing it is copying its surface (inside its window
    /// region), and XORing the caret over it: opaque, with no layer and
    /// no caption buttons of the DWM's. The stretched picture of such a
    /// window can be brought up to date in part (`stretched`).
    pub fn plain(&self) -> bool {
        self.look.is_opaque() && self.layer.is_none() && self.dwm.is_none()
    }

    /// Whether the caret shows in it now.
    pub fn has_caret(&self) -> bool {
        self.caret.is_some()
    }

    /// The caret that shows in it now.
    pub fn caret(&self) -> Option<&crate::win32::caret::Shot> {
        self.caret.as_ref()
    }

    /// Compose it with `surface` at `(x, y)` of `frame`, only inside
    /// `within` (the frame's coordinates, none of its rectangles over
    /// another): the pixels there are what [`compose`](Self::compose), with
    /// its layer drawn over it, gives them, the caret's too. What is behind
    /// a window that shows it is in `frame` there already, composed for
    /// this frame. How many pixels it composed, the layer's among them
    /// (#1770, #2995).
    pub fn compose_within(&self, surface: &Surface, frame: &mut Surface, x: i32, y: i32, within: &Region) -> usize {
        let whole = match &self.shape {
            Some(region) => region.intersect_rect(&surface.bounds()),
            None => Region::from_rect(surface.bounds()),
        };
        let mut inside = within.intersect_rect(&frame.bounds());
        inside.offset(-x, -y);
        let part = whole.intersect(&inside);
        let pixels = |region: &Region| -> usize { region.rects.iter().map(|r| (r.width() * r.height()) as usize).sum() };
        let mut on_screen = part.clone();
        on_screen.offset(x, y);
        let draw_caret = |frame: &mut Surface| {
            if let Some(caret) = &self.caret {
                caret.draw_within(frame, x, y, &on_screen);
            }
        };
        if !self.look.is_opaque() {
            crate::win32::see_through::blend_surface(frame, surface, x, y, &part, &self.look);
            let mut composed = pixels(&part);
            if let Some(layer) = &self.layer {
                layer.blend_on(frame, x, y, &self.look, &part);
                composed += pixels(&layer.region.intersect(&part));
            }
            if let Some(buttons) = &self.dwm {
                buttons.draw_within(frame, x, y, &on_screen);
            }
            draw_caret(frame);
            return composed;
        }
        let Some(layer) = &self.layer else {
            blit_surface(frame, surface, x, y, &part);
            draw_caret(frame);
            return pixels(&part);
        };
        // (Under a layer that is not opaque the surface shows.)
        let under = if layer.translucent { part.clone() } else { part.subtract(&layer.region) };
        blit_surface(frame, surface, x, y, &under);
        draw_caret(frame);
        let over = layer.region.intersect(&part);
        layer.draw_in(frame, x, y, &over);
        pixels(&under) + pixels(&over)
    }

    /// Compose it with `surface` (its pixels: the window's surface, or
    /// the desktop's copy of it) at `(x, y)` of `frame`, as
    /// [`compose_window`].
    pub fn compose(self, surface: &Surface, frame: &mut Surface, x: i32, y: i32, with_layer: bool) -> Option<LayerShot> {
        let WindowShot { look, shape, layer, caret, dwm, .. } = self;
        let whole = match &shape {
            Some(region) => region.intersect_rect(&surface.bounds()),
            None => Region::from_rect(surface.bounds()),
        };
        // The caret, XORed over what the window shows (#630).
        let draw_caret = |frame: &mut Surface| {
            if let Some(caret) = &caret {
                caret.draw_on(frame, x, y);
            }
        };
        if !look.is_opaque() {
            crate::win32::see_through::blend_surface(frame, surface, x, y, &whole, &look);
            if let Some(shot) = layer {
                shot.blend_on(frame, x, y, &look, &shot.region);
            }
            if let Some(buttons) = &dwm {
                buttons.draw_on(frame, x, y);
            }
            draw_caret(frame);
            return None;
        }
        let Some(shot) = layer else {
            blit_surface(frame, surface, x, y, &whole);
            draw_caret(frame);
            return None;
        };
        if !with_layer {
            blit_surface(frame, surface, x, y, &whole);
            shot.draw_on(frame, x, y, &Region::empty());
            draw_caret(frame);
            return None;
        }
        // (A translucent layer goes over the surface: all of it is copied.)
        let under = if shot.translucent { whole } else { whole.subtract(&shot.region) };
        blit_surface(frame, surface, x, y, &under);
        draw_caret(frame);
        Some(shot)
    }
}

/// How long the desktop keeps a copy of a window surface at most before
/// it copies the surface again, whatever the program says (a change no
/// one told it of shows within this, as it did before #277).
pub const SURFACE_COPY_US: u64 = 1_000_000;

/// The desktop's copies of the programs' top-level window surfaces
/// (#277). The desktop composes each frame from these without the
/// programs' locks; with a program's lock held it only copies a surface
/// that changed since (the program's [`drawn`](crate::win32::GuiState::drawn)
/// count moved, the surface's size or format changed, or the copy is
/// [`SURFACE_COPY_US`] old). A GL or hosted layer changing does not move
/// the count: VLC's window surface, under the video's layer, is copied
/// once, not 30 times a second.
#[derive(Default)]
pub struct SurfaceCopies {
    pub(super) copies: HashMap<(u64, u32), SurfaceCopy>,
    /// Surfaces copied, and copies used as they were, since the last
    /// [`take_counts`](Self::take_counts) (OTW_PROFILE).
    pub(super) copied: u64,
    pub(super) kept: u64,
    /// Pixels copied since the last [`take_pixels`](Self::take_pixels).
    pub(super) pixels: u64,
    /// A surface was copied whole only because its copy was
    /// [`SURFACE_COPY_US`] old, since the last [`take_aged`](Self::take_aged).
    pub(super) aged: bool,
}

/// What bringing the desktop's copy of a surface up to date changed in it
/// ([`SurfaceCopies::update`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// The copy was good as it was.
    Nothing,
    /// Only this part, in the surface's coordinates, was copied again
    /// (#2525); empty: the program drew in another of its windows.
    Part(Region),
    /// All of it may have changed.
    All,
}

impl Changed {
    /// Whether any pixel of the copy may be another.
    pub fn any(&self) -> bool {
        match self {
            Changed::Nothing => false,
            Changed::Part(part) => !part.is_empty(),
            Changed::All => true,
        }
    }
}

pub(super) struct SurfaceCopy {
    /// The program's `drawn` count when copied.
    drawn: u64,
    /// When copied (microseconds).
    at_us: u64,
    /// Updated since the last sweep.
    seen: bool,
    /// The part of the surface copied (as `WindowShot::reads`): the rest
    /// of `surface` is not the window's.
    valid: Region,
    surface: Surface,
}

impl SurfaceCopies {
    /// Bring the copy of program `program`'s window `hwnd` up to date
    /// with its `surface` (`drawn`: the program's count of changes, now
    /// `now_us`) where the frame reads it (`reads`, as
    /// [`WindowShot::reads`]), with the program's lock held. Where the
    /// program only drew pictures since (`parts`), those rectangles alone
    /// are copied (#2525); all of it is still copied once in
    /// [`SURFACE_COPY_US`].
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, program: u64, hwnd: u32, parts: &drawn_parts::DrawnParts, drawn: u64, now_us: u64, surface: &Surface, reads: &Region) -> Changed {
        let format = |s: &Surface| (s.width, s.height, s.bits_per_pixel, s.alpha);
        let copy = self.copies.entry((program, hwnd)).or_insert_with(|| SurfaceCopy {
            drawn: drawn.wrapping_sub(1),
            at_us: now_us,
            seen: true,
            valid: Region::empty(),
            surface: Surface::new(0, 0, 24),
        });
        copy.seen = true;
        let fits = format(&copy.surface) == format(surface) && reads.subtract(&copy.valid).is_empty();
        let good = fits && now_us.saturating_sub(copy.at_us) < SURFACE_COPY_US;
        if good && copy.drawn == drawn {
            self.kept += 1;
            return Changed::Nothing;
        }
        let part = if fits { parts.since(hwnd, copy.drawn, drawn) } else { None };
        if let Some(part) = part {
            if good {
                let part = part.intersect(&copy.valid);
                self.pixels += copy_part(&mut copy.surface, surface, &part);
                copy.drawn = drawn;
                self.copied += 1;
                return Changed::Part(part);
            }
            self.aged = true;
        }
        if format(&copy.surface) != format(surface) {
            copy.surface = Surface { pixels: vec![0; surface.pixels.len()], drawn: None, ..Surface::new(0, 0, surface.bits_per_pixel) };
            (copy.surface.width, copy.surface.height, copy.surface.alpha) = (surface.width, surface.height, surface.alpha);
        }
        let reads = reads.intersect_rect(&surface.bounds());
        self.pixels += copy_part(&mut copy.surface, surface, &reads);
        (copy.drawn, copy.at_us, copy.valid) = (drawn, now_us, reads);
        self.copied += 1;
        Changed::All
    }

    /// The copy of program `program`'s window `hwnd`.
    pub fn get(&self, program: u64, hwnd: u32) -> Option<&Surface> {
        self.copies.get(&(program, hwnd)).map(|copy| &copy.surface)
    }

    /// Keep every copy of program `program`'s windows through the next
    /// sweep, as they are: its lock was busy, and the desktop draws it as
    /// it last took it (#563).
    pub fn keep(&mut self, program: u64) {
        for ((of, _), copy) in self.copies.iter_mut() {
            if *of == program {
                copy.seen = true;
            }
        }
    }

    /// Forget the copies not updated since the last sweep (windows gone
    /// or hidden, programs ended).
    pub fn sweep(&mut self) {
        self.copies.retain(|_, copy| core::mem::take(&mut copy.seen));
    }

    /// How many surfaces were copied, and how many copies kept, since the
    /// last call.
    pub fn take_counts(&mut self) -> (u64, u64) {
        (core::mem::take(&mut self.copied), core::mem::take(&mut self.kept))
    }

    /// Whether a surface was copied whole since the last call for its
    /// copy's age alone: once a second for each window, however often
    /// frames come (#2995).
    pub fn take_aged(&mut self) -> bool {
        core::mem::take(&mut self.aged)
    }

    /// How many pixels were copied since the last call.
    pub fn take_pixels(&mut self) -> u64 {
        core::mem::take(&mut self.pixels)
    }
}

/// Copy `part` (inside both) of `surface` to `copy`, of the same size.
/// How many pixels.
fn copy_part(copy: &mut Surface, surface: &Surface, part: &Region) -> u64 {
    let width = surface.width as usize;
    let mut pixels = 0;
    for rect in &part.rects {
        let (left, right) = (rect.left as usize, rect.right as usize);
        for y in rect.top as usize..rect.bottom as usize {
            copy.pixels[y * width + left..y * width + right].copy_from_slice(&surface.pixels[y * width + left..y * width + right]);
        }
        pixels += (right - left) as u64 * (rect.bottom - rect.top) as u64;
    }
    pixels
}

/// Whether top-level window `top` shows what is behind it (#288): the
/// desktop then has what is behind it in the frame before
/// [`compose_window`] blends it over.
pub fn see_through(shared: &SharedState, top: u32) -> bool {
    shared.gui.window(top).is_some_and(|window| crate::win32::see_through::look(window).shows_behind())
}

/// What a desktop that draws windows back to front, and leaves for the
/// end the GL layers (`layers`: each a shot, its window's place, and how
/// many of `drawn` were drawn when it was) and the background where no
/// window is (`covered`: what windows drew so far), must put into `frame`
/// before it composes a see-through window at `place` (screen
/// rectangles) over it (#288): the layers so far, each under the windows
/// drawn after it, and `background` under `place` where nothing is yet.
pub fn put_behind(frame: &mut Surface, background: &Surface, place: &[Rect], covered: &[Rect], drawn: &[Rect], layers: &mut Vec<(LayerShot, i32, i32, usize)>) {
    for (layer, x, y, after) in layers.drain(..) {
        layer.draw_on(frame, x, y, &Region { rects: drawn[after.min(drawn.len())..].to_vec() });
    }
    let behind = Region { rects: place.to_vec() }.subtract(&Region { rects: covered.to_vec() });
    let screen = frame.bounds().intersect(&background.bounds());
    for rect in behind.rects {
        let rect = rect.intersect(&screen);
        if rect.is_empty() {
            continue;
        }
        for y in rect.top..rect.bottom {
            let (row, from) = ((y * frame.width) as usize, (y * background.width) as usize);
            frame.pixels[row + rect.left as usize..row + rect.right as usize]
                .copy_from_slice(&background.pixels[from + rect.left as usize..from + rect.right as usize]);
        }
    }
}

/// Copy `region` (in its coordinates) of `surface` to `(x, y)` of `frame`.
fn blit_surface(frame: &mut Surface, surface: &Surface, x: i32, y: i32, region: &Region) {
    let screen = frame.bounds();
    for rect in &region.rects {
        let to = rect.offset(x, y).intersect(&screen);
        if to.is_empty() {
            continue;
        }
        let n = (to.right - to.left) as usize;
        for dy in to.top..to.bottom {
            let source = ((dy - y) * surface.width + (to.left - x)) as usize;
            let target = (dy * frame.width + to.left) as usize;
            let (to, from) = (&mut frame.pixels[target..target + n], &surface.pixels[source..source + n]);
            if surface.alpha {
                // (A surface with an alpha byte shown opaque.)
                for (d, s) in to.iter_mut().zip(from) {
                    *d = s & 0xFF_FFFF;
                }
            } else {
                to.copy_from_slice(from);
            }
        }
    }
}

/// Draw a finished picture (`width` x `height`, 0x00RRGGBB, top row first)
/// at the DC's origin, as SetDIBitsToDevice would: how OpenGL's
/// SwapBuffers and DXGI's Present show a frame.
pub fn draw_frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32]) -> bool {
    draw_frame_alpha(ctx, memory, hdc, width, height, pixels, false)
}

/// [`draw_frame`] of a picture whose top byte is its alpha when `alpha`
/// (premultiplied: a DirectComposition target's): kept in a window
/// surface that keeps alpha (a glass window's, #288).
pub fn draw_frame_alpha(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32], alpha: bool) -> bool {
    if pixels.len() < (width.max(0) as usize) * (height.max(0) as usize) {
        return false;
    }
    // A colour surface: the frame's rows straight into it (a 1080p
    // video's frame, every 33 ms: #164), not pixel by pixel through
    // the raster operations.
    let reach = |dctx: &DrawCtx| {
        let (dx, dy) = dctx.pt(0, 0);
        Some(Reach::inside(Rect::sized(dx, dy, width, height)))
    };
    let copied = with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
        if target.surface.is_mono() {
            return false;
        }
        let (dx, dy) = dctx.pt(0, 0);
        copy_frame(target.surface, target.clip, dx, dy, width, height, pixels, alpha);
        true
    });
    match copied {
        Some(true) => return true,
        None => return false,
        Some(false) => {}
    }
    let mut source = Surface::new(width, height, 24);
    for (to, from) in source.pixels.iter_mut().zip(pixels) {
        *to = from & 0xFF_FFFF;
    }
    with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
        let (dx, dy) = dctx.pt(0, 0);
        let fill = dctx.fill.clone();
        let params = BlitParams {
            dest: Rect::new(dx, dy, dx + width, dy + height),
            src_x: 0,
            src_y: 0,
            src_width: width,
            src_height: height,
            rop: 0xCC,
            fill: &fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    })
    .is_some()
}

/// A frame of at least this many pixels is shown as a layer over its
/// window (`present_layer`) rather than copied into the window's surface.
pub const LAYER_PIXELS: usize = 1024 * 768;

/// Show a finished OpenGL picture (as [`draw_frame`]) as its window's
/// layer (`GlLayer`), copied with the process's lock given up (#214).
/// None when it is not one to show so (small, not a window's colour
/// surface): the caller draws it with `draw_frame`.
pub fn present_layer(ctx: &ApiContext, _memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32]) -> Option<bool> {
    let count = (width.max(0) as usize) * (height.max(0) as usize);
    if count < LAYER_PIXELS || pixels.len() < count {
        return None;
    }
    let (top, window, x, y, clip, back) = {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let window = window_of_dc(shared, hdc)?;
        let resolved = resolve(shared, hdc)?;
        let SurfaceKey::Window(top) = resolved.key else { return None };
        if shared.gdi.surfaces.get(&top).is_none_or(Surface::is_mono) {
            return None;
        }
        let (x, y) = resolved.ctx.pt(0, 0);
        // The buffer the frame before last was in (taken out: another
        // thread presenting meanwhile makes one of its own).
        let layer = shared.gdi.layers.get_mut(&top);
        let before = layer.as_ref().map(|layer| (layer.changes.now(), layer.front.clone()));
        let back = layer.and_then(|layer| layer.back.take()).unwrap_or_default();
        (top, window, x, y, resolved.clip, (back, before))
    };
    let (mut back, before) = back;
    let (mut part, mut follows) = (Rect::new(0, 0, width, height), 0);
    crate::win32::slow::rendering(ctx, || {
        back.resize(count, 0);
        copy_pixels(&mut back, &pixels[..count], 0xFF_FFFF);
        if let Some((frame, front)) = before {
            (part, follows) = (frame_part(&front, &back, width, height), frame);
        }
    });
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    // (The window may have gone meanwhile.)
    if !shared.gdi.surfaces.contains_key(&top) || shared.gui.window(window).is_none() {
        return Some(false);
    }
    let layer = shared.gdi.layers.entry(top).or_default();
    // (Another thread's frame came between: compared with an older one.)
    layer.turn(back, if layer.changes.now() == follows { part } else { Rect::new(0, 0, width, height) });
    (layer.window, layer.hosted, layer.x, layer.y, layer.width, layer.height, layer.clip) = (window, 0, x, y, width, height, clip);
    layer.alpha = false;
    layer.translucent = false;
    // (Only the layer: the desktop's copy of the window's surface stays
    // good, #277.)
    shared.gui.mark_layer_dirty();
    Some(true)
}

/// Top-level window `top`'s OpenGL layer, if it has one to show (its GL
/// window still there and visible).
pub fn shown_layer(shared: &SharedState, top: u32) -> Option<&GlLayer> {
    let layer = shared.gdi.layers.get(&top)?;
    shared.gui.window(layer.window).is_some_and(|w| w.visible).then_some(layer)
}

/// Copy pixels, only the bits `keep` (0xFF_FFFF: 0RGB, the top byte
/// cleared), in bands on the processors for a big frame.
///
/// Returns whether every pixel copied has a top byte of 0xFF (opaque, for
/// a frame with alpha).
fn copy_pixels(to: &mut [u32], from: &[u32], keep: u32) -> bool {
    let threads = crate::platform::parallel::threads();
    if threads <= 1 || to.len() < FRAME_PARALLEL_PIXELS {
        let mut all = 0xFF;
        for (d, s) in to.iter_mut().zip(from) {
            *d = s & keep;
            all &= s >> 24;
        }
        return all == 0xFF;
    }
    let opaque = std::sync::atomic::AtomicBool::new(true);
    let per = to.len().div_ceil(threads * 2);
    let parts: Vec<std::sync::Mutex<Option<&mut [u32]>>> = to.chunks_mut(per).map(|c| std::sync::Mutex::new(Some(c))).collect();
    crate::platform::parallel::run(parts.len(), &|i| {
        let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
        let _doing = std::doing("gdi frame copy");
        let mut all = 0xFF;
        for (d, s) in part.iter_mut().zip(&from[i * per..]) {
            *d = s & keep;
            all &= s >> 24;
        }
        if all != 0xFF {
            opaque.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    });
    opaque.into_inner()
}

/// Put top-level window `top`'s OpenGL layer into its surface and drop
/// it: for a call that reads the window's pixels, or draws on the GL
/// window itself (what it draws must show above the frame, as on
/// Windows).
pub fn flatten_layer(shared: &mut SharedState, top: u32) {
    let Some(layer) = shared.gdi.layers.remove(&top) else { return };
    if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
        let bounds = surface.bounds();
        layer.draw_on(surface, 0, 0, bounds);
        // (Its pixels are the surface's now, #277.)
        shared.gui.mark_dirty();
    }
}

/// [`flatten_layer`] for a DC's drawing: when the DC is the layer's own
/// window's, or reads (`reads`) its top-level window's surface.
pub(super) fn flatten_for_dc(shared: &mut SharedState, hdc: u32, reads: bool) {
    if shared.gdi.layers.is_empty() {
        return;
    }
    let Some(window) = window_of_dc(shared, hdc) else { return };
    let Some((top, _, _)) = crate::win32::user::origin_in_top(&shared.gui, window) else { return };
    // A hosted frame's window is another process's, above the one the DC
    // draws on: only reading the pixels puts it into the surface.
    if shared.gdi.layers.get(&top).is_some_and(|layer| reads || (layer.window == window && layer.hosted == 0)) {
        flatten_layer(shared, top);
    }
}

fn is_screen_dc(shared: &SharedState, hdc: u32) -> bool {
    matches!(shared.gdi.dcs.get(&hdc), Some(Dc { target: DcTarget::Screen, .. }))
}

/// A call is about to read from DC `hdc`: when it is the screen's, its
/// surface becomes the screen as shown now (#919), where it reads (#956).
/// A program that takes a screenshot with `BitBlt(memory DC, ...,
/// GetDC(0), ...)`, a magnifier or a colour picker with GetPixel read the
/// windows, not a surface nothing was drawn on. `area`: the logical
/// rectangle read, (x, y, width, height), its extents negative for a
/// StretchBlt's mirrored source; `pad`: the pixels more each side read
/// (a stretch's rounding, a negative extent's first pixel).
pub(super) fn read_screen(shared: &mut SharedState, hdc: u32, (x, y, w, h): (i32, i32, i32, i32), pad: i32) {
    if !is_screen_dc(shared, hdc) {
        return;
    }
    let Some(resolved) = resolve(shared, hdc) else { return };
    let (x0, y0) = resolved.ctx.pt(x, y);
    let (x1, y1) = resolved.ctx.pt(x.saturating_add(w), y.saturating_add(h));
    // (A mirrored DC's point is the pixel left of its mirror image's.)
    let (x0, x1) = if resolved.ctx.attrs.mirrored() { (x0.saturating_add(1), x1.saturating_add(1)) } else { (x0, x1) };
    let area = Rect::new(x0.min(x1).saturating_sub(pad), y0.min(y1).saturating_sub(pad), x0.max(x1).saturating_add(pad), y0.max(y1).saturating_add(pad));
    refresh_screen(shared, area);
}

/// The screen DC's surface becomes the screen as shown inside `area` (in
/// the screen's pixels), what the program drew on it over it: from the
/// host (whole rows) or, in the headless runner, composed (#956).
fn refresh_screen(shared: &mut SharedState, area: Rect) {
    let mut surface = std::mem::replace(&mut shared.gdi.screen, Surface::new(0, 0, 24));
    match shared.gdi.shown {
        Some(read) => {
            read(&mut surface, area.top..area.bottom);
            let rows = Rect::new(0, area.top, surface.width, area.bottom);
            shared.gdi.ink.show(&mut surface, rows);
        }
        None => {
            let (w, h) = shared.gui.screen;
            if (surface.width, surface.height, surface.bits_per_pixel) != (w, h, 24) {
                surface = Surface::new(w, h, 24);
            }
            screen::compose_area(shared, area, &mut surface, true);
        }
    }
    shared.gdi.screen = surface;
}

/// A call is about to draw on DC `hdc`: when it is the screen's, its
/// surface becomes the whole screen as shown (what it draws may read it:
/// R2_XORPEN, PATINVERT), and the copy returned is what [`drawn_on_screen`]
/// tells the drawing by (#955).
pub(super) fn draw_on_screen(shared: &mut SharedState, hdc: u32) -> Option<Surface> {
    if !is_screen_dc(shared, hdc) {
        return None;
    }
    refresh_screen(shared, Rect::new(0, 0, i32::MAX, i32::MAX));
    Some(shared.gdi.screen.clone())
}

/// A call drew on the screen DC, which was `before`: what it changed
/// shows over the screen (#955).
pub(super) fn drawn_on_screen(shared: &mut SharedState, before: Option<Surface>) {
    let Some(before) = before else { return };
    let serial = shared.gdi.ink.serial();
    shared.gdi.ink.record(&before, &shared.gdi.screen);
    if shared.gdi.ink.serial() != serial {
        shared.gui.mark_layer_dirty();
    }
}

/// Invert (XOR with white) the pixels of `rects` of the screen (screen
/// pixels, none twice), as PatBlt(DSTINVERT) on the screen DC does: they
/// show over the windows until what is under them changes, and the same
/// call again takes them off. The move/size loop's outline (#1011).
pub(crate) fn invert_on_screen(shared: &mut SharedState, rects: &[Rect]) {
    let (w, h) = shared.gui.screen;
    if rects.iter().all(|rect| rect.intersect(&Rect::new(0, 0, w, h)).is_empty()) {
        return;
    }
    refresh_screen(shared, Rect::new(0, 0, i32::MAX, i32::MAX));
    let before = shared.gdi.screen.clone();
    let surface = &mut shared.gdi.screen;
    let bounds = surface.bounds();
    let stride = surface.width.max(0) as usize;
    for rect in rects {
        let rect = rect.intersect(&bounds);
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                if let Some(pixel) = surface.pixels.get_mut(y as usize * stride + x as usize) {
                    *pixel ^= 0xFF_FFFF;
                }
            }
        }
    }
    drawn_on_screen(shared, Some(before));
}

/// Show a frame another process drew for its window `hosted`, a child of
/// our window `window` (top-level `top`), as `top`'s layer: at (`x`,
/// `y`) of `top`'s surface, inside `clip`. It stays above what this
/// process draws on `window` until the next frame (#266).
#[allow(clippy::too_many_arguments)]
///
/// With `alpha` the frame's top byte is its alpha (premultiplied): a
/// see-through window is composed with it (#288).
pub fn show_hosted(shared: &mut SharedState, top: u32, window: u32, hosted: u32, x: i32, y: i32, clip: Region, width: i32, height: i32, pixels: &[u32], alpha: bool) {
    let count = (width.max(0) as usize) * (height.max(0) as usize);
    if pixels.len() < count {
        return;
    }
    let layer = shared.gdi.layers.entry(top).or_default();
    let mut back = layer.back.take().unwrap_or_default();
    back.resize(count, 0);
    let opaque = copy_pixels(&mut back, &pixels[..count], if alpha { u32::MAX } else { 0xFF_FFFF });
    let part = frame_part(&layer.front, &back, width, height);
    layer.turn(back, part);
    (layer.window, layer.hosted, layer.x, layer.y, layer.width, layer.height, layer.clip) = (window, hosted, x, y, width, height, clip);
    layer.alpha = alpha;
    // (Opaque throughout: copied over the window as before, #338.)
    layer.translucent = alpha && !opaque;
    shared.gui.mark_layer_dirty();
}

/// Copy a `width` x `height` frame of 0RGB pixels (the top byte is
/// ignored) to (`dx`, `dy`) of a colour `surface`, inside `clip`. With
/// `alpha` the top byte is the frame's alpha (premultiplied, a
/// DirectComposition picture's): kept by a surface with an alpha byte (a
/// glass window's, #288), dropped by others.
#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_frame(surface: &mut Surface, clip: &Region, dx: i32, dy: i32, width: i32, height: i32, pixels: &[u32], alpha: bool) {
    let keep = if alpha { surface.keep() } else { 0xFF_FFFF };
    let dest = Rect::new(dx, dy, dx + width, dy + height);
    let region = clip.intersect_rect(&dest.intersect(&surface.bounds()));
    let stride = surface.width as usize;
    for band in &region.rects {
        let n = (band.right - band.left) as usize;
        for y in band.top..band.bottom {
            let at = y as usize * stride + band.left as usize;
            surface.mark_drawn(at..at + n);
        }
        let copy_row = |y: i32, row: &mut [u32]| {
            let from = ((y - dy) * width + (band.left - dx)) as usize;
            let to = band.left as usize;
            for (d, s) in row[to..to + n].iter_mut().zip(&pixels[from..from + n]) {
                *d = s & keep;
            }
        };
        let rows = (band.bottom - band.top).max(0) as usize;
        let area = &mut surface.pixels[band.top as usize * stride..band.bottom as usize * stride];
        // A video's frame (8 MB at 1080p, each SwapBuffers, with the
        // process's lock held): bands of rows on the processors (#202).
        let threads = crate::platform::parallel::threads();
        if threads <= 1 || n * rows < FRAME_PARALLEL_PIXELS {
            for (k, row) in area.chunks_mut(stride).enumerate() {
                copy_row(band.top + k as i32, row);
            }
            continue;
        }
        let per = rows.div_ceil(threads * 2).max(8);
        let parts: Vec<std::sync::Mutex<Option<&mut [u32]>>> = area.chunks_mut(per * stride).map(|c| std::sync::Mutex::new(Some(c))).collect();
        crate::platform::parallel::run(parts.len(), &|i| {
            let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
            let _doing = std::doing("gdi frame copy");
            for (k, row) in part.chunks_mut(stride).enumerate() {
                copy_row(band.top + (i * per + k) as i32, row);
            }
        });
    }
}

/// A frame of at least this many pixels is copied on several processors
/// (`copy_frame`).
const FRAME_PARALLEL_PIXELS: usize = 256 * 1024;
