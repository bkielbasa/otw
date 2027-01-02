//! A window of one process shown inside a window of another (#206).
//!
//! Firefox's GPU process draws the browser window's contents: it makes a
//! compositor window of its own, the browser process makes that window a
//! child of its browser window (`SetParent` across processes), and the
//! GPU process's DirectComposition target (or swap chain) on that child
//! shows in the browser window. The GPU process also sizes its drawing
//! by the browser window (`GetClientRect` of another process's window).
//!
//! OTW keeps each process's windows in that process, so three things are
//! kept system-wide, in [`kobj`]:
//!
//! - each process's windows' geometry ([`publish`]), for another
//!   process's `GetClientRect`, `GetWindowRect` and `IsWindowVisible`;
//! - which window of one process another process made a child of one of
//!   its own windows ([`Shared::host`]);
//! - frames a process drew for a window of another process ([`post`]):
//!   the owner copies them into its window's surface the next time one of
//!   its threads looks for messages ([`take`]), where the desktop (or a
//!   headless screenshot) shows them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::win32::{kobj, ApiContext};

/// What another process can ask of a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    /// The client area's size.
    pub client: (i32, i32),
    /// The window's rectangle on the screen (left, top, right, bottom).
    pub rect: (i32, i32, i32, i32),
    /// It and its ancestors are visible (IsWindowVisible: a minimized
    /// window is, #1855).
    pub visible: bool,
    /// Disabled (`EnableWindow(FALSE)` / `WS_DISABLED`): another process's
    /// `IsWindowEnabled` reads it (#3082).
    pub disabled: bool,
    /// A child window (not top-level): it has no display affinity and no
    /// DWM frame bounds (#2042, #2074).
    pub child: bool,
    /// DWMWA_EXTENDED_FRAME_BOUNDS of a top-level window, on the screen
    /// (`user::extended_frame_bounds`, #2074).
    pub frame: (i32, i32, i32, i32),
    /// What SetWindowDisplayAffinity gave it (#2042): another process's
    /// GetWindowDisplayAffinity reads it.
    pub affinity: u32,
    /// The corners of the top-level window it is in or is
    /// (`user::top_corners`): another process's file dialog comes up by
    /// them (#2464).
    pub top: ((i32, i32), (i32, i32)),
}

/// A picture for a window of another process: `width` x `height` 0RGB
/// pixels at (`x`, `y`) of `target`'s client area, drawn for `source`
/// (the other process's window, a child of `target`, or `target` itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub target: u32,
    pub source: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
    /// The top byte of `pixels` is their alpha, premultiplied (a
    /// DirectComposition picture): a see-through window shows what is
    /// behind it through them (#288).
    pub alpha: bool,
}

/// The system-wide part (in [`kobj::Kernel`]).
#[derive(Debug, Default)]
pub struct Shared {
    /// Windows' geometry, with the process that published it.
    geometry: HashMap<u32, (u32, Geometry)>,
    /// A window of one process made a child of another process's window:
    /// child, parent.
    hosts: HashMap<u32, u32>,
    /// Frames for each process's windows, newest per place.
    frames: HashMap<u32, Vec<Frame>>,
    /// Child windows' parents in their own process, with that process:
    /// noted as they are made, their geometry is only when asked for.
    parents: HashMap<u32, (u32, u32)>,
}

/// Frames waiting in [`Shared`] (none: [`take`] has nothing to look at).
static FRAMES: AtomicUsize = AtomicUsize::new(0);
/// Another process asked for the geometry of a child window: every
/// process publishes all its windows, not only its top-level ones.
static ALL_WINDOWS: AtomicBool = AtomicBool::new(false);

impl Shared {
    /// `pid`'s windows now (its earlier ones are forgotten).
    pub fn publish(&mut self, pid: u32, windows: &[(u32, Geometry)]) {
        self.geometry.retain(|_, (owner, _)| *owner != pid);
        for &(hwnd, geometry) in windows {
            self.geometry.insert(hwnd, (pid, geometry));
        }
    }

