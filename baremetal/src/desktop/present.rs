//! What is on the screen, and how a frame gets there (#1770): the copy of
//! the framebuffer's pixels the desktop keeps (so that it never reads the
//! framebuffer, which is write-combining memory), and the rows of a frame
//! that changed copied to both. A frame of which only a part was composed
//! again ([`ScreenCopy::show_within`]) is compared only there. The
//! framebuffer is a pointer: the kernel's mapping of it, or a test's
//! vector.

use alloc::vec;
use alloc::vec::Vec;

use otw_vm::win32::cursor::{Pointer, Shape};
use otw_vm::win32::gdi::duplicate::{self, Changed, Feed};
use otw_vm::win32::gfx::{Rect, Region, Surface};

use super::frames;

/// The pixels on the screen (without the pointer) as the framebuffer has
/// them, `width` to a row: the desktop's [`ScreenCopy`] writes them, and a
/// program reading from the screen DC reads them ([`read_shown`], #919).
/// Never held while waiting for a program's lock.
pub struct Shown {
    pub width: usize,
    pub height: usize,
    pub bgr: bool,
    pub pixels: Vec<u32>,
    /// Where the framebuffer is mapped (the About page reads its
    /// mapping's memory type, #1770).
    pub framebuffer: usize,
    /// What each frame changed, for the programs that duplicate the
    /// screen (#2754).
    pub feed: Feed,
}

pub static SHOWN: otw_vm::platform::sync::Mutex<Shown> =
    otw_vm::platform::sync::Mutex::new(Shown { width: 0, height: 0, bgr: true, pixels: Vec::new(), framebuffer: 0, feed: Feed::new() });

/// The screen for a program's desktop duplication (`duplicate::Host`),
/// called on its thread with its lock, as [`read_shown`] is.
fn duplicated(f: &mut dyn FnMut(duplicate::Screen<'_>)) {
    let shown = SHOWN.lock().unwrap();
    f(duplicate::Screen { feed: &shown.feed, width: shown.width, height: shown.height, bgr: shown.bgr, pixels: &shown.pixels });
}

/// The screen as shown, for a program's reads from the screen DC
/// (`GdiState::shown`): `surface` becomes the screen's size and gets its
/// pixels of `rows` as 0x00RRGGBB. Called on the program's thread, with
/// its lock.
pub fn read_shown(surface: &mut Surface, rows: core::ops::Range<i32>) {
    let shown = SHOWN.lock().unwrap();
    // (0xFF00_0000 before the first frame: black.)
    otw_vm::win32::gdi::screen::shown_rows(surface, rows, (shown.width, shown.height), shown.bgr, &shown.pixels);
}

/// What showing a frame did: the row parts that differed, the pixels sent
/// to the framebuffer for them, and the pixels of the frame compared with
/// the screen's to find them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub rows: usize,
    pub pixels: usize,
    pub compared: usize,
    /// The pointer was drawn again: it moved, or what is under it changed.
    pub pointer: bool,
}

/// What is on the screen (without the pointer), so that a frame writes only
/// the rows that changed, and the pointer moves without a frame. Its copy
/// of the pixels is [`SHOWN`]'s.
pub struct ScreenCopy {
    framebuffer: *mut u32,
    width: usize,
    height: usize,
    stride: usize,
    bgr: bool,
    row: Vec<u32>,
    pointer: (i32, i32),
    pub pointer_now: Pointer,
    /// Night light's warming at scan-out (#551): None when off.
    tint: Option<otw_vm::shell::night::Tint>,
    /// What the frame being shown changed so far.
    changed: Changed,
    /// What captures leave out of the next frame, and whether nobody may
    /// capture it ([`cover`](Self::cover)).
    masked: Region,
    secure: bool,
}

impl ScreenCopy {
    /// A screen of `width` x `height` pixels whose rows are `stride`
    /// pixels apart at `framebuffer`, blue first (`bgr`) or red.
    pub fn new(framebuffer: *mut u32, width: usize, height: usize, stride: usize, bgr: bool) -> Self {
        // Nothing matches: the first frame is written whole.
        let mut shown = SHOWN.lock().unwrap();
        let mut feed = core::mem::take(&mut shown.feed);
        feed.restart();
        *shown = Shown { width, height, bgr, pixels: vec![0xFF00_0000; width * height], framebuffer: framebuffer as usize, feed };
        drop(shown);
        duplicate::set_host(duplicated);
        Self {
            framebuffer,
            width,
            height,
            stride,
            bgr,
            row: vec![0; width],
            pointer: (-100, -100),
            pointer_now: Shape::Arrow.into(),
            tint: None,
            changed: Changed::new(),
            masked: Region::empty(),
            secure: false,
        }
    }

