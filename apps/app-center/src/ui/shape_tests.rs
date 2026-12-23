use super::*;

/// The disc is solid inside, empty in its square's corners, and its edge
/// pixels are in between, the same in each quarter.
#[test]
fn a_disc_has_a_soft_edge_and_four_equal_quarters() {
    let d = 18;
    let c = disc_coverage(d);
    assert_eq!(c.len(), (d * d) as usize);
    let at = |x: i32, y: i32| c[(y * d + x) as usize];
    assert_eq!(at(0, 0), 0, "the square's corner is outside");
    assert_eq!(at(d / 2, d / 2), 255, "the middle is inside");
    assert_eq!(at(0, d / 2), at(d - 1, d / 2));
    for y in 0..d {
        for x in 0..d {
            assert_eq!(at(x, y), at(d - 1 - x, y), "mirrored across ({x}, {y})");
            assert_eq!(at(x, y), at(x, d - 1 - y), "mirrored down ({x}, {y})");
            assert_eq!(at(x, y), at(y, x), "mirrored on the diagonal ({x}, {y})");
        }
    }
    // Along the top-left corner's diagonal: outside, then partly covered,
    // then inside, never back.
    let diagonal: Vec<u8> = (0..d / 2).map(|i| at(i, i)).collect();
    assert!(diagonal.windows(2).all(|w| w[0] <= w[1]), "{diagonal:?}");
    let partial = c.iter().filter(|&&v| v > 0 && v < 255).count();
    assert!(partial >= 4 * 4, "the edge is smoothed: {partial} partial pixels");
}

#[test]
fn a_tiny_disc_and_none() {
    assert!(disc_coverage(0).is_empty());
    assert!(disc_coverage(-3).is_empty());
    let one = disc_coverage(1);
    assert_eq!(one.len(), 1);
    assert!(one[0] > 128 && one[0] < 255, "{one:?}");
}

#[test]
fn premultiplied_bgra_of_a_colorref() {
    // COLORREF 0x00BBGGRR: red 0x10, green 0x80, blue 0xFF.
    let c = 0x00FF_8010;
    assert_eq!(premultiplied(c, 255), 0xFF10_80FF);
    assert_eq!(premultiplied(c, 0), 0);
    assert_eq!(premultiplied(c, 128), 0x8008_4080);
}