    pub fn geometry(&self, hwnd: u32) -> Option<Geometry> {
        self.geometry.get(&hwnd).map(|&(_, g)| g)
    }

    /// Process `pid`'s window `child` is a child of its window `parent`
    /// (0: of none).
    pub fn note_parent(&mut self, pid: u32, child: u32, parent: u32) {
        if parent == 0 {
            self.parents.remove(&child);
        } else {
            self.parents.insert(child, (pid, parent));
        }
    }

    /// The corners of the top-level window `hwnd` is in or is
    /// ([`Geometry::top`]), of a child window by its parents' geometry
    /// while its own was not asked for.
    pub fn top_corners(&self, hwnd: u32) -> Option<((i32, i32), (i32, i32))> {
        let mut at = hwnd;
        for _ in 0..32 {
            if let Some(geometry) = self.geometry(at) {
                return Some(geometry.top);
            }
            at = self.parents.get(&at)?.1;
        }
        None
    }

    /// The top-level window `hwnd` is in or is.
    pub fn root(&self, hwnd: u32) -> u32 {
        let mut at = hwnd;
        for _ in 0..32 {
            match self.parents.get(&at) {
                Some(&(_, parent)) => at = parent,
                None => break,
            }
        }
        at
    }

    /// `parent`'s process made `child` (another process's window) its
    /// child; parent 0 ends it.
    pub fn host(&mut self, child: u32, parent: u32) {
        if parent == 0 {
            self.hosts.remove(&child);
        } else {
            self.hosts.insert(child, parent);
        }
    }

    /// The window of another process `child` was made a child of.
    pub fn host_of(&self, child: u32) -> Option<u32> {
        self.hosts.get(&child).copied()
    }

    /// A frame for `pid`'s window: it replaces one waiting for the same
    /// place.
    pub fn post(&mut self, pid: u32, frame: Frame) {
        let list = self.frames.entry(pid).or_default();
        let before = list.len();
        list.retain(|f| (f.target, f.x, f.y) != (frame.target, frame.x, frame.y));
        FRAMES.fetch_sub(before - list.len(), Ordering::SeqCst);
        list.push(frame);
        FRAMES.fetch_add(1, Ordering::SeqCst);
    }

    /// The frames waiting for `pid`'s windows.
    pub fn take(&mut self, pid: u32) -> Vec<Frame> {
        let list = self.frames.remove(&pid).unwrap_or_default();
        FRAMES.fetch_sub(list.len(), Ordering::SeqCst);
        list
    }

    /// A window was destroyed.
    pub fn window_gone(&mut self, hwnd: u32) {
        self.geometry.remove(&hwnd);
        self.parents.remove(&hwnd);
        self.hosts.retain(|child, parent| *child != hwnd && *parent != hwnd);
    }

    /// A process ended: its windows, and frames for them, go.
    pub fn process_ended(&mut self, pid: u32) {
        let gone: Vec<u32> = self.geometry.iter().filter(|(_, (owner, _))| *owner == pid).map(|(hwnd, _)| *hwnd).collect();
        for hwnd in gone {
            self.window_gone(hwnd);
        }
        self.parents.retain(|_, (owner, _)| *owner != pid);
        drop(self.take(pid));
    }
}

/// Another process's window's geometry, as its process last published
/// it. Asking for a child window has every process publish all of its.
pub fn geometry_of(hwnd: u32) -> Option<Geometry> {
    let found = kobj::with(|k| k.embed.geometry(hwnd));
    if found.is_none() && !ALL_WINDOWS.swap(true, Ordering::SeqCst) {
        if let Some(pid) = kobj::window_process(hwnd) {
            kobj::with(|k| k.wake_messages(pid));
        }
    }
    found
}

/// The corners of the top-level window that `hwnd`, another process's
/// window, is in or is (`user::top_corners`), as that process last
/// published them (None: no such window, or one of ours).
pub fn foreign_top_corners(ctx: &ApiContext, hwnd: u32) -> Option<((i32, i32), (i32, i32))> {
    crate::win32::xmsg::other_process(ctx, hwnd)?;
    kobj::with(|k| k.embed.top_corners(hwnd))
}

