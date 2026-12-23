use super::*;
use crate::ui::layout;
use crate::ui::theme::Font;

#[test]
fn at_100_percent_nothing_changes() {
    let s = Scale::default();
    assert_eq!(s.px(37), 37);
    assert_eq!(s.logical(37), 37);
    assert_eq!(s.rect(Rect::new(1, 2, 3, 4)), Rect::new(1, 2, 3, 4));
    assert_eq!(Scale::new(0), s, "no DPI reported");
}

#[test]
fn sizes_scale_as_windows_scales_them() {
    let s = Scale::new(144);
    assert_eq!(s.px(17), 26, "a half up");
    assert_eq!(s.px(-12), -18);
    assert_eq!(s.logical(26), 17);
    assert_eq!(s.logical(1920), 1280);
    assert_eq!(Scale::new(120).px(15), 19);
    assert_eq!(s.line(1), 2);
    assert_eq!(Scale::new(120).line(1), 1);
}

/// The fonts are made for the real size: each `Font::spec` height scaled.
#[test]
fn the_fonts_grow_with_the_scale() {
    let at = |dpi: i32| Font::ALL.map(|f| Scale::new(dpi).px(f.spec().0));
    assert_eq!(at(96), [22, 28, 16, 15, 13, 15]);
    assert_eq!(at(120), [28, 35, 20, 19, 16, 19]);
    assert_eq!(at(144), [33, 42, 24, 23, 20, 23]);
}

/// A window of 1680 x 1110 screen pixels at 150 % lays out as one of 1120
/// x 740 at 100 %, and every region lands on the screen 1.5 times as
/// large, still tiling the window.
#[test]
fn the_layout_at_150_percent_is_the_100_percent_one_made_larger() {
    let s = Scale::new(144);
    let (w, h) = (1680, 1110);
    let logical = layout::compute(s.logical(w), s.logical(h));
    assert_eq!(logical, layout::compute(1120, 740));
    let header = s.rect(logical.header);
    assert_eq!(header, Rect::new(0, 0, w, s.px(layout::HEADER_HEIGHT)));
    assert_eq!(header.height(), 114);
    let status = s.rect(logical.status);
    assert_eq!(status.bottom, h);
    assert_eq!(status.height(), 48);
    assert_eq!(s.rect(logical.list_panel).bottom, status.top, "no gap between scaled regions");
    assert_eq!(s.rect(logical.details_panel).right, w);
    assert_eq!(s.rect(logical.search).height(), 60);
    // The pointer comes back in the same units.
    let (x, y) = (s.px(logical.refresh.left + 3), s.px(logical.refresh.top + 3));
    assert!(logical.refresh.contains(s.logical(x), s.logical(y)));
}

/// The least window: as large on the screen as the least layout needs.
#[test]
fn the_least_window_grows_with_the_scale() {
    assert_eq!((Scale::new(120).px(layout::MIN_WIDTH), Scale::new(120).px(layout::MIN_HEIGHT)), (1150, 625));
}