    /// The next frame shown has `masked` black in captures of it, and with
    /// `secure` (the log-on and the elevation screen) nobody may capture
    /// it. It holds from that frame on, together with its pixels: no
    /// capture sees what is to be hidden for a moment.
    pub fn cover(&mut self, masked: Region, secure: bool) {
        (self.masked, self.secure) = (masked, secure);
    }

    /// The frame is on the screen but for the pointer, which is drawn again
    /// where it moved or the frame went over it, else left alone (it does
    /// not flicker over an animation elsewhere, #2995). Whether it was.
    fn finish(&mut self, shown: &mut Shown, pointer: (i32, i32), shape: Pointer) -> bool {
        let now = otw_vm::win32::clock::uptime_us();
        let changed = core::mem::take(&mut self.changed);
        let (left, top, right, bottom) = self.pointer_now.bounds(self.pointer);
        let again = pointer != self.pointer || shape != self.pointer_now || changed.touches(&Rect::new(left, top, right, bottom));
        shown.feed.frame(changed, self.masked.clone(), self.secure, now);
        shown.feed.pointer(&shape, pointer, now);
        if again {
            self.move_pointer_over(&shown.pixels, pointer, shape);
        }
        again
    }

    /// Night light's strength on the screen (0: off).
    pub fn night(&self) -> u8 {
        self.tint.as_ref().map_or(0, |t| t.strength)
    }

    /// Night light at `strength` (0: off): when it changed, the whole
    /// screen is sent again through the new warming, from the untinted
    /// copy ([`SHOWN`], which stays as it is).
    pub fn set_night(&mut self, strength: u8, pointer: (i32, i32), shape: Pointer) {
        if self.night() == strength {
            return;
        }
        self.tint = (strength > 0).then(|| otw_vm::shell::night::Tint::new(strength));
        let shown = SHOWN.lock().unwrap();
        for y in 0..self.height {
            self.write_row(&shown.pixels, y, 0, self.width);
        }
        self.move_pointer_over(&shown.pixels, pointer, shape);
    }

    /// Columns `x0..x1` of row `y` of `frame`: the part of them that
    /// differs from the screen's goes to the copy and the framebuffer (a
    /// window dragged: its width, not the screen's, #1770).
    fn send(&mut self, shown: &mut [u32], frame: &Surface, y: usize, x0: usize, x1: usize, sent: &mut Sent) {
        let n = x1 - x0;
        let source = &frame.pixels[y * frame.width as usize + x0..][..n];
        // The frame is 0x00RRGGBB: as it is for a BGR screen, swapped for
        // RGB.
        if !self.bgr {
            for (target, &p) in self.row.iter_mut().zip(source) {
                *target = (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF);
            }
        }
        let new = if self.bgr { source } else { &self.row[..n] };
        let copy = &mut shown[y * self.width + x0..][..n];
        sent.compared += n;
        let Some((a, b)) = frames::changed_span(new, copy) else { return };
        copy[a..b].copy_from_slice(&new[a..b]);
        self.write_row(shown, y, x0 + a, x0 + b);
        self.changed.row(y, x0 + a, x0 + b);
        sent.rows += 1;
        sent.pixels += b - a;
    }

    /// Show `frame`, all of it compared with the screen.
    pub fn show(&mut self, frame: &Surface, pointer: (i32, i32), shape: Pointer) -> Sent {
        let width = self.width.min(frame.width as usize);
        let mut sent = Sent::default();
        let mut shown = SHOWN.lock().unwrap();
        for y in 0..self.height.min(frame.height as usize) {
            self.send(&mut shown.pixels, frame, y, 0, width, &mut sent);
        }
        // The rows under the old pointer may not have changed: restore them.
        sent.pointer = self.finish(&mut shown, pointer, shape);
        sent
    }

    /// Show `frame`, of which only `within` was composed again since the
    /// last one: the rest is on the screen already and is not looked at.
    pub fn show_within(&mut self, frame: &Surface, within: &Region, pointer: (i32, i32), shape: Pointer) -> Sent {
        let screen = Rect::new(0, 0, self.width.min(frame.width as usize) as i32, self.height.min(frame.height as usize) as i32);
        let mut sent = Sent::default();
        let mut shown = SHOWN.lock().unwrap();
        for rect in &within.rects {
            let rect = rect.intersect(&screen);
            if rect.is_empty() {
                continue;
            }
            for y in rect.top..rect.bottom {
                self.send(&mut shown.pixels, frame, y as usize, rect.left as usize, rect.right as usize, &mut sent);
            }
        }
        sent.pointer = self.finish(&mut shown, pointer, shape);
        sent
    }