/// The geometry of this process's windows: the top-level ones, or all.
pub fn geometry_list(gui: &crate::win32::GuiState, all: bool) -> Vec<(u32, Geometry)> {
    use crate::win32::user::{client_size, extended_frame_bounds, is_window_visible, window_screen_rect, WS_CHILD};
    gui.windows
        .iter()
        .filter(|w| all || w.parent == 0 || w.style & WS_CHILD == 0)
        .map(|w| {
            let r = window_screen_rect(gui, w.hwnd);
            let child = w.parent != 0 && w.style & WS_CHILD != 0;
            let f = if child { r } else { extended_frame_bounds(gui, w) };
            let geometry = Geometry {
                client: client_size(w),
                rect: (r.left, r.top, r.right, r.bottom),
                visible: is_window_visible(gui, w.hwnd),
                disabled: w.disabled,
                child,
                frame: (f.left, f.top, f.right, f.bottom),
                affinity: w.display_affinity,
                top: crate::win32::user::top_corners(gui, w.hwnd).unwrap_or_default(),
            };
            (w.hwnd, geometry)
        })
        .collect()
}

/// Publish this process's windows' geometry when it changed.
pub fn publish(ctx: &ApiContext) {
    let all = ALL_WINDOWS.load(Ordering::Relaxed);
    let (pid, list) = {
        let shared = ctx.shared.borrow();
        let list = geometry_list(&shared.gui, all);
        if list == shared.gui.published {
            return;
        }
        (shared.pid, list)
    };
    kobj::with(|k| k.embed.publish(pid, &list));
    ctx.shared.borrow_mut().gui.published = list;
}

/// Where a frame this process drew for its window `hwnd` goes instead
/// when that window shows in another process's: (that process, its
/// window, our window's place in its client area).
pub fn hosted(ctx: &ApiContext, hwnd: u32) -> Option<(u32, u32, i32, i32)> {
    let me = ctx.shared.borrow().pid;
    let (parent, owner) = kobj::with(|k| {
        let parent = k.embed.host_of(hwnd)?;
        Some((parent, k.window_process(parent)?))
    })?;
    if owner == me {
        return None;
    }
    let (x, y) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.x, w.y));
    Some((owner, parent, x, y))
}

/// Where a picture drawn for `hwnd` (a swap chain's or a composition
/// target's window) shows when that is not here: another process's
/// window, or one of ours that another process hosts. (process, its
/// window, place in that window's client area).
pub fn route(ctx: &ApiContext, hwnd: u32) -> Option<(u32, u32, i32, i32)> {
    if let Some(pid) = crate::win32::xmsg::other_process(ctx, hwnd) {
        return Some((pid, hwnd, 0, 0));
    }
    hosted(ctx, hwnd)
}

/// Another process's window `child` is now a child of our window
/// `parent` (0: of none of ours).
pub fn set_host(child: u32, parent: u32) {
    kobj::with(|k| {
        if k.embed.host_of(child) != Some(parent) {
            wake_hosts_of(k, |_, c| c == child);
        }
        k.embed.host(child, parent);
    });
}

/// Window `hwnd` was destroyed: a process that showed it in a window of
/// its own drops what it drew there now, not when its thread next looks
/// for messages for some other reason (#2374).
pub fn window_gone(k: &mut kobj::Kernel, hwnd: u32) {
    wake_hosts_of(k, |_, child| child == hwnd);
    k.embed.window_gone(hwnd);
}

/// Process `pid` ended (its windows still in the kernel's list): the
/// same for each of its windows shown in another process's.
pub fn process_ended(k: &mut kobj::Kernel, pid: u32) {
    wake_hosts_of(k, |k, child| k.window_process(child) == Some(pid));
    k.embed.process_ended(pid);
}

/// Wake the message waits of the processes whose windows show those
/// windows of other processes that `child` names: they look at what
/// they still show ([`take`]).
fn wake_hosts_of(k: &mut kobj::Kernel, child: impl Fn(&kobj::Kernel, u32) -> bool) {
    let seen: &kobj::Kernel = k;
    let owners: Vec<u32> = seen.embed.hosts.iter().filter(|(c, _)| child(seen, **c)).filter_map(|(_, &parent)| seen.window_process(parent)).collect();
    for pid in owners {
        k.wake_messages(pid);
    }
}

