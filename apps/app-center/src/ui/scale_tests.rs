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

const DPIS: [i32; 6] = [96, 120, 144, 168, 192, 240];

/// The client size taken to 96 DPI is rounded up: drawn at the scale it
/// covers every screen pixel, and is the least that does.
#[test]
fn the_layout_size_covers_the_client_area_at_every_scale() {
    for dpi in DPIS {
        let s = Scale::new(dpi);
        for v in 0..3000 {
            let c = s.cover(v);
            assert!(s.px(c) >= v, "{dpi} DPI, {v} px: {c} covers {}", s.px(c));
            assert!(c == 0 || s.px(c - 1) < v, "{dpi} DPI, {v} px: {c} is not the least");
        }
    }
}

/// At 125 % the window of the VM run (a client area of 1382 x 878): the
/// layout and the back buffer it is painted into cover all of it, the
/// header, status bar and right panel reach its edges. (The back buffer
/// was the 96-DPI size, 1106 x 702: the scaled drawing was cut off there
/// and the rest of the window left unpainted.)
#[test]
fn at_125_percent_the_back_buffer_and_layout_fill_the_client_area() {
    let s = Scale::new(120);
    let (w, h) = (1382, 878);
    let l = layout::compute(s.cover(w), s.cover(h));
    let (bw, bh) = s.back_buffer(l.client);
    assert!(bw >= w && bh >= h, "back buffer {bw} x {bh} for {w} x {h}");
    assert!(bw <= w + 1 && bh <= h + 1, "back buffer {bw} x {bh} no larger than needed");
    assert!(s.rect(l.header).right >= w);
    assert!(s.rect(l.search).right <= w, "the search box inside the window");
    assert!(s.rect(l.details_panel).right >= w);
    assert!(s.rect(l.status).bottom >= h);
    assert!(s.rect(l.list_panel).bottom >= s.rect(l.status).top);
    for dpi in DPIS {
        let s = Scale::new(dpi);
        for (w, h) in [(1382, 878), (1001, 703), (1679, 1109), (s.px(layout::MIN_WIDTH), s.px(layout::MIN_HEIGHT))] {
            let l = layout::compute(s.cover(w), s.cover(h));
            let (bw, bh) = s.back_buffer(l.client);
            assert!(bw >= w && bh >= h, "{dpi} DPI: back buffer {bw} x {bh} for {w} x {h}");
        }
    }
}

/// A mouse point is in a region exactly when it is on that region as
/// painted: each screen pixel of every edge of the layout, at each scale.
#[test]
fn hit_tests_agree_with_the_painted_rectangles() {
    for dpi in DPIS {
        let s = Scale::new(dpi);
        let (w, h) = (s.px(1120), s.px(740));
        let l = layout::compute(s.cover(w), s.cover(h));
        let regions = [
            l.header,
            l.brand,
            l.tabs,
            l.search,
            l.refresh,
            l.list_panel,
            l.list_caption,
            l.list,
            l.list_scrollbar,
            l.details_panel,
            l.details,
            l.details_scrollbar,
            l.status,
        ];
        for r in regions {
            let painted = s.rect(r);
            for x in painted.left - 3..painted.right + 3 {
                let inside = x >= painted.left && x < painted.right;
                let lx = s.point(x);
                assert_eq!(lx >= r.left && lx < r.right, inside, "{dpi} DPI: x {x} against {r:?} painted {painted:?}");
            }
            for y in painted.top - 3..painted.bottom + 3 {
                let inside = y >= painted.top && y < painted.bottom;
                let ly = s.point(y);
                assert_eq!(ly >= r.top && ly < r.bottom, inside, "{dpi} DPI: y {y} against {r:?} painted {painted:?}");
            }
        }
        assert_eq!(s.point(-1), -1, "{dpi} DPI: left of the window");
    }
}

/// The least window: as large on the screen as the least layout needs.
#[test]
fn the_least_window_grows_with_the_scale() {
    assert_eq!((Scale::new(120).px(layout::MIN_WIDTH), Scale::new(120).px(layout::MIN_HEIGHT)), (1250, 625));
}
