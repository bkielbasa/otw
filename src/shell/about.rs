//! The About page of the Settings window: OTW's version and what the
//! computer has (processor, memory, disks, network, the screen), as the
//! host reports it ([`Facts`]), read again each time the page is shown.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use super::{fit, wrap, Key};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// The host's description of the computer: (what, value) rows.
pub type Facts = Box<dyn Fn() -> Vec<(String, String)>>;

const ROW: i32 = 22;
const LABEL: i32 = 120;

/// OTW's version, as the page shows it.
pub fn version() -> String {
    format!("OTW {}", crate::update::VERSION)
}

/// "1.5 GiB", "512 MiB": a size in bytes for people.
pub fn size_text(bytes: u64) -> String {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    if bytes >= GIB {
        let tenths = bytes * 10 / GIB;
        if tenths % 10 == 0 {
            format!("{} GiB", tenths / 10)
        } else {
            format!("{}.{} GiB", tenths / 10, tenths % 10)
        }
    } else {
        format!("{} MiB", bytes / MIB)
    }
}

/// A line of text on the page.
const LINE: i32 = ROW - 6;
/// The scroll bar's width, in the page's right margin.
const BAR: i32 = 8;

/// The About page. Its rows can be more than the window shows (a long
/// Display or Network row, a small window, a large scale): the page then
/// scrolls (#1843), by the wheel, Up and Down (a line), Page Up and Page
/// Down (a page), Home and End, and a press on its scroll bar's track
/// above or below the thumb (a page), so that every row can be read.
pub struct Page {
    pub rect: Rect,
    pub rows: Vec<(String, String)>,
    /// How far down the page is scrolled, in pixels.
    pub scroll: i32,
}

impl Page {
    pub fn new(rect: Rect, rows: Vec<(String, String)>) -> Self {
        Self { rect, rows, scroll: 0 }
    }

    /// The lines a row's value takes (long values wrap).
    fn value_lines(&self, value: &str) -> Vec<String> {
        let width = self.rect.width() - 36 - LABEL;
        value.split('\n').flat_map(|line| wrap(line, width.max(40))).collect()
    }

    /// Where row `index` starts on the page, not scrolled.
    fn row_start(&self, index: usize) -> i32 {
        let mut y = self.rect.top + 14 + 60;
        for (_, value) in self.rows.iter().take(index) {
            y += self.value_lines(value).len().max(1) as i32 * LINE + 6;
        }
        y
    }

    /// Where row `index` starts, as scrolled.
    pub fn row_top(&self, index: usize) -> i32 {
        self.row_start(index) - self.scroll
    }

    /// Where row `index` ends (its last line's bottom), as scrolled.
    pub fn row_bottom(&self, index: usize) -> i32 {
        let lines = self.rows.get(index).map_or(1, |(_, value)| self.value_lines(value).len().max(1));
        self.row_top(index) + lines as i32 * LINE
    }

    /// How far the page can scroll: what is below the window's bottom.
    pub fn max_scroll(&self) -> i32 {
        (self.row_start(self.rows.len()) + 8 - self.rect.bottom).max(0)
    }