/// Send a frame to `pid`'s window, and wake that process to show it.
pub fn post(pid: u32, frame: Frame) {
    kobj::with(|k| {
        k.embed.post(pid, frame);
        k.wake_messages(pid);
    });
}

/// Show the frames other processes drew for this process's windows: each
/// into its window's surface, clipped to the window as a DC on it is.
/// Returns whether there were any.
pub fn take(ctx: &ApiContext) -> bool {
    publish(ctx);
    let gone = forget_unhosted(ctx);
    if FRAMES.load(Ordering::SeqCst) == 0 {
        return gone;
    }
    let me = ctx.shared.borrow().pid;
    let frames = kobj::with(|k| k.embed.take(me));
    if frames.is_empty() {
        return false;
    }
    let trace = std::env::var_os("OTW_TRACE_EMBED").is_some();
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    for frame in frames {
        if frame.pixels.len() < (frame.width.max(0) * frame.height.max(0)) as usize {
            continue;
        }
        let Some((top, ox, oy, mut clip)) = crate::win32::user::dc_geometry(&shared.gui, frame.target, true) else { continue };
        crate::win32::user::ensure_surface(shared, top);
        if trace {
            let visible = crate::win32::user::is_visible_chain(&shared.gui, frame.target);
            eprintln!(
                "[embed] process {me:#x}: frame {}x{} of {:#x} at {},{} of {:#x} (visible {visible}), first pixel {:#x}",
                frame.width, frame.height, frame.source, frame.x, frame.y, frame.target, frame.pixels.first().copied().unwrap_or(0)
            );
        }
        if frame.source == frame.target {
            // Another process drew our window itself (a swap chain for
            // it): its picture is the window's own.
            let Some(surface) = shared.gdi.surfaces.get_mut(&top) else { continue };
            crate::win32::gdi::copy_frame(surface, &clip, ox + frame.x, oy + frame.y, frame.width, frame.height, &frame.pixels, frame.alpha);
            shared.gui.mark_dirty();
        } else {
            // A child window of another process: above what this process
            // draws on `target`, and kept while `target` is hidden, for
            // when it shows (a frame that came while a popup was not yet
            // shown, or that the popup's own WM_PAINT drew over, was lost
            // before: Firefox's panels stayed black, #266).
            if clip.is_empty() {
                if let Some(window) = shared.gui.window(frame.target) {
                    let (w, h) = crate::win32::user::client_size(window);
                    clip = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::sized(ox, oy, w, h));
                }
            }
            // (A layer: show_hosted tells the desktop.)
            crate::win32::gdi::show_hosted(shared, top, frame.target, frame.source, ox + frame.x, oy + frame.y, clip, frame.width, frame.height, &frame.pixels, frame.alpha);
        }
    }
    true
}

/// The DCs this process got of other processes' windows (#2130).
///
/// Chromium's GPU process draws a browser window without GPU compositing
/// (SoftwareOutputDeviceWinDirect) with `GetDC` of that window, which is
/// the browser process's, a `BitBlt` of the frame's damage from its DIB
/// and `ReleaseDC`. Such a DC draws on a bitmap of this process the
/// window's client size, kept for the window from one DC to the next;
/// what was drawn on it goes to the window's process as a frame when the
/// DC is released.
#[derive(Debug, Default)]
pub struct ForeignDcs {
    /// By HDC: the window it draws on, and that window's process.
    dcs: HashMap<u32, (u32, u32)>,
    /// By window: the bitmap that keeps what was drawn on it.
    bitmaps: HashMap<u32, u32>,
}

/// The top byte a kept bitmap's pixels have while a DC is out: a window's
/// surface keeps none (drawing writes 0 there), so a pixel without it was
/// drawn on through the DC.
const UNDRAWN: u32 = 0xFF00_0000;

