//! The About page of the Settings window: OTW's version and what the
//! computer has (processor, memory, disks, network, the screen), as the
//! host reports it ([`Facts`]), read again each time the page is shown.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use super::{fit, wrap};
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

pub struct Page {
    pub rect: Rect,
    pub rows: Vec<(String, String)>,
}

impl Page {
    pub fn new(rect: Rect, rows: Vec<(String, String)>) -> Self {
        Self { rect, rows }
    }

    /// The lines a row's value takes (long values wrap).
    fn value_lines(&self, value: &str) -> Vec<String> {
        let width = self.rect.width() - 36 - LABEL;
        value.split('\n').flat_map(|line| wrap(line, width.max(40))).collect()
    }

    /// Where row `index` starts.
    pub fn row_top(&self, index: usize) -> i32 {
        let mut y = self.rect.top + 14 + 60;
        for (_, value) in self.rows.iter().take(index) {
            y += self.value_lines(value).len().max(1) as i32 * (ROW - 6) + 6;
        }
        y
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (r.left + 18, r.top + 14);
        p.utext(left, top, "About", theme::text(), true);
        p.utext(left, top + 18, "This computer, and the version of OTW it runs.", theme::text_dim(), false);
        p.utext(left, top + 40, &version(), theme::text(), true);
        for (index, (label, value)) in self.rows.iter().enumerate() {
            let y = self.row_top(index);
            if y + ROW > r.bottom {
                break;
            }
            p.utext(left, y, &fit(label, LABEL - 8), theme::text_dim(), false);
            for (line, text) in self.value_lines(value).iter().enumerate() {
                p.utext(left + LABEL, y + line as i32 * (ROW - 6), text, theme::text(), false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