    /// The row at a point, as scrolled, when it is in sight.
    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.rect.contains(x, y) {
            return None;
        }
        (0..self.rows.len()).find(|&i| (self.row_top(i)..self.row_bottom(i)).contains(&y))
    }

    fn scroll_to(&mut self, to: i32) -> bool {
        let to = to.clamp(0, self.max_scroll());
        let moved = to != self.scroll;
        self.scroll = to;
        moved
    }

    /// A page's worth of scrolling: what the window shows less a line.
    fn page(&self) -> i32 {
        (self.rect.height() - 14 - LINE).max(LINE)
    }

    /// The wheel: three lines a notch.
    pub fn wheel(&mut self, lines: i32) -> bool {
        self.scroll_to(self.scroll - lines * 3 * LINE)
    }

    /// A key: whether it scrolled the page (Up at the top, Down at the
    /// bottom do not: they go on to the next section).
    pub fn key(&mut self, key: Key) -> bool {
        let to = match key {
            Key::Up => self.scroll - LINE,
            Key::Down => self.scroll + LINE,
            Key::PageUp => self.scroll - self.page(),
            Key::PageDown => self.scroll + self.page(),
            Key::Home => 0,
            Key::End => self.max_scroll(),
            _ => return false,
        };
        self.scroll_to(to)
    }

    /// The scroll bar, when the page scrolls: its track and its thumb.
    pub fn scroll_bar(&self) -> Option<(Rect, Rect)> {
        let max = self.max_scroll();
        if max == 0 {
            return None;
        }
        let r = self.rect;
        let track = Rect::new(r.right - BAR - 4, r.top + 4, r.right - 4, r.bottom - 4);
        let content = r.height() + max;
        let thumb_h = (track.height() * r.height() / content).max(16).min(track.height());
        let top = track.top + (track.height() - thumb_h) * self.scroll / max;
        Some((track, Rect::new(track.left, top, track.right, top + thumb_h)))
    }

    /// A press on the page: on the scroll bar's track above or below its
    /// thumb, a page up or down. Whether it was the scroll bar's.
    pub fn click(&mut self, x: i32, y: i32) -> bool {
        let Some((track, thumb)) = self.scroll_bar() else {
            return false;
        };
        if !track.contains(x, y) {
            return false;
        }
        if y < thumb.top {
            self.key(Key::PageUp);
        } else if y >= thumb.bottom {
            self.key(Key::PageDown);
        }
        true
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        // (Only whole lines: a line the window's edge would cut is not
        // drawn.)
        let shows = |y: i32| y >= r.top + 4 && y + LINE <= r.bottom;
        let (left, top) = (r.left + 18, r.top + 14 - self.scroll);
        for (y, text, bold, dim) in [(top, "About", true, false), (top + 18, "This computer, and the version of OTW it runs.", false, true), (top + 40, version().as_str(), true, false)] {
            if shows(y) {
                p.utext(left, y, text, if dim { theme::text_dim() } else { theme::text() }, bold);
            }
        }
        for (index, (label, value)) in self.rows.iter().enumerate() {
            let y = self.row_top(index);
            if y > r.bottom {
                break;
            }
            if shows(y) {
                p.utext(left, y, &fit(label, LABEL - 8), theme::text_dim(), false);
            }
            for (line, text) in self.value_lines(value).iter().enumerate() {
                let at = y + line as i32 * LINE;
                if shows(at) {
                    p.utext(left + LABEL, at, text, theme::text(), false);
                }
            }
        }
        if let Some((track, thumb)) = self.scroll_bar() {
            theme::rounded(p, track, BAR / 2, theme::scroll_track());
            theme::rounded(p, thumb, BAR / 2, theme::scroll_thumb());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_text(512 << 20), "512 MiB");
        assert_eq!(size_text(3 << 30), "3 GiB");
        assert_eq!(size_text((3 << 30) + (512 << 20)), "3.5 GiB");
    }

    #[test]
    fn long_values_take_more_lines() {
        let page = Page::new(
            Rect::new(0, 0, 400, 500),
            vec![("Disks".into(), "nvme0 (2048 MiB)\nnvme1 (512 MiB)".into()), ("Memory".into(), "3 GiB".into())],
        );
        assert!(page.row_top(1) - page.row_top(0) > page.row_top(2) - page.row_top(1));
        assert!(version().starts_with("OTW "));
    }

    /// Rows of the About page longer than the Settings window at any scale,
    /// as #1843 could not read them: a Display row of five lines, a long
    /// Network row, and the rows under them.
    pub(crate) fn long_rows() -> Vec<(String, String)> {
        let display = "1920x1080, 60 Hz\nbusiest second lately 41 ms\nper frame 3.1 ms\ninput 0.4 ms\nuncovered 12 %";
        let network = "e1000 at 52:54:00:12:34:56, 10.0.2.15/24, gateway 10.0.2.2, DNS 10.0.2.3, 1000 Mbit/s full duplex, link up since boot";
        let mut rows: Vec<(String, String)> = vec![
            ("Processor".into(), "4 cores\nx86-64, 2.4 GHz".into()),
            ("Memory".into(), "3 GiB".into()),
            ("Disks".into(), "nvme0 (2048 MiB)\nnvme1 (512 MiB)\nusb0 (16 GiB)\nusb1 (8 GiB)".into()),
            ("Display".into(), display.into()),
            ("Network".into(), network.into()),
            ("Disk activity".into(), "read 12 MiB/s\nwritten 3 MiB/s\nqueue 2".into()),
        ];
        for label in ["Kernel", "Test bridge", "Sound", "Input", "Clock", "Power", "Firmware", "Sensors"] {
            rows.push((label.into(), format!("{label} value")));
        }
        rows
    }

    /// #1843: rows below the window's bottom are reached by scrolling: the
    /// wheel, Up and Down a line, Page Up and Page Down, Home and End, and
    /// the scroll bar's track; never past the last row nor above the top.
    /// What fits does not scroll and has no scroll bar.
    #[test]
    fn a_page_longer_than_the_window_scrolls_to_every_row() {
        let mut page = Page::new(Rect::new(0, 0, 500, 220), long_rows());
        let last = page.rows.len() - 1;
        assert!(page.row_bottom(last) > page.rect.bottom, "the last row is cut off at first");
        let max = page.max_scroll();
        assert!(max > 0 && page.scroll_bar().is_some());
        // Every row is wholly in sight at some point of Page Down.
        let mut seen = vec![false; page.rows.len()];
        loop {
            for (i, seen) in seen.iter_mut().enumerate() {
                *seen |= page.row_top(i) >= page.rect.top && page.row_bottom(i) <= page.rect.bottom;
            }
            if !page.key(Key::PageDown) {
                break;
            }
        }
        assert!(seen.iter().all(|&s| s), "{seen:?}");
        assert_eq!(page.scroll, max, "at the end");
        assert!(!page.key(Key::Down), "Down at the bottom goes on");
        assert!(page.key(Key::Up) && page.scroll == max - LINE);
        assert!(page.key(Key::Home) && page.scroll == 0);
        assert!(!page.key(Key::Up), "Up at the top goes on");
        assert!(page.key(Key::End) && page.scroll == max);
        assert!(page.wheel(1) && page.scroll == max - 3 * LINE, "a notch up: three lines");
        page.wheel(-100);
        assert_eq!(page.scroll, max);
        page.wheel(100);
        assert_eq!(page.scroll, 0);
        // The track below the thumb: a page down; on the thumb: nothing;
        // above it: a page up. Outside the bar: not the bar's.
        let (track, thumb) = page.scroll_bar().unwrap();
        assert_eq!(thumb.top, track.top, "at the top");
        assert!(page.click(track.left, track.bottom - 1));
        assert_eq!(page.scroll, page.page().min(max));
        let (_, thumb) = page.scroll_bar().unwrap();
        assert!(thumb.top > track.top, "the thumb moved down");
        let before = page.scroll;
        assert!(page.click(thumb.left, thumb.top));
        assert_eq!(page.scroll, before);
        assert!(page.click(track.left, track.top));
        assert_eq!(page.scroll, 0);
        assert!(!page.click(page.rect.left + 20, page.rect.top + 20));
        // What is under a point, as scrolled.
        page.key(Key::End);
        let y = page.row_top(last) + 1;
        assert_eq!(page.row_at(page.rect.left + 20, y), Some(last));
        assert_eq!(page.row_at(page.rect.left + 20, page.rect.bottom + 5), None);
        // A short page: no scrolling.
        let mut short = Page::new(Rect::new(0, 0, 500, 600), vec![("Memory".into(), "3 GiB".into())]);
        assert_eq!((short.max_scroll(), short.scroll_bar()), (0, None));
        assert!(!short.wheel(-1) && !short.key(Key::PageDown) && !short.key(Key::Down));
    }
}