/// GetDC (or GetDCEx without DCX_WINDOW) of `hwnd`, another process's
/// window: a DC on the window's kept bitmap. None: `hwnd` is no other
/// process's window, or its size is not known.
pub fn foreign_dc(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    use crate::win32::gdi::{Bitmap, DcTarget, GdiObject};
    let pid = crate::win32::xmsg::other_process(ctx, hwnd)?;
    let (width, height) = geometry_of(hwnd)?.client;
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let kept = shared.ext.get_mut::<ForeignDcs>().bitmaps.get(&hwnd).copied();
    let same_size = |object: Option<&GdiObject>| matches!(object, Some(GdiObject::Bitmap(b)) if (b.surface.width, b.surface.height) == (width.max(1), height.max(1)));
    let bitmap = match kept {
        Some(bitmap) if same_size(shared.gdi.objects.get(&bitmap)) => bitmap,
        _ => {
            if let Some(old) = kept {
                shared.gdi.objects.remove(&old);
            }
            let mut surface = crate::win32::gfx::Surface::try_new(width.max(1), height.max(1), 32)?;
            surface.alpha = false;
            let bitmap = shared.gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            shared.ext.get_mut::<ForeignDcs>().bitmaps.insert(hwnd, bitmap);
            bitmap
        }
    };
    if let Some(GdiObject::Bitmap(b)) = shared.gdi.objects.get_mut(&bitmap) {
        for pixel in &mut b.surface.pixels {
            *pixel |= UNDRAWN;
        }
    }
    let hdc = shared.gdi.new_dc(DcTarget::Memory);
    if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
        dc.attrs.bitmap = bitmap;
    }
    shared.ext.get_mut::<ForeignDcs>().dcs.insert(hdc, (hwnd, pid));
    Some(hdc)
}

/// ReleaseDC of a DC [`foreign_dc`] gave: what was drawn through it goes
/// to its window's process. False: `hdc` is not such a DC.
pub fn release_foreign_dc(ctx: &ApiContext, hdc: u32) -> bool {
    let (frame, pid) = {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let Some((hwnd, pid)) = shared.ext.get_mut::<ForeignDcs>().dcs.remove(&hdc) else { return false };
        shared.gdi.dcs.remove(&hdc);
        let bitmap = shared.ext.get_mut::<ForeignDcs>().bitmaps.get(&hwnd).copied();
        let frame = match bitmap.and_then(|b| shared.gdi.objects.get(&b)) {
            Some(crate::win32::gdi::GdiObject::Bitmap(b)) => drawn_frame(&b.surface, hwnd),
            _ => None,
        };
        (frame, pid)
    };
    if let Some(frame) = frame {
        post(pid, frame);
    }
    true
}