    /// Show only `rect` of `frame` (a caret's blink, #647), and the
    /// pointer over it.
    pub fn show_rect(&mut self, frame: &Surface, rect: Rect, pointer: (i32, i32), shape: Pointer) {
        let x0 = rect.left.clamp(0, self.width.min(frame.width as usize) as i32) as usize;
        let x1 = rect.right.clamp(0, self.width.min(frame.width as usize) as i32) as usize;
        let mut shown = SHOWN.lock().unwrap();
        if x1 > x0 {
            for y in rect.top.max(0) as usize..(rect.bottom.max(0) as usize).min(self.height).min(frame.height as usize) {
                let source = &frame.pixels[y * frame.width as usize + x0..][..x1 - x0];
                let copy = &mut shown.pixels[y * self.width + x0..][..x1 - x0];
                if self.bgr {
                    copy.copy_from_slice(source);
                } else {
                    for (target, &p) in copy.iter_mut().zip(source) {
                        *target = (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF);
                    }
                }
                self.write_row(&shown.pixels, y, x0, x1);
                self.changed.row(y, x0, x1);
            }
        }
        self.finish(&mut shown, pointer, shape);
    }

    /// Put back what was under the pointer and draw it at `pointer` with
    /// `shape`.
    pub fn move_pointer(&mut self, pointer: (i32, i32), shape: Pointer) {
        let mut shown = SHOWN.lock().unwrap();
        // (No frame: what the last one's captures leave out stays.)
        shown.feed.pointer(&shape, pointer, otw_vm::win32::clock::uptime_us());
        self.move_pointer_over(&shown.pixels, pointer, shape);
    }

    /// [`move_pointer`](Self::move_pointer) over the screen's `pixels`
    /// ([`SHOWN`]'s, which the caller holds).
    fn move_pointer_over(&mut self, pixels: &[u32], pointer: (i32, i32), shape: Pointer) {
        self.restore_pointer_area(pixels);
        self.pointer = pointer;
        self.pointer_now = shape;
        self.draw_pointer(pixels);
    }

    /// A row's pixels `x0..x1` to the framebuffer, copied as one run (the
    /// memory is write-combining: runs go out a cache line at a time).
    fn write_row(&self, pixels: &[u32], y: usize, x0: usize, x1: usize) {
        debug_assert!(y * self.width + x1 <= pixels.len());
        if let Some(tint) = &self.tint {
            // Warmed on the way: the pixels themselves stay untinted.
            let source = &pixels[y * self.width + x0..y * self.width + x1];
            for (i, &p) in source.iter().enumerate() {
                unsafe { *self.framebuffer.add(y * self.stride + x0 + i) = tint.pixel(p, self.bgr) };
            }
            return;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(pixels.as_ptr().add(y * self.width + x0), self.framebuffer.add(y * self.stride + x0), x1 - x0);
        }
    }

    fn restore_pointer_area(&self, pixels: &[u32]) {
        let (x0, y0, x1, y1) = self.pointer_now.bounds(self.pointer);
        let x0 = x0.clamp(0, self.width as i32) as usize;
        let x1 = x1.clamp(0, self.width as i32) as usize;
        for y in y0.max(0)..y1.min(self.height as i32) {
            if x1 > x0 {
                self.write_row(pixels, y as usize, x0, x1);
            }
        }
    }

    fn draw_pointer(&self, pixels: &[u32]) {
        let (width, height) = (self.width as i32, self.height as i32);
        // The screen's pixels are 0x00RRGGBB on a BGR screen, swapped on
        // an RGB one: the pointer's images (a drag image's colours, a
        // program's cursor) are drawn over them as 0x00RRGGBB.
        let swap = |p: u32| if self.bgr { p } else { (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF) };
        let below = |x: i32, y: i32| {
            if x >= 0 && x < width && y >= 0 && y < height {
                swap(pixels[y as usize * self.width + x as usize])
            } else {
                0
            }
        };
        self.pointer_now.draw(self.pointer, below, |x, y, colour| {
            if x >= 0 && x < width && y >= 0 && y < height {
                let pixel = match &self.tint {
                    Some(tint) => tint.pixel(swap(colour), self.bgr),
                    None => swap(colour),
                };
                unsafe { *self.framebuffer.add(y as usize * self.stride + x as usize) = pixel };
            }
        });
    }
}