/// The part of `surface` drawn on since its pixels were marked
/// [`UNDRAWN`] (the rectangle around every drawn pixel; the others in it
/// as they were), as a frame for `hwnd`'s client area. None: nothing was
/// drawn.
pub fn drawn_frame(surface: &crate::win32::gfx::Surface, hwnd: u32) -> Option<Frame> {
    let width = surface.width.max(0) as usize;
    let (mut left, mut top, mut right, mut bottom) = (usize::MAX, usize::MAX, 0, 0);
    for (i, pixel) in surface.pixels.iter().enumerate() {
        if pixel & UNDRAWN == 0 {
            let (x, y) = (i % width, i / width);
            left = left.min(x);
            right = right.max(x + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
    }
    if left >= right {
        return None;
    }
    let pixels = (top..bottom).flat_map(|y| surface.pixels[y * width + left..y * width + right].iter().map(|p| p & 0xFF_FFFF)).collect();
    Some(Frame { target: hwnd, source: hwnd, x: left as i32, y: top as i32, width: (right - left) as i32, height: (bottom - top) as i32, pixels, alpha: false })
}

/// Drop the layers of frames other processes drew for windows that are
/// no longer children of ours (given back, destroyed, their process
/// ended). Returns whether any went.
fn forget_unhosted(ctx: &ApiContext) -> bool {
    let hosted: Vec<(u32, u32, u32)> = ctx.shared.borrow().gdi.layers.iter().filter(|(_, l)| l.hosted != 0).map(|(&top, l)| (top, l.hosted, l.window)).collect();
    if hosted.is_empty() {
        return false;
    }
    let gone: Vec<u32> = kobj::with(|k| hosted.iter().filter(|(_, child, parent)| k.embed.host_of(*child) != Some(*parent) || k.window_process(*child).is_none()).map(|(top, _, _)| *top).collect());
    if gone.is_empty() {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    for top in gone {
        shared.gdi.layers.remove(&top);
    }
    shared.gui.mark_dirty();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(target: u32, x: i32, value: u32) -> Frame {
        Frame { target, source: target, x, y: 0, width: 1, height: 1, pixels: vec![value], alpha: false }
    }

    #[test]
    fn a_newer_frame_for_the_same_place_replaces_the_waiting_one() {
        let mut shared = Shared::default();
        shared.post(7, frame(0x10, 0, 1));
        shared.post(7, frame(0x10, 5, 2));
        shared.post(7, frame(0x10, 0, 3));
        shared.post(8, frame(0x20, 0, 4));
        let taken = shared.take(7);
        assert_eq!(taken.iter().map(|f| f.pixels[0]).collect::<Vec<_>>(), [2, 3]);
        assert!(shared.take(7).is_empty());
        assert_eq!(shared.take(8).len(), 1);
    }

    #[test]
    fn a_process_publishes_its_own_windows_only() {
        let mut shared = Shared::default();
        let g = |w| Geometry { client: (w, 10), rect: (0, 0, w, 10), visible: true, ..Default::default() };
        shared.publish(1, &[(0x10, g(100)), (0x11, g(50))]);
        shared.publish(2, &[(0x20, g(30))]);
        shared.publish(1, &[(0x10, g(120))]);
        assert_eq!(shared.geometry(0x10).map(|g| g.client), Some((120, 10)));
        assert_eq!(shared.geometry(0x11), None);
        assert_eq!(shared.geometry(0x20).map(|g| g.client), Some((30, 10)));
    }

    /// #2374: the process that shows another's window is asleep for
    /// messages when that window goes from it, is destroyed, or ends with
    /// its process: it is woken to drop what it showed. (A park of no time
    /// tells whether a wake came.)
    #[test]
    fn a_window_that_goes_from_its_host_wakes_the_hosts_message_waits() {
        type Goes = fn(u32, u32);
        let ways: [(&str, Goes); 3] = [
            ("given back", |_, child| set_host(child, 0)),
            ("destroyed", |_, child| kobj::remove_window(child)),
            ("its process ended", |pid, _| {
                kobj::with(|k| k.end(pid, 0));
            }),
        ];
        for (what, goes) in ways {
            let (host, drawer) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
            let (parent, child) = (0x4000_0000 | host, 0x4000_0000 | drawer);
            kobj::with(|k| {
                k.add_window(parent, host);
                k.add_window(child, drawer);
            });
            let _interest = kobj::interest(host, &[kobj::KEY_MESSAGES]);
            let woken = || kobj::park(core::time::Duration::ZERO);
            set_host(child, parent);
            // Another window of that process, shown nowhere here.
            kobj::with(|k| k.add_window(0x2000_0000 | drawer, drawer));
            kobj::remove_window(0x2000_0000 | drawer);
            assert!(!woken(), "{what}: nothing went yet");
            goes(drawer, child);
            assert!(woken(), "{what}: no wake");
            kobj::with(|k| {
                k.end(drawer, 0);
                k.end(host, 0);
            });
        }
    }

    #[test]
    fn a_hosted_window_forgets_its_host_when_either_goes() {
        let mut shared = Shared::default();
        shared.host(0x200001, 0x100001);
        assert_eq!(shared.host_of(0x200001), Some(0x100001));
        shared.window_gone(0x100001);
        assert_eq!(shared.host_of(0x200001), None);
        shared.host(0x200001, 0x100002);
        shared.host(0x200001, 0);
        assert_eq!(shared.host_of(0x200001), None);
    }
}
